//! Concrete HTML5 `<audio>` player host (`WebAudioEngine`), ReplayGain hydration,
//! Endless queue auto-refill effects, MediaSession synchronization, and local `PlayerCommand` dispatch.

use std::collections::{HashMap, HashSet};
#[cfg(feature = "web")]
use std::cell::{Cell, RefCell};
#[cfg(feature = "web")]
use std::rc::Rc;

#[cfg(feature = "web")]
use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
#[cfg(feature = "web")]
use shared::client::{
    ActiveDiscoveryPlay, ConnectDevice, DiscoveryPlayOutcome, DiscoveryPlayRequest,
    NavidromeSessionInfo,
};
use shared::endless::{EndlessFeel, EndlessRequest};
#[cfg(feature = "web")]
use shared::replaygain::ReplayGainMode;
use ui::{Auth, PlaybackStatus, PlayerCommand, PlayerTrack, RepeatMode};
#[cfg(feature = "web")]
use ui::{PlaybackFailure, PlayerState};

use super::session::now_epoch_ms;
#[cfg(feature = "web")]
use super::session::{
    build_persisted_web_session, compute_web_effective_gain, is_remote_connect_device_active,
    sanitize_volume, save_web_prefs, save_web_session, take_pending_restore, PendingRestore,
    SESSION_TIMEUPDATE_SAVE_INTERVAL_MS,
};
#[cfg(feature = "web")]
use super::music_server::{fail_without_server, wait_for_play};
#[cfg(feature = "web")]
use super::stream_end::{end_stream, StreamEnd};
use super::studio_context::WebStudioContext;
use super::types::discovery_track_days_remaining;
use super::{ConnectSignals, PlaybackSignals};

/// Persistent plain-JS Media Engine handle (browser-only).
///
/// Owns a single DOM-mounted `<audio playsinline>` element via [`crate::audio_bridge::JsAudioBridge`]
/// so synchronous track transitions, iOS `loop = true` boundary continuity, `navigator.audioSession`,
/// `navigator.mediaSession`, wall-clock scrobble tracking, and desktop-only lazy `GainNode` run
/// directly in JS without depending on WASM/Dioxus render cycles.
#[cfg(feature = "web")]
pub(super) struct WebAudioEngine {
    bridge: Rc<crate::audio_bridge::JsAudioBridge>,
    load_gen: Rc<Cell<u64>>,
    loaded_track_id: Rc<RefCell<Option<String>>>,
    pending_seek_secs: Rc<Cell<Option<f64>>>,
    pending_transfer_seek: Rc<Cell<Option<f64>>>,
    pending_resume_play: RefCell<Option<(bool, Option<ActiveDiscoveryPlay>)>>,
    active_play: Signal<Option<ActiveDiscoveryPlay>>,
    pending_restore: Rc<RefCell<Option<PendingRestore>>>,
    pending_restore_autoplay_gen: Rc<Cell<Option<u64>>>,
    last_session_save_ms: Rc<Cell<f64>>,
    js_preloaded_advance: Rc<RefCell<Option<(u64, String)>>>,
    js_already_seeked: Rc<Cell<bool>>,
    locale: Option<Signal<ui::Locale>>,
    /// The session that waits for an answer to where the music is.
    asking_in_session: Rc<Cell<Option<u64>>>,
}

#[cfg(feature = "web")]
impl WebAudioEngine {
    pub(super) fn pause_local(&self) {
        self.bridge.pause();
    }

    pub(super) fn pause_and_cancel_restore_autoplay(&self) {
        self.bridge.pause();
        self.pending_restore_autoplay_gen.set(None);
        if let Some(ref mut r) = *self.pending_restore.borrow_mut() {
            r.autoplay = false;
        }
    }

    pub(super) fn cancel_pending_restore_autoplay(&self) -> bool {
        let had_pending_restore_play = self
            .pending_restore
            .borrow()
            .as_ref()
            .is_some_and(|r| r.autoplay);
        if let Some(ref mut r) = *self.pending_restore.borrow_mut() {
            r.autoplay = false;
        }
        let had_restore_gen = self.pending_restore_autoplay_gen.take().is_some();
        had_pending_restore_play || had_restore_gen
    }

    pub(super) fn take_pending_restore(&self) -> Option<PendingRestore> {
        take_pending_restore(&self.pending_restore)
    }

    pub(super) fn set_pending_transfer_play(&self, snapshot: &shared::client::PlaybackSnapshot) {
        let song = snapshot.song_id.as_deref().or_else(|| {
            snapshot.queue_song_ids.get(snapshot.queue_index).map(String::as_str)
        });
        let play = snapshot.active_play.clone().filter(|play| play.matches_song(song));
        *self.pending_resume_play.borrow_mut() = Some((snapshot.is_pending_discovery, play));
    }

    pub(super) fn checkpoint_play(&self) {
        let mut active = self.active_play;
        let play = self.bridge.snapshot().active_play
            .or_else(|| self.pending_restore.borrow().as_ref()?.active_play.clone());
        if *active.peek() != play {
            active.set(play);
        }
    }

    pub(super) fn set_pending_transfer_seek(&self, secs: Option<f64>) {
        self.pending_transfer_seek.set(secs);
    }
}

/// Pushes current volume, mute, and ReplayGain parameters to the JS Media Engine.
///
/// Desktop browsers lazily attach Web Audio `GainNode` only when `ReplayGainMode != Off`
/// on same-origin streams; iOS/iPadOS WebKit bypasses `createMediaElementSource` completely
/// so locked/background playback stays on native CoreMedia hardware audio.
#[cfg(feature = "web")]
fn apply_web_gain(engine: &WebAudioEngine, state: &PlayerState, allow_init_graph: bool) {
    let (rg_linear, _) = compute_web_effective_gain(state);
    engine.bridge.set_gain(&crate::audio_bridge::BridgeGainSpec {
        volume: sanitize_volume(state.volume),
        muted: state.muted,
        rg_linear,
        replay_gain_active: state.replay_gain_mode != ReplayGainMode::Off,
        allow_gain_graph: allow_init_graph,
    });
}

/// Pushes the pre-resolved upcoming track and repeat-one state to `audio_engine.js`
/// so track-to-track progression runs synchronously inside the browser media turn.
#[cfg(feature = "web")]
fn sync_engine_up_next(
    engine: &WebAudioEngine,
    state: &PlayerState,
    nav: Option<&NavidromeSessionInfo>,
    studio: &WebStudioContext,
) {
    let repeat_one = crate::audio_bridge::should_repeat_one(state);
    engine.bridge.set_repeat_one(repeat_one);
    let next_spec = crate::audio_bridge::build_next_track_spec(
        state,
        nav,
        engine.bridge.origin(),
        |sid| studio.is_pending_discovery_song(sid),
    );
    engine.bridge.set_next_track(next_spec.as_ref());
}

/// Pushes MediaSession metadata and OS action handlers to `audio_engine.js`.
#[cfg(feature = "web")]
fn sync_engine_media_session(
    engine: &WebAudioEngine,
    state: &PlayerState,
    nav: Option<&NavidromeSessionInfo>,
    remote_controlled: bool,
    force_position: bool,
) {
    let t = ui::Translator::new(engine.locale.map(|locale| locale()).unwrap_or_default());
    let mut spec = crate::audio_bridge::build_media_session(
        state,
        t,
        nav,
        engine.bridge.origin(),
        remote_controlled,
    );
    spec.force_position = force_position;
    engine.bridge.sync_media_session(&spec);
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
    let bridge_weak = Rc::downgrade(&engine.bridge);
    spawn(async move {
        if let Ok(Some(fetched)) = crate::navidrome_web::fetch_song(&info_owned, &song_id).await {
            if fetched.replay_gain.is_none()
                && fetched.suffix.is_none()
                && fetched.content_type.is_none()
            {
                return;
            }
            if gen_ref.get() != expected_gen {
                return;
            }
            let updated_snap = {
                let mut w = player_state.write();
                if w.remote_device_id.is_none()
                    && w.current_track.as_ref().is_some_and(|t| t.id == song_id)
                {
                    if let Some(ref mut cur) = w.current_track {
                        if let Some(rg) = fetched.replay_gain {
                            cur.replay_gain = Some(rg);
                        }
                        if cur.suffix.is_none() {
                            cur.suffix = fetched.suffix.clone();
                        }
                        if cur.content_type.is_none() {
                            cur.content_type = fetched.content_type.clone();
                        }
                    }
                    for q in &mut w.queue {
                        if q.id == song_id {
                            if q.replay_gain.is_none() {
                                q.replay_gain = fetched.replay_gain;
                            }
                            if q.suffix.is_none() {
                                q.suffix = fetched.suffix.clone();
                            }
                            if q.content_type.is_none() {
                                q.content_type = fetched.content_type.clone();
                            }
                        }
                    }
                    fetched.replay_gain.is_some().then(|| w.clone())
                } else {
                    None
                }
            };
            if let (Some(snap), Some(bridge)) = (updated_snap, bridge_weak.upgrade()) {
                let (rg_linear, _) = compute_web_effective_gain(&snap);
                bridge.set_gain(&crate::audio_bridge::BridgeGainSpec {
                    volume: sanitize_volume(snap.volume),
                    muted: snap.muted,
                    rg_linear,
                    replay_gain_active: snap.replay_gain_mode != ReplayGainMode::Off,
                    allow_gain_graph: false,
                });
            }
        }
    });
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn persist_engine_session_now(
    auth: Auth,
    live_audio_pos: Option<f64>,
    mut active_play: Signal<Option<ActiveDiscoveryPlay>>,
    checkpoint: Option<ActiveDiscoveryPlay>,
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
    // Never overwrite local persisted session with a mirrored remote device's queue.
    if state.remote_device_id.is_some() {
        return;
    }
    let cur_id = state.current_track.as_ref().map(|t| t.id.as_str());
    let live_pos = if let Some(pending) = pending_seek_secs.get() {
        pending
    } else if let Some(ref restore) = *pending_restore.borrow() {
        restore.position_secs
    } else if loaded_track_id.borrow().as_deref() == cur_id {
        live_audio_pos
            .filter(|p| p.is_finite() && *p >= 0.0)
            .unwrap_or_else(|| *position_secs.peek())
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
    let play = checkpoint.or_else(|| pending_restore.borrow().as_ref()?.active_play.clone());
    if play != *active_play.peek() {
        active_play.set(play.clone());
    }
    save_web_session(built, play);
    last_session_save_ms.set(now_f64);
}

#[cfg(feature = "web")]
pub(super) fn persist_from_engine(
    auth: Auth,
    engine: &WebAudioEngine,
    player_state: Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    connect_devices: Signal<Vec<ConnectDevice>>,
    local_device_id: Signal<String>,
) {
    let snap = engine.bridge.snapshot();
    let live_pos = (snap.ready_state >= 1 && snap.current_time.is_finite())
        .then_some(snap.current_time.max(0.0));
    persist_engine_session_now(
        auth,
        live_pos,
        engine.active_play,
        snap.active_play,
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
pub(super) type DispatcherSlot = Rc<RefCell<Option<EventHandler<PlayerCommand>>>>;

#[cfg(feature = "web")]
pub(super) fn use_web_audio_engine(
    auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    initial_pending_restore: Option<PendingRestore>,
) -> (DispatcherSlot, Rc<Option<WebAudioEngine>>) {
    let player_state = playback.player_state;
    let position_secs = playback.position_secs;
    let duration_secs = playback.duration_secs;
    let bootstrap = studio.bootstrap;

    // Slot populated immediately after `dispatcher` is created so synchronous JS Media Engine
    // callbacks (`trackAdvanced`, `ended`, `mediaAction`) dispatch into `PlayerContext`.
    #[cfg(feature = "web")]
    let dispatcher_slot: Rc<RefCell<Option<EventHandler<PlayerCommand>>>> =
        use_hook(|| Rc::new(RefCell::new(None)));

    // Plain-JS Media Engine (`web/assets/audio_engine.js`) bridged via `JsAudioBridge`.
    #[cfg(feature = "web")]
    let locale = ui::try_use_locale_context().map(|ctx| ctx.locale);
    #[cfg(feature = "web")]
    let audio_handle: Rc<Option<WebAudioEngine>> = use_hook(|| {
        use crate::audio_bridge::{AudioEngineEvent, JsAudioBridge};

        let runtime = dioxus::core::Runtime::current();
        let scope_id = dioxus::core::current_scope_id();
        let load_gen = Rc::new(Cell::new(0u64));
        let loaded_track_id = Rc::new(RefCell::new(None::<String>));
        let pending_seek_secs = Rc::new(Cell::new(None::<f64>));
        let pending_transfer_seek = Rc::new(Cell::new(None::<f64>));
        let pending_restore = Rc::new(RefCell::new(initial_pending_restore));
        let pending_restore_autoplay_gen = Rc::new(Cell::new(None::<u64>));
        let last_session_save_ms = Rc::new(Cell::new(0.0f64));
        let js_preloaded_advance = Rc::new(RefCell::new(None::<(u64, String)>));
        let js_already_seeked = Rc::new(Cell::new(false));
        let bridge_weak: Rc<RefCell<std::rc::Weak<JsAudioBridge>>> =
            Rc::new(RefCell::new(std::rc::Weak::new()));

        let load_gen_ev = Rc::clone(&load_gen);
        let loaded_ev = Rc::clone(&loaded_track_id);
        let pending_seek_ev = Rc::clone(&pending_seek_secs);
        let pending_autoplay_ev = Rc::clone(&pending_restore_autoplay_gen);
        let last_save_ev = Rc::clone(&last_session_save_ms);
        let js_adv_ev = Rc::clone(&js_preloaded_advance);
        let js_seeked_ev = Rc::clone(&js_already_seeked);
        let bridge_weak_ev = Rc::clone(&bridge_weak);
        let dispatcher_ev = Rc::clone(&dispatcher_slot);
        let mut state_sig = player_state;
        let mut pos_sig = position_secs;
        let mut dur_sig = duration_secs;
        let boot_sig = bootstrap;
        let mut studio_ev = studio;

        let checkpoint = {
            let bridge = Rc::clone(&bridge_weak);
            let loaded = Rc::clone(&loaded_track_id);
            let seek = Rc::clone(&pending_seek_secs);
            let restore = Rc::clone(&pending_restore);
            let autoplay = Rc::clone(&pending_restore_autoplay_gen);
            let generation = Rc::clone(&load_gen);
            let saved = Rc::clone(&last_session_save_ms);
            move |position| {
                let play = bridge.borrow().upgrade().and_then(|b| b.snapshot().active_play);
                persist_engine_session_now(
                    auth,
                    position,
                    studio.active_play,
                    play,
                    &loaded,
                    &seek,
                    &restore,
                    &autoplay,
                    &generation,
                    &saved,
                    player_state,
                    position_secs,
                    duration_secs,
                    studio.connect_devices,
                    studio.local_device_id,
                );
            }
        };
        let bridge = JsAudioBridge::create(move |event: AudioEngineEvent| {
            let permanent = matches!(event, AudioEngineEvent::ScrobbleSubmit { .. });
            runtime.in_scope(scope_id, || match event {
                AudioEngineEvent::Timeupdate {
                    gen,
                    track_id,
                    current_time,
                    duration,
                } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                        || pending_seek_ev.get().is_some()
                    {
                        return;
                    }
                    if current_time.is_finite() {
                        pos_sig.set(current_time.max(0.0));
                    }
                    if duration.is_finite() && duration > 0.0 {
                        dur_sig.set(duration);
                    }
                    let now_ms = js_sys::Date::now();
                    if now_ms - last_save_ev.get() >= SESSION_TIMEUPDATE_SAVE_INTERVAL_MS {
                        checkpoint(Some(current_time));
                    }
                }
                AudioEngineEvent::Loadedmetadata {
                    gen,
                    track_id,
                    duration,
                    applied_seek,
                    should_auto_resume,
                } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    pending_seek_ev.set(None);
                    if duration.is_finite() && duration > 0.0 {
                        dur_sig.set(duration);
                    }
                    if let Some(clamped) = applied_seek.filter(|s| s.is_finite()) {
                        pos_sig.set(clamped.max(0.0));
                    }
                    let restore_wants = pending_autoplay_ev.get() == Some(gen);
                    if restore_wants {
                        pending_autoplay_ev.set(None);
                    }
                    if should_auto_resume || restore_wants {
                        let remote_active = is_remote_connect_device_active(
                            &studio_ev.connect_devices.peek(),
                            &studio_ev.local_device_id.peek(),
                        );
                        if remote_active {
                            wait_for_play(state_sig);
                            checkpoint(applied_seek);
                        } else if let Some(b) = bridge_weak_ev.borrow().upgrade() {
                            // Reload auto-resume is not a user gesture; avoid wedging desktop AudioContext.
                            b.play(false);
                        }
                    }
                }
                AudioEngineEvent::Playing {
                    gen,
                    track_id,
                    current_time,
                    duration,
                } => {
                    if gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    if studio_ev.controlled_device_id.peek().is_some() {
                        if let Some(b) = bridge_weak_ev.borrow().upgrade() {
                            b.pause();
                        }
                        return;
                    }
                    if current_time.is_finite() {
                        pos_sig.set(current_time.max(0.0));
                    }
                    if duration.is_finite() && duration > 0.0 {
                        dur_sig.set(duration);
                    }
                    {
                        let mut w = state_sig.write();
                        w.status = PlaybackStatus::Playing;
                        w.autoplay_blocked = false;
                    }
                    checkpoint(Some(current_time));
                }
                AudioEngineEvent::Buffering { gen, track_id } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    if state_sig.peek().status.is_active() {
                        state_sig.write().mark_buffering();
                    }
                }
                AudioEngineEvent::Recovering { gen, track_id } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    if state_sig.peek().status.is_active() {
                        state_sig.write().begin_automatic_attempt();
                    }
                }
                AudioEngineEvent::Pause {
                    gen,
                    track_id,
                    current_time,
                    duration,
                } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    if duration.is_finite() && duration > 0.0 {
                        dur_sig.set(duration);
                    }
                    // Handle external pause across ALL active states (including `Loading`),
                    // preventing deadlocked Lock Screen Play buttons after OS interruptions.
                    if state_sig.peek().status.is_active() {
                        state_sig.write().status = PlaybackStatus::Paused;
                        checkpoint(Some(current_time));
                    }
                }
                AudioEngineEvent::TrackAdvanced {
                    gen,
                    to_track_id,
                    duration,
                    ..
                } => {
                    if studio_ev.controlled_device_id.peek().is_some() {
                        return;
                    }
                    load_gen_ev.set(gen);
                    *loaded_ev.borrow_mut() = Some(to_track_id.clone());
                    pending_seek_ev.set(None);
                    pending_autoplay_ev.set(None);
                    if duration.is_finite() && duration > 0.0 {
                        dur_sig.set(duration);
                    }
                    pos_sig.set(0.0);
                    *js_adv_ev.borrow_mut() = Some((gen, to_track_id));
                    if let Some(disp) = *dispatcher_ev.borrow() {
                        disp.call(PlayerCommand::TrackEnded);
                    }
                    // Clear any unused advance marker in case the dispatcher wasn't mounted.
                    let _ = js_adv_ev.borrow_mut().take();
                }
                AudioEngineEvent::TrackRepeated { gen, track_id } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    pos_sig.set(0.0);
                    if !state_sig.peek().status.is_active() {
                        state_sig.write().status = PlaybackStatus::Playing;
                    }
                    checkpoint(Some(0.0));
                }
                AudioEngineEvent::Ended { gen, track_id } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    if let Some(disp) = *dispatcher_ev.borrow() {
                        disp.call(PlayerCommand::TrackEnded);
                    }
                }
                ref event @ (AudioEngineEvent::Error { gen, ref track_id }
                | AudioEngineEvent::PlayRejected { gen, ref track_id, .. }) => {
                    if let AudioEngineEvent::PlayRejected { name, message, .. } = event {
                        warn!("Audio play() rejected for {track_id} ({name}): {message}");
                    }
                    if studio_ev.controlled_device_id.peek().is_some() || gen != load_gen_ev.get() {
                        return;
                    }
                    let end = {
                        let mut state = state_sig.write();
                        end_stream(&mut state, &mut loaded_ev.borrow_mut(), event)
                    };
                    match end {
                        StreamEnd::Stale => return,
                        StreamEnd::NeedsTap => {
                            studio_ev.show_toast("Tap Play to allow audio in this browser tab");
                            checkpoint(None);
                            return;
                        }
                        StreamEnd::Unheard | StreamEnd::Failed => {}
                    }
                    pending_autoplay_ev.set(None);
                    pending_seek_ev.set(None);
                    checkpoint(None);
                    if end == StreamEnd::Unheard {
                        return;
                    }
                    let track_id = track_id.clone();
                    let nav = boot_sig.peek().as_ref().and_then(|b| b.navidrome.clone());
                    let session = *studio_ev.session_gen.peek();
                    let load_gen = Rc::clone(&load_gen_ev);
                    let checkpoint = checkpoint.clone();
                    spawn(async move {
                        let failure = match nav {
                            Some(nav) => {
                                crate::navidrome_web::find_stream_failure(&nav, &track_id).await
                            }
                            None => PlaybackFailure::NoServer,
                        };
                        if session != *studio_ev.session_gen.peek()
                            || gen != load_gen.get()
                            || studio_ev.controlled_device_id.peek().is_some()
                            || !state_sig.peek().status.is_active()
                        {
                            return;
                        }
                        state_sig.write().fail_playback(failure);
                        checkpoint(None);
                    });
                }
                AudioEngineEvent::ScrobbleNowPlaying { track_id, user_id }
                | AudioEngineEvent::ScrobbleSubmit { track_id, user_id } => {
                    if auth.peek_user_id().as_ref() != Some(&user_id)
                        || studio_ev.triage_loaded_for.peek().as_ref() != Some(&user_id)
                        || studio_ev.controlled_device_id.peek().is_some()
                        || studio_ev.is_pending_discovery_song(&track_id)
                        || state_sig.peek().current_track.as_ref()
                            .is_some_and(|t| t.id == track_id && t.is_discovery)
                    {
                        return;
                    }
                    let nav = boot_sig.peek().as_ref()
                        .filter(|b| b.user_id == user_id)
                        .and_then(|b| b.navidrome.clone());
                    if let Some(nav) = nav {
                        if permanent {
                            checkpoint(None);
                        }
                        wasm_bindgen_futures::spawn_local(async move {
                            if auth.peek_user_id().as_ref() == Some(&user_id) {
                                crate::navidrome_web::send_scrobble(&nav, &track_id, permanent).await;
                            }
                        });
                    }
                }
                AudioEngineEvent::ClassifyPlay { play_id, track_id, user_id } => {
                    let bridge = bridge_weak_ev.borrow().clone();
                    let checkpoint = checkpoint.clone();
                    let session = *studio_ev.session_gen.peek();
                    spawn(async move {
                        let mut preview = None;
                        for delay in [0, 1000, 5000] {
                            if delay > 0 {
                                gloo_timers::future::TimeoutFuture::new(delay).await;
                            }
                            if auth.peek_user_id().as_ref() != Some(&user_id)
                                || *studio_ev.session_gen.peek() != session
                            {
                                return;
                            }
                            preview = auth.call(api::classify_discovery_song(
                                track_id.clone(), user_id.clone(),
                            )).await.ok().flatten();
                            if preview.is_some() {
                                break;
                            }
                        }
                        if auth.peek_user_id().as_ref() == Some(&user_id)
                            && *studio_ev.session_gen.peek() == session
                        {
                            if let Some(b) = bridge.upgrade() {
                                b.set_play_classification(&play_id, preview);
                                checkpoint(None);
                            }
                        }
                    });
                }
                AudioEngineEvent::DiscoveryPlay { play } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || play.is_preview != Some(true)
                        || auth.peek_user_id().as_ref() != Some(&play.expected_user_id)
                    {
                        return;
                    }
                    let Some(generation) = play.generation else { return };
                    checkpoint(None);
                    let request = DiscoveryPlayRequest {
                        play_id: play.play_id,
                        song_id: play.song_id,
                        discovery_track_id: play.discovery_track_id,
                        started_at_ms: play.started_at_ms,
                        generation,
                        expected_user_id: play.expected_user_id,
                    };
                    let settings = studio_ev.settings;
                    spawn(async move {
                        for delay in [0, 1000, 5000] {
                            if delay > 0 {
                                gloo_timers::future::TimeoutFuture::new(delay).await;
                            }
                            if auth.peek_user_id().as_ref() != Some(&request.expected_user_id)
                                || settings.and_then(|s| s.preview_history()) != Some(generation)
                            {
                                break;
                            }
                            if !matches!(
                                auth.call(api::submit_discovery_play(request.clone())).await,
                                Ok(DiscoveryPlayOutcome::Retry)
                            ) {
                                break;
                            }
                        }
                    });
                }
                AudioEngineEvent::MediaAction { action, seek_time } => {
                    if studio_ev.controlled_device_id.peek().is_some() {
                        return;
                    }
                    let Some(disp) = *dispatcher_ev.borrow() else {
                        return;
                    };
                    let st = state_sig.peek().clone();
                    match action.as_str() {
                        "play" => {
                            if !st.status.is_active()
                                && (st.current_track.is_some() || !st.queue.is_empty())
                            {
                                disp.call(PlayerCommand::TogglePlayPause);
                            } else if st.status.is_active() {
                                // Recover from stuck Loading/Buffering after OS interruption.
                                if let Some(b) = bridge_weak_ev.borrow().upgrade() {
                                    if b.snapshot().paused {
                                        b.play(true);
                                    }
                                }
                            }
                        }
                        "pause" | "stop" => {
                            if st.status.is_active() {
                                disp.call(PlayerCommand::TogglePlayPause);
                            }
                        }
                        "previoustrack" => {
                            if st.current_track.is_some() && !st.queue.is_empty() {
                                disp.call(PlayerCommand::Previous);
                            }
                        }
                        "nexttrack" => {
                            if st.has_next_track()
                                || (st.endless
                                    && st.repeat == RepeatMode::Off
                                    && !st.offline_only
                                    && st.current_track.is_some())
                            {
                                disp.call(PlayerCommand::Next);
                            }
                        }
                        "seekto" => {
                            if let Some(secs) = seek_time.filter(|s| s.is_finite() && *s >= 0.0) {
                                // JS already executed fastSeek / currentTime update; avoid double-seeking.
                                js_seeked_ev.set(true);
                                disp.call(PlayerCommand::Seek(secs));
                                js_seeked_ev.set(false);
                            }
                        }
                        _ => {}
                    }
                }
                AudioEngineEvent::VisibilitySync {
                    gen,
                    track_id,
                    paused,
                    ended,
                    ready_state,
                    current_time,
                    duration,
                } => {
                    if studio_ev.controlled_device_id.peek().is_some()
                        || gen != load_gen_ev.get()
                        || loaded_ev.borrow().as_deref() != Some(track_id.as_str())
                    {
                        return;
                    }
                    if current_time.is_finite() {
                        pos_sig.set(current_time.max(0.0));
                    }
                    if duration.is_finite() && duration > 0.0 {
                        dur_sig.set(duration);
                    }
                    let cur_status = state_sig.peek().status.clone();
                    if ended && cur_status.is_active() {
                        if let Some(disp) = *dispatcher_ev.borrow() {
                            disp.call(PlayerCommand::TrackEnded);
                        }
                    } else if !paused
                        && !ended
                        && ready_state >= 2
                        && cur_status != PlaybackStatus::Playing
                    {
                        let mut w = state_sig.write();
                        w.status = PlaybackStatus::Playing;
                        w.autoplay_blocked = false;
                    } else if paused
                        && !ended
                        && cur_status.is_active()
                        && pending_autoplay_ev.get() != Some(gen)
                    {
                        state_sig.write().status = PlaybackStatus::Paused;
                    }
                }
                AudioEngineEvent::PageHide {
                    current_time,
                    duration,
                    ..
                } => {
                    if duration.is_finite() && duration > 0.0 {
                        dur_sig.set(duration);
                    }
                    checkpoint(Some(current_time));
                }
            });
        });

        let Some(bridge) = bridge else {
            return Rc::new(None);
        };
        let bridge = Rc::new(bridge);
        *bridge_weak.borrow_mut() = Rc::downgrade(&bridge);

        {
            let init_st = player_state.peek().clone();
            let (rg_linear, _) = compute_web_effective_gain(&init_st);
            bridge.set_gain(&crate::audio_bridge::BridgeGainSpec {
                volume: sanitize_volume(init_st.volume),
                muted: init_st.muted,
                rg_linear,
                replay_gain_active: init_st.replay_gain_mode != ReplayGainMode::Off,
                allow_gain_graph: false,
            });
        }

        Rc::new(Some(WebAudioEngine {
            bridge,
            load_gen,
            loaded_track_id,
            pending_seek_secs,
            pending_transfer_seek,
            pending_resume_play: RefCell::new(None),
            active_play: studio.active_play,
            pending_restore,
            pending_restore_autoplay_gen,
            last_session_save_ms,
            js_preloaded_advance,
            js_already_seeked,
            locale,
            asking_in_session: Rc::default(),
        }))
    });

    (dispatcher_slot, audio_handle)
}


/// Re-evaluate ReplayGain only when the queue's playback-source tuple actually changes
/// (e.g. `set_album_source` called right after `play_queue` on a single-track album under
/// `ReplayGainMode::Auto`), avoiding redundant gain updates on unrelated `player_state` writes.
#[cfg(feature = "web")]
pub(super) fn use_replay_gain_source_effect(
    playback: PlaybackSignals,
    audio_handle: &Rc<Option<WebAudioEngine>>,
) {
    let player_state = playback.player_state;
    let audio_for_rg_ctx = Rc::clone(audio_handle);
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
                apply_web_gain(engine, &st, false);
            }
        }
    });
}


/// Keep O(1) pending discovery lookup map synchronized with `triage_tracks`, `optimistic_kept`,
/// and `discovery_lifetimes`, and normalize any matching tracks already in `player_state` or
/// loaded in `WebAudioEngine` (covers Navidrome setups where `ReportRealPath` is disabled).
pub(super) fn use_pending_discovery_sync_effect(
    #[cfg(feature = "web")] auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    #[cfg(feature = "web")] audio_handle: &Rc<Option<WebAudioEngine>>,
) {
    let mut player_state = playback.player_state;
    #[cfg(feature = "web")]
    let position_secs = playback.position_secs;
    #[cfg(feature = "web")]
    let duration_secs = playback.duration_secs;
    #[cfg(feature = "web")]
    let bootstrap = studio.bootstrap;
    let triage_tracks = studio.triage_tracks;
    let optimistic_kept = studio.optimistic_kept;
    let discovery_lifetimes = studio.discovery_lifetimes;
    let mut pending_discovery_songs = studio.pending_discovery_songs;
    let curation_overrides = studio.curation_overrides;

    #[cfg(feature = "web")]
    {
        let needs_pending_list = use_memo(move || {
            *studio.triage_loaded.read()
                && studio.triage_loaded_for.read().is_none()
                && player_state.read().status.is_active()
                && studio.controlled_device_id.read().is_none()
        });
        // A failed initial read should not silence library history for the rest of the tab.
        let _retry_pending_list = use_resource(move || {
            let retry = needs_pending_list();
            let session = *studio.session_gen.read();
            async move {
                if !retry {
                    return;
                }
                let mut delay = 2_000;
                loop {
                    gloo_timers::future::TimeoutFuture::new(delay).await;
                    if !*needs_pending_list.peek() || *studio.session_gen.peek() != session {
                        return;
                    }
                    studio.refresh_pending_tracks(auth).await;
                    delay = (delay * 3).min(60_000);
                }
            }
        });
    }

    #[cfg(feature = "web")]
    let audio_for_triage_sync = Rc::clone(audio_handle);
    use_effect(move || {
        let triage = triage_tracks.read();
        let kept = optimistic_kept.read();
        let lifetimes = discovery_lifetimes.read();
        #[cfg(feature = "web")]
        let complete_ids = triage.iter().all(|t| {
            t.song_id.as_deref().is_some_and(|id| !id.is_empty()) || kept.contains(&t.id)
        });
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

        let overrides = curation_overrides.read();
        let is_overridden_non_discovery = |sid: &str| {
            overrides.get(sid).and_then(|ov| ov.is_discovery) == Some(false)
        };

        #[cfg(feature = "web")]
        if let Some(engine) = audio_for_triage_sync.as_ref() {
            let user = auth.user_id().unwrap_or_default();
            let generation = studio.settings.and_then(|s| s.preview_history());
            let loaded = studio.triage_loaded_for.read().as_ref() == Some(&user);
            let pending = next_map.iter()
                .filter(|(id, _)| !is_overridden_non_discovery(id))
                .map(|(id, (row, _))| (id.as_str(), row.as_str()))
                .collect();
            let promoted: Vec<_> = overrides.iter()
                .filter(|(_, row)| row.is_discovery == Some(false))
                .map(|(id, _)| id.as_str())
                .collect();
            engine.bridge.set_history_context(
                &user,
                generation,
                loaded && complete_ids,
                loaded && !complete_ids,
                &pending,
                &promoted,
            );
            if let Some(loaded_id) = engine.loaded_track_id.borrow().clone() {
                let active_is_disc = player_state
                    .peek()
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == loaded_id && t.is_discovery);
                let effective_disc = !is_overridden_non_discovery(&loaded_id)
                    && (active_is_disc || next_map.contains_key(&loaded_id));
                engine.bridge.set_discovery(&loaded_id, effective_disc);
                engine.checkpoint_play();
            }
        }

        if next_map.is_empty() {
            return;
        }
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
            if needs_update {
                let st_snap = player_state.peek().clone();
                sync_engine_up_next(
                    engine,
                    &st_snap,
                    bootstrap.peek().as_ref().and_then(|b| b.navidrome.as_ref()),
                    &studio,
                );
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
}


/// Local HTML5 `<audio>` + `PlayerState` command dispatcher (invoked when not in Connect Remote Control Mode).
#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch_local_player_command(
    #[cfg(feature = "web")] auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    #[cfg(feature = "web")] audio_for_cmd: &Rc<Option<WebAudioEngine>>,
    mut cmd: PlayerCommand,
) {
    if super::connect::route_hydrating_command(studio, &cmd) {
        return;
    }
    let mut player_state = playback.player_state;
    let mut position_secs = playback.position_secs;
    let mut duration_secs = playback.duration_secs;
    let mut seek_revision = playback.seek_revision;
    let mut resume_on_endless_append = playback.resume_on_endless_append;
    let mut endless_cooldown = playback.endless_cooldown;
    let mut endless_empty_key = playback.endless_empty_key;
    #[cfg(feature = "web")]
    let bootstrap = studio.bootstrap;
    let mut connect_queue_rev = studio.connect_queue_rev;
    let mut transfer_gen = studio.transfer_gen;
    #[cfg(any(feature = "web", test))]
    let mut pending_connect_transfer = studio.pending_connect_transfer;

    // Normalize incoming tracks against pending discovery IDs (handles ReportRealPath=false).
    match &mut cmd {
        PlayerCommand::PlayTrack(t)
        | PlayerCommand::EnqueueNext(t)
        | PlayerCommand::EnqueueLast(t) => {
            studio.normalize_pending_discovery_track(t);
        }
        PlayerCommand::PlayQueue { tracks, .. }
        | PlayerCommand::LoadQueue { tracks, .. }
        | PlayerCommand::PlayCollection { tracks, .. }
        | PlayerCommand::ReplaceUpcoming { tracks }
        | PlayerCommand::EnqueueNextBatch(tracks)
        | PlayerCommand::EnqueueLastBatch(tracks) => {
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

    #[cfg(any(feature = "web", test))]
    if !super::connect::supersedes_connect_hydration(&cmd) {
        let current_gen = *transfer_gen.peek();
        if let Some(slots) = pending_connect_transfer
            .write()
            .as_mut()
            .and_then(|transfer| transfer.slots_mut(current_gen))
        {
            slots.observe_local(&player_state.peek(), &cmd);
        }
    }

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
        // The song ended while the queue was cleared: the restored songs go on from there.
        PlayerCommand::RestoreToQueue(_) if resume_on_endless_append.peek().is_some() => {
            resume_on_endless_append.set(None);
            let _ = player_state
                .write()
                .advance_after_endless_append(&mut pos, &mut dur);
        }
        PlayerCommand::ReplaceUpcoming { .. } => {
            if resume_on_endless_append.peek().is_some() {
                resume_on_endless_append.set(None);
            }
            if endless_empty_key.peek().is_some() {
                endless_empty_key.set(None);
            }
            if endless_cooldown.peek().is_some() {
                endless_cooldown.set(None);
            }
        }
        PlayerCommand::PlayTrack(_)
        | PlayerCommand::PlayQueue { .. }
        | PlayerCommand::LoadQueue { .. }
        | PlayerCommand::SelectQueueIndex(_)
        | PlayerCommand::PlayCollection { .. }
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
    if super::connect::mutates_connect_queue(&cmd) {
        let next_rev = connect_queue_rev.peek().wrapping_add(1);
        connect_queue_rev.set(next_rev);
    }
    if super::connect::supersedes_connect_hydration(&cmd) {
        let next = transfer_gen.peek().wrapping_add(1);
        transfer_gen.set(next);
    }

    #[cfg(feature = "web")]
    if let Some(engine) = audio_for_cmd.as_ref() {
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
                    | PlayerCommand::PlayCollection { .. }
            )
            || ((matches!(
                &cmd,
                PlayerCommand::SelectQueueIndex(idx) if *idx < next_state.queue.len()
            ) || matches!(
                cmd,
                PlayerCommand::TrackEnded | PlayerCommand::Next | PlayerCommand::Previous
            )) && next_state.status == PlaybackStatus::Loading);
        let nav_snap = bootstrap.peek().as_ref().and_then(|b| b.navidrome.clone());

        // Persist user preferences immediately when changed.
        if matches!(
            cmd,
            PlayerCommand::SetVolume(_)
                | PlayerCommand::ToggleMute
                | PlayerCommand::ToggleShuffle
                | PlayerCommand::PlayCollection { .. }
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
                engine.bridge.pause();
            } else {
                if player_state.peek().status == PlaybackStatus::Playing {
                    player_state.write().status = PlaybackStatus::Loading;
                }
                if *studio.bootstrap_loaded.peek() {
                    ask_for_server_again(auth, engine, studio, player_state);
                }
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
                | PlayerCommand::SelectQueueIndex(_)
                | PlayerCommand::PlayCollection { .. }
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
                let has_loaded = engine.loaded_track_id.borrow().is_some();
                apply_web_gain(engine, &next_state, has_loaded);
                sync_engine_up_next(engine, &next_state, nav_snap.as_ref(), &studio);
                if matches!(cmd, PlayerCommand::SetReplayGainMode(_)) {
                    spawn_web_replay_gain_hydration(
                        engine,
                        &next_state,
                        nav_snap.as_ref(),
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
                    if engine.js_already_seeked.take() {
                        engine.pending_seek_secs.set(None);
                    } else {
                        if engine.bridge.snapshot().ready_state >= 1 {
                            engine.pending_seek_secs.set(None);
                        } else {
                            engine.pending_seek_secs.set(Some(pos));
                        }
                        engine.bridge.seek(pos);
                    }
                }
            }
            PlayerCommand::ClearQueue => {
                clear_web_audio(engine);
            }
            PlayerCommand::ReplaceUpcoming { .. } => {
                let has_loaded = engine.loaded_track_id.borrow().is_some();
                apply_web_gain(engine, &next_state, has_loaded);
                sync_engine_up_next(engine, &next_state, nav_snap.as_ref(), &studio);
                sync_engine_media_session(
                    engine,
                    &next_state,
                    nav_snap.as_ref(),
                    false,
                    false,
                );
            }
            PlayerCommand::MoveQueueItem { .. }
            | PlayerCommand::SetEndless(_)
            | PlayerCommand::SetEndlessFeel(_)
            | PlayerCommand::RefreshEndless
            | PlayerCommand::PromoteToManual(_)
            | PlayerCommand::ClearUpNext
            | PlayerCommand::ReleaseEndless
            | PlayerCommand::SetEndlessLoading(_) => {
                sync_engine_up_next(engine, &next_state, nav_snap.as_ref(), &studio);
            }
            PlayerCommand::AppendEndless { .. } => {
                if track_changed && next_state.status == PlaybackStatus::Loading {
                    if let Some(track) = next_state.current_track.as_ref() {
                        let is_disc = track.is_discovery
                            || studio.is_pending_discovery_song(&track.id);
                        start_web_audio_track(
                            auth,
                            engine,
                            track,
                            is_disc,
                            nav_snap.as_ref(),
                            &mut player_state,
                            studio,
                            true,
                            None,
                        );
                    }
                } else {
                    sync_engine_up_next(engine, &next_state, nav_snap.as_ref(), &studio);
                }
            }
            PlayerCommand::LoadQueue { autoplay, start_position_ms, .. } => {
                let initial_seek = engine.pending_transfer_seek.take().or_else(||
                    (*start_position_ms > 0).then_some(*start_position_ms as f64 / 1000.0));
                if next_state.current_track.is_none() {
                    clear_web_audio(engine);
                } else if let Some(track) = next_state.current_track.as_ref() {
                    let is_disc = track.is_discovery
                        || studio.is_pending_discovery_song(&track.id);
                    start_web_audio_track(
                        auth,
                        engine,
                        track,
                        is_disc,
                        nav_snap.as_ref(),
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
                    engine.bridge.pause();
                } else if next_state.status == PlaybackStatus::Playing {
                    let cur_dur = *duration_secs.peek();
                    let at_eof = cur_dur.is_finite() && cur_dur > 0.0 && pos >= cur_dur - 0.5;
                    let resume_pos = if at_eof {
                        position_secs.set(0.0);
                        0.0
                    } else {
                        pos
                    };
                    let loaded_matches = engine
                        .loaded_track_id
                        .borrow()
                        .as_deref()
                        .is_some_and(|id| Some(id) == next_track_id.as_deref());
                    if !loaded_matches {
                        reload_web_audio_track(
                            auth,
                            engine,
                            &next_state,
                            nav_snap.as_ref(),
                            &mut player_state,
                            studio,
                            resume_pos,
                        );
                    } else {
                        if at_eof {
                            engine.pending_seek_secs.set(None);
                            engine.bridge.seek(0.0);
                        } else if let Some(target) = engine.pending_seek_secs.take() {
                            engine.bridge.seek(target);
                        }
                        apply_web_gain(engine, &next_state, true);
                        sync_engine_up_next(engine, &next_state, nav_snap.as_ref(), &studio);
                        if engine.bridge.snapshot().paused {
                            engine.bridge.play(true);
                        }
                    }
                } else if next_state.status.is_starting() {
                    let cur_dur = *duration_secs.peek();
                    let at_eof = cur_dur.is_finite() && cur_dur > 0.0 && pos >= cur_dur - 0.5;
                    let resume_pos = if at_eof {
                        position_secs.set(0.0);
                        0.0
                    } else {
                        pos
                    };
                    reload_web_audio_track(
                        auth,
                        engine,
                        &next_state,
                        nav_snap.as_ref(),
                        &mut player_state,
                        studio,
                        resume_pos,
                    );
                }
            }
            _ => {
                let js_advanced_match = matches!(cmd, PlayerCommand::TrackEnded)
                    && engine
                        .js_preloaded_advance
                        .borrow_mut()
                        .take()
                        .is_some_and(|(_, adv_id)| {
                            next_track_id.as_deref() == Some(adv_id.as_str())
                        });

                if next_state.current_track.is_none() {
                    clear_web_audio(engine);
                } else if js_advanced_match {
                    // `audio_engine.js` already synchronously started the next track inside
                    // the browser media turn. Push track N+2 immediately and hydrate ReplayGain
                    // without re-issuing `load_track`.
                    sync_engine_up_next(engine, &next_state, nav_snap.as_ref(), &studio);
                    sync_engine_media_session(
                        engine,
                        &next_state,
                        nav_snap.as_ref(),
                        false,
                        true,
                    );
                    spawn_web_replay_gain_hydration(
                        engine,
                        &next_state,
                        nav_snap.as_ref(),
                        player_state,
                        engine.load_gen.get(),
                    );
                } else if track_changed && next_state.status == PlaybackStatus::Paused {
                    clear_web_audio(engine);
                } else if track_changed && next_state.status == PlaybackStatus::Loading {
                    if let Some(track) = next_state.current_track.as_ref() {
                        let is_disc = track.is_discovery
                            || studio.is_pending_discovery_song(&track.id);
                        start_web_audio_track(
                            auth,
                            engine,
                            track,
                            is_disc,
                            nav_snap.as_ref(),
                            &mut player_state,
                            studio,
                            true,
                            None,
                        );
                    }
                } else if matches!(cmd, PlayerCommand::Previous) && !track_changed {
                    engine.pending_seek_secs.set(None);
                    engine.bridge.seek(pos);
                } else if next_state.status == PlaybackStatus::Paused {
                    if matches!(cmd, PlayerCommand::Next | PlayerCommand::TrackEnded) {
                        engine.pending_seek_secs.set(None);
                    }
                    engine.bridge.pause();
                } else {
                    sync_engine_up_next(engine, &next_state, nav_snap.as_ref(), &studio);
                }
            }
        }

        if matches!(
            cmd,
            PlayerCommand::PlayTrack(_)
                | PlayerCommand::PlayQueue { .. }
                | PlayerCommand::LoadQueue { .. }
                | PlayerCommand::SelectQueueIndex(_)
                | PlayerCommand::PlayCollection { .. }
                | PlayerCommand::ReplaceUpcoming { .. }
                | PlayerCommand::TogglePlayPause
                | PlayerCommand::ToggleShuffle
                | PlayerCommand::Next
                | PlayerCommand::TrackEnded
                | PlayerCommand::Previous
                | PlayerCommand::Seek(_)
                | PlayerCommand::EnqueueNext(_)
                | PlayerCommand::EnqueueLast(_)
                | PlayerCommand::EnqueueNextBatch(_)
                | PlayerCommand::EnqueueLastBatch(_)
                | PlayerCommand::RemoveFromQueue(_)
                | PlayerCommand::MoveQueueItem { .. }
                | PlayerCommand::RemoveTrackFromQueue(_)
                | PlayerCommand::RemoveUpcomingTrackFromQueue(_)
                | PlayerCommand::ClearQueue
                | PlayerCommand::SetEndless(_)
                | PlayerCommand::AppendEndless { .. }
                | PlayerCommand::RefreshEndless
                | PlayerCommand::PromoteToManual(_)
                | PlayerCommand::ClearUpNext
                | PlayerCommand::RestoreToQueue(_)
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
}


pub(super) fn use_endless_effects(
    auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    dispatcher: EventHandler<PlayerCommand>,
) {
    let player_state = playback.player_state;
    let mut resume_on_endless_append = playback.resume_on_endless_append;
    let mut endless_in_flight = playback.endless_in_flight;
    let mut endless_cooldown = playback.endless_cooldown;
    let mut endless_empty_key = playback.endless_empty_key;
    let mut last_synced_endless_settings = playback.last_synced_endless_settings;
    let controlled_device_id = connect.controlled_device_id;
    let mut local_backup = connect.local_backup;
    let settings_ctx = studio.settings;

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
            held,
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
                st.endless_held,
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

        // The transferred track may already be playing while the rest of the queue
        // is loading. Refilling now would invalidate the pending replacement.
        let hydrating = (studio.connect_hydration_gen)() == Some((studio.transfer_gen)());
        if !endless
            || held
            || hydrating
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
            if player_state.peek().queue_generation != expected_gen
                || *studio.connect_hydration_gen.peek() == Some(*studio.transfer_gen.peek())
            {
                return;
            }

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
}


/// Keep the plain-JS Media Engine's pre-resolved next track, Repeat-One loop state,
/// and OS Media Session (`navigator.mediaSession`) synchronized with reactive state.
/// Also completes any deferred reload restore that waited while Remote Control Mode was active.
#[cfg(feature = "web")]
pub(super) fn use_media_session_and_restore_effect(
    auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    audio_handle: &Rc<Option<WebAudioEngine>>,
) {
    let player_state = playback.player_state;
    let position_secs = playback.position_secs;
    let duration_secs = playback.duration_secs;
    let seek_revision = playback.seek_revision;
    let bootstrap = studio.bootstrap;

    let audio_for_ms = Rc::clone(audio_handle);
    use_effect(move || {
        let remote_controlled = studio.controlled_device_id.read().is_some();
        let _seek_rev = seek_revision();
        let _pending_disc = studio.pending_discovery_songs.read();
        let nav_snap = bootstrap.read().as_ref().and_then(|b| b.navidrome.clone());
        let state_snap = player_state.read().clone();
        if let Some(engine) = audio_for_ms.as_ref() {
            if !remote_controlled {
                if let Some(ref nav) = nav_snap {
                    if let Some(mut restore) = take_pending_restore(&engine.pending_restore) {
                        if !state_snap.status.is_starting() {
                            restore.autoplay = false;
                        }
                        let mut st_sig = player_state;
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
                    }
                }
            }
            sync_engine_up_next(engine, &state_snap, nav_snap.as_ref(), &studio);
            sync_engine_media_session(
                engine,
                &state_snap,
                nav_snap.as_ref(),
                remote_controlled,
                false,
            );
        }
    });
}

#[cfg(feature = "web")]
pub(super) fn clear_web_audio(engine: &WebAudioEngine) {
    let next_gen = engine.bridge.clear();
    engine.load_gen.set(next_gen);
    *engine.loaded_track_id.borrow_mut() = None;
    *engine.js_preloaded_advance.borrow_mut() = None;
    engine.pending_seek_secs.set(None);
    engine.pending_transfer_seek.set(None);
    engine.pending_resume_play.borrow_mut().take();
    engine.checkpoint_play();
    engine.pending_restore_autoplay_gen.set(None);
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
pub(super) fn start_web_audio_restore(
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
        wait_for_play(*player_state);
        return;
    }

    let remote_active = is_remote_connect_device_active(
        &studio.connect_devices.peek(),
        &studio.local_device_id.peek(),
    );
    let should_autoplay = restore.autoplay && !remote_active;
    let is_disc = track.is_discovery || studio.is_pending_discovery_song(&track.id);
    let (rg_linear, _) = compute_web_effective_gain(&state_snap);
    let url = ui::subsonic_stream_url(nav, &track.id);
    let fallback_url = crate::audio_bridge::build_fallback_stream_url(nav, track);
    let suffix = crate::audio_bridge::resolve_track_suffix(track);
    let content_type = track.content_type.clone();
    let next_spec = crate::audio_bridge::build_next_track_spec(
        &state_snap,
        Some(nav),
        engine.bridge.origin(),
        |sid| studio.is_pending_discovery_song(sid),
    );
    let actions = crate::audio_bridge::build_media_actions(&state_snap, false);
    let artwork =
        crate::audio_bridge::build_bridge_artwork_entries(track, Some(nav), engine.bridge.origin());

    *engine.loaded_track_id.borrow_mut() = Some(track.id.clone());
    *engine.js_preloaded_advance.borrow_mut() = None;
    engine
        .pending_seek_secs
        .set((restore.position_secs > 0.0).then_some(restore.position_secs));

    let next_gen = engine.bridge.load_track(&crate::audio_bridge::BridgeLoadTrackSpec {
        track_id: track.id.clone(),
        url,
        fallback_url,
        suffix,
        content_type,
        title: track.title.trim().to_string(),
        artist: track.artist.trim().to_string(),
        album: track
            .album
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
        artwork,
        duration: track.duration_secs.map(f64::from).unwrap_or(0.0),
        autoplay: false,
        defer_autoplay_until_metadata: should_autoplay,
        seek_secs: (restore.position_secs > 0.0).then_some(restore.position_secs),
        is_discovery: is_disc,
        discovery_track_id: track.discovery_track_id.clone(),
        active_play: restore.active_play,
        restoring: true,
        volume: sanitize_volume(state_snap.volume),
        muted: state_snap.muted,
        rg_linear,
        replay_gain_active: state_snap.replay_gain_mode != ReplayGainMode::Off,
        // Page reload is not a user gesture: keep desktop GainNode uninitialized until play tap.
        allow_gain_graph: false,
        repeat_one: crate::audio_bridge::should_repeat_one(&state_snap),
        remote_controlled: false,
        next_track: next_spec,
        media_actions: actions,
    });
    engine.load_gen.set(next_gen);
    engine.checkpoint_play();
    engine
        .pending_restore_autoplay_gen
        .set(should_autoplay.then_some(next_gen));

    spawn_web_replay_gain_hydration(engine, &state_snap, Some(nav), *player_state, next_gen);

    if !should_autoplay {
        engine.bridge.pause();
        wait_for_play(*player_state);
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


/// Loads the current song again where it stopped, as the same listen.
#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn reload_web_audio_track(
    auth: Auth,
    engine: &WebAudioEngine,
    state: &PlayerState,
    nav: Option<&NavidromeSessionInfo>,
    player_state: &mut Signal<PlayerState>,
    studio: WebStudioContext,
    position_secs: f64,
) {
    let Some(track) = state.current_track.as_ref() else {
        return;
    };
    let is_disc = track.is_discovery || studio.is_pending_discovery_song(&track.id);
    let saved = engine.bridge.snapshot().active_play;
    if let Some(play) = saved.filter(|p| p.matches_song(Some(&track.id))) {
        *engine.pending_resume_play.borrow_mut() = Some((is_disc, Some(play)));
    }
    start_web_audio_track(
        auth,
        engine,
        track,
        is_disc,
        nav,
        player_state,
        studio,
        true,
        (position_secs > 0.0).then_some(position_secs),
    );
}

/// The first question where the music is got no answer, so a new attempt asks again.
#[cfg(feature = "web")]
fn ask_for_server_again(
    auth: Auth,
    engine: &WebAudioEngine,
    mut studio: WebStudioContext,
    player_state: Signal<PlayerState>,
) {
    let session = *studio.session_gen.peek();
    let asking = Rc::clone(&engine.asking_in_session);
    if asking.replace(Some(session)) == Some(session) {
        return;
    }
    spawn(async move {
        let answer = auth.call(api::get_client_bootstrap()).await;
        if *studio.session_gen.peek() != session {
            return;
        }
        asking.set(None);
        if let Some(boot) = answer.ok().filter(|boot| auth.peek_user_id().as_ref() == Some(&boot.user_id)) {
            studio.bootstrap.set(Some(boot));
        }
        fail_without_server(studio.bootstrap, player_state);
    });
}

#[cfg(feature = "web")]
#[allow(clippy::too_many_arguments)]
fn start_web_audio_track(
    auth: Auth,
    engine: &WebAudioEngine,
    track: &PlayerTrack,
    is_discovery: bool,
    nav: Option<&NavidromeSessionInfo>,
    player_state: &mut Signal<PlayerState>,
    studio: WebStudioContext,
    autoplay: bool,
    initial_seek_secs: Option<f64>,
) {
    let resume = engine.pending_resume_play.borrow_mut().take();
    let restoring = resume.is_some();
    let (was_preview, active_play) = resume.unwrap_or_default();
    let state_snap = player_state.peek().clone();
    if state_snap.offline_only && !track.is_offline_cached {
        clear_web_audio(engine);
        player_state.write().status = PlaybackStatus::Error(PlaybackFailure::OfflineOnly);
        return;
    }
    let Some(info) = nav else {
        clear_web_audio(engine);
        if studio.bootstrap.peek().is_some() {
            player_state.write().fail_playback(PlaybackFailure::NoServer);
            return;
        }
        // Soulbeet has not said yet where the music is. Its answer starts the song.
        if autoplay && !state_snap.status.is_starting() {
            player_state.write().status = PlaybackStatus::Loading;
        }
        *engine.pending_restore.borrow_mut() = Some(PendingRestore {
            active_play,
            track_id: track.id.clone(),
            position_secs: initial_seek_secs.unwrap_or(0.0),
            autoplay,
        });
        if *studio.bootstrap_loaded.peek() {
            ask_for_server_again(auth, engine, studio, *player_state);
        }
        return;
    };
    if track.id.is_empty() {
        clear_web_audio(engine);
        player_state.write().status = PlaybackStatus::Error(PlaybackFailure::NotReady);
        return;
    }

    let seek_secs = initial_seek_secs.filter(|s| s.is_finite() && *s > 0.0);
    let (rg_linear, _) = compute_web_effective_gain(&state_snap);
    let url = ui::subsonic_stream_url(info, &track.id);
    let fallback_url = crate::audio_bridge::build_fallback_stream_url(info, track);
    let suffix = crate::audio_bridge::resolve_track_suffix(track);
    let content_type = track.content_type.clone();
    let next_spec = crate::audio_bridge::build_next_track_spec(
        &state_snap,
        Some(info),
        engine.bridge.origin(),
        |sid| studio.is_pending_discovery_song(sid),
    );
    let actions = crate::audio_bridge::build_media_actions(&state_snap, false);
    let artwork =
        crate::audio_bridge::build_bridge_artwork_entries(track, Some(info), engine.bridge.origin());

    engine.pending_restore_autoplay_gen.set(None);
    engine.pending_seek_secs.set(seek_secs);
    *engine.loaded_track_id.borrow_mut() = Some(track.id.clone());
    *engine.js_preloaded_advance.borrow_mut() = None;

    let next_gen = engine.bridge.load_track(&crate::audio_bridge::BridgeLoadTrackSpec {
        track_id: track.id.clone(),
        url,
        fallback_url,
        suffix,
        content_type,
        title: track.title.trim().to_string(),
        artist: track.artist.trim().to_string(),
        album: track
            .album
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
        artwork,
        duration: track.duration_secs.map(f64::from).unwrap_or(0.0),
        autoplay,
        defer_autoplay_until_metadata: false,
        seek_secs,
        is_discovery: is_discovery || was_preview,
        discovery_track_id: track.discovery_track_id.clone(),
        active_play,
        restoring,
        volume: sanitize_volume(state_snap.volume),
        muted: state_snap.muted,
        rg_linear,
        replay_gain_active: state_snap.replay_gain_mode != ReplayGainMode::Off,
        allow_gain_graph: autoplay,
        repeat_one: crate::audio_bridge::should_repeat_one(&state_snap),
        remote_controlled: false,
        next_track: next_spec,
        media_actions: actions,
    });
    engine.load_gen.set(next_gen);

    spawn_web_replay_gain_hydration(engine, &state_snap, Some(info), *player_state, next_gen);

    if !autoplay {
        player_state.write().status = PlaybackStatus::Paused;
    }
}

