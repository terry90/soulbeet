use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{restore_focus_to_trigger, IconChevronDown, IconMoreHorizontal, MenuTriggerRef};

/// Awaited before the body opens. Resolves to whether to open it.
pub type OpenHandler = Callback<(), Pin<Box<dyn Future<Output = bool>>>>;

/// An `on_open` handler that runs `load` on every open.
pub fn use_open_handler<F>(mut load: impl FnMut() -> F + 'static) -> OpenHandler
where
    F: Future<Output = bool> + 'static,
{
    use_callback(move |()| Box::pin(load()) as Pin<Box<dyn Future<Output = bool>>>)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisclosureLook {
    #[default]
    Subtle,
    Prominent,
}

#[derive(Props, Clone, PartialEq)]
pub struct DisclosureProps {
    /// Noun phrase; the toggle reads "Show {label}" / "Hide {label}".
    #[props(into)]
    pub label: String,
    /// Runs on every open; the toggle reads "Loading..." and is disabled
    /// until it finishes, and the body opens only if it says so.
    #[props(default)]
    pub on_open: Option<OpenHandler>,
    #[props(default)]
    pub look: DisclosureLook,
    #[props(default, into)]
    pub class: String,
    /// Optional item summary and secondary actions share the toggle's row.
    pub summary: Option<Element>,
    pub more: Option<Element>,
    #[props(default)]
    pub busy: bool,
    pub children: Element,
}

/// A disclosure toggle that shows its children only while open.
#[component]
pub fn Disclosure(props: DisclosureProps) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let mut loading = use_signal(|| false);
    let mut more_open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MenuTriggerRef>);
    let on_open = props.on_open;

    // Visiting secondary actions temporarily hides an open body without
    // triggering a second load when the user returns.
    let showing = open() && !more_open();
    let toggle = move |_| {
        more_open.set(false);
        if open() {
            if !showing {
                return;
            }
            open.set(false);
            return;
        }
        match on_open {
            Some(load) => {
                loading.set(true);
                spawn(async move {
                    let opens = load.call(()).await;
                    loading.set(false);
                    open.set(opens);
                });
            }
            None => open.set(true),
        }
    };

    let label = &props.label;
    let button_class = match props.look {
        DisclosureLook::Subtle => {
            "inline-flex items-center gap-1.5 min-h-[32px] px-2.5 py-1 rounded-[8px] text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high/70 border border-transparent hover:border-beet-border-subtle cursor-pointer transition-colors disabled:cursor-wait"
        }
        DisclosureLook::Prominent => {
            "inline-flex items-center justify-center gap-1.5 min-h-10 min-w-0 px-3 py-1.5 rounded-[8px] text-[13px] font-semibold text-beet-accent-text bg-beet-accent-surface hover:brightness-125 cursor-pointer transition-[filter,background-color] disabled:cursor-wait"
        }
    };
    rsx! {
        div {
            class: "{props.class}",
            onkeydown: move |evt| {
                if more_open() && evt.key() == Key::Escape {
                    evt.prevent_default();
                    evt.stop_propagation();
                    more_open.set(false);
                    restore_focus_to_trigger(trigger());
                }
            },
            div { class: "flex flex-wrap items-center gap-x-3 gap-y-2",
                if let Some(summary) = props.summary {
                    div { class: "flex-1 basis-64 min-w-0", {summary} }
                }
                div { class: "flex items-center gap-1 min-w-0 max-w-full",
                    button {
                        r#type: "button",
                        class: "{button_class}",
                        aria_expanded: showing,
                        aria_busy: loading() || props.busy,
                        disabled: loading() || props.busy,
                        onclick: toggle,
                        if loading() {
                            "{t.modal_loading()}"
                        } else if showing {
                            "{t.modal_hide_label(label)}"
                        } else {
                            "{t.modal_show_label(label)}"
                        }
                        if props.look == DisclosureLook::Prominent {
                            IconChevronDown { size: 15, class: if showing { "shrink-0 rotate-180" } else { "shrink-0" } }
                        }
                    }
                    if props.more.is_some() {
                        button {
                            r#type: "button",
                            class: "inline-flex shrink-0 size-10 items-center justify-center rounded-[8px] text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary aria-expanded:bg-beet-surface-high cursor-pointer transition-colors disabled:cursor-wait",
                            title: t.track_row_more_actions(),
                            aria_label: t.track_row_more_actions(),
                            aria_expanded: more_open(),
                            disabled: loading() || props.busy,
                            onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                            onclick: move |_| more_open.toggle(),
                            IconMoreHorizontal { size: 19 }
                        }
                    }
                }
            }
            if more_open() {
                {props.more}
            } else if showing {
                {props.children}
            }
        }
    }
}

/// Clicks a rendered Disclosure's toggle in tests.
#[cfg(test)]
pub(crate) struct ToggleDriver {
    dom: VirtualDom,
    toggle: dioxus::core::ElementId,
}

#[cfg(test)]
impl ToggleDriver {
    /// Renders `dom`, whose only click listener must be the toggle.
    pub(crate) fn new(mut dom: VirtualDom) -> Self {
        let clicks = super::testing::listeners(&mut dom, "click");
        assert_eq!(
            clicks.len(),
            1,
            "expected only the toggle to listen for clicks"
        );
        // What the first render started (a resource, an effect) ends before any click.
        super::testing::settle(&mut dom);
        Self {
            dom,
            toggle: clicks[0],
        }
    }

    /// Clicks the toggle and runs what that starts until nothing is left to do.
    pub(crate) fn click(&mut self) {
        super::testing::click(&mut self.dom, self.toggle);
    }

    pub(crate) fn html(&self) -> String {
        dioxus_ssr::render(&self.dom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driver(opens: bool) -> ToggleDriver {
        ToggleDriver::new(VirtualDom::new_with_props(
            |opens: bool| {
                let on_open = use_open_handler(move || async move { opens });
                rsx! {
                    Disclosure { label: "matches", on_open,
                        p { "the body" }
                    }
                }
            },
            opens,
        ))
    }

    #[test]
    fn the_body_opens_only_when_the_handler_says_so() {
        let mut kept_shut = driver(false);
        kept_shut.click();
        let html = kept_shut.html();
        assert!(!html.contains("the body"), "{html}");
        assert!(html.contains("Show matches"), "{html}");
        assert!(html.contains("aria-expanded=false"), "{html}");

        let mut opened = driver(true);
        opened.click();
        let html = opened.html();
        assert!(html.contains("the body"), "{html}");
        assert!(html.contains("Hide matches"), "{html}");
    }
}
