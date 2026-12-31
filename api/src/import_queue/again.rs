//! The runs the queue makes by itself of an import that failed for a reason that passes: its
//! library database was locked, or nobody answered what its files are.

use serde::{Deserialize, Serialize};
use soulbeet::{FailKind, ImportOutcome};
use std::time::Duration;

const MINUTE: Duration = Duration::from_secs(60);

/// Another program lets its lock go within minutes. A lock that stays (a network share SQLite
/// cannot lock) ends as a failure the person retries.
const LOCK_WAITS_MIN: [u32; 3] = [1, 5, 15];

/// The service that knows the music refuses everybody at times, for minutes or for hours: after
/// these, every hour until a day is over.
const LOOKUP_WAITS_MIN: [u32; 4] = [1, 5, 15, 30];
const HOURLY_LOOKUPS: usize = 23;

/// How often the queue ran an import again by itself since a person last decided, by what the run
/// before had failed with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomaticRuns {
    #[serde(default)]
    pub locked: usize,
    #[serde(default)]
    pub lookup: usize,
}

impl AutomaticRuns {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// How long the queue waits before each run it makes by itself.
pub(super) struct Waits {
    pub(super) locked: Vec<Duration>,
    pub(super) lookup: Vec<Duration>,
}

impl Default for Waits {
    fn default() -> Self {
        let minutes = |waits: &[u32]| waits.iter().map(|n| MINUTE * *n).collect::<Vec<_>>();
        let hourly = std::iter::repeat_n(MINUTE * 60, HOURLY_LOOKUPS);
        Waits {
            locked: minutes(&LOCK_WAITS_MIN),
            lookup: minutes(&LOOKUP_WAITS_MIN).into_iter().chain(hourly).collect(),
        }
    }
}

impl Waits {
    /// How long until an import runs again that ended with `outcome` after `runs`, and its runs
    /// once it does. None when it is left for a person.
    pub(super) fn next(
        &self,
        outcome: &ImportOutcome,
        runs: AutomaticRuns,
    ) -> Option<(Duration, AutomaticRuns)> {
        let (wait, runs) = match outcome {
            outcome if is_locked(outcome) => {
                let locked = runs.locked + 1;
                (self.locked.get(runs.locked)?, AutomaticRuns { locked, ..runs })
            }
            ImportOutcome::LookupFailed { .. } => {
                let lookup = runs.lookup + 1;
                (self.lookup.get(runs.lookup)?, AutomaticRuns { lookup, ..runs })
            }
            _ => return None,
        };
        // Songs that failed at one moment do not all come back at one moment.
        Some((*wait + up_to(*wait / 10), runs))
    }

    /// `next` for an import without rows, whose caller waits for the answer. A lock is worth its
    /// time. A refused lookup is not: the caller is told and has its own way to try again.
    pub(super) fn next_unwatched(
        &self,
        outcome: &ImportOutcome,
        runs: AutomaticRuns,
    ) -> Option<(Duration, AutomaticRuns)> {
        is_locked(outcome).then(|| self.next(outcome, runs)).flatten()
    }

    /// How long until a run that was due at `at` is made by a server that started at `now`.
    pub(super) fn after_restart(&self, at: i64, now: i64) -> Duration {
        match u64::try_from(at.saturating_sub(now)) {
            Ok(left) if left > 0 => Duration::from_secs(left),
            _ => up_to(self.lookup.first().copied().unwrap_or(MINUTE)),
        }
    }
}

/// Any time from none to `most`.
fn up_to(most: Duration) -> Duration {
    most.mul_f64(rand::random::<f64>())
}

fn is_locked(outcome: &ImportOutcome) -> bool {
    let locked = FailKind::LibraryLocked;
    matches!(outcome, ImportOutcome::Failed { kind, .. } if *kind == locked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused() -> ImportOutcome {
        ImportOutcome::LookupFailed {
            source: "MusicBrainz".into(),
            message: "too many 503 error responses".into(),
        }
    }

    fn locked() -> ImportOutcome {
        ImportOutcome::Failed {
            kind: FailKind::LibraryLocked,
            message: "database is locked".into(),
        }
    }

    /// The waits between the runs of an import that always ends with `outcome`.
    fn waits(outcome: &ImportOutcome) -> Vec<Duration> {
        let mut runs = AutomaticRuns::default();
        let next = || {
            let (wait, after) = Waits::default().next(outcome, runs)?;
            runs = after;
            Some(wait)
        };
        std::iter::from_fn(next).collect()
    }

    fn assert_about(waits: &[Duration], minutes: &[u32]) {
        assert_eq!(waits.len(), minutes.len());
        for (wait, minutes) in waits.iter().zip(minutes) {
            let least = MINUTE * *minutes;
            assert!((least..=least + least / 10).contains(wait), "{wait:?}");
        }
    }

    #[test]
    fn a_refused_lookup_is_asked_again_after_minutes_and_then_every_hour_for_a_day() {
        let waits = waits(&refused());
        let minutes: Vec<u32> = [1, 5, 15, 30].into_iter().chain([60; 23]).collect();
        assert_about(&waits, &minutes);
        let day = MINUTE * 60 * 24;
        let all: Duration = waits.iter().sum();
        assert!((day - MINUTE * 10..day + day / 10).contains(&all), "{all:?}");
    }

    #[test]
    fn a_locked_library_is_tried_again_for_minutes_only() {
        assert_about(&waits(&locked()), &[1, 5, 15]);
    }

    #[test]
    fn a_lock_after_refused_lookups_has_all_its_own_runs() {
        let runs = AutomaticRuns {
            locked: 0,
            lookup: 9,
        };
        let (wait, after) = Waits::default().next(&locked(), runs).unwrap();
        assert_about(&[wait], &[1]);
        assert_eq!((after.locked, after.lookup), (1, 9));
    }

    #[test]
    fn songs_refused_at_one_moment_do_not_come_back_at_one_moment() {
        let next = || Waits::default().next(&refused(), AutomaticRuns::default());
        let waits: std::collections::HashSet<_> =
            (0..40).map(|_| next().unwrap().0.as_millis()).collect();
        assert!(waits.len() > 10, "{waits:?}");
    }

    #[test]
    fn other_failures_are_left_for_a_person() {
        let failed = ImportOutcome::Failed {
            kind: FailKind::Beets,
            message: "beets exited with code 1".into(),
        };
        assert_eq!(waits(&failed).len(), 0);
    }

    #[test]
    fn a_caller_waits_for_a_lock_and_not_for_a_refused_lookup() {
        let waits = Waits::default();
        let runs = AutomaticRuns::default();
        assert!(waits.next_unwatched(&locked(), runs).is_some());
        assert_eq!(waits.next_unwatched(&refused(), runs), None);
    }

    #[test]
    fn a_restart_keeps_the_time_and_spreads_what_is_overdue() {
        let waits = Waits::default();
        let ahead = waits.after_restart(1_000 + 600, 1_000);
        assert_eq!(ahead, MINUTE * 10);
        let overdue: std::collections::HashSet<_> =
            (0..40).map(|_| waits.after_restart(10, 1_000).as_millis()).collect();
        assert!(overdue.len() > 10, "{overdue:?}");
        assert!(overdue.iter().all(|ms| *ms <= 60_000), "{overdue:?}");
    }
}
