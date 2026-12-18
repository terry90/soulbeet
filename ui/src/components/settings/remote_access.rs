use api::connections::{LoggedRequest, RemoteAccess};
use api::get_remote_access;
use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::connected_apps::use_browser_origin;
use super::panel::{
    utc_time, BadgeTone, LoadError, Loading, SectionTitle, SettingBadge, SettingList,
    SettingsSection,
};
use crate::auth::use_auth;
use crate::friendly_error;

const CELL_CLASS: &str = "px-3 py-2 align-top";

/// Admin-only panel: the address Soulful derives for the page's own request,
/// what keeps MCP clients from connecting there, and the latest connection
/// requests.
#[component]
pub fn RemoteAccessPanel() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let origin = use_browser_origin();
    // Starts once the browser has given its origin.
    let mut access = use_resource(move || async move {
        let origin = origin();
        if origin.is_empty() {
            return None;
        }
        Some(auth.call(get_remote_access(origin)).await)
    });

    let has_warnings = matches!(
        &*access.read(),
        Some(Some(Ok(a))) if a.base_problem.is_some() || !a.advice.is_empty()
    );

    rsx! {
        SettingsSection {
            title: t.settings_remote_title(),
            header_right: Some(if has_warnings {
                rsx! { SettingBadge { label: t.settings_remote_badge_check_proxy(), tone: BadgeTone::Gold, dot: true } }
            } else {
                rsx! { SettingBadge { label: t.settings_remote_badge_diagnostics(), tone: BadgeTone::Muted } }
            }),
            SettingList {
                details { open: has_warnings, class: "group",
                    summary { class: "list-none [&::-webkit-details-marker]:hidden cursor-pointer select-none px-4 sm:px-5 py-4 flex items-center justify-between gap-4 text-[13.5px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors",
                        span { "{t.settings_remote_summary()}" }
                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                            "{t.settings_remote_toggle_log()}"
                        }
                    }
                    div { class: "px-4 sm:px-5 py-4 border-t border-beet-border-subtle",
                        match &*access.read() {
                            None | Some(None) => rsx! { Loading {} },
                            Some(Some(Err(e))) => rsx! {
                                LoadError { message: friendly_error(e), on_retry: move |_| access.restart() }
                            },
                            Some(Some(Ok(a))) => rsx! { RemoteAccessView { access: a.clone() } },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RemoteAccessView(access: RemoteAccess) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "text-[13px] leading-[1.4] text-beet-text-primary space-y-1 mb-4",
            match (&access.derived_base, &access.base_problem) {
                (Some(base), _) => rsx! { p { "{t.settings_remote_sees_request_at(base)}" } },
                (None, Some(problem)) => rsx! {
                    p { class: "text-beet-crimson-text", "{t.settings_remote_cannot_tell_address(problem)}" }
                },
                (None, None) => rsx! {},
            }
            p { class: "text-[12px] tabular-nums-mono text-beet-text-tertiary",
                "{t.settings_remote_host_scheme_from(&access.host_from, &access.scheme_from)}"
            }
        }
        if !access.advice.is_empty() {
            ul { class: "list-disc pl-4 space-y-2 text-[13px] leading-[1.4] text-beet-gold mb-6",
                for line in access.advice {
                    li { "{line}" }
                }
            }
        }
        SectionTitle { title: t.settings_remote_latest_requests() }
        if access.recent.is_empty() {
            p { class: "text-[13px] leading-[1.4] text-beet-text-tertiary",
                "{t.settings_remote_no_requests()}"
            }
        } else {
            div { class: "overflow-x-auto rounded-[8px] bg-beet-sunken/40 border border-beet-border-subtle",
                table { class: "w-full text-[12px] tabular-nums-mono text-beet-text-secondary text-left",
                    thead { class: "text-[11px] font-semibold text-beet-text-tertiary bg-beet-sunken/40 border-b border-beet-border-subtle",
                        tr {
                            for heading in [
                                t.settings_remote_col_time(),
                                t.settings_remote_col_request(),
                                t.settings_remote_col_address(),
                                t.settings_remote_col_from(),
                                t.settings_remote_col_headers(),
                                t.settings_remote_col_status(),
                            ] {
                                th { class: CELL_CLASS, "{heading}" }
                            }
                        }
                    }
                    tbody {
                        for request in access.recent {
                            RequestRow { request }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RequestRow(request: LoggedRequest) -> Element {
    let t = use_i18n();
    let headers = [
        ("Host", &request.host_header),
        ("X-Forwarded-Host", &request.x_forwarded_host),
        ("X-Forwarded-Proto", &request.x_forwarded_proto),
        ("Forwarded", &request.forwarded),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.as_ref().map(|v| format!("{name}: {v}")))
    .collect::<Vec<_>>();
    let address = match (&request.base, &request.base_problem) {
        (Some(base), _) => base.clone(),
        (None, Some(problem)) => problem.clone(),
        (None, None) => String::new(),
    };
    let time = utc_time(request.at, "%Y-%m-%d %H:%M:%S");
    let status = match request.status {
        Some(status) => status.to_string(),
        None => t.settings_remote_no_answer().to_string(),
    };

    rsx! {
        tr { class: "border-t border-beet-border-subtle",
            td { class: "{CELL_CLASS} whitespace-nowrap text-beet-text-tertiary", "{time}" }
            td { class: "{CELL_CLASS} break-all text-beet-text-primary", "{request.method} {request.path}" }
            td { class: "{CELL_CLASS} break-all", "{address}" }
            td { class: CELL_CLASS, "{t.settings_remote_host_scheme_from(&request.host_from, &request.scheme_from)}" }
            td { class: "{CELL_CLASS} break-all",
                for header in headers {
                    div { "{header}" }
                }
            }
            td { class: CELL_CLASS,
                "{status}"
                if let Some(refusal) = &request.refusal {
                    div { class: "text-beet-gold mt-1", "{refusal}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_access_lists_advice_and_requests() {
        let access = RemoteAccess {
            derived_base: Some("http://192.168.1.5:9765".into()),
            base_problem: None,
            host_from: "host".into(),
            scheme_from: "local_host_is_http".into(),
            advice: vec!["MCP clients cannot use this address: it is plain http.".into()],
            recent: vec![
                LoggedRequest {
                    at: 1_800_000_000,
                    method: "GET".into(),
                    path: "/.well-known/oauth-protected-resource/mcp".into(),
                    base: Some("http://192.168.1.5:9765".into()),
                    base_problem: None,
                    host_from: "host".into(),
                    scheme_from: "local_host_is_http".into(),
                    host_header: Some("192.168.1.5:9765".into()),
                    x_forwarded_host: None,
                    x_forwarded_proto: None,
                    forwarded: None,
                    status: Some(403),
                    refusal: Some("https_required".into()),
                },
                LoggedRequest {
                    at: 1_800_000_000,
                    method: "GET".into(),
                    path: "/oauth/authorize".into(),
                    base: Some("https://music.example.com".into()),
                    base_problem: None,
                    host_from: "host".into(),
                    scheme_from: "named_host_is_https".into(),
                    host_header: Some("music.example.com".into()),
                    x_forwarded_host: None,
                    x_forwarded_proto: None,
                    forwarded: None,
                    status: None,
                    refusal: None,
                },
            ],
        };
        let mut dom = VirtualDom::new_with_props(
            |access: RemoteAccess| rsx! { RemoteAccessView { access } },
            access,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        for text in [
            "http://192.168.1.5:9765",
            "host from host, scheme from local_host_is_http",
            "MCP clients cannot use this address: it is plain http.",
            "/.well-known/oauth-protected-resource/mcp",
            "403",
            "https_required",
            "Host: 192.168.1.5:9765",
            "no answer: the client left first",
        ] {
            assert!(html.contains(text), "{text}");
        }
    }
}
