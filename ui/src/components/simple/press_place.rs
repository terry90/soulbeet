use dioxus::prelude::*;

/// A double tap, or a second one because the first seemed slow, is over by then.
const SAME_PRESS_MS: i64 = 500;

/// A place that holds one button after another, such as Play mix where Reset filters stood. A press
/// that follows the last one there this soon was meant for what stood there before.
#[derive(Clone, Copy, PartialEq)]
pub struct PressPlace(CopyValue<Option<i64>>);

pub fn use_press_place() -> PressPlace {
    PressPlace(use_hook(|| CopyValue::new(None)))
}

impl PressPlace {
    /// Takes every press on the place, also one that does nothing, and says whether it counts.
    pub fn press(&mut self) -> bool {
        self.press_at(chrono::Utc::now().timestamp_millis())
    }

    fn press_at(&mut self, now: i64) -> bool {
        let last = self.0.write().replace(now);
        !last.is_some_and(|last| (0..SAME_PRESS_MS).contains(&(now - last)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_right_after_another_does_not_count() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut place = PressPlace(CopyValue::new(None));
            assert!(place.press_at(10_000));
            assert!(!place.press_at(10_120));
            // Three quick taps are still one press.
            assert!(!place.press_at(10_619));
            assert!(place.press_at(11_119));
            // A clock that was set back holds nothing up.
            assert!(place.press_at(4_000));
        });
    }
}
