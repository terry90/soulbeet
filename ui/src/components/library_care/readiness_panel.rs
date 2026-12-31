//! Service status in Account and System settings.

use dioxus::prelude::*;
use shared::system::{ReadinessCheckItem, ReadinessSeverity, SystemReadiness};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    friendly_error, use_auth, ChangingWords, IconArrowRight, IconCheck, IconChevronDown,
    IconChevronUp, IconLoader, IconRefreshCw, IconShieldAlert, IconShieldCheck, IconSparkles,
};

fn severity_badge(t: Translator, severity: ReadinessSeverity) -> (&'static str, &'static str) {
    match severity {
        ReadinessSeverity::Ready => (
            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
            t.care_readiness_ready(),
        ),
        ReadinessSeverity::Optional => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.care_readiness_optional(),
        ),
        ReadinessSeverity::Attention => (
            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
            t.care_readiness_attention(),
        ),
        ReadinessSeverity::ActionNeeded => (
            "bg-beet-crimson-surface border-beet-crimson-text/35 text-beet-crimson-text",
            t.care_readiness_action(),
        ),
    }
}

fn localize_check(t: Translator, item: &mut ReadinessCheckItem) {
    if let (Some(route), Some(label)) = (&item.action_route, &mut item.action_label) {
        let translated = match route.as_str() {
            "/settings?tab=account" => t.settings_readiness_action_open_account(),
            "/settings?tab=connections" => t.settings_readiness_action_open_connections(),
            "/settings?tab=users" => t.settings_readiness_action_open_users(),
            "/settings?tab=library" => t.settings_tab_library(),
            _ => label.as_str(),
        };
        *label = translated.to_string();
    }
    if item.id == "library_paths" {
        item.title = t.settings_readiness_item_library_paths_title().into();
        match item.severity {
            ReadinessSeverity::Ready => {
                item.summary = t.settings_readiness_item_library_paths_ready().into();
            }
            ReadinessSeverity::Attention => {
                item.summary = t.settings_readiness_item_library_paths_attention().into();
                item.impact = None;
                item.fix_hint = Some(t.settings_readiness_item_library_paths_hint().into());
            }
            _ => {}
        }
    } else if item.id == "music_server" {
        item.title = t.settings_readiness_item_music_server_title().into();
        match item.severity {
            ReadinessSeverity::Ready => {
                item.summary = t.settings_readiness_item_music_server_ready().into();
            }
            ReadinessSeverity::ActionNeeded => {
                item.summary = t.settings_readiness_item_music_server_action().into();
                item.impact = Some(t.settings_readiness_item_music_server_impact().into());
                item.fix_hint = Some(t.settings_readiness_item_music_server_hint().into());
            }
            _ => {}
        }
    }
}

#[component]
pub fn SystemReadinessPanel(
    #[props(default)] is_admin: bool,
    #[props(default)] on_navigate_route: Option<EventHandler<String>>,
) -> Element {
    let auth = use_auth();
    let owner = use_memo(move || auth.user_id());
    let mut readiness = use_resource(move || async move {
        let user = owner();
        let data = auth
            .call(api::get_system_readiness())
            .await
            .map_err(|error| friendly_error(&error));
        (user, data)
    });

    let Some(user) = owner() else {
        return rsx! {};
    };
    let result = readiness
        .read()
        .as_ref()
        .filter(|(id, _)| id.as_ref() == Some(&user))
        .map(|(_, data)| data.clone());

    rsx! {
        ReadinessReport {
            key: "{user}",
            is_admin,
            result,
            loading: readiness.state().cloned() != UseResourceState::Ready,
            on_recheck: move |_| readiness.restart(),
            on_navigate_route,
        }
    }
}

#[component]
fn ReadinessReport(
    is_admin: bool,
    result: Option<Result<SystemReadiness, String>>,
    loading: bool,
    on_recheck: EventHandler<()>,
    on_navigate_route: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let mut show_all = use_signal(|| false);
    let mut show_tech = use_signal(|| false);
    let (mut current, error) = match result {
        Some(Ok(report)) if !report.checks.is_empty() => (Some(report), None),
        Some(Ok(_)) | None => (None, None),
        Some(Err(message)) => (None, Some(message)),
    };
    let mut has_details = false;
    if let Some(report) = current.as_mut() {
        for item in &mut report.checks {
            localize_check(t, item);
        }
        report
            .checks
            .sort_by_key(|check| std::cmp::Reverse(check.severity));
        has_details = report
            .checks
            .iter()
            .any(|check| check.severity < ReadinessSeverity::Attention);
    }
    let overall = current.as_ref().map(|report| report.overall);
    let (overall_cls, overall_title) = if loading {
        (
            "text-beet-text-secondary",
            t.care_readiness_checking_title(),
        )
    } else if current.is_none() {
        ("text-beet-crimson-text", t.care_readiness_failed())
    } else {
        match overall {
            Some(ReadinessSeverity::ActionNeeded) => {
                ("text-beet-crimson-text", t.care_readiness_action())
            }
            Some(ReadinessSeverity::Attention) => ("text-beet-gold", t.care_readiness_warn_title()),
            _ => ("text-beet-leaf-text", t.care_readiness_good_title()),
        }
    };
    let has_tech_details = is_admin
        && current
            .as_ref()
            .is_some_and(|r| r.checks.iter().any(|c| c.technical_detail.is_some()));

    rsx! {
        section { class: "flex flex-col gap-[12px] rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-[16px] sm:px-[20px]",
            div { class: "flex flex-wrap items-center justify-between gap-[12px]",
                div { class: "flex flex-wrap items-center gap-x-[12px] gap-y-[4px] min-w-0",
                    h2 { class: "text-[16px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "{t.care_readiness_title()}"
                    }
                    span { role: "status", class: "inline-flex items-center gap-[8px] text-[13px] {overall_cls}",
                        if loading {
                            IconLoader { size: 14 }
                        } else if current.is_none() || overall.is_some_and(|s| s >= ReadinessSeverity::Attention) {
                            IconShieldAlert { size: 14 }
                        } else {
                            IconShieldCheck { size: 14 }
                        }
                        "{overall_title}"
                    }
                }
                div { class: "flex flex-wrap items-center -m-[12px]",
                    if has_details {
                        button {
                            r#type: "button",
                            aria_expanded: if show_all() { "true" } else { "false" },
                            class: "inline-flex items-center gap-[8px] min-h-[44px] px-[12px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
                            onclick: move |_| show_all.toggle(),
                            if show_all() {
                                IconChevronUp { size: 14 }
                            } else {
                                IconChevronDown { size: 14 }
                            }
                            ChangingWords {
                                words: vec![t.settings_common_show_details().into(), t.settings_common_hide_details().into()],
                                showing: if show_all() { t.settings_common_hide_details() } else { t.settings_common_show_details() },
                            }
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: loading,
                        class: "inline-flex items-center gap-[8px] min-h-[44px] px-[12px] rounded-[8px] hover:bg-beet-surface-high text-[13px] font-medium text-beet-text-primary disabled:opacity-50 transition-colors cursor-pointer",
                        onclick: move |_| on_recheck.call(()),
                        IconRefreshCw { size: 14 }
                        span { "{t.care_readiness_recheck()}" }
                    }
                }
            }

            if let Some(err) = error.filter(|_| !loading) {
                div { role: "alert", class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[13px] text-beet-crimson-text",
                    "{err}"
                }
            } else if let Some(report) = current {
                div { class: "space-y-2.5 empty:hidden",
                    for item in report.checks.iter().filter(|item| show_all() || item.severity >= ReadinessSeverity::Attention) {
                        {
                            let (badge_cls, badge_text) = severity_badge(t, item.severity);
                            let action_route = item.action_route.clone();
                            let show_action = item.action_label.is_some()
                                && action_route.is_some()
                                && (!item.admin_only_fix || is_admin);
                            rsx! {
                                div {
                                    key: "{item.id}",
                                    class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 [overflow-wrap:anywhere]",
                                    div { class: "flex flex-wrap items-start justify-between gap-3 min-w-0",
                                        div { class: "min-w-0 flex-[1_1_20rem] space-y-1",
                                            div { class: "flex flex-wrap items-center gap-2",
                                                p { class: "text-[14px] font-semibold text-beet-text-primary",
                                                    "{item.title}"
                                                }
                                                span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold max-w-full {badge_cls}",
                                                    match item.severity {
                                                        ReadinessSeverity::Ready => rsx! { IconCheck { size: 10 } },
                                                        ReadinessSeverity::Optional => rsx! { IconSparkles { size: 10 } },
                                                        ReadinessSeverity::Attention | ReadinessSeverity::ActionNeeded => rsx! { IconShieldAlert { size: 10 } },
                                                    }
                                                    "{badge_text}"
                                                }
                                            }
                                            p { class: "text-[13px] text-beet-text-secondary leading-relaxed",
                                                "{item.summary}"
                                            }
                                            if let Some(impact) = item.impact.as_deref().filter(|s| !s.is_empty()) {
                                                p { class: "text-[12.5px] text-beet-text-secondary leading-relaxed",
                                                    "{impact}"
                                                }
                                            }
                                            if let Some(hint) = item.fix_hint.as_deref().filter(|s| !s.is_empty()) {
                                                p { class: "text-[12.5px] text-beet-text-secondary leading-relaxed",
                                                    "{hint}"
                                                }
                                            }
                                        }
                                        if show_action {
                                            if let (Some(label), Some(route_target), Some(nav_cb)) = (
                                                item.action_label.as_deref(),
                                                action_route,
                                                on_navigate_route,
                                            ) {
                                                button {
                                                    r#type: "button",
                                                    class: "inline-flex items-center justify-center gap-1 min-h-[44px] max-w-full px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[13px] font-medium text-beet-text-primary transition-colors cursor-pointer",
                                                    onclick: move |_| nav_cb.call(route_target.clone()),
                                                    span { "{label}" }
                                                    IconArrowRight { size: 12 }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if has_tech_details && (show_all() || report.checks.iter().any(|item| item.severity >= ReadinessSeverity::Attention)) {
                    div { class: "pt-1",
                        button {
                            r#type: "button",
                            aria_expanded: if show_tech() { "true" } else { "false" },
                            class: "inline-flex items-center gap-1.5 min-h-[44px] text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary transition-colors cursor-pointer",
                            onclick: move |_| show_tech.toggle(),
                            if show_tech() {
                                IconChevronUp { size: 14 }
                                span { "{t.care_readiness_hide_admin()}" }
                            } else {
                                IconChevronDown { size: 14 }
                                span { "{t.care_readiness_show_admin()}" }
                            }
                        }
                        if show_tech() {
                            div { class: "mt-2.5 rounded-[10px] bg-beet-sunken border border-beet-border-subtle p-3 space-y-2",
                                for item in report.checks.iter() {
                                    if let Some(detail) = item.technical_detail.as_deref() {
                                        div {
                                            key: "tech-{item.id}",
                                            class: "space-y-0.5",
                                            p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                                "{item.title}"
                                            }
                                            p { class: "tabular-nums-mono text-[12px] text-beet-text-secondary break-all",
                                                "{detail}"
                                            }
                                        }
                                    }
                                }
                            }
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
    use crate::components::simple::{click, listeners};

    fn item(name: &str, severity: ReadinessSeverity) -> ReadinessCheckItem {
        ReadinessCheckItem {
            id: name.into(),
            title: name.into(),
            severity,
            summary: String::new(),
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        }
    }

    fn panel(checks: Vec<ReadinessCheckItem>, admin: bool) -> VirtualDom {
        let data = SystemReadiness {
            overall: ReadinessSeverity::worst_actionable(checks.iter().map(|item| item.severity)),
            checks,
            ..Default::default()
        };
        VirtualDom::new_with_props(
            |(data, admin): (SystemReadiness, bool)| {
                rsx! {
                    ReadinessReport {
                        is_admin: admin,
                        result: Some(Ok(data)),
                        loading: false,
                        on_recheck: |_| {},
                        on_navigate_route: |_| {},
                    }
                }
            },
            (data, admin),
        )
    }

    #[test]
    fn healthy_checks_are_available_in_one_disclosure() {
        let mut dom = panel(
            vec![
                item("Connected server", ReadinessSeverity::Ready),
                item("Optional extra", ReadinessSeverity::Optional),
            ],
            false,
        );
        let controls = listeners(&mut dom, "click");
        let text = dioxus_ssr::render(&dom);
        assert!(text.contains("Everything looks good"));
        assert!(!text.contains("Connected server") && !text.contains("Optional extra"));
        assert_eq!(controls.len(), 2);
        for button in controls {
            click(&mut dom, button);
        }
        let text = dioxus_ssr::render(&dom);
        assert!(text.contains("Connected server") && text.contains("Optional extra"));
    }

    #[test]
    fn show_issues_first_and_restrict_repairs_to_the_authorized_role() {
        let mut repair = item("Disconnected", ReadinessSeverity::ActionNeeded);
        repair.action_label = Some("Server fallback".into());
        repair.action_route = Some("/settings?tab=connections".into());
        repair.admin_only_fix = true;
        repair.technical_detail = Some("Diagnostic".into());
        let checks = vec![
            item("Connected server", ReadinessSeverity::Ready),
            item("Partial setup", ReadinessSeverity::Attention),
            repair,
        ];
        for admin in [false, true] {
            let mut dom = panel(checks.clone(), admin);
            dom.rebuild_in_place();
            let text = dioxus_ssr::render(&dom);
            assert!(text.find("Disconnected").unwrap() < text.find("Partial setup").unwrap());
            assert!(!text.contains("Connected server") && !text.contains("Diagnostic"));
            assert_eq!(text.contains("Open Connections"), admin);
            assert!(!text.contains("Server fallback"));
            assert_eq!(text.contains("Show admin technical details"), admin);
        }
    }

    #[test]
    fn folder_warning_explains_the_fix_before_its_admin_action() {
        let mut warning = item("library_paths", ReadinessSeverity::Attention);
        warning.action_label = Some("Server fallback".into());
        warning.action_route = Some("/settings?tab=users".into());
        warning.admin_only_fix = true;
        warning.impact = Some("Duplicate impact".into());
        let mut dom = panel(vec![warning], true);
        dom.rebuild_in_place();
        let text = dioxus_ssr::render(&dom);
        assert!(text.contains("Library folders"));
        assert!(!text.contains("Duplicate impact"));
        let hint = text.find("Match your library path").unwrap();
        assert!(hint < text.find("Open Users").unwrap());
    }

    #[test]
    fn empty_report_never_claims_success() {
        let mut dom = panel(vec![], false);
        dom.rebuild_in_place();
        let text = dioxus_ssr::render(&dom);
        assert!(!text.contains("Everything looks good"));
        assert!(text.contains("Re-check"));
    }
}
