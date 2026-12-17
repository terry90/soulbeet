use std::rc::Rc;

use api::auth::SsoLinkResult;
use api::UpdateUserSettings;
use dioxus::prelude::*;
use shared::endless::{EndlessFeel, SonicControlAction, SonicIndexStatus, SonicIndexerState};
use shared::replaygain::{
    sanitize_preamp_db, ReplayGainMode, MAX_PREAMP_DB, MIN_PREAMP_DB,
};
use shared::system::{HealthLevel, StorageHealth};
use ui::settings::{
    AccountPanel, AppConfigManager, BadgeTone, ConnectedAppsPanel, ConnectionStatusPanel,
    DeletionChecksPanel, DiscoverySettingsPanel, FolderAdminPanel, LibrarySettingsPanel,
    LinkDevicePanel, NavidromeAdminServicePanel, NumberStepper, RemoteAccessPanel,
    SecurityStatusPanel, SegmentOption, SegmentedControl, SettingBadge, SettingList, SettingRow,
    SettingsSection, Toggle, UserManager,
};
use ui::{
    friendly_error, use_player, use_settings, use_system_health, IconBell, IconLibrary, IconLoader,
    IconLogOut, IconRefreshCw, IconSlidersHorizontal, IconSparkles, SystemReadinessPanel,
};

use crate::views::{set_web_oled_mode, OledMode};
use crate::web_player::clear_persisted_web_session;

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub(crate) enum SettingsTab {
    #[default]
    General,
    Library,
    Discovery,
    Account,
    Users,
    Connections,
    System,
}

impl SettingsTab {
    const PERSONAL: [Self; 4] = [
        Self::General,
        Self::Library,
        Self::Discovery,
        Self::Account,
    ];
    const ADMIN: [Self; 3] = [Self::Users, Self::Connections, Self::System];
    const ALL: [Self; 7] = [
        Self::General,
        Self::Library,
        Self::Discovery,
        Self::Account,
        Self::Users,
        Self::Connections,
        Self::System,
    ];

    fn visible(is_admin: bool) -> &'static [Self] {
        if is_admin {
            &Self::ALL
        } else {
            // Non-admins see the 4 personal tabs plus System & Health (status + sonic).
            &[
                Self::General,
                Self::Library,
                Self::Discovery,
                Self::Account,
                Self::System,
            ]
        }
    }

    fn is_admin_only(self) -> bool {
        matches!(self, Self::Users | Self::Connections)
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Library => "library",
            Self::Discovery => "discovery",
            Self::Account => "account",
            Self::Users => "users",
            Self::Connections => "connections",
            Self::System => "system",
        }
    }

    pub(crate) fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "general" => Some(Self::General),
            "library" => Some(Self::Library),
            "discovery" => Some(Self::Discovery),
            "account" => Some(Self::Account),
            "users" => Some(Self::Users),
            "connections" => Some(Self::Connections),
            "system" => Some(Self::System),
            _ => None,
        }
    }

    fn label(self, t: ui::Translator) -> &'static str {
        match self {
            Self::General => t.settings_tab_general(),
            Self::Library => t.settings_tab_library(),
            Self::Discovery => t.settings_tab_discovery(),
            Self::Account => t.settings_tab_account(),
            Self::Users => t.settings_tab_users(),
            Self::Connections => t.settings_tab_connections(),
            Self::System => t.settings_tab_system(),
        }
    }

    fn index(self) -> usize {
        match self {
            Self::General => 0,
            Self::Library => 1,
            Self::Discovery => 2,
            Self::Account => 3,
            Self::Users => 4,
            Self::Connections => 5,
            Self::System => 6,
        }
    }

    fn navigate(self, key: &Key, is_admin: bool) -> Option<Self> {
        let list = Self::visible(is_admin);
        let pos = list.iter().position(|t| *t == self).unwrap_or(0);
        match key {
            Key::ArrowRight | Key::ArrowDown => Some(list[(pos + 1) % list.len()]),
            Key::ArrowLeft | Key::ArrowUp => Some(list[(pos + list.len() - 1) % list.len()]),
            Key::Home => list.first().copied(),
            Key::End => list.last().copied(),
            _ => None,
        }
    }
}

/// How a single sign-on link that just came back from the provider ended,
/// until Settings shows it.
#[derive(Clone, Copy)]
pub(crate) struct SsoLinkNotice(pub Signal<Option<SsoLinkResult>>);

/// `/settings/sso/<code>`, where the provider's callback ends a link: opens
/// Settings on the account tab and shows the outcome there.
#[component]
pub fn SsoLinkResultPage(code: String) -> Element {
    let SsoLinkNotice(mut notice) = use_context();
    let nav = use_navigator();

    use_effect(move || {
        notice.set(Some(SsoLinkResult::from_code(&code)));
        nav.replace(crate::Route::SettingsPage {
            tab: Some("account".to_string()),
        });
    });

    rsx! {}
}

fn resolve_settings_tab(tab_param: Option<&str>, is_admin: bool) -> SettingsTab {
    let parsed = tab_param
        .and_then(SettingsTab::from_slug)
        .unwrap_or_default();
    if parsed.is_admin_only() && !is_admin {
        SettingsTab::General
    } else {
        parsed
    }
}

#[component]
pub fn SettingsPage(#[props(default)] tab: Option<String>) -> Element {
    let t = ui::use_i18n();
    let SsoLinkNotice(sso_notice) = use_context();
    let auth = crate::auth::use_auth();
    let is_admin = auth.is_admin();
    let mut active_tab = use_signal(|| resolve_settings_tab(tab.as_deref(), is_admin));
    let mut tab_elements =
        use_hook(|| CopyValue::new([None::<Rc<MountedData>>, None, None, None, None, None, None]));
    let mut studio = crate::web_player::use_studio();
    let nav = use_navigator();

    // One-way route query -> signal sync so Back/Forward updates the active tab without replace loops.
    use_effect(use_reactive(&tab, move |next_param| {
        let resolved = resolve_settings_tab(next_param.as_deref(), auth.is_admin());
        if *active_tab.peek() != resolved {
            active_tab.set(resolved);
        }
    }));

    let mut select_tab = move |next_tab: SettingsTab| {
        let resolved = if next_tab.is_admin_only() && !auth.is_admin() {
            SettingsTab::General
        } else {
            next_tab
        };
        if *active_tab.peek() != resolved {
            active_tab.set(resolved);
        }
        nav.replace(crate::Route::SettingsPage {
            tab: Some(resolved.id().to_string()),
        });
    };

    let active = {
        let cur = active_tab();
        if cur.is_admin_only() && !is_admin {
            SettingsTab::General
        } else {
            cur
        }
    };
    let tab_id = active.id();
    let admin_tabs: &[SettingsTab] = if is_admin {
        &SettingsTab::ADMIN
    } else {
        &[SettingsTab::System]
    };

    rsx! {
        div { class: "w-full max-w-5xl mx-auto space-y-6 text-beet-text-primary",
            header { class: "space-y-1",
                h1 { class: "text-[24px] font-bold tracking-[-0.025em] leading-[1.2] text-beet-text-primary font-display",
                    "{t.settings_title()}"
                }
                p { class: "text-[13.5px] leading-[1.45] text-beet-text-secondary",
                    "{t.settings_subtitle()}"
                }
            }

            // 2-column Studio Settings workspace on md+, horizontal scrollable pills on mobile
            div { class: "grid grid-cols-1 md:grid-cols-[248px_minmax(0,1fr)] gap-5 md:gap-8 items-start",
                // Left Category Rail (desktop) / Full-bleed Scrollable Pill Bar (mobile)
                nav {
                    role: "tablist",
                    aria_label: "{t.settings_sections_aria()}",
                    class: "md:sticky md:top-6 -mx-4 px-4 md:mx-0 md:px-0 flex md:flex-col gap-1.5 md:gap-4 overflow-x-auto md:overflow-visible pb-1 md:pb-0 no-scrollbar",
                    div { class: "flex md:flex-col gap-1.5 md:gap-1 shrink-0",
                        span { class: "hidden md:block px-3 pb-1 tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.1em] text-beet-text-tertiary",
                            "{t.settings_rail_personal()}"
                        }
                        for tab in SettingsTab::PERSONAL {
                            RailTabButton {
                                key: "{tab.id()}",
                                tab,
                                active: active == tab,
                                onclick: move |_| select_tab(tab),
                                onmounted: move |evt: MountedEvent| {
                                    tab_elements.write()[tab.index()] = Some(evt.data());
                                },
                                onkeydown: move |evt: KeyboardEvent| {
                                    if let Some(next_tab) = tab.navigate(&evt.key(), is_admin) {
                                        evt.prevent_default();
                                        select_tab(next_tab);
                                        if let Some(el) = tab_elements.read()[next_tab.index()].clone() {
                                            spawn(async move {
                                                let _ = el.set_focus(true).await;
                                            });
                                        }
                                    }
                                },
                            }
                        }
                    }

                    span {
                        "aria-hidden": "true",
                        class: "md:hidden w-px h-5 bg-beet-border-default self-center shrink-0 mx-1",
                    }

                    div { class: "flex md:flex-col gap-1.5 md:gap-1 shrink-0 md:pt-3 md:border-t md:border-beet-border-subtle",
                        span { class: "hidden md:block px-3 pb-1 tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.1em] text-beet-text-tertiary",
                            if is_admin { "{t.settings_rail_administration()}" } else { "{t.settings_rail_server()}" }
                        }
                        for &tab in admin_tabs {
                            RailTabButton {
                                key: "{tab.id()}",
                                tab,
                                active: active == tab,
                                onclick: move |_| select_tab(tab),
                                onmounted: move |evt: MountedEvent| {
                                    tab_elements.write()[tab.index()] = Some(evt.data());
                                },
                                onkeydown: move |evt: KeyboardEvent| {
                                    if let Some(next_tab) = tab.navigate(&evt.key(), is_admin) {
                                        evt.prevent_default();
                                        select_tab(next_tab);
                                        if let Some(el) = tab_elements.read()[next_tab.index()].clone() {
                                            spawn(async move {
                                                let _ = el.set_focus(true).await;
                                            });
                                        }
                                    }
                                },
                            }
                        }
                    }
                }

                // Active category panel
                div {
                    id: "settings-panel-{tab_id}",
                    role: "tabpanel",
                    tabindex: "0",
                    aria_labelledby: "settings-tab-{tab_id}",
                    class: "min-w-0 max-w-[740px] space-y-8",
                    match active {
                        SettingsTab::General => rsx! {
                            LanguagePanel {}
                            AppearancePanel {}
                            BrowserNotificationsPanel {}
                            PlaybackAudioPanel {}
                            EndlessPlaybackPanel {}
                            div { class: "sm:hidden",
                                SessionSignOutPanel {}
                            }
                        },
                        SettingsTab::Library => rsx! {
                            LibrarySettingsPanel {
                                on_import_started: move |_| {
                                    nav.push(crate::Route::ActivityPage {
                                        tab: Some("imports".to_string()),
                                    });
                                },
                                on_open_upgrades: move |_| {
                                    nav.push(crate::Route::ActivityPage {
                                        tab: Some("upgrades".to_string()),
                                    });
                                },
                            }
                            DeletionChecksPanel {}
                        },
                        SettingsTab::Discovery => rsx! {
                            DiscoverySettingsPanel {
                                on_discovery_settings_changed: move |_| {
                                    studio.refresh_playlists();
                                    studio.refresh_contextual_mixes();
                                    let mut s = studio;
                                    spawn(async move {
                                        if let Ok(progress) = auth.call(api::get_discovery_progress()).await {
                                            if *s.discovery_progress.peek() != progress {
                                                s.discovery_progress.set(progress);
                                            }
                                        }
                                    });
                                },
                                on_open_discover: move |_| {
                                    nav.push(crate::Route::DiscoverPage { panel: None });
                                },
                            }
                        },
                        SettingsTab::Account => rsx! {
                            AccountPanel { sso_notice }
                            LinkDevicePanel {}
                            ConnectedAppsPanel {}
                            SessionSignOutPanel {}
                        },
                        SettingsTab::Users => rsx! {
                            if is_admin {
                                UserManager {}
                                FolderAdminPanel {}
                            }
                        },
                        SettingsTab::Connections => rsx! {
                            if is_admin {
                                AppConfigManager {}
                                NavidromeAdminServicePanel {}
                            }
                        },
                        SettingsTab::System => rsx! {
                            SystemReadinessPanel {
                                is_admin,
                                on_navigate_route: move |path: String| {
                                    if let Ok(target) = path.parse::<crate::Route>() {
                                        nav.push(target);
                                    }
                                },
                            }
                            AudioAnalysisPanel {}
                            if is_admin {
                                ConnectionStatusPanel {}
                                StorageHealthPanel {}
                                SecurityStatusPanel {}
                                RemoteAccessPanel {}
                            }
                        },
                    }
                }
            }
        }
    }
}

#[component]
fn RailTabButton(
    tab: SettingsTab,
    active: bool,
    onclick: EventHandler<MouseEvent>,
    onkeydown: EventHandler<KeyboardEvent>,
    onmounted: EventHandler<MountedEvent>,
) -> Element {
    let t = ui::use_i18n();
    let tab_id = tab.id();
    let state_cls = if active {
        "bg-beet-leaf-solid md:bg-beet-surface text-beet-leaf-ink md:text-beet-text-primary border-beet-leaf-solid md:border-beet-border-default font-semibold"
    } else {
        "bg-beet-surface-low md:bg-transparent text-beet-text-secondary border-beet-border-subtle md:border-transparent hover:text-beet-text-primary hover:bg-beet-surface-low font-medium"
    };
    let icon_cls = if active {
        "text-beet-leaf-ink md:text-beet-leaf-text"
    } else {
        "text-beet-text-tertiary"
    };

    rsx! {
        button {
            id: "settings-tab-{tab_id}",
            r#type: "button",
            role: "tab",
            tabindex: if active { "0" } else { "-1" },
            aria_selected: if active { "true" } else { "false" },
            aria_controls: active.then(|| format!("settings-panel-{tab_id}")),
            class: "inline-flex items-center md:w-full min-w-0 gap-2.5 h-10 min-h-[40px] md:h-9 md:min-h-[36px] px-3.5 md:px-3 rounded-full md:rounded-[10px] border text-[13px] leading-none whitespace-nowrap transition-colors duration-150 cursor-pointer shrink-0 {state_cls}",
            onclick: move |e| onclick.call(e),
            onkeydown: move |e| onkeydown.call(e),
            onmounted: move |e| onmounted.call(e),
            span { class: "inline-flex items-center justify-center shrink-0 {icon_cls}",
                TabIcon { tab }
            }
            span { class: "min-w-0 truncate", "{tab.label(t)}" }
        }
    }
}

#[component]
fn TabIcon(tab: SettingsTab) -> Element {
    match tab {
        SettingsTab::General => rsx! { IconSlidersHorizontal { size: 15 } },
        SettingsTab::Library => rsx! { IconLibrary { size: 15 } },
        SettingsTab::Discovery => rsx! {
            svg { width: "15", height: "15", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.75", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                circle { cx: "12", cy: "12", r: "10" }
                polygon { points: "16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76" }
            }
        },
        SettingsTab::Account => rsx! {
            svg { width: "15", height: "15", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.75", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                path { d: "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2" }
                circle { cx: "12", cy: "7", r: "4" }
            }
        },
        SettingsTab::Users => rsx! { IconUsers { size: 15 } },
        SettingsTab::Connections => rsx! {
            svg { width: "15", height: "15", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.75", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                path { d: "M12 22v-5" }
                path { d: "M9 8V2" }
                path { d: "M15 8V2" }
                path { d: "M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z" }
            }
        },
        SettingsTab::System => rsx! {
            svg { width: "15", height: "15", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.75", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                rect { width: "20", height: "8", x: "2", y: "2", rx: "2", ry: "2" }
                rect { width: "20", height: "8", x: "2", y: "14", rx: "2", ry: "2" }
                line { x1: "6", x2: "6.01", y1: "6", y2: "6" }
                line { x1: "6", x2: "6.01", y1: "18", y2: "18" }
            }
        },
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

#[derive(Clone, PartialEq, Eq)]
enum LanguageSaveFeedback {
    Saved,
    Error(String),
}

/// Display language selector under Settings > General, synced to `user_settings.locale`
/// and `localStorage['soulbeet_locale']` (dev-only pseudo-localization stays client-local).
#[component]
fn LanguagePanel() -> Element {
    let t = ui::use_i18n();
    let mut settings = use_settings();
    let mut feedback = use_signal(|| None::<LanguageSaveFeedback>);
    let mut save_gen = use_signal(|| 0u64);

    rsx! {
        SettingsSection {
            title: t.settings_language_section(),
            div { class: "bg-beet-surface-low border border-beet-border-subtle rounded-[12px] px-4 sm:px-5 py-4 space-y-2.5",
                ui::LanguageSelector {
                    id: "web-settings-language",
                    on_select: move |choice: Option<ui::Locale>| {
                        if choice.is_some_and(|loc| loc.is_pseudo()) {
                            feedback.set(None);
                            return;
                        }
                        ui::write_stored_locale(choice);
                        let raw_tag = choice
                            .map(|loc| loc.bcp47().to_string())
                            .unwrap_or_else(|| "auto".to_string());
                        let gen = save_gen.peek().wrapping_add(1);
                        save_gen.set(gen);
                        feedback.set(None);
                        spawn(async move {
                            let res = settings
                                .update(UpdateUserSettings {
                                    locale: Some(raw_tag),
                                    ..Default::default()
                                })
                                .await;
                            if *save_gen.peek() != gen {
                                return;
                            }
                            match res {
                                Ok(_) => feedback.set(Some(LanguageSaveFeedback::Saved)),
                                Err(err) => {
                                    feedback.set(Some(LanguageSaveFeedback::Error(friendly_error(
                                        &err,
                                    ))));
                                }
                            }
                        });
                    },
                }
                if let Some(ref state) = feedback() {
                    match state {
                        LanguageSaveFeedback::Saved => rsx! {
                            p {
                                role: "status",
                                class: "text-[12px] text-beet-leaf-text",
                                "{t.settings_saved()}"
                            }
                        },
                        LanguageSaveFeedback::Error(msg) => rsx! {
                            p {
                                role: "alert",
                                class: "text-[12px] text-beet-crimson-text",
                                "{msg}"
                            }
                        },
                    }
                }
            }
        }
    }
}

/// Appearance & Display settings panel (True-Black OLED mode, persisted in localStorage).
#[component]
fn AppearancePanel() -> Element {
    let t = ui::use_i18n();
    let OledMode(oled_mode) = use_context();
    let enabled = oled_mode();

    rsx! {
        SettingsSection {
            title: t.settings_appearance_section(),
            header_right: Some(rsx! {
                SettingBadge { label: t.settings_this_browser(), tone: BadgeTone::Muted }
            }),
            SettingList {
                SettingRow {
                    div { class: "min-w-0 flex-1 space-y-1",
                        p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                            "{t.settings_appearance_oled_label()}"
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                            "{t.settings_appearance_oled_description()}"
                        }
                    }
                    Toggle {
                        on: enabled,
                        on_class: "bg-beet-leaf-solid",
                        aria_label: t.settings_appearance_oled_label(),
                        onclick: move |_| set_web_oled_mode(oled_mode, !enabled),
                    }
                }
            }
        }
    }
}

/// Queries browser push state and verifies server ownership for the currently signed-in
/// user so stale or cross-account browser subscriptions never render as "Active".
#[cfg(feature = "web")]
async fn resolve_verified_push_status(
    auth: ui::Auth,
    expected_vapid_key: Option<&str>,
) -> crate::push_bridge::PushBrowserStatus {
    let mut st = crate::push_bridge::get_status(expected_vapid_key).await;
    if st.subscribed {
        if let Some(ep) = st.endpoint.clone() {
            match auth.call(api::check_push_subscription(ep)).await {
                Ok(true) => {}
                Ok(false) => {
                    // Subscription belongs to another account or was pruned after 410 Gone.
                    let _ = crate::push_bridge::unsubscribe().await;
                    st.subscribed = false;
                    st.endpoint = None;
                }
                Err(_) => {
                    st.subscribed = false;
                }
            }
        } else {
            st.subscribed = false;
        }
    }
    st
}

/// Web Push browser notifications opt-in card under Settings > General.
#[component]
fn BrowserNotificationsPanel() -> Element {
    let t = ui::use_i18n();
    #[cfg(feature = "web")]
    let auth = crate::auth::use_auth();
    #[cfg(feature = "web")]
    let mut status = use_signal(|| None::<crate::push_bridge::PushBrowserStatus>);
    #[cfg(feature = "web")]
    let mut busy = use_signal(|| false);
    #[cfg(feature = "web")]
    let mut notice = use_signal(|| None::<(bool, String)>);

    #[cfg(feature = "web")]
    let mut expected_vapid_key = use_signal(|| None::<String>);

    #[cfg(feature = "web")]
    use_effect(move || {
        let _uid = auth.user_id();
        spawn(async move {
            let vapid_key = auth
                .call(api::get_vapid_public_key())
                .await
                .ok()
                .map(|v| v.public_key)
                .filter(|k| !k.trim().is_empty());
            expected_vapid_key.set(vapid_key.clone());
            let st = resolve_verified_push_status(auth, vapid_key.as_deref()).await;
            status.set(Some(st));
        });
    });

    #[cfg(feature = "web")]
    let (badge, subtitle, can_toggle, is_subscribed) = match status.read().as_ref() {
        None => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_checking(), tone: BadgeTone::Muted } },
            t.settings_notifications_status_checking().to_string(),
            false,
            false,
        ),
        Some(st) if !st.secure_context => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_https(), tone: BadgeTone::Muted } },
            t.settings_notifications_status_https().to_string(),
            false,
            false,
        ),
        Some(st) if st.ios_needs_home_screen => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_home_screen(), tone: BadgeTone::Muted } },
            t.settings_notifications_status_ios().to_string(),
            false,
            false,
        ),
        Some(st) if !st.supported || st.permission == "unsupported" => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_unavailable(), tone: BadgeTone::Muted } },
            t.settings_notifications_status_unsupported().to_string(),
            false,
            false,
        ),
        Some(st) if st.permission == "denied" => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_blocked(), tone: BadgeTone::Crimson, dot: true } },
            t.settings_notifications_status_denied().to_string(),
            false,
            false,
        ),
        Some(st) if st.key_mismatch => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_off(), tone: BadgeTone::Muted } },
            t.settings_notifications_status_refreshed().to_string(),
            true,
            false,
        ),
        Some(st) if st.subscribed => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_active(), tone: BadgeTone::Leaf, dot: true } },
            t.settings_notifications_status_ready().to_string(),
            true,
            true,
        ),
        Some(_) => (
            rsx! { SettingBadge { label: t.settings_notifications_badge_off(), tone: BadgeTone::Muted } },
            t.settings_notifications_status_ready().to_string(),
            true,
            false,
        ),
    };

    #[cfg(not(feature = "web"))]
    let (badge, subtitle, can_toggle, is_subscribed) = (
        rsx! { SettingBadge { label: t.settings_this_browser(), tone: BadgeTone::Muted } },
        t.settings_notifications_status_ready().to_string(),
        false,
        false,
    );

    #[cfg(feature = "web")]
    let current_notice = notice();
    #[cfg(not(feature = "web"))]
    let current_notice: Option<(bool, String)> = None;

    #[cfg(feature = "web")]
    let is_busy = busy();
    #[cfg(not(feature = "web"))]
    let is_busy = false;

    rsx! {
        SettingsSection {
            title: t.settings_notifications_section(),
            header_right: Some(badge),
            if let Some((is_ok, msg)) = current_notice {
                div {
                    role: if is_ok { "status" } else { "alert" },
                    class: if is_ok {
                        "px-4 py-3 bg-beet-leaf-surface border border-beet-leaf-solid/35 rounded-[8px] text-beet-leaf-text text-[13px] leading-[1.4]"
                    } else {
                        "px-4 py-3 bg-beet-crimson-surface border border-beet-crimson-solid/35 rounded-[8px] text-beet-crimson-text text-[13px] leading-[1.4]"
                    },
                    "{msg}"
                }
            }
            SettingList {
                SettingRow {
                    div { class: "min-w-0 flex-1 space-y-1",
                        div { class: "flex items-center gap-2",
                            IconBell { size: 15, class: "text-beet-accent-text shrink-0".to_string() }
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_notifications_shared_title()}"
                            }
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                            "{subtitle}"
                        }
                    }
                    if is_busy {
                        div { class: "w-11 h-6 flex items-center justify-center shrink-0 self-center sm:self-auto",
                            IconLoader { size: 16, class: "text-beet-accent-text animate-spin".to_string() }
                        }
                    } else {
                        Toggle {
                            on: is_subscribed,
                            on_class: "bg-beet-leaf-solid",
                            aria_label: t.settings_notifications_shared_aria(),
                            disabled: !can_toggle,
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                {
                                    if !can_toggle || *busy.peek() {
                                        return;
                                    }
                                    busy.set(true);
                                    notice.set(None);
                                    let turn_on = !is_subscribed;
                                    // Start `subscribe(&key)` synchronously inside the click handler
                                    // using the already-cached public key so `Notification.requestPermission()`
                                    // keeps the active user gesture on Safari/iOS and Firefox.
                                    let cached_subscribe_fut = if turn_on {
                                        expected_vapid_key
                                            .peek()
                                            .clone()
                                            .filter(|k| !k.trim().is_empty())
                                            .map(|key| crate::push_bridge::subscribe(&key))
                                    } else {
                                        None
                                    };
                                    spawn(async move {
                                        if turn_on {
                                            let subscribe_res = if let Some(fut) = cached_subscribe_fut {
                                                Ok(fut.await)
                                            } else {
                                                match auth.call(api::get_vapid_public_key()).await {
                                                    Ok(vapid) => {
                                                        if !vapid.public_key.trim().is_empty() {
                                                            expected_vapid_key
                                                                .set(Some(vapid.public_key.clone()));
                                                        }
                                                        Ok(crate::push_bridge::subscribe(
                                                            &vapid.public_key,
                                                        )
                                                        .await)
                                                    }
                                                    Err(err) => Err(err),
                                                }
                                            };

                                            match subscribe_res {
                                                Ok(crate::push_bridge::PushSubscribeResult::Subscribed {
                                                    endpoint,
                                                    p256dh,
                                                    auth: auth_key,
                                                    user_agent,
                                                }) => {
                                                    match auth
                                                        .call(api::subscribe_push(
                                                            "web".to_string(),
                                                            endpoint,
                                                            p256dh,
                                                            auth_key,
                                                            user_agent,
                                                        ))
                                                        .await
                                                    {
                                                        Ok(()) => {
                                                            notice.set(Some((
                                                                true,
                                                                t.settings_notifications_enabled_notice().to_string(),
                                                            )));
                                                        }
                                                        Err(err) => {
                                                            let _ = crate::push_bridge::unsubscribe().await;
                                                            notice.set(Some((
                                                                false,
                                                                friendly_error(&err),
                                                            )));
                                                        }
                                                    }
                                                }
                                                Ok(crate::push_bridge::PushSubscribeResult::Failed(code)) => {
                                                    let msg = match code.as_str() {
                                                        "insecure_context" => t.settings_notifications_status_https(),
                                                        "ios_install_required" => t.settings_notifications_status_ios(),
                                                        "unsupported" => t.settings_notifications_status_unsupported(),
                                                        "denied" => t.settings_notifications_status_denied_short(),
                                                        _ => t.settings_notifications_permission_not_granted(),
                                                    };
                                                    notice.set(Some((
                                                        false,
                                                        msg.to_string(),
                                                    )));
                                                }
                                                Err(err) => {
                                                    notice.set(Some((
                                                        false,
                                                        friendly_error(&err),
                                                    )));
                                                }
                                            }
                                        } else {
                                            let unsub = crate::push_bridge::unsubscribe().await;
                                            if let Some(ep) = unsub.endpoint {
                                                if let Err(err) = auth
                                                    .call(api::unsubscribe_push(ep))
                                                    .await
                                                {
                                                    notice.set(Some((
                                                        false,
                                                        friendly_error(&err),
                                                    )));
                                                }
                                            }
                                        }
                                        let key = expected_vapid_key.peek().clone();
                                        let fresh = resolve_verified_push_status(
                                            auth,
                                            key.as_deref(),
                                        )
                                        .await;
                                        status.set(Some(fresh));
                                        busy.set(false);
                                    });
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

/// Clean session sign-out panel accessible from Settings (including `< sm` mobile where
/// the top bar keeps extra space for search and the notification bell).
#[component]
fn SessionSignOutPanel() -> Element {
    let t = ui::use_i18n();
    let mut auth = crate::auth::use_auth();
    let mut studio = crate::web_player::use_studio();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let username = auth
        .username()
        .unwrap_or_else(|| t.settings_session_your_account().to_string());

    rsx! {
        SettingsSection {
            title: t.settings_session_section(),
            if let Some(err_msg) = error() {
                div {
                    role: "alert",
                    class: "px-4 py-3 bg-beet-crimson-surface border border-beet-crimson-solid/35 rounded-[8px] text-beet-crimson-text text-[13px] leading-[1.4]",
                    "{err_msg}"
                }
            }
            SettingList {
                SettingRow {
                    div { class: "min-w-0 flex-1 space-y-0.5",
                        p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                            "{t.nav_sign_out()}"
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary truncate",
                            "{t.settings_session_signed_in_as(&username)}"
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: busy(),
                        class: "h-11 sm:h-10 px-4 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-solid/35 hover:border-beet-crimson-solid/60 text-beet-crimson-text text-[13px] font-semibold transition-colors inline-flex items-center justify-center gap-2 cursor-pointer disabled:opacity-50 shrink-0",
                        onclick: move |_| {
                            if *busy.peek() {
                                return;
                            }
                            busy.set(true);
                            error.set(None);
                            spawn(async move {
                                studio.flush_pending_drops_now(auth).await;
                                crate::push_bridge::best_effort_unregister_push_on_server(1500)
                                    .await;
                                match auth.logout().await {
                                    Ok(()) => {
                                        crate::push_bridge::unsubscribe_local_best_effort();
                                        clear_persisted_web_session();
                                    }
                                    Err(err) => {
                                        error.set(Some(t.settings_session_sign_out_failed(
                                            friendly_error(&err),
                                        )));
                                        busy.set(false);
                                    }
                                }
                            });
                        },
                        if busy() {
                            IconLoader { size: 15, class: "animate-spin".to_string() }
                        } else {
                            IconLogOut { size: 15 }
                        }
                        span { "{t.settings_session_sign_out_btn()}" }
                    }
                }
            }
        }
    }
}

/// Formats a ReplayGain preamp offset in dB with an explicit sign (e.g., `+0.0 dB`, `-2.5 dB`).
fn format_preamp_db(db: f32) -> String {
    let clamped = sanitize_preamp_db(db);
    if clamped.abs() < 0.05 {
        "+0.0 dB".to_string()
    } else if clamped > 0.0 {
        format!("+{clamped:.1} dB")
    } else {
        format!("{clamped:.1} dB")
    }
}

fn replaygain_mode_label(mode: ReplayGainMode, t: ui::Translator) -> &'static str {
    match mode {
        ReplayGainMode::Off => t.settings_audio_rg_off(),
        ReplayGainMode::Track => t.settings_audio_rg_track(),
        ReplayGainMode::Album => t.settings_audio_rg_album(),
        ReplayGainMode::Auto => t.settings_audio_rg_auto(),
    }
}

fn replaygain_mode_description(mode: ReplayGainMode, t: ui::Translator) -> &'static str {
    match mode {
        ReplayGainMode::Off => t.settings_audio_rg_desc_off(),
        ReplayGainMode::Track => t.settings_audio_rg_desc_track(),
        ReplayGainMode::Album => t.settings_audio_rg_desc_album(),
        ReplayGainMode::Auto => t.settings_audio_rg_desc_auto(),
    }
}

fn endless_feel_label(feel: EndlessFeel, t: ui::Translator) -> &'static str {
    match feel {
        EndlessFeel::Tight => t.player_endless_feel_tight(),
        EndlessFeel::Balanced => t.player_endless_feel_balanced(),
        EndlessFeel::Adventurous => t.player_endless_feel_adventurous(),
    }
}

/// Playback & Loudness settings panel (ReplayGain mode + Preamp dB, persisted in localStorage).
#[component]
fn PlaybackAudioPanel() -> Element {
    let t = ui::use_i18n();
    let player = use_player();
    let mode = player.replay_gain_mode();
    let preamp_db = sanitize_preamp_db(player.replay_gain_preamp_db());
    let is_off = mode == ReplayGainMode::Off;
    let preamp_label = format_preamp_db(preamp_db);

    rsx! {
        SettingsSection {
            title: t.settings_audio_section(),
            header_right: Some(rsx! {
                SettingBadge { label: t.settings_this_browser(), tone: BadgeTone::Muted }
            }),
            SettingList {
                SettingRow { stack: true,
                    div { class: "flex flex-col xl:flex-row xl:items-center justify-between gap-3 xl:gap-5",
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_audio_replaygain_label()}"
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{replaygain_mode_description(mode, t)}"
                            }
                        }
                        SegmentedControl {
                            aria_label: t.settings_audio_replaygain_aria(),
                            value: mode.as_str().to_string(),
                            full_width_mobile: true,
                            options: ReplayGainMode::ALL
                                .into_iter()
                                .map(|o| SegmentOption::new(o.as_str(), replaygain_mode_label(o, t)))
                                .collect(),
                            on_change: move |val: String| {
                                if let Some(opt) = ReplayGainMode::ALL.into_iter().find(|o| o.as_str() == val) {
                                    player.set_replay_gain_mode(opt);
                                }
                            },
                        }
                    }
                }

                SettingRow {
                    stack: true,
                    class: if is_off { "opacity-50".to_string() } else { String::new() },
                    div { class: "flex items-center justify-between gap-3",
                        div { class: "min-w-0 space-y-0.5",
                            label {
                                r#for: "replaygain-preamp-slider",
                                class: "text-[14px] font-medium text-beet-text-primary block",
                                "{t.settings_audio_preamp_label()}"
                            }
                            p { class: "text-[12.5px] text-beet-text-secondary",
                                "{t.settings_audio_preamp_description()}"
                            }
                        }
                        div { class: "flex items-center gap-2 shrink-0",
                            SettingBadge { label: preamp_label, tone: BadgeTone::Muted, mono: true }
                            if preamp_db.abs() >= 0.05 && !is_off {
                                button {
                                    r#type: "button",
                                    class: "h-[22px] px-2.5 rounded-full bg-beet-surface border border-beet-border-default text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                                    onclick: move |_| player.set_replay_gain_preamp_db(0.0),
                                    "{t.settings_audio_reset()}"
                                }
                            }
                        }
                    }
                    div { class: "flex items-center gap-3",
                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0", "-6 dB" }
                        input {
                            id: "replaygain-preamp-slider",
                            r#type: "range",
                            min: "{MIN_PREAMP_DB}",
                            max: "{MAX_PREAMP_DB}",
                            step: "0.5",
                            value: "{preamp_db}",
                            disabled: is_off,
                            aria_label: "{t.settings_audio_preamp_aria()}",
                            class: "flex-1 accent-beet-leaf-solid cursor-pointer disabled:cursor-not-allowed",
                            oninput: move |evt| {
                                if let Ok(val) = evt.value().parse::<f32>() {
                                    player.set_replay_gain_preamp_db(val);
                                }
                            },
                        }
                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0", "+6 dB" }
                    }
                }
            }
        }
    }
}

/// Endless Playback preferences panel under Settings > General & Playback.
#[component]
fn EndlessPlaybackPanel() -> Element {
    let t = ui::use_i18n();
    let mut settings = use_settings();
    let current = settings.get().unwrap_or_default();

    let mut enabled_sig = use_signal(|| current.endless_enabled);
    let mut feel_sig = use_signal(|| EndlessFeel::from_str_lossy(&current.endless_feel));
    let mut batch_sig = use_signal(|| current.endless_batch_size.clamp(1, 20));
    let mut trigger_sig = use_signal(|| current.endless_trigger_remaining.clamp(1, 10));
    let mut include_disc_sig = use_signal(|| current.endless_include_discovery);
    let mut saving = use_signal(|| false);
    let mut feedback = use_signal(|| None::<(bool, String)>);
    let mut req_gen = use_signal(|| 0u64);
    let mut last_synced = use_signal(|| {
        (
            current.endless_enabled,
            current.endless_feel.clone(),
            current.endless_batch_size,
            current.endless_trigger_remaining,
            current.endless_include_discovery,
        )
    });

    use_effect(move || {
        if let Some(s) = settings.get() {
            let next_tuple = (
                s.endless_enabled,
                s.endless_feel.clone(),
                s.endless_batch_size,
                s.endless_trigger_remaining,
                s.endless_include_discovery,
            );
            if *last_synced.peek() != next_tuple {
                last_synced.set(next_tuple);
                enabled_sig.set(s.endless_enabled);
                feel_sig.set(EndlessFeel::from_str_lossy(&s.endless_feel));
                batch_sig.set(s.endless_batch_size.clamp(1, 20));
                trigger_sig.set(s.endless_trigger_remaining.clamp(1, 10));
                include_disc_sig.set(s.endless_include_discovery);
            }
        }
    });

    let persist = use_callback(move |update: UpdateUserSettings| {
        let gen = req_gen.peek().wrapping_add(1);
        req_gen.set(gen);
        saving.set(true);
        feedback.set(None);
        spawn(async move {
            let res = settings.update(update).await;
            if *req_gen.peek() != gen {
                return;
            }
            match res {
                Ok(saved) => {
                    last_synced.set((
                        saved.endless_enabled,
                        saved.endless_feel.clone(),
                        saved.endless_batch_size,
                        saved.endless_trigger_remaining,
                        saved.endless_include_discovery,
                    ));
                    enabled_sig.set(saved.endless_enabled);
                    feel_sig.set(EndlessFeel::from_str_lossy(&saved.endless_feel));
                    batch_sig.set(saved.endless_batch_size.clamp(1, 20));
                    trigger_sig.set(saved.endless_trigger_remaining.clamp(1, 10));
                    include_disc_sig.set(saved.endless_include_discovery);
                    feedback.set(Some((true, t.settings_saved().to_string())));
                }
                Err(err) => {
                    if let Some(s) = settings.get() {
                        enabled_sig.set(s.endless_enabled);
                        feel_sig.set(EndlessFeel::from_str_lossy(&s.endless_feel));
                        batch_sig.set(s.endless_batch_size.clamp(1, 20));
                        trigger_sig.set(s.endless_trigger_remaining.clamp(1, 10));
                        include_disc_sig.set(s.endless_include_discovery);
                    }
                    feedback.set(Some((false, friendly_error(&err))));
                }
            }
            saving.set(false);
        });
    });

    let enabled = enabled_sig();
    let feel = feel_sig();
    let batch_size = batch_sig();
    let trigger_remaining = trigger_sig();
    let include_discovery = include_disc_sig();
    let feel_desc = match feel {
        EndlessFeel::Tight => t.settings_endless_feel_desc_tight(),
        EndlessFeel::Balanced => t.settings_endless_feel_desc_balanced(),
        EndlessFeel::Adventurous => t.settings_endless_feel_desc_adventurous(),
    };

    let error_banner = feedback()
        .and_then(|(ok, msg)| (!ok).then_some(msg));

    let header_status = if saving() {
        rsx! { SettingBadge { label: t.settings_endless_saving(), tone: BadgeTone::Muted } }
    } else if error_banner.is_some() {
        rsx! { SettingBadge { label: t.settings_endless_error(), tone: BadgeTone::Crimson, dot: true } }
    } else if feedback().is_some() {
        rsx! { SettingBadge { label: t.settings_saved(), tone: BadgeTone::Leaf, dot: true } }
    } else {
        rsx! { SettingBadge { label: t.settings_endless_synced(), tone: BadgeTone::Leaf } }
    };

    let dim_cls = if enabled { "" } else { "opacity-55" };

    rsx! {
        SettingsSection {
            title: t.settings_endless_section(),
            header_right: Some(header_status),
            if let Some(err_msg) = error_banner {
                div {
                    role: "alert",
                    class: "px-4 py-3 bg-beet-crimson-surface border border-beet-crimson-solid/35 rounded-[8px] text-beet-crimson-text text-[13px] leading-[1.4]",
                    "{err_msg}"
                }
            }
            SettingList {
                // Master toggle
                SettingRow {
                    div { class: "min-w-0 flex-1 space-y-1",
                        div { class: "flex items-center gap-2",
                            IconSparkles { size: 15, class: "text-beet-leaf-text shrink-0".to_string() }
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_endless_continuation_label()}"
                            }
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                            "{t.settings_endless_continuation_description()}"
                        }
                    }
                    Toggle {
                        on: enabled,
                        on_class: "bg-beet-leaf-solid",
                        aria_label: t.settings_endless_section(),
                        onclick: move |_| {
                            let next = !enabled;
                            enabled_sig.set(next);
                            persist.call(UpdateUserSettings {
                                endless_enabled: Some(next),
                                ..Default::default()
                            });
                        },
                    }
                }

                // Feel segmented control
                SettingRow {
                    stack: true,
                    class: dim_cls.to_string(),
                    div { class: "flex flex-col xl:flex-row xl:items-center justify-between gap-3 xl:gap-5",
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_endless_feel_label()}"
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{feel_desc}"
                            }
                        }
                        SegmentedControl {
                            aria_label: t.player_endless_feel_aria(),
                            value: feel.as_str().to_string(),
                            full_width_mobile: true,
                            options: EndlessFeel::ALL
                                .into_iter()
                                .map(|o| SegmentOption::new(o.as_str(), endless_feel_label(o, t)))
                                .collect(),
                            on_change: move |val: String| {
                                let opt = EndlessFeel::from_str_lossy(&val);
                                if feel_sig() != opt {
                                    feel_sig.set(opt);
                                    persist.call(UpdateUserSettings {
                                        endless_feel: Some(opt.as_str().to_string()),
                                        ..Default::default()
                                    });
                                }
                            },
                        }
                    }
                }

                // Batch size & refill trigger (hairline-split 2-column row at xl+, stacked below xl)
                div { class: "grid grid-cols-1 xl:grid-cols-2 divide-y xl:divide-y-0 xl:divide-x divide-beet-border-subtle {dim_cls}",
                    div { class: "px-4 sm:px-5 py-4 flex items-center justify-between gap-4",
                        div { class: "min-w-0 space-y-0.5",
                            p { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_endless_batch_size()}" }
                            p { class: "text-[12px] text-beet-text-tertiary", "{t.settings_endless_batch_size_hint()}" }
                        }
                        NumberStepper {
                            aria_label: t.settings_endless_batch_size_aria(),
                            value: batch_size,
                            min: 1,
                            max: 20,
                            on_change: move |next: i64| {
                                batch_sig.set(next);
                                persist.call(UpdateUserSettings {
                                    endless_batch_size: Some(next),
                                    ..Default::default()
                                });
                            },
                        }
                    }
                    div { class: "px-4 sm:px-5 py-4 flex items-center justify-between gap-4",
                        div { class: "min-w-0 space-y-0.5",
                            p { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_endless_refill_trigger()}" }
                            p { class: "text-[12px] text-beet-text-tertiary", "{t.settings_endless_refill_trigger_hint()}" }
                        }
                        NumberStepper {
                            aria_label: t.settings_endless_refill_trigger_aria(),
                            value: trigger_remaining,
                            min: 1,
                            max: 10,
                            on_change: move |next: i64| {
                                trigger_sig.set(next);
                                persist.call(UpdateUserSettings {
                                    endless_trigger_remaining: Some(next),
                                    ..Default::default()
                                });
                            },
                        }
                    }
                }

                // Include unreviewed Discovery picks
                SettingRow {
                    class: dim_cls.to_string(),
                    div { class: "min-w-0 flex-1 space-y-1",
                        p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                            "{t.settings_endless_include_discovery_label()}"
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                            "{t.settings_endless_include_discovery_description()}"
                        }
                    }
                    Toggle {
                        on: include_discovery,
                        on_class: "bg-beet-leaf-solid",
                        aria_label: t.settings_endless_include_discovery_aria(),
                        onclick: move |_| {
                            let next = !include_discovery;
                            include_disc_sig.set(next);
                            persist.call(UpdateUserSettings {
                                endless_include_discovery: Some(next),
                                ..Default::default()
                            });
                        },
                    }
                }
            }
        }
    }
}

fn sonic_state_badge(state: SonicIndexerState, t: ui::Translator) -> (&'static str, BadgeTone) {
    match state {
        SonicIndexerState::Idle => (t.settings_sonic_state_idle(), BadgeTone::Leaf),
        SonicIndexerState::Indexing => (t.settings_sonic_state_indexing(), BadgeTone::Accent),
        SonicIndexerState::Yielding => (t.settings_sonic_state_yielding(), BadgeTone::Gold),
        SonicIndexerState::Paused => (t.settings_sonic_state_paused(), BadgeTone::Muted),
        SonicIndexerState::Disabled => (t.settings_status_off(), BadgeTone::Muted),
        SonicIndexerState::Unavailable => (t.settings_sonic_state_unavailable(), BadgeTone::Muted),
    }
}

/// Audio Analysis status & admin controls panel under Settings > System & Health.
#[component]
fn AudioAnalysisPanel() -> Element {
    let t = ui::use_i18n();
    let auth = crate::auth::use_auth();
    let is_admin = auth.is_admin();

    let mut status_sig = use_signal(|| None::<SonicIndexStatus>);
    let mut load_error = use_signal(|| None::<String>);
    let mut control_busy = use_signal(|| false);
    let mut control_error = use_signal(|| None::<String>);
    let mut poll_tick = use_signal(|| 0u64);

    use_effect(move || {
        let _ = poll_tick();
        spawn(async move {
            match auth.call(api::get_sonic_status()).await {
                Ok(status) => {
                    load_error.set(None);
                    status_sig.set(Some(status));
                }
                Err(err) => {
                    load_error.set(Some(friendly_error(&err)));
                }
            }
        });
    });

    use_effect(move || {
        let active = status_sig
            .read()
            .as_ref()
            .is_some_and(|s| matches!(s.state, SonicIndexerState::Indexing | SonicIndexerState::Yielding));
        if !active {
            return;
        }
        let current_tick = *poll_tick.peek();
        spawn(async move {
            ui::sleep_ms(3000).await;
            if *poll_tick.peek() == current_tick {
                poll_tick.set(current_tick.wrapping_add(1));
            }
        });
    });

    let send_control = use_callback(move |action: SonicControlAction| {
        if control_busy() {
            return;
        }
        control_busy.set(true);
        control_error.set(None);
        spawn(async move {
            match auth.call(api::control_sonic_indexer(action)).await {
                Ok(updated) => {
                    status_sig.set(Some(updated));
                }
                Err(err) => {
                    control_error.set(Some(friendly_error(&err)));
                }
            }
            control_busy.set(false);
        });
    });

    let status_opt = status_sig();

    rsx! {
        SettingsSection {
            title: t.settings_sonic_title(),
            header_right: Some(rsx! {
                button {
                    r#type: "button",
                    aria_label: "{t.settings_sonic_refresh_aria()}",
                    class: "inline-flex items-center gap-1.5 h-8 min-h-[32px] px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors",
                    onclick: move |_| {
                        let next = poll_tick.peek().wrapping_add(1);
                        poll_tick.set(next);
                    },
                    IconRefreshCw { size: 12 }
                    span { "{t.settings_common_refresh()}" }
                }
            }),
            SettingList {
                if let Some(err) = load_error() {
                    SettingRow {
                        p { class: "text-[13px] text-beet-crimson-text", "{err}" }
                    }
                } else if let Some(status) = status_opt {
                    if !status.available {
                        SettingRow { stack: true,
                            div { class: "flex items-center gap-2 flex-wrap",
                                p { class: "text-[14px] font-medium text-beet-text-primary",
                                    if status.state == SonicIndexerState::Disabled {
                                        "{t.settings_sonic_disabled_title()}"
                                    } else {
                                        "{t.settings_sonic_unavailable_title()}"
                                    }
                                }
                                SettingBadge { label: sonic_state_badge(status.state, t).0, tone: BadgeTone::Muted, mono: true }
                            }
                            p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45]",
                                if status.state == SonicIndexerState::Disabled {
                                    "{t.settings_sonic_disabled_desc()}"
                                } else {
                                    "{t.settings_sonic_unavailable_desc()}"
                                }
                            }
                        }
                    } else {
                        {
                            let (pill_label, pill_tone) = sonic_state_badge(status.state, t);
                            let pct: u64 = status
                                .analyzed_tracks
                                .saturating_mul(100)
                                .checked_div(status.total_tracks)
                                .unwrap_or(0)
                                .min(100);
                            let is_paused = status.paused || status.state == SonicIndexerState::Paused;
                            rsx! {
                                SettingRow { stack: true,
                                    div { class: "flex flex-wrap items-center justify-between gap-2",
                                        div { class: "flex flex-wrap items-center gap-2",
                                            SettingBadge { label: pill_label, tone: pill_tone, dot: true }
                                            if status.state == SonicIndexerState::Yielding {
                                                if let Some(ref reason) = status.yield_reason {
                                                    span { class: "text-[12px] text-beet-text-secondary", "({reason})" }
                                                }
                                            }
                                        }
                                    }
                                    if is_paused {
                                        p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45]",
                                            if is_admin {
                                                "{t.settings_sonic_paused_admin()}"
                                            } else {
                                                "{t.settings_sonic_paused_user()}"
                                            }
                                        }
                                    }

                                    div { class: "space-y-2",
                                        div { class: "flex flex-wrap items-center justify-between gap-2 text-[12.5px]",
                                            span { class: "tabular-nums-mono font-medium text-beet-text-primary",
                                                "{t.settings_sonic_progress(status.analyzed_tracks, status.total_tracks, pct)}"
                                            }
                                            div { class: "flex items-center gap-3 tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                if status.pending_tracks > 0 {
                                                    span { "{t.settings_sonic_pending(status.pending_tracks)}" }
                                                }
                                                if status.failed_tracks > 0 {
                                                    span { class: "text-beet-crimson-text", "{t.settings_folder_admin_stat_failed(status.failed_tracks)}" }
                                                }
                                            }
                                        }
                                        div { class: "w-full h-1.5 rounded-full bg-beet-sunken overflow-hidden",
                                            div {
                                                class: "h-full rounded-full bg-beet-leaf-solid transition-all duration-300",
                                                style: "width: {pct}%;",
                                            }
                                        }
                                    }

                                    if let Some(ref err) = status.last_error {
                                        if is_admin {
                                            p { class: "text-[12.5px] text-beet-crimson-text", "{t.settings_sonic_last_error(err)}" }
                                        } else {
                                            p { class: "text-[12.5px] text-beet-text-secondary",
                                                "{t.settings_sonic_error_user_notice()}"
                                            }
                                        }
                                    }
                                    if let Some(ref err) = control_error() {
                                        p { class: "text-[12.5px] text-beet-crimson-text", "{err}" }
                                    }
                                }

                                if is_admin {
                                    SettingRow { stack: true,
                                        div { class: "flex flex-wrap items-center justify-between gap-3",
                                            div { class: "flex flex-wrap items-center gap-2",
                                                button {
                                                    r#type: "button",
                                                    disabled: control_busy(),
                                                    class: "inline-flex items-center justify-center h-10 min-h-[40px] px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 cursor-pointer transition-colors",
                                                    onclick: move |_| {
                                                        send_control.call(if is_paused {
                                                            SonicControlAction::Resume
                                                        } else {
                                                            SonicControlAction::Pause
                                                        });
                                                    },
                                                    if is_paused { "{t.settings_sonic_resume()}" } else { "{t.settings_sonic_pause()}" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    disabled: control_busy(),
                                                    class: "inline-flex items-center justify-center h-10 min-h-[40px] px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 cursor-pointer transition-colors",
                                                    onclick: move |_| send_control.call(SonicControlAction::Rescan),
                                                    "{t.settings_sonic_rescan_btn()}"
                                                }
                                            }

                                            div { class: "flex flex-wrap items-center gap-x-3 gap-y-2",
                                                span { class: "text-[12.5px] font-medium text-beet-text-secondary whitespace-nowrap", "{t.settings_sonic_workers_label()}" }
                                                SegmentedControl {
                                                    aria_label: t.settings_sonic_workers_aria(),
                                                    value: status.workers.to_string(),
                                                    disabled: control_busy(),
                                                    options: (1u8..=4u8)
                                                        .map(|w| SegmentOption::new(w.to_string(), w.to_string()))
                                                        .collect(),
                                                    on_change: move |val: String| {
                                                        if let Ok(w) = val.parse::<u8>() {
                                                            if status.workers != w {
                                                                send_control.call(SonicControlAction::SetWorkers { workers: w });
                                                            }
                                                        }
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    SettingRow {
                        div { class: "flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                            IconLoader { size: 14, class: "animate-spin motion-reduce:animate-none".to_string() }
                            span { "{t.settings_sonic_checking_status()}" }
                        }
                    }
                }
            }
        }
    }
}

/// Storage & mount diagnostics panel under Settings > System & Health (admin-only).
#[component]
fn StorageHealthPanel() -> Element {
    let health = use_system_health();
    let storage = health.get().storage;
    rsx! {
        StorageHealthCard { storage }
    }
}

#[cfg(test)]
fn severity_pill(level: HealthLevel) -> (&'static str, BadgeTone) {
    severity_pill_in(level, ui::Translator(ui::Locale::En))
}

fn severity_pill_in(level: HealthLevel, t: ui::Translator) -> (&'static str, BadgeTone) {
    match level {
        HealthLevel::Broken => (t.settings_status_broken(), BadgeTone::Crimson),
        HealthLevel::Degraded => (t.settings_status_warning(), BadgeTone::Gold),
        HealthLevel::Ready => (t.settings_status_ready(), BadgeTone::Leaf),
        HealthLevel::Checking => (t.settings_status_checking(), BadgeTone::Muted),
    }
}

#[component]
pub(crate) fn StorageHealthCard(storage: StorageHealth) -> Element {
    let t = ui::use_i18n();
    let auto_open = matches!(storage.level, HealthLevel::Degraded | HealthLevel::Broken);
    let mut open = use_signal(|| auto_open);
    let mut last_auto_open = use_signal(|| auto_open);

    use_effect(use_reactive(&auto_open, move |is_auto_open| {
        if is_auto_open != *last_auto_open.peek() {
            last_auto_open.set(is_auto_open);
            if is_auto_open {
                open.set(true);
            }
        }
    }));

    let (summary, summary_tone) = match storage.level {
        HealthLevel::Checking => (t.settings_status_checking_dots(), BadgeTone::Muted),
        HealthLevel::Ready => (t.settings_storage_healthy(), BadgeTone::Leaf),
        HealthLevel::Degraded => (t.settings_storage_warnings(), BadgeTone::Gold),
        HealthLevel::Broken => (t.settings_storage_error(), BadgeTone::Crimson),
    };
    let has_details = !storage.issues.is_empty() || !storage.facts.is_empty();

    rsx! {
        SettingsSection {
            title: t.settings_storage_title(),
            header_right: Some(rsx! {
                SettingBadge { label: summary, tone: summary_tone, dot: true }
            }),
            SettingList {
                SettingRow { stack: true,
                    div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-3",
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium text-beet-text-primary",
                                "{t.settings_storage_volumes_title()}"
                            }
                            p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45] max-w-[60ch]",
                                "{t.settings_storage_volumes_desc()}"
                            }
                        }
                        if has_details {
                            button {
                                r#type: "button",
                                class: "inline-flex items-center justify-center h-9 min-h-[36px] px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12.5px] font-medium text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer shrink-0 self-start sm:self-center",
                                aria_expanded: if open() { "true" } else { "false" },
                                onclick: move |_| open.toggle(),
                                if open() { "{t.settings_common_hide_details()}" } else { "{t.settings_common_show_details()}" }
                            }
                        }
                    }

                    if has_details && open() {
                        div { class: "pt-3 border-t border-beet-border-subtle space-y-3",
                            if !storage.issues.is_empty() {
                                ul { class: "space-y-2.5",
                                    for issue in storage.issues.iter() {
                                        {
                                            let (sev_label, sev_tone) = severity_pill_in(issue.severity, t);
                                            rsx! {
                                                li { class: "space-y-1",
                                                    div { class: "flex items-center gap-2 flex-wrap",
                                                        SettingBadge { label: sev_label, tone: sev_tone }
                                                        span { class: "text-[13px] font-medium leading-[1.4] text-beet-text-primary", "{issue.title}" }
                                                    }
                                                    if !issue.detail.is_empty() {
                                                        p { class: "text-[12.5px] text-beet-text-secondary whitespace-pre-wrap break-words leading-[1.45]",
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
                                dl { class: "grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-[12px] tabular-nums-mono",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_open_on_general() {
        assert_eq!(SettingsTab::default(), SettingsTab::General);
        assert_eq!(resolve_settings_tab(None, false), SettingsTab::General);
        assert_eq!(resolve_settings_tab(Some("users"), false), SettingsTab::General);
        assert_eq!(resolve_settings_tab(Some("users"), true), SettingsTab::Users);
        assert_eq!(resolve_settings_tab(Some("library"), false), SettingsTab::Library);
    }

    #[test]
    fn settings_tabs_support_arrow_home_end_keys() {
        assert_eq!(
            SettingsTab::Library.navigate(&Key::ArrowRight, true),
            Some(SettingsTab::Discovery)
        );
        assert_eq!(
            SettingsTab::System.navigate(&Key::ArrowRight, true),
            Some(SettingsTab::General)
        );
        assert_eq!(
            SettingsTab::General.navigate(&Key::ArrowLeft, true),
            Some(SettingsTab::System)
        );
        assert_eq!(
            SettingsTab::Account.navigate(&Key::ArrowDown, false),
            Some(SettingsTab::System)
        );
        assert_eq!(
            SettingsTab::Users.navigate(&Key::Home, true),
            Some(SettingsTab::General)
        );
        assert_eq!(
            SettingsTab::Library.navigate(&Key::End, true),
            Some(SettingsTab::System)
        );
        assert_eq!(SettingsTab::Library.navigate(&Key::Enter, true), None);
    }

    #[test]
    fn severity_pills_use_title_case_labels() {
        assert_eq!(severity_pill(HealthLevel::Broken).0, "Broken");
        assert_eq!(severity_pill(HealthLevel::Degraded).0, "Warning");
        assert_eq!(severity_pill(HealthLevel::Ready).0, "Ready");
        assert_eq!(severity_pill(HealthLevel::Checking).0, "Checking");
    }
}
