use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::Utc;
use serde_json::json;
use sha2::{Digest, Sha256};
use shared::client::{DiscoveryPlayOutcome, DiscoveryPlayRequest};
use sqlx::SqliteConnection;

use crate::db::now_unix;
use crate::error::CoreResult;
use crate::history::read_history;
use crate::outbox::parse_retry_after_header;
use crate::{DiscoveryHistory, DiscoveryPlay, SoulbeetAuth, SoulbeetCore};

const BATCH_SIZE: i64 = 8;
const MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const CLOCK_SKEW_MS: i64 = 5 * 60 * 1000;

pub(crate) async fn map_owner(
    conn: &mut SqliteConnection,
    server: &str,
    auth: &SoulbeetAuth,
) -> CoreResult<String> {
    if let Some(policy) = read_history(conn, auth)
        .await?
        .filter(|p| p.server == server)
    {
        return Ok(policy.session_id);
    }
    // Older servers have a pending map but no history policy or account session ID.
    let (name, value) = auth.header_name_and_value();
    let digest = Sha256::new()
        .chain_update(server)
        .chain_update([0])
        .chain_update(name)
        .chain_update(value)
        .finalize();
    Ok(format!("{digest:x}"))
}

pub(crate) async fn classify_song(
    conn: &mut SqliteConnection,
    song_id: &str,
    server: Option<&str>,
    auth: Option<&SoulbeetAuth>,
) -> CoreResult<Option<bool>> {
    if crate::db::is_song_pending_discovery_exec(&mut *conn, song_id).await? {
        return Ok(Some(true));
    }
    let Some(server) = server else {
        return Ok(Some(false));
    };
    let Some(auth) = auth else {
        return Ok(None);
    };
    // Navidrome can synthesize ordinary-looking paths for previews.
    let library: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1)
            AND (EXISTS(SELECT 1 FROM unchecked_discovery_tracks WHERE song_id = ?1 AND verified_owner = ?2)
              OR (EXISTS(SELECT 1 FROM sync_cursor WHERE key = 'discovery_map' AND value = ?2)
                  AND NOT EXISTS(SELECT 1 FROM unchecked_discovery_tracks WHERE song_id = ?1)))",
    )
    .bind(song_id)
    .bind(map_owner(conn, server, auth).await?)
    .fetch_one(conn)
    .await?;
    Ok(library.then_some(false))
}

#[derive(sqlx::FromRow)]
struct QueuedPlay {
    seq: i64,
    #[sqlx(flatten)]
    play: DiscoveryPlay,
    attempts: i64,
    next_retry_at: i64,
}

impl DiscoveryPlay {
    fn permitted(&self, policy: &DiscoveryHistory) -> bool {
        let now = Utc::now().timestamp_millis();
        policy.enabled
            && self.generation == policy.generation
            && self.expected_user_id == policy.user_id
            && self.expected_server == policy.server
            && self.expected_session_id == policy.session_id
            && (now - MAX_AGE_MS..=now + CLOCK_SKEW_MS).contains(&self.started_at_ms)
    }
}

pub(crate) async fn purge_discovery_plays(
    conn: &mut SqliteConnection,
    generation: Option<i64>,
) -> CoreResult<()> {
    sqlx::query("DELETE FROM pending_discovery_plays WHERE ? IS NULL OR generation != ?")
        .bind(generation)
        .bind(generation)
        .execute(&mut *conn)
        .await?;
    // Keep the occurrence and listening time, but never restore consent after sign-out.
    sqlx::query(
        "UPDATE playback_session SET active_play_json = json_set(active_play_json, '$.generation', NULL)
         WHERE CASE WHEN json_valid(active_play_json)
               THEN json_extract(active_play_json, '$.generation') IS NOT NULL
                 AND json_extract(active_play_json, '$.generation') IS NOT ? END",
    )
    .bind(generation)
    .execute(conn)
    .await?;
    Ok(())
}

impl SoulbeetCore {
    /// Ask Soulbeet only for an unresolved song and never infer ownership from a fake path.
    pub async fn classify_discovery(&self, track_id: &str) -> CoreResult<Option<bool>> {
        let local = self.outbox.preview_status(track_id).await?;
        if local.is_some() || self.is_offline_only() {
            return Ok(local);
        }
        let Some(policy) = self.discovery_history().await? else {
            return Ok(None);
        };
        let Some(auth) = self.soulbeet_auth.read().await.clone() else {
            return Ok(None);
        };
        if self.discovery_history_sync().as_ref() != Some(&policy) {
            return Ok(None);
        }
        let (name, value) = auth.header_name_and_value();
        let response = self
            .sync
            .http
            .get(format!(
                "{}/api/client/discovery-classification",
                policy.server
            ))
            .query(&[
                ("song_id", track_id),
                ("expected_user_id", policy.user_id.as_str()),
            ])
            .header(name, value)
            .timeout(Duration::from_secs(10))
            .send()
            .await?;
        if matches!(response.status().as_u16(), 401 | 403) {
            self.reject_discovery_auth(&policy, Some(&auth)).await?;
        }
        if !response.status().is_success() {
            return Ok(None);
        }
        let result = response.json::<Option<bool>>().await?;
        let current = self.soulbeet_auth.read().await;
        if current.as_ref() != Some(&auth)
            || self.discovery_history_sync().as_ref() != Some(&policy)
        {
            return Ok(None);
        }
        if result == Some(false) {
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            if crate::db::is_song_pending_discovery_exec(&mut *tx, track_id).await? {
                return Ok(Some(true));
            }
            let verified = sqlx::query(
                "INSERT INTO unchecked_discovery_tracks (song_id, verified_owner)
                 SELECT id, ? FROM tracks WHERE id = ?
                 ON CONFLICT(song_id) DO UPDATE SET verified_owner = excluded.verified_owner",
            )
            .bind(&policy.session_id)
            .bind(track_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            if verified.rows_affected() == 0 {
                return Ok(None);
            }
        }
        Ok(result)
    }

    /// Queue the original occurrence even if Keep or Drop has changed the local track.
    pub async fn enqueue_discovery_play(&self, play: DiscoveryPlay) -> CoreResult<bool> {
        if self.config.soulbeet_base_url.as_ref() != Some(&play.expected_server)
            || play.play_id.is_empty()
            || play.song_id.is_empty()
        {
            return Ok(false);
        }
        let auth = self.soulbeet_auth.read().await;
        let Some(auth) = auth.as_ref() else {
            return Ok(false);
        };
        let Some(policy) = self.discovery_history_sync().filter(|p| play.permitted(p)) else {
            return Ok(false);
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if read_history(&mut tx, auth).await?.as_ref() != Some(&policy) {
            return Ok(false);
        }
        let inserted = sqlx::query(
            "INSERT INTO pending_discovery_plays
                (expected_server, expected_user_id, expected_session_id, play_id,
                 song_id, discovery_track_id, started_at_ms, generation)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(expected_server, expected_user_id, expected_session_id, play_id) DO NOTHING",
        )
        .bind(play.expected_server)
        .bind(play.expected_user_id)
        .bind(play.expected_session_id)
        .bind(play.play_id)
        .bind(play.song_id)
        .bind(play.discovery_track_id)
        .bind(play.started_at_ms)
        .bind(play.generation)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(inserted.rows_affected() == 1)
    }

    /// Replay one batch independently of edits. Returns the next wake-up in Unix seconds.
    pub async fn drain_discovery_plays(&self) -> CoreResult<Option<i64>> {
        self.drain_discovery_plays_cancellable(&AtomicBool::new(false))
            .await
    }

    pub(crate) async fn drain_discovery_plays_cancellable(
        &self,
        cancelled: &AtomicBool,
    ) -> CoreResult<Option<i64>> {
        let stopped = || cancelled.load(Ordering::SeqCst) || self.is_offline_only();
        let _guard = self.discovery_play_lock.lock().await;
        if stopped() {
            return Ok(None);
        }
        let Some(policy) = self
            .discovery_history()
            .await?
            .filter(|policy| policy.enabled)
        else {
            return Ok(None);
        };
        let rows = sqlx::query_as::<_, QueuedPlay>(
            "SELECT * FROM pending_discovery_plays
             WHERE expected_server = ? AND expected_user_id = ? AND expected_session_id = ?
             ORDER BY next_retry_at, seq LIMIT ?",
        )
        .bind(&policy.server)
        .bind(&policy.user_id)
        .bind(&policy.session_id)
        .bind(BATCH_SIZE)
        .fetch_all(&self.pool)
        .await?;
        let Some(first) = rows.first() else {
            return Ok(None);
        };
        let now = now_unix();
        if first.next_retry_at > now {
            return Ok(Some(first.next_retry_at));
        }

        // Reconfirm consent once per due batch before disclosing any song IDs.
        let confirmed = if rows
            .iter()
            .any(|row| row.next_retry_at <= now && row.play.permitted(&policy))
        {
            match self.refresh_discovery_history().await {
                Ok(Some(fresh)) if fresh == policy => true,
                Ok(_) => return Ok(None),
                Err(_) => false,
            }
        } else {
            false
        };
        for row in rows {
            if stopped() || row.next_retry_at > now {
                break;
            }
            let retry = if !row.play.permitted(&policy) {
                None
            } else if confirmed {
                self.send_discovery_play(row.play, &policy).await?
            } else {
                Some(0)
            };
            if let Some(min_delay) = retry {
                let backoff = (10_i64 << row.attempts.clamp(0, 9)).min(3600);
                sqlx::query(
                    "UPDATE pending_discovery_plays SET attempts = attempts + 1,
                     next_retry_at = ? WHERE seq = ?",
                )
                .bind(now_unix() + min_delay.max(backoff))
                .bind(row.seq)
                .execute(&self.pool)
                .await?;
            } else {
                sqlx::query("DELETE FROM pending_discovery_plays WHERE seq = ?")
                    .bind(row.seq)
                    .execute(&self.pool)
                    .await?;
            }
        }
        let next = sqlx::query_scalar(
            "SELECT MIN(next_retry_at) FROM pending_discovery_plays
             WHERE expected_server = ? AND expected_user_id = ? AND expected_session_id = ?",
        )
        .bind(policy.server)
        .bind(policy.user_id)
        .bind(policy.session_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(next)
    }

    // Only transport failures and explicit pre-dispatch retries remain pending.
    async fn send_discovery_play(
        &self,
        play: DiscoveryPlay,
        policy: &DiscoveryHistory,
    ) -> CoreResult<Option<i64>> {
        let (request, auth) = {
            let auth = self.soulbeet_auth.read().await;
            let Some(auth) = auth.as_ref() else {
                return Ok(None);
            };
            let mut conn = self.pool.acquire().await?;
            if self.discovery_history_sync().as_ref() != Some(policy)
                || read_history(&mut conn, auth).await?.as_ref() != Some(policy)
            {
                return Ok(None);
            }
            if self.is_offline_only() {
                return Ok(Some(0));
            }
            let payload = DiscoveryPlayRequest {
                play_id: play.play_id,
                song_id: play.song_id,
                discovery_track_id: play.discovery_track_id,
                started_at_ms: play.started_at_ms,
                generation: play.generation,
                expected_user_id: play.expected_user_id,
            };
            let (name, value) = auth.header_name_and_value();
            let request = self
                .sync
                .http
                .post(format!("{}/api/client/discovery-play", policy.server))
                .header(name, value)
                .timeout(Duration::from_secs(30))
                .json(&json!({ "req": payload }));
            (request, auth.clone())
        };
        let Ok(response) = request.send().await else {
            return Ok(Some(0));
        };
        match response.status().as_u16() {
            401 | 403 => {
                let retry = self.reject_discovery_auth(policy, Some(&auth)).await?;
                Ok(retry.then_some(0))
            }
            408 | 429 | 500..=599 => Ok(Some(
                parse_retry_after_header(response.headers()).unwrap_or(0),
            )),
            200..=299 => match response.json::<DiscoveryPlayOutcome>().await {
                Ok(DiscoveryPlayOutcome::Retry) => Ok(Some(0)),
                Ok(DiscoveryPlayOutcome::Revoked) => {
                    self.reject_discovery_auth(policy, None).await?;
                    Ok(None)
                }
                Err(err) if err.is_timeout() || err.is_body() => Ok(Some(0)),
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }
}
