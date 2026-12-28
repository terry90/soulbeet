//! Admin migration tool for retired legacy/shared folders recorded in
//! `legacy_folders` during the single-folder-per-user upgrade.
//!
//! Splits each legacy folder into per-user hardlinks inside each participating
//! user's personal library folder, registers files in each user's beets DB,
//! best-effort carries over Navidrome ratings/stars/static playlist entries,
//! and optionally removes legacy copies ONLY after verifying every target link
//! exists on disk with matching byte size.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use soulbeet::navidrome::models::NativeSong;
use soulbeet::navidrome::{NavidromeClient, NavidromeError, StarTarget};
use soulbeet::{ImportMode, ImportOutcome, ImportedItem, RegisterDuplicates, SkipReason};
use sqlx::SqlitePool;
use tracing::{info, warn};

use super::link::{link_or_copy_file, predict_link_mode, share_sidecars};
use super::{
    dir_has_audio, find_sidecars, is_album_art, trigger_and_wait_scan, wait_for_idle_scan,
    ScanWaitOutcome, IDLE_SCAN_WAIT_MAX, SCAN_WAIT_MAX,
};
use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::{paths, Guard, Listeners};
use crate::core::index::NavidromeOf;
use crate::core::playlists;
use crate::folder_policy::canonical_folder_path;
use crate::import_queue::ImportQueue;
use crate::models::legacy_folder::{LegacyFolder, LegacyFolderWithOwner};
use crate::models::track_share::{LinkMode, NewTrackShare, ShareOrigin, TrackShareRow};
use crate::services::NavidromeLookupError;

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

/// Result of snapshotting a song's Navidrome annotations before migration or replacement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SongAnnotationCapture {
    pub snapshot: Option<NavidromeAnnotationSnapshot>,
    /// Names of any file-synced (`.m3u`) playlists owned by `owner_username` that hold the song.
    pub synced_playlist_names: Vec<String>,
}

/// Fallibly captures `owner_username`'s rating, star, and own non-synced static playlist
/// memberships on `song`. Never swallows `get_song_playlists` errors; also reports any
/// file-synced (`.m3u`) playlists holding the song so callers can warn clearly.
pub(crate) async fn try_snapshot_song_annotations(
    navi: &NavidromeClient,
    song: &NativeSong,
    owner_username: &str,
) -> Result<SongAnnotationCapture, NavidromeError> {
    let starred = song.starred;
    let rating = song.rating;
    let playlists = navi.get_song_playlists(&song.id).await?;
    let mut static_playlist_ids = Vec::new();
    let mut synced_playlist_names = Vec::new();
    for p in playlists {
        if p.is_smart() || !p.owner_name.eq_ignore_ascii_case(owner_username) {
            continue;
        }
        if p.sync {
            synced_playlist_names.push(p.name);
        } else {
            static_playlist_ids.push(p.id);
        }
    }
    let snapshot = if rating > 0 || starred || !static_playlist_ids.is_empty() {
        Some(NavidromeAnnotationSnapshot {
            source_song_id: song.id.clone(),
            rating,
            starred,
            static_playlist_ids,
        })
    } else {
        None
    };
    Ok(SongAnnotationCapture {
        snapshot,
        synced_playlist_names,
    })
}

/// Replaces matching `old_song_id -> new_song_id` entries in-place inside static playlist `pl_id`,
/// preserving exact track order and duplicate occurrences via a single batched
/// `replace_playlist_tracks` call followed by readback verification.
///
/// A rewrite requires the entire playlist, including its tail. A missing file
/// is safe only when this replacement removes its old ID.
pub(crate) async fn replace_playlist_tracks_in_place(
    navi: &NavidromeClient,
    pl_id: &str,
    substitutions: &HashMap<String, String>,
    append_if_absent: bool,
) -> Result<(), Vec<String>> {
    // Archive restoration and migration must observe any edits already made
    // by the listener. Hold the same lock through the write and read-back.
    let _playlist = playlists::lock(&playlists::playlist_key(pl_id)).await;
    let existing_tracks = navi
        .playlist_tracks(pl_id)
        .await
        .map_err(|e| vec![format!("Could not read tracks of playlist '{pl_id}': {e}")])?
        .ok_or_else(|| vec![format!("Playlist '{pl_id}' was not found in Navidrome")])?;

    let is_contiguous = existing_tracks
        .iter()
        .enumerate()
        .all(|(idx, t)| t.position.get() as usize == idx + 1);

    let current_ids: Vec<String> = existing_tracks
        .iter()
        .map(|t| t.song.id.clone())
        .collect();

    let mut has_substitution = false;
    let mut expected_ids: Vec<String> = Vec::with_capacity(existing_tracks.len());
    for track in &existing_tracks {
        if let Some(new_id) = substitutions.get(&track.song.id) {
            if new_id != &track.song.id {
                has_substitution = true;
            }
            expected_ids.push(new_id.clone());
        } else {
            expected_ids.push(track.song.id.clone());
        }
    }

    if !has_substitution {
        // Nothing matched an old_song_id slot. If every target new_id is already present,
        // the playlist is already reconciled.
        let mut missing_new_ids: Vec<String> = Vec::new();
        for new_id in substitutions.values() {
            if !current_ids.iter().any(|id| id == new_id)
                && !missing_new_ids.iter().any(|id| id == new_id)
            {
                missing_new_ids.push(new_id.clone());
            }
        }
        if missing_new_ids.is_empty() {
            return Ok(());
        }
        if !append_if_absent {
            return Err(vec![format!(
                "Playlist '{pl_id}' no longer contains expected source track(s) or target track(s)"
            )]);
        }
        let appended = navi
            .append_playlist_tracks(pl_id, &missing_new_ids)
            .await
            .map_err(|e| vec![format!("Could not append track(s) to playlist '{pl_id}': {e}")])?;
        if !appended {
            return Err(vec![format!(
                "Playlist '{pl_id}' was not found when appending tracks"
            )]);
        }
        expected_ids.extend(missing_new_ids);
        let verified = navi
            .playlist_tracks(pl_id)
            .await
            .map_err(|e| vec![format!("Could not verify playlist '{pl_id}' after append: {e}")])?
            .ok_or_else(|| vec![format!("Playlist '{pl_id}' disappeared after append")])?;
        let actual_ids: Vec<String> = verified.into_iter().map(|t| t.song.id).collect();
        if actual_ids != expected_ids {
            return Err(vec![format!(
                "Playlist '{pl_id}' readback did not match expected tracks after append"
            )]);
        }
        return Ok(());
    }

    if !is_contiguous {
        return Err(vec![format!(
            "Playlist '{pl_id}' contains tracks from libraries not visible to this account; skipped automatic rewrite to avoid dropping hidden rows (update it manually in Navidrome)"
        )]);
    }

    // Missing source files are expected after replacing the original audio.
    // Navidrome can discard any missing song still in the replacement list.
    let missing: BTreeSet<_> = existing_tracks
        .iter()
        .filter(|t| t.song.missing)
        .map(|t| t.song.id.as_str())
        .collect();
    if expected_ids.iter().any(|id| missing.contains(id.as_str())) {
        return Err(vec![format!(
            "Playlist '{pl_id}' contains other unavailable songs. Restore those songs before updating this playlist."
        )]);
    }

    let native = navi
        .get_native_playlist(pl_id)
        .await
        .map_err(|e| vec![format!("Could not check playlist '{pl_id}': {e}")])?
        .ok_or_else(|| vec![format!("Playlist '{pl_id}' was not found in Navidrome")])?;
    if native.is_smart() || native.sync {
        return Err(vec![format!(
            "Playlist '{pl_id}' is now managed automatically and was left unchanged."
        )]);
    }
    if native.song_count as usize != existing_tracks.len() {
        return Err(vec![format!(
            "Playlist '{pl_id}' changed or contains hidden songs. Check it in Navidrome before trying again."
        )]);
    }

    match navi.replace_playlist_tracks(pl_id, &expected_ids).await {
        Ok(true) => {}
        Ok(false) => {
            return Err(vec![format!(
                "Playlist '{pl_id}' was not found when replacing tracks"
            )]);
        }
        Err(e) => {
            return Err(vec![format!(
                "Could not replace tracks in playlist '{pl_id}': {e} (if the playlist exceeds Navidrome's per-request track limit, update it manually in Navidrome)"
            )]);
        }
    }

    // Readback verification to ensure exact order and duplicate occurrences survived.
    let verified = navi
        .playlist_tracks(pl_id)
        .await
        .map_err(|e| vec![format!("Could not verify playlist '{pl_id}' after replacement: {e}")])?
        .ok_or_else(|| vec![format!("Playlist '{pl_id}' disappeared after replacement")])?;
    let actual_ids: Vec<String> = verified.into_iter().map(|t| t.song.id).collect();
    if actual_ids != expected_ids {
        return Err(vec![format!(
            "Playlist '{pl_id}' readback mismatch after track replacement (expected {} track(s), got {})",
            expected_ids.len(),
            actual_ids.len()
        )]);
    }
    Ok(())
}

/// Resolves a Navidrome client suitable for triggering and polling scans for `actor_uid`:
/// prefers the actor's linked account and falls back to the dedicated Navidrome Admin
/// Service Account when the Soulbeet admin has no personal Navidrome link.
async fn scan_client_for_actor(
    navidrome: &dyn NavidromeOf,
    actor_uid: &UserId,
) -> Option<Arc<NavidromeClient>> {
    if let Ok(client) = navidrome.navidrome_of(actor_uid).await {
        return Some(client);
    }
    navidrome
        .navidrome_admin()
        .await
        .ok()
        .flatten()
        .map(|(_, client)| client)
}

/// Restore the listener's rating and star once, independently of any playlist retries.
pub(crate) async fn restore_song_rating_and_star(
    navi: &NavidromeClient,
    snapshot: &NavidromeAnnotationSnapshot,
    new_song_id: &str,
) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    if snapshot.rating > 0 {
        if let Err(e) = navi.set_rating(new_song_id, snapshot.rating).await {
            errors.push(format!(
                "Could not restore rating {} on song '{new_song_id}': {e}",
                snapshot.rating
            ));
        }
    }
    if snapshot.starred {
        if let Err(e) = navi.set_star(StarTarget::Song(new_song_id), true).await {
            errors.push(format!(
                "Could not restore star on song '{new_song_id}': {e}"
            ));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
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

/// True if `dir` contains any non-hidden subdirectory that is not a multi-disc
/// folder (`Disc 1`, `CD 2`, etc.), or any non-hidden symlink entry. Used to
/// prevent artist/root directories that hold nested album folders from being
/// promoted into `album_dirs`.
fn has_non_disc_subdirectory(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let p = entry.path();
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'))
        {
            return false;
        }
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            return false;
        };
        meta.file_type().is_symlink() || (meta.is_dir() && !is_disc_dir_name(&p))
    })
}

/// Partitions newly linked library files under `target_root` into:
/// - `album_dirs`: parent directories holding multi-track albums to register in `ImportMode::Album`
/// - `singleton_files`: individual files to register in `ImportMode::Singleton`
///
/// Refuses to promote a directory into `album_dirs` if it contains any non-disc
/// subdirectories. Multi-disc subdirectories (`Disc 1`, `CD 2`, etc.) whose
/// parent album folder is distinct from `target_root`, contains no direct audio
/// files, and contains no non-disc subdirectories are collapsed to their parent
/// album folder so beets registers the multi-disc release as a single album.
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
        if is_singleton_dir_name(&dir) || has_non_disc_subdirectory(&dir) {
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
                        && !has_non_disc_subdirectory(album_parent)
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

/// Snapshot of one user's Navidrome album-level rating/star before migration.
struct SavedAlbumAnnotation {
    user_id: String,
    owner: String,
    source_album_id: String,
    rating: u8,
    starred: bool,
    sample_rel_paths: Vec<PathBuf>,
}

/// Attempts an unambiguous fallback match for `song` against discovered `audio_files`
/// under `source_root` when Navidrome's library root could not be mapped locally:
/// requires a relative suffix match (including stripping any leading path components
/// that `source_root` already ends with), a regular non-symlink file, and exact byte
/// size equality (`meta.len() == song.size`). Returns `Some` only when exactly one
/// file under `source_root` matches.
fn unambiguous_source_match(
    song: &NativeSong,
    source_root: &Path,
    audio_files: &[PathBuf],
) -> Option<PathBuf> {
    let relative = paths::inside(&song.path)?;
    let parts: Vec<std::path::Component<'_>> = relative.components().collect();
    let mut matched: Option<PathBuf> = None;

    for candidate in audio_files {
        let mut suffix_ok = candidate.ends_with(relative);
        if !suffix_ok {
            for skipped in 1..parts.len() {
                let leading: PathBuf = parts[..skipped].iter().collect();
                if source_root.ends_with(&leading) {
                    let tail: PathBuf = parts[skipped..].iter().collect();
                    if source_root.join(&tail) == *candidate {
                        suffix_ok = true;
                        break;
                    }
                }
            }
        }
        if !suffix_ok {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(candidate) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() != song.size {
            continue;
        }
        if matched.is_some() {
            return None;
        }
        matched = Some(candidate.clone());
    }

    matched
}

/// Resolves the live `NativeSong` for `(uid, target_file)` after a Navidrome scan.
async fn resolve_target_song(
    guard: &Guard<'_>,
    uid: &UserId,
    source_song: &NativeSong,
    target_file: &Path,
) -> Option<NativeSong> {
    let item = ImportedItem {
        path: target_file.to_path_buf(),
        recording_mbid: source_song.mbz_recording_id.clone(),
        artist: source_song.artist.clone(),
        title: source_song.title.clone(),
        album: source_song.album.clone(),
        beets_id: None,
        release_mbid: None,
        match_per_mille: None,
    };
    let cands = guard.listeners.songs_for_item(uid, &item).await.ok()??;
    let _ = paths::learn_in(guard.db, &cands, target_file).await;
    let canon_target = std::fs::canonicalize(target_file).ok()?;
    for c in cands {
        if let Ok((local, _)) =
            paths::local_file_learning(guard.db, &c, guard.music_path, uid).await
        {
            if local == canon_target {
                return Some(c);
            }
        }
    }
    None
}

fn dir_has_album_art(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let p = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            return false;
        };
        meta.is_file()
            && !meta.file_type().is_symlink()
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_album_art)
    })
}

fn dir_has_audio_with_stem(dir: &Path, stem_lower: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let p = entry.path();
        p.is_file()
            && soulbeet::audio::is_audio_path(&p)
            && p.file_stem()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .as_deref()
                == Some(stem_lower)
    })
}

fn dir_has_subdirs(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let p = entry.path();
        std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir())
    })
}

fn verify_sidecar_present_at_target(src_sidecar: &Path, target_dir: &Path) -> bool {
    let Some(file_name) = src_sidecar.file_name() else {
        return false;
    };
    let dst = target_dir.join(file_name);
    let (Ok(src_meta), Ok(dst_meta)) = (
        std::fs::symlink_metadata(src_sidecar),
        std::fs::symlink_metadata(&dst),
    ) else {
        return false;
    };
    src_meta.is_file()
        && !src_meta.file_type().is_symlink()
        && dst_meta.is_file()
        && !dst_meta.file_type().is_symlink()
        && src_meta.len() == dst_meta.len()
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
    if let Some(scan_navi) = scan_client_for_actor(navidrome, &actor_uid).await {
        let _ = wait_for_idle_scan(&scan_navi, IDLE_SCAN_WAIT_MAX).await;
    }

    // Fail-closed pre-migration snapshot of Navidrome annotations (song ratings/stars,
    // album ratings/stars, and own non-synced static playlists) for each participating user.
    let mut snapshot_errors: Vec<String> = Vec::new();
    let mut saved_annotations: Vec<(PathBuf, SavedAnnotation)> = Vec::new();
    let mut saved_album_annotations: Vec<SavedAlbumAnnotation> = Vec::new();
    let mut source_songs_by_user_rel: HashMap<(String, PathBuf), NativeSong> = HashMap::new();
    let mut source_songs_by_rel: HashMap<PathBuf, NativeSong> = HashMap::new();
    let mut synced_m3u_playlists: BTreeSet<String> = BTreeSet::new();
    let mut played_tracks_count = 0usize;

    for (row, _) in &targets {
        let uid = UserId::new(&row.legacy.user_id);
        let navi = match navidrome.navidrome_of(&uid).await {
            Ok(client) => client,
            Err(
                NavidromeLookupError::NotLinked
                | NavidromeLookupError::NoServer
                | NavidromeLookupError::UserNotFound,
            ) => continue,
            Err(
                e @ (NavidromeLookupError::Database(_)
                | NavidromeLookupError::PasswordUnreadable
                | NavidromeLookupError::Client(_)),
            ) => {
                snapshot_errors.push(format!(
                    "Could not open Navidrome client for {} before migration: {e}",
                    row.owner
                ));
                continue;
            }
        };

        let page = match navi.all_songs().await {
            Ok(page) => page,
            Err(e) => {
                snapshot_errors.push(format!(
                    "Could not read Navidrome songs for {} before migration: {e}",
                    row.owner
                ));
                continue;
            }
        };
        if (page.songs.len() as u64) < page.total {
            snapshot_errors.push(format!(
                "Navidrome song list for {} was truncated ({}/{} songs read)",
                row.owner,
                page.songs.len(),
                page.total
            ));
            continue;
        }

        let mut user_no_library_root_count = 0usize;
        let mut user_resolved_under_source = 0usize;
        let mut user_fallback_matched = 0usize;
        let mut user_album_rel_paths: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();

        for song in page.songs {
            let local = match paths::local_file_learning_in_roots(
                guard.db,
                &song,
                guard.music_path,
                &uid,
                &[source_root.as_path()],
            )
            .await
            {
                Ok((local, _)) => local,
                Err(_) if song.library_path.is_empty() => {
                    snapshot_errors.push(format!("{}: {}", row.owner, paths::HIDDEN_LIBRARY_ROOT));
                    break;
                }
                Err(fail) if fail.message == paths::NO_LIBRARY_ROOT => {
                    user_no_library_root_count += 1;
                    match unambiguous_source_match(&song, &source_root, &audio_files) {
                        Some(matched) => {
                            user_fallback_matched += 1;
                            matched
                        }
                        None => continue,
                    }
                }
                Err(_) => continue,
            };

            if !local.starts_with(&source_root) {
                continue;
            }
            let Ok(rel) = local.strip_prefix(&source_root) else {
                continue;
            };
            let rel_buf = rel.to_path_buf();
            user_resolved_under_source += 1;

            if song.play_count > 0 {
                played_tracks_count += 1;
            }
            if !song.album_id.is_empty() {
                user_album_rel_paths
                    .entry(song.album_id.clone())
                    .or_default()
                    .push(rel_buf.clone());
            }

            source_songs_by_user_rel.insert((row.legacy.user_id.clone(), rel_buf.clone()), song.clone());
            source_songs_by_rel
                .entry(rel_buf.clone())
                .or_insert_with(|| song.clone());

            match try_snapshot_song_annotations(&navi, &song, &row.owner).await {
                Ok(capture) => {
                    for name in capture.synced_playlist_names {
                        synced_m3u_playlists.insert(name);
                    }
                    if let Some(snapshot) = capture.snapshot {
                        saved_annotations.push((
                            rel_buf,
                            SavedAnnotation {
                                user_id: row.legacy.user_id.clone(),
                                source_song: song,
                                snapshot,
                            },
                        ));
                    }
                }
                Err(e) => {
                    snapshot_errors.push(format!(
                        "Could not read playlists for '{}' ({}) before migration: {e}",
                        song.title, row.owner
                    ));
                }
            }
        }

        if user_fallback_matched > 0 {
            warnings.push(format!(
                "Navidrome library root was unmapped for {}; matched {user_fallback_matched} track(s) under '{}' by relative path and file size",
                row.owner,
                source_root.display()
            ));
        }

        if user_no_library_root_count > 0 && !audio_files.is_empty() && user_resolved_under_source == 0
        {
            snapshot_errors.push(format!(
                "Could not resolve any Navidrome songs under '{}' for {} ({user_no_library_root_count} song(s) had unmapped library roots)",
                source_root.display(),
                row.owner
            ));
        }

        for (source_album_id, sample_rel_paths) in user_album_rel_paths {
            match navi.get_album(&source_album_id).await {
                Ok(Some(album)) => {
                    let rating = album.user_rating.unwrap_or(0);
                    let starred = album
                        .starred
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty());
                    if rating > 0 || starred {
                        saved_album_annotations.push(SavedAlbumAnnotation {
                            user_id: row.legacy.user_id.clone(),
                            owner: row.owner.clone(),
                            source_album_id,
                            rating,
                            starred,
                            sample_rel_paths,
                        });
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    snapshot_errors.push(format!(
                        "Could not read album '{source_album_id}' annotations for {} before migration: {e}",
                        row.owner
                    ));
                }
            }
        }
    }

    if played_tracks_count > 0 {
        warnings.push(format!(
            "Play counts and play history for {played_tracks_count} migrated track(s) cannot be transferred via Navidrome's HTTP API"
        ));
    }
    if !synced_m3u_playlists.is_empty() {
        let names: Vec<String> = synced_m3u_playlists.into_iter().collect();
        warnings.push(format!(
            "Synced (.m3u) playlist(s) ({}) are file-managed by Navidrome and cannot be updated via its HTTP API",
            names.join(", ")
        ));
    }
    warnings.extend(snapshot_errors.iter().cloned());

    let batch_id = uuid::Uuid::new_v4().to_string();
    let mut verified_removable: Vec<PathBuf> = Vec::new();
    let mut had_sidecar_warnings = false;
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
        let rel_buf = rel.to_path_buf();
        let mut all_targets_verified = true;

        for (row, target_root) in &targets {
            let dst = target_root.join(rel);
            if tokio::fs::try_exists(&dst).await.unwrap_or(false) {
                already_present_count += 1;
                let src_v = src.clone();
                let dst_v = dst.clone();
                let (matches, sidecar_warnings) = tokio::task::spawn_blocking(move || {
                    let ok = verify_target_matches_source(&src_v, &dst_v, None);
                    let w = if ok {
                        let sidecars = find_sidecars(&src_v);
                        match dst_v.parent() {
                            Some(dst_dir) => share_sidecars(&sidecars, dst_dir, dst_v.file_stem()),
                            None => Vec::new(),
                        }
                    } else {
                        Vec::new()
                    };
                    (ok, w)
                })
                .await
                .unwrap_or((false, Vec::new()));
                if !sidecar_warnings.is_empty() {
                    had_sidecar_warnings = true;
                    warnings.extend(sidecar_warnings);
                }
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
            let folder_guards = queue
                .folder_locks()
                .read_pair(&source_root, target_root)
                .await;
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
            drop(folder_guards);

            match link_res {
                Ok((mode, w, verified)) => {
                    if !w.is_empty() {
                        had_sidecar_warnings = true;
                        warnings.extend(w);
                    }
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
                    let snap_song = source_songs_by_user_rel
                        .get(&(row.legacy.user_id.clone(), rel_buf.clone()))
                        .or_else(|| source_songs_by_rel.get(&rel_buf));
                    let fallback_title = src
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    let (source_song_id, artist, album, title) = match snap_song {
                        Some(s) => (
                            s.id.as_str(),
                            s.artist.as_str(),
                            s.album.as_str(),
                            if s.title.trim().is_empty() {
                                fallback_title
                            } else {
                                s.title.as_str()
                            },
                        ),
                        None => ("", "", "", fallback_title),
                    };
                    let _ = TrackShareRow::insert_in(
                        guard.db,
                        &NewTrackShare {
                            batch_id: &batch_id,
                            sender_user_id: &actor.user_id,
                            recipient_user_id: &row.legacy.user_id,
                            source_song_id,
                            target_song_id: None,
                            source_path: &src.to_string_lossy(),
                            target_path: &dst.to_string_lossy(),
                            artist,
                            album,
                            title,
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
            partition_paths_for_registration(&target_root, &paths, true);
        for (mode, batch_paths) in [
            (ImportMode::Album, album_dirs),
            (ImportMode::Singleton, singleton_files),
        ] {
            if batch_paths.is_empty() {
                continue;
            }
            for chunk in batch_paths.chunks(REGISTER_BATCH_CHUNK_SIZE) {
                let result = queue
                    .register_in_place_batch(
                        &target_root,
                        chunk.to_vec(),
                        mode,
                        RegisterDuplicates::KeepNoRemove,
                    )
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
                    ImportOutcome::Skipped(reason) => {
                        let detail = ImportOutcome::Skipped(reason);
                        warn!("Beets batch registration skipped for {owner}: {detail}");
                        warnings.push(format!("Beets registration skipped for {owner}: {detail}"));
                    }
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

    // Trigger Navidrome scan so newly linked target files get indexed.
    let mut annotations_restored = 0usize;
    let mut scan_outcome: Option<ScanWaitOutcome> = None;
    let mut restore_errors: Vec<String> = Vec::new();
    let mut album_annotations_restored = 0usize;
    let mut resolved_songs_cache: HashMap<(String, PathBuf), NativeSong> = HashMap::new();

    if linked_count > 0 || !saved_annotations.is_empty() || !saved_album_annotations.is_empty() {
        if let Some(scan_navi) = scan_client_for_actor(navidrome, &actor_uid).await {
            scan_outcome = Some(
                trigger_and_wait_scan(
                    guard.db,
                    navidrome,
                    &actor_uid,
                    &scan_navi,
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
            let mut track_ok = vec![false; saved_annotations.len()];
            // Batch static playlist substitutions per (user_id, playlist_id) so each
            // playlist is rewritten in a single ordered replace_playlist_tracks call.
            type PlaylistBatchMap = BTreeMap<(String, String), (HashMap<String, String>, Vec<usize>)>;
            let mut playlist_batches: PlaylistBatchMap = BTreeMap::new();

            for (idx, (rel, saved)) in saved_annotations.iter().enumerate() {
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
                let Some(new_song) =
                    resolve_target_song(guard, &uid, &saved.source_song, &target_file).await
                else {
                    continue;
                };
                resolved_songs_cache.insert((saved.user_id.clone(), rel.clone()), new_song.clone());

                let mut this_ok = true;
                if saved.snapshot.rating > 0 {
                    if let Err(e) = navi.set_rating(&new_song.id, saved.snapshot.rating).await {
                        this_ok = false;
                        restore_errors.push(format!(
                            "Could not restore rating {} for '{}': {e}",
                            saved.snapshot.rating, saved.source_song.title
                        ));
                    }
                }
                if saved.snapshot.starred {
                    if let Err(e) = navi.set_star(StarTarget::Song(&new_song.id), true).await {
                        this_ok = false;
                        restore_errors.push(format!(
                            "Could not restore star for '{}': {e}",
                            saved.source_song.title
                        ));
                    }
                }
                for pl_id in &saved.snapshot.static_playlist_ids {
                    let entry = playlist_batches
                        .entry((saved.user_id.clone(), pl_id.clone()))
                        .or_default();
                    entry
                        .0
                        .insert(saved.snapshot.source_song_id.clone(), new_song.id.clone());
                    entry.1.push(idx);
                }

                track_ok[idx] = this_ok;
            }

            for ((user_id, pl_id), (subs, track_indices)) in playlist_batches {
                let uid = UserId::new(&user_id);
                let res = match navidrome.navidrome_of(&uid).await {
                    Ok(navi) => replace_playlist_tracks_in_place(&navi, &pl_id, &subs, false).await,
                    Err(e) => Err(vec![format!(
                        "Could not open Navidrome client to update playlist '{pl_id}': {e}"
                    )]),
                };
                if let Err(errs) = res {
                    restore_errors.extend(errs);
                    for idx in track_indices {
                        track_ok[idx] = false;
                    }
                }
            }

            annotations_restored = track_ok.into_iter().filter(|&ok| ok).count();
        }

        // Restore album-level ratings & stars.
        for saved_album in &saved_album_annotations {
            let Some((_, target_root)) = targets
                .iter()
                .find(|(r, _)| r.legacy.user_id == saved_album.user_id)
            else {
                continue;
            };
            let uid = UserId::new(&saved_album.user_id);
            let Ok(navi) = navidrome.navidrome_of(&uid).await else {
                restore_errors.push(format!(
                    "Could not open Navidrome client for {} to restore album '{}'",
                    saved_album.owner, saved_album.source_album_id
                ));
                continue;
            };

            let mut target_album_id: Option<String> = None;
            for rel in &saved_album.sample_rel_paths {
                if let Some(cached) =
                    resolved_songs_cache.get(&(saved_album.user_id.clone(), rel.clone()))
                {
                    if !cached.album_id.is_empty() {
                        target_album_id = Some(cached.album_id.clone());
                        break;
                    }
                }
                if let Some(source_song) =
                    source_songs_by_user_rel.get(&(saved_album.user_id.clone(), rel.clone()))
                {
                    let target_file = target_root.join(rel);
                    if let Some(resolved) =
                        resolve_target_song(guard, &uid, source_song, &target_file).await
                    {
                        resolved_songs_cache
                            .insert((saved_album.user_id.clone(), rel.clone()), resolved.clone());
                        if !resolved.album_id.is_empty() {
                            target_album_id = Some(resolved.album_id);
                            break;
                        }
                    }
                }
            }

            let Some(new_album_id) = target_album_id else {
                restore_errors.push(format!(
                    "Could not locate migrated album '{}' in Navidrome for {}",
                    saved_album.source_album_id, saved_album.owner
                ));
                continue;
            };

            let mut album_ok = true;
            if saved_album.rating > 0 {
                if let Err(e) = navi.set_rating(&new_album_id, saved_album.rating).await {
                    album_ok = false;
                    restore_errors.push(format!(
                        "Could not restore album rating {} for {} ('{new_album_id}'): {e}",
                        saved_album.rating, saved_album.owner
                    ));
                }
            }
            if saved_album.starred {
                if let Err(e) = navi.set_star(StarTarget::Album(&new_album_id), true).await {
                    album_ok = false;
                    restore_errors.push(format!(
                        "Could not restore album star for {} ('{new_album_id}'): {e}",
                        saved_album.owner
                    ));
                }
            }
            if album_ok {
                album_annotations_restored += 1;
            }
        }
    }

    warnings.extend(restore_errors.iter().cloned());

    let song_restore_complete = annotations_restored == saved_annotations.len();
    let album_restore_complete = album_annotations_restored == saved_album_annotations.len();
    let annotation_failure_detail = if !song_restore_complete || !album_restore_complete {
        let total_saved = saved_annotations.len();
        let total_albums = saved_album_annotations.len();
        let scan_note = match &scan_outcome {
            Some(ScanWaitOutcome::NoScanAccount) => {
                "Navidrome scan could not be triggered because no linked Navidrome account is an admin; wait for Navidrome's watcher or run a manual scan and retry"
            }
            Some(ScanWaitOutcome::TimedOut) => {
                "Navidrome scan timed out before all target tracks were indexed; wait for the scan to finish and retry"
            }
            Some(ScanWaitOutcome::Failed(f)) => f.message.as_str(),
            Some(ScanWaitOutcome::Completed) => {
                "Navidrome scan completed, but some target tracks or annotations could not be restored"
            }
            None => {
                "no linked Navidrome account was available to trigger a scan; run a manual Navidrome scan and retry"
            }
        };
        if !song_restore_complete {
            Some(format!(
                "only {annotations_restored}/{total_saved} Navidrome annotation(s) could be restored ({scan_note})"
            ))
        } else {
            Some(format!(
                "only {album_annotations_restored}/{total_albums} Navidrome album annotation(s) could be restored ({scan_note})"
            ))
        }
    } else {
        None
    };

    // Optional safe cleanup of legacy files ONLY after verifying:
    //   1. Zero pre-migration Navidrome snapshot errors occurred
    //   2. No active user folder equals, contains, or is contained by source_root
    //   3. Zero migration failures occurred
    //   4. All saved Navidrome song & album annotations were restored
    //   5. Every target file passed inode or SHA-256 digest verification
    let mut removal_refused = false;
    if req.remove_source_after {
        if !snapshot_errors.is_empty() {
            removal_refused = true;
            warnings.push(format!(
                "Refused to remove legacy source files because pre-migration Navidrome annotation snapshot encountered {} error(s)",
                snapshot_errors.len()
            ));
        } else if failed_count > 0 {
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
                    let mut removed_audio_sources: Vec<PathBuf> = Vec::new();
                    let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();
                    for src in &verified_removable {
                        let _ = queue.forget(&source_root, src).await;
                        match tokio::fs::remove_file(src).await {
                            Ok(()) => {
                                removed_source_count += 1;
                                if let Some(parent) = src.parent() {
                                    touched_dirs.insert(parent.to_path_buf());
                                }
                                removed_audio_sources.push(src.clone());
                            }
                            Err(e) => {
                                warnings.push(format!(
                                    "Could not remove legacy file {}: {e}",
                                    src.display()
                                ));
                            }
                        }
                    }

                    // Safe cleanup of verified transferred track sidecars (.lrc/.txt),
                    // album art (strictly below source_root when no audio or subdirs remain
                    // and every target dir has album art), and empty ancestor directories
                    // (never touching source_root itself).
                    if !removed_audio_sources.is_empty() {
                        let target_roots: Vec<PathBuf> =
                            targets.iter().map(|(_, root)| root.clone()).collect();
                        if !had_sidecar_warnings {
                            let src_root_c = source_root.clone();
                            let removed_c = removed_audio_sources.clone();
                            let targets_c = target_roots.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                for src in &removed_c {
                                    let Some(parent) = src.parent() else {
                                        continue;
                                    };
                                    let Ok(rel_dir) = parent.strip_prefix(&src_root_c) else {
                                        continue;
                                    };
                                    let Some(stem_lower) = src
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().to_ascii_lowercase())
                                    else {
                                        continue;
                                    };
                                    if dir_has_audio_with_stem(parent, &stem_lower) {
                                        continue;
                                    }
                                    let sidecars = find_sidecars(src);
                                    for sidecar in sidecars.track_files {
                                        let all_targets_have_sidecar = targets_c.iter().all(|tr| {
                                            verify_sidecar_present_at_target(
                                                &sidecar,
                                                &tr.join(rel_dir),
                                            )
                                        });
                                        if all_targets_have_sidecar {
                                            let _ = std::fs::remove_file(&sidecar);
                                        }
                                    }
                                }
                            })
                            .await;
                        }

                        // Collect touched dirs and their ancestors strictly below source_root,
                        // sorted deepest-first so empty child dirs are pruned before parent dirs.
                        let mut dirs_to_prune: BTreeSet<PathBuf> = BTreeSet::new();
                        for dir in &touched_dirs {
                            let mut cur = dir.as_path();
                            while cur != source_root && cur.starts_with(&source_root) {
                                dirs_to_prune.insert(cur.to_path_buf());
                                match cur.parent() {
                                    Some(p) => cur = p,
                                    None => break,
                                }
                            }
                        }
                        let mut ordered_dirs: Vec<PathBuf> = dirs_to_prune.into_iter().collect();
                        ordered_dirs.sort_by(|a, b| {
                            b.components()
                                .count()
                                .cmp(&a.components().count())
                                .then_with(|| a.cmp(b))
                        });

                        for dir in ordered_dirs {
                            if !had_sidecar_warnings
                                && dir != source_root
                                && dir.starts_with(&source_root)
                            {
                                let dir_c = dir.clone();
                                let src_root_c = source_root.clone();
                                let targets_c = target_roots.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    if !dir_c.is_dir()
                                        || dir_has_audio(&dir_c)
                                        || dir_has_subdirs(&dir_c)
                                    {
                                        return;
                                    }
                                    let Ok(rel_dir) = dir_c.strip_prefix(&src_root_c) else {
                                        return;
                                    };
                                    let all_targets_have_art = targets_c
                                        .iter()
                                        .all(|tr| dir_has_album_art(&tr.join(rel_dir)));
                                    if !all_targets_have_art {
                                        return;
                                    }
                                    let Ok(entries) = std::fs::read_dir(&dir_c) else {
                                        return;
                                    };
                                    for entry in entries.flatten() {
                                        let p = entry.path();
                                        let Ok(meta) = std::fs::symlink_metadata(&p) else {
                                            continue;
                                        };
                                        if meta.is_file()
                                            && !meta.file_type().is_symlink()
                                            && p.file_name()
                                                .and_then(|n| n.to_str())
                                                .is_some_and(is_album_art)
                                        {
                                            let _ = std::fs::remove_file(&p);
                                        }
                                    }
                                })
                                .await;
                            }
                            let _ = crate::server_fns::cleanup_empty_ancestors(&dir, &source_root)
                                .await;
                        }
                    }

                    if removed_source_count > 0 {
                        if let Some(scan_navi) = scan_client_for_actor(navidrome, &actor_uid).await {
                            let _ = trigger_and_wait_scan(
                                guard.db,
                                navidrome,
                                &actor_uid,
                                &scan_navi,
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

    if snapshot_errors.is_empty()
        && failed_count == 0
        && !removal_refused
        && annotation_failure_detail.is_none()
    {
        match LegacyFolder::mark_path_migrated_in(guard.db, &req.legacy_path).await {
            Ok(()) => {
                let _ = crate::core::navidrome_libraries::sync_all_user_libraries_in(
                    guard.db,
                    navidrome,
                    guard.music_path,
                )
                .await;
            }
            Err(e) => {
                warn!("Could not mark legacy path '{}' migrated: {e}", req.legacy_path);
            }
        }
        info!(
            "Migrated legacy folder '{}' ({} linked, {} already present, {} source removed)",
            req.legacy_path, linked_count, already_present_count, removed_source_count
        );
    }

    if linked_count > 0 || removed_source_count > 0 {
        crate::events::notify_all_users(
            &[
                shared::events::StateDomain::Library,
                shared::events::StateDomain::Mixes,
            ],
            None,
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

    #[test]
    fn partition_paths_for_registration_refuses_non_disc_subdirs_and_promotes_existing_album_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // 1. Artist dir with 2 loose tracks AND an Album 1/ subdir must NOT be promoted to album_dirs.
        let artist_dir = root.join("Artist");
        let sub_album = artist_dir.join("Album 1");
        std::fs::create_dir_all(&sub_album).unwrap();
        let l1 = artist_dir.join("loose1.flac");
        let l2 = artist_dir.join("loose2.flac");
        std::fs::write(&l1, b"a").unwrap();
        std::fs::write(&l2, b"b").unwrap();
        std::fs::write(sub_album.join("01.flac"), b"c").unwrap();

        let (albums, singletons) =
            partition_paths_for_registration(root, &[l1.clone(), l2.clone()], true);
        assert!(
            albums.is_empty(),
            "dir with non-disc subdir must not be promoted: {albums:?}"
        );
        assert_eq!(singletons, vec![l1, l2]);

        // 2. Disc 1/ under a parent that also has a non-disc subdir must NOT collapse to parent.
        let mixed_parent = root.join("MixedArtist");
        let disc1 = mixed_parent.join("Disc 1");
        std::fs::create_dir_all(&disc1).unwrap();
        std::fs::create_dir_all(mixed_parent.join("OtherAlbum")).unwrap();
        let d1 = disc1.join("01.flac");
        let d2 = disc1.join("02.flac");
        std::fs::write(&d1, b"d1").unwrap();
        std::fs::write(&d2, b"d2").unwrap();
        let (albums, singletons) = partition_paths_for_registration(root, &[d1, d2], true);
        assert_eq!(albums, vec![disc1]);
        assert!(singletons.is_empty());

        // 3. Adding 1 track into an existing album dir with another track promotes to album_dirs
        //    when treat_multi_audio_dirs_as_album = true.
        let existing_album = root.join("Band/ExistingAlbum");
        std::fs::create_dir_all(&existing_album).unwrap();
        std::fs::write(existing_album.join("01.flac"), b"old").unwrap();
        let newly_linked = existing_album.join("02.flac");
        std::fs::write(&newly_linked, b"new").unwrap();
        let (albums, singletons) =
            partition_paths_for_registration(root, &[newly_linked], true);
        assert_eq!(albums, vec![existing_album]);
        assert!(singletons.is_empty());
    }

    #[tokio::test]
    async fn migrate_legacy_uses_keep_no_remove_and_warns_on_skipped_already_in_library() {
        let lib = Library::new().await;
        let (acq, effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let shared_dir = lib.root.join("music/shared_keep_warn");
        std::fs::create_dir_all(shared_dir.join("Band/Album")).unwrap();
        std::fs::write(shared_dir.join("Band/Album/01.flac"), b"T1").unwrap();
        std::fs::write(shared_dir.join("Band/Album/02.flac"), b"T2").unwrap();

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-kw", "bob", &shared_dir, &bob_folder_id).await;

        effects.importer().script(soulbeet::ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { existing: vec![] }),
            output_tail: String::new(),
            tasks: soulbeet::TaskCount {
                imported: 0,
                total: 1,
            },
            choices: None,
            user_action: None,
            removals: vec![],
            files: vec![],
            imported_source_paths: vec![],
            skipped_source_paths: vec![],
        });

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

        assert_eq!(
            effects.importer().register_batch_duplicates(),
            vec![RegisterDuplicates::KeepNoRemove]
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("Beets registration skipped for bob")),
            "expected skipped registration warning, got {:?}",
            report.warnings
        );
    }

    #[tokio::test]
    async fn fails_closed_on_snapshot_errors_refusing_source_removal_and_migrated_flag() {
        use crate::test_navidrome::NavidromeStub;

        // Case 1: navidrome_of returns PasswordUnreadable (real error, NOT NotLinked)
        let lib = Library::new().await;
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome =
            NavidromeFor(Err(|| crate::services::NavidromeLookupError::PasswordUnreadable));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let shared_dir = lib.root.join("music/shared_failclosed_pw");
        std::fs::create_dir_all(shared_dir.join("Band")).unwrap();
        let src_file = shared_dir.join("Band/01.flac");
        std::fs::write(&src_file, b"DATA_PW").unwrap();
        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-fc-pw", "bob", &shared_dir, &bob_folder_id).await;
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

        assert_eq!(report.removed_source_count, 0);
        assert!(src_file.exists(), "source file must remain on PasswordUnreadable");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("Refused to remove legacy source files")),
            "expected refusal warning, got {:?}",
            report.warnings
        );
        assert_eq!(
            LegacyFolder::list_unmigrated_for_path_in(&lib.db, &legacy_path)
                .await
                .unwrap()
                .len(),
            1,
            "legacy_folders row must stay unmigrated when snapshot errors occurred"
        );

        // Case 2: all_songs returns truncated count (songs.len() < X-Total-Count)
        let navi = NavidromeStub::start();
        navi.header("/api/song", "X-Total-Count", "5");
        navi.answer("/api/song", &["[]"]);
        let shared_trunc = lib.root.join("music/shared_failclosed_trunc");
        std::fs::create_dir_all(shared_trunc.join("Band")).unwrap();
        let src_trunc = shared_trunc.join("Band/01.flac");
        std::fs::write(&src_trunc, b"DATA_TRUNC").unwrap();
        insert_legacy(&lib.db, "leg-fc-trunc", "bob", &shared_trunc, &bob_folder_id).await;
        let trunc_path = shared_trunc.to_string_lossy().into_owned();

        let report2 = migrate_legacy_folder(
            &guard,
            &NavidromeFor(Ok(navi.client())),
            &acq.queue,
            &admin_ctx(),
            MigrateLegacyRequest {
                legacy_path: trunc_path.clone(),
                remove_source_after: true,
                dry_run: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report2.removed_source_count, 0);
        assert!(src_trunc.exists());
        assert!(
            report2.warnings.iter().any(|w| w.contains("truncated (0/5")),
            "expected truncated song list warning, got {:?}",
            report2.warnings
        );
        assert_eq!(
            LegacyFolder::list_unmigrated_for_path_in(&lib.db, &trunc_path)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn hidden_roots_never_match_a_legacy_file_by_name_and_size_alone() {
        let lib = Library::new().await;
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let shared = lib.root.join("music/shared");
        lib.write("shared/Band/01.flac", b"audio");
        insert_legacy(&lib.db, "legacy", "bob", &shared, "bob-music").await;
        let legacy_path = shared.to_string_lossy().into_owned();
        let navi = crate::test_navidrome::NavidromeStub::start();
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer(
            "/api/song",
            &[r#"[{"id":"other","libraryId":2,"path":"Band/01.flac",
            "size":5,"title":"Song","artist":"Band","albumArtist":"Band","album":"Album",
            "missing":false,"updatedAt":"2026-11-15T10:01:30Z"}]"#],
        );
        let report = migrate_legacy_folder(
            &lib.guard(),
            &NavidromeFor(Ok(navi.client())),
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
        assert!(report
            .warnings
            .iter()
            .any(|w| w.contains(paths::HIDDEN_LIBRARY_ROOT)));
        assert_eq!(report.removed_source_count, 0);
        assert!(shared.join("Band/01.flac").exists());
        assert_eq!(
            LegacyFolder::list_unmigrated_for_path_in(&lib.db, &legacy_path)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn preserves_exact_playlist_order_duplicates_album_annotations_and_cleans_sidecars() {
        use crate::test_navidrome::{subsonic_failed, subsonic_ok, user_body, NavidromeStub};

        let lib = Library::new().await;
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navi = NavidromeStub::start();

        let shared_dir = lib.root.join("music/shared_order");
        let bob_dir = lib.root.join("music/bob");
        std::fs::create_dir_all(shared_dir.join("Artist/Album")).unwrap();
        std::fs::create_dir_all(bob_dir.join("Artist/Album")).unwrap();
        let src1 = shared_dir.join("Artist/Album/01.flac");
        let src2 = shared_dir.join("Artist/Album/02.flac");
        let src1_lrc = shared_dir.join("Artist/Album/01.lrc");
        let src2_lrc = shared_dir.join("Artist/Album/02.lrc");
        let src_cover = shared_dir.join("Artist/Album/cover.jpg");
        std::fs::write(&src1, b"TRACK_ONE_BYTES_16").unwrap();
        std::fs::write(&src2, b"TRACK_TWO_BYTES_16").unwrap();
        std::fs::write(&src1_lrc, b"[00:01] one").unwrap();
        std::fs::write(&src2_lrc, b"[00:01] two").unwrap();
        std::fs::write(&src_cover, b"COVER_BYTES").unwrap();
        // Pre-populate track 2 at target (already_present) WITHOUT its sidecars to verify
        // sidecars are still transferred on already_present!
        let dst1 = bob_dir.join("Artist/Album/01.flac");
        let dst2 = bob_dir.join("Artist/Album/02.flac");
        std::fs::write(&dst2, b"TRACK_TWO_BYTES_16").unwrap();

        let canon_root = std::fs::canonicalize(&lib.root).unwrap();
        let rel_src1 = std::fs::canonicalize(&src1)
            .unwrap()
            .strip_prefix(&canon_root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let rel_src2 = std::fs::canonicalize(&src2)
            .unwrap()
            .strip_prefix(&canon_root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let rel_dst1 = dst1
            .strip_prefix(&lib.root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let rel_dst2 = dst2
            .strip_prefix(&lib.root)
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

        let songs_json = serde_json::json!([
            {
                "id": "old-1",
                "title": "First Song",
                "artist": "The Band",
                "album": "Great Album",
                "albumArtist": "The Band",
                "albumId": "old-alb-1",
                "path": rel_src1,
                "size": 18,
                "libraryId": 1,
                "libraryPath": lib.root.to_string_lossy(),
                "missing": false,
                "updatedAt": "2026-11-14T21:00:00Z",
                "rating": 5,
                "starred": true,
                "playCount": 7
            },
            {
                "id": "old-2",
                "title": "Second Song",
                "artist": "The Band",
                "album": "Great Album",
                "albumArtist": "The Band",
                "albumId": "old-alb-1",
                "path": rel_src2,
                "size": 18,
                "libraryId": 1,
                "libraryPath": lib.root.to_string_lossy(),
                "missing": false,
                "updatedAt": "2026-11-14T21:00:00Z",
                "rating": 0,
                "starred": false,
                "playCount": 0
            }
        ])
        .to_string();
        navi.header("/api/song", "X-Total-Count", "2");
        navi.answer("/api/song", &[&songs_json]);

        // Track 1 is in static playlist `pl-1` AND a synced `.m3u` playlist `pl-m3u`.
        // Track 2 is in static playlist `pl-1`.
        navi.answer(
            "/api/song/old-1/playlists",
            &[
                r#"[{"id":"pl-1","name":"Favorites","ownerName":"bob","sync":false,"songCount":4,"rules":null},{"id":"pl-m3u","name":"Synced Mix","ownerName":"bob","sync":true,"songCount":2,"rules":null}]"#,
            ],
        );
        navi.answer(
            "/api/song/old-2/playlists",
            &[r#"[{"id":"pl-1","name":"Favorites","ownerName":"bob","sync":false,"songCount":4,"rules":null}]"#],
        );

        // Album rating + star on old-alb-1
        navi.answer(
            "/rest/getAlbum",
            &[&subsonic_ok(
                r#""album":{"id":"old-alb-1","name":"Great Album","artist":"The Band","userRating":4,"starred":"2026-11-14T20:00:00Z","song":[]}"#,
            )],
        );

        // Static playlist `pl-1` has exact order: [keep-a, old-1, old-2, old-1] (duplicate old-1!).
        let pl_before = serde_json::json!([
            {"id":"1","mediaFileId":"keep-a","path":"a.flac","title":"Keep","size":1,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"A","album":"Al","albumArtist":"A"},
            {"id":"2","mediaFileId":"old-1","path":"b.flac","title":"First Song","size":18,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"The Band","album":"Great Album","albumArtist":"The Band"},
            {"id":"3","mediaFileId":"old-2","path":"c.flac","title":"Second Song","size":18,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"The Band","album":"Great Album","albumArtist":"The Band"},
            {"id":"4","mediaFileId":"old-1","path":"b.flac","title":"First Song","size":18,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"The Band","album":"Great Album","albumArtist":"The Band"}
        ])
        .to_string();
        let pl_after = serde_json::json!([
            {"id":"1","mediaFileId":"keep-a","path":"a.flac","title":"Keep","size":1,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"A","album":"Al","albumArtist":"A"},
            {"id":"2","mediaFileId":"new-1","path":"b.flac","title":"First Song","size":18,"libraryId":2,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"The Band","album":"Great Album","albumArtist":"The Band"},
            {"id":"3","mediaFileId":"new-2","path":"c.flac","title":"Second Song","size":18,"libraryId":2,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"The Band","album":"Great Album","albumArtist":"The Band"},
            {"id":"4","mediaFileId":"new-1","path":"b.flac","title":"First Song","size":18,"libraryId":2,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"The Band","album":"Great Album","albumArtist":"The Band"}
        ])
        .to_string();
        navi.answer(
            "/api/playlist/pl-1",
            &[r#"{"id":"pl-1","name":"Favorites","ownerName":"bob","songCount":4}"#],
        );
        navi.answer("/api/playlist/pl-1/tracks", &[&pl_before, &pl_after]);

        lib.fake.file(
            NativeSong {
                id: "new-1".into(),
                album_id: "new-alb-1".into(),
                path: rel_dst1,
                title: "First Song".into(),
                artist: "The Band".into(),
                album: "Great Album".into(),
                size: 18,
                ..lib.record("s1")
            },
            "new-alb-1",
        );
        lib.fake.file(
            NativeSong {
                id: "new-2".into(),
                album_id: "new-alb-1".into(),
                path: rel_dst2,
                title: "Second Song".into(),
                artist: "The Band".into(),
                album: "Great Album".into(),
                size: 18,
                ..lib.record("s1")
            },
            "new-alb-1",
        );
        lib.fake.sees("bob", "new-1");
        lib.fake.sees("bob", "new-2");

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-order", "bob", &shared_dir, &bob_folder_id).await;

        let guard = Guard::new(&lib.db, lib.fake.as_ref(), Some(lib.root.as_path()));
        let report = migrate_legacy_folder(
            &guard,
            &NavidromeFor(Ok(navi.client())),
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
        assert_eq!(report.annotations_restored, 2);
        assert_eq!(report.removed_source_count, 2);

        // Verify batched single createPlaylist call preserving exact order & duplicate slot!
        let pl_posts = navi.posted("/rest/createPlaylist");
        assert_eq!(pl_posts.len(), 1, "expected 1 batched replace_playlist_tracks call: {pl_posts:?}");
        assert!(
            pl_posts[0].contains("playlistId=pl-1")
                && pl_posts[0].contains("songId=keep-a&songId=new-1&songId=new-2&songId=new-1"),
            "unexpected createPlaylist body: {}",
            pl_posts[0]
        );

        // Verify album rating & star were restored onto new-alb-1
        assert!(navi
            .posted("/rest/setRating")
            .iter()
            .any(|b| b.contains("id=new-alb-1") && b.contains("rating=4")));
        assert!(navi
            .posted("/rest/star")
            .iter()
            .any(|b| b.contains("albumId=new-alb-1")));

        // Verify warnings for play_count and synced .m3u playlist
        assert!(report.warnings.iter().any(|w| w.contains("Play counts")));
        assert!(report.warnings.iter().any(|w| w.contains("Synced Mix")));

        // Verify sidecars transferred even for already_present track 02 and cleaned from source
        assert!(bob_dir.join("Artist/Album/01.lrc").exists());
        assert!(bob_dir.join("Artist/Album/02.lrc").exists());
        assert!(bob_dir.join("Artist/Album/cover.jpg").exists());
        assert!(!src1_lrc.exists());
        assert!(!src2_lrc.exists());
        assert!(!src_cover.exists());
        assert!(!shared_dir.join("Artist").exists(), "empty subdirs below source_root should be pruned");
        assert!(shared_dir.exists(), "source_root itself must NEVER be removed");

        // Verify track_shares migration row captured real artist/album/title/source_song_id
        let hist = TrackShareRow::page_for_user_in(&lib.db, "bob", crate::models::track_share::ShareDirection::All, 10, 0)
            .await
            .unwrap();
        assert_eq!(hist.entries.len(), 1);
        assert_eq!(hist.entries[0].source_song_id, "old-1");
        assert_eq!(hist.entries[0].artist, "The Band");
        assert_eq!(hist.entries[0].album, "Great Album");
        assert_eq!(hist.entries[0].title, "First Song");
    }

    #[tokio::test]
    async fn replace_playlist_tracks_rejects_hidden_tail_and_unrelated_missing_files() {
        use crate::test_navidrome::{native_playlist, playlist_rows, NavidromeStub};

        let subs = HashMap::from([("old".to_string(), "new".to_string())]);
        for (missing, count, reason) in [(false, 3, "hidden"), (true, 2, "unavailable")] {
            let navi = NavidromeStub::start();
            let rows = playlist_rows(&[(1, "old", "Old", true), (2, "keep", "Keep", missing)]);
            navi.answer("/api/playlist/pl-partial/tracks", &[&rows]);
            navi.answer(
                "/api/playlist/pl-partial",
                &[&native_playlist("pl-partial", "Favorites", count, false, None)],
            );
            for append_if_absent in [true, false] {
                let errors = replace_playlist_tracks_in_place(
                    &navi.client(),
                    "pl-partial",
                    &subs,
                    append_if_absent,
                )
                .await
                .unwrap_err();
                assert!(errors.iter().any(|e| e.contains(reason)), "{errors:?}");
            }
            assert!(navi.posted("/rest/createPlaylist").is_empty());
            assert!(navi.posted("/rest/updatePlaylist").is_empty());
        }
    }

    #[tokio::test]
    async fn replace_playlist_tracks_waits_for_edits_and_replaces_missing_sources_in_order() {
        use crate::test_navidrome::{native_playlist, playlist_rows, NavidromeStub};
        use std::time::Duration;

        let id = "pl-upgrade-lock";
        let editing = playlists::lock(&playlists::playlist_key(id)).await;
        let navi = NavidromeStub::start();
        let client = navi.client();
        let subs = HashMap::from([("old".to_string(), "new".to_string())]);
        let replace = replace_playlist_tracks_in_place(&client, id, &subs, true);
        tokio::pin!(replace);
        assert!(tokio::time::timeout(Duration::from_millis(50), &mut replace)
            .await
            .is_err());
        assert!(navi.asked().is_empty(), "must not read the pre-edit order");

        let before = playlist_rows(&[
            (1, "old", "Old", true),
            (2, "added", "Added", false),
            (3, "old", "Old", true),
        ]);
        let after = playlist_rows(&[
            (1, "new", "New", false),
            (2, "added", "Added", false),
            (3, "new", "New", false),
        ]);
        navi.answer(&format!("/api/playlist/{id}/tracks"), &[&before, &after]);
        navi.answer(
            &format!("/api/playlist/{id}"),
            &[&native_playlist(id, "Favorites", 3, false, None)],
        );
        drop(editing);
        tokio::time::timeout(Duration::from_secs(5), replace)
            .await
            .expect("playlist lock was not released")
            .unwrap();
        assert_eq!(
            navi.posted("/rest/createPlaylist"),
            vec![format!("playlistId={id}&songId=new&songId=added&songId=new")]
        );
    }

    #[tokio::test]
    async fn replace_playlist_tracks_refuses_non_contiguous_and_propagates_batch_errors() {
        use crate::test_navidrome::{subsonic_failed, NavidromeStub};

        // Case 1: Non-contiguous visible positions (slot 2 is hidden from this account) ->
        // must return an actionable error and NEVER call createPlaylist.
        let navi_noncontig = NavidromeStub::start();
        let pl_noncontig = serde_json::json!([
            {"id":"1","mediaFileId":"keep-a","path":"a.flac","title":"Keep","size":1,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"A","album":"Al","albumArtist":"A"},
            {"id":"3","mediaFileId":"old-1","path":"b.flac","title":"Old","size":2,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"A","album":"Al","albumArtist":"A"}
        ])
        .to_string();
        navi_noncontig.answer("/api/playlist/pl-noncontig/tracks", &[&pl_noncontig]);

        let mut subs = HashMap::new();
        subs.insert("old-1".to_string(), "new-1".to_string());
        let errs = replace_playlist_tracks_in_place(&navi_noncontig.client(), "pl-noncontig", &subs, false)
            .await
            .unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("libraries not visible") && e.contains("pl-noncontig")),
            "expected actionable non-contiguous error, got: {errs:?}"
        );
        assert!(
            navi_noncontig.posted("/rest/createPlaylist").is_empty(),
            "non-contiguous playlist must never call createPlaylist"
        );

        // Case 2: Contiguous playlist where Navidrome rejects batch size -> propagates actionable error.
        let navi_big = NavidromeStub::start();
        let pl_big = serde_json::json!([
            {"id":"1","mediaFileId":"keep-a","path":"a.flac","title":"Keep","size":1,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"A","album":"Al","albumArtist":"A"},
            {"id":"2","mediaFileId":"old-1","path":"b.flac","title":"Old","size":2,"libraryId":1,"libraryPath":"/m","missing":false,"updatedAt":"2026-11-14T21:00:00Z","artist":"A","album":"Al","albumArtist":"A"}
        ])
        .to_string();
        navi_big.answer(
            "/api/playlist/pl-big",
            &[&crate::test_navidrome::native_playlist("pl-big", "Favorites", 2, false, None)],
        );
        navi_big.answer("/api/playlist/pl-big/tracks", &[&pl_big]);
        navi_big.answer(
            "/rest/createPlaylist",
            &[&subsonic_failed(0, "too many songs in one request")],
        );

        let errs = replace_playlist_tracks_in_place(&navi_big.client(), "pl-big", &subs, false)
            .await
            .unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("too many songs") && e.contains("pl-big")),
            "expected actionable batch failure error, got: {errs:?}"
        );
    }

    #[tokio::test]
    async fn unlinked_admin_runs_migration_scans_via_service_admin() {
        use crate::test_navidrome::{subsonic_ok, user_body, NavidromeStub};

        let lib = Library::new().await;
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let admin_navi = NavidromeStub::start();

        let shared_dir = lib.root.join("music/shared_svc_scan");
        std::fs::create_dir_all(shared_dir.join("Artist")).unwrap();
        let src1 = shared_dir.join("Artist/01.flac");
        std::fs::write(&src1, b"SVC_SCAN_TRACK").unwrap();

        let bob_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'bob'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        insert_legacy(&lib.db, "leg-svc-scan", "bob", &shared_dir, &bob_folder_id).await;

        admin_navi.answer("/rest/getUser", &[&user_body(true)]);
        admin_navi.answer(
            "/rest/startScan",
            &[&subsonic_ok(r#""scanStatus":{"scanning":true,"count":10}"#)],
        );
        // Sequence of getScanStatus calls:
        // 1. Pre-migration idle wait -> idle at T1
        // 2. Scan #1 baseline -> T1
        // 3. Scan #1 poll -> completed at T2
        // 4. Scan #2 baseline -> T2
        // 5. Scan #2 poll -> completed at T3
        admin_navi.answer(
            "/rest/getScanStatus",
            &[
                &subsonic_ok(
                    r#""scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-14T21:00:00Z"}"#,
                ),
                &subsonic_ok(
                    r#""scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-14T21:00:00Z"}"#,
                ),
                &subsonic_ok(
                    r#""scanStatus":{"scanning":false,"count":11,"lastScan":"2026-11-14T21:01:00Z"}"#,
                ),
                &subsonic_ok(
                    r#""scanStatus":{"scanning":false,"count":11,"lastScan":"2026-11-14T21:01:00Z"}"#,
                ),
                &subsonic_ok(
                    r#""scanStatus":{"scanning":false,"count":11,"lastScan":"2026-11-14T21:02:00Z"}"#,
                ),
            ],
        );

        struct ServiceAdminOnlyNavidrome {
            admin_client: Arc<soulbeet::NavidromeClient>,
        }

        #[async_trait::async_trait]
        impl NavidromeOf for ServiceAdminOnlyNavidrome {
            async fn navidrome_of(
                &self,
                _user: &UserId,
            ) -> Result<Arc<soulbeet::NavidromeClient>, NavidromeLookupError> {
                Err(NavidromeLookupError::NotLinked)
            }

            async fn navidrome_admin(
                &self,
            ) -> Result<Option<(String, Arc<soulbeet::NavidromeClient>)>, NavidromeLookupError> {
                Ok(Some(("nd-svc-admin".into(), Arc::clone(&self.admin_client))))
            }
        }

        let navidrome = ServiceAdminOnlyNavidrome {
            admin_client: admin_navi.client(),
        };
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), Some(lib.root.as_path()));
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
        assert_eq!(report.removed_source_count, 1);

        let asked = admin_navi.asked();
        let start_scans = asked.iter().filter(|p| p.as_str() == "/rest/startScan").count();
        let status_polls = asked
            .iter()
            .filter(|p| p.as_str() == "/rest/getScanStatus")
            .count();
        assert_eq!(
            start_scans, 2,
            "expected Scan #1 and Scan #2 via service admin, got asked={asked:?}"
        );
        assert!(
            status_polls >= 5,
            "expected idle-wait + Scan #1 + Scan #2 status polls via service admin, got asked={asked:?}"
        );
    }
}
