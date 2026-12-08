use dioxus::prelude::*;
use shared::system::NavidromeStatus;

use super::backends::BackendSwitches;
use super::connection_status_row::{beets_row, ConnectionStatusRow, ImporterDetails};
use super::panel::{
    BadgeTone, LoadError, Loading, Messages, SecretInput, SettingBadge, SettingList, SettingRow,
    SettingsSection, LABEL_CLASS, PRIMARY_BUTTON_CLASS, SETTINGS_INPUT_CLASS,
};
use crate::friendly_error;
use crate::{use_auth, use_system_health, NOT_LINKED_HINT};

#[component]
pub fn AppConfigManager() -> Element {
    let auth = use_auth();
    let mut config_resource =
        use_resource(move || async move { auth.call(api::get_app_config()).await });

    let config = match &*config_resource.read() {
        None => {
            return rsx! {
                SettingsSection { title: "Soulseek (slskd)",
                    SettingList { SettingRow { Loading {} } }
                }
            };
        }
        Some(Err(e)) => {
            return rsx! {
                SettingsSection { title: "Soulseek (slskd)",
                    SettingList {
                        SettingRow { stack: true,
                            LoadError { message: friendly_error(e), on_retry: move |_| config_resource.restart() }
                        }
                    }
                }
            };
        }
        Some(Ok(data)) => data.clone(),
    };

    rsx! {
        div { class: "space-y-8",
            AppConfigForm {
                initial_slskd_url: config.slskd_url.unwrap_or_default(),
                initial_slskd_api_key_configured: config.slskd_api_key_configured,
            }
            BackendSwitches {}
        }
    }
}

#[component]
fn AppConfigForm(
    initial_slskd_url: String,
    initial_slskd_api_key_configured: bool,
) -> Element {
    let auth = use_auth();
    let health = try_use_context::<crate::Health>();
    let mut slskd_url = use_signal(|| initial_slskd_url.clone());
    let mut slskd_api_key = use_signal(String::new);
    let mut slskd_api_key_configured = use_signal(|| initial_slskd_api_key_configured);
    let mut clear_slskd_api_key = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut success_msg = use_signal(String::new);
    let mut saving = use_signal(|| false);

    let handle_save = move |e: Event<FormData>| {
        e.prevent_default();
        if *saving.peek() {
            return;
        }
        saving.set(true);
        error.set(String::new());
        success_msg.set(String::new());

        let raw_url = slskd_url();
        let entered_key = slskd_api_key();
        let trimmed_key = entered_key.trim();
        let clear_key = clear_slskd_api_key();
        let config = api::AppConfigUpdate {
            slskd_url: Some(raw_url.trim().to_string()),
            slskd_api_key: if clear_key || trimmed_key.is_empty() {
                None
            } else {
                Some(trimmed_key.to_string())
            },
            clear_slskd_api_key: clear_key,
        };

        spawn(async move {
            match auth.call(api::update_app_config(config)).await {
                Ok(updated) => {
                    if *slskd_url.peek() == raw_url {
                        slskd_url.set(updated.slskd_url.unwrap_or_default());
                    }
                    if *slskd_api_key.peek() == entered_key {
                        slskd_api_key.set(String::new());
                    }
                    slskd_api_key_configured.set(updated.slskd_api_key_configured);
                    clear_slskd_api_key.set(false);
                    success_msg.set("Configuration saved".to_string());
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving.set(false);
        });
    };

    let key_placeholder = if clear_slskd_api_key() {
        "API key will be cleared on save"
    } else if slskd_api_key_configured() {
        "Configured (leave blank to keep)"
    } else {
        "Enter slskd API key"
    };

    let status_badge = match health.and_then(|h| h.downloader("slskd")) {
        Some(h) if h.online => rsx! { SettingBadge { label: "Connected", tone: BadgeTone::Leaf, dot: true } },
        Some(_) => rsx! { SettingBadge { label: "Offline", tone: BadgeTone::Crimson, dot: true } },
        None => rsx! { SettingBadge { label: "Primary", tone: BadgeTone::Muted } },
    };

    rsx! {
        SettingsSection {
            title: "Soulseek (slskd)",
            header_right: Some(status_badge),
            Messages { error: error(), success: success_msg() }
            SettingList {
                SettingRow { stack: true,
                    form { method: "post", class: "space-y-4", onsubmit: handle_save,
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3.5",
                            div {
                                label { r#for: "slskd-url", class: LABEL_CLASS, "slskd URL" }
                                input {
                                    id: "slskd-url",
                                    r#type: "text",
                                    value: "{slskd_url}",
                                    oninput: move |e| slskd_url.set(e.value()),
                                    placeholder: "http://localhost:5030",
                                    autocapitalize: "none",
                                    "autocorrect": "off",
                                    spellcheck: "false",
                                    class: "{SETTINGS_INPUT_CLASS} tabular-nums-mono",
                                }
                            }
                            div {
                                label { r#for: "slskd-api-key", class: LABEL_CLASS, "slskd API Key" }
                                SecretInput {
                                    id: "slskd-api-key",
                                    value: slskd_api_key(),
                                    oninput: move |v: String| {
                                        if !v.trim().is_empty() {
                                            clear_slskd_api_key.set(false);
                                        }
                                        slskd_api_key.set(v);
                                    },
                                    placeholder: key_placeholder,
                                    mono: true,
                                }
                                if slskd_api_key_configured() {
                                    label {
                                        r#for: "clear-slskd-api-key",
                                        class: "mt-2 flex items-center gap-2 min-h-[32px] text-[12.5px] text-beet-text-secondary cursor-pointer",
                                        input {
                                            id: "clear-slskd-api-key",
                                            r#type: "checkbox",
                                            class: "w-4 h-4 shrink-0 accent-beet-leaf-solid cursor-pointer",
                                            checked: clear_slskd_api_key(),
                                            onchange: move |e| {
                                                let checked = e.checked();
                                                clear_slskd_api_key.set(checked);
                                                if checked {
                                                    slskd_api_key.set(String::new());
                                                }
                                            },
                                        }
                                        "Clear saved API key"
                                    }
                                }
                            }
                        }

                        div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-3 pt-1",
                            p { class: "text-[12.5px] text-beet-text-tertiary leading-[1.4]",
                                "Used for lossless searches, manual downloads, and background FLAC upgrades."
                            }
                            button {
                                r#type: "submit",
                                class: PRIMARY_BUTTON_CLASS,
                                disabled: saving(),
                                if saving() { "Saving..." } else { "Save Configuration" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Navidrome and Beets service status.
#[component]
pub fn ConnectionStatusPanel() -> Element {
    let auth = use_auth();
    let health = use_system_health();

    let (navi_dot, navi_summary, navi_ok) = match auth.navidrome_status() {
        NavidromeStatus::Connected => ("bg-beet-leaf-solid", "Connected", true),
        NavidromeStatus::InvalidCredentials => ("bg-beet-gold", "User not found in Navidrome", false),
        NavidromeStatus::Offline => ("bg-beet-text-tertiary", "Server unreachable", false),
        NavidromeStatus::NotLinked => ("bg-beet-gold", NOT_LINKED_HINT, false),
        NavidromeStatus::Unknown => ("bg-beet-text-tertiary", "Not configured", false),
    };
    let importer = health.importer();
    let beets = beets_row(&importer);
    let has_beets_details = !importer.issues.is_empty() || !importer.facts.is_empty();
    let all_ok = navi_ok && importer.issues.is_empty();

    rsx! {
        SettingsSection {
            title: "Service Status",
            header_right: Some(rsx! {
                if all_ok {
                    SettingBadge { label: "All nominal", tone: BadgeTone::Leaf, dot: true }
                } else {
                    SettingBadge { label: "Attention needed", tone: BadgeTone::Gold, dot: true }
                }
            }),
            SettingList {
                SettingRow { stack: true,
                    ConnectionStatusRow {
                        label: "Navidrome",
                        dot_class: navi_dot,
                        summary: navi_summary,
                        note: "Each user's Navidrome password is stored when they sign in with it or update credentials in Settings > Account & Apps. Set NAVIDROME_URL on the server.".to_string(),
                    }
                }
                SettingRow { stack: true,
                    ConnectionStatusRow {
                        label: "Beets",
                        dot_class: beets.dot_class,
                        summary: beets.summary,
                        note: beets.note,
                        details: has_beets_details.then(|| rsx! { ImporterDetails { health: importer.clone() } }),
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
    fn app_config_form_binds_labels_to_inputs() {
        let mut dom = VirtualDom::new(|| {
            let signed_out = use_signal(|| None);
            use_context_provider(|| crate::auth::Auth::new(signed_out));
            rsx! {
                AppConfigForm {
                    initial_slskd_url: "http://slskd:5030".to_string(),
                    initial_slskd_api_key_configured: true,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        for id in ["slskd-url", "slskd-api-key", "clear-slskd-api-key"] {
            assert!(html.contains(&format!("for=\"{id}\"")), "{id} in {html}");
            assert!(html.contains(&format!("id=\"{id}\"")), "{id} in {html}");
        }
        assert!(html.contains("value=\"http://slskd:5030\""), "{html}");
        assert!(html.contains("Configured (leave blank to keep)"), "{html}");
    }
}
