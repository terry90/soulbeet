//! Concrete Web HTML5 `<audio>` player host, Soulbeet Connect WebSocket client,
//! Acquire & Play live handoff manager, OpenSubsonic scrobble tracker, and unified
//! curation/discovery state context.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[cfg(feature = "web")]
use std::cell::{Cell, RefCell};

#[cfg(feature = "web")]
use dioxus::logger::tracing::{debug, info};
use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use futures::channel::mpsc::UnboundedSender;
use serde::{Deserialize, Serialize};
use shared::client::{
    AlbumDeleteGuardPreview, ClientBootstrap, ConnectClientMessage, ConnectCommand, ConnectDevice,
    ConnectQueueItem, ConnectRepeatMode, CurationAction, DeleteGuardPreview, DropAlbumRequest,
    DropTrackRequest, KeepTrackRequest, NavidromeSessionInfo, PlaybackSnapshot, RateTrackRequest,
    StarTrackRequest, TrackLyrics,
};
#[cfg(any(feature = "web", test))]
use shared::download::{AcquireAndPlayEvent, AcquireAndPlayStage};
use shared::download::{
    AcquireAndPlayInitialStatus, AcquireAndPlayRequest, ArchivalUpgradeJob, DownloadProgress,
    DownloadableGroup,
};
use shared::endless::{EndlessFeel, EndlessRequest, EndlessTrack, QueueItemOrigin};
use shared::events::{CurationPatch, DomainRevisions, StateDomain};
use shared::navidrome::{DiscoveryProgress, DiscoveryTrack};
#[cfg(feature = "web")]
use shared::navidrome::{GenerationStatus, ProfilePhase};
use shared::recommendation::{
    ContextualMixSummary, ContextualMixTrack, CultureSteering, SeedRadioRequest,
    SteerSeasonalPackRequest, UserCultureProfile,
};
use shared::replaygain::{
    compute_replay_gain_linear, sanitize_preamp_db, ReplayGainInfo, ReplayGainMode,
};
use ui::{
    classify_album_guard_mode, classify_guard_mode, discovery_days_remaining,
    format_candidate_reason, friendly_error, web_cover_art_url, AcquireStageBadge,
    AlbumGuardModalMode, Auth, AutoDownloadSignal, ConnectHubStatus, DrawerTab, GuardModalMode,
    PendingDropItem, PendingDropQueue, PlaybackStatus, PlayerCommand, PlayerContext,
    PlayerProvider, PlayerState, PlayerTrack, RepeatMode, ShareModalTarget,
};

/// Counts Acquire & Play requests currently requiring user attention
/// (`NeedsManualChoice` or `Failed`).
pub(crate) fn count_acquire_needs_attention<'a>(
    acquire_states: impl IntoIterator<Item = &'a AcquireTrackState>,
) -> usize {
    acquire_states
        .into_iter()
        .filter(|s| {
            matches!(
                s.badge,
                AcquireStageBadge::NeedsManualChoice { .. } | AcquireStageBadge::Failed { .. }
            )
        })
        .count()
}

/// Counts total items needing attention across downloads and Acquire & Play requests.
#[cfg(test)]
pub(crate) fn count_total_needs_attention(
    downloads: &HashMap<String, DownloadProgress>,
    acquire_states: &HashMap<String, AcquireTrackState>,
) -> usize {
    ui::downloads_needs_attention_count(downloads)
        + count_acquire_needs_attention(acquire_states.values())
}

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_playlists, fetch_recent_albums, fetch_starred_tracks, SubsonicAlbumSummary,
    SubsonicPlaylistSummary,
};

#[cfg(feature = "web")]
use shared::client::ConnectServerEvent;
#[cfg(feature = "web")]
use shared::download::DownloadEvent;

/// In-flight or terminal state for an `Acquire & Play` request.
#[derive(Debug, Clone, PartialEq)]
pub struct AcquireTrackState {
    pub request_id: String,
    pub job_id: Option<String>,
    pub recording_mbid: Option<String>,
    pub catalog_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub badge: AcquireStageBadge,
    pub manual_choice: Option<(String, Vec<DownloadableGroup>)>,
}

/// Active manual source picker modal opened from `AcquireAndPlayStage::NeedsManualChoice`.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualChoiceModalState {
    pub recording_mbid: Option<String>,
    pub catalog_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub search_id: String,
    pub groups: Vec<DownloadableGroup>,
}

/// Active Multi-Listener Delete Guard confirmation modal state.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardModalState {
    pub track: PlayerTrack,
    pub preview: DeleteGuardPreview,
    pub busy: bool,
}

/// Loading placeholder while `curation_album_guard_preview` evaluates an album's tracks.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumGuardLoading {
    pub album_id: String,
    pub album_name: String,
    pub artist: String,
}

/// Active Album Multi-Listener Delete Guard confirmation modal state.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumGuardModalState {
    pub preview: AlbumDeleteGuardPreview,
    pub busy: bool,
}

/// Active playlist management modal state (Create, Edit, or Add Tracks).
#[derive(Debug, Clone, PartialEq)]
pub enum PlaylistModalState {
    Create {
        initial_name: String,
        initial_song_ids: Vec<String>,
    },
    Edit {
        playlist_id: String,
        initial_name: String,
        initial_comment: String,
        initial_public: bool,
    },
    AddTracks {
        item_label: String,
        song_ids: Vec<String>,
    },
}

/// Builds all non-empty deduplicated triage guard keys for a track (`discovery_track_id` and `song_id`)
/// so concurrent actions from different UI surfaces (triage card vs player bar) share the same guard.
fn triage_guard_keys(disc_id: Option<&str>, song_id: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(did) = disc_id.filter(|s| !s.is_empty()) {
        keys.push(did.to_string());
    }
    if !song_id.is_empty() && !keys.iter().any(|k| k == song_id) {
        keys.push(song_id.to_string());
    }
    keys
}

/// Normalized lookup key for mapping `Acquire & Play` events back to search/catalog rows.
/// Prefers the MusicBrainz recording MBID when present, then a catalog track ID (for providers
/// like Deezer where `mbid` is `None`), and finally normalized `artist::title` so distinct
/// recordings sharing the same `(artist, title)` never collide.
pub fn acquire_key(
    recording_mbid: Option<&str>,
    catalog_id: Option<&str>,
    artist: &str,
    title: &str,
) -> String {
    if let Some(mbid) = recording_mbid.map(str::trim).filter(|m| !m.is_empty()) {
        return format!("mbid:{}", mbid.to_ascii_lowercase());
    }
    if let Some(cid) = catalog_id.map(str::trim).filter(|id| !id.is_empty()) {
        return format!("id:{}", cid.to_ascii_lowercase());
    }
    format!(
        "{}::{}",
        artist.trim().to_lowercase(),
        title.trim().to_lowercase()
    )
}

/// Deterministic per-play OpenSubsonic scrobble state tracker.
///
/// Enforces Last.fm / OpenSubsonic scrobble rules:
/// - Suppresses BOTH `submission=false` (now playing) and `submission=true` (scrobble)
///   while previewing a discovery track (`is_discovery == true`).
/// - Sends `submission=false` (now playing) at most ONCE per track play.
/// - Accumulates monotonic playback deltas (`0.0 < dt <= 2.0`, ignoring seek jumps).
/// - Sends `submission=true` at most ONCE when `duration >= 30.0` and
///   `accumulated >= min(duration * 0.5, 240.0)`.
#[cfg(any(feature = "web", test))]
#[derive(Debug, Clone, Default)]
pub struct ScrobbleTracker {
    song_id: String,
    is_discovery: bool,
    last_time_secs: Option<f64>,
    accumulated_secs: f64,
    now_playing_sent: bool,
    scrobbled: bool,
}

#[cfg(any(feature = "web", test))]
impl ScrobbleTracker {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn reset(&mut self, song_id: String) {
        self.reset_with_discovery(song_id, false);
    }

    pub fn reset_with_discovery(&mut self, song_id: String, is_discovery: bool) {
        self.song_id = song_id;
        self.is_discovery = is_discovery;
        self.last_time_secs = None;
        self.accumulated_secs = 0.0;
        self.now_playing_sent = false;
        self.scrobbled = false;
    }

    /// Marks the active song as a discovery preview (e.g. when pending discovery IDs
    /// hydrate after reload) so no further now-playing or scrobble event fires.
    pub fn mark_discovery_if_matching(&mut self, song_id: &str) {
        if !song_id.is_empty() && self.song_id == song_id {
            self.is_discovery = true;
        }
    }

    /// Returns `Some(song_id)` the first time playback starts for this track play.
    /// Always returns `None` for discovery preview tracks.
    pub fn on_playing(&mut self) -> Option<String> {
        if self.is_discovery || self.now_playing_sent || self.song_id.is_empty() {
            return None;
        }
        self.now_playing_sent = true;
        Some(self.song_id.clone())
    }

    /// Advances monotonic listen duration on `timeupdate`. Returns `Some(song_id)` once the
    /// scrobble threshold (`duration >= 30s` and `accumulated >= min(duration / 2, 240s)`) is met.
    /// Always returns `None` for discovery preview tracks without accumulating listen time.
    pub fn on_timeupdate(&mut self, current_time: f64, duration: f64) -> Option<String> {
        if self.is_discovery
            || self.song_id.is_empty()
            || !current_time.is_finite()
            || current_time < 0.0
        {
            return None;
        }
        if let Some(prev) = self.last_time_secs {
            let dt = current_time - prev;
            if dt > 0.0 && dt <= 2.0 {
                self.accumulated_secs += dt;
            }
        }
        self.last_time_secs = Some(current_time);

        if self.scrobbled || !duration.is_finite() || duration < 30.0 {
            return None;
        }
        let threshold = (duration * 0.5).min(240.0);
        if self.accumulated_secs >= threshold {
            self.scrobbled = true;
            Some(self.song_id.clone())
        } else {
            None
        }
    }
}

#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub const WEB_PLAYER_PREFS_STORAGE_KEY: &str = "soulbeet.web_player.prefs.v1";
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub const WEB_PLAYER_SESSION_STORAGE_KEY: &str = "soulbeet.web_player.session.v1";
#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub const CONNECT_DEVICE_NAME_STORAGE_KEY: &str = "soulbeet.connect.device_name";

const MAX_CONNECT_QUEUE_SONG_IDS: usize = 500;
const MAX_CONNECT_QUEUE_TRACKS: usize = 100;

/// UI action routed from `StudioPlayerBar` or `CommandPalette` into `WebStudioProvider`'s
/// Connect remote-control controller (which has direct access to `WebAudioEngine`).
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectUiAction {
    ControlDevice(Option<String>),
    ClaimActive,
    TransferTo(String),
}

#[derive(Debug, Clone)]
struct LocalPlaybackBackup {
    state: PlayerState,
    position_secs: f64,
    duration_secs: f64,
}

/// Parses a friendly browser + OS device label from a `navigator.userAgent` string
/// (e.g., `"Chrome on Linux"`, `"Firefox on macOS"`, `"Safari on iPhone"`), falling back
/// to `"Web Studio"` when neither browser nor OS can be identified.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn detect_browser_device_name(user_agent: &str) -> String {
    let ua = user_agent.to_ascii_lowercase();
    let browser = if ua.contains("edg/") || ua.contains("edga/") || ua.contains("edgios/") {
        "Edge"
    } else if ua.contains("opr/") || ua.contains("opera") {
        "Opera"
    } else if ua.contains("vivaldi") {
        "Vivaldi"
    } else if ua.contains("samsungbrowser") {
        "Samsung Internet"
    } else if ua.contains("firefox") || ua.contains("fxios") {
        "Firefox"
    } else if ua.contains("chrome") || ua.contains("crios") {
        "Chrome"
    } else if ua.contains("safari") {
        "Safari"
    } else {
        ""
    };

    let os = if ua.contains("iphone") {
        "iPhone"
    } else if ua.contains("ipad") {
        "iPad"
    } else if ua.contains("android") {
        "Android"
    } else if ua.contains("cros") {
        "ChromeOS"
    } else if ua.contains("windows") {
        "Windows"
    } else if ua.contains("macintosh") || ua.contains("mac os x") {
        "macOS"
    } else if ua.contains("linux") {
        "Linux"
    } else {
        ""
    };

    match (browser.is_empty(), os.is_empty()) {
        (false, false) => format!("{browser} on {os}"),
        (false, true) => format!("{browser} Web"),
        (true, false) => format!("Web on {os}"),
        (true, true) => "Web Studio".to_string(),
    }
}

pub fn ui_repeat_to_connect(mode: RepeatMode) -> ConnectRepeatMode {
    match mode {
        RepeatMode::Off => ConnectRepeatMode::Off,
        RepeatMode::All => ConnectRepeatMode::All,
        RepeatMode::One => ConnectRepeatMode::One,
    }
}

pub fn connect_repeat_to_ui(mode: ConnectRepeatMode) -> RepeatMode {
    match mode {
        ConnectRepeatMode::Off => RepeatMode::Off,
        ConnectRepeatMode::All => RepeatMode::All,
        ConnectRepeatMode::One => RepeatMode::One,
    }
}

pub fn now_epoch_ms() -> i64 {
    #[cfg(feature = "web")]
    {
        js_sys::Date::now() as i64
    }
    #[cfg(not(feature = "web"))]
    {
        chrono::Utc::now().timestamp_millis()
    }
}

fn load_or_detect_device_name() -> String {
    #[cfg(feature = "web")]
    {
        let storage = web_sys::window().and_then(|w| w.local_storage().ok().flatten());
        if let Some(existing) = storage
            .as_ref()
            .and_then(|s| s.get_item(CONNECT_DEVICE_NAME_STORAGE_KEY).ok().flatten())
        {
            let trimmed = existing.trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(128).collect();
            }
        }
        let ua = web_sys::window()
            .and_then(|w| w.navigator().user_agent().ok())
            .unwrap_or_default();
        let detected = detect_browser_device_name(&ua);
        if let Some(s) = storage {
            let _ = s.set_item(CONNECT_DEVICE_NAME_STORAGE_KEY, &detected);
        }
        detected
    }
    #[cfg(not(feature = "web"))]
    {
        "Web Studio".to_string()
    }
}

fn save_device_name(name: &str) {
    #[cfg(feature = "web")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item(CONNECT_DEVICE_NAME_STORAGE_KEY, name);
        }
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = name;
    }
}

/// Builds a capped `ConnectQueueItem` window (at most 100 items) centered around `queue_index`,
/// returning `(window_items, window_start_offset)` where `window_start_offset` is the true 0-based
/// index of `window_items[0]` in `queue`.
pub fn build_connect_queue_window_with_offset(
    queue: &[PlayerTrack],
    queue_index: usize,
) -> (Vec<ConnectQueueItem>, usize) {
    if queue.is_empty() {
        return (Vec::new(), 0);
    }
    let (start, end) = if queue.len() <= MAX_CONNECT_QUEUE_TRACKS {
        (0, queue.len())
    } else {
        let clamped_idx = queue_index.min(queue.len() - 1);
        let start = clamped_idx
            .saturating_sub(25)
            .min(queue.len() - MAX_CONNECT_QUEUE_TRACKS);
        (start, start + MAX_CONNECT_QUEUE_TRACKS)
    };
    let items = queue[start..end]
        .iter()
        .map(|t| ConnectQueueItem {
            song_id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone().unwrap_or_default(),
            cover_art_id: t.cover_art_id.clone(),
            duration_ms: t.duration_secs.map(|s| u64::from(s) * 1000).unwrap_or(0),
        })
        .collect();
    (items, start)
}

/// Converts a `ConnectQueueItem` into a UI `PlayerTrack` with derived cover art URL.
pub fn connect_queue_item_to_player_track(
    item: &ConnectQueueItem,
    is_pending_discovery: bool,
) -> PlayerTrack {
    let cover_id = item
        .cover_art_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| (!item.song_id.trim().is_empty()).then_some(item.song_id.as_str()));
    let cover_art_url = cover_id.map(|cid| web_cover_art_url(cid, 256));
    PlayerTrack {
        id: item.song_id.clone(),
        title: item.title.clone(),
        artist: item.artist.clone(),
        album: (!item.album.trim().is_empty()).then(|| item.album.clone()),
        cover_art_url,
        cover_art_id: item
            .cover_art_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| (!item.song_id.is_empty()).then(|| item.song_id.clone())),
        duration_secs: (item.duration_ms > 0).then_some((item.duration_ms / 1000) as u32),
        is_discovery: is_pending_discovery,
        ..Default::default()
    }
}

/// Resolves the true 0-based start offset of `snapshot.queue_tracks` in the sender's full queue
/// so Queue Drawer jump/remove operations address the true remote queue index even on queues > 100
/// or > 500 tracks.
///
/// Uses `snapshot.queue_tracks_offset` directly whenever explicit window metadata is present
/// (`queue_tracks_offset > 0 || queue_window_start > 0`), falling back to the legacy subsequence
/// heuristic ONLY when both `queue_tracks_offset == 0` and `queue_window_start == 0`.
pub fn resolve_remote_queue_window_offset(snapshot: &PlaybackSnapshot) -> usize {
    if snapshot.queue_tracks.is_empty() {
        return 0;
    }
    if snapshot.queue_tracks_offset > 0 || snapshot.queue_window_start > 0 {
        return snapshot.queue_tracks_offset;
    }
    if snapshot.queue_tracks.len() >= snapshot.queue_song_ids.len() {
        return 0;
    }
    let window_len = snapshot.queue_tracks.len();
    let total_len = snapshot.queue_song_ids.len();
    let max_start = total_len.saturating_sub(window_len);
    let expected_start = snapshot.queue_index.saturating_sub(25).min(max_start);

    let matches_at = |start: usize| -> bool {
        start + window_len <= total_len
            && snapshot.queue_song_ids[start..start + window_len]
                .iter()
                .zip(snapshot.queue_tracks.iter())
                .all(|(id, item)| id == &item.song_id)
    };

    if matches_at(expected_start) {
        return expected_start;
    }
    for start in 0..=max_start {
        if matches_at(start) {
            return start;
        }
    }
    0
}

/// Maps a 0-based row in the mirrored `queue_tracks` window to the sender's true 0-based queue
/// index, using `PlaybackSnapshot::remote_index_for_track_row` directly when explicit window
/// offsets are present and falling back to `fallback_offset` for legacy senders.
pub fn resolve_remote_queue_index(
    snapshot: Option<&PlaybackSnapshot>,
    fallback_offset: usize,
    row: usize,
) -> usize {
    if let Some(snap) = snapshot {
        if snap.queue_tracks_offset > 0 || snap.queue_window_start > 0 {
            return snap.remote_index_for_track_row(row);
        }
    }
    fallback_offset.saturating_add(row)
}

/// Resolves the remote device ID whose auto-remote entry should be suppressed while a
/// `ClaimActive` (or explicit local control switch) is in flight until `DeviceList` confirms
/// the active device changed.
pub fn resolve_claim_active_suppression(
    devices: &[ConnectDevice],
    local_device_id: &str,
    controlled_device_id: Option<&str>,
) -> Option<String> {
    devices
        .iter()
        .find(|d| d.is_active && d.device_id != local_device_id)
        .map(|d| d.device_id.clone())
        .or_else(|| {
            controlled_device_id
                .filter(|id| *id != local_device_id)
                .map(str::to_string)
        })
}

/// Resolves the currently active remote device from a `DeviceList` payload, returning `None`
/// when `active_device_id` points to `local_device_id`.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn resolve_active_remote_device<'a>(
    devices: &'a [ConnectDevice],
    active_device_id: Option<&str>,
    local_device_id: &str,
) -> Option<&'a ConnectDevice> {
    if active_device_id == Some(local_device_id) {
        return None;
    }
    active_device_id
        .and_then(|id| devices.iter().find(|d| d.device_id == id))
        .or_else(|| devices.iter().find(|d| d.is_active && d.device_id != local_device_id))
}

/// Returns true iff an incoming `ConnectServerEvent::PlaybackUpdated` should automatically
/// enter Remote Control Mode for `dev`.
///
/// Requires `dev.is_active` so an in-flight `PlaybackUpdated { is_playing: true }` from an
/// old non-active device (e.g. awaiting pause ack after `ClaimActive`) never snaps Web back
/// into Remote Control Mode.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn should_auto_enter_remote_on_playback_update(
    controlled_device_id: Option<&str>,
    local_device_id: &str,
    dev: &ConnectDevice,
    snapshot: &PlaybackSnapshot,
    local_is_active: bool,
    suppressed_auto_remote_id: Option<&str>,
) -> bool {
    controlled_device_id.is_none()
        && dev.is_active
        && dev.device_id != local_device_id
        && snapshot.is_playing
        && !local_is_active
        && suppressed_auto_remote_id != Some(dev.device_id.as_str())
}

/// Builds the `PlaybackSnapshot` to transmit for `ConnectUiAction::TransferTo`.
///
/// When transferring while in Remote Control Mode (`controlled_source_id == Some(source_id)`),
/// sources the snapshot from the controlled remote device's latest full snapshot (preserving up
/// to 500 `queue_song_ids`, `queue_window_start`, and `queue_tracks_offset`) with interpolated
/// `position_ms` and refreshed timestamps instead of rebuilding a truncated 100-track window
/// from the mirrored `PlayerState`.
pub fn build_transfer_snapshot(
    controlled_source_id: Option<&str>,
    devices: &[ConnectDevice],
    fallback_state: &PlayerState,
    fallback_pos_secs: f64,
    fallback_dur_secs: f64,
    now_ms: i64,
) -> PlaybackSnapshot {
    if let Some(source_id) = controlled_source_id {
        if let Some(mut snap) = devices
            .iter()
            .find(|d| d.device_id == source_id)
            .and_then(|d| d.snapshot.clone())
        {
            snap.position_ms = snap.interpolated_position_ms(now_ms);
            snap.updated_at_ms = now_ms;
            snap.updated_at_unix = now_ms / 1000;
            return snap;
        }
    }
    build_connect_snapshot_from_parts(fallback_state, fallback_pos_secs, fallback_dur_secs, now_ms)
}

/// Builds a mirrored UI `(PlayerState, position_secs, duration_secs, queue_window_offset)`
/// from a remote `ConnectDevice` and its latest `PlaybackSnapshot`.
pub fn build_mirrored_player_state(
    dev: &ConnectDevice,
    active_device_name: Option<String>,
    now_ms: i64,
) -> (PlayerState, f64, f64, usize) {
    let mut state = PlayerState::default();
    state.active_device_name = active_device_name;
    state.remote_device_id = Some(dev.device_id.clone());
    state.remote_device_name = Some(dev.name.clone());
    state.remote_device_platform = Some(dev.platform);

    let Some(ref snap) = dev.snapshot else {
        return (state, 0.0, 0.0, 0);
    };

    let window_offset = resolve_remote_queue_window_offset(snap);
    let active_song_id = snap.song_id.as_deref().filter(|s| !s.is_empty());

    let mut queue: Vec<PlayerTrack> = snap
        .queue_tracks
        .iter()
        .map(|item| {
            let is_disc = snap.is_pending_discovery
                && active_song_id.is_some_and(|sid| sid == item.song_id);
            connect_queue_item_to_player_track(item, is_disc)
        })
        .collect();

    let mut queue_index: Option<usize> = None;
    let current_track: Option<PlayerTrack> = if !queue.is_empty() {
        let preferred_row = if snap.queue_tracks_offset > 0 || snap.queue_window_start > 0 {
            snap.active_queue_track_row()
        } else {
            snap.true_queue_index()
                .checked_sub(window_offset)
                .filter(|&i| i < queue.len())
        };
        let local_idx = preferred_row
            .filter(|&i| active_song_id.is_none_or(|sid| queue[i].id == sid))
            .or_else(|| {
                active_song_id.and_then(|sid| queue.iter().position(|t| t.id == sid))
            })
            .or(preferred_row)
            .unwrap_or(0);
        queue_index = Some(local_idx);
        let mut cur = queue[local_idx].clone();
        if let Some(ref t) = snap.title {
            if !t.trim().is_empty() {
                cur.title = t.clone();
            }
        }
        if let Some(ref a) = snap.artist {
            if !a.trim().is_empty() {
                cur.artist = a.clone();
            }
        }
        if snap.is_pending_discovery {
            cur.is_discovery = true;
        }
        if snap.duration_ms > 0 {
            cur.duration_secs = Some((snap.duration_ms / 1000) as u32);
        }
        queue[local_idx] = cur.clone();
        Some(cur)
    } else if let Some(sid) = active_song_id {
        let cover_id = snap
            .cover_art_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(sid);
        let pt = PlayerTrack {
            id: sid.to_string(),
            title: snap
                .title
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| "Now Playing".to_string()),
            artist: snap
                .artist
                .clone()
                .filter(|a| !a.trim().is_empty())
                .unwrap_or_else(|| "Unknown Artist".to_string()),
            album: snap.album.clone().filter(|a| !a.trim().is_empty()),
            cover_art_url: Some(web_cover_art_url(cover_id, 256)),
            cover_art_id: snap
                .cover_art_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| Some(sid.to_string())),
            duration_secs: (snap.duration_ms > 0).then_some((snap.duration_ms / 1000) as u32),
            is_discovery: snap.is_pending_discovery,
            ..Default::default()
        };
        queue.push(pt.clone());
        queue_index = Some(0);
        Some(pt)
    } else {
        None
    };

    state.status = if snap.is_playing {
        PlaybackStatus::Playing
    } else if current_track.is_some() {
        PlaybackStatus::Paused
    } else {
        PlaybackStatus::Idle
    };
    state.current_track = current_track;
    state.queue = queue;
    state.queue_index = queue_index;
    state.volume = sanitize_volume(snap.volume);
    state.muted = snap.muted;
    state.shuffle = snap.shuffle;
    state.repeat = connect_repeat_to_ui(snap.repeat_mode);
    state.endless = snap.endless;

    let pos_secs = (snap.interpolated_position_ms(now_ms) as f64) / 1000.0;
    let dur_secs = (snap.duration_ms as f64) / 1000.0;

    (state, pos_secs, dur_secs, window_offset)
}

#[cfg(feature = "web")]
const SESSION_TIMEUPDATE_SAVE_INTERVAL_MS: f64 = 2_000.0;

fn default_pref_volume() -> f32 {
    1.0
}

fn default_pref_repeat() -> String {
    "off".to_string()
}

fn default_pref_replay_gain_mode() -> String {
    ReplayGainMode::default().as_str().to_string()
}

fn default_pref_replay_gain_preamp_db() -> f32 {
    0.0
}

/// Returns `true` when `url` is guaranteed to be same-origin with `page_origin`,
/// meaning Web Audio API `MediaElementAudioSourceNode` can process the stream without
/// CORS tainting or silent output.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn is_same_origin_stream_url(url: &str, page_origin: Option<&str>) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        return true;
    }
    let Some(origin) = page_origin.map(str::trim).filter(|o| !o.is_empty()) else {
        return false;
    };
    let Some(scheme_end) = trimmed.find("://") else {
        return false;
    };
    let rest = &trimmed[scheme_end + 3..];
    let authority_end = rest
        .find(['/', '?', '#'])
        .map(|i| scheme_end + 3 + i)
        .unwrap_or(trimmed.len());
    let url_origin = &trimmed[..authority_end];
    url_origin.eq_ignore_ascii_case(origin.trim_end_matches('/'))
}

/// Computes `(replay_gain_linear, effective_gain)` for the Web player from `PlayerState`.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn compute_web_effective_gain(state: &PlayerState) -> (f32, f32) {
    let rg_linear = compute_replay_gain_linear(
        state
            .current_track
            .as_ref()
            .and_then(|t| t.replay_gain.as_ref()),
        state.replay_gain_mode,
        state.replay_gain_preamp_db,
        state.is_album_context(),
        true,
    );
    let user_vol = sanitize_volume(state.volume);
    let effective = if state.muted {
        0.0
    } else {
        (user_vol * rg_linear).clamp(0.0, shared::replaygain::MAX_LINEAR_GAIN)
    };
    (rg_linear, effective)
}

#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn repeat_mode_to_storage_str(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "off",
        RepeatMode::All => "all",
        RepeatMode::One => "one",
    }
}

pub fn repeat_mode_from_storage_str(raw: &str) -> RepeatMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => RepeatMode::All,
        "one" => RepeatMode::One,
        _ => RepeatMode::Off,
    }
}

fn sanitize_volume(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn sanitize_position(pos: f64, dur: f64) -> f64 {
    if !pos.is_finite() || pos < 0.0 {
        return 0.0;
    }
    if dur.is_finite() && dur > 0.0 {
        pos.clamp(0.0, dur)
    } else {
        pos
    }
}

/// Persistent web player preferences stored in `localStorage` (`soulbeet.web_player.prefs.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedWebPrefs {
    #[serde(default = "default_pref_volume")]
    pub volume: f32,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default = "default_pref_repeat")]
    pub repeat: String,
    #[serde(default = "default_pref_replay_gain_mode")]
    pub replay_gain_mode: String,
    #[serde(default = "default_pref_replay_gain_preamp_db")]
    pub replay_gain_preamp_db: f32,
}

impl Default for PersistedWebPrefs {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            shuffle: false,
            repeat: "off".to_string(),
            replay_gain_mode: default_pref_replay_gain_mode(),
            replay_gain_preamp_db: 0.0,
        }
    }
}

impl PersistedWebPrefs {
    #[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
    pub fn from_state(state: &PlayerState) -> Self {
        Self {
            volume: sanitize_volume(state.volume),
            muted: state.muted,
            shuffle: state.shuffle,
            repeat: repeat_mode_to_storage_str(state.repeat).to_string(),
            replay_gain_mode: state.replay_gain_mode.as_str().to_string(),
            replay_gain_preamp_db: sanitize_preamp_db(state.replay_gain_preamp_db),
        }
    }

    pub fn sanitized_volume(&self) -> f32 {
        sanitize_volume(self.volume)
    }

    pub fn repeat_mode(&self) -> RepeatMode {
        repeat_mode_from_storage_str(&self.repeat)
    }

    pub fn replay_gain_mode(&self) -> ReplayGainMode {
        ReplayGainMode::from_str_lossy(&self.replay_gain_mode)
    }

    pub fn sanitized_replay_gain_preamp_db(&self) -> f32 {
        sanitize_preamp_db(self.replay_gain_preamp_db)
    }
}

/// Compact serializable track representation for `sessionStorage` reload persistence.
/// Omits ephemeral or credentialed URLs and re-derives `cover_art_url` from `cover_art_id`
/// (or `id`) on restore so artwork loads reliably after reload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedPlayerTrack {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    #[serde(default)]
    pub duration_secs: Option<u32>,
    #[serde(default)]
    pub is_discovery: bool,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
    #[serde(default)]
    pub days_remaining: Option<u32>,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub rating: u8,
    #[serde(default)]
    pub codec_badge: Option<String>,
    #[serde(default)]
    pub is_offline_cached: bool,
    #[serde(default)]
    pub reason_label: Option<String>,
    #[serde(default)]
    pub replay_gain: Option<ReplayGainInfo>,
    #[serde(default)]
    pub origin: QueueItemOrigin,
}

impl From<&PlayerTrack> for PersistedPlayerTrack {
    fn from(t: &PlayerTrack) -> Self {
        Self {
            id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            cover_art_id: t.cover_art_id.clone(),
            duration_secs: t.duration_secs,
            is_discovery: t.is_discovery,
            discovery_track_id: t.discovery_track_id.clone(),
            days_remaining: t.days_remaining,
            starred: t.starred,
            rating: t.rating.min(5),
            codec_badge: t.codec_badge.clone(),
            is_offline_cached: t.is_offline_cached,
            reason_label: t.reason_label.clone(),
            replay_gain: t.replay_gain,
            origin: t.origin,
        }
    }
}

impl PersistedPlayerTrack {
    pub fn into_player_track(self) -> PlayerTrack {
        let cover_art_url = self
            .cover_art_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.id.trim().is_empty()).then_some(self.id.as_str()))
            .map(|cid| web_cover_art_url(cid, 256));
        PlayerTrack {
            id: self.id,
            title: self.title,
            artist: self.artist,
            album: self.album,
            cover_art_url,
            cover_art_id: self.cover_art_id,
            duration_secs: self.duration_secs,
            is_discovery: self.is_discovery,
            discovery_track_id: self.discovery_track_id,
            days_remaining: self.days_remaining,
            starred: self.starred,
            rating: self.rating.min(5),
            codec_badge: self.codec_badge,
            is_offline_cached: self.is_offline_cached,
            reason_label: self.reason_label,
            replay_gain: self.replay_gain.and_then(ReplayGainInfo::sanitized),
            origin: self.origin,
        }
    }
}

/// Per-tab playback session persisted in `sessionStorage` (`soulbeet.web_player.session.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedWebSession {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub queue: Vec<PersistedPlayerTrack>,
    #[serde(default)]
    pub queue_index: Option<usize>,
    #[serde(default)]
    pub position_secs: f64,
    #[serde(default)]
    pub was_playing: bool,
    #[serde(default)]
    pub saved_at_ms: i64,
}

/// Returns `true` only when `session.user_id` is non-empty and matches `current_user_id`.
pub fn persisted_session_matches_user(
    session: &PersistedWebSession,
    current_user_id: Option<&str>,
) -> bool {
    let Some(uid) = current_user_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    !session.user_id.trim().is_empty() && session.user_id == uid
}

/// Pending reload restore awaiting OpenSubsonic credentials from `GET /api/client/bootstrap`.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingRestore {
    pub track_id: String,
    pub position_secs: f64,
    pub autoplay: bool,
}

/// Takes and clears any queued reload-restore payload, dropping the `RefCell`
/// borrow before the caller runs (prevents Rust 2021 `if let` temporary
/// lifetime panics when downstream code re-borrows `pending_restore`).
#[cfg(any(feature = "web", test))]
fn take_pending_restore(
    cell: &std::cell::RefCell<Option<PendingRestore>>,
) -> Option<PendingRestore> {
    cell.borrow_mut().take()
}

/// Returns `true` when another Soulbeet Connect device (not this browser tab) is currently
/// the active playback device, preventing reload persistence from saving `was_playing = true`.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn is_remote_connect_device_active(
    devices: &[ConnectDevice],
    local_device_id: &str,
) -> bool {
    if local_device_id.is_empty() {
        return false;
    }
    devices
        .iter()
        .any(|d| d.is_active && d.device_id != local_device_id)
}

/// Builds a serializable per-tab session snapshot from live player state.
/// Returns `None` when `user_id` is empty or the queue / current track is empty so storage is cleared.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub fn build_persisted_web_session(
    user_id: &str,
    state: &PlayerState,
    position_secs: f64,
    duration_secs: f64,
    remote_connect_active: bool,
    pending_restore_autoplay: bool,
    now_ms: i64,
) -> Option<PersistedWebSession> {
    let uid = user_id.trim();
    if uid.is_empty() || state.queue.is_empty() || state.current_track.is_none() {
        return None;
    }
    let queue_index = state
        .queue_index
        .filter(|&i| i < state.queue.len())
        .or(Some(0));
    let was_playing = if remote_connect_active {
        false
    } else {
        state.status.is_active() || pending_restore_autoplay
    };
    Some(PersistedWebSession {
        user_id: uid.to_string(),
        queue: state.queue.iter().map(PersistedPlayerTrack::from).collect(),
        queue_index,
        position_secs: sanitize_position(position_secs, duration_secs),
        was_playing,
        saved_at_ms: now_ms,
    })
}

/// Hydrates initial `(PlayerState, position_secs, duration_secs, Option<PendingRestore>)`
/// synchronously from persisted preferences and per-tab session before Connect pushes its
/// initial snapshot. Rejects sessions whose `user_id` is empty or does not match `current_user_id`.
pub fn hydrate_initial_player_state(
    prefs: Option<PersistedWebPrefs>,
    session: Option<PersistedWebSession>,
    current_user_id: Option<&str>,
) -> (PlayerState, f64, f64, Option<PendingRestore>) {
    let mut state = PlayerState::default();
    if let Some(p) = prefs {
        state.volume = p.sanitized_volume();
        state.muted = p.muted;
        state.shuffle = p.shuffle;
        state.repeat = p.repeat_mode();
        state.replay_gain_mode = p.replay_gain_mode();
        state.replay_gain_preamp_db = p.sanitized_replay_gain_preamp_db();
    }

    let Some(sess) = session
        .filter(|s| persisted_session_matches_user(s, current_user_id) && !s.queue.is_empty())
    else {
        return (state, 0.0, 0.0, None);
    };

    let tracks: Vec<PlayerTrack> = sess
        .queue
        .into_iter()
        .map(PersistedPlayerTrack::into_player_track)
        .collect();
    let idx = sess
        .queue_index
        .filter(|&i| i < tracks.len())
        .unwrap_or(0);
    let current = tracks[idx].clone();
    let dur = current.duration_secs.map(f64::from).unwrap_or(0.0);
    let pos = sanitize_position(sess.position_secs, dur);
    let has_playable_id = !current.id.trim().is_empty();
    let wants_autoplay = sess.was_playing && has_playable_id;
    let initial_status = if wants_autoplay {
        PlaybackStatus::Loading
    } else {
        PlaybackStatus::Paused
    };

    state.hydrate_restored_session(tracks, idx, initial_status);

    let pending_restore = has_playable_id.then_some(PendingRestore {
        track_id: current.id,
        position_secs: pos,
        autoplay: wants_autoplay,
    });

    (state, pos, dur, pending_restore)
}

fn load_web_prefs() -> Option<PersistedWebPrefs> {
    #[cfg(feature = "web")]
    {
        let raw = web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(WEB_PLAYER_PREFS_STORAGE_KEY).ok().flatten())?;
        serde_json::from_str::<PersistedWebPrefs>(&raw).ok()
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

#[cfg(feature = "web")]
fn save_web_prefs(state: &PlayerState) {
    let prefs = PersistedWebPrefs::from_state(state);
    save_persisted_web_prefs(&prefs);
}

#[cfg(feature = "web")]
fn save_persisted_web_prefs(prefs: &PersistedWebPrefs) {
    if let (Some(storage), Ok(json)) = (
        web_sys::window().and_then(|w| w.local_storage().ok().flatten()),
        serde_json::to_string(prefs),
    ) {
        let _ = storage.set_item(WEB_PLAYER_PREFS_STORAGE_KEY, &json);
    }
}

/// Persists only ReplayGain preferences without clobbering local volume/mute/shuffle/repeat
/// when the tab is currently mirroring a remote Soulbeet Connect device.
#[cfg(feature = "web")]
fn save_web_replay_gain_prefs(
    mode: ReplayGainMode,
    preamp_db: f32,
    local_backup_state: Option<&PlayerState>,
) {
    let sanitized_preamp = sanitize_preamp_db(preamp_db);
    let mut prefs = match local_backup_state {
        Some(local_st) => PersistedWebPrefs::from_state(local_st),
        None => load_web_prefs().unwrap_or_default(),
    };
    prefs.replay_gain_mode = mode.as_str().to_string();
    prefs.replay_gain_preamp_db = sanitized_preamp;
    save_persisted_web_prefs(&prefs);
}

fn load_web_session() -> Option<PersistedWebSession> {
    #[cfg(feature = "web")]
    {
        let raw = web_sys::window()
            .and_then(|w| w.session_storage().ok().flatten())
            .and_then(|s| s.get_item(WEB_PLAYER_SESSION_STORAGE_KEY).ok().flatten())?;
        serde_json::from_str::<PersistedWebSession>(&raw).ok()
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

#[cfg(feature = "web")]
fn save_web_session(session: Option<&PersistedWebSession>) {
    let Some(storage) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) else {
        return;
    };
    match session {
        Some(sess) => {
            if let Ok(json) = serde_json::to_string(sess) {
                let _ = storage.set_item(WEB_PLAYER_SESSION_STORAGE_KEY, &json);
            }
        }
        None => {
            let _ = storage.remove_item(WEB_PLAYER_SESSION_STORAGE_KEY);
        }
    }
}

/// Clears the persisted per-tab web playback session from `sessionStorage`.
/// Called on logout or session expiry so another user signing into the same tab
/// never inherits the previous user's queue.
pub fn clear_persisted_web_session() {
    #[cfg(feature = "web")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) {
            let _ = storage.remove_item(WEB_PLAYER_SESSION_STORAGE_KEY);
        }
    }
}

/// Persists the current player session with `was_playing = false` (used when handing off
/// playback to another Soulbeet Connect device so reloading will not duplicate local audio).
pub fn persist_web_session_paused(player: PlayerContext, user_id: Option<&str>) {
    #[cfg(feature = "web")]
    {
        let state = player.state_signal().peek().clone();
        let pos = *player.position_signal().peek();
        let dur = *player.duration_signal().peek();
        let now_ms = js_sys::Date::now() as i64;
        let built = build_persisted_web_session(
            user_id.unwrap_or_default(),
            &state,
            pos,
            dur,
            true,
            false,
            now_ms,
        );
        save_web_session(built.as_ref());
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = (player, user_id);
    }
}

/// Reactive per-session star/rating/discovery overrides synced across visible track rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrackCurationOverride {
    pub starred: Option<bool>,
    pub rating: Option<u8>,
    pub is_discovery: Option<bool>,
}

/// Shared reactive Studio state & actions provided to every view inside the authenticated shell.
#[derive(Clone, Copy)]
pub struct WebStudioContext {
    pub bootstrap: Signal<Option<ClientBootstrap>>,
    pub bootstrap_loaded: Signal<bool>,
    pub browse_loaded: Signal<bool>,
    pub triage_loaded: Signal<bool>,
    pub mixes_loaded: Signal<bool>,
    pub culture_loaded: Signal<bool>,
    pub upgrades_loaded: Signal<bool>,
    pub downloads_loaded: Signal<bool>,
    pub connect_devices: Signal<Vec<ConnectDevice>>,
    pub connect_status: Signal<ConnectHubStatus>,
    pub local_device_id: Signal<String>,
    pub local_device_name: Signal<String>,
    pub controlled_device_id: Signal<Option<String>>,
    pub connect_outbound: Signal<Option<UnboundedSender<ConnectClientMessage>>>,
    pub connect_ui_action: Signal<Option<Callback<ConnectUiAction>>>,
    pub downloads: Signal<HashMap<String, DownloadProgress>>,
    pub downloads_drawer_open: Signal<bool>,
    pub downloads_toggle_ref: Signal<Option<Rc<MountedData>>>,
    pub outdated: Signal<bool>,
    pub acquire_states: Signal<HashMap<String, AcquireTrackState>>,
    pub manual_choice_modal: Signal<Option<ManualChoiceModalState>>,
    pub pending_drops: Signal<PendingDropQueue>,
    pub in_flight_triage: Signal<HashSet<String>>,
    pub optimistic_kept: Signal<HashSet<String>>,
    pub guard_modal: Signal<Option<GuardModalState>>,
    pub guard_modal_loading: Signal<Option<PlayerTrack>>,
    pub album_guard_modal: Signal<Option<AlbumGuardModalState>>,
    pub album_guard_modal_loading: Signal<Option<AlbumGuardLoading>>,
    pub deleted_song_ids: Signal<Vec<String>>,
    pub deleted_album_ids: Signal<Vec<String>>,
    pub playlist_modal: Signal<Option<PlaylistModalState>>,
    pub dropped_queue_backup: Signal<Option<(String, usize, PlayerTrack)>>,
    pub share_modal: Signal<Option<ShareModalTarget>>,
    pub inspected_track: Signal<Option<PlayerTrack>>,
    pub drawer_tab: Signal<Option<DrawerTab>>,
    pub cmdk_open: Signal<bool>,
    pub toast_notice: Signal<Option<String>>,
    pub toast_gen: Signal<u64>,
    pub playlists: Signal<Vec<SubsonicPlaylistSummary>>,
    pub playlists_refresh_tick: Signal<u64>,
    pub selected_playlist_id: Signal<Option<String>>,
    pub recent_albums: Signal<Vec<SubsonicAlbumSummary>>,
    pub starred_tracks: Signal<Vec<PlayerTrack>>,
    pub triage_tracks: Signal<Vec<DiscoveryTrack>>,
    /// Derived O(1) lookup of pending discovery `song_id -> (discovery_track_id, days_remaining)`
    /// so playback and scrobble suppression work even when Navidrome `ReportRealPath` is disabled.
    pub pending_discovery_songs: Signal<HashMap<String, (String, Option<u32>)>>,
    pub discovery_lifetimes: Signal<HashMap<String, u32>>,
    pub contextual_mixes: Signal<Vec<ContextualMixSummary>>,
    pub contextual_mixes_gen: Signal<u64>,
    pub contextual_mixes_refresh_tick: Signal<u64>,
    pub mix_refresh_tick: Signal<u64>,
    pub committed_drops: Signal<Vec<(u64, String, Option<String>)>>,
    pub culture_profile: Signal<UserCultureProfile>,
    pub curation_overrides: Signal<HashMap<String, TrackCurationOverride>>,
    pub lyrics: Signal<Vec<TrackLyrics>>,
    pub lyrics_song_id: Signal<Option<String>>,
    pub lyrics_loading: Signal<bool>,
    pub lyrics_fetched: Signal<bool>,
    pub lyrics_req_id: Signal<u64>,
    pub lyrics_error: Signal<Option<String>>,
    pub inspector_guard_preview: Signal<Option<DeleteGuardPreview>>,
    pub inspector_guard_loading: Signal<bool>,
    pub guard_preview_req_id: Signal<u64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub transfer_gen: Signal<u64>,
    pub search_query_override: Signal<Option<String>>,
    pub archival_upgrades: Signal<Vec<ArchivalUpgradeJob>>,
    pub library_import_event: Signal<Option<shared::library_import::LibraryImportEvent>>,
    pub live_weather_location: Signal<bool>,
    pub ws_connected: Signal<bool>,
    pub server_epoch: Signal<Option<String>>,
    pub applied_revisions: Signal<DomainRevisions>,
    pub dirty_domains: Signal<HashSet<StateDomain>>,
    pub library_rev: Signal<u64>,
    pub playlists_rev: Signal<u64>,
    pub mixes_rev: Signal<u64>,
    #[allow(dead_code)]
    pub discovery_rev: Signal<u64>,
    #[allow(dead_code)]
    pub curation_rev: Signal<u64>,
    #[allow(dead_code)]
    pub settings_rev: Signal<u64>,
    pub discovery_progress: Signal<Option<DiscoveryProgress>>,
    pub mixes_valid_until_unix_ms: Signal<Option<i64>>,
    pub mixes_last_local_clock: Signal<Option<(u8, u8)>>,
    pub session_gen: Signal<u64>,
    pub settings: Option<ui::Settings>,
}

pub fn use_studio() -> WebStudioContext {
    use_context::<WebStudioContext>()
}

/// Returns `true` when a `DiscoveryTrack` belongs to a seasonal pack (which uses a
/// seasonal window rather than a per-track rolling expiry countdown).
pub(crate) fn is_seasonal_discovery_track(dt: &DiscoveryTrack) -> bool {
    dt.pack_slug
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || dt.profile.starts_with("Seasonal:")
}

/// Computes remaining days for a `DiscoveryTrack`, returning `None` for seasonal pack
/// tracks and delegating to `discovery_days_remaining` for rolling discovery profiles.
pub(crate) fn discovery_track_days_remaining(
    dt: &DiscoveryTrack,
    lifetimes: &HashMap<String, u32>,
) -> Option<u32> {
    if is_seasonal_discovery_track(dt) {
        return None;
    }
    let lifetime = lifetimes.get(&dt.profile).copied().unwrap_or(14);
    discovery_days_remaining(&dt.created_at, lifetime)
}

/// Returns `true` when `track` is optimistically hidden by the 5s pending-drop queue
/// (matching either its `song_id` or its `discovery_track_id`), using the same key
/// matching semantics as `visible_triage_tracks`.
pub(crate) fn is_player_track_hidden_by_pending_drop(
    pending: &PendingDropQueue,
    track: &PlayerTrack,
) -> bool {
    (!track.id.is_empty() && pending.is_hidden(&track.id))
        || track
            .discovery_track_id
            .as_deref()
            .filter(|d| !d.is_empty())
            .is_some_and(|did| pending.is_hidden(did))
}

impl WebStudioContext {
    pub fn navidrome_info(&self) -> Option<NavidromeSessionInfo> {
        self.bootstrap
            .read()
            .as_ref()
            .and_then(|b| b.navidrome.clone())
    }

    pub fn open_share_modal(&mut self, target: ShareModalTarget) {
        self.share_modal.set(Some(target));
    }

    pub fn open_share_track(&mut self, track: &PlayerTrack) {
        if track.id.is_empty() || track.is_discovery {
            return;
        }
        self.open_share_modal(ShareModalTarget::Track {
            song_id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
        });
    }

    pub fn set_live_weather_location(&self, enabled: bool) {
        let mut sig = self.live_weather_location;
        sig.set(enabled);
        #[cfg(target_arch = "wasm32")]
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            if enabled {
                let _ = storage.set_item(LIVE_WEATHER_LOCATION_KEY, "1");
            } else {
                let _ = storage.remove_item(LIVE_WEATHER_LOCATION_KEY);
            }
        }
    }

    pub fn next_contextual_mixes_gen(&self) -> u64 {
        let mut gen_sig = self.contextual_mixes_gen;
        let next = (*gen_sig.peek()).wrapping_add(1);
        gen_sig.set(next);
        next
    }

    pub fn apply_contextual_mixes_if_current(
        &self,
        gen: u64,
        mixes: Vec<ContextualMixSummary>,
    ) -> bool {
        if *self.contextual_mixes_gen.peek() != gen {
            return false;
        }
        let valid_until = mixes.iter().filter_map(|m| m.valid_until_unix_ms).min();
        if *self.mixes_valid_until_unix_ms.peek() != valid_until {
            let mut valid_sig = self.mixes_valid_until_unix_ms;
            valid_sig.set(valid_until);
        }
        if let (Some(h), Some(wd)) = (local_browser_hour(), local_browser_weekday()) {
            let next_clock = Some((h, wd));
            if *self.mixes_last_local_clock.peek() != next_clock {
                let mut clock_sig = self.mixes_last_local_clock;
                clock_sig.set(next_clock);
            }
        }
        let changed =
            !shared::recommendation::same_display_mixes(&self.contextual_mixes.peek(), &mixes);
        if changed {
            let mut sig = self.contextual_mixes;
            sig.set(mixes);
        }
        if !*self.mixes_loaded.peek() {
            let mut loaded = self.mixes_loaded;
            loaded.set(true);
        }
        if changed {
            let mut this = *self;
            this.reclassify_playlists();
        }
        true
    }

    /// Resets per-slice loading flags and clears user-scoped session data on sign-out
    /// or user switch so stale data never leaks across accounts.
    pub fn reset_session_slices(&mut self) {
        self.bootstrap.set(None);
        self.bootstrap_loaded.set(false);
        self.browse_loaded.set(false);
        self.triage_loaded.set(false);
        self.mixes_loaded.set(false);
        self.culture_loaded.set(false);
        self.upgrades_loaded.set(false);
        self.downloads_loaded.set(false);
        self.playlists.set(Vec::new());
        self.recent_albums.set(Vec::new());
        self.starred_tracks.set(Vec::new());
        self.triage_tracks.set(Vec::new());
        self.pending_discovery_songs.set(HashMap::new());
        self.discovery_lifetimes.set(HashMap::new());
        self.contextual_mixes.set(Vec::new());
        self.culture_profile.set(UserCultureProfile::default());
        self.curation_overrides.write().clear();
        self.archival_upgrades.set(Vec::new());
        self.controlled_device_id.set(None);
        self.downloads.write().clear();
        self.server_epoch.set(None);
        self.applied_revisions.set(DomainRevisions::default());
        self.dirty_domains.write().clear();
        self.discovery_progress.set(None);
        self.mixes_valid_until_unix_ms.set(None);
        self.mixes_last_local_clock.set(None);
        let next_session = self.session_gen.peek().wrapping_add(1);
        self.session_gen.set(next_session);
    }

    /// Applies an authoritative cross-device `CurationPatch` immediately in-memory without
    /// interrupting, seeking, or resetting active playback. When `patch.dropped == Some(true)`,
    /// removes all non-current/upcoming occurrences of `patch.song_id` from the queue so
    /// playback never advances into a remotely dropped track. Returns `true` if any upcoming
    /// queue entries were removed.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub fn apply_remote_curation_patch(
        &mut self,
        mut player_state: Signal<PlayerState>,
        patch: &CurationPatch,
    ) -> bool {
        let song_id = patch.song_id.trim();
        if song_id.is_empty() {
            return false;
        }
        let is_discovery = if patch.kept == Some(true) || patch.dropped == Some(true) {
            Some(false)
        } else {
            None
        };
        self.record_curation_override_with_discovery(
            song_id,
            patch.starred,
            patch.rating,
            is_discovery,
        );

        let mut removed_upcoming = false;
        // Patch active playback metadata badges in-place (audio-safe: never touch active audio).
        // When remotely dropped, also purge all non-current/upcoming occurrences from the queue.
        {
            let needs_player_patch = {
                let st = player_state.peek();
                let cur_match = st
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == song_id);
                let queue_match = st.queue.iter().any(|t| {
                    t.id == song_id || t.discovery_track_id.as_deref() == Some(song_id)
                });
                cur_match || queue_match
            };
            if needs_player_patch {
                let mut st = player_state.write();
                let patch_track = |t: &mut PlayerTrack| {
                    if t.id != song_id {
                        return;
                    }
                    if let Some(s) = patch.starred {
                        t.starred = s;
                    }
                    if let Some(r) = patch.rating {
                        t.rating = r.min(5);
                    }
                    if is_discovery == Some(false) {
                        t.is_discovery = false;
                        t.discovery_track_id = None;
                        t.days_remaining = None;
                    }
                };
                if let Some(ref mut cur) = st.current_track {
                    patch_track(cur);
                }
                for item in st.queue.iter_mut() {
                    patch_track(item);
                }
                if patch.dropped == Some(true) {
                    let mut dummy_pos = 0.0;
                    let mut dummy_dur = 0.0;
                    removed_upcoming = st.remove_upcoming_track_from_queue(
                        song_id,
                        &mut dummy_pos,
                        &mut dummy_dur,
                    );
                }
            }
        }

        // Prune immediately from starred list if unstarred or dropped.
        if (patch.starred == Some(false) || patch.dropped == Some(true))
            && self.starred_tracks.peek().iter().any(|t| t.id == song_id)
        {
            self.starred_tracks.write().retain(|t| t.id != song_id);
        }

        // Prune immediately from pending discovery triage if kept or dropped.
        if patch.kept == Some(true) || patch.dropped == Some(true) {
            if self.pending_discovery_songs.peek().contains_key(song_id) {
                self.pending_discovery_songs.write().remove(song_id);
            }
            if self
                .triage_tracks
                .peek()
                .iter()
                .any(|t| t.song_id.as_deref() == Some(song_id))
            {
                self.triage_tracks
                    .write()
                    .retain(|t| t.song_id.as_deref() != Some(song_id));
            }
        }

        if patch.dropped == Some(true)
            && !self.deleted_song_ids.peek().iter().any(|id| id == song_id)
        {
            self.deleted_song_ids.write().push(song_id.to_string());
        }
        removed_upcoming
    }

    pub fn has_active_acquisitions(&self) -> bool {
        self.acquire_states
            .read()
            .values()
            .any(|s| s.badge.is_in_flight())
    }

    pub fn active_transfers_count(&self) -> usize {
        let dl_count = self
            .downloads
            .read()
            .values()
            .filter(|d| d.in_flight())
            .count();
        let acq_count = self
            .acquire_states
            .read()
            .values()
            .filter(|s| s.badge.is_in_flight())
            .count();
        dl_count + acq_count
    }

    /// Count of Acquire & Play requests currently awaiting user action
    /// (`NeedsManualChoice` or `Failed`).
    pub fn acquire_needs_attention_count(&self) -> usize {
        count_acquire_needs_attention(self.acquire_states.read().values())
    }

    /// Count of grouped downloads and Acquire & Play requests currently awaiting user
    /// action (`ImportSkipped` excluding `AlreadyInLibrary`, `Failed`, `NeedsManualChoice`,
    /// or failed Acquire & Play requests).
    pub fn needs_attention_count(&self) -> usize {
        let dl_count = ui::downloads_needs_attention_count(&self.downloads.read());
        dl_count + self.acquire_needs_attention_count()
    }

    /// Pending rolling discovery tracks for core Triage surfaces, excluding seasonal pack tracks
    /// (which are managed via their seasonal playlist and calendar auto-expiry) as well as any
    /// items optimistically hidden in the 5s Undo queue or optimistically kept while awaiting
    /// server confirmation.
    pub fn visible_triage_tracks(&self) -> Vec<DiscoveryTrack> {
        let pending = self.pending_drops.read();
        let kept = self.optimistic_kept.read();
        self.triage_tracks
            .read()
            .iter()
            .filter(|t| {
                !t.is_seasonal()
                    && !pending.is_hidden(&t.id)
                    && !kept.contains(&t.id)
                    && t.song_id
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .is_none_or(|sid| !pending.is_hidden(sid) && !kept.contains(sid))
            })
            .cloned()
            .collect()
    }

    /// Returns `true` when `song_id` belongs to a currently pending discovery track (not
    /// overridden to promoted/owned in this session), even when Navidrome `ReportRealPath` is off.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub fn is_pending_discovery_song(&self, song_id: &str) -> bool {
        if song_id.is_empty() {
            return false;
        }
        if let Some(Some(explicit)) = self
            .curation_overrides
            .peek()
            .get(song_id)
            .map(|ov| ov.is_discovery)
        {
            return explicit;
        }
        self.pending_discovery_songs.peek().contains_key(song_id)
    }

    /// Non-subscribing normalization for playback commands (`PlayTrack`, `PlayQueue`, etc.)
    /// so pending discovery tracks played from Playlists, Albums, or Search carry `is_discovery = true`
    /// even if Navidrome `ReportRealPath` is disabled.
    pub fn normalize_pending_discovery_track(&self, track: &mut PlayerTrack) {
        if track.id.is_empty() {
            return;
        }
        if let Some(ov) = self.curation_overrides.peek().get(&track.id).copied() {
            if let Some(is_disc) = ov.is_discovery {
                track.is_discovery = is_disc;
                if !is_disc {
                    track.discovery_track_id = None;
                    track.days_remaining = None;
                }
                return;
            }
        }
        if let Some((disc_id, days_rem)) = self.pending_discovery_songs.peek().get(&track.id) {
            track.is_discovery = true;
            if track.discovery_track_id.is_none() {
                track.discovery_track_id = Some(disc_id.clone());
            }
            track.days_remaining = *days_rem;
        }
    }

    /// Applies reactive star/rating/discovery overrides from this session onto a track before rendering.
    pub fn apply_curation_overrides(&self, track: &mut PlayerTrack) {
        if track.id.is_empty() {
            return;
        }
        let mut explicit_is_discovery = None;
        if let Some(ov) = self.curation_overrides.read().get(&track.id).copied() {
            if let Some(s) = ov.starred {
                track.starred = s;
            }
            if let Some(r) = ov.rating {
                track.rating = r.min(5);
            }
            if let Some(is_disc) = ov.is_discovery {
                explicit_is_discovery = Some(is_disc);
                track.is_discovery = is_disc;
                if !is_disc {
                    track.discovery_track_id = None;
                    track.days_remaining = None;
                }
            }
        }
        if explicit_is_discovery.is_none() {
            if let Some((disc_id, days_rem)) = self.pending_discovery_songs.read().get(&track.id) {
                track.is_discovery = true;
                if track.discovery_track_id.is_none() {
                    track.discovery_track_id = Some(disc_id.clone());
                }
                track.days_remaining = *days_rem;
            }
        }
    }

    fn record_curation_override(
        &mut self,
        song_id: &str,
        starred: Option<bool>,
        rating: Option<u8>,
    ) {
        self.record_curation_override_with_discovery(song_id, starred, rating, None);
    }

    fn record_curation_override_with_discovery(
        &mut self,
        song_id: &str,
        starred: Option<bool>,
        rating: Option<u8>,
        is_discovery: Option<bool>,
    ) {
        if song_id.is_empty() {
            return;
        }
        let mut map = self.curation_overrides.write();
        let entry = map.entry(song_id.to_string()).or_default();
        if let Some(s) = starred {
            entry.starred = Some(s);
        }
        if let Some(r) = rating {
            entry.rating = Some(r.min(5));
        }
        if let Some(disc) = is_discovery {
            entry.is_discovery = Some(disc);
        }
        drop(map);

        // Keep `inspected_track` synchronized immediately
        let mut inspected = self.inspected_track.write();
        if let Some(t) = inspected.as_mut() {
            if !t.id.is_empty() && t.id == song_id {
                if let Some(s) = starred {
                    t.starred = s;
                }
                if let Some(r) = rating {
                    t.rating = r.min(5);
                }
                if let Some(disc) = is_discovery {
                    t.is_discovery = disc;
                    if !disc {
                        t.days_remaining = None;
                    }
                }
            }
        }
    }

    fn finalize_inspected_promoted_discovery(
        &mut self,
        effective_id: &str,
        orig_song_id: &str,
        discovery_track_id: Option<&str>,
    ) {
        let mut inspected = self.inspected_track.write();
        if let Some(t) = inspected.as_mut() {
            let matches = (!effective_id.is_empty() && t.id == effective_id)
                || (!orig_song_id.is_empty() && t.id == orig_song_id)
                || discovery_track_id
                    .filter(|d| !d.is_empty())
                    .is_some_and(|did| t.discovery_track_id.as_deref() == Some(did));
            if matches {
                t.is_discovery = false;
                t.discovery_track_id = None;
                t.days_remaining = None;
            }
        }
    }

    fn set_triage_rating(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
        rating: u8,
    ) {
        let clamped = rating.min(5);
        let stored = (clamped > 0).then_some(clamped);
        let mut triage = self.triage_tracks.write();
        for dt in triage.iter_mut() {
            let match_song = !song_id.is_empty() && dt.song_id.as_deref() == Some(song_id);
            let match_disc = discovery_track_id
                .filter(|d| !d.is_empty())
                .is_some_and(|did| dt.id == did);
            if match_song || match_disc {
                dt.rating = stored;
            }
        }
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        let text = msg.into();
        let next_gen = self.toast_gen.peek().wrapping_add(1);
        self.toast_gen.set(next_gen);
        self.toast_notice.set(Some(text));
    }

    pub fn dismiss_toast(&mut self) {
        self.toast_notice.set(None);
    }

    pub fn dismiss_acquire_state(&mut self, key: &str) {
        self.acquire_states.write().remove(key);
    }

    pub fn open_create_playlist(
        &mut self,
        initial_name: impl Into<String>,
        initial_song_ids: Vec<String>,
    ) {
        self.playlist_modal.set(Some(PlaylistModalState::Create {
            initial_name: initial_name.into(),
            initial_song_ids,
        }));
    }

    pub fn open_edit_playlist(
        &mut self,
        playlist_id: String,
        initial_name: String,
        initial_comment: String,
        initial_public: bool,
    ) {
        self.playlist_modal.set(Some(PlaylistModalState::Edit {
            playlist_id,
            initial_name,
            initial_comment,
            initial_public,
        }));
    }

    pub fn open_add_to_playlist(
        &mut self,
        item_label: impl Into<String>,
        song_ids: Vec<String>,
    ) {
        let clean_ids: Vec<String> = song_ids
            .into_iter()
            .filter(|id| !id.trim().is_empty())
            .collect();
        if clean_ids.is_empty() {
            self.show_toast("This track is not in Navidrome yet.");
            return;
        }
        self.playlist_modal
            .set(Some(PlaylistModalState::AddTracks {
                item_label: item_label.into(),
                song_ids: clean_ids,
            }));
    }

    pub fn static_playlist_targets(&self) -> Vec<ui::PlaylistTargetOption> {
        self.playlists
            .read()
            .iter()
            .filter(|pl| !pl.is_smart && !pl.category.is_soulbeet_mix())
            .map(|pl| ui::PlaylistTargetOption {
                id: pl.id.clone(),
                name: pl.name.clone(),
                song_count: pl.song_count,
            })
            .collect()
    }

    /// Triggers a root-scoped playlist list refresh in `StudioShell` so navigating away
    /// immediately after a mutation never cancels the in-flight refresh.
    pub fn refresh_playlists(&mut self) {
        let next = self.playlists_refresh_tick.peek().wrapping_add(1);
        self.playlists_refresh_tick.set(next);
    }

    /// Triggers a root-scoped contextual mixes refresh in `StudioShell` so navigating away
    /// immediately after toggling settings never cancels the in-flight fetch.
    pub fn refresh_contextual_mixes(&mut self) {
        let next = self.contextual_mixes_refresh_tick.peek().wrapping_add(1);
        self.contextual_mixes_refresh_tick.set(next);
    }

    /// Records a committed drop so active mix detail views prune the dropped track
    /// immediately without flicker, silently refetch the mix (and auto-refilled tracks),
    /// and update root-scoped contextual mix summaries.
    pub fn notify_mix_drop_committed(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
    ) {
        let next = self.mix_refresh_tick.peek().wrapping_add(1);
        {
            let mut log = self.committed_drops.write();
            log.push((
                next,
                song_id.to_string(),
                discovery_track_id.map(str::to_string),
            ));
            if log.len() > 16 {
                let excess = log.len() - 16;
                log.drain(0..excess);
            }
        }
        self.mix_refresh_tick.set(next);
        self.refresh_contextual_mixes();
    }

    /// Resolves an artist name in Navidrome and opens `/artist/:id`, falling back to Search.
    pub fn navigate_to_artist(&mut self, nav: dioxus::router::Navigator, artist_name: String) {
        let trimmed = artist_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(info) = self.navidrome_info() else {
            self.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
            return;
        };
        let mut studio = *self;
        spawn(async move {
            if let Ok(hits) = crate::navidrome_web::search_navidrome(&info, &trimmed).await {
                if let Some(artist) = hits
                    .artists
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(&trimmed))
                    .or_else(|| hits.artists.first())
                {
                    nav.push(crate::Route::ArtistDetailPage {
                        id: artist.id.clone(),
                    });
                    return;
                }
            }
            studio.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
        });
    }

    /// Resolves an album name in Navidrome and opens `/album/:id`, falling back to Search.
    pub fn navigate_to_album(&mut self, nav: dioxus::router::Navigator, album_name: String) {
        let trimmed = album_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(info) = self.navidrome_info() else {
            self.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
            return;
        };
        let mut studio = *self;
        spawn(async move {
            if let Ok(hits) = crate::navidrome_web::search_navidrome(&info, &trimmed).await {
                if let Some(album) = hits
                    .albums
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(&trimmed))
                    .or_else(|| hits.albums.first())
                {
                    nav.push(crate::Route::AlbumDetailPage {
                        id: album.id.clone(),
                    });
                    return;
                }
            }
            studio.search_query_override.set(Some(trimmed));
            nav.push(crate::Route::SearchPage {});
        });
    }

    pub fn send_connect(&self, msg: ConnectClientMessage) {
        if let Some(tx) = self.connect_outbound.peek().as_ref() {
            let _ = tx.unbounded_send(msg);
        }
    }

    pub fn control_device(&self, target_id: Option<String>) {
        if let Some(cb) = *self.connect_ui_action.peek() {
            cb.call(ConnectUiAction::ControlDevice(target_id));
        }
    }

    pub fn claim_active_device(&self) {
        if let Some(cb) = *self.connect_ui_action.peek() {
            cb.call(ConnectUiAction::ClaimActive);
        }
    }

    pub fn transfer_to_device(&self, target_id: String) {
        if let Some(cb) = *self.connect_ui_action.peek() {
            cb.call(ConnectUiAction::TransferTo(target_id));
        }
    }

    pub fn rename_local_device(&mut self, name: String) {
        let trimmed: String = name.trim().chars().take(128).collect();
        if trimmed.is_empty() {
            return;
        }
        self.local_device_name.set(trimmed.clone());
        save_device_name(&trimmed);
        let local_id = self.local_device_id.peek().clone();
        {
            let mut list = self.connect_devices.write();
            if let Some(dev) = list.iter_mut().find(|d| d.device_id == local_id) {
                dev.name = trimmed.clone();
            }
        }
        self.send_connect(ConnectClientMessage::RenameDevice {
            name: trimmed.clone(),
        });
        self.show_toast(format!("Renamed device to {trimmed}"));
    }

    pub fn toggle_drawer(&mut self, tab: DrawerTab) {
        let current = *self.drawer_tab.peek();
        if current == Some(tab) {
            self.drawer_tab.set(None);
        } else {
            self.drawer_tab.set(Some(tab));
        }
    }

    pub fn inspect_track(&mut self, auth: Auth, mut track: PlayerTrack) {
        self.apply_curation_overrides(&mut track);
        let song_id = track.id.clone();
        self.inspected_track.set(Some(track));
        self.drawer_tab.set(Some(DrawerTab::Inspector));
        if !song_id.is_empty() {
            self.fetch_guard_preview(auth, song_id);
        }
    }

    pub fn track_from_discovery(&self, dt: &DiscoveryTrack) -> PlayerTrack {
        let days_remaining = discovery_track_days_remaining(dt, &self.discovery_lifetimes.read());
        let nav = self.navidrome_info();
        let song_id = dt.song_id.clone().unwrap_or_default();
        let cover_art_url = nav
            .as_ref()
            .filter(|_| !song_id.is_empty())
            .map(|_| web_cover_art_url(&song_id, 256));
        let reason_label = dt
            .reason
            .as_deref()
            .map(format_candidate_reason)
            .or_else(|| Some(format!("{} discovery", dt.profile)));
        let mut track = PlayerTrack {
            id: song_id.clone(),
            title: dt.title.clone(),
            artist: dt.artist.clone(),
            album: (!dt.album.is_empty()).then(|| dt.album.clone()),
            cover_art_url,
            cover_art_id: (!song_id.is_empty()).then_some(song_id),
            duration_secs: None,
            is_discovery: true,
            discovery_track_id: Some(dt.id.clone()),
            days_remaining,
            starred: false,
            rating: dt.rating.unwrap_or(0).min(5),
            codec_badge: None,
            is_offline_cached: false,
            reason_label,
            replay_gain: None,
            origin: QueueItemOrigin::Manual,
        };
        self.apply_curation_overrides(&mut track);
        track
    }

    /// Maps all currently visible pending discovery tracks with a playable Navidrome song ID
    /// into a continuous triage playback queue.
    pub fn triage_queue_tracks(&self, visible: &[DiscoveryTrack]) -> Vec<PlayerTrack> {
        visible
            .iter()
            .map(|dt| self.track_from_discovery(dt))
            .filter(|t| !t.id.is_empty())
            .collect()
    }

    /// Enqueues the full pending triage list starting at `selected` (or toggles play/pause when
    /// `selected` is already active inside the triage queue so pausing/resuming never restarts).
    pub fn play_or_toggle_triage(
        &self,
        player: PlayerContext,
        visible: &[DiscoveryTrack],
        selected: &PlayerTrack,
        allow_toggle_pause: bool,
    ) {
        if selected.id.is_empty() {
            player.play_track(selected.clone());
            return;
        }
        let queue = self.triage_queue_tracks(visible);
        if allow_toggle_pause {
            if player.is_track_playing(&selected.id) {
                player.toggle_play_pause();
                return;
            }
            let is_paused_in_triage_queue = {
                let st_sig = player.state_signal();
                let st = st_sig.read();
                st.current_track
                    .as_ref()
                    .is_some_and(|t| t.id == selected.id)
                    && st.queue_index.is_some_and(|idx| {
                        let upcoming = st.queue.get(idx..).unwrap_or(&[]);
                        let all_upcoming_in_triage = !upcoming.is_empty()
                            && upcoming
                                .iter()
                                .all(|q| queue.iter().any(|tq| tq.id == q.id));
                        all_upcoming_in_triage && (st.queue.len() > 1 || queue.len() <= 1)
                    })
            };
            if is_paused_in_triage_queue {
                player.toggle_play_pause();
                return;
            }
        }
        if let Some(start_index) = queue.iter().position(|t| t.id == selected.id) {
            player.play_queue(queue, start_index);
        } else {
            player.play_track(selected.clone());
        }
    }

    pub fn track_from_contextual(&self, ct: &ContextualMixTrack) -> PlayerTrack {
        let nav = self.navidrome_info();
        let cover_art_url = nav
            .as_ref()
            .filter(|_| !ct.song_id.is_empty())
            .map(|_| web_cover_art_url(&ct.song_id, 256));
        let mut track = PlayerTrack {
            id: ct.song_id.clone(),
            title: ct.title.clone(),
            artist: ct.artist.clone(),
            album: ct.album.clone(),
            cover_art_url,
            cover_art_id: (!ct.song_id.is_empty()).then(|| ct.song_id.clone()),
            duration_secs: ct.duration_s,
            is_discovery: !ct.owned || ct.discovery_track_id.is_some(),
            discovery_track_id: ct.discovery_track_id.clone(),
            days_remaining: None,
            starred: ct.starred,
            rating: ct.rating.unwrap_or(0).min(5),
            codec_badge: None,
            is_offline_cached: false,
            reason_label: ct.reason.as_ref().map(format_candidate_reason),
            replay_gain: None,
            origin: QueueItemOrigin::Manual,
        };
        self.apply_curation_overrides(&mut track);
        track
    }

    pub fn track_from_endless(&self, t: &EndlessTrack) -> PlayerTrack {
        let cover_id = t
            .cover_art_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!t.song_id.trim().is_empty()).then_some(t.song_id.as_str()))
            .map(str::to_string);
        let cover_art_url = cover_id
            .as_deref()
            .map(|cid| web_cover_art_url(cid, 256));
        let reason_label = (!t.reason_label.trim().is_empty()).then(|| t.reason_label.clone());
        let mut track = PlayerTrack {
            id: t.song_id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone().filter(|a| !a.trim().is_empty()),
            cover_art_url,
            cover_art_id: cover_id,
            duration_secs: (t.duration > 0).then_some(t.duration as u32),
            is_discovery: t.is_discovery,
            discovery_track_id: None,
            days_remaining: None,
            starred: t.starred,
            rating: t.rating.min(5),
            codec_badge: None,
            is_offline_cached: false,
            reason_label,
            replay_gain: t.replay_gain.and_then(ReplayGainInfo::sanitized),
            origin: QueueItemOrigin::Endless,
        };
        self.normalize_pending_discovery_track(&mut track);
        self.apply_curation_overrides(&mut track);
        track
    }

    /// Toggles Endless continuation on the active player and persists the preference in local mode.
    pub fn toggle_endless(&mut self, auth: Auth, player: PlayerContext, enabled: bool) {
        let is_remote = self.controlled_device_id.peek().is_some();
        player.set_endless(enabled);
        if is_remote {
            return;
        }
        let settings_opt = self.settings;
        spawn(async move {
            let update = api::UpdateUserSettings {
                endless_enabled: Some(enabled),
                ..Default::default()
            };
            if let Ok(saved) = auth.call(api::update_user_settings(update)).await {
                if let Some(mut s) = settings_opt {
                    s.set(saved);
                }
            }
        });
    }

    /// Updates Endless feel on the active player and persists the preference in local mode.
    pub fn set_endless_feel(&mut self, auth: Auth, player: PlayerContext, feel: EndlessFeel) {
        let is_remote = self.controlled_device_id.peek().is_some();
        player.set_endless_feel(feel);
        if is_remote {
            return;
        }
        let settings_opt = self.settings;
        spawn(async move {
            let update = api::UpdateUserSettings {
                endless_feel: Some(feel.as_str().to_string()),
                ..Default::default()
            };
            if let Ok(saved) = auth.call(api::update_user_settings(update)).await {
                if let Some(mut s) = settings_opt {
                    s.set(saved);
                }
            }
        });
    }

    /// Strips unplayed Endless tracks after the active track so the player fetches a fresh batch.
    pub fn refresh_endless(&mut self, player: PlayerContext) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        player.refresh_endless();
    }

    pub fn sync_playlist_count(&mut self, playlist_id: &str, count: u32) {
        if playlist_id.is_empty() {
            return;
        }
        let mut list = self.playlists.write();
        if let Some(pl) = list.iter_mut().find(|p| p.id == playlist_id) {
            pl.song_count = count;
        }
    }

    pub fn reclassify_playlists(&mut self) {
        if self.playlists.peek().is_empty() {
            return;
        }
        let mixes = self.contextual_mixes.peek().clone();
        let changed = self.playlists.peek().iter().any(|pl| {
            pl.category
                != ui::classify_playlist_category(&pl.id, Some(&pl.comment), pl.is_smart, &mixes)
        });
        if !changed {
            return;
        }
        let mut list = self.playlists.write();
        classify_playlists_in_place(&mut list, &mixes);
    }

    /// Classify a freshly fetched playlist list against the latest contextual mixes before writing
    /// `self.playlists` once, preventing a 1-frame unclassified flash in the sidebar/library.
    pub fn set_classified_playlists(&mut self, mut list: Vec<SubsonicPlaylistSummary>) {
        let mixes = self.contextual_mixes.peek().clone();
        classify_playlists_in_place(&mut list, &mixes);
        if *self.playlists.peek() != list {
            self.playlists.set(list);
        }
    }

    pub fn fetch_lyrics_for(&mut self, auth: Auth, track: PlayerTrack) {
        let next_req = self.lyrics_req_id.peek().wrapping_add(1);
        self.lyrics_req_id.set(next_req);
        if track.id.is_empty() {
            self.lyrics.set(Vec::new());
            self.lyrics_song_id.set(None);
            self.lyrics_loading.set(false);
            self.lyrics_fetched.set(false);
            self.lyrics_error.set(None);
            return;
        }
        let song_id = track.id.clone();
        let artist = Some(track.artist.clone());
        let title = Some(track.title.clone());
        self.lyrics.set(Vec::new());
        self.lyrics_song_id.set(Some(song_id.clone()));
        self.lyrics_loading.set(true);
        self.lyrics_fetched.set(false);
        self.lyrics_error.set(None);

        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::get_track_lyrics(song_id.clone(), artist, title))
                .await
            {
                Ok(entries) => {
                    if *studio.lyrics_req_id.peek() == next_req
                        && studio.lyrics_song_id.peek().as_deref() == Some(song_id.as_str())
                    {
                        studio.lyrics.set(entries);
                        studio.lyrics_fetched.set(true);
                        studio.lyrics_loading.set(false);
                    }
                }
                Err(e) => {
                    if *studio.lyrics_req_id.peek() == next_req
                        && studio.lyrics_song_id.peek().as_deref() == Some(song_id.as_str())
                    {
                        studio.lyrics_error.set(Some(friendly_error(&e)));
                        studio.lyrics_fetched.set(true);
                        studio.lyrics_loading.set(false);
                    }
                }
            }
        });
    }

    pub fn fetch_guard_preview(&mut self, auth: Auth, song_id: String) {
        if song_id.is_empty() {
            return;
        }
        let next_req = self.guard_preview_req_id.peek().wrapping_add(1);
        self.guard_preview_req_id.set(next_req);
        self.inspector_guard_loading.set(true);
        let mut studio = *self;
        spawn(async move {
            let result = auth.call(api::curation_guard_preview(song_id)).await;
            if *studio.guard_preview_req_id.peek() != next_req {
                return;
            }
            match result {
                Ok(preview) => {
                    studio.inspector_guard_preview.set(Some(preview));
                }
                Err(e) => {
                    warn!("Guard preview failed: {e}");
                }
            }
            studio.inspector_guard_loading.set(false);
        });
    }

    pub fn keep_track(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        let mut studio = *self;
        let title = track.title.clone();
        let disc_id = track.discovery_track_id.clone();
        let orig_song_id = track.id.clone();
        let prev_is_discovery = track.is_discovery;
        let prev_days_remaining = track.days_remaining;
        let guard_keys = triage_guard_keys(disc_id.as_deref(), &orig_song_id);

        // Synchronous dual-key in-flight guard blocks rapid double-clicks across surfaces
        if guard_keys
            .iter()
            .any(|k| self.in_flight_triage.peek().contains(k))
        {
            return;
        }
        if !guard_keys.is_empty() {
            let mut in_flight = self.in_flight_triage.write();
            for key in &guard_keys {
                in_flight.insert(key.clone());
            }
        }
        {
            let mut kept = self.optimistic_kept.write();
            for key in &guard_keys {
                kept.insert(key.clone());
            }
        }

        // Immediate optimistic UI update (0ms card removal; never stamps fake star ratings!)
        // Preserve `discovery_track_id` until server confirmation so rollback can always match.
        if !orig_song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &orig_song_id,
                None,
                None,
                true,
            );
            self.record_curation_override_with_discovery(
                &orig_song_id,
                None,
                None,
                Some(false),
            );
        }
        if let Some(ref did) = disc_id {
            if !did.is_empty() && *did != orig_song_id {
                player
                    .state_signal()
                    .write()
                    .apply_curation_update(did, None, None, true);
            }
        }
        {
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!orig_song_id.is_empty() && t.id == orig_song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.is_discovery = false;
                    t.days_remaining = None;
                }
            }
        }

        let req = KeepTrackRequest {
            song_id: orig_song_id.clone(),
            discovery_track_id: disc_id.clone(),
            target_folder_id: None,
        };

        spawn(async move {
            match auth.call(api::curation_keep(req)).await {
                Ok(res) => {
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else if !orig_song_id.is_empty() {
                        orig_song_id.clone()
                    } else {
                        disc_id.clone().unwrap_or_default()
                    };
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            None,
                            None,
                            true,
                        );
                        studio.record_curation_override_with_discovery(
                            &effective_id,
                            None,
                            None,
                            Some(false),
                        );
                    }
                    {
                        let mut st = player.state_signal();
                        let mut w = st.write();
                        w.finalize_promoted_discovery(&effective_id, disc_id.as_deref());
                        if !orig_song_id.is_empty() && orig_song_id != effective_id {
                            w.finalize_promoted_discovery(&orig_song_id, disc_id.as_deref());
                        }
                    }
                    studio.finalize_inspected_promoted_discovery(
                        &effective_id,
                        &orig_song_id,
                        disc_id.as_deref(),
                    );
                    studio.prune_triage_entry(&effective_id, disc_id.as_deref());
                    {
                        let mut kept = studio.optimistic_kept.write();
                        for key in &guard_keys {
                            kept.remove(key);
                        }
                        kept.remove(&effective_id);
                    }
                    if !guard_keys.is_empty() {
                        let mut in_flight = studio.in_flight_triage.write();
                        for key in &guard_keys {
                            in_flight.remove(key);
                        }
                    }
                    if res.archival_upgrade_queued {
                        studio.show_toast(format!(
                            "Kept \"{title}\" in library · archival FLAC upgrade queued"
                        ));
                    } else {
                        studio.show_toast(format!("Kept \"{title}\" in permanent library"));
                    }
                }
                Err(e) => {
                    {
                        let mut kept = studio.optimistic_kept.write();
                        for key in &guard_keys {
                            kept.remove(key);
                        }
                    }
                    if !guard_keys.is_empty() {
                        let mut in_flight = studio.in_flight_triage.write();
                        for key in &guard_keys {
                            in_flight.remove(key);
                        }
                    }
                    if prev_is_discovery {
                        if !orig_song_id.is_empty() {
                            studio.record_curation_override_with_discovery(
                                &orig_song_id,
                                None,
                                None,
                                Some(true),
                            );
                        }
                        player.state_signal().write().restore_discovery_state(
                            &orig_song_id,
                            disc_id.as_deref(),
                            prev_days_remaining,
                        );
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!orig_song_id.is_empty() && t.id == orig_song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.is_discovery = true;
                                t.discovery_track_id = disc_id.clone();
                                t.days_remaining = prev_days_remaining;
                            }
                        }
                    }
                    studio.show_toast(format!("Keep failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn star_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        starred: bool,
    ) {
        let mut studio = *self;
        let song_id = track.id.clone();
        let disc_id = track.discovery_track_id.clone();
        let title = track.title.clone();
        let track_for_list = track.clone();
        let is_disc_promote = starred && track.is_discovery;
        let prev_days_remaining = track.days_remaining;
        let guard_keys = triage_guard_keys(disc_id.as_deref(), &song_id);

        if is_disc_promote {
            if guard_keys
                .iter()
                .any(|k| self.in_flight_triage.peek().contains(k))
            {
                return;
            }
            if !guard_keys.is_empty() {
                let mut in_flight = self.in_flight_triage.write();
                for key in &guard_keys {
                    in_flight.insert(key.clone());
                }
            }
            let mut kept = self.optimistic_kept.write();
            for key in &guard_keys {
                kept.insert(key.clone());
            }
        }

        let req = StarTrackRequest {
            song_id: song_id.clone(),
            starred,
            discovery_track_id: disc_id.clone(),
        };

        // Optimistic UI update across player + visible TrackRows + triage deck (never stamps fake stars!)
        // Preserve `discovery_track_id` until server confirmation so error rollback always matches.
        if !song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &song_id,
                Some(starred),
                None,
                is_disc_promote,
            );
            studio.record_curation_override_with_discovery(
                &song_id,
                Some(starred),
                None,
                is_disc_promote.then_some(false),
            );
        }
        if is_disc_promote {
            if let Some(ref did) = disc_id {
                if !did.is_empty() && *did != song_id {
                    player.state_signal().write().apply_curation_update(
                        did,
                        Some(starred),
                        None,
                        true,
                    );
                }
            }
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!song_id.is_empty() && t.id == song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.starred = starred;
                    t.is_discovery = false;
                    t.days_remaining = None;
                }
            }
        }

        spawn(async move {
            match auth.call(api::curation_star(req)).await {
                Ok(res) => {
                    let final_starred = res.starred.unwrap_or(starred);
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else {
                        song_id.clone()
                    };
                    let promoted = res.promoted_discovery || is_disc_promote;
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            Some(final_starred),
                            None,
                            promoted,
                        );
                        studio.record_curation_override_with_discovery(
                            &effective_id,
                            Some(final_starred),
                            None,
                            promoted.then_some(false),
                        );
                        studio.sync_starred_list(
                            &track_for_list,
                            &effective_id,
                            final_starred,
                            None,
                        );
                    }
                    if promoted {
                        {
                            let mut st = player.state_signal();
                            let mut w = st.write();
                            w.finalize_promoted_discovery(&effective_id, disc_id.as_deref());
                            if !song_id.is_empty() && song_id != effective_id {
                                w.finalize_promoted_discovery(&song_id, disc_id.as_deref());
                            }
                        }
                        studio.finalize_inspected_promoted_discovery(
                            &effective_id,
                            &song_id,
                            disc_id.as_deref(),
                        );
                        studio.prune_triage_entry(&effective_id, disc_id.as_deref());
                        studio.show_toast(format!(
                            "Favorited & kept \"{title}\" in permanent library"
                        ));
                    }
                    if is_disc_promote {
                        {
                            let mut kept = studio.optimistic_kept.write();
                            for key in &guard_keys {
                                kept.remove(key);
                            }
                            kept.remove(&effective_id);
                        }
                        if !guard_keys.is_empty() {
                            let mut in_flight = studio.in_flight_triage.write();
                            for key in &guard_keys {
                                in_flight.remove(key);
                            }
                        }
                    }
                }
                Err(e) => {
                    if is_disc_promote {
                        {
                            let mut kept = studio.optimistic_kept.write();
                            for key in &guard_keys {
                                kept.remove(key);
                            }
                        }
                        if !guard_keys.is_empty() {
                            let mut in_flight = studio.in_flight_triage.write();
                            for key in &guard_keys {
                                in_flight.remove(key);
                            }
                        }
                        if song_id.is_empty() {
                            if let Some(ref did) = disc_id {
                                if !did.is_empty() {
                                    player.state_signal().write().apply_curation_update(
                                        did,
                                        Some(!starred),
                                        None,
                                        false,
                                    );
                                }
                            }
                        }
                        player.state_signal().write().restore_discovery_state(
                            &song_id,
                            disc_id.as_deref(),
                            prev_days_remaining,
                        );
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!song_id.is_empty() && t.id == song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.starred = !starred;
                                t.is_discovery = true;
                                t.discovery_track_id = disc_id.clone();
                                t.days_remaining = prev_days_remaining;
                            }
                        }
                    }
                    if !song_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &song_id,
                            Some(!starred),
                            None,
                            false,
                        );
                        studio.record_curation_override_with_discovery(
                            &song_id,
                            Some(!starred),
                            None,
                            is_disc_promote.then_some(true),
                        );
                    }
                    studio.show_toast(format!("Star failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn rate_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        rating: u8,
    ) {
        let mut studio = *self;
        let song_id = track.id.clone();
        let disc_id = track.discovery_track_id.clone();
        let prev_rating = track.rating;
        let clamped_rating = rating.min(5);
        let req = RateTrackRequest {
            song_id: song_id.clone(),
            rating: clamped_rating,
            discovery_track_id: disc_id.clone(),
        };

        // Pure 1-5 star rating everywhere (never promotes or drops discovery tracks!)
        if !song_id.is_empty() {
            player.state_signal().write().apply_curation_update(
                &song_id,
                None,
                Some(clamped_rating),
                false,
            );
            studio.record_curation_override(&song_id, None, Some(clamped_rating));
        } else if let Some(ref did) = disc_id {
            if !did.is_empty() {
                player.state_signal().write().apply_curation_update(
                    did,
                    None,
                    Some(clamped_rating),
                    false,
                );
            }
        }
        studio.set_triage_rating(&song_id, disc_id.as_deref(), clamped_rating);
        {
            let mut stars = studio.starred_tracks.write();
            if let Some(slot) = stars
                .iter_mut()
                .find(|t| !song_id.is_empty() && t.id == song_id)
            {
                slot.rating = clamped_rating;
            }
        }
        {
            let mut inspected = studio.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!song_id.is_empty() && t.id == song_id)
                    || (disc_id.is_some() && t.discovery_track_id == disc_id);
                if matches {
                    t.rating = clamped_rating;
                }
            }
        }

        spawn(async move {
            match auth.call(api::curation_rate(req)).await {
                Ok(res) => {
                    let effective_id = if !res.song_id.is_empty() {
                        res.song_id.clone()
                    } else {
                        song_id.clone()
                    };
                    let final_rating = res.rating.unwrap_or(clamped_rating).min(5);
                    if !effective_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &effective_id,
                            res.starred,
                            Some(final_rating),
                            false,
                        );
                        studio.record_curation_override(
                            &effective_id,
                            res.starred,
                            Some(final_rating),
                        );
                        let mut stars = studio.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == effective_id) {
                            slot.rating = final_rating;
                            if let Some(s) = res.starred {
                                slot.starred = s;
                            }
                        }
                    }
                    studio.set_triage_rating(&effective_id, disc_id.as_deref(), final_rating);
                }
                Err(e) => {
                    if !song_id.is_empty() {
                        player.state_signal().write().apply_curation_update(
                            &song_id,
                            None,
                            Some(prev_rating),
                            false,
                        );
                        studio.record_curation_override(&song_id, None, Some(prev_rating));
                        let mut stars = studio.starred_tracks.write();
                        if let Some(slot) = stars.iter_mut().find(|t| t.id == song_id) {
                            slot.rating = prev_rating;
                        }
                    } else if let Some(ref did) = disc_id {
                        if !did.is_empty() {
                            player.state_signal().write().apply_curation_update(
                                did,
                                None,
                                Some(prev_rating),
                                false,
                            );
                        }
                    }
                    studio.set_triage_rating(&song_id, disc_id.as_deref(), prev_rating);
                    {
                        let mut inspected = studio.inspected_track.write();
                        if let Some(t) = inspected.as_mut() {
                            let matches = (!song_id.is_empty() && t.id == song_id)
                                || (disc_id.is_some() && t.discovery_track_id == disc_id);
                            if matches {
                                t.rating = prev_rating;
                            }
                        }
                    }
                    studio.show_toast(format!("Rating failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    fn sync_starred_list(
        &mut self,
        track: &PlayerTrack,
        effective_id: &str,
        starred: bool,
        rating: Option<u8>,
    ) {
        if effective_id.is_empty() {
            return;
        }
        let mut list = self.starred_tracks.write();
        if starred {
            if let Some(existing) = list.iter_mut().find(|t| t.id == effective_id) {
                existing.starred = true;
                if let Some(r) = rating {
                    existing.rating = r.min(5);
                }
            } else {
                let mut added = track.clone();
                added.id = effective_id.to_string();
                added.starred = true;
                added.is_discovery = false;
                added.discovery_track_id = None;
                if let Some(r) = rating {
                    added.rating = r.min(5);
                }
                list.insert(0, added);
            }
        } else {
            list.retain(|t| t.id != effective_id);
        }
    }

    fn prune_triage_entry(&mut self, song_id: &str, discovery_track_id: Option<&str>) {
        self.triage_tracks.write().retain(|t| {
            let match_song = !song_id.is_empty() && t.song_id.as_deref() == Some(song_id);
            let match_disc = discovery_track_id
                .filter(|d| !d.is_empty())
                .is_some_and(|did| t.id == did);
            !(match_song || match_disc)
        });
    }

    /// Context-aware drop/remove:
    /// - Pending Discovery: captures queue position for Undo, skips immediately if playing,
    ///   hides optimistically, and shows 5s Undo snackbar.
    /// - Permanent Library: opens loading modal immediately while `curation_guard_preview` resolves.
    pub fn drop_track(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        if track.is_discovery {
            let prior_idx = if !track.id.is_empty() {
                player
                    .state_signal()
                    .peek()
                    .queue
                    .iter()
                    .position(|t| t.id == track.id)
            } else {
                None
            };
            if !track.id.is_empty() {
                player.remove_track_from_queue(&track.id);
            }
            let displaced = self.pending_drops.write().stage_drop(
                track.id.clone(),
                track.discovery_track_id.clone(),
                track.title.clone(),
                track.artist.clone(),
            );
            if let Some(idx) = prior_idx {
                if let Some(active_key) = self
                    .pending_drops
                    .peek()
                    .active()
                    .map(|item| item.key.clone())
                {
                    self.dropped_queue_backup
                        .set(Some((active_key, idx, track.clone())));
                }
            } else {
                self.dropped_queue_backup.set(None);
            }
            if let Some(prev) = displaced {
                self.commit_pending_drop(auth, prev);
            }
            return;
        }

        if track.id.is_empty() {
            return;
        }
        let mut studio = *self;
        let song_id = track.id.clone();
        studio.guard_modal.set(None);
        studio.guard_modal_loading.set(Some(track.clone()));
        spawn(async move {
            match auth.call(api::curation_guard_preview(song_id)).await {
                Ok(preview) => {
                    // Respect user cancelling the loading modal before preview returned.
                    if studio
                        .guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|t| t.id == track.id)
                    {
                        studio.guard_modal_loading.set(None);
                        studio.guard_modal.set(Some(GuardModalState {
                            track,
                            preview,
                            busy: false,
                        }));
                    }
                }
                Err(e) => {
                    if studio
                        .guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|t| t.id == track.id)
                    {
                        studio.guard_modal_loading.set(None);
                    }
                    studio.show_toast(format!("Guard check failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn undo_pending_drop(&mut self, player: PlayerContext) {
        let restored = self.pending_drops.write().undo_active();
        if let Some(restored) = restored {
            if let Some((backup_key, idx, track)) = self.dropped_queue_backup.write().take() {
                if backup_key == restored.key {
                    player.insert_track_at(idx, track);
                }
            }
            self.show_toast(format!("Restored \"{}\"", restored.title));
        }
    }

    /// Commits the active pending drop ONLY if its toast key matches `key`, preventing a
    /// stale timer from committing a subsequent drop.
    pub fn dismiss_and_commit_active_drop(&mut self, auth: Auth, key: String) {
        let item = self.pending_drops.write().commit_active_if_key(&key);
        if let Some(item) = item {
            self.commit_pending_drop(auth, item);
        }
    }

    /// Awaits any staged pending-discovery drop right before sign-out so the user's drop
    /// is never silently discarded when their session ends.
    pub async fn flush_pending_drops_now(&mut self, auth: Auth) {
        let item = self.pending_drops.write().drain_active();
        if let Some(item) = item {
            let req = DropTrackRequest {
                song_id: item.song_id.clone(),
                discovery_track_id: item.discovery_track_id.clone(),
                confirm_delete: false,
                reason: None,
            };
            let _ = auth.call(api::curation_drop(req)).await;
            self.pending_drops.write().finish_committed(&item);
        }
    }

    pub fn commit_pending_drop(&mut self, auth: Auth, item: PendingDropItem) {
        let mut studio = *self;
        let req = DropTrackRequest {
            song_id: item.song_id.clone(),
            discovery_track_id: item.discovery_track_id.clone(),
            confirm_delete: false,
            reason: None,
        };
        spawn(async move {
            match auth.call(api::curation_drop(req)).await {
                Ok(_) => {
                    studio.prune_triage_entry(&item.song_id, item.discovery_track_id.as_deref());
                    studio.notify_mix_drop_committed(
                        &item.song_id,
                        item.discovery_track_id.as_deref(),
                    );
                    studio.pending_drops.write().finish_committed(&item);
                }
                Err(e) => {
                    studio.pending_drops.write().restore_failed(&item);
                    studio.show_toast(format!(
                        "Could not drop \"{}\": {}",
                        item.title,
                        friendly_error(&e)
                    ));
                }
            }
        });
    }

    /// Executes the Multi-Listener Delete Guard modal confirmation cleanly per mode:
    /// - `ListenerProtected`: directly calls `curation_star(false)` + `curation_rate(1)` so
    ///   Navidrome persists the unstar+1★ AND there is zero TOCTOU disk-deletion hazard.
    /// - `PermanentDelete`: calls `curation_drop(confirm_delete: true)` and handles
    ///   `ConfirmationRequired` / `DeletedFromLibrary` / `ProtectedAndUnstarred`.
    /// - `PendingDiscovery`: calls `curation_drop(confirm_delete: false)` and prunes triage.
    /// - `HardBlocked`: closes cleanly with zero mutation.
    pub fn confirm_guard_modal(&mut self, auth: Auth, player: PlayerContext) {
        let Some(current_modal) = self.guard_modal.peek().clone() else {
            return;
        };
        if current_modal.busy {
            return;
        }

        let mode = classify_guard_mode(&current_modal.preview);
        if mode == GuardModalMode::HardBlocked {
            self.guard_modal.set(None);
            return;
        }

        if let Some(m) = self.guard_modal.write().as_mut() {
            m.busy = true;
        }

        let mut studio = *self;
        let track = current_modal.track;

        spawn(async move {
            match mode {
                GuardModalMode::ListenerProtected => {
                    let unstar = auth
                        .call(api::curation_star(StarTrackRequest {
                            song_id: track.id.clone(),
                            starred: false,
                            discovery_track_id: None,
                        }))
                        .await;
                    let rate_down = auth
                        .call(api::curation_rate(RateTrackRequest {
                            song_id: track.id.clone(),
                            rating: 1,
                            discovery_track_id: None,
                        }))
                        .await;
                    match (unstar, rate_down) {
                        (Ok(_), Ok(_)) => {
                            studio.guard_modal.set(None);
                            if !track.id.is_empty() {
                                player.state_signal().write().apply_curation_update(
                                    &track.id,
                                    Some(false),
                                    Some(1),
                                    false,
                                );
                                studio.record_curation_override(&track.id, Some(false), Some(1));
                                studio.starred_tracks.write().retain(|t| t.id != track.id);
                                if player.is_track_current(&track.id) {
                                    player.next();
                                }
                            }
                            studio.notify_mix_drop_committed(
                                &track.id,
                                track.discovery_track_id.as_deref(),
                            );
                            studio.show_toast(
                                "File kept for other listeners: unstarred & hidden from your mixes",
                            );
                        }
                        (Err(e), _) | (_, Err(e)) => {
                            if let Some(m) = studio.guard_modal.write().as_mut() {
                                m.busy = false;
                            }
                            studio.show_toast(format!(
                                "Could not hide track: {}",
                                friendly_error(&e)
                            ));
                        }
                    }
                }
                GuardModalMode::PermanentDelete | GuardModalMode::PendingDiscovery => {
                    let req = DropTrackRequest {
                        song_id: track.id.clone(),
                        discovery_track_id: track.discovery_track_id.clone(),
                        confirm_delete: mode == GuardModalMode::PermanentDelete,
                        reason: None,
                    };
                    match auth.call(api::curation_drop(req)).await {
                        Ok(res) => match res.action {
                            CurationAction::ConfirmationRequired => {
                                if let Some(m) = studio.guard_modal.write().as_mut() {
                                    m.busy = false;
                                    if let Some(updated_preview) = res.guard_preview {
                                        m.preview = updated_preview;
                                    }
                                }
                                studio.show_toast(res.message);
                            }
                            CurationAction::DroppedDiscovery => {
                                studio.guard_modal.set(None);
                                studio.prune_triage_entry(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                if !track.id.is_empty() {
                                    studio.mark_song_deleted(&track.id);
                                    player.remove_track_from_queue(&track.id);
                                }
                                studio.notify_mix_drop_committed(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                studio.show_toast(res.message);
                            }
                            CurationAction::DeletedFromLibrary => {
                                studio.guard_modal.set(None);
                                if !track.id.is_empty() {
                                    studio.mark_song_deleted(&track.id);
                                    studio.starred_tracks.write().retain(|t| t.id != track.id);
                                    player.remove_track_from_queue(&track.id);
                                }
                                studio.notify_mix_drop_committed(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                studio.show_toast(res.message);
                            }
                            CurationAction::ProtectedAndUnstarred => {
                                studio.guard_modal.set(None);
                                if !track.id.is_empty() {
                                    player.state_signal().write().apply_curation_update(
                                        &track.id,
                                        Some(false),
                                        Some(1),
                                        false,
                                    );
                                    studio.record_curation_override(
                                        &track.id,
                                        Some(false),
                                        Some(1),
                                    );
                                    studio.starred_tracks.write().retain(|t| t.id != track.id);
                                    if player.is_track_current(&track.id) {
                                        player.next();
                                    }
                                }
                                studio.notify_mix_drop_committed(
                                    &track.id,
                                    track.discovery_track_id.as_deref(),
                                );
                                studio.show_toast(res.message);
                            }
                            _ => {
                                studio.guard_modal.set(None);
                                studio.show_toast(res.message);
                            }
                        },
                        Err(e) => {
                            if let Some(m) = studio.guard_modal.write().as_mut() {
                                m.busy = false;
                            }
                            studio.show_toast(format!("Action failed: {}", friendly_error(&e)));
                        }
                    }
                }
                GuardModalMode::HardBlocked => {
                    studio.guard_modal.set(None);
                }
            }
        });
    }

    pub fn mark_song_deleted(&mut self, song_id: &str) {
        if song_id.is_empty() {
            return;
        }
        let mut ids = self.deleted_song_ids.write();
        if !ids.iter().any(|existing| existing == song_id) {
            ids.push(song_id.to_string());
            if ids.len() > 256 {
                let excess = ids.len() - 256;
                ids.drain(0..excess);
            }
        }
    }

    pub fn mark_album_deleted(&mut self, album_id: &str) {
        if album_id.is_empty() {
            return;
        }
        let mut ids = self.deleted_album_ids.write();
        if !ids.iter().any(|existing| existing == album_id) {
            ids.push(album_id.to_string());
            if ids.len() > 128 {
                let excess = ids.len() - 128;
                ids.drain(0..excess);
            }
        }
        drop(ids);
        self.recent_albums.write().retain(|a| a.id != album_id);
    }

    /// Evaluates Soulbeet's Multi-Listener Delete Guard across every track in `album_id` and opens
    /// the global `AlbumDeleteGuardModal` for confirmation.
    pub fn drop_album(
        &mut self,
        auth: Auth,
        album_id: String,
        album_name: String,
        artist: String,
    ) {
        if album_id.trim().is_empty() {
            return;
        }
        let mut studio = *self;
        let loading_id = album_id.clone();
        studio.album_guard_modal.set(None);
        studio.album_guard_modal_loading.set(Some(AlbumGuardLoading {
            album_id: album_id.clone(),
            album_name,
            artist,
        }));
        spawn(async move {
            match auth.call(api::curation_album_guard_preview(album_id)).await {
                Ok(preview) => {
                    if studio
                        .album_guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|l| l.album_id == loading_id)
                    {
                        studio.album_guard_modal_loading.set(None);
                        studio.album_guard_modal.set(Some(AlbumGuardModalState {
                            preview,
                            busy: false,
                        }));
                    }
                }
                Err(e) => {
                    if studio
                        .album_guard_modal_loading
                        .peek()
                        .as_ref()
                        .is_some_and(|l| l.album_id == loading_id)
                    {
                        studio.album_guard_modal_loading.set(None);
                        studio.show_toast(format!("Guard check failed: {}", friendly_error(&e)));
                    }
                }
            }
        });
    }

    /// Executes the confirmed action from `AlbumDeleteGuardModal`.
    pub fn confirm_album_guard_modal(&mut self, auth: Auth, player: PlayerContext) {
        let Some(current_modal) = self.album_guard_modal.peek().clone() else {
            return;
        };
        if current_modal.busy {
            return;
        }
        let mode = classify_album_guard_mode(&current_modal.preview);
        if mode == AlbumGuardModalMode::HardBlocked {
            self.album_guard_modal.set(None);
            return;
        }

        if let Some(m) = self.album_guard_modal.write().as_mut() {
            m.busy = true;
        }

        let mut studio = *self;
        let album_id = current_modal.preview.album_id.clone();
        let protect_only = mode == AlbumGuardModalMode::ProtectAll;
        spawn(async move {
            let req = DropAlbumRequest {
                album_id: album_id.clone(),
                confirm_delete: true,
                protect_only,
                reason: None,
            };
            match auth.call(api::curation_drop_album(req)).await {
                Ok(res) => {
                    studio.album_guard_modal.set(None);
                    for sid in &res.deleted_song_ids {
                        studio.mark_song_deleted(sid);
                        studio.starred_tracks.write().retain(|t| t.id != *sid);
                        player.remove_track_from_queue(sid);
                        studio.notify_mix_drop_committed(sid, None);
                    }
                    for sid in &res.protected_song_ids {
                        player.state_signal().write().apply_curation_update(
                            sid,
                            Some(false),
                            Some(1),
                            false,
                        );
                        studio.record_curation_override(sid, Some(false), Some(1));
                        studio.starred_tracks.write().retain(|t| t.id != *sid);
                        if player.is_track_current(sid) {
                            player.next();
                        }
                        studio.notify_mix_drop_committed(sid, None);
                    }
                    if res.protected_tracks == 0
                        && res.blocked_tracks == 0
                        && (res.deleted_tracks > 0 || res.dropped_discovery_tracks > 0)
                    {
                        studio.mark_album_deleted(&res.album_id);
                    }
                    studio.show_toast(res.message);
                }
                Err(e) => {
                    if let Some(m) = studio.album_guard_modal.write().as_mut() {
                        m.busy = false;
                    }
                    studio.show_toast(format!("Album deletion failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn start_radio(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        if player.offline_only() {
            self.show_toast("Offline Only mode is active: Seed Radio requires a network connection.");
            return;
        }
        let mut studio = *self;
        let req = SeedRadioRequest {
            seed_song_id: (!track.id.is_empty()).then(|| track.id.clone()),
            seed_artist: Some(track.artist.clone()),
            seed_track: Some(track.title.clone()),
            seed_artist_mbid: None,
            limit: Some(25),
        };
        studio.show_toast(format!("Building radio from {}…", track.artist));
        spawn(async move {
            match auth.call(api::start_seed_radio(req)).await {
                Ok(res) => {
                    let nav = studio.navidrome_info();
                    let tracks: Vec<PlayerTrack> = res
                        .owned_tracks
                        .into_iter()
                        .map(|t| {
                            let cover_id = t
                                .cover_art_id
                                .clone()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| t.song_id.clone());
                            let cover = nav
                                .as_ref()
                                .map(|_| web_cover_art_url(&cover_id, 256));
                            let reason_label = t
                                .reason_label
                                .clone()
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| Some(format_candidate_reason(&t.reason)));
                            let mut pt = PlayerTrack {
                                id: t.song_id.clone(),
                                title: t.title,
                                artist: t.artist,
                                album: t.album,
                                cover_art_url: cover,
                                cover_art_id: Some(cover_id),
                                duration_secs: t.duration,
                                starred: t.starred,
                                rating: t.rating.unwrap_or(0).min(5),
                                reason_label,
                                replay_gain: t.replay_gain.and_then(ReplayGainInfo::sanitized),
                                origin: QueueItemOrigin::Manual,
                                ..Default::default()
                            };
                            studio.apply_curation_overrides(&mut pt);
                            pt
                        })
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast("No matching library tracks found for radio seed.");
                    } else {
                        let count = tracks.len();
                        player.play_queue(tracks, 0);
                        studio.show_toast(format!(
                            "Started {} radio ({count} tracks)",
                            res.seed_label
                        ));
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Radio failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn play_contextual_mix(&mut self, auth: Auth, player: PlayerContext, slug: String) {
        if player.offline_only() {
            self.show_toast("Offline Only mode is active: contextual mixes require a network connection.");
            return;
        }
        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::get_contextual_mix_playlist(slug.clone(), Some(false)))
                .await
            {
                Ok(pl) => {
                    {
                        let mut mixes = studio.contextual_mixes.write();
                        if let Some(slot) = mixes.iter_mut().find(|m| m.slug == slug) {
                            *slot = pl.summary.clone();
                        }
                    }
                    let pending_drops = studio.pending_drops.peek().clone();
                    let tracks: Vec<PlayerTrack> = pl
                        .tracks
                        .iter()
                        .map(|t| studio.track_from_contextual(t))
                        .filter(|t| !is_player_track_hidden_by_pending_drop(&pending_drops, t))
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast(
                            "No ready tracks in this mix yet. Generate Discovery or add library tracks.",
                        );
                    } else {
                        let title = ui::format_mix_title(&pl.summary);
                        let count = tracks.len();
                        let mix_slug = pl.summary.slug.clone();
                        let playlist_id = pl.summary.navidrome_playlist_id.clone();
                        player.play_queue(tracks, 0);
                        player.set_playback_source(Some(mix_slug), playlist_id);
                        studio.show_toast(format!("Playing {title} ({count} tracks)"));
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Could not load mix: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn steer_seasonal_mix(&mut self, auth: Auth, slug: String, steering: CultureSteering) {
        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::steer_seasonal_pack(SteerSeasonalPackRequest {
                    slug: slug.clone(),
                    steering,
                }))
                .await
            {
                Ok(updated) => {
                    let mut mixes = studio.contextual_mixes.write();
                    if let Some(slot) = mixes.iter_mut().find(|m| m.slug == slug) {
                        *slot = updated;
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Steering failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn trigger_acquire_and_play(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        req: AcquireAndPlayRequest,
        catalog_id: Option<String>,
    ) {
        if player.offline_only() {
            self.show_toast("Disable Offline Only mode to acquire catalog tracks.");
            return;
        }
        let mut studio = *self;
        let recording_mbid = req.recording_mbid.clone();
        let catalog_id = catalog_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        let key = acquire_key(
            recording_mbid.as_deref(),
            catalog_id.as_deref(),
            &req.artist,
            &req.title,
        );
        let artist = req.artist.clone();
        let title = req.title.clone();
        let album = req.album.clone();
        let duration_s = req.duration_s;

        studio.acquire_states.write().insert(
            key.clone(),
            AcquireTrackState {
                request_id: String::new(),
                job_id: None,
                recording_mbid: recording_mbid.clone(),
                catalog_id: catalog_id.clone(),
                artist: artist.clone(),
                title: title.clone(),
                badge: AcquireStageBadge::Acquiring { label: None },
                manual_choice: None,
            },
        );

        spawn(async move {
            match auth.call(api::acquire_and_play(req)).await {
                Ok(resp) => match resp.status {
                    AcquireAndPlayInitialStatus::AlreadyOwned {
                        navidrome_song_id,
                        codec,
                        ..
                    } => {
                        studio.acquire_states.write().remove(&key);
                        let cover = studio
                            .navidrome_info()
                            .map(|_| web_cover_art_url(&navidrome_song_id, 256));
                        let mut pt = PlayerTrack {
                            id: navidrome_song_id.clone(),
                            title: title.clone(),
                            artist: artist.clone(),
                            album,
                            cover_art_url: cover,
                            cover_art_id: Some(navidrome_song_id),
                            duration_secs: duration_s,
                            codec_badge: codec,
                            ..Default::default()
                        };
                        studio.apply_curation_overrides(&mut pt);
                        player.play_track(pt);
                    }
                    AcquireAndPlayInitialStatus::Started { job_id, .. } => {
                        if let Some(slot) = studio.acquire_states.write().get_mut(&key) {
                            slot.request_id = resp.request_id;
                            slot.job_id = Some(job_id);
                        }
                    }
                },
                Err(e) => {
                    studio.acquire_states.write().insert(
                        key,
                        AcquireTrackState {
                            request_id: String::new(),
                            job_id: None,
                            recording_mbid,
                            catalog_id,
                            artist,
                            title,
                            badge: AcquireStageBadge::Failed {
                                message: Some(friendly_error(&e)),
                            },
                            manual_choice: None,
                        },
                    );
                }
            }
        });
    }
}

/// Resolves the `acquire_states` map key and preserved metadata for an incoming WS
/// `AcquireAndPlayEvent`:
/// 1. Matches by `ev.request_id` (primary post-response correlation).
/// 2. Falls back to direct `acquire_key(recording_mbid, None, artist, title)` match.
/// 3. Falls back to the unique pending (`request_id.is_empty()` and in-flight) entry
///    without an MBID whose normalized `(artist, title)` matches, covering WS events
///    that race ahead of the HTTP `Started` response for `catalog_id`-keyed tracks.
#[cfg(any(feature = "web", test))]
fn resolve_acquire_event_key(
    states: &HashMap<String, AcquireTrackState>,
    ev: &AcquireAndPlayEvent,
) -> (String, Option<String>, Option<String>, Option<String>) {
    if !ev.request_id.is_empty() {
        if let Some((k, s)) = states.iter().find(|(_, s)| s.request_id == ev.request_id) {
            return (
                k.clone(),
                s.job_id.clone(),
                s.recording_mbid.clone(),
                s.catalog_id.clone(),
            );
        }
    }

    let direct_key = acquire_key(ev.recording_mbid.as_deref(), None, &ev.artist, &ev.title);
    if let Some(existing) = states.get(&direct_key) {
        return (
            direct_key,
            existing.job_id.clone(),
            existing.recording_mbid.clone(),
            existing.catalog_id.clone(),
        );
    }

    let ev_artist = ev.artist.trim().to_lowercase();
    let ev_title = ev.title.trim().to_lowercase();
    let mut in_flight_matches = states.iter().filter(|(_, s)| {
        s.request_id.is_empty()
            && s.badge.is_in_flight()
            && s.recording_mbid
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .is_none()
            && s.artist.trim().to_lowercase() == ev_artist
            && s.title.trim().to_lowercase() == ev_title
    });
    if let (Some((k, s)), None) = (in_flight_matches.next(), in_flight_matches.next()) {
        return (
            k.clone(),
            s.job_id.clone(),
            s.recording_mbid.clone(),
            s.catalog_id.clone(),
        );
    }

    (direct_key, None, None, None)
}

/// Applies an incoming `DownloadEvent::AcquireAndPlay` to `studio.acquire_states`
/// and auto-starts playback once `Ready { navidrome_song_id: Some(id), already_owned: false }`
/// arrives (already-owned tracks already started playback with full metadata via HTTP response).
#[cfg(feature = "web")]
pub fn handle_acquire_event(
    mut studio: WebStudioContext,
    player: PlayerContext,
    ev: AcquireAndPlayEvent,
) {
    let (key, existing_job_id, existing_mbid, existing_catalog_id) = {
        let states = studio.acquire_states.read();
        resolve_acquire_event_key(&states, &ev)
    };
    let recording_mbid = ev
        .recording_mbid
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or(existing_mbid);
    match ev.stage {
        AcquireAndPlayStage::Ready {
            navidrome_song_id,
            codec,
            already_owned,
            ..
        } => {
            studio.acquire_states.write().remove(&key);
            if already_owned {
                return;
            }
            if let Some(song_id) = navidrome_song_id {
                let cover = studio
                    .navidrome_info()
                    .map(|_| web_cover_art_url(&song_id, 256));
                let mut pt = PlayerTrack {
                    id: song_id.clone(),
                    title: ev.title.clone(),
                    artist: ev.artist.clone(),
                    cover_art_url: cover,
                    cover_art_id: Some(song_id),
                    codec_badge: codec,
                    ..Default::default()
                };
                studio.apply_curation_overrides(&mut pt);
                player.play_track(pt);
                studio.show_toast(format!("Ready: playing \"{}\"", ev.title));
            } else {
                studio.show_toast(format!("Acquired \"{}\"", ev.title));
            }
        }
        AcquireAndPlayStage::NeedsManualChoice {
            search_id,
            results,
            best_score,
            threshold,
        } => {
            let badge = AcquireStageBadge::NeedsManualChoice {
                message: Some(format!(
                    "Best match {:.0}% below {:.0}%: pick a source",
                    best_score * 100.0,
                    threshold * 100.0
                )),
            };
            studio.acquire_states.write().insert(
                key,
                AcquireTrackState {
                    request_id: ev.request_id,
                    job_id: existing_job_id,
                    recording_mbid,
                    catalog_id: existing_catalog_id,
                    artist: ev.artist,
                    title: ev.title,
                    badge,
                    manual_choice: Some((search_id, results)),
                },
            );
        }
        other => {
            if let Some(badge) = AcquireStageBadge::from_stage(&other) {
                studio.acquire_states.write().insert(
                    key,
                    AcquireTrackState {
                        request_id: ev.request_id,
                        job_id: existing_job_id,
                        recording_mbid,
                        catalog_id: existing_catalog_id,
                        artist: ev.artist,
                        title: ev.title,
                        badge,
                        manual_choice: None,
                    },
                );
            }
        }
    }
}

/// Builds a `PlaybackSnapshot` from explicit player state components.
pub fn build_connect_snapshot_from_parts(
    s: &PlayerState,
    position_secs: f64,
    duration_secs: f64,
    now_ms: i64,
) -> PlaybackSnapshot {
    let pos_ms = if position_secs.is_finite() {
        (position_secs.max(0.0) * 1000.0) as u64
    } else {
        0
    };
    let dur_ms = if duration_secs.is_finite() {
        (duration_secs.max(0.0) * 1000.0) as u64
    } else {
        0
    };
    let true_queue_index = if s.queue.is_empty() {
        0
    } else {
        s.queue_index.unwrap_or(0).min(s.queue.len() - 1)
    };
    let (queue_song_ids, queue_window_start, queue_index) =
        if s.queue.len() > MAX_CONNECT_QUEUE_SONG_IDS {
            let total = s.queue.len();
            let half = MAX_CONNECT_QUEUE_SONG_IDS / 2;
            let id_win_start = true_queue_index
                .saturating_sub(half)
                .min(total - MAX_CONNECT_QUEUE_SONG_IDS);
            let id_win_end = id_win_start + MAX_CONNECT_QUEUE_SONG_IDS;
            let ids = s.queue[id_win_start..id_win_end]
                .iter()
                .map(|t| t.id.clone())
                .collect();
            (ids, id_win_start, true_queue_index - id_win_start)
        } else {
            let ids = s.queue.iter().map(|t| t.id.clone()).collect();
            (ids, 0, true_queue_index)
        };
    let (queue_tracks, queue_tracks_offset) =
        build_connect_queue_window_with_offset(&s.queue, true_queue_index);
    PlaybackSnapshot {
        song_id: s.current_track.as_ref().map(|t| t.id.clone()),
        title: s.current_track.as_ref().map(|t| t.title.clone()),
        artist: s.current_track.as_ref().map(|t| t.artist.clone()),
        album: s.current_track.as_ref().and_then(|t| t.album.clone()),
        cover_art_id: s
            .current_track
            .as_ref()
            .and_then(|t| t.cover_art_id.clone()),
        is_playing: s.status.is_playing(),
        position_ms: pos_ms,
        duration_ms: dur_ms,
        queue_song_ids,
        queue_index,
        queue_window_start,
        volume: sanitize_volume(s.volume),
        is_pending_discovery: s.current_track.as_ref().is_some_and(|t| t.is_discovery),
        updated_at_unix: now_ms / 1000,
        updated_at_ms: now_ms,
        shuffle: s.shuffle,
        repeat_mode: ui_repeat_to_connect(s.repeat),
        muted: s.muted,
        queue_tracks,
        queue_tracks_offset,
        endless: s.endless,
    }
}

/// Builds a `PlaybackSnapshot` from current player signals for `WS /api/ws/connect`.
pub fn build_connect_snapshot(player: PlayerContext) -> PlaybackSnapshot {
    let s = player.state_signal().peek().clone();
    let pos = *player.position_signal().peek();
    let dur = *player.duration_signal().peek();
    build_connect_snapshot_from_parts(&s, pos, dur, now_epoch_ms())
}

#[cfg(feature = "web")]
type AudioEventListener = (
    &'static str,
    wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
);

/// Web Audio API gain graph attached to the `<audio>` element for same-origin streams.
/// Supports >1.0x positive ReplayGain boosts and click-free 20ms exponential gain ramps.
#[cfg(feature = "web")]
struct WebAudioGainGraph {
    ctx: web_sys::AudioContext,
    _source: web_sys::MediaElementAudioSourceNode,
    gain: web_sys::GainNode,
}

#[cfg(feature = "web")]
enum GainStage {
    /// Waiting for the first same-origin playback gesture before attaching `AudioContext`.
    Uninit,
    /// Active Web Audio API graph (`MediaElementAudioSourceNode -> GainNode -> destination`).
    Active(WebAudioGainGraph),
    /// Disabled after `AudioContext` creation/wiring failure; falls back to `audio.set_volume`.
    Unavailable,
}

/// Persistent HTML5 `<audio>` engine handle (browser-only).
/// Removes EVERY registered DOM event listener (both `<audio>` and `window` lifecycle hooks)
/// BEFORE calling `pause()` / `set_src("")` in `Drop` so unmounting on sign-out can never
/// fire a callback into a dropped WASM closure.
#[cfg(feature = "web")]
struct WebAudioEngine {
    audio: web_sys::HtmlAudioElement,
    gain_stage: Rc<RefCell<GainStage>>,
    load_gen: Rc<Cell<u64>>,
    loaded_track_id: Rc<RefCell<Option<String>>>,
    pending_seek_secs: Rc<Cell<Option<f64>>>,
    pending_transfer_seek: Rc<Cell<Option<f64>>>,
    pending_restore: Rc<RefCell<Option<PendingRestore>>>,
    pending_restore_autoplay_gen: Rc<Cell<Option<u64>>>,
    last_session_save_ms: Rc<Cell<f64>>,
    scrobble: Rc<RefCell<ScrobbleTracker>>,
    listeners: Vec<AudioEventListener>,
    window_listeners: Vec<AudioEventListener>,
}

#[cfg(feature = "web")]
impl Drop for WebAudioEngine {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        if let Some(window) = web_sys::window() {
            for (name, cb) in &self.window_listeners {
                let _ = window
                    .remove_event_listener_with_callback(name, cb.as_ref().unchecked_ref());
            }
        }
        // Detach all audio listeners before pause()/set_src("") so no dropped closures run.
        for (name, cb) in &self.listeners {
            let _ = self
                .audio
                .remove_event_listener_with_callback(name, cb.as_ref().unchecked_ref());
        }
        let _ = self.audio.pause();
        self.audio.set_src("");
        if let GainStage::Active(graph) = std::mem::replace(&mut *self.gain_stage.borrow_mut(), GainStage::Unavailable) {
            let _ = graph.ctx.close();
        }
    }
}

/// Outcome of attempting to lazily build the Web Audio API gain graph.
#[cfg(feature = "web")]
enum GainGraphInit {
    /// `AudioContext` is running and wired to `MediaElementAudioSourceNode -> GainNode -> destination`.
    Ready(WebAudioGainGraph),
    /// Browser autoplay policy kept the newly created `AudioContext` suspended (non-running);
    /// closed without attaching `<audio>` so playback remains audible via fallback `audio.volume`
    /// until a genuine user gesture attaches the graph.
    Deferred,
}

/// Resumes an already-attached Web Audio `AudioContext` whenever it is not `Running`
/// (covering both `Suspended` and Safari's `"interrupted"` state).
#[cfg(feature = "web")]
fn resume_active_audio_context(gain_stage: &RefCell<GainStage>) {
    if let GainStage::Active(graph) = &*gain_stage.borrow() {
        if graph.ctx.state() != web_sys::AudioContextState::Running {
            let _ = graph.ctx.resume();
        }
    }
}

/// Applies the effective volume and ReplayGain multiplier to `WebAudioEngine`.
///
/// For same-origin streams (e.g. `/api/navidrome-proxy/rest/stream.view`), lazily attaches a
/// Web Audio API `MediaElementAudioSourceNode -> GainNode -> destination` graph on a genuine
/// user playback gesture (ONLY if `AudioContext` starts `Running`), keeps `audio.volume = 1.0`,
/// and smoothly ramps gain with a 20ms time constant.
///
/// For cross-origin streams (when `NAVIDROME_PUBLIC_URL` points to another origin), non-gesture
/// reload restores, or if `AudioContext` initialization fails, NEVER attaches
/// `MediaElementAudioSourceNode` (avoiding CORS or suspended-context silence) and cleanly falls
/// back to `audio.set_volume((user_volume * rg_linear).clamp(0.0, 1.0))`.
#[cfg(feature = "web")]
fn apply_web_gain(
    engine: &WebAudioEngine,
    state: &PlayerState,
    stream_url: Option<&str>,
    allow_init_graph: bool,
) {
    let (rg_linear, effective_gain) = compute_web_effective_gain(state);

    if allow_init_graph && matches!(*engine.gain_stage.borrow(), GainStage::Uninit) {
        let page_origin = web_sys::window().and_then(|w| w.location().origin().ok());
        if let Some(url) = stream_url.filter(|u| is_same_origin_stream_url(u, page_origin.as_deref())) {
            let _ = url;
            match build_web_audio_gain_graph(&engine.audio, effective_gain) {
                Ok(GainGraphInit::Ready(graph)) => {
                    engine.audio.set_volume(1.0);
                    *engine.gain_stage.borrow_mut() = GainStage::Active(graph);
                }
                Ok(GainGraphInit::Deferred) => {
                    // Leave `GainStage::Uninit` so a subsequent user gesture can attach cleanly.
                }
                Err(err) => {
                    warn!("Web Audio GainNode unavailable, falling back to audio.volume: {err}");
                    *engine.gain_stage.borrow_mut() = GainStage::Unavailable;
                }
            }
        }
    }

    match &*engine.gain_stage.borrow() {
        GainStage::Active(graph) => {
            if graph.ctx.state() != web_sys::AudioContextState::Running {
                let _ = graph.ctx.resume();
            }
            engine.audio.set_volume(1.0);
            engine.audio.set_muted(state.muted);
            let now = graph.ctx.current_time();
            let param = graph.gain.gain();
            let _ = param.cancel_scheduled_values(now);
            let _ = param.set_target_at_time(effective_gain, now, 0.02);
        }
        GainStage::Uninit | GainStage::Unavailable => {
            let fallback_vol = (sanitize_volume(state.volume) * rg_linear).clamp(0.0, 1.0);
            engine.audio.set_volume(f64::from(fallback_vol));
            engine.audio.set_muted(state.muted);
        }
    }
}

#[cfg(feature = "web")]
fn build_web_audio_gain_graph(
    audio: &web_sys::HtmlAudioElement,
    initial_gain: f32,
) -> Result<GainGraphInit, String> {
    let ctx = web_sys::AudioContext::new()
        .map_err(|e| format!("AudioContext::new failed: {e:?}"))?;
    if ctx.state() != web_sys::AudioContextState::Running {
        let _ = ctx.resume();
    }
    if ctx.state() != web_sys::AudioContextState::Running {
        // Never call `create_media_element_source` on a non-running AudioContext, or browser
        // autoplay policy will permanently mute the <audio> element until resumed.
        let _ = ctx.close();
        return Ok(GainGraphInit::Deferred);
    }
    let source = ctx
        .create_media_element_source(audio)
        .map_err(|e| format!("createMediaElementSource failed: {e:?}"))?;
    let gain = ctx
        .create_gain()
        .map_err(|e| format!("createGain failed: {e:?}"))?;
    gain.gain().set_value(initial_gain);
    source
        .connect_with_audio_node(&gain)
        .map_err(|e| format!("source.connect(gain) failed: {e:?}"))?;
    gain.connect_with_audio_node(&ctx.destination())
        .map_err(|e| format!("gain.connect(destination) failed: {e:?}"))?;
    Ok(GainGraphInit::Ready(WebAudioGainGraph {
        ctx,
        _source: source,
        gain,
    }))
}

/// Fetches OpenSubsonic `replayGain` metadata in the background when the active local track
/// originated from a server DTO without ReplayGain tags (Library Songs, Discovery Triage,
/// Contextual Mix, restored session, or Connect handoff) and smoothly ramps GainNode on arrival.
#[cfg(feature = "web")]
fn spawn_web_replay_gain_hydration(
    engine: &WebAudioEngine,
    state_snap: &PlayerState,
    nav: Option<&NavidromeSessionInfo>,
    mut player_state: Signal<PlayerState>,
    expected_gen: u64,
) {
    if state_snap.remote_device_id.is_some()
        || state_snap.replay_gain_mode == ReplayGainMode::Off
    {
        return;
    }
    let Some(track) = state_snap.current_track.as_ref() else {
        return;
    };
    if track.replay_gain.is_some() || track.id.is_empty() {
        return;
    }
    let Some(info) = nav else {
        return;
    };

    let info_owned = info.clone();
    let song_id = track.id.clone();
    let gen_ref = Rc::clone(&engine.load_gen);
    let gain_stage_ref = Rc::clone(&engine.gain_stage);
    let audio_ref = engine.audio.clone();
    spawn(async move {
        if let Ok(Some(fetched)) = crate::navidrome_web::fetch_song(&info_owned, &song_id).await {
            let Some(rg) = fetched.replay_gain else {
                return;
            };
            if gen_ref.get() != expected_gen {
                return;
            }
            let updated_snap = {
                let mut w = player_state.write();
                if w.remote_device_id.is_none()
                    && w.current_track.as_ref().is_some_and(|t| t.id == song_id)
                {
                    if let Some(ref mut cur) = w.current_track {
                        cur.replay_gain = Some(rg);
                    }
                    for q in &mut w.queue {
                        if q.id == song_id && q.replay_gain.is_none() {
                            q.replay_gain = Some(rg);
                        }
                    }
                    Some(w.clone())
                } else {
                    None
                }
            };
            if let Some(snap) = updated_snap {
                let (rg_linear, effective_gain) = compute_web_effective_gain(&snap);
                match &*gain_stage_ref.borrow() {
                    GainStage::Active(graph) => {
                        if graph.ctx.state() != web_sys::AudioContextState::Running {
                            let _ = graph.ctx.resume();
                        }
                        let now = graph.ctx.current_time();
                        let param = graph.gain.gain();
                        let _ = param.cancel_scheduled_values(now);
                        let _ = param.set_target_at_time(effective_gain, now, 0.02);
                    }
                    GainStage::Uninit | GainStage::Unavailable => {
                        let fallback_vol =
                            (sanitize_volume(snap.volume) * rg_linear).clamp(0.0, 1.0);
                        audio_ref.set_volume(f64::from(fallback_vol));
                    }
                }
            }
        }
    });
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn persist_engine_session_now(
    auth: Auth,
    audio: &web_sys::HtmlAudioElement,
    loaded_track_id: &RefCell<Option<String>>,
    pending_seek_secs: &Cell<Option<f64>>,
    pending_restore: &RefCell<Option<PendingRestore>>,
    pending_restore_autoplay_gen: &Cell<Option<u64>>,
    load_gen: &Cell<u64>,
    last_session_save_ms: &Cell<f64>,
    player_state: Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    connect_devices: Signal<Vec<ConnectDevice>>,
    local_device_id: Signal<String>,
) {
    let user_id = auth.peek_user_id().unwrap_or_default();
    let state = player_state.peek().clone();
    // Never overwrite local per-tab sessionStorage with a mirrored remote device's queue.
    if state.remote_device_id.is_some() {
        return;
    }
    let cur_id = state.current_track.as_ref().map(|t| t.id.as_str());
    let live_pos = if let Some(pending) = pending_seek_secs.get() {
        pending
    } else if let Some(ref restore) = *pending_restore.borrow() {
        restore.position_secs
    } else if loaded_track_id.borrow().as_deref() == cur_id
        && audio.ready_state() >= 1
        && audio.current_time().is_finite()
    {
        audio.current_time().max(0.0)
    } else {
        *position_secs.peek()
    };
    let dur = *duration_secs.peek();
    let remote_active =
        is_remote_connect_device_active(&connect_devices.peek(), &local_device_id.peek());
    let restore_wants_autoplay = pending_restore
        .borrow()
        .as_ref()
        .is_some_and(|r| r.autoplay)
        || pending_restore_autoplay_gen.get() == Some(load_gen.get());
    let now_f64 = js_sys::Date::now();
    let built = build_persisted_web_session(
        &user_id,
        &state,
        live_pos,
        dur,
        remote_active,
        restore_wants_autoplay,
        now_f64 as i64,
    );
    save_web_session(built.as_ref());
    last_session_save_ms.set(now_f64);
}

#[cfg(feature = "web")]
fn persist_from_engine(
    auth: Auth,
    engine: &WebAudioEngine,
    player_state: Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    connect_devices: Signal<Vec<ConnectDevice>>,
    local_device_id: Signal<String>,
) {
    persist_engine_session_now(
        auth,
        &engine.audio,
        &engine.loaded_track_id,
        &engine.pending_seek_secs,
        &engine.pending_restore,
        &engine.pending_restore_autoplay_gen,
        &engine.load_gen,
        &engine.last_session_save_ms,
        player_state,
        position_secs,
        duration_secs,
        connect_devices,
        local_device_id,
    );
}

#[cfg(feature = "web")]
struct EndedListenerGuard {
    audio: web_sys::HtmlAudioElement,
    cb: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

#[cfg(feature = "web")]
impl Drop for EndedListenerGuard {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        let _ = self
            .audio
            .remove_event_listener_with_callback("ended", self.cb.as_ref().unchecked_ref());
    }
}

/// Host provider mounting `PlayerContext`, `WebStudioContext`, HTML5 `<audio>`,
/// `WS /api/downloads/updates`, `WS /api/ws/connect`, and initial bootstrap/discovery data.
#[component]
pub fn WebStudioProvider(children: Element) -> Element {
    let auth = use_auth();

    // Hydrate persisted preferences (localStorage) and per-tab playback session (sessionStorage)
    // synchronously BEFORE Connect pushes its initial snapshot so other devices never see the
    // queue vanish across a page reload. Reject and clear any session owned by a different user.
    let initial_hydrated = use_hook(|| {
        let prefs = load_web_prefs();
        let current_uid = auth.peek_user_id();
        let session = match load_web_session() {
            Some(sess) if persisted_session_matches_user(&sess, current_uid.as_deref()) => {
                Some(sess)
            }
            Some(_) => {
                clear_persisted_web_session();
                None
            }
            None => None,
        };
        Rc::new(std::cell::RefCell::new(Some(hydrate_initial_player_state(
            prefs,
            session,
            current_uid.as_deref(),
        ))))
    });
    let mut init_taken = initial_hydrated.borrow_mut().take();
    let mut player_state = use_signal(|| {
        init_taken
            .as_mut()
            .map(|b| std::mem::take(&mut b.0))
            .unwrap_or_default()
    });
    let mut position_secs = use_signal(|| init_taken.as_ref().map(|b| b.1).unwrap_or(0.0));
    let mut duration_secs = use_signal(|| init_taken.as_ref().map(|b| b.2).unwrap_or(0.0));
    #[cfg(feature = "web")]
    let initial_pending_restore = init_taken.and_then(|b| b.3);

    let bootstrap = use_signal(|| None::<ClientBootstrap>);
    let bootstrap_loaded = use_signal(|| false);
    let browse_loaded = use_signal(|| false);
    let triage_loaded = use_signal(|| false);
    let mixes_loaded = use_signal(|| false);
    let culture_loaded = use_signal(|| false);
    let upgrades_loaded = use_signal(|| false);
    let downloads_loaded = use_signal(|| false);
    let connect_devices = use_signal(Vec::<ConnectDevice>::new);
    let connect_status = use_signal(|| ConnectHubStatus::Connecting);
    let local_device_id = use_signal(load_or_create_device_id);
    let local_device_name = use_signal(load_or_detect_device_name);
    let mut controlled_device_id = use_signal(|| None::<String>);
    let connect_outbound = use_signal(|| None::<UnboundedSender<ConnectClientMessage>>);
    let mut connect_ui_action = use_signal(|| None::<Callback<ConnectUiAction>>);
    let mut suppressed_auto_remote_id = use_signal(|| None::<String>);
    let mut remote_queue_window_offset = use_signal(|| 0usize);
    let mut local_backup = use_signal(|| None::<LocalPlaybackBackup>);
    #[cfg_attr(not(feature = "web"), allow(unused_mut, unused_variables))]
    let mut remote_vol_debounce_gen = use_signal(|| 0u64);
    #[cfg_attr(not(feature = "web"), allow(unused_mut, unused_variables))]
    let mut local_vol_publish_gen = use_signal(|| 0u64);
    let downloads = use_signal::<HashMap<String, DownloadProgress>>(HashMap::new);
    let downloads_drawer_open = use_signal(|| false);
    let downloads_toggle_ref = use_signal(|| None::<Rc<MountedData>>);
    let outdated = use_signal(|| false);
    let acquire_states = use_signal::<HashMap<String, AcquireTrackState>>(HashMap::new);
    let manual_choice_modal = use_signal(|| None::<ManualChoiceModalState>);
    let pending_drops = use_signal(PendingDropQueue::new);
    let in_flight_triage = use_signal(HashSet::<String>::new);
    let optimistic_kept = use_signal(HashSet::<String>::new);
    let guard_modal = use_signal(|| None::<GuardModalState>);
    let guard_modal_loading = use_signal(|| None::<PlayerTrack>);
    let album_guard_modal = use_signal(|| None::<AlbumGuardModalState>);
    let album_guard_modal_loading = use_signal(|| None::<AlbumGuardLoading>);
    let deleted_song_ids = use_signal(Vec::<String>::new);
    let deleted_album_ids = use_signal(Vec::<String>::new);
    let playlist_modal = use_signal(|| None::<PlaylistModalState>);
    let dropped_queue_backup = use_signal(|| None::<(String, usize, PlayerTrack)>);
    let share_modal = use_signal(|| None::<ShareModalTarget>);
    let inspected_track = use_signal(|| None::<PlayerTrack>);
    let drawer_tab = use_signal(|| None::<DrawerTab>);
    let cmdk_open = use_signal(|| false);
    let toast_notice = use_signal(|| None::<String>);
    let toast_gen = use_signal(|| 0u64);
    let playlists = use_signal(Vec::<SubsonicPlaylistSummary>::new);
    let playlists_refresh_tick = use_signal(|| 0u64);
    let selected_playlist_id = use_signal(|| None::<String>);
    let recent_albums = use_signal(Vec::<SubsonicAlbumSummary>::new);
    let starred_tracks = use_signal(Vec::<PlayerTrack>::new);
    let triage_tracks = use_signal(Vec::<DiscoveryTrack>::new);
    let mut pending_discovery_songs =
        use_signal::<HashMap<String, (String, Option<u32>)>>(HashMap::new);
    let discovery_lifetimes = use_signal::<HashMap<String, u32>>(HashMap::new);
    let contextual_mixes = use_signal(Vec::<ContextualMixSummary>::new);
    let contextual_mixes_gen = use_signal(|| 0u64);
    let contextual_mixes_refresh_tick = use_signal(|| 0u64);
    let mix_refresh_tick = use_signal(|| 0u64);
    let committed_drops = use_signal(Vec::<(u64, String, Option<String>)>::new);
    let culture_profile = use_signal(UserCultureProfile::default);
    let curation_overrides = use_signal::<HashMap<String, TrackCurationOverride>>(HashMap::new);
    let lyrics = use_signal(Vec::<TrackLyrics>::new);
    let lyrics_song_id = use_signal(|| None::<String>);
    let lyrics_loading = use_signal(|| false);
    let lyrics_fetched = use_signal(|| false);
    let lyrics_req_id = use_signal(|| 0u64);
    let lyrics_error = use_signal(|| None::<String>);
    let mut seek_revision = use_signal(|| 0u64);
    let inspector_guard_preview = use_signal(|| None::<DeleteGuardPreview>);
    let inspector_guard_loading = use_signal(|| false);
    let guard_preview_req_id = use_signal(|| 0u64);
    let mut transfer_gen = use_signal(|| 0u64);
    let search_query_override = use_signal(|| None::<String>);
    let archival_upgrades = use_signal(Vec::<ArchivalUpgradeJob>::new);
    let library_import_event =
        use_signal(|| None::<shared::library_import::LibraryImportEvent>);
    let live_weather_location = use_signal(load_live_weather_location);
    let ws_connected = use_signal(|| false);
    let server_epoch = use_signal(|| None::<String>);
    let applied_revisions = use_signal(DomainRevisions::default);
    let dirty_domains = use_signal(HashSet::<StateDomain>::new);
    let library_rev = use_signal(|| 0u64);
    let playlists_rev = use_signal(|| 0u64);
    let mixes_rev = use_signal(|| 0u64);
    let discovery_rev = use_signal(|| 0u64);
    let curation_rev = use_signal(|| 0u64);
    let settings_rev = use_signal(|| 0u64);
    let discovery_progress = use_signal(|| None::<DiscoveryProgress>);
    let mixes_valid_until_unix_ms = use_signal(|| None::<i64>);
    let mixes_last_local_clock = use_signal(|| None::<(u8, u8)>);
    let session_gen = use_signal(|| 0u64);
    let settings_ctx = try_use_context::<ui::Settings>();
    let mut resume_on_endless_append = use_signal(|| None::<u64>);
    let mut endless_in_flight = use_signal(|| false);
    let mut endless_cooldown = use_signal(|| None::<(u64, EndlessFeel, i64)>);
    let mut endless_empty_key = use_signal(|| None::<(u64, String, EndlessFeel)>);
    let mut last_synced_endless_settings = use_signal(|| None::<(bool, EndlessFeel)>);

    #[allow(unused_mut)]
    let mut auto_download_signal = use_signal(|| None::<shared::download::AutoDownloadEvent>);
    use_context_provider(|| AutoDownloadSignal(auto_download_signal));
    use_context_provider(|| ui::LiveDiscoverySync {
        progress: discovery_progress,
        ws_connected,
    });

    let studio = use_context_provider(|| WebStudioContext {
        bootstrap,
        bootstrap_loaded,
        browse_loaded,
        triage_loaded,
        mixes_loaded,
        culture_loaded,
        upgrades_loaded,
        downloads_loaded,
        connect_devices,
        connect_status,
        local_device_id,
        local_device_name,
        controlled_device_id,
        connect_outbound,
        connect_ui_action,
        downloads,
        downloads_drawer_open,
        downloads_toggle_ref,
        outdated,
        acquire_states,
        manual_choice_modal,
        pending_drops,
        in_flight_triage,
        optimistic_kept,
        guard_modal,
        guard_modal_loading,
        album_guard_modal,
        album_guard_modal_loading,
        deleted_song_ids,
        deleted_album_ids,
        playlist_modal,
        dropped_queue_backup,
        share_modal,
        inspected_track,
        drawer_tab,
        cmdk_open,
        toast_notice,
        toast_gen,
        playlists,
        playlists_refresh_tick,
        selected_playlist_id,
        recent_albums,
        starred_tracks,
        triage_tracks,
        pending_discovery_songs,
        discovery_lifetimes,
        contextual_mixes,
        contextual_mixes_gen,
        contextual_mixes_refresh_tick,
        mix_refresh_tick,
        committed_drops,
        culture_profile,
        curation_overrides,
        lyrics,
        lyrics_song_id,
        lyrics_loading,
        lyrics_fetched,
        lyrics_req_id,
        lyrics_error,
        inspector_guard_preview,
        inspector_guard_loading,
        guard_preview_req_id,
        transfer_gen,
        search_query_override,
        archival_upgrades,
        library_import_event,
        live_weather_location,
        ws_connected,
        server_epoch,
        applied_revisions,
        dirty_domains,
        library_rev,
        playlists_rev,
        mixes_rev,
        discovery_rev,
        curation_rev,
        settings_rev,
        discovery_progress,
        mixes_valid_until_unix_ms,
        mixes_last_local_clock,
        session_gen,
        settings: settings_ctx,
    });

    // Browser HTML5 <audio> engine
    #[cfg(feature = "web")]
    let audio_handle: Rc<Option<WebAudioEngine>> = use_hook(|| {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;

        let Ok(audio) = web_sys::HtmlAudioElement::new() else {
            return Rc::new(None);
        };
        audio.set_preload("auto");
        {
            let init_st = player_state.peek();
            audio.set_volume(f64::from(sanitize_volume(init_st.volume)));
            audio.set_muted(init_st.muted);
        }

        let runtime = dioxus::core::Runtime::current();
        let scope_id = dioxus::core::current_scope_id();
        let gain_stage = Rc::new(RefCell::new(GainStage::Uninit));
        let load_gen = Rc::new(Cell::new(0u64));
        let loaded_track_id = Rc::new(RefCell::new(None::<String>));
        let pending_seek_secs = Rc::new(Cell::new(None::<f64>));
        let pending_transfer_seek = Rc::new(Cell::new(None::<f64>));
        let pending_restore = Rc::new(RefCell::new(initial_pending_restore));
        let pending_restore_autoplay_gen = Rc::new(Cell::new(None::<u64>));
        let last_session_save_ms = Rc::new(Cell::new(0.0f64));
        let scrobble = Rc::new(RefCell::new(ScrobbleTracker::default()));
        let mut listeners: Vec<AudioEventListener> = Vec::new();
        let mut window_listeners: Vec<AudioEventListener> = Vec::new();

        // timeupdate -> isolated progress signals + monotonic scrobble submission + throttled session save
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            let scrobble_ref = Rc::clone(&scrobble);
            let rt = Rc::clone(&runtime);
            let boot_sig = bootstrap;
            let state_sig = player_state;
            let mut pos_sig = position_secs;
            let mut dur_sig = duration_secs;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded || pending_seek_ref.get().is_some() {
                    return;
                }
                let ct = audio_ref.current_time();
                let dur = audio_ref.duration();
                let scrobble_song_id = scrobble_ref.borrow_mut().on_timeupdate(ct, dur);

                let (suppressed_song, nav_for_scrobble) = rt.in_scope(scope_id, || {
                    if studio_ref.controlled_device_id.peek().is_some() {
                        return (None, None);
                    }
                    if ct.is_finite() {
                        pos_sig.set(ct.max(0.0));
                    }
                    if dur.is_finite() && dur > 0.0 {
                        dur_sig.set(dur);
                    }

                    let now_ms = js_sys::Date::now();
                    if now_ms - last_save_ref.get() >= SESSION_TIMEUPDATE_SAVE_INTERVAL_MS {
                        persist_engine_session_now(
                            auth,
                            &audio_ref,
                            &loaded_ref,
                            &pending_seek_ref,
                            &pending_restore_ref,
                            &pending_autoplay_ref,
                            &load_gen_ref,
                            &last_save_ref,
                            state_sig,
                            pos_sig,
                            dur_sig,
                            studio_ref.connect_devices,
                            studio_ref.local_device_id,
                        );
                    }

                    let active_is_discovery = state_sig
                        .peek()
                        .current_track
                        .as_ref()
                        .is_some_and(|t| t.is_discovery);
                    let suppressed = scrobble_song_id.as_ref().and_then(|sid| {
                        (active_is_discovery || studio_ref.is_pending_discovery_song(sid))
                            .then(|| sid.clone())
                    });
                    if suppressed.is_some() {
                        (suppressed, None)
                    } else {
                        let nav = scrobble_song_id.as_ref().and_then(|_| {
                            boot_sig.peek().as_ref().and_then(|b| b.navidrome.clone())
                        });
                        (None, nav)
                    }
                });

                if let Some(suppressed_id) = suppressed_song {
                    scrobble_ref
                        .borrow_mut()
                        .mark_discovery_if_matching(&suppressed_id);
                } else if let (Some(song_id), Some(nav)) = (scrobble_song_id, nav_for_scrobble) {
                    wasm_bindgen_futures::spawn_local(async move {
                        crate::navidrome_web::send_scrobble(&nav, &song_id, true).await;
                    });
                }
            });
            let _ = audio
                .add_event_listener_with_callback("timeupdate", cb.as_ref().unchecked_ref());
            listeners.push(("timeupdate", cb));
        }

        // loadedmetadata -> accurate duration + deferred seek + reload auto-resume
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let gain_stage_ref = Rc::clone(&gain_stage);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let mut pos_sig = position_secs;
            let mut dur_sig = duration_secs;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }

                rt.in_scope(scope_id, || {
                    if studio_ref.controlled_device_id.peek().is_some() {
                        return;
                    }
                    let dur = audio_ref.duration();
                    let applied_seek = pending_seek.take().map(|target_secs| {
                        let clamped = if dur.is_finite() && dur > 0.0 {
                            target_secs.clamp(0.0, dur)
                        } else {
                            target_secs.max(0.0)
                        };
                        audio_ref.set_current_time(clamped);
                        clamped
                    });
                    let cur_gen = load_gen_ref.get();
                    let should_auto_resume = pending_autoplay_ref.get() == Some(cur_gen);
                    if should_auto_resume {
                        pending_autoplay_ref.set(None);
                    }

                    if dur.is_finite() && dur > 0.0 {
                        dur_sig.set(dur);
                    }
                    if let Some(clamped) = applied_seek {
                        pos_sig.set(clamped);
                    }

                    if should_auto_resume {
                        let remote_active = is_remote_connect_device_active(
                            &studio_ref.connect_devices.peek(),
                            &studio_ref.local_device_id.peek(),
                        );
                        if remote_active {
                            if state_sig.peek().status == PlaybackStatus::Loading {
                                state_sig.write().status = PlaybackStatus::Paused;
                            }
                            persist_engine_session_now(
                                auth,
                                &audio_ref,
                                &loaded_ref,
                                &pending_seek,
                                &pending_restore_ref,
                                &pending_autoplay_ref,
                                &load_gen_ref,
                                &last_save_ref,
                                state_sig,
                                pos_sig,
                                dur_sig,
                                studio_ref.connect_devices,
                                studio_ref.local_device_id,
                            );
                        } else {
                            resume_active_audio_context(&gain_stage_ref);
                            match audio_ref.play() {
                                Ok(promise) => {
                                    let mut st = state_sig;
                                    let gen_check = Rc::clone(&load_gen_ref);
                                    let audio_for_err = audio_ref.clone();
                                    let loaded_for_err = Rc::clone(&loaded_ref);
                                    let seek_for_err = Rc::clone(&pending_seek);
                                    let restore_for_err = Rc::clone(&pending_restore_ref);
                                    let autoplay_for_err = Rc::clone(&pending_autoplay_ref);
                                    let save_for_err = Rc::clone(&last_save_ref);
                                    spawn(async move {
                                        if wasm_bindgen_futures::JsFuture::from(promise)
                                            .await
                                            .is_err()
                                            && gen_check.get() == cur_gen
                                            && studio_ref.controlled_device_id.peek().is_none()
                                            && st.peek().status.is_active()
                                        {
                                            {
                                                let mut w = st.write();
                                                w.status = PlaybackStatus::Paused;
                                                w.autoplay_blocked = true;
                                            }
                                            persist_engine_session_now(
                                                auth,
                                                &audio_for_err,
                                                &loaded_for_err,
                                                &seek_for_err,
                                                &restore_for_err,
                                                &autoplay_for_err,
                                                &gen_check,
                                                &save_for_err,
                                                st,
                                                pos_sig,
                                                dur_sig,
                                                studio_ref.connect_devices,
                                                studio_ref.local_device_id,
                                            );
                                        }
                                    });
                                }
                                Err(_) => {
                                    {
                                        let mut w = state_sig.write();
                                        w.status = PlaybackStatus::Paused;
                                        w.autoplay_blocked = true;
                                    }
                                    persist_engine_session_now(
                                        auth,
                                        &audio_ref,
                                        &loaded_ref,
                                        &pending_seek,
                                        &pending_restore_ref,
                                        &pending_autoplay_ref,
                                        &load_gen_ref,
                                        &last_save_ref,
                                        state_sig,
                                        pos_sig,
                                        dur_sig,
                                        studio_ref.connect_devices,
                                        studio_ref.local_device_id,
                                    );
                                }
                            }
                        }
                    }
                });
            });
            let _ = audio
                .add_event_listener_with_callback("loadedmetadata", cb.as_ref().unchecked_ref());
            listeners.push(("loadedmetadata", cb));
        }

        // playing -> mark Playing, clear autoplay_blocked, persist session, and send
        // OpenSubsonic now-playing scrobble ONCE per play (suppressed for discovery previews)
        {
            let audio_ref = audio.clone();
            let gain_stage_ref = Rc::clone(&gain_stage);
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            let scrobble_ref = Rc::clone(&scrobble);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let pos_sig = position_secs;
            let dur_sig = duration_secs;
            let boot_sig = bootstrap;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }
                // Release RefMut immediately before touching any Dioxus signal or async task.
                let now_playing_song_id = scrobble_ref.borrow_mut().on_playing();

                let (suppressed_song, nav_for_scrobble) = rt.in_scope(scope_id, || {
                    if studio_ref.controlled_device_id.peek().is_some() {
                        let _ = audio_ref.pause();
                        return (None, None);
                    }
                    resume_active_audio_context(&gain_stage_ref);
                    {
                        let mut w = state_sig.write();
                        w.status = PlaybackStatus::Playing;
                        w.autoplay_blocked = false;
                    }
                    persist_engine_session_now(
                        auth,
                        &audio_ref,
                        &loaded_ref,
                        &pending_seek_ref,
                        &pending_restore_ref,
                        &pending_autoplay_ref,
                        &load_gen_ref,
                        &last_save_ref,
                        state_sig,
                        pos_sig,
                        dur_sig,
                        studio_ref.connect_devices,
                        studio_ref.local_device_id,
                    );

                    let active_is_discovery = state_sig
                        .peek()
                        .current_track
                        .as_ref()
                        .is_some_and(|t| t.is_discovery);
                    let suppressed = now_playing_song_id.as_ref().and_then(|sid| {
                        (active_is_discovery || studio_ref.is_pending_discovery_song(sid))
                            .then(|| sid.clone())
                    });
                    if suppressed.is_some() {
                        (suppressed, None)
                    } else {
                        let nav = now_playing_song_id.as_ref().and_then(|_| {
                            boot_sig.peek().as_ref().and_then(|b| b.navidrome.clone())
                        });
                        (None, nav)
                    }
                });

                if let Some(suppressed_id) = suppressed_song {
                    scrobble_ref
                        .borrow_mut()
                        .mark_discovery_if_matching(&suppressed_id);
                } else if let (Some(song_id), Some(nav)) = (now_playing_song_id, nav_for_scrobble) {
                    wasm_bindgen_futures::spawn_local(async move {
                        crate::navidrome_web::send_scrobble(&nav, &song_id, false).await;
                    });
                }
            });
            let _ =
                audio.add_event_listener_with_callback("playing", cb.as_ref().unchecked_ref());
            listeners.push(("playing", cb));
        }

        // waiting -> Buffering
        {
            let loaded_ref = Rc::clone(&loaded_track_id);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }
                rt.in_scope(scope_id, || {
                    if studio_ref.controlled_device_id.peek().is_some() {
                        return;
                    }
                    if state_sig.peek().status.is_active() {
                        state_sig.write().status = PlaybackStatus::Buffering;
                    }
                });
            });
            let _ =
                audio.add_event_listener_with_callback("waiting", cb.as_ref().unchecked_ref());
            listeners.push(("waiting", cb));
        }

        // pause -> Paused (if not already ended/cleared) + persist session immediately
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_restore_ref = Rc::clone(&pending_restore);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let load_gen_ref = Rc::clone(&load_gen);
            let last_save_ref = Rc::clone(&last_session_save_ms);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let pos_sig = position_secs;
            let dur_sig = duration_secs;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded || audio_ref.ended() {
                    return;
                }
                rt.in_scope(scope_id, || {
                    if studio_ref.controlled_device_id.peek().is_some() {
                        return;
                    }
                    if matches!(
                        state_sig.peek().status,
                        PlaybackStatus::Playing | PlaybackStatus::Buffering
                    ) {
                        state_sig.write().status = PlaybackStatus::Paused;
                        persist_engine_session_now(
                            auth,
                            &audio_ref,
                            &loaded_ref,
                            &pending_seek_ref,
                            &pending_restore_ref,
                            &pending_autoplay_ref,
                            &load_gen_ref,
                            &last_save_ref,
                            state_sig,
                            pos_sig,
                            dur_sig,
                            studio_ref.connect_devices,
                            studio_ref.local_device_id,
                        );
                    }
                });
            });
            let _ = audio.add_event_listener_with_callback("pause", cb.as_ref().unchecked_ref());
            listeners.push(("pause", cb));
        }

        // error -> PlaybackStatus::Error (only for actively loaded track)
        {
            let audio_ref = audio.clone();
            let loaded_ref = Rc::clone(&loaded_track_id);
            let pending_seek_ref = Rc::clone(&pending_seek_secs);
            let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
            let rt = Rc::clone(&runtime);
            let mut state_sig = player_state;
            let studio_ref = studio;
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded || audio_ref.src().is_empty() {
                    return;
                }
                rt.in_scope(scope_id, || {
                    if studio_ref.controlled_device_id.peek().is_some() {
                        return;
                    }
                    pending_autoplay_ref.set(None);
                    pending_seek_ref.set(None);
                    let msg = match audio_ref.error().map(|e| e.code()) {
                        Some(2) => "Network error while streaming track".to_string(),
                        Some(3) => "Audio decoding error".to_string(),
                        Some(4) => "Unsupported audio source or unreachable Navidrome".to_string(),
                        _ => "Playback error".to_string(),
                    };
                    let mut w = state_sig.write();
                    w.status = PlaybackStatus::Error(msg);
                    w.autoplay_blocked = false;
                });
            });
            let _ = audio.add_event_listener_with_callback("error", cb.as_ref().unchecked_ref());
            listeners.push(("error", cb));
        }

        // Synchronous page lifecycle persistence (`pagehide` and `beforeunload`)
        if let Some(window) = web_sys::window() {
            for event_name in ["pagehide", "beforeunload"] {
                let audio_ref = audio.clone();
                let loaded_ref = Rc::clone(&loaded_track_id);
                let pending_seek_ref = Rc::clone(&pending_seek_secs);
                let pending_restore_ref = Rc::clone(&pending_restore);
                let pending_autoplay_ref = Rc::clone(&pending_restore_autoplay_gen);
                let load_gen_ref = Rc::clone(&load_gen);
                let last_save_ref = Rc::clone(&last_session_save_ms);
                let rt = Rc::clone(&runtime);
                let state_sig = player_state;
                let pos_sig = position_secs;
                let dur_sig = duration_secs;
                let studio_ref = studio;
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    rt.in_scope(scope_id, || {
                        persist_engine_session_now(
                            auth,
                            &audio_ref,
                            &loaded_ref,
                            &pending_seek_ref,
                            &pending_restore_ref,
                            &pending_autoplay_ref,
                            &load_gen_ref,
                            &last_save_ref,
                            state_sig,
                            pos_sig,
                            dur_sig,
                            studio_ref.connect_devices,
                            studio_ref.local_device_id,
                        );
                    });
                });
                let _ = window.add_event_listener_with_callback(
                    event_name,
                    cb.as_ref().unchecked_ref(),
                );
                window_listeners.push((event_name, cb));
            }
        }

        Rc::new(Some(WebAudioEngine {
            audio,
            gain_stage,
            load_gen,
            loaded_track_id,
            pending_seek_secs,
            pending_transfer_seek,
            pending_restore,
            pending_restore_autoplay_gen,
            last_session_save_ms,
            scrobble,
            listeners,
            window_listeners,
        }))
    });

    // Re-evaluate ReplayGain only when the queue's playback-source tuple actually changes
    // (e.g. `set_album_source` called right after `play_queue` on a single-track album under
    // `ReplayGainMode::Auto`), avoiding redundant gain updates on unrelated `player_state` writes.
    #[cfg(feature = "web")]
    {
        let audio_for_rg_ctx = Rc::clone(&audio_handle);
        let source_ctx_memo = use_memo(move || {
            let st = player_state.read();
            (
                st.source_album_id.clone(),
                st.source_playlist_id.clone(),
                st.source_mix_slug.clone(),
            )
        });
        use_effect(move || {
            let _ = source_ctx_memo.read();
            if let Some(engine) = audio_for_rg_ctx.as_ref() {
                let st = player_state.peek().clone();
                if st.remote_device_id.is_none() && st.current_track.is_some() {
                    apply_web_gain(engine, &st, None, false);
                }
            }
        });
    }

    // Keep O(1) pending discovery lookup map synchronized with `triage_tracks`, `optimistic_kept`,
    // and `discovery_lifetimes`, and normalize any matching tracks already in `player_state` or
    // loaded in `WebAudioEngine` (covers Navidrome setups where `ReportRealPath` is disabled).
    #[cfg(feature = "web")]
    let audio_for_triage_sync = Rc::clone(&audio_handle);
    use_effect(move || {
        let triage = triage_tracks.read();
        let kept = optimistic_kept.read();
        let lifetimes = discovery_lifetimes.read();
        let mut next_map: HashMap<String, (String, Option<u32>)> = HashMap::new();
        for dt in triage.iter() {
            if let Some(sid) = dt.song_id.as_deref().filter(|s| !s.is_empty()) {
                if !kept.contains(&dt.id) && !kept.contains(sid) {
                    let days = discovery_track_days_remaining(dt, &lifetimes);
                    next_map.insert(sid.to_string(), (dt.id.clone(), days));
                }
            }
        }
        drop(triage);
        drop(kept);
        drop(lifetimes);

        if *pending_discovery_songs.peek() != next_map {
            pending_discovery_songs.set(next_map.clone());
        }

        if next_map.is_empty() {
            return;
        }

        let overrides = curation_overrides.peek();
        let is_overridden_non_discovery = |sid: &str| {
            overrides.get(sid).and_then(|ov| ov.is_discovery) == Some(false)
        };
        let track_needs_norm = |t: &PlayerTrack| {
            !t.id.is_empty()
                && !is_overridden_non_discovery(&t.id)
                && next_map.get(&t.id).is_some_and(|(_, days)| {
                    !t.is_discovery
                        || t.discovery_track_id.is_none()
                        || t.days_remaining != *days
                })
        };
        let needs_update = {
            let st = player_state.peek();
            st.current_track.as_ref().is_some_and(track_needs_norm)
                || st.queue.iter().any(track_needs_norm)
        };
        if needs_update {
            let mut st = player_state.write();
            let normalize_one = |t: &mut PlayerTrack| {
                if t.id.is_empty() || is_overridden_non_discovery(&t.id) {
                    return;
                }
                if let Some((disc_id, days)) = next_map.get(&t.id) {
                    t.is_discovery = true;
                    if t.discovery_track_id.is_none() {
                        t.discovery_track_id = Some(disc_id.clone());
                    }
                    t.days_remaining = *days;
                }
            };
            if let Some(ref mut cur) = st.current_track {
                normalize_one(cur);
            }
            for item in &mut st.queue {
                normalize_one(item);
            }
        }

        #[cfg(feature = "web")]
        if let Some(engine) = audio_for_triage_sync.as_ref() {
            if let Some(loaded_id) = engine.loaded_track_id.borrow().clone() {
                if !is_overridden_non_discovery(&loaded_id) && next_map.contains_key(&loaded_id) {
                    engine
                        .scrobble
                        .borrow_mut()
                        .mark_discovery_if_matching(&loaded_id);
                }
            }
            if needs_update {
                persist_from_engine(
                    auth,
                    engine,
                    player_state,
                    position_secs,
                    duration_secs,
                    studio.connect_devices,
                    studio.local_device_id,
                );
            }
        }
    });

    // Command dispatcher driving PlayerState + HTML5 <audio> (or routing to a controlled remote device)
    #[cfg(feature = "web")]
    let audio_for_cmd = Rc::clone(&audio_handle);
    let dispatcher = use_callback(move |mut cmd: PlayerCommand| {
        // Intercept ALL playback commands when in Soulbeet Connect Remote Control Mode
        // and forward them to the controlled sibling device.
        if let Some(target_id) = controlled_device_id.peek().clone() {
            let mut studio = studio;
            let target_name = player_state
                .peek()
                .remote_device_name
                .clone()
                .unwrap_or_else(|| "remote device".to_string());
            let win_offset = *remote_queue_window_offset.peek();
            match cmd {
                PlayerCommand::TogglePlayPause => {
                    let next_playing = !player_state.peek().status.is_playing();
                    let cur_pos_ms = (*position_secs.peek() * 1000.0).max(0.0) as u64;
                    let now_ms = now_epoch_ms();
                    {
                        let mut st = player_state.write();
                        if st.current_track.is_some() || !st.queue.is_empty() {
                            st.status = if next_playing {
                                PlaybackStatus::Playing
                            } else {
                                PlaybackStatus::Paused
                            };
                        }
                    }
                    {
                        let mut list = studio.connect_devices.write();
                        if let Some(dev) = list.iter_mut().find(|d| d.device_id == target_id) {
                            if let Some(ref mut snap) = dev.snapshot {
                                snap.is_playing = next_playing;
                                snap.position_ms = cur_pos_ms;
                                snap.updated_at_ms = now_ms;
                                snap.updated_at_unix = now_ms / 1000;
                            }
                        }
                    }
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::TogglePlay,
                    });
                }
                PlayerCommand::Next => {
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::Next,
                    });
                }
                PlayerCommand::Previous => {
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::Previous,
                    });
                }
                PlayerCommand::Seek(secs) => {
                    if !secs.is_finite() {
                        return;
                    }
                    let dur = *duration_secs.peek();
                    let clamped = sanitize_position(secs, dur);
                    let pos_ms = (clamped * 1000.0).round() as u64;
                    let now_ms = now_epoch_ms();
                    position_secs.set(clamped);
                    {
                        let mut list = studio.connect_devices.write();
                        if let Some(dev) = list.iter_mut().find(|d| d.device_id == target_id) {
                            if let Some(ref mut snap) = dev.snapshot {
                                snap.position_ms = pos_ms;
                                snap.updated_at_ms = now_ms;
                                snap.updated_at_unix = now_ms / 1000;
                            }
                        }
                    }
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::Seek {
                            position_ms: pos_ms,
                        },
                    });
                }
                PlayerCommand::SetVolume(vol) => {
                    if !vol.is_finite() {
                        return;
                    }
                    let clamped = vol.clamp(0.0, 1.0);
                    {
                        let mut st = player_state.write();
                        st.volume = clamped;
                        if clamped > 0.0 {
                            st.muted = false;
                        }
                    }
                    #[cfg(feature = "web")]
                    {
                        let next_gen = remote_vol_debounce_gen.peek().wrapping_add(1);
                        remote_vol_debounce_gen.set(next_gen);
                        let target_for_vol = target_id.clone();
                        spawn(async move {
                            gloo_timers::future::TimeoutFuture::new(80).await;
                            if *remote_vol_debounce_gen.peek() == next_gen
                                && controlled_device_id.peek().as_deref()
                                    == Some(target_for_vol.as_str())
                            {
                                studio.send_connect(ConnectClientMessage::SendCommand {
                                    target_device_id: target_for_vol,
                                    command: ConnectCommand::SetVolume { volume: clamped },
                                });
                            }
                        });
                    }
                    #[cfg(not(feature = "web"))]
                    {
                        studio.send_connect(ConnectClientMessage::SendCommand {
                            target_device_id: target_id,
                            command: ConnectCommand::SetVolume { volume: clamped },
                        });
                    }
                }
                PlayerCommand::ToggleMute => {
                    let next_muted = !player_state.peek().muted;
                    player_state.write().muted = next_muted;
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::SetMute { muted: next_muted },
                    });
                }
                PlayerCommand::ToggleShuffle => {
                    let next_shuffle = !player_state.peek().shuffle;
                    player_state.write().shuffle = next_shuffle;
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::SetShuffle {
                            enabled: next_shuffle,
                        },
                    });
                }
                PlayerCommand::CycleRepeat => {
                    let next_repeat = player_state.peek().repeat.cycle();
                    player_state.write().repeat = next_repeat;
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::SetRepeat {
                            mode: ui_repeat_to_connect(next_repeat),
                        },
                    });
                }
                PlayerCommand::RemoveFromQueue(idx) => {
                    let remote_index = {
                        let devices = studio.connect_devices.peek();
                        let snap = devices
                            .iter()
                            .find(|d| d.device_id == target_id)
                            .and_then(|d| d.snapshot.as_ref());
                        resolve_remote_queue_index(snap, win_offset, idx)
                    };
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::RemoveFromQueue {
                            index: remote_index,
                        },
                    });
                }
                PlayerCommand::RemoveTrackFromQueue(song_id) => {
                    if !song_id.trim().is_empty() {
                        let matching_indices: Vec<usize> = player_state
                            .peek()
                            .queue
                            .iter()
                            .enumerate()
                            .filter_map(|(i, t)| (t.id == song_id).then_some(i))
                            .collect();
                        let remote_indices: Vec<usize> = {
                            let devices = studio.connect_devices.peek();
                            let snap = devices
                                .iter()
                                .find(|d| d.device_id == target_id)
                                .and_then(|d| d.snapshot.as_ref());
                            matching_indices
                                .into_iter()
                                .rev()
                                .map(|idx| resolve_remote_queue_index(snap, win_offset, idx))
                                .collect()
                        };
                        for remote_index in remote_indices {
                            studio.send_connect(ConnectClientMessage::SendCommand {
                                target_device_id: target_id.clone(),
                                command: ConnectCommand::RemoveFromQueue {
                                    index: remote_index,
                                },
                            });
                        }
                    }
                }
                PlayerCommand::RemoveUpcomingTrackFromQueue(_) => {}
                PlayerCommand::EnqueueNext(track) => {
                    if !track.id.is_empty() {
                        studio.send_connect(ConnectClientMessage::SendCommand {
                            target_device_id: target_id,
                            command: ConnectCommand::EnqueueNext {
                                song_ids: vec![track.id],
                            },
                        });
                        studio.show_toast(format!("Queued next on {target_name}"));
                    }
                }
                PlayerCommand::EnqueueLast(track) => {
                    if !track.id.is_empty() {
                        studio.send_connect(ConnectClientMessage::SendCommand {
                            target_device_id: target_id,
                            command: ConnectCommand::EnqueueLast {
                                song_ids: vec![track.id],
                            },
                        });
                        studio.show_toast(format!("Added to queue on {target_name}"));
                    }
                }
                PlayerCommand::PlayTrack(track) => {
                    if !track.id.is_empty() {
                        studio.send_connect(ConnectClientMessage::SendCommand {
                            target_device_id: target_id,
                            command: ConnectCommand::LoadQueue {
                                song_ids: vec![track.id],
                                start_index: 0,
                                start_position_ms: 0,
                                autoplay: true,
                            },
                        });
                        studio.show_toast(format!("Playing on {target_name}"));
                    }
                }
                PlayerCommand::PlayQueue {
                    tracks,
                    start_index,
                } => {
                    // Clicking an existing row inside Queue Drawer dispatches PlayQueue with the
                    // current mirrored queue; detect that cleanly and send JumpToQueueIndex!
                    let same_as_mirrored_queue = {
                        let cur_q = &player_state.peek().queue;
                        cur_q.len() == tracks.len()
                            && !cur_q.is_empty()
                            && cur_q.iter().zip(tracks.iter()).all(|(a, b)| a.id == b.id)
                    };
                    if same_as_mirrored_queue && start_index < tracks.len() {
                        let remote_index = {
                            let devices = studio.connect_devices.peek();
                            let snap = devices
                                .iter()
                                .find(|d| d.device_id == target_id)
                                .and_then(|d| d.snapshot.as_ref());
                            resolve_remote_queue_index(snap, win_offset, start_index)
                        };
                        studio.send_connect(ConnectClientMessage::SendCommand {
                            target_device_id: target_id,
                            command: ConnectCommand::JumpToQueueIndex {
                                index: remote_index,
                            },
                        });
                    } else {
                        let (song_ids, resolved_start) =
                            collect_playable_song_ids(&tracks, start_index);
                        if !song_ids.is_empty() {
                            studio.send_connect(ConnectClientMessage::SendCommand {
                                target_device_id: target_id,
                                command: ConnectCommand::LoadQueue {
                                    song_ids,
                                    start_index: resolved_start,
                                    start_position_ms: 0,
                                    autoplay: true,
                                },
                            });
                            studio.show_toast(format!("Playing on {target_name}"));
                        }
                    }
                }
                PlayerCommand::LoadQueue {
                    tracks,
                    start_index,
                    autoplay,
                } => {
                    let (song_ids, resolved_start) =
                        collect_playable_song_ids(&tracks, start_index);
                    if !song_ids.is_empty() {
                        studio.send_connect(ConnectClientMessage::SendCommand {
                            target_device_id: target_id,
                            command: ConnectCommand::LoadQueue {
                                song_ids,
                                start_index: resolved_start,
                                start_position_ms: 0,
                                autoplay,
                            },
                        });
                        if autoplay {
                            studio.show_toast(format!("Playing on {target_name}"));
                        }
                    }
                }
                PlayerCommand::SetOfflineOnly(enabled) => {
                    player_state.write().offline_only = enabled;
                }
                PlayerCommand::SetReplayGainMode(mode) => {
                    player_state.write().replay_gain_mode = mode;
                    if let Some(ref mut backup) = *local_backup.write() {
                        backup.state.replay_gain_mode = mode;
                    }
                    #[cfg(feature = "web")]
                    {
                        let preamp = player_state.peek().replay_gain_preamp_db;
                        save_web_replay_gain_prefs(
                            mode,
                            preamp,
                            local_backup.peek().as_ref().map(|b| &b.state),
                        );
                    }
                }
                PlayerCommand::SetReplayGainPreampDb(preamp_db) => {
                    let sanitized = sanitize_preamp_db(preamp_db);
                    player_state.write().replay_gain_preamp_db = sanitized;
                    if let Some(ref mut backup) = *local_backup.write() {
                        backup.state.replay_gain_preamp_db = sanitized;
                    }
                    #[cfg(feature = "web")]
                    {
                        let mode = player_state.peek().replay_gain_mode;
                        save_web_replay_gain_prefs(
                            mode,
                            sanitized,
                            local_backup.peek().as_ref().map(|b| &b.state),
                        );
                    }
                }
                PlayerCommand::SetEndless(enabled) => {
                    player_state.write().endless = enabled;
                    studio.send_connect(ConnectClientMessage::SendCommand {
                        target_device_id: target_id,
                        command: ConnectCommand::SetEndless { enabled },
                    });
                }
                PlayerCommand::TrackEnded
                | PlayerCommand::ClearQueue
                | PlayerCommand::MoveQueueItem { .. }
                | PlayerCommand::SetEndlessFeel(_)
                | PlayerCommand::AppendEndless { .. }
                | PlayerCommand::RefreshEndless
                | PlayerCommand::PromoteToManual(_)
                | PlayerCommand::SetEndlessLoading(_) => {}
            }
            return;
        }

        // Normalize incoming tracks against pending discovery IDs (handles ReportRealPath=false).
        match &mut cmd {
            PlayerCommand::PlayTrack(t)
            | PlayerCommand::EnqueueNext(t)
            | PlayerCommand::EnqueueLast(t) => {
                studio.normalize_pending_discovery_track(t);
            }
            PlayerCommand::PlayQueue { tracks, .. } | PlayerCommand::LoadQueue { tracks, .. } => {
                for t in tracks.iter_mut() {
                    studio.normalize_pending_discovery_track(t);
                }
            }
            _ => {}
        }

        #[cfg(feature = "web")]
        let (prev_track_id, prev_queue_index) = {
            let st = player_state.peek();
            (
                st.current_track.as_ref().map(|t| t.id.clone()),
                st.queue_index,
            )
        };
        let (prev_had_next_for_eof, prev_endless_eof_gen) = {
            let st = player_state.peek();
            (st.has_next_track(), st.queue_generation)
        };

        let mut pos = *position_secs.peek();
        let mut dur = *duration_secs.peek();
        let (prev_pos, prev_dur) = (pos, dur);

        player_state
            .write()
            .apply_local_command(&cmd, &mut pos, &mut dur);

        // EOF safety net: if a track ended naturally or the user skipped Next at the tail of the
        // queue while Endless is on and Repeat is off, arm a one-shot auto-advance so the
        // incoming refill starts immediately.
        match &cmd {
            PlayerCommand::TrackEnded | PlayerCommand::Next => {
                let st = player_state.peek();
                if !prev_had_next_for_eof
                    && st.endless
                    && st.repeat == RepeatMode::Off
                    && st.status == PlaybackStatus::Paused
                    && st.current_track.is_some()
                {
                    resume_on_endless_append.set(Some(prev_endless_eof_gen));
                }
            }
            PlayerCommand::AppendEndless {
                tracks,
                expected_generation,
            } => {
                if resume_on_endless_append
                    .peek()
                    .is_some_and(|wait_gen| wait_gen == *expected_generation)
                {
                    resume_on_endless_append.set(None);
                    if !tracks.is_empty() {
                        let _ = player_state
                            .write()
                            .advance_after_endless_append(&mut pos, &mut dur);
                    }
                }
            }
            PlayerCommand::PlayTrack(_)
            | PlayerCommand::PlayQueue { .. }
            | PlayerCommand::LoadQueue { .. }
            | PlayerCommand::TogglePlayPause
            | PlayerCommand::Previous
            | PlayerCommand::ClearQueue
            | PlayerCommand::SetEndless(false)
                if resume_on_endless_append.peek().is_some() =>
            {
                resume_on_endless_append.set(None);
            }
            _ => {}
        }

        if (pos - prev_pos).abs() > f64::EPSILON {
            position_secs.set(pos);
        }
        if (dur - prev_dur).abs() > f64::EPSILON {
            duration_secs.set(dur);
        }
        if matches!(cmd, PlayerCommand::Seek(_))
            || (matches!(cmd, PlayerCommand::Previous) && (pos - prev_pos).abs() > f64::EPSILON)
        {
            let next = seek_revision.peek().wrapping_add(1);
            seek_revision.set(next);
        }
        if matches!(
            cmd,
            PlayerCommand::PlayTrack(_)
                | PlayerCommand::PlayQueue { .. }
                | PlayerCommand::LoadQueue { .. }
                | PlayerCommand::ClearQueue
                | PlayerCommand::RemoveFromQueue(_)
                | PlayerCommand::MoveQueueItem { .. }
                | PlayerCommand::RemoveTrackFromQueue(_)
                | PlayerCommand::RemoveUpcomingTrackFromQueue(_)
                | PlayerCommand::EnqueueNext(_)
                | PlayerCommand::EnqueueLast(_)
                | PlayerCommand::SetEndless(_)
                | PlayerCommand::AppendEndless { .. }
                | PlayerCommand::RefreshEndless
                | PlayerCommand::PromoteToManual(_)
        ) {
            let next = transfer_gen.peek().wrapping_add(1);
            transfer_gen.set(next);
        }

        #[cfg(feature = "web")]
        if let Some(engine) = audio_for_cmd.as_ref() {
            let audio = &engine.audio;
            let next_state = player_state.peek().clone();
            let next_track_id = next_state.current_track.as_ref().map(|t| t.id.clone());
            let active_slot_removed = matches!(
                &cmd,
                PlayerCommand::RemoveFromQueue(idx) if prev_queue_index == Some(*idx)
            ) || matches!(
                &cmd,
                PlayerCommand::RemoveTrackFromQueue(id)
                    if !id.is_empty() && prev_track_id.as_deref() == Some(id.as_str())
            );
            let track_changed = next_track_id != prev_track_id
                || active_slot_removed
                || matches!(
                    cmd,
                    PlayerCommand::PlayTrack(_)
                        | PlayerCommand::PlayQueue { .. }
                        | PlayerCommand::LoadQueue { .. }
                        | PlayerCommand::TrackEnded
                );

            // Persist user preferences immediately when changed.
            if matches!(
                cmd,
                PlayerCommand::SetVolume(_)
                    | PlayerCommand::ToggleMute
                    | PlayerCommand::ToggleShuffle
                    | PlayerCommand::CycleRepeat
                    | PlayerCommand::SetReplayGainMode(_)
                    | PlayerCommand::SetReplayGainPreampDb(_)
            ) {
                save_web_prefs(&next_state);
            }

            // If the user toggles play/pause on the restored track before bootstrap returns
            // Subsonic credentials, update `pending_restore.autoplay` instead of failing with a
            // missing-Navidrome error.
            let waiting_for_bootstrap_restore = matches!(cmd, PlayerCommand::TogglePlayPause)
                && bootstrap.peek().is_none()
                && engine
                    .pending_restore
                    .borrow()
                    .as_ref()
                    .is_some_and(|r| Some(r.track_id.as_str()) == next_track_id.as_deref());

            if waiting_for_bootstrap_restore {
                let wants_play = next_state.status.is_active();
                if let Some(ref mut restore) = *engine.pending_restore.borrow_mut() {
                    restore.autoplay = wants_play;
                }
                if !wants_play {
                    engine.pending_restore_autoplay_gen.set(None);
                    let _ = audio.pause();
                } else if player_state.peek().status == PlaybackStatus::Playing {
                    player_state.write().status = PlaybackStatus::Loading;
                }
                persist_from_engine(
                    auth,
                    engine,
                    player_state,
                    position_secs,
                    duration_secs,
                    studio.connect_devices,
                    studio.local_device_id,
                );
                return;
            }

            // Cancel any pending reload restore on user playback transitions so manual actions
            // are never overwritten when bootstrap or loadedmetadata completes.
            if matches!(
                cmd,
                PlayerCommand::PlayTrack(_)
                    | PlayerCommand::PlayQueue { .. }
                    | PlayerCommand::LoadQueue { .. }
                    | PlayerCommand::TogglePlayPause
                    | PlayerCommand::Next
                    | PlayerCommand::TrackEnded
                    | PlayerCommand::Previous
                    | PlayerCommand::ClearQueue
            ) || (active_slot_removed
                && matches!(
                    cmd,
                    PlayerCommand::RemoveFromQueue(_) | PlayerCommand::RemoveTrackFromQueue(_)
                ))
            {
                let had_pending_restore = take_pending_restore(&engine.pending_restore).is_some();
                let had_restore_autoplay = engine.pending_restore_autoplay_gen.take().is_some();
                if !matches!(cmd, PlayerCommand::TogglePlayPause)
                    && (had_pending_restore || had_restore_autoplay)
                {
                    engine.pending_seek_secs.set(None);
                }
            }

            match &cmd {
                PlayerCommand::SetVolume(_)
                | PlayerCommand::ToggleMute
                | PlayerCommand::SetReplayGainMode(_)
                | PlayerCommand::SetReplayGainPreampDb(_)
                | PlayerCommand::ToggleShuffle => {
                    let current_src = audio.src();
                    let has_src = engine.loaded_track_id.borrow().is_some()
                        && !current_src.trim().is_empty();
                    apply_web_gain(
                        engine,
                        &next_state,
                        has_src.then_some(current_src.as_str()),
                        has_src,
                    );
                    if matches!(cmd, PlayerCommand::SetReplayGainMode(_)) {
                        spawn_web_replay_gain_hydration(
                            engine,
                            &next_state,
                            bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                            player_state,
                            engine.load_gen.get(),
                        );
                    }
                }
                PlayerCommand::Seek(secs) => {
                    if secs.is_finite() {
                        if let Some(ref mut restore) = *engine.pending_restore.borrow_mut() {
                            restore.position_secs = pos;
                        }
                        if audio.ready_state() >= 1 {
                            engine.pending_seek_secs.set(None);
                            audio.set_current_time(pos);
                        } else {
                            engine.pending_seek_secs.set(Some(pos));
                        }
                    }
                }
                PlayerCommand::ClearQueue => {
                    clear_web_audio(engine);
                }
                PlayerCommand::MoveQueueItem { .. }
                | PlayerCommand::SetEndless(_)
                | PlayerCommand::SetEndlessFeel(_)
                | PlayerCommand::RefreshEndless
                | PlayerCommand::PromoteToManual(_)
                | PlayerCommand::SetEndlessLoading(_) => {}
                PlayerCommand::AppendEndless { .. } => {
                    if track_changed && next_state.status == PlaybackStatus::Loading {
                        if let Some(track) = next_state.current_track.as_ref() {
                            let is_disc = track.is_discovery
                                || studio.is_pending_discovery_song(&track.id);
                            start_web_audio_track(
                                engine,
                                track,
                                is_disc,
                                bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                                &mut player_state,
                                studio,
                                true,
                                None,
                            );
                        }
                    }
                }
                PlayerCommand::LoadQueue { autoplay, .. } => {
                    let initial_seek = engine.pending_transfer_seek.take();
                    if next_state.current_track.is_none() {
                        clear_web_audio(engine);
                    } else if let Some(track) = next_state.current_track.as_ref() {
                        let is_disc = track.is_discovery
                            || studio.is_pending_discovery_song(&track.id);
                        start_web_audio_track(
                            engine,
                            track,
                            is_disc,
                            bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                            &mut player_state,
                            studio,
                            *autoplay,
                            initial_seek,
                        );
                    }
                }
                PlayerCommand::TogglePlayPause => {
                    if next_state.current_track.is_none() {
                        clear_web_audio(engine);
                    } else if next_state.status == PlaybackStatus::Paused {
                        // Pause cleanly without resetting `audio.src` (also handles Loading/Buffering -> Paused).
                        let _ = audio.pause();
                    } else if next_state.status == PlaybackStatus::Playing {
                        let loaded_matches = engine
                            .loaded_track_id
                            .borrow()
                            .as_deref()
                            .is_some_and(|id| Some(id) == next_track_id.as_deref());
                        if !loaded_matches {
                            if let Some(track) = next_state.current_track.as_ref() {
                                let is_disc = track.is_discovery
                                    || studio.is_pending_discovery_song(&track.id);
                                start_web_audio_track(
                                    engine,
                                    track,
                                    is_disc,
                                    bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                                    &mut player_state,
                                    studio,
                                    true,
                                    (pos > 0.0).then_some(pos),
                                );
                            }
                        } else {
                            if audio.ready_state() >= 1 {
                                if let Some(target) = engine.pending_seek_secs.take() {
                                    let d = audio.duration();
                                    let clamped = if d.is_finite() && d > 0.0 {
                                        target.clamp(0.0, d)
                                    } else {
                                        target.max(0.0)
                                    };
                                    audio.set_current_time(clamped);
                                }
                            }
                            let current_src = audio.src();
                            apply_web_gain(engine, &next_state, Some(current_src.as_str()), true);
                            let expected_gen = engine.load_gen.get();
                            let gen_ref = Rc::clone(&engine.load_gen);
                            if let Ok(promise) = audio.play() {
                                let mut st = player_state;
                                let mut studio_for_play = studio;
                                spawn(async move {
                                    if let Err(js_err) =
                                        wasm_bindgen_futures::JsFuture::from(promise).await
                                    {
                                        if gen_ref.get() == expected_gen
                                            && st.peek().status == PlaybackStatus::Playing
                                        {
                                            let blocked = is_not_allowed_error(&js_err);
                                            {
                                                let mut w = st.write();
                                                w.status = PlaybackStatus::Paused;
                                                if blocked {
                                                    w.autoplay_blocked = true;
                                                }
                                            }
                                            if blocked {
                                                studio_for_play.show_toast(
                                                    "Tap Play to allow audio in this browser tab",
                                                );
                                            }
                                        }
                                    }
                                });
                            }
                        }
                    } else if next_state.status == PlaybackStatus::Loading {
                        if let Some(track) = next_state.current_track.as_ref() {
                            let is_disc = track.is_discovery
                                || studio.is_pending_discovery_song(&track.id);
                            start_web_audio_track(
                                engine,
                                track,
                                is_disc,
                                bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                                &mut player_state,
                                studio,
                                true,
                                (pos > 0.0).then_some(pos),
                            );
                        }
                    }
                }
                _ => {
                    if next_state.current_track.is_none() {
                        clear_web_audio(engine);
                    } else if track_changed && next_state.status == PlaybackStatus::Paused {
                        // Track changed while Paused (e.g. removed active track while paused):
                        // clear stale audio source so resuming later loads the new track cleanly.
                        clear_web_audio(engine);
                    } else if track_changed && next_state.status == PlaybackStatus::Loading {
                        if let Some(track) = next_state.current_track.as_ref() {
                            let is_disc = track.is_discovery
                                || studio.is_pending_discovery_song(&track.id);
                            start_web_audio_track(
                                engine,
                                track,
                                is_disc,
                                bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                                &mut player_state,
                                studio,
                                true,
                                None,
                            );
                        }
                    } else if matches!(cmd, PlayerCommand::Previous) && !track_changed {
                        engine.pending_seek_secs.set(None);
                        if audio.ready_state() >= 1 {
                            audio.set_current_time(pos);
                        }
                    } else if next_state.status == PlaybackStatus::Paused {
                        if matches!(cmd, PlayerCommand::Next | PlayerCommand::TrackEnded) {
                            engine.pending_seek_secs.set(None);
                        }
                        let _ = audio.pause();
                    }
                }
            }

            if matches!(
                cmd,
                PlayerCommand::PlayTrack(_)
                    | PlayerCommand::PlayQueue { .. }
                    | PlayerCommand::LoadQueue { .. }
                    | PlayerCommand::TogglePlayPause
                    | PlayerCommand::Next
                    | PlayerCommand::TrackEnded
                    | PlayerCommand::Previous
                    | PlayerCommand::Seek(_)
                    | PlayerCommand::EnqueueNext(_)
                    | PlayerCommand::EnqueueLast(_)
                    | PlayerCommand::RemoveFromQueue(_)
                    | PlayerCommand::MoveQueueItem { .. }
                    | PlayerCommand::RemoveTrackFromQueue(_)
                    | PlayerCommand::RemoveUpcomingTrackFromQueue(_)
                    | PlayerCommand::ClearQueue
                    | PlayerCommand::SetEndless(_)
                    | PlayerCommand::AppendEndless { .. }
                    | PlayerCommand::RefreshEndless
                    | PlayerCommand::PromoteToManual(_)
            ) {
                persist_from_engine(
                    auth,
                    engine,
                    player_state,
                    position_secs,
                    duration_secs,
                    studio.connect_devices,
                    studio.local_device_id,
                );
            }
        }
    });

    // Attach `ended` listener with explicit Drop guard and active Dioxus Runtime scope.
    #[cfg(feature = "web")]
    {
        let audio_for_ended = Rc::clone(&audio_handle);
        let _ended_guard = use_hook(move || {
            use wasm_bindgen::closure::Closure;
            use wasm_bindgen::JsCast;
            let engine = audio_for_ended.as_ref().as_ref()?;
            let runtime = dioxus::core::Runtime::current();
            let scope_id = dioxus::core::current_scope_id();
            let loaded_ref = Rc::clone(&engine.loaded_track_id);
            let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                let is_loaded = loaded_ref.borrow().is_some();
                if !is_loaded {
                    return;
                }
                runtime.in_scope(scope_id, || {
                    dispatcher.call(PlayerCommand::TrackEnded);
                });
            });
            let _ = engine
                .audio
                .add_event_listener_with_callback("ended", cb.as_ref().unchecked_ref());
            Some(Rc::new(EndedListenerGuard {
                audio: engine.audio.clone(),
                cb,
            }))
        });
    }

    let player_ctx = PlayerContext::new(player_state, position_secs, duration_secs, dispatcher);

    // Sync `endless_enabled` and `endless_feel` from `UserSettings` into `PlayerState` on load
    // and whenever `StateDomain::Settings` refreshes user settings.
    use_effect(move || {
        let Some(settings) = settings_ctx else {
            return;
        };
        let Some(user_settings) = settings.get() else {
            return;
        };
        let target_enabled = user_settings.endless_enabled;
        let target_feel = EndlessFeel::from_str_lossy(&user_settings.endless_feel);
        let pair = (target_enabled, target_feel);
        if last_synced_endless_settings.peek().as_ref() == Some(&pair) {
            return;
        }
        last_synced_endless_settings.set(Some(pair));

        if controlled_device_id.peek().is_some() {
            if let Some(ref mut backup) = *local_backup.write() {
                backup.state.endless = target_enabled;
                backup.state.endless_feel = target_feel;
            }
            return;
        }

        let (cur_enabled, cur_feel) = {
            let st = player_state.peek();
            (st.endless, st.endless_feel)
        };
        if cur_enabled != target_enabled {
            dispatcher.call(PlayerCommand::SetEndless(target_enabled));
        }
        if cur_feel != target_feel {
            dispatcher.call(PlayerCommand::SetEndlessFeel(target_feel));
        }
    });

    // Proactive single-flight Endless queue refill when local remaining tracks drop at or below
    // the configured trigger threshold (default 2). Includes cooldown and empty-result guards
    // so tiny/empty libraries or transient errors never spin-loop.
    use_effect(move || {
        let (
            endless,
            endless_feel,
            repeat,
            is_remote,
            offline_only,
            queue_gen,
            queue_len,
            queue_index,
            remaining,
            current_track_id,
            status_eligible,
        ) = {
            let st = player_state.read();
            let waiting_eof = resume_on_endless_append.read().is_some();
            (
                st.endless,
                st.endless_feel,
                st.repeat,
                st.remote_device_id.is_some(),
                st.offline_only,
                st.queue_generation,
                st.queue.len(),
                st.queue_index,
                st.remaining_tracks_after_current(),
                st.current_track
                    .as_ref()
                    .map(|t| t.id.clone())
                    .filter(|id| !id.trim().is_empty()),
                matches!(st.status, PlaybackStatus::Playing | PlaybackStatus::Loading)
                    || waiting_eof,
            )
        };
        let _ = (queue_len, queue_index);
        let in_flight = *endless_in_flight.read();
        let user_settings = settings_ctx.and_then(|s| s.get());
        let trigger_remaining = user_settings
            .as_ref()
            .map(|s| s.endless_trigger_remaining.clamp(1, 10) as usize)
            .unwrap_or(2);
        let batch_size = user_settings
            .as_ref()
            .map(|s| s.endless_batch_size.clamp(1, 20) as usize)
            .unwrap_or(5);
        let include_discovery = user_settings
            .as_ref()
            .map(|s| s.endless_include_discovery)
            .unwrap_or(false);

        if !endless
            || repeat != RepeatMode::Off
            || is_remote
            || offline_only
            || !status_eligible
            || in_flight
            || remaining > trigger_remaining
            || auth.peek_user_id().is_none()
        {
            return;
        }
        let Some(cur_id) = current_track_id else {
            return;
        };

        if endless_empty_key
            .peek()
            .as_ref()
            .is_some_and(|(g, id, f)| *g == queue_gen && *id == cur_id && *f == endless_feel)
        {
            return;
        }
        let now_ms = now_epoch_ms();
        if endless_cooldown
            .peek()
            .is_some_and(|(g, f, until)| g == queue_gen && f == endless_feel && now_ms < until)
        {
            return;
        }

        let req = {
            let st = player_state.peek();
            let mut recent_played_ids: Vec<String> = Vec::with_capacity(10);
            recent_played_ids.push(cur_id.clone());
            for id in &st.recent_played_ids {
                if recent_played_ids.len() >= 10 {
                    break;
                }
                if !id.trim().is_empty() && !recent_played_ids.contains(id) {
                    recent_played_ids.push(id.clone());
                }
            }
            let mut exclude_seen: HashSet<String> = HashSet::new();
            let mut exclude_song_ids: Vec<String> = Vec::new();
            let deleted_ids = studio.deleted_song_ids.peek().clone();
            let pending_drop_ids: Vec<String> = studio
                .pending_drops
                .peek()
                .hidden_ids()
                .map(str::to_string)
                .collect();
            for id in st
                .queue
                .iter()
                .map(|t| t.id.as_str())
                .chain(st.session_history_ids.iter().map(String::as_str))
                .chain(deleted_ids.iter().map(String::as_str))
                .chain(pending_drop_ids.iter().map(String::as_str))
            {
                let trimmed = id.trim();
                if !trimmed.is_empty() && exclude_seen.insert(trimmed.to_string()) {
                    exclude_song_ids.push(trimmed.to_string());
                }
            }
            EndlessRequest {
                recent_played_ids,
                recent_skipped_ids: st.recent_skipped_ids.clone(),
                exclude_song_ids,
                feel: Some(endless_feel),
                count: Some(batch_size),
                include_discovery: Some(include_discovery),
            }
        };

        endless_in_flight.set(true);
        dispatcher.call(PlayerCommand::SetEndlessLoading(true));

        let expected_gen = queue_gen;
        let cur_id_for_key = cur_id;
        spawn(async move {
            let res = auth.call(api::endless_next(req)).await;
            endless_in_flight.set(false);
            dispatcher.call(PlayerCommand::SetEndlessLoading(false));

            match res {
                Ok(resp) => {
                    let tracks: Vec<PlayerTrack> = resp
                        .tracks
                        .iter()
                        .map(|t| studio.track_from_endless(t))
                        .collect();
                    if tracks.is_empty() {
                        endless_empty_key.set(Some((expected_gen, cur_id_for_key, endless_feel)));
                        if resume_on_endless_append
                            .peek()
                            .is_some_and(|g| g == expected_gen)
                        {
                            resume_on_endless_append.set(None);
                        }
                    } else {
                        endless_empty_key.set(None);
                        endless_cooldown.set(None);
                        dispatcher.call(PlayerCommand::AppendEndless {
                            tracks,
                            expected_generation: expected_gen,
                        });
                    }
                }
                Err(err) => {
                    warn!("Endless refill failed: {err}");
                    endless_cooldown.set(Some((
                        expected_gen,
                        endless_feel,
                        now_epoch_ms() + 15_000,
                    )));
                    if resume_on_endless_append
                        .peek()
                        .is_some_and(|g| g == expected_gen)
                    {
                        resume_on_endless_append.set(None);
                    }
                }
            }
        });
    });

    // Sync browser Media Session API (`navigator.mediaSession`) for iOS Lock Screen,
    // CarPlay, Android Chrome, and desktop OS media hubs.
    #[cfg(feature = "web")]
    {
        let audio_for_ms = Rc::clone(&audio_handle);
        let media_session: Rc<Option<crate::media_session::MediaSessionController>> =
            use_hook(move || {
                Rc::new(audio_for_ms.as_ref().as_ref().and_then(|engine| {
                    crate::media_session::MediaSessionController::install(
                        engine.audio.clone(),
                        Rc::clone(&engine.load_gen),
                        Rc::clone(&engine.loaded_track_id),
                        Rc::clone(&engine.pending_seek_secs),
                        player_state,
                        position_secs,
                        duration_secs,
                        studio.controlled_device_id,
                        dispatcher,
                    )
                }))
            });

        use_effect(move || {
            let remote_controlled = studio.controlled_device_id.read().is_some();
            let cur_seek_rev = seek_revision();
            if let Some(ctrl) = media_session.as_ref().as_ref() {
                let (snapshot, current_track_id) = {
                    let state_ref = player_state.read();
                    let snap = crate::media_session::build_media_session_snapshot(
                        &state_ref,
                        remote_controlled,
                        ctrl.origin(),
                    );
                    let track_id = state_ref.current_track.as_ref().map(|t| t.id.clone());
                    (snap, track_id)
                };
                ctrl.sync_snapshot(
                    snapshot,
                    current_track_id.as_deref(),
                    cur_seek_rev,
                    *position_secs.peek(),
                    *duration_secs.peek(),
                );
            }
        });
    }

    // Connect UI action handler (`ControlDevice`, `ClaimActive`, `TransferTo`) with direct
    // access to `WebAudioEngine` and local playback backup signals.
    #[cfg(feature = "web")]
    let audio_for_connect_action = Rc::clone(&audio_handle);
    let connect_action_cb = use_callback(move |action: ConnectUiAction| {
        let mut studio = studio;
        match action {
            ConnectUiAction::ControlDevice(None) => {
                // User explicitly chose Local control: suppress auto-remote re-entry for the
                // currently active remote device until active_device_id changes.
                let local_id = studio.local_device_id.peek().clone();
                let active_remote_id = studio
                    .connect_devices
                    .peek()
                    .iter()
                    .find(|d| d.is_active && d.device_id != local_id)
                    .map(|d| d.device_id.clone());
                suppressed_auto_remote_id.set(active_remote_id);
                exit_remote_control_state(
                    &studio,
                    &mut controlled_device_id,
                    &mut remote_queue_window_offset,
                    &mut local_backup,
                    &mut player_state,
                    &mut position_secs,
                    &mut duration_secs,
                );
            }
            ConnectUiAction::ControlDevice(Some(target_id)) => {
                let local_id = studio.local_device_id.peek().clone();
                if target_id == local_id {
                    let suppressed = resolve_claim_active_suppression(
                        &studio.connect_devices.peek(),
                        &local_id,
                        controlled_device_id.peek().as_deref(),
                    );
                    suppressed_auto_remote_id.set(suppressed);
                    exit_remote_control_state(
                        &studio,
                        &mut controlled_device_id,
                        &mut remote_queue_window_offset,
                        &mut local_backup,
                        &mut player_state,
                        &mut position_secs,
                        &mut duration_secs,
                    );
                    return;
                }
                let target_dev = studio
                    .connect_devices
                    .peek()
                    .iter()
                    .find(|d| d.device_id == target_id)
                    .cloned();
                let Some(dev) = target_dev else {
                    return;
                };
                suppressed_auto_remote_id.set(None);
                enter_remote_control_state(
                    &studio,
                    #[cfg(feature = "web")]
                    audio_for_connect_action.as_ref().as_ref(),
                    #[cfg(feature = "web")]
                    auth,
                    &dev,
                    &mut controlled_device_id,
                    &mut remote_queue_window_offset,
                    &mut local_backup,
                    &mut player_state,
                    &mut position_secs,
                    &mut duration_secs,
                );
            }
            ConnectUiAction::ClaimActive => {
                // Suppress auto-remote re-entry for the currently active remote device until
                // `DeviceList` confirms `active_device_id == self`.
                let local_id = studio.local_device_id.peek().clone();
                let suppressed = resolve_claim_active_suppression(
                    &studio.connect_devices.peek(),
                    &local_id,
                    controlled_device_id.peek().as_deref(),
                );
                suppressed_auto_remote_id.set(suppressed);
                if controlled_device_id.peek().is_some() {
                    exit_remote_control_state(
                        &studio,
                        &mut controlled_device_id,
                        &mut remote_queue_window_offset,
                        &mut local_backup,
                        &mut player_state,
                        &mut position_secs,
                        &mut duration_secs,
                    );
                }
                studio.send_connect(ConnectClientMessage::ClaimActive);
            }
            ConnectUiAction::TransferTo(target_id) => {
                let local_id = studio.local_device_id.peek().clone();
                if target_id == local_id {
                    let suppressed = resolve_claim_active_suppression(
                        &studio.connect_devices.peek(),
                        &local_id,
                        controlled_device_id.peek().as_deref(),
                    );
                    suppressed_auto_remote_id.set(suppressed);
                    exit_remote_control_state(
                        &studio,
                        &mut controlled_device_id,
                        &mut remote_queue_window_offset,
                        &mut local_backup,
                        &mut player_state,
                        &mut position_secs,
                        &mut duration_secs,
                    );
                    studio.send_connect(ConnectClientMessage::ClaimActive);
                    return;
                }
                let now_ms = now_epoch_ms();
                let controlled_source_id = controlled_device_id.peek().clone();
                let snapshot = {
                    let devices = studio.connect_devices.peek();
                    let st = player_state.peek();
                    let pos = *position_secs.peek();
                    let dur = *duration_secs.peek();
                    build_transfer_snapshot(
                        controlled_source_id.as_deref(),
                        &devices,
                        &st,
                        pos,
                        dur,
                        now_ms,
                    )
                };
                let has_track =
                    snapshot.song_id.is_some() || player_state.peek().current_track.is_some();
                let target_dev = studio
                    .connect_devices
                    .peek()
                    .iter()
                    .find(|d| d.device_id == target_id)
                    .cloned();
                let target_name = target_dev
                    .as_ref()
                    .map(|d| d.name.clone())
                    .unwrap_or_else(|| "remote device".to_string());

                // Pause local playback & save local state cleanly before switching to control target.
                #[cfg(feature = "web")]
                if let Some(engine) = audio_for_connect_action.as_ref() {
                    let _ = engine.audio.pause();
                    engine.pending_restore_autoplay_gen.set(None);
                    if let Some(ref mut r) = *engine.pending_restore.borrow_mut() {
                        r.autoplay = false;
                    }
                }
                if controlled_device_id.peek().is_none() {
                    if player_state.peek().status.is_active() {
                        player_state.write().status = PlaybackStatus::Paused;
                    }
                    persist_web_session_paused(player_ctx, auth.peek_user_id().as_deref());
                } else if let Some(ref mut backup) = *local_backup.write() {
                    if backup.state.status.is_active() {
                        backup.state.status = PlaybackStatus::Paused;
                    }
                }

                // Atomically transfer playback via Connect 2.0 `TransferTo`!
                studio.send_connect(ConnectClientMessage::TransferTo {
                    target_device_id: target_id.clone(),
                    snapshot: snapshot.clone(),
                });

                // Immediately update `connect_devices` optimistically and enter Remote Control Mode
                // for the target device so the 250ms ticker and device picker immediately see the
                // transferred snapshot before the server's `DeviceList` arrives.
                suppressed_auto_remote_id.set(None);
                {
                    let mut devs = studio.connect_devices.write();
                    for dev in devs.iter_mut() {
                        if dev.device_id == target_id {
                            dev.is_active = true;
                            dev.snapshot = Some(snapshot.clone());
                        } else {
                            dev.is_active = false;
                            if let Some(ref mut other_snap) = dev.snapshot {
                                other_snap.is_playing = false;
                            }
                        }
                    }
                }
                let optimistic_dev = target_dev.map(|mut d| {
                    d.is_active = true;
                    d.snapshot = Some(snapshot.clone());
                    d
                });
                if let Some(dev) = optimistic_dev {
                    enter_remote_control_state(
                        &studio,
                        #[cfg(feature = "web")]
                        audio_for_connect_action.as_ref().as_ref(),
                        #[cfg(feature = "web")]
                        auth,
                        &dev,
                        &mut controlled_device_id,
                        &mut remote_queue_window_offset,
                        &mut local_backup,
                        &mut player_state,
                        &mut position_secs,
                        &mut duration_secs,
                    );
                }

                if has_track {
                    studio.show_toast(format!("Transferred playback to {target_name}"));
                } else {
                    studio.show_toast(format!("Switched active device to {target_name}"));
                }
            }
        }
    });
    use_hook(move || {
        connect_ui_action.set(Some(connect_action_cb));
    });

    // Reset per-slice loading flags and user-scoped data cleanly if the signed-in user
    // logs out or switches accounts while `WebStudioProvider` is mounted (without firing
    // on same-user metadata updates such as `auth.set_navidrome_status`).
    let mut last_user_id = use_signal(|| auth.peek_user_id());
    let mut boot_gen = use_signal(|| 0u64);

    // Fetch bootstrap + initial Discovery 2.0 & Navidrome library data in parallel on mount
    // (and on in-place user switch via `boot_future.restart()`).
    #[cfg(feature = "web")]
    let audio_for_bootstrap = Rc::clone(&audio_handle);
    let mut boot_future = use_future(move || {
        let my_boot_gen = *boot_gen.peek();
        let mut studio = studio;
        #[cfg(feature = "web")]
        let audio_for_bootstrap = Rc::clone(&audio_for_bootstrap);
        async move {
            if auth.peek_user_id().is_none() {
                return;
            }

            // Launch all independent API slices immediately in parallel with bootstrap so
            // slow Navidrome browse calls never block triage, mixes, culture, upgrades, or config.
            let mut studio_triage = studio;
            let auth_triage = auth;
            spawn(async move {
                if let Ok(triage) = auth_triage.call(api::list_pending_discovery_tracks()).await {
                    if *boot_gen.peek() == my_boot_gen {
                        studio_triage.triage_tracks.set(triage);
                    }
                }
                if *boot_gen.peek() == my_boot_gen {
                    studio_triage.triage_loaded.set(true);
                }
            });

            #[cfg_attr(not(feature = "web"), allow(unused_mut))]
            let mut studio_mix = studio;
            let auth_mix = auth;
            spawn(async move {
                let gen = studio_mix.next_contextual_mixes_gen();
                let live_location = *studio_mix.live_weather_location.peek();
                let (mix_res, perm_denied) =
                    fetch_contextual_mixes_with_context(&auth_mix, live_location).await;
                if *boot_gen.peek() != my_boot_gen {
                    return;
                }
                if perm_denied {
                    studio_mix.set_live_weather_location(false);
                }
                let applied = match mix_res {
                    Ok(mixes) => studio_mix.apply_contextual_mixes_if_current(gen, mixes),
                    Err(_) => false,
                };
                #[cfg(not(feature = "web"))]
                let _ = applied;
                if !*studio_mix.mixes_loaded.peek() {
                    studio_mix.mixes_loaded.set(true);
                }
                // If playlists already finished loading and user has > 25 playlists, resolve
                // live counts for any matched contextual mix playlists.
                #[cfg(feature = "web")]
                if applied && studio_mix.playlists.peek().len() > 25 {
                    if let Some(nav) = studio_mix.navidrome_info() {
                        spawn_mix_playlist_live_count_sync(studio_mix, nav, boot_gen, my_boot_gen);
                    }
                }
            });

            let mut studio_culture = studio;
            let auth_culture = auth;
            spawn(async move {
                if let Ok(profile) = auth_culture.call(api::get_culture_profile()).await {
                    if *boot_gen.peek() == my_boot_gen {
                        studio_culture.culture_profile.set(profile);
                    }
                }
                if *boot_gen.peek() == my_boot_gen {
                    studio_culture.culture_loaded.set(true);
                }
            });

            let mut studio_upgrades = studio;
            let auth_upgrades = auth;
            spawn(async move {
                if let Ok(upgrades) = auth_upgrades.call(api::list_archival_upgrades()).await {
                    if *boot_gen.peek() == my_boot_gen {
                        studio_upgrades.archival_upgrades.set(upgrades);
                    }
                }
                if *boot_gen.peek() == my_boot_gen {
                    studio_upgrades.upgrades_loaded.set(true);
                }
            });

            let mut studio_cfg = studio;
            let auth_cfg = auth;
            spawn(async move {
                if let Ok(cfg) = auth_cfg.call(api::get_discovery_config()).await {
                    if *boot_gen.peek() == my_boot_gen {
                        studio_cfg.discovery_lifetimes.set(cfg.lifetime_days);
                    }
                }
            });

            // Fallback guard so a blocked/stalled downloads WebSocket never leaves
            // `downloads_loaded` stuck `false` indefinitely.
            #[cfg(feature = "web")]
            {
                let mut studio_dl_timeout = studio;
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(5_000).await;
                    if *boot_gen.peek() == my_boot_gen
                        && !*studio_dl_timeout.downloads_loaded.peek()
                    {
                        studio_dl_timeout.downloads_loaded.set(true);
                    }
                });
            }

            // Bootstrap (OpenSubsonic coordinates + capabilities), then Navidrome browse data.
            let nav_for_restore = match auth.call(api::get_client_bootstrap()).await {
                Ok(boot) => {
                    if *boot_gen.peek() != my_boot_gen {
                        return;
                    }
                    let nav_opt = boot.navidrome.clone();
                    studio.bootstrap.set(Some(boot));
                    nav_opt
                }
                Err(_) => {
                    if *boot_gen.peek() != my_boot_gen {
                        return;
                    }
                    None
                }
            };
            studio.bootstrap_loaded.set(true);

            // Initiate deferred reload audio restore as soon as Subsonic credentials arrive
            // (do not wait for slow browse fetches like `getPlaylists`).
            #[cfg(feature = "web")]
            if let Some(engine) = audio_for_bootstrap.as_ref() {
                if let Some(restore) = take_pending_restore(&engine.pending_restore) {
                    let mut st_sig = player_state;
                    if let Some(ref nav) = nav_for_restore {
                        start_web_audio_restore(
                            auth,
                            engine,
                            restore,
                            nav,
                            &studio,
                            &mut st_sig,
                            position_secs,
                            duration_secs,
                        );
                    } else if studio.controlled_device_id.peek().is_none()
                        && st_sig.peek().status == PlaybackStatus::Loading
                    {
                        st_sig.write().status = PlaybackStatus::Paused;
                    }
                }
            }

            if let Some(nav) = nav_for_restore {
                let (pl_res, alb_res, star_res) = futures::future::join3(
                    fetch_playlists(&nav),
                    fetch_recent_albums(&nav, 12),
                    fetch_starred_tracks(&nav),
                )
                .await;
                if *boot_gen.peek() != my_boot_gen {
                    return;
                }
                let mut nav_err: Option<String> = None;
                match pl_res {
                    Ok(mut pls) => {
                        let mixes = studio.contextual_mixes.peek().clone();
                        classify_playlists_in_place(&mut pls, &mixes);
                        #[cfg(feature = "web")]
                        let should_sync_counts =
                            pls.len() > 25 && *studio.mixes_loaded.peek();
                        studio.playlists.set(pls);
                        #[cfg(feature = "web")]
                        if should_sync_counts {
                            spawn_mix_playlist_live_count_sync(
                                studio,
                                nav.clone(),
                                boot_gen,
                                my_boot_gen,
                            );
                        }
                    }
                    Err(e) => {
                        warn!("Navidrome getPlaylists failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                match alb_res {
                    Ok(albs) => studio.recent_albums.set(albs),
                    Err(e) => {
                        warn!("Navidrome getAlbumList2 failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                match star_res {
                    Ok(stars) => studio.starred_tracks.set(stars),
                    Err(e) => {
                        warn!("Navidrome getStarred2 failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                if let Some(err) = nav_err {
                    studio.show_toast(format!("Navidrome browse warning: {err}"));
                }
            }
            studio.browse_loaded.set(true);
        }
    });

    // Reset per-slice loading flags and restart bootstrap if the signed-in user logs out
    // or switches accounts while `WebStudioProvider` stays mounted (ignoring same-user
    // metadata updates such as `auth.set_navidrome_status`).
    use_effect(move || {
        let current_uid = auth.user_id();
        if current_uid != *last_user_id.peek() {
            last_user_id.set(current_uid.clone());
            let mut s = studio;
            s.reset_session_slices();
            let next = boot_gen.peek().wrapping_add(1);
            boot_gen.set(next);
            if current_uid.is_some() {
                boot_future.restart();
            }
        }
    });

    // Clear stale lyrics immediately on track change (even when Lyrics tab is closed),
    // and auto-fetch when the Lyrics tab is open.
    use_effect(move || {
        let mut studio = studio;
        let tab = (studio.drawer_tab)();
        let current = player_ctx.current_track();
        let current_id = current
            .as_ref()
            .filter(|t| !t.id.is_empty())
            .map(|t| t.id.clone());

        if *studio.lyrics_song_id.peek() != current_id {
            let next_req = studio.lyrics_req_id.peek().wrapping_add(1);
            studio.lyrics_req_id.set(next_req);
            studio.lyrics.set(Vec::new());
            studio.lyrics_error.set(None);
            studio.lyrics_loading.set(false);
            studio.lyrics_fetched.set(false);
            studio.lyrics_song_id.set(None);
        }

        if tab == Some(DrawerTab::Lyrics) {
            if let Some(track) = current {
                if !track.id.is_empty()
                    && studio.lyrics_song_id.peek().as_deref() != Some(track.id.as_str())
                {
                    studio.fetch_lyrics_for(auth, track);
                }
            }
        }
    });

    // Push state snapshots to Soulbeet Connect on track, status, seek, mute, shuffle, repeat,
    // endless, or queue changes (strictly skipped while mirroring a controlled remote device!).
    let mut last_pushed_connect_key = use_signal(
        || None::<(Option<String>, PlaybackStatus, u64, bool, bool, RepeatMode, bool, u64)>,
    );
    use_effect(move || {
        let st = player_ctx.snapshot();
        let seek_rev = seek_revision();
        let queue_rev = transfer_gen();
        if controlled_device_id.peek().is_some() || st.remote_device_id.is_some() {
            return;
        }
        let next_key = (
            st.current_track.as_ref().map(|t| t.id.clone()),
            st.status.clone(),
            seek_rev,
            st.muted,
            st.shuffle,
            st.repeat,
            st.endless,
            queue_rev,
        );
        if last_pushed_connect_key.peek().as_ref() == Some(&next_key) {
            return;
        }
        last_pushed_connect_key.set(Some(next_key));
        let snap = build_connect_snapshot(player_ctx);
        studio.send_connect(ConnectClientMessage::UpdateState { snapshot: snap });
    });

    // Gently debounce local volume slider changes before pushing `UpdateState` to Connect.
    let mut last_published_vol_bits = use_signal(|| player_state.peek().volume.to_bits());
    use_effect(move || {
        let vol_bits = player_ctx.volume().to_bits();
        if controlled_device_id.peek().is_some()
            || player_state.peek().remote_device_id.is_some()
        {
            return;
        }
        if *last_published_vol_bits.peek() == vol_bits {
            return;
        }
        last_published_vol_bits.set(vol_bits);
        #[cfg(feature = "web")]
        {
            let next_gen = local_vol_publish_gen.peek().wrapping_add(1);
            local_vol_publish_gen.set(next_gen);
            spawn(async move {
                gloo_timers::future::TimeoutFuture::new(250).await;
                if *local_vol_publish_gen.peek() == next_gen
                    && controlled_device_id.peek().is_none()
                    && player_state.peek().remote_device_id.is_none()
                {
                    let snap = build_connect_snapshot(player_ctx);
                    studio.send_connect(ConnectClientMessage::UpdateState { snapshot: snap });
                }
            });
        }
    });

    // Lightweight 250ms ticker smoothly interpolating remote playback position while playing.
    #[cfg(feature = "web")]
    use_future(move || async move {
        use futures::StreamExt;
        let mut ticker = gloo_timers::future::IntervalStream::new(250);
        while ticker.next().await.is_some() {
            let Some(cid) = controlled_device_id.peek().clone() else {
                continue;
            };
            let snap_opt = studio
                .connect_devices
                .peek()
                .iter()
                .find(|d| d.device_id == cid)
                .and_then(|d| d.snapshot.clone());
            if let Some(snap) = snap_opt {
                if snap.is_playing {
                    let interp_secs =
                        (snap.interpolated_position_ms(now_epoch_ms()) as f64) / 1000.0;
                    if (interp_secs - *position_secs.peek()).abs() >= 0.05 {
                        position_secs.set(interp_secs);
                    }
                }
            }
        }
    });

    // Download, Acquire-and-Play & Reactive State Sync WebSocket (`/api/downloads/updates`)
    #[cfg(feature = "web")]
    {
        let mut dl_sig = downloads;
        let mut dl_loaded_sig = downloads_loaded;
        let mut outdated_sig = outdated;
        let mut lib_import_sig = library_import_event;
        let mut ws_conn_sig = ws_connected;
        let mut completed_import_toasts = use_signal(HashSet::<String>::new);
        let settings_ctx = try_use_context::<ui::Settings>();

        // Per-domain debounce generation tokens so burst invalidations coalesce cleanly into
        // one silent background refresh after ~300ms and older slow responses are discarded.
        let lib_debounce_gen = use_signal(|| 0u64);
        let pl_debounce_gen = use_signal(|| 0u64);
        let cur_debounce_gen = use_signal(|| 0u64);
        let mix_debounce_gen = use_signal(|| 0u64);
        let disc_debounce_gen = use_signal(|| 0u64);
        let set_debounce_gen = use_signal(|| 0u64);

        let schedule_domain_refresh = move |domain: StateDomain| {
            let Some(expected_user) = auth.peek_user_id() else {
                return;
            };
            let mut s = studio;
            let expected_session = *s.session_gen.peek();
            s.dirty_domains.write().insert(domain);
            match domain {
                StateDomain::Library => {
                    let mut gen_sig = lib_debounce_gen;
                    let my_gen = gen_sig.peek().wrapping_add(1);
                    gen_sig.set(my_gen);
                    spawn(async move {
                        gloo_timers::future::TimeoutFuture::new(300).await;
                        if *gen_sig.peek() != my_gen
                            || *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        s.dirty_domains.write().remove(&StateDomain::Library);
                        let next_rev = s.library_rev.peek().wrapping_add(1);
                        s.library_rev.set(next_rev);
                        if *s.browse_loaded.peek() {
                            if let Some(info) = s.navidrome_info() {
                                if let Ok(albs) = fetch_recent_albums(&info, 12).await {
                                    if *gen_sig.peek() == my_gen
                                        && *s.session_gen.peek() == expected_session
                                        && auth.peek_user_id().as_deref()
                                            == Some(expected_user.as_str())
                                        && *s.recent_albums.peek() != albs
                                    {
                                        s.recent_albums.set(albs);
                                    }
                                }
                            }
                        }
                    });
                }
                StateDomain::Playlists => {
                    let mut gen_sig = pl_debounce_gen;
                    let my_gen = gen_sig.peek().wrapping_add(1);
                    gen_sig.set(my_gen);
                    spawn(async move {
                        gloo_timers::future::TimeoutFuture::new(300).await;
                        if *gen_sig.peek() != my_gen
                            || *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        s.dirty_domains.write().remove(&StateDomain::Playlists);
                        let next_rev = s.playlists_rev.peek().wrapping_add(1);
                        s.playlists_rev.set(next_rev);
                        if *s.browse_loaded.peek() {
                            if let Some(info) = s.navidrome_info() {
                                if let Ok(pls) = fetch_playlists(&info).await {
                                    if *gen_sig.peek() == my_gen
                                        && *s.session_gen.peek() == expected_session
                                        && auth.peek_user_id().as_deref()
                                            == Some(expected_user.as_str())
                                    {
                                        s.set_classified_playlists(pls);
                                    }
                                }
                            }
                        }
                    });
                }
                StateDomain::Curation => {
                    let mut gen_sig = cur_debounce_gen;
                    let my_gen = gen_sig.peek().wrapping_add(1);
                    gen_sig.set(my_gen);
                    spawn(async move {
                        gloo_timers::future::TimeoutFuture::new(300).await;
                        if *gen_sig.peek() != my_gen
                            || *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        s.dirty_domains.write().remove(&StateDomain::Curation);
                        let next_rev = s.curation_rev.peek().wrapping_add(1);
                        s.curation_rev.set(next_rev);
                        if *s.browse_loaded.peek() {
                            if let Some(info) = s.navidrome_info() {
                                if let Ok(stars) = fetch_starred_tracks(&info).await {
                                    if *gen_sig.peek() == my_gen
                                        && *s.session_gen.peek() == expected_session
                                        && auth.peek_user_id().as_deref()
                                            == Some(expected_user.as_str())
                                        && *s.starred_tracks.peek() != stars
                                    {
                                        s.starred_tracks.set(stars);
                                    }
                                }
                            }
                        }
                    });
                }
                StateDomain::Mixes => {
                    let mut gen_sig = mix_debounce_gen;
                    let my_gen = gen_sig.peek().wrapping_add(1);
                    gen_sig.set(my_gen);
                    spawn(async move {
                        gloo_timers::future::TimeoutFuture::new(300).await;
                        if *gen_sig.peek() != my_gen
                            || *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        s.dirty_domains.write().remove(&StateDomain::Mixes);
                        let next_rev = s.mixes_rev.peek().wrapping_add(1);
                        s.mixes_rev.set(next_rev);
                        let mix_gen = s.next_contextual_mixes_gen();
                        let live_location = *s.live_weather_location.peek();
                        let ((mix_res, perm_denied), culture_res) = futures::future::join(
                            fetch_contextual_mixes_with_context(&auth, live_location),
                            auth.call(api::get_culture_profile()),
                        )
                        .await;
                        if *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        if perm_denied {
                            s.set_live_weather_location(false);
                        }
                        if let Ok(mixes) = mix_res {
                            s.apply_contextual_mixes_if_current(mix_gen, mixes);
                        }
                        if *gen_sig.peek() == my_gen {
                            if let Ok(profile) = culture_res {
                                if *s.culture_profile.peek() != profile {
                                    s.culture_profile.set(profile);
                                }
                            }
                        }
                    });
                }
                StateDomain::Discovery => {
                    let mut gen_sig = disc_debounce_gen;
                    let my_gen = gen_sig.peek().wrapping_add(1);
                    gen_sig.set(my_gen);
                    spawn(async move {
                        gloo_timers::future::TimeoutFuture::new(300).await;
                        if *gen_sig.peek() != my_gen
                            || *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        s.dirty_domains.write().remove(&StateDomain::Discovery);
                        let next_rev = s.discovery_rev.peek().wrapping_add(1);
                        s.discovery_rev.set(next_rev);
                        let (triage_res, upgrades_res) = futures::future::join(
                            auth.call(api::list_pending_discovery_tracks()),
                            auth.call(api::list_archival_upgrades()),
                        )
                        .await;
                        if *gen_sig.peek() != my_gen
                            || *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        if let Ok(tracks) = triage_res {
                            if *s.triage_tracks.peek() != tracks {
                                s.triage_tracks.set(tracks);
                            }
                        }
                        if let Ok(upgrades) = upgrades_res {
                            if *s.archival_upgrades.peek() != upgrades {
                                s.archival_upgrades.set(upgrades);
                            }
                        }
                    });
                }
                StateDomain::Settings => {
                    let mut gen_sig = set_debounce_gen;
                    let my_gen = gen_sig.peek().wrapping_add(1);
                    gen_sig.set(my_gen);
                    spawn(async move {
                        gloo_timers::future::TimeoutFuture::new(300).await;
                        if *gen_sig.peek() != my_gen
                            || *s.session_gen.peek() != expected_session
                            || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                        {
                            return;
                        }
                        s.dirty_domains.write().remove(&StateDomain::Settings);
                        let next_rev = s.settings_rev.peek().wrapping_add(1);
                        s.settings_rev.set(next_rev);
                        if let Some(settings) = settings_ctx {
                            settings.refresh_silently();
                        }
                        if let Ok(boot) = auth.call(api::get_client_bootstrap()).await {
                            if *gen_sig.peek() == my_gen
                                && *s.session_gen.peek() == expected_session
                                && auth.peek_user_id().as_deref() == Some(expected_user.as_str())
                                && s.bootstrap.peek().as_ref() != Some(&boot)
                            {
                                s.bootstrap.set(Some(boot));
                            }
                        }
                    });
                }
            }
        };

        crate::websocket::use_resilient_websocket_with_state(
            move || {
                let mut dl_loaded_err = dl_loaded_sig;
                async move {
                    let res = api::download_updates_ws(
                        Some(true),
                        Some(true),
                        Some(true),
                        dioxus::fullstack::WebSocketOptions::new(),
                    )
                    .await;
                    if res.is_err() && !*dl_loaded_err.peek() {
                        dl_loaded_err.set(true);
                    }
                    res
                }
            },
            move |event: DownloadEvent| {
                if *outdated_sig.peek() {
                    return;
                }
                match event {
                    DownloadEvent::Progress(data) => {
                        let mut map = dl_sig.write();
                        for file in data {
                            map.insert(file.item.clone(), file);
                        }
                        if !*dl_loaded_sig.peek() {
                            dl_loaded_sig.set(true);
                        }
                    }
                    DownloadEvent::Snapshot(rows) => {
                        shared::download::apply_snapshot(&mut dl_sig.write(), rows);
                        if !*dl_loaded_sig.peek() {
                            dl_loaded_sig.set(true);
                        }
                    }
                    DownloadEvent::Replaced {
                        previous_item,
                        entry,
                    } => {
                        let mut map = dl_sig.write();
                        map.remove(&previous_item);
                        map.insert(entry.item.clone(), *entry);
                        if !*dl_loaded_sig.peek() {
                            dl_loaded_sig.set(true);
                        }
                    }
                    DownloadEvent::AutoDownload(auto_event) => {
                        auto_download_signal.set(Some(auto_event));
                    }
                    DownloadEvent::AcquireAndPlay(acquire_event) => {
                        handle_acquire_event(studio, player_ctx, acquire_event);
                    }
                    DownloadEvent::LibraryImport(import_event) => {
                        let ev = (*import_event).clone();
                        let should_toast = ev.batch.status
                            == shared::library_import::LibraryImportBatchStatus::Completed
                            && completed_import_toasts.write().insert(ev.batch.id.clone());
                        lib_import_sig.set(Some(ev.clone()));
                        if should_toast {
                            let mut s = studio;
                            let msg = if ev.batch.needs_decision_units > 0 {
                                format!(
                                    "Library import finished: {} imported, {} need attention.",
                                    ev.batch.imported_units, ev.batch.needs_decision_units
                                )
                            } else {
                                format!(
                                    "Library import finished: {} imported.",
                                    ev.batch.imported_units
                                )
                            };
                            s.show_toast(msg);
                        }
                    }
                    DownloadEvent::Build(server_build) => {
                        if !api::build_id::is_current(&server_build) {
                            outdated_sig.set(true);
                        }
                    }
                    DownloadEvent::Hello {
                        build_id,
                        server_epoch: incoming_epoch,
                        revisions,
                    } => {
                        if !api::build_id::is_current(&build_id) {
                            outdated_sig.set(true);
                            return;
                        }
                        let mut s = studio;
                        let prev_epoch = s.server_epoch.peek().clone();
                        match prev_epoch {
                            None => {
                                // First connect on boot: record baseline without duplicating boot fetches.
                                s.server_epoch.set(Some(incoming_epoch));
                                s.applied_revisions.set(revisions);
                            }
                            Some(prev) if prev != incoming_epoch => {
                                // Server restarted while disconnected: revalidate all domains silently.
                                s.server_epoch.set(Some(incoming_epoch));
                                s.applied_revisions.set(revisions);
                                for domain in StateDomain::ALL {
                                    schedule_domain_refresh(domain);
                                }
                            }
                            Some(_) => {
                                // Reconnect or post-lag recovery within same epoch: revalidate missed domains only.
                                let missed = s.applied_revisions.peek().advanced_domains(&revisions);
                                if !missed.is_empty() {
                                    s.applied_revisions.write().merge_max(revisions);
                                    for domain in missed {
                                        schedule_domain_refresh(domain);
                                    }
                                }
                            }
                        }
                    }
                    DownloadEvent::DomainChanged {
                        domain,
                        rev,
                        curation_patch,
                        ..
                    } => {
                        let mut s = studio;
                        let current_rev = s.applied_revisions.peek().get(domain);
                        if rev <= current_rev {
                            return;
                        }
                        if let Some(ref patch) = curation_patch {
                            let removed_upcoming =
                                s.apply_remote_curation_patch(player_state, patch);
                            if patch.dropped == Some(true) {
                                let sid = patch.song_id.trim();
                                if !sid.is_empty() {
                                    let is_remote =
                                        player_state.peek().remote_device_id.is_some();
                                    if is_remote {
                                        if let Some(ref mut backup) = *local_backup.write() {
                                            backup.state.remove_upcoming_track_from_queue(
                                                sid,
                                                &mut backup.position_secs,
                                                &mut backup.duration_secs,
                                            );
                                        }
                                    } else if removed_upcoming {
                                        player_ctx.remove_upcoming_track_from_queue(sid);
                                    }
                                }
                            }
                        }
                        s.applied_revisions.write().set(domain, rev);
                        schedule_domain_refresh(domain);
                    }
                    DownloadEvent::DiscoveryProgress(progress) => {
                        let mut s = studio;
                        let prev = s.discovery_progress.peek().clone();
                        let next_progress = *progress;
                        let profile_became_done = next_progress.profiles.iter().any(|pp| {
                            pp.phase == ProfilePhase::Done
                                && prev.as_ref().is_none_or(|old| {
                                    !old.profiles.iter().any(|op| {
                                        op.profile.eq_ignore_ascii_case(&pp.profile)
                                            && op.phase == ProfilePhase::Done
                                    })
                                })
                        });
                        let became_terminal = next_progress.is_terminal()
                            && prev.as_ref().is_none_or(|old| !old.is_terminal());
                        let became_complete = next_progress.status == GenerationStatus::Complete
                            && prev
                                .as_ref()
                                .is_none_or(|old| old.status != GenerationStatus::Complete);
                        let next = Some(next_progress);
                        if prev != next {
                            s.discovery_progress.set(next);
                        }
                        if profile_became_done || became_terminal {
                            s.refresh_contextual_mixes();
                            s.refresh_playlists();
                        }
                        if became_complete {
                            schedule_domain_refresh(StateDomain::Discovery);
                        }
                    }
                }
            },
            move |connected| {
                if *ws_conn_sig.peek() != connected {
                    ws_conn_sig.set(connected);
                }
            },
            crate::websocket::ReconnectConfig::default(),
        );

        // Clock + Weather + Visibility Boundary Scheduler:
        // Schedules a single generation-guarded timer to `mixes_valid_until_unix_ms` (+2s jitter,
        // minimum 60s to prevent clock-skew poll loops) with bounded retry backoff on transient
        // fetch failure, and bumps `mixes_rev` so open MixDetailPage views stay fresh.
        let mut boundary_timer_gen = use_signal(|| 0u64);
        use_effect(move || {
            let valid_until = (studio.mixes_valid_until_unix_ms)();
            let Some(target_ms) = valid_until else {
                return;
            };
            let Some(expected_user) = auth.peek_user_id() else {
                return;
            };
            let expected_session = *studio.session_gen.peek();
            let my_gen = boundary_timer_gen.peek().wrapping_add(1);
            boundary_timer_gen.set(my_gen);
            let now_ms = js_sys::Date::now() as i64;
            let initial_delay_ms = target_ms
                .saturating_sub(now_ms)
                .saturating_add(2_000)
                .clamp(60_000, 6 * 3_600 * 1_000) as u32;
            spawn(async move {
                let mut wait_ms = initial_delay_ms;
                let backoffs: [u32; 3] = [60_000, 120_000, 300_000];
                let mut attempt = 0usize;
                loop {
                    gloo_timers::future::TimeoutFuture::new(wait_ms).await;
                    if *boundary_timer_gen.peek() != my_gen
                        || *studio.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    let mut s = studio;
                    let mix_gen = s.next_contextual_mixes_gen();
                    let live_location = *s.live_weather_location.peek();
                    let (res, perm_denied) =
                        fetch_contextual_mixes_with_context(&auth, live_location).await;
                    if *boundary_timer_gen.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    if perm_denied {
                        s.set_live_weather_location(false);
                    }
                    match res {
                        Ok(mixes) => {
                            let new_valid_until =
                                mixes.iter().filter_map(|m| m.valid_until_unix_ms).min();
                            if s.apply_contextual_mixes_if_current(mix_gen, mixes) {
                                let next_rev = s.mixes_rev.peek().wrapping_add(1);
                                s.mixes_rev.set(next_rev);
                            }
                            if new_valid_until != Some(target_ms) {
                                return;
                            }
                            // Clock skew kept the same target timestamp: back off cleanly instead
                            // of tight-looping.
                            wait_ms = backoffs[attempt.min(backoffs.len() - 1)];
                            attempt = attempt.saturating_add(1);
                        }
                        Err(_) => {
                            wait_ms = backoffs[attempt.min(backoffs.len() - 1)];
                            attempt = attempt.saturating_add(1);
                        }
                    }
                }
            });
        });

        // Visibility, Focus, and Online listeners: silently refresh contextual mixes whenever the
        // user returns to an open tab after a validity boundary or local hour/weekday rollover.
        type EventCb = wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>;
        struct BoundaryListenerGuard {
            doc_cb: Option<(web_sys::Document, EventCb)>,
            win_focus_cb: Option<(web_sys::Window, EventCb)>,
            win_online_cb: Option<(web_sys::Window, EventCb)>,
        }
        impl Drop for BoundaryListenerGuard {
            fn drop(&mut self) {
                use wasm_bindgen::JsCast;
                if let Some((doc, cb)) = self.doc_cb.take() {
                    let _ = doc.remove_event_listener_with_callback(
                        "visibilitychange",
                        cb.as_ref().unchecked_ref(),
                    );
                }
                if let Some((win, cb)) = self.win_focus_cb.take() {
                    let _ = win.remove_event_listener_with_callback(
                        "focus",
                        cb.as_ref().unchecked_ref(),
                    );
                }
                if let Some((win, cb)) = self.win_online_cb.take() {
                    let _ = win.remove_event_listener_with_callback(
                        "online",
                        cb.as_ref().unchecked_ref(),
                    );
                }
            }
        }
        let _boundary_listeners = use_hook(move || {
            use wasm_bindgen::closure::Closure;
            use wasm_bindgen::JsCast;
            let rt = dioxus::core::Runtime::current();
            let scope = dioxus::core::current_scope_id();
            let last_resume_refresh_ms = Rc::new(Cell::new(0.0_f64));
            let check_stale_and_refresh = move || {
                let now_f64 = js_sys::Date::now();
                if now_f64 - last_resume_refresh_ms.get() < 10_000.0 {
                    return;
                }
                rt.in_scope(scope, || {
                    if !*studio.mixes_loaded.peek() || auth.peek_user_id().is_none() {
                        return;
                    }
                    let now_ms = now_f64 as i64;
                    let expired = studio
                        .mixes_valid_until_unix_ms
                        .peek()
                        .is_some_and(|until| now_ms >= until);
                    let clock_rolled =
                        match (local_browser_hour(), local_browser_weekday(), *studio.mixes_last_local_clock.peek()) {
                            (Some(h), Some(wd), Some((prev_h, prev_wd))) => h != prev_h || wd != prev_wd,
                            _ => false,
                        };
                    if expired || clock_rolled {
                        last_resume_refresh_ms.set(now_f64);
                        let mut s = studio;
                        s.refresh_contextual_mixes();
                    }
                });
            };
            let mut guard = BoundaryListenerGuard {
                doc_cb: None,
                win_focus_cb: None,
                win_online_cb: None,
            };
            if let Some(win) = web_sys::window() {
                if let Some(doc) = win.document() {
                    let doc_clone = doc.clone();
                    let check = check_stale_and_refresh.clone();
                    let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                        if !doc_clone.hidden() {
                            check();
                        }
                    });
                    let _ = doc.add_event_listener_with_callback(
                        "visibilitychange",
                        cb.as_ref().unchecked_ref(),
                    );
                    guard.doc_cb = Some((doc, cb));
                }
                {
                    let check = check_stale_and_refresh.clone();
                    let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                        check();
                    });
                    let _ = win.add_event_listener_with_callback(
                        "focus",
                        cb.as_ref().unchecked_ref(),
                    );
                    guard.win_focus_cb = Some((win.clone(), cb));
                }
                {
                    let check = check_stale_and_refresh;
                    let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                        check();
                    });
                    let _ = win.add_event_listener_with_callback(
                        "online",
                        cb.as_ref().unchecked_ref(),
                    );
                    guard.win_online_cb = Some((win, cb));
                }
            }
            Rc::new(guard)
        });
    }

    // Soulbeet Connect bidirectional WebSocket (`/api/ws/connect`)
    #[cfg(feature = "web")]
    {
        let audio_for_connect = Rc::clone(&audio_handle);
        use_future(move || {
            let mut studio = studio;
            let audio_for_connect = Rc::clone(&audio_for_connect);
            async move {
                use futures::StreamExt;
                let device_id = studio.local_device_id.peek().clone();
                let mut retry_count = 0u32;

                loop {
                    // Always register with the latest persisted/renamed device name on connect/reconnect.
                    let device_name = studio.local_device_name.peek().clone();
                    // Query parameters register this device on upgrade (no duplicate Register frame).
                    let conn = api::connect_ws(
                        Some(device_id.clone()),
                        Some(device_name),
                        Some("web".to_string()),
                        dioxus::fullstack::WebSocketOptions::new(),
                    )
                    .await;

                    match conn {
                        Ok(socket) => {
                            debug!("Opening Soulbeet Connect WS as {device_id}");
                            let (tx, rx) =
                                futures::channel::mpsc::unbounded::<ConnectClientMessage>();
                            studio.connect_outbound.set(Some(tx));

                            // Immediately publish our own LOCAL snapshot on connect / reconnect
                            // (never publish a mirrored remote snapshot as our own!).
                            let initial_snap = if controlled_device_id.peek().is_some() {
                                if let Some(ref b) = *local_backup.peek() {
                                    build_connect_snapshot_from_parts(
                                        &b.state,
                                        b.position_secs,
                                        b.duration_secs,
                                        now_epoch_ms(),
                                    )
                                } else {
                                    build_connect_snapshot_from_parts(
                                        &PlayerState::default(),
                                        0.0,
                                        0.0,
                                        now_epoch_ms(),
                                    )
                                }
                            } else {
                                build_connect_snapshot(player_ctx)
                            };
                            if socket
                                .send(ConnectClientMessage::UpdateState {
                                    snapshot: initial_snap,
                                })
                                .await
                                .is_ok()
                            {
                                // Persistent intervals live OUTSIDE the loop so incoming frames
                                // never starve heartbeats or active playback position sync.
                                let mut heartbeat =
                                    gloo_timers::future::IntervalStream::new(25_000).fuse();
                                let mut position_sync =
                                    gloo_timers::future::IntervalStream::new(5_000).fuse();
                                let mut rx = rx.fuse();
                                let mut confirmed_exchange = false;

                                loop {
                                    let recv_fut = socket.recv();
                                    futures::pin_mut!(recv_fut);

                                    futures::select! {
                                        _ = heartbeat.select_next_some() => {
                                            if socket.send(ConnectClientMessage::Heartbeat).await.is_err() {
                                                break;
                                            }
                                        }
                                        _ = position_sync.select_next_some() => {
                                            if controlled_device_id.peek().is_none()
                                                && player_ctx.is_playing()
                                            {
                                                let snap = build_connect_snapshot(player_ctx);
                                                if socket
                                                    .send(ConnectClientMessage::UpdateState { snapshot: snap })
                                                    .await
                                                    .is_err()
                                                {
                                                    break;
                                                }
                                            }
                                        }
                                        outgoing = rx.next() => {
                                            if let Some(msg) = outgoing {
                                                if socket.send(msg).await.is_err() {
                                                    break;
                                                }
                                            } else {
                                                break;
                                            }
                                        }
                                        incoming = futures::FutureExt::fuse(recv_fut) => {
                                            match incoming {
                                                Ok(event) => {
                                                    if !confirmed_exchange {
                                                        confirmed_exchange = true;
                                                        retry_count = 0;
                                                        info!("Connected to Soulbeet Connect WS as {device_id}");
                                                        if *studio.connect_status.peek() != ConnectHubStatus::Connected {
                                                            studio.connect_status.set(ConnectHubStatus::Connected);
                                                        }
                                                    }
                                                    match event {
                                                        ConnectServerEvent::DeviceList { devices, active_device_id } => {
                                                            let local_id = studio.local_device_id.peek().clone();
                                                            let active_name = devices
                                                                .iter()
                                                                .find(|d| d.is_active)
                                                                .map(|d| d.name.clone());
                                                            let remote_active = is_remote_connect_device_active(
                                                                &devices,
                                                                &local_id,
                                                            );
                                                            if !connect_devices_visibly_equal(&studio.connect_devices.peek(), &devices) {
                                                                studio.connect_devices.set(devices.clone());
                                                            }

                                                            // Clear suppression if the active remote device changed
                                                            // (including when `active_device_id == self`).
                                                            let active_remote = resolve_active_remote_device(
                                                                &devices,
                                                                active_device_id.as_deref(),
                                                                &local_id,
                                                            );
                                                            if active_remote.map(|d| d.device_id.as_str())
                                                                != suppressed_auto_remote_id.peek().as_deref()
                                                            {
                                                                suppressed_auto_remote_id.set(None);
                                                            }

                                                            // If the currently controlled device disconnected, auto-exit back to local.
                                                            let current_controlled = controlled_device_id.peek().clone();
                                                            if let Some(cid) = current_controlled {
                                                                if let Some(controlled_dev) = devices.iter().find(|d| d.device_id == cid) {
                                                                    mirror_remote_device_into_ui(
                                                                        &studio,
                                                                        controlled_dev,
                                                                        active_name.clone(),
                                                                        &mut player_state,
                                                                        &mut position_secs,
                                                                        &mut duration_secs,
                                                                        &mut remote_queue_window_offset,
                                                                    );
                                                                } else {
                                                                    exit_remote_control_state(
                                                                        &studio,
                                                                        &mut controlled_device_id,
                                                                        &mut remote_queue_window_offset,
                                                                        &mut local_backup,
                                                                        &mut player_state,
                                                                        &mut position_secs,
                                                                        &mut duration_secs,
                                                                    );
                                                                    studio.show_toast("Remote device disconnected");
                                                                }
                                                            }

                                                            // Auto-enter Remote Control Mode when another device is active
                                                            // with a loaded/playing session and local player is NOT playing.
                                                            if controlled_device_id.peek().is_none() {
                                                                if let Some(remote_dev) = active_remote {
                                                                    let remote_has_activity = remote_dev
                                                                        .snapshot
                                                                        .as_ref()
                                                                        .is_some_and(|s| s.is_playing || s.song_id.is_some());
                                                                    let local_is_playing = player_state.peek().status.is_active();
                                                                    let suppressed = suppressed_auto_remote_id.peek().as_deref()
                                                                        == Some(remote_dev.device_id.as_str());
                                                                    if remote_has_activity && !local_is_playing && !suppressed {
                                                                        enter_remote_control_state(
                                                                            &studio,
                                                                            audio_for_connect.as_ref().as_ref(),
                                                                            auth,
                                                                            remote_dev,
                                                                            &mut controlled_device_id,
                                                                            &mut remote_queue_window_offset,
                                                                            &mut local_backup,
                                                                            &mut player_state,
                                                                            &mut position_secs,
                                                                            &mut duration_secs,
                                                                        );
                                                                    }
                                                                }
                                                            }

                                                            if controlled_device_id.peek().is_none() {
                                                                if player_ctx.state_signal().peek().active_device_name != active_name {
                                                                    player_ctx.state_signal().write().active_device_name = active_name;
                                                                }
                                                                if remote_active {
                                                                    if let Some(engine) = audio_for_connect.as_ref() {
                                                                        if let Some(ref mut r) = *engine.pending_restore.borrow_mut() {
                                                                            r.autoplay = false;
                                                                        }
                                                                        engine.pending_restore_autoplay_gen.set(None);
                                                                        if player_ctx.state_signal().peek().status == PlaybackStatus::Loading {
                                                                            player_ctx.state_signal().write().status = PlaybackStatus::Paused;
                                                                        }
                                                                        persist_from_engine(
                                                                            auth,
                                                                            engine,
                                                                            player_state,
                                                                            position_secs,
                                                                            duration_secs,
                                                                            studio.connect_devices,
                                                                            studio.local_device_id,
                                                                        );
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        ConnectServerEvent::PlaybackUpdated { device_id: dev_id, snapshot } => {
                                                            let updated_dev = {
                                                                let mut list = studio.connect_devices.write();
                                                                if let Some(item) = list.iter_mut().find(|d| d.device_id == dev_id) {
                                                                    item.snapshot = Some(snapshot.clone());
                                                                    Some(item.clone())
                                                                } else {
                                                                    None
                                                                }
                                                            };
                                                            if let Some(dev) = updated_dev {
                                                                let active_name = studio
                                                                    .connect_devices
                                                                    .peek()
                                                                    .iter()
                                                                    .find(|d| d.is_active)
                                                                    .map(|d| d.name.clone());
                                                                if controlled_device_id.peek().as_deref() == Some(dev_id.as_str()) {
                                                                    mirror_remote_device_into_ui(
                                                                        &studio,
                                                                        &dev,
                                                                        active_name,
                                                                        &mut player_state,
                                                                        &mut position_secs,
                                                                        &mut duration_secs,
                                                                        &mut remote_queue_window_offset,
                                                                    );
                                                                } else if should_auto_enter_remote_on_playback_update(
                                                                    controlled_device_id.peek().as_deref(),
                                                                    &studio.local_device_id.peek(),
                                                                    &dev,
                                                                    &snapshot,
                                                                    player_state.peek().status.is_active(),
                                                                    suppressed_auto_remote_id.peek().as_deref(),
                                                                ) {
                                                                    enter_remote_control_state(
                                                                        &studio,
                                                                        audio_for_connect.as_ref().as_ref(),
                                                                        auth,
                                                                        &dev,
                                                                        &mut controlled_device_id,
                                                                        &mut remote_queue_window_offset,
                                                                        &mut local_backup,
                                                                        &mut player_state,
                                                                        &mut position_secs,
                                                                        &mut duration_secs,
                                                                    );
                                                                }
                                                            }
                                                        }
                                                        ConnectServerEvent::Command { command, .. } => {
                                                            apply_remote_connect_command(
                                                                studio,
                                                                player_ctx,
                                                                Rc::clone(&audio_for_connect),
                                                                &mut controlled_device_id,
                                                                &mut suppressed_auto_remote_id,
                                                                &mut remote_queue_window_offset,
                                                                &mut local_backup,
                                                                &mut player_state,
                                                                &mut position_secs,
                                                                &mut duration_secs,
                                                                command,
                                                            );
                                                        }
                                                    }
                                                }
                                                Err(e) => {
                                                    warn!("Connect WS closed: {e:?}");
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            studio.connect_outbound.set(None);
                            if !studio.connect_devices.peek().is_empty() {
                                studio.connect_devices.set(Vec::new());
                            }
                            if controlled_device_id.peek().is_some() {
                                exit_remote_control_state(
                                    &studio,
                                    &mut controlled_device_id,
                                    &mut remote_queue_window_offset,
                                    &mut local_backup,
                                    &mut player_state,
                                    &mut position_secs,
                                    &mut duration_secs,
                                );
                            }
                            if player_ctx.state_signal().peek().active_device_name.is_some() {
                                player_ctx.state_signal().write().active_device_name = None;
                            }
                        }
                        Err(e) => {
                            warn!("Connect WS failed: {e:?}");
                            studio.connect_outbound.set(None);
                            if !studio.connect_devices.peek().is_empty() {
                                studio.connect_devices.set(Vec::new());
                            }
                            if controlled_device_id.peek().is_some() {
                                exit_remote_control_state(
                                    &studio,
                                    &mut controlled_device_id,
                                    &mut remote_queue_window_offset,
                                    &mut local_backup,
                                    &mut player_state,
                                    &mut position_secs,
                                    &mut duration_secs,
                                );
                            }
                            if player_ctx.state_signal().peek().active_device_name.is_some() {
                                player_ctx.state_signal().write().active_device_name = None;
                            }
                        }
                    }

                    retry_count = retry_count.saturating_add(1);
                    let next_status = connect_status_after_disconnect(retry_count);
                    if *studio.connect_status.peek() != next_status {
                        studio.connect_status.set(next_status);
                    }
                    let delay = (1_500u32
                        .saturating_mul(2u32.saturating_pow(retry_count.min(4))))
                    .min(30_000);
                    gloo_timers::future::TimeoutFuture::new(delay).await;
                }
            }
        });
    }

    rsx! {
        PlayerProvider {
            state: player_state,
            position_secs,
            duration_secs,
            on_command: dispatcher,
            {children}
        }
    }
}

fn classify_playlists_in_place(
    playlists: &mut [SubsonicPlaylistSummary],
    mixes: &[ContextualMixSummary],
) {
    for pl in playlists.iter_mut() {
        pl.category = ui::classify_playlist_category(&pl.id, Some(&pl.comment), pl.is_smart, mixes);
    }
}

#[cfg(feature = "web")]
fn spawn_mix_playlist_live_count_sync(
    mut studio: WebStudioContext,
    nav: NavidromeSessionInfo,
    boot_gen: Signal<u64>,
    expected_boot_gen: u64,
) {
    let mix_ids: Vec<String> = studio
        .playlists
        .peek()
        .iter()
        .filter(|p| p.category.is_soulbeet_mix() && !p.is_smart)
        .map(|p| p.id.clone())
        .collect();
    if mix_ids.is_empty() {
        return;
    }
    spawn(async move {
        use futures::stream::{self, StreamExt};
        let resolved: Vec<(String, Option<u32>)> = stream::iter(mix_ids.into_iter().map(|pid| {
            let nav = nav.clone();
            async move {
                let cnt = crate::navidrome_web::fetch_playlist_live_count(&nav, &pid).await;
                (pid, cnt)
            }
        }))
        .buffer_unordered(6)
        .collect()
        .await;
        if *boot_gen.peek() != expected_boot_gen {
            return;
        }
        for (pid, cnt) in resolved {
            if let Some(count) = cnt {
                studio.sync_playlist_count(&pid, count);
            }
        }
    });
}

#[cfg(feature = "web")]
fn clear_web_audio(engine: &WebAudioEngine) {
    engine.load_gen.set(engine.load_gen.get().wrapping_add(1));
    *engine.loaded_track_id.borrow_mut() = None;
    engine.pending_seek_secs.set(None);
    engine.pending_transfer_seek.set(None);
    engine.pending_restore_autoplay_gen.set(None);
    engine
        .scrobble
        .borrow_mut()
        .reset_with_discovery(String::new(), false);
    let _ = engine.audio.pause();
    engine.audio.set_src("");
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn start_web_audio_restore(
    auth: Auth,
    engine: &WebAudioEngine,
    restore: PendingRestore,
    nav: &NavidromeSessionInfo,
    studio: &WebStudioContext,
    player_state: &mut Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
) {
    if studio.controlled_device_id.peek().is_some() {
        return;
    }
    let state_snap = player_state.peek().clone();
    let Some(track) = state_snap
        .current_track
        .as_ref()
        .filter(|t| t.id == restore.track_id)
    else {
        return;
    };
    if state_snap.offline_only && !track.is_offline_cached {
        engine.pending_seek_secs.set(None);
        if state_snap.status == PlaybackStatus::Loading {
            player_state.write().status = PlaybackStatus::Paused;
        }
        return;
    }

    let remote_active = is_remote_connect_device_active(
        &studio.connect_devices.peek(),
        &studio.local_device_id.peek(),
    );
    let should_autoplay = restore.autoplay && !remote_active;
    let is_disc = track.is_discovery || studio.is_pending_discovery_song(&track.id);

    let next_gen = engine.load_gen.get().wrapping_add(1);
    engine.load_gen.set(next_gen);
    *engine.loaded_track_id.borrow_mut() = Some(track.id.clone());
    engine
        .pending_seek_secs
        .set((restore.position_secs > 0.0).then_some(restore.position_secs));
    engine
        .pending_restore_autoplay_gen
        .set(should_autoplay.then_some(next_gen));
    engine
        .scrobble
        .borrow_mut()
        .reset_with_discovery(track.id.clone(), is_disc);

    let url = ui::subsonic_stream_url(nav, &track.id);
    engine.audio.set_src(&url);
    // Page reload is not a user gesture: keep GainNode uninitialized (fallback audio.volume)
    // so browser autoplay policies never silence audio on a suspended AudioContext.
    apply_web_gain(engine, &state_snap, Some(&url), false);
    spawn_web_replay_gain_hydration(engine, &state_snap, Some(nav), *player_state, next_gen);

    if !should_autoplay {
        let _ = engine.audio.pause();
        if player_state.peek().status == PlaybackStatus::Loading {
            player_state.write().status = PlaybackStatus::Paused;
        }
        persist_from_engine(
            auth,
            engine,
            *player_state,
            position_secs,
            duration_secs,
            studio.connect_devices,
            studio.local_device_id,
        );
    }
}

/// Filters playable (non-empty ID) tracks and adjusts `start_index` accordingly.
fn collect_playable_song_ids(tracks: &[PlayerTrack], start_index: usize) -> (Vec<String>, usize) {
    let mut ids = Vec::with_capacity(tracks.len());
    let mut resolved_start = 0usize;
    let clamped_start = start_index.min(tracks.len().saturating_sub(1));
    for (idx, t) in tracks.iter().enumerate() {
        if !t.id.trim().is_empty() {
            if idx == clamped_start {
                resolved_start = ids.len();
            }
            ids.push(t.id.clone());
        }
    }
    if resolved_start >= ids.len() {
        resolved_start = 0;
    }
    (ids, resolved_start)
}

/// Mirrors a remote `ConnectDevice` into the reactive UI `PlayerState`, `position_secs`,
/// `duration_secs`, and `remote_queue_window_offset` signals.
fn mirror_remote_device_into_ui(
    studio: &WebStudioContext,
    dev: &ConnectDevice,
    active_device_name: Option<String>,
    player_state: &mut Signal<PlayerState>,
    position_secs: &mut Signal<f64>,
    duration_secs: &mut Signal<f64>,
    remote_queue_window_offset: &mut Signal<usize>,
) {
    let (offline_only, rg_mode, rg_preamp) = {
        let p = player_state.peek();
        (p.offline_only, p.replay_gain_mode, p.replay_gain_preamp_db)
    };
    let (mut mirrored, pos, dur, win_offset) =
        build_mirrored_player_state(dev, active_device_name, now_epoch_ms());
    mirrored.offline_only = offline_only;
    mirrored.replay_gain_mode = rg_mode;
    mirrored.replay_gain_preamp_db = rg_preamp;
    if let Some(ref mut cur) = mirrored.current_track {
        studio.normalize_pending_discovery_track(cur);
        studio.apply_curation_overrides(cur);
    }
    for t in &mut mirrored.queue {
        studio.normalize_pending_discovery_track(t);
        studio.apply_curation_overrides(t);
    }
    player_state.set(mirrored);
    position_secs.set(pos);
    duration_secs.set(dur);
    remote_queue_window_offset.set(win_offset);
}

#[allow(clippy::too_many_arguments)]
fn enter_remote_control_state(
    studio: &WebStudioContext,
    #[cfg(feature = "web")] engine: Option<&WebAudioEngine>,
    #[cfg(feature = "web")] auth: Auth,
    dev: &ConnectDevice,
    controlled_device_id: &mut Signal<Option<String>>,
    remote_queue_window_offset: &mut Signal<usize>,
    local_backup: &mut Signal<Option<LocalPlaybackBackup>>,
    player_state: &mut Signal<PlayerState>,
    position_secs: &mut Signal<f64>,
    duration_secs: &mut Signal<f64>,
) {
    if controlled_device_id.peek().is_none() {
        #[cfg(feature = "web")]
        if let Some(eng) = engine {
            let _ = eng.audio.pause();
            eng.pending_restore_autoplay_gen.set(None);
            if let Some(ref mut r) = *eng.pending_restore.borrow_mut() {
                r.autoplay = false;
            }
        }
        let mut local_st = player_state.peek().clone();
        let was_active = local_st.status.is_active();
        if was_active {
            local_st.status = PlaybackStatus::Paused;
        }
        local_st.remote_device_id = None;
        local_st.remote_device_name = None;
        local_st.remote_device_platform = None;
        let local_pos = *position_secs.peek();
        let local_dur = *duration_secs.peek();

        #[cfg(feature = "web")]
        {
            let user_id = auth.peek_user_id().unwrap_or_default();
            let built = build_persisted_web_session(
                &user_id,
                &local_st,
                local_pos,
                local_dur,
                true,
                false,
                now_epoch_ms(),
            );
            save_web_session(built.as_ref());
        }

        if was_active {
            let paused_snap =
                build_connect_snapshot_from_parts(&local_st, local_pos, local_dur, now_epoch_ms());
            studio.send_connect(ConnectClientMessage::UpdateState {
                snapshot: paused_snap,
            });
        }

        local_backup.set(Some(LocalPlaybackBackup {
            state: local_st,
            position_secs: local_pos,
            duration_secs: local_dur,
        }));
    }

    controlled_device_id.set(Some(dev.device_id.clone()));
    let active_name = studio
        .connect_devices
        .peek()
        .iter()
        .find(|d| d.is_active)
        .map(|d| d.name.clone());
    mirror_remote_device_into_ui(
        studio,
        dev,
        active_name,
        player_state,
        position_secs,
        duration_secs,
        remote_queue_window_offset,
    );
}

fn exit_remote_control_state(
    studio: &WebStudioContext,
    controlled_device_id: &mut Signal<Option<String>>,
    remote_queue_window_offset: &mut Signal<usize>,
    local_backup: &mut Signal<Option<LocalPlaybackBackup>>,
    player_state: &mut Signal<PlayerState>,
    position_secs: &mut Signal<f64>,
    duration_secs: &mut Signal<f64>,
) {
    controlled_device_id.set(None);
    remote_queue_window_offset.set(0);
    let active_name = studio
        .connect_devices
        .peek()
        .iter()
        .find(|d| d.is_active)
        .map(|d| d.name.clone());
    let (offline_only, rg_mode, rg_preamp) = {
        let p = player_state.peek();
        (p.offline_only, p.replay_gain_mode, p.replay_gain_preamp_db)
    };
    if let Some(mut backup) = local_backup.write().take() {
        backup.state.active_device_name = active_name;
        backup.state.offline_only = offline_only;
        backup.state.replay_gain_mode = rg_mode;
        backup.state.replay_gain_preamp_db = rg_preamp;
        backup.state.remote_device_id = None;
        backup.state.remote_device_name = None;
        backup.state.remote_device_platform = None;
        player_state.set(backup.state);
        position_secs.set(backup.position_secs);
        duration_secs.set(backup.duration_secs);
    } else {
        let mut st = player_state.write();
        st.active_device_name = active_name;
        st.remote_device_id = None;
        st.remote_device_name = None;
        st.remote_device_platform = None;
    }
}

#[cfg(feature = "web")]
fn is_not_allowed_error(err: &wasm_bindgen::JsValue) -> bool {
    js_sys::Reflect::get(err, &wasm_bindgen::JsValue::from_str("name"))
        .ok()
        .and_then(|v| v.as_string())
        .is_some_and(|n| n == "NotAllowedError")
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn start_web_audio_track(
    engine: &WebAudioEngine,
    track: &PlayerTrack,
    is_discovery: bool,
    nav: Option<&NavidromeSessionInfo>,
    player_state: &mut Signal<PlayerState>,
    mut studio: WebStudioContext,
    autoplay: bool,
    initial_seek_secs: Option<f64>,
) {
    let state_snap = player_state.peek().clone();
    if state_snap.offline_only && !track.is_offline_cached {
        clear_web_audio(engine);
        player_state.write().status = PlaybackStatus::Error(
            "Offline Only mode is active: this track is not cached offline.".to_string(),
        );
        return;
    }
    let Some(info) = nav else {
        clear_web_audio(engine);
        player_state.write().status =
            PlaybackStatus::Error("Connect Navidrome in Settings to stream audio.".to_string());
        return;
    };
    if track.id.is_empty() {
        clear_web_audio(engine);
        player_state.write().status =
            PlaybackStatus::Error("Track is not indexed in Navidrome yet.".to_string());
        return;
    }

    let next_gen = engine.load_gen.get().wrapping_add(1);
    engine.load_gen.set(next_gen);
    engine.pending_restore_autoplay_gen.set(None);
    engine
        .pending_seek_secs
        .set(initial_seek_secs.filter(|s| s.is_finite() && *s > 0.0));
    *engine.loaded_track_id.borrow_mut() = Some(track.id.clone());
    engine
        .scrobble
        .borrow_mut()
        .reset_with_discovery(track.id.clone(), is_discovery);

    let url = ui::subsonic_stream_url(info, &track.id);
    engine.audio.set_src(&url);
    apply_web_gain(engine, &state_snap, Some(&url), autoplay);
    spawn_web_replay_gain_hydration(engine, &state_snap, Some(info), *player_state, next_gen);

    if !autoplay {
        let _ = engine.audio.pause();
        player_state.write().status = PlaybackStatus::Paused;
        return;
    }

    match engine.audio.play() {
        Ok(promise) => {
            let mut st = *player_state;
            let gen_ref = Rc::clone(&engine.load_gen);
            spawn(async move {
                if let Err(js_err) = wasm_bindgen_futures::JsFuture::from(promise).await {
                    if gen_ref.get() == next_gen
                        && matches!(
                            st.peek().status,
                            PlaybackStatus::Loading | PlaybackStatus::Playing
                        )
                    {
                        let blocked = is_not_allowed_error(&js_err);
                        {
                            let mut w = st.write();
                            w.status = PlaybackStatus::Paused;
                            if blocked {
                                w.autoplay_blocked = true;
                            }
                        }
                        if blocked {
                            studio.show_toast("Tap Play to allow audio in this browser tab");
                        }
                    }
                }
            });
        }
        Err(js_err) => {
            let blocked = is_not_allowed_error(&js_err);
            {
                let mut w = player_state.write();
                w.status = PlaybackStatus::Paused;
                if blocked {
                    w.autoplay_blocked = true;
                }
            }
            if blocked {
                studio.show_toast("Tap Play to allow audio in this browser tab");
            }
        }
    }
}

/// Maps the post-disconnect retry count to the UI hub status: a single retry
/// (including the first drop of an established connection) keeps the status in
/// `Connecting`, while two or more consecutive failed handshakes surface
/// `Unavailable` so reverse-proxy misconfigurations are visible in the popup.
#[cfg(any(feature = "web", test))]
fn connect_status_after_disconnect(retry_count: u32) -> ConnectHubStatus {
    if retry_count >= 2 {
        ConnectHubStatus::Unavailable
    } else {
        ConnectHubStatus::Connecting
    }
}

/// Compares two Connect device slices ignoring volatile keepalive timestamps (`last_seen_unix`
/// and snapshot `updated_at_unix` / `updated_at_ms`) so periodic 25s heartbeats do not cause
/// redundant re-renders.
#[cfg(any(feature = "web", test))]
fn connect_devices_visibly_equal(a: &[ConnectDevice], b: &[ConnectDevice]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.device_id == y.device_id
                && x.name == y.name
                && x.platform == y.platform
                && x.is_active == y.is_active
                && snapshots_visibly_equal(x.snapshot.as_ref(), y.snapshot.as_ref())
        })
}

#[cfg(any(feature = "web", test))]
fn snapshots_visibly_equal(a: Option<&PlaybackSnapshot>, b: Option<&PlaybackSnapshot>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            x.song_id == y.song_id
                && x.title == y.title
                && x.artist == y.artist
                && x.album == y.album
                && x.cover_art_id == y.cover_art_id
                && x.is_playing == y.is_playing
                && x.position_ms == y.position_ms
                && x.duration_ms == y.duration_ms
                && x.queue_song_ids == y.queue_song_ids
                && x.queue_index == y.queue_index
                && x.queue_window_start == y.queue_window_start
                && x.volume.to_bits() == y.volume.to_bits()
                && x.is_pending_discovery == y.is_pending_discovery
                && x.shuffle == y.shuffle
                && x.repeat_mode == y.repeat_mode
                && x.muted == y.muted
                && x.queue_tracks == y.queue_tracks
                && x.queue_tracks_offset == y.queue_tracks_offset
                && x.endless == y.endless
        }
        _ => false,
    }
}

/// Builds a fast local metadata lookup (`song_id -> PlayerTrack`) from incoming snapshot
/// `queue_tracks`, sibling Connect devices, current queue, and starred tracks so Connect
/// commands resolve tracks instantly with zero network round-trips whenever possible.
#[cfg(feature = "web")]
fn build_connect_metadata_cache(
    studio: &WebStudioContext,
    player: PlayerContext,
    snapshot_items: &[ConnectQueueItem],
) -> HashMap<String, PlayerTrack> {
    let mut cache: HashMap<String, PlayerTrack> = HashMap::new();
    for item in snapshot_items {
        if !item.song_id.is_empty() {
            let mut pt = connect_queue_item_to_player_track(item, false);
            studio.normalize_pending_discovery_track(&mut pt);
            studio.apply_curation_overrides(&mut pt);
            cache.insert(item.song_id.clone(), pt);
        }
    }
    for dev in studio.connect_devices.peek().iter() {
        if let Some(ref snap) = dev.snapshot {
            for item in &snap.queue_tracks {
                if !item.song_id.is_empty() && !cache.contains_key(&item.song_id) {
                    let mut pt = connect_queue_item_to_player_track(item, false);
                    studio.normalize_pending_discovery_track(&mut pt);
                    studio.apply_curation_overrides(&mut pt);
                    cache.insert(item.song_id.clone(), pt);
                }
            }
        }
    }
    for t in player.state_signal().peek().queue.iter() {
        if !t.id.is_empty() && !cache.contains_key(&t.id) {
            cache.insert(t.id.clone(), t.clone());
        }
    }
    for t in studio.starred_tracks.peek().iter() {
        if !t.id.is_empty() && !cache.contains_key(&t.id) {
            cache.insert(t.id.clone(), t.clone());
        }
    }
    cache
}

#[cfg(any(feature = "web", test))]
const MAX_CONNECT_HYDRATE_WINDOW: usize = 100;

/// Selects a bounded window of `song_ids` centered around `center_index` (or `target_song_id`
/// if present at a different position) so Connect hydration never drops a target track at
/// `center_index >= max_window` while keeping browser network work bounded.
/// Returns `(window_start, windowed_song_ids)`.
#[cfg(any(feature = "web", test))]
fn select_connect_hydration_window(
    song_ids: &[String],
    center_index: usize,
    target_song_id: Option<&str>,
    max_window: usize,
) -> (usize, Vec<String>) {
    if song_ids.is_empty() || max_window == 0 {
        return (0, Vec::new());
    }
    let clamped_center = center_index.min(song_ids.len() - 1);
    let effective_center = target_song_id
        .and_then(|sid| {
            song_ids
                .get(clamped_center)
                .filter(|id| id.as_str() == sid)
                .map(|_| clamped_center)
                .or_else(|| song_ids.iter().position(|id| id == sid))
        })
        .unwrap_or(clamped_center);

    if song_ids.len() <= max_window {
        return (0, song_ids.to_vec());
    }

    let leading = max_window / 4;
    let start = effective_center
        .saturating_sub(leading)
        .min(song_ids.len() - max_window);
    (start, song_ids[start..start + max_window].to_vec())
}

/// Resolves the playback index inside a hydrated queue slice, matching `target_song_id` first
/// so failed/dropped fetches before `requested_index` never shift playback onto the wrong track.
#[cfg(any(feature = "web", test))]
fn resolve_hydrated_queue_index(
    tracks: &[PlayerTrack],
    window_start: usize,
    requested_index: usize,
    target_song_id: Option<&str>,
) -> Option<usize> {
    if tracks.is_empty() {
        return None;
    }
    let relative_idx = requested_index.saturating_sub(window_start);
    if let Some(sid) = target_song_id {
        if let Some(idx) = tracks
            .get(relative_idx)
            .filter(|t| t.id == sid)
            .map(|_| relative_idx)
            .or_else(|| tracks.iter().position(|t| t.id == sid))
        {
            return Some(idx);
        }
    }
    Some(relative_idx.min(tracks.len() - 1))
}

/// Reconciles a background-hydrated `TransferPlayback` queue with the currently active track so
/// `queue[queue_index].id == active_track.id` is always preserved even when earlier tracks fail
/// to hydrate or the active track was absent from the sender's `queue_song_ids`.
#[cfg(any(feature = "web", test))]
fn reconcile_transfer_hydrated_queue(
    mut tracks: Vec<PlayerTrack>,
    window_start: usize,
    requested_index: usize,
    active_track: &PlayerTrack,
) -> (Vec<PlayerTrack>, usize) {
    let relative_idx = requested_index.saturating_sub(window_start);
    if tracks
        .get(relative_idx)
        .is_some_and(|t| t.id == active_track.id)
    {
        return (tracks, relative_idx);
    }
    if let Some(pos) = tracks.iter().position(|t| t.id == active_track.id) {
        return (tracks, pos);
    }
    let insert_idx = relative_idx.min(tracks.len());
    tracks.insert(insert_idx, active_track.clone());
    (tracks, insert_idx)
}

#[cfg(feature = "web")]
async fn resolve_song_ids_with_cache(
    studio: WebStudioContext,
    nav: Option<NavidromeSessionInfo>,
    song_ids: Vec<String>,
    cache: HashMap<String, PlayerTrack>,
    center_index: usize,
    target_song_id: Option<&str>,
) -> (Vec<PlayerTrack>, usize) {
    use futures::stream::{self, StreamExt};
    let (window_start, windowed_ids) = select_connect_hydration_window(
        &song_ids,
        center_index,
        target_song_id,
        MAX_CONNECT_HYDRATE_WINDOW,
    );
    let mut indexed: Vec<(usize, PlayerTrack)> = stream::iter(
        windowed_ids.into_iter().enumerate().map(|(pos, sid)| {
            let cached = cache.get(&sid).cloned();
            let nav = nav.clone();
            async move {
                if let Some(mut pt) = cached {
                    studio.normalize_pending_discovery_track(&mut pt);
                    studio.apply_curation_overrides(&mut pt);
                    return Some((pos, pt));
                }
                let nav = nav?;
                match crate::navidrome_web::fetch_song(&nav, &sid).await {
                    Ok(Some(mut t)) => {
                        studio.normalize_pending_discovery_track(&mut t);
                        studio.apply_curation_overrides(&mut t);
                        Some((pos, t))
                    }
                    _ => None,
                }
            }
        }),
    )
    .buffer_unordered(6)
    .collect::<Vec<_>>()
    .await
    .into_iter()
    .flatten()
    .collect();
    indexed.sort_by_key(|(pos, _)| *pos);
    let tracks = indexed.into_iter().map(|(_, t)| t).collect();
    (tracks, window_start)
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn apply_remote_connect_command(
    mut studio: WebStudioContext,
    player: PlayerContext,
    engine: Rc<Option<WebAudioEngine>>,
    controlled_device_id: &mut Signal<Option<String>>,
    suppressed_auto_remote_id: &mut Signal<Option<String>>,
    remote_queue_window_offset: &mut Signal<usize>,
    local_backup: &mut Signal<Option<LocalPlaybackBackup>>,
    player_state: &mut Signal<PlayerState>,
    position_secs: &mut Signal<f64>,
    duration_secs: &mut Signal<f64>,
    command: ConnectCommand,
) {
    // Pause targeting this device while in Remote Control Mode only silences local audio
    // without pulling the user out of Remote Control Mode.
    if matches!(command, ConnectCommand::Pause) {
        if controlled_device_id.peek().is_some() {
            if let Some(eng) = engine.as_ref() {
                let _ = eng.audio.pause();
            }
            if let Some(ref mut b) = *local_backup.write() {
                if b.state.status.is_active() {
                    b.state.status = PlaybackStatus::Paused;
                }
            }
            return;
        }
        if player.status().is_active() {
            player.toggle_play_pause();
        }
        return;
    }

    // Any other incoming command directly operates on THIS browser tab's local player:
    // exit Remote Control Mode first so the dispatcher executes locally instead of bouncing back!
    if controlled_device_id.peek().is_some() {
        suppressed_auto_remote_id.set(None);
        exit_remote_control_state(
            &studio,
            controlled_device_id,
            remote_queue_window_offset,
            local_backup,
            player_state,
            position_secs,
            duration_secs,
        );
    }

    match command {
        ConnectCommand::Play => {
            if !player.is_playing() {
                player.toggle_play_pause();
            }
        }
        ConnectCommand::Pause => unreachable!(),
        ConnectCommand::TogglePlay => player.toggle_play_pause(),
        ConnectCommand::Next => player.next(),
        ConnectCommand::Previous => player.previous(),
        ConnectCommand::Seek { position_ms } => player.seek((position_ms as f64) / 1000.0),
        ConnectCommand::SetVolume { volume } => player.set_volume(volume),
        ConnectCommand::SetMute { muted } => {
            if player.muted() != muted {
                player.toggle_mute();
            }
        }
        ConnectCommand::SetShuffle { enabled } => {
            if player.shuffle() != enabled {
                player.toggle_shuffle();
            }
        }
        ConnectCommand::SetRepeat { mode } => {
            let target = connect_repeat_to_ui(mode);
            for _ in 0..3 {
                if player.repeat() == target {
                    break;
                }
                player.cycle_repeat();
            }
        }
        ConnectCommand::JumpToQueueIndex { index } => {
            let queue = player.queue();
            if !queue.is_empty() {
                let clamped = index.min(queue.len() - 1);
                player.play_queue(queue, clamped);
            }
        }
        ConnectCommand::RemoveFromQueue { index } => {
            if index < player.queue_len() {
                player.remove_from_queue(index);
            }
        }
        ConnectCommand::SetEndless { enabled } => {
            player.set_endless(enabled);
        }
        ConnectCommand::EnqueueNext { song_ids } => {
            if song_ids.is_empty() {
                return;
            }
            let cache = build_connect_metadata_cache(&studio, player, &[]);
            let all_cached = song_ids.iter().all(|id| cache.contains_key(id));
            if all_cached {
                for sid in song_ids.iter().rev() {
                    if let Some(track) = cache.get(sid).cloned() {
                        player.enqueue_next(track);
                    }
                }
            } else {
                let nav = studio.navidrome_info();
                let my_gen = studio.transfer_gen.peek().wrapping_add(1);
                studio.transfer_gen.set(my_gen);
                let controlled_id = *controlled_device_id;
                spawn(async move {
                    let (tracks, _) =
                        resolve_song_ids_with_cache(studio, nav, song_ids, cache, 0, None).await;
                    if tracks.is_empty()
                        || *studio.transfer_gen.peek() != my_gen
                        || controlled_id.peek().is_some()
                        || player.state_signal().peek().remote_device_id.is_some()
                    {
                        return;
                    }
                    for track in tracks.into_iter().rev() {
                        player.enqueue_next(track);
                    }
                });
            }
        }
        ConnectCommand::EnqueueLast { song_ids } => {
            if song_ids.is_empty() {
                return;
            }
            let cache = build_connect_metadata_cache(&studio, player, &[]);
            let all_cached = song_ids.iter().all(|id| cache.contains_key(id));
            if all_cached {
                for sid in &song_ids {
                    if let Some(track) = cache.get(sid).cloned() {
                        player.enqueue_last(track);
                    }
                }
            } else {
                let nav = studio.navidrome_info();
                let my_gen = studio.transfer_gen.peek().wrapping_add(1);
                studio.transfer_gen.set(my_gen);
                let controlled_id = *controlled_device_id;
                spawn(async move {
                    let (tracks, _) =
                        resolve_song_ids_with_cache(studio, nav, song_ids, cache, 0, None).await;
                    if tracks.is_empty()
                        || *studio.transfer_gen.peek() != my_gen
                        || controlled_id.peek().is_some()
                        || player.state_signal().peek().remote_device_id.is_some()
                    {
                        return;
                    }
                    for track in tracks {
                        player.enqueue_last(track);
                    }
                });
            }
        }
        ConnectCommand::TransferPlayback { snapshot, .. } => {
            // Sync playback settings from the transferred snapshot.
            let target_vol = sanitize_volume(snapshot.volume);
            if (player.volume() - target_vol).abs() > 0.005 {
                player.set_volume(target_vol);
            }
            if player.muted() != snapshot.muted {
                player.toggle_mute();
            }
            if player.shuffle() != snapshot.shuffle {
                player.toggle_shuffle();
            }
            let target_repeat = connect_repeat_to_ui(snapshot.repeat_mode);
            for _ in 0..3 {
                if player.repeat() == target_repeat {
                    break;
                }
                player.cycle_repeat();
            }
            if player.endless() != snapshot.endless {
                player.set_endless(snapshot.endless);
            }

            let target_secs = (snapshot.interpolated_position_ms(now_epoch_ms()) as f64) / 1000.0;
            let queue_ids = snapshot.queue_song_ids.clone();
            let requested_index = snapshot.queue_index;
            let should_play = snapshot.is_playing;
            let mut cache = build_connect_metadata_cache(&studio, player, &snapshot.queue_tracks);

            // Fast synchronous path: every song in `queue_ids` is already in `snapshot.queue_tracks` / cache
            // and the active song (if specified) is present in `queue_ids`.
            let fast_target_id = snapshot
                .song_id
                .as_deref()
                .or_else(|| queue_ids.get(requested_index).map(String::as_str));
            let active_in_queue = snapshot
                .song_id
                .as_deref()
                .is_none_or(|sid| queue_ids.iter().any(|id| id == sid));
            if !queue_ids.is_empty()
                && active_in_queue
                && queue_ids.iter().all(|id| cache.contains_key(id))
            {
                let tracks: Vec<PlayerTrack> = queue_ids
                    .iter()
                    .filter_map(|id| cache.get(id).cloned())
                    .collect();
                if let Some(idx) =
                    resolve_hydrated_queue_index(&tracks, 0, requested_index, fast_target_id)
                {
                    if let Some(eng) = engine.as_ref() {
                        eng.pending_transfer_seek
                            .set((target_secs > 0.0).then_some(target_secs));
                    }
                    player.play_queue_with_autoplay(tracks, idx, should_play);
                    player.set_playback_source(None, None);
                    if target_secs > 0.0 {
                        player.seek(target_secs);
                    }
                    return;
                }
            }

            if let Some(song_id) = snapshot.song_id {
                let nav_opt = studio.navidrome_info();
                let mut pt = cache.get(&song_id).cloned().unwrap_or_else(|| {
                    let cover_id = snapshot
                        .cover_art_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&song_id);
                    PlayerTrack {
                        id: song_id.clone(),
                        title: snapshot
                            .title
                            .clone()
                            .unwrap_or_else(|| "Transferred Track".to_string()),
                        artist: snapshot
                            .artist
                            .clone()
                            .unwrap_or_else(|| "Unknown Artist".to_string()),
                        album: snapshot.album.clone(),
                        cover_art_url: Some(web_cover_art_url(cover_id, 256)),
                        cover_art_id: snapshot.cover_art_id.clone().or_else(|| Some(song_id.clone())),
                        duration_secs: Some((snapshot.duration_ms / 1000) as u32),
                        is_discovery: snapshot.is_pending_discovery,
                        ..Default::default()
                    }
                });
                studio.normalize_pending_discovery_track(&mut pt);
                studio.apply_curation_overrides(&mut pt);
                cache.insert(song_id.clone(), pt.clone());

                if let Some(eng) = engine.as_ref() {
                    eng.pending_transfer_seek
                        .set((target_secs > 0.0).then_some(target_secs));
                }
                player.play_track_with_autoplay(pt, should_play);
                player.set_playback_source(None, None);
                if target_secs > 0.0 {
                    player.seek(target_secs);
                }

                // Hydrate any remaining uncached queue entries around `requested_index` with bounded concurrency.
                let my_gen = *studio.transfer_gen.peek();
                if queue_ids.len() > 1 {
                    let active_song_id = song_id.clone();
                    let controlled_id = *controlled_device_id;
                    spawn(async move {
                        let (tracks, window_start) = resolve_song_ids_with_cache(
                            studio,
                            nav_opt,
                            queue_ids,
                            cache,
                            requested_index,
                            Some(active_song_id.as_str()),
                        )
                        .await;
                        if *studio.transfer_gen.peek() != my_gen
                            || controlled_id.peek().is_some()
                            || player.state_signal().peek().remote_device_id.is_some()
                        {
                            return;
                        }
                        if !tracks.is_empty() {
                            let mut state_sig = player.state_signal();
                            let mut state = state_sig.write();
                            if state.remote_device_id.is_none() {
                                if let Some(current_track) = state
                                    .current_track
                                    .as_ref()
                                    .filter(|t| t.id == active_song_id)
                                    .cloned()
                                {
                                    let (reconciled_queue, resolved_idx) =
                                        reconcile_transfer_hydrated_queue(
                                            tracks,
                                            window_start,
                                            requested_index,
                                            &current_track,
                                        );
                                    state.queue = reconciled_queue;
                                    state.queue_index = Some(resolved_idx);
                                    state.source_mix_slug = None;
                                    state.source_playlist_id = None;
                                }
                            }
                        }
                    });
                }
            } else if !queue_ids.is_empty() {
                let nav_opt = studio.navidrome_info();
                let my_gen = studio.transfer_gen.peek().wrapping_add(1);
                studio.transfer_gen.set(my_gen);
                let engine_for_spawn = Rc::clone(&engine);
                let controlled_id = *controlled_device_id;
                let target_song_id = queue_ids.get(requested_index).cloned();
                spawn(async move {
                    let (tracks, window_start) = resolve_song_ids_with_cache(
                        studio,
                        nav_opt,
                        queue_ids,
                        cache,
                        requested_index,
                        target_song_id.as_deref(),
                    )
                    .await;
                    if tracks.is_empty()
                        || *studio.transfer_gen.peek() != my_gen
                        || controlled_id.peek().is_some()
                        || player.state_signal().peek().remote_device_id.is_some()
                    {
                        return;
                    }
                    let Some(idx) = resolve_hydrated_queue_index(
                        &tracks,
                        window_start,
                        requested_index,
                        target_song_id.as_deref(),
                    ) else {
                        return;
                    };
                    if let Some(eng) = engine_for_spawn.as_ref() {
                        eng.pending_transfer_seek
                            .set((target_secs > 0.0).then_some(target_secs));
                    }
                    player.play_queue_with_autoplay(tracks, idx, should_play);
                    player.set_playback_source(None, None);
                    if target_secs > 0.0 {
                        player.seek(target_secs);
                    }
                });
            }
        }
        ConnectCommand::LoadQueue {
            song_ids,
            start_index,
            start_position_ms,
            autoplay,
        } => {
            if song_ids.is_empty() {
                return;
            }
            let target_secs = (start_position_ms as f64) / 1000.0;
            let target_song_id = song_ids.get(start_index).cloned();
            let cache = build_connect_metadata_cache(&studio, player, &[]);
            if song_ids.iter().all(|id| cache.contains_key(id)) {
                let tracks: Vec<PlayerTrack> = song_ids
                    .iter()
                    .filter_map(|id| cache.get(id).cloned())
                    .collect();
                if let Some(idx) = resolve_hydrated_queue_index(
                    &tracks,
                    0,
                    start_index,
                    target_song_id.as_deref(),
                ) {
                    if let Some(eng) = engine.as_ref() {
                        eng.pending_transfer_seek
                            .set((target_secs > 0.0).then_some(target_secs));
                    }
                    player.play_queue_with_autoplay(tracks, idx, autoplay);
                    player.set_playback_source(None, None);
                    if target_secs > 0.0 {
                        player.seek(target_secs);
                    }
                    return;
                }
            }
            let nav_opt = studio.navidrome_info();
            let my_gen = studio.transfer_gen.peek().wrapping_add(1);
            studio.transfer_gen.set(my_gen);
            let engine_for_spawn = Rc::clone(&engine);
            let controlled_id = *controlled_device_id;
            spawn(async move {
                let (tracks, window_start) = resolve_song_ids_with_cache(
                    studio,
                    nav_opt,
                    song_ids,
                    cache,
                    start_index,
                    target_song_id.as_deref(),
                )
                .await;
                if tracks.is_empty()
                    || *studio.transfer_gen.peek() != my_gen
                    || controlled_id.peek().is_some()
                    || player.state_signal().peek().remote_device_id.is_some()
                {
                    return;
                }
                let Some(idx) = resolve_hydrated_queue_index(
                    &tracks,
                    window_start,
                    start_index,
                    target_song_id.as_deref(),
                ) else {
                    return;
                };
                if let Some(eng) = engine_for_spawn.as_ref() {
                    eng.pending_transfer_seek
                        .set((target_secs > 0.0).then_some(target_secs));
                }
                player.play_queue_with_autoplay(tracks, idx, autoplay);
                player.set_playback_source(None, None);
                if target_secs > 0.0 {
                    player.seek(target_secs);
                }
            });
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn js_day_to_iso_weekday(js_day: u32) -> u8 {
    if js_day == 0 {
        7
    } else {
        js_day as u8
    }
}

/// Returns the browser's current local hour (`0..=23`) on WASM, or `None` on non-WASM targets.
pub fn local_browser_hour() -> Option<u8> {
    #[cfg(target_arch = "wasm32")]
    {
        Some(js_sys::Date::new_0().get_hours() as u8)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// Returns the browser's current local ISO weekday (`1` = Monday .. `7` = Sunday) on WASM,
/// or `None` on non-WASM targets.
pub fn local_browser_weekday() -> Option<u8> {
    #[cfg(target_arch = "wasm32")]
    {
        Some(js_day_to_iso_weekday(js_sys::Date::new_0().get_day()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

#[cfg(target_arch = "wasm32")]
const LIVE_WEATHER_LOCATION_KEY: &str = "soulbeet_live_weather_location";

fn load_live_weather_location() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(LIVE_WEATHER_LOCATION_KEY).ok().flatten())
            .is_some_and(|v| v == "1")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// Rounds a coordinate to `0.1` degrees (~11 km city-scale accuracy) and normalizes `-0.0` to `0.0`.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn round_coord_tenth(v: f64) -> f64 {
    let rounded = (v * 10.0).round() / 10.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Validates raw browser coordinates (rejecting NaN, Infinity, out-of-range, and Null Island
/// `(0.0, 0.0)`) and rounds them to `0.1` degrees before network transmission.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn sanitize_browser_coords(lat: f64, lon: f64) -> Option<(f64, f64)> {
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
        || (lat == 0.0 && lon == 0.0)
    {
        return None;
    }
    Some((round_coord_tenth(lat), round_coord_tenth(lon)))
}

/// Result of a coarse browser geolocation request.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum BrowserGeoResult {
    Coords(f64, f64),
    PermissionDenied,
    Unavailable,
}

/// Requests coarse (`0.1` degree) browser coordinates via `navigator.geolocation`.
///
/// Closure lifetimes are retained in a self-releasing `Rc<RefCell<...>>` holder until the browser
/// actually invokes either callback (then dropped on the next microtask via `spawn_local`), so a
/// timeout or cancelled future while the user reads the permission prompt NEVER causes a
/// `wasm-bindgen` dropped-closure JS exception.
pub async fn fetch_browser_coarse_coords(interactive_prompt: bool) -> BrowserGeoResult {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;

        struct GeoWatchGuard {
            geolocation: web_sys::Geolocation,
            watch_id: i32,
            _on_success: Closure<dyn FnMut(web_sys::Position)>,
            _on_error: Closure<dyn FnMut(web_sys::PositionError)>,
        }

        impl Drop for GeoWatchGuard {
            fn drop(&mut self) {
                // Cancel the browser watch BEFORE dropping the JS closures so late
                // callbacks cannot fire after timeout, completion, or unmount.
                self.geolocation.clear_watch(self.watch_id);
            }
        }

        let Some(window) = web_sys::window() else {
            return BrowserGeoResult::Unavailable;
        };
        let Ok(geolocation) = window.navigator().geolocation() else {
            return BrowserGeoResult::Unavailable;
        };
        let options = web_sys::PositionOptions::new();
        options.set_enable_high_accuracy(false);
        options.set_maximum_age(600_000);
        let geo_timeout_ms: u32 = if interactive_prompt { 10_000 } else { 2_500 };
        options.set_timeout(geo_timeout_ms);

        let (tx, rx) = futures::channel::oneshot::channel::<BrowserGeoResult>();
        let tx_cell = Rc::new(std::cell::RefCell::new(Some(tx)));

        let tx_ok = Rc::clone(&tx_cell);
        let on_success =
            Closure::<dyn FnMut(web_sys::Position)>::new(move |pos: web_sys::Position| {
                let coords = pos.coords();
                let res = match sanitize_browser_coords(coords.latitude(), coords.longitude()) {
                    Some((lat, lon)) => BrowserGeoResult::Coords(lat, lon),
                    None => BrowserGeoResult::Unavailable,
                };
                if let Some(sender) = tx_ok.borrow_mut().take() {
                    let _ = sender.send(res);
                }
            });

        let tx_err = Rc::clone(&tx_cell);
        let on_error =
            Closure::<dyn FnMut(web_sys::PositionError)>::new(move |err: web_sys::PositionError| {
                let res = if err.code() == web_sys::PositionError::PERMISSION_DENIED {
                    BrowserGeoResult::PermissionDenied
                } else {
                    BrowserGeoResult::Unavailable
                };
                if let Some(sender) = tx_err.borrow_mut().take() {
                    let _ = sender.send(res);
                }
            });

        let Ok(watch_id) = geolocation.watch_position_with_error_callback_and_options(
            on_success.as_ref().unchecked_ref(),
            Some(on_error.as_ref().unchecked_ref()),
            &options,
        ) else {
            return BrowserGeoResult::Unavailable;
        };
        let _guard = GeoWatchGuard {
            geolocation,
            watch_id,
            _on_success: on_success,
            _on_error: on_error,
        };

        let wait_ms: u32 = if interactive_prompt { 30_000 } else { 2_500 };
        let timeout = gloo_timers::future::TimeoutFuture::new(wait_ms);
        futures::pin_mut!(rx);
        futures::pin_mut!(timeout);
        match futures::future::select(rx, timeout).await {
            futures::future::Either::Left((Ok(res), _)) => res,
            _ => {
                let _ = tx_cell.borrow_mut().take();
                BrowserGeoResult::Unavailable
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = interactive_prompt;
        BrowserGeoResult::Unavailable
    }
}

/// Fetches active contextual mixes with the browser's local clock and optional coarse location
/// when the user has opted into live weather location.
/// Returns `(result, permission_was_denied)` so callers can automatically clear the persisted
/// live-location preference if the user revoked browser geolocation permission.
pub async fn fetch_contextual_mixes_with_context(
    auth: &Auth,
    live_location: bool,
) -> (Result<Vec<ContextualMixSummary>, ServerFnError>, bool) {
    let local_hour = local_browser_hour();
    let local_weekday = local_browser_weekday();
    let (lat, lon, perm_denied) = if live_location {
        match fetch_browser_coarse_coords(false).await {
            BrowserGeoResult::Coords(la, lo) => (Some(la), Some(lo), false),
            BrowserGeoResult::PermissionDenied => (None, None, true),
            BrowserGeoResult::Unavailable => (None, None, false),
        }
    } else {
        (None, None, false)
    };
    let res = auth
        .call(api::list_active_contextual_mixes(
            local_hour,
            local_weekday,
            lat,
            lon,
        ))
        .await;
    (res, perm_denied)
}

fn load_or_create_device_id() -> String {
    #[cfg(feature = "web")]
    {
        // Use per-tab sessionStorage so opening/closing a second browser tab never
        // collides with or unregisters the active tab's Connect device ID.
        if let Some(storage) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) {
            if let Ok(Some(existing)) = storage.get_item("soulbeet.connect.device_id") {
                if !existing.trim().is_empty() {
                    return existing;
                }
            }
            let generated = format!("web-{}", js_sys::Math::random().to_bits());
            let _ = storage.set_item("soulbeet.connect.device_id", &generated);
            return generated;
        }
        // Private browsing or blocked storage: still generate a unique per-tab ID.
        format!("web-{}", js_sys::Math::random().to_bits())
    }
    #[cfg(not(feature = "web"))]
    {
        "web-studio".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrobble_tracker_sends_now_playing_once_and_ignores_seek_jumps() {
        let mut tracker = ScrobbleTracker::default();
        tracker.reset("song-42".into());

        // Now-playing fires exactly once per track play
        assert_eq!(tracker.on_playing().as_deref(), Some("song-42"));
        assert_eq!(tracker.on_playing(), None);

        // Short tracks (< 30s) never scrobble
        for sec in 0..25 {
            assert_eq!(tracker.on_timeupdate(f64::from(sec), 25.0), None);
        }

        // Seeking straight to 95s on a 100s track does NOT count as 95s listened
        tracker.reset("song-99".into());
        assert_eq!(tracker.on_timeupdate(0.0, 100.0), None);
        assert_eq!(tracker.on_timeupdate(95.0, 100.0), None);
        assert_eq!(tracker.on_timeupdate(96.0, 100.0), None);

        // Listening monotonically past 50% (50s of 100s) triggers scrobble exactly once
        tracker.reset("song-100".into());
        let mut triggered = 0;
        for step in 0..=60 {
            if tracker.on_timeupdate(f64::from(step), 100.0).is_some() {
                triggered += 1;
            }
        }
        assert_eq!(triggered, 1);

        // Long tracks (> 480s) cap scrobble threshold at 240s
        tracker.reset("song-long".into());
        let mut scrobble_at = None;
        for step in 0..=300 {
            if tracker.on_timeupdate(f64::from(step), 600.0).is_some() {
                scrobble_at = Some(step);
            }
        }
        assert_eq!(scrobble_at, Some(240));
    }

    #[test]
    fn connect_device_visible_equality_ignores_keepalive_timestamps() {
        let base = ConnectDevice {
            device_id: "d1".into(),
            name: "Web Studio".into(),
            platform: shared::client::DevicePlatform::Web,
            is_active: true,
            last_seen_unix: 100,
            snapshot: Some(PlaybackSnapshot {
                song_id: Some("s1".into()),
                title: Some("Song".into()),
                artist: Some("Artist".into()),
                album: None,
                cover_art_id: None,
                is_playing: true,
                position_ms: 10_000,
                duration_ms: 180_000,
                queue_song_ids: vec!["s1".into()],
                queue_index: 0,
                queue_window_start: 0,
                volume: 1.0,
                is_pending_discovery: false,
                updated_at_unix: 100,
                updated_at_ms: 100_000,
                shuffle: false,
                repeat_mode: ConnectRepeatMode::Off,
                muted: false,
                queue_tracks: Vec::new(),
                queue_tracks_offset: 0,
                endless: true,
            }),
        };
        let mut heartbeat_update = base.clone();
        heartbeat_update.last_seen_unix = 125;
        if let Some(ref mut snap) = heartbeat_update.snapshot {
            snap.updated_at_unix = 125;
        }
        assert!(connect_devices_visibly_equal(
            std::slice::from_ref(&base),
            &[heartbeat_update]
        ));

        let mut active_changed = base.clone();
        active_changed.is_active = false;
        assert!(!connect_devices_visibly_equal(&[base], &[active_changed]));
    }

    #[test]
    fn connect_status_marks_hub_unavailable_after_repeated_failures() {
        assert_eq!(connect_status_after_disconnect(0), ConnectHubStatus::Connecting);
        assert_eq!(connect_status_after_disconnect(1), ConnectHubStatus::Connecting);
        assert_eq!(connect_status_after_disconnect(2), ConnectHubStatus::Unavailable);
        assert_eq!(connect_status_after_disconnect(5), ConnectHubStatus::Unavailable);
    }

    #[test]
    fn js_day_to_iso_weekday_maps_sunday_to_seven_and_mon_to_sat_directly() {
        assert_eq!(js_day_to_iso_weekday(0), 7);
        assert_eq!(js_day_to_iso_weekday(1), 1);
        assert_eq!(js_day_to_iso_weekday(2), 2);
        assert_eq!(js_day_to_iso_weekday(3), 3);
        assert_eq!(js_day_to_iso_weekday(4), 4);
        assert_eq!(js_day_to_iso_weekday(5), 5);
        assert_eq!(js_day_to_iso_weekday(6), 6);
    }

    #[test]
    fn round_coord_tenth_rounds_to_nearest_tenth_degree() {
        assert!((round_coord_tenth(48.8582) - 48.9).abs() < 1e-9);
        assert!((round_coord_tenth(2.3387) - 2.3).abs() < 1e-9);
        assert!((round_coord_tenth(-33.8688) - (-33.9)).abs() < 1e-9);
        assert!((round_coord_tenth(0.04) - 0.0).abs() < 1e-9);
        assert!((round_coord_tenth(45.75) - 45.8).abs() < 1e-9);
        assert!(!round_coord_tenth(-0.04).is_sign_negative());
        assert!(!round_coord_tenth(-0.0).is_sign_negative());
        assert_eq!(sanitize_browser_coords(0.0, 0.0), None);
        assert_eq!(sanitize_browser_coords(f64::NAN, 2.3), None);
        assert_eq!(sanitize_browser_coords(91.0, 2.3), None);
        assert_eq!(sanitize_browser_coords(45.75, 4.84), Some((45.8, 4.8)));
    }

    #[test]
    fn acquire_key_distinguishes_same_title_recordings_by_mbid() {
        let studio_rec = acquire_key(
            Some("11111111-1111-1111-1111-111111111111"),
            None,
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        let live_rec = acquire_key(
            Some("22222222-2222-2222-2222-222222222222"),
            None,
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        assert_ne!(studio_rec, live_rec);
        assert_eq!(studio_rec, "mbid:11111111-1111-1111-1111-111111111111");

        // Blank or missing MBID and catalog_id falls back to normalized artist::title
        assert_eq!(
            acquire_key(
                Some("  "),
                Some("   "),
                " Blue Öyster Cult ",
                " (Don't Fear) The Reaper "
            ),
            acquire_key(None, None, "blue öyster cult", "(don't fear) the reaper")
        );
    }

    #[test]
    fn acquire_key_distinguishes_deezer_tracks_without_mbid_and_correlates_ws_events() {
        let edition_a = acquire_key(
            None,
            Some("deezer:track:111"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        let edition_b = acquire_key(
            None,
            Some("deezer:track:222"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        );
        assert_ne!(edition_a, edition_b);
        assert_eq!(edition_a, "id:deezer:track:111");
        assert_eq!(edition_b, "id:deezer:track:222");

        // Pre-response WS event (before HTTP returns request_id) correlates to the unique in-flight entry
        let mut states = HashMap::new();
        states.insert(
            edition_a.clone(),
            AcquireTrackState {
                request_id: String::new(),
                job_id: None,
                recording_mbid: None,
                catalog_id: Some("deezer:track:111".to_string()),
                artist: "Blue Öyster Cult".to_string(),
                title: "(Don't Fear) The Reaper".to_string(),
                badge: AcquireStageBadge::Acquiring { label: None },
                manual_choice: None,
            },
        );

        let early_ws = AcquireAndPlayEvent {
            request_id: "req-111".to_string(),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            recording_mbid: None,
            stage: AcquireAndPlayStage::Acquiring {
                backend_id: "slskd".to_string(),
                backend_name: "Soulseek".to_string(),
                source: None,
                quality: None,
            },
        };
        let (matched_key, _, _, matched_cid) = resolve_acquire_event_key(&states, &early_ws);
        assert_eq!(matched_key, edition_a);
        assert_eq!(matched_cid.as_deref(), Some("deezer:track:111"));

        // Once request_id is recorded on edition_a and edition_b starts in parallel,
        // both correlate independently without colliding.
        states.get_mut(&edition_a).unwrap().request_id = "req-111".to_string();
        states.get_mut(&edition_a).unwrap().job_id = Some("job-111".to_string());
        states.insert(
            edition_b.clone(),
            AcquireTrackState {
                request_id: String::new(),
                job_id: None,
                recording_mbid: None,
                catalog_id: Some("deezer:track:222".to_string()),
                artist: "Blue Öyster Cult".to_string(),
                title: "(Don't Fear) The Reaper".to_string(),
                badge: AcquireStageBadge::Acquiring { label: None },
                manual_choice: None,
            },
        );

        let post_ws_a = AcquireAndPlayEvent {
            request_id: "req-111".to_string(),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            recording_mbid: None,
            stage: AcquireAndPlayStage::Importing,
        };
        let (key_a, job_a, _, cid_a) = resolve_acquire_event_key(&states, &post_ws_a);
        assert_eq!(key_a, edition_a);
        assert_eq!(job_a.as_deref(), Some("job-111"));
        assert_eq!(cid_a.as_deref(), Some("deezer:track:111"));

        let early_ws_b = AcquireAndPlayEvent {
            request_id: "req-222".to_string(),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            recording_mbid: None,
            stage: AcquireAndPlayStage::Indexing,
        };
        let (key_b, job_b, _, cid_b) = resolve_acquire_event_key(&states, &early_ws_b);
        assert_eq!(key_b, edition_b);
        assert_eq!(job_b, None);
        assert_eq!(cid_b.as_deref(), Some("deezer:track:222"));
    }

    #[test]
    fn scrobble_tracker_suppresses_discovery_and_resets_cleanly_on_track_transition() {
        let mut tracker = ScrobbleTracker::default();

        // Discovery preview suppresses both now-playing and full scrobble
        tracker.reset_with_discovery("disc-1".into(), true);
        assert_eq!(tracker.on_playing(), None);
        for step in 0..=120 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 120.0), None);
        }

        // Transitioning to a normal library track starts fresh with zero bleed-over
        tracker.reset_with_discovery("lib-1".into(), false);
        assert_eq!(tracker.on_playing().as_deref(), Some("lib-1"));
        assert_eq!(tracker.on_playing(), None);
        let mut scrobbled = None;
        for step in 0..=70 {
            if let Some(id) = tracker.on_timeupdate(f64::from(step), 120.0) {
                assert!(scrobbled.is_none(), "must scrobble only once");
                scrobbled = Some((step, id));
            }
        }
        assert_eq!(scrobbled, Some((60, "lib-1".to_string())));

        // Transitioning back to discovery immediately suppresses both signals
        tracker.reset_with_discovery("disc-2".into(), true);
        assert_eq!(tracker.on_playing(), None);
        for step in 0..=100 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 100.0), None);
        }

        // Late discovery identification mid-play stops any pending scrobble
        tracker.reset_with_discovery("late-disc".into(), false);
        for step in 0..=40 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 100.0), None);
        }
        tracker.mark_discovery_if_matching("late-disc");
        for step in 41..=100 {
            assert_eq!(tracker.on_timeupdate(f64::from(step), 100.0), None);
        }
    }

    #[test]
    fn persisted_web_prefs_roundtrip_and_sanitizes_volume_and_repeat() {
        assert_eq!(WEB_PLAYER_PREFS_STORAGE_KEY, "soulbeet.web_player.prefs.v1");
        assert_eq!(
            WEB_PLAYER_SESSION_STORAGE_KEY,
            "soulbeet.web_player.session.v1"
        );
        let mut st = PlayerState::default();
        st.volume = 0.65;
        st.muted = true;
        st.shuffle = true;
        st.repeat = RepeatMode::One;

        let prefs = PersistedWebPrefs::from_state(&st);
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains("\"repeat\":\"one\""));

        let decoded: PersistedWebPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.sanitized_volume(), 0.65);
        assert!(decoded.muted);
        assert!(decoded.shuffle);
        assert_eq!(decoded.repeat_mode(), RepeatMode::One);

        // Out-of-range volume and unknown repeat values sanitize cleanly
        let edge: PersistedWebPrefs = serde_json::from_str(
            r#"{"volume": 4.2, "muted": false, "shuffle": false, "repeat": "bogus"}"#,
        )
        .unwrap();
        assert_eq!(edge.sanitized_volume(), 1.0);
        assert_eq!(edge.repeat_mode(), RepeatMode::Off);

        let negative = PersistedWebPrefs {
            volume: -0.5,
            muted: false,
            shuffle: false,
            repeat: "ALL".into(),
            replay_gain_mode: "auto".into(),
            replay_gain_preamp_db: 9.0,
        };
        assert_eq!(negative.sanitized_volume(), 0.0);
        assert_eq!(negative.repeat_mode(), RepeatMode::All);
        assert_eq!(negative.replay_gain_mode(), ReplayGainMode::Auto);
        assert_eq!(negative.sanitized_replay_gain_preamp_db(), 6.0);

        let nan_vol = PersistedWebPrefs {
            volume: f32::NAN,
            replay_gain_preamp_db: f32::NAN,
            ..Default::default()
        };
        assert_eq!(nan_vol.sanitized_volume(), 1.0);
        assert_eq!(nan_vol.replay_gain_mode(), ReplayGainMode::Track);
        assert_eq!(nan_vol.sanitized_replay_gain_preamp_db(), 0.0);
    }

    #[test]
    fn same_origin_stream_url_detection_guards_web_audio_cors() {
        assert!(is_same_origin_stream_url(
            "/api/navidrome-proxy/rest/stream.view?id=s1",
            None
        ));
        assert!(is_same_origin_stream_url(
            "https://music.example.com/api/navidrome-proxy/rest/stream.view?id=s1",
            Some("https://music.example.com")
        ));
        assert!(!is_same_origin_stream_url(
            "https://navidrome.other.example/rest/stream.view?id=s1",
            Some("https://music.example.com")
        ));
        assert!(!is_same_origin_stream_url(
            "//navidrome.other.example/rest/stream.view?id=s1",
            Some("https://music.example.com")
        ));
        assert!(!is_same_origin_stream_url("", Some("https://music.example.com")));
    }

    #[test]
    fn web_effective_gain_uses_album_context_in_auto_mode() {
        let mut st = PlayerState::default();
        st.volume = 0.8;
        st.replay_gain_mode = ReplayGainMode::Auto;
        st.replay_gain_preamp_db = 0.0;
        let track = PlayerTrack {
            id: "t1".into(),
            album: Some("OutRun".into()),
            replay_gain: Some(ReplayGainInfo {
                track_gain: Some(-12.0),
                album_gain: Some(-6.0),
                track_peak: Some(0.9),
                album_peak: Some(0.9),
            }),
            ..Default::default()
        };
        st.current_track = Some(track.clone());
        st.queue = vec![track];
        st.queue_index = Some(0);
        st.source_album_id = Some("al-1".into());

        let (rg_album, eff_album) = compute_web_effective_gain(&st);
        let expected_album = 10f32.powf(-6.0 / 20.0);
        assert!((rg_album - expected_album).abs() < 1e-4);
        assert!((eff_album - 0.8 * expected_album).abs() < 1e-4);

        // Enabling shuffle switches Auto from album gain to track gain
        st.shuffle = true;
        let (rg_shuf, _) = compute_web_effective_gain(&st);
        let expected_track = 10f32.powf(-12.0 / 20.0);
        assert!((rg_shuf - expected_track).abs() < 1e-4);
    }

    #[test]
    fn persisted_web_session_roundtrip_rederives_cover_art_and_hydrates_state() {
        let track_a = PlayerTrack {
            id: "song-a".into(),
            title: "Nightcall".into(),
            artist: "Kavinsky".into(),
            album: Some("OutRun".into()),
            cover_art_url: Some("https://ephemeral-creds.example/old".into()),
            cover_art_id: Some("al-99".into()),
            duration_secs: Some(258),
            is_discovery: false,
            starred: true,
            rating: 5,
            codec_badge: Some("FLAC 16/44.1".into()),
            ..Default::default()
        };
        let track_b = PlayerTrack {
            id: "song-b".into(),
            title: "Staged Cut".into(),
            artist: "New Act".into(),
            album: None,
            cover_art_url: None,
            cover_art_id: None,
            duration_secs: Some(200),
            is_discovery: true,
            discovery_track_id: Some("dt-7".into()),
            days_remaining: Some(11),
            reason_label: Some("Fresh Picks".into()),
            ..Default::default()
        };

        let mut st = PlayerState::default();
        st.volume = 0.72;
        st.shuffle = true;
        st.repeat = RepeatMode::All;
        st.hydrate_restored_session(
            vec![track_a.clone(), track_b.clone()],
            1,
            PlaybackStatus::Playing,
        );

        let session = build_persisted_web_session(
            "user-a",
            &st,
            84.5,
            200.0,
            false,
            false,
            1_700_000_000_000,
        )
        .expect("non-empty queue should produce a session");
        assert_eq!(session.user_id, "user-a");
        let json = serde_json::to_string(&session).unwrap();
        // Ephemeral cover_art_url must never be serialized
        assert!(!json.contains("ephemeral-creds.example"));

        let decoded: PersistedWebSession = serde_json::from_str(&json).unwrap();
        let prefs = PersistedWebPrefs::from_state(&st);
        let (hydrated, pos, dur, pending) =
            hydrate_initial_player_state(Some(prefs), Some(decoded), Some("user-a"));

        assert_eq!(hydrated.volume, 0.72);
        assert!(hydrated.shuffle);
        assert_eq!(hydrated.repeat, RepeatMode::All);
        assert_eq!(hydrated.queue.len(), 2);
        assert_eq!(hydrated.queue_index, Some(1));
        assert_eq!(hydrated.status, PlaybackStatus::Loading);
        assert!(!hydrated.autoplay_blocked);
        assert_eq!(pos, 84.5);
        assert_eq!(dur, 200.0);

        // Cover art URL is re-derived cleanly from cover_art_id (and falls back to id)
        assert_eq!(
            hydrated.queue[0].cover_art_url.as_deref(),
            Some("/api/cover-art/al-99?size=256")
        );
        assert_eq!(
            hydrated.queue[1].cover_art_url.as_deref(),
            Some("/api/cover-art/song-b?size=256")
        );
        let cur = hydrated.current_track.as_ref().unwrap();
        assert_eq!(cur.id, "song-b");
        assert!(cur.is_discovery);
        assert_eq!(cur.discovery_track_id.as_deref(), Some("dt-7"));
        assert_eq!(cur.days_remaining, Some(11));

        assert_eq!(
            pending,
            Some(PendingRestore {
                track_id: "song-b".into(),
                position_secs: 84.5,
                autoplay: true,
            })
        );
    }

    #[test]
    fn persisted_web_session_rejects_mismatched_or_missing_user_id() {
        let mut st = PlayerState::default();
        st.volume = 0.55;
        st.hydrate_restored_session(
            vec![PlayerTrack {
                id: "secret-song".into(),
                title: "Private Track".into(),
                artist: "User A Artist".into(),
                duration_secs: Some(190),
                ..Default::default()
            }],
            0,
            PlaybackStatus::Playing,
        );

        // Empty user_id cannot produce a persisted session
        assert_eq!(
            build_persisted_web_session("", &st, 30.0, 190.0, false, false, 123),
            None
        );
        assert_eq!(
            build_persisted_web_session("   ", &st, 30.0, 190.0, false, false, 123),
            None
        );

        let user_a_session =
            build_persisted_web_session("user-a", &st, 30.0, 190.0, false, false, 123).unwrap();
        let prefs = PersistedWebPrefs::from_state(&st);

        // Matching user hydrates cleanly
        assert!(persisted_session_matches_user(
            &user_a_session,
            Some("user-a")
        ));
        let (ok_state, ok_pos, _, ok_pending) = hydrate_initial_player_state(
            Some(prefs.clone()),
            Some(user_a_session.clone()),
            Some("user-a"),
        );
        assert_eq!(ok_state.queue.len(), 1);
        assert_eq!(ok_pos, 30.0);
        assert!(ok_pending.is_some());

        // Different user in the same tab is rejected (prefs still apply, queue/restore discarded)
        assert!(!persisted_session_matches_user(
            &user_a_session,
            Some("user-b")
        ));
        let (rejected_state, rej_pos, rej_dur, rej_pending) = hydrate_initial_player_state(
            Some(prefs.clone()),
            Some(user_a_session.clone()),
            Some("user-b"),
        );
        assert_eq!(rejected_state.volume, 0.55);
        assert!(rejected_state.queue.is_empty());
        assert!(rejected_state.current_track.is_none());
        assert_eq!(rejected_state.status, PlaybackStatus::Idle);
        assert_eq!(rej_pos, 0.0);
        assert_eq!(rej_dur, 0.0);
        assert!(rej_pending.is_none());

        // Missing/empty current user or legacy session with empty user_id is rejected
        assert!(!persisted_session_matches_user(&user_a_session, None));
        assert!(!persisted_session_matches_user(&user_a_session, Some("")));
        let mut legacy_session = user_a_session;
        legacy_session.user_id.clear();
        assert!(!persisted_session_matches_user(
            &legacy_session,
            Some("user-a")
        ));
        let (legacy_state, _, _, legacy_pending) =
            hydrate_initial_player_state(Some(prefs), Some(legacy_session), Some("user-a"));
        assert!(legacy_state.queue.is_empty());
        assert!(legacy_pending.is_none());
    }

    #[test]
    fn remote_connect_active_prevents_persisting_was_playing_and_empty_queue_clears() {
        let local_dev = ConnectDevice {
            device_id: "web-1".into(),
            name: "Web Studio".into(),
            platform: shared::client::DevicePlatform::Web,
            is_active: false,
            last_seen_unix: 100,
            snapshot: None,
        };
        let remote_dev = ConnectDevice {
            device_id: "android-1".into(),
            name: "Phone".into(),
            platform: shared::client::DevicePlatform::Android,
            is_active: true,
            last_seen_unix: 100,
            snapshot: None,
        };

        assert!(is_remote_connect_device_active(
            &[local_dev.clone(), remote_dev.clone()],
            "web-1"
        ));
        assert!(!is_remote_connect_device_active(&[local_dev], "web-1"));
        assert!(!is_remote_connect_device_active(
            &[remote_dev],
            "android-1"
        ));

        // Empty queue returns None (clears sessionStorage)
        let empty = PlayerState::default();
        assert_eq!(
            build_persisted_web_session("user-a", &empty, 0.0, 0.0, false, false, 123),
            None
        );

        // Active remote Connect device forces was_playing = false
        let mut playing_state = PlayerState::default();
        playing_state.hydrate_restored_session(
            vec![PlayerTrack {
                id: "s1".into(),
                title: "Song".into(),
                artist: "Artist".into(),
                duration_secs: Some(180),
                ..Default::default()
            }],
            0,
            PlaybackStatus::Playing,
        );
        let remote_session =
            build_persisted_web_session("user-a", &playing_state, 42.0, 180.0, true, true, 123)
                .unwrap();
        assert!(!remote_session.was_playing);
        assert_eq!(remote_session.position_secs, 42.0);

        // Hydrating a paused session keeps status Paused and pending.autoplay = false
        let (hydrated, pos, _, pending) =
            hydrate_initial_player_state(None, Some(remote_session), Some("user-a"));
        assert_eq!(hydrated.status, PlaybackStatus::Paused);
        assert_eq!(pos, 42.0);
        assert_eq!(
            pending,
            Some(PendingRestore {
                track_id: "s1".into(),
                position_secs: 42.0,
                autoplay: false,
            })
        );
    }

    #[test]
    fn needs_attention_counts_skipped_failed_and_manual_choice() {
        use shared::download::{DownloadState, SkipKind};
        let mut downloads = HashMap::new();
        // 2 skipped rows sharing 1 album batch count as 1 album needing attention
        let mut a1 = DownloadProgress::queued("1".into(), "p".into(), "A/01.flac".into(), 1)
            .with_state(DownloadState::ImportSkipped)
            .with_batch("batch-a".into(), "Album A".into());
        a1.retryable = true;
        let mut a2 = DownloadProgress::queued("2".into(), "p".into(), "A/02.flac".into(), 1)
            .with_state(DownloadState::ImportSkipped)
            .with_batch("batch-a".into(), "Album A".into());
        a2.retryable = true;
        // Already-in-library skip does NOT need attention
        let mut already =
            DownloadProgress::queued("2b".into(), "p".into(), "Lib/01.flac".into(), 1)
                .with_state(DownloadState::ImportSkipped);
        already.skip = Some(SkipKind::AlreadyInLibrary);
        // 1 standalone failed track counts as 1
        let f1 = DownloadProgress::queued("3".into(), "p".into(), "Solo/01.flac".into(), 1)
            .with_state(DownloadState::Failed("offline".into()));
        // 1 active + 1 imported do not need attention
        let ok = DownloadProgress::queued("4".into(), "p".into(), "Done/01.flac".into(), 1)
            .with_state(DownloadState::Imported);
        for d in [a1, a2, already, f1, ok] {
            downloads.insert(d.item.clone(), d);
        }
        assert_eq!(ui::downloads_needs_attention_count(&downloads), 2);

        let mut acquires = HashMap::new();
        acquires.insert(
            "acq-manual".into(),
            AcquireTrackState {
                request_id: "r1".into(),
                job_id: None,
                recording_mbid: None,
                catalog_id: None,
                artist: "Artist".into(),
                title: "Track 1".into(),
                badge: AcquireStageBadge::NeedsManualChoice { message: None },
                manual_choice: None,
            },
        );
        acquires.insert(
            "acq-failed".into(),
            AcquireTrackState {
                request_id: "r2".into(),
                job_id: None,
                recording_mbid: None,
                catalog_id: None,
                artist: "Artist".into(),
                title: "Track 2".into(),
                badge: AcquireStageBadge::Failed {
                    message: Some("No sources".into()),
                },
                manual_choice: None,
            },
        );
        acquires.insert(
            "acq-importing".into(),
            AcquireTrackState {
                request_id: "r3".into(),
                job_id: None,
                recording_mbid: None,
                catalog_id: None,
                artist: "Artist".into(),
                title: "Track 3".into(),
                badge: AcquireStageBadge::Importing,
                manual_choice: None,
            },
        );
        assert_eq!(count_acquire_needs_attention(acquires.values()), 2);
        assert_eq!(count_total_needs_attention(&downloads, &acquires), 4);
    }

    #[test]
    fn take_pending_restore_releases_borrow_before_if_let_body() {
        let cell = std::cell::RefCell::new(Some(PendingRestore {
            track_id: "track-paused-1".into(),
            position_secs: 42.5,
            autoplay: false,
        }));

        let mut restored_id = None;
        if let Some(restore) = take_pending_restore(&cell) {
            // Downstream `persist_from_engine` calls `pending_restore.borrow()` while
            // handling a paused restore; this must never panic with `BorrowError`.
            assert!(cell.borrow().is_none());
            restored_id = Some(restore.track_id);
        }

        assert_eq!(restored_id.as_deref(), Some("track-paused-1"));
        assert!(take_pending_restore(&cell).is_none());
    }

    #[test]
    fn seasonal_discovery_tracks_have_no_per_track_countdown_while_rolling_profiles_keep_it() {
        let now_iso = chrono::Utc::now().to_rfc3339();
        let mut lifetimes = HashMap::new();
        lifetimes.insert("Conservative".to_string(), 21);
        lifetimes.insert("Balanced".to_string(), 14);
        lifetimes.insert("Adventurous".to_string(), 10);

        let make_dt = |id: &str, profile: &str, pack_slug: Option<&str>| DiscoveryTrack {
            id: id.to_string(),
            song_id: Some(format!("song-{id}")),
            title: "Track".to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            path: "/music/Discovery/track.flac".to_string(),
            folder_id: "folder-1".to_string(),
            profile: profile.to_string(),
            rating: None,
            status: shared::navidrome::DiscoveryStatus::Pending,
            created_at: now_iso.clone(),
            exclude_from_core_taste: pack_slug.is_some(),
            reason: None,
            culture_bucket: None,
            pack_slug: pack_slug.map(str::to_string),
        };

        let seasonal_by_slug = make_dt("s1", "Seasonal:winter_holiday", Some("winter_holiday"));
        let seasonal_by_slug_only = make_dt("s2", "CustomPack", Some("summer"));
        let seasonal_by_profile_only = make_dt("s3", "Seasonal:halloween", None);
        let rolling_balanced = make_dt("r1", "Balanced", None);
        let rolling_conservative = make_dt("r2", "Conservative", Some("  "));
        let rolling_default = make_dt("r3", "UnknownRolling", None);

        assert!(is_seasonal_discovery_track(&seasonal_by_slug));
        assert!(is_seasonal_discovery_track(&seasonal_by_slug_only));
        assert!(is_seasonal_discovery_track(&seasonal_by_profile_only));
        assert!(!is_seasonal_discovery_track(&rolling_balanced));
        assert!(!is_seasonal_discovery_track(&rolling_conservative));

        assert_eq!(discovery_track_days_remaining(&seasonal_by_slug, &lifetimes), None);
        assert_eq!(discovery_track_days_remaining(&seasonal_by_slug_only, &lifetimes), None);
        assert_eq!(discovery_track_days_remaining(&seasonal_by_profile_only, &lifetimes), None);
        assert_eq!(discovery_track_days_remaining(&rolling_balanced, &lifetimes), Some(14));
        assert_eq!(discovery_track_days_remaining(&rolling_conservative, &lifetimes), Some(21));
        assert_eq!(discovery_track_days_remaining(&rolling_default, &lifetimes), Some(14));
    }

    #[test]
    fn player_track_pending_drop_predicate_hides_and_restores_by_song_or_discovery_id() {
        let mut queue = PendingDropQueue::new();
        let track = PlayerTrack {
            id: "song-99".into(),
            title: "Winter Song".into(),
            artist: "Festive Act".into(),
            is_discovery: true,
            discovery_track_id: Some("dt-99".into()),
            ..Default::default()
        };
        let disc_only = PlayerTrack {
            id: String::new(),
            discovery_track_id: Some("dt-99".into()),
            ..track.clone()
        };
        let unrelated = PlayerTrack {
            id: "song-100".into(),
            discovery_track_id: Some("dt-100".into()),
            ..track.clone()
        };

        assert!(!is_player_track_hidden_by_pending_drop(&queue, &track));
        queue.stage_drop(
            track.id.clone(),
            track.discovery_track_id.clone(),
            track.title.clone(),
            track.artist.clone(),
        );
        assert!(is_player_track_hidden_by_pending_drop(&queue, &track));
        assert!(is_player_track_hidden_by_pending_drop(&queue, &disc_only));
        assert!(!is_player_track_hidden_by_pending_drop(&queue, &unrelated));

        assert!(queue.undo_active().is_some());
        assert!(!is_player_track_hidden_by_pending_drop(&queue, &track));
        assert!(!is_player_track_hidden_by_pending_drop(&queue, &disc_only));
    }

    #[test]
    fn detect_browser_device_name_parses_major_browsers_and_platforms() {
        assert_eq!(
            detect_browser_device_name(
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36"
            ),
            "Chrome on Linux"
        );
        assert_eq!(
            detect_browser_device_name(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:131.0) Gecko/20100101 Firefox/131.0"
            ),
            "Firefox on macOS"
        );
        assert_eq!(
            detect_browser_device_name(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1"
            ),
            "Safari on iPhone"
        );
        assert_eq!(
            detect_browser_device_name(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36 Edg/130.0.0.0"
            ),
            "Edge on Windows"
        );
        assert_eq!(
            detect_browser_device_name(
                "Mozilla/5.0 (Linux; Android 14; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36"
            ),
            "Chrome on Android"
        );
        assert_eq!(detect_browser_device_name(""), "Web Studio");
    }

    #[test]
    fn connect_snapshot_window_and_remote_mirroring_preserve_state_and_interpolation() {
        let mut queue = Vec::new();
        for i in 0..140 {
            queue.push(PlayerTrack {
                id: format!("song-{i}"),
                title: format!("Track {i}"),
                artist: format!("Artist {i}"),
                album: Some("Big Album".into()),
                cover_art_id: Some(format!("cov-{i}")),
                duration_secs: Some(200),
                ..Default::default()
            });
        }
        let mut st = PlayerState::default();
        st.volume = 0.65;
        st.muted = true;
        st.shuffle = true;
        st.repeat = RepeatMode::One;
        st.hydrate_restored_session(queue, 80, PlaybackStatus::Playing);

        let snap = build_connect_snapshot_from_parts(&st, 42.0, 200.0, 1_700_000_000_000);
        assert_eq!(snap.updated_at_ms, 1_700_000_000_000);
        assert_eq!(snap.updated_at_unix, 1_700_000_000);
        assert!(snap.shuffle);
        assert!(snap.muted);
        assert_eq!(snap.repeat_mode, ConnectRepeatMode::One);
        assert_eq!(snap.queue_song_ids.len(), 140);
        assert_eq!(snap.queue_tracks.len(), 100);
        // Window starts at 80 - 25 = 55..155 clamped to 40..140
        assert_eq!(snap.queue_tracks[0].song_id, "song-40");
        assert_eq!(resolve_remote_queue_window_offset(&snap), 40);

        let remote_dev = ConnectDevice {
            device_id: "desktop-1".into(),
            name: "Studio Desktop".into(),
            platform: shared::client::DevicePlatform::Desktop,
            is_active: true,
            last_seen_unix: 1_700_000_000,
            snapshot: Some(snap),
        };
        // +5s later -> interpolated position is 47.0s
        let (mirrored, pos, dur, win_offset) = build_mirrored_player_state(
            &remote_dev,
            Some("Studio Desktop".into()),
            1_700_000_005_000,
        );
        assert_eq!(win_offset, 40);
        assert_eq!(mirrored.remote_device_id.as_deref(), Some("desktop-1"));
        assert_eq!(mirrored.remote_device_name.as_deref(), Some("Studio Desktop"));
        assert_eq!(
            mirrored.remote_device_platform,
            Some(shared::client::DevicePlatform::Desktop)
        );
        assert_eq!(mirrored.status, PlaybackStatus::Playing);
        assert_eq!(mirrored.queue.len(), 100);
        assert_eq!(mirrored.queue_index, Some(40)); // 80 - 40 = 40
        assert_eq!(mirrored.current_track.as_ref().unwrap().id, "song-80");
        assert!(mirrored.muted);
        assert!(mirrored.shuffle);
        assert_eq!(mirrored.repeat, RepeatMode::One);
        assert!((pos - 47.0).abs() < 0.01);
        assert!((dur - 200.0).abs() < 0.01);
    }

    #[test]
    fn collect_playable_song_ids_skips_empty_ids_and_adjusts_start_index() {
        let tracks = vec![
            PlayerTrack {
                id: String::new(),
                ..Default::default()
            },
            PlayerTrack {
                id: "s1".into(),
                ..Default::default()
            },
            PlayerTrack {
                id: "s2".into(),
                ..Default::default()
            },
        ];
        let (ids, start) = collect_playable_song_ids(&tracks, 2);
        assert_eq!(ids, vec!["s1".to_string(), "s2".to_string()]);
        assert_eq!(start, 1);
    }

    #[test]
    fn connect_snapshot_600_track_window_sets_offsets_and_maps_remote_indices() {
        let mut queue = Vec::new();
        for i in 0..600 {
            queue.push(PlayerTrack {
                id: format!("song-{i}"),
                title: format!("Track {i}"),
                artist: format!("Artist {i}"),
                album: Some("Mega Playlist".into()),
                cover_art_id: Some(format!("cov-{i}")),
                duration_secs: Some(180),
                ..Default::default()
            });
        }
        let mut st = PlayerState::default();
        st.hydrate_restored_session(queue, 550, PlaybackStatus::Playing);

        let snap = build_connect_snapshot_from_parts(&st, 30.0, 180.0, 1_700_000_000_000);
        // queue_song_ids is windowed to 500 items: [100..600]
        assert_eq!(snap.queue_song_ids.len(), 500);
        assert_eq!(snap.queue_window_start, 100);
        assert_eq!(snap.queue_index, 450); // 550 - 100
        assert_eq!(snap.true_queue_index(), 550);
        assert_eq!(snap.queue_song_ids[0], "song-100");
        assert_eq!(snap.queue_song_ids[snap.queue_index], "song-550");

        // queue_tracks is windowed to 100 items: [500..600]
        assert_eq!(snap.queue_tracks.len(), 100);
        assert_eq!(snap.queue_tracks_offset, 500);
        assert_eq!(snap.queue_tracks[0].song_id, "song-500");
        assert_eq!(snap.active_queue_track_row(), Some(50));
        assert_eq!(snap.remote_index_for_track_row(51), 551);
        assert_eq!(resolve_remote_queue_window_offset(&snap), 500);
        assert_eq!(resolve_remote_queue_index(Some(&snap), 0, 51), 551);

        let remote_dev = ConnectDevice {
            device_id: "desktop-1".into(),
            name: "Studio Desktop".into(),
            platform: shared::client::DevicePlatform::Desktop,
            is_active: true,
            last_seen_unix: 1_700_000_000,
            snapshot: Some(snap.clone()),
        };
        let (mirrored, pos, _dur, win_offset) = build_mirrored_player_state(
            &remote_dev,
            Some("Studio Desktop".into()),
            1_700_000_004_000,
        );
        assert_eq!(win_offset, 500);
        assert_eq!(mirrored.queue.len(), 100);
        assert_eq!(mirrored.queue_index, Some(50));
        assert_eq!(mirrored.current_track.as_ref().unwrap().id, "song-550");
        assert!((pos - 34.0).abs() < 0.01);

        // H5: Transferring while in Remote Control Mode preserves the full 500-track window
        // from the controlled remote device's snapshot with interpolated position & refreshed timestamps.
        let transferred = build_transfer_snapshot(
            Some("desktop-1"),
            &[remote_dev],
            &mirrored,
            pos,
            180.0,
            1_700_000_010_000,
        );
        assert_eq!(transferred.queue_song_ids.len(), 500);
        assert_eq!(transferred.queue_window_start, 100);
        assert_eq!(transferred.queue_index, 450);
        assert_eq!(transferred.queue_tracks_offset, 500);
        assert_eq!(transferred.position_ms, 40_000);
        assert_eq!(transferred.updated_at_ms, 1_700_000_010_000);
        assert_eq!(transferred.updated_at_unix, 1_700_000_010);

        // Legacy sender fallback: when both queue_window_start == 0 and queue_tracks_offset == 0,
        // heuristic resolves the offset inside queue_song_ids cleanly.
        let mut legacy = snap;
        legacy.queue_window_start = 0;
        legacy.queue_tracks_offset = 0;
        assert_eq!(resolve_remote_queue_window_offset(&legacy), 400);
        assert_eq!(resolve_remote_queue_index(Some(&legacy), 400, 51), 451);
    }

    #[test]
    fn claim_active_suppression_and_playback_updated_prevent_snap_back() {
        let playing_snap = PlaybackSnapshot {
            song_id: Some("song-1".into()),
            title: Some("Track 1".into()),
            artist: Some("Artist 1".into()),
            album: None,
            cover_art_id: None,
            is_playing: true,
            position_ms: 15_000,
            duration_ms: 180_000,
            queue_song_ids: vec!["song-1".into()],
            queue_index: 0,
            queue_window_start: 0,
            volume: 1.0,
            is_pending_discovery: false,
            updated_at_unix: 1_700_000_000,
            updated_at_ms: 1_700_000_000_000,
            shuffle: false,
            repeat_mode: ConnectRepeatMode::Off,
            muted: false,
            queue_tracks: Vec::new(),
            queue_tracks_offset: 0,
            endless: true,
        };
        let desktop_active = ConnectDevice {
            device_id: "desktop-1".into(),
            name: "Desktop".into(),
            platform: shared::client::DevicePlatform::Desktop,
            is_active: true,
            last_seen_unix: 1_700_000_000,
            snapshot: Some(playing_snap.clone()),
        };
        let web_idle = ConnectDevice {
            device_id: "web-1".into(),
            name: "Web".into(),
            platform: shared::client::DevicePlatform::Web,
            is_active: false,
            last_seen_unix: 1_700_000_000,
            snapshot: None,
        };

        // 1. User clicks ClaimActive while desktop-1 is active -> suppress auto-remote for desktop-1.
        let suppressed = resolve_claim_active_suppression(
            &[desktop_active.clone(), web_idle.clone()],
            "web-1",
            Some("desktop-1"),
        );
        assert_eq!(suppressed.as_deref(), Some("desktop-1"));

        // 2. In-flight PlaybackUpdated from desktop-1 before DeviceList confirms ClaimActive:
        //    blocked by suppression!
        assert!(!should_auto_enter_remote_on_playback_update(
            None,
            "web-1",
            &desktop_active,
            &playing_snap,
            false,
            suppressed.as_deref(),
        ));

        // 3. Server sends DeviceList confirming active_device_id == web-1 -> active_remote is None
        //    so suppression clears cleanly.
        let mut desktop_inactive = desktop_active.clone();
        desktop_inactive.is_active = false;
        let mut web_active = web_idle.clone();
        web_active.is_active = true;
        assert!(
            resolve_active_remote_device(
                &[desktop_inactive.clone(), web_active],
                Some("web-1"),
                "web-1"
            )
            .is_none()
        );

        // 4. Late in-flight PlaybackUpdated { is_playing: true } from non-active desktop-1
        //    (awaiting pause ack) even after suppression cleared -> blocked because !dev.is_active!
        assert!(!should_auto_enter_remote_on_playback_update(
            None,
            "web-1",
            &desktop_inactive,
            &playing_snap,
            false,
            None,
        ));

        // 5. Genuine active remote device playing without suppression -> auto-enters Remote Control Mode.
        assert!(should_auto_enter_remote_on_playback_update(
            None,
            "web-1",
            &desktop_active,
            &playing_snap,
            false,
            None,
        ));
    }

    #[test]
    fn connect_hydration_window_includes_high_center_index_and_resolves_after_dropped_fetches() {
        let song_ids: Vec<String> = (0..300).map(|i| format!("song-{i}")).collect();
        let (window_start, window_ids) = select_connect_hydration_window(
            &song_ids,
            250,
            Some("song-250"),
            MAX_CONNECT_HYDRATE_WINDOW,
        );
        assert_eq!(window_ids.len(), MAX_CONNECT_HYDRATE_WINDOW);
        assert_eq!(window_start, 200);
        assert_eq!(window_ids[50], "song-250");

        // Simulate 4 tracks failing to fetch before index 250 inside the window (205..209 dropped).
        let hydrated: Vec<PlayerTrack> = window_ids
            .iter()
            .enumerate()
            .filter(|(pos, _)| !(5..9).contains(pos))
            .map(|(_, id)| PlayerTrack {
                id: id.clone(),
                title: id.clone(),
                artist: "Artist".into(),
                ..Default::default()
            })
            .collect();
        let resolved_idx =
            resolve_hydrated_queue_index(&hydrated, window_start, 250, Some("song-250"))
                .expect("resolved index");
        assert_eq!(resolved_idx, 46);
        assert_eq!(hydrated[resolved_idx].id, "song-250");

        // Reconciling a TransferPlayback queue guarantees queue[queue_index].id == active_track.id
        // both when earlier tracks fail and when the active track is missing from the hydrated slice.
        let active_track = PlayerTrack {
            id: "song-250".into(),
            title: "Track 250".into(),
            artist: "Artist".into(),
            ..Default::default()
        };
        let (reconciled, idx) =
            reconcile_transfer_hydrated_queue(hydrated.clone(), window_start, 250, &active_track);
        assert_eq!(idx, 46);
        assert_eq!(reconciled[idx].id, "song-250");

        let without_active: Vec<PlayerTrack> = hydrated
            .into_iter()
            .filter(|t| t.id != "song-250")
            .collect();
        let (injected, injected_idx) =
            reconcile_transfer_hydrated_queue(without_active, window_start, 250, &active_track);
        assert_eq!(injected[injected_idx].id, "song-250");
        assert_eq!(injected_idx, 50);
    }

    #[test]
    fn snapshots_visibly_equal_detects_queue_window_offset_changes() {
        let base = PlaybackSnapshot {
            song_id: Some("song-1".into()),
            title: Some("Track 1".into()),
            artist: Some("Artist 1".into()),
            album: None,
            cover_art_id: None,
            is_playing: true,
            position_ms: 10_000,
            duration_ms: 180_000,
            queue_song_ids: vec!["song-1".into()],
            queue_index: 0,
            queue_window_start: 100,
            volume: 1.0,
            is_pending_discovery: false,
            updated_at_unix: 1_700_000_000,
            updated_at_ms: 1_700_000_000_000,
            shuffle: false,
            repeat_mode: ConnectRepeatMode::Off,
            muted: false,
            queue_tracks: Vec::new(),
            queue_tracks_offset: 100,
            endless: true,
        };
        assert!(snapshots_visibly_equal(Some(&base), Some(&base)));

        let mut diff_win = base.clone();
        diff_win.queue_window_start = 150;
        assert!(!snapshots_visibly_equal(Some(&base), Some(&diff_win)));

        let mut diff_tracks_off = base.clone();
        diff_tracks_off.queue_tracks_offset = 120;
        assert!(!snapshots_visibly_equal(Some(&base), Some(&diff_tracks_off)));

        let mut diff_endless = base.clone();
        diff_endless.endless = false;
        assert!(!snapshots_visibly_equal(Some(&base), Some(&diff_endless)));
    }

    #[test]
    fn persisted_track_and_connect_snapshot_preserve_endless_state() {
        let mut t = PlayerTrack {
            id: "s-endless".into(),
            title: "Endless Song".into(),
            artist: "Artist".into(),
            origin: QueueItemOrigin::Endless,
            reason_label: Some("Sonic match".into()),
            ..Default::default()
        };
        let persisted = PersistedPlayerTrack::from(&t);
        let json = serde_json::to_string(&persisted).unwrap();
        let decoded: PersistedPlayerTrack = serde_json::from_str(&json).unwrap();
        let restored = decoded.into_player_track();
        assert_eq!(restored.origin, QueueItemOrigin::Endless);
        assert_eq!(restored.reason_label.as_deref(), Some("Sonic match"));

        t.origin = QueueItemOrigin::Manual;
        let mut st = PlayerState::default();
        st.endless = false;
        st.current_track = Some(t.clone());
        st.queue = vec![t];
        st.queue_index = Some(0);
        let snap = build_connect_snapshot_from_parts(&st, 10.0, 200.0, 1_700_000_000_000);
        assert!(!snap.endless);

        let dev = ConnectDevice {
            device_id: "remote-1".into(),
            name: "Phone".into(),
            platform: shared::client::DevicePlatform::Android,
            is_active: true,
            last_seen_unix: 1_700_000_000,
            snapshot: Some(snap),
        };
        let (mirrored, _, _, _) = build_mirrored_player_state(&dev, None, 1_700_000_000_000);
        assert!(!mirrored.endless);
    }
}
