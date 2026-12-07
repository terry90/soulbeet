//! Browser Media Session API integration (`navigator.mediaSession`) for the Web player.
//!
//! Reports track metadata (title, artist, album, multi-size same-origin cover artwork),
//! playback state, position state, and lock-screen / CarPlay / headset transport handlers
//! so mobile lock screens (including iOS Safari / Home Screen PWAs), car infotainment
//! systems, and desktop OS media hubs display and control Soulbeet playback.
//!
//! # Platform-Specific Design Notes
//! - Uses `js_sys::Reflect` instead of `web-sys`'s `#[cfg(web_sys_unstable_apis)]`
//!   MediaSession bindings so WASM builds require no extra `RUSTFLAGS` and degrade cleanly
//!   on browsers without `navigator.mediaSession`.
//! - Registers `play`, `pause`, `previoustrack`, `nexttrack`, `seekto`, and `stop`, and
//!   intentionally omits `seekbackward` / `seekforward`: on iOS Safari Lock Screen and
//!   CarPlay, registering seek-step handlers causes WebKit to replace Previous/Next Track
//!   buttons with 10s/15s podcast skip buttons.
//! - Resolves cover art to absolute same-origin HTTP(S) URLs and omits `MediaImage.type`
//!   (since `/api/cover-art/{id}` serves JPEG, PNG, WebP, GIF, or AVIF depending on the
//!   underlying file, and iOS WebKit rejects `blob:` URLs or mismatched MIME hints).
//! - Gates live `<audio>` `duration`/`currentTime` reads on `metadata_ready_gen == load_gen`
//!   so asynchronous `audio.src` switches never leak the previous track's duration or
//!   timestamp onto the new track's lock-screen scrubber.
//! - Clears all action handlers and metadata in `Drop` before freeing WASM closures so
//!   sign-out / unmount never leaks callbacks or leaves stale lock-screen widgets.

use ui::{web_cover_art_url, PlaybackStatus, PlayerCommand, PlayerState, PlayerTrack};

/// Standard square cover-art sizes exposed to OS media surfaces (clamped to `64..=1024`
/// by `/api/cover-art/{id}?size=...`; `256` also hits the browser's warm UI cache).
const ARTWORK_SIZES: [u32; 4] = [96, 192, 256, 512];

/// W3C Media Session `MediaSessionPlaybackState` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebMediaPlaybackState {
    None,
    Paused,
    Playing,
}

impl WebMediaPlaybackState {
    pub(crate) fn as_js_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Paused => "paused",
            Self::Playing => "playing",
        }
    }
}

/// Single `MediaImage` entry in `MediaMetadata.artwork`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MediaArtworkEntry {
    pub src: String,
    pub sizes: Option<String>,
}

/// Platform-neutral snapshot of `MediaMetadata`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WebMediaMetadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Vec<MediaArtworkEntry>,
}

/// Sanitized `MediaPositionState` guaranteed to satisfy W3C finite/range invariants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WebMediaPositionState {
    pub duration: f64,
    pub position: f64,
    pub playback_rate: f64,
}

/// Which Media Session action handlers should currently be enabled (`Some(cb)` vs `null`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MediaSessionActions {
    pub play: bool,
    pub pause: bool,
    pub previoustrack: bool,
    pub nexttrack: bool,
    pub seekto: bool,
    pub stop: bool,
}

/// Full declarative Media Session state derived from [`PlayerState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MediaSessionSnapshot {
    pub metadata: Option<WebMediaMetadata>,
    pub playback_state: WebMediaPlaybackState,
    pub actions: MediaSessionActions,
}

/// Incoming Media Session action dispatched by the browser / OS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MediaSessionActionKind {
    Play,
    Pause,
    PreviousTrack,
    NextTrack,
    SeekTo(f64),
    Stop,
}

/// Position-state mutation planned by [`MediaSessionTracker`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PositionSyncOp {
    Noop,
    Clear,
    Set(WebMediaPositionState),
}

/// Minimal JS diff produced by [`MediaSessionTracker::plan_sync`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MediaSessionSyncPlan {
    pub metadata: Option<Option<WebMediaMetadata>>,
    pub playback_state: Option<WebMediaPlaybackState>,
    pub actions: Option<(MediaSessionActions, MediaSessionActions)>,
    pub position_op: PositionSyncOp,
}

/// Pure, browser-independent state machine tracking what has been pushed to
/// `navigator.mediaSession` so we only update changed fields and never leak stale `<audio>`
/// properties across asynchronous track transitions.
#[derive(Debug, Default)]
pub(crate) struct MediaSessionTracker {
    last_metadata: Option<WebMediaMetadata>,
    last_track_id: Option<String>,
    last_load_gen: u64,
    last_seek_rev: u64,
    pushed_while_playing: bool,
    last_playback_state: Option<WebMediaPlaybackState>,
    last_actions: MediaSessionActions,
    position_pushed: bool,
    metadata_ready_gen: Option<u64>,
}

impl MediaSessionTracker {
    /// Returns `true` only when `<audio>` has decoded metadata for the active track's current
    /// `load_gen`, preventing stale `duration`/`currentTime` from leaking after `audio.set_src`.
    pub(crate) fn is_audio_current(
        &self,
        current_track_id: Option<&str>,
        loaded_track_id: Option<&str>,
        cur_load_gen: u64,
        audio_ready_state: u16,
    ) -> bool {
        audio_ready_state >= 1
            && current_track_id.is_some()
            && loaded_track_id == current_track_id
            && self.metadata_ready_gen == Some(cur_load_gen)
    }

    /// Marks `cur_load_gen` as having live decoded metadata on `<audio>` (called only on
    /// `loadedmetadata` and `playing` once `audio.ready_state() >= 1`).
    pub(crate) fn mark_audio_metadata_ready(&mut self, cur_load_gen: u64, audio_ready_state: u16) {
        if audio_ready_state >= 1 {
            self.metadata_ready_gen = Some(cur_load_gen);
        }
    }

    /// Computes the minimal set of JS updates needed to reconcile `navigator.mediaSession`
    /// with `snapshot` and current timeline state.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn plan_sync(
        &mut self,
        snapshot: MediaSessionSnapshot,
        current_track_id: Option<&str>,
        cur_load_gen: u64,
        cur_seek_rev: u64,
        audio_is_current: bool,
        audio_duration: f64,
        audio_current_time: f64,
        audio_playback_rate: f64,
        pending_seek_secs: Option<f64>,
        fallback_duration_secs: f64,
        fallback_position_secs: f64,
    ) -> MediaSessionSyncPlan {
        let was_position_pushed = self.position_pushed;

        let metadata_changed = self.last_metadata != snapshot.metadata;
        let track_changed = self.last_track_id.as_deref() != current_track_id;
        let load_gen_changed = self.last_load_gen != cur_load_gen;
        let seek_changed = self.last_seek_rev != cur_seek_rev;
        let timeline_reset = metadata_changed || track_changed || load_gen_changed;

        self.last_track_id = current_track_id.map(str::to_string);
        self.last_load_gen = cur_load_gen;
        self.last_seek_rev = cur_seek_rev;

        if timeline_reset {
            // Keep `pushed_while_playing = false` until the DOM `playing` event confirms
            // active playback so iOS WebKit's Now Playing center never misses metadata set
            // during `Loading` or `Paused` restore.
            self.pushed_while_playing = false;
            self.position_pushed = false;
        }

        let metadata = if metadata_changed {
            self.last_metadata = snapshot.metadata.clone();
            Some(snapshot.metadata.clone())
        } else {
            None
        };

        let state_changed = self.last_playback_state != Some(snapshot.playback_state);
        let playback_state = if state_changed {
            self.last_playback_state = Some(snapshot.playback_state);
            Some(snapshot.playback_state)
        } else {
            None
        };

        let prev_actions = self.last_actions;
        let actions = if prev_actions != snapshot.actions {
            self.last_actions = snapshot.actions;
            Some((prev_actions, snapshot.actions))
        } else {
            None
        };

        let should_clear_pos = snapshot.metadata.is_none()
            || snapshot.playback_state == WebMediaPlaybackState::None;

        let position_op = if should_clear_pos {
            self.position_pushed = false;
            if was_position_pushed || metadata_changed || state_changed {
                PositionSyncOp::Clear
            } else {
                PositionSyncOp::Noop
            }
        } else if timeline_reset || state_changed || seek_changed || !was_position_pushed {
            match resolve_position_state(
                audio_is_current,
                audio_duration,
                audio_current_time,
                audio_playback_rate,
                pending_seek_secs,
                fallback_duration_secs,
                fallback_position_secs,
            ) {
                Some(pos) => {
                    self.position_pushed = true;
                    PositionSyncOp::Set(pos)
                }
                None => {
                    self.position_pushed = false;
                    if was_position_pushed {
                        PositionSyncOp::Clear
                    } else {
                        PositionSyncOp::Noop
                    }
                }
            }
        } else {
            PositionSyncOp::Noop
        };

        MediaSessionSyncPlan {
            metadata,
            playback_state,
            actions,
            position_op,
        }
    }

    /// Updates tracker state when `<audio>` fires `playing`.
    ///
    /// Returns `(metadata_to_repush, playback_state_to_push)`. Re-pushes metadata once per
    /// track/load when playback actually begins (or if the browser cleared `mediaSession.metadata`).
    pub(crate) fn on_audio_playing(
        &mut self,
        cur_load_gen: u64,
        audio_ready_state: u16,
        js_metadata_missing: bool,
    ) -> (Option<WebMediaMetadata>, Option<WebMediaPlaybackState>) {
        self.mark_audio_metadata_ready(cur_load_gen, audio_ready_state);
        let repush_meta = self
            .last_metadata
            .as_ref()
            .filter(|_| !self.pushed_while_playing || js_metadata_missing)
            .cloned();
        if self.last_metadata.is_some() {
            self.pushed_while_playing = true;
        }
        let pb = if self.last_playback_state != Some(WebMediaPlaybackState::Playing) {
            self.last_playback_state = Some(WebMediaPlaybackState::Playing);
            Some(WebMediaPlaybackState::Playing)
        } else {
            None
        };
        (repush_meta, pb)
    }

    /// Updates tracker state when `<audio>` fires `pause`.
    pub(crate) fn on_audio_pause(&mut self) -> Option<WebMediaPlaybackState> {
        if self.last_playback_state != Some(WebMediaPlaybackState::Paused) {
            self.last_playback_state = Some(WebMediaPlaybackState::Paused);
            Some(WebMediaPlaybackState::Paused)
        } else {
            None
        }
    }

    /// Records the outcome of a direct position-state update from `<audio>` events or `seekto`.
    pub(crate) fn on_position_update(
        &mut self,
        pos: Option<WebMediaPositionState>,
    ) -> PositionSyncOp {
        match pos {
            Some(p) => {
                self.position_pushed = true;
                PositionSyncOp::Set(p)
            }
            None => {
                if self.position_pushed {
                    self.position_pushed = false;
                    PositionSyncOp::Clear
                } else {
                    PositionSyncOp::Noop
                }
            }
        }
    }
}

fn has_http_scheme(url: &str) -> bool {
    (url.len() >= 7 && url[..7].eq_ignore_ascii_case("http://"))
        || (url.len() >= 8 && url[..8].eq_ignore_ascii_case("https://"))
}

/// Resolves a track artwork URL to an absolute HTTP(S) URL suitable for `MediaMetadata.artwork`.
///
/// Rejects `blob:`, `data:`, `javascript:`, and protocol-relative `//` URLs because iOS
/// WebKit's Now Playing daemon cannot fetch `blob:` URLs reliably and rejects malformed schemes.
pub(crate) fn resolve_artwork_url(raw_url: &str, origin: Option<&str>) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if has_http_scheme(trimmed) {
        return Some(trimmed.to_string());
    }
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        if let Some(orig) = origin.map(str::trim).filter(|o| has_http_scheme(o)) {
            return Some(format!("{}{trimmed}", orig.trim_end_matches('/')));
        }
        return Some(trimmed.to_string());
    }
    None
}

/// Builds the artwork array for a [`PlayerTrack`].
///
/// When the track uses Soulbeet's authenticated `/api/cover-art/{id}` proxy, emits multiple
/// square sizes so iOS Dynamic Island, CarPlay, and Lock Screen can pick the sharpest fit.
/// Otherwise resolves `cover_art_url` as a single entry.
pub(crate) fn build_artwork_entries(
    track: &PlayerTrack,
    origin: Option<&str>,
) -> Vec<MediaArtworkEntry> {
    let Some(raw_url) = track.cover_art_url.as_deref().map(str::trim) else {
        return Vec::new();
    };
    if raw_url.is_empty() {
        return Vec::new();
    }

    if raw_url.starts_with("/api/cover-art/") {
        if let Some(cid) = track
            .cover_art_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return ARTWORK_SIZES
                .into_iter()
                .filter_map(|size| {
                    let path = web_cover_art_url(cid, size);
                    let src = resolve_artwork_url(&path, origin)?;
                    Some(MediaArtworkEntry {
                        src,
                        sizes: Some(format!("{size}x{size}")),
                    })
                })
                .collect();
        }
        // Handle restored tracks where `cover_art_id` was omitted but `cover_art_url` already
        // points to `/api/cover-art/{encoded_id}?size=...`.
        let base_path = raw_url.split('?').next().unwrap_or("");
        if base_path.len() > "/api/cover-art/".len() {
            return ARTWORK_SIZES
                .into_iter()
                .filter_map(|size| {
                    let path = format!("{base_path}?size={size}");
                    let src = resolve_artwork_url(&path, origin)?;
                    Some(MediaArtworkEntry {
                        src,
                        sizes: Some(format!("{size}x{size}")),
                    })
                })
                .collect();
        }
    }

    resolve_artwork_url(raw_url, origin)
        .map(|src| vec![MediaArtworkEntry { src, sizes: None }])
        .unwrap_or_default()
}

/// Builds [`WebMediaMetadata`] from a [`PlayerTrack`].
pub(crate) fn build_media_metadata(
    track: &PlayerTrack,
    origin: Option<&str>,
) -> WebMediaMetadata {
    WebMediaMetadata {
        title: track.title.trim().to_string(),
        artist: track.artist.trim().to_string(),
        album: track
            .album
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
        artwork: build_artwork_entries(track, origin),
    }
}

/// Returns `true` when Previous Track should be enabled (restarts current track or steps back).
pub(crate) fn can_skip_previous(state: &PlayerState) -> bool {
    state.current_track.is_some() && !state.queue.is_empty()
}

/// Derives the complete [`MediaSessionSnapshot`] for the current [`PlayerState`].
///
/// While `remote_controlled` is `true` (Soulbeet Connect controlling another device while local
/// `<audio>` is silent), clears local Media Session state so the tab does not present stale
/// lock-screen controls.
pub(crate) fn build_media_session_snapshot(
    state: &PlayerState,
    remote_controlled: bool,
    origin: Option<&str>,
) -> MediaSessionSnapshot {
    if remote_controlled {
        return MediaSessionSnapshot {
            metadata: None,
            playback_state: WebMediaPlaybackState::None,
            actions: MediaSessionActions::default(),
        };
    }

    let Some(track) = state.current_track.as_ref() else {
        return MediaSessionSnapshot {
            metadata: None,
            playback_state: WebMediaPlaybackState::None,
            actions: MediaSessionActions::default(),
        };
    };

    let playback_state = match state.status {
        PlaybackStatus::Playing | PlaybackStatus::Loading | PlaybackStatus::Buffering => {
            WebMediaPlaybackState::Playing
        }
        PlaybackStatus::Paused => WebMediaPlaybackState::Paused,
        PlaybackStatus::Idle | PlaybackStatus::Error(_) => WebMediaPlaybackState::None,
    };

    let timeline_active = !matches!(state.status, PlaybackStatus::Idle | PlaybackStatus::Error(_));

    MediaSessionSnapshot {
        metadata: Some(build_media_metadata(track, origin)),
        playback_state,
        actions: MediaSessionActions {
            play: true,
            pause: timeline_active,
            previoustrack: can_skip_previous(state),
            nexttrack: state.has_next_track(),
            seekto: timeline_active,
            stop: timeline_active,
        },
    }
}

/// Validates and clamps a `MediaPositionState` payload so `setPositionState` never throws
/// `TypeError` on `NaN`, `Infinity`, non-positive `playbackRate`, or out-of-range `position`.
pub(crate) fn sanitize_position_state(
    duration: f64,
    position: f64,
    playback_rate: f64,
) -> Option<WebMediaPositionState> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let rate = if playback_rate.is_finite() && playback_rate > 0.0 {
        playback_rate
    } else {
        1.0
    };
    let pos = if position.is_finite() {
        position.clamp(0.0, duration)
    } else {
        0.0
    };
    Some(WebMediaPositionState {
        duration,
        position: pos,
        playback_rate: rate,
    })
}

/// Resolves the best available position state from live `<audio>` properties (only when
/// `audio_is_current` confirms decoded metadata for the active track), deferred seek state,
/// and reactive player signals.
pub(crate) fn resolve_position_state(
    audio_is_current: bool,
    audio_duration: f64,
    audio_current_time: f64,
    audio_playback_rate: f64,
    pending_seek_secs: Option<f64>,
    fallback_duration_secs: f64,
    fallback_position_secs: f64,
) -> Option<WebMediaPositionState> {
    let duration = if audio_is_current && audio_duration.is_finite() && audio_duration > 0.0 {
        audio_duration
    } else if fallback_duration_secs.is_finite() && fallback_duration_secs > 0.0 {
        fallback_duration_secs
    } else {
        return None;
    };

    let position = if let Some(pending) = pending_seek_secs.filter(|s| s.is_finite() && *s >= 0.0) {
        pending
    } else if audio_is_current && audio_current_time.is_finite() && audio_current_time >= 0.0 {
        audio_current_time
    } else if fallback_position_secs.is_finite() && fallback_position_secs >= 0.0 {
        fallback_position_secs
    } else {
        0.0
    };

    sanitize_position_state(duration, position, audio_playback_rate)
}

/// Maps an incoming OS Media Session action into an idempotent [`PlayerCommand`].
///
/// Crucially, `Play` never pauses an already active track, `Pause` never resumes a paused
/// track, and `Stop` pauses without destroying the user's queue.
pub(crate) fn command_for_media_action(
    action: MediaSessionActionKind,
    state: &PlayerState,
    remote_controlled: bool,
) -> Option<PlayerCommand> {
    if remote_controlled {
        return None;
    }
    match action {
        MediaSessionActionKind::Play => {
            if !state.status.is_active()
                && (state.current_track.is_some() || !state.queue.is_empty())
            {
                Some(PlayerCommand::TogglePlayPause)
            } else {
                None
            }
        }
        MediaSessionActionKind::Pause | MediaSessionActionKind::Stop => {
            if state.status.is_active() {
                Some(PlayerCommand::TogglePlayPause)
            } else {
                None
            }
        }
        MediaSessionActionKind::PreviousTrack => {
            can_skip_previous(state).then_some(PlayerCommand::Previous)
        }
        MediaSessionActionKind::NextTrack => state.has_next_track().then_some(PlayerCommand::Next),
        MediaSessionActionKind::SeekTo(secs) => {
            if state.current_track.is_some()
                && !matches!(state.status, PlaybackStatus::Idle | PlaybackStatus::Error(_))
                && secs.is_finite()
                && secs >= 0.0
            {
                Some(PlayerCommand::Seek(secs))
            } else {
                None
            }
        }
    }
}

#[cfg(feature = "web")]
mod browser {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use dioxus::prelude::*;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};

    use super::*;

    const ALL_MANAGED_ACTIONS: [&str; 6] = [
        "play",
        "pause",
        "previoustrack",
        "nexttrack",
        "seekto",
        "stop",
    ];

    type ActionClosure = Closure<dyn FnMut(JsValue)>;
    type AudioListener = (&'static str, Closure<dyn FnMut(web_sys::Event)>);

    struct ActionClosures {
        play: ActionClosure,
        pause: ActionClosure,
        previoustrack: ActionClosure,
        nexttrack: ActionClosure,
        seekto: ActionClosure,
        stop: ActionClosure,
    }

    /// Managed browser `navigator.mediaSession` bridge with deterministic `Drop` cleanup.
    pub(crate) struct MediaSessionController {
        media_session: js_sys::Object,
        audio: web_sys::HtmlAudioElement,
        load_gen: Rc<Cell<u64>>,
        loaded_track_id: Rc<RefCell<Option<String>>>,
        pending_seek_secs: Rc<Cell<Option<f64>>>,
        origin: Option<String>,
        tracker: Rc<RefCell<MediaSessionTracker>>,
        action_closures: ActionClosures,
        audio_listeners: Vec<AudioListener>,
    }

    impl Drop for MediaSessionController {
        fn drop(&mut self) {
            for (event_name, cb) in &self.audio_listeners {
                let _ = self
                    .audio
                    .remove_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref());
            }
            for action in ALL_MANAGED_ACTIONS {
                set_js_action_handler(&self.media_session, action, None);
            }
            set_js_position_state(&self.media_session, None);
            set_js_metadata(&self.media_session, None);
            set_js_playback_state(&self.media_session, WebMediaPlaybackState::None);
        }
    }

    impl MediaSessionController {
        /// Returns the cached document origin (`https://host`) for absolute artwork URLs.
        pub(crate) fn origin(&self) -> Option<&str> {
            self.origin.as_deref()
        }

        /// Installs Media Session action handlers and `<audio>` timeline listeners.
        ///
        /// Returns `None` if the browser does not expose `navigator.mediaSession`.
        #[allow(clippy::too_many_arguments)]
        pub(crate) fn install(
            audio: web_sys::HtmlAudioElement,
            load_gen: Rc<Cell<u64>>,
            loaded_track_id: Rc<RefCell<Option<String>>>,
            pending_seek_secs: Rc<Cell<Option<f64>>>,
            player_state: Signal<PlayerState>,
            position_secs: Signal<f64>,
            duration_secs: Signal<f64>,
            controlled_device_id: Signal<Option<String>>,
            dispatcher: Callback<PlayerCommand>,
        ) -> Option<Self> {
            let media_session = get_media_session()?;
            let origin = web_sys::window().and_then(|w| w.location().origin().ok());
            let runtime = dioxus::core::Runtime::current();
            let scope_id = dioxus::core::current_scope_id();
            let tracker = Rc::new(RefCell::new(MediaSessionTracker::default()));

            let make_simple_action = |kind: MediaSessionActionKind| -> ActionClosure {
                let rt = Rc::clone(&runtime);
                Closure::<dyn FnMut(JsValue)>::new(move |_| {
                    rt.in_scope(scope_id, || {
                        let cmd = command_for_media_action(
                            kind,
                            &player_state.peek(),
                            controlled_device_id.peek().is_some(),
                        );
                        if let Some(cmd) = cmd {
                            dispatcher.call(cmd);
                        }
                    });
                })
            };

            let seekto = {
                let rt = Rc::clone(&runtime);
                let ms_ref = media_session.clone();
                let audio_ref = audio.clone();
                let gen_ref = Rc::clone(&load_gen);
                let loaded_ref = Rc::clone(&loaded_track_id);
                let pending_ref = Rc::clone(&pending_seek_secs);
                let tracker_ref = Rc::clone(&tracker);
                Closure::<dyn FnMut(JsValue)>::new(move |details: JsValue| {
                    let Some(seek_time) = extract_seek_time(&details) else {
                        return;
                    };
                    rt.in_scope(scope_id, || {
                        let remote = controlled_device_id.peek().is_some();
                        let cmd = command_for_media_action(
                            MediaSessionActionKind::SeekTo(seek_time),
                            &player_state.peek(),
                            remote,
                        );
                        if let Some(cmd) = cmd {
                            dispatcher.call(cmd);
                            let (track_id, timeline_active) = {
                                let st = player_state.peek();
                                (
                                    st.current_track.as_ref().map(|t| t.id.clone()),
                                    !matches!(
                                        st.status,
                                        PlaybackStatus::Idle | PlaybackStatus::Error(_)
                                    ),
                                )
                            };
                            if timeline_active {
                                push_position_from_audio(
                                    &ms_ref,
                                    &audio_ref,
                                    &gen_ref,
                                    &loaded_ref,
                                    &pending_ref,
                                    &tracker_ref,
                                    track_id.as_deref(),
                                    *duration_secs.peek(),
                                    *position_secs.peek(),
                                );
                            }
                        }
                    });
                })
            };

            let action_closures = ActionClosures {
                play: make_simple_action(MediaSessionActionKind::Play),
                pause: make_simple_action(MediaSessionActionKind::Pause),
                previoustrack: make_simple_action(MediaSessionActionKind::PreviousTrack),
                nexttrack: make_simple_action(MediaSessionActionKind::NextTrack),
                seekto,
                stop: make_simple_action(MediaSessionActionKind::Stop),
            };

            let mut audio_listeners: Vec<AudioListener> = Vec::new();

            // `playing`: mark decoded metadata current, ensure iOS WebKit has active metadata
            // and playing state once audio truly begins, and refresh the lock-screen scrubber.
            {
                let ms_ref = media_session.clone();
                let audio_ref = audio.clone();
                let gen_ref = Rc::clone(&load_gen);
                let loaded_ref = Rc::clone(&loaded_track_id);
                let pending_ref = Rc::clone(&pending_seek_secs);
                let tracker_ref = Rc::clone(&tracker);
                let rt = Rc::clone(&runtime);
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    let loaded_id = loaded_ref.borrow().clone();
                    let Some(loaded_id) = loaded_id else {
                        return;
                    };
                    rt.in_scope(scope_id, || {
                        if controlled_device_id.peek().is_some() {
                            return;
                        }
                        let current_id = {
                            let st = player_state.peek();
                            if matches!(st.status, PlaybackStatus::Idle | PlaybackStatus::Error(_))
                            {
                                return;
                            }
                            st.current_track.as_ref().map(|t| t.id.clone())
                        };
                        if current_id.as_deref() != Some(loaded_id.as_str()) {
                            return;
                        }
                        let js_meta_missing = is_js_metadata_missing(&ms_ref);
                        let (repush_meta, pb_update) = tracker_ref.borrow_mut().on_audio_playing(
                            gen_ref.get(),
                            audio_ref.ready_state(),
                            js_meta_missing,
                        );
                        if let Some(meta) = repush_meta {
                            set_js_metadata(&ms_ref, Some(&meta));
                        }
                        if let Some(pb) = pb_update {
                            set_js_playback_state(&ms_ref, pb);
                        }
                        push_position_from_audio(
                            &ms_ref,
                            &audio_ref,
                            &gen_ref,
                            &loaded_ref,
                            &pending_ref,
                            &tracker_ref,
                            current_id.as_deref(),
                            *duration_secs.peek(),
                            *position_secs.peek(),
                        );
                    });
                });
                let _ =
                    audio.add_event_listener_with_callback("playing", cb.as_ref().unchecked_ref());
                audio_listeners.push(("playing", cb));
            }

            // `pause`: freeze lock-screen scrubber at exact pause timestamp (handles OS /
            // AirPods / phone-call interruptions as well as UI pauses). Does NOT mark
            // `metadata_ready_gen` so an immediate `pause()` right after `set_src()` never
            // mistakes the previous track's audio properties for the new track.
            {
                let ms_ref = media_session.clone();
                let audio_ref = audio.clone();
                let gen_ref = Rc::clone(&load_gen);
                let loaded_ref = Rc::clone(&loaded_track_id);
                let pending_ref = Rc::clone(&pending_seek_secs);
                let tracker_ref = Rc::clone(&tracker);
                let rt = Rc::clone(&runtime);
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    let loaded_id = loaded_ref.borrow().clone();
                    if loaded_id.is_none() || audio_ref.ended() {
                        return;
                    }
                    rt.in_scope(scope_id, || {
                        if controlled_device_id.peek().is_some() {
                            return;
                        }
                        let current_id = {
                            let st = player_state.peek();
                            if matches!(st.status, PlaybackStatus::Idle | PlaybackStatus::Error(_))
                            {
                                return;
                            }
                            st.current_track.as_ref().map(|t| t.id.clone())
                        };
                        if current_id.is_none() {
                            return;
                        }
                        let pb_update = tracker_ref.borrow_mut().on_audio_pause();
                        if let Some(pb) = pb_update {
                            set_js_playback_state(&ms_ref, pb);
                        }
                        push_position_from_audio(
                            &ms_ref,
                            &audio_ref,
                            &gen_ref,
                            &loaded_ref,
                            &pending_ref,
                            &tracker_ref,
                            current_id.as_deref(),
                            *duration_secs.peek(),
                            *position_secs.peek(),
                        );
                    });
                });
                let _ =
                    audio.add_event_listener_with_callback("pause", cb.as_ref().unchecked_ref());
                audio_listeners.push(("pause", cb));
            }

            // `loadedmetadata`: marks decoded metadata current for `load_gen` and refreshes
            // `setPositionState` with the exact decoded duration.
            {
                let ms_ref = media_session.clone();
                let audio_ref = audio.clone();
                let gen_ref = Rc::clone(&load_gen);
                let loaded_ref = Rc::clone(&loaded_track_id);
                let pending_ref = Rc::clone(&pending_seek_secs);
                let tracker_ref = Rc::clone(&tracker);
                let rt = Rc::clone(&runtime);
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    let loaded_id = loaded_ref.borrow().clone();
                    let Some(loaded_id) = loaded_id else {
                        return;
                    };
                    rt.in_scope(scope_id, || {
                        if controlled_device_id.peek().is_some() {
                            return;
                        }
                        let current_id = {
                            let st = player_state.peek();
                            if matches!(st.status, PlaybackStatus::Idle | PlaybackStatus::Error(_))
                            {
                                return;
                            }
                            st.current_track.as_ref().map(|t| t.id.clone())
                        };
                        if current_id.as_deref() != Some(loaded_id.as_str()) {
                            return;
                        }
                        tracker_ref
                            .borrow_mut()
                            .mark_audio_metadata_ready(gen_ref.get(), audio_ref.ready_state());
                        push_position_from_audio(
                            &ms_ref,
                            &audio_ref,
                            &gen_ref,
                            &loaded_ref,
                            &pending_ref,
                            &tracker_ref,
                            current_id.as_deref(),
                            *duration_secs.peek(),
                            *position_secs.peek(),
                        );
                    });
                });
                let _ = audio.add_event_listener_with_callback(
                    "loadedmetadata",
                    cb.as_ref().unchecked_ref(),
                );
                audio_listeners.push(("loadedmetadata", cb));
            }

            // Timeline events (`durationchange`, `seeked`, `ratechange`) keep `setPositionState`
            // accurate without spamming it on every `timeupdate` tick.
            for event_name in ["durationchange", "seeked", "ratechange"] {
                let ms_ref = media_session.clone();
                let audio_ref = audio.clone();
                let gen_ref = Rc::clone(&load_gen);
                let loaded_ref = Rc::clone(&loaded_track_id);
                let pending_ref = Rc::clone(&pending_seek_secs);
                let tracker_ref = Rc::clone(&tracker);
                let rt = Rc::clone(&runtime);
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    if loaded_ref.borrow().is_none() {
                        return;
                    }
                    rt.in_scope(scope_id, || {
                        if controlled_device_id.peek().is_some() {
                            return;
                        }
                        let current_id = {
                            let st = player_state.peek();
                            if matches!(st.status, PlaybackStatus::Idle | PlaybackStatus::Error(_))
                            {
                                return;
                            }
                            st.current_track.as_ref().map(|t| t.id.clone())
                        };
                        if current_id.is_none() {
                            return;
                        }
                        push_position_from_audio(
                            &ms_ref,
                            &audio_ref,
                            &gen_ref,
                            &loaded_ref,
                            &pending_ref,
                            &tracker_ref,
                            current_id.as_deref(),
                            *duration_secs.peek(),
                            *position_secs.peek(),
                        );
                    });
                });
                let _ = audio
                    .add_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref());
                audio_listeners.push((event_name, cb));
            }

            Some(Self {
                media_session,
                audio,
                load_gen,
                loaded_track_id,
                pending_seek_secs,
                origin,
                tracker,
                action_closures,
                audio_listeners,
            })
        }

        /// Reconciles `navigator.mediaSession` against a pre-built [`MediaSessionSnapshot`].
        ///
        /// Diffs metadata, playback state, action handlers, and position so unrelated updates
        /// (volume, mute, star, rating) never recreate `MediaMetadata` or flicker artwork.
        pub(crate) fn sync_snapshot(
            &self,
            snapshot: MediaSessionSnapshot,
            current_track_id: Option<&str>,
            cur_seek_rev: u64,
            fallback_position_secs: f64,
            fallback_duration_secs: f64,
        ) {
            let cur_load_gen = self.load_gen.get();
            let loaded_id = self.loaded_track_id.borrow().clone();
            let pending_seek = self.pending_seek_secs.get();
            let ready_state = self.audio.ready_state();
            let audio_dur = self.audio.duration();
            let audio_pos = self.audio.current_time();
            let audio_rate = self.audio.playback_rate();

            let plan = {
                let mut tr = self.tracker.borrow_mut();
                let audio_current = tr.is_audio_current(
                    current_track_id,
                    loaded_id.as_deref(),
                    cur_load_gen,
                    ready_state,
                );
                tr.plan_sync(
                    snapshot,
                    current_track_id,
                    cur_load_gen,
                    cur_seek_rev,
                    audio_current,
                    audio_dur,
                    audio_pos,
                    audio_rate,
                    pending_seek,
                    fallback_duration_secs,
                    fallback_position_secs,
                )
            };

            if let Some(meta) = plan.metadata {
                set_js_metadata(&self.media_session, meta.as_ref());
            }
            if let Some(pb_state) = plan.playback_state {
                set_js_playback_state(&self.media_session, pb_state);
            }
            if let Some((prev, next)) = plan.actions {
                self.apply_actions_diff(prev, next);
            }
            apply_position_op(&self.media_session, plan.position_op);
        }

        fn apply_actions_diff(&self, prev: MediaSessionActions, next: MediaSessionActions) {
            if prev.play != next.play {
                set_js_action_handler(
                    &self.media_session,
                    "play",
                    next.play.then(|| self.action_closures.play.as_ref().unchecked_ref()),
                );
            }
            if prev.pause != next.pause {
                set_js_action_handler(
                    &self.media_session,
                    "pause",
                    next.pause.then(|| self.action_closures.pause.as_ref().unchecked_ref()),
                );
            }
            if prev.previoustrack != next.previoustrack {
                set_js_action_handler(
                    &self.media_session,
                    "previoustrack",
                    next.previoustrack
                        .then(|| self.action_closures.previoustrack.as_ref().unchecked_ref()),
                );
            }
            if prev.nexttrack != next.nexttrack {
                set_js_action_handler(
                    &self.media_session,
                    "nexttrack",
                    next.nexttrack
                        .then(|| self.action_closures.nexttrack.as_ref().unchecked_ref()),
                );
            }
            if prev.seekto != next.seekto {
                set_js_action_handler(
                    &self.media_session,
                    "seekto",
                    next.seekto.then(|| self.action_closures.seekto.as_ref().unchecked_ref()),
                );
            }
            if prev.stop != next.stop {
                set_js_action_handler(
                    &self.media_session,
                    "stop",
                    next.stop.then(|| self.action_closures.stop.as_ref().unchecked_ref()),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_position_from_audio(
        ms: &js_sys::Object,
        audio: &web_sys::HtmlAudioElement,
        load_gen: &Cell<u64>,
        loaded_track_id: &RefCell<Option<String>>,
        pending_seek_secs: &Cell<Option<f64>>,
        tracker: &RefCell<MediaSessionTracker>,
        current_track_id: Option<&str>,
        fallback_duration_secs: f64,
        fallback_position_secs: f64,
    ) {
        let cur_load_gen = load_gen.get();
        let loaded_id = loaded_track_id.borrow().clone();
        let ready_state = audio.ready_state();
        let audio_dur = audio.duration();
        let audio_pos = audio.current_time();
        let audio_rate = audio.playback_rate();
        let pending = pending_seek_secs.get();

        let op = {
            let mut tr = tracker.borrow_mut();
            let audio_current = tr.is_audio_current(
                current_track_id,
                loaded_id.as_deref(),
                cur_load_gen,
                ready_state,
            );
            let pos = resolve_position_state(
                audio_current,
                audio_dur,
                audio_pos,
                audio_rate,
                pending,
                fallback_duration_secs,
                fallback_position_secs,
            );
            tr.on_position_update(pos)
        };
        apply_position_op(ms, op);
    }

    fn apply_position_op(ms: &js_sys::Object, op: PositionSyncOp) {
        match op {
            PositionSyncOp::Noop => {}
            PositionSyncOp::Clear => set_js_position_state(ms, None),
            PositionSyncOp::Set(pos) => set_js_position_state(ms, Some(&pos)),
        }
    }

    fn get_media_session() -> Option<js_sys::Object> {
        let window = web_sys::window()?;
        let navigator = window.navigator();
        let ms = js_sys::Reflect::get(&navigator, &JsValue::from_str("mediaSession")).ok()?;
        if ms.is_null() || ms.is_undefined() || !ms.is_object() {
            return None;
        }
        ms.dyn_into::<js_sys::Object>().ok()
    }

    fn is_js_metadata_missing(ms: &js_sys::Object) -> bool {
        match js_sys::Reflect::get(ms, &JsValue::from_str("metadata")) {
            Ok(val) => val.is_null() || val.is_undefined(),
            Err(_) => true,
        }
    }

    fn build_js_media_metadata(meta: &WebMediaMetadata) -> Option<JsValue> {
        let window = web_sys::window()?;
        let ctor = js_sys::Reflect::get(&window, &JsValue::from_str("MediaMetadata")).ok()?;
        let ctor_fn = ctor.dyn_into::<js_sys::Function>().ok()?;

        let init = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &init,
            &JsValue::from_str("title"),
            &JsValue::from_str(&meta.title),
        );
        let _ = js_sys::Reflect::set(
            &init,
            &JsValue::from_str("artist"),
            &JsValue::from_str(&meta.artist),
        );
        let _ = js_sys::Reflect::set(
            &init,
            &JsValue::from_str("album"),
            &JsValue::from_str(&meta.album),
        );

        let artwork = js_sys::Array::new();
        for entry in &meta.artwork {
            let item = js_sys::Object::new();
            let _ = js_sys::Reflect::set(
                &item,
                &JsValue::from_str("src"),
                &JsValue::from_str(&entry.src),
            );
            if let Some(ref sizes) = entry.sizes {
                let _ = js_sys::Reflect::set(
                    &item,
                    &JsValue::from_str("sizes"),
                    &JsValue::from_str(sizes),
                );
            }
            artwork.push(&item);
        }
        let _ = js_sys::Reflect::set(&init, &JsValue::from_str("artwork"), &artwork);

        let args = js_sys::Array::of1(&init);
        js_sys::Reflect::construct(&ctor_fn, &args).ok()
    }

    fn set_js_metadata(ms: &js_sys::Object, meta: Option<&WebMediaMetadata>) {
        let val = match meta {
            Some(m) => match build_js_media_metadata(m) {
                Some(v) => v,
                None => return,
            },
            None => JsValue::NULL,
        };
        let _ = js_sys::Reflect::set(ms, &JsValue::from_str("metadata"), &val);
    }

    fn set_js_playback_state(ms: &js_sys::Object, state: WebMediaPlaybackState) {
        let _ = js_sys::Reflect::set(
            ms,
            &JsValue::from_str("playbackState"),
            &JsValue::from_str(state.as_js_str()),
        );
    }

    fn set_js_action_handler(
        ms: &js_sys::Object,
        action: &str,
        handler: Option<&js_sys::Function>,
    ) {
        let Ok(func_val) = js_sys::Reflect::get(ms, &JsValue::from_str("setActionHandler")) else {
            return;
        };
        let Ok(func) = func_val.dyn_into::<js_sys::Function>() else {
            return;
        };
        let cb_val = match handler {
            Some(f) => JsValue::from(f),
            None => JsValue::NULL,
        };
        let _ = func.call2(ms, &JsValue::from_str(action), &cb_val);
    }

    fn set_js_position_state(ms: &js_sys::Object, pos: Option<&WebMediaPositionState>) {
        let Ok(func_val) = js_sys::Reflect::get(ms, &JsValue::from_str("setPositionState")) else {
            return;
        };
        let Ok(func) = func_val.dyn_into::<js_sys::Function>() else {
            return;
        };
        match pos {
            Some(p) => {
                let obj = js_sys::Object::new();
                let _ = js_sys::Reflect::set(
                    &obj,
                    &JsValue::from_str("duration"),
                    &JsValue::from_f64(p.duration),
                );
                let _ = js_sys::Reflect::set(
                    &obj,
                    &JsValue::from_str("playbackRate"),
                    &JsValue::from_f64(p.playback_rate),
                );
                let _ = js_sys::Reflect::set(
                    &obj,
                    &JsValue::from_str("position"),
                    &JsValue::from_f64(p.position),
                );
                let _ = func.call1(ms, &obj);
            }
            None => {
                let _ = func.call0(ms);
            }
        }
    }

    fn extract_seek_time(details: &JsValue) -> Option<f64> {
        if details.is_null() || details.is_undefined() || !details.is_object() {
            return None;
        }
        js_sys::Reflect::get(details, &JsValue::from_str("seekTime"))
            .ok()
            .and_then(|v| v.as_f64())
            .filter(|t| t.is_finite() && *t >= 0.0)
    }
}

#[cfg(feature = "web")]
pub(crate) use browser::MediaSessionController;

#[cfg(test)]
mod tests {
    use super::*;
    use ui::RepeatMode;

    fn sample_track(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.to_string(),
            title: format!("Track {id}"),
            artist: format!("Artist {id}"),
            album: Some(format!("Album {id}")),
            cover_art_url: Some(web_cover_art_url(&format!("al-{id}"), 256)),
            cover_art_id: Some(format!("al-{id}")),
            duration_secs: Some(210),
            ..Default::default()
        }
    }

    #[test]
    fn resolve_artwork_url_handles_relative_absolute_case_insensitive_and_rejects_unsafe_schemes() {
        assert_eq!(
            resolve_artwork_url("/api/cover-art/al-1?size=256", Some("https://music.example.com")),
            Some("https://music.example.com/api/cover-art/al-1?size=256".to_string())
        );
        assert_eq!(
            resolve_artwork_url("/api/cover-art/al-1?size=256", Some("http://192.168.1.10:3000/")),
            Some("http://192.168.1.10:3000/api/cover-art/al-1?size=256".to_string())
        );
        assert_eq!(
            resolve_artwork_url("/api/cover-art/al-1?size=256", Some("null")),
            Some("/api/cover-art/al-1?size=256".to_string())
        );
        assert_eq!(
            resolve_artwork_url("HTTPS://cdn.example.com/art.jpg", Some("https://music.example.com")),
            Some("HTTPS://cdn.example.com/art.jpg".to_string())
        );
        assert_eq!(resolve_artwork_url("", Some("https://music.example.com")), None);
        assert_eq!(
            resolve_artwork_url("blob:https://music.example.com/abc", Some("https://music.example.com")),
            None
        );
        assert_eq!(
            resolve_artwork_url("data:image/png;base64,AAAA", Some("https://music.example.com")),
            None
        );
        assert_eq!(
            resolve_artwork_url("//evil.example/art.png", Some("https://music.example.com")),
            None
        );
    }

    #[test]
    fn build_media_metadata_emits_multi_size_cover_art_and_handles_restored_tracks() {
        let mut track = sample_track("42");
        track.title = "  Digital Love  ".to_string();
        track.artist = "  Daft Punk ".to_string();
        track.album = Some(" Discovery ".to_string());

        let meta = build_media_metadata(&track, Some("https://soulbeet.local"));
        assert_eq!(meta.title, "Digital Love");
        assert_eq!(meta.artist, "Daft Punk");
        assert_eq!(meta.album, "Discovery");
        assert_eq!(meta.artwork.len(), 4);
        assert_eq!(
            meta.artwork[0],
            MediaArtworkEntry {
                src: "https://soulbeet.local/api/cover-art/al-42?size=96".to_string(),
                sizes: Some("96x96".to_string()),
            }
        );
        assert_eq!(
            meta.artwork[3],
            MediaArtworkEntry {
                src: "https://soulbeet.local/api/cover-art/al-42?size=512".to_string(),
                sizes: Some("512x512".to_string()),
            }
        );

        // Restored track with `/api/cover-art/{id}?size=256` and `cover_art_id: None` still
        // expands to all 4 standard square sizes.
        let mut restored = sample_track("99");
        restored.cover_art_id = None;
        restored.cover_art_url = Some("/api/cover-art/song-99?size=256".to_string());
        let meta_restored = build_media_metadata(&restored, Some("https://soulbeet.local"));
        assert_eq!(meta_restored.artwork.len(), 4);
        assert_eq!(
            meta_restored.artwork[3],
            MediaArtworkEntry {
                src: "https://soulbeet.local/api/cover-art/song-99?size=512".to_string(),
                sizes: Some("512x512".to_string()),
            }
        );
    }

    #[test]
    fn build_media_metadata_handles_external_or_missing_artwork() {
        let mut ext = sample_track("1");
        ext.cover_art_url = Some("https://img.example.com/cover.jpg".to_string());
        ext.cover_art_id = Some("ignored-for-external".to_string());
        let meta = build_media_metadata(&ext, Some("https://soulbeet.local"));
        assert_eq!(
            meta.artwork,
            vec![MediaArtworkEntry {
                src: "https://img.example.com/cover.jpg".to_string(),
                sizes: None,
            }]
        );

        let mut none = sample_track("2");
        none.cover_art_url = None;
        none.album = None;
        let meta_none = build_media_metadata(&none, Some("https://soulbeet.local"));
        assert_eq!(meta_none.album, "");
        assert!(meta_none.artwork.is_empty());
    }

    #[test]
    fn build_snapshot_maps_playback_states_error_actions_and_remote_suppression() {
        let mut state = PlayerState::default();
        let mut pos = 0.0;
        let mut dur = 0.0;

        let empty = build_media_session_snapshot(&state, false, Some("https://s.example"));
        assert_eq!(empty.metadata, None);
        assert_eq!(empty.playback_state, WebMediaPlaybackState::None);
        assert_eq!(empty.actions, MediaSessionActions::default());

        // Multi-track queue: Loading maps to Playing so iOS does not drop the audio session.
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![sample_track("1"), sample_track("2")],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        let loading = build_media_session_snapshot(&state, false, Some("https://s.example"));
        assert_eq!(loading.playback_state, WebMediaPlaybackState::Playing);
        assert_eq!(loading.playback_state.as_js_str(), "playing");
        assert!(loading.actions.play);
        assert!(loading.actions.pause);
        assert!(loading.actions.previoustrack);
        assert!(loading.actions.nexttrack);
        assert!(loading.actions.seekto);
        assert!(loading.actions.stop);

        // Paused on last track -> nexttrack disabled so tapping Next cannot stall iOS session.
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        state.status = PlaybackStatus::Paused;
        let paused_last = build_media_session_snapshot(&state, false, Some("https://s.example"));
        assert_eq!(paused_last.playback_state, WebMediaPlaybackState::Paused);
        assert_eq!(paused_last.playback_state.as_js_str(), "paused");
        assert!(paused_last.actions.previoustrack);
        assert!(!paused_last.actions.nexttrack);
        assert!(paused_last.actions.seekto);

        // Enabling RepeatMode::All re-enables nexttrack.
        state.repeat = RepeatMode::All;
        let repeat_all = build_media_session_snapshot(&state, false, Some("https://s.example"));
        assert!(repeat_all.actions.nexttrack);

        // Error maps playbackState to None and disables seekto/pause/stop while keeping play retry.
        state.status = PlaybackStatus::Error("network error".to_string());
        let errored = build_media_session_snapshot(&state, false, Some("https://s.example"));
        assert_eq!(errored.playback_state, WebMediaPlaybackState::None);
        assert!(errored.metadata.is_some());
        assert!(errored.actions.play);
        assert!(!errored.actions.seekto);
        assert!(!errored.actions.pause);
        assert!(!errored.actions.stop);

        // Remote-controlled (Soulbeet Connect) clears local Media Session completely.
        state.status = PlaybackStatus::Playing;
        let remote = build_media_session_snapshot(&state, true, Some("https://s.example"));
        assert_eq!(remote.metadata, None);
        assert_eq!(remote.playback_state, WebMediaPlaybackState::None);
        assert_eq!(remote.actions, MediaSessionActions::default());
    }

    #[test]
    fn sanitize_and_resolve_position_state_ignore_stale_audio_when_not_current() {
        assert_eq!(sanitize_position_state(f64::NAN, 10.0, 1.0), None);
        assert_eq!(sanitize_position_state(f64::INFINITY, 10.0, 1.0), None);
        assert_eq!(sanitize_position_state(0.0, 0.0, 1.0), None);
        assert_eq!(sanitize_position_state(-5.0, 0.0, 1.0), None);

        assert_eq!(
            sanitize_position_state(180.0, 250.0, 0.0),
            Some(WebMediaPositionState {
                duration: 180.0,
                position: 180.0,
                playback_rate: 1.0,
            })
        );
        assert_eq!(
            sanitize_position_state(180.0, -3.0, f64::NAN),
            Some(WebMediaPositionState {
                duration: 180.0,
                position: 0.0,
                playback_rate: 1.0,
            })
        );

        // Track switch before new `loadedmetadata`: `audio_is_current == false` MUST ignore
        // Track A's stale `duration = 240.0` and `currentTime = 120.0` and use Track B's fallbacks.
        assert_eq!(
            resolve_position_state(false, 240.0, 120.0, 1.0, None, 180.0, 0.0),
            Some(WebMediaPositionState {
                duration: 180.0,
                position: 0.0,
                playback_rate: 1.0,
            })
        );

        // Track switch to a track with unknown duration (`0.0`) returns `None` instead of leaking
        // Track A's `240.0` duration.
        assert_eq!(
            resolve_position_state(false, 240.0, 120.0, 1.0, None, 0.0, 0.0),
            None
        );

        // Once `audio_is_current == true`, live `<audio>` values win, while pending seek overrides.
        assert_eq!(
            resolve_position_state(true, 210.5, 45.0, 1.25, None, 210.0, 44.0),
            Some(WebMediaPositionState {
                duration: 210.5,
                position: 45.0,
                playback_rate: 1.25,
            })
        );
        assert_eq!(
            resolve_position_state(true, 210.5, 5.0, 1.25, Some(95.0), 210.0, 5.0),
            Some(WebMediaPositionState {
                duration: 210.5,
                position: 95.0,
                playback_rate: 1.25,
            })
        );
    }

    #[test]
    fn tracker_prevents_stale_position_leak_re_pushes_on_playing_and_handles_reloads() {
        let mut tracker = MediaSessionTracker::default();
        let mut state = PlayerState::default();
        let mut pos = 0.0;
        let mut dur = 0.0;

        // 1. Start Track 1 (status = Loading, load_gen = 1, audio not ready yet).
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![sample_track("1"), sample_track("2")],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        let snap1 = build_media_session_snapshot(&state, false, Some("https://s.example"));
        let audio_cur = tracker.is_audio_current(Some("1"), Some("1"), 1, 0);
        assert!(!audio_cur);
        let plan1 = tracker.plan_sync(snap1.clone(), Some("1"), 1, 0, audio_cur, f64::NAN, 0.0, 1.0, None, 210.0, 0.0);
        assert!(plan1.metadata.is_some());
        assert_eq!(plan1.playback_state, Some(WebMediaPlaybackState::Playing));
        assert_eq!(
            plan1.position_op,
            PositionSyncOp::Set(WebMediaPositionState {
                duration: 210.0,
                position: 0.0,
                playback_rate: 1.0,
            })
        );

        // 2. DOM `playing` fires for load_gen 1 -> re-pushes metadata once for iOS WebKit and
        // marks audio metadata ready.
        let (repush, pb) = tracker.on_audio_playing(1, 4, false);
        assert_eq!(repush, snap1.metadata);
        assert_eq!(pb, None); // already Playing
        assert!(tracker.is_audio_current(Some("1"), Some("1"), 1, 4));

        // 3. Pause then resume -> `playing` does NOT re-push metadata (no artwork flicker).
        assert_eq!(tracker.on_audio_pause(), Some(WebMediaPlaybackState::Paused));
        let (repush_again, pb_again) = tracker.on_audio_playing(1, 4, false);
        assert_eq!(repush_again, None);
        assert_eq!(pb_again, Some(WebMediaPlaybackState::Playing));

        // 4. Unrelated state update (volume drag) -> total no-op!
        state.status = PlaybackStatus::Playing;
        state.volume = 0.5;
        let snap1_vol = build_media_session_snapshot(&state, false, Some("https://s.example"));
        let plan_vol = tracker.plan_sync(snap1_vol, Some("1"), 1, 0, true, 210.0, 50.0, 1.0, None, 210.0, 50.0);
        assert_eq!(plan_vol.metadata, None);
        assert_eq!(plan_vol.playback_state, None);
        assert_eq!(plan_vol.actions, None);
        assert_eq!(plan_vol.position_op, PositionSyncOp::Noop);

        // 5. Discrete seek (`seek_rev` bumps to 1) updates position without touching metadata.
        let snap1_seek = build_media_session_snapshot(&state, false, Some("https://s.example"));
        let plan_seek = tracker.plan_sync(snap1_seek, Some("1"), 1, 1, true, 210.0, 90.0, 1.0, None, 210.0, 90.0);
        assert_eq!(plan_seek.metadata, None);
        assert_eq!(
            plan_seek.position_op,
            PositionSyncOp::Set(WebMediaPositionState {
                duration: 210.0,
                position: 90.0,
                playback_rate: 1.0,
            })
        );

        // 6. Switch to Track 2 (`load_gen = 2`, duration unknown `0.0`) while `<audio>` STILL
        // holds Track 1's `ready_state = 4, duration = 210.0, currentTime = 120.0`.
        // Must NOT treat audio as current AND must CLEAR stale position state!
        let mut track2_no_dur = sample_track("2");
        track2_no_dur.duration_secs = None;
        state.apply_local_command(&PlayerCommand::PlayTrack(track2_no_dur), &mut pos, &mut dur);
        let snap2 = build_media_session_snapshot(&state, false, Some("https://s.example"));
        let audio_cur_2 = tracker.is_audio_current(Some("2"), Some("2"), 2, 4);
        assert!(!audio_cur_2);
        let plan2 = tracker.plan_sync(snap2.clone(), Some("2"), 2, 1, audio_cur_2, 210.0, 120.0, 1.0, None, 0.0, 0.0);
        assert_eq!(plan2.metadata, Some(snap2.metadata.clone()));
        assert_eq!(plan2.position_op, PositionSyncOp::Clear);

        // 7. RepeatMode::One / identical-metadata reload (`load_gen` bumps 2 -> 3): resets
        // position to `0.0` without recreating identical `MediaMetadata`, and arms iOS `playing` re-push.
        tracker.mark_audio_metadata_ready(2, 4);
        assert_eq!(
            tracker.on_position_update(Some(WebMediaPositionState {
                duration: 180.0,
                position: 179.0,
                playback_rate: 1.0,
            })),
            PositionSyncOp::Set(WebMediaPositionState {
                duration: 180.0,
                position: 179.0,
                playback_rate: 1.0,
            })
        );
        let audio_cur_3 = tracker.is_audio_current(Some("2"), Some("2"), 3, 4);
        assert!(!audio_cur_3);
        let plan_reload = tracker.plan_sync(snap2.clone(), Some("2"), 3, 1, audio_cur_3, 180.0, 179.0, 1.0, None, 180.0, 0.0);
        assert_eq!(plan_reload.metadata, None);
        assert_eq!(
            plan_reload.position_op,
            PositionSyncOp::Set(WebMediaPositionState {
                duration: 180.0,
                position: 0.0,
                playback_rate: 1.0,
            })
        );
        let (repush_after_reload, _) = tracker.on_audio_playing(3, 4, false);
        assert_eq!(repush_after_reload, snap2.metadata);
    }

    #[test]
    fn command_for_media_action_is_idempotent_and_respects_error_and_remote_mode() {
        let mut state = PlayerState::default();
        let mut pos = 0.0;
        let mut dur = 0.0;
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![sample_track("1"), sample_track("2")],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Playing;

        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Play, &state, false),
            None
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Pause, &state, false),
            Some(PlayerCommand::TogglePlayPause)
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Stop, &state, false),
            Some(PlayerCommand::TogglePlayPause)
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::PreviousTrack, &state, false),
            Some(PlayerCommand::Previous)
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::NextTrack, &state, false),
            Some(PlayerCommand::Next)
        );

        state.status = PlaybackStatus::Paused;
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Pause, &state, false),
            None
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Stop, &state, false),
            None
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Play, &state, false),
            Some(PlayerCommand::TogglePlayPause)
        );

        // Error state allows Play retry, rejects SeekTo so position state cannot resurrect.
        state.status = PlaybackStatus::Error("failed".to_string());
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Play, &state, false),
            Some(PlayerCommand::TogglePlayPause)
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::SeekTo(12.0), &state, false),
            None
        );

        // SeekTo validates finite non-negative timestamps when active/paused.
        state.status = PlaybackStatus::Playing;
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::SeekTo(64.5), &state, false),
            Some(PlayerCommand::Seek(64.5))
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::SeekTo(-1.0), &state, false),
            None
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::SeekTo(f64::NAN), &state, false),
            None
        );

        // Remote-controlled mode ignores all local Media Session actions.
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::Pause, &state, true),
            None
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::PreviousTrack, &state, true),
            None
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::NextTrack, &state, true),
            None
        );
        assert_eq!(
            command_for_media_action(MediaSessionActionKind::SeekTo(10.0), &state, true),
            None
        );
    }
}
