//! The red switch that lets a rating sync delete the songs the listener rates one star.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::deletion_press::use_deletion_press;
use super::folder_manager::{DETAIL, TITLE};
use super::setting_status::InPlaceOf;
use crate::{OneStarDeletion, Toggle};

/// Opening the setting from somewhere else puts the focus here.
pub const ONE_STAR_SWITCH_ID: &str = "one-star-deletion-switch";

/// A full row of a list of settings. The warning is always there, on and off, and a state that is
/// not known is shown as neither.
#[component]
pub fn OneStarRow(
    deletion: OneStarDeletion,
    /// The setting cannot be changed now.
    #[props(default)]
    disabled: bool,
    /// Marks the row until the first press on it, or until the focus leaves it.
    #[props(default)]
    highlight: bool,
    /// Lies in the place of the last sentence.
    #[props(default)]
    status: Option<Element>,
    #[props(default)] class: String,
    on_change: EventHandler<bool>,
) -> Element {
    let t = use_i18n();
    let mut lit = use_signal(|| highlight);
    use_effect(use_reactive(&highlight, move |highlight| lit.set(highlight)));
    use_deletion_press();
    let outline = if lit() {
        "outline-2 outline-offset-[3px] outline-beet-text-primary rounded-t-[8px]"
    } else {
        ""
    };
    let on = match deletion {
        OneStarDeletion::On => Some(true),
        OneStarDeletion::Off => Some(false),
        OneStarDeletion::Checking | OneStarDeletion::Unknown => None,
    };
    rsx! {
        div {
            class: "relative z-[1] -mt-px min-w-0 grid grid-cols-[minmax(0,1fr)_auto] gap-x-[16px] px-4 sm:px-5 py-4 border-t border-beet-crimson-solid bg-beet-crimson-surface {outline} {class}",
            onfocusout: move |_| lit.set(false),
            onpointerdown: move |_| lit.set(false),
            onkeydown: move |evt| {
                if evt.key() == Key::Enter || evt.key() == Key::Character(" ".into()) {
                    lit.set(false);
                }
            },
            p { class: "{TITLE} self-center sm:self-end", "{t.settings_sharing_auto_delete_title()}" }
            div { class: "col-start-2 row-start-1 sm:row-span-2 self-center -my-[12px] sm:my-0",
                Toggle {
                    id: ONE_STAR_SWITCH_ID,
                    on: on == Some(true),
                    unknown: on.is_none(),
                    starts_deletion: on.map(|on| !on),
                    on_class: "bg-beet-crimson-solid",
                    // Opening the setting from somewhere else brings the focus here in any state.
                    held: disabled || on.is_none(),
                    aria_label: t.settings_sharing_auto_delete_title(),
                    aria_describedby: "one-star-warning one-star-protection",
                    onclick: move |_| {
                        if let Some(on) = on {
                            on_change.call(!on);
                        }
                    },
                }
            }
            div { class: "col-span-2 sm:col-span-1 sm:row-start-2 mt-[4px] space-y-[4px]",
                p { id: "one-star-warning", class: DETAIL, "{t.settings_sharing_auto_delete_desc()}" }
                InPlaceOf {
                    id: "one-star-protection",
                    sentence: t.settings_sharing_auto_delete_protected(),
                    status,
                    late: deletion == OneStarDeletion::Checking,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(props: OneStarRowProps) -> String {
        let mut dom = VirtualDom::new_with_props(OneStarRow, props);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn row(deletion: OneStarDeletion, disabled: bool, status: Option<Element>) -> String {
        let dom = VirtualDom::new(|| rsx! {});
        let on_change = dom.in_scope(ScopeId::ROOT, || EventHandler::new(|_: bool| {}));
        html(OneStarRowProps {
            deletion,
            disabled,
            highlight: false,
            status,
            class: String::new(),
            on_change,
        })
    }

    #[test]
    fn the_warning_is_the_same_on_off_and_unknown() {
        let text = |html: &str| html.split("id=\"one-star-warning\"").nth(1).unwrap().to_string();
        let on = row(OneStarDeletion::On, false, None);
        for (deletion, disabled) in [
            (OneStarDeletion::Off, false),
            (OneStarDeletion::Off, true),
            (OneStarDeletion::Unknown, false),
        ] {
            assert_eq!(text(&row(deletion, disabled, None)), text(&on));
        }
        assert!(on.contains("including songs you already rated one star"));
        assert!(on.contains("while another listener has it"));
    }

    #[test]
    fn a_state_that_is_not_known_is_neither_on_nor_off() {
        for deletion in [OneStarDeletion::Checking, OneStarDeletion::Unknown] {
            let html = row(deletion, false, None);
            assert!(!html.contains("aria-checked"), "{html}");
            assert!(html.contains("disabled"), "{html}");
        }
        assert!(row(OneStarDeletion::On, false, None).contains("aria-checked=\"true\""));
        assert!(row(OneStarDeletion::Off, false, None).contains("aria-checked=\"false\""));
    }

    #[test]
    fn a_status_takes_the_room_of_the_last_sentence() {
        let html = row(
            OneStarDeletion::Off,
            false,
            Some(rsx! { p { "Couldn’t save." } }),
        );
        assert!(html.contains("invisible") && html.contains("Couldn’t save."), "{html}");
        assert!(html.contains("while another listener has it"), "it keeps the height");
    }

    #[test]
    fn the_switch_says_what_a_press_on_it_would_do() {
        for (deletion, starts) in [
            (OneStarDeletion::Off, Some("true")),
            (OneStarDeletion::On, Some("false")),
            (OneStarDeletion::Unknown, None),
        ] {
            let html = row(deletion, false, None);
            let said = html.split("data-starts-deletion=\"").nth(1).map(|rest| rest.split('"').next().unwrap());
            assert_eq!(said, starts, "{html}");
        }
    }
}
