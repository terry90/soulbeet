//! Keep the first source choice outside the player, then reuse it in Connections.
use super::source_setup::SourceSetup;
use api::{SetupMode, SourceSetupState};
use dioxus::prelude::*;
use ui::{use_auth, use_i18n, use_system_health, FOCUS_RING};

const BUTTON: &str = "inline-flex min-h-[44px] items-center justify-center rounded-[10px] bg-beet-leaf-solid px-[16px] py-[10px] text-[14px] font-semibold text-beet-leaf-ink cursor-pointer";
const PAGE: &str = "fixed inset-0 overflow-y-auto bg-beet-canvas text-beet-text-primary";

#[component]
pub(crate) fn SourceGate(children: Element) -> Element {
    let auth = use_auth();
    let mode = use_resource(move || async move { auth.call(api::get_setup_mode()).await });
    let mut finished = use_signal(|| false);
    match mode() {
        None => rsx! { div { class: PAGE, aria_busy: "true" } },
        Some(Ok(SetupMode::FirstRun)) if !finished() => rsx! {
            main { class: PAGE,
                div { class: "flex min-h-full items-start justify-center px-[12px] pt-[max(24px,calc(50svh-376px))] pb-[24px]",
                    EditSources { on_done: move |_| finished.set(true) }
                }
            }
        },
        // A temporary settings outage must not lock an existing administrator out.
        _ => children,
    }
}

#[component]
fn Retry(on_retry: EventHandler<()>) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "space-y-3 text-center",
            p { role: "alert", "{t.setup_sources_unavailable()}" }
            button { r#type: "button", class: "{BUTTON} {FOCUS_RING}",
                onclick: move |_| on_retry.call(()), "{t.errors_retry()}"
            }
        }
    }
}

#[component]
fn EditSources(on_done: EventHandler<SourceSetupState>) -> Element {
    let auth = use_auth();
    let health = use_system_health();
    let mut sources = use_resource(move || async move { auth.call(api::get_source_setup()).await });
    match sources() {
        None => rsx! { div { aria_busy: "true" } },
        Some(Ok(Some(state))) => rsx! {
            SourceSetup {
                state,
                on_saved: move |updated| {
                    health.refresh(auth);
                    on_done.call(updated);
                }
            }
        },
        _ => rsx! { Retry { on_retry: move |_| sources.restart() } },
    }
}

#[component]
pub(crate) fn ConnectionSources() -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut editing = use_signal(|| false);
    let mut mode = use_resource(move || async move { auth.call(api::get_setup_mode()).await });
    match mode() {
        None => rsx! { div { aria_busy: "true" } },
        Some(Err(_)) => rsx! { Retry { on_retry: move |_| mode.restart() } },
        Some(Ok(SetupMode::External)) => rsx! {
            ui::settings::AppConfigManager {}
            ui::settings::NavidromeAdminServicePanel {}
        },
        Some(Ok(SetupMode::ExternalSources)) => rsx! { ui::settings::AppConfigManager {} },
        Some(Ok(SetupMode::Managed)) => rsx! { ui::settings::ConnectionStatusPanel {} },
        Some(Ok(_)) if editing() => rsx! {
            div { class: "space-y-3",
                button { r#type: "button", class: "min-h-[44px] font-semibold text-beet-leaf-text hover:underline cursor-pointer {FOCUS_RING}",
                    onclick: move |_| editing.set(false), "{t.setup_sources_back()}"
                }
                EditSources { on_done: move |_| editing.set(false) }
            }
        },
        Some(Ok(_)) => rsx! {
            div { class: "space-y-6",
                button { r#type: "button", id: "manage-music-sources", class: "{BUTTON} {FOCUS_RING}",
                    onclick: move |_| editing.set(true), "{t.setup_sources_manage()}"
                }
                ExternalDirectConnect {}
            }
        },
    }
}

#[component]
fn ExternalDirectConnect() -> Element {
    let auth = use_auth();
    let available =
        use_resource(move || async move { auth.call(api::bundled_direct_available()).await });
    rsx! {
        if matches!(&*available.read(), Some(Ok(false))) {
            ui::settings::BackendSwitches { direct_only: true }
        }
    }
}
