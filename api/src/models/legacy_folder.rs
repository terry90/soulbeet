#[cfg(feature = "server")]
use crate::db::DB;
use serde::{Deserialize, Serialize};
#[cfg(feature = "server")]
use sqlx::SqlitePool;

/// A retired secondary or formerly `shared = true` folder recorded during the
/// single-folder-per-user migration so its audio files on disk can be safely
/// hardlinked/imported into each user's personal library folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct LegacyFolder {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub path: String,
    pub was_shared: bool,
    pub target_folder_id: String,
    pub migrated_at: Option<String>,
    pub default_library_detached_at: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct LegacyFolderWithOwner {
    #[cfg_attr(feature = "server", sqlx(flatten))]
    pub legacy: LegacyFolder,
    pub owner: String,
    pub target_path: String,
}

#[cfg(feature = "server")]
impl LegacyFolder {
    pub async fn list_unmigrated() -> Result<Vec<LegacyFolderWithOwner>, String> {
        Self::list_unmigrated_in(&DB).await
    }

    pub(crate) async fn list_unmigrated_in(
        db: &SqlitePool,
    ) -> Result<Vec<LegacyFolderWithOwner>, String> {
        sqlx::query_as::<_, LegacyFolderWithOwner>(
            "SELECT lf.*, u.username AS owner, f.path AS target_path \
             FROM legacy_folders lf \
             JOIN users u ON u.id = lf.user_id \
             JOIN folders f ON f.id = lf.target_folder_id \
             WHERE lf.migrated_at IS NULL \
             ORDER BY lf.path, u.username",
        )
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
    }

    pub(crate) async fn list_unmigrated_for_path_in(
        db: &SqlitePool,
        path: &str,
    ) -> Result<Vec<LegacyFolderWithOwner>, String> {
        sqlx::query_as::<_, LegacyFolderWithOwner>(
            "SELECT lf.*, u.username AS owner, f.path AS target_path \
             FROM legacy_folders lf \
             JOIN users u ON u.id = lf.user_id \
             JOIN folders f ON f.id = lf.target_folder_id \
             WHERE lf.migrated_at IS NULL AND lf.path = ? \
             ORDER BY u.username",
        )
        .bind(path)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())
    }

    pub(crate) async fn mark_migrated_in(db: &SqlitePool, id: &str) -> Result<(), String> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("UPDATE legacy_folders SET migrated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) async fn mark_path_migrated_in(db: &SqlitePool, path: &str) -> Result<(), String> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("UPDATE legacy_folders SET migrated_at = ? WHERE path = ? AND migrated_at IS NULL")
            .bind(&now)
            .bind(path)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn dismiss(id: &str) -> Result<(), String> {
        Self::mark_migrated_in(&DB, id).await
    }

    /// Returns distinct `user_id`s that have finished migrating/dismissing all of their
    /// `legacy_folders` rows and still need Navidrome's default Library 1 detached once.
    pub(crate) async fn users_pending_default_library_detachment_in(
        db: &SqlitePool,
    ) -> Result<std::collections::HashSet<String>, String> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT DISTINCT lf.user_id \
             FROM legacy_folders lf \
             WHERE lf.migrated_at IS NOT NULL \
               AND lf.default_library_detached_at IS NULL \
               AND NOT EXISTS ( \
                   SELECT 1 FROM legacy_folders lf2 \
                   WHERE lf2.user_id = lf.user_id AND lf2.migrated_at IS NULL \
               )",
        )
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(|(uid,)| uid).collect())
    }

    /// Lists every distinct legacy folder path recorded in `legacy_folders` (migrated or not).
    pub(crate) async fn all_paths_in(db: &SqlitePool) -> Result<Vec<String>, String> {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT DISTINCT path FROM legacy_folders ORDER BY path")
                .fetch_all(db)
                .await
                .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(|(p,)| p).collect())
    }

    /// Lists distinct unmigrated legacy folder paths belonging to `user_id`.
    pub(crate) async fn unmigrated_paths_for_user_in(
        db: &SqlitePool,
        user_id: &str,
    ) -> Result<Vec<String>, String> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT DISTINCT path FROM legacy_folders \
             WHERE user_id = ? AND migrated_at IS NULL \
             ORDER BY path",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(|(p,)| p).collect())
    }

    /// Records that Navidrome's default Library 1 has been detached for `user_id`, so any
    /// manual re-attachment later is preserved by future syncs.
    pub(crate) async fn mark_default_library_detached_in(
        db: &SqlitePool,
        user_id: &str,
    ) -> Result<(), String> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE legacy_folders \
             SET default_library_detached_at = ? \
             WHERE user_id = ? \
               AND migrated_at IS NOT NULL \
               AND default_library_detached_at IS NULL",
        )
        .bind(&now)
        .bind(user_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
