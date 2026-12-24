//! Keeps the second press of a double press from an action that has just appeared under it.

use dioxus::prelude::*;

/// For this long a press is still meant for what stood in the same place before.
const TOO_SOON_MS: u32 = 500;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PressGuard {
    on: Signal<bool>,
    turn: Signal<u32>,
}

pub(super) fn use_press_guard() -> PressGuard {
    PressGuard {
        on: use_signal(|| false),
        turn: use_signal(|| 0),
    }
}

impl PressGuard {
    /// An action takes the place of something else now.
    pub fn start(mut self) {
        self.turn += 1;
        let turn = *self.turn.peek();
        self.on.set(true);
        spawn(async move {
            crate::sleep_ms(TOO_SOON_MS).await;
            if *self.turn.peek() == turn {
                self.on.set(false);
            }
        });
    }

    pub fn on(self) -> bool {
        (self.on)()
    }
}
