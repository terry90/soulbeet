use dioxus::prelude::*;
use shared::system::NavidromeStatus;

use super::backends::BackendSwitches;
use super::connection_status_row::{beets_row, ConnectionStatusRow, ImporterDetails};
use super::panel::{
    LoadError, Loading, Messages, Panel, SectionTitle, LABEL_CLASS, PRIMARY_BUTTON_CLASS,
};
use crate::friendly_error;
use crate::{use_auth, use_system_health, FieldKind, TextInput, NOT_LINKED_HINT};

#[component]
pub fn AppConfigManager() -> Element {
    let auth = use_auth();
    let mut config_resource =
        use_resource(move || async move { auth.call(api::get_app_config()).await });

    let config = match &*config_resource.read() {
        None => {
            return rsx! {
                Panel { title: "Connections", Loading {} }
            };
        }
        Some(Err(e)) => {
            return rsx! {
                Panel { title: "Connections",
                    LoadError { message: friendly_error(e), on_retry: move |_| config_resource.restart() }
                }
            };
        }
        Some(Ok(data)) => data.clone(),
    };

    rsx! {
        AppConfigForm {
            initial_slskd_url: config.slskd_url.unwrap_or_default(),
            initial_slskd_api_key_configured: config.slskd_api_key_configured,
        }
    }
}

#[component]
fn AppConfigForm(
    initial_slskd_url: String,
    initial_slskd_api_key_configured: bool,
) -> Element {
    let auth = use_auth();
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

    rsx! {
        Panel { title: "Connections",
            Messages { error: error(), success: success_msg() }

            form { method: "post", onsubmit: handle_save,
                div { class: "space-y-6 mb-6",
                    // Soulseek
                    div {
                        SectionTitle { title: "Soulseek (slskd)" }
                        div { class: "space-y-4",
                            div {
                                label { r#for: "slskd-url", class: LABEL_CLASS, "slskd URL" }
                                TextInput {
                                    id: "slskd-url",
                                    value: slskd_url(),
                                    oninput: move |v| slskd_url.set(v),
                                    placeholder: "http://localhost:5030",
                                    no_autocorrect: true,
                                    class: "tabular-nums-mono",
                                }
                            }
                            div {
                                label { r#for: "slskd-api-key", class: LABEL_CLASS, "slskd API Key" }
                                TextInput {
                                    id: "slskd-api-key",
                                    value: slskd_api_key(),
                                    oninput: move |v: String| {
                                        if !v.trim().is_empty() {
                                            clear_slskd_api_key.set(false);
                                        }
                                        slskd_api_key.set(v);
                                    },
                                    placeholder: key_placeholder,
                                    kind: FieldKind::Password,
                                }
                                if slskd_api_key_configured() {
                                    label {
                                        r#for: "clear-slskd-api-key",
                                        class: "mt-2 flex items-center gap-2 min-h-[36px] py-1 text-[13px] text-beet-text-secondary cursor-pointer",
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
                    }
                }

                button {
                    r#type: "submit",
                    class: PRIMARY_BUTTON_CLASS,
                    disabled: saving(),
                    if saving() { "Saving..." } else { "Save Configuration" }
                }
            }

            BackendSwitches {}
        }
    }
}

/// Navidrome and Beets status, shown to every user.
#[component]
pub fn ConnectionStatusPanel() -> Element {
    let auth = use_auth();
    let health = use_system_health();

    rsx! {
        Panel { title: "Status",
            div { class: "space-y-4",
                {
                    let (dot_class, summary) = match auth.navidrome_status() {
                        NavidromeStatus::Connected => ("bg-beet-leaf-solid", "Connected"),
                        NavidromeStatus::InvalidCredentials => ("bg-beet-gold", "User not found in Navidrome"),
                        NavidromeStatus::Offline => ("bg-beet-text-tertiary", "Server unreachable"),
                        NavidromeStatus::NotLinked => ("bg-beet-gold", NOT_LINKED_HINT),
                        NavidromeStatus::Unknown => ("bg-beet-text-tertiary", "Not configured"),
                    };
                    rsx! {
                        ConnectionStatusRow {
                            label: "Navidrome",
                            dot_class,
                            summary,
                            note: "Each user's Navidrome password is stored when they sign in with it or use Connect Navidrome in Settings > Users. Set the NAVIDROME_URL environment variable on the server.".to_string(),
                        }
                    }
                }
                {
                    let importer = health.importer();
                    let row = beets_row(&importer);
                    let has_details = !importer.issues.is_empty() || !importer.facts.is_empty();
                    rsx! {
                        ConnectionStatusRow {
                            label: "Beets",
                            dot_class: row.dot_class,
                            summary: row.summary,
                            note: row.note,
                            details: has_details.then(|| rsx! { ImporterDetails { health: importer.clone() } }),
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
