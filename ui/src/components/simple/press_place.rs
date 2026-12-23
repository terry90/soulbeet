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
        self.press_at(now_ms())
    }

    /// What stands there has just changed, so the next moment belongs to what stood there before.
    pub fn changed(&mut self) {
        self.0.set(Some(now_ms()));
    }

    fn press_at(&mut self, now: i64) -> bool {
        let last = self.0.write().replace(now);
        !last.is_some_and(|last| (0..SAME_PRESS_MS).contains(&(now - last)))
    }
}

fn now_ms() -> i64 {
    let now = chrono::Utc::now().timestamp_millis();
    #[cfg(test)]
    let now = now + LATER.get();
    now
}

#[cfg(test)]
thread_local! {
    static LATER: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Lets time pass for every press place of this test.
#[cfg(test)]
pub fn later(ms: i64) {
    LATER.set(LATER.get() + ms);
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
            later(5_000);
            place.changed();
            assert!(!place.press(), "something else came into this place");
            later(501);
            assert!(place.press());
        });
    }
}
