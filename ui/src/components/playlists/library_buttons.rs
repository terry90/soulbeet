use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::components::song_list::{ToolButton, ONE_LINE, PILL, WORDED};
use crate::{IconListPlus, IconPlus};

const GAP: f64 = 8.0;
/// Widest a round button gets.
const CIRCLE: f64 = 44.0;

/// Which of the two keep their word in `room`. New Playlist loses its word first, a plus says it too.
fn words(new: f64, import: f64, room: f64) -> (bool, bool) {
    // Sizes are rounded to fractions of a pixel.
    let room = room + 0.5 - GAP;
    (new + import <= room, CIRCLE + import <= room)
}

/// New Playlist and Import Playlist, always side by side.
#[component]
pub fn PlaylistLibraryButtons(
    on_new: EventHandler,
    on_import: EventHandler,
    /// Why neither works now.
    #[props(default)]
    disabled: Option<&'static str>,
) -> Element {
    const LOOK: &str = "font-semibold";
    let t = use_i18n();
    let (new, import) = (t.playlists_new_title(), t.playlists_import_title());
    let mut room = use_signal(|| f64::INFINITY);
    let mut widths = use_signal(|| [0.0; 2]);
    let shown = use_memo(move || words(widths()[0], widths()[1], room()));
    let width = crate::own_width;
    let needed = widths()[0] + GAP + widths()[1];
    rsx! {
        div {
            class: "relative min-w-0",
            // As wide as with both words, so that leaving one out makes no new room for it.
            style: (needed > GAP).then(|| format!("flex: 0 1 {needed}px")),
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(width);
                }
            },
            // The words, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div { class: "flex w-max",
                    for (place, word) in [new, import].into_iter().enumerate() {
                        span {
                            key: "{place}",
                            class: "{PILL} {ONE_LINE} {WORDED} {LOOK}",
                            onresize: move |e: Event<ResizeData>| {
                                if let Ok(width) = width(&e) {
                                    widths.write()[place] = width;
                                }
                            },
                            span { class: "w-[16px]" }
                            "{word}"
                        }
                    }
                }
            }
            div { class: "flex items-center gap-[8px]",
                ToolButton {
                    word: new,
                    title: disabled.unwrap_or(new),
                    worded: shown().0,
                    held: disabled.is_some(),
                    working: false,
                    class: "{LOOK} border-transparent bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105",
                    onclick: move |()| on_new.call(()),
                    icon: rsx! { IconPlus { size: 16 } },
                }
                ToolButton {
                    word: import,
                    title: disabled.unwrap_or(import),
                    worded: shown().1,
                    held: disabled.is_some(),
                    working: false,
                    class: "{LOOK} border-beet-accent-solid/45 bg-beet-accent-surface text-beet-accent-text hover:bg-beet-accent-solid hover:text-beet-text-primary",
                    onclick: move |()| on_import.call(()),
                    icon: rsx! { IconListPlus { size: 16 } },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners, resize};
    use soulbeet_i18n::{Locale, Translator};
    use std::cell::Cell;

    thread_local! {
        static PRESSED: Cell<u32> = const { Cell::new(0) };
    }

    type Props = (Locale, Option<&'static str>);

    fn buttons(locale: Locale, disabled: Option<&'static str>) -> VirtualDom {
        VirtualDom::new_with_props(
            |(locale, disabled): Props| {
                use_context_provider(|| Signal::new(locale));
                let press = |_| PRESSED.set(PRESSED.get() + 1);
                rsx! {
                    PlaylistLibraryButtons { on_new: press, on_import: press, disabled }
                }
            },
            (locale, disabled),
        )
    }

    #[test]
    fn what_has_no_room_becomes_a_circle_with_its_name() {
        for locale in [Locale::En, Locale::De, Locale::Fr, Locale::Es, Locale::Ru] {
            let mut dom = buttons(locale, None);
            let [room, new, import] = listeners(&mut dom, "resize")[..] else {
                panic!("the row and both words")
            };
            let t = Translator(locale);
            let named = |html: &str| {
                [t.playlists_new_title(), t.playlists_import_title()]
                    .map(|name| html.contains(&format!("aria-label=\"{name}\"")))
            };
            for (width, circles) in [
                (305.0, [false, false]),
                (304.0, [true, false]),
                (209.0, [true, false]),
                (208.0, [true, true]),
            ] {
                // In the order of the page. The desktop app hands each size on to the elements around.
                resize(&mut dom, room, width);
                resize(&mut dom, new, 140.0);
                resize(&mut dom, import, 157.0);
                let html = dioxus_ssr::render(&dom);
                assert_eq!(named(&html), circles, "{locale:?} in {width}: {html}");
                assert!(!html.contains("flex-wrap"), "{html}");
            }
        }
    }

    #[test]
    fn both_say_why_they_do_not_work() {
        let mut dom = buttons(Locale::En, Some("Connect a server"));
        for button in listeners(&mut dom, "click") {
            click(&mut dom, button);
        }
        assert_eq!(PRESSED.get(), 0);
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("title=\"Connect a server\"").count(), 2);
        assert_eq!(html.matches("aria-disabled=\"true\"").count(), 2);
    }
}
