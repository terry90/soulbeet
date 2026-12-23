//! Keeps an album, a playlist or a mix on this computer.

use client_core::models::PinTarget;
use dioxus::prelude::*;
use ui::{
    use_i18n, CollectionCircle, IconAlertTriangle, IconClock, IconCloudCheck, IconCloudOff,
    IconDownload, StudioMenuItem, Translator,
};

use crate::desktop_state::{use_desktop_studio, OfflineCopy};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum OfflineLook {
    /// On the page of a collection.
    #[default]
    Circle,
    /// In a list, with a word or a count.
    Chip,
    /// On the card of an album.
    Tile,
}

#[component]
pub fn OfflineButton(
    target: PinTarget,
    name: String,
    /// What keeps it on this computer, its own pin or one that holds it as well.
    pins: Vec<PinTarget>,
    /// How many of its `total` songs are here.
    saved: usize,
    total: usize,
    #[props(default)] look: OfflineLook,
) -> Element {
    let mut studio = use_desktop_studio();
    let copy = studio.collections.offline_copy(&pins, saved, total);
    let disabled = total == 0 && pins.is_empty();
    use_effect(use_reactive((&pins, &copy), move |(pins, copy)| {
        if copy == OfflineCopy::Complete {
            for pin in &pins {
                studio.collections.forget_finished_work(pin);
            }
        }
    }));
    let on_click = use_callback(move |()| match copy {
        OfflineCopy::None | OfflineCopy::Incomplete { .. } => {
            studio.pin_target_offline(pins.first().unwrap_or(&target).clone(), name.clone());
        }
        OfflineCopy::Waiting | OfflineCopy::Loading { .. } => {
            studio.stop_offline_download(pins.clone(), name.clone());
        }
        OfflineCopy::Complete => studio.unpin_target_offline(pins.clone(), name.clone()),
    });
    match look {
        OfflineLook::Circle => rsx! {
            OfflineCircle { copy, disabled, on_click }
        },
        OfflineLook::Chip => rsx! { OfflineChip { copy, saved, total, on_click } },
        OfflineLook::Tile => rsx! { OfflineTile { copy, on_click } },
    }
}

fn press_label(t: Translator, copy: OfflineCopy) -> String {
    match copy {
        OfflineCopy::None => t.library_offline_keep().to_string(),
        OfflineCopy::Waiting => t.library_offline_waiting().to_string(),
        OfflineCopy::Loading { done, total } => t.library_offline_loading(done, total),
        OfflineCopy::Incomplete { done, total } => t.library_offline_incomplete(done, total),
        OfflineCopy::Complete => t.library_offline_remove().to_string(),
    }
}

#[component]
fn OfflineSign(copy: OfflineCopy, size: u32) -> Element {
    match copy {
        OfflineCopy::None => rsx! { IconDownload { size } },
        OfflineCopy::Waiting => rsx! { IconClock { size } },
        OfflineCopy::Loading { done, total } => rsx! { Ring { done, total, size } },
        OfflineCopy::Incomplete { .. } => rsx! { IconAlertTriangle { size } },
        OfflineCopy::Complete => rsx! { IconCloudCheck { size } },
    }
}

#[component]
pub fn OfflineCircle(copy: OfflineCopy, disabled: bool, on_click: EventHandler<()>) -> Element {
    let t = use_i18n();
    rsx! {
        CollectionCircle {
            label: press_label(t, copy),
            class: match copy {
                OfflineCopy::Incomplete { .. } => "text-beet-gold",
                OfflineCopy::Loading { .. } | OfflineCopy::Complete => "text-beet-leaf-text",
                _ => "text-beet-text-secondary hover:text-beet-text-primary",
            },
            disabled,
            on_click,
            OfflineSign { copy, size: 18 }
        }
    }
}

#[component]
fn OfflineChip(
    copy: OfflineCopy,
    saved: usize,
    total: usize,
    on_click: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let label = press_label(t, copy);
    let look = match copy {
        OfflineCopy::None => {
            "bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary hover:text-beet-leaf-text font-medium"
        }
        OfflineCopy::Incomplete { .. } => "bg-beet-surface-high border-beet-gold/35 text-beet-gold font-semibold",
        OfflineCopy::Complete => "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text font-semibold",
        _ => "bg-beet-surface-high border-beet-border-subtle text-beet-leaf-text font-semibold",
    };
    let word = match copy {
        OfflineCopy::None => Some(t.library_desktop_pin_short()),
        OfflineCopy::Complete => Some(t.library_desktop_pinned_short()),
        _ => None,
    };
    rsx! {
        button {
            r#type: "button",
            title: "{label}",
            aria_label: word.is_none().then(|| label.clone()),
            class: "inline-flex items-center gap-1 h-7 px-2.5 rounded-full border text-[11px] cursor-pointer shrink-0 {look}",
            onclick: move |_| on_click.call(()),
            OfflineSign { copy, size: 12 }
            if let Some(word) = word {
                span { "{word}" }
            } else {
                span { class: "tabular-nums-mono", "{saved}/{total}" }
            }
        }
    }
}

#[component]
fn OfflineTile(copy: OfflineCopy, on_click: EventHandler<()>) -> Element {
    let label = press_label(use_i18n(), copy);
    let look = match copy {
        OfflineCopy::None => "text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high",
        OfflineCopy::Incomplete { .. } => "bg-beet-surface-high text-beet-gold",
        OfflineCopy::Complete => "bg-beet-leaf-surface text-beet-leaf-text",
        _ => "bg-beet-surface-high text-beet-leaf-text",
    };
    rsx! {
        button {
            r#type: "button",
            title: "{label}",
            aria_label: "{label}",
            class: "w-7 h-7 rounded-md inline-flex items-center justify-center cursor-pointer shrink-0 {look}",
            onclick: move |evt| {
                evt.stop_propagation();
                on_click.call(());
            },
            OfflineSign { copy, size: 13 }
        }
    }
}

/// Gives up the whole offline copy, for a song that can never be downloaded. A menu that is open
/// keeps its entries, whatever comes in meanwhile.
#[component]
pub fn OfflineRemovalItem(name: String, pins: Vec<PinTarget>, saved: usize, total: usize) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let offered = use_hook(|| {
        let copy = studio.collections.offline_copy(&pins, saved, total);
        matches!(copy, OfflineCopy::Incomplete { .. })
    });
    rsx! {
        if offered {
            StudioMenuItem {
                icon: rsx! { IconCloudOff { size: 16 } },
                label: t.library_offline_remove(),
                on_pick: move |()| studio.unpin_target_offline(pins.clone(), name.clone()),
            }
        }
    }
}

#[component]
fn Ring(done: usize, total: usize, size: u32) -> Element {
    let share = done * 100 / total.max(1);
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 18 18",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "2",
            "aria-hidden": "true",
            class: "shrink-0 -rotate-90",
            circle { cx: "9", cy: "9", r: "8", class: "opacity-25" }
            circle {
                cx: "9",
                cy: "9",
                r: "8",
                stroke_linecap: "round",
                "pathLength": "100",
                stroke_dasharray: "{share} 100",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(copy: OfflineCopy) -> String {
        let mut dom = VirtualDom::new_with_props(
            |copy: OfflineCopy| rsx! { OfflineCircle { copy, disabled: false, on_click: |()| {} } },
            copy,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn every_state_says_what_a_press_does_and_no_state_changes_the_size() {
        let size = "w-[44px] h-[44px] md:w-[40px] md:h-[40px]";
        for (copy, label) in [
            (OfflineCopy::None, "Keep offline"),
            (OfflineCopy::Waiting, "Stop download (waiting)"),
            (OfflineCopy::Loading { done: 3, total: 12 }, "Stop download (3 of 12)"),
            (OfflineCopy::Incomplete { done: 3, total: 12 }, "Download the rest (3 of 12)"),
            (OfflineCopy::Complete, "Remove offline copy"),
        ] {
            let html = circle(copy);
            assert!(html.contains(&format!(r#"title="{label}""#)), "{html}");
            assert!(html.contains(&format!(r#"aria-label="{label}""#)), "{html}");
            assert!(html.contains(size), "{html}");
            assert!(html.contains(r#"width="18""#), "{html}");
            assert!(!html.contains("<span"), "no words that widen it: {html}");
        }
    }

    #[test]
    fn the_ring_shows_the_share_that_is_done() {
        assert!(circle(OfflineCopy::Loading { done: 3, total: 12 }).contains(r#"stroke-dasharray="25 100""#));
    }
}
