use std::pin::pin;

use dioxus::prelude::*;
use futures::channel::oneshot;
use futures::future::{select, Either};

use crate::sleep_ms;

/// Rings once, for the last time it was set. Dioxus 0.7.10 never comes back from cancelling a task
/// that was about to run, so a task that is not needed any more ends on its own.
#[derive(Clone, Copy)]
pub(crate) struct Alarm(CopyValue<Option<oneshot::Sender<()>>>);

pub(crate) fn use_alarm() -> Alarm {
    Alarm(use_hook(|| CopyValue::new(None)))
}

impl Alarm {
    pub(crate) fn set(mut self, ms: u32, ring: impl FnOnce() + 'static) {
        let (is_set, stopped) = oneshot::channel();
        self.0.set(Some(is_set));
        spawn(async move {
            if let Either::Right(_) = select(stopped, pin!(sleep_ms(ms))).await {
                ring();
            }
        });
    }

    pub(crate) fn stop(mut self) {
        self.0.set(None);
    }
}
