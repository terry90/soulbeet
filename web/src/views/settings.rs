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
    AccountPanel, AppConfigManager, ConnectedAppsPanel, ConnectionStatusPanel, DeletionChecksPanel,
    FolderAdminPanel, FolderManager, RemoteAccessPanel, SecurityStatusPanel, UserManager,
};
use ui::{
    friendly_error, use_player, use_settings, use_system_health, IconLibrary, IconLoader,
    IconRefreshCw, IconSlidersHorizontal, IconSparkles,
};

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
                                let mut s = studio;
                                spawn(async move {
                                    if let Ok(progress) = auth.call(api::get_discovery_progress()).await {
                                        if *s.discovery_progress.peek() != progress {
                                            s.discovery_progress.set(progress);
                                        }
                                    }
                                });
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
                        EndlessPlaybackPanel {}
                        if auth.is_admin() {
                            AppConfigManager {}
                            SecurityStatusPanel {}
                            RemoteAccessPanel {}
                        }
                        ConnectionStatusPanel {}
                        SonicAnalysisPanel {}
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
                                        class: "min-h-[32px] px-3 py-1 rounded-[8px] border text-[12px] whitespace-nowrap transition-colors cursor-pointer {btn_class}",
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

/// Endless Playback preferences panel under Settings > Config.
#[component]
fn EndlessPlaybackPanel() -> Element {
    let mut settings = use_settings();
    let current = settings.get().unwrap_or_default();

    let mut enabled_sig = use_signal(|| current.endless_enabled);
    let mut feel_sig = use_signal(|| EndlessFeel::from_str_lossy(&current.endless_feel));
    let mut batch_sig = use_signal(|| current.endless_batch_size.clamp(1, 20));
    let mut trigger_sig = use_signal(|| current.endless_trigger_remaining.clamp(1, 10));
    let mut include_disc_sig = use_signal(|| current.endless_include_discovery);
    let mut saving = use_signal(|| false);
    let mut feedback = use_signal(|| None::<(bool, String)>);
    let mut last_synced = use_signal(|| {
        (
            current.endless_enabled,
            current.endless_feel.clone(),
            current.endless_batch_size,
            current.endless_trigger_remaining,
            current.endless_include_discovery,
        )
    });

    // Keep local optimistic signals synced when server settings load or change externally.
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
        saving.set(true);
        feedback.set(None);
        spawn(async move {
            match settings.update(update).await {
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
                    feedback.set(Some((true, "Saved".to_string())));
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
        EndlessFeel::Tight => {
            "Stays close to the active track's sonic texture, tempo, and mood."
        }
        EndlessFeel::Balanced => {
            "Blends similar sonic neighbors with gradual artist and genre drift."
        }
        EndlessFeel::Adventurous => {
            "Branches wider across related artists, tags, and deeper library cuts."
        }
    };

    rsx! {
        section {
            aria_label: "Endless Playback",
            class: "bg-beet-surface-low border border-beet-border-subtle p-4 md:p-6 rounded-[12px]",
            div { class: "flex flex-wrap items-center justify-between gap-2 mb-4",
                div { class: "flex items-center gap-2",
                    IconSparkles { size: 17, class: "text-beet-leaf-text".to_string() }
                    h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary font-display",
                        "Endless Playback"
                    }
                }
                if saving() {
                    span { class: "inline-flex items-center gap-1.5 text-[12px] text-beet-text-tertiary",
                        IconLoader { size: 13, class: "animate-spin motion-reduce:animate-none".to_string() }
                        "Saving..."
                    }
                } else if let Some((ok, msg)) = feedback() {
                    span {
                        class: if ok {
                            "text-[12px] font-medium text-beet-leaf-text"
                        } else {
                            "text-[12px] font-medium text-beet-crimson-text"
                        },
                        "{msg}"
                    }
                }
            }

            div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle space-y-4",
                // Master toggle
                div { class: "flex flex-wrap items-center justify-between gap-3",
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "Endless Queue Continuation"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                            "Automatically queues matching library tracks when your Up Next queue runs low."
                        }
                    }
                    button {
                        r#type: "button",
                        role: "switch",
                        aria_checked: if enabled { "true" } else { "false" },
                        aria_label: "Endless Playback",
                        class: if enabled {
                            "min-h-[36px] h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer transition-colors"
                        } else {
                            "min-h-[36px] h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest text-[12px] font-medium cursor-pointer transition-colors"
                        },
                        onclick: move |_| {
                            let next = !enabled;
                            enabled_sig.set(next);
                            persist.call(UpdateUserSettings {
                                endless_enabled: Some(next),
                                ..Default::default()
                            });
                        },
                        if enabled { "On" } else { "Off" }
                    }
                }

                // Feel segmented control
                div {
                    class: if enabled {
                        "pt-3 border-t border-beet-border-subtle flex flex-wrap items-start justify-between gap-3"
                    } else {
                        "pt-3 border-t border-beet-border-subtle flex flex-wrap items-start justify-between gap-3 opacity-55"
                    },
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "Endless Feel"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                            "{feel_desc}"
                        }
                    }
                    div {
                        role: "radiogroup",
                        aria_label: "Endless feel",
                        class: "inline-flex items-center gap-1 p-1 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                        for option in EndlessFeel::ALL {
                            {
                                let selected = feel == option;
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
                                        class: "min-h-[32px] px-3 py-1 rounded-[8px] border text-[12px] whitespace-nowrap transition-colors cursor-pointer {btn_class}",
                                        onclick: move |_| {
                                            if feel_sig() != option {
                                                feel_sig.set(option);
                                                persist.call(UpdateUserSettings {
                                                    endless_feel: Some(option.as_str().to_string()),
                                                    ..Default::default()
                                                });
                                            }
                                        },
                                        "{option.label()}"
                                    }
                                }
                            }
                        }
                    }
                }

                // Batch size & refill trigger
                div {
                    class: if enabled {
                        "pt-3 border-t border-beet-border-subtle grid grid-cols-1 sm:grid-cols-2 gap-4"
                    } else {
                        "pt-3 border-t border-beet-border-subtle grid grid-cols-1 sm:grid-cols-2 gap-4 opacity-55"
                    },
                    div { class: "flex items-center justify-between gap-3 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                        div { class: "min-w-0",
                            p { class: "text-[13px] font-medium text-beet-text-primary",
                                "Batch Size"
                            }
                            p { class: "text-[11px] text-beet-text-tertiary",
                                "Tracks appended per refill (1 to 20)"
                            }
                        }
                        div { class: "inline-flex items-center gap-1.5 shrink-0",
                            button {
                                r#type: "button",
                                aria_label: "Decrease Endless batch size",
                                disabled: batch_size <= 1,
                                class: "w-10 h-10 md:w-8 md:h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let next = (batch_size - 1).clamp(1, 20);
                                    batch_sig.set(next);
                                    persist.call(UpdateUserSettings {
                                        endless_batch_size: Some(next),
                                        ..Default::default()
                                    });
                                },
                                "-"
                            }
                            span { class: "w-7 text-center tabular-nums-mono text-[13px] font-semibold text-beet-text-primary",
                                "{batch_size}"
                            }
                            button {
                                r#type: "button",
                                aria_label: "Increase Endless batch size",
                                disabled: batch_size >= 20,
                                class: "w-10 h-10 md:w-8 md:h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let next = (batch_size + 1).clamp(1, 20);
                                    batch_sig.set(next);
                                    persist.call(UpdateUserSettings {
                                        endless_batch_size: Some(next),
                                        ..Default::default()
                                    });
                                },
                                "+"
                            }
                        }
                    }

                    div { class: "flex items-center justify-between gap-3 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                        div { class: "min-w-0",
                            p { class: "text-[13px] font-medium text-beet-text-primary",
                                "Refill Trigger"
                            }
                            p { class: "text-[11px] text-beet-text-tertiary",
                                "Fetch more when tracks left reach (1 to 10)"
                            }
                        }
                        div { class: "inline-flex items-center gap-1.5 shrink-0",
                            button {
                                r#type: "button",
                                aria_label: "Decrease Endless refill trigger",
                                disabled: trigger_remaining <= 1,
                                class: "w-10 h-10 md:w-8 md:h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let next = (trigger_remaining - 1).clamp(1, 10);
                                    trigger_sig.set(next);
                                    persist.call(UpdateUserSettings {
                                        endless_trigger_remaining: Some(next),
                                        ..Default::default()
                                    });
                                },
                                "-"
                            }
                            span { class: "w-7 text-center tabular-nums-mono text-[13px] font-semibold text-beet-text-primary",
                                "{trigger_remaining}"
                            }
                            button {
                                r#type: "button",
                                aria_label: "Increase Endless refill trigger",
                                disabled: trigger_remaining >= 10,
                                class: "w-10 h-10 md:w-8 md:h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let next = (trigger_remaining + 1).clamp(1, 10);
                                    trigger_sig.set(next);
                                    persist.call(UpdateUserSettings {
                                        endless_trigger_remaining: Some(next),
                                        ..Default::default()
                                    });
                                },
                                "+"
                            }
                        }
                    }
                }

                // Include staged Discovery tracks
                div {
                    class: if enabled {
                        "pt-3 border-t border-beet-border-subtle flex flex-wrap items-center justify-between gap-3"
                    } else {
                        "pt-3 border-t border-beet-border-subtle flex flex-wrap items-center justify-between gap-3 opacity-55"
                    },
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "Include Staged Discovery Tracks"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                            "Allow Endless to weave unreviewed Discovery staging tracks into your queue."
                        }
                    }
                    button {
                        r#type: "button",
                        role: "switch",
                        aria_checked: if include_discovery { "true" } else { "false" },
                        aria_label: "Include staged Discovery tracks",
                        class: if include_discovery {
                            "min-h-[36px] h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer transition-colors"
                        } else {
                            "min-h-[36px] h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest text-[12px] font-medium cursor-pointer transition-colors"
                        },
                        onclick: move |_| {
                            let next = !include_discovery;
                            include_disc_sig.set(next);
                            persist.call(UpdateUserSettings {
                                endless_include_discovery: Some(next),
                                ..Default::default()
                            });
                        },
                        if include_discovery { "Included" } else { "Library Only" }
                    }
                }
            }
        }
    }
}

fn sonic_state_pill(state: SonicIndexerState) -> (&'static str, &'static str) {
    match state {
        SonicIndexerState::Idle => (
            "Idle",
            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
        ),
        SonicIndexerState::Indexing => (
            "Indexing",
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
        ),
        SonicIndexerState::Yielding => (
            "Yielding",
            "bg-beet-gold-surface border-beet-gold/30 text-beet-gold",
        ),
        SonicIndexerState::Paused => (
            "Paused",
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
        ),
        SonicIndexerState::Unavailable => (
            "Unavailable",
            "bg-beet-surface-high border-beet-border-default text-beet-text-tertiary",
        ),
    }
}

/// Sonic Audio Analysis status & admin controls panel under Settings > Config.
#[component]
fn SonicAnalysisPanel() -> Element {
    let auth = crate::auth::use_auth();
    let is_admin = auth.is_admin();

    let mut status_sig = use_signal(|| None::<SonicIndexStatus>);
    let mut load_error = use_signal(|| None::<String>);
    let mut control_busy = use_signal(|| false);
    let mut control_error = use_signal(|| None::<String>);
    let mut poll_tick = use_signal(|| 0u64);

    // Fetch live status initially and whenever poll_tick increments.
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

    // Periodically refresh while the indexer is actively running or yielding.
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
        section {
            aria_label: "Sonic Audio Analysis",
            class: "bg-beet-surface-low border border-beet-border-subtle p-4 md:p-6 rounded-[12px]",
            div { class: "flex flex-wrap items-center justify-between gap-2 mb-4",
                h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary font-display",
                    "Sonic Audio Analysis"
                }
                button {
                    r#type: "button",
                    aria_label: "Refresh Sonic status",
                    class: "inline-flex items-center gap-1.5 min-h-[32px] px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors",
                    onclick: move |_| {
                        let next = poll_tick.peek().wrapping_add(1);
                        poll_tick.set(next);
                    },
                    IconRefreshCw { size: 12 }
                    span { "Refresh" }
                }
            }

            if let Some(err) = load_error() {
                div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-crimson-text/30 text-[13px] text-beet-crimson-text",
                    "{err}"
                }
            } else if let Some(status) = status_opt {
                if !status.available {
                    div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle space-y-1.5",
                        div { class: "flex items-center gap-2",
                            span { class: "px-2 py-0.5 rounded-full border text-[11px] font-semibold bg-beet-surface-high border-beet-border-default text-beet-text-tertiary",
                                "Optional (:full)"
                            }
                            p { class: "text-[14px] font-medium text-beet-text-primary",
                                "Sonic embeddings not enabled in this build"
                            }
                        }
                        p { class: "text-[12px] text-beet-text-secondary leading-[1.45]",
                            "Audio similarity indexing is included in the :full container image. Graph and metadata Endless recommendations remain active on all builds."
                        }
                    }
                } else {
                    {
                        let (pill_label, pill_cls) = sonic_state_pill(status.state);
                        let pct: u64 = status
                            .analyzed_tracks
                            .saturating_mul(100)
                            .checked_div(status.total_tracks)
                            .unwrap_or(0)
                            .min(100);
                        let model_display = if status.model_name.trim().is_empty() {
                            "discogs-effnet-bsdynamic-1".to_string()
                        } else {
                            status.model_name.clone()
                        };
                        let is_paused = status.paused || status.state == SonicIndexerState::Paused;
                        rsx! {
                            div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle space-y-4",
                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                    div { class: "flex flex-wrap items-center gap-2",
                                        span { class: "px-2.5 py-0.5 rounded-full border text-[11px] font-semibold {pill_cls}",
                                            "{pill_label}"
                                        }
                                        if status.state == SonicIndexerState::Yielding {
                                            if let Some(ref reason) = status.yield_reason {
                                                span { class: "text-[12px] text-beet-text-secondary",
                                                    "({reason})"
                                                }
                                            }
                                        }
                                    }
                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                        "Model: {model_display}"
                                    }
                                }

                                // Progress bar & counts
                                div { class: "space-y-1.5",
                                    div { class: "flex flex-wrap items-center justify-between gap-2 text-[12px]",
                                        span { class: "tabular-nums-mono font-medium text-beet-text-primary",
                                            "{status.analyzed_tracks} / {status.total_tracks} tracks analyzed ({pct}%)"
                                        }
                                        div { class: "flex items-center gap-3 tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                            if status.pending_tracks > 0 {
                                                span { "{status.pending_tracks} pending" }
                                            }
                                            if status.failed_tracks > 0 {
                                                span { class: "text-beet-crimson-text",
                                                    "{status.failed_tracks} failed"
                                                }
                                            }
                                        }
                                    }
                                    div { class: "w-full h-2 rounded-full bg-beet-surface-high overflow-hidden",
                                        div {
                                            class: "h-full rounded-full bg-beet-leaf-solid transition-all duration-300",
                                            style: "width: {pct}%;",
                                        }
                                    }
                                }

                                if let Some(ref err) = status.last_error {
                                    p { class: "text-[12px] text-beet-crimson-text",
                                        "Last error: {err}"
                                    }
                                }

                                if let Some(ref err) = control_error() {
                                    p { class: "text-[12px] text-beet-crimson-text",
                                        "{err}"
                                    }
                                }

                                if is_admin {
                                    div { class: "pt-3 border-t border-beet-border-subtle flex flex-wrap items-center justify-between gap-3",
                                        div { class: "flex flex-wrap items-center gap-2",
                                            button {
                                                r#type: "button",
                                                disabled: control_busy(),
                                                class: "inline-flex items-center justify-center min-h-[34px] px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-50 cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    send_control.call(if is_paused {
                                                        SonicControlAction::Resume
                                                    } else {
                                                        SonicControlAction::Pause
                                                    });
                                                },
                                                if is_paused { "Resume" } else { "Pause" }
                                            }
                                            button {
                                                r#type: "button",
                                                disabled: control_busy(),
                                                class: "inline-flex items-center justify-center min-h-[34px] px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-50 cursor-pointer transition-colors",
                                                onclick: move |_| send_control.call(SonicControlAction::Rescan),
                                                "Rescan Library"
                                            }
                                        }

                                        div { class: "flex items-center gap-2",
                                            span { class: "text-[12px] text-beet-text-secondary",
                                                "Workers"
                                            }
                                            div {
                                                role: "radiogroup",
                                                aria_label: "Sonic analysis workers",
                                                class: "inline-flex items-center gap-1 p-0.5 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle",
                                                for w in 1u8..=4u8 {
                                                    {
                                                        let selected = status.workers == w;
                                                        let cls = if selected {
                                                            "bg-beet-leaf-solid text-beet-leaf-ink font-semibold"
                                                        } else {
                                                            "text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high"
                                                        };
                                                        rsx! {
                                                            button {
                                                                key: "w-{w}",
                                                                r#type: "button",
                                                                role: "radio",
                                                                aria_checked: if selected { "true" } else { "false" },
                                                                disabled: control_busy(),
                                                                class: "min-w-[28px] h-7 px-2 rounded-[6px] tabular-nums-mono text-[12px] cursor-pointer disabled:opacity-50 transition-colors {cls}",
                                                                onclick: move |_| {
                                                                    if status.workers != w {
                                                                        send_control.call(SonicControlAction::SetWorkers { workers: w });
                                                                    }
                                                                },
                                                                "{w}"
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
                }
            } else {
                div { class: "p-4 rounded-[12px] bg-beet-surface border border-beet-border-subtle flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                    IconLoader { size: 14, class: "animate-spin motion-reduce:animate-none".to_string() }
                    span { "Checking Sonic status..." }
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
