//! Admin migration tool for retired legacy/shared folders recorded in
//! `legacy_folders` during the single-folder-per-user upgrade.
//!
//! Splits each legacy folder into per-user hardlinks inside each participating
//! user's personal library folder, registers files in each user's beets DB,
//! best-effort carries over Navidrome ratings/stars/static playlist entries,
//! and optionally removes legacy copies ONLY after verifying every target link
//! exists on disk with matching byte size.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use soulbeet::navidrome::models::NativeSong;
use soulbeet::navidrome::{NavidromeClient, StarTarget};
use soulbeet::{ImportMode, ImportOutcome, ImportedItem, SkipReason};
use sqlx::SqlitePool;
use tracing::{info, warn};

use super::link::{link_or_copy_file, predict_link_mode, share_sidecars};
use super::{
    find_sidecars, trigger_and_wait_scan, wait_for_idle_scan, ScanWaitOutcome,
    IDLE_SCAN_WAIT_MAX, SCAN_WAIT_MAX,
};
use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::{paths, Guard, Listeners};
use crate::core::index::NavidromeOf;
use crate::folder_policy::canonical_folder_path;
use crate::import_queue::ImportQueue;
use crate::models::legacy_folder::{LegacyFolder, LegacyFolderWithOwner};
use crate::models::track_share::{LinkMode, NewTrackShare, ShareOrigin, TrackShareRow};

/// Maximum number of file paths passed to a single `register_in_place_batch` invocation
/// so very large legacy folders stay well within OS argv and beets run-time limits.
const REGISTER_BATCH_CHUNK_SIZE: usize = 500;

/// Maximum number of completed/failed entries retained in `LegacyMigrationTracker`.
const MAX_FINISHED_TRACKED: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyFolderGroup {
    pub path: String,
    pub was_shared: bool,
    pub recipients: Vec<LegacyGroupRecipient>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyGroupRecipient {
    pub legacy_id: String,
    pub user_id: String,
    pub username: String,
    pub target_folder_id: String,
    pub target_path: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MigrateLegacyRequest {
    /// Legacy folder path from `legacy_folders` to migrate.
    pub legacy_path: String,
    /// When true, unlink source files in `legacy_path` ONLY after verifying every
    /// target hardlink/copy exists with matching size.
    pub remove_source_after: bool,
    pub dry_run: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MigrateLegacyReport {
    pub legacy_path: String,
    pub dry_run: bool,
    pub total_audio_files: usize,
    pub target_users: Vec<String>,
    pub linked_count: usize,
    pub already_present_count: usize,
    pub failed_count: usize,
    pub removed_source_count: usize,
    pub hardlink_count: usize,
    pub reflink_count: usize,
    pub copy_count: usize,
    pub annotations_restored: usize,
    pub warnings: Vec<String>,
}

/// Lifecycle state of a detached legacy folder migration tracked in server memory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LegacyMigrationState {
    Running {
        legacy_path: String,
        remove_source_after: bool,
    },
    Completed(MigrateLegacyReport),
    Failed {
        legacy_path: String,
        error: String,
    },
}

struct TrackedMigration {
    state: LegacyMigrationState,
    updated_at: Instant,
}

fn tracker_key(legacy_path: &str) -> String {
    match canonical_folder_path(Path::new(legacy_path)) {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => {
            let trimmed = legacy_path.trim_end_matches('/');
            if trimmed.is_empty() && legacy_path.starts_with('/') {
                "/".to_string()
            } else {
                trimmed.to_string()
            }
        }
    }
}

pub(crate) fn already_running_failure(legacy_path: &str) -> Failure {
    Failure::new(
        FailureCode::AlreadyRunning,
        Stage::Share,
        RetryAdvice::SameSourceLater,
        format!("A migration for '{legacy_path}' is already running"),
    )
}

/// Tracks in-flight and recently finished detached legacy folder migrations, keyed
/// by normalized `legacy_path` so duplicate concurrent runs on the same folder are
/// refused across both the Web UI and MCP.
#[derive(Default)]
pub struct LegacyMigrationTracker {
    entries: Mutex<HashMap<String, TrackedMigration>>,
}

impl LegacyMigrationTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self, legacy_path: &str) -> Option<LegacyMigrationState> {
        let key = tracker_key(legacy_path);
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(&key).map(|entry| entry.state.clone())
    }

    pub fn is_running(&self, legacy_path: &str) -> bool {
        matches!(
            self.status(legacy_path),
            Some(LegacyMigrationState::Running { .. })
        )
    }

    pub fn all_statuses(&self) -> Vec<LegacyMigrationState> {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<LegacyMigrationState> =
            guard.values().map(|entry| entry.state.clone()).collect();
        out.sort_by(|a, b| state_path(a).cmp(state_path(b)));
        out
    }

    pub fn try_begin(
        self: &Arc<Self>,
        legacy_path: &str,
        remove_source_after: bool,
    ) -> Result<MigrationLease, Failure> {
        let key = tracker_key(legacy_path);
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(
            guard.get(&key).map(|e| &e.state),
            Some(LegacyMigrationState::Running { .. })
        ) {
            return Err(already_running_failure(legacy_path));
        }
        guard.insert(
            key.clone(),
            TrackedMigration {
                state: LegacyMigrationState::Running {
                    legacy_path: legacy_path.to_string(),
                    remove_source_after,
                },
                updated_at: Instant::now(),
            },
        );
        Ok(MigrationLease {
            tracker: Arc::clone(self),
            key,
            legacy_path: legacy_path.to_string(),
            finished: false,
        })
    }

    fn finish(&self, key: &str, state: LegacyMigrationState) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            key.to_string(),
            TrackedMigration {
                state,
                updated_at: Instant::now(),
            },
        );
        let finished_count = guard
            .values()
            .filter(|e| !matches!(e.state, LegacyMigrationState::Running { .. }))
            .count();
        if finished_count > MAX_FINISHED_TRACKED {
            let mut finished_keys: Vec<(String, Instant)> = guard
                .iter()
                .filter(|(_, e)| !matches!(e.state, LegacyMigrationState::Running { .. }))
                .map(|(k, e)| (k.clone(), e.updated_at))
                .collect();
            finished_keys.sort_by_key(|(_, ts)| *ts);
            let excess = finished_count - MAX_FINISHED_TRACKED;
            for (old_key, _) in finished_keys.into_iter().take(excess) {
                guard.remove(&old_key);
            }
        }
    }
}

fn state_path(state: &LegacyMigrationState) -> &str {
    match state {
        LegacyMigrationState::Running { legacy_path, .. } => legacy_path,
        LegacyMigrationState::Completed(report) => &report.legacy_path,
        LegacyMigrationState::Failed { legacy_path, .. } => legacy_path,
    }
}

/// RAII lease for an active migration in `LegacyMigrationTracker`.
/// If dropped without calling `complete` or `fail` (for example on panic or task
/// cancellation), `Drop` records a `Failed` state so the path never deadlocks in
/// `Running`.
pub struct MigrationLease {
    tracker: Arc<LegacyMigrationTracker>,
    key: String,
    legacy_path: String,
    finished: bool,
}

impl MigrationLease {
    pub fn complete(mut self, report: MigrateLegacyReport) {
        self.finished = true;
        self.tracker
            .finish(&self.key, LegacyMigrationState::Completed(report));
    }

    pub fn fail(mut self, error: String) {
        self.finished = true;
        self.tracker.finish(
            &self.key,
            LegacyMigrationState::Failed {
                legacy_path: self.legacy_path.clone(),
                error,
            },
        );
    }
}

impl Drop for MigrationLease {
    fn drop(&mut self) {
        if !self.finished {
            self.tracker.finish(
                &self.key,
                LegacyMigrationState::Failed {
                    legacy_path: self.legacy_path.clone(),
                    error: "Legacy folder migration task stopped unexpectedly".to_string(),
                },
            );
        }
    }
}

static LEGACY_MIGRATION_TRACKER: LazyLock<Arc<LegacyMigrationTracker>> =
    LazyLock::new(|| Arc::new(LegacyMigrationTracker::new()));

pub(crate) fn legacy_migration_tracker() -> &'static Arc<LegacyMigrationTracker> {
    &LEGACY_MIGRATION_TRACKER
}

/// Groups unmigrated `legacy_folders` rows by their legacy source `path`.
pub async fn list_legacy_groups() -> Result<Vec<LegacyFolderGroup>, Failure> {
    list_legacy_groups_in(&crate::db::DB).await
}

pub(crate) async fn list_legacy_groups_in(db: &SqlitePool) -> Result<Vec<LegacyFolderGroup>, Failure> {
    let rows = LegacyFolder::list_unmigrated_in(db)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    Ok(group_legacy_rows(rows))
}

fn group_legacy_rows(rows: Vec<LegacyFolderWithOwner>) -> Vec<LegacyFolderGroup> {
    let mut by_path: HashMap<String, LegacyFolderGroup> = HashMap::new();
    for r in rows {
        let entry = by_path
            .entry(r.legacy.path.clone())
            .or_insert_with(|| LegacyFolderGroup {
                path: r.legacy.path.clone(),
                was_shared: r.legacy.was_shared,
                recipients: Vec::new(),
            });
        entry.was_shared |= r.legacy.was_shared;
        entry.recipients.push(LegacyGroupRecipient {
            legacy_id: r.legacy.id,
            user_id: r.legacy.user_id,
            username: r.owner,
            target_folder_id: r.legacy.target_folder_id,
            target_path: r.target_path,
        });
    }
    let mut groups: Vec<LegacyFolderGroup> = by_path.into_values().collect();
    groups.sort_by(|a, b| a.path.cmp(&b.path));
    groups
}

/// Walks `root` recursively (max depth 16), skipping hidden dot-directories and
/// `Discovery/` staging folders, returning sorted audio file paths.
fn walk_audio_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 16 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if depth == 0 && name.eq_ignore_ascii_case("Discovery") {
                    continue;
                }
                stack.push((path, depth + 1));
            } else if meta.is_file() && soulbeet::audio::is_audio_path(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Computes the SHA-256 digest of a regular file on disk.
fn sha256_file(path: &Path) -> std::io::Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// Verifies `src` and `dst` are both regular non-symlink files with identical
/// content before allowing `src` to be unlinked:
/// - For `LinkMode::Hardlink`, requires matching `(st_dev, st_ino)`.
/// - For `already_present` (`None`), `Reflink`, or `Copy`, accepts matching
///   `(st_dev, st_ino)` or SHA-256 digest equality.
fn verify_target_matches_source(src: &Path, dst: &Path, mode: Option<LinkMode>) -> bool {
    let (Ok(src_meta), Ok(dst_meta)) =
        (std::fs::symlink_metadata(src), std::fs::symlink_metadata(dst))
    else {
        return false;
    };
    if !src_meta.is_file()
        || src_meta.file_type().is_symlink()
        || !dst_meta.is_file()
        || dst_meta.file_type().is_symlink()
    {
        return false;
    }
    if src_meta.len() != dst_meta.len() {
        return false;
    }

    #[cfg(unix)]
    let same_inode = {
        use std::os::unix::fs::MetadataExt;
        (src_meta.dev(), src_meta.ino()) == (dst_meta.dev(), dst_meta.ino())
    };
    #[cfg(not(unix))]
    let same_inode = false;

    if mode == Some(LinkMode::Hardlink) {
        return same_inode;
    }
    if same_inode {
        return true;
    }
    match (sha256_file(src), sha256_file(dst)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Returns the first active folder in `folders` whose canonical path equals,
/// contains, or is contained by `source_root`.
async fn find_overlapping_active_folder(
    db: &SqlitePool,
    source_root: &Path,
) -> Result<Option<PathBuf>, String> {
    let active_paths: Vec<String> = sqlx::query_scalar("SELECT path FROM folders")
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    for raw in active_paths {
        let active = canonical_folder_path(Path::new(&raw)).unwrap_or_else(|_| PathBuf::from(&raw));
        if source_root == active
            || source_root.starts_with(&active)
            || active.starts_with(source_root)
        {
            return Ok(Some(active));
        }
    }
    Ok(None)
}

/// Reusable snapshot of a user's Navidrome annotations (rating, star, and own
/// static playlist memberships) on a song before replacement or migration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NavidromeAnnotationSnapshot {
    pub source_song_id: String,
    pub rating: u8,
    pub starred: bool,
    pub static_playlist_ids: Vec<String>,
}

/// Captures `owner_username`'s rating, star, and own static playlist memberships
/// on `song`. Returns `None` when the song carries no annotations to preserve.
pub(crate) async fn snapshot_song_annotations(
    navi: &NavidromeClient,
    song: &NativeSong,
    owner_username: &str,
) -> Option<NavidromeAnnotationSnapshot> {
    let starred = song.starred;
    let rating = song.rating;
    let static_playlist_ids: Vec<String> = navi
        .get_song_playlists(&song.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !p.is_smart() && p.owner_name.eq_ignore_ascii_case(owner_username))
        .map(|p| p.id)
        .collect();
    if rating > 0 || starred || !static_playlist_ids.is_empty() {
        Some(NavidromeAnnotationSnapshot {
            source_song_id: song.id.clone(),
            rating,
            starred,
            static_playlist_ids,
        })
    } else {
        None
    }
}

/// Restores `snapshot` (rating, star, and static playlist memberships) onto `new_song_id`.
/// Removes `snapshot.source_song_id` from each updated static playlist when `new_song_id`
/// differs from `source_song_id` and appending `new_song_id` succeeded.
pub(crate) async fn restore_song_annotations(
    navi: &NavidromeClient,
    snapshot: &NavidromeAnnotationSnapshot,
    new_song_id: &str,
) {
    if snapshot.rating > 0 {
        let _ = navi.set_rating(new_song_id, snapshot.rating).await;
    }
    if snapshot.starred {
        let _ = navi.set_star(StarTarget::Song(new_song_id), true).await;
    }
    let new_id_owned = new_song_id.to_string();
    for pl_id in &snapshot.static_playlist_ids {
        let existing_tracks = navi.playlist_tracks(pl_id).await.ok().flatten();
        let already_has_new = existing_tracks
            .as_ref()
            .is_some_and(|tracks| tracks.iter().any(|t| t.song.id == new_song_id));
        let appended = if already_has_new {
            true
        } else {
            navi.append_playlist_tracks(pl_id, std::slice::from_ref(&new_id_owned))
                .await
                .unwrap_or(false)
        };
        if appended && snapshot.source_song_id != new_song_id {
            if let Some(tracks) = existing_tracks {
                let old_indexes: Vec<usize> = tracks
                    .iter()
                    .filter(|t| t.song.id == snapshot.source_song_id)
                    .map(|t| (t.position.get() - 1) as usize)
                    .collect();
                if !old_indexes.is_empty() {
                    let _ = navi.remove_playlist_tracks(pl_id, &old_indexes).await;
                }
            }
        }
    }
}

fn is_singleton_dir_name(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("Singles") || name.eq_ignore_ascii_case("Non-Album")
        })
}

fn is_disc_dir_name(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.trim().to_ascii_lowercase();
    for prefix in ["disc ", "disk ", "cd ", "disc", "disk", "cd"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn count_direct_audio_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let p = entry.path();
            p.is_file() && soulbeet::audio::is_audio_path(&p)
        })
        .count()
}

/// Partitions newly linked library files under `target_root` into:
/// - `album_dirs`: parent directories holding multi-track albums to register in `ImportMode::Album`
/// - `singleton_files`: individual files to register in `ImportMode::Singleton`
///
/// Multi-disc subdirectories (`Disc 1`, `CD 2`, etc.) whose parent album folder is distinct from
/// `target_root` and contains no direct audio files are collapsed to their parent album folder so
/// beets registers the multi-disc release as a single album.
pub(crate) fn partition_paths_for_registration(
    target_root: &Path,
    linked_files: &[PathBuf],
    treat_multi_audio_dirs_as_album: bool,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut by_parent: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    let mut singleton_files: Vec<PathBuf> = Vec::new();
    let mut album_dirs: Vec<PathBuf> = Vec::new();

    for file in linked_files {
        match file.parent() {
            Some(dir) if dir != target_root => {
                by_parent
                    .entry(dir.to_path_buf())
                    .or_default()
                    .push(file.clone());
            }
            _ => singleton_files.push(file.clone()),
        }
    }

    for (dir, files) in by_parent {
        if is_singleton_dir_name(&dir) {
            singleton_files.extend(files);
            continue;
        }
        let is_album_dir = files.len() >= 2
            || (treat_multi_audio_dirs_as_album && count_direct_audio_files(&dir) >= 2);
        if is_album_dir {
            let mut register_dir = dir.clone();
            if is_disc_dir_name(&dir) {
                if let Some(album_parent) = dir.parent() {
                    if album_parent != target_root
                        && !is_singleton_dir_name(album_parent)
                        && count_direct_audio_files(album_parent) == 0
                    {
                        register_dir = album_parent.to_path_buf();
                    }
                }
            }
            album_dirs.push(register_dir);
        } else {
            singleton_files.extend(files);
        }
    }

    album_dirs.sort();
    album_dirs.dedup();
    singleton_files.sort();
    singleton_files.dedup();
    (album_dirs, singleton_files)
}

/// Snapshot of one user's Navidrome annotations on a legacy track before migration.
struct SavedAnnotation {
    user_id: String,
    source_song: NativeSong,
    snapshot: NavidromeAnnotationSnapshot,
}

pub(crate) struct ValidatedLegacyMigration {
    pub source_root: PathBuf,
    pub targets: Vec<(LegacyFolderWithOwner, PathBuf)>,
}

/// Validates that `legacy_path` has unmigrated `legacy_folders` rows, exists on
/// disk, and resolves to at least one distinct target folder.
pub(crate) async fn validate_legacy_migration(
    db: &SqlitePool,
    legacy_path: &str,
) -> Result<ValidatedLegacyMigration, Failure> {
    let rows = LegacyFolder::list_unmigrated_for_path_in(db, legacy_path)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    if rows.is_empty() {
        return Err(Failure::new(
            FailureCode::UnknownHandle,
            Stage::Share,
            RetryAdvice::NotRetryable,
            format!("No unmigrated legacy folder entry found for '{legacy_path}'"),
        ));
    }

    let source_root = canonical_folder_path(Path::new(legacy_path)).map_err(|e| {
        Failure::new(
            FailureCode::ShareFailed,
            Stage::Share,
            RetryAdvice::NotRetryable,
            format!("Could not resolve legacy folder '{legacy_path}': {e}"),
        )
    })?;

    if !source_root.is_dir() {
        return Err(Failure::new(
            FailureCode::ShareFailed,
            Stage::Share,
            RetryAdvice::NotRetryable,
            format!("Legacy folder '{}' does not exist on disk", source_root.display()),
        ));
    }

    let mut targets: Vec<(LegacyFolderWithOwner, PathBuf)> = Vec::new();
    for row in rows {
        let target_root = canonical_folder_path(Path::new(&row.target_path)).map_err(|e| {
            Failure::new(
                FailureCode::ShareFailed,
                Stage::Share,
                RetryAdvice::NotRetryable,
                format!(
                    "Could not resolve target folder '{}' for {}: {e}",
                    row.target_path, row.owner
                ),
            )
        })?;
        if target_root == source_root {
            continue;
        }
        targets.push((row, target_root));
    }

    if targets.is_empty() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Share,
            RetryAdvice::NotRetryable,
            "All target folders already equal the legacy folder path",
        ));
    }

    Ok(ValidatedLegacyMigration {
        source_root,
        targets,
    })
}

/// Runs a dry-run synchronously, or validates and spawns a real legacy folder
/// migration detached on the server so reverse proxies never time out.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_detached_legacy_migration(
    tracker: &Arc<LegacyMigrationTracker>,
    db: SqlitePool,
    listeners: Arc<dyn Listeners>,
    navidrome: Arc<dyn NavidromeOf>,
    music_path: Option<PathBuf>,
    queue: ImportQueue,
    actor: UserCtx,
    req: MigrateLegacyRequest,
) -> Result<LegacyMigrationState, Failure> {
    if req.dry_run {
        let guard = Guard::new(&db, listeners.as_ref(), music_path.as_deref());
        let report = migrate_legacy_folder(&guard, navidrome.as_ref(), &queue, &actor, req).await?;
        return Ok(LegacyMigrationState::Completed(report));
    }

    if tracker.is_running(&req.legacy_path) {
        return Err(already_running_failure(&req.legacy_path));
    }

    validate_legacy_migration(&db, &req.legacy_path).await?;
    let lease = tracker.try_begin(&req.legacy_path, req.remove_source_after)?;
    let running = LegacyMigrationState::Running {
        legacy_path: req.legacy_path.clone(),
        remove_source_after: req.remove_source_after,
    };

    tokio::spawn(async move {
        let guard = Guard::new(&db, listeners.as_ref(), music_path.as_deref());
        match migrate_legacy_folder(&guard, navidrome.as_ref(), &queue, &actor, req).await {
            Ok(report) => lease.complete(report),
            Err(failure) => lease.fail(failure.message),
        }
    });

    Ok(running)
}

/// Migrates a legacy/shared folder recorded in `legacy_folders` into per-user
/// hardlinks inside each participating user's personal folder.
pub(crate) async fn migrate_legacy_folder(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    actor: &UserCtx,
    req: MigrateLegacyRequest,
) -> Result<MigrateLegacyReport, Failure> {
    let ValidatedLegacyMigration {
        source_root,
        targets,
    } = validate_legacy_migration(guard.db, &req.legacy_path).await?;

    if !req.dry_run {
        for (_, target_root) in &targets {
            let _ = tokio::fs::create_dir_all(target_root).await;
        }
    }

    let walk_root = source_root.clone();
    let audio_files = tokio::task::spawn_blocking(move || walk_audio_files(&walk_root))
        .await
        .map_err(|e| {
            Failure::new(
                FailureCode::ShareFailed,
                Stage::Share,
                RetryAdvice::SameSourceLater,
                format!("Failed scanning legacy folder: {e}"),
            )
        })?;

    let target_users: Vec<String> = targets.iter().map(|(r, _)| r.owner.clone()).collect();
    let mut linked_count = 0usize;
    let mut already_present_count = 0usize;
    let mut failed_count = 0usize;
    let mut removed_source_count = 0usize;
    let mut hardlink_count = 0usize;
    let mut reflink_count = 0usize;
    let mut copy_count = 0usize;
    let mut warnings: Vec<String> = Vec::new();

    if req.dry_run {
        for src in &audio_files {
            let Ok(rel) = src.strip_prefix(&source_root) else {
                continue;
            };
            for (_, target_root) in &targets {
                let dst = target_root.join(rel);
                if dst.exists() {
                    already_present_count += 1;
                } else {
                    linked_count += 1;
                    match predict_link_mode(src, target_root) {
                        LinkMode::Hardlink => hardlink_count += 1,
                        LinkMode::Reflink => reflink_count += 1,
                        LinkMode::Copy => copy_count += 1,
                    }
                }
            }
        }
        return Ok(MigrateLegacyReport {
            legacy_path: req.legacy_path,
            dry_run: true,
            total_audio_files: audio_files.len(),
            target_users,
            linked_count,
            already_present_count,
            failed_count,
            removed_source_count,
            hardlink_count,
            reflink_count,
            copy_count,
            annotations_restored: 0,
            warnings,
        });
    }

    let actor_uid = UserId::new(&actor.user_id);
    if let Ok(own_navi) = navidrome.navidrome_of(&actor_uid).await {
        let _ = wait_for_idle_scan(&own_navi, IDLE_SCAN_WAIT_MAX).await;
    }

    // Best-effort snapshot of Navidrome annotations (ratings, stars, static playlists)
    // for each participating user on legacy files before linking/removing.
    let mut saved_annotations: Vec<(PathBuf, SavedAnnotation)> = Vec::new();
    for (row, _) in &targets {
        let uid = UserId::new(&row.legacy.user_id);
        let Ok(navi) = navidrome.navidrome_of(&uid).await else {
            continue;
        };
        let mut songs = Vec::new();
        let mut start = 0u32;
        const PAGE: u32 = 500;
        while let Ok(page) = navi.list_songs(start, start + PAGE).await {
            let count = page.songs.len() as u32;
            songs.extend(page.songs);
            if count < PAGE || songs.len() as u64 >= page.total {
                break;
            }
            start = start.saturating_add(PAGE);
        }
        for song in songs {
                let Ok((local, _)) =
                    paths::local_file_learning(guard.db, &song, guard.music_path, &uid).await
                else {
                    continue;
                };
                if !local.starts_with(&source_root) {
                    continue;
                }
                if let Some(snapshot) = snapshot_song_annotations(&navi, &song, &row.owner).await {
                    if let Ok(rel) = local.strip_prefix(&source_root) {
                        saved_annotations.push((
                            rel.to_path_buf(),
                            SavedAnnotation {
                                user_id: row.legacy.user_id.clone(),
                                source_song: song,
                                snapshot,
                            },
                        ));
                    }
                }
        }
    }

    let batch_id = uuid::Uuid::new_v4().to_string();
    let mut verified_removable: Vec<PathBuf> = Vec::new();
    // Collect newly linked destination files per target root so beets registration
    // runs in batches once per target user instead of spawning a subprocess per file.
    let mut to_register: Vec<(String, PathBuf, Vec<PathBuf>)> = Vec::new();
    let mut register_idx_by_root: HashMap<PathBuf, usize> = HashMap::new();
    for (row, target_root) in &targets {
        register_idx_by_root
            .entry(target_root.clone())
            .or_insert_with(|| {
                let idx = to_register.len();
                to_register.push((row.owner.clone(), target_root.clone(), Vec::new()));
                idx
            });
    }

    for src in &audio_files {
        let Ok(rel) = src.strip_prefix(&source_root) else {
            continue;
        };
        let mut all_targets_verified = true;

        for (row, target_root) in &targets {
            let dst = target_root.join(rel);
            if tokio::fs::try_exists(&dst).await.unwrap_or(false) {
                already_present_count += 1;
                let src_v = src.clone();
                let dst_v = dst.clone();
                let matches = tokio::task::spawn_blocking(move || {
                    verify_target_matches_source(&src_v, &dst_v, None)
                })
                .await
                .unwrap_or(false);
                if !matches {
                    all_targets_verified = false;
                    warnings.push(format!(
                        "Target '{}' already exists for {} with different content than source; source file will not be removed",
                        rel.display(),
                        row.owner
                    ));
                }
                continue;
            }

            let src_c = src.clone();
            let dst_c = dst.clone();
            let link_res = tokio::task::spawn_blocking(move || -> std::io::Result<(LinkMode, Vec<String>, bool)> {
                let mode = link_or_copy_file(&src_c, &dst_c)?;
                let verified = verify_target_matches_source(&src_c, &dst_c, Some(mode));
                let sidecars = find_sidecars(&src_c);
                let w = match dst_c.parent() {
                    Some(dst_dir) => share_sidecars(&sidecars, dst_dir, dst_c.file_stem()),
                    None => Vec::new(),
                };
                Ok((mode, w, verified))
            })
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))
            .and_then(|r| r);

            match link_res {
                Ok((mode, w, verified)) => {
                    warnings.extend(w);
                    linked_count += 1;
                    match mode {
                        LinkMode::Hardlink => hardlink_count += 1,
                        LinkMode::Reflink => reflink_count += 1,
                        LinkMode::Copy => copy_count += 1,
                    }
                    if !verified {
                        all_targets_verified = false;
                        warnings.push(format!(
                            "Could not verify linked target '{}' for {}; source file will not be removed",
                            rel.display(),
                            row.owner
                        ));
                    }
                    if let Some(&idx) = register_idx_by_root.get(target_root) {
                        to_register[idx].2.push(dst.clone());
                    }
                    let _ = TrackShareRow::insert_in(
                        guard.db,
                        &NewTrackShare {
                            batch_id: &batch_id,
                            sender_user_id: &actor.user_id,
                            recipient_user_id: &row.legacy.user_id,
                            source_song_id: "",
                            target_song_id: None,
                            source_path: &src.to_string_lossy(),
                            target_path: &dst.to_string_lossy(),
                            artist: "",
                            album: "",
                            title: src
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or(""),
                            link_mode: mode,
                            origin: ShareOrigin::Migration,
                        },
                    )
                    .await;
                }
                Err(e) => {
                    failed_count += 1;
                    all_targets_verified = false;
                    warnings.push(format!(
                        "Failed migrating {} to {}: {e}",
                        rel.display(),
                        row.owner
                    ));
                }
            }
        }

        if all_targets_verified {
            verified_removable.push(src.clone());
        }
    }

    // Batch-register newly linked files into each user's beets library in place
    // (`-A -C -M -W`, plugins disabled, hardlink write guard active).
    // Multi-track album folders are registered in `ImportMode::Album` so beets
    // preserves album grouping and duplicate detection; single-track folders stay
    // in `ImportMode::Singleton`.
    for (owner, target_root, paths) in to_register {
        if paths.is_empty() {
            continue;
        }
        let (album_dirs, singleton_files) =
            partition_paths_for_registration(&target_root, &paths, false);
        for (mode, batch_paths) in [
            (ImportMode::Album, album_dirs),
            (ImportMode::Singleton, singleton_files),
        ] {
            if batch_paths.is_empty() {
                continue;
            }
            for chunk in batch_paths.chunks(REGISTER_BATCH_CHUNK_SIZE) {
                let result = queue
                    .register_in_place_batch(&target_root, chunk.to_vec(), mode)
                    .await;
                match result.outcome {
                    ImportOutcome::Imported {
                        warnings: batch_warnings,
                        ..
                    } => {
                        for w in batch_warnings {
                            warn!("Beets batch registration warning for {owner}: {w}");
                            warnings.push(format!("Beets registration warning for {owner}: {w}"));
                        }
                    }
                    ImportOutcome::Skipped(SkipReason::NothingToImport) => {
                        warn!("Beets batch registration found nothing to import for {owner}");
                        warnings.push(format!(
                            "Beets registration found nothing to import for {owner}"
                        ));
                    }
                    ImportOutcome::Skipped(_) => {}
                    ImportOutcome::Refused { issue } => {
                        warn!("Beets batch registration refused for {owner}: {issue}");
                        warnings.push(format!(
                            "Beets registration skipped for {owner}: {issue}"
                        ));
                    }
                    ImportOutcome::Failed { message, .. } => {
                        warn!("Beets batch registration failed for {owner}: {message}");
                        warnings.push(format!(
                            "Beets registration failed for {owner}: {message}"
                        ));
                    }
                    ImportOutcome::TimedOut { .. } => {
                        warn!("Beets batch registration timed out for {owner}");
                        warnings.push(format!("Beets registration timed out for {owner}"));
                    }
                    ImportOutcome::LookupFailed { message, .. } => {
                        warn!("Beets batch registration lookup failed for {owner}: {message}");
                        warnings.push(format!(
                            "Beets registration failed for {owner}: {message}"
                        ));
                    }
                }
            }
        }
    }

    // Trigger Navidrome scan so newly hardlinked target files get indexed.
    let mut annotations_restored = 0usize;
    let mut scan_outcome: Option<ScanWaitOutcome> = None;
    let mut scan_and_restore_completed = saved_annotations.is_empty();
    if linked_count > 0 || !saved_annotations.is_empty() {
        if let Ok(own_navi) = navidrome.navidrome_of(&actor_uid).await {
            scan_outcome = Some(
                trigger_and_wait_scan(
                    guard.db,
                    navidrome,
                    &actor_uid,
                    &own_navi,
                    Stage::Share,
                    SCAN_WAIT_MAX,
                )
                .await,
            );
        }

        // Always attempt annotation restoration even when the triggered scan returned
        // NoScanAccount, TimedOut, or Failed, because Navidrome's filesystem watcher
        // or a previous pass may already have indexed the target files.
        if !saved_annotations.is_empty() {
            for (rel, saved) in &saved_annotations {
                let Some((_, target_root)) = targets
                    .iter()
                    .find(|(r, _)| r.legacy.user_id == saved.user_id)
                else {
                    continue;
                };
                let target_file = target_root.join(rel);
                let uid = UserId::new(&saved.user_id);
                let Ok(navi) = navidrome.navidrome_of(&uid).await else {
                    continue;
                };
                let item = ImportedItem {
                    path: target_file.clone(),
                    recording_mbid: saved.source_song.mbz_recording_id.clone(),
                    artist: saved.source_song.artist.clone(),
                    title: saved.source_song.title.clone(),
                    album: saved.source_song.album.clone(),
                    beets_id: None,
                    release_mbid: None,
                    match_per_mille: None,
                };
                let Ok(Some(cands)) = guard.listeners.songs_for_item(&uid, &item).await else {
                    continue;
                };
                let _ = paths::learn_in(guard.db, &cands, &target_file).await;
                let Ok(canon_target) = std::fs::canonicalize(&target_file) else {
                    continue;
                };
                let mut new_song_id = None;
                for c in cands {
                    if let Ok((local, _)) =
                        paths::local_file_learning(guard.db, &c, guard.music_path, &uid).await
                    {
                        if local == canon_target {
                            new_song_id = Some(c.id);
                            break;
                        }
                    }
                }
                let Some(new_id) = new_song_id else {
                    continue;
                };
                restore_song_annotations(&navi, &saved.snapshot, &new_id).await;
                annotations_restored += 1;
            }
            scan_and_restore_completed = annotations_restored == saved_annotations.len();
        }
    }

    let annotation_failure_detail = if !saved_annotations.is_empty() && !scan_and_restore_completed
    {
        let total_saved = saved_annotations.len();
        let scan_note = match &scan_outcome {
            Some(ScanWaitOutcome::NoScanAccount) => {
                "Navidrome scan could not be triggered because no linked Navidrome account is an admin; wait for Navidrome's watcher or run a manual scan and retry"
            }
            Some(ScanWaitOutcome::TimedOut) => {
                "Navidrome scan timed out before all target tracks were indexed; wait for the scan to finish and retry"
            }
            Some(ScanWaitOutcome::Failed(f)) => f.message.as_str(),
            Some(ScanWaitOutcome::Completed) => {
                "Navidrome scan completed, but some target tracks were not found in Navidrome"
            }
            None => {
                "no linked Navidrome account was available to trigger a scan; run a manual Navidrome scan and retry"
            }
        };
        Some(format!(
            "only {annotations_restored}/{total_saved} Navidrome annotation(s) could be restored ({scan_note})"
        ))
    } else {
        None
    };

    // Optional safe cleanup of legacy files ONLY after verifying:
    //   1. No active user folder equals, contains, or is contained by source_root
    //   2. Zero migration failures occurred
    //   3. All saved Navidrome annotations were restored
    //   4. Every target file passed inode or SHA-256 digest verification
    let mut removal_refused = false;
    if req.remove_source_after {
        if failed_count > 0 {
            removal_refused = true;
            warnings.push(format!(
                "Refused to remove legacy source files because {failed_count} file(s) failed to migrate"
            ));
        } else if let Some(detail) = &annotation_failure_detail {
            removal_refused = true;
            warnings.push(format!(
                "Refused to remove legacy source files because {detail}"
            ));
        } else {
            match find_overlapping_active_folder(guard.db, &source_root).await {
                Ok(Some(active)) => {
                    removal_refused = true;
                    warnings.push(format!(
                        "Refused to remove legacy source files because '{}' overlaps active library folder '{}'",
                        source_root.display(),
                        active.display()
                    ));
                }
                Err(e) => {
                    removal_refused = true;
                    warnings.push(format!(
                        "Refused to remove legacy source files: could not check active folders: {e}"
                    ));
                }
                Ok(None) => {
                    for src in &verified_removable {
                        let _ = queue.forget(&source_root, src).await;
                        match tokio::fs::remove_file(src).await {
                            Ok(()) => {
                                removed_source_count += 1;
                            }
                            Err(e) => {
                                warnings.push(format!(
                                    "Could not remove legacy file {}: {e}",
                                    src.display()
                                ));
                            }
                        }
                    }
                    if removed_source_count > 0 {
                        if let Ok(own_navi) = navidrome.navidrome_of(&actor_uid).await {
                            let _ = trigger_and_wait_scan(
                                guard.db,
                                navidrome,
                                &actor_uid,
                                &own_navi,
                                Stage::Share,
                                SCAN_WAIT_MAX,
                            )
                            .await;
                        }
                    }
                }
            }
        }
    } else if let Some(detail) = &annotation_failure_detail {
        warnings.push(format!("Navidrome annotation restoration incomplete: {detail}"));
    }

    if failed_count == 0 && !removal_refused && annotation_failure_detail.is_none() {
        if let Err(e) = LegacyFolder::mark_path_migrated_in(guard.db, &req.legacy_path).await {
            warn!("Could not mark legacy path '{}' migrated: {e}", req.legacy_path);
        }
        info!(
            "Migrated legacy folder '{}' ({} linked, {} already present, {} source removed)",
            req.legacy_path, linked_count, already_present_count, removed_source_count
        );
    }

    Ok(MigrateLegacyReport {
        legacy_path: req.legacy_path,
        dry_run: false,
        total_audio_files: audio_files.len(),
        target_users,
        linked_count,
        already_present_count,
        failed_count,
        removed_source_count,
        hardlink_count,
        reflink_count,
        copy_count,
        annotations_restored,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Role;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::jobs::runner::Acquire;
    use crate::test_navidrome::NavidromeFor;

    fn admin_ctx() -> UserCtx {
        UserCtx {
            user_id: "alice".into(),
            username: "alice".into(),
            role: Role::Admin,
        }
    }

    async fn insert_legacy(
        db: &SqlitePool,
        id: &str,
        user_id: &str,
        legacy_path: &Path,
        target_folder_id: &str,
    ) {
        sqlx::query(
            "INSERT INTO legacy_folders (id, user_id, name, path, was_shared, target_folder_id) \
             VALUES (?, ?, 'Legacy', ?, 1, ?)",
        )
        .bind(id)
        .bind(user_id)
        .bind(legacy_path.to_str().unwrap())
        .bind(target_folder_id)
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn refuses_removing_source_when_legacy_path_overlaps_active_user_folder() {
        let lib = Library::new().await;
        let (acq, _effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        // Alice's active folder is lib.root/music/alice (created by Library::new).
        // Record a bogus legacy row pointing at Alice's live folder with Bob as recipient!
        let alice_dir = lib.root.join("music/alice");
        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-overlap", "bob", &alice_dir, &bob_folder_id).await;

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: alice_dir.to_string_lossy().into_owned(),
                remove_source_after: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.linked_count, 1);
        assert_eq!(report.removed_source_count, 0);
        assert!(
            report.warnings.iter().any(|w| w.contains("overlaps active library folder")),
            "expected active-folder overlap warning, got: {:?}",
            report.warnings
        );
        // Alice's live file MUST still exist on disk!
        assert!(alice_dir.join("A/x.flac").exists());
    }

    #[tokio::test]
    async fn refuses_removing_source_when_already_present_target_has_same_size_but_different_bytes() {
        let lib = Library::new().await;
        let (acq, _effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let shared_dir = lib.root.join("music/shared_legacy");
        let bob_dir = lib.root.join("music/bob");
        std::fs::create_dir_all(shared_dir.join("Artist")).unwrap();
        std::fs::create_dir_all(bob_dir.join("Artist")).unwrap();
        // Same byte length (12 bytes) but completely different audio content!
        std::fs::write(shared_dir.join("Artist/01.flac"), b"ORIGINAL_12B").unwrap();
        std::fs::write(bob_dir.join("Artist/01.flac"), b"DIFFERENT_12").unwrap();

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-diff", "bob", &shared_dir, &bob_folder_id).await;

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: shared_dir.to_string_lossy().into_owned(),
                remove_source_after: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.already_present_count, 1);
        assert_eq!(report.removed_source_count, 0);
        assert!(
            shared_dir.join("Artist/01.flac").exists(),
            "source file must NOT be removed when target has different bytes"
        );
    }

    #[tokio::test]
    async fn removes_source_safely_when_inode_or_sha256_matches() {
        let lib = Library::new().await;
        let (acq, _effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let shared_dir = lib.root.join("music/shared_ok");
        let bob_dir = lib.root.join("music/bob");
        std::fs::create_dir_all(shared_dir.join("Artist")).unwrap();
        std::fs::create_dir_all(bob_dir.join("Artist")).unwrap();
        // Track 1: will be freshly hardlinked (verified via inode)
        std::fs::write(shared_dir.join("Artist/01.flac"), b"TRACK_ONE_DATA").unwrap();
        // Track 2: already present at target as a separate copy with identical SHA-256
        std::fs::write(shared_dir.join("Artist/02.flac"), b"TRACK_TWO_DATA").unwrap();
        std::fs::write(bob_dir.join("Artist/02.flac"), b"TRACK_TWO_DATA").unwrap();

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-ok", "bob", &shared_dir, &bob_folder_id).await;

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: shared_dir.to_string_lossy().into_owned(),
                remove_source_after: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.linked_count, 1);
        assert_eq!(report.already_present_count, 1);
        assert_eq!(report.removed_source_count, 2);
        assert!(!shared_dir.join("Artist/01.flac").exists());
        assert!(!shared_dir.join("Artist/02.flac").exists());
        assert_eq!(
            std::fs::read(bob_dir.join("Artist/01.flac")).unwrap(),
            b"TRACK_ONE_DATA"
        );
        assert_eq!(
            std::fs::read(bob_dir.join("Artist/02.flac")).unwrap(),
            b"TRACK_TWO_DATA"
        );
    }

    #[tokio::test]
    async fn batches_beets_registration_once_per_target_user_and_skips_already_present() {
        let lib = Library::new().await;
        let (acq, effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let shared_dir = lib.root.join("music/shared_batch");
        let alice_dir = lib.root.join("music/alice");
        let bob_dir = lib.root.join("music/bob");
        std::fs::create_dir_all(shared_dir.join("Band/Album")).unwrap();
        std::fs::create_dir_all(alice_dir.join("Band/Album")).unwrap();
        std::fs::create_dir_all(bob_dir.join("Band/Album")).unwrap();

        std::fs::write(shared_dir.join("Band/Album/01.flac"), b"TRACK_1").unwrap();
        std::fs::write(shared_dir.join("Band/Album/02.flac"), b"TRACK_2").unwrap();
        std::fs::write(shared_dir.join("Band/Album/03.flac"), b"TRACK_3").unwrap();
        // Track 01 already exists in Bob's library, so Bob only needs 02 and 03 registered.
        std::fs::write(bob_dir.join("Band/Album/01.flac"), b"TRACK_1").unwrap();

        let alice_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'alice'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-batch-a", "alice", &shared_dir, &alice_folder_id).await;
        insert_legacy(&lib.db, "leg-batch-b", "bob", &shared_dir, &bob_folder_id).await;

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: shared_dir.to_string_lossy().into_owned(),
                remove_source_after: false,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.total_audio_files, 3);
        assert_eq!(report.linked_count, 5);
        assert_eq!(report.already_present_count, 1);

        // Must never spawn per-file register_in_place calls.
        assert!(
            effects.importer().registers().is_empty(),
            "expected zero single-file register_in_place calls, got {:?}",
            effects.importer().registers()
        );

        // Must invoke register_in_place_batch exactly once per target user.
        let batches = effects.importer().register_batches();
        assert_eq!(batches.len(), 2, "expected 1 batch per user, got {batches:?}");

        let canon_alice = std::fs::canonicalize(&alice_dir).unwrap();
        let canon_bob = std::fs::canonicalize(&bob_dir).unwrap();

        let alice_batch = batches
            .iter()
            .find(|(lib_root, _, _)| *lib_root == canon_alice)
            .expect("alice batch missing");
        assert_eq!(alice_batch.2, ImportMode::Album);
        assert_eq!(alice_batch.1, vec![canon_alice.join("Band/Album")]);

        let bob_batch = batches
            .iter()
            .find(|(lib_root, _, _)| *lib_root == canon_bob)
            .expect("bob batch missing");
        assert_eq!(bob_batch.2, ImportMode::Album);
        assert_eq!(bob_batch.1, vec![canon_bob.join("Band/Album")]);
    }

    #[tokio::test]
    async fn registers_multi_track_albums_in_album_mode_and_singletons_in_singleton_mode() {
        let lib = Library::new().await;
        let (acq, effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let shared_dir = lib.root.join("music/shared_mixed");
        let bob_dir = lib.root.join("music/bob");
        // Multi-track album
        std::fs::create_dir_all(shared_dir.join("Band/Album")).unwrap();
        std::fs::write(shared_dir.join("Band/Album/01.flac"), b"T1").unwrap();
        std::fs::write(shared_dir.join("Band/Album/02.flac"), b"T2").unwrap();
        // Multi-disc album (should collapse to parent album folder)
        std::fs::create_dir_all(shared_dir.join("Band/Double/Disc 1")).unwrap();
        std::fs::create_dir_all(shared_dir.join("Band/Double/Disc 2")).unwrap();
        std::fs::write(shared_dir.join("Band/Double/Disc 1/01.flac"), b"D1T1").unwrap();
        std::fs::write(shared_dir.join("Band/Double/Disc 1/02.flac"), b"D1T2").unwrap();
        std::fs::write(shared_dir.join("Band/Double/Disc 2/01.flac"), b"D2T1").unwrap();
        std::fs::write(shared_dir.join("Band/Double/Disc 2/02.flac"), b"D2T2").unwrap();
        // Single track
        std::fs::create_dir_all(shared_dir.join("Solo/OneOff")).unwrap();
        std::fs::write(shared_dir.join("Solo/OneOff/track.flac"), b"SOLO").unwrap();
        // Explicit Singles folder with 2 tracks (must stay Singleton)
        std::fs::create_dir_all(shared_dir.join("Artist/Singles")).unwrap();
        std::fs::write(shared_dir.join("Artist/Singles/a.flac"), b"SA").unwrap();
        std::fs::write(shared_dir.join("Artist/Singles/b.flac"), b"SB").unwrap();

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-mixed", "bob", &shared_dir, &bob_folder_id).await;

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: shared_dir.to_string_lossy().into_owned(),
                remove_source_after: false,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.total_audio_files, 9);
        assert_eq!(report.linked_count, 9);
        assert!(effects.importer().registers().is_empty());

        let batches = effects.importer().register_batches();
        assert_eq!(batches.len(), 2, "expected 1 album batch + 1 singleton batch, got {batches:?}");
        let canon_bob = std::fs::canonicalize(&bob_dir).unwrap();

        let album_batch = batches
            .iter()
            .find(|(_, _, mode)| *mode == ImportMode::Album)
            .expect("album batch missing");
        assert_eq!(album_batch.0, canon_bob);
        assert_eq!(
            album_batch.1,
            vec![
                canon_bob.join("Band/Album"),
                canon_bob.join("Band/Double"),
            ]
        );

        let singleton_batch = batches
            .iter()
            .find(|(_, _, mode)| *mode == ImportMode::Singleton)
            .expect("singleton batch missing");
        assert_eq!(singleton_batch.0, canon_bob);
        assert_eq!(
            singleton_batch.1,
            vec![
                canon_bob.join("Artist/Singles/a.flac"),
                canon_bob.join("Artist/Singles/b.flac"),
                canon_bob.join("Solo/OneOff/track.flac"),
            ]
        );
    }

    struct BlockingNavidrome {
        started: Arc<tokio::sync::Notify>,
        released: Arc<std::sync::atomic::AtomicBool>,
        release: Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl NavidromeOf for BlockingNavidrome {
        async fn navidrome_of(
            &self,
            _user: &UserId,
        ) -> Result<Arc<soulbeet::NavidromeClient>, crate::services::NavidromeLookupError> {
            if !self.released.load(std::sync::atomic::Ordering::SeqCst) {
                self.started.notify_one();
                while !self.released.load(std::sync::atomic::Ordering::SeqCst) {
                    self.release.notified().await;
                }
            }
            Err(crate::services::NavidromeLookupError::NotLinked)
        }
    }

    #[tokio::test]
    async fn detached_migration_prevents_concurrent_duplicate_and_tracks_completion() {
        let lib = Library::new().await;
        let (acq, effects) = Acquire::for_test(lib.db.clone());
        let tracker = Arc::new(LegacyMigrationTracker::new());

        let shared_dir = lib.root.join("music/shared_async");
        std::fs::create_dir_all(shared_dir.join("Artist")).unwrap();
        std::fs::write(shared_dir.join("Artist/01.flac"), b"ASYNC_TRACK").unwrap();

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-async", "bob", &shared_dir, &bob_folder_id).await;

        let started = Arc::new(tokio::sync::Notify::new());
        let released = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let release = Arc::new(tokio::sync::Notify::new());
        let navidrome: Arc<dyn NavidromeOf> = Arc::new(BlockingNavidrome {
            started: Arc::clone(&started),
            released: Arc::clone(&released),
            release: Arc::clone(&release),
        });
        let legacy_path = shared_dir.to_string_lossy().into_owned();

        let state = start_detached_legacy_migration(
            &tracker,
            lib.db.clone(),
            lib.fake.clone(),
            Arc::clone(&navidrome),
            None,
            acq.queue.clone(),
            admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: legacy_path.clone(),
                remove_source_after: false,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(
            state,
            LegacyMigrationState::Running {
                legacy_path: legacy_path.clone(),
                remove_source_after: false,
            }
        );

        // Wait until the detached task is actively executing inside migrate_legacy_folder.
        started.notified().await;

        assert_eq!(
            tracker.status(&legacy_path),
            Some(LegacyMigrationState::Running {
                legacy_path: legacy_path.clone(),
                remove_source_after: false,
            })
        );

        // Concurrent duplicate run for the same path (and with a trailing slash) must be refused.
        for dup_path in [legacy_path.clone(), format!("{legacy_path}/")] {
            let err = start_detached_legacy_migration(
                &tracker,
                lib.db.clone(),
                lib.fake.clone(),
                Arc::clone(&navidrome),
                None,
                acq.queue.clone(),
                admin_ctx(),
                MigrateLegacyRequest {
                    legacy_path: dup_path,
                    remove_source_after: false,
                    dry_run: false,
                },
            )
            .await
            .unwrap_err();
            assert_eq!(err.code, FailureCode::AlreadyRunning);
            assert!(
                err.message.contains("already running"),
                "expected already running error, got: {}",
                err.message
            );
        }

        // Release the blocked migration and wait for Completed status.
        released.store(true, std::sync::atomic::Ordering::SeqCst);
        release.notify_waiters();
        let completed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(LegacyMigrationState::Completed(report)) = tracker.status(&legacy_path)
                {
                    return report;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("detached migration never transitioned to Completed");

        assert_eq!(completed.linked_count, 1);
        assert_eq!(completed.failed_count, 0);
        assert_eq!(effects.importer().register_batches().len(), 1);
    }

    #[tokio::test]
    async fn detached_migration_tracks_failure_and_recovers_on_panic() {
        let tracker = Arc::new(LegacyMigrationTracker::new());
        let path = "/tmp/nonexistent-legacy-tracker-test";

        // 1. Explicit failure transitions Running -> Failed and allows a subsequent run.
        let lease = tracker.try_begin(path, false).unwrap();
        assert!(tracker.is_running(path));
        lease.fail("simulated I/O failure".into());
        assert_eq!(
            tracker.status(path),
            Some(LegacyMigrationState::Failed {
                legacy_path: path.into(),
                error: "simulated I/O failure".into(),
            })
        );
        assert!(!tracker.is_running(path));

        // 2. Dropping a lease without completing (e.g. task panic) transitions Running -> Failed.
        let lease2 = tracker.try_begin(path, true).unwrap();
        let panic_handle = tokio::spawn(async move {
            let _held = lease2;
            panic!("boom");
        });
        assert!(panic_handle.await.is_err());

        match tracker.status(path) {
            Some(LegacyMigrationState::Failed { legacy_path, error }) => {
                assert_eq!(legacy_path, path);
                assert!(error.contains("stopped unexpectedly"), "{error}");
            }
            other => panic!("expected Failed after panic, got {other:?}"),
        }

        // 3. Path is not stuck in Running after panic; a fresh run can begin.
        let lease3 = tracker.try_begin(path, false).unwrap();
        lease3.fail("done".into());
    }

    #[tokio::test]
    async fn restores_annotations_and_removes_source_when_scan_returns_no_scan_account_but_targets_are_indexed()
    {
        use crate::test_navidrome::{subsonic_failed, subsonic_ok, user_body, NavidromeStub};

        let lib = Library::new().await;
        let (acq, _effects) = Acquire::for_test(lib.db.clone());
        let navi = NavidromeStub::start();

        let shared_dir = lib.root.join("music/shared_noscan");
        let bob_dir = lib.root.join("music/bob");
        std::fs::create_dir_all(shared_dir.join("Artist")).unwrap();
        std::fs::create_dir_all(bob_dir.join("Artist")).unwrap();
        let src_file = shared_dir.join("Artist/01.flac");
        let dst_file = bob_dir.join("Artist/01.flac");
        std::fs::write(&src_file, b"WATCHER_INDEXED_TRACK").unwrap();

        let canon_src = std::fs::canonicalize(&src_file).unwrap();
        let rel_dst = dst_file
            .strip_prefix(&lib.root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let rel_src = canon_src
            .strip_prefix(std::fs::canonicalize(&lib.root).unwrap())
            .unwrap()
            .to_string_lossy()
            .into_owned();

        // Non-admin Navidrome users -> startScan returns code 50 (NOT_AUTHORIZED), so
        // trigger_and_wait_scan returns ScanWaitOutcome::NoScanAccount.
        navi.answer("/rest/getUser", &[&user_body(false)]);
        navi.answer(
            "/rest/startScan",
            &[&subsonic_failed(50, "User is not authorized")],
        );
        navi.answer(
            "/rest/getScanStatus",
            &[&subsonic_ok(
                r#""scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-14T21:00:00Z"}"#,
            )],
        );
        let song_json = serde_json::json!([{
            "id": "legacy-s1",
            "title": "Track One",
            "artist": "Artist",
            "album": "Album",
            "albumArtist": "Artist",
            "path": rel_src,
            "size": 21,
            "libraryId": 1,
            "libraryPath": lib.root.to_string_lossy(),
            "missing": false,
            "updatedAt": "2026-11-14T21:00:00Z",
            "rating": 4,
            "starred": true
        }])
        .to_string();
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&song_json]);
        navi.answer("/api/song/legacy-s1/playlists", &["[]"]);

        // Navidrome's watcher already indexed Bob's target path (using the same relative path
        // prefix under music_path = Some(&lib.root)).
        lib.fake.file(
            NativeSong {
                id: "bob-target-s1".into(),
                path: rel_dst,
                title: "Track One".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                size: 21,
                ..lib.record("s1")
            },
            "al-bob",
        );
        lib.fake.sees("bob", "bob-target-s1");

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-noscan", "bob", &shared_dir, &bob_folder_id).await;

        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), Some(lib.root.as_path()));
        let legacy_path = shared_dir.to_string_lossy().into_owned();

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: legacy_path.clone(),
                remove_source_after: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.linked_count, 1);
        assert_eq!(report.annotations_restored, 1);
        assert_eq!(report.removed_source_count, 1);
        assert!(report.warnings.is_empty(), "unexpected warnings: {:?}", report.warnings);
        assert!(!src_file.exists(), "source file should be removed after full restoration");
        assert!(dst_file.exists(), "target hardlink must exist");

        // Legacy folder row must be marked migrated.
        let remaining = LegacyFolder::list_unmigrated_for_path_in(&lib.db, &legacy_path)
            .await
            .unwrap();
        assert!(remaining.is_empty(), "legacy folder should be marked migrated");

        // Rating and star must have been restored onto bob-target-s1.
        let set_rating_posts = navi.posted("/rest/setRating");
        assert!(
            set_rating_posts
                .iter()
                .any(|body| body.contains("id=bob-target-s1") && body.contains("rating=4")),
            "expected setRating on bob-target-s1, got: {set_rating_posts:?}"
        );
        let star_posts = navi.posted("/rest/star");
        assert!(
            star_posts.iter().any(|body| body.contains("id=bob-target-s1")),
            "expected star on bob-target-s1, got: {star_posts:?}"
        );
    }

    #[tokio::test]
    async fn reports_actionable_warning_when_annotations_cannot_be_restored_under_no_scan_account()
    {
        use crate::test_navidrome::{subsonic_failed, subsonic_ok, user_body, NavidromeStub};

        let lib = Library::new().await;
        let (acq, _effects) = Acquire::for_test(lib.db.clone());
        let navi = NavidromeStub::start();

        let shared_dir = lib.root.join("music/shared_noscan_unindexed");
        std::fs::create_dir_all(shared_dir.join("Artist")).unwrap();
        let src_file = shared_dir.join("Artist/01.flac");
        std::fs::write(&src_file, b"NOT_INDEXED_YET").unwrap();

        let canon_src = std::fs::canonicalize(&src_file).unwrap();
        let rel_src = canon_src
            .strip_prefix(std::fs::canonicalize(&lib.root).unwrap())
            .unwrap()
            .to_string_lossy()
            .into_owned();

        navi.answer("/rest/getUser", &[&user_body(false)]);
        navi.answer(
            "/rest/startScan",
            &[&subsonic_failed(50, "User is not authorized")],
        );
        navi.answer(
            "/rest/getScanStatus",
            &[&subsonic_ok(
                r#""scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-14T21:00:00Z"}"#,
            )],
        );
        let song_json = serde_json::json!([{
            "id": "legacy-unindexed",
            "title": "Unindexed Track",
            "artist": "Artist",
            "album": "Album",
            "albumArtist": "Artist",
            "path": rel_src,
            "size": 15,
            "libraryId": 1,
            "libraryPath": lib.root.to_string_lossy(),
            "missing": false,
            "updatedAt": "2026-11-14T21:00:00Z",
            "rating": 5,
            "starred": false
        }])
        .to_string();
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&song_json]);
        navi.answer("/api/song/legacy-unindexed/playlists", &["[]"]);

        // Target is NOT registered in lib.fake, so annotation restoration finds 0/1.
        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-noscan-unidx", "bob", &shared_dir, &bob_folder_id).await;

        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), Some(lib.root.as_path()));
        let legacy_path = shared_dir.to_string_lossy().into_owned();

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: legacy_path.clone(),
                remove_source_after: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.linked_count, 1);
        assert_eq!(report.annotations_restored, 0);
        assert_eq!(report.removed_source_count, 0);
        assert!(src_file.exists(), "source file must be preserved when annotations could not be restored");
        assert!(
            report.warnings.iter().any(|w| {
                w.contains("0/1") && w.contains("no linked Navidrome account is an admin")
            }),
            "expected specific 0/1 + NoScanAccount warning, got: {:?}",
            report.warnings
        );
        let remaining = LegacyFolder::list_unmigrated_for_path_in(&lib.db, &legacy_path)
            .await
            .unwrap();
        assert_eq!(remaining.len(), 1, "legacy folder must remain unmigrated for retry");
    }

    #[tokio::test]
    async fn keeps_legacy_folder_unmigrated_when_remove_source_is_false_and_annotations_incomplete()
    {
        use crate::test_navidrome::{subsonic_failed, subsonic_ok, user_body, NavidromeStub};

        let lib = Library::new().await;
        let (acq, _effects) = Acquire::for_test(lib.db.clone());
        let navi = NavidromeStub::start();

        let shared_dir = lib.root.join("music/shared_keep_retryable");
        std::fs::create_dir_all(shared_dir.join("Artist")).unwrap();
        let src_file = shared_dir.join("Artist/01.flac");
        std::fs::write(&src_file, b"RETRYABLE_TRACK").unwrap();

        let canon_src = std::fs::canonicalize(&src_file).unwrap();
        let rel_src = canon_src
            .strip_prefix(std::fs::canonicalize(&lib.root).unwrap())
            .unwrap()
            .to_string_lossy()
            .into_owned();

        navi.answer("/rest/getUser", &[&user_body(false)]);
        navi.answer(
            "/rest/startScan",
            &[&subsonic_failed(50, "User is not authorized")],
        );
        navi.answer(
            "/rest/getScanStatus",
            &[&subsonic_ok(
                r#""scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-14T21:00:00Z"}"#,
            )],
        );
        let song_json = serde_json::json!([{
            "id": "legacy-retryable",
            "title": "Retryable Track",
            "artist": "Artist",
            "album": "Album",
            "albumArtist": "Artist",
            "path": rel_src,
            "size": 15,
            "libraryId": 1,
            "libraryPath": lib.root.to_string_lossy(),
            "missing": false,
            "updatedAt": "2026-11-14T21:00:00Z",
            "rating": 5,
            "starred": true
        }])
        .to_string();
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&song_json]);
        navi.answer("/api/song/legacy-retryable/playlists", &["[]"]);

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-keep-retry", "bob", &shared_dir, &bob_folder_id).await;

        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), Some(lib.root.as_path()));
        let legacy_path = shared_dir.to_string_lossy().into_owned();

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: legacy_path.clone(),
                remove_source_after: false,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.linked_count, 1);
        assert_eq!(report.annotations_restored, 0);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("Navidrome annotation restoration incomplete") && w.contains("0/1")),
            "expected incomplete annotation warning, got: {:?}",
            report.warnings
        );

        let migrated_at: Option<String> =
            sqlx::query_scalar("SELECT migrated_at FROM legacy_folders WHERE id = 'leg-keep-retry'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        assert!(
            migrated_at.is_none(),
            "migrated_at must remain NULL when annotation restoration is incomplete"
        );
        let remaining = LegacyFolder::list_unmigrated_for_path_in(&lib.db, &legacy_path)
            .await
            .unwrap();
        assert_eq!(remaining.len(), 1);
    }

    #[tokio::test]
    async fn surfaces_batch_registration_warnings_and_nothing_to_import() {
        let lib = Library::new().await;
        let (acq, effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let shared_dir = lib.root.join("music/shared_batch_warn");
        std::fs::create_dir_all(shared_dir.join("Band")).unwrap();
        std::fs::write(shared_dir.join("Band/01.flac"), b"WARN_TRACK").unwrap();

        let alice_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'alice'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-bw-a", "alice", &shared_dir, &alice_folder_id).await;
        insert_legacy(&lib.db, "leg-bw-b", "bob", &shared_dir, &bob_folder_id).await;

        effects.importer().script(soulbeet::ImportResult {
            outcome: ImportOutcome::Imported {
                untagged: true,
                warnings: vec!["could not read tag on 01.flac".into()],
                items: vec![],
                failure: None,
            },
            output_tail: String::new(),
            tasks: soulbeet::TaskCount {
                imported: 1,
                total: 1,
            },
            choices: None,
            user_action: None,
            removals: vec![],
            files: vec![],
            imported_source_paths: vec![],
            skipped_source_paths: vec![],
        });
        effects.importer().script(soulbeet::ImportResult::nothing_to_import());

        let report = migrate_legacy_folder(
            &guard,
            &navidrome,
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: shared_dir.to_string_lossy().into_owned(),
                remove_source_after: false,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("could not read tag on 01.flac")),
            "expected partial batch warning in report, got: {:?}",
            report.warnings
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("found nothing to import")),
            "expected NothingToImport warning in report, got: {:?}",
            report.warnings
        );
    }
}
