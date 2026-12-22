//! Songs that stay out of sight while their Drop or deletion can still be undone or is on its way.

use serde::{Deserialize, Serialize};
use soulbeet_i18n::Translator;

/// The next one commits the one before, see [`crate::UndoOffer::alone`].
pub const UNDO_REMOVALS: &str = "removals";

/// How a song leaves for good once Undo is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// Out of Discovery.
    Drop,
    /// The file goes.
    Delete,
    /// The file stays for other listeners, without this listener's favorite.
    Hide,
}

impl Removal {
    pub fn notice(self, t: Translator, title: &str) -> String {
        match self {
            Self::Drop => t.undo_dropped(title),
            Self::Delete => t.undo_deleting(title),
            Self::Hide => t.undo_hiding(title),
        }
    }

    pub fn failure(self, t: Translator, title: &str, error: &str) -> String {
        match self {
            Self::Drop => t.undo_drop_failed(title, error),
            Self::Delete => t.undo_delete_failed(title, error),
            Self::Hide => t.undo_hide_failed(title, error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingDropItem {
    pub song_id: String,
    pub discovery_track_id: Option<String>,
    pub title: String,
}

impl PendingDropItem {
    /// The library and Discovery ID, as far as the song has them.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        [Some(self.song_id.as_str()), self.discovery_track_id.as_deref()]
            .into_iter()
            .flatten()
            .filter(|id| !id.is_empty())
    }

    /// The same song again is the same action.
    pub fn undo_key(&self) -> String {
        format!("remove:{}", self.ids().next().unwrap_or_default())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingDropQueue(Vec<PendingDropItem>);

impl PendingDropQueue {
    pub fn hide(&mut self, item: PendingDropItem) {
        if !self.0.contains(&item) {
            self.0.push(item);
        }
    }

    pub fn show(&mut self, item: &PendingDropItem) {
        self.0.retain(|other| other != item);
    }

    /// The hidden song with this library or Discovery ID.
    pub fn find(&self, id: &str) -> Option<&PendingDropItem> {
        self.0.iter().find(|item| item.ids().any(|own| own == id))
    }

    pub fn is_hidden(&self, id: &str) -> bool {
        self.find(id).is_some()
    }

    pub fn hidden_ids(&self) -> impl Iterator<Item = &str> {
        self.0.iter().flat_map(PendingDropItem::ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(song: &str, discovery: Option<&str>) -> PendingDropItem {
        PendingDropItem {
            song_id: song.into(),
            discovery_track_id: discovery.map(Into::into),
            title: song.into(),
        }
    }

    #[test]
    fn a_song_is_hidden_by_both_ids_until_it_is_shown_again() {
        let (first, second) = (item("s1", Some("d1")), item("", Some("d2")));
        let mut queue = PendingDropQueue::default();
        queue.hide(first.clone());
        queue.hide(second.clone());
        assert!(["s1", "d1", "d2"].iter().all(|id| queue.is_hidden(id)));
        assert!(!queue.is_hidden(""));
        assert_eq!(second.undo_key(), "remove:d2");

        queue.show(&first);
        assert_eq!(queue.hidden_ids().collect::<Vec<_>>(), ["d2"]);
    }
}
