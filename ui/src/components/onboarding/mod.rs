//! Empty-library onboarding workbench, warming-up ribbon, and dismissed strip.

use dioxus::prelude::*;
use shared::library_import::LibraryImportMode;

use crate::auth::Auth;
use crate::{
    use_i18n, IconActivity, IconAlertTriangle, IconArrowRight, IconCheck, IconCopy, IconDisc3,
    IconFolder, IconFolderInput, IconListMusic, IconSearch, IconShieldAlert, IconShieldCheck,
    IconSlidersHorizontal, IconSparkles, Translator,
};

const PRIMARY_BTN_CLASS: &str = "inline-flex items-center justify-center gap-2 min-h-[44px] sm:min-h-[40px] max-w-full px-4 py-2 rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 active:scale-[0.98] motion-reduce:active:scale-100 transition-[filter,transform] duration-150 cursor-pointer shrink-0";
const SECONDARY_BTN_CLASS: &str = "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[38px] max-w-full px-3.5 py-1.5 rounded-[10px] bg-beet-surface border border-beet-border-default text-beet-text-primary text-[12.5px] font-medium hover:bg-beet-surface-high hover:border-beet-border-strong transition-colors duration-150 cursor-pointer shrink-0";
const GHOST_BTN_CLASS: &str = "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] max-w-full px-3 py-1.5 rounded-[8px] border border-transparent text-beet-text-tertiary text-[12.5px] font-medium hover:text-beet-text-primary hover:bg-beet-surface-high hover:border-beet-border-subtle transition-colors duration-150 cursor-pointer shrink-0";

const COPY_FEEDBACK_MS: u32 = 1800;

/// Navidrome connection state presented on the onboarding Playlist stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavidromeOnboardingState {
    #[default]
    Connected,
    Unconfigured,
    NotLinked,
    Offline,
}

/// Active starting path inside [`EmptyLibraryWorkbench`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingTab {
    Playlist,
    Disk,
    Mcp,
}

impl OnboardingTab {
    pub fn next(self) -> Self {
        match self {
            Self::Playlist => Self::Disk,
            Self::Disk => Self::Mcp,
            Self::Mcp => Self::Playlist,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Playlist => Self::Mcp,
            Self::Disk => Self::Playlist,
            Self::Mcp => Self::Disk,
        }
    }

    fn tab_id(self) -> &'static str {
        match self {
            Self::Playlist => "onboarding-tab-playlist",
            Self::Disk => "onboarding-tab-disk",
            Self::Mcp => "onboarding-tab-mcp",
        }
    }

    fn panel_id(self) -> &'static str {
        match self {
            Self::Playlist => "onboarding-panel-playlist",
            Self::Disk => "onboarding-panel-disk",
            Self::Mcp => "onboarding-panel-mcp",
        }
    }

    fn title_id(self) -> &'static str {
        match self {
            Self::Playlist => "onboarding-tab-playlist-title",
            Self::Disk => "onboarding-tab-disk-title",
            Self::Mcp => "onboarding-tab-mcp-title",
        }
    }

    fn desc_id(self) -> &'static str {
        match self {
            Self::Playlist => "onboarding-tab-playlist-desc",
            Self::Disk => "onboarding-tab-disk-desc",
            Self::Mcp => "onboarding-tab-mcp-desc",
        }
    }
}

/// Supported MCP client instruction presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpClient {
    Claude,
    ChatGpt,
    Cursor,
}

impl McpClient {
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::ChatGpt => "ChatGPT",
            Self::Cursor => "Cursor",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::ChatGpt => "chatgpt",
            Self::Cursor => "cursor",
        }
    }

    fn tab_id(self) -> &'static str {
        match self {
            Self::Claude => "onboarding-mcp-client-claude",
            Self::ChatGpt => "onboarding-mcp-client-chatgpt",
            Self::Cursor => "onboarding-mcp-client-cursor",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Claude => Self::ChatGpt,
            Self::ChatGpt => Self::Cursor,
            Self::Cursor => Self::Claude,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Claude => Self::Cursor,
            Self::ChatGpt => Self::Claude,
            Self::Cursor => Self::ChatGpt,
        }
    }

    fn instruction(self, t: Translator) -> &'static str {
        match self {
            Self::Claude => t.home_onboarding_mcp_client_claude(),
            Self::ChatGpt => t.home_onboarding_mcp_client_chatgpt(),
            Self::Cursor => t.home_onboarding_mcp_client_cursor(),
        }
    }
}

/// Starter prompt theme presets for the MCP prompt studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpVibe {
    Midnight,
    TripHop,
    Folk,
    Personal,
}

impl McpVibe {
    fn as_key(self) -> &'static str {
        match self {
            Self::Midnight => "midnight",
            Self::TripHop => "triphop",
            Self::Folk => "folk",
            Self::Personal => "personal",
        }
    }

    fn chip_label(self, t: Translator) -> &'static str {
        match self {
            Self::Midnight => t.home_onboarding_mcp_vibe_midnight(),
            Self::TripHop => t.home_onboarding_mcp_vibe_triphop(),
            Self::Folk => t.home_onboarding_mcp_vibe_folk(),
            Self::Personal => t.home_onboarding_mcp_vibe_personal(),
        }
    }

    fn prompt(self, t: Translator) -> &'static str {
        match self {
            Self::Midnight => t.home_onboarding_mcp_prompt_midnight(),
            Self::TripHop => t.home_onboarding_mcp_prompt_triphop(),
            Self::Folk => t.home_onboarding_mcp_prompt_folk(),
            Self::Personal => t.home_onboarding_mcp_prompt_personal(),
        }
    }
}

/// Payload emitted when launching the disk library import flow from onboarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskImportRequest {
    pub mode: LibraryImportMode,
    pub source_path: Option<String>,
}

/// Builds the full `/mcp` endpoint URL from the detected origin, or falls back when empty.
pub fn format_mcp_url(origin: &str, fallback: &str) -> String {
    let trimmed = origin.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        format!("{trimmed}/mcp")
    }
}

/// Returns true when the page origin uses plain `http://` (empty origin returns false for SSR).
pub fn is_non_https_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.to_ascii_lowercase().starts_with("http://")
}

/// Normalizes a pasted playlist URL; whitespace-only input returns `None`.
pub fn normalize_playlist_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Normalizes an external folder path; whitespace-only input returns `None`.
pub fn normalize_external_folder_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Enforces `TagAndOrganize` whenever importing from an external folder outside the personal library.
pub fn effective_disk_mode(
    chosen: LibraryImportMode,
    using_external_folder: bool,
) -> LibraryImportMode {
    if using_external_folder {
        LibraryImportMode::TagAndOrganize
    } else {
        chosen
    }
}

fn disk_mode_radio_id(mode: LibraryImportMode) -> &'static str {
    match mode {
        LibraryImportMode::TagAndOrganize => "onboarding-disk-mode-organize",
        LibraryImportMode::TagInPlace => "onboarding-disk-mode-inplace",
        LibraryImportMode::RegisterAsIs => "onboarding-disk-mode-asis",
        LibraryImportMode::EnrichInPlace => "onboarding-disk-mode-enrich",
    }
}

/// Steps between enabled disk import modes for radiogroup arrow-key navigation.
pub fn step_disk_mode(
    current: LibraryImportMode,
    forward: bool,
    using_external_folder: bool,
) -> LibraryImportMode {
    if using_external_folder {
        return LibraryImportMode::TagAndOrganize;
    }
    const ORDER: [LibraryImportMode; 3] = [
        LibraryImportMode::TagAndOrganize,
        LibraryImportMode::TagInPlace,
        LibraryImportMode::RegisterAsIs,
    ];
    let idx = ORDER.iter().position(|&m| m == current).unwrap_or(0);
    let next_idx = if forward {
        (idx + 1) % ORDER.len()
    } else {
        (idx + ORDER.len() - 1) % ORDER.len()
    };
    ORDER[next_idx]
}

/// Reads `window.location.origin` client-side only so SSR and hydration stay identical.
fn use_browser_origin() -> Signal<String> {
    let origin = use_signal(String::new);
    use_effect(move || {
        #[cfg(target_arch = "wasm32")]
        if let Some(found) = web_sys::window().and_then(|w| w.location().origin().ok()) {
            let mut origin = origin;
            origin.set(found);
        }
    });
    origin
}

/// Copies text using the async Clipboard API on secure origins and a synchronous
/// hidden-textarea `execCommand('copy')` fallback on plain `http://` LAN homelabs.
async fn copy_text_to_clipboard(text: &str) -> bool {
    let Ok(js_val) = serde_json::to_string(text) else {
        return false;
    };
    let script = format!(
        r#"
        (async () => {{
            let ok = false;
            try {{
                const val = {js_val};
                if (window.isSecureContext && navigator.clipboard && typeof navigator.clipboard.writeText === "function") {{
                    try {{
                        await navigator.clipboard.writeText(val);
                        ok = true;
                    }} catch (_err) {{
                        ok = false;
                    }}
                }}
                if (!ok) {{
                    const prev = document.activeElement;
                    const ta = document.createElement("textarea");
                    try {{
                        ta.value = val;
                        ta.setAttribute("readonly", "");
                        ta.style.position = "fixed";
                        ta.style.left = "-9999px";
                        ta.style.top = "0";
                        ta.style.opacity = "0";
                        document.body.appendChild(ta);
                        ta.focus();
                        ta.select();
                        ta.setSelectionRange(0, val.length);
                        ok = !!document.execCommand("copy");
                    }} catch (_err) {{
                        ok = false;
                    }} finally {{
                        ta.remove();
                        if (prev && typeof prev.focus === "function") {{
                            prev.focus();
                        }}
                    }}
                }}
            }} catch (_err) {{
                ok = false;
            }} finally {{
                dioxus.send(ok);
            }}
        }})();
        "#
    );
    let mut eval = dioxus::document::eval(&script);
    eval.recv::<bool>().await.unwrap_or(false)
}

fn focus_element_by_id(id: &str) {
    if let Ok(id_js) = serde_json::to_string(id) {
        let _ = dioxus::document::eval(&format!(
            "const el = document.getElementById({id_js}); if (el) el.focus();"
        ));
    }
}

#[component]
fn StudioVinylMark(
    #[props(default = 30)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 36 36",
            fill: "none",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "18", cy: "18", r: "15.5", stroke: "currentColor", stroke_width: "1.5", opacity: "0.9" }
            circle { cx: "18", cy: "18", r: "11.5", stroke: "currentColor", stroke_width: "1.1", opacity: "0.42" }
            circle { cx: "18", cy: "18", r: "7.5", stroke: "currentColor", stroke_width: "1.1", opacity: "0.28" }
            path {
                d: "M18 6.5 A11.5 11.5 0 0 1 28.5 13.5",
                stroke: "currentColor",
                stroke_width: "1.8",
                stroke_linecap: "round",
            }
            circle { cx: "18", cy: "18", r: "3.2", fill: "currentColor" }
        }
    }
}

/// Main asymmetric onboarding workbench shown when the user's library is empty.
#[component]
pub fn EmptyLibraryWorkbench(
    #[props(default)] user_folder: Option<String>,
    #[props(default)] navidrome_state: NavidromeOnboardingState,
    #[props(default)] compact_header: bool,
    #[props(default)] is_admin: bool,
    #[props(default)] show_dismiss: bool,
    #[props(default)] initial_tab: Option<OnboardingTab>,
    on_open_playlist_import: EventHandler<Option<String>>,
    on_open_disk_import: EventHandler<DiskImportRequest>,
    on_open_settings_account: EventHandler<()>,
    #[props(default)] on_open_settings_connections: Option<EventHandler<()>>,
    on_open_settings_library: EventHandler<()>,
    on_open_settings_system: EventHandler<()>,
    on_search: EventHandler<()>,
    on_taste: EventHandler<()>,
    #[props(default)] on_dismiss: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let auth_ctx = try_use_context::<Auth>();
    let origin = use_browser_origin();

    let mut active_tab = use_signal(|| initial_tab.unwrap_or(OnboardingTab::Playlist));
    let mut playlist_url = use_signal(String::new);
    let mut playlist_hint = use_signal(|| false);

    let mut disk_mode = use_signal(|| LibraryImportMode::TagAndOrganize);
    let mut use_external_folder = use_signal(|| false);
    let mut external_folder_path = use_signal(String::new);
    let mut disk_external_hint = use_signal(|| false);

    let mut mcp_client = use_signal(|| McpClient::Claude);
    let mut mcp_vibe = use_signal(|| McpVibe::Midnight);
    // `None` means the user has not hand-edited the prompt, so locale changes sync automatically.
    let mut custom_prompt = use_signal(|| None::<String>);

    let mut url_copied = use_signal(|| false);
    let mut url_copy_gen = use_signal(|| 0u64);
    let mut url_copy_failed = use_signal(|| false);
    let mut prompt_copied = use_signal(|| false);
    let mut prompt_copy_gen = use_signal(|| 0u64);
    let mut prompt_copy_failed = use_signal(|| false);
    let mut copy_announcement = use_signal(String::new);

    let mut security_checked = use_signal(|| false);
    let mut security_in_flight = use_signal(|| false);
    let mut security_user_key = use_signal(|| (None::<String>, false));
    let mut mcp_security_blocked = use_signal(|| false);
    let mut mcp_off = use_signal(|| false);

    use_effect(use_reactive(&is_admin, move |admin| {
        let current_uid = auth_ctx.and_then(|a| a.user_id());
        let current_key = (current_uid.clone(), admin);
        if *security_user_key.peek() != current_key {
            security_user_key.set(current_key);
            security_checked.set(false);
            security_in_flight.set(false);
            mcp_security_blocked.set(false);
            mcp_off.set(false);
        }

        let tab = active_tab();
        if admin
            && tab == OnboardingTab::Mcp
            && !*security_checked.peek()
            && !*security_in_flight.peek()
        {
            if let Some(auth) = auth_ctx {
                let expected_uid = current_uid;
                security_in_flight.set(true);
                spawn(async move {
                    let res = auth.call(api::get_security_status()).await;
                    if auth.peek_user_id() == expected_uid {
                        security_in_flight.set(false);
                        if let Ok(status) = res {
                            security_checked.set(true);
                            mcp_off.set(status.mcp_off.is_some());
                            mcp_security_blocked.set(!status.mcp_blocked_by.is_empty());
                        }
                    }
                });
            }
        }
    }));

    let current_tab = active_tab();
    let emblem_tint = match current_tab {
        OnboardingTab::Playlist => "border-beet-leaf-solid/50 text-beet-leaf-text",
        OnboardingTab::Disk => "border-beet-gold/50 text-beet-gold",
        OnboardingTab::Mcp => "border-beet-accent-text/50 text-beet-accent-text",
    };

    let origin_val = origin();
    let mcp_url = format_mcp_url(&origin_val, t.home_onboarding_mcp_url_fallback());
    let current_vibe = mcp_vibe();
    let current_prompt = custom_prompt
        .read()
        .clone()
        .unwrap_or_else(|| current_vibe.prompt(t).to_string());
    let ext_folder_active = use_external_folder();
    let active_disk_mode = effective_disk_mode(disk_mode(), ext_folder_active);

    let tabs = [OnboardingTab::Playlist, OnboardingTab::Disk, OnboardingTab::Mcp];
    let clients = [McpClient::Claude, McpClient::ChatGpt, McpClient::Cursor];
    let vibes = [
        McpVibe::Midnight,
        McpVibe::TripHop,
        McpVibe::Folk,
        McpVibe::Personal,
    ];
    let providers = ["Spotify", "YouTube Music", "Deezer", "ListenBrainz"];

    rsx! {
        section {
            aria_label: if compact_header {
                t.home_onboarding_rail_aria()
            } else {
                t.home_onboarding_heading()
            },
            class: "space-y-5 min-w-0",

            // Welcome header (suppressed when expanded under OnboardingWarmingRibbon)
            if !compact_header {
                div { class: "flex flex-wrap items-start justify-between gap-4 min-w-0",
                    div { class: "flex items-start gap-4 min-w-0 flex-1",
                        div {
                            class: "w-10 h-10 sm:w-[52px] sm:h-[52px] rounded-full bg-beet-surface-low border flex items-center justify-center shrink-0 transition-colors duration-200 {emblem_tint}",
                            StudioVinylMark {
                                size: 30,
                                class: "w-6 h-6 sm:w-[30px] sm:h-[30px]".to_string(),
                            }
                        }
                        div { class: "min-w-0 flex-1 space-y-1.5",
                            h1 { class: "font-display text-[22px] sm:text-[26px] font-bold tracking-[-0.025em] leading-[1.2] text-beet-text-primary break-words",
                                "{t.home_onboarding_heading()}"
                            }
                            p { class: "text-[13.5px] sm:text-[14px] leading-[1.55] text-beet-text-secondary max-w-[66ch] break-words",
                                "{t.home_onboarding_subtitle()}"
                            }
                        }
                    }
                    if show_dismiss {
                        if let Some(dismiss_cb) = on_dismiss {
                            button {
                                r#type: "button",
                                class: GHOST_BTN_CLASS,
                                onclick: move |_| dismiss_cb.call(()),
                                "{t.home_onboarding_skip()}"
                            }
                        }
                    }
                }
            }

            // Asymmetric Workbench container
            div { class: "rounded-[16px] bg-beet-surface-low border border-beet-border-default overflow-hidden grid grid-cols-1 xl:grid-cols-[316px_minmax(0,1fr)]",

                // Left Path Rail
                div {
                    role: "tablist",
                    aria_orientation: "vertical",
                    aria_label: "{t.home_onboarding_rail_aria()}",
                    class: "bg-beet-sunken/70 border-b xl:border-b-0 xl:border-r border-beet-border-subtle p-3.5 flex flex-col justify-between gap-3 min-w-0",
                    div { class: "flex flex-col gap-2 min-w-0",
                        for tab in tabs {
                            {
                                let is_active = current_tab == tab;
                                let (title, badge, desc) = match tab {
                                    OnboardingTab::Playlist => (
                                        t.home_onboarding_tab_playlist_title(),
                                        t.home_onboarding_tab_playlist_badge(),
                                        t.home_onboarding_tab_playlist_desc(),
                                    ),
                                    OnboardingTab::Disk => (
                                        t.home_onboarding_tab_disk_title(),
                                        t.home_onboarding_tab_disk_badge(),
                                        t.home_onboarding_tab_disk_desc(),
                                    ),
                                    OnboardingTab::Mcp => (
                                        t.home_onboarding_tab_mcp_title(),
                                        t.home_onboarding_tab_mcp_badge(),
                                        t.home_onboarding_tab_mcp_desc(),
                                    ),
                                };
                                let (row_cls, icon_cls, badge_cls) = if is_active {
                                    match tab {
                                        OnboardingTab::Playlist => (
                                            "bg-beet-surface border-beet-leaf-solid/45",
                                            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
                                            "bg-beet-leaf-surface border-beet-leaf-solid/25 text-beet-leaf-text",
                                        ),
                                        OnboardingTab::Disk => (
                                            "bg-beet-surface border-beet-gold/45",
                                            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
                                            "bg-beet-gold-surface border-beet-gold/25 text-beet-gold",
                                        ),
                                        OnboardingTab::Mcp => (
                                            "bg-beet-surface border-beet-accent-text/45",
                                            "bg-beet-accent-surface border-beet-accent-text/35 text-beet-accent-text",
                                            "bg-beet-accent-surface border-beet-accent-text/25 text-beet-accent-text",
                                        ),
                                    }
                                } else {
                                    (
                                        "bg-transparent border-transparent hover:bg-beet-surface/55 hover:border-beet-border-subtle",
                                        "bg-beet-surface-low border-beet-border-subtle text-beet-text-secondary",
                                        "bg-beet-surface-low border-beet-border-subtle text-beet-text-tertiary",
                                    )
                                };
                                rsx! {
                                    button {
                                        key: "{tab.tab_id()}",
                                        id: "{tab.tab_id()}",
                                        r#type: "button",
                                        role: "tab",
                                        aria_selected: "{is_active}",
                                        aria_controls: "{tab.panel_id()}",
                                        aria_labelledby: "{tab.title_id()}",
                                        aria_describedby: "{tab.desc_id()}",
                                        tabindex: if is_active { "0" } else { "-1" },
                                        class: "flex items-start gap-3 text-left w-full min-w-0 rounded-[12px] border px-3.5 py-3 transition-colors duration-150 cursor-pointer {row_cls}",
                                        onclick: move |_| active_tab.set(tab),
                                        onkeydown: move |evt: KeyboardEvent| {
                                            let next = match evt.key() {
                                                Key::ArrowDown | Key::ArrowRight => Some(tab.next()),
                                                Key::ArrowUp | Key::ArrowLeft => Some(tab.prev()),
                                                Key::Home => Some(OnboardingTab::Playlist),
                                                Key::End => Some(OnboardingTab::Mcp),
                                                _ => None,
                                            };
                                            if let Some(target) = next {
                                                evt.prevent_default();
                                                active_tab.set(target);
                                                focus_element_by_id(target.tab_id());
                                            }
                                        },
                                        span {
                                            class: "w-9 h-9 rounded-[10px] border flex items-center justify-center shrink-0 mt-0.5 transition-colors {icon_cls}",
                                            match tab {
                                                OnboardingTab::Playlist => rsx! { IconListMusic { size: 17 } },
                                                OnboardingTab::Disk => rsx! { IconFolderInput { size: 17 } },
                                                OnboardingTab::Mcp => rsx! { IconSparkles { size: 17 } },
                                            }
                                        }
                                        span { class: "min-w-0 flex-1 space-y-1.5",
                                            span { class: "flex flex-col items-start gap-1 min-w-0",
                                                span {
                                                    id: "{tab.title_id()}",
                                                    class: "font-display text-[13.5px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                                                    "{title}"
                                                }
                                                span { class: "inline-flex items-center px-2 py-0.5 rounded-full border tabular-nums-mono text-[11px] font-medium leading-[1.2] max-w-full break-words {badge_cls}",
                                                    "{badge}"
                                                }
                                            }
                                            span {
                                                id: "{tab.desc_id()}",
                                                class: "hidden xl:block text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                                                "{desc}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    p { class: "hidden xl:block px-2 pt-2.5 border-t border-beet-border-subtle text-[11.5px] leading-[1.45] text-beet-text-tertiary break-words",
                        "{t.home_onboarding_rail_foot()}"
                    }
                }

                // Right Active Stage
                div { class: "p-5 sm:p-7 flex flex-col min-w-0",
                    match current_tab {
                        OnboardingTab::Playlist => rsx! {
                            div {
                                id: "{OnboardingTab::Playlist.panel_id()}",
                                role: "tabpanel",
                                aria_labelledby: "{OnboardingTab::Playlist.tab_id()}",
                                class: "flex flex-col gap-5 min-w-0",

                                div { class: "space-y-1.5 min-w-0",
                                    h2 { class: "font-display text-[19px] sm:text-[20px] font-semibold tracking-[-0.02em] leading-[1.25] text-beet-text-primary break-words",
                                        "{t.home_onboarding_playlist_heading()}"
                                    }
                                    p { class: "text-[13.5px] leading-[1.5] text-beet-text-secondary max-w-[60ch] break-words",
                                        "{t.home_onboarding_playlist_lead()}"
                                    }
                                }

                                match navidrome_state {
                                    NavidromeOnboardingState::Unconfigured => rsx! {
                                        div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                            div { class: "flex items-start gap-2.5 min-w-0 flex-1",
                                                IconAlertTriangle { size: 16, class: "text-beet-gold mt-0.5" }
                                                p { class: "text-[12.5px] leading-[1.45] text-beet-gold break-words",
                                                    "{t.home_onboarding_playlist_unconfigured_notice()}"
                                                }
                                            }
                                            button {
                                                r#type: "button",
                                                class: SECONDARY_BTN_CLASS,
                                                onclick: move |_| {
                                                    if let Some(cb) = on_open_settings_connections {
                                                        cb.call(());
                                                    } else {
                                                        on_open_settings_account.call(());
                                                    }
                                                },
                                                "{t.home_onboarding_open_settings()}"
                                            }
                                        }
                                    },
                                    NavidromeOnboardingState::NotLinked | NavidromeOnboardingState::Offline => rsx! {
                                        div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                            div { class: "flex items-start gap-2.5 min-w-0 flex-1",
                                                IconAlertTriangle { size: 16, class: "text-beet-gold mt-0.5" }
                                                p { class: "text-[12.5px] leading-[1.45] text-beet-gold break-words",
                                                    "{t.home_onboarding_playlist_navidrome_notice()}"
                                                }
                                            }
                                            button {
                                                r#type: "button",
                                                class: SECONDARY_BTN_CLASS,
                                                onclick: move |_| on_open_settings_account.call(()),
                                                "{t.home_onboarding_open_settings()}"
                                            }
                                        }
                                    },
                                    NavidromeOnboardingState::Connected => rsx! {},
                                }

                                // Provider chips + limit
                                div { class: "flex flex-wrap items-center justify-between gap-2.5 min-w-0",
                                    div { class: "flex flex-wrap items-center gap-1.5 min-w-0",
                                        for provider in providers {
                                            span {
                                                key: "{provider}",
                                                class: "inline-flex items-center px-2.5 py-1 rounded-full bg-beet-sunken/70 border border-beet-border-subtle/70 text-[11.5px] font-medium text-beet-text-tertiary",
                                                "{provider}"
                                            }
                                        }
                                    }
                                    span { class: "text-[11.5px] tabular-nums-mono text-beet-text-tertiary max-w-full break-words",
                                        "{t.home_onboarding_playlist_limit()}"
                                    }
                                }

                                // URL form
                                form {
                                    novalidate: true,
                                    class: "space-y-2 min-w-0",
                                    onsubmit: move |evt: FormEvent| {
                                        evt.prevent_default();
                                        let raw = playlist_url.read().clone();
                                        if let Some(clean) = normalize_playlist_url(&raw) {
                                            playlist_hint.set(false);
                                            on_open_playlist_import.call(Some(clean));
                                        } else {
                                            playlist_hint.set(true);
                                        }
                                    },
                                    div { class: "flex flex-col sm:flex-row items-stretch sm:items-center gap-2.5 min-w-0",
                                        input {
                                            r#type: "url",
                                            value: "{playlist_url}",
                                            placeholder: "{t.home_onboarding_playlist_url_placeholder()}",
                                            aria_label: "{t.home_onboarding_playlist_url_aria()}",
                                            aria_invalid: if playlist_hint() { "true" } else { "false" },
                                            aria_describedby: if playlist_hint() { Some("onboarding-playlist-url-hint") } else { None },
                                            class: "flex-1 min-w-0 h-11 min-h-[44px] px-3.5 rounded-[10px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid focus:bg-beet-surface text-[13.5px] text-beet-text-primary placeholder:text-beet-text-tertiary transition-colors",
                                            oninput: move |evt| {
                                                playlist_url.set(evt.value());
                                                if *playlist_hint.peek() {
                                                    playlist_hint.set(false);
                                                }
                                            },
                                        }
                                        button {
                                            r#type: "submit",
                                            class: "inline-flex items-center justify-center gap-2 min-h-[44px] max-w-full px-5 py-2 rounded-[10px] bg-beet-leaf-solid text-beet-leaf-ink text-[13.5px] font-semibold hover:brightness-105 active:scale-[0.98] motion-reduce:active:scale-100 transition-[filter,transform] duration-150 cursor-pointer shrink-0",
                                            "{t.home_onboarding_playlist_preview_btn()}"
                                            IconArrowRight { size: 16 }
                                        }
                                    }
                                    if playlist_hint() {
                                        p {
                                            id: "onboarding-playlist-url-hint",
                                            role: "alert",
                                            class: "text-[12px] leading-[1.45] text-beet-gold break-words",
                                            "{t.home_onboarding_playlist_empty_url_hint()}"
                                        }
                                    }
                                }

                                // 3-beat visual flow strip
                                div { class: "grid grid-cols-1 sm:grid-cols-3 gap-4 pt-4 mt-4 border-t border-beet-border-subtle min-w-0",
                                    div { class: "space-y-1.5 min-w-0",
                                        div { class: "flex items-center gap-2 min-w-0",
                                            span {
                                                "aria-hidden": "true",
                                                class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-text/80 shrink-0",
                                            }
                                            h3 { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                                                "{t.home_onboarding_playlist_step1_title()}"
                                            }
                                        }
                                        p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                                            "{t.home_onboarding_playlist_step1_desc()}"
                                        }
                                    }
                                    div { class: "space-y-1.5 min-w-0",
                                        div { class: "flex items-center gap-2 min-w-0",
                                            span {
                                                "aria-hidden": "true",
                                                class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-text/80 shrink-0",
                                            }
                                            h3 { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                                                "{t.home_onboarding_playlist_step2_title()}"
                                            }
                                        }
                                        p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                                            "{t.home_onboarding_playlist_step2_desc()}"
                                        }
                                    }
                                    div { class: "space-y-1.5 min-w-0",
                                        div { class: "flex items-center gap-2 min-w-0",
                                            span {
                                                "aria-hidden": "true",
                                                class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-text/80 shrink-0",
                                            }
                                            h3 { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                                                "{t.home_onboarding_playlist_step3_title()}"
                                            }
                                        }
                                        p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                                            "{t.home_onboarding_playlist_step3_desc()}"
                                        }
                                    }
                                }

                                // Bottom reassurance row
                                div { class: "pt-3 border-t border-beet-border-subtle flex flex-wrap items-center justify-between gap-2.5 min-w-0",
                                    p { class: "text-[12px] leading-[1.45] text-beet-text-tertiary min-w-0 flex-1 break-words",
                                        "{t.home_onboarding_playlist_reassure()}"
                                    }
                                    span { class: "inline-flex items-center px-2.5 py-1 rounded-full bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-secondary max-w-full break-words",
                                        "{t.home_onboarding_playlist_queue_tag()}"
                                    }
                                }
                            }
                        },

                        OnboardingTab::Disk => rsx! {
                            div {
                                id: "{OnboardingTab::Disk.panel_id()}",
                                role: "tabpanel",
                                aria_labelledby: "{OnboardingTab::Disk.tab_id()}",
                                class: "flex flex-col gap-5 min-w-0",

                                div { class: "space-y-1.5 min-w-0",
                                    h2 { class: "font-display text-[19px] sm:text-[20px] font-semibold tracking-[-0.02em] leading-[1.25] text-beet-text-primary break-words",
                                        "{t.home_onboarding_disk_heading()}"
                                    }
                                    p { class: "text-[13.5px] leading-[1.5] text-beet-text-secondary max-w-[60ch] break-words",
                                        "{t.home_onboarding_disk_lead()}"
                                    }
                                }

                                // Folder bar
                                div { class: "bg-beet-sunken border border-beet-border-default rounded-[12px] px-3.5 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                    if let Some(ref path) = user_folder {
                                        div { class: "flex items-center gap-2.5 min-w-0 flex-1",
                                            IconFolder { size: 17, class: "text-beet-gold" }
                                            span { class: "tabular-nums-mono text-[12.5px] text-beet-text-primary break-all min-w-0",
                                                "{path}"
                                            }
                                        }
                                        div { class: "flex flex-wrap items-center gap-2 max-w-full",
                                            button {
                                                r#type: "button",
                                                class: SECONDARY_BTN_CLASS,
                                                onclick: move |_| {
                                                    let next = !*use_external_folder.peek();
                                                    use_external_folder.set(next);
                                                    if !next {
                                                        disk_external_hint.set(false);
                                                    }
                                                },
                                                if ext_folder_active {
                                                    "{t.home_onboarding_disk_use_personal_folder()}"
                                                } else {
                                                    "{t.home_onboarding_disk_other_folder()}"
                                                }
                                            }
                                            button {
                                                r#type: "button",
                                                class: PRIMARY_BTN_CLASS,
                                                onclick: move |_| {
                                                    let ext = *use_external_folder.peek();
                                                    let mode = effective_disk_mode(*disk_mode.peek(), ext);
                                                    if ext {
                                                        let raw = external_folder_path.read().clone();
                                                        let Some(clean) = normalize_external_folder_path(&raw) else {
                                                            disk_external_hint.set(true);
                                                            return;
                                                        };
                                                        disk_external_hint.set(false);
                                                        on_open_disk_import.call(DiskImportRequest {
                                                            mode,
                                                            source_path: Some(clean),
                                                        });
                                                    } else {
                                                        disk_external_hint.set(false);
                                                        on_open_disk_import.call(DiskImportRequest {
                                                            mode,
                                                            source_path: None,
                                                        });
                                                    }
                                                },
                                                "{t.home_onboarding_disk_scan_btn()}"
                                            }
                                        }
                                    } else {
                                        div { class: "flex items-center gap-2.5 min-w-0 flex-1",
                                            IconFolder { size: 17, class: "text-beet-text-tertiary" }
                                            span { class: "text-[13px] text-beet-text-secondary min-w-0 break-words",
                                                "{t.home_onboarding_disk_folder_unset()}"
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: PRIMARY_BTN_CLASS,
                                            onclick: move |_| on_open_settings_library.call(()),
                                            "{t.home_onboarding_disk_configure_folder()}"
                                        }
                                    }
                                }

                                // Optional external folder path input
                                if user_folder.is_some() && ext_folder_active {
                                    div { class: "space-y-1.5 min-w-0",
                                        input {
                                            r#type: "text",
                                            value: "{external_folder_path}",
                                            aria_label: "{t.home_onboarding_disk_external_aria()}",
                                            aria_invalid: if disk_external_hint() { "true" } else { "false" },
                                            aria_describedby: if disk_external_hint() { Some("onboarding-disk-external-hint") } else { None },
                                            placeholder: "{t.home_onboarding_disk_external_placeholder()}",
                                            class: "w-full h-11 min-h-[44px] px-3.5 rounded-[10px] bg-beet-sunken border border-beet-border-default focus:border-beet-gold focus:bg-beet-surface tabular-nums-mono text-[12.5px] text-beet-text-primary placeholder:text-beet-text-tertiary transition-colors",
                                            oninput: move |evt| {
                                                external_folder_path.set(evt.value());
                                                if *disk_external_hint.peek() {
                                                    disk_external_hint.set(false);
                                                }
                                            },
                                        }
                                        if disk_external_hint() {
                                            p {
                                                id: "onboarding-disk-external-hint",
                                                role: "alert",
                                                class: "text-[12px] leading-[1.45] text-beet-gold break-words",
                                                "{t.home_onboarding_disk_empty_external_hint()}"
                                            }
                                        }
                                        p { class: "text-[12px] leading-[1.45] text-beet-text-tertiary break-words",
                                            "{t.home_onboarding_disk_external_hint()}"
                                        }
                                    }
                                }

                                // 3-option mode radiogroup (Tag & organize first and default)
                                div {
                                    role: "radiogroup",
                                    aria_label: "{t.home_onboarding_disk_mode_aria()}",
                                    class: "grid grid-cols-1 sm:grid-cols-3 gap-2.5 min-w-0",

                                    DiskModeRadioCard {
                                        id: disk_mode_radio_id(LibraryImportMode::TagAndOrganize).to_string(),
                                        selected: active_disk_mode == LibraryImportMode::TagAndOrganize,
                                        disabled: false,
                                        title: t.home_onboarding_disk_mode_organize_title().to_string(),
                                        description: t.home_onboarding_disk_mode_organize_desc().to_string(),
                                        badge: Some(t.home_onboarding_disk_default_badge().to_string()),
                                        on_select: move |_| disk_mode.set(LibraryImportMode::TagAndOrganize),
                                        on_step: move |forward| {
                                            let next = step_disk_mode(
                                                LibraryImportMode::TagAndOrganize,
                                                forward,
                                                *use_external_folder.peek(),
                                            );
                                            disk_mode.set(next);
                                            focus_element_by_id(disk_mode_radio_id(next));
                                        },
                                    }
                                    DiskModeRadioCard {
                                        id: disk_mode_radio_id(LibraryImportMode::TagInPlace).to_string(),
                                        selected: active_disk_mode == LibraryImportMode::TagInPlace,
                                        disabled: ext_folder_active,
                                        title: t.home_onboarding_disk_mode_inplace_title().to_string(),
                                        description: t.home_onboarding_disk_mode_inplace_desc().to_string(),
                                        on_select: move |_| disk_mode.set(LibraryImportMode::TagInPlace),
                                        on_step: move |forward| {
                                            let next = step_disk_mode(
                                                LibraryImportMode::TagInPlace,
                                                forward,
                                                *use_external_folder.peek(),
                                            );
                                            disk_mode.set(next);
                                            focus_element_by_id(disk_mode_radio_id(next));
                                        },
                                    }
                                    DiskModeRadioCard {
                                        id: disk_mode_radio_id(LibraryImportMode::RegisterAsIs).to_string(),
                                        selected: active_disk_mode == LibraryImportMode::RegisterAsIs,
                                        disabled: ext_folder_active,
                                        title: t.home_onboarding_disk_mode_asis_title().to_string(),
                                        description: t.home_onboarding_disk_mode_asis_desc().to_string(),
                                        on_select: move |_| disk_mode.set(LibraryImportMode::RegisterAsIs),
                                        on_step: move |forward| {
                                            let next = step_disk_mode(
                                                LibraryImportMode::RegisterAsIs,
                                                forward,
                                                *use_external_folder.peek(),
                                            );
                                            disk_mode.set(next);
                                            focus_element_by_id(disk_mode_radio_id(next));
                                        },
                                    }
                                }

                                // Bottom empty-folder tip
                                div { class: "pt-3 border-t border-beet-border-subtle min-w-0",
                                    p { class: "text-[12px] leading-[1.5] text-beet-text-tertiary break-words",
                                        if let Some(ref path) = user_folder {
                                            "{t.home_onboarding_disk_empty_hint(path)}"
                                        } else {
                                            "{t.home_onboarding_disk_empty_hint_generic()}"
                                        }
                                    }
                                }
                            }
                        },

                        OnboardingTab::Mcp => rsx! {
                            div {
                                id: "{OnboardingTab::Mcp.panel_id()}",
                                role: "tabpanel",
                                aria_labelledby: "{OnboardingTab::Mcp.tab_id()}",
                                class: "flex flex-col gap-4 min-w-0",

                                div {
                                    role: "status",
                                    aria_live: "polite",
                                    class: "sr-only",
                                    "{copy_announcement()}"
                                }

                                // Header + client switcher pills
                                div { class: "flex flex-wrap items-start justify-between gap-3 min-w-0",
                                    div { class: "space-y-1.5 min-w-0 flex-1",
                                        h2 { class: "font-display text-[19px] sm:text-[20px] font-semibold tracking-[-0.02em] leading-[1.25] text-beet-text-primary break-words",
                                            "{t.home_onboarding_mcp_heading()}"
                                        }
                                        p { class: "text-[13.5px] leading-[1.5] text-beet-text-secondary max-w-[58ch] break-words",
                                            "{t.home_onboarding_mcp_lead()}"
                                        }
                                    }
                                    div {
                                        role: "tablist",
                                        aria_label: "{t.home_onboarding_mcp_client_aria()}",
                                        class: "inline-flex flex-wrap items-center gap-1 p-1 rounded-[10px] bg-beet-sunken border border-beet-border-subtle max-w-full",
                                        for client in clients {
                                            {
                                                let selected = mcp_client() == client;
                                                let cls = if selected {
                                                    "bg-beet-surface-high text-beet-text-primary border-beet-border-strong"
                                                } else {
                                                    "bg-transparent text-beet-text-secondary border-transparent hover:text-beet-text-primary"
                                                };
                                                rsx! {
                                                    button {
                                                        key: "{client.slug()}",
                                                        id: "{client.tab_id()}",
                                                        r#type: "button",
                                                        role: "tab",
                                                        aria_selected: "{selected}",
                                                        aria_controls: "onboarding-mcp-step2-panel",
                                                        tabindex: if selected { "0" } else { "-1" },
                                                        class: "min-h-[44px] sm:min-h-[32px] px-2.5 py-1 rounded-[8px] border text-[12px] font-medium transition-colors cursor-pointer {cls}",
                                                        onclick: move |_| mcp_client.set(client),
                                                        onkeydown: move |evt: KeyboardEvent| {
                                                            let target = match evt.key() {
                                                                Key::ArrowRight => Some(client.next()),
                                                                Key::ArrowLeft => Some(client.prev()),
                                                                Key::Home => Some(McpClient::Claude),
                                                                Key::End => Some(McpClient::Cursor),
                                                                _ => None,
                                                            };
                                                            if let Some(next_client) = target {
                                                                evt.prevent_default();
                                                                mcp_client.set(next_client);
                                                                focus_element_by_id(next_client.tab_id());
                                                            }
                                                        },
                                                        "{client.label()}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Optional plain-HTTP warning
                                if is_non_https_origin(&origin_val) {
                                    div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                        div { class: "flex items-start gap-2.5 min-w-0 flex-1",
                                            IconAlertTriangle { size: 16, class: "text-beet-gold mt-0.5" }
                                            p { class: "text-[12.5px] leading-[1.45] text-beet-gold break-words",
                                                "{t.home_onboarding_mcp_http_warning()}"
                                            }
                                        }
                                        if is_admin {
                                            button {
                                                r#type: "button",
                                                class: SECONDARY_BTN_CLASS,
                                                onclick: move |_| on_open_settings_system.call(()),
                                                "{t.home_onboarding_open_settings()}"
                                            }
                                        }
                                    }
                                }

                                // Optional admin-only MCP disabled warning
                                if is_admin && mcp_off() {
                                    div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                        div { class: "flex items-start gap-2.5 min-w-0 flex-1",
                                            IconShieldAlert { size: 16, class: "text-beet-gold mt-0.5" }
                                            p { class: "text-[12.5px] leading-[1.45] text-beet-gold break-words",
                                                "{t.home_onboarding_mcp_off_warning()}"
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: SECONDARY_BTN_CLASS,
                                            onclick: move |_| on_open_settings_system.call(()),
                                            "{t.home_onboarding_open_settings()}"
                                        }
                                    }
                                }

                                // Optional admin-only security gate warning
                                if is_admin && mcp_security_blocked() {
                                    div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                        div { class: "flex items-start gap-2.5 min-w-0 flex-1",
                                            IconShieldAlert { size: 16, class: "text-beet-gold mt-0.5" }
                                            p { class: "text-[12.5px] leading-[1.45] text-beet-gold break-words",
                                                "{t.home_onboarding_mcp_security_warning()}"
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: SECONDARY_BTN_CLASS,
                                            onclick: move |_| on_open_settings_system.call(()),
                                            "{t.home_onboarding_open_settings()}"
                                        }
                                    }
                                }

                                // 3-step sequential grid
                                div { class: "grid grid-cols-1 md:grid-cols-3 gap-2.5 min-w-0",
                                    // Step 1: Copy MCP URL
                                    div { class: "rounded-[12px] bg-beet-sunken/70 border border-beet-border-subtle p-3.5 flex flex-col justify-between gap-2.5 min-w-0",
                                        div { class: "space-y-1.5 min-w-0",
                                            div { class: "flex items-center gap-2 min-w-0",
                                                span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-accent-text shrink-0", "01" }
                                                h3 { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                                                    "{t.home_onboarding_mcp_step1_title()}"
                                                }
                                            }
                                            p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                                                "{t.home_onboarding_mcp_step1_desc()}"
                                            }
                                        }
                                        div { class: "flex flex-col gap-1.5 min-w-0",
                                            code {
                                                title: "{mcp_url}",
                                                class: "block w-full min-w-0 truncate px-2.5 py-1.5 rounded-[8px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[11.5px] text-beet-text-primary",
                                                "{mcp_url}"
                                            }
                                            button {
                                                r#type: "button",
                                                class: if url_copied() {
                                                    "inline-flex items-center justify-center gap-1.5 w-full min-h-[44px] sm:min-h-[32px] max-w-full px-3 py-1 rounded-[8px] border border-beet-leaf-solid/40 bg-beet-leaf-surface text-beet-leaf-text text-[11.5px] font-medium cursor-pointer transition-colors"
                                                } else {
                                                    "inline-flex items-center justify-center gap-1.5 w-full min-h-[44px] sm:min-h-[32px] max-w-full px-3 py-1 rounded-[8px] border border-beet-border-default bg-beet-surface text-beet-text-primary hover:bg-beet-surface-high text-[11.5px] font-medium cursor-pointer transition-colors"
                                                },
                                                onclick: {
                                                    let url_to_copy = mcp_url.clone();
                                                    let copied_label = t.home_onboarding_mcp_copied().to_string();
                                                    let failed_label = t.home_onboarding_mcp_copy_failed().to_string();
                                                    move |_| {
                                                        let text = url_to_copy.clone();
                                                        let copied_msg = copied_label.clone();
                                                        let failed_msg = failed_label.clone();
                                                        let gen = url_copy_gen.peek().wrapping_add(1);
                                                        url_copy_gen.set(gen);
                                                        spawn(async move {
                                                            if copy_text_to_clipboard(&text).await {
                                                                url_copy_failed.set(false);
                                                                url_copied.set(true);
                                                                copy_announcement.set(copied_msg);
                                                                crate::sleep_ms(COPY_FEEDBACK_MS).await;
                                                                if *url_copy_gen.peek() == gen {
                                                                    url_copied.set(false);
                                                                }
                                                            } else {
                                                                url_copied.set(false);
                                                                url_copy_failed.set(true);
                                                                copy_announcement.set(failed_msg);
                                                            }
                                                        });
                                                    }
                                                },
                                                if url_copied() {
                                                    IconCheck { size: 13 }
                                                    "{t.home_onboarding_mcp_copied()}"
                                                } else {
                                                    IconCopy { size: 13 }
                                                    "{t.home_onboarding_mcp_copy_url()}"
                                                }
                                            }
                                            if url_copy_failed() {
                                                p { class: "text-[11.5px] leading-[1.4] text-beet-gold break-words",
                                                    "{t.home_onboarding_mcp_copy_failed()}"
                                                }
                                            }
                                        }
                                    }

                                    // Step 2: Client-specific connection step
                                    div {
                                        id: "onboarding-mcp-step2-panel",
                                        role: "tabpanel",
                                        aria_labelledby: "{mcp_client().tab_id()}",
                                        class: "rounded-[12px] bg-beet-sunken/70 border border-beet-border-subtle p-3.5 space-y-1.5 min-w-0",
                                        div { class: "flex items-center gap-2 min-w-0",
                                            span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-accent-text shrink-0", "02" }
                                            h3 { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                                                "{t.home_onboarding_mcp_step2_title()}"
                                            }
                                        }
                                        p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                                            "{mcp_client().instruction(t)}"
                                        }
                                    }

                                    // Step 3: Paste the prompt
                                    div { class: "rounded-[12px] bg-beet-sunken/70 border border-beet-border-subtle p-3.5 space-y-1.5 min-w-0",
                                        div { class: "flex items-center gap-2 min-w-0",
                                            span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-accent-text shrink-0", "03" }
                                            h3 { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                                                "{t.home_onboarding_mcp_step3_title()}"
                                            }
                                        }
                                        p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                                            "{t.home_onboarding_mcp_step3_desc()}"
                                        }
                                    }
                                }

                                // Starter Prompt Studio
                                div { class: "rounded-[12px] bg-beet-sunken border border-beet-accent-text/25 p-3.5 space-y-2.5 min-w-0",
                                    div { class: "flex flex-wrap items-center justify-between gap-2 min-w-0",
                                        label {
                                            r#for: "onboarding-mcp-prompt",
                                            class: "font-display text-[12.5px] font-semibold text-beet-text-primary",
                                            "{t.home_onboarding_mcp_prompt_heading()}"
                                        }
                                        div {
                                            role: "group",
                                            aria_label: "{t.home_onboarding_mcp_vibe_aria()}",
                                            class: "flex flex-wrap items-center gap-1.5 min-w-0 max-w-full",
                                            for vibe in vibes {
                                                {
                                                    let active = current_vibe == vibe;
                                                    let cls = if active {
                                                        "bg-beet-accent-surface border-beet-accent-text/45 text-beet-accent-text"
                                                    } else {
                                                        "bg-beet-surface border-beet-border-subtle text-beet-text-secondary hover:border-beet-border-default hover:text-beet-text-primary"
                                                    };
                                                    rsx! {
                                                        button {
                                                            key: "{vibe.as_key()}",
                                                            r#type: "button",
                                                            aria_pressed: "{active}",
                                                            class: "min-h-[40px] sm:min-h-[30px] px-2.5 py-0.5 rounded-full border text-[11.5px] font-medium transition-colors cursor-pointer {cls}",
                                                            onclick: move |_| {
                                                                mcp_vibe.set(vibe);
                                                                custom_prompt.set(None);
                                                                prompt_copy_failed.set(false);
                                                            },
                                                            "{vibe.chip_label(t)}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    textarea {
                                        id: "onboarding-mcp-prompt",
                                        rows: "4",
                                        aria_label: "{t.home_onboarding_mcp_prompt_aria()}",
                                        value: "{current_prompt}",
                                        class: "w-full min-w-0 rounded-[10px] bg-beet-surface-low border border-beet-border-default focus:border-beet-accent-text/60 px-3 py-2.5 text-[12.5px] leading-[1.55] text-beet-text-primary studio-scrollbar resize-y transition-colors",
                                        oninput: move |evt| {
                                            custom_prompt.set(Some(evt.value()));
                                            if *prompt_copy_failed.peek() {
                                                prompt_copy_failed.set(false);
                                            }
                                        },
                                    }

                                    if prompt_copy_failed() {
                                        p { class: "text-[11.5px] leading-[1.4] text-beet-gold break-words",
                                            "{t.home_onboarding_mcp_copy_failed()}"
                                        }
                                    }

                                    div { class: "flex flex-wrap items-center justify-between gap-2.5 pt-1 min-w-0",
                                        div { class: "flex items-center gap-2 min-w-0 flex-1",
                                            IconShieldCheck { size: 15, class: "text-beet-leaf-text shrink-0" }
                                            span { class: "text-[12px] leading-[1.4] text-beet-text-tertiary break-words",
                                                "{t.home_onboarding_mcp_safety_note()}"
                                            }
                                        }
                                        div { class: "flex flex-wrap items-center gap-2 max-w-full",
                                            button {
                                                r#type: "button",
                                                class: SECONDARY_BTN_CLASS,
                                                onclick: move |_| on_open_settings_account.call(()),
                                                "{t.home_onboarding_mcp_connected_apps_btn()}"
                                            }
                                            button {
                                                r#type: "button",
                                                class: PRIMARY_BTN_CLASS,
                                                onclick: {
                                                    let prompt_to_copy = current_prompt.clone();
                                                    let copied_label = t.home_onboarding_mcp_prompt_copied().to_string();
                                                    let failed_label = t.home_onboarding_mcp_copy_failed().to_string();
                                                    move |_| {
                                                        let text = prompt_to_copy.clone();
                                                        let copied_msg = copied_label.clone();
                                                        let failed_msg = failed_label.clone();
                                                        let gen = prompt_copy_gen.peek().wrapping_add(1);
                                                        prompt_copy_gen.set(gen);
                                                        spawn(async move {
                                                            if copy_text_to_clipboard(&text).await {
                                                                prompt_copy_failed.set(false);
                                                                prompt_copied.set(true);
                                                                copy_announcement.set(copied_msg);
                                                                crate::sleep_ms(COPY_FEEDBACK_MS).await;
                                                                if *prompt_copy_gen.peek() == gen {
                                                                    prompt_copied.set(false);
                                                                }
                                                            } else {
                                                                prompt_copied.set(false);
                                                                prompt_copy_failed.set(true);
                                                                copy_announcement.set(failed_msg);
                                                            }
                                                        });
                                                    }
                                                },
                                                if prompt_copied() {
                                                    IconCheck { size: 15 }
                                                    "{t.home_onboarding_mcp_prompt_copied()}"
                                                } else {
                                                    IconCopy { size: 15 }
                                                    "{t.home_onboarding_mcp_copy_prompt()}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        },
                    }
                }
            }

            // Quiet Escape Bar
            div { class: "rounded-[12px] bg-beet-surface-low/70 border border-beet-border-subtle px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary min-w-0 flex-1 break-words",
                    "{t.home_onboarding_escape_text()}"
                }
                div { class: "flex flex-wrap items-center gap-2 max-w-full",
                    button {
                        r#type: "button",
                        class: SECONDARY_BTN_CLASS,
                        onclick: move |_| on_search.call(()),
                        IconSearch { size: 15 }
                        "{t.home_search_and_acquire()}"
                    }
                    button {
                        r#type: "button",
                        class: SECONDARY_BTN_CLASS,
                        onclick: move |_| on_taste.call(()),
                        IconSlidersHorizontal { size: 15 }
                        "{t.home_configure_taste_weather()}"
                    }
                }
            }
        }
    }
}

#[component]
fn DiskModeRadioCard(
    id: String,
    selected: bool,
    disabled: bool,
    title: String,
    description: String,
    #[props(default)] badge: Option<String>,
    on_select: EventHandler<()>,
    on_step: EventHandler<bool>,
) -> Element {
    let card_cls = if disabled {
        "bg-beet-sunken/40 border-beet-border-subtle opacity-45 cursor-not-allowed"
    } else if selected {
        "bg-beet-surface border-beet-gold/55 cursor-pointer"
    } else {
        "bg-beet-sunken/60 border-beet-border-subtle hover:border-beet-border-default hover:bg-beet-surface/60 cursor-pointer"
    };
    let dot_cls = if selected {
        "border-beet-gold bg-beet-gold"
    } else {
        "border-beet-border-strong bg-transparent"
    };

    rsx! {
        button {
            id: "{id}",
            r#type: "button",
            role: "radio",
            aria_checked: "{selected}",
            aria_disabled: "{disabled}",
            disabled: disabled,
            tabindex: if selected { "0" } else { "-1" },
            class: "flex flex-col items-start gap-2 text-left rounded-[12px] border p-3.5 transition-colors duration-150 min-w-0 {card_cls}",
            onclick: move |_| {
                if !disabled {
                    on_select.call(());
                }
            },
            onkeydown: move |evt: KeyboardEvent| {
                if disabled {
                    return;
                }
                match evt.key() {
                    Key::ArrowRight | Key::ArrowDown => {
                        evt.prevent_default();
                        on_step.call(true);
                    }
                    Key::ArrowLeft | Key::ArrowUp => {
                        evt.prevent_default();
                        on_step.call(false);
                    }
                    _ => {}
                }
            },
            div { class: "flex flex-wrap items-center justify-between gap-2 w-full min-w-0",
                div { class: "flex items-center gap-2 min-w-0",
                    span {
                        "aria-hidden": "true",
                        class: "w-3.5 h-3.5 rounded-full border-2 shrink-0 flex items-center justify-center transition-colors {dot_cls}",
                        if selected {
                            span { class: "w-1.5 h-1.5 rounded-full bg-beet-sunken" }
                        }
                    }
                    span { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                        "{title}"
                    }
                }
                if let Some(badge_text) = badge {
                    span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/30 text-beet-gold tabular-nums-mono text-[11px] font-semibold leading-[1.2] max-w-full break-words",
                        "{badge_text}"
                    }
                }
            }
            p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                "{description}"
            }
        }
    }
}

/// Live ribbon shown when initial tracks or a folder import are actively populating an empty library.
#[component]
pub fn OnboardingWarmingRibbon(
    active_download_count: usize,
    has_active_library_import: bool,
    workbench_expanded: bool,
    on_toggle_workbench: EventHandler<()>,
    on_view_activity: EventHandler<()>,
) -> Element {
    let t = use_i18n();

    rsx! {
        div {
            class: "relative rounded-[16px] bg-beet-surface border border-beet-leaf-solid/30 overflow-hidden px-5 py-4",
            div {
                class: "beet-seam-light absolute inset-x-0 top-0 pointer-events-none",
                "aria-hidden": "true",
            }
            div { class: "flex flex-wrap items-center justify-between gap-4 min-w-0",
                div { class: "flex items-center gap-3.5 min-w-0 flex-1",
                    div { class: "w-10 h-10 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 flex items-center justify-center shrink-0 text-beet-leaf-text",
                        StudioVinylMark {
                            size: 26,
                            class: "motion-safe:animate-[spin_9s_linear_infinite]".to_string(),
                        }
                    }
                    div {
                        role: "status",
                        aria_live: "polite",
                        class: "min-w-0 flex-1 space-y-0.5",
                        h2 { class: "font-display text-[15px] font-semibold leading-[1.3] text-beet-text-primary break-words",
                            "{t.home_onboarding_warming_title()}"
                        }
                        if active_download_count > 0 {
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary break-words",
                                "{t.home_onboarding_warming_tracks_in_progress(active_download_count as u64)}"
                            }
                        }
                        if has_active_library_import {
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary break-words",
                                "{t.home_onboarding_warming_library_import()}"
                            }
                        }
                    }
                }
                div { class: "flex flex-wrap items-center gap-2 max-w-full",
                    button {
                        r#type: "button",
                        aria_expanded: "{workbench_expanded}",
                        class: SECONDARY_BTN_CLASS,
                        onclick: move |_| on_toggle_workbench.call(()),
                        if workbench_expanded {
                            "{t.home_onboarding_warming_hide_more()}"
                        } else {
                            "{t.home_onboarding_warming_add_more()}"
                        }
                    }
                    button {
                        r#type: "button",
                        class: PRIMARY_BTN_CLASS,
                        onclick: move |_| on_view_activity.call(()),
                        IconActivity { size: 15 }
                        "{t.home_onboarding_warming_view_activity()}"
                    }
                }
            }
        }
    }
}

/// Compact strip shown after the user chooses "Skip for now" while the library is still empty.
#[component]
pub fn DismissedOnboardingStrip(
    on_restore: EventHandler<()>,
    on_search: EventHandler<()>,
) -> Element {
    let t = use_i18n();

    rsx! {
        div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
            div { class: "flex items-center gap-2.5 min-w-0 flex-1",
                IconDisc3 { size: 17, class: "text-beet-text-tertiary shrink-0" }
                p { class: "text-[13px] leading-[1.4] text-beet-text-secondary min-w-0 break-words",
                    "{t.home_onboarding_dismissed_prompt()}"
                }
            }
            div { class: "flex flex-wrap items-center gap-2 max-w-full",
                button {
                    r#type: "button",
                    class: SECONDARY_BTN_CLASS,
                    onclick: move |_| on_restore.call(()),
                    "{t.home_onboarding_show_again()}"
                }
                button {
                    r#type: "button",
                    class: PRIMARY_BTN_CLASS,
                    onclick: move |_| on_search.call(()),
                    IconSearch { size: 15 }
                    "{t.home_search_and_acquire()}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_mcp_url_handles_empty_and_trailing_slashes() {
        let fallback = "https://your-server-address/mcp";
        assert_eq!(format_mcp_url("", fallback), fallback);
        assert_eq!(format_mcp_url("   ", fallback), fallback);
        assert_eq!(
            format_mcp_url("https://music.example.com", fallback),
            "https://music.example.com/mcp"
        );
        assert_eq!(
            format_mcp_url("https://music.example.com///", fallback),
            "https://music.example.com/mcp"
        );
        assert_eq!(
            format_mcp_url("  http://10.0.0.67:9765/  ", fallback),
            "http://10.0.0.67:9765/mcp"
        );
    }

    #[test]
    fn is_non_https_origin_distinguishes_http_and_https() {
        assert!(!is_non_https_origin(""));
        assert!(!is_non_https_origin("   "));
        assert!(!is_non_https_origin("https://music.example.com"));
        assert!(is_non_https_origin("http://10.0.0.67:9765"));
        assert!(is_non_https_origin("http://localhost:9765"));
    }

    #[test]
    fn normalize_playlist_url_trims_and_rejects_blank() {
        assert_eq!(normalize_playlist_url(""), None);
        assert_eq!(normalize_playlist_url("   \t\n "), None);
        assert_eq!(
            normalize_playlist_url("  https://open.spotify.com/playlist/abc  "),
            Some("https://open.spotify.com/playlist/abc".to_string())
        );
    }

    #[test]
    fn effective_disk_mode_forces_organize_for_external_folder() {
        assert_eq!(
            effective_disk_mode(LibraryImportMode::TagInPlace, true),
            LibraryImportMode::TagAndOrganize
        );
        assert_eq!(
            effective_disk_mode(LibraryImportMode::RegisterAsIs, true),
            LibraryImportMode::TagAndOrganize
        );
        assert_eq!(
            effective_disk_mode(LibraryImportMode::TagInPlace, false),
            LibraryImportMode::TagInPlace
        );
        assert_eq!(
            effective_disk_mode(LibraryImportMode::RegisterAsIs, false),
            LibraryImportMode::RegisterAsIs
        );
    }

    #[test]
    fn onboarding_tab_next_and_prev_wrap_cleanly() {
        assert_eq!(OnboardingTab::Playlist.next(), OnboardingTab::Disk);
        assert_eq!(OnboardingTab::Disk.next(), OnboardingTab::Mcp);
        assert_eq!(OnboardingTab::Mcp.next(), OnboardingTab::Playlist);

        assert_eq!(OnboardingTab::Playlist.prev(), OnboardingTab::Mcp);
        assert_eq!(OnboardingTab::Disk.prev(), OnboardingTab::Playlist);
        assert_eq!(OnboardingTab::Mcp.prev(), OnboardingTab::Disk);
    }

    #[test]
    fn normalize_external_folder_path_trims_and_rejects_blank() {
        assert_eq!(normalize_external_folder_path(""), None);
        assert_eq!(normalize_external_folder_path("   \t\n "), None);
        assert_eq!(
            normalize_external_folder_path("  /mnt/incoming/music  "),
            Some("/mnt/incoming/music".to_string())
        );
    }

    #[test]
    fn step_disk_mode_wraps_and_locks_for_external_folder() {
        assert_eq!(
            step_disk_mode(LibraryImportMode::TagAndOrganize, true, false),
            LibraryImportMode::TagInPlace
        );
        assert_eq!(
            step_disk_mode(LibraryImportMode::RegisterAsIs, true, false),
            LibraryImportMode::TagAndOrganize
        );
        assert_eq!(
            step_disk_mode(LibraryImportMode::TagAndOrganize, false, false),
            LibraryImportMode::RegisterAsIs
        );
        assert_eq!(
            step_disk_mode(LibraryImportMode::TagAndOrganize, true, true),
            LibraryImportMode::TagAndOrganize
        );
        assert_eq!(
            step_disk_mode(LibraryImportMode::TagInPlace, false, true),
            LibraryImportMode::TagAndOrganize
        );
    }

    #[test]
    fn ssr_renders_workbench_playlist_default_and_no_connect_link() {
        #[component]
        fn Harness() -> Element {
            rsx! {
                EmptyLibraryWorkbench {
                    user_folder: Some("/music/terry".to_string()),
                    navidrome_state: NavidromeOnboardingState::NotLinked,
                    is_admin: false,
                    show_dismiss: true,
                    on_open_playlist_import: |_| {},
                    on_open_disk_import: |_| {},
                    on_open_settings_account: |_| {},
                    on_open_settings_library: |_| {},
                    on_open_settings_system: |_| {},
                    on_search: |_| {},
                    on_taste: |_| {},
                    on_dismiss: Some(EventHandler::new(|_| {})),
                }
            }
        }
        let html = dioxus_ssr::render_element(rsx! { Harness {} });

        assert!(html.contains("Your studio is ready for its first record."));
        assert!(html.contains("Paste a playlist link to bring it home"));
        assert!(html.contains("Preview tracks"));
        assert!(html.contains("Skip for now"));
        assert!(html.contains("Spotify"));
        assert!(html.contains("ListenBrainz"));
        assert!(html.contains("Search &#38; Acquire"));
        assert!(html.contains("aria-orientation=\"vertical\""));
        assert!(html.contains("aria-labelledby=\"onboarding-tab-playlist-title\""));
        assert!(html.contains("aria-describedby=\"onboarding-tab-playlist-desc\""));
        assert!(html.contains("novalidate"));
        assert!(!html.contains("beet-hyphens"));
        assert!(html.contains("Open Settings"));
        // Strict E2E invariant: never render an anchor with exact "Connect" text on Home.
        assert!(!html.contains("<a "));
        assert!(!html.contains(">Connect<"));
    }

    #[test]
    fn ssr_playlist_banner_reflects_navidrome_onboarding_state() {
        #[component]
        fn Harness(state: NavidromeOnboardingState) -> Element {
            rsx! {
                EmptyLibraryWorkbench {
                    navidrome_state: state,
                    on_open_playlist_import: |_| {},
                    on_open_disk_import: |_| {},
                    on_open_settings_account: |_| {},
                    on_open_settings_connections: Some(EventHandler::new(|_| {})),
                    on_open_settings_library: |_| {},
                    on_open_settings_system: |_| {},
                    on_search: |_| {},
                    on_taste: |_| {},
                }
            }
        }

        let connected = dioxus_ssr::render_element(rsx! {
            Harness { state: NavidromeOnboardingState::Connected }
        });
        assert!(!connected.contains("Open Settings"));
        assert!(!connected.contains("Configure Navidrome in Settings"));

        let unconfigured = dioxus_ssr::render_element(rsx! {
            Harness { state: NavidromeOnboardingState::Unconfigured }
        });
        assert!(unconfigured.contains("Configure Navidrome in Settings before saving imported playlists."));
        assert!(unconfigured.contains("Open Settings"));

        let offline = dioxus_ssr::render_element(rsx! {
            Harness { state: NavidromeOnboardingState::Offline }
        });
        assert!(offline.contains("Open Settings"));
        assert!(!offline.contains("Configure Navidrome in Settings before saving imported playlists."));
    }

    #[test]
    fn ssr_compact_header_suppresses_hero_h1() {
        #[component]
        fn Harness() -> Element {
            rsx! {
                EmptyLibraryWorkbench {
                    compact_header: true,
                    on_open_playlist_import: |_| {},
                    on_open_disk_import: |_| {},
                    on_open_settings_account: |_| {},
                    on_open_settings_library: |_| {},
                    on_open_settings_system: |_| {},
                    on_search: |_| {},
                    on_taste: |_| {},
                }
            }
        }
        let html = dioxus_ssr::render_element(rsx! { Harness {} });

        assert!(!html.contains("<h1"));
        assert!(!html.contains("Your studio is ready for its first record."));
        assert!(html.contains("Paste a playlist link to bring it home"));
    }

    #[test]
    fn ssr_renders_disk_tab_with_tag_and_organize_checked_and_roving_tabindex() {
        #[component]
        fn Harness() -> Element {
            rsx! {
                EmptyLibraryWorkbench {
                    user_folder: Some("/music/terry".to_string()),
                    initial_tab: Some(OnboardingTab::Disk),
                    on_open_playlist_import: |_| {},
                    on_open_disk_import: |_| {},
                    on_open_settings_account: |_| {},
                    on_open_settings_library: |_| {},
                    on_open_settings_system: |_| {},
                    on_search: |_| {},
                    on_taste: |_| {},
                }
            }
        }
        let html = dioxus_ssr::render_element(rsx! { Harness {} });

        assert!(html.contains("Bring your existing music folder into Soulbeet"));
        assert!(html.contains("/music/terry"));
        assert!(html.contains("Tag &#38; organize"));
        assert!(html.contains("Default"));
        assert!(html.contains("role=\"radio\""));
        assert!(html.contains("id=\"onboarding-disk-mode-organize\""));
        assert!(html.contains("id=\"onboarding-disk-mode-inplace\""));
        assert!(html.contains("id=\"onboarding-disk-mode-asis\""));

        let organize_idx = html.find("Tag &#38; organize").expect("Tag & organize rendered");
        let before_organize = &html[..organize_idx];
        let radio_start = before_organize
            .rfind("<button")
            .expect("radio button precedes Tag & organize");
        let organize_tag = &before_organize[radio_start..];
        assert!(
            organize_tag.contains("aria-checked=\"true\""),
            "Tag & organize radio must be checked by default"
        );
        assert!(
            organize_tag.contains("tabindex=\"0\""),
            "Selected radio must have roving tabindex=0"
        );

        let inplace_idx = html
            .find("id=\"onboarding-disk-mode-inplace\"")
            .expect("Tag in place radio id");
        let inplace_end = html[inplace_idx..].find('>').expect("closing >") + inplace_idx;
        assert!(
            html[inplace_idx..inplace_end].contains("tabindex=\"-1\""),
            "Unselected radio must have roving tabindex=-1"
        );
    }

    #[test]
    fn ssr_renders_mcp_tab_with_fallback_url_tablist_and_prompt_studio() {
        #[component]
        fn Harness() -> Element {
            rsx! {
                EmptyLibraryWorkbench {
                    initial_tab: Some(OnboardingTab::Mcp),
                    on_open_playlist_import: |_| {},
                    on_open_disk_import: |_| {},
                    on_open_settings_account: |_| {},
                    on_open_settings_library: |_| {},
                    on_open_settings_system: |_| {},
                    on_search: |_| {},
                    on_taste: |_| {},
                }
            }
        }
        let html = dioxus_ssr::render_element(rsx! { Harness {} });

        assert!(html.contains("Let your AI assistant build your first playlist"));
        assert!(html.contains("https://your-server-address/mcp"));
        assert!(html.contains("Ready-to-paste starter prompt"));
        assert!(html.contains("Midnight Studio"));
        assert!(html.contains("Copy prompt"));
        assert!(html.contains("Connected Apps"));
        assert!(html.contains("id=\"onboarding-mcp-client-claude\""));
        assert!(html.contains("aria-controls=\"onboarding-mcp-step2-panel\""));
        assert!(html.contains("id=\"onboarding-mcp-step2-panel\""));
        assert!(html.contains("aria-labelledby=\"onboarding-mcp-client-claude\""));
        assert!(html.contains("for=\"onboarding-mcp-prompt\""));
        assert!(html.contains("id=\"onboarding-mcp-prompt\""));
        assert!(html.contains("role=\"status\""));
        assert!(html.contains("aria-live=\"polite\""));
    }

    #[test]
    fn ssr_renders_warming_ribbon_with_status_on_text_wrapper_not_buttons() {
        #[component]
        fn Harness() -> Element {
            rsx! {
                OnboardingWarmingRibbon {
                    active_download_count: 5,
                    has_active_library_import: true,
                    workbench_expanded: false,
                    on_toggle_workbench: |_| {},
                    on_view_activity: |_| {},
                }
            }
        }
        let html = dioxus_ssr::render_element(rsx! { Harness {} });

        assert!(html.contains("Your studio is warming up"));
        assert!(html.contains("5 tracks acquiring and tagging gently in the background."));
        assert!(html.contains("Your folder import is running in the background."));
        assert!(html.contains("Add another source"));
        assert!(html.contains("View Activity"));
        assert!(html.contains("role=\"status\""));
        assert!(html.contains("aria-live=\"polite\""));

        // `role="status"` must sit on the inner text wrapper, NOT the outer container wrapping buttons.
        let status_idx = html.find("role=\"status\"").expect("status role rendered");
        assert!(
            status_idx > 20,
            "role=status should not be on the outermost container"
        );
        let status_close = html[status_idx..]
            .find("</div>")
            .expect("status wrapper closes");
        let status_body = &html[status_idx..status_idx + status_close];
        assert!(status_body.contains("Your studio is warming up"));
        assert!(
            !status_body.contains("<button"),
            "interactive buttons must live outside role=status"
        );
    }

    #[test]
    fn ssr_renders_dismissed_strip_with_restore_button() {
        #[component]
        fn Harness() -> Element {
            rsx! {
                DismissedOnboardingStrip {
                    on_restore: |_| {},
                    on_search: |_| {},
                }
            }
        }
        let html = dioxus_ssr::render_element(rsx! { Harness {} });

        assert!(html.contains("Your library is still empty."));
        assert!(html.contains("Show getting started"));
        assert!(html.contains("Search &#38; Acquire"));
    }
}
