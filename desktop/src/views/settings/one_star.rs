//! The red switch that lets a rating sync delete the songs the listener rates one star.

use dioxus::prelude::*;
use ui::settings::{OneStarRow, SettingStatus, ONE_STAR_SWITCH_ID};
use ui::OneStarDeletion;

use super::DETAIL;
use crate::desktop_state::{use_desktop_studio, OneStarSave};

/// Puts the focus on the switch in the middle of the page.
pub(super) fn focus_one_star() {
    document::eval(&format!(
        r#"
        const focusWhenShown = (tries) => {{
            const target = document.getElementById('{ONE_STAR_SWITCH_ID}');
            if (target?.getClientRects().length) {{
                target.scrollIntoView({{block: "center"}});
                target.focus({{preventScroll: true}});
            }} else if (tries > 0) setTimeout(() => focusWhenShown(tries - 1), 100);
        }};
        requestAnimationFrame(() => focusWhenShown(20));
    "#
    ));
}

#[component]
pub(super) fn OneStarSetting(offline: bool, highlight: bool) -> Element {
    let t = ui::use_i18n();
    let one_star = use_desktop_studio().one_star;
    use_effect(move || one_star.open());
    let deletion = one_star.shown();

    let status = match (one_star.save_state(), deletion) {
        _ if offline => Some(rsx! {
            p { class: DETAIL, "{t.settings_sharing_auto_delete_offline()}" }
        }),
        (OneStarSave::Saving, _) => Some(rsx! { SettingStatus { saving: true } }),
        (_, OneStarDeletion::Checking) => Some(rsx! {
            p { role: "status", class: DETAIL, "{t.dashboard_one_star_checking()}" }
        }),
        (_, OneStarDeletion::Unknown) => Some(rsx! {
            SettingStatus {
                problem: t.dashboard_one_star_unknown(),
                on_retry: move |()| one_star.check(),
            }
        }),
        (OneStarSave::Refused { asked, reason }, _) => Some(rsx! {
            SettingStatus {
                problem: t.settings_common_not_saved(),
                reason,
                on_retry: move |()| one_star.save(t, asked),
                starts_deletion: asked,
            }
        }),
        (OneStarSave::Idle, _) => None,
    };

    rsx! {
        OneStarRow {
            deletion,
            disabled: offline,
            highlight,
            status,
            class: "rounded-b-[11px]",
            on_change: move |on| one_star.save(t, on),
        }
    }
}
