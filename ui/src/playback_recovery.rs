use crate::{PlaybackStatus, PlayerState};

/// Why the current song does not play. Players report the cause, the words are chosen on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackFailure {
    /// The server answers, but this song did not arrive or could not be decoded.
    Load,
    /// This device has no connection.
    Offline,
    /// The music server does not answer.
    Server,
    /// Offline only is on and the song is not saved here.
    OfflineOnly,
    /// No music server is connected, or its sign-in ran out.
    NoServer,
    /// The song was removed from the library.
    Missing,
    /// The song is still on its way into the library.
    NotReady,
}

/// The one thing the listener can do about a [`PlaybackFailure`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureAction {
    Retry,
    GoOnline,
    OpenSettings,
}

impl PlaybackFailure {
    pub const fn action(self) -> Option<FailureAction> {
        match self {
            Self::Load | Self::Offline | Self::Server => Some(FailureAction::Retry),
            Self::OfflineOnly => Some(FailureAction::GoOnline),
            Self::NoServer => Some(FailureAction::OpenSettings),
            Self::Missing | Self::NotReady => None,
        }
    }

    /// What an error of the music server says about the song it was asked for.
    pub const fn from_subsonic_code(code: i64) -> Self {
        match code {
            40..=44 => Self::NoServer,
            70 => Self::Missing,
            _ => Self::Load,
        }
    }

    pub const fn from_http_status(status: u16) -> Self {
        match status {
            401 | 403 => Self::NoServer,
            502..=504 => Self::Server,
            _ => Self::Load,
        }
    }

    /// Whether another attempt a moment later can succeed without the listener.
    pub const fn is_passing(self) -> bool {
        matches!(self, Self::Offline | Self::Server)
    }
}

/// Waits before the automatic attempts of a player that can only ask the same source again.
const AUTOMATIC_DELAYS_MS: [u32; 2] = [1_000, 2_000];

/// Sound needed after an attempt before a new failure counts as a new problem.
const SETTLED_SECS: f64 = 30.0;

/// How often the current song was started again without the listener. Ends after a few attempts,
/// also when each of them plays for a moment.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AutomaticAttempts {
    used: usize,
    failed_at_secs: f64,
}

impl AutomaticAttempts {
    /// The wait before the next attempt, or `None` when only the listener can help.
    pub fn next_delay_ms(&mut self, failure: PlaybackFailure, position_secs: f64) -> Option<u32> {
        if !failure.is_passing() {
            return None;
        }
        if position_secs - self.failed_at_secs >= SETTLED_SECS {
            self.used = 0;
        }
        self.failed_at_secs = position_secs;
        let delay = AUTOMATIC_DELAYS_MS.get(self.used).copied()?;
        self.used += 1;
        Some(delay)
    }
}

/// Who asked for another attempt at the same song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    Automatic,
    Retry,
}

/// What the player says in place of the artist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackNotice {
    Trying,
    Retrying,
    Failed(PlaybackFailure),
}

impl PlaybackNotice {
    pub const fn failure(self) -> Option<PlaybackFailure> {
        match self {
            Self::Failed(failure) => Some(failure),
            Self::Trying | Self::Retrying => None,
        }
    }
}

impl PlayerState {
    /// Nothing to say about this device while another one plays.
    pub fn playback_notice(&self) -> Option<PlaybackNotice> {
        if self.remote_device_id.is_some() || self.current_track.is_none() {
            return None;
        }
        match self.status {
            PlaybackStatus::Recovering(Recovery::Automatic) => Some(PlaybackNotice::Trying),
            PlaybackStatus::Recovering(Recovery::Retry) => Some(PlaybackNotice::Retrying),
            PlaybackStatus::Error(failure) => Some(PlaybackNotice::Failed(failure)),
            _ => None,
        }
    }

    /// Marks the automatic attempt. The listener's own Retry keeps its name, and a paused or
    /// finished song is left alone.
    pub fn begin_automatic_attempt(&mut self) -> bool {
        let waiting =
            self.status.is_active() && self.status != PlaybackStatus::Recovering(Recovery::Retry);
        if waiting {
            self.status = PlaybackStatus::Recovering(Recovery::Automatic);
        }
        waiting
    }

    /// Waiting for data does not end an attempt, only sound, a pause or a failure does.
    pub fn mark_buffering(&mut self) {
        if self.status.is_active() && !matches!(self.status, PlaybackStatus::Recovering(_)) {
            self.status = PlaybackStatus::Buffering;
        }
    }

    /// Ends the running request with its cause. A pause or another song was faster when this
    /// returns `false`.
    pub fn fail_playback(&mut self, failure: PlaybackFailure) -> bool {
        if !self.status.is_active() || self.current_track.is_none() {
            return false;
        }
        self.status = PlaybackStatus::Error(failure);
        self.autoplay_blocked = false;
        true
    }

    /// `failure` stopped being true, so the song waits for Play like any other.
    pub fn forget_failure(&mut self, failure: PlaybackFailure) {
        if self.status == PlaybackStatus::Error(failure) {
            self.status = PlaybackStatus::Paused;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayerCommand, PlayerTrack};

    fn song(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            title: format!("Song {id}"),
            duration_secs: Some(200),
            ..PlayerTrack::default()
        }
    }

    fn playing(ids: &[&str], start_index: usize) -> PlayerState {
        let mut state = PlayerState::default();
        run(
            &mut state,
            PlayerCommand::PlayQueue {
                tracks: ids.iter().map(|id| song(id)).collect(),
                start_index,
            },
        );
        state.status = PlaybackStatus::Playing;
        state
    }

    fn run(state: &mut PlayerState, command: PlayerCommand) -> f64 {
        let (mut position, mut duration) = (80.0, 200.0);
        state.apply_local_command(&command, &mut position, &mut duration);
        position
    }

    #[test]
    fn every_cause_has_its_own_way_out() {
        use PlaybackFailure::*;
        for failure in [Load, Offline, Server] {
            assert_eq!(failure.action(), Some(FailureAction::Retry));
        }
        assert_eq!(OfflineOnly.action(), Some(FailureAction::GoOnline));
        assert_eq!(NoServer.action(), Some(FailureAction::OpenSettings));
        assert_eq!(Missing.action(), None);
        assert_eq!(NotReady.action(), None);
        assert!([Offline, Server]
            .into_iter()
            .all(PlaybackFailure::is_passing));
        assert!(![Load, OfflineOnly, NoServer, Missing, NotReady]
            .into_iter()
            .any(PlaybackFailure::is_passing));
    }

    #[test]
    fn answers_of_the_music_server_become_causes() {
        use PlaybackFailure::*;
        for (code, failure) in [
            (40, NoServer),
            (44, NoServer),
            (70, Missing),
            (0, Load),
            (50, Load),
        ] {
            assert_eq!(PlaybackFailure::from_subsonic_code(code), failure, "{code}");
        }
        for (status, failure) in [
            (401, NoServer),
            (403, NoServer),
            (502, Server),
            (503, Server),
            (504, Server),
            (404, Load),
            (500, Load),
        ] {
            assert_eq!(
                PlaybackFailure::from_http_status(status),
                failure,
                "{status}"
            );
        }
    }

    #[test]
    fn automatic_attempts_end_even_when_each_plays_for_a_moment() {
        let mut attempts = AutomaticAttempts::default();
        let server = PlaybackFailure::Server;
        assert_eq!(attempts.next_delay_ms(server, 0.0), Some(1_000));
        assert_eq!(attempts.next_delay_ms(server, 4.0), Some(2_000));
        assert_eq!(attempts.next_delay_ms(server, 9.0), None);
        assert_eq!(attempts.next_delay_ms(server, 12.0), None);
        assert_eq!(
            attempts.next_delay_ms(server, 60.0),
            Some(1_000),
            "a new problem later on"
        );
        assert_eq!(
            attempts.next_delay_ms(PlaybackFailure::Missing, 120.0),
            None
        );
    }

    #[test]
    fn automatic_attempt_retry_and_success_follow_each_other() {
        let mut state = playing(&["a", "b"], 0);
        assert_eq!(state.playback_notice(), None);

        assert!(state.begin_automatic_attempt());
        assert_eq!(state.playback_notice(), Some(PlaybackNotice::Trying));
        assert!(state.status.is_active() && state.status.is_busy());
        state.mark_buffering();
        assert_eq!(state.playback_notice(), Some(PlaybackNotice::Trying));

        assert!(state.fail_playback(PlaybackFailure::Load));
        assert!(!state.status.is_active());
        let position = run(&mut state, PlayerCommand::TogglePlayPause);
        assert_eq!(position, 80.0, "the listener's place in the song stays");
        assert_eq!(state.playback_notice(), Some(PlaybackNotice::Retrying));
        assert!(!state.begin_automatic_attempt(), "Retry keeps its name");
        state.mark_buffering();
        assert_eq!(state.playback_notice(), Some(PlaybackNotice::Retrying));

        state.status = PlaybackStatus::Playing;
        assert_eq!(state.playback_notice(), None);
        state.mark_buffering();
        assert_eq!(state.status, PlaybackStatus::Buffering);
        assert_eq!(state.playback_notice(), None);
    }

    #[test]
    fn a_pause_or_another_song_wins_over_a_late_failure() {
        let mut state = playing(&["a", "b"], 0);
        state.begin_automatic_attempt();
        run(&mut state, PlayerCommand::TogglePlayPause);
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert!(!state.begin_automatic_attempt());
        assert!(!state.fail_playback(PlaybackFailure::Load));
        assert_eq!(state.status, PlaybackStatus::Paused);

        for command in [PlayerCommand::Next, PlayerCommand::SelectQueueIndex(1)] {
            let mut state = playing(&["a", "b"], 0);
            state.begin_automatic_attempt();
            run(&mut state, command);
            assert_eq!(state.status, PlaybackStatus::Loading);
            assert_eq!(state.playback_notice(), None);
        }

        let mut state = playing(&["a"], 0);
        state.fail_playback(PlaybackFailure::Load);
        run(&mut state, PlayerCommand::ClearQueue);
        assert_eq!(state.playback_notice(), None);
        assert!(!state.fail_playback(PlaybackFailure::Load));
    }

    #[test]
    fn retry_keeps_the_exact_place_in_a_queue_with_the_same_song_twice() {
        for shuffle in [false, true] {
            let mut state = playing(&["a", "b", "a", "c"], 2);
            if shuffle {
                run(&mut state, PlayerCommand::ToggleShuffle);
            }
            let preview = PlayerTrack {
                is_discovery: true,
                ..song("a")
            };
            state.current_track = Some(preview.clone());
            let before = state.clone();
            state.fail_playback(PlaybackFailure::Load);
            run(&mut state, PlayerCommand::TogglePlayPause);
            assert_eq!(state.status, PlaybackStatus::Recovering(Recovery::Retry));
            assert_eq!(
                state.current_track,
                Some(preview),
                "a preview stays a preview"
            );
            state.status = before.status.clone();
            assert_eq!(state, before, "queue, order and place are untouched");
        }
    }

    #[test]
    fn play_does_nothing_for_a_song_that_is_gone() {
        let mut state = playing(&["a"], 0);
        state.fail_playback(PlaybackFailure::Missing);
        run(&mut state, PlayerCommand::TogglePlayPause);
        assert_eq!(
            state.status,
            PlaybackStatus::Error(PlaybackFailure::Missing)
        );
    }

    #[test]
    fn a_reason_goes_when_it_stops_being_true() {
        use PlaybackFailure::*;
        for (failure, left) in [
            (OfflineOnly, PlaybackStatus::Paused),
            (NoServer, PlaybackStatus::Error(NoServer)),
            (Load, PlaybackStatus::Error(Load)),
        ] {
            let mut state = playing(&["a"], 0);
            state.offline_only = true;
            state.fail_playback(failure);
            run(&mut state, PlayerCommand::SetOfflineOnly(true));
            assert_eq!(state.status, PlaybackStatus::Error(failure));
            let position = run(&mut state, PlayerCommand::SetOfflineOnly(false));
            assert_eq!(state.status, left, "Offline Only was switched off");
            assert_eq!(position, 80.0);
        }
        let mut state = playing(&["a"], 0);
        state.fail_playback(NoServer);
        state.forget_failure(NoServer);
        assert_eq!(state.status, PlaybackStatus::Paused);
        run(&mut state, PlayerCommand::TogglePlayPause);
        assert_eq!(state.status, PlaybackStatus::Playing);
    }

    #[test]
    fn a_mix_or_playlist_looks_active_while_its_song_is_tried_again() {
        for status in [
            PlaybackStatus::Buffering,
            PlaybackStatus::Recovering(Recovery::Automatic),
            PlaybackStatus::Recovering(Recovery::Retry),
        ] {
            let mut state = playing(&["a"], 0);
            state.source_mix_slug = Some("focus".into());
            state.source_playlist_id = Some("p".into());
            state.status = status;
            assert_eq!(state.active_mix_slug(), Some("focus"));
            assert_eq!(state.active_playlist_id(), Some("p"));
            state.fail_playback(PlaybackFailure::Load);
            assert_eq!(state.active_mix_slug(), None);
            assert_eq!(state.active_playlist_id(), None);
        }
    }

    #[test]
    fn play_and_pause_from_elsewhere_fit_a_song_on_its_way() {
        for status in [
            PlaybackStatus::Loading,
            PlaybackStatus::Playing,
            PlaybackStatus::Recovering(Recovery::Automatic),
            PlaybackStatus::Recovering(Recovery::Retry),
        ] {
            assert!(!status.needs_toggle(true), "{status:?} goes on");
            assert!(status.needs_toggle(false), "{status:?} is paused");
        }
        for status in [
            PlaybackStatus::Paused,
            PlaybackStatus::Error(PlaybackFailure::Load),
        ] {
            assert!(status.needs_toggle(true), "{status:?} starts");
            assert!(!status.needs_toggle(false), "{status:?} stays");
        }
    }

    #[test]
    fn another_device_never_shows_a_failure_from_here() {
        let mut state = playing(&["a"], 0);
        state.fail_playback(PlaybackFailure::Load);
        state.remote_device_id = Some("kitchen".into());
        assert_eq!(state.playback_notice(), None);
    }
}
