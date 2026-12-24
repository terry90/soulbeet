//! Read the OAuth resource that the server actually accepts for assistant sign-in.
use crate::Translator;
use dioxus::fullstack::reqwest::Url;
use dioxus::prelude::*;
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Access {
    Ready(String),
    Local(String),
    Disabled,
    Blocked,
    Insecure,
    Unavailable,
}

impl Access {
    pub(super) fn from_metadata(status: u16, body: &serde_json::Value) -> Self {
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
        let host = host.trim_end_matches('.');
        let ip = host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .ok()
            .map(|addr| addr.to_canonical());
        let loopback = host == "localhost" || ip.is_some_and(|addr| addr.is_loopback());
        if url.scheme() != "https" && !(loopback && url.scheme() == "http") {
            return Self::Insecure;
        }
        let local = match ip {
            Some(IpAddr::V4(addr)) => {
                // Shared address space (100.64.0.0/10) also covers private tailnets.
                addr.is_private()
                    || addr.is_link_local()
                    || matches!(addr.octets(), [100, 64..=127, _, _])
            }
            Some(IpAddr::V6(addr)) => addr.is_unique_local() || addr.is_unicast_link_local(),
            None => {
                !host.contains('.')
                    || host.ends_with(".localhost")
                    || host.ends_with(".local")
                    || host.ends_with(".home.arpa")
            }
        };
        if local || loopback {
            Self::Local(resource.to_owned())
        } else {
            Self::Ready(resource.to_owned())
        }
    }

    pub(super) fn notice(&self, t: Translator) -> &'static str {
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
pub(super) async fn load_access() -> Access {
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

/// Copies text using the async Clipboard API on secure origins and a synchronous
/// hidden-textarea `execCommand('copy')` fallback on plain `http://` LAN homelabs.
pub(super) async fn copy_text_to_clipboard(text: &str) -> bool {
    let Ok(js_val) = serde_json::to_string(text) else {
        return false;
    };
    let script = format!(
        r#"
        return (async () => {{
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
                        // Behind an open dialog the page cannot take focus.
                        ([...document.querySelectorAll("dialog[open]")].pop() ?? document.body).appendChild(ta);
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
            }}
            return ok;
        }})();
        "#
    );
    dioxus::document::eval(&script)
        .join::<bool>()
        .await
        .unwrap_or(false)
}
