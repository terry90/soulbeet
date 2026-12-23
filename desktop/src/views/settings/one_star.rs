//! The red switch that lets a rating sync delete the songs the listener rates one star.

use dioxus::prelude::*;
use ui::settings::{OneStarRow, SettingStatus, ONE_STAR_SWITCH_ID};

use super::DETAIL;
use crate::desktop_state::{use_desktop_studio, OneStarSave};

/// Puts the focus on the switch in the middle of the page. It cannot take it before the server
/// has said what the setting is.
pub(super) fn focus_one_star() {
    document::eval(&format!(
        r#"
        const focusWhenKnown = (tries) => {{
            const target = document.getElementById('{ONE_STAR_SWITCH_ID}');
            const seen = target?.getClientRects().length;
            if (seen) target.scrollIntoView({{block: "center"}});
            if (seen && !target.disabled) target.focus({{preventScroll: true}});
            else if (tries > 0) setTimeout(() => focusWhenKnown(tries - 1), 100);
        }};
        requestAnimationFrame(() => focusWhenKnown(20));
    "#
    ));
}

/// Lies in the place of a sentence that keeps its room, so nothing moves when it comes.
#[component]
pub(super) fn InPlaceOf(sentence: String, status: Option<Element>) -> Element {
    let covered = status.is_some();
    rsx! {
        div { class: "grid",
            p {
                class: "{DETAIL} col-start-1 row-start-1",
                class: if covered { "invisible" },
                "{sentence}"
            }
            if let Some(status) = status {
                div { class: "col-start-1 row-start-1 min-w-0 -mt-[2px] -mb-[3px]", {status} }
            }
        }
    }
}

#[component]
pub(super) fn OneStarSetting(offline: bool, highlight: bool) -> Element {
    let t = ui::use_i18n();
    let studio = use_desktop_studio();
    let deletion = (studio.one_star)();
    let save = (studio.one_star_save)();

    let status = if offline {
        Some(rsx! { p { class: DETAIL, "{t.settings_desktop_shares_offline_hint()}" } })
    } else {
        match save {
            OneStarSave::Refused(on) => Some(rsx! {
                SettingStatus {
                    problem: t.settings_common_not_saved(),
                    reason: t.settings_history_save_failed(),
                    on_retry: move |()| studio.save_one_star(on),
                    starts_deletion: on,
                    align: "justify-start",
                }
            }),
            OneStarSave::Saving => Some(rsx! {
                SettingStatus { saving: true, align: "justify-start" }
            }),
            OneStarSave::Idle => match deletion {
                ui::OneStarDeletion::Unknown => Some(rsx! {
                    SettingStatus {
                        problem: t.dashboard_one_star_unknown(),
                        on_retry: move |()| studio.check_one_star(),
                        align: "justify-start",
                    }
                }),
                ui::OneStarDeletion::Checking => Some(rsx! {
                    p { role: "status", class: DETAIL, "{t.dashboard_one_star_checking()}" }
                }),
                ui::OneStarDeletion::On | ui::OneStarDeletion::Off => None,
            },
        }
    };

    rsx! {
        OneStarRow {
            deletion,
            disabled: offline,
            highlight,
            status,
            class: "rounded-b-[11px]",
            on_change: move |on| studio.save_one_star(on),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_covers_the_sentence_and_keeps_its_room() {
        let render = |covered: bool| {
            let mut dom = VirtualDom::new_with_props(
                |covered: bool| {
                    let status = covered.then(|| rsx! { "Not saved" });
                    rsx! { InPlaceOf { sentence: "A song stays".to_string(), status } }
                },
                covered,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let (sentence, covered) = (render(false), render(true));
        assert!(!sentence.contains("invisible") && !sentence.contains("Not saved"));
        assert!(covered.contains("invisible") && covered.contains("Not saved"));
        assert!(covered.contains("A song stays"));
    }
}
