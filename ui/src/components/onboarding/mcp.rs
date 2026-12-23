use super::assistant::{CopyFailed, McpClient};
use super::{copy_text_to_clipboard, BUTTONS, COPY_FEEDBACK_MS, PILL, SECONDARY};
use crate::components::mcp_access::{load_access, Access};
use crate::{use_i18n, IconCheck, IconCopy, IconShieldAlert};
use dioxus::prelude::*;

impl Access {
    fn endpoint(&self, client: McpClient) -> Option<&str> {
        match self {
            Self::Ready(url) => Some(url),
            Self::Local(url) if client == McpClient::Cursor => Some(url),
            _ => None,
        }
    }
}

#[component]
pub(super) fn McpSetup(
    client: McpClient,
    is_admin: bool,
    on_open_settings_system: EventHandler,
    on_announce: EventHandler<String>,
    children: Element,
) -> Element {
    let t = use_i18n();
    let mut access = use_resource(load_access);
    let status = access.read().clone();
    let mut copied = use_signal(|| false);
    let mut copy_failed = use_signal(|| false);
    let mut generation = use_signal(|| 0u64);
    let panel = match status {
        None => rsx! { p { role: "status", "{t.modal_loading()}" } },
        Some(status) => {
            if let Some(address) = status.endpoint(client) {
                let address = address.to_owned();
                let text = address.clone();
                rsx! {
                    div { class: "@container min-w-0",
                        div { class: "grid min-w-0 grid-cols-1 gap-[10px] @min-[720px]:grid-cols-3",
                            Step {
                                number: "01",
                                title: t.home_onboarding_mcp_step1_title(),
                                description: t.home_onboarding_mcp_step1_desc(),
                                code {
                                    title: "{address}",
                                    class: "block w-full min-w-0 break-all px-[10px] py-[6px] rounded-[8px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[11.5px] text-beet-text-primary",
                                    "{address}"
                                }
                                button {
                                    r#type: "button",
                                    class: "{PILL} {SECONDARY}",
                                    onclick: move |_| {
                                        let text = text.clone();
                                        let token = generation.peek().wrapping_add(1);
                                        generation.set(token);
                                        spawn(async move {
                                            let ok = copy_text_to_clipboard(&text).await;
                                            if *generation.peek() != token {
                                                return;
                                            }
                                            copied.set(ok);
                                            copy_failed.set(!ok);
                                            if ok {
                                                on_announce.call(t.home_onboarding_mcp_copied().to_string());
                                                crate::sleep_ms(COPY_FEEDBACK_MS).await;
                                                if *generation.peek() == token {
                                                    copied.set(false);
                                                }
                                            } else {
                                                on_announce.call(t.home_onboarding_mcp_copy_failed().to_string());
                                            }
                                        });
                                    },
                                    if copied() {
                                        IconCheck { size: 16 }
                                        "{t.home_onboarding_mcp_copied()}"
                                    } else {
                                        IconCopy { size: 16 }
                                        "{t.home_onboarding_mcp_copy_url()}"
                                    }
                                }
                                CopyFailed { failed: copy_failed() }
                            }
                            Step {
                                number: "02",
                                title: t.home_onboarding_mcp_step2_title(),
                                description: client.instruction(t),
                            }
                            Step {
                                number: "03",
                                title: t.home_onboarding_mcp_step3_title(),
                                description: t.home_onboarding_mcp_step3_desc(),
                            }
                        }
                    }
                    {children}
                }
            } else {
                rsx! {
                    div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 p-[14px] flex min-w-0 flex-col gap-[12px] @min-[600px]:flex-row @min-[600px]:flex-wrap @min-[600px]:items-center @min-[600px]:justify-between",
                        div { role: "alert", class: "flex min-w-0 items-start gap-[10px] @min-[600px]:flex-[1_1_16rem]",
                            IconShieldAlert { size: 16, class: "text-beet-gold mt-0.5" }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-gold break-words",
                                "{status.notice(t)}"
                            }
                        }
                        div { class: BUTTONS,
                            button {
                                r#type: "button",
                                class: "{PILL} {SECONDARY}",
                                onclick: move |_| {
                                    access.clear();
                                    access.restart();
                                },
                                "{t.modal_retry()}"
                            }
                            if is_admin {
                                button {
                                    r#type: "button",
                                    class: "{PILL} {SECONDARY}",
                                    onclick: move |_| on_open_settings_system.call(()),
                                    "{t.home_onboarding_open_settings()}"
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    rsx! {
        div {
            id: "onboarding-mcp-step2-panel",
            role: "tabpanel",
            aria_labelledby: "{client.tab_id()}",
            class: "space-y-4 min-w-0",
            {panel}
        }
    }
}

#[component]
fn Step(
    number: &'static str,
    title: &'static str,
    description: &'static str,
    children: Element,
) -> Element {
    rsx! {
        div { class: "rounded-[12px] bg-beet-sunken/70 border border-beet-border-subtle p-[14px] flex flex-col gap-[8px] min-w-0",
            div { class: "flex items-center gap-[8px] min-w-0",
                span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-accent-text shrink-0", "{number}" }
                h3 { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                    "{title}"
                }
            }
            p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words", "{description}" }
            {children}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uses_exact_oauth_resource_for_each_client() {
        let pinned = "https://music.example.com:8443/mcp";
        let ready = Access::from_metadata(200, &json!({"resource": pinned}));
        assert_eq!(ready.endpoint(McpClient::Claude), Some(pinned));
        assert_eq!(ready.endpoint(McpClient::ChatGpt), Some(pinned));
        assert_eq!(ready.endpoint(McpClient::Cursor), Some(pinned));

        for url in [
            "http://localhost:9765/mcp",
            "http://127.0.0.1:9765/mcp",
            "http://[::1]:9765/mcp",
            "https://192.168.10.90/mcp",
            "https://music.local/mcp",
            "https://music.local./mcp",
            "https://localhost./mcp",
            "https://music.localhost/mcp",
            "https://[::ffff:7f00:1]/mcp",
            "https://100.64.0.1/mcp",
        ] {
            let local = Access::from_metadata(200, &json!({"resource": url}));
            assert_eq!(local.endpoint(McpClient::Claude), None);
            assert_eq!(local.endpoint(McpClient::ChatGpt), None);
            assert_eq!(local.endpoint(McpClient::Cursor), Some(url));
        }
    }

    #[test]
    fn never_offers_a_guessed_endpoint_on_error() {
        for (code, error, expected) in [
            (403, "https_required", Access::Insecure),
            (404, "mcp_disabled", Access::Disabled),
            (503, "mcp_unavailable", Access::Blocked),
            (400, "address_unreadable", Access::Unavailable),
            (502, "bad_gateway", Access::Unavailable),
        ] {
            let result = Access::from_metadata(code, &json!({"error": error}));
            assert_eq!(result, expected);
            assert_eq!(result.endpoint(McpClient::Cursor), None);
        }
        for url in [
            "",
            "/mcp",
            "http://music.example.com/mcp",
            "http://192.168.10.90/mcp",
            "https://someone@music.example.com/mcp",
            "https://music.example.com/mcp?token=123",
            "https://music.example.com/mcp/",
            "https://music.example.com/mcp#fragment",
        ] {
            let access = Access::from_metadata(200, &json!({"resource": url}));
            assert_eq!(access.endpoint(McpClient::Cursor), None);
        }
        assert_eq!(Access::from_metadata(200, &json!({})), Access::Unavailable);
    }
}
