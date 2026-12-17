//! Automatic per-user Navidrome library provisioning and overlap detection.
//!
//! Hardlink track sharing requires per-user Navidrome libraries so a file
//! hardlinked into `/music/alice` and `/music/bob` is indexed once per user
//! rather than duplicated inside a single parent `/music` library.

use crate::auth::UserId;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::db::DB;
use crate::models::folder::Folder;
use crate::models::legacy_folder::LegacyFolder;
use crate::models::navidrome_library::NavidromeLibraryRow;
use serde::{Deserialize, Serialize};
use soulbeet::navidrome::models::{NavidromeLibrary, NavidromeUserInfo};
use soulbeet::navidrome::NavidromeClient;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, Notify};
use tracing::{info, warn};

/// Actionable health warning when Navidrome's default library (ID 1) is an
/// ancestor of user library folders (e.g. Library 1 = `/music` while users live
/// at `/music/alice` and `/music/bob`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavidromeLibraryWarning {
    pub default_library_path: String,
    pub overlapping_user_paths: Vec<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserLibrarySyncEntry {
    pub user_id: String,
    pub username: String,
    pub folder_path: String,
    pub navidrome_library_id: Option<i64>,
    pub status: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavidromeLibrarySyncReport {
    pub has_admin: bool,
    pub entries: Vec<UserLibrarySyncEntry>,
    pub warning: Option<NavidromeLibraryWarning>,
}

/// Finds a Navidrome admin client (verified by `GET /api/library` succeeding with 200),
/// preferring the dedicated Navidrome admin service account when configured and falling back
/// to linked Navidrome users for single-user installs.
/// A successful lookup with no admin waits for the next link. A failed
/// lookup should be retried even when no further account changes arrive.
async fn find_admin_client_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
) -> Result<Option<(Arc<NavidromeClient>, Vec<NavidromeLibrary>)>, ()> {
    let mut failed = false;
    match navidrome.navidrome_admin().await {
        Ok(Some((admin_name, client))) => match client.list_libraries().await {
            Ok(Some(libs)) => {
                crate::core::scan::SCAN_ROLES.learn(
                    &crate::core::scan::service_admin_user_id(),
                    &client,
                    true,
                    std::time::Instant::now(),
                );
                return Ok(Some((client, libs)));
            }
            Ok(None) => {
                warn!(
                    "Configured Navidrome admin service account '{admin_name}' is not permitted to list libraries"
                );
            }
            Err(e) => {
                failed = true;
                warn!(
                    "Could not query Navidrome libraries as service admin '{admin_name}': {e}"
                );
            }
        },
        Ok(None) => {}
        Err(e) => {
            failed = true;
            warn!("Could not load Navidrome admin service account: {e}");
        }
    }

    // A verified proxy login can be connected without a stored password.
    // Navidrome still has to authorize the library list for every candidate.
    let linked = sqlx::query_as::<_, (String, String)>(
        "SELECT id, username FROM users WHERE navidrome_token IS NOT NULL OR navidrome_status = ?",
    )
    .bind(shared::system::NavidromeStatus::Connected.as_str())
    .fetch_all(db)
    .await
    .map_err(|e| {
        warn!("Could not list linked accounts during Navidrome library sync: {e}");
    })?;
    for (id, username) in linked {
        let uid = UserId::new(&id);
        let client = match navidrome.navidrome_of(&uid).await {
            Ok(client) => client,
            Err(e) => {
                failed = true;
                warn!("Could not load Navidrome client for {username}: {e}");
                continue;
            }
        };
        match client.list_libraries().await {
            Ok(Some(libs)) => return Ok(Some((client, libs))),
            Ok(None) => continue,
            Err(e) => {
                failed = true;
                warn!("Could not query Navidrome libraries as {username}: {e}");
            }
        }
    }
    if failed {
        Err(())
    } else {
        Ok(None)
    }
}

/// Resolves the effective `(local_mount_root, navidrome_mount_root, default_library_local_root)`
/// triple from `local_music_root` (`NAVIDROME_MUSIC_PATH`), Navidrome's Library 1 path
/// (`default_lib_path`), an optional target `local_path_hint`, and known `legacy_paths`.
///
/// Detects when Library 1 points to a subfolder inside the shared music mount (e.g. `_default`,
/// `common`, etc.) while `NAVIDROME_MUSIC_PATH` points to the mount root itself.
pub(crate) fn infer_mount_root_pair(
    local_music_root: &Path,
    default_lib_path: &Path,
    local_path_hint: Option<&Path>,
    legacy_paths: &[PathBuf],
) -> (PathBuf, PathBuf, PathBuf) {
    let mut eff_local = local_music_root.to_path_buf();
    let mut eff_navi = default_lib_path.to_path_buf();
    let default_seg = OsStr::new("_default");

    // Strip matching trailing components (such as `_default` or `common` when both sides end in
    // the same subfolder, or when `local_path_hint` lives in a sibling directory above `eff_local`)
    // to recover the true container mount-root pair.
    while eff_local.file_name().is_some()
        && eff_local.file_name() == eff_navi.file_name()
        && eff_local
            .parent()
            .is_some_and(|p| !p.as_os_str().is_empty() && p != Path::new("/"))
        && eff_navi
            .parent()
            .is_some_and(|p| !p.as_os_str().is_empty() && p != Path::new("/"))
    {
        if eff_local.file_name() == Some(default_seg)
            || local_path_hint.is_some_and(|lp| lp.strip_prefix(&eff_local).is_err())
        {
            eff_local.pop();
            eff_navi.pop();
        } else {
            break;
        }
    }

    // Also allow popping when both end in the same subfolder and one parent is `/`
    // (e.g. `/data/music/_default` <-> `/music/_default`).
    if eff_local.file_name().is_some()
        && eff_local.file_name() == eff_navi.file_name()
        && eff_local.parent().is_some_and(|p| !p.as_os_str().is_empty())
        && eff_navi.parent().is_some_and(|p| !p.as_os_str().is_empty())
        && (eff_local.file_name() == Some(default_seg)
            || local_path_hint.is_some_and(|lp| lp.strip_prefix(&eff_local).is_err()))
    {
        if let (Some(lp), Some(np)) = (eff_local.parent(), eff_navi.parent()) {
            if lp != Path::new("/") && np != Path::new("/") {
                eff_local = lp.to_path_buf();
                eff_navi = np.to_path_buf();
            }
        }
    }

    // Detect when Library 1 points to a subfolder of the mount root (e.g. `/music/_default`,
    // `/media/music/common`, `/music/common`, or `/srv/media/common`) while `NAVIDROME_MUSIC_PATH`
    // points to the mount root (`/data/music`, `/music`):
    // 1. Literal `_default` leaf
    // 2. Navidrome parent directory name matches local mount root name (e.g. `/media/music/common`
    //    vs `/music`)
    // 3. `eff_local/<leaf>` is recorded in `legacy_folders`
    // 4. `eff_local/<leaf>` exists locally as a directory (and leaf name differs from mount name)
    if let (Some(leaf), Some(parent)) = (
        eff_navi.file_name().map(OsStr::to_os_string),
        eff_navi
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && *p != Path::new("/"))
            .map(Path::to_path_buf),
    ) {
        let local_name = eff_local.file_name();
        let leaf_differs = local_name != Some(leaf.as_os_str());
        let candidate_local = eff_local.join(&leaf);
        let is_default_subfolder = (leaf == default_seg && leaf_differs)
            || (leaf_differs && local_name.is_some() && parent.file_name() == local_name)
            || legacy_paths.iter().any(|lp| lp == &candidate_local)
            || (leaf_differs && candidate_local.is_dir());

        if is_default_subfolder {
            return (eff_local, parent, candidate_local);
        }
    }

    (eff_local, eff_navi, local_music_root.to_path_buf())
}

/// Maps a local Soulbeet folder path into Navidrome's container path space.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn map_local_to_navidrome_path(
    local_path: &Path,
    local_music_root: Option<&Path>,
    default_lib_path: Option<&Path>,
) -> String {
    map_local_to_navidrome_path_with_legacy(local_path, local_music_root, default_lib_path, &[])
}

pub(crate) fn map_local_to_navidrome_path_with_legacy(
    local_path: &Path,
    local_music_root: Option<&Path>,
    default_lib_path: Option<&Path>,
    legacy_paths: &[PathBuf],
) -> String {
    if let (Some(local_root), Some(navi_root)) = (local_music_root, default_lib_path) {
        let (eff_local, eff_navi, _) =
            infer_mount_root_pair(local_root, navi_root, Some(local_path), legacy_paths);

        if let Ok(rel) = local_path.strip_prefix(&eff_local) {
            let mapped = if rel.as_os_str().is_empty() {
                eff_navi
            } else {
                eff_navi.join(rel)
            };
            if let Some(s) = mapped.to_str() {
                return s.trim_end_matches('/').to_string();
            }
        }
    }
    local_path
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string()
}

/// Computes the target Navidrome library IDs for a non-admin user without ever
/// revoking legacy libraries while unmigrated `legacy_folders` exist or revoking
/// custom extra libraries (such as Audiobooks).
///
/// - If the user has NO unmigrated `legacy_folders` and currently only has Library 1
///   (`[1]`), switches `[1]` -> `[personal_lib_id]`.
/// - If `detach_default_library` is true and no unmigrated `legacy_folders` remain,
///   drops Library 1 while preserving custom extra libraries (such as Audiobooks)
///   and ensuring `personal_lib_id` is included.
/// - Otherwise preserves all existing assigned library IDs and ensures `personal_lib_id`
///   is included.
pub(crate) fn desired_user_library_ids(
    current_ids: &[i64],
    personal_lib_id: i64,
    has_unmigrated_legacy: bool,
    detach_default_library: bool,
) -> Vec<i64> {
    if !has_unmigrated_legacy && current_ids == [1] {
        return vec![personal_lib_id];
    }
    let mut next: Vec<i64> = if !has_unmigrated_legacy && detach_default_library {
        current_ids.iter().copied().filter(|&id| id != 1).collect()
    } else {
        current_ids.to_vec()
    };
    if !next.contains(&personal_lib_id) {
        next.push(personal_lib_id);
    }
    next
}

/// Detects whether Navidrome Library ID 1 is a parent directory of any user's
/// library path, which would cause duplicate tracks in Navidrome when hardlinking
/// files across users.
pub(crate) fn check_default_library_overlap(
    libraries: &[NavidromeLibrary],
    user_navidrome_paths: &[String],
) -> Option<NavidromeLibraryWarning> {
    let default_lib = libraries.iter().find(|l| l.id == 1)?;
    let default_path = Path::new(default_lib.path.trim_end_matches('/'));
    if default_path.as_os_str().is_empty() {
        return None;
    }
    let overlapping: Vec<String> = user_navidrome_paths
        .iter()
        .filter(|p| {
            let candidate = Path::new(p.trim_end_matches('/'));
            candidate != default_path && candidate.starts_with(default_path)
        })
        .cloned()
        .collect();
    if overlapping.is_empty() {
        return None;
    }
    Some(NavidromeLibraryWarning {
        default_library_path: default_lib.path.clone(),
        overlapping_user_paths: overlapping,
        message: format!(
            "Navidrome's default library (ID 1) points to '{}', which contains user library folders. \
             Point Navidrome's ND_MUSICFOLDER to '{}/_default' (an empty sibling folder) so hardlinked \
             shared tracks do not appear as duplicates in Navidrome.",
            default_lib.path,
            default_lib.path.trim_end_matches('/'),
        ),
    })
}

/// Best-effort provisions and assigns Navidrome per-user libraries for every
/// Soulbeet user who has a configured library folder.
pub async fn sync_all_user_libraries() -> NavidromeLibrarySyncReport {
    sync_all_user_libraries_in(
        &DB,
        &ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
    )
    .await
}

pub(crate) async fn sync_all_user_libraries_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    local_music_root: Option<&Path>,
) -> NavidromeLibrarySyncReport {
    let attempt = sync_once_in(db, navidrome, local_music_root).await;
    if attempt.retry {
        request_library_sync();
    }
    attempt.report
}

struct SyncAttempt {
    report: NavidromeLibrarySyncReport,
    retry: bool,
}

async fn sync_once_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    local_music_root: Option<&Path>,
) -> SyncAttempt {
    // Startup, manual sync and a new connection can overlap. Keep the entire
    // list/create/assign sequence together, never the retry delay.
    static SYNC: Mutex<()> = Mutex::const_new(());
    let _guard = SYNC.lock().await;
    let lookup = find_admin_client_in(db, navidrome).await;
    let Ok(Some((admin, mut libraries))) = lookup else {
        return SyncAttempt {
            report: NavidromeLibrarySyncReport::default(),
            retry: lookup.is_err(),
        };
    };
    let mut retry = false;

    let (navidrome_users, list_users_err): (Option<Vec<NavidromeUserInfo>>, Option<String>) =
        match admin.list_users_full().await {
            Ok(Some(users)) => (Some(users), None),
            Ok(None) => (
                None,
                Some("Navidrome account is not permitted to list users".to_string()),
            ),
            Err(e) => {
                retry = true;
                warn!("Could not list Navidrome users during library sync: {e}");
                (None, Some(e.to_string()))
            }
        };

    // Never infer that migration has finished from an unavailable table. Doing
    // so could remove a listener's only library while their songs are still there.
    let (legacy, owned_folders) = match tokio::try_join!(
        LegacyFolder::for_library_sync_in(db),
        Folder::get_all_with_owners_in(db),
    ) {
        Ok(rows) => rows,
        Err(e) => {
            warn!("Could not load folders for Navidrome library sync: {e}");
            return SyncAttempt {
                report: NavidromeLibrarySyncReport {
                    has_admin: true,
                    ..Default::default()
                },
                retry: true,
            };
        }
    };
    let mut unmigrated_legacy_users = HashSet::new();
    let mut pending_detachment_users = HashSet::new();
    let mut legacy_paths = Vec::new();
    for row in legacy {
        if row.migrated_at.is_none() {
            unmigrated_legacy_users.insert(row.user_id);
        } else if row.default_library_detached_at.is_none() {
            pending_detachment_users.insert(row.user_id);
        }
        legacy_paths.push(PathBuf::from(row.path));
    }
    legacy_paths.dedup();

    let default_lib = libraries.iter().find(|l| l.id == 1).cloned();
    let default_lib_path: Option<PathBuf> = default_lib.as_ref().map(|l| PathBuf::from(&l.path));

    // Persist Library 1's actual local root into `navidrome_libraries` so DeleteGuard,
    // FolderResolver, and discovery placement know where Library 1 lives on this machine
    // (especially when Library 1 is a subfolder like `/media/music/common` or `/music/_default`).
    if let Some(ref def) = default_lib {
        let default_local = match local_music_root {
            Some(local_root) => {
                infer_mount_root_pair(local_root, Path::new(&def.path), None, &legacy_paths).2
            }
            None => PathBuf::from(&def.path),
        };
        if let Ok(canon) = tokio::fs::canonicalize(&default_local).await {
            if canon.is_dir() {
                if let Some(canon_str) = canon.to_str() {
                    if let Err(e) = NavidromeLibraryRow::upsert_in(
                        db,
                        &NavidromeLibraryRow {
                            library_id: def.id,
                            navidrome_path: def.path.clone(),
                            local_path: canon_str.to_string(),
                        },
                    )
                    .await
                    {
                        retry = true;
                        warn!("Could not save the default Navidrome library mapping: {e}");
                    }
                }
            }
        }
    }

    let mut entries = Vec::new();
    let mut mapped_paths = Vec::new();

    for owned in &owned_folders {
        let local_path = Path::new(&owned.folder.path);
        let navi_path = map_local_to_navidrome_path_with_legacy(
            local_path,
            local_music_root,
            default_lib_path.as_deref(),
            &legacy_paths,
        );
        mapped_paths.push(navi_path.clone());

        // Ensure directory exists before asking Navidrome to create a library there.
        if let Err(e) = tokio::fs::create_dir_all(local_path).await {
            retry = true;
            warn!(
                "Could not prepare the library folder for {}: {e}",
                owned.owner
            );
            entries.push(UserLibrarySyncEntry {
                user_id: owned.folder.user_id.clone(),
                username: owned.owner.clone(),
                folder_path: owned.folder.path.clone(),
                navidrome_library_id: None,
                status: "Could not prepare the music folder".to_string(),
            });
            continue;
        }

        let existing = libraries
            .iter()
            .find(|l| l.path.trim_end_matches('/') == navi_path.trim_end_matches('/'))
            .cloned();

        let library = match existing {
            Some(lib) => Ok(lib),
            None => {
                let mut lib_name = owned.owner.clone();
                if libraries
                    .iter()
                    .any(|l| l.name.eq_ignore_ascii_case(&lib_name))
                {
                    let short_id = &owned.folder.id[..6.min(owned.folder.id.len())];
                    lib_name = format!("{} ({})", owned.owner, short_id);
                }
                match admin.create_library(&lib_name, &navi_path, false).await {
                    Ok(created) => {
                        crate::core::catalog::invalidate_user_catalog_cache(&owned.folder.user_id);
                        info!(
                            "Created Navidrome library {} ('{}') at {}",
                            created.id, created.name, created.path
                        );
                        libraries.push(created.clone());
                        Ok(created)
                    }
                    Err(e) => Err(e.to_string()),
                }
            }
        };

        let lib = match library {
            Ok(lib) => lib,
            Err(err) => {
                retry = true;
                warn!(
                    "Could not create Navidrome library for {}: {err}",
                    owned.owner
                );
                entries.push(UserLibrarySyncEntry {
                    user_id: owned.folder.user_id.clone(),
                    username: owned.owner.clone(),
                    folder_path: owned.folder.path.clone(),
                    navidrome_library_id: None,
                    status: format!("Could not create Navidrome library: {err}"),
                });
                continue;
            }
        };

        // Record mapping in Soulbeet's navidrome_libraries table so delete_guard
        // resolves this library immediately without waiting for heuristic learning.
        if let Ok(canon) = tokio::fs::canonicalize(local_path).await {
            if let Some(canon_str) = canon.to_str() {
                if let Err(e) = NavidromeLibraryRow::upsert_in(
                    db,
                    &NavidromeLibraryRow {
                        library_id: lib.id,
                        navidrome_path: lib.path.clone(),
                        local_path: canon_str.to_string(),
                    },
                )
                .await
                {
                    retry = true;
                    warn!(
                        "Could not save Navidrome library mapping for {}: {e}",
                        owned.owner
                    );
                }
            }
        }

        // Assign non-admin Navidrome users to their personal library without
        // revoking legacy libraries (while unmigrated legacy folders remain) or
        // custom extra libraries.
        let status = if let Some(ref err) = list_users_err {
            format!("Library synced, but could not list Navidrome users: {err}")
        } else if let Some(nd_user) = navidrome_users
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|u| u.user_name.eq_ignore_ascii_case(&owned.owner))
        {
            if nd_user.is_admin {
                "Synced (Navidrome admin sees all libraries)".to_string()
            } else {
                let current_ids: Vec<i64> = nd_user.libraries.iter().map(|l| l.id).collect();
                let has_unmigrated_legacy =
                    unmigrated_legacy_users.contains(&owned.folder.user_id);
                let detach_default = !has_unmigrated_legacy
                    && pending_detachment_users.contains(&owned.folder.user_id);
                let desired_ids = desired_user_library_ids(
                    &current_ids,
                    lib.id,
                    has_unmigrated_legacy,
                    detach_default,
                );
                let assignment = if desired_ids == current_ids {
                    Ok("Synced")
                } else {
                    admin
                        .set_user_libraries(&nd_user.id, &desired_ids)
                        .await
                        .map(|_| {
                            crate::core::catalog::invalidate_user_catalog_cache(
                                &owned.folder.user_id,
                            );
                            info!(
                                "Assigned Navidrome user '{}' to libraries {:?}",
                                nd_user.user_name, desired_ids
                            );
                            "Assigned to user"
                        })
                };
                match assignment {
                    Ok(status) => {
                        if detach_default && !desired_ids.contains(&1) {
                            if let Err(e) = LegacyFolder::mark_default_library_detached_in(
                                db,
                                &owned.folder.user_id,
                            )
                            .await
                            {
                                retry = true;
                                warn!("Could not record library detachment for {}: {e}", owned.owner);
                            }
                        }
                        status.to_string()
                    }
                    Err(e) => {
                        retry = true;
                        warn!("Could not assign the library to {}: {e}", owned.owner);
                        format!("Library created, but user assignment failed: {e}")
                    }
                }
            }
        } else {
            "Library synced (no matching Navidrome user yet)".to_string()
        };

        entries.push(UserLibrarySyncEntry {
            user_id: owned.folder.user_id.clone(),
            username: owned.owner.clone(),
            folder_path: owned.folder.path.clone(),
            navidrome_library_id: Some(lib.id),
            status,
        });
    }

    let warning = check_default_library_overlap(&libraries, &mapped_paths);
    SyncAttempt {
        report: NavidromeLibrarySyncReport {
            has_admin: true,
            entries,
            warning,
        },
        retry,
    }
}

/// Checks Navidrome library health (read-only: does not create or mutate libraries).
pub async fn inspect_library_warning() -> Option<NavidromeLibraryWarning> {
    inspect_library_warning_in(
        &DB,
        &ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
    )
    .await
}

pub(crate) async fn inspect_library_warning_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    local_music_root: Option<&Path>,
) -> Option<NavidromeLibraryWarning> {
    let (_, libraries) = find_admin_client_in(db, navidrome).await.ok()??;
    let owned_folders = Folder::get_all_with_owners_in(db).await.ok()?;
    let legacy_paths: Vec<PathBuf> = LegacyFolder::all_paths_in(db)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let default_lib_path: Option<PathBuf> = libraries
        .iter()
        .find(|l| l.id == 1)
        .map(|l| PathBuf::from(&l.path));
    let mapped_paths: Vec<String> = owned_folders
        .iter()
        .map(|o| {
            map_local_to_navidrome_path_with_legacy(
                Path::new(&o.folder.path),
                local_music_root,
                default_lib_path.as_deref(),
                &legacy_paths,
            )
        })
        .collect();
    check_default_library_overlap(&libraries, &mapped_paths)
}

// A single pending permit coalesces bursts of changes without losing a link that
// arrived while the worker was already listing accounts.
static SYNC_REQUESTED: Notify = Notify::const_new();

pub(crate) fn request_library_sync() {
    SYNC_REQUESTED.notify_one();
}

async fn sync_with_retries_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    local_music_root: Option<&Path>,
    requests: &Notify,
    backoff: &[Duration],
) -> NavidromeLibrarySyncReport {
    let mut delays = backoff.iter();
    loop {
        let attempt = sync_once_in(db, navidrome, local_music_root).await;
        if !attempt.retry {
            return attempt.report;
        }
        let Some(delay) = delays.next() else {
            warn!("Navidrome library sync is incomplete after retries");
            return attempt.report;
        };
        // A newly usable account should never wait out an earlier failure.
        tokio::select! {
            _ = requests.notified() => delays = backoff.iter(),
            _ = tokio::time::sleep(*delay) => {}
        }
    }
}

/// Start the background worker once, after provisioning the local folders.
/// Neither startup nor sign-in waits for Navidrome network requests.
pub fn start_startup_sync() {
    tokio::spawn(async {
        let backoff = [2, 10, 30, 120].map(Duration::from_secs);
        loop {
            let report = sync_with_retries_in(
                &DB,
                &ServerNavidrome,
                crate::config::CONFIG.navidrome_music_path(),
                &SYNC_REQUESTED,
                &backoff,
            )
            .await;
            if let Some(warning) = report.warning {
                warn!("{}", warning.message);
            }
            SYNC_REQUESTED.notified().await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_warning_fires_when_library_1_contains_user_libraries() {
        let libs = vec![
            NavidromeLibrary {
                id: 1,
                name: "Music Library".into(),
                path: "/music".into(),
                default_new_users: true,
            },
            NavidromeLibrary {
                id: 2,
                name: "alice".into(),
                path: "/music/alice".into(),
                default_new_users: false,
            },
        ];
        let warning = check_default_library_overlap(&libs, &["/music/alice".into()]).unwrap();
        assert_eq!(warning.default_library_path, "/music");
        assert_eq!(warning.overlapping_user_paths, vec!["/music/alice"]);
    }

    #[test]
    fn overlap_warning_is_none_when_library_1_is_sibling_default_dir() {
        let libs = vec![
            NavidromeLibrary {
                id: 1,
                name: "Default".into(),
                path: "/music/_default".into(),
                default_new_users: true,
            },
            NavidromeLibrary {
                id: 2,
                name: "alice".into(),
                path: "/music/alice".into(),
                default_new_users: false,
            },
        ];
        assert!(check_default_library_overlap(&libs, &["/music/alice".into()]).is_none());
    }

    #[test]
    fn map_local_to_navidrome_path_handles_all_mount_combinations() {
        // 1. Standard mount-root remapping (/data/music -> /music)
        assert_eq!(
            map_local_to_navidrome_path(
                Path::new("/data/music/alice"),
                Some(Path::new("/data/music")),
                Some(Path::new("/music")),
            ),
            "/music/alice"
        );
        // 2. Both local_music_root and default_lib_path end in `_default`
        assert_eq!(
            map_local_to_navidrome_path(
                Path::new("/data/music/alice"),
                Some(Path::new("/data/music/_default")),
                Some(Path::new("/music/_default")),
            ),
            "/music/alice"
        );
        // 3. Library 1 ends in `_default` while local_music_root is the mount root
        assert_eq!(
            map_local_to_navidrome_path(
                Path::new("/data/music/alice"),
                Some(Path::new("/data/music")),
                Some(Path::new("/music/_default")),
            ),
            "/music/alice"
        );
        // 4. Same path in both containers (no local_music_root configured)
        assert_eq!(
            map_local_to_navidrome_path(
                Path::new("/music/alice"),
                None,
                Some(Path::new("/music/_default")),
            ),
            "/music/alice"
        );
        // 5. Generalized Library 1 subfolder via parent-name match (/music <-> /media/music/common)
        assert_eq!(
            map_local_to_navidrome_path(
                Path::new("/music/alice"),
                Some(Path::new("/music")),
                Some(Path::new("/media/music/common")),
            ),
            "/media/music/alice"
        );
        // 6. Generalized Library 1 subfolder in same container (/music <-> /music/common)
        assert_eq!(
            map_local_to_navidrome_path(
                Path::new("/music/alice"),
                Some(Path::new("/music")),
                Some(Path::new("/music/common")),
            ),
            "/music/alice"
        );
        // 7. Generalized Library 1 subfolder matched via legacy_folders (/music <-> /srv/media/common)
        assert_eq!(
            map_local_to_navidrome_path_with_legacy(
                Path::new("/music/alice"),
                Some(Path::new("/music")),
                Some(Path::new("/srv/media/common")),
                &[PathBuf::from("/music/common")],
            ),
            "/srv/media/alice"
        );
        // 8. Generalized Library 1 subfolder matched via existing local directory on disk
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("mnt");
        std::fs::create_dir_all(mount.join("common")).unwrap();
        assert_eq!(
            map_local_to_navidrome_path(
                &mount.join("alice"),
                Some(&mount),
                Some(Path::new("/srv/media/common")),
            ),
            "/srv/media/alice"
        );
    }

    #[test]
    fn desired_user_library_ids_preserves_legacy_and_custom_libraries() {
        // Fresh user with only default Library 1 and no unmigrated legacy folders switches to personal library.
        assert_eq!(desired_user_library_ids(&[1], 2, false, false), vec![2]);
        // User with unmigrated legacy folders keeps Library 1 alongside their new personal library.
        assert_eq!(desired_user_library_ids(&[1], 2, true, false), vec![1, 2]);
        assert_eq!(desired_user_library_ids(&[1, 2], 2, true, true), vec![1, 2]);
        // User with custom extra libraries (e.g. Audiobooks = 5) keeps them all when not detaching.
        assert_eq!(
            desired_user_library_ids(&[1, 5], 2, false, false),
            vec![1, 5, 2]
        );
        // After legacy migration completes (`detach_default_library = true`), Library 1 is dropped
        // while custom extra libraries (5) and the personal library (2) stay intact.
        assert_eq!(
            desired_user_library_ids(&[1, 2, 5], 2, false, true),
            vec![2, 5]
        );
        assert_eq!(desired_user_library_ids(&[1, 2], 2, false, true), vec![2]);
        // Already assigned personal library + custom library stays unchanged.
        assert_eq!(
            desired_user_library_ids(&[2, 5], 2, false, false),
            vec![2, 5]
        );
    }

    #[tokio::test]
    async fn admin_linked_after_startup_gets_a_sibling_library_even_after_a_failed_create() {
        use crate::auth::UserCtx;
        use crate::login_limiter::LoginLimiter;
        use crate::models::user::User;
        use crate::server_fns::auth::{connect_navidrome_in, NavidromeAuthResult};
        use crate::test_navidrome::{NavidromeFor, NavidromeStub};

        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("music");
        std::fs::create_dir_all(mount.join("_default")).unwrap();
        let admin = sqlx::query_as::<_, User>("SELECT * FROM users WHERE username = 'admin'")
            .fetch_one(&db)
            .await
            .unwrap();
        Folder::create_in(
            &db,
            &admin.id,
            "admin",
            mount.join("admin").to_str().unwrap(),
        )
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        let navi = NavidromeFor(Ok(stub.client()));
        let boot = sync_once_in(&db, &navi, Some(&mount)).await;
        assert!(!boot.report.has_admin && !boot.retry);
        assert!(stub.asked().is_empty());

        connect_navidrome_in(
            &db,
            &LoginLimiter::new(),
            &UserCtx {
                user_id: admin.id,
                username: admin.username,
                role: admin.role,
            },
            "cipher",
            std::time::Instant::now,
            |_| async { NavidromeAuthResult::Success },
        )
        .await
        .unwrap();

        let default =
            r#"[{"id":1,"name":"Music","path":"/music/_default","defaultNewUsers":true}]"#;
        let personal = r#"{"id":2,"name":"admin","path":"/music/admin","defaultNewUsers":false}"#;
        stub.answer_with_status(
            "/api/library",
            &[
                (200, default),
                (503, ""),
                (200, default),
                (200, r#"{"id":"2"}"#),
            ],
        );
        stub.answer("/api/library/2", &[personal]);
        stub.answer(
            "/api/user",
            &[r#"[{"id":"nd-admin","userName":"admin","isAdmin":true}]"#],
        );
        let report =
            sync_with_retries_in(&db, &navi, Some(&mount), &Notify::new(), &[Duration::ZERO]).await;
        assert!(report.has_admin);
        assert!(report.warning.is_none());
        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].navidrome_library_id, Some(2));
        let row = NavidromeLibraryRow::get_in(&db, 2).await.unwrap().unwrap();
        assert_eq!(row.navidrome_path, "/music/admin");
        assert_eq!(
            Path::new(&row.local_path),
            mount.join("admin").canonicalize().unwrap()
        );
        let creates: Vec<_> = stub
            .posted("/api/library")
            .into_iter()
            .filter(|body| !body.is_empty())
            .collect();
        assert_eq!(creates.len(), 2);
        for body in creates {
            let sent: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(sent["path"], "/music/admin");
            assert_eq!(sent["defaultNewUsers"], false);
        }
    }

    #[tokio::test]
    async fn proxy_login_can_wake_a_failed_lookup_without_duplicating_libraries() {
        use crate::test_navidrome::{NavidromeFor, NavidromeStub};

        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("admin");
        sqlx::query("UPDATE users SET navidrome_status = ? WHERE username = 'admin'")
            .bind(shared::system::NavidromeStatus::Connected.as_str())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO folders (id, name, path, user_id)
             SELECT 'admin-home', username, ?, id FROM users WHERE username = 'admin'",
        )
        .bind(folder.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
        let stub = NavidromeStub::start();
        let existing = r#"[
            {"id":1,"name":"Music","path":"/music/_default","defaultNewUsers":true},
            {"id":2,"name":"admin","path":"/music/admin","defaultNewUsers":false}
        ]"#;
        stub.answer_with_status("/api/library", &[(503, ""), (200, existing)]);
        stub.answer("/api/user", &["[]"]);
        let navi = NavidromeFor(Ok(stub.client()));
        let requests = Notify::new();
        requests.notify_one();
        let report = tokio::time::timeout(
            Duration::from_secs(5),
            sync_with_retries_in(
                &db,
                &navi,
                Some(dir.path()),
                &requests,
                &[Duration::from_secs(60)],
            ),
        )
        .await
        .expect("queued account changes should interrupt backoff");
        assert_eq!(report.entries[0].navidrome_library_id, Some(2));
        assert_eq!(stub.posted("/api/library"), vec!["", ""]);
    }

    #[tokio::test]
    async fn unavailable_migration_state_defers_assignment_without_detaching_library_one() {
        use crate::test_navidrome::{NavidromeFor, NavidromeStub};

        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("alice");
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token)
             VALUES ('u', 'alice', 'x', 'cipher')",
        )
        .execute(&db)
        .await
        .unwrap();
        Folder::create_in(&db, "u", "Music", folder.to_str().unwrap())
            .await
            .unwrap();
        sqlx::query("ALTER TABLE legacy_folders RENAME TO unavailable")
            .execute(&db)
            .await
            .unwrap();

        let stub = NavidromeStub::start();
        let navi = NavidromeFor(Ok(stub.client()));
        stub.answer(
            "/api/library",
            &[r#"[
            {"id":1,"name":"Music","path":"/music/_default","defaultNewUsers":true},
            {"id":2,"name":"alice","path":"/music/alice","defaultNewUsers":false}
        ]"#],
        );
        stub.answer(
            "/api/user",
            &[r#"[{"id":"nd-alice","userName":"alice","isAdmin":false,
            "libraries":[{"id":1,"name":"Music","path":"/music/_default","defaultNewUsers":true}]
        }]"#],
        );
        stub.answer("/api/user/nd-alice/library", &["[]"]);

        let attempt = sync_once_in(&db, &navi, Some(dir.path())).await;
        assert!(attempt.report.has_admin && attempt.retry);
        assert!(stub.posted("/api/user/nd-alice/library").is_empty());
        assert!(!folder.exists());

        sqlx::query("ALTER TABLE unavailable RENAME TO legacy_folders")
            .execute(&db)
            .await
            .unwrap();
        let recovered = sync_once_in(&db, &navi, Some(dir.path())).await;
        assert!(!recovered.retry);
        assert_eq!(
            stub.posted("/api/user/nd-alice/library"),
            vec![r#"{"libraryIds":[2]}"#]
        );
    }

    #[tokio::test]
    async fn sync_uses_service_admin_persists_library_1_and_detaches_default_once() {
        use crate::test_navidrome::NavidromeStub;

        let db = crate::db::test_db::migrated().await;
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("music");
        let common = mount.join("common");
        let alice_dir = mount.join("alice");
        std::fs::create_dir_all(&common).unwrap();
        std::fs::create_dir_all(&alice_dir).unwrap();

        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) VALUES ('alice-id', 'alice', 'x', 'cipher')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO folders (id, name, path, user_id) VALUES ('f-alice', 'Music', ?, 'alice-id')",
        )
        .bind(alice_dir.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
        // Record a migrated legacy folder for alice so Library 1 should be detached once.
        sqlx::query(
            "INSERT INTO legacy_folders (id, user_id, name, path, was_shared, target_folder_id, migrated_at) \
             VALUES ('leg-1', 'alice-id', 'Common', ?, 1, 'f-alice', '2026-12-01T00:00:00Z')",
        )
        .bind(common.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();

        let svc_stub = NavidromeStub::start();
        let alice_stub = NavidromeStub::start();
        let libs_json = r#"[
            {"id":1,"name":"Common","path":"/media/music/common","defaultNewUsers":true},
            {"id":2,"name":"alice","path":"/media/music/alice","defaultNewUsers":false},
            {"id":5,"name":"Audiobooks","path":"/media/audiobooks","defaultNewUsers":false}
        ]"#;
        let users_json = r#"[
            {"id":"nd-alice","userName":"alice","isAdmin":false,"libraries":[
                {"id":1,"name":"Common","path":"/media/music/common","defaultNewUsers":true},
                {"id":2,"name":"alice","path":"/media/music/alice","defaultNewUsers":false},
                {"id":5,"name":"Audiobooks","path":"/media/audiobooks","defaultNewUsers":false}
            ]}
        ]"#;
        svc_stub.answer("/api/library", &[libs_json, libs_json]);
        svc_stub.answer("/api/user", &[users_json, users_json]);
        svc_stub.answer("/api/user/nd-alice/library", &["[]"]);

        struct TestNavidrome {
            svc: Arc<NavidromeClient>,
            alice: Arc<NavidromeClient>,
        }
        #[async_trait::async_trait]
        impl NavidromeOf for TestNavidrome {
            async fn navidrome_of(
                &self,
                _user: &UserId,
            ) -> Result<Arc<NavidromeClient>, crate::services::NavidromeLookupError> {
                Ok(self.alice.clone())
            }
            async fn navidrome_admin(
                &self,
            ) -> Result<Option<(String, Arc<NavidromeClient>)>, crate::services::NavidromeLookupError>
            {
                Ok(Some(("nd-admin".into(), self.svc.clone())))
            }
        }
        let navi = TestNavidrome {
            svc: svc_stub.client(),
            alice: alice_stub.client(),
        };

        let report = sync_all_user_libraries_in(&db, &navi, Some(&mount)).await;
        assert!(report.has_admin);
        assert!(alice_stub.asked().is_empty(), "service admin should be used first");
        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].navidrome_library_id, Some(2));
        assert_eq!(report.entries[0].status, "Assigned to user");
        // PUT /api/user/nd-alice/library should drop Library 1 and keep [2, 5].
        let put_bodies = svc_stub.posted("/api/user/nd-alice/library");
        assert_eq!(put_bodies, vec![r#"{"libraryIds":[2,5]}"#]);

        // Library 1's actual local root (`/music/common`) must be persisted in navidrome_libraries.
        let lib1 = NavidromeLibraryRow::get_in(&db, 1).await.unwrap().unwrap();
        assert_eq!(lib1.navidrome_path, "/media/music/common");
        assert_eq!(
            PathBuf::from(&lib1.local_path),
            std::fs::canonicalize(&common).unwrap()
        );

        // `default_library_detached_at` is now stamped; a second sync where Navidrome still
        // reports `[1, 2, 5]` (manual re-attachment) MUST NOT revoke Library 1 again!
        let report2 = sync_all_user_libraries_in(&db, &navi, Some(&mount)).await;
        assert_eq!(report2.entries[0].status, "Synced");
        assert_eq!(
            svc_stub.posted("/api/user/nd-alice/library").len(),
            1,
            "manual re-attachment of Library 1 must not be undone on future syncs"
        );
    }
}
