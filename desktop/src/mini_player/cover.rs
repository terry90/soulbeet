//! The cover of the mini player. For five seconds after a Drop it is the Undo button.

use dioxus::prelude::*;
use ui::{monotonic_ms, use_i18n, ArtFallbackKind, CoverImage, IconUndo, PlayerTrack, Removal, UNDO_MS};

use crate::desktop_state::MiniUndo;

/// The cover without the line along its edge and 5px of room on each side.
const WORD_ROOM: f64 = 66.0;
/// Along the edge, from the top centre clockwise.
const EDGE: &str = "M40 1H72A7 7 0 0 1 79 8V72A7 7 0 0 1 72 79H8A7 7 0 0 1 1 72V8A7 7 0 0 1 8 1Z";
const LAYER: &str = "absolute inset-0 rounded-[8px] flex flex-col items-center justify-center gap-1 bg-beet-canvas/76 text-beet-leaf-text text-[11px] leading-[14px] font-semibold";

#[component]
pub fn Cover(
    track: Option<PlayerTrack>,
    undo: Option<MiniUndo>,
    /// Whether the keyboard is on Undo.
    focused: Signal<bool>,
    on_undo: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let mut focused = focused;
    let mut word_fits = use_signal(|| true);
    let mut leaving = use_signal(|| None::<MiniUndo>);
    if undo.is_some() && *leaving.peek() != undo {
        leaving.set(undo.clone());
    }
    let word = t.modal_undo();
    let picture = if undo.is_some() {
        "w-full h-full blur-[6px] scale-[1.2]"
    } else {
        "w-full h-full"
    };

    rsx! {
        div { class: "relative w-20 h-20 shrink-0",
            div { class: "w-full h-full rounded-[8px] overflow-hidden bg-beet-surface flex items-center justify-center",
                div { class: picture,
                    CoverImage {
                        src: track.as_ref().and_then(|t| t.cover_art_url.clone()),
                        alt: track.as_ref().map(|t| t.title.clone()).unwrap_or_default(),
                        img_class: "w-full h-full object-cover pointer-events-none".to_string(),
                        fallback_class: "w-full h-full border-0".to_string(),
                        kind: ArtFallbackKind::Track,
                        icon_size: 26,
                    }
                }
            }
            div { class: "absolute inset-0 rounded-[8px] border border-beet-border-subtle pointer-events-none" }
            // Fonts and languages differ in width, so the word is measured before it is needed.
            span {
                class: "absolute invisible pointer-events-none whitespace-nowrap text-[11px] leading-[14px] font-semibold",
                aria_hidden: "true",
                onresize: move |evt| {
                    if let Ok(size) = evt.get_border_box_size() {
                        word_fits.set(size.width <= WORD_ROOM);
                    }
                },
                "{word}"
            }
            if let Some(undo) = undo {
                {
                    // Keeps a title of the other writing direction from turning the words around it.
                    let title = format!("\u{2068}{}\u{2069}", undo.title);
                    let name = match undo.removal {
                        Removal::FromMix => t.undo_removed_from_mix_aria(title),
                        _ => t.undo_dropped_aria(title),
                    };
                    let key = undo.notice.key.clone();
                    rsx! {
                        button {
                            r#type: "button",
                            title: "{name}",
                            aria_label: "{name}",
                            class: "{LAYER} hover:bg-beet-canvas/66 active:scale-[.97] cursor-pointer transition-[background-color,transform]",
                            onmousedown: move |evt| evt.stop_propagation(),
                            onfocus: move |_| focused.set(true),
                            onblur: move |_| focused.set(false),
                            onclick: move |_| on_undo.call(key.clone()),
                            UndoFace { undo, word_fits }
                        }
                    }
                }
            } else if let Some(undo) = leaving() {
                div {
                    class: "{LAYER} beet-undo-out pointer-events-none",
                    aria_hidden: "true",
                    // The end of the line inside also arrives here.
                    onanimationend: move |evt| {
                        if evt.animation_name() == "beet-undo-out" {
                            leaving.set(None);
                        }
                    },
                    UndoFace { undo, word_fits }
                }
            }
        }
    }
}

#[component]
fn UndoFace(undo: MiniUndo, word_fits: ReadSignal<bool>) -> Element {
    let t = use_i18n();
    rsx! {
        // The line is a CSS animation, so the next Drop needs another element.
        for notice in [undo.notice] {
            Countdown { key: "{notice.key}-{notice.deadline_ms}", notice }
        }
        if word_fits() {
            IconUndo { size: 24, class: "[stroke-width:2]".to_string() }
            span { class: "whitespace-nowrap", "{t.modal_undo()}" }
        } else {
            IconUndo { size: 32, class: "[stroke-width:2]".to_string() }
        }
    }
}

#[component]
fn Countdown(notice: ui::UndoNotice) -> Element {
    let mut elapsed = use_signal(|| notice.elapsed_ms(monotonic_ms()));
    rsx! {
        svg {
            class: "absolute inset-0 w-full h-full pointer-events-none",
            view_box: "0 0 80 80",
            fill: "none",
            stroke_width: "2",
            "aria-hidden": "true",
            onmounted: move |_| elapsed.set(notice.elapsed_ms(monotonic_ms())),
            path { d: EDGE, class: "stroke-beet-border-strong" }
            path {
                d: EDGE,
                "pathLength": "100",
                class: "stroke-beet-leaf-solid beet-countdown-edge",
                style: "--beet-countdown-duration:{UNDO_MS}ms;animation-delay:-{elapsed}ms;",
            }
        }
    }
}
