use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;

/// The tab that an arrow, Home or End leads to.
pub fn tab_after_key(key: &Key, at: usize, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match key {
        Key::ArrowRight => Some((at + 1) % count),
        Key::ArrowLeft => Some((at + count - 1) % count),
        Key::Home => Some(0),
        Key::End => Some(count - 1),
        _ => None,
    }
}

/// The hairline is painted, so the row can scroll sideways without cutting the line of its tab off.
const SPREAD: &str = "flex items-stretch justify-between gap-[20px] sm:justify-start sm:gap-[36px] -mx-[14px] px-[14px] overflow-x-auto no-scrollbar bg-[linear-gradient(var(--color-beet-border-subtle),var(--color-beet-border-subtle))] bg-no-repeat bg-[position:14px_100%] bg-[size:calc(100%-28px)_1px]";

/// Tabs as plain words. The chosen one has a line as wide as its word, on the lower edge of the
/// row, so give the row its hairline and let the tabs reach down to it.
///
/// With `spread` the tabs are a row of their own, with its hairline: from the left to the right line
/// of the page on a phone, 36 px apart where there is room, and sideways when the words need more.
#[component]
pub fn TextTabs(
    /// Names the group for screen readers.
    #[props(into)]
    label: String,
    /// The id prefix and word of each tab. A panel is `{id}-panel`, its tab `{id}-tab`.
    tabs: Vec<(String, String)>,
    selected: usize,
    on_select: EventHandler<usize>,
    #[props(default)] spread: bool,
    #[props(default, into)] class: String,
) -> Element {
    let elements = use_hook(|| Rc::new(RefCell::new(vec![None::<Rc<MountedData>>; tabs.len()])));
    let count = tabs.len();

    rsx! {
        div {
            role: "tablist",
            aria_label: "{label}",
            class: if spread {
                "{SPREAD} {class}"
            } else {
                "flex flex-wrap items-stretch -mx-[14px] {class}"
            },
            for (at , (id , word)) in tabs.into_iter().enumerate() {
                button {
                    key: "{id}",
                    id: "{id}-tab",
                    r#type: "button",
                    role: "tab",
                    tabindex: if at == selected { "0" } else { "-1" },
                    aria_selected: if at == selected { "true" } else { "false" },
                    aria_controls: (at == selected).then(|| format!("{id}-panel")),
                    class: format!(
                        "group inline-flex items-stretch min-h-[44px] px-[14px] text-[14px] leading-[20px] font-medium whitespace-nowrap transition-colors duration-150 cursor-pointer {} {}",
                        if spread { "shrink-0 -mx-[14px]" } else { "" },
                        if at == selected {
                            "text-beet-text-primary"
                        } else {
                            "text-beet-text-secondary hover:text-beet-text-primary"
                        },
                    ),
                    onmounted: {
                        let elements = elements.clone();
                        move |evt: MountedEvent| elements.borrow_mut()[at] = Some(evt.data())
                    },
                    onclick: move |_| on_select.call(at),
                    onkeydown: {
                        let elements = elements.clone();
                        move |evt: KeyboardEvent| {
                            let Some(next) = tab_after_key(&evt.key(), at, count) else {
                                return;
                            };
                            evt.prevent_default();
                            on_select.call(next);
                            let element = elements.borrow()[next].clone();
                            if let Some(element) = element {
                                spawn(async move {
                                    let _ = element.set_focus(true).await;
                                });
                            }
                        }
                    },
                    span {
                        class: format!(
                            "relative inline-flex items-center {}",
                            if at == selected {
                                if spread {
                                    "after:absolute after:inset-x-0 after:bottom-0 after:h-[2px] after:bg-beet-accent-solid"
                                } else {
                                    "after:absolute after:inset-x-0 after:-bottom-px after:h-[2px] after:bg-beet-accent-solid"
                                }
                            } else {
                                ""
                            },
                        ),
                        "{word}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_round_and_home_and_end_reach_the_outer_tabs() {
        assert_eq!(tab_after_key(&Key::ArrowRight, 0, 3), Some(1));
        assert_eq!(tab_after_key(&Key::ArrowRight, 2, 3), Some(0));
        assert_eq!(tab_after_key(&Key::ArrowLeft, 0, 3), Some(2));
        assert_eq!(tab_after_key(&Key::Home, 2, 3), Some(0));
        assert_eq!(tab_after_key(&Key::End, 0, 3), Some(2));
        assert_eq!(tab_after_key(&Key::ArrowDown, 0, 3), None);
        assert_eq!(tab_after_key(&Key::End, 0, 0), None);
    }

    #[test]
    fn only_the_chosen_tab_is_in_the_tab_order_and_names_its_panel() {
        fn app() -> Element {
            rsx! {
                TextTabs {
                    label: "Views",
                    tabs: vec![("queue".into(), "Queue".into()), ("lyrics".into(), "Lyrics".into())],
                    selected: 1,
                    on_select: |_| {},
                }
            }
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let tabs: Vec<_> = html.split("<button").skip(1).collect();
        assert_eq!(tabs.len(), 2, "{html}");
        assert!(tabs[0].contains("tabindex=\"-1\"") && tabs[0].contains("aria-selected=\"false\""));
        assert!(!tabs[0].contains("aria-controls"), "{html}");
        assert!(tabs[1].contains("tabindex=\"0\"") && tabs[1].contains("aria-selected=\"true\""));
        assert!(tabs[1].contains("aria-controls=\"lyrics-panel\""), "{html}");
    }

    #[test]
    fn spread_tabs_scroll_instead_of_wrapping_and_keep_their_line_inside() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                TextTabs {
                    label: "Results",
                    tabs: vec![("all".into(), "All".into()), ("songs".into(), "Tracks".into())],
                    selected: 0,
                    on_select: |_| {},
                    spread: true,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let row = crate::opening_tag(&html, "tablist");
        assert!(row.contains("overflow-x-auto") && !row.contains("flex-wrap"), "{row}");
        // What hangs below the row would be cut off by its scrolling.
        assert!(html.contains("after:bottom-0") && !html.contains("-bottom-px"), "{html}");
    }
}
