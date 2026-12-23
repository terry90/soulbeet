//! Keeps the focus in a list when an answer takes away the button that has it.

use dioxus::core::queue_effect;
use dioxus::prelude::*;

use super::rows::NoSongs;
use super::{SongList, SongListHandle, SongRow};

/// A button that an answer can take away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PassingButton {
    Refresh,
    /// Retry or Clear filter in the place of the songs.
    ForNoSongs,
    More,
}

impl PassingButton {
    fn stays<R: SongRow>(self, list: &SongList<R>) -> bool {
        match self {
            Self::Refresh => !list.offers_retry(),
            Self::ForNoSongs => list.songs().is_empty() && NoSongs::of(list).has_button(),
            Self::More => list.has_more(),
        }
    }
}

impl<R: SongRow> SongListHandle<R> {
    /// Notes that `button` has the focus now, or that it does not any more.
    pub(super) fn focus_on(&self, button: PassingButton, here: bool) {
        let mut focused = self.focused;
        focused.set(here.then_some(button));
    }
}

/// Goes into a component that is always there. It looks while rendering, when the button is still
/// there, and moves the focus once it is gone.
pub(super) fn use_kept_focus<R: SongRow>(list: SongListHandle<R>) {
    let move_on = use_callback(move |button: PassingButton| {
        let first_new = *list.before_more.peek();
        let songs = list.peek().songs().len();
        if button == PassingButton::More && songs > 0 {
            // The last page can bring no song at all. The line above the list is far away then.
            focus_row(first_new.min(songs - 1));
        } else {
            focus_line();
        }
    });
    let mut focused = list.focused;
    let gone = focused.peek().filter(|button| !button.stays(&list.read()));
    if let Some(button) = gone {
        focused.set(None);
        queue_effect(move || move_on.call(button));
    }
}

/// Keeps the focus in the list when the button that had it goes away.
pub(crate) fn focus_line() {
    focus_in_place("document.querySelector('[data-list-status]')");
}

fn focus_row(index: usize) {
    focus_in_place(&format!(
        r#"document.querySelectorAll('[data-song-rows] [role="listitem"]')[{index}]
            ?.querySelector('button:not([tabindex="-1"], :disabled)')"#
    ));
}

/// The listener may have scrolled on since they pressed the button, so the page stays where it is.
fn focus_in_place(element: &str) {
    document::eval(&format!(
        "requestAnimationFrame(() => {element}?.focus({{ preventScroll: true }}));"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::song_list::{SongRun, SongSource};
    use shared::navidrome::LibrarySongItem;

    fn answer(songs: u32, total: u64) -> Option<SongRun<LibrarySongItem>> {
        let song = |n: u32| {
            serde_json::from_value(serde_json::json!({
                "id": format!("song-{n}"), "title": "Moth Lantern",
                "artist": "Hollow Pines", "album": "Night Garden"
            }))
            .unwrap()
        };
        Some(SongRun {
            songs: (0..songs).map(song).collect(),
            total,
            next_offset: songs,
            has_more: u64::from(songs) < total,
        })
    }

    #[test]
    fn a_button_goes_with_the_answer_that_makes_it_useless() {
        use PassingButton::{ForNoSongs, More, Refresh};
        let mut list = SongList::default();
        list.set_source(Some(SongSource::default()));
        list.set_reach(true, true);
        let load = list.start().unwrap();
        list.finish(&load, None, String::new());
        assert!(ForNoSongs.stays(&list) && !Refresh.stays(&list));
        list.retry();
        let load = list.start().unwrap();
        assert!(ForNoSongs.stays(&list), "it works and keeps its place");
        list.finish(&load, answer(2, 3), String::new());
        assert!(!ForNoSongs.stays(&list) && Refresh.stays(&list) && More.stays(&list));
        list.refresh();
        let load = list.start().unwrap();
        assert!(Refresh.stays(&list), "it works and keeps its place");
        list.finish(&load, None, String::new());
        assert!(!Refresh.stays(&list), "Retry in the line does its work");
        list.retry();
        let load = list.start().unwrap();
        list.finish(&load, answer(3, 3), String::new());
        assert!(!More.stays(&list));
    }
}
