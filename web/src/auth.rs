use api::auth::AuthResponse;
use dioxus::prelude::*;
use ui::{Auth, ChoosePassword, IconRefreshCw, SignInButton, SignInCard};

pub fn use_auth() -> Auth {
    use_context::<Auth>()
}

#[component]
fn BootRetryScreen(checking: bool, on_retry: EventHandler<()>) -> Element {
    let t = ui::use_i18n();
    rsx! {
        SignInCard {
            title: t.auth_boot_unreachable_title(),
            text: t.auth_boot_unreachable_body(),
            SignInButton {
                label: t.errors_retry(),
                working_label: t.auth_checking(),
                working: checking,
                leading: Some(rsx! {
                    IconRefreshCw { size: 16 }
                }),
                onclick: move |_| on_retry.call(()),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum BootProbeOutcome {
    SignedIn(AuthResponse),
    SignedOut,
    Unreachable,
}

fn classify_boot_probe(result: Result<Option<AuthResponse>, ServerFnError>) -> BootProbeOutcome {
    match result {
        Ok(Some(user)) => BootProbeOutcome::SignedIn(user),
        Ok(None)
        | Err(ServerFnError::ServerError { code: 401, .. })
        | Err(ServerFnError::Request(dioxus::fullstack::RequestError::Status(_, 401))) => {
            BootProbeOutcome::SignedOut
        }
        Err(_) => BootProbeOutcome::Unreachable,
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
    let mut unreachable = use_signal(|| false);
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
                    unreachable.set(false);
                    auth.sync_initial(Some(user));
                    initialized.set(true);
                }
                BootProbeOutcome::SignedOut => {
                    unreachable.set(false);
                    auth.sync_initial(None);
                    initialized.set(true);
                }
                BootProbeOutcome::Unreachable => unreachable.set(true),
            }
        }
    });

    // Somebody else may have signed in meanwhile, in another tab.
    #[cfg(feature = "web")]
    use_future(move || async move {
        loop {
            crate::websocket::comes_to_front().await;
            if auth.peek_user_id().is_some() {
                auth.follow_browser().await;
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

    let t = ui::use_i18n();

    if !*initialized.read() {
        return rsx! {
            document::Title { "Soulbeet" }
            if unreachable() {
                BootRetryScreen {
                    checking: retrying(),
                    on_retry: move |_| {
                        retrying.set(true);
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
    fn boot_retry_screen_stays_whole_while_it_checks_again() {
        let shown = |checking: bool| {
            let mut dom = VirtualDom::new_with_props(
                |checking: bool| rsx! { BootRetryScreen { checking, on_retry: |_| {} } },
                checking,
            );
            dom.rebuild_in_place();
            dioxus::ssr::render(&dom)
        };
        for (checking, action) in [(false, "Retry"), (true, "Checking…")] {
            let html = shown(checking);
            assert!(html.contains("Could not reach Soulbeet"), "{html}");
            assert!(html.contains(&format!("{action}</span>")), "{html}");
            assert!(
                html.contains(&format!("aria-busy=\"{checking}\"")),
                "{html}"
            );
        }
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
        assert_eq!(
            classify_boot_probe(Err(ServerFnError::ServerError {
                message: "Service Unavailable".to_string(),
                code: 503,
                details: None,
            })),
            BootProbeOutcome::Unreachable
        );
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
