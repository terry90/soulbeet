#[cfg(feature = "server")]
use shared::download::{ArchivalUpgradeJob, ArchivalUpgradeStatus};
#[cfg(feature = "server")]
use sqlx::SqlitePool;

#[cfg(feature = "server")]
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FastAcquisitionRow {
    pub id: String,
    pub user_id: String,
    pub folder_id: String,
    pub navidrome_song_id: Option<String>,
    pub discovery_track_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub recording_mbid: Option<String>,
    pub backend_id: String,
    pub codec: String,
    pub is_lossy: i64,
    pub duration_s: Option<i64>,
    pub imported_as_is: i64,
    pub created_at: String,
}

#[cfg(feature = "server")]
pub struct NewFastAcquisition<'a> {
    pub user_id: &'a str,
    pub folder_id: &'a str,
    pub navidrome_song_id: Option<&'a str>,
    pub discovery_track_id: Option<&'a str>,
    pub artist: &'a str,
    pub title: &'a str,
    pub album: Option<&'a str>,
    pub recording_mbid: Option<&'a str>,
    pub backend_id: &'a str,
    pub codec: &'a str,
    pub is_lossy: bool,
    pub duration_s: Option<u32>,
    pub imported_as_is: bool,
}

#[cfg(feature = "server")]
impl FastAcquisitionRow {
    pub async fn insert_in(
        db: &SqlitePool,
        item: NewFastAcquisition<'_>,
    ) -> Result<Self, String> {
        if let Some(song_id) = item
            .navidrome_song_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(existing) = sqlx::query_as::<_, Self>(
                "SELECT * FROM fast_acquisitions \
                 WHERE user_id = ? AND navidrome_song_id = ? \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            )
            .bind(item.user_id)
            .bind(song_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
            {
                let next_mbid = item
                    .recording_mbid
                    .filter(|s| !s.trim().is_empty())
                    .or(existing.recording_mbid.as_deref());
                let next_album = item
                    .album
                    .filter(|s| !s.trim().is_empty())
                    .or(existing.album.as_deref());
                let next_dt = item
                    .discovery_track_id
                    .filter(|s| !s.trim().is_empty())
                    .or(existing.discovery_track_id.as_deref());
                let next_duration = item
                    .duration_s
                    .map(i64::from)
                    .or(existing.duration_s);
                let next_codec = if item.codec.trim().is_empty()
                    || item.codec.eq_ignore_ascii_case("unknown")
                {
                    existing.codec.as_str()
                } else {
                    item.codec
                };
                let next_is_lossy = if shared::download::is_lossless_format(next_codec) {
                    0_i64
                } else if shared::download::is_lossy_format(next_codec) || item.is_lossy {
                    1_i64
                } else {
                    existing.is_lossy
                };
                // A fresh autotagged import with a verified recording MBID clears an earlier
                // as-is flag on the same Navidrome PID (e.g., deleted and re-acquired cleanly).
                let next_imported_as_is = if item.imported_as_is {
                    1_i64
                } else if item
                    .recording_mbid
                    .is_some_and(|m| !m.trim().is_empty())
                {
                    0_i64
                } else {
                    existing.imported_as_is
                };
                sqlx::query(
                    "UPDATE fast_acquisitions \
                     SET folder_id = ?, discovery_track_id = ?, album = ?, recording_mbid = ?, \
                         backend_id = ?, codec = ?, is_lossy = ?, duration_s = ?, \
                         imported_as_is = ?, created_at = datetime('now') \
                     WHERE id = ?",
                )
                .bind(item.folder_id)
                .bind(next_dt)
                .bind(next_album)
                .bind(next_mbid)
                .bind(if item.backend_id.trim().is_empty() {
                    existing.backend_id.as_str()
                } else {
                    item.backend_id
                })
                .bind(next_codec)
                .bind(next_is_lossy)
                .bind(next_duration)
                .bind(next_imported_as_is)
                .bind(&existing.id)
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;

                return sqlx::query_as::<_, Self>("SELECT * FROM fast_acquisitions WHERE id = ?")
                    .bind(&existing.id)
                    .fetch_one(db)
                    .await
                    .map_err(|e| e.to_string());
            }
        }

        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO fast_acquisitions \
             (id, user_id, folder_id, navidrome_song_id, discovery_track_id, artist, title, album, \
              recording_mbid, backend_id, codec, is_lossy, duration_s, imported_as_is) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(item.user_id)
        .bind(item.folder_id)
        .bind(item.navidrome_song_id)
        .bind(item.discovery_track_id)
        .bind(item.artist)
        .bind(item.title)
        .bind(item.album)
        .bind(item.recording_mbid)
        .bind(item.backend_id)
        .bind(item.codec)
        .bind(if item.is_lossy { 1_i64 } else { 0_i64 })
        .bind(item.duration_s.map(i64::from))
        .bind(if item.imported_as_is { 1_i64 } else { 0_i64 })
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;

        sqlx::query_as::<_, Self>("SELECT * FROM fast_acquisitions WHERE id = ?")
            .bind(&id)
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn find_matching_in(
        db: &SqlitePool,
        user_id: &str,
        navidrome_song_id: Option<&str>,
        discovery_track_id: Option<&str>,
        artist: &str,
        title: &str,
    ) -> Result<Option<Self>, String> {
        if let Some(song_id) = navidrome_song_id.filter(|s| !s.is_empty()) {
            if let Some(row) = sqlx::query_as::<_, Self>(
                "SELECT * FROM fast_acquisitions \
                 WHERE user_id = ? AND navidrome_song_id = ? \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            )
            .bind(user_id)
            .bind(song_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
            {
                return Ok(Some(row));
            }
        }

        if let Some(track_id) = discovery_track_id.filter(|s| !s.is_empty()) {
            if let Some(row) = sqlx::query_as::<_, Self>(
                "SELECT * FROM fast_acquisitions \
                 WHERE user_id = ? AND discovery_track_id = ? \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            )
            .bind(user_id)
            .bind(track_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
            {
                return Ok(Some(row));
            }
        }

        sqlx::query_as::<_, Self>(
            "SELECT * FROM fast_acquisitions \
             WHERE user_id = ? AND lower(artist) = lower(?) AND lower(title) = lower(?) \
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
        )
        .bind(user_id)
        .bind(artist)
        .bind(title)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
    }

    /// Marks matching `fast_acquisitions` rows as upgraded to a lossless codec so future
    /// keep/star evaluations see the track is already lossless.
    pub async fn mark_upgraded_in(
        db: &SqlitePool,
        user_id: &str,
        navidrome_song_id: Option<&str>,
        artist: &str,
        title: &str,
        new_codec: &str,
        new_song_id: Option<&str>,
    ) -> Result<u64, String> {
        let mut affected = 0_u64;
        if let Some(song_id) = navidrome_song_id.filter(|s| !s.is_empty()) {
            let res = sqlx::query(
                "UPDATE fast_acquisitions \
                 SET codec = ?, is_lossy = 0, navidrome_song_id = COALESCE(?, navidrome_song_id) \
                 WHERE user_id = ? AND navidrome_song_id = ?",
            )
            .bind(new_codec)
            .bind(new_song_id)
            .bind(user_id)
            .bind(song_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
            affected += res.rows_affected();
        }
        let res = sqlx::query(
            "UPDATE fast_acquisitions \
             SET codec = ?, is_lossy = 0, navidrome_song_id = COALESCE(?, navidrome_song_id) \
             WHERE user_id = ? AND lower(artist) = lower(?) AND lower(title) = lower(?)",
        )
        .bind(new_codec)
        .bind(new_song_id)
        .bind(user_id)
        .bind(artist)
        .bind(title)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        affected += res.rows_affected();
        Ok(affected)
    }
}

#[cfg(feature = "server")]
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ArchivalUpgradeRow {
    pub id: String,
    pub user_id: String,
    pub folder_id: String,
    pub navidrome_song_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub recording_mbid: Option<String>,
    pub original_codec: String,
    pub original_backend: String,
    pub original_duration_s: Option<i64>,
    pub trigger_reason: String,
    pub status: String,
    pub job_id: Option<String>,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[cfg(feature = "server")]
impl From<ArchivalUpgradeRow> for ArchivalUpgradeJob {
    fn from(row: ArchivalUpgradeRow) -> Self {
        Self {
            id: row.id,
            user_id: row.user_id,
            folder_id: row.folder_id,
            navidrome_song_id: row.navidrome_song_id,
            artist: row.artist,
            title: row.title,
            album: row.album,
            recording_mbid: row.recording_mbid,
            original_codec: row.original_codec,
            original_backend: row.original_backend,
            original_duration_s: row
                .original_duration_s
                .and_then(|s| u32::try_from(s).ok())
                .filter(|&s| s > 0),
            trigger_reason: row.trigger_reason,
            status: ArchivalUpgradeStatus::parse(&row.status),
            job_id: row.job_id,
            attempts: row.attempts.max(0) as u32,
            last_error: row.last_error,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[cfg(feature = "server")]
pub struct NewArchivalUpgrade<'a> {
    pub user_id: &'a str,
    pub folder_id: &'a str,
    pub navidrome_song_id: Option<&'a str>,
    pub artist: &'a str,
    pub title: &'a str,
    pub album: Option<&'a str>,
    pub recording_mbid: Option<&'a str>,
    pub original_codec: &'a str,
    pub original_backend: &'a str,
    pub original_duration_s: Option<u32>,
    pub trigger_reason: &'a str,
}

#[cfg(feature = "server")]
impl ArchivalUpgradeRow {
    pub async fn find_active_or_completed_in(
        db: &SqlitePool,
        user_id: &str,
        navidrome_song_id: Option<&str>,
        artist: &str,
        title: &str,
    ) -> Result<Option<Self>, String> {
        if let Some(song_id) = navidrome_song_id.filter(|s| !s.is_empty()) {
            // An active job for the same song_id always blocks. A historical completed job only
            // blocks when no fresher lossy acquisition has replaced that song_id since completion
            // (e.g., user deleted the FLAC and re-acquired a lossy copy under the same Navidrome PID).
            if let Some(row) = sqlx::query_as::<_, Self>(
                "SELECT * FROM archival_upgrade_jobs \
                 WHERE user_id = ? AND navidrome_song_id = ? \
                   AND (status IN ('queued', 'searching', 'downloading') \
                        OR (status = 'completed' AND NOT EXISTS ( \
                            SELECT 1 FROM fast_acquisitions f \
                            WHERE f.user_id = archival_upgrade_jobs.user_id \
                              AND f.navidrome_song_id = archival_upgrade_jobs.navidrome_song_id \
                              AND f.is_lossy = 1 \
                              AND f.created_at > archival_upgrade_jobs.updated_at \
                        ))) \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            )
            .bind(user_id)
            .bind(song_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?
            {
                return Ok(Some(row));
            }
            // When a distinct navidrome_song_id is supplied (e.g., track deleted and re-acquired),
            // still dedupe active in-flight rows by artist+title (matching the active unique index),
            // plus historical completed rows that had no navidrome_song_id recorded, without letting
            // a completed upgrade for a different deleted song ID block a fresh acquisition.
            return sqlx::query_as::<_, Self>(
                "SELECT * FROM archival_upgrade_jobs \
                 WHERE user_id = ? AND lower(artist) = lower(?) AND lower(title) = lower(?) \
                   AND (status IN ('queued', 'searching', 'downloading') \
                        OR (status = 'completed' AND (navidrome_song_id IS NULL OR navidrome_song_id = ''))) \
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            )
            .bind(user_id)
            .bind(artist)
            .bind(title)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string());
        }

        sqlx::query_as::<_, Self>(
            "SELECT * FROM archival_upgrade_jobs \
             WHERE user_id = ? AND lower(artist) = lower(?) AND lower(title) = lower(?) \
               AND status IN ('queued', 'searching', 'downloading', 'completed') \
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
        )
        .bind(user_id)
        .bind(artist)
        .bind(title)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
    }

    pub async fn insert_in(
        db: &SqlitePool,
        item: NewArchivalUpgrade<'_>,
    ) -> Result<Self, String> {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO archival_upgrade_jobs \
             (id, user_id, folder_id, navidrome_song_id, artist, title, album, recording_mbid, \
              original_codec, original_backend, original_duration_s, trigger_reason, status) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued')",
        )
        .bind(&id)
        .bind(item.user_id)
        .bind(item.folder_id)
        .bind(item.navidrome_song_id)
        .bind(item.artist)
        .bind(item.title)
        .bind(item.album)
        .bind(item.recording_mbid)
        .bind(item.original_codec)
        .bind(item.original_backend)
        .bind(item.original_duration_s.map(i64::from))
        .bind(item.trigger_reason)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;

        sqlx::query_as::<_, Self>("SELECT * FROM archival_upgrade_jobs WHERE id = ?")
            .bind(&id)
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn list_for_user_in(
        db: &SqlitePool,
        user_id: &str,
        limit: i64,
    ) -> Result<Vec<Self>, String> {
        sqlx::query_as::<_, Self>(
            "SELECT * FROM archival_upgrade_jobs \
             WHERE user_id = ? ORDER BY created_at DESC, rowid DESC LIMIT ?",
        )
        .bind(user_id)
        .bind(limit)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
    }

    pub async fn next_queued_in(
        db: &SqlitePool,
        max_attempts: i64,
    ) -> Result<Option<Self>, String> {
        // Explicit keep/star/promote/manual upgrades jump ahead of bulk auto_upgrade jobs.
        sqlx::query_as::<_, Self>(
            "SELECT * FROM archival_upgrade_jobs \
             WHERE status = 'queued' AND attempts < ? \
             ORDER BY CASE WHEN trigger_reason = 'auto_upgrade' THEN 1 ELSE 0 END ASC, \
                      updated_at ASC, created_at ASC, rowid ASC LIMIT 1",
        )
        .bind(max_attempts)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
    }

    pub async fn count_downloading_in(db: &SqlitePool) -> Result<i64, String> {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM archival_upgrade_jobs WHERE status = 'downloading'",
        )
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
    }

    pub async fn is_archival_job_in(db: &SqlitePool, job_id: &str) -> Result<bool, String> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM archival_upgrade_jobs WHERE job_id = ? LIMIT 1",
        )
        .bind(job_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(found.is_some())
    }

    pub async fn list_downloading_in(db: &SqlitePool) -> Result<Vec<Self>, String> {
        sqlx::query_as::<_, Self>(
            "SELECT * FROM archival_upgrade_jobs \
             WHERE status = 'downloading' \
             ORDER BY updated_at ASC, created_at ASC, rowid ASC",
        )
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
    }

    /// Resets any rows left in `'searching'` by a previous process crash/restart back to `'queued'`.
    pub async fn reset_stale_searching_in(db: &SqlitePool) -> Result<u64, String> {
        let result = sqlx::query(
            "UPDATE archival_upgrade_jobs \
             SET status = 'queued', updated_at = datetime('now') \
             WHERE status = 'searching'",
        )
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(result.rows_affected())
    }

    pub async fn mark_status_in(
        db: &SqlitePool,
        id: &str,
        status: ArchivalUpgradeStatus,
        job_id: Option<&str>,
        attempts_delta: i64,
        last_error: Option<&str>,
    ) -> Result<(), String> {
        sqlx::query(
            "UPDATE archival_upgrade_jobs \
             SET status = ?, \
                 job_id = COALESCE(?, job_id), \
                 attempts = attempts + ?, \
                 last_error = ?, \
                 updated_at = datetime('now') \
             WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(job_id)
        .bind(attempts_delta)
        .bind(last_error)
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn get_by_id_in(db: &SqlitePool, id: &str) -> Result<Option<Self>, String> {
        sqlx::query_as::<_, Self>("SELECT * FROM archival_upgrade_jobs WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())
    }
}
