//! Plain-English System Readiness checklist for `Settings > System & Health`.

use dioxus::prelude::*;
use shared::system::{ReadinessSeverity, SystemReadiness};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    friendly_error, use_auth, IconArrowRight, IconCheck, IconChevronDown, IconChevronUp,
    IconLoader, IconRefreshCw, IconShieldAlert, IconShieldCheck, IconSparkles,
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

/// Renders a calm, plain-English System Readiness checklist backed by `GET /api/system/readiness`.
/// Server-level technical diagnostics stay tucked inside a collapsible disclosure for admins.
#[component]
pub fn SystemReadinessPanel(
    #[props(default)] is_admin: bool,
    #[props(default)] on_navigate_route: Option<EventHandler<String>>,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut readiness = use_signal(|| None::<SystemReadiness>);
    let mut loading = use_signal(|| true);
    let mut error = use_signal(|| None::<String>);
    let mut show_tech = use_signal(|| false);
    let mut refresh_tick = use_signal(|| 0u64);
    let mut req_id = use_signal(|| 0u64);

    use_effect(move || {
        let _ = refresh_tick();
        let next_id = *req_id.peek() + 1;
        req_id.set(next_id);
        loading.set(true);
        error.set(None);
        spawn(async move {
            match auth.call(api::get_system_readiness()).await {
                Ok(data) => {
                    if *req_id.peek() == next_id {
                        readiness.set(Some(data));
                    }
                }
                Err(e) => {
                    if *req_id.peek() == next_id {
                        error.set(Some(friendly_error(&e)));
                    }
                }
            }
            if *req_id.peek() == next_id {
                loading.set(false);
            }
        });
    });

    let current = readiness();
    let (overall_pill_cls, overall_title, overall_desc) = match current.as_ref().map(|r| r.overall) {
        Some(ReadinessSeverity::Ready) | Some(ReadinessSeverity::Optional) => (
            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
            t.care_readiness_good_title(),
            t.care_readiness_good_body(),
        ),
        Some(ReadinessSeverity::Attention) => (
            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
            t.care_readiness_warn_title(),
            t.care_readiness_warn_body(),
        ),
        Some(ReadinessSeverity::ActionNeeded) => (
            "bg-beet-crimson-surface border-beet-crimson-text/35 text-beet-crimson-text",
            t.care_readiness_action(),
            t.care_readiness_action_body(),
        ),
        None => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.care_readiness_checking_title(),
            t.care_readiness_checking_body(),
        ),
    };

    let has_tech_details = is_admin
        && current
            .as_ref()
            .is_some_and(|r| r.checks.iter().any(|c| c.technical_detail.is_some()));

    rsx! {
        section { class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-5 space-y-4",
            div { class: "flex flex-wrap items-start justify-between gap-3",
                div { class: "min-w-0 space-y-1",
                    div { class: "flex flex-wrap items-center gap-2",
                        h2 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                            "{t.care_readiness_title()}"
                        }
                        span { class: "inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full border tabular-nums-mono text-[11px] font-semibold {overall_pill_cls}",
                            match current.as_ref().map(|r| r.overall) {
                                Some(ReadinessSeverity::Ready) | Some(ReadinessSeverity::Optional) => rsx! { IconShieldCheck { size: 12 } },
                                Some(ReadinessSeverity::Attention) | Some(ReadinessSeverity::ActionNeeded) => rsx! { IconShieldAlert { size: 12 } },
                                None => rsx! { IconLoader { size: 12 } },
                            }
                            "{overall_title}"
                        }
                    }
                    p { class: "text-[13px] text-beet-text-secondary",
                        "{overall_desc}"
                    }
                }
                button {
                    r#type: "button",
                    disabled: loading(),
                    class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-default hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary disabled:opacity-50 transition-colors cursor-pointer shrink-0",
                    onclick: move |_| refresh_tick += 1,
                    if loading() {
                        IconLoader { size: 13 }
                    } else {
                        IconRefreshCw { size: 13 }
                    }
                    span { "{t.care_readiness_recheck()}" }
                }
            }

            if let Some(err) = error() {
                div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[13px] text-beet-crimson-text",
                    "{err}"
                }
            } else if loading() && current.is_none() {
                div { class: "space-y-2",
                    for idx in 0..4 {
                        div {
                            key: "{idx}",
                            class: "h-16 rounded-[10px] bg-beet-surface border border-beet-border-subtle animate-pulse",
                        }
                    }
                }
            } else if let Some(report) = current {
                div { class: "space-y-2.5",
                    for item in report.checks.iter() {
                        {
                            let (badge_cls, badge_text) = severity_badge(t, item.severity);
                            let action_route = item.action_route.clone();
                            let show_action = item.action_label.is_some()
                                && action_route.is_some()
                                && (!item.admin_only_fix || is_admin);
                            rsx! {
                                div {
                                    key: "{item.id}",
                                    class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-2",
                                    div { class: "flex flex-wrap items-start justify-between gap-2 min-w-0",
                                        div { class: "min-w-0 flex-1 space-y-0.5",
                                            div { class: "flex flex-wrap items-center gap-2",
                                                p { class: "text-[14px] font-semibold text-beet-text-primary",
                                                    "{item.title}"
                                                }
                                                span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold shrink-0 {badge_cls}",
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
                                        }
                                        if show_action {
                                            if let (Some(label), Some(route_target), Some(nav_cb)) = (
                                                item.action_label.as_deref(),
                                                action_route,
                                                on_navigate_route,
                                            ) {
                                                button {
                                                    r#type: "button",
                                                    class: "inline-flex items-center gap-1 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[12px] font-medium text-beet-text-primary transition-colors cursor-pointer shrink-0",
                                                    onclick: move |_| nav_cb.call(route_target.clone()),
                                                    span { "{label}" }
                                                    IconArrowRight { size: 12 }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(impact) = item.impact.as_deref().filter(|s| !s.is_empty()) {
                                        p { class: "text-[12px] text-beet-text-tertiary leading-relaxed",
                                            "{impact}"
                                        }
                                    }
                                    if let Some(hint) = item.fix_hint.as_deref().filter(|s| !s.is_empty()) {
                                        if !item.admin_only_fix || is_admin {
                                            p { class: "text-[12px] text-beet-text-secondary leading-relaxed pt-0.5",
                                                "{hint}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if has_tech_details {
                    div { class: "pt-1",
                        button {
                            r#type: "button",
                            aria_expanded: if show_tech() { "true" } else { "false" },
                            class: "inline-flex items-center gap-1.5 min-h-[40px] sm:min-h-0 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary transition-colors cursor-pointer",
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
