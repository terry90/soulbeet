use dioxus::prelude::*;

pub mod airdcpp;
pub mod auth;
pub mod backends;
pub mod catalog_admin;
pub mod changelog;
pub mod client;
pub mod clips;
pub mod connect;
pub mod connections;
pub mod discovery;
pub mod download;
pub mod endless;
pub mod first_owner;
pub mod folder;
pub mod guard;
pub mod handoff;
pub mod library_care;
pub mod library_import;
pub mod member_remote;
pub mod navidrome;
pub mod notifications;
pub mod playlist_import;
pub mod playlists;
pub mod search;
pub mod settings;
pub mod share;
pub mod share_capture;
pub mod source_setup;
pub mod sso;
pub mod system;
pub mod user;
pub mod vibe;

pub use airdcpp::*;
pub use auth::*;
pub use backends::*;
pub use catalog_admin::*;
pub use changelog::*;
pub use client::*;
pub use clips::*;
pub use connect::*;
pub use connections::*;
pub use discovery::*;
pub use download::*;
pub use endless::*;
pub use first_owner::*;
pub use folder::*;
pub use guard::*;
pub use handoff::*;
pub use library_care::*;
pub use library_import::*;
pub use member_remote::*;
pub use navidrome::*;
pub use notifications::*;
pub use playlist_import::*;
pub use playlists::*;
pub use search::*;
pub use settings::*;
pub use share::*;
pub use share_capture::*;
pub use source_setup::*;
pub use sso::*;
pub use system::*;
pub use user::*;
pub use vibe::*;

pub fn server_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: 500,
        details: None,
    }
}

/// Status of a request refused for a reason the user can act on. Its message
/// is written for display, unlike a 500's.
pub const REFUSAL_CODE: u16 = 409;

pub fn refusal_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: REFUSAL_CODE,
        details: None,
    }
}

/// A refusal that also tells the client, as `details`, what it changed on
/// the server, so the client can follow it instead of guessing.
pub fn refusal_error_with<E: std::fmt::Display, D: serde::Serialize>(
    e: E,
    details: D,
) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: REFUSAL_CODE,
        details: Some(serde_json::json!(details)),
    }
}

/// A typed failure as the browser gets it: a refusal whose message is the
/// failure's and whose details are the failure.
pub fn failure_error(failure: shared::failure::Failure) -> ServerFnError {
    refusal_error_with(&failure.message, &failure)
}

/// A refused retry or matches request as the browser gets it: the failure's
/// message, and as details the failure with what stays kept for the row.
pub fn import_refusal_error(refusal: shared::download::ImportRefusal) -> ServerFnError {
    refusal_error_with(&refusal.failure.message, &refusal)
}

/// Status of a request refused because of the caller's role.
pub const FORBIDDEN_CODE: u16 = 403;

pub fn forbidden_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: FORBIDDEN_CODE,
        details: None,
    }
}

/// What a page hears whose browser belongs to another account by now.
const ACCOUNT_CHANGED: &str = "The signed-in account has changed.";

/// Whether the server refused a request because the page stands for another account.
pub fn is_account_changed(error: &ServerFnError) -> bool {
    matches!(
        error,
        ServerFnError::ServerError { message, code: FORBIDDEN_CODE, .. }
            if message.ends_with(ACCOUNT_CHANGED)
    )
}

/// A sign-in in another tab can replace the cookie while a form remains open.
/// Older clients omit the account hint. The session always determines access.
#[cfg(feature = "server")]
pub(super) fn check_account(
    user_id: &str,
    expected_user_id: Option<&str>,
) -> Result<(), ServerFnError> {
    if expected_user_id.is_some_and(|expected| expected != user_id) {
        return Err(forbidden_error(ACCOUNT_CHANGED));
    }
    Ok(())
}

#[cfg(all(test, feature = "server"))]
#[test]
fn account_guard_rejects_a_switched_session_and_accepts_legacy_clients() {
    assert!(check_account("alice", None).is_ok());
    assert!(check_account("alice", Some("alice")).is_ok());
    let refused = check_account("bob", Some("alice")).unwrap_err();
    assert!(is_account_changed(&refused));
    assert!(!is_account_changed(&forbidden_error("Only an admin can do this")));
}

pub fn bad_request_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: 400,
        details: None,
    }
}

pub fn unauthorized_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: 401,
        details: None,
    }
}

pub fn not_found_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: 404,
        details: None,
    }
}

/// Status of a request refused because of too many failed sign-ins.
pub const RATE_LIMITED_CODE: u16 = 429;

pub fn rate_limited_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: RATE_LIMITED_CODE,
        details: None,
    }
}

/// Nothing is wrong with the request; something it needs does not answer now.
pub fn unavailable_error<E: std::fmt::Display>(e: E) -> ServerFnError {
    ServerFnError::ServerError {
        message: e.to_string(),
        code: 503,
        details: None,
    }
}

/// A sign-in on hold for `wait` after too many attempts. The seconds go along
/// as `details`, so a client can name them without showing the message.
#[cfg(feature = "server")]
pub(crate) fn sign_in_wait_error<E: std::fmt::Display>(
    e: E,
    wait: std::time::Duration,
) -> ServerFnError {
    let seconds = crate::oauth::limits::retry_after_seconds(wait);
    ServerFnError::ServerError {
        message: e.to_string(),
        code: RATE_LIMITED_CODE,
        details: Some(serde_json::json!(shared::sign_in::SignInRefusal::Wait {
            seconds
        })),
    }
}

#[cfg(feature = "server")]
pub(crate) fn is_cross_site_fetch(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("cross-site"))
}

/// Remove `dir` if empty, then each empty parent above it, stopping below
/// `root`. `root` itself is never removed, and a `dir` outside `root` is left
/// alone, so the walk can never climb out of the tree the caller owns (the
/// download directory, a library folder, a Discovery profile). Both are
/// compared by their real paths, so neither `..` nor a symlink leads out.
#[cfg(feature = "server")]
pub async fn cleanup_empty_ancestors(
    dir: &std::path::Path,
    root: &std::path::Path,
) -> Result<(), std::io::Error> {
    let root = tokio::fs::canonicalize(root).await?;
    let mut dir = tokio::fs::canonicalize(dir).await?;
    while dir != root && dir.starts_with(&root) {
        if tokio::fs::read_dir(&dir)
            .await?
            .next_entry()
            .await?
            .is_some()
        {
            break;
        }
        tokio::fs::remove_dir(&dir).await?;
        match dir.parent() {
            Some(parent) => dir = parent.to_path_buf(),
            None => break,
        }
    }
    Ok(())
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::{cleanup_empty_ancestors, failure_error, REFUSAL_CODE};
    use dioxus::prelude::ServerFnError;
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

    #[test]
    fn a_failure_reaches_the_browser_as_a_refusal_carrying_it() {
        let f = Failure::new(
            FailureCode::UnknownHandle,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Folder not found",
        );
        let sent: ServerFnError =
            serde_json::from_value(serde_json::to_value(failure_error(f.clone())).unwrap())
                .unwrap();
        let ServerFnError::ServerError {
            code,
            message,
            details,
        } = sent
        else {
            panic!("not a server error")
        };
        assert_eq!((code, message.as_str()), (REFUSAL_CODE, "Folder not found"));
        assert_eq!(
            serde_json::from_value::<Failure>(details.unwrap()).unwrap(),
            f
        );
    }

    /// `client-core` reads the same file in its tests, so this keeps the format it expects true.
    #[tokio::test]
    async fn the_apps_test_with_the_refusals_the_server_sends() {
        use dioxus::fullstack::{MakeAxumError, ServerFnDecoder};

        let now = 1_760_000_000;
        let later = crate::core::ratings::sync_running();
        let limit = crate::core::delete_guard::quota::daily_limit(
            50,
            1,
            chrono::DateTime::from_timestamp(now + 400, 0).unwrap(),
            now,
        );
        let gone = Failure::new(
            FailureCode::UnknownHandle,
            Stage::LibraryCheck,
            RetryAdvice::NotRetryable,
            "No song with this id",
        );
        let mut sent = serde_json::Map::new();
        for (name, failure) in [
            ("later", later),
            ("later_in_400_seconds", limit),
            ("final", gone.clone()),
            ("final_with_400_seconds", gone.with_retry_after(400)),
            (
                "not_deleted",
                crate::core::delete_guard::delete_failed(&std::io::Error::from_raw_os_error(30)),
            ),
        ] {
            let answer = (&&&ServerFnDecoder::<Result<(), ServerFnError>>::new())
                .make_axum_error(Err(failure_error(failure)));
            assert_eq!(answer.status().as_u16(), REFUSAL_CODE, "{name}");
            let body = axum::body::to_bytes(answer.into_body(), usize::MAX)
                .await
                .unwrap();
            sent.insert(name.into(), serde_json::from_slice(&body).unwrap());
        }
        let sent = serde_json::Value::from(sent);
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("../../../lib/client-core/tests/refusals.json"))
                .unwrap();
        assert_eq!(sent, expected, "the server sends\n{sent:#}");
    }

    #[tokio::test]
    async fn removes_empty_dirs_up_to_but_not_including_the_root() {
        let root = tempfile::tempdir().unwrap();
        let leaf = root.path().join("Artist/Album");
        std::fs::create_dir_all(&leaf).unwrap();

        cleanup_empty_ancestors(&leaf, root.path()).await.unwrap();

        assert!(!root.path().join("Artist").exists());
        assert!(root.path().exists());
    }

    #[tokio::test]
    async fn stops_at_the_first_dir_that_still_holds_something() {
        let root = tempfile::tempdir().unwrap();
        let leaf = root.path().join("Artist/Album");
        std::fs::create_dir_all(&leaf).unwrap();
        std::fs::write(root.path().join("Artist/cover.jpg"), b"").unwrap();

        cleanup_empty_ancestors(&leaf, root.path()).await.unwrap();

        assert!(!leaf.exists());
        assert!(root.path().join("Artist/cover.jpg").exists());
    }

    #[tokio::test]
    async fn never_removes_the_root_even_when_it_is_empty() {
        let root = tempfile::tempdir().unwrap();

        cleanup_empty_ancestors(root.path(), root.path())
            .await
            .unwrap();

        assert!(root.path().exists());
    }

    #[tokio::test]
    async fn leaves_a_dir_outside_the_root_alone() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("downloads");
        let outside = base.path().join("elsewhere/empty");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        cleanup_empty_ancestors(&outside, &root).await.unwrap();
        assert!(outside.exists());

        // Lexically under the root, really outside it.
        let stepped = root.join("../elsewhere/empty");
        cleanup_empty_ancestors(&stepped, &root).await.unwrap();
        assert!(outside.exists());

        std::os::unix::fs::symlink(base.path().join("elsewhere"), root.join("link")).unwrap();
        cleanup_empty_ancestors(&root.join("link/empty"), &root)
            .await
            .unwrap();
        assert!(outside.exists());
    }
}
