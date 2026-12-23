use dioxus::prelude::*;

use crate::{UndoNotices, UndoPlace};

/// Room between two messages, in px.
const GAP: f64 = 8.0;

/// The messages at the lower end of the page: `children` above the notice with Undo, so that a
/// message never covers what can still be taken back. Only that notice lies over Now Playing and
/// the drawers, a message stays with the page below them. `--beet-notices-h` on `:root` is the
/// height that others at this end have to leave free.
#[component]
pub fn PageNotices(children: Element) -> Element {
    let mut height = use_signal(|| 0.0);
    rsx! {
        style { ":root {{ --beet-notices-h: {height}px; }}" }
        div { class: "beet-undo-page",
            div {
                class: "flex flex-col pointer-events-none",
                onresize: move |e: Event<ResizeData>| {
                    let own = e.get_border_box_size().map_or(0.0, |size| size.height);
                    let now = if own > 0.0 { own + GAP } else { 0.0 };
                    if *height.peek() != now {
                        height.set(now);
                    }
                },
                div { class: "relative z-30", {children} }
                // Its layer is never empty, so the gap comes with what it shows.
                UndoNotices { place: UndoPlace::Page, class: "relative z-[60] has-[[data-undo],[data-undo-rest]]:mt-[8px]" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{use_undo_host, UndoOffer};

    // Without a runtime the five seconds are over at once.
    #[tokio::test]
    async fn a_message_stands_above_what_can_be_taken_back() {
        fn app() -> Element {
            let host = use_undo_host();
            use_hook(move || host.offer(UndoOffer::new("one", "Dropped")));
            rsx! {
                PageNotices { p { "Queued" } }
            }
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let html = dioxus_ssr::render(&dom);
        let at = |text: &str| {
            html.find(text)
                .unwrap_or_else(|| panic!("no {text} in {html}"))
        };
        assert!(at("<p>Queued") < at("Dropped"));
    }
}
