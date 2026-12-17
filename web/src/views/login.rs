use std::fmt::{self, Display, Formatter};
use std::future::Future;
use std::pin::Pin;

use api::auth::SsoError;
use api::{get_login_options, login, proxy_login};
use dioxus::prelude::*;
use ui::{
    is_refusal, login_failure_message, proxy_login_failure_message, IconLoader, Login, Logo,
};

use crate::auth::use_auth;
use crate::Route;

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
        LoginView { sso_error: None, return_to: None }
    }
}

/// The login page on the way to an app's request; `AuthGuard` reads the
/// request from the route. A single sign-on carries it to the provider and
/// back.
#[component]
pub fn LoginReturnPage(return_to: ReturnTo) -> Element {
    let return_to = return_to.accepted().map(str::to_owned);
    rsx! {
        LoginView { sso_error: None, return_to }
    }
}

/// `/login/error/<code>`: where the server sends a failed single sign-on.
#[component]
pub fn LoginErrorPage(code: String) -> Element {
    let sso_error = Some(SsoError::from_code(&code).message().to_string());
    rsx! {
        LoginView { sso_error, return_to: None }
    }
}

/// `/login/error/<code>/return?return_to=...`: a failed single sign-on that
/// was on the way to an app's request. Signing in from here, with the
/// password or the button, still goes back to it; `AuthGuard` reads it from
/// the route.
#[component]
pub fn LoginErrorReturnPage(code: String, return_to: ReturnTo) -> Element {
    let sso_error = Some(SsoError::from_code(&code).message().to_string());
    let return_to = return_to.accepted().map(str::to_owned);
    rsx! {
        LoginView { sso_error, return_to }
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

#[component]
fn LoginLoadingCard(status_label: &'static str) -> Element {
    let t = ui::use_i18n();
    rsx! {
        div { class: "flex flex-col items-center justify-center min-h-dvh px-4 pt-[calc(2rem+env(safe-area-inset-top,0px))] pb-[calc(2rem+env(safe-area-inset-bottom,0px))] bg-beet-canvas text-beet-text-primary font-display",
            div { class: "w-full max-w-[400px] bg-beet-surface-low border border-beet-border-subtle rounded-[16px] p-7",
                div { class: "flex flex-col items-center text-center mb-7",
                    Logo {
                        size: 48,
                        class: "mb-3.5",
                    }
                    h1 { class: "text-2xl font-bold tracking-tight text-beet-text-primary",
                        "Soulbeet"
                    }
                    p { class: "text-sm text-beet-text-secondary mt-1",
                        "{t.auth_subtitle()}"
                    }
                }
                div {
                    role: "status",
                    aria_live: "polite",
                    class: "h-36 flex items-center justify-center gap-2.5 text-sm text-beet-text-secondary",
                    IconLoader { size: 16 }
                    span { "{status_label}" }
                }
            }
        }
    }
}

fn login_loading_status_localized(
    options_ready: bool,
    auto_proxy_pending: bool,
    proxy_attempting: bool,
    t: ui::Translator,
) -> Option<&'static str> {
    if !options_ready {
        Some(t.auth_loading_options())
    } else if auto_proxy_pending || proxy_attempting {
        Some(t.auth_sso_proxy_signing_in())
    } else {
        None
    }
}

#[cfg(test)]
fn login_loading_status(
    options_ready: bool,
    auto_proxy_pending: bool,
    proxy_attempting: bool,
) -> Option<&'static str> {
    login_loading_status_localized(
        options_ready,
        auto_proxy_pending,
        proxy_attempting,
        ui::Translator(ui::Locale::En),
    )
}

#[component]
fn LoginView(sso_error: Option<String>, return_to: Option<String>) -> Element {
    let t = ui::use_i18n();
    let mut auth = use_auth();
    // A server that cannot answer just shows no single sign-on or proxy button.
    let options = use_resource(get_login_options);
    let options_ready = options.read().is_some();
    let parsed_options = options
        .read()
        .as_ref()
        .and_then(|o| o.as_ref().ok())
        .cloned();
    let sso_provider = parsed_options.as_ref().and_then(|o| o.sso_provider.clone());
    let proxy_auth_enabled = parsed_options
        .as_ref()
        .is_some_and(|o| o.proxy_auth_enabled);

    let mut proxy_attempted = use_signal(|| false);
    let mut proxy_attempting = use_signal(|| false);
    let mut proxy_auto_error = use_signal(|| None::<String>);
    let has_sso_error = sso_error.is_some();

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
            has_sso_error,
            auth.is_logged_in(),
            auth.explicitly_logged_out(),
            url_has_logged_out_flag(),
            *proxy_attempted.read(),
        ) {
            return;
        }
        proxy_attempted.set(true);
        proxy_attempting.set(true);
        spawn(async move {
            match proxy_login().await {
                Ok(response) => {
                    proxy_auto_error.set(None);
                    auth.login(response);
                }
                Err(e) => {
                    if is_refusal(&e) {
                        proxy_auto_error.set(Some(proxy_login_failure_message(&e)));
                    }
                    proxy_attempting.set(false);
                }
            }
        });
    });

    let login = use_callback(move |(username, password): (String, String)|
        -> Pin<Box<dyn Future<Output = Result<(), String>>>>
    {
        Box::pin(async move {
            match login(username, password).await {
                Ok(response) => {
                    auth.login(response);
                    Ok(())
                }
                Err(e) => Err(login_failure_message(&e)),
            }
        })
    });

    let on_proxy_login = use_callback(move |()|
        -> Pin<Box<dyn Future<Output = Result<(), String>>>>
    {
        Box::pin(async move {
            match proxy_login().await {
                Ok(response) => {
                    proxy_auto_error.set(None);
                    auth.login(response);
                    Ok(())
                }
                Err(e) => Err(proxy_login_failure_message(&e)),
            }
        })
    });

    let auto_proxy_pending = should_auto_proxy_login(
        proxy_auth_enabled,
        has_sso_error,
        auth.is_logged_in(),
        auth.explicitly_logged_out(),
        url_has_logged_out_flag(),
        *proxy_attempted.read(),
    );

    if let Some(status_label) = login_loading_status_localized(
        options_ready,
        auto_proxy_pending,
        *proxy_attempting.read(),
        t,
    ) {
        return rsx! {
            LoginLoadingCard { status_label }
        };
    }

    let displayed_error = sso_error.or_else(|| proxy_auto_error.read().clone());

    rsx! {
        Login {
            login,
            sso_provider,
            sso_error: displayed_error,
            return_to,
            proxy_login: proxy_auth_enabled.then_some(on_proxy_login),
            proxy_attempting: *proxy_attempting.read(),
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
    use super::{login_loading_status, query_has_logged_out_flag, should_auto_proxy_login};
    #[cfg(feature = "server")]
    use super::LoginLoadingCard;
    #[cfg(feature = "server")]
    use dioxus::prelude::*;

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

    #[test]
    fn login_holds_loading_card_until_options_and_auto_proxy_settle() {
        assert_eq!(
            login_loading_status(false, false, false),
            Some("Loading sign-in options...")
        );
        assert_eq!(
            login_loading_status(true, true, false),
            Some("Signing in with Single Sign-On...")
        );
        assert_eq!(
            login_loading_status(true, false, true),
            Some("Signing in with Single Sign-On...")
        );
        assert_eq!(login_loading_status(true, false, false), None);
    }

    #[cfg(feature = "server")]
    #[test]
    fn login_loading_card_renders_matching_brand_card_without_password_form() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                LoginLoadingCard { status_label: "Loading sign-in options..." }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Soulbeet"), "{html}");
        assert!(html.contains("Loading sign-in options..."), "{html}");
        assert!(!html.contains("Enter password"), "{html}");
    }
}
