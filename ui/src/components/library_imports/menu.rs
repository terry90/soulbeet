use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::components::downloads::HELD_LOOK;
use crate::{
    restore_focus_to_trigger, IconInfo, IconMoreHorizontal, IconX, MenuTriggerRef, StudioMenu,
};

/// The dots of an import, which look and stand like those of a song.
#[component]
pub(super) fn ImportMenu(
    folder: String,
    can_cancel: bool,
    /// Why nothing can be changed now.
    held: Option<&'static str>,
    /// It was asked for something already.
    busy: bool,
    on_details: EventHandler,
    on_cancel: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MenuTriggerRef>);
    let name = t.track_row_actions_for(&folder);
    let on_pick = use_callback(move |action: EventHandler| {
        open.set(false);
        restore_focus_to_trigger(trigger());
        action.call(());
    });
    rsx! {
        div { class: "relative shrink-0 -ml-[12px]",
            button {
                r#type: "button",
                aria_haspopup: "menu",
                aria_expanded: open(),
                aria_label: "{name}",
                title: "{name}",
                class: "group/dots -mr-[14px] w-[44px] h-[44px] pl-[2px] rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary aria-expanded:text-beet-text-primary transition-colors cursor-pointer",
                onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                onclick: move |_| open.toggle(),
                span { class: "w-[32px] h-[32px] rounded-full inline-flex items-center justify-center group-hover/dots:bg-beet-surface-high group-aria-expanded/dots:bg-beet-surface-highest transition-colors",
                    IconMoreHorizontal { size: 18 }
                }
            }
            if open() {
                StudioMenu {
                    aria_label: name.clone(),
                    trigger_el: trigger(),
                    on_close: move |_| open.set(false),
                    Item {
                        icon: rsx! { IconInfo { size: 16 } },
                        label: t.downloads_diag_details(),
                        onclick: move |()| on_pick.call(on_details),
                    }
                    if can_cancel {
                        div { role: "separator", class: "my-[6px] border-t border-beet-border-default" }
                        Item {
                            icon: rsx! { IconX { size: 16 } },
                            label: t.activity_cancel_remaining(),
                            hint: t.activity_cancel_remaining_hint(),
                            danger: true,
                            busy,
                            held,
                            onclick: move |()| on_pick.call(on_cancel),
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Item(
    icon: Element,
    label: &'static str,
    #[props(default)] hint: Option<&'static str>,
    #[props(default)] danger: bool,
    #[props(default)] busy: bool,
    #[props(default)] held: Option<&'static str>,
    onclick: EventHandler,
) -> Element {
    let (icon_tone, text_tone) = match danger {
        true => ("text-beet-crimson-text", "text-beet-crimson-text"),
        false => ("text-beet-text-secondary", "text-beet-text-primary"),
    };
    let is_off = busy || held.is_some();
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            // A menu of 288 px, or as wide as a menu gets.
            class: "w-full min-w-[min(274px,calc(18rem-14px))] min-h-[44px] flex items-start gap-[12px] p-[10px] rounded-[8px] text-left hover:bg-beet-surface-highest focus:bg-beet-surface-highest transition-colors cursor-pointer",
            class: if is_off { "{HELD_LOOK}" },
            title: held,
            aria_disabled: is_off,
            onclick: move |_| {
                if !is_off {
                    onclick.call(());
                }
            },
            span { class: "h-[20px] inline-flex items-center shrink-0 {icon_tone}", {icon} }
            span { class: "min-w-0 flex-1",
                span { class: "block text-[14px] font-medium leading-[20px] {text_tone}", "{label}" }
                if let Some(hint) = hint {
                    span { class: "block text-[12px] leading-[1.45] text-beet-text-secondary", "{hint}" }
                }
            }
        }
    }
}
