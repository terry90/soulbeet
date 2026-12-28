use serde::{Deserialize, Serialize};
use shared::navidrome::{DiscoveryStatus, DiscoveryTrack};

#[cfg(feature = "server")]
use crate::db::DB;
#[cfg(feature = "server")]
use std::collections::{HashMap, HashSet};
#[cfg(feature = "server")]
use std::path::Path;
#[cfg(feature = "server")]
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct DiscoveryTrackRow {
    pub id: String,
    pub song_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub path: String,
    pub folder_id: String,
    pub profile: String,
    pub rating: Option<i32>,
    pub status: String,
    pub created_at: String,
    #[serde(default)]
    pub exclude_from_core_taste: bool,
    #[serde(default)]
    pub reason_json: Option<String>,
    #[serde(default)]
    pub culture_bucket: Option<String>,
    #[serde(default)]
    pub pack_slug: Option<String>,
}

impl From<DiscoveryTrackRow> for DiscoveryTrack {
    fn from(row: DiscoveryTrackRow) -> Self {
        let reason = row
            .reason_json
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .map(Box::new);
        DiscoveryTrack {
            id: row.id,
            song_id: row.song_id,
            title: row.title,
            artist: row.artist,
            album: row.album,
            path: row.path,
            folder_id: row.folder_id,
            profile: row.profile,
            rating: row.rating.map(|r| r as u8),
            status: row.status.parse().unwrap_or(DiscoveryStatus::Pending),
            created_at: row.created_at,
            exclude_from_core_taste: row.exclude_from_core_taste,
            reason,
            culture_bucket: row.culture_bucket,
            pack_slug: row.pack_slug,
        }
    }
}

/// Optional contextual/seasonal metadata persisted alongside a staged discovery track.
#[cfg(feature = "server")]
#[derive(Debug, Clone, Default)]
pub struct DiscoveryTrackContext<'a> {
    pub exclude_from_core_taste: bool,
    pub reason_json: Option<&'a str>,
    pub culture_bucket: Option<&'a str>,
    pub pack_slug: Option<&'a str>,
}

#[cfg(feature = "server")]
#[derive(Default, PartialEq, Eq)]
pub(crate) struct ScrobblePolicy {
    pub user_id: Option<crate::auth::UserId>,
    pub excluded_ids: HashSet<String>,
    pub unresolved_ids: Vec<String>,
    pub generation: Option<i64>,
    pub pending_ids: HashSet<String>,
    gaps: Vec<ScanGap>,
}

#[cfg(feature = "server")]
#[derive(sqlx::FromRow, PartialEq, Eq)]
struct ScanGap {
    id: String,
    path: String,
    folder: String,
    pending: bool,
}

#[cfg(feature = "server")]
impl ScrobblePolicy {
    /// Resolve only unclassified IDs, with no writes to folder mappings or Discovery.
    pub(crate) async fn resolve_missing_in(
        &self,
        db: &sqlx::SqlitePool,
        navi: &soulbeet::navidrome::NavidromeClient,
        music_path: Option<&Path>,
    ) -> Result<HashMap<String, bool>, String> {
        use crate::core::delete_guard::paths;

        let songs = navi
            .get_native_songs(&self.unresolved_ids)
            .await
            .map_err(|e| e.to_string())?;
        let mut seen = HashSet::new();
        let mut classified = HashMap::new();
        for song in songs {
            if self.unresolved_ids.binary_search(&song.id).is_err() || !seen.insert(song.id.clone())
            {
                return Err("Unexpected native song identity".into());
            }
            let Ok((path, _)) = paths::local_file_in(db, &song, music_path).await else {
                continue;
            };
            if let Some(preview) = self.preview_at(&path, &song.path).await {
                classified.insert(song.id, preview);
            }
        }
        Ok(classified)
    }

    async fn preview_at(&self, path: &Path, relative: &str) -> Option<bool> {
        let mut matched = false;
        for row in &self.gaps {
            if Path::new(&row.path).file_name() != path.file_name() {
                continue;
            }
            if tokio::fs::canonicalize(&row.path).await.ok()? != path {
                continue;
            }
            if matched
                || !row.pending
                || !path.starts_with(tokio::fs::canonicalize(&row.folder).await.ok()?)
            {
                return None;
            }
            matched = true;
        }
        if !matched && shared::recommendation::is_discovery_path(relative) {
            return None;
        }
        Some(matched)
    }
}

#[cfg(feature = "server")]
impl DiscoveryTrackRow {
    pub async fn create(
        song_id: Option<&str>,
        title: &str,
        artist: &str,
        album: &str,
        path: &str,
        folder_id: &str,
        profile: &str,
    ) -> Result<DiscoveryTrack, String> {
        Self::create_with_context(
            song_id,
            title,
            artist,
            album,
            path,
            folder_id,
            profile,
            DiscoveryTrackContext::default(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_with_context(
        song_id: Option<&str>,
        title: &str,
        artist: &str,
        album: &str,
        path: &str,
        folder_id: &str,
        profile: &str,
        ctx: DiscoveryTrackContext<'_>,
    ) -> Result<DiscoveryTrack, String> {
        Self::create_with_context_in(
            &DB, song_id, title, artist, album, path, folder_id, profile, ctx,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn create_with_context_in(
        db: &sqlx::SqlitePool,
        song_id: Option<&str>,
        title: &str,
        artist: &str,
        album: &str,
        path: &str,
        folder_id: &str,
        profile: &str,
        ctx: DiscoveryTrackContext<'_>,
    ) -> Result<DiscoveryTrack, String> {
        let id = Uuid::new_v4().to_string();
        let row = sqlx::query_as::<_, DiscoveryTrackRow>(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, \
                 exclude_from_core_taste, reason_json, culture_bucket, pack_slug) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(&id)
        .bind(song_id)
        .bind(title)
        .bind(artist)
        .bind(album)
        .bind(path)
        .bind(folder_id)
        .bind(profile)
        .bind(ctx.exclude_from_core_taste)
        .bind(ctx.reason_json)
        .bind(ctx.culture_bucket)
        .bind(ctx.pack_slug)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(row.into())
    }

    pub async fn get_by_folder(folder_id: &str) -> Result<Vec<DiscoveryTrack>, String> {
        let rows = sqlx::query_as::<_, DiscoveryTrackRow>(
            "SELECT * FROM discovery_tracks WHERE folder_id = ? ORDER BY created_at DESC",
        )
        .bind(folder_id)
        .fetch_all(&*DB)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The Pending tracks of `folder_id`, oldest first.
    pub(crate) async fn get_pending_by_folder_in(
        db: &sqlx::SqlitePool,
        folder_id: &str,
    ) -> Result<Vec<DiscoveryTrack>, String> {
        let rows = sqlx::query_as::<_, DiscoveryTrackRow>(
            "SELECT * FROM discovery_tracks WHERE folder_id = ? AND status = ? ORDER BY created_at",
        )
        .bind(folder_id)
        .bind(DiscoveryStatus::Pending.to_string())
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Pending tracks in every folder of `user_id`.
    pub(crate) async fn pending_for_user_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
    ) -> Result<Vec<DiscoveryTrack>, String> {
        let rows = sqlx::query_as::<_, DiscoveryTrackRow>(
            "SELECT t.* FROM discovery_tracks t JOIN folders f ON f.id = t.folder_id \
             WHERE f.user_id = ? AND t.status = ? ORDER BY t.created_at",
        )
        .bind(user_id)
        .bind(DiscoveryStatus::Pending.to_string())
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub(crate) async fn has_staged_pack_in(
        db: &sqlx::SqlitePool,
        slug: &str,
        user: Option<&str>,
    ) -> Result<bool, String> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM discovery_tracks t JOIN folders f ON f.id = t.folder_id
             WHERE t.pack_slug = ?1 AND (?2 IS NULL OR f.user_id = ?2)
             AND t.status IN ('Pending', 'Promoting', 'Removing'))",
        )
        .bind(slug)
        .bind(user)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
    }

    pub(crate) async fn staged_dates_in(
        conn: &mut sqlx::SqliteConnection,
        slug: &str,
        owner: Option<&str>,
    ) -> Result<Vec<(String, String, String, Option<String>)>, String> {
        sqlx::query_as(
            "SELECT t.id, f.user_id, t.created_at, s.expires_at FROM discovery_tracks t
             JOIN folders f ON f.id = t.folder_id
             LEFT JOIN contextual_mix_states s ON s.user_id = f.user_id AND s.slug = t.pack_slug
             WHERE t.pack_slug = ?1 AND (?2 IS NULL OR f.user_id = ?2)
             AND t.status IN ('Pending', 'Promoting', 'Removing')",
        )
        .bind(slug)
        .bind(owner)
        .fetch_all(conn)
        .await
        .map_err(|e| e.to_string())
    }

    /// The seasonal songs of `user_id` that are in the library, or whose import still runs, oldest
    /// first. Each `path` is where the import put the file, when it told.
    pub(crate) async fn kept_seasonal_for_user_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
    ) -> Result<Vec<DiscoveryTrack>, String> {
        #[derive(sqlx::FromRow)]
        struct Kept {
            #[sqlx(flatten)]
            row: DiscoveryTrackRow,
            promoted_path: Option<String>,
        }
        let rows = sqlx::query_as::<_, Kept>(
            "SELECT t.* FROM discovery_tracks t JOIN folders f ON f.id = t.folder_id \
             WHERE f.user_id = ? AND t.status IN (?, ?) AND TRIM(COALESCE(t.pack_slug, '')) <> '' \
             ORDER BY t.created_at",
        )
        .bind(user_id)
        .bind(DiscoveryStatus::Promoted.to_string())
        .bind(DiscoveryStatus::Promoting.to_string())
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|Kept { mut row, promoted_path }| {
                row.path = promoted_path.unwrap_or(row.path);
                row.into()
            })
            .collect())
    }

    /// Stores `to` as the place of the songs `user_id` kept as `song_id`, an id Navidrome may have
    /// replaced since, or at `from`. Returns the seasonal mix one of them came with.
    pub(crate) async fn move_kept_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        song_id: &str,
        from: Option<&std::path::Path>,
        to: &std::path::Path,
    ) -> Result<Option<String>, String> {
        let slugs: Vec<Option<String>> = sqlx::query_scalar(
            "UPDATE discovery_tracks SET promoted_path = ?
             WHERE status = ? AND (song_id = ? OR promoted_path = ?)
               AND folder_id IN (SELECT id FROM folders WHERE user_id = ?)
             RETURNING pack_slug",
        )
        .bind(to.to_str())
        .bind(DiscoveryStatus::Promoted.to_string())
        .bind(song_id)
        .bind(from.and_then(std::path::Path::to_str))
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(slugs.into_iter().flatten().next())
    }

    /// All discovery track rows (both promoted and non-promoted) across every folder of `user_id`,
    /// preserving the raw SQLite `status` string (including `'Expired'` and any case variants) so
    /// core taste exclusion logic can distinguish active staged rows, historical rows, and promoted
    /// rows without lossy enum conversion.
    pub(crate) async fn all_rows_for_user_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
    ) -> Result<Vec<DiscoveryTrackRow>, String> {
        sqlx::query_as::<_, DiscoveryTrackRow>(
            "SELECT t.* FROM discovery_tracks t JOIN folders f ON f.id = t.folder_id \
             WHERE f.user_id = ?",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
    }

    /// Resolve consent and classify the whole batch against one snapshot.
    pub(crate) async fn scrobble_policy_in(
        db: &sqlx::SqlitePool,
        song_ids: &[&str],
        username: Option<&str>,
        session_user_id: Option<&crate::auth::UserId>,
    ) -> Result<ScrobblePolicy, sqlx::Error> {
        let mut tx = db.begin().await?;
        // Navidrome uses NOCASE even for exact spellings of legacy case collisions.
        let users = sqlx::query_as::<_, (String, Option<i64>)>(
            "SELECT u.id, CASE WHEN s.scrobble_discovery_previews = 1
                AND s.scrobble_discovery_generation > 0 THEN s.scrobble_discovery_generation END
             FROM users u LEFT JOIN user_settings s ON s.user_id = u.id
             WHERE (?1 IS NULL OR u.username = ?1 COLLATE NOCASE)
               AND (?2 IS NULL OR u.id = ?2) LIMIT 2",
        )
        .bind(username)
        .bind(session_user_id.map(crate::auth::UserId::as_str))
        .fetch_all(&mut *tx)
        .await?;
        let mut policy = ScrobblePolicy::default();
        if let [(id, generation)] = users.as_slice() {
            policy.user_id = Some(crate::auth::UserId::new(id));
            policy.generation = *generation;
        }

        // A promotion wins only within the same folder, including for unknown listeners.
        let owner = policy.user_id.as_ref().map(crate::auth::UserId::as_str);
        let rows = sqlx::query_as::<_, (String, bool, bool)>(
            "SELECT song_id, MAX(LOWER(status) = 'promoted'), MIN(LOWER(status) = 'pending')
             FROM discovery_tracks WHERE song_id IN (SELECT value FROM json_each(?1))
             AND (?2 IS NULL OR folder_id IN (SELECT id FROM folders WHERE user_id = ?2))
             GROUP BY folder_id, song_id",
        )
        .bind(sqlx::types::Json(song_ids))
        .bind(owner)
        .fetch_all(&mut *tx)
        .await?;
        let mut unknown: HashSet<_> = song_ids.iter().copied().collect();
        for (id, promoted, pending) in rows {
            unknown.remove(id.as_str());
            if !promoted {
                if pending {
                    policy.pending_ids.insert(id);
                } else {
                    policy.excluded_ids.insert(id);
                }
            }
        }
        if !unknown.is_empty() {
            policy.gaps = sqlx::query_as(
                "SELECT t.id, t.path, f.path AS folder, LOWER(t.status) = 'pending' AS pending
                 FROM discovery_tracks t JOIN folders f ON f.id = t.folder_id
                 WHERE (t.song_id IS NULL OR t.song_id = '')
                   AND LOWER(t.status) IN ('pending', 'promoting', 'removing')
                   AND (?1 IS NULL OR f.user_id = ?1) ORDER BY t.id",
            )
            .bind(owner)
            .fetch_all(&mut *tx)
            .await?;
            if !policy.gaps.is_empty() {
                policy.unresolved_ids = unknown.into_iter().map(str::to_owned).collect();
                policy.unresolved_ids.sort_unstable();
            }
        }
        tx.commit().await?;
        Ok(policy)
    }

    /// During a rescan only the native API exposes real paths for every player.
    /// Omit unresolved or historical songs so callers cannot mistake them for library plays.
    pub(crate) async fn classify_discovery_songs_in(
        db: &sqlx::SqlitePool,
        navi: &soulbeet::navidrome::NavidromeClient,
        music_path: Option<&Path>,
        user_id: &crate::auth::UserId,
        song_ids: &[String],
    ) -> Result<HashMap<String, bool>, String> {
        let ids: Vec<_> = song_ids.iter().map(String::as_str).collect();
        let read = || Self::scrobble_policy_in(db, &ids, None, Some(user_id));
        let policy = read().await.map_err(|e| e.to_string())?;
        if policy.user_id.as_ref() != Some(user_id) {
            return Ok(HashMap::new());
        }
        let mut classified = HashMap::new();
        for id in song_ids {
            if !policy.excluded_ids.contains(id) && policy.unresolved_ids.binary_search(id).is_err()
            {
                classified.insert(id.clone(), policy.pending_ids.contains(id));
            }
        }
        if policy.unresolved_ids.is_empty() {
            return Ok(classified);
        }
        classified.extend(policy.resolve_missing_in(db, navi, music_path).await?);
        if read().await.map_err(|e| e.to_string())? != policy {
            return Err("Discovery changed during song lookup".into());
        }
        Ok(classified)
    }

    pub async fn get_pending_by_folder_and_profile(
        folder_id: &str,
        profile: &str,
    ) -> Result<Vec<DiscoveryTrack>, String> {
        Self::get_pending_by_folder_and_profile_in(&DB, folder_id, profile).await
    }

    /// The Pending rolling tracks of `profile` in `folder_id` (excluding seasonal packs), oldest first.
    pub(crate) async fn get_pending_by_folder_and_profile_in(
        db: &sqlx::SqlitePool,
        folder_id: &str,
        profile: &str,
    ) -> Result<Vec<DiscoveryTrack>, String> {
        let rows = sqlx::query_as::<_, DiscoveryTrackRow>(
            "SELECT * FROM discovery_tracks \
             WHERE folder_id = ? AND profile = ? AND pack_slug IS NULL AND status = ? \
             ORDER BY created_at",
        )
        .bind(folder_id)
        .bind(profile)
        .bind(DiscoveryStatus::Pending.to_string())
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Pending tracks staged for a specific seasonal pack (`pack_slug`) in `folder_id`, oldest first.
    pub(crate) async fn get_pending_by_folder_and_pack_in(
        db: &sqlx::SqlitePool,
        folder_id: &str,
        pack_slug: &str,
    ) -> Result<Vec<DiscoveryTrack>, String> {
        let rows = sqlx::query_as::<_, DiscoveryTrackRow>(
            "SELECT * FROM discovery_tracks \
             WHERE folder_id = ? AND pack_slug = ? AND status = ? \
             ORDER BY created_at",
        )
        .bind(folder_id)
        .bind(pack_slug)
        .bind(DiscoveryStatus::Pending.to_string())
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn get_by_path(path: &str) -> Result<Option<DiscoveryTrack>, String> {
        let row =
            sqlx::query_as::<_, DiscoveryTrackRow>("SELECT * FROM discovery_tracks WHERE path = ?")
                .bind(path)
                .fetch_optional(&*DB)
                .await
                .map_err(|e| e.to_string())?;
        Ok(row.map(Into::into))
    }

    pub async fn get_by_id(id: &str) -> Result<Option<DiscoveryTrack>, String> {
        Self::get_by_id_in(&DB, id).await
    }

    pub(crate) async fn get_by_id_in(
        db: &sqlx::SqlitePool,
        id: &str,
    ) -> Result<Option<DiscoveryTrack>, String> {
        let row =
            sqlx::query_as::<_, DiscoveryTrackRow>("SELECT * FROM discovery_tracks WHERE id = ?")
                .bind(id)
                .fetch_optional(db)
                .await
                .map_err(|e| e.to_string())?;
        Ok(row.map(Into::into))
    }

    pub(crate) async fn update_status_in(
        db: &sqlx::SqlitePool,
        id: &str,
        status: &DiscoveryStatus,
    ) -> Result<(), String> {
        Self::update_status_with_path_in(db, id, status, None).await
    }

    pub(crate) async fn update_status_with_path_in(
        db: &sqlx::SqlitePool,
        id: &str,
        status: &DiscoveryStatus,
        promoted_path: Option<&std::path::Path>,
    ) -> Result<(), String> {
        let updated = sqlx::query_as::<_, (String, Option<String>)>(
            "UPDATE discovery_tracks SET status = ?, promoted_path = ?
             WHERE id = ? RETURNING folder_id, song_id",
        )
        .bind(status.to_string())
        .bind(promoted_path.and_then(std::path::Path::to_str))
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        if matches!(status, DiscoveryStatus::Promoted | DiscoveryStatus::Removed) {
            if let Some((folder_id, Some(song_id))) = updated {
                if let Err(e) =
                    Self::prune_discovery_rating_origin_in(db, &folder_id, &song_id).await
                {
                    tracing::warn!(
                        "Could not prune discovery rating origin for folder {folder_id} song {song_id}: {e}"
                    );
                }
            }
        }
        Ok(())
    }

    /// Deletes `(folder_id, song_id)` from `discovery_rating_origins` (cascading to
    /// `pending_discovery_ratings`) only when no remaining active (`Pending`, `Promoting`,
    /// `Removing`) `discovery_tracks` row in `folder_id` references `song_id` or has an
    /// unset/empty `song_id` (so active scan-gap tracks are never disturbed).
    pub(crate) async fn prune_discovery_rating_origin_in(
        db: &sqlx::SqlitePool,
        folder_id: &str,
        song_id: &str,
    ) -> Result<u64, String> {
        let song_id = song_id.trim();
        if song_id.is_empty() {
            return Ok(0);
        }
        let result = sqlx::query(
            "DELETE FROM discovery_rating_origins \
             WHERE folder_id = ?1 AND song_id = ?2 \
               AND NOT EXISTS ( \
                   SELECT 1 FROM discovery_tracks \
                   WHERE folder_id = ?1 \
                     AND status IN ('Pending', 'Promoting', 'Removing') \
                     AND (song_id = ?2 OR NULLIF(song_id, '') IS NULL) \
               )",
        )
        .bind(folder_id)
        .bind(song_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(result.rows_affected())
    }

    /// Removes stale `discovery_rating_origins` rows (cascading to `pending_discovery_ratings`)
    /// in `folder_id` that no active (`Pending`, `Promoting`, `Removing`) track references,
    /// skipping the folder entirely whenever any active track in `folder_id` has an unset/empty
    /// `song_id` (scan gap).
    pub(crate) async fn sweep_orphan_discovery_rating_origins_in(
        db: &sqlx::SqlitePool,
        folder_id: &str,
    ) -> Result<u64, String> {
        let result = sqlx::query(
            "DELETE FROM discovery_rating_origins \
             WHERE folder_id = ?1 \
               AND NOT EXISTS ( \
                   SELECT 1 FROM discovery_tracks \
                   WHERE folder_id = ?1 \
                     AND status IN ('Pending', 'Promoting', 'Removing') \
                     AND NULLIF(song_id, '') IS NULL \
               ) \
               AND NOT EXISTS ( \
                   SELECT 1 FROM discovery_tracks t \
                   WHERE t.folder_id = discovery_rating_origins.folder_id \
                     AND t.song_id = discovery_rating_origins.song_id \
                     AND t.status IN ('Pending', 'Promoting', 'Removing') \
               )",
        )
        .bind(folder_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(result.rows_affected())
    }

    pub async fn update_rating(id: &str, rating: Option<u8>) -> Result<(), String> {
        sqlx::query("UPDATE discovery_tracks SET rating = ? WHERE id = ?")
            .bind(rating.map(|r| r as i32))
            .bind(id)
            .execute(&*DB)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn update_song_id(id: &str, song_id: &str) -> Result<(), String> {
        Self::update_song_id_in(&DB, id, song_id).await
    }

    pub(crate) async fn clear_song_id_in(db: &sqlx::SqlitePool, id: &str) -> Result<(), String> {
        sqlx::query("UPDATE discovery_tracks SET song_id = NULL WHERE id = ?")
            .bind(id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) async fn update_song_id_in(
        db: &sqlx::SqlitePool,
        id: &str,
        song_id: &str,
    ) -> Result<(), String> {
        sqlx::query("UPDATE discovery_tracks SET song_id = ? WHERE id = ?")
            .bind(song_id)
            .bind(id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn delete(id: &str) -> Result<(), String> {
        sqlx::query("DELETE FROM discovery_tracks WHERE id = ?")
            .bind(id)
            .execute(&*DB)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Atomically set status to Promoting if currently Pending.
    /// Returns Ok(true) if the CAS succeeded (this caller owns the promote),
    /// Ok(false) if another caller already changed the status.
    pub(crate) async fn try_set_promoting_in(
        db: &sqlx::SqlitePool,
        id: &str,
    ) -> Result<bool, String> {
        let result = sqlx::query(
            "UPDATE discovery_tracks SET status = 'Promoting' WHERE id = ? AND status = 'Pending'",
        )
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(result.rows_affected() == 1)
    }

    /// Marks the track Removing if it is Pending (D16): true when this call changed it, false
    /// when another call holds or ended it.
    pub(crate) async fn try_set_removing_in(
        db: &sqlx::SqlitePool,
        id: &str,
    ) -> Result<bool, String> {
        let result = sqlx::query(
            "UPDATE discovery_tracks SET status = 'Removing' WHERE id = ? AND status = 'Pending'",
        )
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(result.rows_affected() == 1)
    }

    /// Puts every track claimed for a promote or a removal (Promoting, Removing) back to
    /// Pending. Called once at startup, for a server that stopped while one ran: the expiry or
    /// a later call then deals with its file.
    pub(crate) async fn reset_stale_claims_in(db: &sqlx::SqlitePool) -> Result<u64, String> {
        let result = sqlx::query(
            "UPDATE discovery_tracks SET status = 'Pending' WHERE status IN ('Promoting', 'Removing')",
        )
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(result.rows_affected())
    }
}
