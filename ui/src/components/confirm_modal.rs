use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{
    button_classes, use_press_place, Button, ButtonShape, ButtonSize, ButtonVariant, Modal,
};

#[derive(Props, PartialEq, Clone)]
pub struct ConfirmModalProps {
    #[props(into, default)]
    pub title: Option<String>,
    pub message: String,
    /// The words of the button that changes nothing. It then has the keyboard focus, so that
    /// Enter by mistake does nothing, and both buttons are as large as a finger needs.
    #[props(into, default)]
    pub keep_label: Option<String>,
    /// What that button can say instead while the question is open. It has room for both.
    #[props(into, default)]
    pub keep_other: Option<String>,
    #[props(into, default)]
    pub confirm_label: Option<String>,
    #[props(default = false)]
    pub danger: bool,
    /// It cannot be confirmed now.
    #[props(default)]
    pub held: bool,
    pub on_confirm: EventHandler,
    pub on_cancel: EventHandler,
}

#[component]
pub fn ConfirmModal(props: ConfirmModalProps) -> Element {
    let t = use_i18n();
    let title = props.title.as_deref().unwrap_or_else(|| t.modal_confirm());
    let confirm_label = props
        .confirm_label
        .as_deref()
        .unwrap_or_else(|| t.modal_confirm());
    let confirm_variant = if props.danger {
        ButtonVariant::DangerSolid
    } else {
        ButtonVariant::Primary
    };

    let mut foot = use_press_place();
    // The second press of a double one on what opened the question is not an answer to it.
    use_hook(|| foot.press());
    let on_confirm = move |_| {
        if foot.press() {
            props.on_confirm.call(());
        }
    };

    rsx! {
        Modal {
            on_close: move |_| props.on_cancel.call(()),
            header: rsx! {
                h2 { class: "text-base font-semibold text-beet-text-primary font-display [overflow-wrap:anywhere]", "{title}"
                }
            },
            footer: match &props.keep_label {
                Some(keep) => rsx! {
                    // Under each other where they do not fit.
                    div { class: "flex flex-wrap justify-end gap-[10px] max-sm:[&>button]:grow",
                        button {
                            r#type: "button",
                            class: button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill),
                            autofocus: true,
                            onclick: move |_| props.on_cancel.call(()),
                            if let Some(other) = &props.keep_other {
                                span { class: "grid",
                                    span { class: "col-start-1 row-start-1", "{keep}" }
                                    span { class: "col-start-1 row-start-1 invisible", aria_hidden: "true", "{other}" }
                                }
                            } else {
                                "{keep}"
                            }
                        }
                        button {
                            r#type: "button",
                            class: button_classes(confirm_variant, ButtonSize::Lg, ButtonShape::Pill),
                            disabled: props.held,
                            onclick: on_confirm,
                            "{confirm_label}"
                        }
                    }
                },
                None => rsx! {
                    div { class: "flex justify-end gap-2.5",
                        Button {
                            variant: ButtonVariant::Secondary,
                            size: ButtonSize::Md,
                            onclick: move |_| props.on_cancel.call(()),
                            "{t.modal_cancel()}"
                        }
                        Button {
                            variant: confirm_variant,
                            size: ButtonSize::Md,
                            disabled: props.held,
                            onclick: on_confirm,
                            "{confirm_label}"
                        }
                    }
                },
            },
            p { class: "text-beet-text-secondary text-sm leading-relaxed", "{props.message}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(danger: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |danger: bool| {
                rsx! {
                    ConfirmModal {
                        message: "Remove this item?".to_string(),
                        confirm_label: "Delete".to_string(),
                        danger,
                        on_confirm: |_| {},
                        on_cancel: |_| {},
                    }
                }
            },
            danger,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_button_that_changes_nothing_comes_first_and_has_the_focus() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                ConfirmModal {
                    title: "Cancel remaining import from Incoming?",
                    message: "No files are deleted.".to_string(),
                    keep_label: "Keep importing",
                    confirm_label: "Cancel remaining import".to_string(),
                    danger: true,
                    on_confirm: |_| {},
                    on_cancel: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains(">Cancel remaining import from Incoming?</h2>"),
            "{html}"
        );
        let button = |words: &str| {
            let end = html
                .find(&format!(">{words}</button>"))
                .expect("the button");
            let start = html[..end].rfind("<button").expect("its tag");
            (start, &html[start..end])
        };
        let (keep, stop) = (button("Keep importing"), button("Cancel remaining import"));
        assert!(keep.0 < stop.0, "{html}");
        assert!(
            keep.1.contains("autofocus") && !stop.1.contains("autofocus"),
            "{html}"
        );
        assert!(stop.1.contains("bg-beet-crimson-solid"), "{html}");
    }

    #[test]
    fn a_press_right_after_the_question_opened_is_no_answer_to_it() {
        for keep in [None, Some("Keep it".to_string())] {
            let mut dom = VirtualDom::new_with_props(
                |keep_label: Option<String>| {
                    let mut answers = use_signal(|| 0);
                    rsx! {
                        ConfirmModal {
                            message: "Remove this item?".to_string(),
                            keep_label,
                            on_confirm: move |()| answers += 1,
                            on_cancel: |()| {},
                        }
                        "{answers} answers"
                    }
                },
                keep,
            );
            let everything = crate::listeners(&mut dom, "click");
            let mut press = || {
                for button in &everything {
                    crate::click(&mut dom, *button);
                }
                dioxus_ssr::render(&dom)
            };
            let html = press();
            assert!(html.contains("0 answers"), "{html}");
            std::thread::sleep(std::time::Duration::from_millis(510));
            let html = press();
            assert!(html.contains("1 answers"), "{html}");
        }
    }

    #[test]
    fn the_button_that_changes_nothing_has_the_room_of_both_things_it_can_say() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                ConfirmModal {
                    message: "No files are deleted.".to_string(),
                    keep_label: "Keep importing",
                    keep_other: "Keep it paused",
                    on_confirm: |_| {},
                    on_cancel: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        for words in ["Keep importing", "Keep it paused"] {
            let room = crate::opening_tag(&html, &format!(">{words}<"));
            assert!(room.contains("col-start-1 row-start-1"), "{room}");
        }
        assert!(crate::opening_tag(&html, ">Keep it paused<").contains("aria-hidden"));
    }

    #[test]
    fn actions_render_in_modal_footer_with_canonical_button_variants() {
        let normal = render(false);
        let between = &normal[normal.find("Remove this item?").unwrap()..normal.find("Cancel").unwrap()];
        assert!(between.contains("</div><div class=\"px-[16px] md:px-[20px] py-[12px] border-t"), "{normal}");
        assert!(normal.contains("bg-beet-surface-high"), "{normal}");
        assert!(normal.contains("bg-beet-leaf-solid"), "{normal}");
        assert!(!normal.contains("rounded-[10px]"), "{normal}");
        assert!(!normal.contains("text-white"), "{normal}");

        let danger = render(true);
        assert!(danger.contains("bg-beet-crimson-solid"), "{danger}");
        assert!(danger.contains("text-beet-text-primary"), "{danger}");
        assert!(!danger.contains("text-white"), "{danger}");
    }

    #[test]
    fn a_question_of_its_own_stands_in_the_title() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                ConfirmModal {
                    title: "Turn on Offline only?",
                    message: "You’ll stop controlling Kitchen.",
                    confirm_label: "Turn on",
                    on_confirm: |_| {},
                    on_cancel: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains(">Turn on Offline only?</h2>"), "{html}");
        assert!(render(false).contains(">Confirm</h2>"));
    }
}
