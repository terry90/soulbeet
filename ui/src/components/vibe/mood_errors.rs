//! Why a request about a mood came to nothing: words for the listener, the reason for the log.

use dioxus::fullstack::RequestError;
use dioxus::logger::tracing::warn;
use dioxus::prelude::ServerFnError;
use serde_json::Value;
use shared::failure::{Failure, FailureCode};
use soulbeet_i18n::Translator;

use super::NoAnswer;

impl From<ServerFnError> for NoAnswer {
    fn from(error: ServerFnError) -> Self {
        warn!("No answer about this mood: {error}");
        match error {
            ServerFnError::ServerError { code: 401, .. }
            | ServerFnError::Request(RequestError::Status(_, 401)) => Self::SignedOut,
            _ => Self::Failed,
        }
    }
}

/// Why a Living Mix was not saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSaved {
    /// The server takes no mix like this, however often it is sent.
    Refused,
    Failed,
}

impl NotSaved {
    /// `details` is the server's own description of its failure, when it sent one.
    pub fn from_details(details: Option<&Value>) -> Self {
        let failure =
            details.and_then(|details| serde_json::from_value::<Failure>(details.clone()).ok());
        match failure {
            Some(failure) if failure.code == FailureCode::InvalidInput => Self::Refused,
            _ => Self::Failed,
        }
    }

    pub fn words(self, t: Translator) -> &'static str {
        match self {
            Self::Refused => t.vibe_mood_save_refused(),
            Self::Failed => t.vibe_mood_save_failed(),
        }
    }
}

impl From<ServerFnError> for NotSaved {
    fn from(error: ServerFnError) -> Self {
        warn!("This Living Mix was not saved: {error}");
        match error {
            ServerFnError::ServerError { details, .. } => Self::from_details(details.as_ref()),
            _ => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::{RetryAdvice, Stage};

    fn server_error(code: u16, details: Option<Value>) -> ServerFnError {
        ServerFnError::ServerError { message: "words for the log".to_string(), code, details }
    }

    fn failure(code: FailureCode) -> Option<Value> {
        let failure = Failure::new(code, Stage::Input, RetryAdvice::NotRetryable, "no");
        serde_json::to_value(failure).ok()
    }

    #[test]
    fn an_ended_session_is_told_apart_from_a_failure() {
        assert_eq!(NoAnswer::from(server_error(401, None)), NoAnswer::SignedOut);
        let unreadable = failure(FailureCode::NavidromeUnreachable);
        assert_eq!(NoAnswer::from(server_error(409, unreadable)), NoAnswer::Failed);
    }

    #[test]
    fn a_mix_the_server_does_not_take_is_not_blamed_on_the_connection() {
        let refused = server_error(409, failure(FailureCode::InvalidInput));
        assert_eq!(NotSaved::from(refused), NotSaved::Refused);
        for lost in [
            server_error(409, failure(FailureCode::SettingsUnreadable)),
            server_error(502, None),
        ] {
            assert_eq!(NotSaved::from(lost), NotSaved::Failed);
        }
    }
}
