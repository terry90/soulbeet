use dioxus::prelude::*;
use shared::system::NavidromeStatus;
use soulbeet_i18n::use_i18n;

use super::backends::BackendSwitches;
use super::connection_status_row::{beets_row_in, ConnectionStatusRow, ImporterDetails};
use super::panel::{
    BadgeTone, LoadError, Loading, Messages, SecretInput, SettingBadge, SettingList, SettingRow,
    SettingsSection, LABEL_CLASS, PRIMARY_BUTTON_CLASS, SETTINGS_INPUT_CLASS,
};
use crate::friendly_error;
use crate::{use_auth, use_system_health};

#[component]
pub fn AppConfigManager() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut config_resource =
        use_resource(move || async move { auth.call(api::get_app_config()).await });

    let config = match &*config_resource.read() {
        None => {
            return rsx! {
                SettingsSection { title: t.settings_slskd_title(),
                    SettingList { SettingRow { Loading {} } }
                }
            };
        }
        Some(Err(e)) => {
            return rsx! {
                SettingsSection { title: t.settings_slskd_title(),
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
fn AppConfigForm(initial_slskd_url: String, initial_slskd_api_key_configured: bool) -> Element {
    let t = use_i18n();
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
                    success_msg.set(t.settings_slskd_saved().to_string());
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving.set(false);
        });
    };

    let status_badge = health.and_then(|h| h.downloader("slskd")).map(|h| {
        let (label, tone) = if h.online {
            (t.settings_status_connected(), BadgeTone::Leaf)
        } else {
            (t.settings_status_offline(), BadgeTone::Crimson)
        };
        rsx! { SettingBadge { label, tone, dot: true } }
    });

    rsx! {
        SettingsSection {
            title: t.settings_slskd_title(),
            header_right: status_badge,
            Messages { error: error(), success: success_msg() }
            SettingList {
                SettingRow { stack: true,
                    form { method: "post", class: "space-y-4", onsubmit: handle_save,
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3.5",
                            div {
                                label { r#for: "slskd-url", class: LABEL_CLASS, "{t.settings_slskd_url_label()}" }
                                crate::KeptInput {
                                    id: "slskd-url",
                                    r#type: "text",
                                    value: "{slskd_url}",
                                    oninput: move |e: FormEvent| slskd_url.set(e.value()),
                                    placeholder: "http://localhost:5030",
                                    autocapitalize: "none",
                                    "autocorrect": "off",
                                    spellcheck: "false",
                                    class: "{SETTINGS_INPUT_CLASS} tabular-nums-mono",
                                }
                            }
                            div {
                                label { r#for: "slskd-api-key", class: LABEL_CLASS, "{t.settings_slskd_api_key_label()}" }
                                SecretInput {
                                    id: "slskd-api-key",
                                    value: slskd_api_key(),
                                    oninput: move |v: String| {
                                        if !v.trim().is_empty() {
                                            clear_slskd_api_key.set(false);
                                        }
                                        slskd_api_key.set(v);
                                    },
                                    aria_describedby: "slskd-key-hint",
                                    mono: true,
                                }
                                p { id: "slskd-key-hint", class: "mt-1.5 text-[12.5px] leading-[1.45] text-beet-text-secondary",
                                    if clear_slskd_api_key() {
                                        span { class: "text-beet-gold", "{t.settings_slskd_key_clear_placeholder()}" }
                                    } else if slskd_api_key_configured() {
                                        "{t.settings_slskd_key_configured_placeholder()}"
                                    } else {
                                        "{t.settings_slskd_key_enter_placeholder()}"
                                    }
                                }
                                if slskd_api_key_configured() {
                                    label {
                                        r#for: "clear-slskd-api-key",
                                        class: "flex items-center gap-2 min-h-[44px] text-[12.5px] text-beet-text-secondary cursor-pointer",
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
                                        "{t.settings_slskd_clear_key()}"
                                    }
                                }
                            }
                        }

                        div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-3 pt-1",
                            p { class: "text-[12.5px] text-beet-text-tertiary leading-[1.4]",
                                "{t.settings_slskd_hint()}"
                            }
                            button {
                                r#type: "submit",
                                class: PRIMARY_BUTTON_CLASS,
                                disabled: saving(),
                                if saving() { "{t.settings_common_saving()}" } else { "{t.settings_slskd_save_btn()}" }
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
    let t = use_i18n();
    let auth = use_auth();
    let health = use_system_health();

    let (navi_dot, navi_summary) = match auth.navidrome_status() {
        NavidromeStatus::Connected => ("bg-beet-leaf-solid", t.settings_status_connected()),
        NavidromeStatus::InvalidCredentials => {
            ("bg-beet-gold", t.settings_services_navidrome_invalid())
        }
        NavidromeStatus::Offline => (
            "bg-beet-crimson-text",
            t.settings_services_navidrome_offline(),
        ),
        NavidromeStatus::NotLinked => ("bg-beet-gold", t.settings_services_navidrome_not_linked()),
        NavidromeStatus::Unknown => (
            "bg-beet-text-tertiary",
            t.settings_services_not_configured(),
        ),
    };
    let importer = health.importer();
    let beets = beets_row_in(&importer, t);
    let has_beets_details = !importer.issues.is_empty() || !importer.facts.is_empty();

    rsx! {
        SettingsSection {
            title: t.settings_services_title(),
            SettingList {
                SettingRow { stack: true,
                    ConnectionStatusRow {
                        label: "Navidrome",
                        dot_class: navi_dot,
                        summary: navi_summary,
                        note: if auth.navidrome_status() == NavidromeStatus::Connected {
                            t.home_checklist_navidrome_ready().to_string()
                        } else {
                            t.settings_services_navidrome_note().to_string()
                        },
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
        let key = crate::opening_tag(&html, "id=\"slskd-api-key\"");
        assert!(key.contains("aria-describedby=\"slskd-key-hint\""), "{key}");
        assert!(!key.contains("placeholder="), "{key}");
        assert!(
            html.contains("Leave blank to keep the saved key."),
            "{html}"
        );
    }

    #[test]
    fn service_rows_only_report_their_own_status() {
        let mut dom = VirtualDom::new(|| {
            let user = use_signal(|| {
                Some(api::auth::AuthResponse {
                    username: "ann".into(),
                    user_id: "u1".into(),
                    navidrome_status: NavidromeStatus::Connected,
                    role: Default::default(),
                    rename_allowed: false,
                    password_change_required: false,
                })
            });
            let state = use_signal(shared::system::SystemHealth::default);
            let loaded = use_signal(|| false);
            use_context_provider(|| crate::auth::Auth::new(user));
            use_context_provider(|| crate::Health::new(state, loaded));
            rsx! { ConnectionStatusPanel {} }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Music server and importer"));
        assert!(html.contains("Connected") && html.contains("Beets"));
        assert!(!html.contains("Set NAVIDROME_URL"));
        assert!(!html.contains("All nominal") && !html.contains("Service Status"));
    }
}
