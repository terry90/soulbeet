//! How fresh the Transfers list is, and what may be done with it. Playback and the library have
//! connections of their own, which this says nothing about.

use serde::{Deserialize, Serialize};

use crate::transfers::TransferAction;

/// How long a connection may be gone before its list counts as old. A phone that wakes up is back
/// sooner.
pub const GONE_AFTER_MS: u64 = 1_000;
/// How long the first list may take before its listener hears that it is late.
pub const LATE_AFTER_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    /// Asked for the first time.
    #[default]
    Asking,
    /// Still no list, after an attempt that failed or took long. The next one is on its way.
    Unanswered,
    /// A complete list came over the connection that is open.
    Live,
    /// The last complete list. Its connection is gone, and the next one is on its way.
    Stale,
    /// Nobody asks for a list: signed out, refused, or Offline Only.
    Off,
}

impl Freshness {
    /// Whether a complete list came at all. Only then is an empty one a fact about the server.
    pub fn has_list(self) -> bool {
        matches!(self, Self::Live | Self::Stale)
    }

    /// Whether to say so and offer another attempt.
    pub fn is_reconnecting(self) -> bool {
        matches!(self, Self::Unanswered | Self::Stale)
    }

    /// Whether a request that needs no list waits, such as a download of a picked source. Only
    /// where a connection was: some never let one through, and the request itself says what is
    /// wrong.
    pub fn holds_requests(self) -> bool {
        self == Self::Stale
    }

    /// Whether anything on the list may be changed: stopped, imported, discarded or taken off it.
    pub fn allows_changes(self) -> bool {
        self == Self::Live
    }

    /// Whether a row still offers `action`. What only shows something works on an old row as well.
    pub fn allows(self, action: TransferAction) -> bool {
        self.allows_changes() || only_shows(action)
    }
}

fn only_shows(action: TransferAction) -> bool {
    use TransferAction as Action;
    match action {
        Action::Details => true,
        Action::PickSource
        | Action::TryAgain
        | Action::MatchAgain
        | Action::ChooseMatch
        | Action::EditTags
        | Action::CurrentTags
        | Action::CheckLibrary
        | Action::StopDownloads
        | Action::RemoveFromList
        | Action::Discard => false,
    }
}

/// Follows the connections of one account's list. Times are milliseconds of any clock that does
/// not go back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FreshnessWatch {
    phase: Phase,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Off,
    Asking {
        since: u64,
    },
    Unanswered,
    Live,
    Gone {
        since: u64,
    },
}

impl FreshnessWatch {
    /// The list of an account is asked for, and nothing of it is known.
    pub fn start(&mut self, now: u64) {
        self.phase = Phase::Asking { since: now };
    }

    /// A complete list came over the open connection. A greeting or a progress message is none.
    pub fn listed(&mut self) {
        self.phase = Phase::Live;
    }

    /// The connection ended, or an attempt at one failed.
    pub fn gone(&mut self, now: u64) {
        self.phase = match self.phase {
            Phase::Asking { .. } => Phase::Unanswered,
            Phase::Live => Phase::Gone { since: now },
            // Its first moment counts, not the last attempt.
            phase => phase,
        };
    }

    /// Nobody asks any more.
    pub fn stop(&mut self) {
        self.phase = Phase::Off;
    }

    pub fn at(&self, now: u64) -> Freshness {
        let is_over = |since: u64, wait: u64| now.saturating_sub(since) >= wait;
        match self.phase {
            Phase::Off => Freshness::Off,
            Phase::Asking { since } if is_over(since, LATE_AFTER_MS) => Freshness::Unanswered,
            Phase::Asking { .. } => Freshness::Asking,
            Phase::Unanswered => Freshness::Unanswered,
            Phase::Gone { since } if is_over(since, GONE_AFTER_MS) => Freshness::Stale,
            Phase::Live | Phase::Gone { .. } => Freshness::Live,
        }
    }

    /// In how many milliseconds `at` changes by itself, if it does.
    pub fn changes_in(&self, now: u64) -> Option<u64> {
        let left = |since: u64, wait: u64| wait.checked_sub(now.saturating_sub(since));
        match self.phase {
            Phase::Asking { since } => left(since, LATE_AFTER_MS),
            Phase::Gone { since } => left(since, GONE_AFTER_MS),
            Phase::Off | Phase::Unanswered | Phase::Live => None,
        }
        .filter(|&left| left > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_that_needs_no_list_waits_only_for_a_connection_that_was_there() {
        for (freshness, waits) in [
            (Freshness::Asking, false),
            (Freshness::Unanswered, false),
            (Freshness::Live, false),
            (Freshness::Stale, true),
            (Freshness::Off, false),
        ] {
            assert_eq!(freshness.holds_requests(), waits, "{freshness:?}");
        }
    }

    fn asked_at(now: u64) -> FreshnessWatch {
        let mut watch = FreshnessWatch::default();
        watch.start(now);
        watch
    }

    #[test]
    fn a_first_list_that_is_late_or_failed_is_told_and_never_taken_for_an_empty_one() {
        let mut watch = asked_at(100);
        assert_eq!(watch.at(100), Freshness::Asking);
        assert_eq!(watch.changes_in(100), Some(LATE_AFTER_MS));
        assert_eq!(watch.at(99 + LATE_AFTER_MS), Freshness::Asking);
        assert_eq!(watch.at(100 + LATE_AFTER_MS), Freshness::Unanswered);
        assert_eq!(watch.changes_in(100 + LATE_AFTER_MS), None);
        assert!(!watch.at(60_000).has_list());

        // An attempt that failed is told at once, and stays told through the next ones.
        let mut failed = asked_at(100);
        failed.gone(150);
        failed.gone(2_000);
        assert_eq!(failed.at(150), Freshness::Unanswered);
        assert_eq!(failed.at(60_000), Freshness::Unanswered);

        for watch in [&mut watch, &mut failed] {
            watch.listed();
            assert_eq!(watch.at(60_001), Freshness::Live);
            assert!(watch.at(60_001).has_list());
        }
    }

    #[test]
    fn a_short_gap_is_not_told_and_a_long_one_counts_from_its_first_moment() {
        let mut watch = asked_at(0);
        watch.listed();
        assert_eq!(watch.changes_in(9_000), None, "a quiet list stays fresh");
        watch.gone(10_000);
        assert_eq!(watch.at(10_999), Freshness::Live);
        assert_eq!(watch.changes_in(10_400), Some(600));
        watch.listed();
        assert_eq!(watch.at(20_000), Freshness::Live);

        watch.gone(30_000);
        watch.gone(30_900);
        assert_eq!(watch.at(31_000), Freshness::Stale);
        assert_eq!(watch.changes_in(31_000), None);
        // The next connection alone changes nothing. Its list does.
        assert_eq!(watch.at(90_000), Freshness::Stale);
        watch.listed();
        assert_eq!(watch.at(90_000), Freshness::Live);
    }

    #[test]
    fn nothing_is_told_once_nobody_asks_and_the_next_account_starts_over() {
        let mut watch = asked_at(0);
        watch.listed();
        watch.stop();
        watch.gone(5);
        assert_eq!(watch.at(60_000), Freshness::Off);
        assert!(!watch.at(60_000).is_reconnecting());
        watch.start(60_000);
        assert_eq!(watch.at(60_000), Freshness::Asking);
        assert!(!watch.at(60_000).has_list());
    }

    #[test]
    fn an_old_row_shows_its_details_and_changes_nothing() {
        use TransferAction::*;
        let changes = [
            PickSource,
            TryAgain,
            MatchAgain,
            ChooseMatch,
            EditTags,
            CurrentTags,
            CheckLibrary,
            StopDownloads,
            CheckLibrary,
            RemoveFromList,
            Discard,
        ];
        for freshness in [
            Freshness::Asking,
            Freshness::Unanswered,
            Freshness::Stale,
            Freshness::Off,
        ] {
            assert!(freshness.allows(Details), "{freshness:?}");
            assert!(!freshness.allows_changes(), "{freshness:?}");
            for action in changes {
                assert!(!freshness.allows(action), "{freshness:?} {action:?}");
            }
        }
        assert!(changes
            .into_iter()
            .all(|action| Freshness::Live.allows(action)));
    }
}
