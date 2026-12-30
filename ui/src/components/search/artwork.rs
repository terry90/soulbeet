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

/// Fills the box around it, which gives the size and the corners.
#[component]
pub(super) fn CatalogArt(url: Option<String>) -> Element {
    let url = url.map(|url| url.trim().to_string()).filter(|url| !url.is_empty());
    // What became of an address, so that a row that shows something else now starts anew.
    let mut known = use_signal(|| None::<(String, Art)>);
    let mut seen_at = use_hook(|| CopyValue::new(None::<u64>));
    let art = url.as_deref().map_or(Art::Still, |url| match &*known.read() {
        Some((of, art)) if of == url => *art,
        _ => Art::of(url),
    });
    let picture = url.filter(|_| art != Art::Still);
    rsx! {
        span {
            class: "beet-art",
            aria_hidden: "true",
            "data-art": art.as_str(),
            onvisible: move |evt| {
                if seen_at.peek().is_none() && evt.is_intersecting().unwrap_or(false) {
                    seen_at.set(Some(monotonic_ms()));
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
                    loading: "lazy",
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
    use crate::components::simple::{come_into_view, fail_to_load, load, settle};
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
    }

    #[test]
    fn a_picture_that_took_a_while_fades_in_over_the_record() {
        let mut dom = shows(Some("/late.jpg"));
        assert_eq!(art(&dom), "loading");
        assert!(dioxus_ssr::render(&dom).contains("loading=\"lazy\""));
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
        let img = picture(&dom);
        fail_to_load(&mut dom, img);
        assert_eq!(art(&dom), "still");
        assert!(!dioxus_ssr::render(&dom).contains("<img"), "it is not asked for again");
    }

    #[test]
    fn a_late_picture_never_lands_on_what_the_row_shows_now() {
        let mut dom = shows(Some("/first.jpg"));
        let first = picture(&dom);
        now_shows(&mut dom, "/second.jpg");
        assert_ne!(picture(&dom), first, "the element of the first is gone");
        assert_eq!(art(&dom), "loading");
        let second = picture(&dom);
        fail_to_load(&mut dom, second);
        now_shows(&mut dom, "/third.jpg");
        assert_eq!(art(&dom), "loading", "nor does the end of the second count for it");
    }
}
