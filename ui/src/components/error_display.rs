use dioxus::logger::tracing::warn;
use dioxus::prelude::ServerFnError;

/// Maps a ServerFnError to a short, user-facing message.
/// Logs the full technical error via tracing::warn for debugging.
pub fn friendly_error(error: &ServerFnError) -> String {
    warn!("Server error: {error:?}");

    match error {
        ServerFnError::ServerError { code: 401, .. }
        | ServerFnError::Request(dioxus::fullstack::RequestError::Status(_, 401)) => {
            "Session expired. Please log in again.".to_string()
        }
        ServerFnError::ServerError {
            code: 500, message, ..
        } => {
            if message.contains("not found") {
                "The requested item was not found.".to_string()
            } else if message.contains("not authorized") || message.contains("Not authorized") {
                "You don't have permission for this action.".to_string()
            } else if message.contains("already") {
                message.clone()
            } else {
                "Something went wrong. Try again.".to_string()
            }
        }
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE | api::FORBIDDEN_CODE | api::RATE_LIMITED_CODE,
            message,
            ..
        } => message.clone(),
        ServerFnError::ServerError { code, .. } => {
            format!("Server error ({code}). Try again.")
        }
        ServerFnError::Request(_) => {
            "Could not reach the server. Check your connection.".to_string()
        }
        _ => "Something went wrong. Try again.".to_string(),
    }
}

/// What the login form shows: the server's own words for a refusal or a
/// sign-in limit, and one fixed text for everything else.
pub fn login_failure_message(error: &ServerFnError) -> String {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE | api::RATE_LIMITED_CODE,
            message,
            ..
        } => message.clone(),
        _ => "Invalid username or password".to_string(),
    }
}

/// What the login form shows when reverse-proxy sign-in fails.
pub fn proxy_login_failure_message(error: &ServerFnError) -> String {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE | api::RATE_LIMITED_CODE | 401,
            message,
            ..
        } if !message.trim().is_empty() => message.clone(),
        _ => "Single sign-on failed. Try again or sign in with your password.".to_string(),
    }
}

/// Whether the server refused the request for a reason it gave for display.
pub fn is_refusal(error: &ServerFnError) -> bool {
    matches!(
        error,
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server_error(code: u16, message: &str) -> ServerFnError {
        ServerFnError::ServerError {
            message: message.to_string(),
            code,
            details: None,
        }
    }

    #[test]
    fn refusals_show_their_message() {
        let e = server_error(api::REFUSAL_CODE, "beets cannot start");
        assert_eq!(friendly_error(&e), "beets cannot start");
        let e = server_error(api::REFUSAL_CODE, "Folder not found");
        assert_eq!(friendly_error(&e), "Folder not found");
        assert!(is_refusal(&e));
        assert!(!is_refusal(&server_error(500, "Nothing to retry")));
    }

    #[test]
    fn forbidden_shows_its_message() {
        assert_eq!(
            friendly_error(&server_error(403, "Only an admin can do this")),
            "Only an admin can do this"
        );
    }

    #[test]
    fn rate_limits_show_their_message() {
        assert_eq!(
            friendly_error(&server_error(
                api::RATE_LIMITED_CODE,
                "Too many failed sign-ins on this server. Try again in 5 seconds."
            )),
            "Too many failed sign-ins on this server. Try again in 5 seconds."
        );
    }

    #[test]
    fn raw_server_errors_stay_generic() {
        let e = server_error(
            500,
            "error returned from database: (code: 14) unable to open",
        );
        assert_eq!(friendly_error(&e), "Something went wrong. Try again.");
    }

    #[test]
    fn login_failures_show_refusals_and_hide_the_rest() {
        assert_eq!(
            login_failure_message(&server_error(
                429,
                "Too many failed sign-ins on this server. Try again in 5 seconds."
            )),
            "Too many failed sign-ins on this server. Try again in 5 seconds."
        );
        assert_eq!(
            login_failure_message(&server_error(
                409,
                "There is no Soulbeet account named 'x'. An admin creates accounts in Settings > Users."
            )),
            "There is no Soulbeet account named 'x'. An admin creates accounts in Settings > Users."
        );
        assert_eq!(
            login_failure_message(&server_error(401, "Invalid username or password")),
            "Invalid username or password"
        );
        assert_eq!(
            login_failure_message(&server_error(500, "database locked")),
            "Invalid username or password"
        );
    }

    #[test]
    fn proxy_login_failures_show_auth_and_refusal_messages_and_hide_server_errors() {
        assert_eq!(
            proxy_login_failure_message(&server_error(
                401,
                "Proxy header authentication failed: untrusted peer"
            )),
            "Proxy header authentication failed: untrusted peer"
        );
        assert_eq!(
            proxy_login_failure_message(&server_error(
                409,
                "There is no Soulbeet account named 'alice'."
            )),
            "There is no Soulbeet account named 'alice'."
        );
        assert_eq!(
            proxy_login_failure_message(&server_error(500, "database locked")),
            "Single sign-on failed. Try again or sign in with your password."
        );
    }

    #[test]
    fn request_status_401_maps_to_session_expired() {
        let err = ServerFnError::Request(dioxus::fullstack::RequestError::Status(
            "Unauthorized".to_string(),
            401,
        ));
        assert_eq!(
            friendly_error(&err),
            "Session expired. Please log in again."
        );

        let err_503 = ServerFnError::Request(dioxus::fullstack::RequestError::Status(
            "Service Unavailable".to_string(),
            503,
        ));
        assert_eq!(
            friendly_error(&err_503),
            "Could not reach the server. Check your connection."
        );
    }
}
