use super::{copy_text_to_clipboard, McpClient, COPY_FEEDBACK_MS, SECONDARY_BTN_CLASS};
use crate::{use_i18n, IconCheck, IconCopy, IconShieldAlert, Translator};
use dioxus::fullstack::reqwest::Url;
use dioxus::prelude::*;
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Access {
    Ready(String),
    Local(String),
    Disabled,
    Blocked,
    Insecure,
    Unavailable,
}

impl Access {
    fn from_metadata(status: u16, body: &serde_json::Value) -> Self {
        match (status, body["error"].as_str()) {
            (404, Some("mcp_disabled")) => return Self::Disabled,
            (503, Some("mcp_unavailable")) => return Self::Blocked,
            (403, Some("https_required")) => return Self::Insecure,
            (200, None) => {}
            _ => return Self::Unavailable,
        }
        let Some(resource) = body["resource"].as_str() else {
            return Self::Unavailable;
        };
        let Ok(url) = Url::parse(resource) else {
            return Self::Unavailable;
        };
        if !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/mcp"
            || url.query().is_some()
            || url.fragment().is_some()
            || url.as_str() != resource
        {
            return Self::Unavailable;
        }
        let Some(host) = url.host_str() else {
            return Self::Unavailable;
        };
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().ok();
        let loopback = host == "localhost" || ip.is_some_and(|addr| addr.is_loopback());
        if url.scheme() != "https" && !(loopback && url.scheme() == "http") {
            return Self::Insecure;
        }
        let local = match ip {
            Some(IpAddr::V4(addr)) => addr.is_private() || addr.is_link_local(),
            Some(IpAddr::V6(addr)) => addr.is_unique_local() || addr.is_unicast_link_local(),
            None => !host.contains('.') || host.ends_with(".local") || host.ends_with(".home.arpa"),
        };
        if local || loopback {
            Self::Local(resource.to_owned())
        } else {
            Self::Ready(resource.to_owned())
        }
    }

    fn endpoint(&self, client: McpClient) -> Option<&str> {
        match self {
            Self::Ready(url) => Some(url),
            Self::Local(url) if client == McpClient::Cursor => Some(url),
            _ => None,
        }
    }

    fn notice(&self, t: Translator) -> &'static str {
        match self {
            Self::Disabled => t.home_onboarding_mcp_off_warning(),
            Self::Blocked => t.home_onboarding_mcp_security_warning(),
            Self::Local(_) => t.home_onboarding_mcp_local_warning(),
            Self::Insecure => t.home_onboarding_mcp_http_warning(),
            Self::Unavailable | Self::Ready(_) => t.home_onboarding_mcp_unavailable(),
        }
    }
}

// OAuth can pin an address different from the one used to browse the library.
async fn load_access() -> Access {
    let request = document::eval(
        r#"
        const controller = new AbortController();
        const timer = setTimeout(() => controller.abort(), 10000);
        try {
            const response = await fetch("/.well-known/oauth-protected-resource/mcp", {
                credentials: "omit", redirect: "error", mode: "same-origin",
                cache: "no-store", signal: controller.signal,
            });
            return [response.status, await response.json()];
        } catch {
            return [0, null];
        } finally {
            clearTimeout(timer);
        }
        "#,
    );
    match request.join::<(u16, serde_json::Value)>().await {
        Ok((status, body)) => Access::from_metadata(status, &body),
        Err(_) => Access::Unavailable,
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
                    div { class: "grid grid-cols-1 md:grid-cols-3 gap-2.5 min-w-0",
                        Step {
                            number: "01",
                            title: t.home_onboarding_mcp_step1_title(),
                            description: t.home_onboarding_mcp_step1_desc(),
                            code {
                                title: "{address}",
                                class: "block w-full min-w-0 break-all px-2.5 py-1.5 rounded-[8px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[11.5px] text-beet-text-primary",
                                "{address}"
                            }
                            button {
                                r#type: "button",
                                class: SECONDARY_BTN_CLASS,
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
                                    IconCheck { size: 13 }
                                    "{t.home_onboarding_mcp_copied()}"
                                } else {
                                    IconCopy { size: 13 }
                                    "{t.home_onboarding_mcp_copy_url()}"
                                }
                            }
                            if copy_failed() {
                                p { class: "text-[11.5px] text-beet-gold break-words",
                                    "{t.home_onboarding_mcp_copy_failed()}"
                                }
                            }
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
                    {children}
                }
            } else {
                rsx! {
                    div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                        div { role: "alert", class: "flex items-start gap-2.5 min-w-0 flex-1",
                            IconShieldAlert { size: 16, class: "text-beet-gold mt-0.5" }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-gold break-words",
                                "{status.notice(t)}"
                            }
                        }
                        button {
                            r#type: "button",
                            class: SECONDARY_BTN_CLASS,
                            onclick: move |_| {
                                access.clear();
                                access.restart();
                            },
                            "{t.modal_retry()}"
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
        div { class: "rounded-[12px] bg-beet-sunken/70 border border-beet-border-subtle p-3.5 flex flex-col gap-2 min-w-0",
            div { class: "flex items-center gap-2 min-w-0",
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
