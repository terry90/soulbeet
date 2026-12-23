//! The order of the sources, and the service they come from.

use dioxus::prelude::*;
use shared::source_pick::{Filters, SourceSort};
use soulbeet_i18n::use_i18n;

use super::controller::PickHandle;
use super::focus;
use super::words::sort_name;
use crate::{
    use_close_menu, IconCheck, IconChevronDown, IconSlidersHorizontal, MenuTriggerRef, StudioMenu,
    StudioMenuDivider,
};

const PILL: &str = "rounded-full border inline-flex items-center whitespace-nowrap transition-colors cursor-pointer";
const PILL_OFF: &str = "bg-beet-surface-high border-beet-border-default hover:bg-beet-surface-highest text-beet-text-primary";
const PILL_ON: &str = "bg-beet-accent-surface border-beet-accent-text/45 text-beet-accent-text";

/// The narrow page has one button for all of it. Next to a long `title` it keeps only its icon.
#[component]
pub(super) fn FilterButton(pick: PickHandle, filters: Filters, title: &'static str) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MenuTriggerRef>);
    let mut room = use_signal(|| f64::MAX);
    let mut needed = use_signal(|| 0.0_f64);
    let icon_only = needed() > room();
    let active = filters.active;
    let name = match active {
        0 => t.search_filters().to_string(),
        _ => t.search_filters_active(active),
    };
    let label = |icon_only: bool| {
        rsx! {
            IconSlidersHorizontal { size: 16 }
            if !icon_only {
                "{t.search_filters()}"
            }
            if active > 0 {
                span {
                    class: "min-w-[20px] h-[20px] rounded-full inline-flex items-center justify-center bg-beet-accent-text text-beet-sunken text-[12px] font-bold",
                    class: if icon_only { "absolute -top-[6px] -right-px" } else { "" },
                    "{active}"
                }
            }
        }
    };
    let tone = if active > 0 { PILL_ON } else { PILL_OFF };
    let width = |e: Event<ResizeData>| e.get_border_box_size().map_or(0.0, |size| size.width);
    rsx! {
        // As wide as the head, and as the title with the whole button.
        div {
            aria_hidden: "true",
            class: "absolute inset-x-0 top-0 h-0 overflow-hidden invisible",
            onresize: move |e| room.set(width(e)),
            div {
                class: "w-max flex items-center",
                onresize: move |e| {
                    // It would be taken for the size of the head as well.
                    e.stop_propagation();
                    needed.set(width(e));
                },
                span { class: "ml-[20px] mr-[8px] text-[20px] font-bold font-display tracking-[-0.015em] whitespace-nowrap", "{title}" }
                span { class: "px-[16px] border gap-[8px] inline-flex items-center text-[14px] font-semibold whitespace-nowrap", {label(false)} }
            }
        }
        div { class: "relative shrink-0",
            button {
                r#type: "button",
                aria_haspopup: "menu",
                aria_expanded: open(),
                // The menu ends with the button, not with its icon.
                "data-menu-circle": "",
                aria_label: "{name}",
                title: icon_only.then(|| name.clone()),
                class: "{PILL} {tone} h-[44px] text-[14px] font-semibold",
                class: if icon_only { "relative w-[44px] justify-center" } else { "px-[16px] gap-[8px]" },
                onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                onclick: move |_| open.toggle(),
                {label(icon_only)}
            }
            if open() {
                FilterMenu { pick, filters, trigger: trigger(), sources: true, on_close: move |_| open.set(false) }
            }
        }
    }
}

/// The wide page shows the services, and the order as a button. However many services answer, it is
/// one line, so that the sources below it never move.
#[component]
pub(super) fn FilterLine(pick: PickHandle, filters: Filters) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MenuTriggerRef>);
    let only = filters.service.clone();
    let all = (None, t.search_filter_all().to_string());
    let services = (filters.services.iter()).map(|(service, sources)| {
        (
            Some(service.id.clone()),
            format!("{} ({sources})", service.name),
        )
    });
    // The finger or the pointer has 44 px.
    let pill = |on: bool| {
        let tone = match on {
            true => PILL_ON,
            false => "bg-beet-surface-high border-beet-border-subtle hover:border-beet-border-default text-beet-text-secondary",
        };
        format!("{PILL} {tone} relative h-[36px] px-[14px] gap-[6px] text-[13px] font-medium before:absolute before:-inset-y-[5px] before:inset-x-0")
    };
    rsx! {
        div { class: "mb-[16px] flex gap-[8px]",
            // Its margins and paddings leave room for the focus and for the finger.
            div {
                class: "relative min-w-0 flex-1 -mx-[4px] px-[4px] -my-[5px] py-[5px] flex gap-[8px] overflow-x-auto no-scrollbar fade-right",
                "data-services": "",
                onmounted: |_| focus::watch_services(),
                for (id, name) in [all].into_iter().chain(services) {
                    button {
                        key: "{name}",
                        r#type: "button",
                        class: "shrink-0 {pill(only == id)}",
                        aria_pressed: only == id,
                        onclick: move |_| pick.set_service(id.clone()),
                        "{name}"
                    }
                }
            }
            div { class: "relative shrink-0",
                button {
                    r#type: "button",
                    aria_haspopup: "menu",
                    aria_expanded: open(),
                    "data-menu-circle": "",
                    class: pill(false),
                    onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                    onclick: move |_| open.toggle(),
                    "{t.search_sort_label()}"
                    span { class: "text-beet-text-primary", "{sort_name(t, filters.sort)}" }
                    IconChevronDown { size: 14 }
                }
                if open() {
                    FilterMenu { pick, filters, trigger: trigger(), sources: false, on_close: move |_| open.set(false) }
                }
            }
        }
    }
}

#[component]
fn FilterMenu(
    pick: PickHandle,
    filters: Filters,
    trigger: Option<MenuTriggerRef>,
    /// Whether it also has the services.
    sources: bool,
    on_close: EventHandler,
) -> Element {
    let t = use_i18n();
    let services: Vec<(Option<String>, String, Option<usize>)> =
        [(None, t.search_filter_all().to_string(), None)]
            .into_iter()
            .chain((filters.services.iter()).map(|(service, sources)| {
                (
                    Some(service.id.clone()),
                    service.name.clone(),
                    Some(*sources),
                )
            }))
            .collect();
    const TITLE: &str = "px-[10px] pt-[10px] pb-[4px] text-[12px] font-medium leading-[16px] text-beet-text-secondary";
    rsx! {
        StudioMenu {
            aria_label: if sources { t.search_filters().to_string() } else { t.search_sort_sources_aria().to_string() },
            popover_class: "w-[288px]",
            trigger_el: trigger,
            on_close: move |_| on_close.call(()),
            div { role: "group", aria_label: t.search_sort_label(),
                if sources {
                    p { class: TITLE, aria_hidden: "true", "{t.search_sort_label()}" }
                }
                for sort in SourceSort::ALL {
                    Entry {
                        key: "{sort:?}",
                        name: sort_name(t, sort),
                        chosen: filters.sort == sort,
                        on_choose: move |()| pick.set_sort(sort),
                    }
                }
            }
            if sources {
                StudioMenuDivider {}
                div { role: "group", aria_label: t.downloads_label_source(),
                    p { class: TITLE, aria_hidden: "true", "{t.downloads_label_source()}" }
                    for (id, name, sources) in services {
                        Entry {
                            key: "{name}",
                            chosen: filters.service == id,
                            name,
                            sources,
                            on_choose: move |()| pick.set_service(id.clone()),
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Entry(
    #[props(into)] name: String,
    chosen: bool,
    #[props(default)] sources: Option<usize>,
    on_choose: EventHandler,
) -> Element {
    let close = use_close_menu();
    rsx! {
        button {
            r#type: "button",
            role: "menuitemradio",
            aria_checked: chosen,
            class: "w-full min-h-[44px] flex items-center gap-[12px] px-[10px] rounded-[8px] text-left text-[14px] font-medium leading-[20px] text-beet-text-primary hover:bg-beet-surface-highest focus:bg-beet-surface-highest transition-colors cursor-pointer",
            onclick: move |_| {
                close.call(());
                on_choose.call(());
            },
            span { class: "w-[16px] shrink-0 text-beet-accent-text",
                if chosen {
                    IconCheck { size: 16 }
                }
            }
            span { class: "min-w-0 flex-1 [overflow-wrap:anywhere]", "{name}" }
            if let Some(sources) = sources {
                span { class: "text-[13px] text-beet-text-secondary", "{sources}" }
            }
        }
    }
}
