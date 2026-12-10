use std::collections::HashMap;

use sqlx::{QueryBuilder, Sqlite, SqlitePool};

const SQLITE_BIND_CHUNK: usize = 500;

const SELECT_COLUMNS: &str = "file_key, song_id, file_size, file_mtime, analyzer_version, \
    bpm, camelot_key, energy, embedding_dim, embedding_f16, \
    embedding_norm, discogs_tags_json, moodtheme_tags_json, \
    p_instrumental, p_danceable, p_acoustic, p_aggressive, p_relaxed, \
    p_happy, p_sad, p_party, p_engagement, p_approachability, \
    error, analyzed_at";

/// Persisted sonic analysis features, semantic head scores, and quantized `f16` embedding
/// for a library audio file.
#[derive(Clone, Debug, Default, PartialEq, sqlx::FromRow)]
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
    pub embedding_norm: Option<f64>,
    pub discogs_tags_json: Option<String>,
    pub moodtheme_tags_json: Option<String>,
    pub p_instrumental: Option<f64>,
    pub p_danceable: Option<f64>,
    pub p_acoustic: Option<f64>,
    pub p_aggressive: Option<f64>,
    pub p_relaxed: Option<f64>,
    pub p_happy: Option<f64>,
    pub p_sad: Option<f64>,
    pub p_party: Option<f64>,
    pub p_engagement: Option<f64>,
    pub p_approachability: Option<f64>,
    pub error: Option<String>,
    pub analyzed_at: String,
}

impl TrackAudioFeatureRow {
    /// Returns every row whose `analyzer_version` is in `min_version..=max_version` and which
    /// holds a non-empty embedding blob (including rows whose newer backfill transiently failed
    /// while preserving their compatible embedding).
    pub async fn list_valid_for_version_range(
        db: &SqlitePool,
        min_version: i64,
        max_version: i64,
    ) -> Result<Vec<Self>, String> {
        let sql = format!(
            "SELECT {SELECT_COLUMNS} \
             FROM track_audio_features \
             WHERE analyzer_version BETWEEN ? AND ? \
               AND embedding_dim > 0 \
               AND length(embedding_f16) > 0 \
             ORDER BY analyzer_version ASC, analyzed_at ASC, file_key ASC"
        );
        sqlx::query_as::<_, Self>(&sql)
            .bind(min_version)
            .bind(max_version)
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())
    }

    /// Inserts or updates a feature row by `file_key`.
    pub async fn upsert(db: &SqlitePool, row: &Self) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO track_audio_features \
                (file_key, song_id, file_size, file_mtime, analyzer_version, \
                 bpm, camelot_key, energy, embedding_dim, embedding_f16, \
                 embedding_norm, discogs_tags_json, moodtheme_tags_json, \
                 p_instrumental, p_danceable, p_acoustic, p_aggressive, p_relaxed, \
                 p_happy, p_sad, p_party, p_engagement, p_approachability, \
                 error, analyzed_at) \
             VALUES (?, ?, ?, ?, ?, \
                     ?, ?, ?, ?, ?, \
                     ?, ?, ?, \
                     ?, ?, ?, ?, ?, \
                     ?, ?, ?, ?, ?, \
                     ?, COALESCE(NULLIF(?, ''), datetime('now'))) \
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
                embedding_norm = excluded.embedding_norm, \
                discogs_tags_json = excluded.discogs_tags_json, \
                moodtheme_tags_json = excluded.moodtheme_tags_json, \
                p_instrumental = excluded.p_instrumental, \
                p_danceable = excluded.p_danceable, \
                p_acoustic = excluded.p_acoustic, \
                p_aggressive = excluded.p_aggressive, \
                p_relaxed = excluded.p_relaxed, \
                p_happy = excluded.p_happy, \
                p_sad = excluded.p_sad, \
                p_party = excluded.p_party, \
                p_engagement = excluded.p_engagement, \
                p_approachability = excluded.p_approachability, \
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
        .bind(row.embedding_norm)
        .bind(&row.discogs_tags_json)
        .bind(&row.moodtheme_tags_json)
        .bind(row.p_instrumental)
        .bind(row.p_danceable)
        .bind(row.p_acoustic)
        .bind(row.p_aggressive)
        .bind(row.p_relaxed)
        .bind(row.p_happy)
        .bind(row.p_sad)
        .bind(row.p_party)
        .bind(row.p_engagement)
        .bind(row.p_approachability)
        .bind(&row.error)
        .bind(&row.analyzed_at)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Records a failed analysis attempt so corrupt/unreadable files are not retried until
    /// their size, mtime, or analyzer version changes (or an admin triggers Rescan).
    ///
    /// When an existing row already holds a compatible embedding (`analyzer_version >=
    /// min_compatible_version`) for the exact same `(file_size, file_mtime)`, its embedding and
    /// extracted audio/semantic features are atomically preserved while `song_id`,
    /// `analyzer_version`, `error`, and `analyzed_at` are updated.
    ///
    /// Returns `Ok(true)` when the stored embedding blob is cleared or absent (`embedding_dim <= 0`),
    /// and `Ok(false)` when a compatible embedding was preserved.
    #[allow(clippy::too_many_arguments)]
    pub async fn mark_failed(
        db: &SqlitePool,
        file_key: &str,
        song_id: &str,
        file_size: i64,
        file_mtime: i64,
        analyzer_version: i64,
        min_compatible_version: i64,
        error: &str,
    ) -> Result<bool, String> {
        const PRESERVE_COND: &str = "track_audio_features.analyzer_version >= ?7 \
            AND track_audio_features.embedding_dim > 0 \
            AND length(track_audio_features.embedding_f16) > 0 \
            AND track_audio_features.file_size = excluded.file_size \
            AND track_audio_features.file_mtime = excluded.file_mtime";

        let sql = format!(
            "INSERT INTO track_audio_features \
                (file_key, song_id, file_size, file_mtime, analyzer_version, \
                 bpm, camelot_key, energy, embedding_dim, embedding_f16, \
                 embedding_norm, discogs_tags_json, moodtheme_tags_json, \
                 p_instrumental, p_danceable, p_acoustic, p_aggressive, p_relaxed, \
                 p_happy, p_sad, p_party, p_engagement, p_approachability, \
                 error, analyzed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, \
                     NULL, NULL, NULL, 0, X'', \
                     NULL, NULL, NULL, \
                     NULL, NULL, NULL, NULL, NULL, \
                     NULL, NULL, NULL, NULL, NULL, \
                     ?6, datetime('now')) \
             ON CONFLICT(file_key) DO UPDATE SET \
                song_id = excluded.song_id, \
                file_size = excluded.file_size, \
                file_mtime = excluded.file_mtime, \
                analyzer_version = excluded.analyzer_version, \
                bpm = CASE WHEN {PRESERVE_COND} THEN track_audio_features.bpm ELSE NULL END, \
                camelot_key = CASE WHEN {PRESERVE_COND} THEN track_audio_features.camelot_key ELSE NULL END, \
                energy = CASE WHEN {PRESERVE_COND} THEN track_audio_features.energy ELSE NULL END, \
                embedding_dim = CASE WHEN {PRESERVE_COND} THEN track_audio_features.embedding_dim ELSE 0 END, \
                embedding_f16 = CASE WHEN {PRESERVE_COND} THEN track_audio_features.embedding_f16 ELSE X'' END, \
                embedding_norm = CASE WHEN {PRESERVE_COND} THEN track_audio_features.embedding_norm ELSE NULL END, \
                discogs_tags_json = CASE WHEN {PRESERVE_COND} THEN track_audio_features.discogs_tags_json ELSE NULL END, \
                moodtheme_tags_json = CASE WHEN {PRESERVE_COND} THEN track_audio_features.moodtheme_tags_json ELSE NULL END, \
                p_instrumental = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_instrumental ELSE NULL END, \
                p_danceable = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_danceable ELSE NULL END, \
                p_acoustic = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_acoustic ELSE NULL END, \
                p_aggressive = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_aggressive ELSE NULL END, \
                p_relaxed = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_relaxed ELSE NULL END, \
                p_happy = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_happy ELSE NULL END, \
                p_sad = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_sad ELSE NULL END, \
                p_party = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_party ELSE NULL END, \
                p_engagement = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_engagement ELSE NULL END, \
                p_approachability = CASE WHEN {PRESERVE_COND} THEN track_audio_features.p_approachability ELSE NULL END, \
                error = excluded.error, \
                analyzed_at = datetime('now') \
             RETURNING embedding_dim"
        );

        let embedding_dim: i64 = sqlx::query_scalar(&sql)
            .bind(file_key)
            .bind(song_id)
            .bind(file_size)
            .bind(file_mtime)
            .bind(analyzer_version)
            .bind(error)
            .bind(min_compatible_version)
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(embedding_dim <= 0)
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

    /// Fetches rows with a valid embedding blob for `analyzer_version` in
    /// `min_version..=max_version`, indexed by `song_id` (highest version first).
    pub async fn get_valid_by_song_ids(
        db: &SqlitePool,
        song_ids: &[String],
        min_version: i64,
        max_version: i64,
    ) -> Result<HashMap<String, Vec<Self>>, String> {
        if song_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut found: HashMap<String, Vec<Self>> = HashMap::new();
        for chunk in song_ids.chunks(SQLITE_BIND_CHUNK) {
            let mut qb = QueryBuilder::<Sqlite>::new(format!(
                "SELECT {SELECT_COLUMNS} \
                 FROM track_audio_features \
                 WHERE analyzer_version BETWEEN "
            ));
            qb.push_bind(min_version);
            qb.push(" AND ");
            qb.push_bind(max_version);
            qb.push(
                " AND embedding_dim > 0 AND length(embedding_f16) > 0 \
                  AND song_id IN (",
            );
            let mut separated = qb.separated(", ");
            for id in chunk {
                separated.push_bind(id);
            }
            separated.push_unseparated(") ORDER BY analyzer_version DESC, file_key");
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

    /// Returns `(analyzed, failed)` row counts where `analyzed` covers all compatible rows with
    /// a non-empty embedding blob in `min_version..=max_version` and `failed` counts rows whose
    /// `current_version` analysis recorded an error.
    pub async fn counts_for_version_range(
        db: &SqlitePool,
        min_version: i64,
        max_version: i64,
        current_version: i64,
    ) -> Result<(u64, u64), String> {
        let (analyzed, failed): (i64, i64) = sqlx::query_as(
            "SELECT \
                COALESCE(SUM(CASE WHEN analyzer_version BETWEEN ? AND ? \
                                   AND embedding_dim > 0 \
                                   AND length(embedding_f16) > 0 THEN 1 ELSE 0 END), 0), \
                COALESCE(SUM(CASE WHEN analyzer_version = ? \
                                   AND error IS NOT NULL THEN 1 ELSE 0 END), 0) \
             FROM track_audio_features",
        )
        .bind(min_version)
        .bind(max_version)
        .bind(current_version)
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
            let mut qb = QueryBuilder::<Sqlite>::new(format!(
                "SELECT {SELECT_COLUMNS} FROM track_audio_features WHERE file_key IN ("
            ));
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
            embedding_norm: Some(11.5),
            discogs_tags_json: Some("[[397,0.85]]".into()),
            moodtheme_tags_json: Some("[[5,0.72]]".into()),
            p_instrumental: Some(0.91),
            p_danceable: Some(0.22),
            p_acoustic: Some(0.78),
            p_aggressive: Some(0.05),
            p_relaxed: Some(0.84),
            p_happy: Some(0.41),
            p_sad: Some(0.28),
            p_party: Some(0.06),
            p_engagement: Some(0.52),
            p_approachability: Some(0.67),
            error: None,
            analyzed_at: String::new(),
        }
    }

    #[tokio::test]
    async fn upsert_query_counts_fail_delete_and_clear_work() {
        let db = test_db::migrated().await;

        let r1 = sample_row("fk-1", "s-1", 1);
        let r2 = sample_row("fk-2", "s-2", 2);
        let r_old = sample_row("fk-old", "s-old", 0);

        TrackAudioFeatureRow::upsert(&db, &r1).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &r2).await.unwrap();
        TrackAudioFeatureRow::upsert(&db, &r_old).await.unwrap();
        assert!(TrackAudioFeatureRow::mark_failed(
            &db,
            "fk-bad",
            "s-bad",
            99,
            1_700_000_001,
            2,
            1,
            "decode error",
        )
        .await
        .unwrap());

        assert_eq!(
            TrackAudioFeatureRow::counts_for_version_range(&db, 1, 2, 2)
                .await
                .unwrap(),
            (2, 1)
        );

        let valid = TrackAudioFeatureRow::list_valid_for_version_range(&db, 1, 2)
            .await
            .unwrap();
        assert_eq!(valid.len(), 2);
        assert_eq!(valid[0].file_key, "fk-1");
        assert_eq!(valid[1].file_key, "fk-2");
        assert_eq!(valid[1].embedding_norm, Some(11.5));
        assert_eq!(valid[1].discogs_tags_json.as_deref(), Some("[[397,0.85]]"));
        assert_eq!(valid[1].moodtheme_tags_json.as_deref(), Some("[[5,0.72]]"));
        assert_eq!(valid[1].p_instrumental, Some(0.91));
        assert_eq!(valid[1].p_approachability, Some(0.67));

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
        let fixed = sample_row("fk-bad", "s-bad", 2);
        TrackAudioFeatureRow::upsert(&db, &fixed).await.unwrap();
        assert_eq!(
            TrackAudioFeatureRow::counts_for_version_range(&db, 1, 2, 2)
                .await
                .unwrap(),
            (3, 0)
        );

        // Update song_id in place without re-analyzing.
        TrackAudioFeatureRow::update_song_id_for_file_key(&db, "fk-1", "s-1-renamed")
            .await
            .unwrap();
        let renamed = TrackAudioFeatureRow::get_by_file_keys(&db, &["fk-1".into()])
            .await
            .unwrap();
        assert_eq!(renamed["fk-1"].song_id, "s-1-renamed");

        // Re-key file_key in place and query valid rows by song_id across versions 1..=2.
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
            2,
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
        assert_eq!(
            TrackAudioFeatureRow::counts_for_version_range(&db, 1, 2, 2)
                .await
                .unwrap(),
            (2, 0)
        );

        // Clear all.
        let cleared = TrackAudioFeatureRow::clear_all(&db).await.unwrap();
        assert_eq!(cleared, 3);
        assert_eq!(
            TrackAudioFeatureRow::counts_for_version_range(&db, 1, 2, 2)
                .await
                .unwrap(),
            (0, 0)
        );
    }

    #[tokio::test]
    async fn mark_failed_preserves_compatible_embedding_on_same_file_and_clears_on_modified_file() {
        let db = test_db::migrated().await;

        let mut v1 = sample_row("fk-v1", "s-v1", 1);
        v1.embedding_norm = None;
        v1.discogs_tags_json = None;
        v1.moodtheme_tags_json = None;
        v1.p_instrumental = None;
        v1.p_danceable = None;
        v1.p_acoustic = None;
        v1.p_aggressive = None;
        v1.p_relaxed = None;
        v1.p_happy = None;
        v1.p_sad = None;
        v1.p_party = None;
        v1.p_engagement = None;
        v1.p_approachability = None;
        TrackAudioFeatureRow::upsert(&db, &v1).await.unwrap();

        // Transient v2 failure on the exact same file_size / file_mtime preserves v1 embedding.
        let cleared_same = TrackAudioFeatureRow::mark_failed(
            &db,
            "fk-v1",
            "s-v1-new",
            v1.file_size,
            v1.file_mtime,
            2,
            1,
            "transient worker crash",
        )
        .await
        .unwrap();
        assert!(!cleared_same);

        let rows = TrackAudioFeatureRow::get_by_file_keys(&db, &["fk-v1".into()])
            .await
            .unwrap();
        let preserved = &rows["fk-v1"];
        assert_eq!(preserved.song_id, "s-v1-new");
        assert_eq!(preserved.analyzer_version, 2);
        assert_eq!(preserved.error.as_deref(), Some("transient worker crash"));
        assert_eq!(preserved.bpm, v1.bpm);
        assert_eq!(preserved.camelot_key, v1.camelot_key);
        assert_eq!(preserved.energy, v1.energy);
        assert_eq!(preserved.embedding_dim, 3);
        assert_eq!(preserved.embedding_f16, v1.embedding_f16);
        assert_eq!(
            TrackAudioFeatureRow::counts_for_version_range(&db, 1, 2, 2)
                .await
                .unwrap(),
            (1, 1)
        );
        assert_eq!(
            TrackAudioFeatureRow::list_valid_for_version_range(&db, 1, 2)
                .await
                .unwrap()
                .len(),
            1
        );

        // Failure after file_size changes MUST clear the stale embedding blob.
        let cleared_modified = TrackAudioFeatureRow::mark_failed(
            &db,
            "fk-v1",
            "s-v1-new",
            v1.file_size + 1,
            v1.file_mtime,
            2,
            1,
            "corrupt modified audio",
        )
        .await
        .unwrap();
        assert!(cleared_modified);
        let rows_after = TrackAudioFeatureRow::get_by_file_keys(&db, &["fk-v1".into()])
            .await
            .unwrap();
        let cleared = &rows_after["fk-v1"];
        assert_eq!(cleared.embedding_dim, 0);
        assert!(cleared.embedding_f16.is_empty());
        assert_eq!(cleared.bpm, None);
        assert_eq!(cleared.energy, None);
        assert_eq!(cleared.error.as_deref(), Some("corrupt modified audio"));
        assert_eq!(
            TrackAudioFeatureRow::counts_for_version_range(&db, 1, 2, 2)
                .await
                .unwrap(),
            (0, 1)
        );
    }
}
