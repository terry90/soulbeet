//! Keeps the guide where it is while the listener is busy in it.

use dioxus::prelude::*;

/// How long the guide counts as in use after the last touch, key or movement in it.
const IN_USE_MS: u32 = 1_500;

/// Whether songs that arrive may take the guide away. Not while something typed is in it, and not
/// under a finger or pointer that is about to press.
#[derive(Clone, Copy, PartialEq)]
pub struct GuideHold {
    typed: Signal<bool>,
    in_use: Signal<bool>,
    uses: Signal<u64>,
}

impl GuideHold {
    /// `link` is the one the guide shows.
    pub fn use_new(link: Signal<String>) -> Self {
        let mut typed = use_signal(|| !link.peek().trim().is_empty());
        use_effect(move || {
            if link.read().trim().is_empty() && *typed.peek() {
                typed.set(false);
            }
        });
        Self {
            typed,
            in_use: use_signal(|| false),
            uses: use_signal(|| 0),
        }
    }

    pub fn holds(self) -> bool {
        (self.typed)() || (self.in_use)()
    }

    /// The listener is done with the guide.
    pub fn release(mut self) {
        self.typed.set(false);
        self.in_use.set(false);
    }

    pub(super) fn typing(mut self) {
        if !*self.typed.peek() {
            self.typed.set(true);
        }
    }

    pub(super) fn touch(mut self) {
        self.uses += 1;
        if *self.in_use.peek() {
            return;
        }
        self.in_use.set(true);
        spawn(async move {
            loop {
                let seen = *self.uses.peek();
                crate::sleep_ms(IN_USE_MS).await;
                if *self.uses.peek() == seen {
                    break;
                }
            }
            self.in_use.set(false);
        });
    }
}
