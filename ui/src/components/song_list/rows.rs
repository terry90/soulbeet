//! What stands in the place of the songs while there are none.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::{SongList, SongListHandle, SongRow};
use crate::{IconAlertTriangle, IconSearch, ListMessage, SongRowsLoading};

/// Why no song is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NoSongs {
    /// The answer is on its way.
    Loading,
    /// It could not be fetched.
    Failed,
    /// No song has these words.
    NoMatch(String),
    /// The list is empty without a filter as well, or cannot be asked for.
    Nothing,
}

impl NoSongs {
    fn of<R: SongRow>(list: &SongList<R>) -> Self {
        if list.load_failed() || list.retrying() {
            return Self::Failed;
        }
        match list.shown_query() {
            Some(shown) if !shown.text.is_empty() => Self::NoMatch(shown.text.clone()),
            None if list.pending() => Self::Loading,
            _ => Self::Nothing,
        }
    }
}

/// Stands in the place of the songs while the list has none to show.
#[component]
pub fn SongListEmpty<R: SongRow>(
    list: SongListHandle<R>,
    /// It is not known yet whose songs these will be.
    #[props(default)]
    waiting: bool,
    /// A `ListMessage` for a list that is empty without a filter as well.
    children: Element,
) -> Element {
    let t = use_i18n();
    let songs = list.read();
    let why = NoSongs::of(&songs);
    let failure = match songs.query().text.as_str() {
        "" => t.library_load_tracks_failed().to_string(),
        text => t.library_search_failed(text),
    };
    let busy = songs.retrying();
    // What was found for the words before, until the next answer is there.
    let held = songs.pending() && !busy;
    drop(songs);
    if waiting {
        return rsx! { SongRowsLoading { label: t.library_loading_tracks_aria() } };
    }
    let failed = why == NoSongs::Failed;
    let (title, action) = match why {
        NoSongs::Loading => return rsx! { SongRowsLoading { label: t.library_loading_tracks_aria() } },
        NoSongs::Nothing => return children,
        NoSongs::Failed => (failure.clone(), t.modal_retry()),
        NoSongs::NoMatch(text) => (t.library_empty_tracks_query(&text), t.library_clear_filter()),
    };
    let icon = if failed {
        rsx! { IconAlertTriangle { size: 28 } }
    } else {
        rsx! { IconSearch { size: 28 } }
    };
    rsx! {
        div { class: if held { "opacity-70" },
            ListMessage {
                icon,
                title,
                action,
                on_action: move |()| {
                    if failed {
                        list.retry();
                    } else {
                        list.focus_line();
                        list.clear_filter();
                    }
                },
                busy,
                failed,
                room_for: failure,
            }
        }
    }
}
