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

/// Tabs as plain words. The chosen one has a line as wide as its word, on the lower edge of the
/// row, so give the row its hairline and let the tabs reach down to it.
#[component]
pub fn TextTabs(
    /// Names the group for screen readers.
    #[props(into)]
    label: String,
    /// The id prefix and word of each tab. A panel is `{id}-panel`, its tab `{id}-tab`.
    tabs: Vec<(String, String)>,
    selected: usize,
    on_select: EventHandler<usize>,
    #[props(default, into)] class: String,
) -> Element {
    let elements = use_hook(|| Rc::new(RefCell::new(vec![None::<Rc<MountedData>>; tabs.len()])));
    let count = tabs.len();

    rsx! {
        div {
            role: "tablist",
            aria_label: "{label}",
            class: "flex flex-wrap items-stretch -mx-[14px] {class}",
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
                        "group inline-flex items-stretch min-h-[44px] px-[14px] text-[14px] leading-[20px] font-medium whitespace-nowrap transition-colors duration-150 cursor-pointer {}",
                        if at == selected {
                            "text-beet-text-primary"
                        } else {
                            "text-beet-text-tertiary hover:text-beet-text-primary"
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
                                "after:absolute after:inset-x-0 after:-bottom-px after:h-[2px] after:bg-beet-accent-solid"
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
}
