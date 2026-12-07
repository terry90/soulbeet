use std::rc::Rc;

use api::auth::SsoLinkResult;
use dioxus::prelude::*;
use shared::replaygain::{
    sanitize_preamp_db, ReplayGainMode, MAX_PREAMP_DB, MIN_PREAMP_DB,
};
use shared::system::{HealthLevel, StorageHealth};
use ui::settings::{
    AccountPanel, AppConfigManager, ConnectedAppsPanel, ConnectionStatusPanel, DeletionChecksPanel,
    FolderAdminPanel, FolderManager, RemoteAccessPanel, SecurityStatusPanel, UserManager,
};
use ui::{use_player, use_system_health, IconLibrary, IconSlidersHorizontal};

use crate::views::{set_web_oled_mode, OledMode};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub(crate) enum SettingsTab {
    #[default]
    Library,
    Users,
    Config,
}

impl SettingsTab {
    const ALL: [Self; 3] = [Self::Library, Self::Users, Self::Config];

    fn id(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Users => "users",
            Self::Config => "config",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Users => "Users",
            Self::Config => "Config",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Library => 0,
            Self::Users => 1,
            Self::Config => 2,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Library => Self::Users,
            Self::Users => Self::Config,
            Self::Config => Self::Library,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Library => Self::Config,
            Self::Users => Self::Library,
            Self::Config => Self::Users,
        }
    }

    fn navigate(self, key: &Key) -> Option<Self> {
        match key {
            Key::ArrowRight => Some(self.next()),
            Key::ArrowLeft => Some(self.prev()),
            Key::Home => Some(Self::Library),
            Key::End => Some(Self::Config),
            _ => None,
        }
    }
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
    let SettingsTabRequest(mut requested_tab) = use_context();
    let SsoLinkNotice(sso_notice) = use_context();
    let mut active_tab = use_signal(|| requested_tab.peek().unwrap_or_default());
    let mut tab_elements = use_hook(|| CopyValue::new([None::<Rc<MountedData>>, None, None]));
    let auth = crate::auth::use_auth();
    let mut studio = crate::web_player::use_studio();
    let nav = use_navigator();

    use_effect(move || {
        if let Some(tab) = requested_tab() {
            if *active_tab.peek() != tab {
                active_tab.set(tab);
            }
            requested_tab.set(None);
        }
    });

    let active = active_tab();
    let tab_id = active.id();

    rsx! {
        div { class: "w-full max-w-4xl mx-auto space-y-6 text-beet-text-primary",
            header { class: "space-y-4",
                div { class: "space-y-1",
                    h1 { class: "text-[24px] font-bold tracking-[-0.02em] leading-[1.2] text-beet-text-primary",
                        "Settings"
                    }
                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                        "Manage library folders, accounts, download backends, and server connections."
                    }
                }

                // WAI-ARIA Segmented Studio tab strip
                div {
                    role: "tablist",
                    aria_label: "Settings sections",
                    class: "w-full sm:w-auto flex sm:inline-flex items-center gap-1 p-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle overflow-x-auto no-scrollbar",
                    for tab in SettingsTab::ALL {
                        TabButton {
                            key: "{tab.id()}",
                            tab,
                            active: active == tab,
                            onclick: move |_| active_tab.set(tab),
                            onmounted: move |evt: MountedEvent| {
                                tab_elements.write()[tab.index()] = Some(evt.data());
                            },
                            onkeydown: move |evt: KeyboardEvent| {
                                if let Some(next_tab) = tab.navigate(&evt.key()) {
                                    evt.prevent_default();
                                    active_tab.set(next_tab);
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

            // Active tab panel
            div {
                id: "settings-panel-{tab_id}",
                role: "tabpanel",
                tabindex: "0",
                aria_labelledby: "settings-tab-{tab_id}",
                class: "space-y-6 md:space-y-8",
                match active {
                    SettingsTab::Library => rsx! {
                        FolderManager {
                            on_import_started: move |_| {
                                nav.push(crate::Route::ActivityPage {});
                            },
                            on_discovery_settings_changed: move |_| {
                                studio.refresh_playlists();
                                studio.refresh_contextual_mixes();
                            },
                        }
                        DeletionChecksPanel {}
                        if auth.is_admin() {
                            FolderAdminPanel {}
                        }
                    },
                    SettingsTab::Users => rsx! {
                        AccountPanel { sso_notice }
                        ConnectedAppsPanel {}
                        if auth.is_admin() {
                            UserManager {}
                        }
                    },
                    SettingsTab::Config => rsx! {
                        AppearancePanel {}
                        PlaybackAudioPanel {}
                        if auth.is_admin() {
                            AppConfigManager {}
                            SecurityStatusPanel {}
                            RemoteAccessPanel {}
                        }
                        ConnectionStatusPanel {}
                        StorageHealthPanel {}
                    },
                }
            }
        }
    }
}

#[component]
fn TabButton(
    tab: SettingsTab,
    active: bool,
    onclick: EventHandler<MouseEvent>,
    onkeydown: EventHandler<KeyboardEvent>,
    onmounted: EventHandler<MountedEvent>,
) -> Element {
    let tab_id = tab.id();
    let state_class = if active {
        "bg-beet-surface-high text-beet-text-primary border-beet-border-default"
    } else {
        "text-beet-text-secondary border-transparent hover:text-beet-text-primary hover:bg-beet-surface/60"
    };

    rsx! {
        button {
            id: "settings-tab-{tab_id}",
            r#type: "button",
            role: "tab",
            tabindex: if active { "0" } else { "-1" },
            aria_selected: if active { "true" } else { "false" },
            aria_controls: active.then(|| format!("settings-panel-{tab_id}")),
            class: "flex-1 sm:flex-initial inline-flex items-center justify-center gap-2 min-h-[36px] py-1.5 px-3 rounded-[8px] border text-[13px] font-medium transition-colors cursor-pointer shrink-0 {state_class}",
            onclick: move |e| onclick.call(e),
            onkeydown: move |e| onkeydown.call(e),
            onmounted: move |e| onmounted.call(e),
            match tab {
                SettingsTab::Library => rsx! { IconLibrary { size: 15 } },
                SettingsTab::Users => rsx! { IconUsers { size: 15 } },
                SettingsTab::Config => rsx! { IconSlidersHorizontal { size: 15 } },
            }
            span { "{tab.label()}" }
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

/// Appearance & Display settings panel (True-Black OLED mode, persisted in localStorage).
#[component]
fn AppearancePanel() -> Element {
    let OledMode(oled_mode) = use_context();
    let enabled = oled_mode();

    rsx! {
        section {
            aria_label: "Appearance & Display",
            class: "bg-beet-surface-low border border-beet-border-subtle p-4 md:p-6 rounded-[12px]",
            h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] mb-4 text-beet-text-primary font-display",
                "Appearance & Display"
            }
            div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle flex flex-wrap items-center justify-between gap-3",
                div { class: "min-w-0",
                    p { class: "text-[14px] font-medium text-beet-text-primary",
                        "True-Black OLED Mode"
                    }
                    p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                        "Switches the deep midnight-violet canvas to #000000."
                    }
                }
                button {
                    r#type: "button",
                    aria_pressed: if enabled { "true" } else { "false" },
                    class: if enabled {
                        "min-h-[36px] h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer transition-colors"
                    } else {
                        "min-h-[36px] h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest text-[12px] font-medium cursor-pointer transition-colors"
                    },
                    onclick: move |_| set_web_oled_mode(oled_mode, !enabled),
                    if enabled { "OLED On" } else { "Midnight Default" }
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

/// Playback & Loudness settings panel (ReplayGain mode + Preamp dB, persisted in localStorage).
#[component]
fn PlaybackAudioPanel() -> Element {
    let player = use_player();
    let mode = player.replay_gain_mode();
    let preamp_db = sanitize_preamp_db(player.replay_gain_preamp_db());
    let is_off = mode == ReplayGainMode::Off;
    let preamp_label = format_preamp_db(preamp_db);

    rsx! {
        section {
            aria_label: "Audio & Loudness",
            class: "bg-beet-surface-low border border-beet-border-subtle p-4 md:p-6 rounded-[12px]",
            h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] mb-4 text-beet-text-primary font-display",
                "Audio & Loudness"
            }
            div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle space-y-4",
                div { class: "flex flex-wrap items-start justify-between gap-3",
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "Volume Normalization (ReplayGain)"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                            "{mode.description()}"
                        }
                    }
                    div {
                        role: "radiogroup",
                        aria_label: "ReplayGain mode",
                        class: "inline-flex items-center gap-1 p-1 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                        for option in ReplayGainMode::ALL {
                            {
                                let selected = mode == option;
                                let btn_class = if selected {
                                    "bg-beet-leaf-solid text-beet-leaf-ink font-semibold border-transparent"
                                } else {
                                    "text-beet-text-secondary border-transparent hover:text-beet-text-primary hover:bg-beet-surface-high"
                                };
                                rsx! {
                                    button {
                                        key: "{option.as_str()}",
                                        r#type: "button",
                                        role: "radio",
                                        aria_checked: if selected { "true" } else { "false" },
                                        class: "min-h-[32px] px-3 py-1 rounded-[8px] border text-[12px] transition-colors cursor-pointer {btn_class}",
                                        onclick: move |_| player.set_replay_gain_mode(option),
                                        "{option.label()}"
                                    }
                                }
                            }
                        }
                    }
                }

                div {
                    class: if is_off {
                        "pt-3 border-t border-beet-border-subtle space-y-2 opacity-50"
                    } else {
                        "pt-3 border-t border-beet-border-subtle space-y-2"
                    },
                    div { class: "flex items-center justify-between gap-3",
                        label {
                            r#for: "replaygain-preamp-slider",
                            class: "text-[13px] font-medium text-beet-text-primary",
                            "Preamp Gain"
                        }
                        div { class: "flex items-center gap-2",
                            span { class: "tabular-nums-mono text-[12px] font-medium text-beet-text-secondary",
                                "{preamp_label}"
                            }
                            if preamp_db.abs() >= 0.05 && !is_off {
                                button {
                                    r#type: "button",
                                    class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[11px] text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                                    onclick: move |_| player.set_replay_gain_preamp_db(0.0),
                                    "Reset"
                                }
                            }
                        }
                    }
                    input {
                        id: "replaygain-preamp-slider",
                        r#type: "range",
                        min: "{MIN_PREAMP_DB}",
                        max: "{MAX_PREAMP_DB}",
                        step: "0.5",
                        value: "{preamp_db}",
                        disabled: is_off,
                        aria_label: "ReplayGain preamp in decibels",
                        class: "w-full accent-beet-leaf-solid cursor-pointer disabled:cursor-not-allowed",
                        oninput: move |evt| {
                            if let Ok(val) = evt.value().parse::<f32>() {
                                player.set_replay_gain_preamp_db(val);
                            }
                        },
                    }
                    div { class: "flex items-center justify-between text-[11px] tabular-nums-mono text-beet-text-tertiary",
                        span { "-6 dB" }
                        span { "0 dB" }
                        span { "+6 dB" }
                    }
                }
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

fn severity_pill(level: HealthLevel) -> (&'static str, &'static str) {
    match level {
        HealthLevel::Broken => (
            "Broken",
            "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
        ),
        HealthLevel::Degraded => (
            "Warning",
            "bg-beet-gold-surface border-beet-gold/30 text-beet-gold",
        ),
        HealthLevel::Ready => (
            "Ready",
            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
        ),
        HealthLevel::Checking => (
            "Checking",
            "bg-beet-surface border-beet-border-default text-beet-text-tertiary",
        ),
    }
}

#[component]
pub(crate) fn StorageHealthCard(storage: StorageHealth) -> Element {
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

    let (dot_class, summary) = match storage.level {
        HealthLevel::Checking => (
            "bg-beet-text-tertiary animate-pulse motion-reduce:animate-none",
            "Checking...",
        ),
        HealthLevel::Ready => ("bg-beet-leaf-solid", "Healthy"),
        HealthLevel::Degraded => ("bg-beet-gold", "Warnings detected"),
        HealthLevel::Broken => ("bg-beet-crimson-text", "Storage error"),
    };
    let has_details = !storage.issues.is_empty() || !storage.facts.is_empty();

    rsx! {
        section {
            aria_label: "Storage & Mount Health",
            class: "bg-beet-surface-low border border-beet-border-subtle p-4 md:p-6 rounded-[12px]",
            h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] mb-4 text-beet-text-primary font-display",
                "Storage & Mount Health"
            }
            div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                h3 { class: "text-[15px] font-semibold leading-[1.35] text-beet-text-primary mb-2",
                    "Data & Downloads Volumes"
                }
                div { class: "flex items-center gap-2 mb-2",
                    span { class: "w-2 h-2 rounded-full shrink-0 {dot_class}" }
                    span { class: "text-[13px] font-medium text-beet-text-primary", "{summary}" }
                }
                p { class: "text-[13px] text-beet-text-secondary leading-[1.4]",
                    "Checks that /data sits on local disk for SQLite safety, DOWNLOAD_PATH is readable and writable, and slskd shares the same physical downloads mount."
                }
                if has_details {
                    div { class: "mt-3",
                        button {
                            r#type: "button",
                            class: "inline-flex items-center justify-center min-h-[36px] py-1.5 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer",
                            aria_expanded: if open() { "true" } else { "false" },
                            onclick: move |_| open.toggle(),
                            if open() { "Hide details" } else { "Show details" }
                        }
                        if open() {
                            div { class: "mt-3 p-3 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle space-y-3",
                                if !storage.issues.is_empty() {
                                    ul { class: "space-y-2",
                                        for issue in storage.issues.iter() {
                                            {
                                                let (sev_label, sev_class) = severity_pill(issue.severity);
                                                rsx! {
                                                    li {
                                                        div { class: "flex items-center gap-2 flex-wrap",
                                                            span { class: "inline-flex items-center rounded-full border px-2 py-0.5 text-[11px] font-semibold leading-none shrink-0 {sev_class}",
                                                                "{sev_label}"
                                                            }
                                                            span { class: "text-[13px] leading-[1.4] text-beet-text-primary", "{issue.title}" }
                                                        }
                                                        if !issue.detail.is_empty() {
                                                            p { class: "text-[13px] text-beet-text-secondary mt-1 whitespace-pre-wrap break-words leading-[1.4]",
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
                                    dl { class: "grid grid-cols-[auto_1fr] gap-x-3 gap-y-2 text-[12px] tabular-nums-mono",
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

    #[test]
    fn settings_tabs_support_arrow_home_end_keys() {
        assert_eq!(
            SettingsTab::Library.navigate(&Key::ArrowRight),
            Some(SettingsTab::Users)
        );
        assert_eq!(
            SettingsTab::Config.navigate(&Key::ArrowRight),
            Some(SettingsTab::Library)
        );
        assert_eq!(
            SettingsTab::Library.navigate(&Key::ArrowLeft),
            Some(SettingsTab::Config)
        );
        assert_eq!(
            SettingsTab::Users.navigate(&Key::Home),
            Some(SettingsTab::Library)
        );
        assert_eq!(
            SettingsTab::Library.navigate(&Key::End),
            Some(SettingsTab::Config)
        );
        assert_eq!(SettingsTab::Library.navigate(&Key::Enter), None);
    }

    #[test]
    fn severity_pills_use_title_case_labels() {
        assert_eq!(severity_pill(HealthLevel::Broken).0, "Broken");
        assert_eq!(severity_pill(HealthLevel::Degraded).0, "Warning");
        assert_eq!(severity_pill(HealthLevel::Ready).0, "Ready");
        assert_eq!(severity_pill(HealthLevel::Checking).0, "Checking");
    }
}
