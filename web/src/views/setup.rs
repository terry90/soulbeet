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
        Some(Ok(SetupMode::Owner | SetupMode::FirstRun)) => rsx! {
            OwnerPlayer { {children} }
        },
        // A temporary settings outage must not lock an existing administrator out.
        _ => children,
    }
}

/// Only this owner can choose sources for the whole server from Home.
#[derive(Clone, Copy)]
pub(super) struct BundledOwner;

#[component]
fn OwnerPlayer(children: Element) -> Element {
    use_context_provider(|| BundledOwner);
    children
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
pub(super) fn EditSources(on_done: EventHandler<SourceSetupState>) -> Element {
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

/// slskd can accept a scan before its share count is ready. Keep the last
/// confirmed settings visible during refresh, and stop once the scan settles.
pub(super) fn use_sources(enabled: bool) -> Resource<Option<SourceSetupState>> {
    let auth = use_auth();
    let mut sources = use_resource(move || async move {
        if !enabled {
            return None;
        }
        auth.call(api::get_source_setup()).await.ok().flatten()
    });
    let mut retries = use_signal(|| 0_usize);
    use_resource(move || async move {
        const DELAYS: [u32; 6] = [800, 1_500, 3_000, 6_000, 12_000, 30_000];
        let pending = sources().flatten().is_some_and(|state| {
            state.soulseek.sharing && state.soulseek.shared_files.is_none()
        });
        if !pending {
            retries.set(0);
            return;
        }
        let attempt = *retries.peek();
        if let Some(&delay) = DELAYS.get(attempt) {
            ui::sleep_ms(delay).await;
            retries.set(attempt + 1);
            sources.restart();
        }
    });
    sources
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
        Some(Ok(_)) => rsx! { SourceSummary { on_edit: move |_| editing.set(true) } },
    }
}

#[component]
pub(super) fn SourceDetails(state: SourceSetupState) -> Element {
    let t = use_i18n();
    let names = std::iter::once(t.settings_desktop_files())
        .chain(state.enabled.iter().filter_map(|id| shared::backends::meta(id).map(|m| m.name)))
        .collect::<Vec<_>>()
        .join(", ");
    let status = state.soulseek;
    rsx! {
        div { class: "min-w-0 space-y-1 text-[14px] font-medium [overflow-wrap:anywhere]",
            p { "{names}" }
            if status.username.is_some() {
                p { role: "status", class: "text-[13px] text-beet-text-secondary",
                    "Soulseek · "
                    if status.connected { "{t.settings_status_connected()}" }
                    else { "{t.settings_status_offline()}" }
                    " · "
                    if !status.sharing { "{t.setup_sharing_off()}" }
                    else if let Some(n) = status.shared_files { "{t.setup_sharing_count(n)}" }
                    else { "{t.setup_indexing()}" }
                }
            }
        }
    }
}

#[component]
fn SourceSummary(on_edit: EventHandler<()>) -> Element {
    use ui::settings::{SettingList, SettingRow, SettingsSection};

    let t = use_i18n();
    let sources = use_sources(true);
    let current = sources().flatten();
    let external = current.as_ref().is_some_and(|s| !s.direct_available);
    rsx! {
        SettingsSection { title: t.settings_discovery_sources_title(),
            SettingList {
                SettingRow {
                    if let Some(state) = current {
                        SourceDetails { state }
                    } else if !sources.pending() {
                        p { role: "alert", "{t.setup_sources_unavailable()}" }
                    }
                    button { r#type: "button", id: "manage-music-sources", class: "{BUTTON} shrink-0 max-w-full {FOCUS_RING}",
                        onclick: move |_| on_edit.call(()), "{t.setup_sources_manage()}"
                    }
                }
            }
        }
        ui::settings::ConnectionStatusPanel {}
        if external {
            details { class: "space-y-3",
                summary { class: "min-h-[44px] cursor-pointer text-[14px] font-medium text-beet-text-secondary hover:text-beet-text-primary {FOCUS_RING}",
                    "{t.settings_dc_title()}"
                }
                ui::settings::BackendSwitches { direct_only: true }
            }
        }
    }
}
