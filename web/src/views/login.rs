use std::fmt::{self, Display, Formatter};
use std::future::Future;
use std::pin::Pin;

use api::auth::SsoError;
use api::get_login_options;
use dioxus::fullstack::RequestError;
use dioxus::prelude::*;
use futures::future::{select, Either};
use ui::{Login, OtherWays, SignInFailure};

use crate::auth::use_auth;
use crate::{sign_in, Route};

/// The query of `Route::LoginReturnPage`: the authorize request that sent
/// the browser to sign in, exactly as the server encoded it with
/// `shared::oauth::return_to_query`. The router hands `From<&str>` the
/// whole query percent-decoded once, and writes back what `Display` gives
/// with only a few bytes encoded, so `Display` encodes the request itself.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReturnTo(Option<String>);

impl ReturnTo {
    /// Builds a `ReturnTo` from a validated internal return path (e.g. `/share-capture?...`).
    pub(crate) fn from_accepted_path(path: &str) -> Option<Self> {
        shared::oauth::accepted_return_to(path).map(|ok| Self(Some(ok.to_string())))
    }

    /// The request, when it is one Soulful may send the browser back to.
    pub(crate) fn accepted(&self) -> Option<&str> {
        self.0
            .as_deref()
            .and_then(shared::oauth::accepted_return_to)
    }
}

impl From<&str> for ReturnTo {
    fn from(decoded_query: &str) -> Self {
        Self(shared::oauth::return_to_in(decoded_query).map(str::to_owned))
    }
}

impl Display for ReturnTo {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(back) => f.write_str(&shared::oauth::return_to_query(back)),
            None => Ok(()),
        }
    }
}

/// Leaves the login page once signed in, as `AuthGuard` alone does: to
/// `return_to`, an accepted authorize request, with a full page load so the
/// server answers it, or to search in place of the login page's history
/// entry.
// Only the web build can load another page.
#[cfg_attr(not(feature = "web"), allow(unused_variables))]
pub(crate) fn leave_login(navigator: dioxus::router::Navigator, return_to: Option<&str>) {
    #[cfg(feature = "web")]
    if let (Some(target), Some(window)) = (return_to, web_sys::window()) {
        if window.location().assign(target).is_ok() {
            return;
        }
    }
    navigator.replace(Route::HomePage {});
}

/// Signs in; `AuthGuard` then sees the session and leaves the page.
#[component]
pub fn LoginPage() -> Element {
    rsx! {
        LoginView { failure: None, return_to: None }
    }
}

/// The login page on the way to an app's request; `AuthGuard` reads the
/// request from the route. A single sign-on carries it to the provider and
/// back.
#[component]
pub fn LoginReturnPage(return_to: ReturnTo) -> Element {
    let return_to = return_to.accepted().map(str::to_owned);
    rsx! {
        LoginView { failure: None, return_to }
    }
}

/// `/login/error/<code>`: where the server sends a failed single sign-on.
#[component]
pub fn LoginErrorPage(code: String) -> Element {
    let failure = Some(SignInFailure::of_sso_code(&code));
    rsx! {
        LoginView { failure, return_to: None }
    }
}

/// `/login/error/<code>/return?return_to=...`: a failed single sign-on that
/// was on the way to an app's request. Signing in from here, with the
/// password or the button, still goes back to it; `AuthGuard` reads it from
/// the route.
#[component]
pub fn LoginErrorReturnPage(code: String, return_to: ReturnTo) -> Element {
    let failure = Some(SignInFailure::of_sso_code(&code));
    let return_to = return_to.accepted().map(str::to_owned);
    rsx! {
        LoginView { failure, return_to }
    }
}

#[cfg(any(feature = "web", test))]
fn query_has_logged_out_flag(search: &str) -> bool {
    let query = search.strip_prefix('?').unwrap_or(search);
    query.split('&').any(|pair| {
        let mut parts = pair.splitn(2, '=');
        matches!(
            (parts.next(), parts.next()),
            (Some("logged_out"), Some("1" | "true"))
        )
    })
}

fn url_has_logged_out_flag() -> bool {
    #[cfg(feature = "web")]
    {
        web_sys::window()
            .and_then(|w| w.location().search().ok())
            .is_some_and(|search| query_has_logged_out_flag(&search))
    }
    #[cfg(not(feature = "web"))]
    {
        false
    }
}

fn should_auto_proxy_login(
    proxy_auth_enabled: bool,
    has_sso_error: bool,
    is_logged_in: bool,
    explicitly_logged_out: bool,
    url_logged_out: bool,
    already_attempted: bool,
) -> bool {
    proxy_auth_enabled
        && !has_sso_error
        && !is_logged_in
        && !explicitly_logged_out
        && !url_logged_out
        && !already_attempted
}

type SignInResult = Pin<Box<dyn Future<Output = Result<(), SignInFailure>>>>;

/// The answer to `request`, or a failure when none comes in time. The request
/// is dropped then, which takes a sign-in back.
async fn in_time<T>(
    request: impl Future<Output = Result<T, ServerFnError>>,
) -> Result<T, ServerFnError> {
    // As long as the desktop app waits. The page's own rendering needs no limit.
    #[cfg(feature = "web")]
    let limit = gloo_timers::future::TimeoutFuture::new(20_000);
    #[cfg(not(feature = "web"))]
    let limit = std::future::pending::<()>();
    match select(std::pin::pin!(request), std::pin::pin!(limit)).await {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => Err(RequestError::Timeout("No answer in time".to_string()).into()),
    }
}

#[component]
fn LoginView(failure: Option<SignInFailure>, return_to: Option<String>) -> Element {
    let mut auth = use_auth();
    // The password form stands and can be sent before this is answered. Only
    // a reverse proxy sign-in that the answer starts holds it back meanwhile.
    let mut options = use_resource(|| in_time(get_login_options()));
    let asked = matches!(*options.state().read(), UseResourceState::Ready);
    let answer = options.read().as_ref().filter(|_| asked).cloned();
    let other_ways = match &answer {
        None => OtherWays::Loading,
        Some(Err(_)) => OtherWays::Failed,
        Some(Ok(_)) => OtherWays::Known,
    };
    let known = answer.and_then(Result::ok);
    let proxy_auth_enabled = known.as_ref().is_some_and(|o| o.proxy_auth_enabled);

    // Set by any sign-in: none starts on its own beside or after one.
    let mut attempted = use_signal(|| false);
    let mut proxy_attempting = use_signal(|| false);
    let mut proxy_failure = use_signal(|| None::<SignInFailure>);
    let has_failure = failure.is_some();

    // Seamlessly sign in once on mount when reverse-proxy auth is enabled and
    // the user did not just explicitly sign out.
    use_effect(move || {
        let enabled = options
            .read()
            .as_ref()
            .and_then(|o| o.as_ref().ok())
            .is_some_and(|o| o.proxy_auth_enabled);
        if !should_auto_proxy_login(
            enabled,
            has_failure,
            auth.is_logged_in(),
            auth.explicitly_logged_out(),
            url_has_logged_out_flag(),
            *attempted.read(),
        ) {
            return;
        }
        attempted.set(true);
        proxy_attempting.set(true);
        spawn(async move {
            match in_time(sign_in::with_proxy()).await {
                Ok(response) => auth.login(response),
                Err(e) => {
                    // A proxy that vouches for nobody is no news here: the
                    // listener pressed nothing.
                    let failure = SignInFailure::of_proxy(&e);
                    if failure != SignInFailure::Sso(SsoError::Failed) {
                        proxy_failure.set(Some(failure));
                    }
                    proxy_attempting.set(false);
                }
            }
        });
    });

    let login = use_callback(
        move |(username, password): (String, String)| -> SignInResult {
            attempted.set(true);
            Box::pin(async move {
                let response = in_time(sign_in::with_password(username, password))
                    .await
                    .map_err(|e| SignInFailure::of(&e))?;
                auth.login(response);
                Ok(())
            })
        },
    );

    let on_proxy_login = use_callback(move |()| -> SignInResult {
        attempted.set(true);
        Box::pin(async move {
            let response = in_time(sign_in::with_proxy())
                .await
                .map_err(|e| SignInFailure::of_proxy(&e))?;
            auth.login(response);
            Ok(())
        })
    });

    rsx! {
        Login {
            login,
            other_ways,
            on_retry_other_ways: move |_| options.restart(),
            sso_provider: known.and_then(|o| o.sso_provider),
            sso_failure: failure,
            proxy_failure: proxy_failure(),
            to_continue: return_to.is_some() || auth.session_ended(),
            return_to,
            proxy_login: proxy_auth_enabled.then_some(on_proxy_login),
            proxy_attempting: proxy_attempting(),
            footer: Some(rsx! {
                ui::CompactLanguagePicker {
                    open_upward: true,
                    on_select: move |choice: Option<ui::Locale>| {
                        if choice.is_some_and(|loc| loc.is_pseudo()) {
                            return;
                        }
                        ui::write_stored_locale(choice);
                    },
                }
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{query_has_logged_out_flag, should_auto_proxy_login};

    #[test]
    fn query_logged_out_flag_detects_explicit_sign_out_params() {
        assert!(query_has_logged_out_flag("?logged_out=1"));
        assert!(query_has_logged_out_flag("logged_out=true"));
        assert!(query_has_logged_out_flag("?foo=bar&logged_out=1&baz=2"));
        assert!(!query_has_logged_out_flag(""));
        assert!(!query_has_logged_out_flag("?logged_out=0"));
        assert!(!query_has_logged_out_flag("?return_to=/oauth/authorize"));
    }

    #[test]
    fn auto_proxy_login_runs_only_once_when_enabled_and_not_explicitly_logged_out() {
        assert!(should_auto_proxy_login(true, false, false, false, false, false));
        assert!(!should_auto_proxy_login(false, false, false, false, false, false));
        assert!(!should_auto_proxy_login(true, true, false, false, false, false));
        assert!(!should_auto_proxy_login(true, false, true, false, false, false));
        assert!(!should_auto_proxy_login(true, false, false, true, false, false));
        assert!(!should_auto_proxy_login(true, false, false, false, true, false));
        assert!(!should_auto_proxy_login(true, false, false, false, false, true));
    }
}
