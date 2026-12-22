//! Asking an AI assistant for the first songs.

use super::*;
use crate::{use_i18n, ChangingWords, IconCheck, IconCopy, IconShieldCheck, Translator};
use mcp::McpSetup;

/// Supported MCP client instruction presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum McpClient {
    Claude,
    ChatGpt,
    Cursor,
}

impl McpClient {
    fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::ChatGpt => "ChatGPT",
            Self::Cursor => "Cursor",
        }
    }

    pub(super) fn tab_id(self) -> &'static str {
        match self {
            Self::Claude => "onboarding-mcp-client-claude",
            Self::ChatGpt => "onboarding-mcp-client-chatgpt",
            Self::Cursor => "onboarding-mcp-client-cursor",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Claude => Self::ChatGpt,
            Self::ChatGpt => Self::Cursor,
            Self::Cursor => Self::Claude,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Claude => Self::Cursor,
            Self::ChatGpt => Self::Claude,
            Self::Cursor => Self::ChatGpt,
        }
    }

    pub(super) fn instruction(self, t: Translator) -> &'static str {
        match self {
            Self::Claude => t.home_onboarding_mcp_client_claude(),
            Self::ChatGpt => t.home_onboarding_mcp_client_chatgpt(),
            Self::Cursor => t.home_onboarding_mcp_client_cursor(),
        }
    }
}

/// Starter prompt theme presets for the MCP prompt studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpVibe {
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

    fn prompt(self, t: Translator, state: NavidromeOnboardingState) -> &'static str {
        if state != NavidromeOnboardingState::Connected {
            return match self {
                Self::Midnight => t.home_onboarding_mcp_list_midnight(),
                Self::TripHop => t.home_onboarding_mcp_list_triphop(),
                Self::Folk => t.home_onboarding_mcp_list_folk(),
                Self::Personal => t.home_onboarding_mcp_list_personal(),
            };
        }
        match self {
            Self::Midnight => t.home_onboarding_mcp_prompt_midnight(),
            Self::TripHop => t.home_onboarding_mcp_prompt_triphop(),
            Self::Folk => t.home_onboarding_mcp_prompt_folk(),
            Self::Personal => t.home_onboarding_mcp_prompt_personal(),
        }
    }
}

const CLIENTS: [McpClient; 3] = [McpClient::Claude, McpClient::ChatGpt, McpClient::Cursor];
const VIBES: [McpVibe; 4] = [
    McpVibe::Midnight,
    McpVibe::TripHop,
    McpVibe::Folk,
    McpVibe::Personal,
];

/// What was chosen and written for an assistant. Held by the guide, so that a look at another way
/// loses nothing.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct AssistantDraft {
    client: Signal<McpClient>,
    vibe: Signal<McpVibe>,
    /// `None` until the listener edits the prompt, so that it follows the language.
    prompt: Signal<Option<String>>,
}

impl AssistantDraft {
    pub(super) fn use_new() -> Self {
        Self {
            client: use_signal(|| McpClient::Claude),
            vibe: use_signal(|| McpVibe::Midnight),
            prompt: use_signal(|| None),
        }
    }
}

#[component]
pub(super) fn AssistantPanel(
    draft: AssistantDraft,
    navidrome_state: NavidromeOnboardingState,
    is_admin: bool,
    on_settings: EventHandler<GuideSettings>,
) -> Element {
    let t = use_i18n();
    let AssistantDraft {
        mut client,
        mut vibe,
        mut prompt,
    } = draft;
    let text = prompt()
        .unwrap_or_else(|| vibe().prompt(t, navidrome_state).to_string());

    let mut copied = use_signal(|| false);
    let mut copy_failed = use_signal(|| false);
    let mut copies = use_signal(|| 0u64);
    let mut announcement = use_signal(String::new);
    let mut forget_copy = move || {
        copies += 1;
        copied.set(false);
        copy_failed.set(false);
        announcement.set(String::new());
    };
    let copy = {
        let text = text.clone();
        move |_| {
            forget_copy();
            let text = text.clone();
            let copy = *copies.peek();
            spawn(async move {
                let ok = copy_text_to_clipboard(&text).await;
                if *copies.peek() != copy {
                    return;
                }
                copied.set(ok);
                copy_failed.set(!ok);
                announcement.set(
                    if ok {
                        t.home_onboarding_mcp_prompt_copied()
                    } else {
                        t.home_onboarding_mcp_copy_failed()
                    }
                    .to_string(),
                );
                crate::sleep_ms(COPY_FEEDBACK_MS).await;
                if ok && *copies.peek() == copy {
                    copied.set(false);
                }
            });
        }
    };

    rsx! {
        div { role: "status", aria_live: "polite", class: "sr-only", "{announcement}" }
        p { class: "mt-[4px] text-[13px] leading-[19.5px] text-beet-text-secondary break-words",
            if navidrome_state == NavidromeOnboardingState::Connected {
                "{t.home_onboarding_mcp_lead()}"
            } else {
                "{t.home_onboarding_mcp_list_lead()}"
            }
        }
        div {
            role: "tablist",
            aria_label: "{t.home_onboarding_mcp_client_aria()}",
            class: "my-[16px] inline-flex max-w-full flex-wrap items-center gap-[4px] rounded-[10px] border border-beet-border-subtle bg-beet-sunken p-[4px]",
            for option in CLIENTS {
                button {
                    key: "{option.tab_id()}",
                    id: "{option.tab_id()}",
                    r#type: "button",
                    role: "tab",
                    aria_selected: "{client() == option}",
                    aria_controls: "onboarding-mcp-step2-panel",
                    tabindex: if client() == option { "0" } else { "-1" },
                    class: "min-h-[44px] sm:min-h-[36px] px-[12px] rounded-[8px] border text-[13px] font-medium transition-colors cursor-pointer",
                    class: if client() == option { "bg-beet-surface-high text-beet-text-primary border-beet-border-strong" } else { "bg-transparent text-beet-text-secondary border-transparent hover:text-beet-text-primary" },
                    onclick: move |_| client.set(option),
                    onkeydown: move |event: KeyboardEvent| {
                        let next = match event.key() {
                            Key::ArrowRight => option.next(),
                            Key::ArrowLeft => option.prev(),
                            Key::Home => McpClient::Claude,
                            Key::End => McpClient::Cursor,
                            _ => return,
                        };
                        event.prevent_default();
                        client.set(next);
                        focus_element_by_id(next.tab_id());
                    },
                    "{option.label()}"
                }
            }
        }
        McpSetup {
            client: client(),
            is_admin,
            on_open_settings_system: move |()| on_settings.call(GuideSettings::System),
            on_announce: move |message| announcement.set(message),
            div { class: "min-w-0 space-y-[12px] rounded-[12px] border border-beet-border-default bg-beet-sunken p-[14px]",
                label {
                    r#for: "onboarding-mcp-prompt",
                    class: "block text-[13px] leading-[18px] font-semibold text-beet-text-primary",
                    "{t.home_onboarding_mcp_prompt_heading()}"
                }
                div {
                    role: "group",
                    aria_label: "{t.home_onboarding_mcp_vibe_aria()}",
                    class: "flex min-w-0 flex-wrap items-center gap-[8px]",
                    for option in VIBES {
                        button {
                            key: "{option.as_key()}",
                            r#type: "button",
                            aria_pressed: "{vibe() == option}",
                            class: "min-h-[44px] sm:min-h-[36px] px-[12px] rounded-full border text-[13px] font-medium transition-colors cursor-pointer",
                            class: if vibe() == option { "bg-beet-accent-surface border-beet-accent-text/45 text-beet-accent-text" } else { "bg-beet-surface border-beet-border-subtle text-beet-text-secondary hover:border-beet-border-default hover:text-beet-text-primary" },
                            onclick: move |_| {
                                vibe.set(option);
                                prompt.set(None);
                                forget_copy();
                            },
                            "{option.chip_label(t)}"
                        }
                    }
                }
                textarea {
                    id: "onboarding-mcp-prompt",
                    rows: "4",
                    aria_label: "{t.home_onboarding_mcp_prompt_aria()}",
                    value: "{text}",
                    class: "w-full min-w-0 rounded-[8px] bg-beet-surface-low border border-beet-border-default focus:border-beet-leaf-solid/60 focus:outline-none px-[14px] py-[10px] text-[13px] leading-[19.5px] text-beet-text-primary studio-scrollbar resize-y transition-colors",
                    oninput: move |event| {
                        prompt.set(Some(event.value()));
                        forget_copy();
                    },
                }
                div { class: "flex min-w-0 items-start gap-[8px] text-[13px] leading-[18px] text-beet-text-tertiary",
                    IconShieldCheck { size: 16, class: "mt-[1px] text-beet-leaf-text" }
                    p { class: "min-w-0 break-words", "{t.home_onboarding_mcp_safety_note()}" }
                }
                div { class: "flex min-w-0 flex-wrap items-center gap-[8px]",
                    button {
                        r#type: "button",
                        class: "{PILL} {SECONDARY}",
                        onclick: move |_| on_settings.call(GuideSettings::Account),
                        "{t.home_onboarding_mcp_connected_apps_btn()}"
                    }
                    button { r#type: "button", class: "{PILL} {PRIMARY}", onclick: copy,
                        ChangingWords {
                            words: vec![
                                t.home_onboarding_mcp_copy_prompt().to_string(),
                                t.home_onboarding_mcp_prompt_copied().to_string(),
                            ],
                            showing: if copied() { t.home_onboarding_mcp_prompt_copied() } else { t.home_onboarding_mcp_copy_prompt() },
                            icon: rsx! {
                                if copied() {
                                    IconCheck { size: 16 }
                                } else {
                                    IconCopy { size: 16 }
                                }
                            },
                        }
                    }
                }
                CopyFailed { failed: copy_failed() }
            }
        }
    }
}

/// Holds the room of its words from the start, so that a failed copy pushes nothing.
#[component]
pub(super) fn CopyFailed(failed: bool) -> Element {
    let t = use_i18n();
    rsx! {
        p {
            class: "min-w-0 text-[13px] leading-[18px] text-beet-gold break-words",
            class: if !failed { "invisible" },
            aria_hidden: (!failed).then_some("true"),
            "{t.home_onboarding_mcp_copy_failed()}"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_connected_library_gets_playlist_requests() {
        let t = Translator(crate::Locale::En);
        for vibe in [
            McpVibe::Midnight,
            McpVibe::TripHop,
            McpVibe::Folk,
            McpVibe::Personal,
        ] {
            let connected = vibe.prompt(t, NavidromeOnboardingState::Connected);
            assert!(connected.contains("playlist"));
            for state in [
                NavidromeOnboardingState::Unconfigured,
                NavidromeOnboardingState::NotLinked,
                NavidromeOnboardingState::Offline,
            ] {
                let request = vibe.prompt(t, state);
                assert!(request.contains("Soulbeet"));
                assert!(!request.contains("playlist"));
            }
        }
    }
}
