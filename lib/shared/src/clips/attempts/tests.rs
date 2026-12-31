use super::ClipReport::*;
use super::ClipStep::*;
use super::*;

const TAP: u64 = 50_000;
const LAST: u64 = TAP + CLIP_DEADLINE_MS;

/// Music plays, and somebody taps "a".
fn tapped() -> ClipAttempts {
    let mut clips = ClipAttempts::default();
    assert_eq!(clips.tap("a", 30, true, TAP), [Start { attempt: 1 }]);
    clips
}

fn sounding() -> ClipAttempts {
    let mut clips = tapped();
    let steps = clips.report(1, Ready, TAP + 300);
    assert_eq!(steps, [PauseMusic, Sound { attempt: 1 }]);
    assert_eq!(clips.report(1, Sounding, TAP + 400), []);
    clips
}

#[test]
fn a_clip_sounds_when_it_is_ready_and_the_music_goes_on_after_it() {
    let mut clips = sounding();
    assert_eq!(clips.phase("a", TAP + 400), ClipPhase::Playing);
    // It ran dry for a moment and sounds again.
    assert_eq!(clips.report(1, Ready, TAP + 9_000), []);
    assert_eq!(clips.report(1, Sounding, TAP + 9_000), []);
    let steps = clips.report(1, Ended, TAP + 30_300);
    assert_eq!(steps, [Stop { attempt: 1 }, ResumeMusic]);
    assert_eq!(clips.phase("a", TAP + 30_300), ClipPhase::Idle);
    assert_eq!(clips.wake_in(TAP + 30_300), None);
}

#[test]
fn a_player_that_starts_by_itself_only_reports_the_sound() {
    let mut clips = tapped();
    assert_eq!(clips.report(1, Sounding, TAP + 300), [PauseMusic]);
    assert_eq!(clips.phase("a", TAP + 300), ClipPhase::Playing);
}

#[test]
fn silence_stays_silence_after_a_clip() {
    let mut clips = ClipAttempts::default();
    clips.tap("a", 30, false, TAP);
    assert_eq!(clips.report(1, Ready, TAP), [Sound { attempt: 1 }]);
    assert_eq!(clips.report(1, Sounding, TAP), []);
    assert_eq!(clips.report(1, Ended, TAP + 9), [Stop { attempt: 1 }]);
}

#[test]
fn a_clip_may_start_up_to_the_deadline_and_not_after_it() {
    for now in [LAST - 1, LAST] {
        let mut clips = tapped();
        assert_eq!(clips.tick(now), []);
        assert_eq!(clips.report(1, Sounding, now), [PauseMusic], "{now}");
        assert_eq!(clips.phase("a", now), ClipPhase::Playing);
    }
    for report in [Ready, Sounding] {
        let mut clips = tapped();
        assert_eq!(clips.report(1, report, LAST + 1), [Stop { attempt: 1 }]);
        assert_eq!(clips.phase("a", LAST + 1), ClipPhase::Idle);
        assert_eq!(clips.report(1, report, LAST + 2), [Stop { attempt: 1 }]);
    }
}

#[test]
fn one_that_was_ready_in_time_and_sounds_too_late_is_stopped() {
    let mut clips = tapped();
    clips.report(1, Ready, LAST);
    let steps = clips.report(1, Sounding, LAST + 1);
    assert_eq!(steps, [Stop { attempt: 1 }, ResumeMusic]);
}

#[test]
fn time_alone_ends_an_attempt_that_never_sounds() {
    let mut clips = tapped();
    assert_eq!(clips.wake_in(TAP), Some(CLIP_BUSY_MS));
    assert_eq!(
        clips.phase("a", TAP + CLIP_BUSY_MS - 1),
        ClipPhase::Starting
    );
    assert_eq!(clips.phase("a", TAP + CLIP_BUSY_MS), ClipPhase::Busy);
    let wake = clips.wake_in(TAP + CLIP_BUSY_MS).unwrap();
    assert_eq!(TAP + CLIP_BUSY_MS + wake, LAST + 1);
    assert_eq!(clips.tick(LAST), []);
    assert_eq!(clips.wake_in(LAST), Some(1));
    // The music was never touched.
    assert_eq!(clips.tick(LAST + 1), [Stop { attempt: 1 }]);
    assert_eq!(clips.wake_in(LAST + 1), None);
}

#[test]
fn half_a_minute_is_the_longest_that_a_clip_plays() {
    for (seconds, played) in [(30, 30_000), (12, 12_000), (90, 30_000)] {
        let mut clips = ClipAttempts::default();
        clips.tap("a", seconds, true, TAP);
        clips.report(1, Sounding, TAP + 500);
        assert_eq!(clips.wake_in(TAP + 500), Some(played));
        assert_eq!(clips.tick(TAP + 499 + played), []);
        let steps = clips.tick(TAP + 500 + played);
        assert_eq!(steps, [Stop { attempt: 1 }, ResumeMusic]);
    }
}

#[test]
fn a_late_start_after_a_cancel_never_sounds() {
    let mut clips = tapped();
    let steps = clips.tap("a", 30, true, TAP + 100);
    assert_eq!(steps, [Stop { attempt: 1 }]);
    assert_eq!(clips.phase("a", TAP + 100), ClipPhase::Idle);
    for report in [Ready, Sounding] {
        assert_eq!(clips.report(1, report, TAP + 200), [Stop { attempt: 1 }]);
    }
    for report in [Ended, Failed, Interrupted] {
        assert_eq!(clips.report(1, report, TAP + 200), []);
    }
}

#[test]
fn a_then_b_then_stop_does_not_let_the_music_on_in_between() {
    let mut clips = sounding();
    let steps = clips.tap("b", 30, false, TAP + 1_000);
    assert_eq!(steps, [Stop { attempt: 1 }, Start { attempt: 2 }]);
    assert_eq!(clips.phase("a", TAP + 1_000), ClipPhase::Idle);
    assert_eq!(clips.phase("b", TAP + 1_000), ClipPhase::Starting);
    // What the first one still says does nothing to the second.
    assert_eq!(clips.report(1, Ended, TAP + 1_010), []);
    assert_eq!(
        clips.report(1, Sounding, TAP + 1_020),
        [Stop { attempt: 1 }]
    );
    assert_eq!(clips.report(2, Sounding, TAP + 1_300), []);
    let steps = clips.tap("b", 30, false, TAP + 2_000);
    assert_eq!(steps, [Stop { attempt: 2 }, ResumeMusic]);
}

#[test]
fn a_second_clip_that_fails_gives_the_music_back() {
    let mut clips = sounding();
    clips.tap("b", 30, false, TAP + 1_000);
    let steps = clips.report(2, Failed, TAP + 1_100);
    assert_eq!(steps, [Stop { attempt: 2 }, ResumeMusic]);
}

#[test]
fn the_music_is_paused_for_b_when_a_never_sounded() {
    let mut clips = tapped();
    // The start of "a" silenced the music without being asked to.
    clips.tap("b", 30, false, TAP + 100);
    assert_eq!(clips.report(2, Sounding, TAP + 400), [PauseMusic]);
    assert_eq!(
        clips.report(2, Ended, TAP + 900),
        [Stop { attempt: 2 }, ResumeMusic]
    );
}

#[test]
fn repeated_taps_start_and_stop_in_turn() {
    let mut clips = ClipAttempts::default();
    let taps: Vec<_> = (0..4).map(|n| clips.tap("a", 30, true, TAP + n)).collect();
    assert_eq!(
        taps,
        [
            vec![Start { attempt: 1 }],
            vec![Stop { attempt: 1 }],
            vec![Start { attempt: 2 }],
            vec![Stop { attempt: 2 }],
        ]
    );
    clips.tap("a", 30, true, TAP + 10);
    assert_eq!(clips.report(1, Sounding, TAP + 20), [Stop { attempt: 1 }]);
    assert_eq!(clips.phase("a", TAP + 20), ClipPhase::Starting);
}

#[test]
fn a_failed_start_leaves_the_music_alone_and_can_be_tried_again() {
    let mut clips = tapped();
    assert_eq!(clips.report(1, Failed, TAP + 50), [Stop { attempt: 1 }]);
    assert_eq!(clips.tap("a", 30, true, TAP + 900), [Start { attempt: 2 }]);
    assert_eq!(clips.tick(LAST + 1), [], "it has a deadline of its own");
}

#[test]
fn the_music_goes_on_after_leaving_and_not_after_anything_else_happened() {
    let gone = [Stop { attempt: 1 }];
    assert_eq!(sounding().leave(), [Stop { attempt: 1 }, ResumeMusic]);
    assert_eq!(tapped().leave(), gone);
    assert_eq!(sounding().cut(), gone);
    assert_eq!(sounding().report(1, Interrupted, TAP + 500), gone);
    let mut clips = sounding();
    clips.cut();
    assert_eq!(clips.leave(), []);
    clips.tap("a", 30, false, TAP + 5_000);
    assert_eq!(clips.report(2, Sounding, TAP + 5_100), []);
    assert_eq!(
        clips.leave(),
        [Stop { attempt: 2 }],
        "that music is not ours"
    );
}
