//! The picture of a song or an album of the catalog. A small record keeps its place while it loads,
//! and stays when there is none.

use std::cell::RefCell;
use std::collections::HashSet;

use dioxus::prelude::*;

use crate::monotonic_ms;

/// A picture that is there this soon after it came into view was kept by the browser.
const AT_ONCE_MS: u64 = 80;
/// How many addresses are remembered before it starts anew.
const REMEMBERED: usize = 4_000;
/// A browser opens about six connections to a server. A slow archive must leave some for what the
/// listener presses.
const COMING_AT_ONCE: usize = 3;

/// The rows in view whose picture is not there yet. The first ones have theirs on the way.
static LINE: GlobalSignal<Vec<ScopeId>> = Signal::global(Vec::new);

thread_local! {
    /// The pictures that were shown since the app was opened.
    static SHOWN: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

fn was_shown(url: &str) -> bool {
    SHOWN.with_borrow(|shown| shown.contains(url))
}

fn remember(url: &str) {
    SHOWN.with_borrow_mut(|shown| {
        if shown.len() >= REMEMBERED {
            shown.clear();
        }
        shown.insert(url.to_string());
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Art {
    Loading,
    /// It takes the place of the record slowly.
    Fades,
    /// It is there at once.
    There,
    /// There is none.
    Still,
}

impl Art {
    fn of(url: &str) -> Self {
        if was_shown(url) { Self::There } else { Self::Loading }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Fades => "fades",
            Self::There => "there",
            Self::Still => "still",
        }
    }
}

fn leave_line(row: ScopeId) {
    if LINE.peek().contains(&row) {
        LINE.write().retain(|other| *other != row);
    }
}

/// Whether this row may load its picture, once it `wants` one.
fn use_turn(wants: bool) -> bool {
    let row = use_hook(dioxus::core::current_scope_id);
    use_effect(use_reactive(&wants, move |wants| {
        if !wants {
            leave_line(row);
        } else if !LINE.peek().contains(&row) {
            LINE.write().push(row);
        }
    }));
    use_drop(move || leave_line(row));
    let has_turn = use_memo(move || LINE.read().iter().take(COMING_AT_ONCE).any(|it| *it == row));
    wants && has_turn()
}

/// Fills the box around it, which gives the size and the corners.
#[component]
pub(super) fn CatalogArt(url: Option<String>) -> Element {
    let url = url.map(|url| url.trim().to_string()).filter(|url| !url.is_empty());
    // What became of an address, so that a row that shows something else now starts anew.
    let mut known = use_signal(|| None::<(String, Art)>);
    let mut seen_at = use_hook(|| CopyValue::new(None::<u64>));
    let mut in_view = use_signal(|| false);
    let art = url.as_deref().map_or(Art::Still, |url| match &*known.read() {
        Some((of, art)) if of == url => *art,
        _ => Art::of(url),
    });
    let has_turn = use_turn(art == Art::Loading && in_view());
    let picture = url.filter(|_| match art {
        Art::Loading => has_turn,
        Art::Fades | Art::There => true,
        Art::Still => false,
    });
    rsx! {
        span {
            class: "beet-art",
            aria_hidden: "true",
            "data-art": art.as_str(),
            onvisible: move |evt| {
                let is_seen = evt.is_intersecting().unwrap_or(false);
                if is_seen && seen_at.peek().is_none() {
                    seen_at.set(Some(monotonic_ms()));
                }
                if *in_view.peek() != is_seen {
                    in_view.set(is_seen);
                }
            },
            span { class: "beet-art-record" }
            // With its key another picture is another element, and what was still on its way to the
            // old one goes away with it.
            for url in picture {
                img {
                    key: "{url}",
                    src: "{url}",
                    alt: "",
                    // It is drawn whole or not at all, so the fade never starts with an empty box.
                    decoding: "sync",
                    onload: {
                        let url = url.clone();
                        move |_| {
                            let waited = seen_at().map(|seen| monotonic_ms().saturating_sub(seen));
                            let is_late = waited.is_some_and(|waited| waited > AT_ONCE_MS);
                            let art = if is_late && !was_shown(&url) { Art::Fades } else { Art::There };
                            remember(&url);
                            known.set(Some((url.clone(), art)));
                        }
                    },
                    onerror: move |_| known.set(Some((url.clone(), Art::Still))),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Duration;

    use dioxus::core::ElementId;

    use super::*;
    use crate::components::simple::{come_into_view, fail_to_load, leave_view, load, settle};
    use crate::components::simple::testing::listening_now;

    thread_local! {
        static URL: Cell<Option<&'static str>> = const { Cell::new(None) };
    }

    fn row() -> Element {
        rsx! { CatalogArt { url: URL.get().map(String::from) } }
    }

    fn shows(url: Option<&'static str>) -> VirtualDom {
        URL.set(url);
        let mut dom = VirtualDom::new(row);
        dom.rebuild_in_place();
        dom
    }

    fn now_shows(dom: &mut VirtualDom, url: &'static str) {
        URL.set(Some(url));
        dom.mark_dirty(ScopeId::APP);
        settle(dom);
    }

    fn art(dom: &VirtualDom) -> String {
        let html = dioxus_ssr::render(dom);
        let state = html.split("data-art=\"").nth(1).unwrap();
        state.split('"').next().unwrap().to_string()
    }

    fn picture(dom: &VirtualDom) -> ElementId {
        listening_now(dom, "load")[0]
    }

    fn comes_into_view(dom: &mut VirtualDom) {
        let art = listening_now(dom, "visible")[0];
        come_into_view(dom, art);
        settle(dom);
    }

    #[test]
    fn a_picture_that_took_a_while_fades_in_over_the_record() {
        let mut dom = shows(Some("/late.jpg"));
        assert_eq!(art(&dom), "loading");
        assert!(!dioxus_ssr::render(&dom).contains("<img"), "not before it is in view");
        comes_into_view(&mut dom);
        std::thread::sleep(Duration::from_millis(AT_ONCE_MS + 20));
        let img = picture(&dom);
        load(&mut dom, img);
        assert_eq!(art(&dom), "fades");
    }

    #[test]
    fn a_picture_that_is_kept_is_there_at_once() {
        let mut dom = shows(Some("/kept.jpg"));
        comes_into_view(&mut dom);
        let img = picture(&dom);
        load(&mut dom, img);
        assert_eq!(art(&dom), "there");
        assert_eq!(art(&shows(Some("/kept.jpg"))), "there", "in another row, before it says so");
        assert_eq!(art(&shows(Some("/other.jpg"))), "loading");
    }

    #[test]
    fn without_a_picture_or_with_a_broken_one_the_record_stands_still() {
        for none in [None, Some("  ")] {
            let dom = shows(none);
            assert_eq!(art(&dom), "still");
            assert!(!dioxus_ssr::render(&dom).contains("<img"));
        }
        let mut dom = shows(Some("/broken.jpg"));
        comes_into_view(&mut dom);
        let img = picture(&dom);
        fail_to_load(&mut dom, img);
        assert_eq!(art(&dom), "still");
        assert!(!dioxus_ssr::render(&dom).contains("<img"), "it is not asked for again");
    }

    #[test]
    fn a_late_picture_never_lands_on_what_the_row_shows_now() {
        let mut dom = shows(Some("/first.jpg"));
        comes_into_view(&mut dom);
        let first = picture(&dom);
        now_shows(&mut dom, "/second.jpg");
        assert_ne!(picture(&dom), first, "the element of the first is gone");
        assert_eq!(art(&dom), "loading");
        let second = picture(&dom);
        fail_to_load(&mut dom, second);
        now_shows(&mut dom, "/third.jpg");
        assert_eq!(art(&dom), "loading", "nor does the end of the second count for it");
    }

    #[component]
    fn List(covers: usize) -> Element {
        rsx! {
            for at in 0..covers {
                CatalogArt { key: "{at}", url: format!("/of-many-{at}.jpg") }
            }
        }
    }

    fn many() -> Element {
        rsx! {
            if URL.get().is_none() {
                List { covers: 5 }
            }
            CatalogArt { url: "/last.jpg" }
        }
    }

    fn coming(dom: &VirtualDom) -> Vec<String> {
        let html = dioxus_ssr::render(dom);
        html.split("<img src=\"").skip(1).map(|img| img.split('"').next().unwrap().into()).collect()
    }

    #[test]
    fn covers_leave_room_for_what_a_press_asks() {
        URL.set(None);
        let mut dom = VirtualDom::new(many);
        dom.rebuild_in_place();
        let rows = listening_now(&dom, "visible");
        for row in &rows {
            come_into_view(&mut dom, *row);
        }
        settle(&mut dom);
        assert_eq!(coming(&dom), ["/of-many-0.jpg", "/of-many-1.jpg", "/of-many-2.jpg"]);

        // One that came, one that did not and one that was scrolled away each make room.
        let (first, second) = (listening_now(&dom, "load")[0], listening_now(&dom, "load")[1]);
        load(&mut dom, first);
        settle(&mut dom);
        assert_eq!(coming(&dom).len(), 4, "the first is shown");
        fail_to_load(&mut dom, second);
        leave_view(&mut dom, rows[2]);
        settle(&mut dom);
        let of_many = |at: usize| format!("/of-many-{at}.jpg");
        assert_eq!(coming(&dom), [of_many(0), of_many(3), of_many(4), "/last.jpg".into()]);
    }

    #[test]
    fn covers_of_a_page_that_was_left_hold_nobody_up() {
        URL.set(None);
        let mut dom = VirtualDom::new(many);
        dom.rebuild_in_place();
        for row in listening_now(&dom, "visible") {
            come_into_view(&mut dom, row);
        }
        settle(&mut dom);
        assert!(!coming(&dom).contains(&"/last.jpg".into()));
        now_shows(&mut dom, "");
        assert_eq!(coming(&dom), ["/last.jpg"]);
    }
}
