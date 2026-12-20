use api::security::SecurityStatus;
use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::panel::{
    BadgeTone, LoadError, Loading, SettingBadge, SettingList, SettingRow, SettingsSection,
};
use crate::auth::use_auth;
use crate::friendly_error;

/// Admin-only panel listing what stops sign-ins and what keeps MCP
/// access off.
#[component]
pub fn SecurityStatusPanel() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut status =
        use_resource(move || async move { auth.call(api::get_security_status()).await });

    let all_pass = matches!(
        &*status.read(),
        Some(Ok(s)) if s.mcp_off.is_none()
            && s.sign_in_problem.is_none()
            && s.sso_off.is_none()
            && s.mcp_blocked_by.is_empty()
    );

    rsx! {
        SettingsSection {
            title: t.settings_security_title(),
            header_right: Some(if all_pass {
                rsx! { SettingBadge { label: t.settings_security_badge_passed(), tone: BadgeTone::Leaf, dot: true } }
            } else {
                rsx! { SettingBadge { label: t.settings_security_badge_review(), tone: BadgeTone::Gold, dot: true } }
            }),
            SettingList {
                SettingRow { stack: true,
                    match &*status.read() {
                        None => rsx! { Loading {} },
                        Some(Err(e)) => rsx! {
                            LoadError { message: friendly_error(e), on_retry: move |_| status.restart() }
                        },
                        Some(Ok(s)) => rsx! { SecurityChecks { status: s.clone() } },
                    }
                }
            }
        }
    }
}

#[component]
fn SecurityChecks(status: SecurityStatus) -> Element {
    let t = use_i18n();
    if status.mcp_off.is_none()
        && status.sign_in_problem.is_none()
        && status.sso_off.is_none()
        && status.mcp_blocked_by.is_empty()
    {
        return rsx! {
            p { class: "flex items-center gap-2 text-[13px] font-medium text-beet-leaf-text",
                span { class: "w-2 h-2 rounded-full shrink-0 bg-beet-leaf-solid" }
                "{t.settings_security_all_pass()}"
            }
        };
    }
    rsx! {
        if let Some(problem) = status.sign_in_problem {
            p { class: "px-4 py-3 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-solid/40 text-[13px] leading-[1.4] text-beet-crimson-text", "{problem}" }
        }
        if let Some(why) = status.sso_off {
            p { class: "px-4 py-3 rounded-[8px] bg-beet-gold-surface border border-beet-gold/25 text-[13px] leading-[1.4] text-beet-gold",
                "{t.settings_security_sso_off(&why)}"
            }
        }
        if let Some(why) = status.mcp_off {
            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                "{t.settings_security_mcp_off(&why)}"
            }
        }
        if !status.mcp_blocked_by.is_empty() {
            div { class: "space-y-2",
                p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                    "{t.settings_security_mcp_blocked_heading()}"
                }
                ul { class: "list-disc pl-4 space-y-1.5 text-[13px] leading-[1.4] text-beet-gold",
                    for reason in status.mcp_blocked_by {
                        li { "{reason.message}" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::security::{GateCode, GateReason};

    fn render(status: SecurityStatus) -> String {
        let mut dom = VirtualDom::new_with_props(
            |status: SecurityStatus| rsx! { SecurityChecks { status } },
            status,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn status(mcp_blocked_by: Vec<GateReason>, sign_in_problem: Option<&str>) -> SecurityStatus {
        SecurityStatus {
            mcp_blocked_by,
            sign_in_problem: sign_in_problem.map(Into::into),
            mcp_off: None,
            sso_off: None,
        }
    }

    #[test]
    fn checks_say_when_mcp_is_switched_off() {
        let html = render(SecurityStatus {
            mcp_blocked_by: vec![],
            sign_in_problem: None,
            mcp_off: Some("MCP=off is set".into()),
            sso_off: None,
        });
        assert!(html.contains("MCP access is turned off: MCP=off is set."));
        assert!(!html.contains("All security checks pass."));
        let html = render(SecurityStatus {
            mcp_blocked_by: vec![],
            sign_in_problem: None,
            mcp_off: Some("MCP is set to 'disabled', which is neither on nor off".into()),
            sso_off: None,
        });
        assert!(html.contains(
            "MCP access is turned off: MCP is set to &#39;disabled&#39;, which is neither on nor off."
        ));
    }

    #[test]
    fn checks_say_why_single_sign_on_is_off() {
        let mut s = status(vec![], None);
        s.sso_off = Some("OIDC_CLIENT_ID is not set".into());
        let html = render(s);
        assert!(html.contains("Single sign-on is off: OIDC_CLIENT_ID is not set."));
        assert!(!html.contains("All security checks pass."));
    }

    #[test]
    fn checks_say_when_all_pass() {
        assert!(render(status(vec![], None)).contains("All security checks pass."));
    }

    #[test]
    fn checks_show_each_gate_reason() {
        let html = render(status(
            vec![GateReason {
                code: GateCode::DefaultAdminPassword,
                message: "The seeded admin account still has the password 'admin'. Change it in Settings > Account.".into(),
            }],
            None,
        ));
        assert!(html.contains("MCP access stays off until these are fixed:"));
        assert!(html.contains("still has the password"));
    }

    #[test]
    fn checks_show_a_sign_in_problem() {
        let html = render(status(vec![], Some("PUBLIC_URL is not usable: bad.")));
        assert!(html.contains("PUBLIC_URL is not usable: bad."));
        assert!(!html.contains("All security checks pass."));
        assert!(!html.contains("MCP access stays off"));
    }
}
