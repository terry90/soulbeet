//! Soulbeet Connect multi-device remote control, state mirroring, playback transfer,
//! queue hydration, and `/api/ws/connect` WebSocket client.

use std::collections::HashMap;
#[cfg(any(feature = "web", test))]
use std::collections::HashSet;
#[cfg(feature = "web")]
use std::rc::Rc;

#[cfg(feature = "web")]
use dioxus::logger::tracing::{debug, info, warn};
use dioxus::prelude::*;
use shared::client::{
    ConnectClientMessage, ConnectCommand, ConnectDevice, ConnectQueueItem, ConnectRepeatMode,
    PlaybackSnapshot,
};
#[cfg(feature = "web")]
use shared::client::{ConnectServerEvent, NavidromeSessionInfo};
use shared::endless::QueueItemOrigin;
use shared::replaygain::sanitize_preamp_db;
#[cfg(any(feature = "web", test))]
use ui::ConnectHubStatus;
use ui::{
    web_cover_art_url, Auth, PlaybackStatus, PlayerCommand, PlayerContext, PlayerState,
    PlayerTrack, RepeatMode, Untold,
};

#[cfg(feature = "web")]
use super::player_host::{persist_from_engine, WebAudioEngine};
#[cfg(feature = "web")]
use super::session::{
    build_persisted_web_session, is_remote_connect_device_active, save_web_replay_gain_prefs,
    save_web_session,
};
use super::session::{now_epoch_ms, persist_web_session_paused, sanitize_volume};
use super::studio_context::WebStudioContext;
use super::types::{ConnectUiAction, LocalPlaybackBackup};
use super::{ConnectSignals, PlaybackSignals};

#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub const CONNECT_DEVICE_NAME_STORAGE_KEY: &str = "soulbeet.connect.device_name";

const MAX_CONNECT_QUEUE_SONG_IDS: usize = 500;
const MAX_CONNECT_QUEUE_TRACKS: usize = 100;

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

pub(super) fn load_or_detect_device_name() -> String {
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

pub(super) fn save_device_name(name: &str) {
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
            suffix: t.suffix.clone(),
            content_type: t.content_type.clone(),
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
        suffix: item.suffix.clone(),
        content_type: item.content_type.clone(),
        untold: Untold { heart: true, stars: true },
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
    left: &ui::LeftDevices,
) -> bool {
    controlled_device_id.is_none()
        && dev.is_active
        && dev.device_id != local_device_id
        && snapshot.is_playing
        && !local_is_active
        && !left.has(&dev.device_id)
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
        .enumerate()
        .map(|(row, item)| {
            let is_disc = snap.is_pending_discovery
                && active_song_id.is_some_and(|sid| sid == item.song_id);
            let mut track = connect_queue_item_to_player_track(item, is_disc);
            if let Some(slot) = window_offset
                .saturating_add(row)
                .checked_sub(snap.queue_window_start)
            {
                track.origin = ui::connect_queue_origin(&snap.queue_endless, slot);
            }
            track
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
        cur.set_marks(snap.starred, snap.rating);
        for copy in queue.iter_mut().filter(|copy| copy.id == cur.id) {
            copy.set_marks(snap.starred, snap.rating);
        }
        if snap.duration_ms > 0 {
            cur.duration_secs = Some((snap.duration_ms / 1000) as u32);
        }
        if cur.suffix.is_none() {
            cur.suffix = snap.suffix.clone();
        }
        if cur.content_type.is_none() {
            cur.content_type = snap.content_type.clone();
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
        let mut pt = PlayerTrack {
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
            origin: ui::connect_queue_origin(&snap.queue_endless, snap.queue_index),
            suffix: snap.suffix.clone(),
            content_type: snap.content_type.clone(),
            untold: Untold { heart: true, stars: true },
            ..Default::default()
        };
        pt.set_marks(snap.starred, snap.rating);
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
    let queue_window_start = true_queue_index
        .saturating_sub(MAX_CONNECT_QUEUE_SONG_IDS / 2)
        .min(s.queue.len().saturating_sub(MAX_CONNECT_QUEUE_SONG_IDS));
    let queue_index = true_queue_index - queue_window_start;
    let (queue_song_ids, queue_endless) = s.queue[queue_window_start..]
        .iter()
        .take(MAX_CONNECT_QUEUE_SONG_IDS)
        .map(|t| (t.id.clone(), t.origin == QueueItemOrigin::Endless))
        .unzip();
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
        // Pause on the other device ends an attempt too.
        is_playing: s.status.is_under_way(),
        position_ms: pos_ms,
        duration_ms: dur_ms,
        queue_song_ids,
        queue_endless,
        queue_index,
        queue_window_start,
        volume: sanitize_volume(s.volume),
        is_pending_discovery: s.current_track.as_ref().is_some_and(|t| t.is_discovery),
        starred: s.current_track.as_ref().and_then(PlayerTrack::told_heart),
        rating: s.current_track.as_ref().and_then(PlayerTrack::told_stars),
        active_play: None,
        updated_at_unix: now_ms / 1000,
        updated_at_ms: now_ms,
        shuffle: s.shuffle,
        repeat_mode: ui_repeat_to_connect(s.repeat),
        muted: s.muted,
        queue_tracks,
        queue_tracks_offset,
        endless: s.endless,
        suffix: s.current_track.as_ref().and_then(|t| t.suffix.clone()),
        content_type: s
            .current_track
            .as_ref()
            .and_then(|t| t.content_type.clone()),
    }
}

/// Builds a `PlaybackSnapshot` from current player signals for `WS /api/ws/connect`.
pub fn build_connect_snapshot(player: PlayerContext) -> PlaybackSnapshot {
    let s = player.state_signal().peek().clone();
    let pos = *player.position_signal().peek();
    let dur = *player.duration_signal().peek();
    build_connect_snapshot_from_parts(&s, pos, dur, now_epoch_ms())
}

#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub(super) enum PendingConnectTransfer {
    Hydrating {
        generation: u64,
        snapshot: Box<PlaybackSnapshot>,
    },
    #[cfg(any(feature = "web", test))]
    Translating {
        generation: u64,
        slots: TransferSlots,
    },
}

/// Navigation depends on the full queue. Pausing takes effect immediately and
/// cancels any queued advances that would restart audio when metadata arrives.
impl PendingConnectTransfer {
    #[cfg(any(feature = "web", test))]
    pub(super) fn hydrating(generation: u64, snapshot: PlaybackSnapshot) -> Self {
        Self::Hydrating {
            generation,
            snapshot: Box::new(snapshot),
        }
    }

    #[cfg(any(feature = "web", test))]
    pub(super) fn translating(generation: u64, slots: TransferSlots) -> Self {
        Self::Translating { generation, slots }
    }

    #[cfg(any(feature = "web", test))]
    pub(super) fn generation(&self) -> u64 {
        match self {
            Self::Hydrating { generation, .. } => *generation,
            Self::Translating { generation, .. } => *generation,
        }
    }

    pub(super) fn is_hydrating(&self, target_gen: u64) -> bool {
        matches!(self, Self::Hydrating { generation, .. } if *generation == target_gen)
    }

    pub(super) fn hydrating_snapshot(&self, target_gen: u64) -> Option<&PlaybackSnapshot> {
        match self {
            Self::Hydrating {
                generation,
                snapshot,
            } if *generation == target_gen => Some(snapshot.as_ref()),
            _ => None,
        }
    }

    #[cfg(any(feature = "web", test))]
    pub(super) fn into_snapshot(self) -> Option<PlaybackSnapshot> {
        match self {
            Self::Hydrating { snapshot, .. } => Some(*snapshot),
            Self::Translating { .. } => None,
        }
    }

    #[cfg(any(feature = "web", test))]
    pub(super) fn into_slots(self) -> Option<TransferSlots> {
        match self {
            Self::Translating { slots, .. } => Some(slots),
            Self::Hydrating { .. } => None,
        }
    }

    #[cfg(any(feature = "web", test))]
    pub(super) fn slots_mut(&mut self, target_gen: u64) -> Option<&mut TransferSlots> {
        match self {
            Self::Translating { generation, slots } if *generation == target_gen => Some(slots),
            _ => None,
        }
    }

    pub(super) fn defer_local(
        edits: &mut ui::ConnectQueueEdits,
        generation: u64,
        command: &PlayerCommand,
    ) -> bool {
        match command {
            PlayerCommand::Next
            | PlayerCommand::Previous
            | PlayerCommand::TrackEnded
            | PlayerCommand::SetEndless(_)
            | PlayerCommand::RefreshEndless
            | PlayerCommand::EnqueueNext(_)
            | PlayerCommand::EnqueueLast(_)
            | PlayerCommand::EnqueueNextBatch(_)
            | PlayerCommand::EnqueueLastBatch(_) => edits.defer_command(generation, command.clone()),
            PlayerCommand::TogglePlayPause | PlayerCommand::Seek(_) => {
                edits.cancel_deferred_navigation(generation);
                false
            }
            _ => false,
        }
    }

    #[cfg(any(feature = "web", test))]
    pub(super) fn defer_remote_index(
        edits: &mut ui::ConnectQueueEdits,
        generation: u64,
        command: &ConnectCommand,
    ) -> bool {
        match command {
            ConnectCommand::JumpToQueueIndex { index } => {
                edits.defer_command(generation, PlayerCommand::SelectQueueIndex(*index))
            }
            ConnectCommand::RemoveFromQueue { index, song_id } => {
                edits.take_out_later(generation, *index, song_id.as_deref())
            }
            _ => false,
        }
    }
}

/// Commands that mutate the local queue or Endless state and require publishing a fresh
/// Connect snapshot.
pub(super) fn mutates_connect_queue(cmd: &PlayerCommand) -> bool {
    matches!(
        cmd,
        PlayerCommand::PlayTrack(_)
            | PlayerCommand::PlayQueue { .. }
            | PlayerCommand::LoadQueue { .. }
            | PlayerCommand::SelectQueueIndex(_)
            | PlayerCommand::PlayCollection { .. }
            | PlayerCommand::ReplaceUpcoming { .. }
            | PlayerCommand::ClearQueue
            | PlayerCommand::RemoveFromQueue(_)
            | PlayerCommand::MoveQueueItem { .. }
            | PlayerCommand::RemoveTrackFromQueue(_)
            | PlayerCommand::RemoveUpcomingTrackFromQueue(_)
            | PlayerCommand::EnqueueNext(_)
            | PlayerCommand::EnqueueLast(_)
            | PlayerCommand::EnqueueNextBatch(_)
            | PlayerCommand::EnqueueLastBatch(_)
            | PlayerCommand::SetEndless(_)
            | PlayerCommand::AppendEndless { .. }
            | PlayerCommand::RefreshEndless
            | PlayerCommand::PromoteToManual(_)
            | PlayerCommand::ClearUpNext
            | PlayerCommand::RestoreToQueue(_)
    )
}

/// Commands that replace or clear the queue and therefore supersede any in-flight Connect
/// hydration or pending `ConnectQueueEdits`. Non-superseding queue/Endless edits only bump
/// `connect_queue_rev` so snapshot publishing wakes without dropping pending remote edits.
pub(super) fn supersedes_connect_hydration(cmd: &PlayerCommand) -> bool {
    matches!(
        cmd,
        PlayerCommand::PlayTrack(_)
            | PlayerCommand::PlayQueue { .. }
            | PlayerCommand::LoadQueue { .. }
            | PlayerCommand::PlayCollection { .. }
            | PlayerCommand::ReplaceUpcoming { .. }
            | PlayerCommand::ClearQueue
    )
}

/// Map each hydrated row back to its original position, including repeated songs.
/// Rows inserted locally never acquire the identity of an existing remote row.
#[cfg(any(feature = "web", test))]
pub(super) struct TransferSlots(Vec<Option<usize>>);

#[cfg(any(feature = "web", test))]
impl TransferSlots {
    pub(super) fn new(snapshot: &PlaybackSnapshot, tracks: &[PlayerTrack]) -> Self {
        let mut next_source_idx = 0usize;
        Self(
            tracks
                .iter()
                .map(|track| {
                    let rel = snapshot.queue_song_ids[next_source_idx..]
                        .iter()
                        .position(|id| id == &track.id)?;
                    let source_idx = next_source_idx + rel;
                    next_source_idx = source_idx + 1;
                    snapshot.queue_window_start.checked_add(source_idx)
                })
                .collect(),
        )
    }

    /// Consult the player immediately before each command. A previous edit may
    /// have moved the cursor, inserted tracks or trimmed the generated tail.
    pub(super) fn translate(
        &mut self,
        state: &PlayerState,
        mut cmd: PlayerCommand,
    ) -> Option<PlayerCommand> {
        let slots = &mut self.0;
        if slots.len() != state.queue.len() {
            // The queue was replaced outside this replay. Don't guess an index.
            return None;
        }
        match &mut cmd {
            PlayerCommand::SelectQueueIndex(index) => {
                *index = slots.iter().position(|slot| *slot == Some(*index))?;
            }
            PlayerCommand::RemoveFromQueue(index) => {
                *index = slots.iter().position(|slot| *slot == Some(*index))?;
                slots.remove(*index);
            }
            PlayerCommand::EnqueueNext(_) => slots.insert(state.enqueue_next_index(), None),
            PlayerCommand::EnqueueLast(t) => {
                slots.insert(
                    state.enqueue_last_index(t.origin == QueueItemOrigin::Endless),
                    None,
                );
            }
            PlayerCommand::EnqueueNextBatch(tracks) | PlayerCommand::EnqueueLastBatch(tracks) => {
                let count = tracks.len();
                let all_endless = tracks.iter().all(|t| t.origin == QueueItemOrigin::Endless);
                let at = if matches!(cmd, PlayerCommand::EnqueueNextBatch(_)) {
                    state.enqueue_next_index()
                } else {
                    state.enqueue_last_index(all_endless)
                };
                slots.splice(at..at, std::iter::repeat_n(None, count));
            }
            PlayerCommand::SetEndless(false) | PlayerCommand::RefreshEndless => {
                for i in state.unplayed_endless_indices().into_iter().rev() {
                    slots.remove(i);
                }
            }
            _ => {}
        }
        Some(cmd)
    }

    /// Keep slot positions aligned when a non-superseding local command mutates the queue
    /// while deferred transfer edits are still waiting behind an unresolved remote enqueue.
    pub(super) fn observe_local(&mut self, state: &PlayerState, cmd: &PlayerCommand) {
        let slots = &mut self.0;
        if slots.len() != state.queue.len() {
            return;
        }
        match cmd {
            PlayerCommand::EnqueueNext(_) => slots.insert(state.enqueue_next_index(), None),
            PlayerCommand::EnqueueLast(t) => {
                slots.insert(
                    state.enqueue_last_index(t.origin == QueueItemOrigin::Endless),
                    None,
                );
            }
            PlayerCommand::EnqueueNextBatch(tracks) | PlayerCommand::EnqueueLastBatch(tracks) => {
                let count = tracks.len();
                if count == 0 {
                    return;
                }
                let all_endless = tracks.iter().all(|t| t.origin == QueueItemOrigin::Endless);
                let at = if matches!(cmd, PlayerCommand::EnqueueNextBatch(_)) {
                    state.enqueue_next_index()
                } else {
                    state.enqueue_last_index(all_endless)
                };
                slots.splice(at..at, std::iter::repeat_n(None, count));
            }
            PlayerCommand::RemoveFromQueue(idx) => {
                if *idx < slots.len() {
                    slots.remove(*idx);
                }
            }
            PlayerCommand::MoveQueueItem { from, to } => {
                if !state.is_shuffle_order_active()
                    && *from < slots.len()
                    && *to < slots.len()
                    && from != to
                {
                    let item = slots.remove(*from);
                    slots.insert(*to, item);
                }
            }
            PlayerCommand::PromoteToManual(idx) => {
                if !state.is_shuffle_order_active()
                    && *idx < slots.len()
                    && state.queue_index.is_none_or(|cur| *idx > cur)
                {
                    let upcoming_start = state.queue_index.map_or(0, |cur| cur + 1);
                    if let Some(first_endless) = state.queue[upcoming_start..*idx]
                        .iter()
                        .position(|t| t.origin == QueueItemOrigin::Endless)
                        .map(|offset| upcoming_start + offset)
                    {
                        let item = slots.remove(*idx);
                        slots.insert(first_endless, item);
                    }
                }
            }
            PlayerCommand::SetEndless(false) | PlayerCommand::RefreshEndless => {
                for i in state.unplayed_endless_indices().into_iter().rev() {
                    slots.remove(i);
                }
            }
            PlayerCommand::ClearUpNext => {
                let mut gone = state.upcoming_indices();
                gone.sort_unstable();
                for i in gone.into_iter().rev() {
                    slots.remove(i);
                }
            }
            PlayerCommand::RestoreToQueue(_) => {
                let mut after = state.clone();
                after.apply_local_command(cmd, &mut 0.0, &mut 0.0);
                let mut stayed = state.queue.iter().zip(slots.drain(..)).peekable();
                let slots_after = after
                    .queue
                    .iter()
                    .map(|t| stayed.next_if(|(old, _)| old.id == t.id).and_then(|(_, slot)| slot))
                    .collect();
                drop(stayed);
                *slots = slots_after;
            }
            PlayerCommand::AppendEndless {
                tracks,
                expected_generation,
            } => {
                if state.endless
                    && state.queue_generation == *expected_generation
                    && !tracks.is_empty()
                {
                    slots.extend(std::iter::repeat_n(None, tracks.len()));
                }
            }
            PlayerCommand::RemoveTrackFromQueue(id) => {
                let trimmed = id.trim();
                if !trimmed.is_empty() {
                    for i in (0..state.queue.len()).rev() {
                        let t = &state.queue[i];
                        if (!t.id.is_empty() && t.id == trimmed)
                            || t.discovery_track_id
                                .as_deref()
                                .is_some_and(|did| !did.is_empty() && did == trimmed)
                        {
                            slots.remove(i);
                        }
                    }
                }
            }
            PlayerCommand::RemoveUpcomingTrackFromQueue(id) => {
                let trimmed = id.trim();
                if !trimmed.is_empty() {
                    let cur = state.queue_index;
                    for i in (0..state.queue.len()).rev() {
                        if Some(i) == cur {
                            continue;
                        }
                        let t = &state.queue[i];
                        if (!t.id.is_empty() && t.id == trimmed)
                            || t.discovery_track_id
                                .as_deref()
                                .is_some_and(|did| !did.is_empty() && did == trimmed)
                        {
                            slots.remove(i);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// An unapplied LoadQueue must never resume playback over a newer transport
/// action. A transfer whose active song has already started must finish in place.
pub(super) fn route_hydrating_command(mut studio: WebStudioContext, cmd: &PlayerCommand) -> bool {
    let generation = *studio.transfer_gen.peek();
    if *studio.connect_hydration_gen.peek() != Some(generation) {
        return false;
    }
    if studio
        .pending_connect_transfer
        .peek()
        .as_ref()
        .is_some_and(|transfer| transfer.is_hydrating(generation))
    {
        return PendingConnectTransfer::defer_local(
            &mut studio.connect_queue_edits.write(),
            generation,
            cmd,
        );
    }
    if studio
        .connect_queue_edits
        .write()
        .defer_local(generation, cmd)
    {
        return true;
    }
    if matches!(
        cmd,
        PlayerCommand::TogglePlayPause
            | PlayerCommand::Next
            | PlayerCommand::Previous
            | PlayerCommand::Seek(_)
            | PlayerCommand::SelectQueueIndex(_)
    ) {
        studio.transfer_gen.set(generation.wrapping_add(1));
    }
    false
}

/// Volume, position and pause updates can race queue hydration, as can a second handoff.
/// Publish the accepted window with the live transport state until the queue is installed.
pub(super) fn preserve_pending_transfer_queue(
    live: &mut PlaybackSnapshot,
    generation: u64,
    pending: Option<&PendingConnectTransfer>,
) {
    let Some(accepted) = pending.and_then(|transfer| transfer.hydrating_snapshot(generation))
    else {
        return;
    };
    if live.song_id != accepted.song_id {
        return;
    }
    live.queue_song_ids.clone_from(&accepted.queue_song_ids);
    live.queue_endless.clone_from(&accepted.queue_endless);
    live.queue_index = accepted.queue_index;
    live.queue_window_start = accepted.queue_window_start;
    live.queue_tracks.clone_from(&accepted.queue_tracks);
    live.queue_tracks_offset = accepted.queue_tracks_offset;
}

fn local_snapshot(studio: &WebStudioContext, mut live: PlaybackSnapshot) -> PlaybackSnapshot {
    live.active_play = studio.active_play.peek().as_ref()
        .filter(|play| play.matches_song(live.song_id.as_deref()))
        .cloned();
    preserve_pending_transfer_queue(
        &mut live,
        *studio.transfer_gen.peek(),
        studio.pending_connect_transfer.peek().as_ref(),
    );
    live
}

fn local_update(studio: &WebStudioContext, live: PlaybackSnapshot) -> ConnectClientMessage {
    ConnectClientMessage::UpdateState {
        snapshot: local_snapshot(studio, live),
    }
}

/// A press while another device is controlled. What this browser has to play itself, because it has
/// no connection, is returned.
pub(super) fn press_while_controlling(
    mut studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    device_id: String,
    command: PlayerCommand,
) -> Option<PlayerCommand> {
    let pressed = {
        let shown = playback.player_state.peek();
        let reach = ui::Reach::of(&studio.connect_devices.peek(), &device_id, shown.remote_away);
        command.pressed(reach, &shown)
    };
    match pressed {
        ui::RemotePress::Send(command) => {
            dispatch_remote_player_command(studio, playback, connect, device_id, command);
            None
        }
        ui::RemotePress::PlayHere(command) => {
            leave_control(&studio, playback, connect);
            Some(command)
        }
        ui::RemotePress::NotReached => {
            let device = playback.player_state.peek().remote_device_name.clone();
            studio.show_toast(ui::current_translator().player_connect_not_reached(device.unwrap_or_default()));
            None
        }
    }
}

/// Forwards a `PlayerCommand` to the controlled remote Connect device when in Remote Control Mode.
fn dispatch_remote_player_command(
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    target_id: String,
    cmd: PlayerCommand,
) {
    let mut player_state = playback.player_state;
    let position_secs = playback.position_secs;
    let duration_secs = playback.duration_secs;
    #[cfg_attr(not(feature = "web"), allow(unused_variables))]
    let controlled_device_id = connect.controlled_device_id;
    let remote_queue_window_offset = connect.remote_queue_window_offset;
    let mut local_backup = connect.local_backup;
    #[cfg_attr(not(feature = "web"), allow(unused_mut, unused_variables))]
    let mut remote_vol_debounce_gen = connect.remote_vol_debounce_gen;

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
            let Some(pos_ms) =
                ui::apply_remote_seek(player_state, position_secs, duration_secs, secs)
            else {
                return;
            };
            let now_ms = now_epoch_ms();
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
        cmd @ (PlayerCommand::RemoveFromQueue(_) | PlayerCommand::RemoveTrackFromQueue(_)) => {
            let commands = {
                let devices = studio.connect_devices.peek();
                let snap = devices
                    .iter()
                    .find(|d| d.device_id == target_id)
                    .and_then(|d| d.snapshot.as_ref());
                remote_removals(&player_state.peek(), snap, win_offset, &cmd)
            };
            for command in commands {
                studio.send_connect(ConnectClientMessage::SendCommand {
                    target_device_id: target_id.clone(),
                    command,
                });
            }
        }
        PlayerCommand::RemoveUpcomingTrackFromQueue(_) => {}
        PlayerCommand::EnqueueNext(track) => {
            if !track.id.is_empty() {
                studio.send_connect(ConnectClientMessage::SendCommand {
                    target_device_id: target_id,
                    command: ConnectCommand::EnqueueNext {
                        song_ids: vec![track.id],
                        taken_out: None,
                    },
                });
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
            }
        }
        PlayerCommand::EnqueueNextBatch(tracks) => {
            let song_ids: Vec<String> = tracks
                .into_iter()
                .map(|t| t.id)
                .filter(|id| !id.trim().is_empty())
                .collect();
            if !song_ids.is_empty() {
                studio.send_connect(ConnectClientMessage::SendCommand {
                    target_device_id: target_id,
                    command: ConnectCommand::EnqueueNext { song_ids, taken_out: None },
                });
            }
        }
        PlayerCommand::EnqueueLastBatch(tracks) => {
            let song_ids: Vec<String> = tracks
                .into_iter()
                .map(|t| t.id)
                .filter(|id| !id.trim().is_empty())
                .collect();
            if !song_ids.is_empty() {
                studio.send_connect(ConnectClientMessage::SendCommand {
                    target_device_id: target_id,
                    command: ConnectCommand::EnqueueLast { song_ids },
                });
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
            start_position_ms,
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
                        start_position_ms,
                        autoplay,
                    },
                });
                if autoplay {
                    studio.show_toast(format!("Playing on {target_name}"));
                }
            }
        }
        PlayerCommand::SelectQueueIndex(idx) => {
            let queue_len = player_state.peek().queue.len();
            if idx < queue_len {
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
                    command: ConnectCommand::JumpToQueueIndex {
                        index: remote_index,
                    },
                });
            }
        }
        PlayerCommand::PlayCollection { tracks, shuffle } => {
            let (song_ids, _) = collect_playable_song_ids(&tracks, 0);
            if !song_ids.is_empty() {
                let start_index = if shuffle { (now_epoch_ms().unsigned_abs() as usize) % song_ids.len() } else { 0 };
                studio.send_connect(ConnectClientMessage::SendCommand {
                    target_device_id: target_id.clone(),
                    command: ConnectCommand::SetShuffle { enabled: shuffle },
                });
                studio.send_connect(ConnectClientMessage::SendCommand {
                    target_device_id: target_id,
                    command: ConnectCommand::LoadQueue {
                        song_ids,
                        start_index,
                        start_position_ms: 0,
                        autoplay: true,
                    },
                });
                let action = if shuffle { "Shuffling" } else { "Playing" };
                studio.show_toast(format!("{action} on {target_name}"));
            }
        }
        PlayerCommand::ReplaceUpcoming { tracks } => {
            let song_ids: Vec<String> = tracks
                .into_iter()
                .map(|t| t.id)
                .filter(|id| !id.trim().is_empty())
                .collect();
            if !song_ids.is_empty() {
                studio.send_connect(ConnectClientMessage::SendCommand {
                    target_device_id: target_id,
                    command: ConnectCommand::ReplaceUpcoming { song_ids },
                });
                studio.show_toast(format!("Radio queued on {target_name}"));
            }
        }
        PlayerCommand::SetOfflineOnly(enabled) => {
            if player_state.peek().offline_only != enabled {
                player_state.write().offline_only = enabled;
            }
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
        | PlayerCommand::ClearUpNext
        | PlayerCommand::ReleaseEndless
        | PlayerCommand::SetEndlessLoading(_) => {}
        // It left the queue of this browser before another device was controlled.
        cmd @ PlayerCommand::RestoreToQueue(_) => {
            if let Some(LocalPlaybackBackup {
                state,
                position_secs,
                duration_secs,
            }) = local_backup.write().as_mut()
            {
                state.apply_local_command(&cmd, position_secs, duration_secs);
            }
        }
    }
}

/// What removes a row or every copy of a song on the device that plays. The last copy goes first,
/// so that no position moves under the next command.
pub(super) fn remote_removals(
    mirrored: &PlayerState,
    snapshot: Option<&PlaybackSnapshot>,
    window_offset: usize,
    command: &PlayerCommand,
) -> Vec<ConnectCommand> {
    let rows = match command {
        PlayerCommand::RemoveFromQueue(row) => vec![*row],
        PlayerCommand::RemoveTrackFromQueue(id) => mirrored.copies_of(id),
        _ => Vec::new(),
    };
    rows.into_iter()
        .rev()
        .map(|row| ConnectCommand::RemoveFromQueue {
            index: resolve_remote_queue_index(snapshot, window_offset, row),
            song_id: mirrored.song_in_row(row),
        })
        .collect()
}

/// Connect UI action handler (`ControlDevice`, `ClaimActive`, `TransferTo`) with direct
/// access to `WebAudioEngine` and local playback backup signals.
pub(super) fn use_connect_ui_action(
    auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    player_ctx: PlayerContext,
    #[cfg(feature = "web")] audio_handle: &Rc<Option<WebAudioEngine>>,
) {
    let mut player_state = playback.player_state;
    let mut position_secs = playback.position_secs;
    let mut duration_secs = playback.duration_secs;
    let mut controlled_device_id = connect.controlled_device_id;
    let mut left_devices = connect.left_devices;
    let mut remote_queue_window_offset = connect.remote_queue_window_offset;
    let mut local_backup = connect.local_backup;
    let mut connect_ui_action = studio.connect_ui_action;

    #[cfg(feature = "web")]
    let audio_for_connect_action = Rc::clone(audio_handle);
    let connect_action_cb = use_callback(move |action: ConnectUiAction| {
        let mut studio = studio;
        let is_here = |id: &String| *id == *studio.local_device_id.peek();
        match action {
            ConnectUiAction::ControlDevice(target) if target.as_ref().is_none_or(is_here) => {
                leave_control(&studio, playback, connect);
            }
            ConnectUiAction::ControlDevice(target) => {
                let target_dev = studio
                    .connect_devices
                    .peek()
                    .iter()
                    .find(|d| Some(&d.device_id) == target.as_ref())
                    .cloned();
                let Some(dev) = target_dev else {
                    return;
                };
                left_devices.write().clear();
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
            ConnectUiAction::ClaimActive => play_here(
                studio,
                playback,
                connect,
                #[cfg(feature = "web")]
                player_ctx,
                #[cfg(feature = "web")]
                Rc::clone(&audio_for_connect_action),
            ),
            ConnectUiAction::TransferTo(target_id) if is_here(&target_id) => play_here(
                studio,
                playback,
                connect,
                #[cfg(feature = "web")]
                player_ctx,
                #[cfg(feature = "web")]
                Rc::clone(&audio_for_connect_action),
            ),
            ConnectUiAction::TransferTo(target_id) => {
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
                // Freeze the outgoing clock before copying listening credit into the handoff.
                #[cfg(feature = "web")]
                if let Some(engine) = audio_for_connect_action.as_ref() {
                    engine.pause_and_cancel_restore_autoplay();
                    engine.checkpoint_play();
                }
                let snapshot = if controlled_source_id.is_none() {
                    local_snapshot(&studio, snapshot)
                } else {
                    snapshot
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

                if controlled_device_id.peek().is_none() {
                    if player_state.peek().status.is_active() {
                        player_state.write().status = PlaybackStatus::Paused;
                    }
                    persist_web_session_paused(
                        player_ctx,
                        auth.peek_user_id().as_deref(),
                        snapshot.active_play.clone(),
                    );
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
                left_devices.write().clear();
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
}


pub(super) fn use_connect_state_push_effects(
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    player_ctx: PlayerContext,
) {
    let player_state = playback.player_state;
    let seek_revision = playback.seek_revision;
    let controlled_device_id = connect.controlled_device_id;
    #[cfg_attr(not(feature = "web"), allow(unused_mut, unused_variables))]
    let mut local_vol_publish_gen = connect.local_vol_publish_gen;
    let connect_queue_rev = studio.connect_queue_rev;
    let transfer_gen = studio.transfer_gen;

    // Push state snapshots to Soulbeet Connect on track, status, seek, mute, shuffle, repeat,
    // endless, or queue changes (strictly skipped while mirroring a controlled remote device!).
    let mut last_pushed_connect_key = use_signal(
        || None::<(Option<String>, PlaybackStatus, u64, bool, bool, RepeatMode, bool, u64)>,
    );
    use_effect(move || {
        let st = player_ctx.snapshot();
        let seek_rev = seek_revision();
        let queue_rev = connect_queue_rev();
        let cmd_gen = transfer_gen();
        if controlled_device_id.peek().is_some()
            || st.remote_device_id.is_some()
            || ((studio.connect_hydration_gen)() == Some(cmd_gen)
                && (st.status.is_busy()
                    || studio
                        .pending_connect_transfer
                        .peek()
                        .as_ref()
                        .is_none_or(|transfer| !transfer.is_hydrating(cmd_gen))))
        {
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
        studio.send_connect(local_update(&studio, snap));
    });

    // A song came from another device without its heart or its stars: the library knows them.
    #[cfg(feature = "web")]
    {
        let mut asked = use_signal(String::new);
        let mut connect_queue_rev = connect_queue_rev;
        use_effect(move || {
            let Some(song) = player_ctx.current_track().filter(|t| t.untold != Untold::default()) else {
                return;
            };
            let Some(nav) = studio.navidrome_info() else {
                return;
            };
            if player_state.peek().remote_device_id.is_some() || *asked.peek() == song.id {
                return;
            }
            asked.set(song.id.clone());
            spawn(async move {
                let found = crate::navidrome_web::fetch_song(&nav, &song.id).await;
                if let Ok(Some(found)) = found {
                    player_state.write_unchecked().tell_untold(&found);
                    let next = connect_queue_rev.peek().wrapping_add(1);
                    connect_queue_rev.set(next);
                }
            });
        });
    }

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
                    studio.send_connect(local_update(&studio, snap));
                }
            });
        }
    });
}


/// Lightweight 250ms ticker smoothly interpolating remote playback position while playing.
#[cfg(feature = "web")]
pub(super) fn use_remote_position_ticker(
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
) {
    let mut position_secs = playback.position_secs;
    let controlled_device_id = connect.controlled_device_id;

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
}


/// Soulbeet Connect bidirectional WebSocket (`/api/ws/connect`).
#[cfg(feature = "web")]
pub(super) fn use_connect_ws(
    auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    player_ctx: PlayerContext,
    audio_handle: &Rc<Option<WebAudioEngine>>,
) {
    let mut player_state = playback.player_state;
    let mut position_secs = playback.position_secs;
    let mut duration_secs = playback.duration_secs;
    let mut controlled_device_id = connect.controlled_device_id;
    let mut left_devices = connect.left_devices;
    let mut taken_music = connect.taken_music;
    let mut remote_queue_window_offset = connect.remote_queue_window_offset;
    let mut local_backup = connect.local_backup;

    let audio_for_connect = Rc::clone(audio_handle);
    use_future(move || {
        let mut studio = studio;
        let audio_for_connect = Rc::clone(&audio_for_connect);
        async move {
            use futures::StreamExt;
            let device_id = studio.local_device_id.peek().clone();
            let mut retry_count = 0u32;
            let mut device_break = ui::DeviceBreak::default();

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
                            .send(local_update(&studio, initial_snap))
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
                                        let waits_for = controlled_device_id.peek().clone();
                                        let waits_for = waits_for.filter(|_| player_state.peek().remote_away);
                                        let now_ms = ui::monotonic_ms();
                                        let back = waits_for.as_ref().and_then(|id| {
                                            device_break.heard(&studio.connect_devices.peek(), id, true, now_ms).cloned()
                                        });
                                        if let Some(device) = back {
                                            let active_name = player_state.peek().active_device_name.clone();
                                            mirror_remote_device_into_ui(
                                                &studio,
                                                &device,
                                                active_name,
                                                &mut player_state,
                                                &mut position_secs,
                                                &mut duration_secs,
                                                &mut remote_queue_window_offset,
                                            );
                                        } else if waits_for.is_some_and(|id| {
                                            device_break.is_over(&studio.connect_devices.peek(), &id, now_ms)
                                        }) {
                                            let device = player_state.peek().remote_device_name.clone().unwrap_or_default();
                                            leave_control(&studio, playback, connect);
                                            studio.show_toast(ui::current_translator().player_connect_lost(&device));
                                        }
                                        if controlled_device_id.peek().is_none()
                                            && player_ctx.status().is_under_way()
                                        {
                                            if let Some(engine) = audio_for_connect
                                                .as_ref()
                                                .as_ref()
                                                .filter(|_| player_ctx.is_playing())
                                            {
                                                engine.checkpoint_play();
                                            }
                                            let snap = build_connect_snapshot(player_ctx);
                                            if socket
                                                .send(local_update(&studio, snap))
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
                                                        keep_last_seen(&studio, connect);
                                                        if !connect_devices_visibly_equal(&studio.connect_devices.peek(), &devices) {
                                                            studio.connect_devices.set(devices.clone());
                                                        }

                                                        left_devices.write().hear(&devices);
                                                        let active_remote = resolve_active_remote_device(
                                                            &devices,
                                                            active_device_id.as_deref(),
                                                            &local_id,
                                                        );

                                                        stop_taken_music(studio, playback, connect, player_ctx, &audio_for_connect);

                                                        // If the currently controlled device disconnected, auto-exit back to local.
                                                        let current_controlled = controlled_device_id.peek().clone();
                                                        if let Some(cid) = current_controlled {
                                                            let away = player_state.peek().remote_away;
                                                            let now_ms = ui::monotonic_ms();
                                                            if let Some(controlled_dev) = device_break.heard(&devices, &cid, away, now_ms) {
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
                                                                device_break.is_over(&devices, &cid, now_ms);
                                                                wait_for_controlled_device(controlled_device_id, player_state);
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
                                                                let left = left_devices.peek().has(&remote_dev.device_id);
                                                                if remote_has_activity && !local_is_playing && !left {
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
                                                                    // Only cancel a pending reload auto-resume; never kill active
                                                                    // local playback that happens to be `Loading` mid-track-transition.
                                                                    if engine.cancel_pending_restore_autoplay()
                                                                        && player_ctx.state_signal().peek().status.is_starting()
                                                                    {
                                                                        engine.pause_local();
                                                                        player_ctx.state_signal().write().status = PlaybackStatus::Paused;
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
                                                        stop_taken_music(studio, playback, connect, player_ctx, &audio_for_connect);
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
                                                                &left_devices.peek(),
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
                                                    ConnectServerEvent::Command { from_device_id, command } => {
                                                        if matches!(command, ConnectCommand::Pause)
                                                            && ui::TakenMusic::holds_pause_of(
                                                                &mut taken_music.write(),
                                                                &from_device_id,
                                                                ui::monotonic_ms(),
                                                            )
                                                        {
                                                            continue;
                                                        }
                                                        take_command(
                                                            studio,
                                                            playback,
                                                            connect,
                                                            player_ctx,
                                                            Rc::clone(&audio_for_connect),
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
                        keep_last_seen(&studio, connect);
                        if !studio.connect_devices.peek().is_empty() {
                            studio.connect_devices.set(Vec::new());
                        }
                        device_break.reset();
                        wait_for_controlled_device(controlled_device_id, player_state);
                        if player_ctx.state_signal().peek().active_device_name.is_some() {
                            player_ctx.state_signal().write().active_device_name = None;
                        }
                    }
                    Err(e) => {
                        warn!("Connect WS failed: {e:?}");
                        studio.connect_outbound.set(None);
                        keep_last_seen(&studio, connect);
                        if !studio.connect_devices.peek().is_empty() {
                            studio.connect_devices.set(Vec::new());
                        }
                        device_break.reset();
                        wait_for_controlled_device(controlled_device_id, player_state);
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
                if crate::websocket::sleep_or_wake_on_foreground(delay).await {
                    retry_count = 0;
                }
            }
        }
    });
}

pub(super) fn collect_playable_song_ids(tracks: &[PlayerTrack], start_index: usize) -> (Vec<String>, usize) {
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

/// The device only tells about its current song, and an older one not even that. The rest comes
/// from the favorites of this listener.
pub(super) fn fill_favorites<'a>(
    tracks: impl IntoIterator<Item = &'a mut PlayerTrack>,
    favorites: &[PlayerTrack],
) {
    let mut untold: HashMap<String, Vec<&mut PlayerTrack>> = HashMap::new();
    for track in tracks.into_iter().filter(|track| track.untold != Untold::default()) {
        untold.entry(track.id.clone()).or_default().push(track);
    }
    for favorite in favorites {
        for track in untold.remove(&favorite.id).into_iter().flatten() {
            track.fill_marks(Some(true), favorite.told_stars());
        }
    }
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
    fill_favorites(
        mirrored.queue.iter_mut().chain(&mut mirrored.current_track),
        &studio.starred_tracks.peek(),
    );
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
    ui::note_device_report(dev);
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
    studio.decisions.player_changed();
    if controlled_device_id.peek().is_none() {
        #[cfg(feature = "web")]
        if let Some(eng) = engine {
            eng.pause_and_cancel_restore_autoplay();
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
            save_web_session(built, studio.active_play.peek().clone());
        }

        if was_active {
            let paused_snap =
                build_connect_snapshot_from_parts(&local_st, local_pos, local_dur, now_epoch_ms());
            studio.send_connect(local_update(studio, paused_snap));
        }

        // Outstanding local enqueues cannot be replayed against the device
        // we are about to control, or block the next local command.
        let mut edits = studio.connect_queue_edits;
        edits.write().cancel();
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
    playback: PlaybackSignals,
    connect: ConnectSignals,
) {
    let PlaybackSignals { mut player_state, mut position_secs, mut duration_secs, .. } = playback;
    let ConnectSignals {
        mut controlled_device_id, mut remote_queue_window_offset, mut local_backup, ..
    } = connect;
    studio.decisions.player_changed();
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
    let backup = local_backup.write().take();
    if let Some(mut backup) = backup {
        backup.state.active_device_name = active_name;
        backup.state.offline_only = offline_only;
        backup.state.replay_gain_mode = rg_mode;
        backup.state.replay_gain_preamp_db = rg_preamp;
        backup.state.remote_device_id = None;
        backup.state.remote_device_name = None;
        backup.state.remote_device_platform = None;
        let mut pending_drops = studio.pending_drops;
        let dropped = studio.deleted_song_ids.peek();
        backup.state.catch_up(
            &mut backup.position_secs,
            &mut backup.duration_secs,
            &mut pending_drops.write(),
            |track| {
                studio.normalize_pending_discovery_track(track);
                studio.apply_curation_overrides(track);
            },
            |track| dropped.contains(&track.id),
        );
        player_state.set(backup.state);
        position_secs.set(backup.position_secs);
        duration_secs.set(backup.duration_secs);
    } else {
        let mut st = player_state.write();
        st.active_device_name = active_name;
        st.remote_device_id = None;
        st.remote_device_name = None;
        st.remote_device_platform = None;
        st.remote_away = false;
    }
}

/// The listener is back in this browser, or the device did not return. It is remembered, so that it
/// does not take this browser back by itself.
fn leave_control(studio: &WebStudioContext, playback: PlaybackSignals, connect: ConnectSignals) {
    let mut left_devices = connect.left_devices;
    left_devices.write().leave(
        &studio.connect_devices.peek(),
        &studio.local_device_id.peek(),
        connect.controlled_device_id.peek().as_deref(),
    );
    if connect.controlled_device_id.peek().is_some() {
        exit_remote_control_state(studio, playback, connect);
    }
}

/// Brings the music of the active device into this browser. What a device that is away played last
/// comes from here: the server would hand over the music of a third device and stop that one.
fn play_here(
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    #[cfg(feature = "web")] player: PlayerContext,
    #[cfg(feature = "web")] engine: Rc<Option<WebAudioEngine>>,
) {
    let was_away = playback.player_state.peek().remote_away;
    let device = connect.last_seen_device.peek().clone().filter(|_| was_away);
    let music = device
        .as_ref()
        .filter(|device| Some(&device.device_id) == connect.controlled_device_id.peek().as_ref())
        .and_then(|device| {
            ui::last_seen_music(
                device,
                *playback.position_secs.peek(),
                now_epoch_ms(),
                &studio.pending_drops.peek(),
                &studio.deleted_song_ids.peek(),
            )
        });
    leave_control(&studio, playback, connect);
    if !was_away {
        studio.send_connect(ConnectClientMessage::ClaimActive);
        return;
    }
    let (Some(device), Some(music)) = (device, music) else {
        let mut studio = studio;
        studio.show_toast(ui::current_translator().player_connect_back_here());
        return;
    };
    let mut taken_music = connect.taken_music;
    taken_music.set(Some(ui::TakenMusic::from_device(&device.device_id, &music)));
    #[cfg(feature = "web")]
    take_command(
        studio,
        playback,
        connect,
        player,
        engine,
        ConnectCommand::TransferPlayback { from_device_id: device.device_id, snapshot: music },
    );
}

/// The device whose music was brought here is back: only one of the two goes on.
#[cfg(feature = "web")]
fn stop_taken_music(
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    player: PlayerContext,
    engine: &Rc<Option<WebAudioEngine>>,
) {
    let mut taken_music = connect.taken_music;
    if taken_music.peek().is_none() {
        return;
    }
    let after = ui::TakenMusic::hear(
        &mut taken_music.write(),
        &studio.connect_devices.peek(),
        &playback.player_state.peek(),
        ui::monotonic_ms(),
    );
    match after {
        Some(ui::AfterReturn::PauseThere(target_device_id)) => {
            studio.send_connect(ConnectClientMessage::SendCommand {
                target_device_id,
                command: ConnectCommand::Pause,
            });
        }
        Some(ui::AfterReturn::PauseHere) => {
            take_command(studio, playback, connect, player, Rc::clone(engine), ConnectCommand::Pause);
        }
        None => {}
    }
}

/// What the controlled device said last, before it leaves the list.
#[cfg(feature = "web")]
fn keep_last_seen(studio: &WebStudioContext, connect: ConnectSignals) {
    let device = connect.controlled_device_id.peek().as_ref().and_then(|id| {
        let devices = studio.connect_devices.peek();
        devices.iter().find(|d| d.device_id == *id && d.snapshot.is_some()).cloned()
    });
    if device.is_some() {
        let mut last_seen_device = connect.last_seen_device;
        last_seen_device.set(device);
    }
}

/// Control stays with the chosen device while it is away. Nothing can be decided until it is back.
#[cfg(feature = "web")]
fn wait_for_controlled_device(
    controlled_device_id: Signal<Option<String>>,
    mut player_state: Signal<PlayerState>,
) {
    if controlled_device_id.peek().is_some() && !player_state.peek().remote_away {
        player_state.write().remote_away = true;
    }
}

/// Maps the post-disconnect retry count to the UI hub status: a single retry
/// (including the first drop of an established connection) keeps the status in
/// `Connecting`, while two or more consecutive failed handshakes surface `Unavailable`.
#[cfg(any(feature = "web", test))]
pub(super) fn connect_status_after_disconnect(retry_count: u32) -> ConnectHubStatus {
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
pub(super) fn connect_devices_visibly_equal(a: &[ConnectDevice], b: &[ConnectDevice]) -> bool {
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
pub(super) fn snapshots_visibly_equal(a: Option<&PlaybackSnapshot>, b: Option<&PlaybackSnapshot>) -> bool {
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
                && x.queue_endless == y.queue_endless
                && x.queue_index == y.queue_index
                && x.queue_window_start == y.queue_window_start
                && x.volume.to_bits() == y.volume.to_bits()
                && x.is_pending_discovery == y.is_pending_discovery
                && x.starred == y.starred
                && x.rating == y.rating
                && x.active_play == y.active_play
                && x.shuffle == y.shuffle
                && x.repeat_mode == y.repeat_mode
                && x.muted == y.muted
                && x.queue_tracks == y.queue_tracks
                && x.queue_tracks_offset == y.queue_tracks_offset
                && x.endless == y.endless
                && x.suffix == y.suffix
                && x.content_type == y.content_type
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
        match cache.get_mut(&t.id) {
            Some(known) => known.fill_marks(t.told_heart(), t.told_stars()),
            None if t.id.is_empty() => {}
            None => {
                cache.insert(t.id.clone(), t.clone());
            }
        }
    }
    let favorites = studio.starred_tracks.peek();
    fill_favorites(cache.values_mut(), &favorites);
    for t in favorites.iter() {
        if !t.id.is_empty() && !cache.contains_key(&t.id) {
            cache.insert(t.id.clone(), t.clone());
        }
    }
    cache
}

/// Fetch each uncached song once, with bounded concurrency. The metadata preview
/// is limited to 100 rows, but the queue itself can contain up to 500 entries.
#[cfg(any(feature = "web", test))]
pub(super) async fn hydrate_connect_queue<Fut>(
    song_ids: Vec<String>,
    mut cache: HashMap<String, PlayerTrack>,
    queue_endless: Vec<bool>,
    requested_index: usize,
    fetch: impl Fn(String) -> Fut,
) -> (Vec<PlayerTrack>, usize)
where
    Fut: std::future::Future<Output = Option<PlayerTrack>>,
{
    use futures::stream::{self, StreamExt};
    let mut seen = HashSet::new();
    let missing: Vec<_> = song_ids
        .iter()
        .filter(|id| !cache.contains_key(*id) && seen.insert(id.as_str()))
        .cloned()
        .collect();
    let mut fetched = stream::iter(missing.into_iter().map(fetch)).buffer_unordered(6);
    while let Some(result) = fetched.next().await {
        if let Some(track) = result {
            cache.insert(track.id.clone(), track);
        }
    }
    ui::assemble_connect_queue(&song_ids, &queue_endless, requested_index, |id| {
        cache.get(id).cloned()
    })
}

/// Resolves the playback index inside a hydrated queue slice, matching `target_song_id` first
/// so failed/dropped fetches before `requested_index` never shift playback onto the wrong track.
#[cfg(any(feature = "web", test))]
pub(super) fn resolve_hydrated_queue_index(
    tracks: &[PlayerTrack],
    relative_idx: usize,
    target_song_id: Option<&str>,
) -> Option<usize> {
    if tracks.is_empty() {
        return None;
    }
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

#[cfg(any(feature = "web", test))]
fn preserve_hydrated_track_fields(target: &mut PlayerTrack, live_active: &PlayerTrack) {
    if target.replay_gain.is_none() {
        target.replay_gain = live_active.replay_gain;
    }
    if target.suffix.is_none() {
        target.suffix = live_active.suffix.clone();
    }
    if target.content_type.is_none() {
        target.content_type = live_active.content_type.clone();
    }
    if target.codec_badge.is_none() {
        target.codec_badge = live_active.codec_badge.clone();
    }
}

/// Reconciles a background-hydrated `TransferPlayback` queue with the currently active track so
/// `queue[queue_index].id == active_track.id` is always preserved even when earlier tracks fail
/// to hydrate or the active track was absent from the sender's `queue_song_ids`, while retaining
/// any already-hydrated live fields (`replay_gain`, `suffix`, `content_type`, `codec_badge`).
#[cfg(any(feature = "web", test))]
pub(super) fn reconcile_transfer_hydrated_queue(
    mut tracks: Vec<PlayerTrack>,
    relative_idx: usize,
    active_track: &PlayerTrack,
) -> (Vec<PlayerTrack>, usize) {
    if let Some(target) = tracks
        .get_mut(relative_idx)
        .filter(|t| t.id == active_track.id)
    {
        preserve_hydrated_track_fields(target, active_track);
        return (tracks, relative_idx);
    }
    if let Some(pos) = tracks.iter().position(|t| t.id == active_track.id) {
        preserve_hydrated_track_fields(&mut tracks[pos], active_track);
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
    requested_index: usize,
    queue_endless: Vec<bool>,
    ticket: Option<u64>,
) -> (Vec<PlayerTrack>, usize) {
    let generation = *studio.transfer_gen.peek();
    let (mut tracks, index) =
        hydrate_connect_queue(song_ids, cache, queue_endless, requested_index, |sid| {
            let nav = nav.clone();
            async move {
                let current = *studio.transfer_gen.peek();
                let valid = match ticket {
                    Some(ticket) => studio
                        .connect_queue_edits
                        .peek()
                        .is_pending(current, ticket),
                    None => current == generation,
                };
                if !valid {
                    return None;
                }
                let nav = nav?;
                crate::navidrome_web::fetch_song(&nav, &sid)
                    .await
                    .ok()
                    .flatten()
            }
        })
        .await;
    for track in &mut tracks {
        studio.normalize_pending_discovery_track(track);
        studio.apply_curation_overrides(track);
    }
    (tracks, index)
}

/// Only the current request may unblock snapshot publication and Endless refill.
#[cfg(feature = "web")]
fn finish_connect_hydration(studio: &mut WebStudioContext, generation: u64) -> bool {
    if *studio.connect_hydration_gen.peek() != Some(generation) {
        return false;
    }
    studio.connect_hydration_gen.set(None);
    *studio.transfer_gen.peek() == generation
}

#[cfg(feature = "web")]
fn dispatch_connect_edits(
    mut studio: WebStudioContext,
    player: PlayerContext,
    generation: u64,
    edits: Vec<PlayerCommand>,
    initial_slots: Option<TransferSlots>,
) {
    let mut slots = initial_slots.or_else(|| {
        studio
            .pending_connect_transfer
            .write()
            .take_if(|t| t.generation() == generation)
            .and_then(|t| t.into_slots())
    });
    for cmd in edits {
        if *studio.transfer_gen.peek() != generation {
            return;
        }
        let translated = if let Some(ref mut active_slots) = slots {
            active_slots.translate(&player.state_signal().peek(), cmd)
        } else {
            Some(cmd)
        };
        match translated {
            // Only another device takes out by row while a queue is on its way.
            Some(PlayerCommand::RemoveFromQueue(row)) => {
                player.remove_for_other(studio.connect_queue_edits, row);
            }
            Some(cmd) => player.dispatch(cmd),
            None => {}
        }
    }
    if let Some(active_slots) = slots {
        if *studio.transfer_gen.peek() == generation
            && studio.connect_queue_edits.peek().has_pending(generation)
        {
            studio.pending_connect_transfer.set(Some(
                PendingConnectTransfer::translating(generation, active_slots),
            ));
        }
    }
}

#[cfg(feature = "web")]
fn complete_connect_edit(
    mut studio: WebStudioContext,
    player: PlayerContext,
    ticket: u64,
    next: bool,
    tracks: Vec<PlayerTrack>,
) {
    let generation = *studio.transfer_gen.peek();
    let edits = studio
        .connect_queue_edits
        .write()
        .complete(generation, ticket, next, tracks);
    dispatch_connect_edits(studio, player, generation, edits, None);
}

/// A failed load leaves the prior queue in place. In both cases subsequent
/// edits belong to the surviving queue, unless a newer command won.
#[cfg(feature = "web")]
fn finish_connect_load(
    mut studio: WebStudioContext,
    player: PlayerContext,
    generation: u64,
    controlled_id: Signal<Option<String>>,
    install: impl FnOnce(),
) {
    if !finish_connect_hydration(&mut studio, generation)
        || controlled_id.peek().is_some()
        || player.state_signal().peek().remote_device_id.is_some()
    {
        return;
    }
    install();
    let current = *studio.transfer_gen.peek();
    let edits = studio
        .connect_queue_edits
        .write()
        .finish_load(generation, current);
    if !edits.is_empty() {
        dispatch_connect_edits(studio, player, current, edits, None);
    }
}

/// Songs that another device sends may still have to be fetched, but they are chosen by now.
#[cfg(any(feature = "web", test))]
pub(super) fn note_connect_choice(player: PlayerContext, command: &ConnectCommand) {
    if matches!(
        command,
        ConnectCommand::JumpToQueueIndex { .. }
            | ConnectCommand::LoadQueue { .. }
            | ConnectCommand::TransferPlayback { .. }
            | ConnectCommand::EnqueueNext { .. }
            | ConnectCommand::EnqueueLast { .. }
            | ConnectCommand::RemoveFromQueue { .. }
            | ConnectCommand::ReplaceUpcoming { .. }
    ) {
        player.music_chosen();
    }
}

#[cfg(feature = "web")]
fn take_command(
    mut studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    player: PlayerContext,
    engine: Rc<Option<WebAudioEngine>>,
    command: ConnectCommand,
) {
    let ConnectSignals { controlled_device_id, mut left_devices, mut local_backup, .. } = connect;
    // Pause targeting this device while in Remote Control Mode only silences local audio
    // without pulling the user out of Remote Control Mode.
    if matches!(command, ConnectCommand::Pause) {
        if controlled_device_id.peek().is_some() {
            if let Some(eng) = engine.as_ref() {
                eng.pause_local();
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
        } else {
            // An idle device may still be resolving an incoming autoplay request.
            route_hydrating_command(studio, &PlayerCommand::TogglePlayPause);
        }
        return;
    }

    // Any other incoming command directly operates on THIS browser tab's local player:
    // exit Remote Control Mode first so the dispatcher executes locally instead of bouncing back!
    if controlled_device_id.peek().is_some() {
        left_devices.write().clear();
        exit_remote_control_state(&studio, playback, connect);
    }

    note_connect_choice(player, &command);

    // The local queue may still consist of just the playing track. Clamping a remote
    // index against it would jump to (or remove) that track instead of the selected row.
    let current_gen = *studio.transfer_gen.peek();
    let deferred = studio
        .pending_connect_transfer
        .peek()
        .as_ref()
        .is_some_and(|transfer| {
            transfer.is_hydrating(current_gen)
                && PendingConnectTransfer::defer_remote_index(
                    &mut studio.connect_queue_edits.write(),
                    current_gen,
                    &command,
                )
        });
    if deferred {
        return;
    }

    let command = match command {
        ConnectCommand::EnqueueNext { song_ids, taken_out: Some(copies) } => {
            let others = studio.connect_queue_edits.write().stay(current_gen, &song_ids, copies);
            let song_ids = others.unwrap_or_else(|| {
                player.bring_back(studio.connect_queue_edits, song_ids, copies)
            });
            ConnectCommand::EnqueueNext { song_ids, taken_out: None }
        }
        command => command,
    };
    let enqueue_next = matches!(&command, ConnectCommand::EnqueueNext { .. });
    match command {
        ConnectCommand::Play => {
            if player.status().needs_toggle(true) {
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
            let queue_len = player.queue_len();
            if queue_len > 0 {
                let clamped = index.min(queue_len - 1);
                player.select_queue_index(clamped);
            }
        }
        ConnectCommand::RemoveFromQueue { index, song_id } => {
            let row = player.state_signal().peek().row_to_remove(index, song_id.as_deref());
            if let Some(row) = row {
                player.remove_for_other(studio.connect_queue_edits, row);
            }
        }
        ConnectCommand::SetEndless { enabled } => {
            player.set_endless(enabled);
        }
        ConnectCommand::ReplaceUpcoming { song_ids } => {
            if song_ids.is_empty() {
                return;
            }
            let cache = build_connect_metadata_cache(&studio, player, &[]);
            let all_cached = song_ids.iter().all(|id| cache.contains_key(id));
            if all_cached {
                let (tracks, _) =
                    ui::assemble_connect_queue(&song_ids, &[], 0, |id| cache.get(id).cloned());
                if !tracks.is_empty() {
                    player.replace_upcoming(tracks);
                }
            } else {
                let nav = studio.navidrome_info();
                let my_gen = studio.transfer_gen.peek().wrapping_add(1);
                studio.transfer_gen.set(my_gen);
                let controlled_id = controlled_device_id;
                studio.connect_hydration_gen.set(Some(my_gen));
                studio.connect_queue_edits.write().begin_load(my_gen);
                spawn(async move {
                    let (tracks, _) = resolve_song_ids_with_cache(
                        studio,
                        nav,
                        song_ids,
                        cache,
                        0,
                        Vec::new(),
                        None,
                    )
                    .await;
                    finish_connect_load(studio, player, my_gen, controlled_id, || {
                        if !tracks.is_empty() {
                            player.replace_upcoming(tracks);
                        }
                    });
                });
            }
        }
        ConnectCommand::EnqueueNext { song_ids, .. } | ConnectCommand::EnqueueLast { song_ids } => {
            if song_ids.is_empty() {
                return;
            }
            let generation = *studio.transfer_gen.peek();
            let ticket = studio.connect_queue_edits.write().reserve(generation);
            let cache = build_connect_metadata_cache(&studio, player, &[]);
            if song_ids.iter().all(|id| cache.contains_key(id)) {
                let (tracks, _) =
                    ui::assemble_connect_queue(&song_ids, &[], 0, |id| cache.get(id).cloned());
                complete_connect_edit(studio, player, ticket, enqueue_next, tracks);
            } else {
                let nav = studio.navidrome_info();
                let controlled_id = controlled_device_id;
                spawn(async move {
                    let (tracks, _) = resolve_song_ids_with_cache(
                        studio,
                        nav,
                        song_ids,
                        cache,
                        0,
                        Vec::new(),
                        Some(ticket),
                    )
                    .await;
                    if controlled_id.peek().is_some()
                        || player.state_signal().peek().remote_device_id.is_some()
                    {
                        return;
                    }
                    complete_connect_edit(studio, player, ticket, enqueue_next, tracks);
                });
            }
        }
        ConnectCommand::TransferPlayback { snapshot, .. } => {
            // Settings on this handoff belong to the incoming queue, even if a
            // previous handoff is still waiting for its metadata.
            if studio.connect_hydration_gen.peek().is_some() {
                let next = studio.transfer_gen.peek().wrapping_add(1);
                studio.transfer_gen.set(next);
            }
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
            if let Some(moved) = snapshot.song_id.as_ref().and_then(|id| cache.get_mut(id)) {
                moved.set_marks(snapshot.starred, snapshot.rating);
                studio.apply_curation_overrides(moved);
            }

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
                let (tracks, _) = ui::assemble_connect_queue(
                    &queue_ids,
                    &snapshot.queue_endless,
                    requested_index,
                    |id| cache.get(id).cloned(),
                );
                if let Some(idx) =
                    resolve_hydrated_queue_index(&tracks, requested_index, fast_target_id)
                {
                    if let Some(eng) = engine.as_ref() {
                        eng.set_pending_transfer_play(&snapshot);
                        eng.set_pending_transfer_seek((target_secs > 0.0).then_some(target_secs));
                    }
                    player.play_queue_with_autoplay(tracks, idx, should_play);
                    player.set_playback_source(None, None);
                    if target_secs > 0.0 {
                        player.seek(target_secs);
                    }
                    return;
                }
            }

            if let Some(song_id) = snapshot.song_id.clone() {
                let nav_opt = studio.navidrome_info();
                let mut pt = cache.get(&song_id).cloned().unwrap_or_else(|| {
                    let cover_id = snapshot
                        .cover_art_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&song_id);
                    let mut moved = PlayerTrack {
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
                        suffix: snapshot.suffix.clone(),
                        content_type: snapshot.content_type.clone(),
                        untold: Untold { heart: true, stars: true },
                        ..Default::default()
                    };
                    moved.set_marks(snapshot.starred, snapshot.rating);
                    moved
                });
                if pt.suffix.is_none() {
                    pt.suffix = snapshot.suffix.clone();
                }
                if pt.content_type.is_none() {
                    pt.content_type = snapshot.content_type.clone();
                }
                studio.normalize_pending_discovery_track(&mut pt);
                studio.apply_curation_overrides(&mut pt);
                pt.origin = ui::connect_queue_origin(&snapshot.queue_endless, requested_index);
                cache.insert(song_id.clone(), pt.clone());

                if let Some(eng) = engine.as_ref() {
                    eng.set_pending_transfer_play(&snapshot);
                    eng.set_pending_transfer_seek((target_secs > 0.0).then_some(target_secs));
                }
                player.play_track_with_autoplay(pt, should_play);
                player.set_playback_source(None, None);
                if target_secs > 0.0 {
                    player.seek(target_secs);
                }

                // Hydrate the rest of the accepted queue without interrupting the active track.
                let my_gen = *studio.transfer_gen.peek();
                if queue_ids.len() > 1 {
                    let active_song_id = song_id;
                    let controlled_id = controlled_device_id;
                    let mut backup = local_backup;
                    studio.connect_hydration_gen.set(Some(my_gen));
                    let first_row = snapshot.queue_window_start;
                    studio.connect_queue_edits.write().begin_move(my_gen, first_row, queue_ids.clone());
                    let origins = snapshot.queue_endless.clone();
                    studio
                        .pending_connect_transfer
                        .set(Some(PendingConnectTransfer::hydrating(my_gen, snapshot)));
                    spawn(async move {
                        let (tracks, cursor) = resolve_song_ids_with_cache(
                            studio,
                            nav_opt,
                            queue_ids,
                            cache,
                            requested_index,
                            origins,
                            None,
                        )
                        .await;
                        let pending = studio
                            .pending_connect_transfer
                            .write()
                            .take_if(|transfer| transfer.generation() == my_gen);
                        if !finish_connect_hydration(&mut studio, my_gen) {
                            return;
                        }
                        if tracks.is_empty() {
                            if controlled_id.peek().is_none()
                                && player.state_signal().peek().remote_device_id.is_none()
                            {
                                let slots = pending
                                    .and_then(|transfer| transfer.into_snapshot())
                                    .map(|snapshot| {
                                        TransferSlots::new(&snapshot, &player.state_signal().peek().queue)
                                    });
                                let edits = studio
                                    .connect_queue_edits
                                    .write()
                                    .finish_load(my_gen, my_gen);
                                dispatch_connect_edits(studio, player, my_gen, edits, slots);
                            } else {
                                studio.connect_queue_edits.write().cancel();
                            }
                            return;
                        }
                        let install = |state: &mut PlayerState| {
                            let Some(current) = state.current_track.as_ref()
                                .filter(|t| t.id == active_song_id)
                            else {
                                return false;
                            };
                            let (queue, index) =
                                reconcile_transfer_hydrated_queue(tracks, cursor, current);
                            state.reconcile_queue_in_place(queue, index);
                            true
                        };
                        if controlled_id.peek().is_some() {
                            // A second handoff may have parked the local queue. Never apply
                            // its pending skips to the device we are now controlling.
                            if let Some(saved) = backup.write().as_mut() {
                                install(&mut saved.state);
                            }
                            studio.connect_queue_edits.write().cancel();
                            return;
                        }
                        if player.state_signal().peek().remote_device_id.is_some() {
                            studio.connect_queue_edits.write().cancel();
                            return;
                        }
                        let installed = install(&mut player.state_signal().write());
                        if installed {
                            let next_rev = studio.connect_queue_rev.peek().wrapping_add(1);
                            studio.connect_queue_rev.set(next_rev);
                            let slots = pending
                                .and_then(|transfer| transfer.into_snapshot())
                                .map(|snapshot| {
                                    TransferSlots::new(&snapshot, &player.state_signal().peek().queue)
                                });
                            let edits = studio
                                .connect_queue_edits
                                .write()
                                .finish_load(my_gen, my_gen);
                            dispatch_connect_edits(studio, player, my_gen, edits, slots);
                        } else {
                            studio.connect_queue_edits.write().cancel();
                        }
                    });
                }
            } else if !queue_ids.is_empty() {
                let nav_opt = studio.navidrome_info();
                let my_gen = studio.transfer_gen.peek().wrapping_add(1);
                studio.transfer_gen.set(my_gen);
                let engine_for_spawn = Rc::clone(&engine);
                let controlled_id = controlled_device_id;
                let target_song_id = queue_ids.get(requested_index).cloned();
                studio.connect_hydration_gen.set(Some(my_gen));
                studio.connect_queue_edits.write().begin_load(my_gen);
                spawn(async move {
                    let (tracks, cursor) = resolve_song_ids_with_cache(
                        studio,
                        nav_opt,
                        queue_ids,
                        cache,
                        requested_index,
                        snapshot.queue_endless.clone(),
                        None,
                    )
                    .await;
                    finish_connect_load(studio, player, my_gen, controlled_id, || {
                        let Some(idx) = resolve_hydrated_queue_index(
                            &tracks,
                            cursor,
                            target_song_id.as_deref(),
                        ) else {
                            return;
                        };
                        if let Some(eng) = engine_for_spawn.as_ref() {
                            eng.set_pending_transfer_play(&snapshot);
                            eng.set_pending_transfer_seek(
                                (target_secs > 0.0).then_some(target_secs),
                            );
                        }
                        player.play_queue_with_autoplay(tracks, idx, should_play);
                        player.set_playback_source(None, None);
                        if target_secs > 0.0 {
                            player.seek(target_secs);
                        }
                    });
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
                let (tracks, _) =
                    ui::assemble_connect_queue(&song_ids, &[], start_index, |id| cache.get(id).cloned());
                if let Some(idx) = resolve_hydrated_queue_index(
                    &tracks,
                    start_index,
                    target_song_id.as_deref(),
                ) {
                    if let Some(eng) = engine.as_ref() {
                        eng.set_pending_transfer_seek((target_secs > 0.0).then_some(target_secs));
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
            let controlled_id = controlled_device_id;
            studio.connect_hydration_gen.set(Some(my_gen));
            studio.connect_queue_edits.write().begin_load(my_gen);
            spawn(async move {
                let (tracks, cursor) = resolve_song_ids_with_cache(
                    studio,
                    nav_opt,
                    song_ids,
                    cache,
                    start_index,
                    Vec::new(),
                    None,
                )
                .await;
                finish_connect_load(studio, player, my_gen, controlled_id, || {
                    let Some(idx) =
                        resolve_hydrated_queue_index(&tracks, cursor, target_song_id.as_deref())
                    else {
                        return;
                    };
                    if let Some(eng) = engine_for_spawn.as_ref() {
                        eng.set_pending_transfer_seek((target_secs > 0.0).then_some(target_secs));
                    }
                    player.play_queue_with_autoplay(tracks, idx, autoplay);
                    player.set_playback_source(None, None);
                    if target_secs > 0.0 {
                        player.seek(target_secs);
                    }
                });
            });
        }
    }
}

pub(super) fn load_or_create_device_id() -> String {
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
