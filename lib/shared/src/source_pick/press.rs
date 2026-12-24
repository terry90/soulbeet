//! Which presses on the bar count.

/// How long one place belongs to the action that was last pressed there.
const STAYS_MS: i64 = 500;

/// What the bar offers. Each of them can take the place of another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarAction {
    Download,
    SearchAgain,
    Cancel,
    Retry,
    OtherSource,
    ViewTransfers,
}

/// The second tap of a double tap is not meant for the action that has just come to its place,
/// however long the finger stays down.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Presses {
    last: Option<(BarAction, i64)>,
}

impl Presses {
    /// Whether a press on `action` counts. Its finger or key went down `held_ms` before `now_ms`.
    /// One that does not count starts the time again.
    pub fn takes(&mut self, action: BarAction, now_ms: i64, held_ms: u64) -> bool {
        let began = now_ms.saturating_sub_unsigned(held_ms);
        let before = (self.last)
            .filter(|(before, at)| *before != action && began - at < STAYS_MS)
            .map(|(before, _)| before);
        self.last = Some((before.unwrap_or(action), now_ms));
        before.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_right_after_the_last_one_on_its_place_does_not_count() {
        for (first, second) in [
            (BarAction::OtherSource, BarAction::Download),
            (BarAction::Download, BarAction::ViewTransfers),
            (BarAction::Download, BarAction::OtherSource),
            (BarAction::Cancel, BarAction::ViewTransfers),
        ] {
            let mut presses = Presses::default();
            assert!(presses.takes(first, 1_000, 0));
            assert!(!presses.takes(second, 1_499, 0));
            assert!(!presses.takes(second, 1_998, 0), "the time starts again");
            assert!(presses.takes(second, 2_498, 0));
        }
    }

    #[test]
    fn a_press_that_is_held_counts_from_when_it_went_down() {
        let mut presses = Presses::default();
        assert!(presses.takes(BarAction::OtherSource, 1_000, 0));
        assert!(!presses.takes(BarAction::Download, 1_900, 700));
        assert!(presses.takes(BarAction::Download, 2_900, 500));
    }

    #[test]
    fn the_same_action_can_be_pressed_again_at_once() {
        let mut presses = Presses::default();
        assert!(presses.takes(BarAction::Retry, 1_000, 0));
        assert!(presses.takes(BarAction::Retry, 1_001, 0));
    }
}
