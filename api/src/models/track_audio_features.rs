use std::collections::HashMap;

use sqlx::{QueryBuilder, Sqlite, SqlitePool};

const SQLITE_BIND_CHUNK: usize = 500;

/// Persisted sonic analysis features and quantized `f16` embedding for a library audio file.
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct TrackAudioFeatureRow {
    pub file_key: String,
    pub song_id: String,
    pub file_size: i64,
    pub file_mtime: i64,
    pub analyzer_version: i64,
    pub bpm: Option<f64>,
    pub camelot_key: Option<String>,
    pub energy: Option<f64>,
    pub embedding_dim: i64,
    pub embedding_f16: Vec<u8>,
    pub error: Option<String>,
    pub analyzed_at: String,
}

impl TrackAudioFeatureRow {
    /// Returns every successfully analyzed row for `version` with a non-empty embedding blob.
    pub async fn list_valid_for_version(
        db: &SqlitePool,
        version: i64,
    ) -> Result<Vec<Self>, String> {
        sqlx::query_as::<_, Self>(
            "SELECT file_key, song_id, file_size, file_mtime, analyzer_version, \
                    bpm, camelot_key, energy, embedding_dim, embedding_f16, error, analyzed_at \
             FROM track_audio_features \
             WHERE analyzer_version = ? \
               AND error IS NULL \
               AND embedding_dim > 0 \
               AND length(embedding_f16) > 0 \
             ORDER BY file_key",
        )
        .bind(version)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
    }

    /// Inserts or updates a feature row by `file_key`.
    pub async fn upsert(db: &SqlitePool, row: &Self) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO track_audio_features \
                (file_key, song_id, file_size, file_mtime, analyzer_version, \
                 bpm, camelot_key, energy, embedding_dim, embedding_f16, error, analyzed_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(NULLIF(?, ''), datetime('now'))) \
             ON CONFLICT(file_key) DO UPDATE SET \
                song_id = excluded.song_id, \
                file_size = excluded.file_size, \
                file_mtime = excluded.file_mtime, \
                analyzer_version = excluded.analyzer_version, \
                bpm = excluded.bpm, \
                camelot_key = excluded.camelot_key, \
                energy = excluded.energy, \
                embedding_dim = excluded.embedding_dim, \
                embedding_f16 = excluded.embedding_f16, \
                error = excluded.error, \
                analyzed_at = datetime('now')",
        )
        .bind(&row.file_key)
        .bind(&row.song_id)
        .bind(row.file_size)
        .bind(row.file_mtime)
        .bind(row.analyzer_version)
        .bind(row.bpm)
        .bind(&row.camelot_key)
        .bind(row.energy)
        .bind(row.embedding_dim)
        .bind(&row.embedding_f16)
        .bind(&row.error)
        .bind(&row.analyzed_at)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Records a failed analysis attempt so corrupt/unreadable files are not retried until
    /// their size, mtime, or analyzer version changes (or an admin triggers Rescan).
    pub async fn mark_failed(
        db: &SqlitePool,
        file_key: &str,
        song_id: &str,
        file_size: i64,
        file_mtime: i64,
        analyzer_version: i64,
        error: &str,
    ) -> Result<(), String> {
        let row = Self {
            file_key: file_key.to_string(),
            song_id: song_id.to_string(),
            file_size,
            file_mtime,
            analyzer_version,
            bpm: None,
            camelot_key: None,
            energy: None,
            embedding_dim: 0,
            embedding_f16: Vec::new(),
            error: Some(error.to_string()),
            analyzed_at: String::new(),
        };
        Self::upsert(db, &row).await
    }

    /// Updates `song_id` for an unchanged `file_key` when Navidrome assigns a new song ID
    /// without the underlying file changing.
    pub async fn update_song_id_for_file_key(
        db: &SqlitePool,
        file_key: &str,
        song_id: &str,
    ) -> Result<(), String> {
        sqlx::query("UPDATE track_audio_features SET song_id = ? WHERE file_key = ?")
            .bind(song_id)
            .bind(file_key)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Moves an existing cached feature row from `old_file_key` to `new_file_key` (updating
    /// `file_mtime` and `analyzed_at`) when a track file moves on disk without changing audio
    /// bytes (such as Discovery promotion). Replaces any stale row already at `new_file_key`.
    pub async fn rekey_file_key(
        db: &SqlitePool,
        old_file_key: &str,
        new_file_key: &str,
        new_file_mtime: i64,
    ) -> Result<bool, String> {
        if old_file_key == new_file_key {
            return Ok(true);
        }
        let mut tx = db.begin().await.map_err(|e| e.to_string())?;
        sqlx::query("DELETE FROM track_audio_features WHERE file_key = ?")
            .bind(new_file_key)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        let updated = sqlx::query(
            "UPDATE track_audio_features \
             SET file_key = ?, file_mtime = ?, analyzed_at = datetime('now') \
             WHERE file_key = ?",
        )
        .bind(new_file_key)
        .bind(new_file_mtime)
        .bind(old_file_key)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        Ok(updated.rows_affected() > 0)
    }

    /// Fetches valid analyzed rows for `version` indexed by `song_id`.
    pub async fn get_valid_by_song_ids(
        db: &SqlitePool,
        song_ids: &[String],
        version: i64,
    ) -> Result<HashMap<String, Vec<Self>>, String> {
        if song_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut found: HashMap<String, Vec<Self>> = HashMap::new();
        for chunk in song_ids.chunks(SQLITE_BIND_CHUNK) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT file_key, song_id, file_size, file_mtime, analyzer_version, \
                        bpm, camelot_key, energy, embedding_dim, embedding_f16, error, analyzed_at \
                 FROM track_audio_features \
                 WHERE analyzer_version = ",
            );
            qb.push_bind(version);
            qb.push(
                " AND error IS NULL AND embedding_dim > 0 AND length(embedding_f16) > 0 \
                  AND song_id IN (",
            );
            let mut separated = qb.separated(", ");
            for id in chunk {
                separated.push_bind(id);
            }
            separated.push_unseparated(")");
            let rows = qb
                .build_query_as::<Self>()
                .fetch_all(db)
                .await
                .map_err(|e| e.to_string())?;
            for row in rows {
                found.entry(row.song_id.clone()).or_default().push(row);
            }
        }
        Ok(found)
    }

    /// Returns `(analyzed, failed)` row counts for `version`.
    pub async fn counts_for_version(db: &SqlitePool, version: i64) -> Result<(u64, u64), String> {
        let (analyzed, failed): (i64, i64) = sqlx::query_as(
            "SELECT \
                COALESCE(SUM(CASE WHEN error IS NULL AND embedding_dim > 0 AND length(embedding_f16) > 0 THEN 1 ELSE 0 END), 0), \
                COALESCE(SUM(CASE WHEN error IS NOT NULL THEN 1 ELSE 0 END), 0) \
             FROM track_audio_features \
             WHERE analyzer_version = ?",
        )
        .bind(version)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok((analyzed.max(0) as u64, failed.max(0) as u64))
    }

    /// Clears all cached audio features (used by admin Rescan).
    pub async fn clear_all(db: &SqlitePool) -> Result<u64, String> {
        sqlx::query("DELETE FROM track_audio_features")
            .execute(db)
            .await
            .map(|r| r.rows_affected())
            .map_err(|e| e.to_string())
    }

    /// Deletes cached rows matching any of `song_ids`.
    pub async fn delete_by_song_ids(db: &SqlitePool, song_ids: &[String]) -> Result<u64, String> {
        if song_ids.is_empty() {
            return Ok(0);
        }
        let mut deleted = 0u64;
        for chunk in song_ids.chunks(SQLITE_BIND_CHUNK) {
            let mut qb =
                QueryBuilder::<Sqlite>::new("DELETE FROM track_audio_features WHERE song_id IN (");
            let mut separated = qb.separated(", ");
            for id in chunk {
                separated.push_bind(id);
            }
            separated.push_unseparated(")");
            let res = qb
                .build()
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
            deleted += res.rows_affected();
        }
        Ok(deleted)
    }

    /// Returns all `(file_key, song_id)` pairs currently stored in `track_audio_features`
    /// (without loading embedding blobs), used for pruning stale rows on full catalog scans.
    pub async fn list_all_keys_and_song_ids(
        db: &SqlitePool,
    ) -> Result<Vec<(String, String)>, String> {
        sqlx::query_as::<_, (String, String)>(
            "SELECT file_key, song_id FROM track_audio_features",
        )
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
    }

    /// Deletes cached rows matching any of `file_keys`.
    pub async fn delete_by_file_keys(
        db: &SqlitePool,
        file_keys: &[String],
    ) -> Result<u64, String> {
        if file_keys.is_empty() {
            return Ok(0);
        }
        let mut deleted = 0u64;
        for chunk in file_keys.chunks(SQLITE_BIND_CHUNK) {
            let mut qb =
                QueryBuilder::<Sqlite>::new("DELETE FROM track_audio_features WHERE file_key IN (");
            let mut separated = qb.separated(", ");
            for key in chunk {
                separated.push_bind(key);
            }
            separated.push_unseparated(")");
            let res = qb
                .build()
                .execute(db)
                .await
                .map_err(|e| e.to_string())?;
            deleted += res.rows_affected();
        }
        Ok(deleted)
    }

    /// Fetches cached rows indexed by `file_key` for all requested `file_keys`.
    pub async fn get_by_file_keys(
        db: &SqlitePool,
        file_keys: &[String],
    ) -> Result<HashMap<String, Self>, String> {
        if file_keys.is_empty() {
            return Ok(HashMap::new());
        }
        let mut found = HashMap::with_capacity(file_keys.len());
        for chunk in file_keys.chunks(SQLITE_BIND_CHUNK) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT file_key, song_id, file_size, file_mtime, analyzer_version, \
                        bpm, camelot_key, energy, embedding_dim, embedding_f16, error, analyzed_at \
                 FROM track_audio_features WHERE file_key IN (",
            );
            let mut separated = qb.separated(", ");
            for key in chunk {
                separated.push_bind(key);
            }
            separated.push_unseparated(")");
            let rows = qb
                .build_query_as::<Self>()
                .fetch_all(db)
                .await
                .map_err(|e| e.to_string())?;
            for row in rows {
                found.insert(row.file_key.clone(), row);
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_db;
    use soulbeet::sonic::encode_f16_le;

    fn sample_row(file_key: &str, song_id: &str, version: i64) -> TrackAudioFeatureRow {
        let blob = encode_f16_le(&[0.6, 0.8, 0.0]);
        TrackAudioFeatureRow {
            file_key: file_key.into(),
            song_id: song_id.into(),
            file_size: 12_345,
            file_mtime: 1_700_000_000,
            analyzer_version: version,
            bpm: Some(124.5),
            camelot_key: Some("8A".into()),
            energy: Some(0.72),
            embedding_dim: 3,
            embedding_f16: blob,
            error: None,
            analyzed_at: String::new(),
        }
    }

    #[tokio::test]
    async fn upsert_query_counts_fail_delete_and_clear_work() {
        let db = test_db::migrated().await;

        let r1 = sample_row("fk-1", "s-1", 1);
        let r2 = sample_row("fk-2", "s-2", 1);
        let r_old = sample_row("fk-old", "s-old", 0);

        TrackAudioFeatureRow::upsert(&db, &r1).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &r2).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &r_old).await.unwrap();
        TrackAudioFeatureRow::mark_failed(&db, "fk-bad", "s-bad", 99, 1_700_000_001, 1, "decode error")
            .await
            .unwrap();

        assert_eq!(TrackAudioFeatureRow::counts_for_version(&db, 1).await.unwrap(), (2, 1));

        let valid = TrackAudioFeatureRow::list_valid_for_version(&db, 1).await.unwrap();
        assert_eq!(valid.len(), 2);
        assert_eq!(valid[0].file_key, "fk-1");
        assert_eq!(valid[1].file_key, "fk-2");

        let by_keys = TrackAudioFeatureRow::get_by_file_keys(
            &db,
            &["fk-1".into(), "fk-bad".into(), "fk-missing".into()],
        )
        .await
        .unwrap();
        assert_eq!(by_keys.len(), 2);
        assert_eq!(by_keys["fk-bad"].error.as_deref(), Some("decode error"));
        assert_eq!(by_keys["fk-1"].camelot_key.as_deref(), Some("8A"));

        // Overwrite failed row with a successful analysis.
        let fixed = sample_row("fk-bad", "s-bad", 1);
        TrackAudioFeatureRow::upsert(&db, &fixed).await.unwrap();
        assert_eq!(TrackAudioFeatureRow::counts_for_version(&db, 1).await.unwrap(), (3, 0));

        // Update song_id in place without re-analyzing.
        TrackAudioFeatureRow::update_song_id_for_file_key(&db, "fk-1", "s-1-renamed")
            .await
            .unwrap();
        let renamed = TrackAudioFeatureRow::get_by_file_keys(&db, &["fk-1".into()])
            .await
            .unwrap();
        assert_eq!(renamed["fk-1"].song_id, "s-1-renamed");

        // Re-key file_key in place and query valid rows by song_id.
        assert!(
            TrackAudioFeatureRow::rekey_file_key(&db, "fk-1", "fk-1-moved", 1_700_000_999)
                .await
                .unwrap()
        );
        let moved = TrackAudioFeatureRow::get_by_file_keys(
            &db,
            &["fk-1".into(), "fk-1-moved".into()],
        )
        .await
        .unwrap();
        assert!(!moved.contains_key("fk-1"));
        assert_eq!(moved["fk-1-moved"].song_id, "s-1-renamed");
        assert_eq!(moved["fk-1-moved"].file_mtime, 1_700_000_999);

        let by_song = TrackAudioFeatureRow::get_valid_by_song_ids(
            &db,
            &["s-1-renamed".into(), "s-old".into()],
            1,
        )
        .await
        .unwrap();
        assert_eq!(by_song.len(), 1);
        assert_eq!(by_song["s-1-renamed"][0].file_key, "fk-1-moved");

        // Delete by song_id.
        let removed = TrackAudioFeatureRow::delete_by_song_ids(&db, &["s-2".into()])
            .await
            .unwrap();
        assert_eq!(removed, 1);
        assert_eq!(TrackAudioFeatureRow::counts_for_version(&db, 1).await.unwrap(), (2, 0));

        // Clear all.
        let cleared = TrackAudioFeatureRow::clear_all(&db).await.unwrap();
        assert_eq!(cleared, 3);
        assert_eq!(TrackAudioFeatureRow::counts_for_version(&db, 1).await.unwrap(), (0, 0));
    }
}
