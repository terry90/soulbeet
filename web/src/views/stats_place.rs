//! The way back to Stats: the same numbers at the same place.

use dioxus::prelude::*;
use shared::navidrome::LibraryStats;

use crate::Route;

#[derive(Clone)]
pub(super) struct KeptStats {
    pub(super) stats: LibraryStats,
    pub(super) library_rev: u64,
    pub(super) top: i32,
    pub(super) user_id: Option<String>,
}

/// Lives above the pages, for the one place a listener left through a link in Stats.
#[derive(Clone, Copy)]
pub(crate) struct StatsPlace {
    kept: Signal<Option<KeptStats>>,
    came_back: Signal<bool>,
}

/// Belongs above the router. A window calls its listeners in the order they came, and the router
/// shows the page before the next one hears of Back.
pub(crate) fn use_stats_place() -> StatsPlace {
    let kept = use_signal(|| None);
    let came_back = use_signal(|| false);
    #[cfg(feature = "web")]
    use_back(came_back);
    use_context_provider(|| StatsPlace { kept, came_back })
}

impl StatsPlace {
    pub(super) fn keep(mut self, place: KeptStats) {
        self.came_back.set(false);
        self.kept.set(Some(place));
    }

    /// The way back leads through Settings only. Any other page ends it.
    pub(crate) fn pass(mut self, route: &Route) {
        let on_the_way = match route {
            Route::SettingsPage { .. } => true,
            Route::LibraryPage { tab } => tab.as_deref() == Some("stats"),
            _ => false,
        };
        if !on_the_way && self.kept.peek().is_some() {
            self.kept.set(None);
        }
    }

    /// The place, if the listener came back to it and did not open Stats anew.
    pub(super) fn take(mut self, user_id: Option<&str>) -> Option<KeptStats> {
        let kept = self.kept.write().take()?;
        (*self.came_back.peek() && kept.user_id.as_deref() == user_id).then_some(kept)
    }
}

pub(super) fn page_top() -> i32 {
    #[cfg(feature = "web")]
    {
        page().map_or(0, |page| page.scroll_top())
    }
    #[cfg(not(feature = "web"))]
    0
}

pub(super) fn scroll_page(top: i32) {
    #[cfg(feature = "web")]
    if let Some(page) = page() {
        page.set_scroll_top(top);
    }
    #[cfg(not(feature = "web"))]
    let _ = top;
}

#[cfg(feature = "web")]
fn page() -> Option<web_sys::Element> {
    web_sys::window()?.document()?.query_selector("main").ok()?
}

/// Back and Forward.
#[cfg(feature = "web")]
fn use_back(mut came_back: Signal<bool>) {
    use wasm_bindgen::{closure::Closure, JsCast};

    struct Listener(Closure<dyn FnMut()>);
    impl Drop for Listener {
        fn drop(&mut self) {
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    "popstate",
                    self.0.as_ref().unchecked_ref(),
                );
            }
        }
    }
    use_hook(move || {
        let runtime = dioxus::core::Runtime::current();
        let scope = dioxus::core::current_scope_id();
        let callback = Closure::<dyn FnMut()>::new(move || {
            runtime.in_scope(scope, || came_back.set(true));
        });
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(
                "popstate",
                callback.as_ref().unchecked_ref(),
            );
        }
        std::rc::Rc::new(Listener(callback))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_counts_once_for_whoever_came_back_to_it() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut place = StatsPlace {
                kept: Signal::new(None),
                came_back: Signal::new(false),
            };
            let left = KeptStats {
                stats: LibraryStats::default(),
                library_rev: 3,
                top: 480,
                user_id: Some("u1".into()),
            };
            place.keep(left.clone());
            assert!(place.take(Some("u1")).is_none(), "Stats was opened anew");

            place.keep(left.clone());
            place.came_back.set(true);
            assert_eq!(place.take(Some("u1")).unwrap().top, 480);
            assert!(place.take(Some("u1")).is_none());

            place.keep(left.clone());
            place.pass(&Route::settings("library", Some("one-star")));
            place.pass(&Route::LibraryPage { tab: Some("stats".into()) });
            place.came_back.set(true);
            assert_eq!(place.take(Some("u1")).unwrap().top, 480);

            place.keep(left.clone());
            place.pass(&Route::HomePage {});
            place.came_back.set(true);
            assert!(place.take(Some("u1")).is_none(), "by way of another page");

            place.keep(left);
            place.came_back.set(true);
            assert!(place.take(Some("u2")).is_none(), "another account");
        });
    }
}
