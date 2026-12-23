use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{Button, ButtonSize, ButtonVariant, Modal};

#[derive(Props, PartialEq, Clone)]
pub struct ConfirmModalProps {
    #[props(into, default)]
    pub title: Option<String>,
    pub message: String,
    #[props(into, default)]
    pub confirm_label: Option<String>,
    #[props(default = false)]
    pub danger: bool,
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

    rsx! {
        Modal {
            on_close: move |_| props.on_cancel.call(()),
            header: rsx! {
                h2 { class: "text-base font-semibold text-beet-text-primary font-display", "{title}" }
            },
            footer: rsx! {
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
                        onclick: move |_| props.on_confirm.call(()),
                        "{confirm_label}"
                    }
                }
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
