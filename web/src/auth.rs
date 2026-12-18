use api::auth::AuthResponse;
use dioxus::prelude::*;
use ui::{friendly_error, Auth, ChoosePassword, IconRefreshCw};

pub fn use_auth() -> Auth {
    use_context::<Auth>()
}

#[component]
fn BootRetryScreen(message: String, on_retry: EventHandler<()>) -> Element {
    let t = ui::use_i18n();
    rsx! {
        div { class: "flex flex-col items-center justify-center min-h-dvh bg-beet-canvas px-6 text-center",
            div { class: "w-full max-w-sm rounded-[16px] bg-beet-surface-low border border-beet-border-subtle p-6 space-y-4",
                div { class: "space-y-1.5",
                    h1 { class: "text-[20px] font-semibold tracking-tight text-beet-text-primary font-display",
                        "{t.auth_boot_unreachable_title()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary leading-relaxed",
                        "{t.auth_boot_unreachable_body()}"
                    }
                    if !message.trim().is_empty() {
                        p { class: "text-[12px] text-beet-text-tertiary pt-1 break-words",
                            "{message}"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "inline-flex items-center justify-center gap-2 h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 transition-[filter] cursor-pointer",
                    onclick: move |_| on_retry.call(()),
                    IconRefreshCw { size: 15 }
                    span { "{t.errors_retry()}" }
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum BootProbeOutcome {
    SignedIn(AuthResponse),
    SignedOut,
    ReachabilityError(String),
}

fn classify_boot_probe(result: Result<Option<AuthResponse>, ServerFnError>) -> BootProbeOutcome {
    match result {
        Ok(Some(user)) => BootProbeOutcome::SignedIn(user),
        Ok(None)
        | Err(ServerFnError::ServerError { code: 401, .. })
        | Err(ServerFnError::Request(dioxus::fullstack::RequestError::Status(_, 401))) => {
            BootProbeOutcome::SignedOut
        }
        Err(err) => BootProbeOutcome::ReachabilityError(friendly_error(&err)),
    }
}

#[component]
pub fn AuthProvider(children: Element) -> Element {
    let auth_state = use_resource(move || async move { api::get_current_user().await });
    render_auth_provider(auth_state, children)
}

fn render_auth_provider(
    mut auth_state: Resource<Result<Option<AuthResponse>, ServerFnError>>,
    children: Element,
) -> Element {
    let auth_signal = use_signal(|| None::<AuthResponse>);
    let mut initialized = use_signal(|| false);
    let mut boot_error = use_signal(|| None::<String>);
    let mut retrying = use_signal(|| false);
    let mut auth = use_context_provider(|| Auth::new(auth_signal));

    // Nothing below renders until the server has answered: a page opened by
    // its address must not be taken for signed out and sent to the login.
    // HTTP 401 from /api/auth/me means unauthenticated (proceed to login),
    // whereas transport / 5xx failures preserve playback state and offer retry.
    // Subscribe via `auth_state.state()` (not `.finished()`, which peeks without
    // subscribing) so the effect always re-runs when the initial probe or a
    // retry transitions from Pending to Ready.
    use_effect(move || {
        let state = auth_state.state().cloned();
        let maybe_result = auth_state.read().clone();
        if !matches!(state, UseResourceState::Ready) {
            return;
        }
        if let Some(result) = maybe_result {
            retrying.set(false);
            match classify_boot_probe(result) {
                BootProbeOutcome::SignedIn(user) => {
                    boot_error.set(None);
                    auth.sync_initial(Some(user));
                    initialized.set(true);
                }
                BootProbeOutcome::SignedOut => {
                    boot_error.set(None);
                    auth.sync_initial(None);
                    initialized.set(true);
                }
                BootProbeOutcome::ReachabilityError(message) => {
                    boot_error.set(Some(message));
                }
            }
        }
    });

    let mut was_logged_in = use_signal(|| false);
    let mut locale_ctx = ui::try_use_locale_context();

    // Clear per-tab playback session, local browser push subscription, and persisted
    // browser locale whenever auth resolves as signed out so another user signing into
    // this browser never inherits the previous user's queue, Web Push alerts, or language.
    use_effect(move || {
        let is_init = *initialized.read();
        let logged_in = auth.is_logged_in();
        if !is_init {
            return;
        }
        if logged_in {
            was_logged_in.set(true);
            return;
        }
        crate::web_player::clear_persisted_web_session();
        crate::push_bridge::unsubscribe_local_best_effort();
        if *was_logged_in.peek() {
            was_logged_in.set(false);
            ui::clear_stored_locale();
            if ui::parse_locale_query_param().is_none() {
                if let Some(ref mut ctx) = locale_ctx {
                    ctx.set_preference(None);
                }
            }
        }
    });

    if !*initialized.read() {
        let retry_msg = if retrying() { None } else { boot_error() };
        return rsx! {
            document::Title { "Soulbeet" }
            if let Some(message) = retry_msg {
                BootRetryScreen {
                    message,
                    on_retry: move |_| {
                        retrying.set(true);
                        boot_error.set(None);
                        auth_state.restart();
                    },
                }
            } else {
                div { class: "flex flex-col items-center justify-center min-h-dvh bg-beet-canvas",
                    div {
                        class: "animate-spin motion-reduce:animate-none rounded-full h-12 w-12 border-t-2 border-b-2 border-beet-accent-solid mb-5",
                        aria_hidden: "true",
                    }
                    h1 { class: "text-2xl font-semibold tracking-tight text-beet-text-primary font-display",
                        "Soulbeet"
                    }
                }
            }
        };
    }

    // A session still on the default password can only choose a new one,
    // so nothing that would call the server for more is mounted.
    if auth.password_change_required() {
        let t = ui::use_i18n();
        return rsx! {
            document::Title { "{t.auth_choose_password_title()}" }
            ChoosePassword {}
        };
    }

    rsx! {
        document::Title { "Soulbeet" }
        {children}
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn boot_retry_screen_renders_clear_recovery_copy_and_action() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                BootRetryScreen {
                    message: "Connection refused".to_string(),
                    on_retry: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Could not reach Soulbeet"), "{html}");
        assert!(html.contains("Connection refused"), "{html}");
        assert!(html.contains("Retry"), "{html}");
    }

    #[test]
    fn classify_boot_probe_treats_401_as_signed_out_and_5xx_as_reachability_error() {
        assert_eq!(classify_boot_probe(Ok(None)), BootProbeOutcome::SignedOut);
        assert_eq!(
            classify_boot_probe(Err(ServerFnError::ServerError {
                message: "Unauthorized".to_string(),
                code: 401,
                details: None,
            })),
            BootProbeOutcome::SignedOut
        );
        assert_eq!(
            classify_boot_probe(Err(ServerFnError::Request(
                dioxus::fullstack::RequestError::Status("Unauthorized".to_string(), 401)
            ))),
            BootProbeOutcome::SignedOut
        );
        assert!(matches!(
            classify_boot_probe(Err(ServerFnError::ServerError {
                message: "Service Unavailable".to_string(),
                code: 503,
                details: None,
            })),
            BootProbeOutcome::ReachabilityError(_)
        ));
    }

    #[tokio::test]
    async fn auth_provider_transitions_from_pending_spinner_to_children_on_401() {
        #[component]
        fn Harness() -> Element {
            let auth_state = use_resource(|| async {
                tokio::task::yield_now().await;
                Err(ServerFnError::ServerError {
                    message: "HTTP 401: No auth token found".to_string(),
                    code: 401,
                    details: None,
                })
            });
            render_auth_provider(auth_state, rsx! { p { "Login Form Ready" } })
        }

        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_in_place();
        assert!(
            !dioxus::ssr::render(&dom).contains("Login Form Ready"),
            "children must stay hidden while probe is pending"
        );

        for _ in 0..4 {
            tokio::time::timeout(std::time::Duration::from_secs(1), dom.wait_for_work())
                .await
                .expect("resource completion must schedule VirtualDom work");
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            if dioxus::ssr::render(&dom).contains("Login Form Ready") {
                return;
            }
        }
        panic!(
            "AuthProvider stayed stuck on boot spinner after 401: {}",
            dioxus::ssr::render(&dom)
        );
    }

    #[tokio::test]
    async fn auth_provider_transitions_from_pending_spinner_to_retry_screen_on_503() {
        #[component]
        fn Harness() -> Element {
            let auth_state = use_resource(|| async {
                tokio::task::yield_now().await;
                Err(ServerFnError::ServerError {
                    message: "Service Unavailable".to_string(),
                    code: 503,
                    details: None,
                })
            });
            render_auth_provider(auth_state, rsx! { p { "Login Form Ready" } })
        }

        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_in_place();
        for _ in 0..4 {
            tokio::time::timeout(std::time::Duration::from_secs(1), dom.wait_for_work())
                .await
                .expect("resource completion must schedule VirtualDom work");
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            let html = dioxus::ssr::render(&dom);
            if html.contains("Could not reach Soulbeet") {
                assert!(!html.contains("Login Form Ready"));
                return;
            }
        }
        panic!(
            "AuthProvider stayed stuck on boot spinner after 503: {}",
            dioxus::ssr::render(&dom)
        );
    }
}
