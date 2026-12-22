use api::auth::SsoError;
use dioxus::fullstack::RequestError;
use dioxus::prelude::ServerFnError;
use shared::sign_in::SignInRefusal;
use soulbeet_i18n::Translator;

/// Why a sign-in did not go through. It holds nothing of the server's text, so
/// none can reach the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInFailure {
    /// The username or the password is wrong. Which one is never told apart.
    Credentials,
    /// Too many attempts, with the seconds to wait when the server gave them.
    Wait(Option<u32>),
    /// This server takes sign-ins over HTTPS only.
    NeedsHttps,
    /// A reason only the server's owner can change.
    Refused,
    /// No usable answer: a timeout, a server error or a reply that makes no sense.
    Unavailable,
    /// The server this page came from cannot be reached, or gave no answer in time.
    Silent,
    /// Nothing that is Soulbeet answers at the typed address.
    NoAnswer,
    /// The server address is missing or not an address.
    Address,
    /// The account still has the default password, to be changed on the web first.
    DefaultPassword,
    DefaultPasswordToPair,
    CodeIncomplete,
    CodeRefused,
    /// A pasted link that is no pairing link.
    CodeUnreadable,
    /// The access token or session cookie was turned down.
    Key,
    /// Neither a key nor the music server's details are filled in.
    DetailsMissing,
    MusicServerRefused,
    MusicServerNoAnswer,
    Sso(SsoError),
    /// The browser came back too late or without a usable answer.
    BrowserStopped,
    /// The app cannot open its own files after the sign-in.
    LocalFiles,
}

impl SignInFailure {
    /// What the password form on the web can say.
    pub const ON_THE_WEB: [Self; 8] = [
        Self::Credentials,
        Self::Wait(Some(59)),
        Self::Wait(Some(900)),
        Self::Wait(None),
        Self::NeedsHttps,
        Self::Refused,
        Self::Unavailable,
        Self::Silent,
    ];

    /// What a sign-in by a reverse proxy can say, see [`Self::of_proxy`].
    pub const BY_PROXY: [Self; 7] = [
        Self::Sso(SsoError::Failed),
        Self::Wait(Some(59)),
        Self::Wait(Some(900)),
        Self::Wait(None),
        Self::NeedsHttps,
        Self::Refused,
        Self::Silent,
    ];

    pub fn of(error: &ServerFnError) -> Self {
        match error {
            ServerFnError::ServerError { code, details, .. } => {
                Self::of_status(*code, details.as_ref())
            }
            ServerFnError::Request(RequestError::Status(_, code)) => Self::of_status(*code, None),
            ServerFnError::Request(
                RequestError::Timeout(_) | RequestError::Connect(_) | RequestError::Request(_),
            ) => Self::Silent,
            _ => Self::Unavailable,
        }
    }

    /// Whether a server judged the sign-in and turned it down. If none did, what
    /// was typed is not the reason, and a password stays in its field.
    pub fn turned_down(self) -> bool {
        !matches!(
            self,
            Self::Unavailable | Self::Silent | Self::NoAnswer | Self::Address
        )
    }

    /// The failure an HTTP status and the server error's `details` stand for.
    pub fn of_status(status: u16, details: Option<&serde_json::Value>) -> Self {
        let refusal = details.and_then(|details| serde_json::from_value(details.clone()).ok());
        match (status, refusal) {
            (401, _) => Self::Credentials,
            (api::RATE_LIMITED_CODE, Some(SignInRefusal::Wait { seconds })) => {
                Self::Wait(Some(seconds))
            }
            (api::RATE_LIMITED_CODE, _) => Self::Wait(None),
            (api::REFUSAL_CODE, Some(SignInRefusal::HttpsRequired)) => Self::NeedsHttps,
            (api::REFUSAL_CODE | api::FORBIDDEN_CODE, _) => Self::Refused,
            _ => Self::Unavailable,
        }
    }

    /// The failure a single sign-on came back with, by the server's code for it.
    pub fn of_sso_code(code: &str) -> Self {
        Self::Sso(SsoError::from_code(code.trim()))
    }

    /// A reverse proxy vouches for the listener, so no password was wrong.
    pub fn of_proxy(error: &ServerFnError) -> Self {
        match Self::of(error) {
            Self::Credentials | Self::Unavailable => Self::Sso(SsoError::Failed),
            failure => failure,
        }
    }

    pub fn message(self, t: Translator) -> String {
        match self {
            Self::Credentials => t.errors_invalid_credentials(),
            Self::Wait(Some(seconds)) => {
                return match seconds {
                    0..=99 => t.auth_wait_seconds(seconds.max(1).into()),
                    _ => t.auth_wait_minutes(seconds.div_ceil(60).into()),
                }
            }
            Self::Wait(None) => t.auth_wait_a_while(),
            Self::NeedsHttps => t.auth_needs_https(),
            Self::Refused => t.auth_refused(),
            Self::Unavailable => t.auth_unavailable(),
            Self::Silent => t.auth_not_answering(),
            Self::NoAnswer => t.auth_no_answer(),
            Self::Address => t.auth_address_needed(),
            Self::DefaultPassword | Self::Sso(SsoError::PasswordChangeRequired) => {
                t.setup_default_password_error()
            }
            Self::DefaultPasswordToPair => t.setup_default_password_pair_error(),
            Self::CodeIncomplete => t.auth_code_incomplete(),
            Self::CodeRefused => t.auth_code_refused(),
            Self::CodeUnreadable => t.auth_code_unreadable(),
            Self::Key => t.auth_key_refused(),
            Self::DetailsMissing => t.setup_advanced_missing_fields(),
            Self::MusicServerRefused => t.auth_music_server_refused(),
            Self::MusicServerNoAnswer => t.auth_music_server_no_answer(),
            Self::Sso(SsoError::Failed) => t.errors_sso_failed(),
            Self::Sso(SsoError::Denied) => t.auth_sso_denied(),
            // One answer for all, so it never says whether the name is taken.
            Self::Sso(SsoError::NotRegistered | SsoError::AccountExists | SsoError::Conflict) => {
                t.auth_sso_link_first()
            }
            Self::Sso(SsoError::Disabled) => t.auth_sso_disabled(),
            Self::BrowserStopped => t.auth_browser_stopped(),
            Self::LocalFiles => t.auth_local_files_failed(),
        }
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use soulbeet_i18n::Locale;

    fn server_error(code: u16, message: &str) -> ServerFnError {
        ServerFnError::ServerError {
            message: message.to_string(),
            code,
            details: None,
        }
    }

    fn status_error(code: u16) -> ServerFnError {
        ServerFnError::Request(RequestError::Status(
            "<html>upstream music.example.com</html>".to_string(),
            code,
        ))
    }

    fn said(failure: SignInFailure) -> String {
        failure.message(Translator(Locale::En))
    }

    #[test]
    fn only_a_401_means_the_password_was_wrong() {
        for error in [
            server_error(401, "Invalid username or password"),
            status_error(401),
        ] {
            assert_eq!(SignInFailure::of(&error), SignInFailure::Credentials);
        }
        for error in [
            server_error(500, "database locked"),
            server_error(503, "Service Unavailable"),
            status_error(502),
            status_error(503),
            ServerFnError::Request(RequestError::Decode("not json".into())),
            ServerFnError::Deserialization("expected value at line 1".into()),
        ] {
            assert_eq!(
                SignInFailure::of(&error),
                SignInFailure::Unavailable,
                "{error:?}"
            );
        }
        for error in [
            RequestError::Timeout("slow".into()),
            RequestError::Connect("refused".into()),
            RequestError::Request("Failed to fetch https://music.example.com".into()),
        ] {
            let failure = SignInFailure::of(&ServerFnError::Request(error));
            assert_eq!(failure, SignInFailure::Silent);
            assert_eq!(
                said(failure),
                "Soulbeet isn\u{2019}t answering. Check your connection and try again."
            );
        }
        assert_eq!(
            said(SignInFailure::Unavailable),
            "Soulbeet couldn\u{2019}t sign you in right now. Try again in a moment."
        );
        assert_eq!(
            said(SignInFailure::Credentials),
            "Invalid username or password"
        );
    }

    #[test]
    fn a_password_goes_only_when_a_server_turned_it_down() {
        for turned_down in [
            SignInFailure::Credentials,
            SignInFailure::Wait(None),
            SignInFailure::NeedsHttps,
            SignInFailure::Refused,
            SignInFailure::DefaultPassword,
        ] {
            assert!(turned_down.turned_down(), "{turned_down:?}");
        }
        for undecided in [
            SignInFailure::Unavailable,
            SignInFailure::Silent,
            SignInFailure::NoAnswer,
            SignInFailure::Address,
        ] {
            assert!(!undecided.turned_down(), "{undecided:?}");
        }
    }

    #[test]
    fn a_wait_names_the_time_and_never_the_account() {
        let limited = |details| {
            SignInFailure::of(&ServerFnError::ServerError {
                message: "Too many failed sign-ins for this account. Try again in 30 seconds."
                    .to_string(),
                code: api::RATE_LIMITED_CODE,
                details,
            })
        };
        for (seconds, words) in [
            (0, "1 second."),
            (1, "1 second."),
            (30, "30 seconds."),
            (99, "99 seconds."),
            (100, "2 minutes."),
            (900, "15 minutes."),
        ] {
            assert_eq!(
                said(limited(Some(json!({"reason": "wait", "seconds": seconds})))),
                format!("Too many attempts. Try again in {words}")
            );
        }
        // An older server, or a proxy that limits by itself, gives no number.
        for unnamed in [
            limited(None),
            limited(Some(json!({"reason": "later"}))),
            SignInFailure::of(&status_error(429)),
        ] {
            assert_eq!(
                said(unnamed),
                "Too many attempts. Wait a few minutes, then try again."
            );
        }
    }

    #[test]
    fn a_refusal_keeps_the_servers_words_and_the_account_to_itself() {
        for refusal in [
            "There is no Soulbeet account named 'x'. An admin creates accounts in Settings > Users & Libraries.",
            "Several accounts are named 'x'.",
        ] {
            let failure = SignInFailure::of(&server_error(api::REFUSAL_CODE, refusal));
            assert_eq!(failure, SignInFailure::Refused);
            assert!(!said(failure).contains("account"));
        }
        let https = SignInFailure::of(&ServerFnError::ServerError {
            message: "This server requires HTTPS. Open https://music.example.com instead.".into(),
            code: api::REFUSAL_CODE,
            details: Some(json!({"reason": "https_required"})),
        });
        assert_eq!(https, SignInFailure::NeedsHttps);
        assert!(!said(https).contains("example"));
        let not_linked = said(SignInFailure::Sso(SsoError::NotRegistered));
        for taken in [SsoError::AccountExists, SsoError::Conflict] {
            assert_eq!(not_linked, said(SignInFailure::Sso(taken)));
        }
        assert!(not_linked.contains("Settings > Account"), "{not_linked}");
    }

    #[test]
    fn a_failed_proxy_sign_in_never_blames_a_password() {
        for (error, failure) in [
            (
                server_error(401, "untrusted peer 192.0.2.7"),
                SignInFailure::Sso(SsoError::Failed),
            ),
            (
                server_error(500, "database locked"),
                SignInFailure::Sso(SsoError::Failed),
            ),
            (
                server_error(409, "There is no Soulbeet account named 'x'."),
                SignInFailure::Refused,
            ),
            (server_error(429, "Too many"), SignInFailure::Wait(None)),
            (
                ServerFnError::Request(RequestError::Timeout("slow".into())),
                SignInFailure::Silent,
            ),
        ] {
            assert_eq!(SignInFailure::of_proxy(&error), failure);
            assert!(SignInFailure::BY_PROXY.contains(&failure), "{failure:?}");
        }
    }
}
