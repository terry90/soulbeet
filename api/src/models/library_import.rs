//! SQLite persistence for 1-Click Existing Library Import batches and items.

use crate::core::delete_guard::unlink::FileId;
use crate::db::DB;
use shared::download::MatchChoices;
use shared::failure::{Failure, FailureCode};
use shared::library_import::{
    LibraryImportBatch, LibraryImportBatchStatus, LibraryImportItem, LibraryImportItemStatus,
    LibraryImportMode, LibraryImportOrigin,
};
use sqlx::{FromRow, SqlitePool};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct NewLibraryImportBatch {
    pub id: String,
    pub user_id: String,
    pub target_folder_id: String,
    pub target_path: String,
    pub source_path: String,
    pub mode: LibraryImportMode,
    pub status: LibraryImportBatchStatus,
    pub total_units: u64,
    pub total_files: u64,
    pub already_indexed_files: u64,
    pub origin: LibraryImportOrigin,
}

#[derive(Debug, Clone)]
pub struct NewLibraryImportItem {
    pub id: String,
    pub seq: u64,
    pub source_path: String,
    pub display_name: String,
    pub is_album_dir: bool,
    pub audio_files: Vec<PathBuf>,
}

#[derive(Debug, FromRow)]
struct BatchRow {
    id: String,
    user_id: String,
    target_folder_id: String,
    target_path: String,
    source_path: String,
    mode: String,
    status: String,
    total_units: i64,
    total_files: i64,
    completed_units: i64,
    imported_units: i64,
    needs_decision_units: i64,
    skipped_units: i64,
    failed_units: i64,
    already_indexed_files: i64,
    origin: String,
    error: Option<String>,
    created_at: String,
    updated_at: String,
    finished_at: Option<String>,
}

impl TryFrom<BatchRow> for LibraryImportBatch {
    type Error = String;

    fn try_from(row: BatchRow) -> Result<Self, Self::Error> {
        let mode = LibraryImportMode::from_str(&row.mode)
            .ok_or_else(|| format!("Invalid library import mode in DB: {}", row.mode))?;
        let status = LibraryImportBatchStatus::from_str(&row.status)
            .ok_or_else(|| format!("Invalid library import batch status in DB: {}", row.status))?;
        let origin = LibraryImportOrigin::from_str(&row.origin)
            .ok_or_else(|| format!("Invalid library import origin in DB: {}", row.origin))?;
        Ok(LibraryImportBatch {
            id: row.id,
            user_id: row.user_id,
            target_folder_id: row.target_folder_id,
            target_path: row.target_path,
            source_path: row.source_path,
            mode,
            status,
            total_units: row.total_units.max(0) as u64,
            total_files: row.total_files.max(0) as u64,
            completed_units: row.completed_units.max(0) as u64,
            imported_units: row.imported_units.max(0) as u64,
            needs_decision_units: row.needs_decision_units.max(0) as u64,
            skipped_units: row.skipped_units.max(0) as u64,
            failed_units: row.failed_units.max(0) as u64,
            already_indexed_files: row.already_indexed_files.max(0) as u64,
            origin,
            error: row.error,
            created_at: row.created_at,
            updated_at: row.updated_at,
            finished_at: row.finished_at,
        })
    }
}

#[derive(Debug, FromRow)]
struct ItemRow {
    id: String,
    batch_id: String,
    seq: i64,
    source_path: String,
    display_name: String,
    is_album_dir: i64,
    file_count: i64,
    status: String,
    skip_kind: Option<String>,
    failure_json: Option<String>,
    choices_json: Option<String>,
    updated_at: String,
}

impl TryFrom<ItemRow> for LibraryImportItem {
    type Error = String;

    fn try_from(row: ItemRow) -> Result<Self, Self::Error> {
        let status = LibraryImportItemStatus::from_str(&row.status)
            .ok_or_else(|| format!("Invalid library import item status in DB: {}", row.status))?;
        let failure = match row.failure_json {
            Some(ref raw) if !raw.is_empty() => serde_json::from_str::<Failure>(raw).ok(),
            _ => None,
        };
        let choices = match row.choices_json {
            Some(ref raw) if !raw.is_empty() => serde_json::from_str::<MatchChoices>(raw).ok(),
            _ => None,
        };
        Ok(LibraryImportItem {
            id: row.id,
            batch_id: row.batch_id,
            seq: row.seq.max(0) as u64,
            source_path: row.source_path,
            display_name: row.display_name,
            is_album_dir: row.is_album_dir != 0,
            file_count: row.file_count.max(0) as u64,
            status,
            skip_kind: row.skip_kind,
            failure,
            choices,
            updated_at: row.updated_at,
        })
    }
}

const BATCH_SELECT: &str = "SELECT id, user_id, target_folder_id, target_path, source_path, \
    mode, status, total_units, total_files, completed_units, imported_units, \
    needs_decision_units, skipped_units, failed_units, already_indexed_files, \
    origin, error, created_at, updated_at, finished_at \
    FROM library_import_batches";

const ITEM_SELECT: &str = "SELECT id, batch_id, seq, source_path, display_name, \
    is_album_dir, file_count, status, skip_kind, failure_json, choices_json, updated_at \
    FROM library_import_items";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct ManifestFile {
    pub path: PathBuf,
    pub identity: FileId,
}

async fn manifest_json(files: &[PathBuf]) -> Result<String, String> {
    let mut entries = Vec::with_capacity(files.len());
    for path in files {
        let metadata = tokio::fs::symlink_metadata(path)
            .await
            .map_err(|e| e.to_string())?;
        entries.push(ManifestFile {
            path: path.clone(),
            identity: FileId::of(&metadata),
        });
    }
    serde_json::to_string(&entries).map_err(|e| e.to_string())
}

/// Creates a library import batch and all its initial items atomically in one transaction.
pub async fn create_batch_with_items_in(
    db: &SqlitePool,
    batch: &NewLibraryImportBatch,
    items: &[NewLibraryImportItem],
) -> Result<LibraryImportBatch, String> {
    // Take the file identities at scan time, before holding a SQLite write lock.
    let mut manifests = Vec::with_capacity(items.len());
    for item in items {
        manifests.push(manifest_json(&item.audio_files).await?);
    }
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let finished_at_sql = if batch.status.is_terminal() {
        "datetime('now')"
    } else {
        "NULL"
    };
    let insert_batch = format!(
        "INSERT INTO library_import_batches ( \
            id, user_id, target_folder_id, target_path, source_path, mode, status, \
            total_units, total_files, already_indexed_files, origin, finished_at \
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, {finished_at_sql})"
    );
    sqlx::query(&insert_batch)
        .bind(&batch.id)
        .bind(&batch.user_id)
        .bind(&batch.target_folder_id)
        .bind(&batch.target_path)
        .bind(&batch.source_path)
        .bind(batch.mode.as_str())
        .bind(batch.status.as_str())
        .bind(batch.total_units as i64)
        .bind(batch.total_files as i64)
        .bind(batch.already_indexed_files as i64)
        .bind(batch.origin.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    for (item, manifest) in items.iter().zip(manifests) {
        sqlx::query(
            "INSERT INTO library_import_items ( \
                id, batch_id, seq, source_path, display_name, is_album_dir, file_count, audio_files_json, status \
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending')",
        )
        .bind(&item.id)
        .bind(&batch.id)
        .bind(item.seq as i64)
        .bind(&item.source_path)
        .bind(&item.display_name)
        .bind(if item.is_album_dir { 1i64 } else { 0i64 })
        .bind(item.audio_files.len() as i64)
        .bind(manifest)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }

    let query = format!("{BATCH_SELECT} WHERE id = ?");
    let row = sqlx::query_as::<_, BatchRow>(&query)
        .bind(&batch.id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    LibraryImportBatch::try_from(row)
}

pub async fn get_batch(id: &str) -> Result<Option<LibraryImportBatch>, String> {
    get_batch_in(&DB, id).await
}

pub async fn get_batch_in(db: &SqlitePool, id: &str) -> Result<Option<LibraryImportBatch>, String> {
    let query = format!("{BATCH_SELECT} WHERE id = ?");
    let row = sqlx::query_as::<_, BatchRow>(&query)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    row.map(LibraryImportBatch::try_from).transpose()
}

pub async fn list_batches_for_user(
    user_id: &str,
    limit: u32,
) -> Result<Vec<LibraryImportBatch>, String> {
    list_batches_for_user_in(&DB, user_id, limit).await
}

/// The newest `limit` imports, and every older one that is not over or has songs that need their
/// listener.
pub async fn list_batches_for_user_in(
    db: &SqlitePool,
    user_id: &str,
    limit: u32,
) -> Result<Vec<LibraryImportBatch>, String> {
    let query = format!(
        "{BATCH_SELECT} WHERE user_id = ?1 AND ( \
             status IN ('queued', 'running', 'paused') \
             OR needs_decision_units > 0 OR failed_units > 0 \
             OR rowid IN (SELECT rowid FROM library_import_batches WHERE user_id = ?1 \
                          ORDER BY created_at DESC, rowid DESC LIMIT ?2)) \
         ORDER BY created_at DESC, rowid DESC"
    );
    let rows = sqlx::query_as::<_, BatchRow>(&query)
        .bind(user_id)
        .bind(i64::from(limit))
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    rows.into_iter().map(LibraryImportBatch::try_from).collect()
}

pub async fn get_active_batch_for_user_in(
    db: &SqlitePool,
    user_id: &str,
) -> Result<Option<LibraryImportBatch>, String> {
    let query = format!(
        "{BATCH_SELECT} WHERE user_id = ? AND status IN ('queued', 'running') \
         ORDER BY created_at DESC, rowid DESC LIMIT 1"
    );
    let row = sqlx::query_as::<_, BatchRow>(&query)
        .bind(user_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    row.map(LibraryImportBatch::try_from).transpose()
}

pub async fn get_latest_batch_for_user_in(
    db: &SqlitePool,
    user_id: &str,
) -> Result<Option<LibraryImportBatch>, String> {
    let query = format!(
        "{BATCH_SELECT} WHERE user_id = ? ORDER BY created_at DESC, rowid DESC LIMIT 1"
    );
    let row = sqlx::query_as::<_, BatchRow>(&query)
        .bind(user_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    row.map(LibraryImportBatch::try_from).transpose()
}

pub async fn update_batch_status_in(
    db: &SqlitePool,
    batch_id: &str,
    status: LibraryImportBatchStatus,
    error: Option<&str>,
) -> Result<Option<LibraryImportBatch>, String> {
    let finished_expr = if status.is_terminal() {
        "COALESCE(finished_at, datetime('now'))"
    } else {
        "NULL"
    };
    let sql = format!(
        "UPDATE library_import_batches \
         SET status = ?, error = ?, updated_at = datetime('now'), finished_at = {finished_expr} \
         WHERE id = ?"
    );
    sqlx::query(&sql)
        .bind(status.as_str())
        .bind(error)
        .bind(batch_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    get_batch_in(db, batch_id).await
}

/// Atomically transitions a batch's status from `from` to `to` if and only if
/// its current status equals `from`. Returns `true` when the transition occurred.
pub async fn transition_batch_status_in(
    db: &SqlitePool,
    batch_id: &str,
    from: LibraryImportBatchStatus,
    to: LibraryImportBatchStatus,
    error: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let finished_expr = if to.is_terminal() {
        "COALESCE(finished_at, datetime('now'))"
    } else {
        "NULL"
    };
    let sql = format!(
        "UPDATE library_import_batches \
         SET status = ?, error = ?, updated_at = datetime('now'), finished_at = {finished_expr} \
         WHERE id = ? AND status = ?"
    );
    let res = sqlx::query(&sql)
        .bind(to.as_str())
        .bind(error)
        .bind(batch_id)
        .bind(from.as_str())
        .execute(db)
        .await?;
    Ok(res.rows_affected() == 1)
}

/// Atomically cancels a batch only if it is still in `queued`, `running`, or `paused`.
/// Returns `Ok(Some(batch))` if cancelled, or `Ok(None)` if it was already terminal or missing.
pub async fn cancel_batch_cas_in(
    db: &SqlitePool,
    batch_id: &str,
) -> Result<Option<LibraryImportBatch>, String> {
    let res = sqlx::query(
        "UPDATE library_import_batches \
         SET status = 'cancelled', error = NULL, updated_at = datetime('now'), \
             finished_at = COALESCE(finished_at, datetime('now')) \
         WHERE id = ? AND status IN ('queued', 'running', 'paused')",
    )
    .bind(batch_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    if res.rows_affected() == 0 {
        return Ok(None);
    }
    get_batch_in(db, batch_id).await
}

pub async fn list_items_for_batch_in(
    db: &SqlitePool,
    batch_id: &str,
    status: Option<LibraryImportItemStatus>,
    limit: u32,
    offset: u32,
) -> Result<(Vec<LibraryImportItem>, u64), String> {
    let (rows, count): (Vec<ItemRow>, i64) = match status {
        Some(st) => {
            let count_val: (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM library_import_items WHERE batch_id = ? AND status = ?",
            )
            .bind(batch_id)
            .bind(st.as_str())
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())?;

            let query = format!(
                "{ITEM_SELECT} WHERE batch_id = ? AND status = ? ORDER BY seq ASC LIMIT ? OFFSET ?"
            );
            let rows = sqlx::query_as::<_, ItemRow>(&query)
                .bind(batch_id)
                .bind(st.as_str())
                .bind(i64::from(limit))
                .bind(i64::from(offset))
                .fetch_all(db)
                .await
                .map_err(|e| e.to_string())?;
            (rows, count_val.0)
        }
        None => {
            let count_val: (i64,) =
                sqlx::query_as("SELECT COUNT(*) FROM library_import_items WHERE batch_id = ?")
                    .bind(batch_id)
                    .fetch_one(db)
                    .await
                    .map_err(|e| e.to_string())?;

            let query =
                format!("{ITEM_SELECT} WHERE batch_id = ? ORDER BY seq ASC LIMIT ? OFFSET ?");
            let rows = sqlx::query_as::<_, ItemRow>(&query)
                .bind(batch_id)
                .bind(i64::from(limit))
                .bind(i64::from(offset))
                .fetch_all(db)
                .await
                .map_err(|e| e.to_string())?;
            (rows, count_val.0)
        }
    };
    let items = rows
        .into_iter()
        .map(LibraryImportItem::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    Ok((items, count.max(0) as u64))
}

pub async fn get_item_in(db: &SqlitePool, item_id: &str) -> Result<Option<LibraryImportItem>, String> {
    let query = format!("{ITEM_SELECT} WHERE id = ?");
    let row = sqlx::query_as::<_, ItemRow>(&query)
        .bind(item_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    row.map(LibraryImportItem::try_from).transpose()
}

pub async fn get_item_for_user_in(
    db: &SqlitePool,
    item_id: &str,
    user_id: &str,
    is_admin: bool,
) -> Result<Option<(LibraryImportBatch, LibraryImportItem)>, String> {
    let Some(item) = get_item_in(db, item_id).await? else {
        return Ok(None);
    };
    let Some(batch) = get_batch_in(db, &item.batch_id).await? else {
        return Ok(None);
    };
    if !is_admin && batch.user_id != user_id {
        return Ok(None);
    }
    Ok(Some((batch, item)))
}

pub(crate) async fn item_audio_files_in(
    db: &SqlitePool,
    item: &LibraryImportItem,
) -> Result<Option<Vec<ManifestFile>>, String> {
    let json: Option<String> = sqlx::query_scalar(
        "SELECT audio_files_json FROM library_import_items WHERE id = ? AND batch_id = ?",
    )
    .bind(&item.id)
    .bind(&item.batch_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    match json {
        Some(json) => serde_json::from_str(&json)
            .map(Some)
            .map_err(|e| e.to_string()),
        None if !item.is_album_dir => {
            let path = PathBuf::from(&item.source_path);
            let meta = tokio::fs::symlink_metadata(&path)
                .await
                .map_err(|e| e.to_string())?;
            Ok(Some(vec![ManifestFile {
                path,
                identity: FileId::of(&meta),
            }]))
        }
        None => Ok(None),
    }
}

pub async fn pending_audio_files_in(
    db: &SqlitePool,
    batch_id: &str,
) -> Result<Vec<PathBuf>, String> {
    let rows: Vec<(Option<String>, String, bool)> = sqlx::query_as(
        "SELECT audio_files_json, source_path, is_album_dir FROM library_import_items \
         WHERE batch_id = ? AND status = 'pending'",
    )
    .bind(batch_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for (json, source, album) in rows {
        if let Some(json) = json {
            let entries: Vec<ManifestFile> =
                serde_json::from_str(&json).map_err(|e| e.to_string())?;
            files.extend(entries.into_iter().map(|file| file.path));
        } else if !album {
            files.push(PathBuf::from(source));
        }
    }
    Ok(files)
}

pub async fn next_pending_items_in(
    db: &SqlitePool,
    batch_id: &str,
    limit: u32,
) -> Result<Vec<LibraryImportItem>, String> {
    let query = format!(
        "{ITEM_SELECT} WHERE batch_id = ? AND status = 'pending' AND EXISTS ( \
            SELECT 1 FROM library_import_batches b \
            WHERE b.id = library_import_items.batch_id AND b.status = 'running' \
         ) ORDER BY seq ASC LIMIT ?"
    );
    let rows = sqlx::query_as::<_, ItemRow>(&query)
        .bind(batch_id)
        .bind(i64::from(limit))
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    rows.into_iter().map(LibraryImportItem::try_from).collect()
}

/// Claim a chunk all at once. A concurrent pause, cancellation, or change to
/// even one item invalidates the entire selection.
pub async fn mark_items_importing_in(db: &SqlitePool, item_ids: &[String]) -> Result<bool, String> {
    if item_ids.is_empty() {
        return Ok(false);
    }
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    for id in item_ids {
        let claim = sqlx::query(
            "UPDATE library_import_items \
             SET status = 'importing', updated_at = datetime('now') \
             WHERE id = ? AND status = 'pending' AND EXISTS ( \
                 SELECT 1 FROM library_import_batches b \
                 WHERE b.id = library_import_items.batch_id AND b.status = 'running' \
             )",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        if claim.rows_affected() != 1 {
            tx.rollback().await.map_err(|e| e.to_string())?;
            return Ok(false);
        }
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(true)
}

/// Atomically claims a `needs_decision` or `failed` item for resolution by transitioning
/// it to `importing`. Returns `true` if this caller claimed the item.
pub async fn claim_item_for_resolve_in(
    db: &SqlitePool,
    item_id: &str,
) -> Result<bool, sqlx::Error> {
    let res = sqlx::query(
        "UPDATE library_import_items \
         SET status = 'importing', updated_at = datetime('now') \
         WHERE id = ? AND status IN ('needs_decision', 'failed')",
    )
    .bind(item_id)
    .execute(db)
    .await?;
    Ok(res.rows_affected() == 1)
}

/// Atomically dismisses a `needs_decision` or `failed` item and recalculates its parent
/// batch counters. Returns `Ok(None)` if the item was concurrently claimed or resolved.
pub async fn dismiss_item_cas_in(
    db: &SqlitePool,
    batch_id: &str,
    item_id: &str,
) -> Result<Option<(LibraryImportBatch, LibraryImportItem)>, String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let res = sqlx::query(
        "UPDATE library_import_items \
         SET status = 'dismissed', failure_json = NULL, choices_json = NULL, \
             updated_at = datetime('now') \
         WHERE id = ? AND batch_id = ? AND status IN ('needs_decision', 'failed')",
    )
    .bind(item_id)
    .bind(batch_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        tx.rollback().await.map_err(|e| e.to_string())?;
        return Ok(None);
    }

    recalc_batch_counters_tx(&mut tx, batch_id).await?;

    let batch_q = format!("{BATCH_SELECT} WHERE id = ?");
    let batch_row = sqlx::query_as::<_, BatchRow>(&batch_q)
        .bind(batch_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    let item_q = format!("{ITEM_SELECT} WHERE id = ?");
    let item_row = sqlx::query_as::<_, ItemRow>(&item_q)
        .bind(item_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(Some((
        LibraryImportBatch::try_from(batch_row)?,
        LibraryImportItem::try_from(item_row)?,
    )))
}

/// Resets specific `importing` items back to `pending` (e.g. when a register chunk stops
/// mid-fallback due to pause or cancel).
pub async fn reset_items_to_pending_in(
    db: &SqlitePool,
    item_ids: &[String],
) -> Result<u64, String> {
    if item_ids.is_empty() {
        return Ok(0);
    }
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let mut updated = 0u64;
    for id in item_ids {
        let res = sqlx::query(
            "UPDATE library_import_items \
             SET status = 'pending', updated_at = datetime('now') \
             WHERE id = ? AND status = 'importing'",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        updated += res.rows_affected();
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(updated)
}

/// Lets the items of a running batch that nobody could look up wait once more. None when it has
/// none.
pub async fn reset_refused_lookups_in(
    db: &SqlitePool,
    batch_id: &str,
) -> Result<Option<LibraryImportBatch>, String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let res = sqlx::query(
        "UPDATE library_import_items \
         SET status = 'pending', failure_json = NULL, updated_at = datetime('now') \
         WHERE batch_id = ? AND status = 'failed' \
           AND json_extract(failure_json, '$.code') = ? \
           AND EXISTS (SELECT 1 FROM library_import_batches b \
                       WHERE b.id = library_import_items.batch_id AND b.status = 'running')",
    )
    .bind(batch_id)
    .bind(FailureCode::ImportLookupFailed.as_str())
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    if res.rows_affected() == 0 {
        return Ok(None);
    }
    recalc_batch_counters_tx(&mut tx, batch_id).await?;
    let batch = sqlx::query_as::<_, BatchRow>(&format!("{BATCH_SELECT} WHERE id = ?"))
        .bind(batch_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    LibraryImportBatch::try_from(batch).map(Some)
}

pub async fn reset_importing_items_for_batch_in(
    db: &SqlitePool,
    batch_id: &str,
    exclude_item_ids: &[String],
) -> Result<u64, String> {
    if exclude_item_ids.is_empty() {
        let res = sqlx::query(
            "UPDATE library_import_items \
             SET status = 'pending', updated_at = datetime('now') \
             WHERE batch_id = ? AND status = 'importing'",
        )
        .bind(batch_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        return Ok(res.rows_affected());
    }

    let placeholders = vec!["?"; exclude_item_ids.len()].join(", ");
    let sql = format!(
        "UPDATE library_import_items \
         SET status = 'pending', updated_at = datetime('now') \
         WHERE batch_id = ? AND status = 'importing' AND id NOT IN ({placeholders})"
    );
    let mut query = sqlx::query(&sql).bind(batch_id);
    for id in exclude_item_ids {
        query = query.bind(id);
    }
    let res = query.execute(db).await.map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

async fn recalc_batch_counters_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    batch_id: &str,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE library_import_batches \
         SET \
             completed_units = (SELECT COUNT(*) FROM library_import_items WHERE batch_id = ? AND status NOT IN ('pending', 'importing')), \
             imported_units = (SELECT COUNT(*) FROM library_import_items WHERE batch_id = ? AND status = 'imported'), \
             needs_decision_units = (SELECT COUNT(*) FROM library_import_items WHERE batch_id = ? AND status = 'needs_decision'), \
             skipped_units = (SELECT COUNT(*) FROM library_import_items WHERE batch_id = ? AND status = 'skipped_duplicate'), \
             failed_units = (SELECT COUNT(*) FROM library_import_items WHERE batch_id = ? AND status = 'failed'), \
             updated_at = datetime('now') \
         WHERE id = ?",
    )
    .bind(batch_id)
    .bind(batch_id)
    .bind(batch_id)
    .bind(batch_id)
    .bind(batch_id)
    .bind(batch_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Atomically updates an item's status/outcome and recalculates the parent batch's
/// aggregate counters from `library_import_items` so counters never drift.
pub async fn update_item_result_in(
    db: &SqlitePool,
    batch_id: &str,
    item_id: &str,
    status: LibraryImportItemStatus,
    skip_kind: Option<&str>,
    failure: Option<&Failure>,
    choices: Option<&MatchChoices>,
) -> Result<(LibraryImportBatch, LibraryImportItem), String> {
    update_item_result_with_remaining_in(
        db, batch_id, item_id, status, skip_kind, failure, choices, None,
    )
    .await
}

/// A partial import must never offer the files already imported on a retry.
/// Persist the remaining selection in the same transaction as the outcome.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn update_item_result_with_remaining_in(
    db: &SqlitePool,
    batch_id: &str,
    item_id: &str,
    status: LibraryImportItemStatus,
    skip_kind: Option<&str>,
    failure: Option<&Failure>,
    choices: Option<&MatchChoices>,
    remaining: Option<&[ManifestFile]>,
) -> Result<(LibraryImportBatch, LibraryImportItem), String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let updated = update_item_result_with_remaining_tx(
        &mut tx, batch_id, item_id, status, skip_kind, failure, choices, remaining,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(updated)
}

/// A move also needs to save its pending Navidrome transfers before commit.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn update_item_result_with_remaining_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    batch_id: &str,
    item_id: &str,
    status: LibraryImportItemStatus,
    skip_kind: Option<&str>,
    failure: Option<&Failure>,
    choices: Option<&MatchChoices>,
    remaining: Option<&[ManifestFile]>,
) -> Result<(LibraryImportBatch, LibraryImportItem), String> {
    let failure_json = failure
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())?;
    let choices_json = choices
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())?;

    let updated = sqlx::query(
        "UPDATE library_import_items \
         SET status = ?, skip_kind = ?, failure_json = ?, choices_json = ?, \
             updated_at = datetime('now') \
         WHERE id = ? AND batch_id = ?",
    )
    .bind(status.as_str())
    .bind(skip_kind)
    .bind(failure_json)
    .bind(choices_json)
    .bind(item_id)
    .bind(batch_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    if updated.rows_affected() != 1 {
        return Err("The import item no longer belongs to this batch.".into());
    }

    if let Some(files) = remaining {
        let single_path = match files {
            [] => return Err("Cannot retry an empty import".into()),
            [file] => Some(file.path.to_string_lossy().into_owned()),
            _ => None,
        };
        let single_name = match files {
            [file] => file
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned()),
            _ => None,
        };
        sqlx::query(
            "UPDATE library_import_items SET audio_files_json = ?, file_count = ?, \
             source_path = COALESCE(?, source_path), display_name = CASE WHEN is_album_dir THEN COALESCE(?, display_name) ELSE display_name END, \
             is_album_dir = ? WHERE id = ? AND batch_id = ?",
        )
        .bind(serde_json::to_string(files).map_err(|e| e.to_string())?)
        .bind(files.len() as i64)
        .bind(single_path)
        .bind(single_name)
        .bind(files.len() > 1)
        .bind(item_id)
        .bind(batch_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;
    }

    recalc_batch_counters_tx(tx, batch_id).await?;

    let batch_q = format!("{BATCH_SELECT} WHERE id = ?");
    let batch_row = sqlx::query_as::<_, BatchRow>(&batch_q)
        .bind(batch_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;

    let item_q = format!("{ITEM_SELECT} WHERE id = ?");
    let item_row = sqlx::query_as::<_, ItemRow>(&item_q)
        .bind(item_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;

    Ok((
        LibraryImportBatch::try_from(batch_row)?,
        LibraryImportItem::try_from(item_row)?,
    ))
}

/// Resets any batches left `running` or `queued` by a previous server process to `paused`,
/// resets `importing` items on active/paused batches to `pending`, and recovers `importing`
/// items on terminal batches (`completed`, `cancelled`, `failed`) to `needs_decision` so no item
/// is ever orphaned. The counters of all these batches are recalculated.
pub async fn recover_interrupted_in(db: &SqlitePool) -> Result<(u64, u64), String> {
    // The lock comes first: a read before a write fails at once when another task writes between.
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;

    let changed: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT batch_id FROM library_import_items WHERE status = 'importing'",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let active_items_res = sqlx::query(
        "UPDATE library_import_items \
         SET status = 'pending', updated_at = datetime('now') \
         WHERE status = 'importing' \
           AND batch_id IN (SELECT id FROM library_import_batches WHERE status IN ('running', 'queued', 'paused'))",
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let terminal_items_res = sqlx::query(
        "UPDATE library_import_items \
         SET status = 'needs_decision', updated_at = datetime('now') \
         WHERE status = 'importing' \
           AND batch_id IN (SELECT id FROM library_import_batches WHERE status IN ('completed', 'cancelled', 'failed'))",
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    for batch_id in &changed {
        recalc_batch_counters_tx(&mut tx, batch_id).await?;
    }

    let batches_res = sqlx::query(
        "UPDATE library_import_batches \
         SET status = 'paused', updated_at = datetime('now') \
         WHERE status IN ('running', 'queued')",
    )
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok((
        batches_res.rows_affected(),
        active_items_res.rows_affected() + terminal_items_res.rows_affected(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::test_util::behind_a_writer;

    async fn library(dir: &tempfile::TempDir) -> (SqlitePool, String) {
        let db = crate::db::test_db::migrated_file(dir.path()).await;
        let folder = crate::core::folder_of(&db, "alice").await;
        (db, folder)
    }

    async fn batch((db, folder): &(SqlitePool, String), id: &str, items: usize) {
        let batch = NewLibraryImportBatch {
            id: id.into(),
            user_id: "alice".into(),
            target_folder_id: folder.clone(),
            target_path: "/music/alice".into(),
            source_path: "/music/alice".into(),
            mode: LibraryImportMode::TagInPlace,
            status: LibraryImportBatchStatus::Running,
            total_units: items as u64,
            total_files: items as u64,
            already_indexed_files: 0,
            origin: LibraryImportOrigin::Ui,
        };
        let items: Vec<_> = (0..items)
            .map(|seq| NewLibraryImportItem {
                id: format!("{id}-{seq}"),
                seq: seq as u64,
                source_path: format!("/music/alice/{seq}.flac"),
                display_name: format!("{seq}.flac"),
                is_album_dir: false,
                audio_files: vec![],
            })
            .collect();
        create_batch_with_items_in(db, &batch, &items)
            .await
            .unwrap();
    }

    async fn ends(db: &SqlitePool, batch: &str, item: &str, status: LibraryImportItemStatus) {
        update_item_result_in(db, batch, item, status, None, None, None)
            .await
            .unwrap();
    }

    // Other startup tasks already write. The recovery reads first, so a plain BEGIN fails here.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_interrupted_import_is_recovered_while_another_startup_task_writes() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(&dir).await;
        batch(&library, "b1", 0).await;
        let (db, _) = library;

        let recovered = behind_a_writer(&db, {
            let db = db.clone();
            async move { recover_interrupted_in(&db).await }
        })
        .await;

        assert_eq!(recovered, Ok((1, 0)));
        let batch = get_batch_in(&db, "b1").await.unwrap().unwrap();
        assert_eq!(batch.status, LibraryImportBatchStatus::Paused);
    }

    #[tokio::test]
    async fn a_restart_while_a_song_is_tried_again_does_not_leave_it_among_the_open_ones() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(&dir).await;
        batch(&library, "b1", 3).await;
        let (db, _) = library;
        ends(&db, "b1", "b1-0", LibraryImportItemStatus::Imported).await;
        ends(&db, "b1", "b1-1", LibraryImportItemStatus::Failed).await;
        assert!(claim_item_for_resolve_in(&db, "b1-1").await.unwrap());

        recover_interrupted_in(&db).await.unwrap();

        let batch = get_batch_in(&db, "b1").await.unwrap().unwrap();
        let counted = (
            batch.completed_units,
            batch.imported_units,
            batch.failed_units,
        );
        assert_eq!(counted, (1, 1, 0));
        let failed = Some(LibraryImportItemStatus::Failed);
        let (_, listed) = list_items_for_batch_in(&db, "b1", failed, 50, 0)
            .await
            .unwrap();
        assert_eq!(listed, 0);
    }

    #[tokio::test]
    async fn an_old_import_stays_on_the_list_as_long_as_it_is_not_over_or_needs_its_listener() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(&dir).await;
        let db = &library.0;
        for id in ["over", "open", "paused", "new-1", "new-2"] {
            batch(&library, id, 1).await;
            let (item, status) = match id {
                "open" => (LibraryImportItemStatus::NeedsDecision, "completed"),
                "paused" => (LibraryImportItemStatus::Pending, "paused"),
                _ => (LibraryImportItemStatus::Imported, "completed"),
            };
            ends(db, id, &format!("{id}-0"), item).await;
            sqlx::query("UPDATE library_import_batches SET status = ? WHERE id = ?")
                .bind(status)
                .bind(id)
                .execute(db)
                .await
                .unwrap();
        }

        let listed = list_batches_for_user_in(db, "alice", 2).await.unwrap();
        let ids: Vec<&str> = listed.iter().map(|batch| batch.id.as_str()).collect();
        assert_eq!(ids, ["new-2", "new-1", "paused", "open"]);
    }
}
