//! What happens after the current song failed: a few automatic attempts, then one cause that
//! stays until the listener acts.

use std::sync::atomic::Ordering;
use std::time::Duration;

use dioxus::prelude::*;
use soulbeet_i18n::Translator;
use ui::{
    playback_notice_label, AutomaticAttempts, PlaybackFailure, PlaybackNotice, PlaybackStatus,
    PlayerCommand, PlayerContext, PlayerState, Recovery,
};

use super::{
    apply_mpv_status_update, desktop_playback_status, reconcile_track_end, DesktopStudio,
    MediaKeyAction, MpvCommand, MpvEvent, TrackEndAction,
};

/// The status after mpv reported `mapped`, or `None` to keep the current one. Whether the song
/// should play is up to the listener: mpv reports loading for a song that waits as well. Loading
/// again is part of an attempt, and a source that is gone has nothing more to say.
pub(super) fn merge_mpv_status(
    current: &PlaybackStatus,
    mapped: &PlaybackStatus,
    same_load: bool,
) -> Option<PlaybackStatus> {
    let decided = [current, mapped].contains(&&PlaybackStatus::Paused);
    let waiting = matches!(
        current,
        PlaybackStatus::Recovering(_) | PlaybackStatus::Error(_)
    );
    let silent = matches!(
        mapped,
        PlaybackStatus::Idle | PlaybackStatus::Loading | PlaybackStatus::Buffering
    );
    if !same_load || decided || current == mapped || (waiting && silent) {
        return None;
    }
    Some(mapped.clone())
}

#[derive(Debug, PartialEq)]
enum AfterFailure {
    /// Only its last moment is missing.
    Ended,
    AttemptAfterMs(u32),
    Failed,
}

/// Where the song goes from here. An attempt the listener asked for is not followed by hidden
/// ones.
fn after_failure(
    status: &PlaybackStatus,
    attempts: &mut AutomaticAttempts,
    failure: PlaybackFailure,
    position_secs: f64,
    duration_secs: f64,
) -> AfterFailure {
    if *status == PlaybackStatus::Recovering(Recovery::Retry) || !status.is_active() {
        return AfterFailure::Failed;
    }
    if at_end(position_secs, duration_secs) {
        return AfterFailure::Ended;
    }
    match attempts.next_delay_ms(failure, position_secs) {
        Some(delay) => AfterFailure::AttemptAfterMs(delay),
        None => AfterFailure::Failed,
    }
}

fn at_end(position_secs: f64, duration_secs: f64) -> bool {
    duration_secs > 0.0 && position_secs >= duration_secs - 0.5
}

pub(super) fn media_key_toggles(action: &MediaKeyAction, status: &PlaybackStatus) -> bool {
    match action {
        MediaKeyAction::Play => status.needs_toggle(true),
        MediaKeyAction::Pause => status.needs_toggle(false),
        MediaKeyAction::Toggle => true,
        MediaKeyAction::Other(_) => false,
    }
}

/// Whether the attempt that waited for the load `attempt_gen` may start. Another song and sign-out
/// begin a newer load, and a pause changes the status.
fn attempt_is_due(
    status: &PlaybackStatus,
    attempt_gen: u64,
    current_gen: u64,
    another_device_plays: bool,
) -> bool {
    *status == PlaybackStatus::Recovering(Recovery::Automatic)
        && attempt_gen == current_gen
        && !another_device_plays
}

impl DesktopStudio {
    /// Whether mpv still holds the song that Play would resume.
    pub(super) fn has_live_source(&self) -> bool {
        *self.live_source_gen.peek() == Some(self.load_gen.peek().load(Ordering::SeqCst))
    }

    /// Whether a report about the load `load_gen` is about the current song. mpv plays the song
    /// before until it gets the new one.
    pub(super) fn is_live(&self, load_gen: u64) -> bool {
        self.has_live_source() && *self.live_source_gen.peek() == Some(load_gen)
    }

    /// Loads the current song again where it stopped, as the same listen.
    pub(super) fn reload_current_track(&mut self, mut player: PlayerContext) {
        let Some(track) = player.state_signal().peek().current_track.clone() else {
            return;
        };
        let mut position = *player.position_signal().peek();
        let duration = *player.duration_signal().peek();
        if at_end(position, duration) {
            position = 0.0;
            player.set_progress(position, duration);
        }
        let start = (position > 0.0).then_some(position);
        let prior = self.scrobbler.peek().active_for(Some(&track.id));
        self.load_track(player, track, false, start, prior.is_some(), prior);
    }

    /// What mpv reports about a song, apart from its place and its format.
    pub(super) fn mpv_reported(&mut self, player: PlayerContext, report: MpvEvent) {
        match report {
            MpvEvent::Failed { load_gen, failure } => {
                self.playback_failed(player, load_gen, failure);
            }
            MpvEvent::Ready(_) | MpvEvent::OutputsChanged => {}
            // Another device decides what plays, and the song on this one waits.
            _ if self.controlled_device_id.peek().is_some() => {}
            MpvEvent::StateChanged(state, load_gen) => {
                let mapped = desktop_playback_status(state);
                let same_load = load_gen == self.load_gen.peek().load(Ordering::SeqCst);
                let changed =
                    apply_mpv_status_update(&mut player.state_signal(), &mapped, same_load);
                let duration = *player.duration_signal().peek();
                self.playback_state(player, load_gen, mapped.is_playing(), duration);
                self.show_in_system_panel(player);
                if changed {
                    self.push_mini_snapshot(player);
                    if matches!(mapped, PlaybackStatus::Playing | PlaybackStatus::Idle) {
                        self.publish_connect_snapshot(player);
                    }
                }
            }
            MpvEvent::TrackEnded {
                load_gen,
                state,
                advanced_to,
            } => {
                let action = reconcile_track_end(
                    &player.state_signal().peek(),
                    self.load_gen.peek().load(Ordering::SeqCst),
                    load_gen,
                    advanced_to.as_deref(),
                );
                if action == TrackEndAction::Ignore {
                    return;
                }
                self.tick_play(player, false, 0.0);
                if action == TrackEndAction::Advance {
                    self.handle_gapless_advance(player, state);
                    return;
                }
                if action == TrackEndAction::StopAndReload {
                    self.send_mpv(MpvCommand::Stop);
                }
                self.apply_local_player_command(player, PlayerCommand::TrackEnded);
            }
            MpvEvent::Progress { .. } | MpvEvent::Telemetry(_) => {}
        }
    }

    /// Ends the load `load_gen` with its cause, or starts another attempt when a short wait can
    /// help. A pause, another song, sign-out or another device ends a waiting attempt.
    pub(super) fn playback_failed(
        &mut self,
        player: PlayerContext,
        load_gen: u64,
        failure: PlaybackFailure,
    ) {
        let live = *self.live_source_gen.peek();
        let stale = load_gen != self.load_gen.peek().load(Ordering::SeqCst);
        if live == Some(load_gen) || !stale {
            self.live_source_gen.set(None);
        }
        if stale || self.controlled_device_id.peek().is_some() {
            return;
        }
        if live.is_some_and(|other| other != load_gen) {
            self.send_mpv(MpvCommand::Stop);
        }
        self.tick_play(player, false, 0.0);
        let mut state = player.state_signal();
        let position = *player.position_signal().peek();
        let next = after_failure(
            &state.peek().status,
            &mut self.automatic_attempts.write(),
            failure,
            position,
            *player.duration_signal().peek(),
        );
        if next == AfterFailure::Ended {
            self.apply_local_player_command(player, PlayerCommand::TrackEnded);
            return;
        }
        if let AfterFailure::AttemptAfterMs(delay) = next {
            state.write().begin_automatic_attempt();
            let mut studio = *self;
            spawn(async move {
                tokio::time::sleep(Duration::from_millis(u64::from(delay))).await;
                let due = attempt_is_due(
                    &player.state_signal().peek().status,
                    load_gen,
                    studio.load_gen.peek().load(Ordering::SeqCst),
                    studio.controlled_device_id.peek().is_some(),
                );
                if due {
                    studio.reload_current_track(player);
                }
            });
        } else {
            state.write().fail_playback(failure);
        }
        self.show_in_system_panel(player);
        self.checkpoint_session(player, false);
        self.push_mini_snapshot(player);
        self.publish_connect_snapshot(player);
    }

    /// "No server connected" is over once an account or an answer brings a music server.
    pub(super) fn server_may_be_connected(&mut self, player: PlayerContext) {
        let answered = self
            .bootstrap
            .read()
            .as_ref()
            .is_some_and(|boot| boot.navidrome.is_some());
        let app_is_set_up = self.core.read().is_some();
        if app_is_set_up && (answered || self.config.peek().navidrome.is_some()) {
            self.reason_is_gone(player, PlaybackFailure::NoServer);
        }
    }

    /// `failure` stopped being true, so the song waits for Play like any other.
    pub(super) fn reason_is_gone(&mut self, player: PlayerContext, failure: PlaybackFailure) {
        let waits = |state: &PlayerState| state.status == PlaybackStatus::Error(failure);
        let saved = self
            .saved_local_player
            .peek()
            .as_ref()
            .is_some_and(|saved| waits(&saved.state));
        if saved {
            if let Some(saved) = self.saved_local_player.write().as_mut() {
                saved.state.forget_failure(failure);
            }
        }
        let shown = waits(&player.state_signal().peek());
        if shown {
            player.state_signal().write().forget_failure(failure);
            self.show_in_system_panel(player);
            self.push_mini_snapshot(player);
            self.publish_connect_snapshot(player);
        }
    }

    /// The song, its state and, while it does not play, the reason in place of the artist.
    pub(super) fn show_in_system_panel(&self, player: PlayerContext) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        let state = player.state_signal();
        let state = state.peek();
        let reason = state
            .playback_notice()
            .and_then(PlaybackNotice::failure)
            .map(|failure| {
                let t = Translator::new(
                    self.locale_ctx
                        .map(|ctx| *ctx.locale.peek())
                        .unwrap_or_default(),
                );
                playback_notice_label(t, PlaybackNotice::Failed(failure))
            });
        if let Ok(mut controls) = self.media_controls.peek().lock() {
            let Some(track) = state.current_track.as_ref() else {
                controls.clear();
                return;
            };
            controls.update_reason(track, reason);
            controls.update_playback(&state.status, *player.position_signal().peek());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    use client_core::models::{
        CachePolicy, ClientConfig, ConnectCommandDto, DevicePlatform, NavidromeCredentials,
    };
    use client_core::SoulbeetCore;
    use shared::client::{ClientBootstrap, ConnectDevice, ServerCapabilities};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::{mpsc, watch};
    use ui::{PendingDropItem, PlayerTrack, Removal};

    use super::super::{apply_connect_command, build_connect_snapshot_from_state};
    use super::*;
    use crate::audio_mpv::{MpvEngine, MpvPlaybackState, ReplayGainMode};
    use crate::waiting_removals::RemovalFile;

    #[test]
    fn mpv_reports_never_hide_an_attempt_or_its_cause() {
        use PlaybackStatus::*;
        let trying = Recovering(Recovery::Automatic);
        let retrying = Recovering(Recovery::Retry);
        let failed = Error(PlaybackFailure::Load);
        for current in [&trying, &retrying, &failed] {
            for quiet in [Idle, Loading, Buffering] {
                assert_eq!(merge_mpv_status(current, &quiet, true), None);
            }
        }
        for current in [&trying, &retrying, &failed, &Loading, &Playing] {
            assert_eq!(
                merge_mpv_status(current, &Playing, false),
                None,
                "an older song"
            );
        }
        assert_eq!(merge_mpv_status(&trying, &Playing, true), Some(Playing));
        assert_eq!(merge_mpv_status(&retrying, &Playing, true), Some(Playing));
        assert_eq!(merge_mpv_status(&Loading, &Playing, true), Some(Playing));
        assert_eq!(merge_mpv_status(&Playing, &Idle, true), Some(Idle));
        assert_eq!(merge_mpv_status(&Playing, &Playing, true), None);
    }

    #[test]
    fn mpv_never_decides_whether_a_song_should_play() {
        use PlaybackStatus::*;
        for report in [Idle, Loading, Buffering, Playing] {
            assert_eq!(merge_mpv_status(&Paused, &report, true), None);
        }
        for wanted in [Loading, Buffering, Playing, Recovering(Recovery::Retry)] {
            assert_eq!(merge_mpv_status(&wanted, &Paused, true), None);
        }
    }

    #[test]
    fn hidden_attempts_need_a_song_that_plays_and_no_retry_by_the_listener() {
        use PlaybackStatus::*;
        let server = PlaybackFailure::Server;
        let mut attempts = AutomaticAttempts::default();
        let mut next = |status: &PlaybackStatus, failure| {
            after_failure(status, &mut attempts, failure, 20.0, 200.0)
        };
        for quiet in [Recovering(Recovery::Retry), Paused, Idle] {
            assert_eq!(next(&quiet, server), AfterFailure::Failed, "{quiet:?}");
        }
        assert_eq!(
            next(&Playing, PlaybackFailure::Missing),
            AfterFailure::Failed
        );
        assert_eq!(next(&Playing, server), AfterFailure::AttemptAfterMs(1_000));
        let trying = Recovering(Recovery::Automatic);
        assert_eq!(next(&trying, server), AfterFailure::AttemptAfterMs(2_000));
        assert_eq!(next(&trying, server), AfterFailure::Failed, "then it stops");
    }

    #[test]
    fn media_keys_count_a_song_on_its_way_as_playing() {
        use PlaybackStatus::*;
        for status in [
            Playing,
            Loading,
            Buffering,
            Recovering(Recovery::Automatic),
            Recovering(Recovery::Retry),
        ] {
            assert!(
                !media_key_toggles(&MediaKeyAction::Play, &status),
                "{status:?}"
            );
            assert!(
                media_key_toggles(&MediaKeyAction::Pause, &status),
                "{status:?}"
            );
            assert!(
                media_key_toggles(&MediaKeyAction::Toggle, &status),
                "{status:?}"
            );
        }
        for status in [Idle, Paused, Error(PlaybackFailure::Load)] {
            assert!(
                media_key_toggles(&MediaKeyAction::Play, &status),
                "{status:?}"
            );
            assert!(
                !media_key_toggles(&MediaKeyAction::Pause, &status),
                "{status:?}"
            );
        }
    }

    macro_rules! studio {
        ($($plain:ident)*; $($field:ident: $value:expr,)*) => {
            DesktopStudio {
                $($plain: Signal::new(Default::default()),)*
                $($field: $value,)*
            }
        };
    }

    type Slot = Rc<RefCell<Option<(DesktopStudio, PlayerContext, mpsc::Receiver<MpvCommand>)>>>;

    /// The studio without a window, a server or sound. What it asks mpv for ends in a channel.
    #[component]
    fn Stage() -> Element {
        let notices = ui::use_notices();
        let config = use_signal(super::super::DesktopConfig::default);
        let server = super::super::use_desktop_server(config);
        let state = use_signal(PlayerState::default);
        let offline_only = ui::use_offline_only_memo(state);
        let collections = super::super::collections::use_collections();
        let undo = ui::use_undo_host();
        let decisions = ui::use_decisions_provider();
        let taken_music = ui::use_taken_music(state);
        let device_moves = ui::use_device_moves();
        let offline = super::super::offline_mode::use_offline_mode();
        let core = use_signal(|| None::<Arc<SoulbeetCore>>);
        let inbox = super::super::share_inbox::use_desktop_share_inbox(core);
        let one_star = super::super::one_star::use_one_star(core, undo);
        let kept_imports = ui::use_kept_imports();
        let slot = use_context::<Slot>();
        let player = use_hook(move || {
            let (mpv, commands) = mpsc::channel(64);
            let studio = studio! {
                bootstrap account_tasks local_files_failed http_client requested_library_tab
                activity_tab
                vibe_initial_filter vibe_editing_mix selected_playlist_id selected_album_id
                selected_artist_id share_modal share_submitting
                playlist_mutating search_seed_query active_drawer inspected_track cmdk_open
                mini_player_open mini_window mini_gen telemetry sync_status cache_stats playlists
                contextual_mixes discovery_progress devices_open
                discovery_generating discovery_progress_label discovery_progress_pct
                discovery_refresh_error discovery_poll_gen acquiring_tracks
                active_acquire_requests pending_acquire_events albums_asked
                acquired_tracks acquire_choices no_sure_source downloads_only auto_downloads
                transfers_snapshot connect_devices controlled_device_id saved_local_player
                remote_queue_offset told_curation known_picks left_devices last_seen_device
                guard_modal_track guard_modal_found guard_preview guard_loading
                inspector_sound_profile
                inspector_sound_profile_song_id inspector_sound_profile_loading
                inspector_sound_profile_error inspector_sound_profile_offline
                sound_profile_req_id library_revision mpv_error load_gen seek_gen
                prefetch_cancel session_writes pending_session pin_downloads connect_gen
                connect_cmd_gen connect_queue_edits transfers_gen transfers_supervisor_running
                volume_debounce_gen endless_in_flight endless_retry_after endless_empty_key
                resume_on_endless_append endless_settings_gen radio_req_gen media_controls
                scrobbler live_source_gen automatic_attempts library_preferences_revision
                discovery_history history_saving
                history_loaded history_fetch_failed history_drain_id preview_can_count taken_out
                telling heart_bumps pressed_hearts refreshing_favorites first_songs_link
                refused_acquires acquire_session transfers_refused;
                removal_file: Signal::new(RemovalFile::beside(Path::new("/dev/null/config.json"))),
                kept_imports: kept_imports,
                config: config,
                server: server,
                core: core,
                device_moves: device_moves,
                offline: offline,
                inbox: inbox,
                active_section: Signal::new(ui::StudioNavSection::Home),
                discover_panel: Signal::new(ui::DiscoverSubPanel::ForYou),
                storage_save: Signal::new(super::super::StorageSave::Idle),
                pending_drops: Signal::new(ui::PendingDropQueue::default()),
                collections: collections,
                undo: undo,
                one_star: one_star,
                decisions: decisions,
                taken_music: taken_music,
                connect_status: Signal::new(ui::ConnectHubStatus::Connecting),
                notices: notices,
                mpv_cmd_tx: Signal::new(Some(mpv)),
                endless_sync: Signal::new(super::super::EndlessSync::Loading),
                mini_snapshot_tx: Signal::new(Arc::new(watch::channel(Default::default()).0)),
                mini_action_tx: Signal::new(mpsc::unbounded_channel().0),
                locale_ctx: None,
            };
            let player = PlayerContext::new(
                state,
                Signal::new(0.0),
                Signal::new(0.0),
                offline_only,
                Callback::new(|_| ()),
            );
            *slot.borrow_mut() = Some((studio, player, commands));
            player
        });
        let silent = ui::ClipPlayer {
            start: use_callback(|_| ()),
            sound: use_callback(|_| ()),
            stop: use_callback(|_| ()),
        };
        let nobody = use_callback(|_| Box::pin(async { None }) as ui::Pending<_>);
        ui::use_clip_host(player, silent, || true, None, nobody);
        rsx! {}
    }

    struct Rig {
        dom: VirtualDom,
        studio: DesktopStudio,
        player: PlayerContext,
        mpv: mpsc::Receiver<MpvCommand>,
        core: Arc<SoulbeetCore>,
        _dir: tempfile::TempDir,
    }

    impl Rig {
        async fn new(music_server: &str) -> Self {
            Self::start(None, Some(credentials(music_server))).await
        }

        /// Signed in to Soulbeet, which has to say where the music is.
        async fn with_account(soulbeet: String) -> Self {
            Self::start(Some(soulbeet), None).await
        }

        async fn start(
            soulbeet_base_url: Option<String>,
            navidrome: Option<NavidromeCredentials>,
        ) -> Self {
            let slot = Slot::default();
            let mut dom = VirtualDom::new(Stage);
            dom.provide_root_context(slot.clone());
            dom.rebuild_in_place();
            let (studio, player, mpv) = slot.take().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let core = SoulbeetCore::init(ClientConfig {
                db_path: dir.path().join("test.db"),
                cache_dir: dir.path().join("cache"),
                cover_art_dir: dir.path().join("covers"),
                soulbeet_base_url,
                soulbeet_auth: None,
                navidrome,
                device_id: "test".into(),
                device_name: "Test".into(),
                platform: DevicePlatform::Desktop,
                offline_only: false,
                cache_policy: CachePolicy::default(),
            })
            .await
            .unwrap();
            let mut rig = Self {
                dom,
                studio,
                player,
                mpv,
                core: Arc::new(core),
                _dir: dir,
            };
            let core = rig.core.clone();
            rig.act(|studio, _| studio.core.set(Some(core)));
            rig
        }

        fn act(&mut self, run: impl FnOnce(&mut DesktopStudio, PlayerContext)) {
            let (mut studio, player) = (self.studio, self.player);
            self.dom.in_scope(ScopeId::APP, || run(&mut studio, player));
        }

        fn press(&mut self, command: PlayerCommand) {
            self.act(|studio, player| studio.handle_player_command(player, command));
        }

        /// Starts to control the kitchen, which plays, is paused or has nothing.
        fn control(&mut self, plays: Option<bool>) {
            let snapshot = plays.map(|is_playing| {
                serde_json::json!({
                    "song_id": "z", "title": "Kitchen", "artist": "Somebody",
                    "is_playing": is_playing, "position_ms": 1000, "duration_ms": 200000,
                    "queue_song_ids": ["z"], "queue_index": 0, "volume": 1.0, "updated_at_unix": 0,
                })
            });
            let kitchen: ConnectDevice = serde_json::from_value(serde_json::json!({
                "device_id": "kitchen", "name": "Kitchen", "platform": "android",
                "is_active": true, "last_seen_unix": 0, "snapshot": snapshot,
            }))
            .unwrap();
            self.act(|studio, player| {
                studio.enter_remote_control_mode(player, "kitchen".into(), &[kitchen]);
            });
        }

        fn fail(&mut self, failure: PlaybackFailure) {
            self.act(|studio, player| {
                let load_gen = studio.load_gen.peek().load(Ordering::SeqCst);
                studio.playback_failed(player, load_gen, failure);
            });
        }

        /// What mpv reports about the load `load_gen`.
        fn progress(&mut self, load_gen: u64, position: f64) {
            self.act(|studio, mut player| {
                if studio.is_live(load_gen) {
                    player.set_progress(position, 200.0);
                }
            });
        }

        fn load_gen(&self) -> u64 {
            self.dom.in_scope(ScopeId::APP, || {
                self.studio.load_gen.peek().load(Ordering::SeqCst)
            })
        }

        fn panel_artist(&self) -> String {
            let panel = self
                .dom
                .in_scope(ScopeId::APP, || self.studio.media_controls.peek().clone());
            let panel = panel.lock().unwrap();
            panel.artist().to_string()
        }

        fn state(&self) -> PlayerState {
            self.dom
                .in_scope(ScopeId::APP, || self.player.state_signal().peek().clone())
        }

        /// The start of each song that mpv was asked to load within `wait`.
        async fn loads(&mut self, wait: Duration) -> Vec<Option<f64>> {
            let end = tokio::time::Instant::now() + wait;
            while tokio::time::timeout_at(end, self.dom.wait_for_work())
                .await
                .is_ok()
            {
                self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
            }
            let mut starts = Vec::new();
            while let Ok(command) = self.mpv.try_recv() {
                if let MpvCommand::LoadTrack {
                    start_position_secs,
                    ..
                } = command
                {
                    starts.push(start_position_secs);
                }
            }
            starts
        }

        /// Lets the app go on until `done`.
        async fn until<T>(&mut self, done: impl std::future::Future<Output = T>) -> T {
            tokio::pin!(done);
            tokio::time::timeout(A_WHILE, async {
                loop {
                    tokio::select! {
                        value = &mut done => return value,
                        _ = self.dom.wait_for_work() => {
                            self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
                        }
                    }
                }
            })
            .await
            .expect("it never happened")
        }

        /// The start of the next song that mpv is asked to load, and whether it waits there.
        async fn next_load(&mut self) -> (Option<f64>, bool) {
            tokio::time::timeout(A_WHILE, async {
                loop {
                    tokio::select! {
                        Some(command) = self.mpv.recv() => {
                            if let MpvCommand::LoadTrack { start_paused, start_position_secs, .. } =
                                command
                            {
                                return (start_position_secs, start_paused);
                            }
                        }
                        _ = self.dom.wait_for_work() => {
                            self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
                        }
                    }
                }
            })
            .await
            .expect("mpv was never asked for a song")
        }

        /// Plays the first of two songs up to `position`.
        async fn play(&mut self, position: f64) {
            self.press(PlayerCommand::PlayQueue {
                tracks: ["a", "b"].map(song).to_vec(),
                start_index: 0,
            });
            assert_eq!(self.next_load().await, PLAYS);
            self.act(|_, mut player| {
                player.state_signal().write().status = PlaybackStatus::Playing;
                player.set_progress(position, 200.0);
            });
        }
    }

    /// 200 seconds of silence.
    fn silence() -> Vec<u8> {
        const RATE: u32 = 8_000;
        let bytes = RATE * 200;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + bytes).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1u16, 1].map(u16::to_le_bytes).concat());
        wav.extend([RATE, RATE].map(u32::to_le_bytes).concat());
        wav.extend([1u16, 8].map(u16::to_le_bytes).concat());
        wav.extend(b"data");
        wav.extend(bytes.to_le_bytes());
        wav.resize(wav.len() + bytes as usize, 128);
        wav
    }

    /// How the music server answers.
    #[derive(Default)]
    struct Music {
        up: AtomicBool,
        /// The last song that was asked for.
        song: Mutex<String>,
        /// Songs and the question where the music is wait for their answer.
        held: AtomicBool,
        asked: AtomicBool,
    }

    async fn music_server(music: Arc<Music>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let song = Arc::new(silence());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (music, song) = (music.clone(), song.clone());
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(socket.read_u8().await?);
                    }
                    let head = String::from_utf8_lossy(&head).to_lowercase();
                    let where_is_it = head.contains("/api/client/bootstrap");
                    if head.contains("stream") || where_is_it {
                        if let Some((_, id)) = head.split_once("&id=").or(head.split_once("?id=")) {
                            let id = id.split(['&', ' ']).next().unwrap_or_default();
                            *music.song.lock().unwrap() = id.to_string();
                        }
                        music.asked.store(true, Ordering::SeqCst);
                        while music.held.load(Ordering::SeqCst) {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    }
                    if where_is_it {
                        let here = answer(Some(&format!("http://{address}")));
                        let here = serde_json::to_string(&here).unwrap();
                        let length = here.len();
                        let answer = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                             Content-Length: {length}\r\nConnection: close\r\n\r\n{here}"
                        );
                        return socket.write_all(answer.as_bytes()).await;
                    }
                    if !music.up.load(Ordering::SeqCst) || !head.contains("stream") {
                        let refused = "HTTP/1.1 503 Service Unavailable\r\n\
                                       Content-Length: 0\r\nConnection: close\r\n\r\n";
                        return socket.write_all(refused.as_bytes()).await;
                    }
                    let from = head
                        .lines()
                        .find_map(|line| line.strip_prefix("range: bytes="))
                        .and_then(|range| range.split('-').next()?.parse::<usize>().ok())
                        .unwrap_or(0);
                    let (last, all, left) = (song.len() - 1, song.len(), song.len() - from);
                    let answer = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\n\
                         Content-Range: bytes {from}-{last}/{all}\r\n\
                         Content-Length: {left}\r\nConnection: close\r\n\r\n"
                    );
                    socket.write_all(answer.as_bytes()).await?;
                    socket.write_all(&song[from..]).await
                });
            }
        });
        format!("http://{address}")
    }

    /// The studio with the real mpv, without sound.
    struct Sound {
        rig: Rig,
        music: Arc<Music>,
        /// Whether mpv says that it plays.
        audible: bool,
        reports: mpsc::UnboundedReceiver<MpvEvent>,
        _mpv: MpvEngine,
    }

    impl Sound {
        async fn new(up: bool) -> Self {
            let music = Arc::new(Music::default());
            music.up.store(up, Ordering::SeqCst);
            let rig = Rig::new(&music_server(music.clone()).await).await;
            Self::start(rig, music)
        }

        fn start(mut rig: Rig, music: Arc<Music>) -> Self {
            let mut mpv = MpvEngine::new_headless(ReplayGainMode::Track).unwrap();
            let commands = mpv.command_sender();
            rig.act(|studio, _| studio.mpv_cmd_tx.set(Some(commands)));
            Self {
                rig,
                music,
                audible: false,
                reports: mpv.take_events().unwrap(),
                _mpv: mpv,
            }
        }

        /// Runs until `done`, at most for `wait`, and says each status on the way.
        async fn run(
            &mut self,
            wait: Duration,
            done: impl Fn(&PlaybackStatus) -> bool,
        ) -> Vec<PlaybackStatus> {
            let end = tokio::time::Instant::now() + wait;
            let mut seen = vec![self.rig.state().status];
            while !done(seen.last().unwrap()) {
                tokio::select! {
                    _ = tokio::time::sleep_until(end) => break,
                    Some(report) = self.reports.recv() => {
                        if let MpvEvent::StateChanged(state, _) = &report {
                            self.audible = *state == MpvPlaybackState::Playing;
                        }
                        self.rig.act(|studio, mut player| match report {
                            MpvEvent::Progress { load_gen, position_secs, duration_secs } => {
                                if studio.is_live(load_gen) {
                                    player.set_progress(position_secs, duration_secs);
                                }
                            }
                            report => studio.mpv_reported(player, report),
                        })
                    }
                    _ = self.rig.dom.wait_for_work() => {
                        self.rig.dom.render_immediate(&mut dioxus::core::NoOpMutations);
                    }
                }
                let now = self.rig.state().status;
                if seen.last() != Some(&now) {
                    seen.push(now);
                }
            }
            seen
        }

        async fn until(&mut self, done: impl Fn(&PlaybackStatus) -> bool) {
            let seen = self.run(A_WHILE, &done).await;
            assert!(done(seen.last().unwrap()), "{seen:?}");
        }

        /// Runs until mpv asked the music server for a song.
        async fn until_asked(&mut self) {
            let end = std::time::Instant::now() + A_WHILE;
            while !self.music.asked.swap(false, Ordering::SeqCst) {
                assert!(std::time::Instant::now() < end, "mpv never asked");
                self.run(Duration::from_millis(10), |_| false).await;
            }
        }

        /// The song waits, also while the server refuses it and after it is back.
        async fn stays_paused(&mut self) {
            let paused = vec![PlaybackStatus::Paused];
            assert_eq!(self.run(SOON, |_| false).await, paused);
            self.music.up.store(true, Ordering::SeqCst);
            let longer_than_an_attempt = Duration::from_millis(3_500);
            assert_eq!(self.run(longer_than_an_attempt, |_| false).await, paused);
            assert!(!self.audible, "mpv plays a paused song");
        }

        fn song(&self) -> String {
            self.rig.state().current_track.unwrap().id
        }
    }

    /// For something that has to come, however slow the machine is.
    const A_WHILE: Duration = Duration::from_secs(30);
    const SOON: Duration = Duration::from_millis(400);
    /// Longer than the wait before the first attempt.
    const AFTER_THE_WAIT: Duration = Duration::from_millis(1_400);
    /// A load from the beginning that starts at once.
    const PLAYS: (Option<f64>, bool) = (None, false);
    const NOWHERE: &str = "http://127.0.0.1:9";

    fn song(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            title: format!("Song {id}"),
            artist: "Night Drive".into(),
            duration_secs: Some(200),
            ..PlayerTrack::default()
        }
    }

    async fn expect_failed_load_then_retry(mut rig: Rig) {
        assert!(rig.loads(SOON).await.is_empty());
        assert_eq!(rig.state().status, PlaybackStatus::Error(PlaybackFailure::Load));
        rig.act(|studio, _| assert!(!studio.has_live_source()));

        let (tx, rx) = mpsc::channel(64);
        rig.mpv = rx;
        rig.act(|studio, _| studio.mpv_cmd_tx.set(Some(tx)));
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.next_load().await, PLAYS);
        rig.act(|studio, _| assert!(studio.has_live_source()));
    }

    #[tokio::test]
    async fn unavailable_player_at_startup_does_not_leave_the_song_loading() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.act(|studio, _| studio.mpv_cmd_tx.set(None));
        rig.press(PlayerCommand::PlayTrack(song("a")));
        expect_failed_load_then_retry(rig).await;
    }

    #[tokio::test]
    async fn unavailable_player_while_resolving_does_not_leave_the_song_loading() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.press(PlayerCommand::PlayTrack(song("a")));
        rig.mpv.close();
        expect_failed_load_then_retry(rig).await;
    }

    #[tokio::test]
    async fn a_saved_song_that_does_not_load_waits_for_play() {
        for start_position_ms in [80_000, 199_800] {
            let mut sound = Sound::new(false).await;
            sound.rig.press(PlayerCommand::LoadQueue {
                tracks: ["a", "b"].map(song).to_vec(),
                start_index: 0,
                start_position_ms,
                autoplay: false,
            });
            sound.stays_paused().await;
            assert_eq!(sound.song(), "a", "from {start_position_ms} ms");
            sound.rig.press(PlayerCommand::TogglePlayPause);
            sound.until(PlaybackStatus::is_playing).await;
        }
    }

    #[tokio::test]
    async fn the_song_after_a_removed_one_that_failed_waits_for_play() {
        let mut sound = Sound::new(false).await;
        sound.rig.press(PlayerCommand::PlayQueue {
            tracks: ["a", "b"].map(song).to_vec(),
            start_index: 0,
        });
        sound
            .until(|status| matches!(status, PlaybackStatus::Error(_)))
            .await;
        sound.rig.press(PlayerCommand::RemoveFromQueue(0));
        sound.stays_paused().await;
        assert_eq!(sound.song(), "b");
    }

    #[tokio::test]
    async fn the_song_after_a_removed_one_that_never_played_waits_for_play() {
        for up in [true, false] {
            let mut sound = Sound::new(up).await;
            sound.rig.press(PlayerCommand::EnqueueLast(song("a")));
            sound.rig.press(PlayerCommand::EnqueueLast(song("b")));
            sound.rig.press(PlayerCommand::RemoveFromQueue(0));
            sound.stays_paused().await;
            assert_eq!(sound.song(), "b");
            sound.rig.press(PlayerCommand::TogglePlayPause);
            sound.until(PlaybackStatus::is_playing).await;
        }
    }

    #[tokio::test]
    async fn next_on_the_last_song_ends_a_load_that_is_under_way() {
        for up in [true, false] {
            let mut sound = Sound::new(up).await;
            sound.music.held.store(up, Ordering::SeqCst);
            sound.rig.press(PlayerCommand::PlayQueue {
                tracks: vec![song("a")],
                start_index: 0,
            });
            if !up {
                let trying = PlaybackStatus::Recovering(Recovery::Automatic);
                sound.until(|status| *status == trying).await;
                sound.music.held.store(true, Ordering::SeqCst);
                sound.music.up.store(true, Ordering::SeqCst);
                sound.music.asked.store(false, Ordering::SeqCst);
            }
            sound.until_asked().await;
            sound.rig.press(PlayerCommand::Next);
            sound.music.held.store(false, Ordering::SeqCst);
            sound.stays_paused().await;
        }
    }

    #[tokio::test]
    async fn mpv_pauses_whatever_the_last_song_was_doing_at_next() {
        for status in [
            PlaybackStatus::Loading,
            PlaybackStatus::Buffering,
            PlaybackStatus::Recovering(Recovery::Automatic),
            PlaybackStatus::Recovering(Recovery::Retry),
            PlaybackStatus::Playing,
        ] {
            let mut rig = Rig::new(NOWHERE).await;
            rig.press(PlayerCommand::PlayTrack(song("a")));
            assert_eq!(rig.next_load().await, PLAYS);
            let doing = status.clone();
            rig.act(|_, player| player.state_signal().write().status = doing);
            rig.press(PlayerCommand::Next);
            assert_eq!(rig.state().status, PlaybackStatus::Paused);
            let mut asked = std::iter::from_fn(|| rig.mpv.try_recv().ok());
            assert!(asked.any(|c| matches!(c, MpvCommand::Pause)), "{status:?}");
        }
    }

    #[tokio::test]
    async fn a_paused_song_that_is_moved_to_its_end_starts_nothing() {
        let mut sound = Sound::new(true).await;
        sound.rig.press(PlayerCommand::PlayQueue {
            tracks: ["a", "b"].map(song).to_vec(),
            start_index: 0,
        });
        sound.until(PlaybackStatus::is_playing).await;
        sound.rig.press(PlayerCommand::TogglePlayPause);
        sound.rig.press(PlayerCommand::Seek(200.0));
        sound.stays_paused().await;
    }

    #[tokio::test]
    async fn the_end_of_a_song_paused_at_that_moment_starts_nothing() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(199.9).await;
        let load_gen = rig.load_gen();
        rig.press(PlayerCommand::TogglePlayPause);
        rig.act(|studio, player| {
            let ended = MpvEvent::TrackEnded {
                load_gen,
                state: MpvPlaybackState::Idle,
                advanced_to: None,
            };
            studio.mpv_reported(player, ended);
        });
        assert_eq!(rig.state().current_track.unwrap().id, "b");
        assert_eq!(rig.state().status, PlaybackStatus::Paused);
        assert_eq!(rig.next_load().await, (None, true), "it waits for Play");
    }

    #[tokio::test]
    async fn an_attempt_starts_once_where_the_song_stopped() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(80.0).await;
        let failed = std::time::Instant::now();
        rig.fail(PlaybackFailure::Server);
        assert_eq!(rig.state().playback_notice(), Some(PlaybackNotice::Trying));
        assert_eq!(rig.next_load().await, (Some(80.0), false));
        assert!(failed.elapsed() >= Duration::from_millis(990), "it waited");
        assert!(rig.loads(AFTER_THE_WAIT).await.is_empty(), "once");
        rig.fail(PlaybackFailure::Missing);
        assert_eq!(
            rig.state().status,
            PlaybackStatus::Error(PlaybackFailure::Missing)
        );
    }

    #[tokio::test]
    async fn a_song_never_starts_at_the_place_of_the_one_before() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(150.0).await;
        let before = rig.load_gen();
        rig.press(PlayerCommand::PlayTrack(song("b")));
        rig.progress(before, 150.2);
        assert_eq!(rig.next_load().await, PLAYS);
        rig.progress(before, 150.4);
        rig.fail(PlaybackFailure::Server);
        assert_eq!(rig.next_load().await, PLAYS);
        rig.progress(rig.load_gen(), 2.0);
        rig.fail(PlaybackFailure::Load);
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.next_load().await, (Some(2.0), false));
    }

    #[tokio::test]
    async fn a_waiting_attempt_ends_with_a_pause_another_song_sign_out_or_another_device() {
        for (name, command) in [
            ("pause", PlayerCommand::TogglePlayPause),
            ("another song", PlayerCommand::Next),
            ("sign-out", PlayerCommand::ClearQueue),
        ] {
            let mut rig = Rig::new(NOWHERE).await;
            rig.play(80.0).await;
            rig.fail(PlaybackFailure::Server);
            let another_song = command == PlayerCommand::Next;
            rig.press(command);
            if another_song {
                assert_eq!(rig.next_load().await, PLAYS);
            }
            assert!(rig.loads(AFTER_THE_WAIT).await.is_empty(), "{name}");
        }
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(80.0).await;
        rig.fail(PlaybackFailure::Server);
        rig.act(|studio, _| studio.controlled_device_id.set(Some("kitchen".into())));
        assert!(rig.loads(AFTER_THE_WAIT).await.is_empty(), "another device");
    }

    #[tokio::test]
    async fn a_late_failure_of_the_song_that_was_left_takes_nothing_from_the_next_one() {
        let another_queue = PlayerCommand::PlayQueue {
            tracks: vec![song("b")],
            start_index: 0,
        };
        for (name, leave) in [
            ("next", PlayerCommand::Next),
            ("a tap in the queue", PlayerCommand::SelectQueueIndex(1)),
            ("a removal", PlayerCommand::RemoveFromQueue(0)),
            ("another queue", another_queue),
        ] {
            for failure in [PlaybackFailure::Server, PlaybackFailure::Load] {
                let mut rig = Rig::new(NOWHERE).await;
                rig.play(80.0).await;
                let left = rig.load_gen();
                rig.press(leave.clone());
                for mpv_has_the_next_song in [false, true] {
                    if mpv_has_the_next_song {
                        assert_eq!(rig.next_load().await, PLAYS, "{name}, {failure:?}");
                    }
                    rig.act(|studio, player| {
                        let late = MpvEvent::Failed {
                            load_gen: left,
                            failure,
                        };
                        studio.mpv_reported(player, late);
                    });
                    let state = rig.state();
                    assert_eq!(state.status, PlaybackStatus::Loading, "{name}, {failure:?}");
                    assert_eq!(state.current_track.unwrap().id, "b", "{name}, {failure:?}");
                }
                rig.act(|studio, _| assert!(studio.has_live_source(), "{name}, {failure:?}"));
            }
        }
    }

    #[tokio::test]
    async fn a_song_that_breaks_in_its_last_moment_makes_room_for_the_next() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(199.8).await;
        rig.fail(PlaybackFailure::Server);
        assert_eq!(rig.state().current_track.unwrap().id, "b");
        assert_eq!(rig.next_load().await, PLAYS);
        assert!(rig.loads(AFTER_THE_WAIT).await.is_empty());
    }

    #[tokio::test]
    async fn play_after_the_last_song_starts_it_again() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(20.0).await;
        rig.press(PlayerCommand::SelectQueueIndex(1));
        assert_eq!(rig.next_load().await, PLAYS);
        rig.act(|_, player| player.state_signal().write().status = PlaybackStatus::Playing);
        rig.press(PlayerCommand::TrackEnded);
        assert_eq!(rig.state().status, PlaybackStatus::Paused);
        assert!(rig.loads(SOON).await.is_empty());
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.next_load().await, PLAYS);
    }

    /// The song of last time, paused at 50 seconds.
    fn last_time() -> PlayerCommand {
        PlayerCommand::LoadQueue {
            tracks: ["a", "b"].map(song).to_vec(),
            start_index: 0,
            start_position_ms: 50_000,
            autoplay: false,
        }
    }

    #[tokio::test]
    async fn a_paused_song_waits_here_whatever_the_controlled_device_does() {
        for kitchen_plays in [Some(true), Some(false), None] {
            let music = Arc::new(Music::default());
            music.held.store(true, Ordering::SeqCst);
            let mut rig = Rig::with_account(music_server(music.clone()).await).await;
            rig.press(last_time());
            rig.press(PlayerCommand::Seek(70.0));
            rig.until(async {
                while !music.asked.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await;
            rig.control(kitchen_plays);
            music.held.store(false, Ordering::SeqCst);
            let load = rig.next_load().await;
            assert_eq!(
                load,
                (Some(70.0), true),
                "the kitchen plays: {kitchen_plays:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_paused_song_plays_at_a_press_after_another_device_was_controlled() {
        for kitchen_plays in [Some(true), Some(false), None] {
            let music = Arc::new(Music::default());
            music.up.store(true, Ordering::SeqCst);
            music.held.store(true, Ordering::SeqCst);
            let rig = Rig::with_account(music_server(music.clone()).await).await;
            let mut sound = Sound::start(rig, music);
            sound.rig.press(last_time());
            sound.until_asked().await;
            sound.rig.control(kitchen_plays);
            sound.music.held.store(false, Ordering::SeqCst);
            sound.until_asked().await;
            sound.run(SOON, |_| false).await;
            assert!(!sound.audible, "the kitchen plays: {kitchen_plays:?}");
            sound
                .rig
                .act(|studio, player| studio.set_controlled_device(player, None));
            assert_eq!(sound.run(SOON, |_| false).await, [PlaybackStatus::Paused]);
            assert!(!sound.audible, "it waits for Play");
            sound.rig.press(PlayerCommand::TogglePlayPause);
            let end = std::time::Instant::now() + A_WHILE;
            while !sound.audible {
                assert!(std::time::Instant::now() < end, "Play is not heard");
                sound.run(Duration::from_millis(20), |_| false).await;
            }
            assert_eq!(sound.rig.state().status, PlaybackStatus::Playing);
            let place = sound
                .rig
                .dom
                .in_scope(ScopeId::APP, || *sound.rig.player.position_signal().peek());
            // mpv rounds to a sample.
            assert!(place > 49.9, "it starts at {place}");
        }
    }

    #[tokio::test]
    async fn the_place_of_a_song_dropped_elsewhere_never_goes_to_the_next_one() {
        let music = Arc::new(Music::default());
        music.held.store(true, Ordering::SeqCst);
        let mut rig = Rig::with_account(music_server(music.clone()).await).await;
        rig.press(last_time());
        rig.until(async {
            while !music.asked.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        rig.control(Some(true));
        rig.act(|studio, _| studio.take_out_of_saved_player("a"));
        music.held.store(false, Ordering::SeqCst);
        let loads = rig.loads(SOON).await;
        assert!(loads.is_empty(), "the late address of the dropped song: {loads:?}");

        rig.act(|studio, player| studio.set_controlled_device(player, None));
        assert_eq!(rig.state().current_track.unwrap().id, "b");
        assert_eq!(rig.state().status, PlaybackStatus::Paused);
        assert!(rig.loads(SOON).await.is_empty(), "it waits for Play");
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.next_load().await, PLAYS, "from its beginning");
    }

    #[tokio::test]
    async fn play_is_the_song_that_stands_here_after_the_one_before_it_was_dropped_elsewhere() {
        // Another device says that the song is gone, it was deleted with its album, or this app
        // waits for Undo.
        for (is_deleted, undo_is_open) in [(false, false), (true, false), (false, true)] {
            let mut sound = Sound::new(true).await;
            sound.rig.press(last_time());
            sound.until_asked().await;
            sound.run(SOON, |_| false).await;
            assert!(sound.rig.dom.in_scope(ScopeId::APP, || sound.rig.studio.has_live_source()));
            sound.rig.control(Some(true));
            sound.rig.act(|studio, player| {
                if is_deleted {
                    player.song_is_gone("a");
                } else if undo_is_open {
                    let dropped = PendingDropItem::from(&song("a"));
                    studio.pending_drops.write().hide(dropped, Removal::Drop);
                } else {
                    studio.take_out_of_saved_player("a");
                }
            });
            sound.rig.act(|studio, player| studio.set_controlled_device(player, None));
            sound.run(SOON, |_| false).await;
            assert!(!sound.audible, "it waits for Play");
            assert_eq!(sound.rig.state().current_track.unwrap().id, "b");
            // mpv holds the dropped song, and may have asked for the next one ahead of time.
            sound.music.song.lock().unwrap().clear();
            sound.rig.press(PlayerCommand::TogglePlayPause);
            let end = std::time::Instant::now() + A_WHILE;
            while !sound.audible {
                assert!(std::time::Instant::now() < end, "Play is not heard");
                sound.run(Duration::from_millis(20), |_| false).await;
            }
            assert_eq!(*sound.music.song.lock().unwrap(), "b", "undo is open: {undo_is_open}");
        }
    }

    #[tokio::test]
    async fn play_and_pause_from_another_device_say_what_they_want() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(80.0).await;
        rig.fail(PlaybackFailure::Server);
        let core = rig.core.clone();
        let send = |rig: &mut Rig, command| {
            let core = core.clone();
            rig.act(|studio, player| apply_connect_command(*studio, player, core, 0, command));
        };
        send(&mut rig, ConnectCommandDto::Play);
        assert_eq!(rig.state().playback_notice(), Some(PlaybackNotice::Trying));
        let snapshot = build_connect_snapshot_from_state(&rig.state(), 80.0, 200.0, 0);
        assert!(snapshot.is_playing, "the other device offers Pause");
        send(&mut rig, ConnectCommandDto::Pause);
        assert_eq!(rig.state().status, PlaybackStatus::Paused);
        assert!(rig.loads(AFTER_THE_WAIT).await.is_empty());
    }

    #[tokio::test]
    async fn a_song_from_another_device_is_not_the_album_that_was_started_here() {
        let mut rig = Rig::new(NOWHERE).await;
        sqlx::query("INSERT INTO tracks (id, title, artist_name, album_name, updated_at) VALUES ('b', 'B', 'C', 'D', 1)")
            .execute(rig.core.pool())
            .await
            .unwrap();
        let mut there = PlayerState::default();
        there.hydrate_restored_session(vec![song("b")], 0, PlaybackStatus::Playing);
        let commands = [
            ConnectCommandDto::LoadQueue {
                song_ids: vec!["b".into()],
                start_index: 0,
                start_position_ms: 0,
                autoplay: true,
            },
            ConnectCommandDto::TransferPlayback {
                from_device_id: "phone".into(),
                snapshot: build_connect_snapshot_from_state(&there, 0.0, 200.0, 0),
                move_id: None,
            },
        ];
        for command in commands {
            rig.act(|_, player| player.play_queue(["a", "b"].map(song).to_vec(), 0));
            rig.play(10.0).await;
            rig.act(|_, player| {
                player.set_album_source(Some("album".into()));
                assert!(player.album_in_player("album").is_here());
            });
            let core = rig.core.clone();
            rig.act(|studio, player| apply_connect_command(*studio, player, core, 0, command));
            rig.next_load().await;
            assert_eq!(rig.state().queue.len(), 1);
            rig.act(|_, player| assert!(!player.album_in_player("album").is_here()));
        }
    }

    #[tokio::test]
    async fn a_radio_of_its_songs_is_not_the_album() {
        let mut rig = Rig::new(NOWHERE).await;
        sqlx::query("INSERT INTO tracks (id, title, artist_name, album_name, updated_at) VALUES ('a', 'A', 'C', 'D', 1), ('b', 'B', 'C', 'D', 1)")
            .execute(rig.core.pool())
            .await
            .unwrap();
        for is_sent in [false, true] {
            rig.act(|_, player| player.play_queue(["a", "b"].map(song).to_vec(), 0));
            rig.play(10.0).await;
            rig.act(|_, player| player.set_album_source(Some("album".into())));
            let core = rig.core.clone();
            rig.act(|studio, player| {
                if is_sent {
                    let radio = ConnectCommandDto::ReplaceUpcoming { song_ids: vec!["b".into()] };
                    apply_connect_command(*studio, player, core, 0, radio);
                } else {
                    studio.start_local_radio(player, song("a"));
                }
            });
            while rig.state().source_album_id.is_some() {
                assert!(rig.loads(SOON).await.is_empty());
            }
            let queue: Vec<_> = rig.state().queue.into_iter().map(|song| song.id).collect();
            assert_eq!(queue, ["a", "b"]);
            rig.act(|_, player| {
                assert!(!player.album_in_player("album").is_here(), "sent: {is_sent}");
            });
        }
    }

    #[tokio::test]
    async fn a_card_pauses_what_another_device_plays_after_an_album_here() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(10.0).await;
        rig.act(|_, player| player.set_album_source(Some("album".into())));
        rig.control(Some(true));
        let card = ui::resume::Card {
            point: shared::resume::ResumePoint {
                collection_id: "kitchen album".into(),
                song_id: "z".into(),
                ..Default::default()
            },
            title: "Kitchen".into(),
            subtitle: String::new(),
            cover: None,
            slug: None,
        };
        rig.act(|_, player| assert!(card.current(player)));
        rig.act(|studio, player| studio.set_controlled_device(player, None));
        assert_eq!(rig.state().source_album_id.as_deref(), Some("album"), "for ReplayGain");
    }

    #[tokio::test]
    async fn a_pause_from_another_device_counts_while_the_music_waits_for_a_clip() {
        use shared::clips::{Clip, ClipAddress, ClipPhase};

        let mut rig = Rig::new(NOWHERE).await;
        rig.play(80.0).await;
        let core = rig.core.clone();
        rig.act(|studio, player| {
            let host = use_context::<ui::ClipHost>();
            host.tap("x", Clip { address: ClipAddress::new("https://clips.example.test/1".into()), seconds: 30, other_edition: None });
            player.state_signal().write().status = PlaybackStatus::Paused;
            assert_ne!(host.phase("x"), ClipPhase::Idle);
            apply_connect_command(*studio, player, core, 0, ConnectCommandDto::Pause);
            assert_eq!(host.phase("x"), ClipPhase::Idle);
        });
    }

    fn credentials(music_server: &str) -> NavidromeCredentials {
        NavidromeCredentials {
            base_url: music_server.into(),
            username: "listener".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "token".into(),
            api_version: "1.16.1".into(),
            client_name: "test".into(),
        }
    }

    fn answer(music_server: Option<&str>) -> ClientBootstrap {
        serde_json::from_value(serde_json::json!({
            "user_id": "1",
            "username": "listener",
            "is_admin": false,
            "navidrome": music_server.map(credentials),
            "capabilities": ServerCapabilities::default(),
            "promote_threshold": 4,
            "auto_delete_enabled": false,
            "discovery_enabled": false,
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_connected_server_makes_it_an_ordinary_paused_song() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.act(|studio, _| studio.core.set(None));
        rig.press(PlayerCommand::PlayTrack(song("a")));
        assert_eq!(
            rig.state().status,
            PlaybackStatus::Error(PlaybackFailure::NoServer)
        );
        let core = rig.core.clone();
        rig.act(|studio, player| {
            studio.core.set(Some(core));
            studio.reason_is_gone(player, PlaybackFailure::OfflineOnly);
            studio.bootstrap.set(Some(answer(None)));
            studio.server_may_be_connected(player);
        });
        assert_eq!(
            rig.state().status,
            PlaybackStatus::Error(PlaybackFailure::NoServer),
            "an answer without a music server changes nothing"
        );
        rig.act(|studio, player| {
            studio.bootstrap.set(Some(answer(Some(NOWHERE))));
            studio.server_may_be_connected(player);
        });
        assert_eq!(rig.state().status, PlaybackStatus::Paused);
        assert!(rig.loads(SOON).await.is_empty(), "no music without a press");
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.next_load().await, PLAYS);
    }

    #[tokio::test]
    async fn a_late_cover_leaves_the_reason_in_the_system_panel() {
        let covers = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut rig = Rig::new(&format!("http://{}", covers.local_addr().unwrap())).await;
        rig.press(PlayerCommand::PlayTrack(PlayerTrack {
            cover_art_id: Some("cover".into()),
            ..song("a")
        }));
        assert_eq!(rig.next_load().await, PLAYS);
        let (request, _) = rig.until(covers.accept()).await.unwrap();
        rig.fail(PlaybackFailure::Missing);
        drop((request, covers));
        rig.loads(SOON).await;
        assert_eq!(rig.panel_artist(), "Removed from library");
    }

    #[tokio::test]
    async fn the_system_panel_follows_the_song_and_ends_with_the_queue() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(80.0).await;
        let load_gen = rig.load_gen();
        for id in ["a", "b"] {
            rig.act(|studio, player| {
                studio.cover_is_ready(player, song(id), load_gen, Some(id.into()));
                let panel = studio.media_controls.peek();
                let cover = panel.lock().unwrap().cover().map(PathBuf::from);
                assert_eq!(cover, Some("a".into()), "after the cover of {id}");
            });
        }

        for end in [
            PlayerCommand::ClearQueue,
            PlayerCommand::RemoveTrackFromQueue("a".into()),
        ] {
            let mut rig = Rig::new(NOWHERE).await;
            rig.press(PlayerCommand::PlayTrack(song("a")));
            assert_eq!(rig.next_load().await, PLAYS);
            rig.fail(PlaybackFailure::Missing);
            assert_eq!(rig.panel_artist(), "Removed from library");
            rig.press(end);
            assert_eq!(rig.panel_artist(), "");
        }
    }
}
