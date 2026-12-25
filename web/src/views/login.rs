use std::fmt::{self, Display, Formatter};
use std::future::Future;
use std::pin::Pin;

use api::auth::SsoError;
use api::get_login_options;
use dioxus::fullstack::RequestError;
use dioxus::prelude::*;
use futures::future::{select, Either};
use ui::{
    submitted_text, use_i18n, Autofill, FieldKind, FieldLook, IconArrowRight, IconLoader, Login,
    OtherWays, PasswordEye, SignInButton, SignInCard, SignInFailure, SignInMessage,
    SignInMessagePlace, TextInput, Translator,
};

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
    let t = use_i18n();
    let pending = use_resource(|| in_time(api::first_owner_pending()));
    let mut claimed = use_signal(|| false);
    match pending() {
        None => rsx! {
            div { role: "status", class: "flex min-h-dvh items-center justify-center gap-[8px] bg-beet-canvas text-beet-text-secondary",
                IconLoader { size: 20 }
                "{t.auth_checking()}"
            }
        },
        Some(Ok(true)) if !claimed() => rsx! {
            OwnerForm { on_claimed: move |_| claimed.set(true) }
        },
        // A missing setup endpoint must never lock an existing server out.
        _ => rsx! { SignInView { failure, return_to, claimed: claimed() } },
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OwnerFailure {
    Username,
    Occupied,
    Password,
    ExistingMusic,
    Storage,
    Unavailable,
    Claimed,
    Request(SignInFailure),
}

impl OwnerFailure {
    fn of(error: &ServerFnError) -> Self {
        if let ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            message,
            ..
        } = error
        {
            // A server function may prefix the message. Keep only the known reason.
            for (code, failure) in [
                ("owner_invalid_username", Self::Username),
                ("owner_folder_occupied", Self::Occupied),
                ("owner_invalid_password", Self::Password),
                ("owner_music_existing", Self::ExistingMusic),
                ("owner_music_unavailable", Self::Unavailable),
                ("owner_storage", Self::Storage),
                ("owner_claimed", Self::Claimed),
            ] {
                if message.ends_with(code) {
                    return failure;
                }
            }
        }
        Self::Request(SignInFailure::of(error))
    }

    fn message(self, t: Translator) -> String {
        match self {
            Self::Username => t.setup_owner_invalid_username(),
            Self::Occupied => t.setup_owner_folder_occupied(),
            Self::Password => t.setup_owner_invalid_password(),
            Self::ExistingMusic => t.setup_owner_existing(),
            Self::Storage => t.setup_owner_storage(),
            Self::Unavailable => t.setup_owner_unavailable(),
            Self::Claimed => t.setup_owner_claimed(),
            Self::Request(failure) => return failure.message(t),
        }
        .into()
    }
}

#[component]
fn OwnerForm(on_claimed: EventHandler<()>) -> Element {
    const NAME: &str = "setup-owner-name";
    const PASSWORD: &str = "setup-owner-password";
    let t = use_i18n();
    let mut auth = use_auth();
    let mut show_password = use_signal(|| false);
    let mut creating = use_signal(|| false);
    let mut failure = use_signal(|| None::<OwnerFailure>);
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if *creating.peek() {
            return;
        }
        let username = submitted_text(&e, NAME).trim().to_owned();
        let password = submitted_text(&e, PASSWORD);
        if username.is_empty() {
            failure.set(Some(OwnerFailure::Username));
            return;
        }
        if password.trim().is_empty() || password == "admin" {
            failure.set(Some(OwnerFailure::Password));
            return;
        }
        creating.set(true);
        failure.set(None);
        spawn(async move {
            if let Err(error) = api::create_first_owner(username.clone(), password.clone()).await {
                let reason = OwnerFailure::of(&error);
                creating.set(false);
                if reason == OwnerFailure::Claimed {
                    on_claimed.call(());
                } else {
                    failure.set(Some(reason));
                }
                return;
            }
            // The account now exists even if the request for a session fails.
            // In that case drop the creation form and let the owner sign in.
            match in_time(sign_in::with_password(username, password)).await {
                Ok(response) => {
                    // Carry an explicit welcome-screen language into the new account.
                    // Otherwise loading its empty settings resets the next step to Auto.
                    if let Some(locale) = ui::read_stored_locale().filter(|loc| !loc.is_pseudo()) {
                        let _ = in_time(api::update_user_settings(api::UpdateUserSettings {
                            expected_user_id: Some(response.user_id.clone()),
                            locale: Some(locale.bcp47().to_owned()),
                            ..Default::default()
                        }))
                        .await;
                    }
                    auth.login(response);
                }
                Err(_) => on_claimed.call(()),
            }
        });
    };
    let room = [
        OwnerFailure::Username,
        OwnerFailure::Occupied,
        OwnerFailure::Password,
        OwnerFailure::Storage,
        OwnerFailure::ExistingMusic,
        OwnerFailure::Unavailable,
    ]
    .into_iter()
    .chain(SignInFailure::ON_THE_WEB.map(OwnerFailure::Request))
    .map(|reason| SignInMessage::Failure(reason.message(t)))
    .collect::<Vec<_>>();
    rsx! {
        SignInCard {
            title: t.setup_owner_title(),
            text: t.setup_owner_subtitle(),
            footer: Some(rsx! { LoginFooter {} }),
            form {
                method: "post",
                onsubmit: submit,
                oninput: move |_| failure.set(None),
                label {
                    class: "block text-[12px] leading-[16px] font-medium text-beet-text-secondary mb-[4px]",
                    r#for: NAME,
                    "{t.auth_username_label()}"
                }
                TextInput {
                    look: FieldLook::Login,
                    id: NAME, name: NAME,
                    autofill: Autofill::Username,
                    placeholder: t.auth_username_placeholder(),
                    readonly: creating(),
                    invalid: matches!(failure(), Some(OwnerFailure::Username | OwnerFailure::Occupied)),
                }
                label {
                    class: "block text-[12px] leading-[16px] font-medium text-beet-text-secondary mt-[12px] mb-[4px]",
                    r#for: PASSWORD,
                    "{t.auth_password_label()}"
                }
                div { class: "relative",
                    TextInput {
                        look: FieldLook::Login,
                        id: PASSWORD, name: PASSWORD,
                        autofill: Autofill::NewPassword,
                        placeholder: t.auth_password_placeholder(),
                        kind: if show_password() { FieldKind::Text } else { FieldKind::Password },
                        readonly: creating(),
                        invalid: failure() == Some(OwnerFailure::Password),
                        class: "pr-[44px]",
                    }
                    PasswordEye { shown: show_password(), on_toggle: move |_| show_password.toggle() }
                }
                SignInMessagePlace {
                    room,
                    shown: failure().map(|reason| SignInMessage::Failure(reason.message(t))),
                    pending: creating().then(|| t.setup_owner_preparing().to_string()),
                }
                SignInButton {
                    id: "setup-create-owner",
                    label: t.setup_owner_submit(),
                    working_label: t.setup_owner_preparing(),
                    working: creating(),
                    failed: failure().is_some(),
                    trailing: Some(rsx! {
                        IconArrowRight { size: 16, class: "group-hover:translate-x-0.5 transition-transform" }
                    }),
                }
            }
        }
    }
}

#[component]
fn LoginFooter(#[props(default)] claimed: bool) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "flex max-w-[400px] flex-col items-center gap-[12px]",
            if claimed {
                p { role: "status", class: "text-center text-[13px] leading-[18px] text-beet-text-secondary",
                    "{t.setup_owner_claimed()}"
                }
            }
            ui::CompactLanguagePicker {
                open_upward: true,
                on_select: move |choice: Option<ui::Locale>| {
                    if choice.is_some_and(|loc| loc.is_pseudo()) {
                        return;
                    }
                    ui::write_stored_locale(choice);
                },
            }
        }
    }
}

#[component]
fn SignInView(failure: Option<SignInFailure>, return_to: Option<String>, claimed: bool) -> Element {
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
            footer: Some(rsx! { LoginFooter { claimed } }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{query_has_logged_out_flag, should_auto_proxy_login, OwnerFailure};
    use ui::{SignInFailure, Translator};

    #[test]
    fn existing_owner_and_existing_music_server_have_different_recovery_paths() {
        assert_eq!(
            OwnerFailure::of(&api::refusal_error("owner_folder_occupied")),
            OwnerFailure::Occupied
        );
        assert_eq!(
            OwnerFailure::of(&api::refusal_error("owner_claimed")),
            OwnerFailure::Claimed,
        );
        assert_eq!(
            OwnerFailure::of(&api::refusal_error("owner_music_existing")),
            OwnerFailure::ExistingMusic,
        );
        assert_eq!(
            OwnerFailure::of(&api::refusal_error("owner_music_unavailable")),
            OwnerFailure::Unavailable,
        );
    }

    #[test]
    fn unknown_owner_refusals_do_not_show_server_details() {
        let failure = OwnerFailure::of(&api::refusal_error("a private reason"));
        let t = Translator::default();
        assert_eq!(failure.message(t), SignInFailure::Refused.message(t));
    }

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
        assert!(should_auto_proxy_login(
            true, false, false, false, false, false
        ));
        assert!(!should_auto_proxy_login(
            false, false, false, false, false, false
        ));
        assert!(!should_auto_proxy_login(
            true, true, false, false, false, false
        ));
        assert!(!should_auto_proxy_login(
            true, false, true, false, false, false
        ));
        assert!(!should_auto_proxy_login(
            true, false, false, true, false, false
        ));
        assert!(!should_auto_proxy_login(
            true, false, false, false, true, false
        ));
        assert!(!should_auto_proxy_login(
            true, false, false, false, false, true
        ));
    }
}
