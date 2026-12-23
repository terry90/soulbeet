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

    pub fn remember(&self, account: &str, item: &PendingDropItem, removal: Removal) {
        let now = chrono::Utc::now().timestamp_millis();
        self.update(|waiting| waiting.remember(account, item, removal, now));
    }

    /// False if nothing was written down.
    pub fn forget(&self, account: &str, item: &PendingDropItem) -> bool {
        self.update(|waiting| waiting.forget(account, item))
    }

    /// The server did not delete the song, and the listener hears it.
    pub fn forget_deletion(&self, account: &str, song_id: &str) {
        for (item, removal) in self.of_account(account) {
            if removal == Removal::Delete && item.song_id == song_id {
                self.forget(account, &item);
            }
        }
    }

    pub fn of_account(&self, account: &str) -> Vec<(PendingDropItem, Removal)> {
        self.load().of_listener(account, 0).0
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
        file.remember("one", &item("a"), Removal::Drop);
        file.remember("one", &item("b"), Removal::Delete);

        let next_start = RemovalFile::beside(&config);
        let waiting = [(item("a"), Removal::Drop), (item("b"), Removal::Delete)];
        assert_eq!(next_start.of_account("one"), waiting);
        assert!(next_start.of_account("two").is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&*file.0).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        assert!(next_start.forget("one", &item("a")));
        assert_eq!(next_start.of_account("one"), [(item("b"), Removal::Delete)]);
        assert!(next_start.forget("one", &item("b")));
        assert!(!file.0.exists());
        assert!(!next_start.forget("one", &item("b")));
    }

    #[test]
    fn a_damaged_file_loses_nothing_but_itself() {
        let dir = tempfile::tempdir().unwrap();
        let file = RemovalFile::beside(&dir.path().join("config.json"));
        std::fs::write(&*file.0, "{ not json").unwrap();
        assert!(file.of_account("one").is_empty());
        file.remember("one", &item("a"), Removal::Drop);
        assert_eq!(file.of_account("one").len(), 1);
    }
}
