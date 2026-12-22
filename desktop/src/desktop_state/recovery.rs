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

use super::{DesktopStudio, MediaKeyAction, MpvCommand};

/// The status after mpv reported `mapped`, or `None` to keep the current one. Loading again is
/// part of an attempt, and a source that is gone has nothing more to say.
pub(super) fn merge_mpv_status(
    current: &PlaybackStatus,
    mapped: &PlaybackStatus,
    same_load: bool,
) -> Option<PlaybackStatus> {
    let waiting = matches!(
        current,
        PlaybackStatus::Recovering(_) | PlaybackStatus::Error(_)
    );
    let silent = matches!(
        mapped,
        PlaybackStatus::Idle | PlaybackStatus::Loading | PlaybackStatus::Buffering
    );
    if current == mapped || (waiting && (silent || !same_load)) {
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
            if let Some(track) = state.current_track.as_ref() {
                controls.update_reason(track, reason);
            }
            controls.update_playback(&state.status, *player.position_signal().peek());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use client_core::models::{
        CachePolicy, ClientConfig, ConnectCommandDto, DevicePlatform, NavidromeCredentials,
    };
    use client_core::SoulbeetCore;
    use tokio::sync::{mpsc, watch};
    use ui::PlayerTrack;

    use super::super::{apply_connect_command, build_connect_snapshot_from_state};
    use super::*;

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
            assert_eq!(
                merge_mpv_status(current, &Playing, false),
                None,
                "an older song"
            );
        }
        assert_eq!(merge_mpv_status(&trying, &Playing, true), Some(Playing));
        assert_eq!(merge_mpv_status(&retrying, &Paused, true), Some(Paused));
        assert_eq!(merge_mpv_status(&Loading, &Playing, true), Some(Playing));
        assert_eq!(merge_mpv_status(&Playing, &Idle, true), Some(Idle));
        assert_eq!(merge_mpv_status(&Playing, &Playing, true), None);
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
        let slot = use_context::<Slot>();
        use_hook(move || {
            let (mpv, commands) = mpsc::channel(64);
            let studio = studio! {
                bootstrap core account_tasks core_error http_client requested_library_tab
                vibe_initial_filter vibe_editing_mix selected_playlist_id selected_album_id
                selected_artist_id add_to_playlist_track share_modal share_submitting
                playlist_mutating search_seed_query active_drawer inspected_track cmdk_open
                mini_player_open mini_window mini_gen telemetry sync_status cache_stats playlists
                contextual_mixes discovery_progress in_flight_triage optimistic_kept
                discovery_generating discovery_progress_label discovery_progress_pct
                discovery_refresh_error discovery_poll_gen acquiring_tracks
                active_acquire_requests pending_acquire_events downloading_albums
                transfers_snapshot connect_devices controlled_device_id saved_local_player
                remote_queue_offset auto_control_dismissed_for last_seen_active_device_id
                guard_modal_track guard_preview guard_loading inspector_sound_profile
                inspector_sound_profile_song_id inspector_sound_profile_loading
                inspector_sound_profile_error inspector_sound_profile_offline
                sound_profile_req_id library_revision mpv_error load_gen seek_gen
                prefetch_cancel session_writes pending_session pin_downloads connect_gen
                connect_cmd_gen connect_queue_edits transfers_gen transfers_supervisor_running
                volume_debounce_gen endless_in_flight endless_retry_after endless_empty_key
                resume_on_endless_append endless_settings_gen radio_req_gen media_controls
                scrobbler live_source_gen automatic_attempts discovery_history history_saving
                history_loaded history_fetch_failed history_drain_id preview_can_count;
                config: config,
                server: server,
                active_section: Signal::new(ui::StudioNavSection::Home),
                discover_panel: Signal::new(ui::DiscoverSubPanel::ForYou),
                storage_save: Signal::new(super::super::StorageSave::Idle),
                pending_drops: Signal::new(ui::PendingDropQueue::new()),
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
        });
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
                soulbeet_base_url: None,
                soulbeet_auth: None,
                navidrome: Some(NavidromeCredentials {
                    base_url: music_server.into(),
                    username: "listener".into(),
                    subsonic_salt: "salt".into(),
                    subsonic_token: "token".into(),
                    api_version: "1.16.1".into(),
                    client_name: "test".into(),
                }),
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

        /// Plays the first of two songs up to `position`.
        async fn play(&mut self, position: f64) {
            self.press(PlayerCommand::PlayQueue {
                tracks: ["a", "b"].map(song).to_vec(),
                start_index: 0,
            });
            assert_eq!(self.loads(SOON).await, [None]);
            self.act(|_, mut player| {
                player.state_signal().write().status = PlaybackStatus::Playing;
                player.set_progress(position, 200.0);
            });
        }
    }

    const SOON: Duration = Duration::from_millis(400);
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

    #[tokio::test]
    async fn an_attempt_starts_once_where_the_song_stopped() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(80.0).await;
        rig.fail(PlaybackFailure::Server);
        assert_eq!(rig.state().playback_notice(), Some(PlaybackNotice::Trying));
        assert!(rig.loads(SOON).await.is_empty(), "not yet");
        assert_eq!(rig.loads(Duration::from_millis(1_000)).await, [Some(80.0)]);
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
        assert_eq!(rig.loads(SOON).await, [None]);
        rig.progress(before, 150.4);
        rig.fail(PlaybackFailure::Server);
        assert_eq!(rig.loads(Duration::from_millis(1_400)).await, [None]);
        rig.progress(rig.load_gen(), 2.0);
        rig.fail(PlaybackFailure::Load);
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.loads(SOON).await, [Some(2.0)]);
    }

    #[tokio::test]
    async fn a_waiting_attempt_ends_with_a_pause_another_song_sign_out_or_another_device() {
        let after_the_wait = Duration::from_millis(1_400);
        for (name, command, loads) in [
            ("pause", PlayerCommand::TogglePlayPause, 0),
            ("another song", PlayerCommand::Next, 1),
            ("sign-out", PlayerCommand::ClearQueue, 0),
        ] {
            let mut rig = Rig::new(NOWHERE).await;
            rig.play(80.0).await;
            rig.fail(PlaybackFailure::Server);
            rig.press(command);
            let starts = rig.loads(after_the_wait).await;
            assert_eq!(starts, vec![None; loads], "{name}");
        }
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(80.0).await;
        rig.fail(PlaybackFailure::Server);
        rig.act(|studio, _| studio.controlled_device_id.set(Some("kitchen".into())));
        assert!(rig.loads(after_the_wait).await.is_empty(), "another device");
    }

    #[tokio::test]
    async fn a_song_that_breaks_in_its_last_moment_makes_room_for_the_next() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(199.8).await;
        rig.fail(PlaybackFailure::Server);
        assert_eq!(rig.state().current_track.unwrap().id, "b");
        assert_eq!(rig.loads(Duration::from_millis(1_400)).await, [None]);
    }

    #[tokio::test]
    async fn play_after_the_last_song_starts_it_again() {
        let mut rig = Rig::new(NOWHERE).await;
        rig.play(20.0).await;
        rig.press(PlayerCommand::SelectQueueIndex(1));
        assert_eq!(rig.loads(SOON).await, [None]);
        rig.act(|_, player| player.state_signal().write().status = PlaybackStatus::Playing);
        rig.press(PlayerCommand::TrackEnded);
        assert_eq!(rig.state().status, PlaybackStatus::Paused);
        assert!(rig.loads(SOON).await.is_empty());
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.loads(SOON).await, [None]);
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
        assert!(rig.loads(Duration::from_millis(1_400)).await.is_empty());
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
        });
        assert_eq!(
            rig.state().status,
            PlaybackStatus::Error(PlaybackFailure::NoServer),
            "another reason stays"
        );
        rig.act(|studio, player| studio.reason_is_gone(player, PlaybackFailure::NoServer));
        assert_eq!(rig.state().status, PlaybackStatus::Paused);
        assert!(rig.loads(SOON).await.is_empty(), "no music without a press");
        rig.press(PlayerCommand::TogglePlayPause);
        assert_eq!(rig.loads(SOON).await, [None]);
    }

    #[tokio::test]
    async fn a_late_cover_leaves_the_reason_in_the_system_panel() {
        let covers = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut rig = Rig::new(&format!("http://{}", covers.local_addr().unwrap())).await;
        rig.press(PlayerCommand::PlayTrack(PlayerTrack {
            cover_art_id: Some("cover".into()),
            ..song("a")
        }));
        assert_eq!(rig.loads(SOON).await, [None]);
        let (request, _) = covers.accept().await.unwrap();
        rig.fail(PlaybackFailure::Missing);
        drop((request, covers));
        rig.loads(SOON).await;
        let panel = rig
            .dom
            .in_scope(ScopeId::APP, || rig.studio.media_controls.peek().clone());
        let panel = panel.lock().unwrap();
        assert_eq!(panel.artist(), "Removed from library");
    }
}
