use crate::models;
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use super::{failure_error, refusal_error, server_error};
use crate::folder_policy::FolderAdminView;
#[cfg(feature = "server")]
use crate::folder_policy::{
    canonical_folder_path, check_folder_path, check_folder_update, FolderRefusal, PolicyRows,
};
#[cfg(feature = "server")]
use crate::models::folder_root::FolderRoot;
#[cfg(feature = "server")]
use crate::AdminSession;
#[cfg(feature = "server")]
use crate::AuthSession;
#[cfg(feature = "server")]
use std::path::{Path, PathBuf};

#[cfg(feature = "server")]
async fn canonical_folder_path_async(path: PathBuf) -> Result<PathBuf, ServerFnError> {
    tokio::task::spawn_blocking(move || canonical_folder_path(&path))
        .await
        .map_err(|e| server_error(format!("Failed to resolve folder path: {e}")))?
        .map_err(|e| refusal_error(FolderRefusal::Path(e)))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavidromeLibraryWarningDto {
    pub default_library_path: String,
    pub overlapping_user_paths: Vec<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserLibrarySyncEntryDto {
    pub user_id: String,
    pub username: String,
    pub folder_path: String,
    pub navidrome_library_id: Option<i64>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavidromeLibrarySyncReportDto {
    pub has_admin: bool,
    pub entries: Vec<UserLibrarySyncEntryDto>,
    pub warning: Option<NavidromeLibraryWarningDto>,
}

/// Returns the caller's single personal library folder (as a 0- or 1-element list
/// for simple UI consumption).
#[get("/api/folders", auth: AuthSession)]
pub async fn get_user_folders() -> Result<Vec<models::folder::Folder>, ServerFnError> {
    crate::core::folders::list(&auth.0)
        .await
        .map_err(failure_error)
}

/// Returns the caller's single personal library folder, if configured.
#[get("/api/folder", auth: AuthSession)]
pub async fn get_user_folder() -> Result<Option<models::folder::Folder>, ServerFnError> {
    models::folder::Folder::get_for_user(&auth.0.user_id)
        .await
        .map_err(server_error)
}

/// Creates (if none exists) or updates the caller's single personal library folder.
#[post("/api/folders", auth: AuthSession)]
pub async fn create_user_folder(
    name: String,
    path: String,
    expected_user_id: Option<String>,
) -> Result<models::folder::Folder, ServerFnError> {
    super::check_account(&auth.0.user_id, expected_user_id.as_deref())?;
    let name = name.trim();
    if name.is_empty() {
        return Err(refusal_error("Folder name cannot be empty"));
    }
    let path = path.trim();
    let candidate = canonical_folder_path_async(PathBuf::from(path)).await?;

    // Pre-check folder policy outside any write transaction so invalid/unauthorized
    // paths never create directories on disk and filesystem I/O never runs inside
    // `BEGIN IMMEDIATE`.
    let pre_existing = sqlx::query_as::<_, models::folder::Folder>(
        "SELECT * FROM folders WHERE user_id = ? LIMIT 1",
    )
    .bind(&auth.0.user_id)
    .fetch_optional(&*crate::db::DB)
    .await
    .map_err(server_error)?;

    let pre_rows = PolicyRows::load().await.map_err(server_error)?;
    let (pre_folders, pre_roots) = pre_rows.inputs();
    match pre_existing.as_ref() {
        Some(existing) => {
            check_folder_update(&candidate, &existing.path, &auth.0, &pre_folders, &pre_roots)
        }
        None => check_folder_path(&candidate, &auth.0, &pre_folders, &pre_roots),
    }
    .map_err(refusal_error)?;

    let created_by_this_request = create_leaf_dir_if_missing(&candidate)
        .await
        .map_err(|e| server_error(format!("Failed to create directory: {}", e)))?;
    let created = match canonical_folder_path_async(candidate.clone()).await {
        Ok(c) if c == candidate => c,
        Ok(_) => {
            if created_by_this_request {
                cleanup_unowned_empty_dir(&candidate).await;
            }
            return Err(refusal_error(FolderRefusal::Changed));
        }
        Err(err) => {
            if created_by_this_request {
                cleanup_unowned_empty_dir(&candidate).await;
            }
            return Err(err);
        }
    };

    // Pure SQLite critical section: re-verify policy under BEGIN IMMEDIATE, persist,
    // and commit. Any cleanup of a newly created empty directory happens after the
    // transaction ends.
    let tx_outcome: Result<models::folder::Folder, ServerFnError> = async {
        let mut tx = crate::db::DB
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(server_error)?;

        let existing = sqlx::query_as::<_, models::folder::Folder>(
            "SELECT * FROM folders WHERE user_id = ? LIMIT 1",
        )
        .bind(&auth.0.user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(server_error)?;

        let rows = PolicyRows::load_tx(&mut tx).await.map_err(server_error)?;
        let (folders, roots) = rows.inputs();
        if let Err(refusal) = match existing.as_ref() {
            Some(existing) => {
                check_folder_update(&created, &existing.path, &auth.0, &folders, &roots)
            }
            None => check_folder_path(&created, &auth.0, &folders, &roots),
        } {
            let _ = tx.rollback().await;
            return Err(refusal_error(refusal));
        }

        let folder_res = if let Some(existing) = existing {
            sqlx::query_as::<_, models::folder::Folder>(
                "UPDATE folders SET name = ?, path = ? WHERE id = ? AND user_id = ? RETURNING *",
            )
            .bind(name)
            .bind(path_str(&created))
            .bind(&existing.id)
            .bind(&auth.0.user_id)
            .fetch_one(&mut *tx)
            .await
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            sqlx::query_as::<_, models::folder::Folder>(
                "INSERT INTO folders (id, user_id, name, path) VALUES (?, ?, ?, ?) RETURNING *",
            )
            .bind(&id)
            .bind(&auth.0.user_id)
            .bind(name)
            .bind(path_str(&created))
            .fetch_one(&mut *tx)
            .await
        };

        let folder = match folder_res {
            Ok(folder) => folder,
            Err(e) => {
                let _ = tx.rollback().await;
                return Err(server_error(e));
            }
        };

        tx.commit().await.map_err(server_error)?;
        Ok(folder)
    }
    .await;

    let folder = match tx_outcome {
        Ok(folder) => folder,
        Err(err) => {
            if created_by_this_request {
                cleanup_unowned_empty_dir(&candidate).await;
            }
            return Err(err);
        }
    };

    crate::core::navidrome_libraries::request_library_sync();
    crate::core::soulseek_setup::policy_changed().await;
    crate::events::notify_user(
        &auth.0.id(),
        &[shared::events::StateDomain::Settings],
        None,
        Some(folder.id.clone()),
    );
    Ok(folder)
}

#[cfg(feature = "server")]
async fn create_leaf_dir_if_missing(path: &Path) -> Result<bool, std::io::Error> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }
    match tokio::fs::create_dir(path).await {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(feature = "server")]
async fn cleanup_unowned_empty_dir(path: &Path) {
    let Some(path_str) = path.to_str() else {
        return;
    };
    let owned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM folders WHERE path = ?")
        .bind(path_str)
        .fetch_one(&*crate::db::DB)
        .await
        .unwrap_or(1);
    if owned == 0 {
        let _ = tokio::fs::remove_dir(path).await;
    }
}

#[cfg(feature = "server")]
fn path_str(path: &Path) -> &str {
    path.to_str().expect("canonical paths are UTF-8")
}

#[put("/api/folders/update", auth: AuthSession)]
pub async fn update_folder(
    folder_id: String,
    name: String,
    path: String,
) -> Result<(), ServerFnError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(refusal_error("Folder name cannot be empty"));
    }
    let path = path.trim();
    let candidate = canonical_folder_path_async(PathBuf::from(path)).await?;

    // Pre-check ownership and folder policy outside any write transaction.
    let pre_existing = sqlx::query_as::<_, models::folder::Folder>(
        "SELECT * FROM folders WHERE id = ? AND user_id = ?",
    )
    .bind(&folder_id)
    .bind(&auth.0.user_id)
    .fetch_optional(&*crate::db::DB)
    .await
    .map_err(server_error)?
    .ok_or_else(|| {
        failure_error(shared::failure::Failure::new(
            shared::failure::FailureCode::UnknownHandle,
            shared::failure::Stage::Input,
            shared::failure::RetryAdvice::NotRetryable,
            "Folder not found",
        ))
    })?;

    let pre_rows = PolicyRows::load().await.map_err(server_error)?;
    let (pre_folders, pre_roots) = pre_rows.inputs();
    check_folder_update(&candidate, &pre_existing.path, &auth.0, &pre_folders, &pre_roots)
        .map_err(refusal_error)?;

    let created_by_this_request = create_leaf_dir_if_missing(&candidate)
        .await
        .map_err(|e| server_error(format!("Failed to create directory: {}", e)))?;
    let created = match canonical_folder_path_async(candidate.clone()).await {
        Ok(c) if c == candidate => c,
        Ok(_) => {
            if created_by_this_request {
                cleanup_unowned_empty_dir(&candidate).await;
            }
            return Err(refusal_error(FolderRefusal::Changed));
        }
        Err(err) => {
            if created_by_this_request {
                cleanup_unowned_empty_dir(&candidate).await;
            }
            return Err(err);
        }
    };

    // Pure SQLite critical section: re-verify ownership and policy under BEGIN IMMEDIATE,
    // execute UPDATE, and commit. Cleanup runs outside the transaction if anything fails.
    let tx_outcome: Result<(), ServerFnError> = async {
        let mut tx = crate::db::DB
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(server_error)?;

        let existing = match sqlx::query_as::<_, models::folder::Folder>(
            "SELECT * FROM folders WHERE id = ? AND user_id = ?",
        )
        .bind(&folder_id)
        .bind(&auth.0.user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(server_error)?
        {
            Some(existing) => existing,
            None => {
                let _ = tx.rollback().await;
                return Err(failure_error(shared::failure::Failure::new(
                    shared::failure::FailureCode::UnknownHandle,
                    shared::failure::Stage::Input,
                    shared::failure::RetryAdvice::NotRetryable,
                    "Folder not found",
                )));
            }
        };

        let rows = PolicyRows::load_tx(&mut tx).await.map_err(server_error)?;
        let (folders, roots) = rows.inputs();
        if let Err(refusal) =
            check_folder_update(&created, &existing.path, &auth.0, &folders, &roots)
        {
            let _ = tx.rollback().await;
            return Err(refusal_error(refusal));
        }

        if let Err(e) =
            sqlx::query("UPDATE folders SET name = ?, path = ? WHERE id = ? AND user_id = ?")
                .bind(name)
                .bind(path_str(&created))
                .bind(&folder_id)
                .bind(&auth.0.user_id)
                .execute(&mut *tx)
                .await
        {
            let _ = tx.rollback().await;
            return Err(server_error(e));
        }

        tx.commit().await.map_err(server_error)?;
        Ok(())
    }
    .await;

    if let Err(err) = tx_outcome {
        if created_by_this_request {
            cleanup_unowned_empty_dir(&candidate).await;
        }
        return Err(err);
    }

    crate::core::navidrome_libraries::request_library_sync();
    crate::core::soulseek_setup::policy_changed().await;
    crate::events::notify_user(
        &auth.0.id(),
        &[shared::events::StateDomain::Settings],
        None,
        Some(folder_id),
    );
    Ok(())
}

#[delete("/api/folders/delete", auth: AuthSession)]
pub async fn delete_folder(folder_id: String) -> Result<(), ServerFnError> {
    crate::core::folders::delete(&auth.0, &folder_id)
        .await
        .map_err(failure_error)?;
    crate::core::soulseek_setup::policy_changed().await;
    crate::events::notify_user(
        &auth.0.id(),
        &[shared::events::StateDomain::Settings],
        None,
        Some(folder_id),
    );
    Ok(())
}

#[get("/api/folders/admin", _: AdminSession)]
pub async fn get_folder_admin() -> Result<FolderAdminView, ServerFnError> {
    PolicyRows::load()
        .await
        .map(PolicyRows::admin_view)
        .map_err(server_error)
}

/// Deletes any user's folder, so an admin can clear one that blocks others.
/// Only the folder entry goes; its files stay on disk.
#[delete("/api/folders/admin/delete", _: AdminSession)]
pub async fn delete_any_folder(folder_id: String) -> Result<(), ServerFnError> {
    models::folder::Folder::delete(&folder_id)
        .await
        .map_err(server_error)?;
    crate::core::soulseek_setup::policy_changed().await;
    crate::events::notify_all_users(&[shared::events::StateDomain::Settings], None);
    Ok(())
}

#[post("/api/folders/roots", _: AdminSession)]
pub async fn add_folder_root(path: String) -> Result<(), ServerFnError> {
    let canonical = canonical_folder_path_async(PathBuf::from(path.trim())).await?;
    FolderRoot::add(path_str(&canonical))
        .await
        .map_err(server_error)?;
    crate::events::notify_all_users(&[shared::events::StateDomain::Settings], None);
    Ok(())
}

#[delete("/api/folders/roots", _: AdminSession)]
pub async fn remove_folder_root(path: String) -> Result<(), ServerFnError> {
    FolderRoot::remove(path.trim())
        .await
        .map_err(server_error)?;
    crate::events::notify_all_users(&[shared::events::StateDomain::Settings], None);
    Ok(())
}

#[post("/api/admin/navidrome/sync-libraries", _: AdminSession)]
pub async fn sync_navidrome_libraries() -> Result<NavidromeLibrarySyncReportDto, ServerFnError> {
    let report = crate::core::navidrome_libraries::sync_all_user_libraries().await;
    crate::events::notify_all_users(
        &[
            shared::events::StateDomain::Settings,
            shared::events::StateDomain::Library,
        ],
        None,
    );
    Ok(NavidromeLibrarySyncReportDto {
        has_admin: report.has_admin,
        entries: report
            .entries
            .into_iter()
            .map(|e| UserLibrarySyncEntryDto {
                user_id: e.user_id,
                username: e.username,
                folder_path: e.folder_path,
                navidrome_library_id: e.navidrome_library_id,
                status: e.status,
            })
            .collect(),
        warning: report.warning.map(|w| NavidromeLibraryWarningDto {
            default_library_path: w.default_library_path,
            overlapping_user_paths: w.overlapping_user_paths,
            message: w.message,
        }),
    })
}

#[get("/api/admin/navidrome/library-warning", _: AdminSession)]
pub async fn get_navidrome_library_warning(
) -> Result<Option<NavidromeLibraryWarningDto>, ServerFnError> {
    Ok(crate::core::navidrome_libraries::inspect_library_warning()
        .await
        .map(|w| NavidromeLibraryWarningDto {
            default_library_path: w.default_library_path,
            overlapping_user_paths: w.overlapping_user_paths,
            message: w.message,
        }))
}
