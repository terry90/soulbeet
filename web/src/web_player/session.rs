//! Persistent web player preferences (`localStorage`) and per-tab playback session
//! (`sessionStorage`) hydration, sanitization, and persistence helpers.

#[cfg(feature = "web")]
use dioxus::prelude::ReadableExt;
use serde::{Deserialize, Serialize};
use shared::client::{ActiveDiscoveryPlay, ConnectDevice};
use shared::endless::QueueItemOrigin;
use shared::replaygain::{
    compute_replay_gain_linear, sanitize_preamp_db, ReplayGainInfo, ReplayGainMode,
};
use ui::{
    web_cover_art_url, PlaybackStatus, PlayerContext, PlayerState, PlayerTrack, RepeatMode, Untold,
};

#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub const WEB_PLAYER_PREFS_STORAGE_KEY: &str = "soulbeet.web_player.prefs.v1";
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub const WEB_PLAYER_SESSION_STORAGE_KEY: &str = "soulbeet.web_player.session.v1";
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub const WEB_PLAYER_SESSION_FALLBACK_STORAGE_KEY: &str =
    "soulbeet.web_player.session_fallback.v1";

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

#[cfg(feature = "web")]
pub(super) const SESSION_TIMEUPDATE_SAVE_INTERVAL_MS: f64 = 10_000.0;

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

/// Computes `(replay_gain_linear, effective_gain)` for the Web player from `PlayerState`.
///
/// Maps `PlayerState.volume` (`0.0..=1.0`, perceptual slider position) through a cubic
/// curve (`vol^3`) to match `audio_engine.js` and `libmpv` on Desktop.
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
    let perceptual_gain = user_vol * user_vol * user_vol;
    let effective = if state.muted {
        0.0
    } else {
        (perceptual_gain * rg_linear).clamp(0.0, shared::replaygain::MAX_LINEAR_GAIN)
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

pub(super) fn sanitize_volume(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

pub(super) fn sanitize_position(pos: f64, dur: f64) -> f64 {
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
    pub album_id: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    #[serde(default)]
    pub duration_secs: Option<u32>,
    #[serde(default)]
    pub is_discovery: bool,
    #[serde(default)]
    pub is_seasonal: bool,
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
    pub suffix: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub is_offline_cached: bool,
    #[serde(default)]
    pub reason_label: Option<String>,
    #[serde(default)]
    pub replay_gain: Option<ReplayGainInfo>,
    #[serde(default)]
    pub origin: QueueItemOrigin,
    #[serde(default)]
    pub untold: Untold,
}

impl From<&PlayerTrack> for PersistedPlayerTrack {
    fn from(t: &PlayerTrack) -> Self {
        Self {
            id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album_id: t.album_id.clone(),
            album: t.album.clone(),
            cover_art_id: t.cover_art_id.clone(),
            duration_secs: t.duration_secs,
            is_discovery: t.is_discovery,
            is_seasonal: t.is_seasonal,
            discovery_track_id: t.discovery_track_id.clone(),
            days_remaining: t.days_remaining,
            starred: t.starred,
            rating: t.rating.min(5),
            codec_badge: t.codec_badge.clone(),
            suffix: t.suffix.clone(),
            content_type: t.content_type.clone(),
            is_offline_cached: t.is_offline_cached,
            reason_label: t.reason_label.clone(),
            replay_gain: t.replay_gain,
            origin: t.origin,
            untold: t.untold,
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
            album_id: self.album_id,
            album: self.album,
            cover_art_url,
            cover_art_id: self.cover_art_id,
            duration_secs: self.duration_secs,
            is_discovery: self.is_discovery,
            is_seasonal: self.is_seasonal,
            discovery_track_id: self.discovery_track_id,
            days_remaining: self.days_remaining,
            starred: self.starred,
            rating: self.rating.min(5),
            codec_badge: self.codec_badge,
            suffix: self.suffix,
            content_type: self.content_type,
            is_offline_cached: self.is_offline_cached,
            reason_label: self.reason_label,
            replay_gain: self.replay_gain.and_then(ReplayGainInfo::sanitized),
            origin: self.origin,
            untold: self.untold,
        }
    }
}

/// Per-tab playback session persisted in `sessionStorage` (`soulbeet.web_player.session.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedWebSession {
    #[serde(default)]
    pub source_playlist_id: Option<String>,
    #[serde(default)]
    pub source_mix_slug: Option<String>,
    #[serde(default)]
    pub source_album_id: Option<String>,
    #[serde(
        default,
        deserialize_with = "ActiveDiscoveryPlay::deserialize_optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub active_play: Option<ActiveDiscoveryPlay>,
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
    #[serde(default)]
    pub shuffle_order: Vec<usize>,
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
    pub active_play: Option<ActiveDiscoveryPlay>,
    pub track_id: String,
    pub position_secs: f64,
    pub autoplay: bool,
}

/// Takes and clears any queued reload-restore payload, dropping the `RefCell`
/// borrow before the caller runs (prevents Rust 2021 `if let` temporary
/// lifetime panics when downstream code re-borrows `pending_restore`).
#[cfg(any(feature = "web", test))]
pub(super) fn take_pending_restore(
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
        source_playlist_id: state.source_playlist_id.clone(),
        source_mix_slug: state.source_mix_slug.clone(),
        source_album_id: state.source_album_id.clone(),
        active_play: None,
        user_id: uid.to_string(),
        queue: state.queue.iter().map(PersistedPlayerTrack::from).collect(),
        queue_index,
        position_secs: sanitize_position(position_secs, duration_secs),
        was_playing,
        saved_at_ms: now_ms,
        shuffle_order: state.shuffle_order_snapshot(),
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

    let saved_shuffle = (!sess.shuffle_order.is_empty()).then_some(sess.shuffle_order.as_slice());
    state.hydrate_restored_session_with_shuffle_order(tracks, idx, initial_status, saved_shuffle);

    state.source_playlist_id = sess.source_playlist_id;
    state.source_mix_slug = sess.source_mix_slug;
    state.source_album_id = sess.source_album_id;
    let pending_restore = has_playable_id.then_some(PendingRestore {
        active_play: sess.active_play.filter(|play| {
            play.matches_song(Some(&current.id)) && play.expected_user_id == sess.user_id
        }),
        track_id: current.id,
        position_secs: pos,
        autoplay: wants_autoplay,
    });

    (state, pos, dur, pending_restore)
}

pub(super) fn load_web_prefs() -> Option<PersistedWebPrefs> {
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
pub(super) fn save_web_prefs(state: &PlayerState) {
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
pub(super) fn save_web_replay_gain_prefs(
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

pub(super) fn load_web_session() -> Option<PersistedWebSession> {
    #[cfg(feature = "web")]
    {
        let window = web_sys::window()?;
        if let Some(raw) = window
            .session_storage()
            .ok()
            .flatten()
            .and_then(|s| s.get_item(WEB_PLAYER_SESSION_STORAGE_KEY).ok().flatten())
        {
            if let Ok(sess) = serde_json::from_str::<PersistedWebSession>(&raw) {
                return Some(sess);
            }
        }
        // Fallback to localStorage so iOS standalone PWAs keep the queue & position
        // across OS WebContent jettisons (where sessionStorage is wiped). Force
        // `was_playing = false` on fallback restore so opening a new desktop tab
        // never auto-blasts audio.
        let raw = window
            .local_storage()
            .ok()
            .flatten()
            .and_then(|s| {
                s.get_item(WEB_PLAYER_SESSION_FALLBACK_STORAGE_KEY)
                    .ok()
                    .flatten()
            })?;
        let mut sess = serde_json::from_str::<PersistedWebSession>(&raw).ok()?;
        sess.was_playing = false;
        Some(sess)
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

#[cfg(feature = "web")]
pub(super) fn save_web_session(
    mut session: Option<PersistedWebSession>,
    active_play: Option<ActiveDiscoveryPlay>,
) {
    if let Some(s) = &mut session {
        let song = s.queue_index.and_then(|i| s.queue.get(i)).map(|t| t.id.as_str());
        s.active_play = active_play.filter(|play| {
            play.matches_song(song) && play.expected_user_id == s.user_id
        });
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    let session_store = window.session_storage().ok().flatten();
    let local_store = window.local_storage().ok().flatten();
    match session.as_ref() {
        Some(sess) => {
            if let Ok(json) = serde_json::to_string(sess) {
                if let Some(s) = session_store {
                    let _ = s.set_item(WEB_PLAYER_SESSION_STORAGE_KEY, &json);
                }
                if let Some(l) = local_store {
                    let _ = l.set_item(WEB_PLAYER_SESSION_FALLBACK_STORAGE_KEY, &json);
                }
            }
        }
        None => {
            if let Some(s) = session_store {
                let _ = s.remove_item(WEB_PLAYER_SESSION_STORAGE_KEY);
            }
            if let Some(l) = local_store {
                let _ = l.remove_item(WEB_PLAYER_SESSION_FALLBACK_STORAGE_KEY);
            }
        }
    }
}

/// Clears the persisted web playback session from both `sessionStorage` and the
/// `localStorage` PWA fallback so another user signing into the same browser
/// never inherits the previous user's queue.
pub fn clear_persisted_web_session() {
    #[cfg(feature = "web")]
    {
        if let Some(window) = web_sys::window() {
            if let Some(storage) = window.session_storage().ok().flatten() {
                let _ = storage.remove_item(WEB_PLAYER_SESSION_STORAGE_KEY);
            }
            if let Some(storage) = window.local_storage().ok().flatten() {
                let _ = storage.remove_item(WEB_PLAYER_SESSION_FALLBACK_STORAGE_KEY);
            }
        }
    }
}

/// Persists the current player session with `was_playing = false` (used when handing off
/// playback to another Soulbeet Connect device so reloading will not duplicate local audio).
pub fn persist_web_session_paused(
    player: PlayerContext,
    user_id: Option<&str>,
    active_play: Option<ActiveDiscoveryPlay>,
) {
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
        save_web_session(built, active_play);
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = (player, user_id, active_play);
    }
}
