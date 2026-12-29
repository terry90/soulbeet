//! Which songs of kept music wait before they are tried again, and how far each collection came.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::CacheManager;
use crate::db::{self, now_unix};
use crate::error::{CoreError, CoreResult};
use crate::models::{PinRecord, PinTarget};

const CURSOR_KEPT_DOWNLOADS: &str = "kept_downloads_json";
const PAUSES_SECS: [i64; 3] = [15 * 60, 60 * 60, 24 * 60 * 60];
/// Stands for every song while there is no room.
const STORAGE: &str = "";

/// What a kept collection still lacks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingPin {
    pub missing: Vec<String>,
    /// The missing songs to load now. The others failed a moment ago or were stopped here.
    pub due: Vec<String>,
    /// A download of it ended without every song. It stays so until none is missing.
    pub incomplete: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Pause {
    attempts: usize,
    until: i64,
}

impl Pause {
    fn waits(&self, now: i64) -> bool {
        // A clock that was set back must not hold a song for years.
        let longest = PAUSES_SECS[PAUSES_SECS.len() - 1];
        self.until > now && self.until <= now + longest
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Progress {
    /// Its first download has not ended.
    First,
    Incomplete,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct KeptDownloads {
    pauses: HashMap<String, Pause>,
    collections: HashMap<String, Progress>,
    /// The songs the listener stopped, by collection.
    stopped: HashMap<String, HashSet<String>>,
    /// Songs that got no answer, the latest at the end. They are asked for last, so that a song on
    /// which the server always hangs holds back no other.
    unanswered: Vec<String>,
    /// When to look by itself whether the server is back. It holds back no song.
    away: Option<Pause>,
    /// The song each collection asks for first.
    next: HashMap<String, String>,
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
        self.forget(target);
        if first && missing {
            self.collections.insert(key(target), Progress::First);
        }
    }

    pub(super) fn forget(&mut self, target: &PinTarget) {
        let key = key(target);
        self.collections.remove(&key);
        self.stopped.remove(&key);
        self.next.remove(&key);
    }

    /// There is room again, so every song that failed is tried at once.
    pub(super) fn retry_failed(&mut self) {
        for pause in self.pauses.values_mut() {
            pause.until = 0;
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
        let stopped = self.stopped.get(&key(target));
        let mut due: Vec<String> = missing
            .iter()
            .filter(|song| {
                !waits(full)
                    && !waits(self.pauses.get(*song))
                    && !stopped.is_some_and(|stopped| stopped.contains(*song))
            })
            .cloned()
            .collect();
        due.sort_by_key(|song| self.turn(song));
        match due.first() {
            Some(song) => self.next.insert(key(target), song.clone()),
            None => self.next.remove(&key(target)),
        };
        PendingPin {
            missing,
            due,
            incomplete: self.collections.get(&key(target)) == Some(&Progress::Incomplete),
        }
    }

    fn turn(&self, song: &str) -> usize {
        self.unanswered.iter().position(|other| other == song).map_or(0, |at| at + 1)
    }

    fn stop(&mut self, target: &PinTarget, missing: Vec<String>) -> bool {
        // The last song can arrive just before the press.
        if missing.is_empty() {
            self.forget(target);
            return true;
        }
        if self.collections.get(&key(target)) == Some(&Progress::First) {
            return false;
        }
        self.collections.insert(key(target), Progress::Incomplete);
        self.stopped.insert(key(target), missing.into_iter().collect());
        true
    }

    fn fail(&mut self, song: &str) {
        let now = now_unix();
        let previous = self.pauses.get(song);
        // Parallel downloads can all report the same shortage.
        if song == STORAGE && previous.is_some_and(|pause| pause.waits(now)) {
            return;
        }
        let attempts = previous.map_or(0, |pause| pause.attempts);
        let until = now + PAUSES_SECS[attempts.min(PAUSES_SECS.len() - 1)];
        self.pauses.insert(song.to_owned(), Pause { attempts: attempts + 1, until });
    }

    fn no_answer(&mut self, song: &str) {
        self.unanswered.retain(|other| other != song);
        self.unanswered.push(song.to_owned());
        let now = now_unix();
        if !self.away.as_ref().is_some_and(|away| away.waits(now)) {
            let attempts = self.away.as_ref().map_or(0, |away| away.attempts);
            self.away = Some(Pause { attempts: attempts + 1, until: now + PAUSES_SECS[attempts.min(1)] });
        }
    }

    fn done(&mut self, song: &str) {
        self.pauses.remove(song);
        self.unanswered.retain(|other| other != song);
        self.away = None;
        if self.pauses.get(STORAGE).is_some_and(|pause| !pause.waits(now_unix())) {
            self.pauses.remove(STORAGE);
        }
    }
}

impl CacheManager {
    async fn kept_downloads(&self) -> CoreResult<KeptDownloads> {
        let saved = db::get_cursor(&self.pool, CURSOR_KEPT_DOWNLOADS).await?;
        Ok(saved.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default())
    }

    pub(super) async fn note_kept_downloads_locked<T>(
        &self,
        note: impl FnOnce(&mut KeptDownloads) -> T,
    ) -> CoreResult<T> {
        let saved = self.kept_downloads().await?;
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
            Err(err) if err.server_is_away() => kept.no_answer(song),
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

    /// When to ask again for songs that failed or got no answer, if no sync comes before that.
    pub async fn next_pin_retry_at(&self) -> CoreResult<Option<i64>> {
        let _guard = self.cache_lock.lock().await;
        let now = now_unix();
        self.note_kept_downloads_locked(|kept| {
            let all = kept.pauses.values().chain(&kept.away);
            all.filter(|pause| pause.waits(now)).map(|pause| pause.until).min()
        })
        .await
    }

    /// Collections that ask for a song without an answer come after the others.
    pub(super) async fn in_turn(&self, mut pins: Vec<PinRecord>) -> CoreResult<Vec<PinRecord>> {
        let kept = self.kept_downloads().await?;
        pins.sort_by_key(|pin| kept.next.get(&key(&pin.target)).map_or(0, |song| kept.turn(song)));
        Ok(pins)
    }
}
