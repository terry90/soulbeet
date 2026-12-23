use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use chrono::DateTime;
use reqwest::header::HeaderMap;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{SqliteConnection, SqlitePool};
use tokio::sync::{watch, Mutex as TokioMutex, RwLock};
use uuid::Uuid;

use crate::cache::CacheManager;
use crate::connect::ConnectState;
use crate::db::{
    clear_dropped_song_tombstones_tx, delete_tracks_local_tx, now_unix, now_unix_millis,
};
use crate::deletions::{self, CONFIRMED};
use crate::discovery_play::{classify_song, map_owner};
use crate::error::{CoreError, CoreResult};
use crate::hearts::{self, HeartRefusal};
use crate::models::{
    DrainReport, DroppedSong, NavidromeCredentials, OutboxMutation, OutboxRow, OutboxSummary,
    RefusedDecision, SoulbeetAuth,
};
use crate::ratings::{self, RatingRefusal};
use crate::refusals;
use crate::subsonic::SubsonicClient;
use crate::sync::{ask_for_full_sync, SyncEngine};

const MAX_OUTBOX_ATTEMPTS: i64 = 20;
const MAX_RETRY_AFTER_SECS: i64 = 3600;
const CREDENTIAL_RETRY_SECS: i64 = 300;
/// Longer than the notice with Undo stands, so that Undo always comes in time. The end of the notice
/// sends the change, and this does when the app is closed before.
const UNDO_SECS: i64 = 10;
/// A change that is older than this when it is sent has waited.
const JUST_GIVEN_SECS: i64 = 15;
/// Between two tries once the server has stayed away for long, so that a phone can sleep.
const AWAY_RETRY_SECS: i64 = 3600;

fn pause_secs(tries: i64) -> i64 {
    (5i64 << tries.clamp(0, 6)).min(300)
}

enum DispatchError {
    AwaitingCredentials,
    /// Nobody said anything about the change: no connection, no answer in time, signed out, or an
    /// answer from something in front of the server. It never counts as an attempt.
    Unreached {
        err: CoreError,
        retry_after_secs: Option<i64>,
    },
    /// The server is busy and says to ask later. That decides nothing, so it is no attempt either.
    Later {
        err: CoreError,
        retry_after_secs: Option<i64>,
    },
    Retryable {
        err: CoreError,
        retry_after_secs: Option<i64>,
    },
    Permanent(CoreError),
    /// A Drop came too late: the song was kept meanwhile.
    SongStays,
    /// The song keeps the rating it has.
    RatingStays(ratings::Stays),
}

/// A dropped song is kept with what it was called, because the library forgets it at once.
async fn drop_payload(
    tx: &mut SqliteConnection,
    mutation: &OutboxMutation,
) -> CoreResult<Option<String>> {
    let OutboxMutation::Drop {
        song_id,
        discovery_track_id,
        ..
    } = mutation
    else {
        return Ok(None);
    };
    let song: Option<DroppedSong> = sqlx::query_as(
        r#"
        SELECT title, artist FROM (
            SELECT title, artist_name AS artist, 0 AS place FROM tracks WHERE id = ?1
            UNION ALL
            SELECT title, artist, 1 FROM discovery_tracks WHERE song_id = ?1 OR id = ?2
        )
        WHERE title <> '' ORDER BY place LIMIT 1
        "#,
    )
    .bind(song_id)
    .bind(discovery_track_id)
    .fetch_optional(tx)
    .await?;
    #[derive(Serialize)]
    struct Named<'a> {
        #[serde(flatten)]
        mutation: &'a OutboxMutation,
        #[serde(flatten)]
        song: Option<DroppedSong>,
    }
    Ok(Some(serde_json::to_string(&Named { mutation, song })?))
}

/// Who has to answer a change. One of them can be away while the other is there.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Server {
    Soulbeet,
    Music,
}

/// What the song of a rating was asked before it is sent.
#[derive(Default)]
struct CheckedRating {
    title: String,
    /// What the song may have when the rating arrives. Empty if nothing is compared.
    replaces: Vec<u8>,
    /// For a Keep or a heart that waited: whatever rating the song has by now is newer.
    leaves_rating: bool,
}

/// Why nothing was decided about a change, as its count of tries is called beside the payload.
#[derive(Clone, Copy)]
enum Undecided {
    Unreached,
    Later,
}

/// The stores this run of the app has opened.
static OPENED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

/// A confirmed deletion is tried again while the app runs, never at a later start. What an earlier
/// run could not send is given up, and its songs come back with the next sync.
pub(crate) async fn end_earlier_deletions(pool: &SqlitePool, store: &Path) -> CoreResult<()> {
    let opened = || OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if opened().contains(store) {
        return Ok(());
    }
    let songs: Vec<String> = sqlx::query_scalar(
        "DELETE FROM mutation_outbox
         WHERE kind = 'drop' AND json_valid(payload_json)
           AND json_extract(payload_json, '$.confirm_delete')
         RETURNING song_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    readmit_songs_tx(&mut tx, &songs).await?;
    tx.commit().await?;
    // Only now: after a failure the next opening has to do it.
    opened().insert(store.into());
    Ok(())
}

/// Lets the next sync bring back songs whose removal did not happen.
pub(crate) async fn readmit_songs_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    song_ids: &[String],
) -> CoreResult<()> {
    if song_ids.is_empty() {
        return Ok(());
    }
    clear_dropped_song_tombstones_tx(tx, song_ids).await?;
    for song_id in song_ids {
        sqlx::query("DELETE FROM discovery_tracks WHERE song_id = ? AND status = 'removed'")
            .bind(song_id)
            .execute(&mut **tx)
            .await?;
    }
    ask_for_full_sync(tx).await
}

#[derive(Clone)]
struct ReplaySession {
    sync: SyncEngine,
    offline_only: Arc<AtomicBool>,
}

#[derive(Default)]
struct DrainState {
    // A session refresh can supply credentials earlier without changing a song's retry deadline.
    credentials_retry_at: Option<i64>,
}

/// Atomic, chronological offline mutation outbox with immediate optimistic local SQLite updates
/// and ordered idempotent replay on reconnect.
#[derive(Clone)]
pub struct MutationOutbox {
    pool: SqlitePool,
    http: Client,
    subsonic_http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    navidrome: Arc<RwLock<Option<NavidromeCredentials>>>,
    cache: Option<CacheManager>,
    session: Option<ReplaySession>,
    drain_lock: Arc<TokioMutex<DrainState>>,
    /// Two quick presses are saved in the order they were made.
    press_lock: Arc<TokioMutex<()>>,
    /// The rating on its way to the server. A newer one waits for it and does not replace it.
    sending: Arc<Mutex<Option<i64>>>,
    /// Ratings, Keeps and hearts since the app started that nobody has tried to send.
    untried: Arc<Mutex<HashSet<i64>>>,
}

/// Clears the mark also when the drain is dropped half-way.
struct Sending(Arc<Mutex<Option<i64>>>);

impl Sending {
    fn start(mark: &Arc<Mutex<Option<i64>>>, seq: i64) -> Self {
        *mark.lock().unwrap_or_else(PoisonError::into_inner) = Some(seq);
        Self(mark.clone())
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl MutationOutbox {
    pub fn new(
        pool: SqlitePool,
        http: Client,
        subsonic_http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
        navidrome: Arc<RwLock<Option<NavidromeCredentials>>>,
    ) -> Self {
        Self {
            pool,
            http,
            subsonic_http,
            soulbeet_base_url: crate::normalize_base_url(soulbeet_base_url),
            soulbeet_auth,
            navidrome,
            cache: None,
            session: None,
            drain_lock: Arc::new(TokioMutex::new(DrainState::default())),
            press_lock: Arc::default(),
            sending: Arc::default(),
            untried: Arc::default(),
        }
    }

    pub fn with_cache(mut self, cache: CacheManager) -> Self {
        self.cache = Some(cache);
        self
    }

    pub(crate) fn with_session(mut self, sync: SyncEngine, offline_only: Arc<AtomicBool>) -> Self {
        self.session = Some(ReplaySession { sync, offline_only });
        self
    }

    /// Atomically enqueues a mutation and applies its optimistic local state change in one SQLite transaction.
    pub async fn enqueue(&self, mutation: OutboxMutation) -> CoreResult<i64> {
        self.enqueue_with_key(mutation, Uuid::new_v4().to_string())
            .await
    }

    /// Enqueues a mutation using a caller-supplied `idempotency_key`.
    /// Re-enqueuing an identical `idempotency_key` is a race-free no-op returning the existing `seq`.
    pub async fn enqueue_with_key(
        &self,
        mutation: OutboxMutation,
        idempotency_key: String,
    ) -> CoreResult<i64> {
        self.enqueue_at(mutation, idempotency_key, 0, None).await
    }

    /// A rating that waited for Undo. The listener gave it to a song that showed `saw`.
    pub(crate) async fn enqueue_rating(&self, rating: OutboxMutation, saw: u8) -> CoreResult<i64> {
        self.enqueue_at(rating, Uuid::new_v4().to_string(), 0, Some(saw)).await
    }

    /// Takes a heart off and holds it back while the listener can still press Undo. Undo presses the
    /// heart again, and then nothing is sent.
    pub(crate) async fn enqueue_with_undo(&self, song_id: &str) -> CoreResult<()> {
        let off = OutboxMutation::Star {
            song_id: song_id.to_string(),
            starred: false,
            discovery_track_id: None,
        };
        let due = now_unix().saturating_add(UNDO_SECS);
        self.enqueue_at(off, Uuid::new_v4().to_string(), due, None).await?;
        Ok(())
    }

    async fn enqueue_at(
        &self,
        mutation: OutboxMutation,
        idempotency_key: String,
        due: i64,
        saw: Option<u8>,
    ) -> CoreResult<i64> {
        if let OutboxMutation::Rate { rating, .. } = &mutation {
            if *rating > 5 {
                return Err(CoreError::InvalidInput(format!(
                    "rating must be between 0 and 5 (got {rating})"
                )));
            }
        }
        let now = now_unix();
        let is_drop = matches!(mutation, OutboxMutation::Drop { .. });
        let kind = mutation.kind_name();
        let song_id = mutation.song_id().to_string();

        let _cache_guard = if is_drop {
            match &self.cache {
                Some(cache) => Some(cache.lock_cache().await),
                None => None,
            }
        } else {
            None
        };

        let _press_guard = match &mutation {
            OutboxMutation::Star { .. } => Some(self.press_lock.lock().await),
            _ => None,
        };
        let auth = if matches!(mutation, OutboxMutation::Scrobble { .. }) {
            Some(self.soulbeet_auth.read().await)
        } else {
            None
        };
        // These read before they write.
        let mut tx = if auth.is_some()
            || is_drop
            || matches!(mutation, OutboxMutation::Star { .. } | OutboxMutation::Rate { .. })
            || refusals::can_be_given_back(&mutation)
        {
            self.pool.begin_with("BEGIN IMMEDIATE").await?
        } else {
            self.pool.begin().await?
        };

        // Defense-in-depth: never enqueue or locally increment play counts for pending discovery
        // preview tracks (both Now Playing submission=false and permanent submission=true).
        if let OutboxMutation::Scrobble {
            song_id,
            submission,
            ..
        } = &mutation
        {
            let preview = classify_song(
                &mut tx,
                song_id,
                self.soulbeet_base_url.as_deref(),
                auth.as_deref().and_then(Option::as_ref),
            )
            .await?;
            if preview != Some(false) {
                tracing::debug!(
                    song_id = %song_id,
                    submission = *submission,
                    "suppressing scrobble until library ownership is known"
                );
                tx.commit().await?;
                return Ok(0);
            }
        }

        let Some((mut payload_json, replaced)) = hearts::press(&mut tx, &mutation).await? else {
            tx.commit().await?;
            return Ok(0);
        };
        if let Some(with_song) = drop_payload(&mut tx, &mutation).await? {
            payload_json = with_song;
        }
        if let Some(with_song) = refusals::payload(&mut tx, &mutation).await? {
            payload_json = with_song;
        }
        if let Some(with_ratings) = ratings::payload(&mut tx, &mutation, saw).await? {
            payload_json = with_ratings;
        }
        payload_json = ratings::with_one_star(&mut tx, &mutation, payload_json).await?;
        let res = sqlx::query(
            r#"
            INSERT OR IGNORE INTO mutation_outbox (
                idempotency_key, kind, song_id, payload_json, created_at, attempts, next_retry_at, dead_letter
            )
            VALUES (?, ?, ?, ?, ?, 0, ?, 0)
            "#,
        )
        .bind(&idempotency_key)
        .bind(kind)
        .bind(&song_id)
        .bind(&payload_json)
        .bind(now)
        .bind(due)
        .execute(&mut *tx)
        .await?;

        if res.rows_affected() == 0 {
            let existing_seq: i64 = sqlx::query_scalar(
                "SELECT seq FROM mutation_outbox WHERE idempotency_key = ?",
            )
            .bind(&idempotency_key)
            .fetch_one(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(existing_seq);
        }

        let seq = res.last_insert_rowid();
        if matches!(
            mutation,
            OutboxMutation::Rate { .. } | OutboxMutation::Keep { .. } | OutboxMutation::Star { .. }
        ) {
            self.untried().insert(seq);
        }
        refusals::decided_again(&mut tx, &mutation).await?;
        hearts::forget(&mut tx, replaced).await?;

        // Apply immediate optimistic local update inside the same transaction.
        let mut drop_cleanup: Option<(bool, Vec<String>)> = None;
        match &mutation {
            OutboxMutation::Scrobble {
                song_id,
                submission,
                played_at_unix,
            } => {
                if *submission {
                    sqlx::query(
                        r#"
                        UPDATE tracks
                        SET play_count = play_count + 1,
                            last_played_at = MAX(COALESCE(last_played_at, 0), ?),
                            updated_at = ?
                        WHERE id = ?
                        "#,
                    )
                    .bind(*played_at_unix)
                    .bind(now)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            OutboxMutation::Keep {
                song_id,
                discovery_track_id,
                ..
            } => {
                sqlx::query("DELETE FROM dropped_song_tombstones WHERE song_id = ?")
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE tracks SET is_discovery = 0, updated_at = ? WHERE id = ?")
                    .bind(now)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;

                if let Some(disc_id) = discovery_track_id {
                    sqlx::query(
                        "UPDATE discovery_tracks SET status = 'promoted', updated_at = ? WHERE id = ?",
                    )
                    .bind(now)
                    .bind(disc_id)
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE discovery_tracks SET status = 'promoted', updated_at = ? WHERE song_id = ?",
                    )
                    .bind(now)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            OutboxMutation::Star {
                song_id,
                starred,
                discovery_track_id,
            } => {
                if *starred {
                    // Bump above any existing starred_at so a locally starred track always lands
                    // at the top immediately even under clock skew or rapid back-to-back stars.
                    let max_existing: i64 = sqlx::query_scalar(
                        "SELECT COALESCE(MAX(starred_at), 0) FROM tracks WHERE starred = 1",
                    )
                    .fetch_one(&mut *tx)
                    .await?;
                    let starred_at = now_unix_millis().max(max_existing.saturating_add(1));
                    sqlx::query(
                        "UPDATE tracks SET starred = 1, starred_at = ?, updated_at = ? WHERE id = ?",
                    )
                    .bind(starred_at)
                    .bind(now)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE tracks SET starred = 0, starred_at = NULL, updated_at = ? WHERE id = ?",
                    )
                    .bind(now)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
                }

                if *starred {
                    sqlx::query("DELETE FROM dropped_song_tombstones WHERE song_id = ?")
                        .bind(song_id)
                        .execute(&mut *tx)
                        .await?;
                    sqlx::query("UPDATE tracks SET is_discovery = 0, updated_at = ? WHERE id = ?")
                        .bind(now)
                        .bind(song_id)
                        .execute(&mut *tx)
                        .await?;
                    if let Some(disc_id) = discovery_track_id {
                        sqlx::query(
                            "UPDATE discovery_tracks SET status = 'promoted', updated_at = ? WHERE id = ?",
                        )
                        .bind(now)
                        .bind(disc_id)
                        .execute(&mut *tx)
                        .await?;
                    } else {
                        sqlx::query(
                            "UPDATE discovery_tracks SET status = 'promoted', updated_at = ? WHERE song_id = ?",
                        )
                        .bind(now)
                        .bind(song_id)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
            }
            OutboxMutation::Rate {
                song_id,
                rating,
                discovery_track_id,
            } => {
                // An older one that is sent later would count again. A pick that is no song yet
                // goes by its own id.
                let sending = *self.sending.lock().unwrap_or_else(PoisonError::into_inner);
                sqlx::query(
                    "DELETE FROM mutation_outbox
                     WHERE kind = 'rate' AND song_id = ?1 AND seq < ?2 AND seq IS NOT ?3
                       AND (?1 != '' OR CASE WHEN json_valid(payload_json)
                            THEN json_extract(payload_json, '$.discovery_track_id') END = ?4)",
                )
                .bind(song_id)
                .bind(seq)
                .bind(sending)
                .bind(discovery_track_id)
                .execute(&mut *tx)
                .await?;
                ratings::rated_again(&mut tx, song_id).await?;
                let clamped = i64::from((*rating).min(5));
                sqlx::query("UPDATE tracks SET user_rating = ?, updated_at = ? WHERE id = ?")
                    .bind(clamped)
                    .bind(now)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
            }
            OutboxMutation::Drop {
                song_id,
                discovery_track_id,
                ..
            } => {
                // Keep a local `removed` tombstone in `discovery_tracks` so concurrent triage
                // syncs and Endless never misclassify or resurrect the dropped track before the
                // outbox drains and Navidrome finishes scanning.
                if let Some(disc_id) = discovery_track_id {
                    let updated = sqlx::query(
                        "UPDATE discovery_tracks SET status = 'removed', updated_at = ? WHERE id = ? OR song_id = ?",
                    )
                    .bind(now)
                    .bind(disc_id)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
                    if updated.rows_affected() == 0 {
                        let meta: Option<(String, String, String, Option<String>)> =
                            sqlx::query_as(
                                "SELECT artist_name, title, album_name, path FROM tracks WHERE id = ? LIMIT 1",
                            )
                            .bind(song_id)
                            .fetch_optional(&mut *tx)
                            .await?;
                        let (artist, title, album, path) = meta.unwrap_or_else(|| {
                            (String::new(), String::new(), String::new(), None)
                        });
                        let album_opt = (!album.is_empty()).then_some(album);
                        sqlx::query(
                            r#"
                            INSERT OR IGNORE INTO discovery_tracks (
                                id, song_id, artist, title, album, folder_path,
                                status, exclude_from_core_taste, updated_at
                            )
                            VALUES (?, ?, ?, ?, ?, ?, 'removed', 0, ?)
                            "#,
                        )
                        .bind(disc_id)
                        .bind(song_id)
                        .bind(&artist)
                        .bind(&title)
                        .bind(&album_opt)
                        .bind(&path)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                    }
                } else {
                    sqlx::query(
                        "UPDATE discovery_tracks SET status = 'removed', updated_at = ? WHERE song_id = ?",
                    )
                    .bind(now)
                    .bind(song_id)
                    .execute(&mut *tx)
                    .await?;
                }

                // Immediately purge the dropped track from tracks, sonic tables (both directions),
                // playlists, offline_downloads, and offline_pins while retaining the discovery_tracks
                // tombstone above.
                let (_, pin_removed, offline_paths) =
                    delete_tracks_local_tx(&mut tx, &[song_id.as_str()], false).await?;
                drop_cleanup = Some((pin_removed, offline_paths));
            }
        }

        tx.commit().await?;

        if let Some((pin_removed, offline_paths)) = drop_cleanup {
            let storage = self
                .cache
                .as_ref()
                .map(|cache| cache.audio_storage.clone())
                .unwrap_or_default();
            for path in offline_paths {
                storage.remove(&path).await;
            }
            if pin_removed {
                if let Some(ref cache) = self.cache {
                    cache.reconcile_after_pin_removal_locked().await?;
                }
            }
        }
        Ok(seq)
    }

    pub(crate) async fn send_now(&self, mutation: &OutboxMutation) -> CoreResult<()> {
        match self.dispatch(&Uuid::new_v4().to_string(), mutation, CheckedRating::default()).await {
            Ok(()) | Err(DispatchError::SongStays) => Ok(()),
            // Only a rating that waited is ever compared.
            Err(DispatchError::RatingStays(_)) => Ok(()),
            Err(DispatchError::AwaitingCredentials) => {
                Err(CoreError::NotConfigured("navidrome credentials"))
            }
            Err(
                DispatchError::Unreached { err, .. }
                | DispatchError::Later { err, .. }
                | DispatchError::Retryable { err, .. }
                | DispatchError::Permanent(err),
            ) => Err(err),
        }
    }

    /// Gives up every deletion and the Drops that wait. Their songs come back with the next sync. A
    /// Drop that failed stays among the failed changes of its account. Returns the songs the server
    /// has not judged yet.
    pub(crate) async fn discard_removals(&self) -> CoreResult<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let given_up: Vec<(String, bool)> = sqlx::query_as(&format!(
            "DELETE FROM mutation_outbox WHERE kind = 'drop' AND (dead_letter = 0 OR {CONFIRMED})
             RETURNING song_id, dead_letter"
        ))
        .fetch_all(&mut *tx)
        .await?;
        let waited: Vec<String> = given_up
            .into_iter()
            .filter(|(_, dead_letter)| !dead_letter)
            .map(|(song_id, _)| song_id)
            .collect();
        readmit_songs_tx(&mut tx, &waited).await?;
        tx.commit().await?;
        Ok(waited)
    }

    /// The last try before the session ends. Nothing waits for its next turn any more.
    pub(crate) async fn drain_last(&self, cancelled: &AtomicBool) -> CoreResult<DrainReport> {
        let mut drain = self.drain_lock.lock().await;
        drain.credentials_retry_at = None;
        sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0 WHERE dead_letter = 0")
            .execute(&self.pool)
            .await?;
        drop(drain);
        self.drain_cancellable(cancelled).await
    }

    pub async fn pending(&self) -> CoreResult<Vec<OutboxRow>> {
        let rows = sqlx::query_as::<_, OutboxRow>(
            "SELECT * FROM mutation_outbox WHERE dead_letter = 0 ORDER BY seq ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn dead_lettered(&self) -> CoreResult<Vec<OutboxRow>> {
        let rows = sqlx::query_as::<_, OutboxRow>(
            "SELECT * FROM mutation_outbox WHERE dead_letter = 1 AND kind != ? ORDER BY seq ASC",
        )
        .bind(refusals::REFUSED)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn pending_count(&self) -> CoreResult<usize> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM mutation_outbox WHERE dead_letter = 0",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(count.max(0) as usize)
    }

    pub async fn summary(&self) -> CoreResult<OutboxSummary> {
        let (pending_count, dead_letter_count, oldest_pending_at): (i64, i64, Option<i64>) =
            sqlx::query_as(
                r#"
                SELECT
                    COALESCE(SUM(CASE WHEN dead_letter = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN dead_letter = 1 THEN 1 ELSE 0 END), 0),
                    MIN(CASE WHEN dead_letter = 0 THEN created_at ELSE NULL END)
                FROM mutation_outbox
                WHERE kind != ?
                "#,
            )
            .bind(refusals::REFUSED)
            .fetch_one(&self.pool)
            .await?;

        let last_error: Option<String> = sqlx::query_scalar(
            "SELECT last_error FROM mutation_outbox WHERE last_error IS NOT NULL AND kind != ? ORDER BY seq DESC LIMIT 1",
        )
        .bind(refusals::REFUSED)
        .fetch_optional(&self.pool)
        .await?;

        Ok(OutboxSummary {
            pending_count: pending_count.max(0) as usize,
            dead_letter_count: dead_letter_count.max(0) as usize,
            oldest_pending_at,
            last_error,
        })
    }

    pub async fn retry_dead_letters(&self) -> CoreResult<usize> {
        // A heart that was given up went back, so it is pressed again.
        let hearts = self.dead_lettered().await?;
        let hearts = (hearts.iter())
            .filter(|row| row.kind == "star")
            .filter_map(|row| serde_json::from_str(&row.payload_json).ok());
        let mut again = 0;
        for heart in hearts {
            self.enqueue(heart).await?;
            again += 1;
        }
        let res = sqlx::query(
            "UPDATE mutation_outbox SET dead_letter = 0, attempts = 0, last_error = NULL, next_retry_at = 0
             WHERE dead_letter = 1 AND kind <> ? AND (kind <> 'drop' OR NOT json_valid(payload_json)
                 OR NOT COALESCE(json_extract(payload_json, '$.confirm_delete'), 0))",
        )
        .bind(refusals::REFUSED)
        .execute(&self.pool)
        .await?;
        Ok(again + res.rows_affected() as usize)
    }

    /// The server can be reached again, so what waits for that goes out now.
    pub(crate) async fn server_is_back(&self, cancelled: &AtomicBool) -> CoreResult<()> {
        let woken = self.wake(&[], &HashSet::from([Server::Soulbeet, Server::Music])).await?;
        // A play whose song was not known before has no pause that could end.
        let is_play_due: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM mutation_outbox
             WHERE kind = 'scrobble' AND dead_letter = 0 AND next_retry_at = 0)",
        )
        .fetch_one(&self.pool)
        .await?;
        if woken || is_play_due {
            self.drain_cancellable(cancelled).await?;
        }
        Ok(())
    }

    /// An opened connection is the first sign that the server is back.
    pub(crate) async fn send_when_connected(self, mut link: watch::Receiver<ConnectState>) {
        let mut connected = false;
        while link.changed().await.is_ok() {
            let was = std::mem::replace(&mut connected, link.borrow_and_update().connected);
            if connected && !was {
                if let Err(err) = self.server_is_back(&AtomicBool::new(false)).await {
                    tracing::warn!("could not send what waited for the server: {err}");
                }
            }
        }
    }

    fn server_of(&self, kind: &str) -> Server {
        match kind {
            "scrobble" => Server::Music,
            _ if self.soulbeet_base_url.is_none() => Server::Music,
            _ => Server::Soulbeet,
        }
    }

    /// Ends the pause of every change that reached nobody and that one of `answered` takes, except
    /// `tried`.
    async fn wake(&self, tried: &[i64], answered: &HashSet<Server>) -> CoreResult<bool> {
        let music = answered.contains(&Server::Music);
        let others = match self.soulbeet_base_url {
            Some(_) => answered.contains(&Server::Soulbeet),
            None => music,
        };
        let res = sqlx::query(
            "UPDATE mutation_outbox SET next_retry_at = 0
             WHERE dead_letter = 0 AND next_retry_at > 0 AND json_valid(payload_json)
               AND json_extract(payload_json, '$.unreached') IS NOT NULL
               AND seq NOT IN (SELECT value FROM json_each(?))
               AND CASE kind WHEN 'scrobble' THEN ? ELSE ? END",
        )
        .bind(serde_json::to_string(tried)?)
        .bind(music)
        .bind(others)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Counts a try that decided nothing, beside the attempts.
    async fn count_undecided(&self, row: &OutboxRow, why: Undecided) -> CoreResult<i64> {
        let (counted, over) = match why {
            Undecided::Unreached => ("$.unreached", "$.later"),
            Undecided::Later => ("$.later", "$.unreached"),
        };
        Ok(sqlx::query_scalar(
            "UPDATE mutation_outbox
             SET payload_json = json_set(json_remove(payload_json, ?3), ?2,
                 COALESCE(json_extract(payload_json, ?2), 0) + 1)
             WHERE seq = ?1 RETURNING json_extract(payload_json, ?2)",
        )
        .bind(row.seq)
        .bind(counted)
        .bind(over)
        .fetch_optional(&self.pool)
        .await?
        .unwrap_or_default())
    }

    /// Leaves a change waiting about which nothing was decided. Returns when it is tried again.
    async fn wait_on(
        &self,
        row: &OutboxRow,
        why: Undecided,
        err: &CoreError,
        retry_after_secs: Option<i64>,
    ) -> CoreResult<i64> {
        let tries = self.count_undecided(row, why).await?;
        let pause = if tries >= MAX_OUTBOX_ATTEMPTS {
            AWAY_RETRY_SECS
        } else {
            pause_secs(tries).max(retry_after_secs.unwrap_or_default())
        };
        let next_retry_at = now_unix().saturating_add(pause);
        sqlx::query("UPDATE mutation_outbox SET last_error = ?, next_retry_at = ? WHERE seq = ?")
            .bind(err.to_string())
            .bind(next_retry_at)
            .bind(row.seq)
            .execute(&self.pool)
            .await?;
        Ok(next_retry_at)
    }

    /// When to look again for a session or for the library a play needs.
    async fn missing_until(&self, row: &OutboxRow) -> CoreResult<i64> {
        let long = self.count_undecided(row, Undecided::Unreached).await? >= MAX_OUTBOX_ATTEMPTS;
        let pause = if long { AWAY_RETRY_SECS } else { CREDENTIAL_RETRY_SECS };
        Ok(now_unix().saturating_add(pause))
    }

    /// The decisions that the server refused since the last call. Their songs are already what they
    /// were before, here and in every list that is read again.
    pub async fn take_refused_decisions(&self) -> CoreResult<Vec<RefusedDecision>> {
        refusals::take(&self.pool).await
    }

    /// Replays due outbox mutations strictly in chronological order (`seq ASC`).
    /// Serialized by `drain_lock` so concurrent triggers never double-dispatch the same row.
    /// If a mutation fails or is in retry backoff for a given `song_id`, subsequent mutations of that
    /// song for the same server are deferred so later edits never overtake earlier ones.
    /// Permanent (non-retryable) failures, max-retry exhaustion, and corrupt JSON payloads are
    /// dead-lettered without blocking unrelated songs or aborting the drain.
    pub async fn drain(&self) -> CoreResult<DrainReport> {
        let never = AtomicBool::new(false);
        self.drain_cancellable(&never).await
    }

    async fn is_waiting(&self, seq: i64) -> CoreResult<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE seq = ? AND dead_letter = 0)",
        )
        .bind(seq)
        .fetch_one(&self.pool)
        .await?)
    }

    /// A rating that was refused is not tried again once the listener has given a newer one.
    async fn drop_replaced_rating(&self, seq: i64, sent: &OutboxMutation) -> CoreResult<bool> {
        let OutboxMutation::Rate {
            song_id,
            discovery_track_id,
            ..
        } = sent
        else {
            return Ok(false);
        };
        let dropped = sqlx::query(
            "DELETE FROM mutation_outbox WHERE seq = ?1 AND EXISTS (
                 SELECT 1 FROM mutation_outbox newer
                 WHERE newer.kind = 'rate' AND newer.song_id = ?2 AND newer.seq > ?1
                   AND (?2 != '' OR CASE WHEN json_valid(newer.payload_json)
                        THEN json_extract(newer.payload_json, '$.discovery_track_id') END = ?3))",
        )
        .bind(seq)
        .bind(song_id)
        .bind(discovery_track_id)
        .execute(&self.pool)
        .await?;
        Ok(dropped.rows_affected() > 0)
    }

    /// Cooperatively cancellable variant of [`Self::drain`].
    /// Stop before the next dispatch, never between an HTTP submission and its SQLite DELETE.
    pub async fn drain_cancellable(&self, cancelled: &AtomicBool) -> CoreResult<DrainReport> {
        let stopped = || {
            cancelled.load(Ordering::SeqCst)
                || self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.offline_only.load(Ordering::SeqCst))
        };
        if stopped() {
            return Ok(DrainReport {
                remaining: self.pending_count().await?,
                ..DrainReport::default()
            });
        }
        let mut drain = self.drain_lock.lock().await;
        if drain.credentials_retry_at.is_some_and(|at| at <= now_unix()) {
            drain.credentials_retry_at = None;
        }
        let rows = sqlx::query_as::<_, OutboxRow>(
            "SELECT * FROM mutation_outbox WHERE dead_letter = 0 ORDER BY seq ASC",
        )
        .fetch_all(&self.pool)
        .await?;

        let mut report = DrainReport::default();
        // Only the first outstanding mutation of each song for a server is eligible to wake the
        // scheduler. A later mutation can have a zero deadline but must wait its turn.
        let mut blocked: HashSet<(String, Server)> = HashSet::new();
        let mut schedule_retry = |deadline: i64| {
            let earliest = report.next_retry_at.get_or_insert(deadline);
            *earliest = (*earliest).min(deadline);
        };
        let total = rows.len();
        let mut answered = HashSet::new();
        let mut unreached = Vec::new();
        let mut unreached_in_a_row = HashMap::new();

        for (idx, row) in rows.into_iter().enumerate() {
            if stopped() {
                report.remaining += total - idx;
                break;
            }
            let mut server = self.server_of(&row.kind);
            let turn = (row.song_id.clone(), server);
            if blocked.contains(&turn) {
                report.remaining += 1;
                continue;
            }
            let now = now_unix();
            if row.next_retry_at > now {
                schedule_retry(row.next_retry_at);
                blocked.insert(turn);
                report.remaining += 1;
                continue;
            }

            let mutation: OutboxMutation = match serde_json::from_str(&row.payload_json) {
                Ok(m) => m,
                Err(err) => {
                    tracing::warn!(
                        seq = row.seq,
                        song_id = %row.song_id,
                        "dead-lettering corrupt outbox payload: {err}"
                    );
                    let error = format!("corrupt payload JSON: {err}");
                    refusals::refuse(&self.pool, &row, &error).await?;
                    report.failed += 1;
                    continue;
                }
            };

            // Two songs in a row reached nobody there: it is the server, not the song.
            let is_away = |server| unreached_in_a_row.get(&server) == Some(&2);
            let is_star = matches!(mutation, OutboxMutation::Rate { rating: 1, .. });
            if is_away(server) || (is_star && is_away(Server::Music)) {
                blocked.insert(turn);
                report.remaining += 1;
                continue;
            }

            // Defense-in-depth at drain time: if a queued scrobble targets a track that is now
            // known to be a pending discovery preview, drop it cleanly without sending /rest/scrobble.
            if let OutboxMutation::Scrobble {
                song_id,
                submission,
                ..
            } = &mutation
            {
                let mut preview = self.preview_status(song_id).await?;
                if preview == Some(false) && self.navidrome.read().await.is_some() {
                    drain.credentials_retry_at = None;
                } else if preview == Some(false)
                    && drain.credentials_retry_at.is_none()
                    && !stopped()
                {
                    if let Some(session) = &self.session {
                        if let Err(err) = session.sync.fetch_bootstrap().await {
                            tracing::debug!("bootstrap for pending scrobbles failed: {err}");
                        }
                        // A sync may have identified this song as a preview during the request.
                        preview = self.preview_status(song_id).await?;
                    }
                }
                if preview.is_none() && *submission && self.may_be_known_later(&row).await? {
                    schedule_retry(self.missing_until(&row).await?);
                    blocked.insert(turn);
                    report.remaining += 1;
                    continue;
                }
                if preview != Some(false) {
                    tracing::debug!(
                        seq = row.seq,
                        song_id = %song_id,
                        submission = *submission,
                        "dropping queued scrobble without confirmed library ownership"
                    );
                    sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
                        .bind(row.seq)
                        .execute(&self.pool)
                        .await?;
                    continue;
                }
            }

            if stopped() {
                report.remaining += total - idx;
                break;
            }
            if matches!(mutation, OutboxMutation::Star { .. }) {
                // A newer press took its place after this round had read the queue.
                let waits: bool =
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE seq = ?)")
                        .bind(row.seq)
                        .fetch_one(&self.pool)
                        .await?;
                if !waits {
                    continue;
                }
            }
            if matches!(mutation, OutboxMutation::Star { .. }) && !hearts::ask(&self.pool, &row).await? {
                continue;
            }
            let checked = match &mutation {
                OutboxMutation::Rate { song_id, rating, .. } => {
                    self.check_rating(&row, song_id, *rating, &mut server).await?
                }
                OutboxMutation::Keep { .. } | OutboxMutation::Star { starred: true, .. } => Ok(CheckedRating {
                    leaves_rating: !self.was_just_given(&row) && ratings::saw_no_one_star(&row),
                    ..CheckedRating::default()
                }),
                _ => Ok(CheckedRating::default()),
            };
            let _sending = if matches!(mutation, OutboxMutation::Rate { .. }) {
                let sending = Sending::start(&self.sending, row.seq);
                let is_waiting = match checked {
                    Ok(_) => hearts::ask(&self.pool, &row).await?,
                    Err(_) => self.is_waiting(row.seq).await?,
                };
                if !is_waiting {
                    continue;
                }
                Some(sending)
            } else {
                None
            };
            let answer = match checked {
                Ok(checked) => self.dispatch(&row.idempotency_key, &mutation, checked).await,
                Err(problem) => Err(problem),
            };
            if let Err(problem) = &answer {
                if self.drop_replaced_rating(row.seq, &mutation).await? {
                    match problem {
                        DispatchError::AwaitingCredentials => {}
                        DispatchError::Unreached { .. } => {
                            *unreached_in_a_row.entry(server).or_insert(0) += 1;
                        }
                        _ => {
                            answered.insert(server);
                            unreached_in_a_row.remove(&server);
                        }
                    }
                    schedule_retry(now_unix());
                    report.remaining += 1;
                    continue;
                }
            }
            match answer {
                Ok(()) => {
                    answered.insert(server);
                    unreached_in_a_row.remove(&server);
                    if matches!(mutation, OutboxMutation::Star { .. }) {
                        hearts::delivered(&self.pool, &row).await?;
                    } else if let OutboxMutation::Rate { rating, .. } = &mutation {
                        ratings::delivered(&self.pool, &row, *rating).await?;
                    } else {
                        sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
                            .bind(row.seq)
                            .execute(&self.pool)
                            .await?;
                    }
                    report.replayed += 1;
                }
                Err(DispatchError::AwaitingCredentials) => {
                    // No scrobble was sent. Keep its retry budget and defer later plays of this song.
                    let until = self.missing_until(&row).await?;
                    schedule_retry(*drain.credentials_retry_at.get_or_insert(until));
                    blocked.insert(turn);
                    report.remaining += 1;
                }
                Err(DispatchError::Unreached {
                    err,
                    retry_after_secs,
                }) => {
                    schedule_retry(
                        self.wait_on(&row, Undecided::Unreached, &err, retry_after_secs).await?,
                    );
                    blocked.insert(turn);
                    report.failed += 1;
                    report.remaining += 1;
                    unreached.push(row.seq);
                    *unreached_in_a_row.entry(server).or_insert(0) += 1;
                }
                Err(DispatchError::Later {
                    err,
                    retry_after_secs,
                }) => {
                    answered.insert(server);
                    unreached_in_a_row.remove(&server);
                    schedule_retry(
                        self.wait_on(&row, Undecided::Later, &err, retry_after_secs).await?,
                    );
                    blocked.insert(turn);
                    report.failed += 1;
                    report.remaining += 1;
                }
                Err(DispatchError::Retryable {
                    err,
                    retry_after_secs,
                }) => {
                    answered.insert(server);
                    unreached_in_a_row.remove(&server);
                    let attempts = row.attempts.saturating_add(1).max(1);
                    if attempts >= MAX_OUTBOX_ATTEMPTS {
                        tracing::warn!(
                            seq = row.seq,
                            song_id = %row.song_id,
                            kind = %row.kind,
                            attempts,
                            "dead-lettering outbox mutation after max retry attempts: {err}"
                        );
                        self.give_up(&row, &err, HeartRefusal::Unsent).await?;
                        report.failed += 1;
                        continue;
                    }
                    let exp_backoff = pause_secs(attempts);
                    let backoff_secs = retry_after_secs
                        .map(|s| s.clamp(1, MAX_RETRY_AFTER_SECS))
                        .unwrap_or(exp_backoff)
                        .max(exp_backoff);
                    let next_retry_at = now_unix().saturating_add(backoff_secs);
                    // It was reached now, so no other answer ends its pause.
                    sqlx::query(
                        r#"
                        UPDATE mutation_outbox
                        SET attempts = ?, last_error = ?, next_retry_at = ?,
                            payload_json = json_remove(payload_json, '$.unreached', '$.later')
                        WHERE seq = ?
                        "#,
                    )
                    .bind(attempts)
                    .bind(err.to_string())
                    .bind(next_retry_at)
                    .bind(row.seq)
                    .execute(&self.pool)
                    .await?;
                    schedule_retry(next_retry_at);
                    blocked.insert(turn);
                    report.failed += 1;
                    report.remaining += 1;
                }
                Err(DispatchError::Permanent(err)) => {
                    tracing::warn!(
                        seq = row.seq,
                        song_id = %row.song_id,
                        kind = %row.kind,
                        "dead-lettering permanent outbox mutation failure: {err}"
                    );
                    answered.insert(server);
                    unreached_in_a_row.remove(&server);
                    self.give_up(&row, &err, HeartRefusal::of(&err)).await?;
                    report.failed += 1;
                }
                Err(DispatchError::SongStays) => {
                    answered.insert(server);
                    unreached_in_a_row.remove(&server);
                    let mut tx = self.pool.begin().await?;
                    sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
                        .bind(row.seq)
                        .execute(&mut *tx)
                        .await?;
                    readmit_songs_tx(&mut tx, std::slice::from_ref(&row.song_id)).await?;
                    tx.commit().await?;
                    report.replayed += 1;
                }
                Err(DispatchError::RatingStays(stays)) => {
                    answered.insert(server);
                    unreached_in_a_row.remove(&server);
                    ratings::refuse(&self.pool, &row, stays).await?;
                    report.replayed += 1;
                }
            }
        }

        drop(drain);
        if !answered.is_empty() && !stopped() && self.wake(&unreached, &answered).await? {
            let rest = Box::pin(self.drain_cancellable(cancelled)).await?;
            report.replayed += rest.replayed;
            report.failed += rest.failed;
            report.remaining = rest.remaining;
            report.next_retry_at = rest.next_retry_at;
        }
        Ok(report)
    }

    async fn give_up(&self, row: &OutboxRow, err: &CoreError, reason: HeartRefusal) -> CoreResult<()> {
        if row.kind == "star" {
            return hearts::give_up(&self.pool, row, reason, &err.to_string()).await;
        }
        if deletions::give_up(&self.pool, row, err, reason).await? {
            // Without an answer to this the next sync brings the song back.
            if let Some(session) = &self.session {
                if let Err(err) = session.sync.sync_song_by_id(&row.song_id).await {
                    tracing::warn!("a song that was not deleted comes back later: {err}");
                }
            }
            return Ok(());
        }
        // Nobody said no to any other Keep, so it still counts here.
        if row.kind == "keep" && is_refusal(err) {
            return refusals::refuse(&self.pool, row, &err.to_string()).await;
        }
        refusals::fail(&self.pool, row, &err.to_string()).await
    }

    pub(crate) async fn preview_status(&self, song_id: &str) -> CoreResult<Option<bool>> {
        let auth = self.soulbeet_auth.read().await;
        let mut tx = self.pool.begin().await?;
        classify_song(
            &mut tx,
            song_id,
            self.soulbeet_base_url.as_deref(),
            auth.as_ref(),
        )
        .await
    }

    /// Whether a sync can still show that the song of a play belongs to the library. After a new
    /// sign-in or at another address nothing is known before the first one has finished.
    async fn may_be_known_later(&self, row: &OutboxRow) -> CoreResult<bool> {
        let auth = self.soulbeet_auth.read().await;
        let mut conn = self.pool.acquire().await?;
        let owner = match (self.soulbeet_base_url.as_deref(), auth.as_ref()) {
            (Some(server), Some(auth)) => Some(map_owner(&mut conn, server, auth).await?),
            _ => None,
        };
        // A play from before a Keep was one of a preview, which never counts.
        Ok(sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM mutation_outbox
                     WHERE song_id = ?1 AND seq > ?4 AND dead_letter = 0 AND kind <> 'scrobble'
                       AND CASE WHEN json_valid(payload_json) THEN kind = 'keep'
                             OR json_extract(payload_json, '$.discovery_track_id') IS NOT NULL
                             OR COALESCE(json_extract(payload_json, '$.before.discovery'), 0) END)
                 AND (NOT EXISTS (SELECT 1 FROM sync_cursor WHERE key = 'discovery_map' AND value = ?2)
                     OR (?3 AND EXISTS (SELECT 1 FROM tracks WHERE id = ?1)))",
        )
        .bind(&row.song_id)
        .bind(owner)
        .bind(now_unix().saturating_sub(row.created_at) < 30 * 86_400)
        .bind(row.seq)
        .fetch_one(&mut *conn)
        .await?)
    }

    fn untried(&self) -> MutexGuard<'_, HashSet<i64>> {
        self.untried.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether this is what the listener chose just now: the first try, soon after the press, by a
    /// clock that goes on while the computer sleeps.
    fn was_just_given(&self, row: &OutboxRow) -> bool {
        let age = now_unix().saturating_sub(row.created_at);
        self.untried().remove(&row.seq) && (0..JUST_GIVEN_SECS).contains(&age)
    }

    /// Whether a rating may be sent, or whether the song has a newer one by now. What the listener
    /// chose just now wins, except for one star, which can cost the file. An older server does not
    /// compare, and without one nobody else does, so the song is asked first. `server` becomes the
    /// one that was asked for nothing.
    async fn check_rating(
        &self,
        row: &OutboxRow,
        song_id: &str,
        rating: u8,
        server: &mut Server,
    ) -> CoreResult<Result<CheckedRating, DispatchError>> {
        if self.was_just_given(row) && rating != 1 {
            return Ok(Ok(CheckedRating::default()));
        }
        let stored = ratings::replaces(&self.pool, row).await?;
        let is_doubtful = stored.as_ref().map_or(rating == 1, |replaces| !replaces.is_empty());
        let mut checked = CheckedRating {
            replaces: stored.clone().unwrap_or_default(),
            ..CheckedRating::default()
        };
        if !is_doubtful || song_id.is_empty() {
            return Ok(Ok(checked));
        }
        let (title, has) = match self.rating_of(song_id).await {
            Ok(song) => song,
            // There is no file to lose, and the server says what it says.
            Err(CoreError::Subsonic { code: 70, .. }) => {
                checked.replaces.push(rating);
                return Ok(Ok(checked));
            }
            Err(err) if rating == 1 => {
                *server = Server::Music;
                return Ok(Err(DispatchError::Unreached {
                    err,
                    retry_after_secs: None,
                }));
            }
            Err(_) => return Ok(Ok(checked)),
        };
        checked.title = title;
        let reason = if has == rating {
            // It arrived before, and the answer was lost.
            checked.replaces.push(rating);
            None
        } else if stored.is_some() {
            (!checked.replaces.contains(&has)).then_some(RatingRefusal::Newer)
        } else {
            match self.deletes_one_star().await {
                Ok(deletes) => deletes.then_some(RatingRefusal::Unsure),
                Err(problem) => return Ok(Err(problem)),
            }
        };
        Ok(match reason {
            Some(reason) => Err(DispatchError::RatingStays(ratings::Stays {
                title: checked.title,
                rating,
                has,
                reason,
            })),
            None => Ok(checked),
        })
    }

    /// Whether a song may be deleted for one star. Also true when the server does not say.
    async fn deletes_one_star(&self) -> Result<bool, DispatchError> {
        let said = match &self.session {
            Some(session) => session.sync.fetch_bootstrap().await,
            None => Ok(None),
        };
        match said {
            Ok(said) => Ok(said.and_then(|said| said.auto_delete_enabled) != Some(false)),
            Err(err) => match classify_subsonic_error(err) {
                problem @ (DispatchError::Unreached { .. } | DispatchError::Later { .. }) => Err(problem),
                _ => Ok(true),
            },
        }
    }

    async fn music(&self) -> CoreResult<SubsonicClient> {
        let creds = (self.navidrome.read().await.clone())
            .ok_or(CoreError::NotConfigured("navidrome credentials"))?;
        Ok(SubsonicClient::with_session_auth(
            self.subsonic_http.clone(),
            creds,
            self.soulbeet_auth.clone(),
            self.soulbeet_base_url.as_deref(),
        ))
    }

    /// The title of a song and the rating it has now.
    async fn rating_of(&self, song_id: &str) -> CoreResult<(String, u8)> {
        let song = self.music().await?.get_song(song_id).await?;
        let has = song.user_rating.unwrap_or_default().clamp(0, 5) as u8;
        Ok((song.title, has))
    }

    async fn dispatch(
        &self,
        idempotency_key: &str,
        mutation: &OutboxMutation,
        checked: CheckedRating,
    ) -> Result<(), DispatchError> {
        match mutation {
            OutboxMutation::Scrobble {
                song_id,
                submission,
                played_at_unix,
            } => {
                let creds = self
                    .navidrome
                    .read()
                    .await
                    .clone()
                    .ok_or(DispatchError::AwaitingCredentials)?;
                let subsonic = SubsonicClient::with_session_auth(
                    self.subsonic_http.clone(),
                    creds,
                    self.soulbeet_auth.clone(),
                    self.soulbeet_base_url.as_deref(),
                );
                subsonic
                    .scrobble(song_id, *submission, Some(played_at_unix.saturating_mul(1000)))
                    .await
                    .map_err(classify_subsonic_error)
            }
            OutboxMutation::Keep {
                song_id,
                discovery_track_id,
                target_folder_id,
            } => {
                let mut req = json!({
                    "song_id": song_id,
                    "discovery_track_id": discovery_track_id,
                    "target_folder_id": target_folder_id,
                });
                if checked.leaves_rating {
                    req["leaves_rating"] = json!(true);
                }
                self.post_soulbeet("/api/curation/keep", idempotency_key, &json!({ "req": req }))
                    .await
                    .map(drop)
            }
            OutboxMutation::Star {
                song_id,
                starred,
                discovery_track_id,
            } => {
                if self.soulbeet_base_url.is_some() {
                    let mut req = json!({
                        "song_id": song_id,
                        "starred": starred,
                        "discovery_track_id": discovery_track_id,
                    });
                    if checked.leaves_rating {
                        req["leaves_rating"] = json!(true);
                    }
                    self.post_soulbeet("/api/curation/star", idempotency_key, &json!({ "req": req }))
                        .await
                        .map(drop)
                } else {
                    let creds = self
                        .navidrome
                        .read()
                        .await
                        .clone()
                        .ok_or_else(|| {
                            classify_subsonic_error(CoreError::NotConfigured("navidrome credentials"))
                        })?;
                    SubsonicClient::with_session_auth(
                        self.subsonic_http.clone(),
                        creds,
                        self.soulbeet_auth.clone(),
                        self.soulbeet_base_url.as_deref(),
                    )
                    .star(song_id, *starred)
                    .await
                    .map_err(classify_subsonic_error)
                }
            }
            OutboxMutation::Rate {
                song_id,
                rating,
                discovery_track_id,
            } => {
                if self.soulbeet_base_url.is_none() {
                    let music = self.music().await.map_err(classify_subsonic_error)?;
                    let rated = music.set_rating(song_id, *rating).await;
                    return rated.map_err(classify_subsonic_error);
                }
                let CheckedRating { title, replaces, .. } = checked;
                let mut req = json!({
                    "song_id": song_id,
                    "rating": rating,
                    "discovery_track_id": discovery_track_id,
                });
                if !replaces.is_empty() {
                    req["replaces"] = json!(replaces);
                }
                let body = json!({ "req": req });
                let answer = self.post_soulbeet("/api/curation/rate", idempotency_key, &body).await?;
                match newer_rating(&answer) {
                    Some(has) => Err(DispatchError::RatingStays(ratings::Stays {
                        title,
                        rating: *rating,
                        has,
                        reason: RatingRefusal::Newer,
                    })),
                    None => Ok(()),
                }
            }
            OutboxMutation::Drop {
                song_id,
                discovery_track_id,
                confirm_delete,
            } => {
                let answer = self.post_soulbeet(
                    "/api/curation/drop",
                    idempotency_key,
                    &json!({
                        "req": {
                            "song_id": song_id,
                            "discovery_track_id": discovery_track_id,
                            "confirm_delete": confirm_delete,
                        }
                    }),
                )
                .await;
                match answer {
                    Ok(answer) if asks_first(&answer) && !*confirm_delete => Err(DispatchError::SongStays),
                    Ok(answer) if asks_first(&answer) => {
                        Err(DispatchError::Permanent(CoreError::ServerHttp { status: 200, body: answer }))
                    }
                    Err(DispatchError::Permanent(CoreError::ServerHttp { body, .. }))
                        if !*confirm_delete && is_not_pending(&body) =>
                    {
                        Err(DispatchError::SongStays)
                    }
                    // The answer to an earlier try was lost, or somebody else was first.
                    Err(DispatchError::Permanent(err))
                        if *confirm_delete && HeartRefusal::of(&err) == HeartRefusal::Gone =>
                    {
                        Ok(())
                    }
                    // Nobody waits for a deletion that goes through some day.
                    Err(DispatchError::Later { err, .. }) if *confirm_delete && deletions::failed(&err) => {
                        Err(DispatchError::Permanent(err))
                    }
                    answer => answer.map(drop),
                }
            }
        }
    }

    async fn post_soulbeet(
        &self,
        path: &str,
        idempotency_key: &str,
        body: &serde_json::Value,
    ) -> Result<String, DispatchError> {
        let base = self
            .soulbeet_base_url
            .as_deref()
            .ok_or_else(|| DispatchError::Retryable {
                err: CoreError::NotConfigured("soulbeet_base_url"),
                retry_after_secs: None,
            })?;
        let url = format!("{}{}", base.trim_end_matches('/'), path);
        let mut req = self
            .http
            .post(&url)
            .header("X-Idempotency-Key", idempotency_key)
            .json(body);
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let unreached = |err: reqwest::Error| DispatchError::Unreached {
            err: err.into(),
            retry_after_secs: None,
        };
        let resp = req.send().await.map_err(unreached)?;
        let status = resp.status();
        if status.is_success() {
            // The change is made, also if the answer breaks off.
            return Ok(resp.text().await.unwrap_or_default());
        }
        let status_code = status.as_u16();
        let header_retry_after = parse_retry_after_header(resp.headers());
        let text = resp.text().await.map_err(unreached)?;
        Err(classify_http_failure(status_code, text, header_retry_after))
    }
}

/// The server left the song in the library and asks for a confirmation, which a Drop never has.
fn asks_first(answer: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(answer)
        .is_ok_and(|answer| answer["action"] == "confirmation_required")
}

/// The rating that the song has and that the server kept, if it did.
fn newer_rating(answer: &str) -> Option<u8> {
    let answer: serde_json::Value = serde_json::from_str(answer).ok()?;
    (answer["action"] == "newer_rating_kept")
        .then(|| answer["rating"].as_u64().unwrap_or_default().min(5) as u8)
}

/// The pick was kept, or another client decides about it at this moment.
fn is_not_pending(refusal: &str) -> bool {
    refusal_of(refusal).is_some_and(|refusal| refusal.code == "expired_handle")
}

pub(crate) fn parse_retry_after_header(headers: &HeaderMap) -> Option<i64> {
    let raw = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)?;
    if let Ok(secs) = raw.parse::<i64>() {
        return Some(secs.clamp(1, MAX_RETRY_AFTER_SECS));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(raw) {
        let delta = dt.timestamp().saturating_sub(now_unix());
        return Some(delta.clamp(1, MAX_RETRY_AFTER_SECS));
    }
    None
}

/// The part of a server function's `Failure` that decides here, as words, so that the codes of a
/// newer server are understood too.
#[derive(Deserialize)]
pub(crate) struct Refusal {
    pub code: String,
    retry: String,
    retry_after_seconds: Option<i64>,
    pub cause: Option<RefusalCause>,
}

#[derive(Deserialize)]
pub(crate) struct RefusalCause {
    pub service: String,
    pub status: Option<i32>,
}

pub(crate) fn refusal_of(body: &str) -> Option<Refusal> {
    let mut answer: serde_json::Value = serde_json::from_str(body).ok()?;
    let details = answer.pointer_mut("/data/ServerError/details")?.take();
    serde_json::from_value(details).ok()
}

/// Whether Soulbeet answered. Something in front of it does not write a message as JSON.
fn is_from_soulbeet(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body)
        .is_ok_and(|answer| answer.get("message").is_some_and(|text| text.is_string()))
}

/// Soulbeet sends every refusal as HTTP 409 and says in the failure whether a later try can help.
fn classify_http_failure(
    status: u16,
    body: String,
    header_retry_after: Option<i64>,
) -> DispatchError {
    let refusal = refusal_of(&body);
    let retry_after_secs = (refusal.as_ref())
        .and_then(|refusal| refusal.retry_after_seconds)
        .map(|secs| secs.clamp(1, MAX_RETRY_AFTER_SECS))
        .or(header_retry_after);
    let later = (refusal.as_ref()).is_some_and(|refusal| refusal.retry == "same_source_later");
    let away = match &refusal {
        Some(refusal) => {
            matches!(&*refusal.code, "navidrome_unreachable" | "navidrome_circuit_open")
        }
        None => {
            matches!(status, 300..=399 | 401 | 403 | 404 | 408)
                || (status >= 500 && !is_from_soulbeet(&body))
        }
    };
    let err = CoreError::ServerHttp { status, body };
    if away {
        DispatchError::Unreached {
            err,
            retry_after_secs,
        }
    } else if later || status == 429 {
        DispatchError::Later {
            err,
            retry_after_secs,
        }
    } else if status >= 500 {
        DispatchError::Retryable {
            err,
            retry_after_secs,
        }
    } else {
        DispatchError::Permanent(err)
    }
}

/// Whether the server said no to this song. The page of a proxy, a Navidrome account that has to
/// be linked again or an app that is too old says nothing about it.
fn is_refusal(err: &CoreError) -> bool {
    match err {
        CoreError::ServerHttp { status: 409, body } => {
            refusal_of(body).is_none_or(|refusal| refusal.retry != "needs_user")
        }
        CoreError::Subsonic { code, .. } => matches!(code, 50 | 70),
        _ => false,
    }
}

fn classify_subsonic_error(err: CoreError) -> DispatchError {
    match &err {
        // Permanent Subsonic error codes:
        // 10 = required parameter missing, 20/30 = incompatible protocol version,
        // 50 = user not authorized for operation, 70 = requested data not found.
        CoreError::Subsonic {
            code: 10 | 20 | 30 | 50 | 70,
            ..
        } => DispatchError::Permanent(err),
        CoreError::ServerHttp { status, body } => {
            classify_http_failure(*status, body.clone(), None)
        }
        // 40 to 44 say that the session is not valid any more.
        CoreError::Subsonic { code: 40..=44, .. }
        | CoreError::Http(_)
        | CoreError::Json(_)
        | CoreError::NotConfigured(_) => DispatchError::Unreached {
            err,
            retry_after_secs: None,
        },
        _ => DispatchError::Retryable {
            err,
            retry_after_secs: None,
        },
    }
}
