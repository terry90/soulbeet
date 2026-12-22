//! Which songs of kept music wait before they are tried again, and how far each collection came.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::CacheManager;
use crate::db::{self, now_unix};
use crate::error::{CoreError, CoreResult};
use crate::models::PinTarget;

const CURSOR_KEPT_DOWNLOADS: &str = "kept_downloads_json";
const PAUSES_SECS: [i64; 3] = [15 * 60, 60 * 60, 24 * 60 * 60];
/// Stands for every song while there is no room.
const STORAGE: &str = "";

/// What a kept collection still lacks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingPin {
    pub missing: Vec<String>,
    /// The missing songs to load now. The others failed a moment ago or were stopped.
    pub due: Vec<String>,
    /// A download of it ended without every song. It stays so until none is missing.
    pub incomplete: bool,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Pause {
    attempts: usize,
    /// `None` waits until the listener asks for the song.
    until: Option<i64>,
}

impl Pause {
    fn waits(&self, now: i64) -> bool {
        // A clock that was set back must not hold a song for years.
        let longest = PAUSES_SECS[PAUSES_SECS.len() - 1];
        self.until.is_none_or(|until| until > now && until <= now + longest)
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Progress {
    /// Its first download has not ended.
    First,
    Incomplete,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct KeptDownloads {
    pauses: HashMap<String, Pause>,
    collections: HashMap<String, Progress>,
}

fn key(target: &PinTarget) -> String {
    let (kind, id) = target.as_db_pair();
    format!("{kind}:{id}")
}

impl KeptDownloads {
    /// The listener asks for `target`: nothing of it waits any longer.
    pub(super) fn ask(&mut self, target: &PinTarget, songs: &[String], first: bool, missing: bool) {
        self.pauses.remove(STORAGE);
        for song in songs {
            self.pauses.remove(song);
        }
        self.collections.remove(&key(target));
        if first && missing {
            self.collections.insert(key(target), Progress::First);
        }
    }

    pub(super) fn forget(&mut self, target: &PinTarget) {
        self.collections.remove(&key(target));
    }

    /// There is room again, so every song that failed is tried at once.
    pub(super) fn retry_failed(&mut self) {
        for pause in self.pauses.values_mut().filter(|pause| pause.until.is_some()) {
            pause.until = Some(0);
        }
    }

    pub(super) fn pending(&mut self, target: &PinTarget, missing: Vec<String>) -> PendingPin {
        if missing.is_empty() {
            self.forget(target);
            return PendingPin::default();
        }
        let now = now_unix();
        let full = self.pauses.get(STORAGE);
        if full.is_some() || missing.iter().any(|song| self.pauses.contains_key(song)) {
            self.collections.insert(key(target), Progress::Incomplete);
        }
        let waits = |pause: Option<&Pause>| pause.is_some_and(|pause| pause.waits(now));
        let due = missing
            .iter()
            .filter(|song| !waits(full) && !waits(self.pauses.get(*song)))
            .cloned()
            .collect();
        PendingPin {
            missing,
            due,
            incomplete: self.collections.get(&key(target)) == Some(&Progress::Incomplete),
        }
    }

    fn stop(&mut self, target: &PinTarget, missing: Vec<String>) -> bool {
        if self.collections.get(&key(target)) == Some(&Progress::First) {
            return false;
        }
        if !missing.is_empty() {
            self.collections.insert(key(target), Progress::Incomplete);
        }
        for song in missing {
            self.pauses.entry(song).or_default().until = None;
        }
        true
    }

    fn fail(&mut self, song: &str) {
        let attempts = match self.pauses.get(song) {
            // It was stopped while it was on its way.
            Some(Pause { until: None, .. }) => return,
            Some(pause) => pause.attempts,
            None => 0,
        };
        let wait = PAUSES_SECS[attempts.min(PAUSES_SECS.len() - 1)];
        let until = Some(now_unix() + wait);
        self.pauses.insert(song.to_owned(), Pause { attempts: attempts + 1, until });
    }

    fn done(&mut self, song: &str) {
        self.pauses.remove(song);
        if self.pauses.get(STORAGE).is_some_and(|pause| !pause.waits(now_unix())) {
            self.pauses.remove(STORAGE);
        }
    }
}

impl CacheManager {
    pub(super) async fn note_kept_downloads_locked<T>(
        &self,
        note: impl FnOnce(&mut KeptDownloads) -> T,
    ) -> CoreResult<T> {
        let saved: KeptDownloads = db::get_cursor(&self.pool, CURSOR_KEPT_DOWNLOADS)
            .await?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let mut kept = saved.clone();
        let result = note(&mut kept);
        if kept != saved {
            db::set_cursor(&self.pool, CURSOR_KEPT_DOWNLOADS, &serde_json::to_string(&kept)?).await?;
        }
        Ok(result)
    }

    /// Notes how the download of a song ended, so that a quiet sync does not ask for it each time.
    pub(super) async fn note_download<T>(&self, song: &str, result: &CoreResult<T>) -> CoreResult<()> {
        let _guard = self.cache_lock.lock().await;
        self.note_kept_downloads_locked(|kept| match result {
            Ok(_) => kept.done(song),
            Err(CoreError::Offline(_) | CoreError::NotConfigured(_)) => {}
            Err(CoreError::AudioStorageFull) => kept.fail(STORAGE),
            Err(_) => kept.fail(song),
        })
        .await
    }

    /// Ends the download of music that is already kept: what is here stays, the rest waits until the
    /// listener asks for it. `false` for a first download, which only [`Self::unpin`] gives up.
    pub async fn stop_pin_download(&self, target: &PinTarget) -> CoreResult<bool> {
        let _guard = self.cache_lock.lock().await;
        if self.manual_pin_recovery(target).await?.is_none() {
            return Ok(false);
        }
        let songs = self.resolve_pin_target_tracks(target).await?;
        let missing = self.download_plan(&songs).await?.pending;
        self.note_kept_downloads_locked(|kept| kept.stop(target, missing)).await
    }

    /// When the next song that failed is to be tried again.
    pub async fn next_pin_retry_at(&self) -> CoreResult<Option<i64>> {
        let _guard = self.cache_lock.lock().await;
        let now = now_unix();
        self.note_kept_downloads_locked(|kept| {
            kept.pauses.values().filter(|pause| pause.waits(now)).filter_map(|pause| pause.until).min()
        })
        .await
    }
}
