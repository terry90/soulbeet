use dioxus::prelude::*;

use super::{tab_after_key, FOCUS_RING};

#[derive(Clone, PartialEq)]
pub struct Choice {
    pub word: &'static str,
    pub icon: Option<Element>,
}

impl From<&'static str> for Choice {
    fn from(word: &'static str) -> Self {
        Self { word, icon: None }
    }
}

/// Two or more ways side by side, one of which is chosen. Each is as wide as the widest and as
/// high as a finger.
#[component]
pub fn ChoiceRow(
    /// Names the group for screen readers.
    #[props(into)]
    label: String,
    choices: Vec<Choice>,
    selected: usize,
    on_select: EventHandler<usize>,
    #[props(default, into)] class: String,
) -> Element {
    let count = choices.len();
    rsx! {
        div {
            role: "radiogroup",
            aria_label: "{label}",
            class: "grid grid-flow-col auto-cols-fr p-px rounded-[12px] bg-beet-sunken border border-beet-border-subtle {class}",
            for (at , Choice { word , icon }) in choices.into_iter().enumerate() {
                button {
                    key: "{word}",
                    r#type: "button",
                    role: "radio",
                    aria_checked: at == selected,
                    tabindex: if at == selected { "0" } else { "-1" },
                    class: "min-w-0 min-h-[44px] px-[14px] rounded-[10px] border inline-flex items-center justify-center gap-[8px] text-[14px] leading-[18px] font-medium transition-colors cursor-pointer {FOCUS_RING}",
                    class: if at == selected { "bg-beet-surface-highest border-beet-border-default text-beet-text-primary" } else { "border-transparent text-beet-text-secondary hover:text-beet-text-primary" },
                    onclick: move |_| {
                        if at != selected {
                            on_select.call(at);
                        }
                    },
                    onkeydown: move |evt: KeyboardEvent| {
                        let key = match evt.key() {
                            Key::ArrowDown => Key::ArrowRight,
                            Key::ArrowUp => Key::ArrowLeft,
                            key => key,
                        };
                        let Some(next) = tab_after_key(&key, at, count) else {
                            return;
                        };
                        evt.prevent_default();
                        focus_choice(next);
                        if next != selected {
                            on_select.call(next);
                        }
                    },
                    {icon}
                    span { class: "min-w-0 text-left [overflow-wrap:anywhere]", "{word}" }
                }
            }
        }
    }
}

/// The page stays where it is, as each choice may have a place of its own in it.
fn focus_choice(at: usize) {
    document::eval(&format!(
        "document.activeElement?.closest('[role=radiogroup]') \
            ?.querySelectorAll('[role=radio]')[{at}]?.focus({{ preventScroll: true }});"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::{click, key_down, listeners};
    use std::cell::RefCell;

    thread_local! {
        static CHOSEN: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }

    fn app() -> Element {
        let mut selected = use_signal(|| 0);
        rsx! {
            ChoiceRow {
                label: "Look in",
                choices: vec!["Music".into(), "Sources".into()],
                selected: selected(),
                on_select: move |at| {
                    selected.set(at);
                    CHOSEN.with_borrow_mut(|chosen| chosen.push(at));
                },
            }
        }
    }

    #[test]
    fn only_the_chosen_way_is_in_the_tab_order() {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let ways: Vec<_> = html.split("<button").skip(1).collect();
        assert!(html.contains("role=\"radiogroup\"") && ways.len() == 2, "{html}");
        assert!(ways[0].contains("aria-checked=true") && ways[0].contains("tabindex=\"0\""), "{html}");
        assert!(ways[1].contains("aria-checked=false") && ways[1].contains("tabindex=\"-1\""), "{html}");
        assert!(ways.iter().all(|way| way.contains("min-h-[44px]")), "{html}");
    }

    #[test]
    fn arrows_and_a_press_choose_the_other_way_once() {
        let arrow = |key: Key, code: Code| {
            let mut dom = VirtualDom::new(app);
            let ways = listeners(&mut dom, "keydown");
            assert!(!key_down(&mut dom, ways[0], key, code, false), "the page does not scroll");
            CHOSEN.take()
        };
        assert_eq!(arrow(Key::ArrowRight, Code::ArrowRight), [1]);
        assert_eq!(arrow(Key::ArrowDown, Code::ArrowDown), [1]);
        assert_eq!(arrow(Key::ArrowUp, Code::ArrowUp), [1], "it goes round");
        assert_eq!(arrow(Key::Home, Code::Home), [0; 0], "it is chosen already");
        let mut dom = VirtualDom::new(app);
        let ways = listeners(&mut dom, "click");
        for way in [ways[0], ways[1], ways[1]] {
            click(&mut dom, way);
        }
        assert_eq!(CHOSEN.take(), [1]);
    }
}
