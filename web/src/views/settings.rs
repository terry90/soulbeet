use api::auth::SsoLinkResult;
use api::UpdateUserSettings;
use dioxus::prelude::*;
use shared::endless::{EndlessFeel, SonicControlAction, SonicIndexStatus, SonicIndexerState};
use shared::replaygain::{sanitize_preamp_db, ReplayGainMode, MAX_PREAMP_DB, MIN_PREAMP_DB};
use shared::system::{HealthLevel, StorageHealth};
use ui::settings::{
    AccountPanel, AppConfigManager, BadgeTone, ConnectedAppsPanel, ConnectionStatusPanel,
    DeletionChecksPanel, DiscoverySettingsPanel, FolderAdminPanel, LibrarySettingsPanel,
    LinkDevicePanel, NavidromeAdminServicePanel, NumberStepper, RemoteAccessPanel,
    SecurityStatusPanel, SegmentOption, SegmentedControl, SettingBadge, SettingList, SettingRow,
    SettingsSection, UserManager,
};
use ui::{
    friendly_error, use_player, use_settings, use_system_health, IconDiscover, IconLibrary,
    IconLoader, IconLogOut, IconRefreshCw, IconSettings, IconSlidersHorizontal,
    SystemReadinessPanel, Toggle,
};

use crate::views::{set_web_oled_mode, OledMode};
use crate::web_player::clear_persisted_web_session;

mod audio;
mod navigation;
mod playback;

use navigation::{destination, focus_element, focus_in_the_middle, SettingsNavigation};
pub(crate) use navigation::{SettingsFocus, SettingsTab};
use playback::{use_playback_edits, AdvancedPanel, GeneralPlayback, SettingsFeedback};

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
        nav.replace(crate::Route::settings("account", None));
    });

    rsx! {}
}

pub(crate) fn focus_settings_group(key: SettingsFocus) {
    if key == SettingsFocus::OneStar {
        focus_in_the_middle(ui::settings::ONE_STAR_SWITCH_ID);
        return;
    }
    let id = match key {
        SettingsFocus::Mixes(Some(profile)) => format!("mix-{}", profile.name()),
        _ => key.id().to_owned(),
    };
    focus_element(format!("settings-focus-{id}"), true);
}

#[component]
pub fn SettingsPage(#[props(default)] query: crate::SettingsQuery) -> Element {
    let user_id = crate::auth::use_auth().user_id().unwrap_or_default();
    rsx! { SettingsWorkspace { key: "{user_id}", query } }
}

#[component]
fn SettingsWorkspace(query: crate::SettingsQuery) -> Element {
    let t = ui::use_i18n();
    let SsoLinkNotice(sso_notice) = use_context();
    let auth = crate::auth::use_auth();
    let is_admin = auth.is_admin();
    let mut studio = crate::web_player::use_studio();
    let nav = use_navigator();
    let settings = use_settings();
    let current = settings.get();
    let ready = current
        .as_ref()
        .is_some_and(|s| s.supports_settings_preconditions);
    let (active, focus) = destination(&query, is_admin);
    let tab_id = active.id();
    let needs_settings = matches!(
        active,
        SettingsTab::General
            | SettingsTab::Advanced
            | SettingsTab::Library
            | SettingsTab::Discovery
    );
    ui::settings::use_mix_drafts();
    use_playback_edits();

    // The Studio shell reuses the scroll pane across routes. Start each tab
    // at its heading. Opening or closing a group in the same tab keeps its place.
    #[cfg(feature = "web")]
    use_effect(use_reactive(&active, move |_| {
        if let Some(pane) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|doc| doc.query_selector("main").ok().flatten())
        {
            pane.set_scroll_top(0);
        }
    }));

    let target = focus.filter(|key| {
        current.is_some()
            || matches!(
                key,
                SettingsFocus::Status | SettingsFocus::Playback | SettingsFocus::Volume
            )
    });
    use_effect(use_reactive(&target, move |key| {
        if let Some(key) = key {
            focus_settings_group(key);
        }
    }));

    let discovery_changed = use_callback(move |()| {
        if !*studio.ws_connected.peek() {
            studio.refresh_playlists();
            studio.refresh_contextual_mixes();
        }
        spawn(async move {
            if let Ok(progress) = auth.call(api::get_discovery_progress()).await {
                if *studio.discovery_progress.peek() != progress {
                    studio.discovery_progress.set(progress);
                }
            }
        });
    });

    rsx! {
        div { class: "w-full max-w-5xl mx-auto space-y-6 text-beet-text-primary",
            h1 { class: "text-[24px] font-bold tracking-[-0.025em] leading-tight font-display lg:sr-only",
                "{t.settings_title()}"
            }
            div { class: "grid grid-cols-1 lg:grid-cols-[224px_minmax(0,1fr)] gap-5 lg:gap-8 items-start",
                SettingsNavigation { active, is_admin }
                div {
                    id: "settings-panel-{tab_id}",
                    role: "tabpanel",
                    tabindex: "0",
                    aria_label: "{active.label(t)}",
                    class: "min-w-0 max-w-[740px] space-y-6 [overflow-wrap:anywhere]",
                    if needs_settings && !ready {
                        if settings.is_loading() {
                            p { role: "status", class: "text-sm text-beet-text-secondary", "{t.settings_common_loading()}" }
                        } else if current.is_some() {
                            if focus != Some(SettingsFocus::History) && matches!(active, SettingsTab::General | SettingsTab::Advanced) {
                                p { role: "status", class: "text-sm text-beet-text-secondary", "{t.settings_history_unsupported()}" }
                            }
                        } else {
                            div { role: "alert", class: "flex flex-wrap items-center gap-x-4 text-[14px] text-beet-crimson-text",
                                "{t.settings_load_failed()}"
                                button {
                                    r#type: "button",
                                    class: "min-h-[44px] text-beet-leaf-text font-semibold cursor-pointer",
                                    onclick: move |_| settings.refresh_silently(),
                                    "{t.errors_retry()}"
                                }
                            }
                        }
                    }
                    match active {
                        SettingsTab::General => rsx! {
                            AppearancePanel { ready }
                            BrowserNotificationsPanel {}
                            GeneralPlayback {}
                            div { class: "sm:hidden", SessionSignOutPanel {} }
                        },
                        SettingsTab::Library if current.is_some() => rsx! {
                            LibrarySettingsPanel {
                                highlight_one_star: focus == Some(SettingsFocus::OneStar),
                                on_open_ratings: move |_| {
                                    nav.push(crate::Route::settings("advanced", Some("ratings")));
                                },
                                on_import_started: move |_| {
                                    nav.push(crate::Route::ActivityPage { tab: Some("imports".to_string()) });
                                },
                                on_open_upgrades: move |_| {
                                    nav.push(crate::Route::ActivityPage { tab: Some("upgrades".to_string()) });
                                },
                            }
                            DeletionChecksPanel {}
                        },
                        SettingsTab::Discovery if current.is_some() => rsx! {
                            DiscoverySettingsPanel {
                                selected_mix: match focus {
                                    Some(SettingsFocus::Mixes(Some(profile))) => Some(profile.name().to_owned()),
                                    _ => None,
                                },
                                on_open_mixes: move |profile: Option<String>| {
                                    let key = profile.map(|name| format!("mix-{name}"));
                                    nav.replace(crate::Route::settings("discovery", key.as_deref()));
                                    if let (None, Some(SettingsFocus::Mixes(Some(profile)))) = (key, focus) {
                                        focus_element(format!("settings-focus-mix-{}", profile.name()), false);
                                    }
                                },
                                on_open_library: move |_| {
                                    nav.push(crate::Route::settings("library", None));
                                },
                                on_open_history: move |_| {
                                    nav.push(crate::Route::settings("advanced", Some("history")));
                                },
                                on_discovery_settings_changed: discovery_changed,
                                on_open_discover: move |_| {
                                    nav.push(crate::Route::DiscoverPage { panel: None });
                                },
                            }
                        },
                        SettingsTab::Account => rsx! {
                            AccountPanel { sso_notice }
                            LinkDevicePanel {}
                            ConnectedAppsPanel {}
                            ServiceStatus { is_admin }
                            if !is_admin {
                                AudioAnalysisPanel {}
                            }
                            SessionSignOutPanel {}
                        },
                        SettingsTab::Advanced => rsx! { AdvancedPanel { focus } },
                        SettingsTab::Users if is_admin => rsx! {
                            UserManager {}
                            FolderAdminPanel {}
                        },
                        SettingsTab::Connections if is_admin => rsx! {
                            AppConfigManager {}
                            NavidromeAdminServicePanel {}
                        },
                        SettingsTab::System if is_admin => rsx! {
                            ServiceStatus { is_admin }
                            AudioAnalysisPanel {}
                            ConnectionStatusPanel {}
                            StorageHealthPanel {}
                            SecurityStatusPanel {}
                            RemoteAccessPanel {}
                        },
                        _ => rsx! {},
                    }
                }
            }
        }
    }
}

#[component]
fn ServiceStatus(is_admin: bool) -> Element {
    let nav = use_navigator();
    let t = ui::use_i18n();
    rsx! {
        div {
            id: "settings-focus-status",
            tabindex: "-1",
            role: "region",
            aria_label: "{t.care_readiness_title()}",
            class: "scroll-mt-5",
            SystemReadinessPanel {
                is_admin,
                on_navigate_route: move |path: String| {
                    if let Ok(target) = path.parse::<crate::Route>() {
                        nav.push(target);
                    }
                },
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
) -> Element {
    let t = ui::use_i18n();
    let tab_id = tab.id();
    let state_cls = if active {
        "bg-beet-surface text-beet-text-primary border-beet-border-default font-semibold"
    } else {
        "bg-transparent text-beet-text-secondary border-transparent hover:text-beet-text-primary hover:bg-beet-surface-low font-medium"
    };
    let icon_cls = if active {
        "text-beet-leaf-text"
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
            class: "inline-flex items-center w-full min-w-0 gap-2.5 min-h-[44px] px-3 py-2 rounded-[10px] border text-[14px] text-left leading-snug transition-colors cursor-pointer {state_cls}",
            onclick: move |e| onclick.call(e),
            onkeydown: move |e| onkeydown.call(e),
            span { class: "inline-flex items-center justify-center shrink-0 {icon_cls}",
                TabIcon { tab, active }
            }
            span { class: "min-w-0 [overflow-wrap:anywhere]", "{tab.label(t)}" }
        }
    }
}

#[component]
fn TabIcon(tab: SettingsTab, active: bool) -> Element {
    match tab {
        SettingsTab::General => rsx! { IconSlidersHorizontal { size: 15 } },
        SettingsTab::Library => rsx! { IconLibrary { size: 15, active } },
        SettingsTab::Discovery => rsx! { IconDiscover { size: 15, active } },
        SettingsTab::Account => rsx! {
            svg { width: "15", height: "15", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.75", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                path { d: "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2" }
                circle { cx: "12", cy: "7", r: "4" }
            }
        },
        SettingsTab::Advanced => rsx! { IconSettings { size: 15 } },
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

#[component]
fn AppearancePanel(ready: bool) -> Element {
    let t = ui::use_i18n();
    let OledMode(oled_mode) = use_context();
    let edits = use_context::<playback::PlaybackEdits>();
    rsx! {
        SettingsSection {
            title: t.settings_appearance_section(),
            SettingList {
                allow_popover: true,
                if ready {
                    SettingRow { stack: true,
                        ui::LanguageSelector {
                            id: "web-settings-language",
                            disabled: (edits.saving)().is_some(),
                            on_select: move |choice: Option<ui::Locale>| {
                                if !choice.is_some_and(|locale| locale.is_pseudo()) {
                                    edits.save.call(UpdateUserSettings {
                                        locale: Some(choice.map(|loc| loc.bcp47()).unwrap_or("auto").to_string()),
                                        ..Default::default()
                                    });
                                }
                            },
                        }
                        SettingsFeedback { area: playback::EditArea::Language }
                    }
                }
                SettingRow { stack: true,
                    div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-3 sm:gap-5",
                        p { class: "text-[14px] font-medium", "{t.settings_appearance_theme()}" }
                        SegmentedControl {
                            aria_label: t.settings_appearance_theme(),
                            value: (if oled_mode() { "black" } else { "midnight" }).to_owned(),
                            options: vec![
                                SegmentOption::new("midnight", t.settings_appearance_midnight_default()),
                                SegmentOption::new("black", t.settings_appearance_oled_on()),
                            ],
                            full_width_mobile: true,
                            on_change: move |val| set_web_oled_mode(oled_mode, val == "black"),
                        }
                    }
                }
            }
        }
    }
}

#[cfg(feature = "web")]
#[derive(Clone)]
struct BrowserAlerts {
    user_id: String,
    key: String,
    endpoint: Option<String>,
    state: crate::push_bridge::AlertState,
}

#[cfg(feature = "web")]
async fn resolve_verified_push_status(auth: ui::Auth) -> Option<BrowserAlerts> {
    use crate::push_bridge as push;
    let user_id = auth.peek_user_id()?;
    let key = auth
        .call(api::get_vapid_public_key())
        .await
        .ok()
        .map(|reply| reply.public_key)
        .filter(|key| !key.trim().is_empty());
    let status = push::get_status(key.as_deref()).await?;
    let mut owned = None;
    if let Some(endpoint) = status.endpoint.as_ref().filter(|_| status.subscribed) {
        owned = auth
            .call(api::check_push_subscription(
                endpoint.clone(),
                Some(user_id.clone()),
            ))
            .await
            .ok();
        if owned == Some(false) && auth.peek_user_id().as_ref() == Some(&user_id) {
            // A previous account's endpoint must not receive alerts on this browser.
            let _ = push::unsubscribe(Some(endpoint)).await;
        }
    }
    let state = status.alert_state(owned, push::alerts_opted_out(&user_id));
    if (key.is_none() && state.editable()) || auth.peek_user_id().as_ref() != Some(&user_id) {
        return None;
    }
    Some(BrowserAlerts {
        user_id,
        key: key.unwrap_or_default(),
        endpoint: status.endpoint,
        state,
    })
}

#[cfg(feature = "web")]
async fn change_browser_alerts(
    auth: ui::Auth,
    t: ui::Translator,
    current: BrowserAlerts,
    subscribe: Option<impl std::future::Future<Output = crate::push_bridge::PushSubscribeResult>>,
) -> Result<(), String> {
    use crate::push_bridge::{self as push, PushSubscribeResult};

    let push_error = |error| match error {
        ServerFnError::ServerError {
            code: api::FORBIDDEN_CODE,
            ..
        } => t.errors_permission_denied().to_owned(),
        _ => friendly_error(&error),
    };
    if let Some(subscribe) = subscribe {
        match subscribe.await {
            PushSubscribeResult::Subscribed {
                endpoint,
                p256dh,
                auth: key,
                user_agent,
            } => {
                if auth.peek_user_id().as_ref() != Some(&current.user_id) {
                    return Ok(());
                }
                auth.call(api::subscribe_push(
                    "web".to_string(),
                    endpoint,
                    p256dh,
                    key,
                    user_agent,
                    Some(current.user_id.clone()),
                ))
                .await
                .map_err(push_error)?;
                push::save_alert_opt_out(&current.user_id, false);
            }
            PushSubscribeResult::Failed(code) => {
                let message = match code.as_str() {
                    "insecure_context" => t.settings_notifications_status_https(),
                    "ios_install_required" => t.settings_notifications_status_ios(),
                    "unsupported" => t.settings_notifications_status_unsupported(),
                    "denied" => t.settings_notifications_status_denied_short(),
                    _ => t.settings_notifications_permission_not_granted(),
                };
                return Err(message.to_owned());
            }
        }
    } else {
        if let Some(endpoint) = current.endpoint {
            auth.call(api::unsubscribe_push(
                endpoint.clone(),
                Some(current.user_id.clone()),
            ))
            .await
            .map_err(push_error)?;
            if auth.peek_user_id().as_ref() == Some(&current.user_id) {
                let _ = push::unsubscribe(Some(&endpoint)).await;
            }
        }
        if !push::save_alert_opt_out(&current.user_id, true) {
            return Err(t.settings_notifications_save_failed().to_owned());
        }
    }
    Ok(())
}

#[component]
fn BrowserNotificationsPanel() -> Element {
    use crate::push_bridge::AlertState;

    let t = ui::use_i18n();
    #[cfg(feature = "web")]
    let auth = crate::auth::use_auth();
    #[cfg(feature = "web")]
    let mut status = use_resource(move || resolve_verified_push_status(auth));
    #[cfg(feature = "web")]
    let mut saving = use_signal(|| false);
    #[cfg(feature = "web")]
    let mut notice = use_signal(|| None::<String>);

    #[cfg(feature = "web")]
    let (state, busy, error) = (
        if status.state().cloned() == UseResourceState::Ready {
            status
                .read()
                .as_ref()
                .and_then(Option::as_ref)
                .map_or(AlertState::Unverified, |view| view.state)
        } else {
            AlertState::Checking
        },
        saving(),
        notice(),
    );
    #[cfg(not(feature = "web"))]
    let (state, busy, error) = (AlertState::Checking, false, None::<String>);

    let subtitle = match state {
        AlertState::Checking => t.settings_notifications_status_checking(),
        AlertState::Unverified => t.settings_notifications_status_failed(),
        AlertState::Insecure => t.settings_notifications_status_https(),
        AlertState::Install => t.settings_notifications_status_ios(),
        AlertState::Unsupported => t.settings_notifications_status_unsupported(),
        AlertState::Blocked => t.settings_notifications_status_denied(),
        AlertState::KeyChanged => t.settings_notifications_status_refreshed(),
        AlertState::AwaitingPermission => t.settings_notifications_status_pending(),
        AlertState::Active | AlertState::Off => t.settings_notifications_status_ready(),
    };

    let change = use_callback(move |_enabled: bool| {
        #[cfg(feature = "web")]
        {
            if !state.editable()
                || *saving.peek()
                || status.state().cloned() != UseResourceState::Ready
            {
                return;
            }
            let Some(mut view) = status.peek().clone().flatten() else {
                return;
            };
            if auth.peek_user_id().as_ref() != Some(&view.user_id) || view.state != state {
                return;
            }
            notice.set(None);
            if !_enabled && view.endpoint.is_none() {
                if crate::push_bridge::save_alert_opt_out(&view.user_id, true) {
                    view.state = AlertState::Off;
                    status.set(Some(Some(view)));
                } else {
                    notice.set(Some(t.settings_notifications_save_failed().to_owned()));
                }
                return;
            }
            saving.set(true);
            // The browser permission request must run synchronously in the click.
            let subscribe = _enabled.then(|| crate::push_bridge::subscribe(&view.key));
            spawn(async move {
                let result = change_browser_alerts(auth, t, view, subscribe).await;
                notice.set(result.err());
                status.restart();
                saving.set(false);
            });
        }
    });

    rsx! {
        SettingsSection {
            title: t.settings_notifications_section(),
            SettingList {
                SettingRow { stack: true,
                    div { class: "flex items-start justify-between gap-3",
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-snug text-beet-text-primary",
                                "{t.settings_notifications_shared_title()}"
                            }
                            p {
                                id: "shared-alert-status",
                                role: "status",
                                class: "text-[13px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{subtitle}"
                            }
                            if let Some(message) = error {
                                p { role: "alert", class: "text-[13px] text-beet-crimson-text", "{message}" }
                            }
                            if state == AlertState::AwaitingPermission {
                                button {
                                    r#type: "button",
                                    disabled: busy,
                                    class: "min-h-[44px] text-[13px] font-semibold text-beet-leaf-text cursor-pointer disabled:opacity-50",
                                    onclick: move |_| change.call(true),
                                    "{t.settings_notifications_allow()}"
                                }
                            } else if matches!(state, AlertState::Blocked | AlertState::Unverified) {
                                button {
                                    r#type: "button",
                                    disabled: busy,
                                    class: "min-h-[44px] text-[13px] font-semibold text-beet-leaf-text cursor-pointer disabled:opacity-50",
                                    onclick: move |_| {
                                        #[cfg(feature = "web")]
                                        {
                                            notice.set(None);
                                            status.restart();
                                        }
                                    },
                                    "{t.errors_retry()}"
                                }
                            }
                        }
                        if state == AlertState::Checking || busy {
                            div { class: "w-11 h-11 flex items-center justify-center shrink-0",
                                IconLoader { size: 16, class: "text-beet-accent-text animate-spin motion-reduce:animate-none".to_string() }
                            }
                        } else if state != AlertState::Unverified {
                            Toggle {
                                on: state.requested(),
                                on_class: "bg-beet-leaf-solid",
                                aria_label: t.settings_notifications_shared_aria(),
                                aria_describedby: "shared-alert-status",
                                disabled: !state.editable(),
                                onclick: move |_| change.call(!state.requested()),
                            }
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
    let studio = crate::web_player::use_studio();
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
                        class: "min-h-[44px] px-4 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-solid/35 hover:border-beet-crimson-solid/60 text-beet-crimson-text text-[13px] font-semibold transition-colors inline-flex items-center justify-center gap-2 cursor-pointer disabled:opacity-50 shrink-0",
                        onclick: move |_| {
                            if *busy.peek() {
                                return;
                            }
                            busy.set(true);
                            error.set(None);
                            spawn(async move {
                                studio.ratings.take_back_all();
                                studio.undo.flush().await;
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

/// Analysis status in Account for listeners and System for admins.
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
        let active = status_sig.read().as_ref().is_some_and(|s| {
            matches!(
                s.state,
                SonicIndexerState::Indexing | SonicIndexerState::Yielding
            )
        });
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
                    class: "inline-flex items-center gap-2 min-h-[44px] px-3 rounded-lg bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors",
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

/// Storage and mount diagnostics under Settings > System (admin-only).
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
    use navigation::resolve_settings_tab;

    #[test]
    fn settings_open_on_general() {
        assert_eq!(SettingsTab::default(), SettingsTab::General);
        assert_eq!(resolve_settings_tab(None, false), SettingsTab::General);
        assert_eq!(
            resolve_settings_tab(Some("users"), false),
            SettingsTab::General
        );
        assert_eq!(
            resolve_settings_tab(Some("users"), true),
            SettingsTab::Users
        );
        assert_eq!(
            resolve_settings_tab(Some("library"), false),
            SettingsTab::Library
        );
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
            Some(SettingsTab::Advanced)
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
