use api::auth::SsoLinkResult;
use dioxus::prelude::*;
use shared::system::{HealthLevel, StorageHealth};
use ui::settings::{
    AccountPanel, AppConfigManager, ConnectedAppsPanel, ConnectionStatusPanel, DeletionChecksPanel,
    FolderAdminPanel, FolderManager, RemoteAccessPanel, SecurityStatusPanel, UserManager,
};
use ui::{use_system_health, IconLibrary, IconSlidersHorizontal, LibraryImportModal};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub(crate) enum SettingsTab {
    #[default]
    Library,
    Users,
    Config,
}

/// A tab another part of the app wants Settings to open on. The route takes no
/// parameter, so links set this before navigating.
#[derive(Clone, Copy)]
pub(crate) struct SettingsTabRequest(pub Signal<Option<SettingsTab>>);

/// How a single sign-on link that just came back from the provider ended,
/// until Settings shows it.
#[derive(Clone, Copy)]
pub(crate) struct SsoLinkNotice(pub Signal<Option<SsoLinkResult>>);

/// `/settings/sso/<code>`, where the provider's callback ends a link: opens
/// Settings on the account and shows the outcome there.
#[component]
pub fn SsoLinkResultPage(code: String) -> Element {
    let SettingsTabRequest(mut requested_tab) = use_context();
    let SsoLinkNotice(mut notice) = use_context();
    let nav = use_navigator();

    use_effect(move || {
        requested_tab.set(Some(SettingsTab::Users));
        notice.set(Some(SsoLinkResult::from_code(&code)));
        nav.replace(crate::Route::SettingsPage {});
    });

    rsx! {}
}

#[component]
pub fn SettingsPage() -> Element {
    let mut active_tab = use_signal(SettingsTab::default);
    let auth = crate::auth::use_auth();
    let SettingsTabRequest(mut requested_tab) = use_context();
    let SsoLinkNotice(sso_notice) = use_context();

    use_effect(move || {
        if let Some(tab) = requested_tab() {
            active_tab.set(tab);
            requested_tab.set(None);
        }
    });

    rsx! {
        div { class: "w-full max-w-4xl mx-auto space-y-6 text-beet-text-primary",
            header { class: "space-y-1.5",
                h1 { class: "text-[24px] font-semibold tracking-tight text-beet-text-primary leading-tight",
                    "Settings"
                }
                p { class: "text-[13px] text-beet-text-secondary",
                    "Manage library folders, accounts, download backends, and server connections."
                }
            }

            // Segmented Studio tab strip
            nav {
                aria_label: "Settings sections",
                class: "inline-flex items-center gap-1 p-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle max-w-full overflow-x-auto no-scrollbar",
                TabButton {
                    label: "Library",
                    tab: SettingsTab::Library,
                    active: active_tab() == SettingsTab::Library,
                    onclick: move |_| active_tab.set(SettingsTab::Library),
                }
                TabButton {
                    label: "Users",
                    tab: SettingsTab::Users,
                    active: active_tab() == SettingsTab::Users,
                    onclick: move |_| active_tab.set(SettingsTab::Users),
                }
                TabButton {
                    label: "Config",
                    tab: SettingsTab::Config,
                    active: active_tab() == SettingsTab::Config,
                    onclick: move |_| active_tab.set(SettingsTab::Config),
                }
            }

            // Tab content
            div { class: "pt-2",
                match active_tab() {
                    SettingsTab::Library => rsx! {
                        div { class: "space-y-6",
                            FolderManager {}
                            ExistingLibraryImportPanel {}
                            DeletionChecksPanel {}
                            if auth.is_admin() {
                                FolderAdminPanel {}
                            }
                        }
                    },
                    SettingsTab::Users => rsx! {
                        div { class: "space-y-6",
                            AccountPanel { sso_notice }
                            ConnectedAppsPanel {}
                            if auth.is_admin() {
                                UserManager {}
                            }
                        }
                    },
                    SettingsTab::Config => rsx! {
                        div { class: "space-y-6",
                            if auth.is_admin() {
                                AppConfigManager {}
                                SecurityStatusPanel {}
                                RemoteAccessPanel {}
                            }
                            ConnectionStatusPanel {}
                            StorageHealthPanel {}
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn TabButton(
    label: &'static str,
    tab: SettingsTab,
    active: bool,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    let state_class = if active {
        "bg-beet-surface-high text-beet-text-primary border-beet-border-default"
    } else {
        "text-beet-text-secondary border-transparent hover:text-beet-text-primary hover:bg-beet-surface/60"
    };

    rsx! {
        button {
            r#type: "button",
            aria_current: active.then_some("page"),
            class: "inline-flex items-center gap-2 h-9 px-3.5 rounded-[8px] border text-[13px] font-medium transition-colors cursor-pointer shrink-0 {state_class}",
            onclick: move |e| onclick.call(e),
            match tab {
                SettingsTab::Library => rsx! { IconLibrary { size: 15 } },
                SettingsTab::Users => rsx! { IconUsers { size: 15 } },
                SettingsTab::Config => rsx! { IconSlidersHorizontal { size: 15 } },
            }
            span { "{label}" }
        }
    }
}

/// Crisp Lucide `users` icon matching `ui::icons` geometry (`1.75` stroke).
#[component]
fn IconUsers(#[props(default = 15)] size: u32) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0",
            path { d: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2" }
            circle { cx: "9", cy: "7", r: "4" }
            path { d: "M22 21v-2a4 4 0 0 0-3-3.87" }
            path { d: "M16 3.13a4 4 0 0 1 0 7.75" }
        }
    }
}

/// Always-accessible panel for scanning and importing audio files already present
/// under `/music`, even when 0 tracks are currently indexed.
#[component]
fn ExistingLibraryImportPanel() -> Element {
    let nav = use_navigator();
    let mut import_modal_open = use_signal(|| false);

    rsx! {
        div { class: "bg-beet-surface-low border border-beet-border-subtle p-6 rounded-[14px]",
            div { class: "flex flex-wrap items-start justify-between gap-4",
                div { class: "space-y-1.5 max-w-xl",
                    h2 { class: "text-lg font-semibold text-beet-text-primary font-display tracking-tight",
                        "Existing Library Import"
                    }
                    p { class: "text-xs text-beet-text-secondary leading-relaxed",
                        "Scan MP3 or FLAC files already on disk under your library folder and register or tag them with beets. Available anytime, including fresh setups with 0 indexed tracks."
                    }
                }
                button {
                    r#type: "button",
                    class: "inline-flex items-center justify-center gap-2 px-4 h-10 text-sm font-semibold rounded-[10px] bg-beet-accent-solid text-beet-text-primary hover:brightness-110 transition-all cursor-pointer shrink-0",
                    onclick: move |_| import_modal_open.set(true),
                    IconLibrary { size: 16 }
                    span { "Import Existing Library" }
                }
            }
            LibraryImportModal {
                open: import_modal_open,
                on_started: move |_| {
                    nav.push(crate::Route::ActivityPage {});
                },
            }
        }
    }
}

/// Storage & mount diagnostics panel under Settings > Config. Auto-expands whenever
/// `/data` filesystem checks or `DOWNLOAD_PATH` / `slskd` volume probes report
/// Degraded or Broken status.
#[component]
fn StorageHealthPanel() -> Element {
    let health = use_system_health();
    let storage = health.get().storage;
    rsx! {
        StorageHealthCard { storage }
    }
}

#[component]
pub(crate) fn StorageHealthCard(storage: StorageHealth) -> Element {
    let auto_open = matches!(storage.level, HealthLevel::Degraded | HealthLevel::Broken);
    let mut open = use_signal(|| auto_open);
    let mut last_auto_open = use_signal(|| auto_open);

    if auto_open != last_auto_open() {
        last_auto_open.set(auto_open);
        if auto_open {
            open.set(true);
        }
    }

    let (dot_class, summary) = match storage.level {
        HealthLevel::Checking => ("bg-beet-text-tertiary animate-pulse", "Checking..."),
        HealthLevel::Ready => ("bg-beet-leaf-solid", "Healthy"),
        HealthLevel::Degraded => ("bg-beet-gold", "Warnings detected"),
        HealthLevel::Broken => ("bg-beet-crimson-text", "Storage error"),
    };
    let has_details = !storage.issues.is_empty() || !storage.facts.is_empty();

    rsx! {
        div { class: "bg-beet-surface-low border border-beet-border-subtle p-6 rounded-[14px]",
            h2 { class: "text-lg font-semibold mb-4 text-beet-text-primary font-display tracking-tight",
                "Storage & Mount Health"
            }
            div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                h3 { class: "text-sm font-semibold text-beet-text-primary mb-2",
                    "Data & Downloads Volumes"
                }
                div { class: "flex items-center gap-2 mb-2",
                    span { class: "w-2 h-2 rounded-full shrink-0 {dot_class}" }
                    span { class: "text-xs font-medium text-beet-text-primary", "{summary}" }
                }
                p { class: "text-xs text-beet-text-secondary leading-relaxed",
                    "Checks that /data sits on local disk for SQLite safety, DOWNLOAD_PATH is readable and writable, and slskd shares the same physical downloads mount."
                }
                if has_details {
                    div { class: "mt-2.5",
                        button {
                            r#type: "button",
                            class: "text-xs font-medium text-beet-text-tertiary hover:text-beet-text-primary cursor-pointer underline decoration-dotted underline-offset-4 transition-colors",
                            aria_expanded: open(),
                            onclick: move |_| open.toggle(),
                            if open() { "Hide details" } else { "Show details" }
                        }
                        if open() {
                            div { class: "mt-3 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle space-y-3 text-xs",
                                if !storage.issues.is_empty() {
                                    ul { class: "space-y-2",
                                        for issue in storage.issues.iter() {
                                            {
                                                let sev_class = match issue.severity {
                                                    HealthLevel::Broken => "text-beet-crimson-text shrink-0",
                                                    HealthLevel::Degraded => "text-beet-gold shrink-0",
                                                    HealthLevel::Ready | HealthLevel::Checking => "text-beet-text-tertiary shrink-0",
                                                };
                                                rsx! {
                                                    li {
                                                        div { class: "flex items-baseline gap-2",
                                                            span { class: "tabular-nums-mono text-[11px] font-semibold {sev_class}",
                                                                "{issue.severity.chip()}"
                                                            }
                                                            span { class: "text-beet-text-primary", "{issue.title}" }
                                                        }
                                                        if !issue.detail.is_empty() {
                                                            p { class: "text-beet-text-secondary mt-0.5 whitespace-pre-wrap break-words leading-relaxed",
                                                                "{issue.detail}"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if !storage.facts.is_empty() {
                                    dl { class: "grid grid-cols-[auto_1fr] gap-x-3 gap-y-1.5 tabular-nums-mono",
                                        for (name, value) in storage.facts.iter() {
                                            dt { class: "text-beet-text-tertiary", "{name}" }
                                            dd { class: "text-beet-text-secondary break-all", "{value}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_open_on_library() {
        assert!(SettingsTab::default() == SettingsTab::Library);
    }
}
