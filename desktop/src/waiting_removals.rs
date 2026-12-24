//! Keeps [`WaitingRemovals`] in a file beside the settings, so neither a crash nor a closed window
//! loses a Drop or hides a deletion that failed.

use std::path::Path;
use std::sync::Arc;

use ui::{PendingDropItem, Removal, WaitingRemovals};

use crate::desktop_state::DesktopConfig;

#[derive(Clone)]
pub(crate) struct RemovalFile(Arc<Path>);

impl RemovalFile {
    pub fn beside(config: &Path) -> Self {
        Self(config.with_file_name("waiting-removals.json").into())
    }

    /// The notes of the account with these names, see [`DesktopConfig::names`].
    pub fn of(&self, names: Vec<String>) -> AccountNotes {
        AccountNotes { file: self.clone(), names }
    }

    fn load(&self) -> WaitingRemovals {
        std::fs::read(&self.0)
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default()
    }

    fn update<T>(&self, change: impl FnOnce(&mut WaitingRemovals) -> T) -> T {
        let mut waiting = self.load();
        let before = waiting.clone();
        let changed = change(&mut waiting);
        if waiting == before {
            return changed;
        }
        let stored = if waiting.is_empty() {
            std::fs::remove_file(&self.0).map_err(|err| err.to_string())
        } else {
            serde_json::to_string(&waiting)
                .map_err(|err| err.to_string())
                .and_then(|json| DesktopConfig::write_private(&self.0, &json))
        };
        if let Err(err) = stored {
            tracing::warn!("Failed to write down a waiting removal: {err}");
        }
        changed
    }
}

/// What one account wrote down.
#[derive(Clone)]
pub(crate) struct AccountNotes {
    file: RemovalFile,
    /// The first one is for new notes.
    names: Vec<String>,
}

impl AccountNotes {
    pub fn remember(&self, item: &PendingDropItem, removal: Removal) {
        let now = chrono::Utc::now().timestamp_millis();
        self.file.update(|waiting| {
            self.names.iter().for_each(|name| {
                waiting.forget(name, item);
            });
            if let Some(name) = self.names.first() {
                waiting.remember(name, item, removal, now);
            }
        });
    }

    /// False if nothing was written down.
    pub fn forget(&self, item: &PendingDropItem) -> bool {
        self.file.update(|waiting| {
            let forgotten = self.names.iter().filter(|name| waiting.forget(name, item));
            forgotten.count() > 0
        })
    }

    /// The server did not delete the song, and the listener hears it.
    pub fn forget_deletion(&self, song_id: &str) {
        for (item, removal) in self.all() {
            if removal == Removal::Delete && item.song_id == song_id {
                self.forget(&item);
            }
        }
    }

    pub fn all(&self) -> Vec<(PendingDropItem, Removal)> {
        let waiting = self.file.load();
        self.names.iter().flat_map(|name| waiting.of_listener(name, 0).0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> PendingDropItem {
        PendingDropItem {
            song_id: id.into(),
            discovery_track_id: None,
            title: id.into(),
        }
    }

    #[test]
    fn a_drop_outlives_the_app_and_nothing_stays_behind_once_it_was_sent() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        let file = RemovalFile::beside(&config);
        let one = file.of(vec!["one".into()]);
        one.remember(&item("a"), Removal::Drop);
        one.remember(&item("b"), Removal::Delete);

        let next_start = RemovalFile::beside(&config);
        let waiting = [(item("a"), Removal::Drop), (item("b"), Removal::Delete)];
        assert!(next_start.of(vec!["two".into()]).all().is_empty());
        let next_start = next_start.of(vec!["one".into()]);
        assert_eq!(next_start.all(), waiting);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&*file.0).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        assert!(next_start.forget(&item("a")));
        assert_eq!(next_start.all(), [(item("b"), Removal::Delete)]);
        assert!(next_start.forget(&item("b")));
        assert!(!file.0.exists());
        assert!(!next_start.forget(&item("b")));
    }

    #[test]
    fn a_damaged_file_loses_nothing_but_itself() {
        let dir = tempfile::tempdir().unwrap();
        let file = RemovalFile::beside(&dir.path().join("config.json"));
        std::fs::write(&*file.0, "{ not json").unwrap();
        let notes = file.of(vec!["one".into()]);
        assert!(notes.all().is_empty());
        notes.remember(&item("a"), Removal::Drop);
        assert_eq!(notes.all().len(), 1);
    }
}
