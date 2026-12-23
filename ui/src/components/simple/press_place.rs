use dioxus::core::{provide_root_context, spawn_forever, try_consume_context};
use dioxus::prelude::*;

/// A double tap, or a second one because the first seemed slow, is over by then.
const SAME_PRESS_MS: i64 = 500;

/// Tells when a finger, or a key that presses buttons, goes down, and forgets it once the click
/// that ends it is over. A screen reader sends a click without either.
const TELL_PRESSES: &str = r#"
    let presses = 0;
    const down = () => { presses += 1; dioxus.send(Date.now()); };
    const up = () => {
        const press = presses;
        setTimeout(() => { if (press === presses) dioxus.send(null); }, 100);
    };
    const presses_buttons = ({ key }) => key === "Enter" || key === " ";
    addEventListener("pointerdown", (event) => { if (event.isPrimary && event.button === 0) down(); }, true);
    addEventListener("keydown", (event) => { if (presses_buttons(event) && !event.repeat) down(); }, true);
    addEventListener("pointerup", (event) => { if (event.isPrimary) up(); }, true);
    addEventListener("pointercancel", (event) => { if (event.isPrimary) up(); }, true);
    addEventListener("keyup", (event) => { if (presses_buttons(event)) up(); }, true);
    addEventListener("blur", up);
    await new Promise(() => {});
"#;

/// When the press that is under way began, for every place of the app.
#[derive(Clone, Copy, PartialEq)]
struct UnderWay {
    began: CopyValue<Option<i64>>,
    is_told: CopyValue<bool>,
}

impl UnderWay {
    fn new() -> Self {
        Self {
            began: CopyValue::new_in_scope(None, ScopeId::ROOT),
            is_told: CopyValue::new_in_scope(false, ScopeId::ROOT),
        }
    }

    fn held_ms_at(self, now: i64) -> u64 {
        self.began.peek().map_or(0, |began| now.saturating_sub(began).max(0) as u64)
    }

    fn listen(mut self) {
        if self.is_told.replace(true) {
            return;
        }
        let mut told = document::eval(TELL_PRESSES);
        spawn_forever(async move {
            while let Ok(began) = told.recv::<Option<f64>>().await {
                self.began.set(began.map(|ms| ms as i64));
            }
        });
    }
}

/// A place that holds one button after another, such as Play mix where Reset filters stood. A press
/// whose finger or key went down this soon after the last one there was meant for what stood there
/// before, however long it is held.
#[derive(Clone, Copy, PartialEq)]
pub struct PressPlace {
    last: CopyValue<Option<i64>>,
    under_way: UnderWay,
}

pub fn use_press_place() -> PressPlace {
    let under_way = use_under_way();
    use_hook(|| PressPlace { last: CopyValue::new(None), under_way })
}

fn use_under_way() -> UnderWay {
    let under_way =
        use_hook(|| try_consume_context().unwrap_or_else(|| provide_root_context(UnderWay::new())));
    use_effect(move || under_way.listen());
    under_way
}

/// Tells how many milliseconds the press that is under way is held already, for a rule like that of
/// [`PressPlace`] on a clock of its own.
pub fn use_held_ms() -> impl Fn() -> u64 + Copy {
    let under_way = use_under_way();
    move || under_way.held_ms_at(chrono::Utc::now().timestamp_millis())
}

impl PressPlace {
    /// Takes every press on the place, also one that does nothing, and says whether it counts.
    pub fn press(&mut self) -> bool {
        let began = *self.under_way.began.peek();
        self.press_at(now_ms(), began)
    }

    /// What stands there has just changed, so the next moment belongs to what stood there before.
    pub fn changed(&mut self) {
        self.last.set(Some(now_ms()));
    }

    fn press_at(&mut self, now: i64, began: Option<i64>) -> bool {
        let Some(last) = self.last.write().replace(now) else {
            return true;
        };
        // A clock that was set back holds nothing up.
        now < last || began.unwrap_or(now) - last >= SAME_PRESS_MS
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

    fn at_a_place(check: impl FnOnce(PressPlace)) {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            check(PressPlace { last: CopyValue::new(None), under_way: UnderWay::new() });
        });
    }

    #[test]
    fn a_press_right_after_another_does_not_count() {
        at_a_place(|mut place| {
            assert!(place.press_at(10_000, None));
            assert!(!place.press_at(10_120, None));
            // Three quick taps are still one press.
            assert!(!place.press_at(10_619, None));
            assert!(place.press_at(11_119, None));
            // A clock that was set back holds nothing up.
            assert!(place.press_at(4_000, Some(3_900)));
        });
    }

    #[test]
    fn a_press_tells_how_long_it_is_held() {
        at_a_place(|place| {
            let mut under_way = place.under_way;
            assert_eq!(under_way.held_ms_at(10_000), 0, "a screen reader");
            under_way.began.set(Some(9_400));
            assert_eq!(under_way.held_ms_at(10_000), 600);
            assert_eq!(under_way.held_ms_at(9_000), 0, "the clock was set back");
        });
    }

    #[test]
    fn a_press_counts_from_the_moment_the_finger_goes_down() {
        for (down, up, counts) in [
            (Some(10_100), 10_550, false),
            (Some(10_600), 10_650, true),
            // It was already down when the button changed.
            (Some(9_950), 10_700, false),
            (None, 10_300, false),
            (None, 10_600, true),
        ] {
            at_a_place(|mut place| {
                assert!(place.press_at(10_000, Some(9_940)));
                assert_eq!(place.press_at(up, down), counts, "{down:?} to {up}");
            });
        }
    }
}
