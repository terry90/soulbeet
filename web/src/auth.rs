use api::auth::AuthResponse;
use dioxus::prelude::*;
use ui::{Auth, ChoosePassword};

pub fn use_auth() -> Auth {
    use_context::<Auth>()
}

#[component]
pub fn AuthProvider(children: Element) -> Element {
    let auth_state =
        use_resource(move || async move { api::get_current_user().await.ok().flatten() });

    let auth_signal = use_signal(|| None::<AuthResponse>);
    let mut initialized = use_signal(|| false);
    let mut auth = use_context_provider(|| Auth::new(auth_signal));

    // Nothing below renders until the server has answered: a page opened by
    // its address must not be taken for signed out and sent to the login.
    use_effect(move || {
        if let Some(user) = auth_state.read().clone() {
            auth.sync_initial(user);
            initialized.set(true);
        }
    });

    // Clear per-tab playback session whenever auth finishes resolving as signed out
    // (explicit sign-out, 401 session expiry, or landing on login) so another user
    // signing into this tab never inherits the previous user's playback queue.
    use_effect(move || {
        if *initialized.read() && !auth.is_logged_in() {
            crate::web_player::clear_persisted_web_session();
        }
    });
    if !*initialized.read() {
        return rsx! {
            div { class: "flex flex-col items-center justify-center min-h-dvh bg-beet-canvas",
                div {
                    class: "animate-spin rounded-full h-12 w-12 border-t-2 border-b-2 border-beet-accent-solid mb-5",
                    aria_hidden: "true",
                }
                h1 { class: "text-2xl font-semibold tracking-tight text-beet-text-primary font-display",
                    "Soulbeet"
                }
            }
        };
    }

    // A session still on the default password can only choose a new one,
    // so nothing that would call the server for more is mounted.
    if auth.password_change_required() {
        return rsx! {
            ChoosePassword {}
        };
    }

    rsx! {
        {children}
    }
}
