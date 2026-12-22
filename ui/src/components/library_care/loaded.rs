use std::future::Future;

use dioxus::prelude::*;
use shared::failure::{Failure, FailureCode};
use soulbeet_i18n::Translator;

use super::server::is_older;
use crate::{friendly_error_in, friendly_failure_message};

/// Why a request of this page failed, for its listener.
pub(super) fn reason(error: &ServerFnError, t: Translator) -> String {
    if is_older(error) {
        return t.care_server_too_old().to_string();
    }
    let Some(failure) = failure_in(error) else {
        return friendly_error_in(error, t);
    };
    match failure.code {
        FailureCode::AlreadyRunning => t.care_already_running().to_string(),
        FailureCode::DeletePathUnresolved => t.care_folder_unreadable().to_string(),
        _ => friendly_failure_message(&failure, t),
    }
}

/// The refusal a server sent with its error, which says more than its words.
pub(super) fn failure_in(error: &ServerFnError) -> Option<Failure> {
    let ServerFnError::ServerError {
        details: Some(details),
        ..
    } = error
    else {
        return None;
    };
    serde_json::from_value(details.clone()).ok()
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

    /// What was known is about something else than what is asked for from now on.
    pub fn forget(mut self) {
        self.known.set(None);
        self.failed.set(None);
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

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::{RetryAdvice, Stage};
    use soulbeet_i18n::Locale;

    #[test]
    fn a_refusal_is_said_in_the_language_of_its_listener() {
        let refused = |code| {
            let words = "The words of the server.";
            let failure = Failure::new(code, Stage::Input, RetryAdvice::NotRetryable, words);
            ServerFnError::ServerError {
                message: words.into(),
                code: 409,
                details: serde_json::to_value(failure).ok(),
            }
        };
        for (code, said) in [
            (
                FailureCode::AlreadyRunning,
                "Cover und Songtexte werden bereits aktualisiert.",
            ),
            (
                FailureCode::DeletePathUnresolved,
                "Dieser Ordner kann gerade nicht gelesen werden.",
            ),
            (FailureCode::InvalidInput, "Ungültige Eingabe."),
        ] {
            assert_eq!(reason(&refused(code), Translator(Locale::De)), said);
        }
    }
}
