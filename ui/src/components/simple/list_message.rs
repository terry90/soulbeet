use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use dioxus::prelude::*;

use crate::{IconLoader, FOCUS_RING};

const TITLE: &str = "text-[14px] font-medium leading-[20px] text-balance break-words";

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
    /// The title for a list that failed. The place then always has the height of that title, a
    /// reason of two lines and the button, so that nothing below it moves. Longer reasons are cut.
    #[props(default, into)]
    room_for: Option<String>,
    /// Something over it says the same. Screen readers do not hear it from here.
    #[props(default)]
    is_covered: bool,
) -> Element {
    let tone = if failed {
        "text-beet-gold"
    } else {
        "text-beet-text-secondary"
    };
    // Counts finished attempts: the same failure once more is new text, or nobody would hear it.
    let attempts = use_hook(|| Rc::new(Cell::new((false, 0u32))));
    let (was_busy, mut attempt) = attempts.get();
    attempt += u32::from(was_busy && !busy);
    attempts.set((busy, attempt));

    // Focus on a button that goes would fall back to the top of the page.
    let words = use_hook(|| Rc::new(RefCell::new(None::<Rc<MountedData>>)));
    let on_button = use_hook(|| Rc::new(Cell::new(false)));
    let lost_focus = action.is_none() && on_button.take();
    use_effect({
        let words = words.clone();
        use_reactive!(|(lost_focus,)| {
            if let Some(words) = words.borrow().clone().filter(|_| lost_focus) {
                spawn(async move {
                    let _ = words.set_focus(true).await;
                });
            }
        })
    });
    let cut = failed && room_for.is_some();
    rsx! {
        div { class: "grid grid-cols-1 justify-items-center px-[24px] py-[48px] text-center",
            // 56 is the icon above the title, 108 the reason and the button below it.
            if let Some(failure) = room_for {
                p {
                    class: "invisible col-start-1 row-start-1 w-full max-w-[384px] pt-[56px] pb-[108px] {TITLE}",
                    aria_hidden: "true",
                    "{failure}"
                }
            }
            div { class: "col-start-1 row-start-1 flex w-full flex-col items-center",
                div { class: "grid size-[44px] place-items-center {tone}",
                    if busy {
                        IconLoader { size: 28 }
                    } else {
                        {icon}
                    }
                }
                // An alert is read even when it takes the place of a list. Polite, it waits its turn.
                div {
                    class: "mt-[12px] w-full max-w-[384px] outline-none",
                    role: match failed {
                        _ if is_covered => None,
                        true => Some("alert"),
                        false => Some("status"),
                    },
                    aria_live: if is_covered { "off" } else { "polite" },
                    tabindex: "-1",
                    onmounted: move |event| *words.borrow_mut() = Some(event.data()),
                    for attempt in [attempt] {
                        div { key: "{attempt}",
                            p { class: "text-beet-text-primary {TITLE}", "{title}" }
                            if let Some(line) = &line {
                                p {
                                    class: "mt-[4px] text-[13px] leading-[20px] text-beet-text-secondary text-balance break-words",
                                    class: if cut { "line-clamp-2" },
                                    title: cut.then(|| line.clone()),
                                    "{line}"
                                }
                            }
                        }
                    }
                }
                if let Some(action) = action {
                    button {
                        r#type: "button",
                        class: "mt-[20px] inline-flex min-h-[44px] items-center justify-center rounded-full border border-beet-border-default bg-beet-surface-high px-[20px] text-[14px] font-semibold text-beet-text-primary cursor-pointer transition-colors not-aria-disabled:hover:border-beet-border-strong not-aria-disabled:hover:bg-beet-surface-highest aria-disabled:cursor-wait aria-disabled:opacity-50 {FOCUS_RING}",
                        aria_busy: busy.then_some("true"),
                        aria_disabled: busy.then_some("true"),
                        onfocus: {
                            let on_button = on_button.clone();
                            move |_| on_button.set(true)
                        },
                        onblur: move |_| on_button.set(false),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners, IconCloudOff};
    use dioxus::core::Mutation;
    use soulbeet_i18n::{Locale, Translator};
    use std::collections::BTreeSet;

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

    /// Its height is that of the hidden title, 156 px around it: icon, two lines, button.
    #[test]
    fn a_place_with_room_for_its_failure_is_as_high_in_every_state() {
        let failure = "Could not load shared music history";
        let reason = "The server took too long";
        let html = |failed: bool| {
            let (title, line) = if failed {
                (failure, Some(reason.to_string()))
            } else {
                ("Loading...", None)
            };
            dioxus_ssr::render_element(rsx! {
                ListMessage {
                    icon: rsx! { IconCloudOff { size: 28 } },
                    title,
                    line,
                    busy: !failed,
                    failed,
                    room_for: failure,
                }
            })
        };
        let room = |html: &str| {
            let tag = crate::opening_tag(html, "class=\"invisible").to_string();
            assert!(html.contains(&format!("{tag}>{failure}</p>")), "{html}");
            tag
        };
        let (loading, failed) = (html(false), html(true));
        assert_eq!(room(&loading), room(&failed));
        for part in [
            "pt-[56px] pb-[108px]",
            "aria-hidden=\"true\"",
            "leading-[20px]",
        ] {
            assert!(room(&failed).contains(part), "{part} in {failed}");
        }
        assert!(
            failed.contains("line-clamp-2") && failed.contains(&format!("title=\"{reason}\"")),
            "{failed}"
        );
        assert!(!loading.contains("line-clamp-2"), "{loading}");
    }

    #[test]
    fn the_same_failure_once_more_is_read_once_more() {
        type Handle = Rc<RefCell<Option<Signal<bool>>>>;
        let handle = Handle::default();
        let mut dom = VirtualDom::new_with_props(
            |handle: Handle| {
                let busy = use_signal(|| false);
                *handle.borrow_mut() = Some(busy);
                rsx! {
                    ListMessage {
                        icon: rsx! { IconCloudOff { size: 28 } },
                        title: "Could not load",
                        line: "Timed out",
                        action: "Retry",
                        busy: busy(),
                        failed: true,
                    }
                }
            },
            handle.clone(),
        );
        dom.rebuild_in_place();
        let mut busy = handle.borrow().unwrap();
        let mut said = |now: bool| {
            dom.in_scope(ScopeId::APP, || busy.set(now));
            let edits = dom.render_immediate_to_vec().edits.into_iter();
            let texts = edits.filter_map(|edit| match edit {
                Mutation::CreateTextNode { value, .. } => Some(value),
                _ => None,
            });
            texts.collect::<BTreeSet<_>>()
        };
        for _ in 0..2 {
            assert!(said(true).is_empty(), "nothing new while it tries again");
            let again = ["Could not load", "Timed out"].map(String::from);
            assert_eq!(said(false), BTreeSet::from(again));
        }
    }
}
