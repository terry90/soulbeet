use ui::{PlaybackStatus, PlayerState};

use crate::audio_bridge::AudioEngineEvent;

/// What the end of a request means for the listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StreamEnd {
    /// The song is already settled, or another one is loaded.
    Stale,
    /// The browser plays no sound before a tap.
    NeedsTap,
    /// Nobody waits for the song, so nothing is said until the next Play.
    Unheard,
    /// The listener waits, and the cause has to be found.
    Failed,
}

/// Settles the loaded song after the engine reported an error or a rejected `play()`. Browsers
/// send the two in either order, and sometimes only one of them.
pub(super) fn end_stream(
    state: &mut PlayerState,
    loaded: &mut Option<String>,
    event: &AudioEngineEvent,
) -> StreamEnd {
    let (track_id, needs_tap) = match event {
        AudioEngineEvent::Error { track_id, .. } => (track_id, false),
        AudioEngineEvent::PlayRejected {
            track_id,
            not_allowed,
            ..
        } => (track_id, *not_allowed),
        _ => return StreamEnd::Stale,
    };
    if loaded.as_deref() != Some(track_id.as_str()) {
        return StreamEnd::Stale;
    }
    let waiting = state.status.is_active();
    if needs_tap {
        if !waiting {
            return StreamEnd::Stale;
        }
        state.status = PlaybackStatus::Paused;
        state.autoplay_blocked = true;
        return StreamEnd::NeedsTap;
    }
    // The deck holds a dead source: whatever plays next has to load the song again.
    *loaded = None;
    if !waiting {
        return StreamEnd::Unheard;
    }
    state.mark_buffering();
    StreamEnd::Failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui::{PlaybackFailure, PlayerTrack, Recovery};

    fn event(json: &str) -> AudioEngineEvent {
        serde_json::from_str(json).unwrap()
    }

    fn error() -> AudioEngineEvent {
        event(r#"{"type":"error","gen":3,"trackId":"a"}"#)
    }

    fn rejected(name: &str) -> AudioEngineEvent {
        event(&format!(
            r#"{{"type":"playRejected","gen":3,"trackId":"a","notAllowed":{},"name":"{name}","message":""}}"#,
            name == "NotAllowedError"
        ))
    }

    fn trying() -> PlayerState {
        let mut state = PlayerState::default();
        state.current_track = Some(PlayerTrack {
            id: "a".into(),
            ..PlayerTrack::default()
        });
        state.status = PlaybackStatus::Recovering(Recovery::Automatic);
        state
    }

    #[test]
    fn a_rejected_play_before_the_error_event_still_ends_in_a_failure() {
        for order in [
            vec![rejected("NotSupportedError"), error()],
            vec![error(), rejected("NotSupportedError")],
            vec![rejected("NotSupportedError")],
            vec![rejected("InvalidStateError")],
        ] {
            let (mut state, mut loaded) = (trying(), Some("a".to_string()));
            let ends: Vec<_> = order
                .iter()
                .map(|event| end_stream(&mut state, &mut loaded, event))
                .collect();
            assert_eq!(ends[0], StreamEnd::Failed, "{order:?}");
            assert!(
                ends[1..].iter().all(|end| *end == StreamEnd::Stale),
                "{order:?}"
            );
            assert_eq!(loaded, None, "Retry has to load the song again");
            assert!(state.fail_playback(PlaybackFailure::Load), "{order:?}");
        }
    }

    #[test]
    fn a_browser_that_wants_a_tap_leaves_the_song_loaded_and_paused() {
        let (mut state, mut loaded) = (trying(), Some("a".to_string()));
        let end = end_stream(&mut state, &mut loaded, &rejected("NotAllowedError"));
        assert_eq!(end, StreamEnd::NeedsTap);
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert!(state.autoplay_blocked);
        assert_eq!(loaded.as_deref(), Some("a"));
    }

    #[test]
    fn a_failure_nobody_waits_for_stays_quiet_until_play() {
        let (mut state, mut loaded) = (trying(), Some("a".to_string()));
        state.status = PlaybackStatus::Paused;
        assert_eq!(
            end_stream(&mut state, &mut loaded, &error()),
            StreamEnd::Unheard
        );
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert_eq!(loaded, None);

        let (mut state, mut other) = (trying(), Some("b".to_string()));
        assert_eq!(
            end_stream(&mut state, &mut other, &error()),
            StreamEnd::Stale
        );
        assert_eq!(other.as_deref(), Some("b"), "another song keeps its source");
    }
}
