use dioxus::prelude::*;

use crate::components::downloads::HELD_LOOK;
use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, ChangingWords, IconLoader,
    ImportButtonRoom,
};

/// A button that is a circle with only its icon where its words do not fit.
#[component]
pub(super) fn FittingButton(
    icon: Element,
    word: &'static str,
    /// Everything it can say. It is always as wide as the longest.
    words: Vec<&'static str>,
    /// What it does, for the circle.
    name: &'static str,
    is_circle: bool,
    /// As wide as the buttons of the rows below it.
    #[props(default)]
    wide: bool,
    /// The icon stands before the word too.
    #[props(default)]
    has_icon: bool,
    #[props(default)] busy: bool,
    /// Why it cannot be pressed now.
    #[props(default)]
    held: Option<&'static str>,
    onclick: EventHandler,
) -> Element {
    let size = match is_circle {
        true => ButtonSize::IconLg,
        false => ButtonSize::Lg,
    };
    let look = button_classes(ButtonVariant::Secondary, size, ButtonShape::Pill);
    rsx! {
        button {
            r#type: "button",
            class: "{look} shrink-0 font-semibold whitespace-nowrap",
            class: if wide && !is_circle { "min-w-[192px]" },
            class: if held.is_some() { "{HELD_LOOK}" } else if busy { "cursor-wait" },
            title: held.or(is_circle.then_some(name)),
            aria_label: is_circle.then_some(name),
            aria_busy: busy,
            // It keeps the keyboard focus while it waits.
            aria_disabled: busy || held.is_some(),
            onclick: move |_| {
                if !busy && held.is_none() {
                    onclick.call(());
                }
            },
            if !is_circle {
                Sayings { words, showing: word, busy, icon: has_icon.then_some(icon), wide }
            } else if busy {
                IconLoader { size: 16 }
            } else {
                {icon}
            }
        }
    }
}

/// Every word with and without the spinner, in one place.
#[component]
fn Sayings(
    words: Vec<&'static str>,
    showing: &'static str,
    busy: bool,
    #[props(!optional)] icon: Option<Element>,
    #[props(default)] wide: bool,
) -> Element {
    let sayings = (words.into_iter()).flat_map(|word| {
        [
            (word, false, "col-start-1 row-start-1 place-items-center"),
            // The spinner takes its room from the ends of the button.
            (
                word,
                true,
                "col-start-1 row-start-1 place-items-center -mx-[12px]",
            ),
        ]
    });
    rsx! {
        span { class: "grid",
            for (word, works, align) in sayings {
                ChangingWords {
                    key: "{word} {works}",
                    words: if works { vec![] } else { vec![word.to_string()] },
                    working: works.then(|| word.to_string()),
                    showing: if word == showing && works == busy { word } else { "" },
                    icon: icon.clone(),
                    align,
                }
            }
            if wide {
                ImportButtonRoom {}
            }
        }
    }
}

/// How wide the measured element is. The desktop app hands its size on to what is around it, which
/// would take it for its own.
pub(super) fn own_width(e: &Event<ResizeData>) -> Option<f64> {
    e.stop_propagation();
    e.get_border_box_size().ok().map(|size| size.width)
}

/// How wide such a button is with its words. Measured, and never shown.
#[component]
pub(super) fn MeasuredButton(
    words: Vec<&'static str>,
    #[props(default)] has_icon: bool,
    on_width: EventHandler<f64>,
) -> Element {
    let look = button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill);
    let icon = has_icon.then(|| rsx! {});
    rsx! {
        span {
            class: "{look} w-max font-semibold whitespace-nowrap",
            onresize: move |e: Event<ResizeData>| {
                if let Some(width) = own_width(&e) {
                    on_width.call(width);
                }
            },
            Sayings { words, showing: "", busy: false, icon }
        }
    }
}
