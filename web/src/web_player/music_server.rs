//! What happens to the current song while it is not known where the music is.

use dioxus::prelude::*;
use shared::client::ClientBootstrap;
use ui::{Auth, PlaybackFailure, PlaybackStatus, PlayerState};

use super::studio_context::WebStudioContext;
use super::types::LocalPlaybackBackup;

#[cfg(feature = "web")]
const ANSWER_WITHIN_MS: u32 = 10_000;

/// The question to Soulbeet where the music is. A press joins the one that is open.
#[derive(Debug, Clone, Copy, Default)]
pub struct ServerQuestion {
    last: u64,
    open: bool,
}

impl ServerQuestion {
    fn ask(&mut self) -> Option<u64> {
        if self.open {
            return None;
        }
        self.open = true;
        self.last += 1;
        Some(self.last)
    }

    /// Whether `question` was still the open one.
    fn close(&mut self, question: u64) -> bool {
        self.last == question && std::mem::take(&mut self.open)
    }

    /// An answer after the wait only counts while no newer question is open and no server is known.
    fn takes(&self, in_time: bool, bootstrap: &Option<ClientBootstrap>) -> bool {
        in_time || !(self.open || connected(bootstrap))
    }

    /// For another listener.
    pub(super) fn forget(&mut self) {
        self.open = false;
    }
}

/// Asks Soulbeet where the music is. The song waits a few seconds for the answer and then says
/// that there is none. An answer that comes after all starts the song in the bar.
pub(super) async fn ask_where_the_music_is(
    auth: Auth,
    mut studio: WebStudioContext,
    player_state: Signal<PlayerState>,
) {
    let session = *studio.session_gen.peek();
    let Some(question) = studio.server_question.write().ask() else {
        return;
    };
    #[cfg(feature = "web")]
    spawn(async move {
        gloo_timers::future::TimeoutFuture::new(ANSWER_WITHIN_MS).await;
        if studio.server_question.write().close(question) {
            fail_without_server(studio.bootstrap, player_state);
        }
    });
    let answer = auth.call(api::get_client_bootstrap()).await.ok();
    if *studio.session_gen.peek() != session {
        return;
    }
    let in_time = studio.server_question.write().close(question);
    let takes = studio
        .server_question
        .peek()
        .takes(in_time, &studio.bootstrap.peek());
    match answer.filter(|boot| takes && auth.peek_user_id().as_ref() == Some(&boot.user_id)) {
        Some(boot) => take_answer(boot, studio.bootstrap, player_state),
        None if in_time => fail_without_server(studio.bootstrap, player_state),
        None => {}
    }
}

/// The song in the bar is the one the listener chose last, also when the answer is late.
fn take_answer(
    boot: ClientBootstrap,
    mut bootstrap: Signal<Option<ClientBootstrap>>,
    mut player_state: Signal<PlayerState>,
) {
    let gave_up = player_state.peek().status == PlaybackStatus::Error(PlaybackFailure::Server);
    if gave_up && bootstrap.peek().is_none() {
        player_state.write().status = PlaybackStatus::Loading;
    }
    if bootstrap.peek().as_ref() != Some(&boot) {
        bootstrap.set(Some(boot));
    }
    fail_without_server(bootstrap, player_state);
}

/// A song that found no music server waits for Play like any other once there is one, also when
/// this browser controls another device meanwhile.
pub(super) fn forget_missing_server(
    bootstrap: Signal<Option<ClientBootstrap>>,
    mut player_state: Signal<PlayerState>,
    mut local_backup: Signal<Option<LocalPlaybackBackup>>,
) {
    if !connected(&bootstrap.read()) {
        return;
    }
    let failed =
        |state: &PlayerState| state.status == PlaybackStatus::Error(PlaybackFailure::NoServer);
    if failed(&player_state.peek()) {
        player_state
            .write()
            .forget_failure(PlaybackFailure::NoServer);
    }
    if local_backup
        .peek()
        .as_ref()
        .is_some_and(|backup| failed(&backup.state))
    {
        if let Some(backup) = local_backup.write().as_mut() {
            backup.state.forget_failure(PlaybackFailure::NoServer);
        }
    }
}

/// Ends the wait of a song after Soulbeet answered without a music server, or not at all.
fn fail_without_server(
    bootstrap: Signal<Option<ClientBootstrap>>,
    mut player_state: Signal<PlayerState>,
) {
    let answer = bootstrap.peek();
    if connected(&answer) || !player_state.peek().status.is_starting() {
        return;
    }
    let failure = if answer.is_some() {
        PlaybackFailure::NoServer
    } else {
        PlaybackFailure::Server
    };
    player_state.write().fail_playback(failure);
}

/// The song is there but does not start here, for example because another device plays.
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub(super) fn wait_for_play(mut player_state: Signal<PlayerState>) {
    if player_state.peek().status.is_active() {
        player_state.write().status = PlaybackStatus::Paused;
    }
}

fn connected(bootstrap: &Option<ClientBootstrap>) -> bool {
    bootstrap
        .as_ref()
        .is_some_and(|boot| boot.navidrome.is_some())
}

#[cfg(test)]
mod tests {
    use super::super::connect::{build_connect_snapshot_from_parts, build_mirrored_player_state};
    use super::*;
    use shared::client::{ConnectDevice, DevicePlatform, NavidromeSessionInfo, ServerCapabilities};
    use ui::{PlayerTrack, Recovery};

    fn answer(connected: bool) -> ClientBootstrap {
        ClientBootstrap {
            user_id: "u".into(),
            username: "listener".into(),
            is_admin: false,
            navidrome: connected.then(|| NavidromeSessionInfo {
                base_url: "https://music.test".into(),
                username: "listener".into(),
                subsonic_salt: "salt".into(),
                subsonic_token: "token".into(),
                api_version: "1.16.1".into(),
                client_name: "Soulbeet".into(),
                server_version: None,
            }),
            capabilities: ServerCapabilities::default(),
            promote_threshold: 4,
            auto_delete_enabled: false,
            discovery_enabled: true,
            scrobble_discovery_previews: None,
            scrobble_discovery_generation: None,
            active_culture_profile: None,
            active_seasonal_packs: Vec::new(),
            locale: None,
        }
    }

    fn song(status: PlaybackStatus) -> PlayerState {
        let mut state = PlayerState::default();
        state.current_track = Some(PlayerTrack {
            id: "a".into(),
            ..PlayerTrack::default()
        });
        state.status = status;
        state
    }

    fn in_dom(check: fn()) {
        VirtualDom::new(|| rsx! {}).in_scope(ScopeId::ROOT, check);
    }

    #[test]
    fn a_connected_server_makes_it_an_ordinary_paused_song() {
        in_dom(|| {
            let no_server = PlaybackStatus::Error(PlaybackFailure::NoServer);
            for (failed, left) in [
                (no_server, PlaybackStatus::Paused),
                (
                    PlaybackStatus::Error(PlaybackFailure::Load),
                    PlaybackStatus::Error(PlaybackFailure::Load),
                ),
            ] {
                let mut bootstrap = Signal::new(Some(answer(false)));
                let player = Signal::new(song(failed.clone()));
                let backup = Signal::new(Some(LocalPlaybackBackup {
                    state: song(failed.clone()),
                    position_secs: 12.0,
                    duration_secs: 200.0,
                }));
                forget_missing_server(bootstrap, player, backup);
                assert_eq!(player.peek().status, failed, "still no server");

                bootstrap.set(Some(answer(true)));
                forget_missing_server(bootstrap, player, backup);
                assert_eq!(player.peek().status, left);
                assert_eq!(backup.peek().as_ref().unwrap().state.status, left);
            }
        });
    }

    #[test]
    fn a_song_that_does_not_start_here_waits_for_play() {
        in_dom(|| {
            let failed = PlaybackStatus::Error(PlaybackFailure::Server);
            for (status, left) in [
                (PlaybackStatus::Loading, PlaybackStatus::Paused),
                (
                    PlaybackStatus::Recovering(Recovery::Retry),
                    PlaybackStatus::Paused,
                ),
                (failed.clone(), failed),
            ] {
                let player = Signal::new(song(status));
                wait_for_play(player);
                assert_eq!(player.peek().status, left);
            }
        });
    }

    #[test]
    fn a_song_waits_for_the_answer_and_says_what_it_was() {
        in_dom(|| {
            let waiting = PlaybackStatus::Recovering(Recovery::Retry);
            for (boot, status, left) in [
                (
                    Some(answer(true)),
                    PlaybackStatus::Loading,
                    PlaybackStatus::Loading,
                ),
                (
                    Some(answer(false)),
                    PlaybackStatus::Loading,
                    PlaybackStatus::Error(PlaybackFailure::NoServer),
                ),
                (
                    None,
                    waiting,
                    PlaybackStatus::Error(PlaybackFailure::Server),
                ),
                (None, PlaybackStatus::Paused, PlaybackStatus::Paused),
            ] {
                let player = Signal::new(song(status));
                fail_without_server(Signal::new(boot), player);
                assert_eq!(player.peek().status, left);
            }
        });
    }

    #[test]
    fn one_question_is_open_at_a_time_and_only_the_last_one_counts() {
        let mut question = ServerQuestion::default();
        let first = question.ask().unwrap();
        assert_eq!(question.ask(), None, "a press while it is open");
        assert!(question.close(first), "the time is up");
        assert!(!question.close(first), "its answer comes after that");
        assert!(question.takes(false, &None));
        assert!(question.takes(false, &Some(answer(false))));
        assert!(!question.takes(false, &Some(answer(true))));
        let second = question.ask().unwrap();
        assert!(!question.close(first), "the first answer is late");
        assert!(!question.takes(false, &None), "the second one decides");
        assert!(question.takes(true, &None));
        assert_eq!(question.ask(), None, "the second one is still open");
        question.forget();
        assert!(!question.close(second), "the listener signed out");
        assert!(question.ask().is_some());
    }

    #[test]
    fn a_late_answer_starts_the_song_that_gave_up_and_no_other() {
        in_dom(|| {
            let gave_up = PlaybackStatus::Error(PlaybackFailure::Server);
            let missing = PlaybackStatus::Error(PlaybackFailure::Missing);
            for (known, connected, status, left) in [
                (false, true, gave_up.clone(), PlaybackStatus::Loading),
                (
                    false,
                    false,
                    gave_up.clone(),
                    PlaybackStatus::Error(PlaybackFailure::NoServer),
                ),
                (false, true, PlaybackStatus::Paused, PlaybackStatus::Paused),
                (true, true, gave_up.clone(), gave_up),
                (false, true, missing.clone(), missing),
            ] {
                let bootstrap = Signal::new(known.then(|| answer(true)));
                let player = Signal::new(song(status));
                take_answer(answer(connected), bootstrap, player);
                assert_eq!(player.peek().status, left);
                assert_eq!(*bootstrap.peek(), Some(answer(connected)));
            }
        });
    }

    #[test]
    fn the_player_of_another_device_never_gets_a_failure() {
        in_dom(|| {
            let mut playing =
                build_connect_snapshot_from_parts(&song(PlaybackStatus::Loading), 0.0, 200.0, 0);
            let paused = playing.clone();
            playing.is_playing = true;
            for snapshot in [None, Some(paused), Some(playing)] {
                let device = ConnectDevice {
                    device_id: "kitchen".into(),
                    name: "Kitchen".into(),
                    platform: DevicePlatform::Desktop,
                    is_active: true,
                    last_seen_unix: 0,
                    snapshot,
                };
                let (mirrored, ..) = build_mirrored_player_state(&device, None, 0);
                let status = mirrored.status.clone();
                let player = Signal::new(mirrored);
                fail_without_server(Signal::new(None), player);
                fail_without_server(Signal::new(Some(answer(false))), player);
                assert_eq!(player.peek().status, status);
            }
        });
    }
}
