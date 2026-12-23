use dioxus::prelude::*;

use crate::HELD_LOOK;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowActionVariant {
    #[default]
    Secondary,
    Primary,
    Accent,
}

#[derive(Props, Clone, PartialEq)]
pub struct RowActionProps {
    /// An action of the row is running; every action waits for it.
    #[props(default)]
    pub busy: bool,
    /// The action cannot run yet.
    #[props(default)]
    pub disabled: bool,
    /// Why the action cannot run now. It keeps the keyboard focus, unlike a disabled one.
    #[props(default)]
    pub held: Option<&'static str>,
    #[props(default)]
    pub variant: RowActionVariant,
    pub onclick: EventHandler,
    pub children: Element,
}

/// A tactile button for an action on a list row, aligned with Soulbeet DESIGN.md tokens.
#[component]
pub fn RowAction(props: RowActionProps) -> Element {
    let cursor = if props.busy {
        "cursor-wait"
    } else {
        "cursor-pointer disabled:cursor-not-allowed"
    };
    let tone = match props.variant {
        RowActionVariant::Secondary => {
            "bg-beet-surface-high/80 border-beet-border-default text-beet-text-primary font-medium enabled:hover:bg-beet-surface-highest enabled:hover:border-beet-border-strong"
        }
        RowActionVariant::Primary => {
            "bg-beet-leaf-solid border-transparent text-beet-leaf-ink font-semibold enabled:hover:brightness-105"
        }
        RowActionVariant::Accent => {
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text font-semibold enabled:hover:brightness-110"
        }
    };
    rsx! {
        button {
            r#type: "button",
            class: "inline-flex items-center justify-center gap-1.5 min-h-11 py-1.5 px-3.5 max-w-full [overflow-wrap:anywhere] rounded-[8px] border text-[13px] transition-[color,background-color,border-color,filter] duration-150 disabled:opacity-50 {tone} {cursor}",
            class: if props.held.is_some() && !props.disabled { "{HELD_LOOK}" },
            disabled: props.busy || props.disabled,
            aria_disabled: props.held.is_some(),
            title: props.held,
            aria_busy: props.busy,
            onclick: move |evt: Event<MouseData>| {
                evt.stop_propagation();
                if props.held.is_none() {
                    props.onclick.call(());
                }
            },
            {props.children}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(busy: bool, disabled: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(busy, disabled): (bool, bool)| {
                rsx! {
                    RowAction { busy, disabled, onclick: |_| {}, "Retry import" }
                }
            },
            (busy, disabled),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn busy_and_disabled_both_disable_but_only_busy_waits() {
        let idle = render(false, false);
        assert!(idle.contains("Retry import"));
        assert!(!idle.contains("disabled=true"));
        assert!(idle.contains("cursor-pointer"));

        let busy = render(true, false);
        assert!(busy.contains("disabled=true"));
        assert!(busy.contains("aria-busy=true"));
        assert!(busy.contains("cursor-wait"));

        let not_ready = render(false, true);
        assert!(not_ready.contains("disabled=true"));
        assert!(!not_ready.contains("aria-busy=true"));
        assert!(!not_ready.contains("cursor-wait"));
    }
}
