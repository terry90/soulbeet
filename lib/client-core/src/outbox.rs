use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use chrono::DateTime;
use reqwest::header::HeaderMap;
use reqwest::Client;
use serde_json::json;
use sqlx::SqlitePool;
use tokio::sync::{Mutex as TokioMutex, RwLock};
use uuid::Uuid;

use crate::cache::CacheManager;
use crate::db::{delete_tracks_local_tx, now_unix, now_unix_millis};
use crate::discovery_play::classify_song;
use crate::error::{CoreError, CoreResult};
use crate::models::{
    DrainReport, NavidromeCredentials, OutboxMutation, OutboxRow, OutboxSummary, SoulbeetAuth,
};
use crate::subsonic::SubsonicClient;
use crate::sync::SyncEngine;

const MAX_OUTBOX_ATTEMPTS: i64 = 20;
const MAX_RETRY_AFTER_SECS: i64 = 3600;
const CREDENTIAL_RETRY_SECS: i64 = 300;

enum DispatchError {
    AwaitingCredentials,
    Retryable {
        err: CoreError,
        retry_after_secs: Option<i64>,
    },
    Permanent(CoreError),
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
    /// The rating on its way to the server. A newer one waits for it and does not replace it.
    sending: Arc<Mutex<Option<i64>>>,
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
            sending: Arc::default(),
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
        if let OutboxMutation::Rate { rating, .. } = &mutation {
            if *rating > 5 {
                return Err(CoreError::InvalidInput(format!(
                    "rating must be between 0 and 5 (got {rating})"
                )));
            }
        }
        let now = now_unix();
        let payload_json = serde_json::to_string(&mutation)?;
        let kind = mutation.kind_name();
        let song_id = mutation.song_id().to_string();

        let _cache_guard = if matches!(mutation, OutboxMutation::Drop { .. }) {
            match &self.cache {
                Some(cache) => Some(cache.lock_cache().await),
                None => None,
            }
        } else {
            None
        };

        let auth = if matches!(mutation, OutboxMutation::Scrobble { .. }) {
            Some(self.soulbeet_auth.read().await)
        } else {
            None
        };
        let mut tx = if auth.is_some() {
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

        let res = sqlx::query(
            r#"
            INSERT OR IGNORE INTO mutation_outbox (
                idempotency_key, kind, song_id, payload_json, created_at, attempts, next_retry_at, dead_letter
            )
            VALUES (?, ?, ?, ?, ?, 0, 0, 0)
            "#,
        )
        .bind(&idempotency_key)
        .bind(kind)
        .bind(&song_id)
        .bind(&payload_json)
        .bind(now)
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
            "SELECT * FROM mutation_outbox WHERE dead_letter = 1 ORDER BY seq ASC",
        )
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
                "#,
            )
            .fetch_one(&self.pool)
            .await?;

        let last_error: Option<String> = sqlx::query_scalar(
            "SELECT last_error FROM mutation_outbox WHERE last_error IS NOT NULL ORDER BY seq DESC LIMIT 1",
        )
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
        let res = sqlx::query(
            "UPDATE mutation_outbox SET dead_letter = 0, attempts = 0, last_error = NULL, next_retry_at = 0 WHERE dead_letter = 1",
        )
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() as usize)
    }

    /// Replays due outbox mutations strictly in chronological order (`seq ASC`).
    /// Serialized by `drain_lock` so concurrent triggers never double-dispatch the same row.
    /// If a mutation fails or is in retry backoff for a given `song_id`, subsequent mutations for
    /// that same `song_id` are deferred so later edits never overtake earlier ones.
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
        // Only the first outstanding mutation for each song is eligible to wake the
        // scheduler. A later mutation can have a zero deadline but must wait its turn.
        let mut blocked_songs: HashSet<String> = HashSet::new();
        let mut schedule_retry = |deadline: i64| {
            let earliest = report.next_retry_at.get_or_insert(deadline);
            *earliest = (*earliest).min(deadline);
        };
        let total = rows.len();

        for (idx, row) in rows.into_iter().enumerate() {
            if stopped() {
                report.remaining += total - idx;
                break;
            }
            if blocked_songs.contains(&row.song_id) {
                report.remaining += 1;
                continue;
            }
            let now = now_unix();
            if row.next_retry_at > now {
                schedule_retry(row.next_retry_at);
                blocked_songs.insert(row.song_id.clone());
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
                    sqlx::query(
                        r#"
                        UPDATE mutation_outbox
                        SET dead_letter = 1, attempts = ?, last_error = ?, next_retry_at = 0
                        WHERE seq = ?
                        "#,
                    )
                    .bind(row.attempts.saturating_add(1).max(1))
                    .bind(format!("corrupt payload JSON: {err}"))
                    .bind(row.seq)
                    .execute(&self.pool)
                    .await?;
                    report.failed += 1;
                    continue;
                }
            };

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
                if preview.is_none() {
                    // Legacy permanent plays may await sync, but never block an edit or
                    // become eligible because a later Keep rewrote the track.
                    let can_wait: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1)
                         AND NOT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ?1
                             AND dead_letter = 0 AND kind != 'scrobble')",
                    )
                    .bind(song_id)
                    .fetch_one(&self.pool)
                    .await?;
                    if *submission && can_wait && now.saturating_sub(row.created_at) < 30 * 86_400 {
                        schedule_retry(now.saturating_add(CREDENTIAL_RETRY_SECS));
                        blocked_songs.insert(song_id.clone());
                        report.remaining += 1;
                        continue;
                    }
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
            let _sending = if matches!(mutation, OutboxMutation::Rate { .. }) {
                let sending = Sending::start(&self.sending, row.seq);
                if !self.is_waiting(row.seq).await? {
                    continue;
                }
                Some(sending)
            } else {
                None
            };
            let answer = self.dispatch(&row.idempotency_key, &mutation).await;
            if answer.is_err() && self.drop_replaced_rating(row.seq, &mutation).await? {
                schedule_retry(now_unix());
                report.remaining += 1;
                continue;
            }
            match answer {
                Ok(()) => {
                    sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
                        .bind(row.seq)
                        .execute(&self.pool)
                        .await?;
                    report.replayed += 1;
                }
                Err(DispatchError::AwaitingCredentials) => {
                    // No scrobble was sent. Keep its retry budget and defer later edits to this song.
                    let deadline = drain
                        .credentials_retry_at
                        .get_or_insert_with(|| now_unix().saturating_add(CREDENTIAL_RETRY_SECS));
                    schedule_retry(*deadline);
                    blocked_songs.insert(row.song_id.clone());
                    report.remaining += 1;
                }
                Err(DispatchError::Retryable {
                    err,
                    retry_after_secs,
                }) => {
                    let attempts = row.attempts.saturating_add(1).max(1);
                    if attempts >= MAX_OUTBOX_ATTEMPTS {
                        tracing::warn!(
                            seq = row.seq,
                            song_id = %row.song_id,
                            kind = %row.kind,
                            attempts,
                            "dead-lettering outbox mutation after max retry attempts: {err}"
                        );
                        sqlx::query(
                            r#"
                            UPDATE mutation_outbox
                            SET dead_letter = 1, attempts = ?, last_error = ?, next_retry_at = 0
                            WHERE seq = ?
                            "#,
                        )
                        .bind(attempts)
                        .bind(err.to_string())
                        .bind(row.seq)
                        .execute(&self.pool)
                        .await?;
                        report.failed += 1;
                        continue;
                    }
                    let shift = attempts.clamp(0, 6) as u32;
                    let exp_backoff = (5i64 * (1i64 << shift)).min(300);
                    let backoff_secs = retry_after_secs
                        .map(|s| s.clamp(1, MAX_RETRY_AFTER_SECS))
                        .unwrap_or(exp_backoff)
                        .max(exp_backoff);
                    let next_retry_at = now_unix().saturating_add(backoff_secs);
                    sqlx::query(
                        r#"
                        UPDATE mutation_outbox
                        SET attempts = ?, last_error = ?, next_retry_at = ?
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
                    blocked_songs.insert(row.song_id.clone());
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
                    sqlx::query(
                        r#"
                        UPDATE mutation_outbox
                        SET dead_letter = 1, attempts = ?, last_error = ?, next_retry_at = 0
                        WHERE seq = ?
                        "#,
                    )
                    .bind(row.attempts.saturating_add(1).max(1))
                    .bind(err.to_string())
                    .bind(row.seq)
                    .execute(&self.pool)
                    .await?;
                    report.failed += 1;
                }
            }
        }

        Ok(report)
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

    async fn dispatch(
        &self,
        idempotency_key: &str,
        mutation: &OutboxMutation,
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
                self.post_soulbeet(
                    "/api/curation/keep",
                    idempotency_key,
                    &json!({
                        "req": {
                            "song_id": song_id,
                            "discovery_track_id": discovery_track_id,
                            "target_folder_id": target_folder_id,
                        }
                    }),
                )
                .await
            }
            OutboxMutation::Star {
                song_id,
                starred,
                discovery_track_id,
            } => {
                if self.soulbeet_base_url.is_some() {
                    self.post_soulbeet(
                        "/api/curation/star",
                        idempotency_key,
                        &json!({
                            "req": {
                                "song_id": song_id,
                                "starred": starred,
                                "discovery_track_id": discovery_track_id,
                            }
                        }),
                    )
                    .await
                } else {
                    let creds = self
                        .navidrome
                        .read()
                        .await
                        .clone()
                        .ok_or_else(|| DispatchError::Retryable {
                            err: CoreError::NotConfigured("navidrome credentials"),
                            retry_after_secs: None,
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
                if self.soulbeet_base_url.is_some() {
                    self.post_soulbeet(
                        "/api/curation/rate",
                        idempotency_key,
                        &json!({
                            "req": {
                                "song_id": song_id,
                                "rating": rating,
                                "discovery_track_id": discovery_track_id,
                            }
                        }),
                    )
                    .await
                } else {
                    let creds = self
                        .navidrome
                        .read()
                        .await
                        .clone()
                        .ok_or_else(|| DispatchError::Retryable {
                            err: CoreError::NotConfigured("navidrome credentials"),
                            retry_after_secs: None,
                        })?;
                    SubsonicClient::with_session_auth(
                        self.subsonic_http.clone(),
                        creds,
                        self.soulbeet_auth.clone(),
                        self.soulbeet_base_url.as_deref(),
                    )
                    .set_rating(song_id, *rating)
                    .await
                    .map_err(classify_subsonic_error)
                }
            }
            OutboxMutation::Drop {
                song_id,
                discovery_track_id,
                confirm_delete,
            } => {
                self.post_soulbeet(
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
                .await
            }
        }
    }

    async fn post_soulbeet(
        &self,
        path: &str,
        idempotency_key: &str,
        body: &serde_json::Value,
    ) -> Result<(), DispatchError> {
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
        let resp = req.send().await.map_err(|e| DispatchError::Retryable {
            err: CoreError::from(e),
            retry_after_secs: None,
        })?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let status_code = status.as_u16();
        let header_retry_after = parse_retry_after_header(resp.headers());
        let text = resp.text().await.unwrap_or_default();
        Err(classify_http_failure(status_code, text, header_retry_after))
    }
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

/// Classifies Soulbeet HTTP error responses, including HTTP 409 `Failure` envelopes whose
/// `details.retry_advice` / `details.retry` dictates retryability.
fn classify_http_failure(
    status: u16,
    body: String,
    header_retry_after: Option<i64>,
) -> DispatchError {
    if status == 409 {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) {
            let advice = val
                .pointer("/details/retry_advice")
                .or_else(|| val.pointer("/details/retry"))
                .or_else(|| val.get("retry_advice"))
                .or_else(|| val.get("retry"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_ascii_lowercase());
            let retry_after_secs = val
                .pointer("/details/retry_after_seconds")
                .or_else(|| val.get("retry_after_seconds"))
                .and_then(|v| v.as_i64())
                .map(|s| s.clamp(1, MAX_RETRY_AFTER_SECS))
                .or(header_retry_after);

            if matches!(advice.as_deref(), Some("retryable" | "same_source_later")) {
                return DispatchError::Retryable {
                    err: CoreError::ServerHttp { status, body },
                    retry_after_secs,
                };
            }
        }
        return DispatchError::Permanent(CoreError::ServerHttp { status, body });
    }

    if matches!(status, 401 | 403 | 408 | 429) || status >= 500 {
        return DispatchError::Retryable {
            err: CoreError::ServerHttp { status, body },
            retry_after_secs: header_retry_after,
        };
    }

    DispatchError::Permanent(CoreError::ServerHttp { status, body })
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
        _ => DispatchError::Retryable {
            err,
            retry_after_secs: None,
        },
    }
}
