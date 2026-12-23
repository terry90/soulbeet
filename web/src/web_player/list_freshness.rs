//! Follows how fresh the page's list of transfers is, apart from the player's own connection.

use dioxus::prelude::*;
use shared::freshness::{Freshness, FreshnessWatch};

#[derive(Clone, Copy, PartialEq)]
pub struct ListFreshness {
    watch: Signal<FreshnessWatch>,
    shown: Signal<Freshness>,
    /// Tells the timer of an earlier change that it is not needed any more.
    turn: Signal<u64>,
    lists: Signal<u32>,
}

pub fn use_list_freshness() -> ListFreshness {
    ListFreshness {
        watch: use_signal(FreshnessWatch::default),
        shown: use_signal(Freshness::default),
        turn: use_signal(|| 0),
        lists: use_signal(|| 0),
    }
}

impl ListFreshness {
    pub fn get(self) -> Freshness {
        (self.shown)()
    }

    pub fn peek(self) -> Freshness {
        *self.shown.peek()
    }

    pub fn shown(self) -> ReadSignal<Freshness> {
        self.shown.into()
    }

    /// How many complete lists came. Whatever changed before the last one may have been missed.
    pub fn lists(self) -> u32 {
        (self.lists)()
    }
}

#[cfg(feature = "web")]
impl ListFreshness {
    /// The list of the account that signed in is asked for.
    pub fn start(mut self) {
        self.watch.write().start(now_ms());
        self.settle();
    }

    pub fn listed(mut self) {
        self.watch.write().listed();
        self.lists += 1;
        self.settle();
    }

    pub fn gone(mut self) {
        self.watch.write().gone(now_ms());
        self.settle();
    }

    pub fn stop(mut self) {
        self.watch.write().stop();
        self.settle();
    }

    fn settle(mut self) {
        let watch = *self.watch.peek();
        let now = now_ms();
        let next = watch.at(now);
        if *self.shown.peek() != next {
            self.shown.set(next);
        }
        let turn = self.turn.peek().wrapping_add(1);
        self.turn.set(turn);
        if let Some(left) = watch.changes_in(now) {
            spawn(async move {
                ui::sleep_ms(u32::try_from(left).unwrap_or(u32::MAX)).await;
                if *self.turn.peek() == turn {
                    self.settle();
                }
            });
        }
    }
}

/// Milliseconds since the page started, whatever happens to the clock of the computer.
#[cfg(feature = "web")]
fn now_ms() -> u64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0, |performance| performance.now() as u64)
}
