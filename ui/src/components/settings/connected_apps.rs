use api::connections::ConnectedApp;
use api::{get_connected_apps, revoke_connected_app, set_app_deletion, set_grant_allow_admin};
use dioxus::prelude::*;
use shared::navidrome::DAILY_APP_DELETIONS;

use super::panel::{
    utc_time, BadgeTone, LoadError, Loading, Messages, SettingBadge, SettingList, SettingRow,
    SettingsSection, FORM_SECONDARY_BUTTON_CLASS, REMOVE_BUTTON_CLASS,
};
use super::toggle::Toggle;
use crate::auth::use_auth;
use crate::components::error_display::current_translator;
use crate::components::mcp_access::{copy_text_to_clipboard, load_access, Access};
use crate::{friendly_error, use_i18n, ConfirmModal};

/// The page's origin, `https://music.example.com`. Empty until the first
/// effect runs, which happens only in the browser, so the server render and
/// the hydrated page agree.
pub(super) fn use_browser_origin() -> Signal<String> {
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

/// Shown to every user: the apps they connected. An admin sees every user's.
#[component]
pub fn ConnectedAppsPanel() -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut access = use_resource(load_access);
    let status = access.read().clone();
    let endpoint = match &status {
        Some(Access::Ready(url) | Access::Local(url)) => Some(url.clone()),
        _ => None,
    };
    let mut apps = use_resource(move || async move { auth.call(get_connected_apps()).await });
    let mut error = use_signal(String::new);
    // The app whose switch is being saved, from the click until the list is read again: its box
    // takes no click meanwhile, so a second one sends nothing.
    let mut saving = use_signal(|| None::<String>);
    use_effect(move || {
        // The list is read again after every change (finish), and only then does the box show
        // the stored value: Resource::restart keeps the old list until the new one is set.
        if apps.read().is_some() {
            saving.set(None);
        }
    });

    // Every change reloads the list, so it shows what the server holds.
    let mut finish = move |result: Result<(), ServerFnError>| {
        match result {
            Ok(()) => error.set(String::new()),
            Err(e) => error.set(friendly_error(&e)),
        }
        apps.restart();
    };

    let active_count = apps
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(Vec::len);

    rsx! {
        SettingsSection {
            title: t.settings_apps_title(),
            header_right: active_count.map(|n| rsx! {
                SettingBadge {
                    label: t.settings_apps_active_count(n as u64),
                    tone: if n > 0 { BadgeTone::Leaf } else { BadgeTone::Muted },
                    mono: true,
                }
            }),
            Messages { error: error() }
            SettingList {
                match &status {
                    None => rsx! { SettingRow { Loading {} } },
                    Some(Access::Ready(_)) => rsx! {},
                    Some(local @ Access::Local(_)) => rsx! {
                        SettingRow { "{local.notice(t)}" }
                    },
                    Some(problem) => rsx! {
                        SettingRow { stack: true,
                            LoadError {
                                message: problem.notice(t).to_owned(),
                                on_retry: move |_| access.restart(),
                            }
                        }
                    },
                }
                match &*apps.read() {
                    None => rsx! { SettingRow { Loading {} } },
                    Some(Err(e)) => rsx! {
                        SettingRow { stack: true,
                            LoadError { message: friendly_error(e), on_retry: move |_| apps.restart() }
                        }
                    },
                    Some(Ok(list)) => rsx! {
                        AppList {
                            apps: list.clone(),
                            endpoint: endpoint.clone(),
                            is_admin: auth.is_admin(),
                            saving: saving(),
                            on_allow_delete: move |(grant_id, allowed): (String, bool)| {
                                saving.set(Some(grant_id.clone()));
                                spawn(async move { finish(auth.call(set_app_deletion(grant_id, allowed)).await) });
                            },
                            on_allow_admin: move |(grant_id, allowed): (String, bool)| {
                                saving.set(Some(grant_id.clone()));
                                spawn(async move { finish(auth.call(set_grant_allow_admin(grant_id, allowed)).await) });
                            },
                            on_disconnect: move |grant_id: String| {
                                spawn(async move { finish(auth.call(revoke_connected_app(grant_id)).await) });
                            },
                        }
                    },
                }
            }
        }
    }
}

/// An app waiting for the user's yes: to disconnect it, or to let it delete music.
#[derive(Clone, PartialEq)]
struct PendingApp {
    grant_id: String,
    app_host: String,
}

/// Whether changing the switch from `was_allowed` asks first. Turning it on
/// does, since it is the one gate of every deletion an app can make; turning
/// it off does not.
fn needs_confirmation(was_allowed: bool) -> bool {
    !was_allowed
}

/// What turning file management on for `app_host` lets it do, asked before it is turned on:
/// everything the switch opens, including moving and re-tagging tracks, the two deletions that
/// need no preview, and the daily deletion limit shared by every app of the user.
fn enable_deletion_message(app_host: &str) -> String {
    current_translator().settings_apps_enable_deletion_confirm(app_host, DAILY_APP_DELETIONS)
}

fn enable_admin_message(app_host: &str) -> String {
    current_translator().settings_apps_enable_admin_confirm(app_host)
}

/// Keep grant controls available even when the OAuth endpoint is unavailable.
#[component]
fn AppList(
    apps: Vec<ConnectedApp>,
    endpoint: Option<String>,
    is_admin: bool,
    saving: Option<String>,
    on_allow_delete: EventHandler<(String, bool)>,
    on_allow_admin: EventHandler<(String, bool)>,
    on_disconnect: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let mut pending = use_signal(|| None::<PendingApp>);
    let mut pending_enable = use_signal(|| None::<PendingApp>);
    let mut pending_enable_admin = use_signal(|| None::<PendingApp>);
    let mut copied = use_signal(|| false);
    let mut copy_failed = use_signal(|| false);

    rsx! {
        // Remote MCP endpoint row
        if let Some(mcp_url) = endpoint.as_ref() {
            SettingRow { stack: true,
                div { class: "min-w-0 space-y-1",
                    p { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_apps_mcp_endpoint_title()}" }
                    p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45]",
                        "{t.settings_apps_mcp_endpoint_desc()}"
                    }
                }
                div { class: "flex flex-col sm:flex-row sm:items-center gap-2 w-full min-w-0",
                    div { class: "flex-1 min-w-0 flex items-center min-h-[44px] px-3 py-1.5 rounded-[8px] bg-beet-sunken border border-beet-border-subtle tabular-nums-mono text-[12px] text-beet-text-primary",
                        span { class: "min-w-0 [overflow-wrap:anywhere]", "{mcp_url}" }
                    }
                    button {
                        r#type: "button",
                        class: FORM_SECONDARY_BUTTON_CLASS,
                        onclick: {
                            let url_copy = mcp_url.clone();
                            move |_| {
                                let url = url_copy.clone();
                                spawn(async move {
                                    let ok = copy_text_to_clipboard(&url).await;
                                    copied.set(ok);
                                    copy_failed.set(!ok);
                                });
                            }
                        },
                        if copied() { "{t.settings_common_copied()}" } else { "{t.settings_common_copy()}" }
                    }
                }
            }
        }

        if copy_failed() {
            SettingRow { p { role: "alert", "{t.home_onboarding_mcp_copy_failed()}" } }
        }
        if apps.is_empty() {
            if let Some(mcp_url) = endpoint.as_deref() {
                SettingRow {
                    p { class: "text-[13px] text-beet-text-secondary leading-[1.45]",
                        "{t.settings_apps_empty(mcp_url)}"
                    }
                }
            }
        } else {
            ul { class: "divide-y divide-beet-border-subtle",
                for app in apps {
                    li { key: "{app.grant_id}", class: "px-5 py-4 flex flex-col gap-3",
                        div { class: "flex justify-between items-start flex-wrap gap-3",
                        div { class: "min-w-0 flex-1 space-y-1",
                            div { class: "flex flex-wrap items-center gap-2",
                                span { class: "text-[14px] font-semibold text-beet-text-primary font-display", "{app.app_host}" }
                                if let Some(owner) = &app.owner {
                                    span { class: "text-[12.5px] text-beet-text-tertiary", "({owner})" }
                                }
                                if !app.mine && app.allow_admin {
                                    SettingBadge { label: t.settings_apps_badge_admin_access(), tone: BadgeTone::Accent }
                                }
                            }
                            if let Some(name) = &app.client_name {
                                p { class: "text-[12.5px] text-beet-text-secondary", "{t.settings_apps_client_name(name)}" }
                            }
                            p { class: "text-[12px] tabular-nums-mono text-beet-text-tertiary",
                                match app.last_used_at {
                                    Some(at) => t.settings_apps_last_used(utc_time(at, "%Y-%m-%d")),
                                    None => t.settings_apps_never_used().to_string(),
                                }
                            }
                        }
                        button {
                            r#type: "button",
                            class: REMOVE_BUTTON_CLASS,
                            onclick: {
                                let asked = PendingApp {
                                    grant_id: app.grant_id.clone(),
                                    app_host: app.app_host.clone(),
                                };
                                move |_| pending.set(Some(asked.clone()))
                            },
                            "{t.settings_apps_disconnect()}"
                        }
                    }
                    if app.mine {
                        div { class: "flex flex-col sm:flex-row sm:items-center gap-3 sm:gap-6 pt-1",
                            div { class: "flex items-center gap-2.5",
                                Toggle {
                                    on: app.allow_delete,
                                    on_class: "bg-beet-leaf-solid",
                                    aria_label: t.settings_apps_allow_delete_label(),
                                    disabled: saving.as_deref() == Some(app.grant_id.as_str()),
                                    onclick: {
                                        let asked = PendingApp {
                                            grant_id: app.grant_id.clone(),
                                            app_host: app.app_host.clone(),
                                        };
                                        let was_allowed = app.allow_delete;
                                        move |_| {
                                            if needs_confirmation(was_allowed) {
                                                pending_enable.set(Some(asked.clone()));
                                            } else {
                                                on_allow_delete.call((asked.grant_id.clone(), false));
                                            }
                                        }
                                    },
                                }
                                span { class: "text-[13px] text-beet-text-secondary",
                                    "{t.settings_apps_allow_delete_label()}"
                                }
                            }
                            if is_admin {
                                div { class: "flex items-center gap-2.5",
                                    Toggle {
                                        on: app.allow_admin,
                                        on_class: "bg-beet-accent-solid",
                                        aria_label: t.settings_apps_allow_admin_label(),
                                        disabled: saving.as_deref() == Some(app.grant_id.as_str()),
                                        onclick: {
                                            let asked = PendingApp {
                                                grant_id: app.grant_id.clone(),
                                                app_host: app.app_host.clone(),
                                            };
                                            let was_allowed = app.allow_admin;
                                            move |_| {
                                                if needs_confirmation(was_allowed) {
                                                    pending_enable_admin.set(Some(asked.clone()));
                                                } else {
                                                    on_allow_admin.call((asked.grant_id.clone(), false));
                                                }
                                            }
                                        },
                                    }
                                    span { class: "text-[13px] text-beet-text-secondary",
                                        "{t.settings_apps_allow_admin_label()}"
                                    }
                                }
                            }
                            }
                        }
                    }
                }
            }
        }
        if let Some(asked) = pending_enable() {
            ConfirmModal {
                message: enable_deletion_message(&asked.app_host),
                confirm_label: t.settings_apps_allow_delete_confirm_btn(),
                danger: true,
                on_confirm: move |_| {
                    pending_enable.set(None);
                    on_allow_delete.call((asked.grant_id.clone(), true));
                },
                on_cancel: move |_| {
                    pending_enable.set(None);
                },
            }
        }
        if let Some(asked) = pending_enable_admin() {
            ConfirmModal {
                message: enable_admin_message(&asked.app_host),
                confirm_label: t.settings_apps_allow_admin_confirm_btn(),
                danger: true,
                on_confirm: move |_| {
                    pending_enable_admin.set(None);
                    on_allow_admin.call((asked.grant_id.clone(), true));
                },
                on_cancel: move |_| {
                    pending_enable_admin.set(None);
                },
            }
        }
        if let Some(asked) = pending() {
            ConfirmModal {
                message: t.settings_apps_disconnect_confirm(&asked.app_host),
                confirm_label: t.settings_apps_disconnect(),
                danger: true,
                on_confirm: move |_| {
                    pending.set(None);
                    on_disconnect.call(asked.grant_id.clone());
                },
                on_cancel: move |_| pending.set(None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(apps: Vec<ConnectedApp>, endpoint: &str) -> String {
        render_with(apps, endpoint, false, None)
    }

    /// render, with the switch of grant `saving` being saved.
    fn render_saving(apps: Vec<ConnectedApp>, endpoint: &str, saving: Option<&str>) -> String {
        render_with(apps, endpoint, false, saving)
    }

    fn render_with(
        apps: Vec<ConnectedApp>,
        endpoint: &str,
        is_admin: bool,
        saving: Option<&str>,
    ) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(apps, endpoint, is_admin, saving): (
                Vec<ConnectedApp>,
                String,
                bool,
                Option<String>,
            )| {
                rsx! {
                    AppList {
                        apps,
                        endpoint: (!endpoint.is_empty()).then_some(endpoint),
                        is_admin,
                        saving,
                        on_allow_delete: |_| {},
                        on_allow_admin: |_| {},
                        on_disconnect: |_| {},
                    }
                }
            },
            (
                apps,
                endpoint.to_string(),
                is_admin,
                saving.map(str::to_string),
            ),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn app(
        mine: bool,
        owner: Option<&str>,
        allow_delete: bool,
        last_used_at: Option<i64>,
    ) -> ConnectedApp {
        ConnectedApp {
            grant_id: "g1".into(),
            app_host: "claude.ai".into(),
            client_name: Some("Claude".into()),
            owner: owner.map(Into::into),
            last_used_at,
            allow_delete,
            allow_admin: false,
            mine,
        }
    }

    #[test]
    fn turning_deletion_on_asks_and_turning_it_off_does_not() {
        assert!(needs_confirmation(false));
        assert!(!needs_confirmation(true));
    }

    #[test]
    fn turning_deletion_on_asks_with_the_apps_name() {
        assert_eq!(
            enable_deletion_message("claude.ai"),
            "Let claude.ai manage library files (delete, move between folders, and re-tag)? Before deleting, moving or re-tagging tracks it has to ask you first. While this is on it can also run your rating sync, which deletes the songs you rated 1 star when auto-delete is on, and keep a discovery track, which replaces an earlier copy of the song. Deletions are limited to at most 100 tracks in any 24 hours, for all your connected apps together. Deleted files cannot be restored."
        );
    }

    #[test]
    fn an_app_row_shows_its_host_name_and_switch() {
        // 1_800_000_000 is 2027-01-15T08:00:00Z
        let html = render(
            vec![app(true, None, true, Some(1_800_000_000))],
            "https://music.example.com/mcp",
        );
        // dioxus-ssr escapes text with askama_escape (dioxus-ssr 0.7.4 src/renderer.rs:197),
        // which writes a quote as &#34; (askama_escape 0.13.0 src/html.rs:64,113)
        for text in [
            "claude.ai",
            "Client: Claude",
            "Last used 2027-01-15",
            "Allow managing library files (delete, move, re-tag)",
            "aria-checked=\"true\"",
            "Disconnect",
        ] {
            assert!(html.contains(text), "{text}");
        }
    }

    #[test]
    fn the_switch_being_saved_takes_no_click() {
        let apps = || vec![app(true, None, false, None)];
        let html = render_saving(apps(), "https://music.example.com/mcp", Some("g1"));
        let switch_el = crate::opening_tag(&html, "role=\"switch\"");
        assert!(switch_el.contains("disabled=true"), "{switch_el}");
        let html = render(apps(), "https://music.example.com/mcp");
        let switch_el = crate::opening_tag(&html, "role=\"switch\"");
        assert!(!switch_el.contains("disabled=true"), "{switch_el}");
    }

    #[test]
    fn another_users_app_has_no_switch_for_the_admin() {
        let html = render(
            vec![app(false, Some("bob"), false, None)],
            "https://music.example.com/mcp",
        );
        assert!(
            html.contains("(bob)") && html.contains("Never used") && html.contains("Disconnect")
        );
        assert!(!html.contains("Allow managing library files (delete, move, re-tag)"));
    }

    #[test]
    fn unavailable_address_never_offers_a_relative_mcp_url() {
        let html = render(vec![], "");
        assert!(!html.contains("/mcp"));
        assert!(!html.contains("Copy"));
        let grants = render(vec![app(true, None, false, None)], "");
        assert!(grants.contains("Disconnect"));
    }

    #[test]
    fn no_apps_says_how_to_connect_one() {
        let html = render(vec![], "https://music.example.com/mcp");
        assert!(html.contains(
            "No app is connected. Add https://music.example.com/mcp as a remote MCP server in your AI assistant to connect one."
        ));
    }

    #[test]
    fn admin_sees_admin_library_access_toggle_on_own_apps_only() {
        let mut own = app(true, None, false, None);
        own.allow_admin = true;
        let html_user = render_with(
            vec![own.clone()],
            "https://music.example.com/mcp",
            false,
            None,
        );
        assert!(!html_user.contains("Admin library access (all users"));
        let html_admin = render_with(vec![own], "https://music.example.com/mcp", true, None);
        assert!(html_admin.contains("Admin library access (all users&#39; folders)"));

        let other = app(false, Some("bob"), false, None);
        let html_other = render_with(vec![other], "https://music.example.com/mcp", true, None);
        assert!(!html_other.contains("Admin library access (all users"));
    }
}
