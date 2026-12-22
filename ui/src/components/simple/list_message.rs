use crate::{IconLoader, FOCUS_RING};
use dioxus::prelude::*;

/// Stands where a list would: nothing in it yet, still loading, failed, or not to be had now. Icon
/// and title keep their place in all of these. Render one and change what it says, so that a screen
/// reader hears the change.
#[component]
pub fn ListMessage(
    /// 28 px. A spinner stands in its place while `busy`.
    icon: Element,
    #[props(into)] title: String,
    #[props(default, into)] line: Option<String>,
    /// The words of the one button.
    #[props(default, into)]
    action: Option<String>,
    #[props(default)] on_action: Option<EventHandler<()>>,
    /// The list is on its way. The button is held back.
    #[props(default)]
    busy: bool,
    /// The list could not be loaded, which trying again can mend.
    #[props(default)]
    failed: bool,
) -> Element {
    let tone = if failed {
        "text-beet-gold"
    } else {
        "text-beet-text-secondary"
    };
    rsx! {
        div { class: "flex flex-col items-center px-[24px] py-[48px] text-center",
            div { class: "grid size-[44px] place-items-center {tone}",
                if busy {
                    IconLoader { size: 28 }
                } else {
                    {icon}
                }
            }
            // An alert is read even when it takes the place of a list. Polite, it waits its turn.
            div {
                class: "mt-[12px] max-w-[384px] break-words",
                role: if failed { "alert" } else { "status" },
                aria_live: "polite",
                p { class: "text-[14px] font-medium leading-[20px] text-beet-text-primary", "{title}" }
                if let Some(line) = line {
                    p { class: "mt-[4px] text-[13px] leading-[20px] text-beet-text-secondary", "{line}" }
                }
            }
            if let Some(action) = action {
                button {
                    r#type: "button",
                    class: "mt-[20px] inline-flex min-h-[44px] items-center justify-center rounded-full border border-beet-border-default bg-beet-surface-high px-[20px] text-[14px] font-semibold text-beet-text-primary cursor-pointer transition-colors hover:border-beet-border-strong hover:bg-beet-surface-highest aria-disabled:cursor-wait aria-disabled:opacity-50 {FOCUS_RING}",
                    aria_busy: busy.then_some("true"),
                    aria_disabled: busy.then_some("true"),
                    onclick: move |_| {
                        if let (false, Some(on_action)) = (busy, on_action) {
                            on_action.call(());
                        }
                    },
                    "{action}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners, IconCloudOff};
    use soulbeet_i18n::{Locale, Translator};
    use std::{cell::Cell, rc::Rc};

    /// A list that failed to load, and how often its button was heard.
    fn failed(locale: Locale, busy: bool) -> (VirtualDom, Rc<Cell<u32>>) {
        let heard = Rc::new(Cell::new(0));
        let dom = VirtualDom::new_with_props(
            |(locale, busy, heard): (Locale, bool, Rc<Cell<u32>>)| {
                let t = Translator(locale);
                rsx! {
                    ListMessage {
                        icon: rsx! { IconCloudOff { size: 28 } },
                        title: t.activity_err_load_shares(),
                        line: "Timed out",
                        action: t.modal_retry(),
                        on_action: move |_| heard.set(heard.get() + 1),
                        busy,
                        failed: true,
                    }
                }
            },
            (locale, busy, heard.clone()),
        );
        (dom, heard)
    }

    #[test]
    fn a_failure_is_read_politely_and_can_be_tried_again() {
        for (locale, title, retry) in [
            (Locale::En, "Could not load shared music history", "Retry"),
            (
                Locale::Ru,
                "Не удалось загрузить историю обмена",
                "Повторить",
            ),
        ] {
            let (mut dom, heard) = failed(locale, false);
            let button = listeners(&mut dom, "click")[0];
            let html = dioxus_ssr::render(&dom);
            let (_, region) = html
                .split_once("role=\"alert\" aria-live=\"polite\"")
                .unwrap();
            let (read, after) = region.split_once("</div>").unwrap();
            assert!(read.contains(title) && read.contains("Timed out"), "{html}");
            assert!(after.contains(retry) && !read.contains(retry), "{html}");
            assert!(html.contains("text-beet-gold") && !html.contains("animate-spin"));
            click(&mut dom, button);
            assert_eq!(heard.get(), 1);
        }
    }

    #[test]
    fn the_button_stays_and_is_held_back_while_the_list_loads_again() {
        let (mut dom, heard) = failed(Locale::En, true);
        let button = listeners(&mut dom, "click")[0];
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains("animate-spin") && !html.contains("m2 2 20 20"),
            "{html}"
        );
        let tag = crate::opening_tag(&html, "type=\"button\"");
        assert!(
            tag.contains("aria-busy=\"true\"") && tag.contains("aria-disabled=\"true\""),
            "{tag}"
        );
        assert!(
            !tag.contains(" disabled="),
            "keeps the keyboard focus: {tag}"
        );
        click(&mut dom, button);
        assert_eq!(heard.get(), 0);
    }

    #[test]
    fn an_empty_list_is_no_failure() {
        let html = dioxus_ssr::render_element(rsx! {
            ListMessage { icon: rsx! { IconCloudOff { size: 28 } }, title: "Nothing here" }
        });
        assert!(
            html.contains("role=\"status\" aria-live=\"polite\""),
            "{html}"
        );
        assert!(
            !html.contains("text-beet-gold") && !html.contains("<button"),
            "{html}"
        );
    }
}
