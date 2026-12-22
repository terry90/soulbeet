//! Keeps an album, a playlist or a mix on this computer.

use client_core::models::PinTarget;
use dioxus::prelude::*;
use ui::{
    use_i18n, CollectionCircle, IconAlertTriangle, IconClock, IconCloudCheck, IconDownload,
};

use crate::desktop_state::{use_desktop_studio, OfflineCopy};

#[component]
pub fn OfflineButton(
    target: PinTarget,
    name: String,
    /// It is to stay on this computer.
    kept: bool,
    /// How many of its `total` songs are here.
    saved: usize,
    total: usize,
) -> Element {
    let mut studio = use_desktop_studio();
    let copy = studio.collections.offline_copy(&target, kept, saved, total);
    use_effect(use_reactive((&target, &copy), move |(target, copy)| {
        if copy == OfflineCopy::Complete {
            studio.collections.forget_finished_work(&target);
        }
    }));
    rsx! {
        OfflineCircle {
            copy,
            disabled: total == 0 && !kept,
            on_click: move |()| match copy {
                OfflineCopy::None | OfflineCopy::Incomplete { .. } => {
                    studio.pin_target_offline(target.clone(), name.clone());
                }
                _ => studio.unpin_target_offline(target.clone(), name.clone()),
            },
        }
    }
}

#[component]
pub fn OfflineCircle(copy: OfflineCopy, disabled: bool, on_click: EventHandler<()>) -> Element {
    let t = use_i18n();
    let label = match copy {
        OfflineCopy::None => t.library_offline_keep().to_string(),
        OfflineCopy::Waiting => t.library_offline_waiting().to_string(),
        OfflineCopy::Loading { done, total } => t.library_offline_loading(done, total),
        OfflineCopy::Incomplete { done, total } => t.library_offline_incomplete(done, total),
        OfflineCopy::Complete => t.library_offline_remove().to_string(),
    };
    rsx! {
        CollectionCircle {
            label,
            class: match copy {
                OfflineCopy::Incomplete { .. } => "text-beet-gold",
                OfflineCopy::Loading { .. } | OfflineCopy::Complete => "text-beet-leaf-text",
                _ => "text-beet-text-secondary hover:text-beet-text-primary",
            },
            disabled,
            on_click,
            match copy {
                OfflineCopy::None => rsx! { IconDownload { size: 18 } },
                OfflineCopy::Waiting => rsx! { IconClock { size: 18 } },
                OfflineCopy::Loading { done, total } => rsx! { Ring { done, total } },
                OfflineCopy::Incomplete { .. } => rsx! { IconAlertTriangle { size: 18 } },
                OfflineCopy::Complete => rsx! { IconCloudCheck { size: 18 } },
            }
        }
    }
}

#[component]
fn Ring(done: usize, total: usize) -> Element {
    let share = done * 100 / total.max(1);
    rsx! {
        svg {
            width: "18",
            height: "18",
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
