//! What happens to the current song while it is not known where the music is.

use dioxus::prelude::*;
use shared::client::ClientBootstrap;
use ui::{PlaybackFailure, PlaybackStatus, PlayerState};

use super::types::LocalPlaybackBackup;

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
#[cfg_attr(not(any(feature = "web", test)), allow(dead_code))]
pub(super) fn fail_without_server(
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
    use super::*;
    use shared::client::{NavidromeSessionInfo, ServerCapabilities};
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
}
