use std::future::Future;

use dioxus::prelude::*;
use soulbeet_i18n::Translator;

use super::server::is_older;
use crate::friendly_error;

/// Why a request of this page failed, for its listener.
pub(super) fn reason(error: &ServerFnError, t: Translator) -> String {
    if is_older(error) {
        t.care_server_too_old().to_string()
    } else {
        friendly_error(error)
    }
}

/// The answer to the last of several requests for the same thing. Late answers to older ones are
/// dropped, and what was known stays until a new answer replaces it.
#[derive(PartialEq)]
pub(super) struct Loaded<T: 'static> {
    known: Signal<Option<T>>,
    failed: Signal<Option<String>>,
    loading: Signal<bool>,
    turn: Signal<u64>,
}

impl<T: 'static> Clone for Loaded<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for Loaded<T> {}

pub(super) fn use_loaded<T: 'static>() -> Loaded<T> {
    Loaded {
        known: use_signal(|| None),
        failed: use_signal(|| None),
        loading: use_signal(|| true),
        turn: use_signal(|| 0),
    }
}

impl<T: Clone + 'static> Loaded<T> {
    pub fn load(
        mut self,
        answer: impl Future<Output = Result<T, ServerFnError>> + 'static,
        t: Translator,
    ) {
        self.turn += 1;
        let turn = *self.turn.peek();
        self.loading.set(true);
        spawn(async move {
            let answer = answer.await;
            if *self.turn.peek() != turn {
                return;
            }
            match answer {
                Ok(value) => {
                    self.known.set(Some(value));
                    self.failed.set(None);
                }
                Err(error) => self.failed.set(Some(reason(&error, t))),
            }
            self.loading.set(false);
        });
    }

    pub fn known(self) -> Option<T> {
        self.known.cloned()
    }

    pub fn failed(self) -> Option<String> {
        self.failed.cloned()
    }

    pub fn loading(self) -> bool {
        *self.loading.read()
    }

    /// Counts the requests, so an action can tell that its list was replaced meanwhile.
    pub fn turn(self) -> u64 {
        *self.turn.peek()
    }
}
