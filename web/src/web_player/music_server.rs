//! What happens to the current song while it is not known where the music is.

use dioxus::prelude::*;
use shared::client::ClientBootstrap;
use ui::{Auth, PlaybackFailure, PlaybackStatus, PlayerState};

use super::studio_context::WebStudioContext;
use super::types::LocalPlaybackBackup;

#[cfg(feature = "web")]
const ANSWER_WITHIN_MS: u32 = 10_000;

/// The questions to Soulbeet where the music is, numbered in the order they were asked.
#[derive(Debug, Clone, Copy, Default)]
pub struct ServerQuestion {
    last: u64,
    /// The song waits for this one. A press joins it.
    open: Option<u64>,
    /// The newest one with an answer that counted.
    answered: u64,
    /// The newest one has ended, with or without an answer.
    settled: bool,
}

impl ServerQuestion {
    fn ask(&mut self) -> Option<u64> {
        if self.open.is_some() {
            return None;
        }
        self.open = Some(self.number());
        self.open
    }

    fn number(&mut self) -> u64 {
        self.last += 1;
        self.settled = false;
        self.last
    }

    /// Whether the song still waited for `question`, which has ended.
    fn end(&mut self, question: u64) -> bool {
        self.settled |= question == self.last;
        self.close(question)
    }

    /// Whether no answer is on its way any more.
    pub(super) fn is_settled(&self) -> bool {
        self.settled
    }

    /// Whether the song still waited for `question`.
    fn close(&mut self, question: u64) -> bool {
        let open = self.open == Some(question);
        if open {
            self.open = None;
        }
        open
    }

    /// Whether the answer to `question` counts. A newer answer replaces an older one. One without
    /// a music server says nothing while a newer question is open.
    fn takes(&mut self, question: u64, names_a_server: bool) -> bool {
        let newer_is_open = self.open.is_some_and(|open| open > question);
        let takes = question > self.answered && (names_a_server || !newer_is_open);
        if takes {
            self.answered = question;
        }
        takes
    }

    /// For another listener.
    pub(super) fn forget(&mut self) {
        self.open = None;
        self.settled = false;
    }
}

/// Asks Soulbeet where the music is. The song waits a few seconds for the answer and then says
/// that there is none. An answer that comes after all starts the song in the bar.
pub(super) async fn ask_where_the_music_is(
    auth: Auth,
    mut studio: WebStudioContext,
    player_state: Signal<PlayerState>,
) {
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
    hear_the_answer(auth, studio, player_state, question, true).await;
}

/// Asks again because the settings changed or Soulbeet was away, also while a server is known. A
/// song that waits goes on with the answer. One that gave up does not start by itself.
#[cfg(feature = "web")]
pub(super) async fn ask_after_a_change(
    auth: Auth,
    mut studio: WebStudioContext,
    player_state: Signal<PlayerState>,
) {
    let question = studio.server_question.write().number();
    hear_the_answer(auth, studio, player_state, question, false).await;
}

async fn hear_the_answer(
    auth: Auth,
    mut studio: WebStudioContext,
    player_state: Signal<PlayerState>,
    question: u64,
    may_start: bool,
) {
    let session = *studio.session_gen.peek();
    let answer = auth.call(api::get_client_bootstrap()).await.ok();
    if *studio.session_gen.peek() != session {
        return;
    }
    let in_time = studio.server_question.write().end(question);
    match answer.filter(|boot| auth.peek_user_id().as_ref() == Some(&boot.user_id)) {
        Some(boot) => {
            let names_a_server = boot.navidrome.is_some();
            if studio
                .server_question
                .write()
                .takes(question, names_a_server)
            {
                // Together with the server, or an open page asks for its album twice.
                if names_a_server {
                    studio.end_placeholders();
                }
                take_answer(boot, studio.bootstrap, player_state, may_start);
            }
        }
        None if in_time => fail_without_server(studio.bootstrap, player_state),
        None => {}
    }
}

/// The song in the bar is the one the listener chose last, also when the answer is late. One that
/// gave up starts only if it `may_start`, because this is the answer that it had waited for.
fn take_answer(
    boot: ClientBootstrap,
    mut bootstrap: Signal<Option<ClientBootstrap>>,
    mut player_state: Signal<PlayerState>,
    may_start: bool,
) {
    let gave_up = player_state.peek().status == PlaybackStatus::Error(PlaybackFailure::Server);
    if gave_up && bootstrap.peek().is_none() {
        // Without a music server the end of this function says so.
        let waits = !may_start && boot.navidrome.is_some();
        player_state.write().status =
            if waits { PlaybackStatus::Paused } else { PlaybackStatus::Loading };
    }
    if bootstrap.peek().as_ref() != Some(&boot) {
        bootstrap.set(Some(boot));
    }
    fail_without_server(bootstrap, player_state);
}

/// A song that found no music server waits for Play like any other once there is one. While this
/// browser controls another device that includes its own song, which no late answer starts.
pub(super) fn forget_missing_server(
    bootstrap: Signal<Option<ClientBootstrap>>,
    mut player_state: Signal<PlayerState>,
    mut local_backup: Signal<Option<LocalPlaybackBackup>>,
) {
    if !connected(&bootstrap.read()) {
        return;
    }
    if player_state.peek().status == PlaybackStatus::Error(PlaybackFailure::NoServer) {
        player_state
            .write()
            .forget_failure(PlaybackFailure::NoServer);
    }
    let kept = local_backup
        .peek()
        .as_ref()
        .map(|backup| backup.state.status.clone());
    for missing in [PlaybackFailure::NoServer, PlaybackFailure::Server] {
        if kept == Some(PlaybackStatus::Error(missing)) {
            if let Some(backup) = local_backup.write().as_mut() {
                backup.state.forget_failure(missing);
            }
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
            account_key: None,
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
            clips: false,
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
                    gone_before: Default::default(),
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
    fn a_known_server_ends_the_reason_of_the_song_kept_during_control() {
        in_dom(|| {
            let missing = PlaybackStatus::Error(PlaybackFailure::Missing);
            for (failed, left) in [
                (
                    PlaybackStatus::Error(PlaybackFailure::Server),
                    PlaybackStatus::Paused,
                ),
                (missing.clone(), missing),
            ] {
                let shown = Signal::new(song(PlaybackStatus::Playing));
                let kept = Signal::new(Some(LocalPlaybackBackup {
                    state: song(failed.clone()),
                    position_secs: 12.0,
                    duration_secs: 200.0,
                    gone_before: Default::default(),
                }));
                let mut bootstrap = Signal::new(None);
                forget_missing_server(bootstrap, shown, kept);
                assert_eq!(kept.peek().as_ref().unwrap().state.status, failed);

                bootstrap.set(Some(answer(true)));
                forget_missing_server(bootstrap, shown, kept);
                assert_eq!(kept.peek().as_ref().unwrap().state.status, left);
                assert_eq!(shown.peek().status, PlaybackStatus::Playing);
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
    fn one_question_is_open_at_a_time() {
        let mut question = ServerQuestion::default();
        let first = question.ask().unwrap();
        assert_eq!(question.ask(), None, "a press while it is open");
        assert!(question.close(first), "the time is up");
        assert!(!question.close(first), "its answer comes after that");
        let second = question.ask().unwrap();
        assert!(!question.close(first), "the first answer is late");
        assert_eq!(question.ask(), None, "the second one is still open");
        question.forget();
        assert!(!question.close(second), "the listener signed out");
        assert!(question.ask().is_some());
    }

    #[test]
    fn the_newest_question_says_when_no_answer_is_on_its_way() {
        let mut question = ServerQuestion::default();
        assert!(!question.is_settled(), "nobody has asked yet");
        let first = question.ask().unwrap();
        question.close(first);
        assert!(!question.is_settled(), "its answer can still come");
        let second = question.ask().unwrap();
        assert!(question.end(second));
        assert!(question.is_settled(), "whatever becomes of the first one");
        question.end(first);
        assert!(question.is_settled());
        let changed = question.number();
        assert!(!question.is_settled());
        assert!(!question.end(changed), "no song waited for it");
        assert!(question.is_settled());
        question.forget();
        assert!(!question.is_settled(), "another listener");
    }

    #[test]
    fn a_late_answer_counts_when_it_names_a_music_server_or_nobody_asked_again() {
        const SERVER: bool = true;
        const NONE: bool = false;
        let asked_again = || {
            let mut question = ServerQuestion::default();
            let first = question.ask().unwrap();
            question.close(first);
            (question, first)
        };
        let (mut question, first) = asked_again();
        assert!(question.takes(first, NONE), "nobody asked again");

        let (mut question, first) = asked_again();
        let second = question.ask().unwrap();
        assert!(!question.takes(first, NONE), "the second one is open");
        assert!(question.takes(first, SERVER), "the music is known");
        question.close(second);
        assert!(question.takes(second, SERVER), "a newer answer replaces it");

        for newer in [SERVER, NONE] {
            let (mut question, first) = asked_again();
            let second = question.ask().unwrap();
            question.close(second);
            assert!(question.takes(second, newer));
            assert!(!question.takes(first, SERVER), "an older answer");
            assert!(!question.takes(first, NONE), "an older answer");
        }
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
                take_answer(answer(connected), bootstrap, player, true);
                assert_eq!(player.peek().status, left);
                assert_eq!(*bootstrap.peek(), Some(answer(connected)));
            }
        });
    }

    #[test]
    fn after_a_change_of_settings_only_a_song_that_still_waits_goes_on() {
        in_dom(|| {
            let gave_up = PlaybackStatus::Error(PlaybackFailure::Server);
            let no_server = PlaybackStatus::Error(PlaybackFailure::NoServer);
            let retrying = PlaybackStatus::Recovering(Recovery::Retry);
            for (connected, status, left) in [
                (true, gave_up.clone(), PlaybackStatus::Paused),
                (false, gave_up, no_server.clone()),
                (true, PlaybackStatus::Loading, PlaybackStatus::Loading),
                (true, retrying.clone(), retrying),
                (false, PlaybackStatus::Loading, no_server),
                (true, PlaybackStatus::Paused, PlaybackStatus::Paused),
            ] {
                let bootstrap = Signal::new(None);
                let player = Signal::new(song(status.clone()));
                take_answer(answer(connected), bootstrap, player, false);
                assert_eq!(player.peek().status, left, "{status:?}, connected {connected}");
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
