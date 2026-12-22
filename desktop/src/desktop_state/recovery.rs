//! What happens after the current song failed: a few automatic attempts, then one cause that
//! stays until the listener acts.

use std::sync::atomic::Ordering;
use std::time::Duration;

use dioxus::prelude::*;
use ui::{AutomaticAttempts, PlaybackFailure, PlaybackStatus, PlayerContext, Recovery};

use super::{DesktopStudio, MpvCommand};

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

/// The wait before another attempt, or `None` when the listener has to act. An attempt the
/// listener asked for is not followed by hidden ones.
fn next_attempt_ms(
    status: &PlaybackStatus,
    attempts: &mut AutomaticAttempts,
    failure: PlaybackFailure,
    position_secs: f64,
) -> Option<u32> {
    if *status == PlaybackStatus::Recovering(Recovery::Retry) || !status.is_active() {
        return None;
    }
    attempts.next_delay_ms(failure, position_secs)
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

    /// Loads the current song again where it stopped, as the same listen.
    pub(super) fn reload_current_track(&mut self, player: PlayerContext) {
        let Some(track) = player.state_signal().peek().current_track.clone() else {
            return;
        };
        let position = *player.position_signal().peek();
        let duration = *player.duration_signal().peek();
        let at_end = duration > 0.0 && position >= duration - 0.5;
        let start = (position > 0.0 && !at_end).then_some(position);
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
        let delay = next_attempt_ms(
            &state.peek().status,
            &mut self.automatic_attempts.write(),
            failure,
            position,
        );
        if let Some(delay) = delay {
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
        let status = state.peek().status.clone();
        if let Ok(mut controls) = self.media_controls.peek().lock() {
            controls.update_playback(&status, position);
        }
        self.checkpoint_session(player, false);
        self.push_mini_snapshot(player);
        self.publish_connect_snapshot(player);
    }
}

#[cfg(test)]
mod tests {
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
        for quiet in [Recovering(Recovery::Retry), Paused, Idle] {
            assert_eq!(
                next_attempt_ms(&quiet, &mut attempts, server, 0.0),
                None,
                "{quiet:?}"
            );
        }
        assert_eq!(
            next_attempt_ms(&Playing, &mut attempts, PlaybackFailure::Missing, 0.0),
            None
        );
        assert_eq!(
            next_attempt_ms(&Playing, &mut attempts, server, 0.0),
            Some(1_000)
        );
        let trying = Recovering(Recovery::Automatic);
        assert_eq!(
            next_attempt_ms(&trying, &mut attempts, server, 0.0),
            Some(2_000)
        );
        assert_eq!(
            next_attempt_ms(&trying, &mut attempts, server, 0.0),
            None,
            "then it stops"
        );
    }

    #[test]
    fn a_waiting_attempt_ends_with_a_pause_another_song_sign_out_or_another_device() {
        use PlaybackStatus::*;
        let trying = Recovering(Recovery::Automatic);
        assert!(attempt_is_due(&trying, 7, 7, false));
        assert!(
            !attempt_is_due(&trying, 7, 8, false),
            "another song or sign-out"
        );
        assert!(!attempt_is_due(&trying, 7, 7, true), "another device");
        for status in [Paused, Idle, Playing, Recovering(Recovery::Retry)] {
            assert!(!attempt_is_due(&status, 7, 7, false), "{status:?}");
        }
    }
}
