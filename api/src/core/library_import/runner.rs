//! Background runner, coordinator, and pause/resume/cancel lifecycle for
//! 1-Click Existing Library Import batches.

use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::paths as navidrome_paths;
use crate::core::folders;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::library_import::scan::{
    resolve_and_validate_source_path_in, scan_all_library_units, scan_preview_units,
    scan_unimported_units, validated_unit_files_in,
};
use crate::core::scan::{start_scan_for, SCAN_ROLES};
use crate::core::tracks::wait_for_idle_scan;
use crate::db::DB;
use crate::globals::send_user_event;
use crate::import_queue::{import_failure, Duplicates, ImportJob, ImportQueue, IMPORT_QUEUE};
use crate::models::library_import::{
    cancel_batch_cas_in, create_batch_with_items_in, get_active_batch_for_user_in, get_batch_in,
    get_latest_batch_for_user_in, list_batches_for_user_in, list_items_for_batch_in,
    mark_items_importing_in, next_pending_items_in, pending_audio_files_in, recover_interrupted_in,
    reset_importing_items_for_batch_in, reset_items_to_pending_in, reset_refused_lookups_in,
    transition_batch_status_in, update_item_result_in, NewLibraryImportBatch, NewLibraryImportItem,
};
use shared::download::{DownloadEvent, MatchChoices, MatchKind};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_import::{
    LibraryImportBatch, LibraryImportBatchDetail, LibraryImportBatchStatus, LibraryImportEvent,
    LibraryImportItem, LibraryImportItemStatus, LibraryImportMode, LibraryImportOrigin,
    LibraryScanPreview, SKIP_AS_IS_MISSING_TAGS, SKIP_CHOICE_INVALID, SKIP_NO_MATCH,
    SKIP_PARTLY_IMPORTED,
};
use soulbeet::matching::path::is_disc_folder;
use soulbeet::navidrome::models::NativeSong;
use soulbeet::{
    DriverChoice, DuplicateRun, FailKind, ImportMode, ImportOutcome, ImportPlacement, ImportResult,
    RegisterDuplicates, SkipReason,
};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tracing::{info, warn};

mod annotations;
pub(crate) use annotations::{record_import_result_in, restore_navidrome_annotations};

/// Maximum number of contiguous same-kind units batched into one `register_in_place_batch` call.
const REGISTER_CHUNK_SIZE: usize = 20;

/// How often a batch that waits looks whether it was paused or cancelled.
const CONTROL_LOOK: Duration = Duration::from_millis(500);

/// Maximum wait for an already-running Navidrome scan before snapshotting annotations.
const ANNOTATION_IDLE_SCAN_WAIT_MAX: Duration = Duration::from_secs(30);

/// Maximum wait for the post-import Navidrome scan before restoring annotations.
pub(crate) const ANNOTATION_RESTORE_SCAN_WAIT_MAX: Duration = Duration::from_secs(120);

/// Page size used when reading Navidrome songs during annotation snapshot/restore.
const ANNOTATION_SONG_PAGE_SIZE: u32 = 500;

#[derive(Default)]
struct BatchControl {
    paused: AtomicBool,
    cancelled: AtomicBool,
}

impl BatchControl {
    /// Waits for `time`, or until the batch is paused or cancelled.
    async fn wait(&self, time: Duration) {
        let until = tokio::time::Instant::now() + time;
        while tokio::time::Instant::now() < until
            && !self.cancelled.load(Ordering::SeqCst)
            && !self.paused.load(Ordering::SeqCst)
        {
            let look = (tokio::time::Instant::now() + CONTROL_LOOK).min(until);
            tokio::time::sleep_until(look).await;
        }
    }
}

#[derive(Default)]
struct ActiveState {
    by_batch: HashMap<String, Arc<BatchControl>>,
    by_user: HashMap<String, String>,
}

enum UnpauseOutcome {
    Unpaused,
    WorkerExited,
    Cancelled,
}

/// Coordinates active library import workers and enforces at most one active batch per user.
pub struct LibraryImportCoordinator {
    active: Mutex<ActiveState>,
    resolving_items: Mutex<HashSet<String>>,
    /// How long a batch waits, once all its items had their turn, before each new turn of those
    /// nobody could look up. A listener has one batch at a time, so it does not wait for hours.
    lookup_waits: Vec<Duration>,
}

impl Default for LibraryImportCoordinator {
    fn default() -> Self {
        Self {
            active: Mutex::default(),
            resolving_items: Mutex::default(),
            lookup_waits: [1, 5].map(|minutes| Duration::from_secs(60 * minutes)).into(),
        }
    }
}

pub static COORDINATOR: LazyLock<Arc<LibraryImportCoordinator>> =
    LazyLock::new(|| Arc::new(LibraryImportCoordinator::default()));

struct ActiveGuard {
    coordinator: Arc<LibraryImportCoordinator>,
    batch_id: String,
    user_id: String,
    ctrl: Arc<BatchControl>,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.coordinator
            .release_ctrl(&self.batch_id, &self.user_id, &self.ctrl);
    }
}

/// RAII guard tracking an item currently being resolved via `resolve_item_in` so a
/// concurrent `resume_batch_in` does not reset it back to `pending`.
pub(crate) struct ResolvingItemGuard {
    coordinator: Arc<LibraryImportCoordinator>,
    item_id: String,
}

impl Drop for ResolvingItemGuard {
    fn drop(&mut self) {
        let mut guard = self
            .coordinator
            .resolving_items
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(&self.item_id);
    }
}

impl LibraryImportCoordinator {
    /// Whether any library import batch is currently running.
    pub fn has_active_batches(&self) -> bool {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        !guard.by_batch.is_empty()
    }

    fn reserve(&self, user_id: &str, batch_id: &str) -> Result<Arc<BatchControl>, Failure> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if guard.by_user.contains_key(user_id) {
            return Err(already_running());
        }
        let ctrl = Arc::new(BatchControl::default());
        guard.by_user.insert(user_id.to_string(), batch_id.to_string());
        guard.by_batch.insert(batch_id.to_string(), ctrl.clone());
        Ok(ctrl)
    }

    fn release_ctrl(&self, batch_id: &str, user_id: &str, ctrl: &Arc<BatchControl>) {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if guard
            .by_batch
            .get(batch_id)
            .is_some_and(|existing| Arc::ptr_eq(existing, ctrl))
        {
            guard.by_batch.remove(batch_id);
            if guard.by_user.get(user_id).is_some_and(|id| id == batch_id) {
                guard.by_user.remove(user_id);
            }
        }
    }

    /// Atomically checks whether the worker should exit for pause. While holding the
    /// coordinator lock, if `paused` is still true and `cancelled` is false, releases the
    /// worker's active slot and returns `true` so a concurrent `resume_batch_in` sees either
    /// the active worker (and unpauses it in place) or the released slot (and spawns a new one).
    fn try_release_if_paused(
        &self,
        batch_id: &str,
        user_id: &str,
        ctrl: &Arc<BatchControl>,
    ) -> bool {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if !ctrl.paused.load(Ordering::SeqCst) || ctrl.cancelled.load(Ordering::SeqCst) {
            return false;
        }
        if guard
            .by_batch
            .get(batch_id)
            .is_some_and(|existing| Arc::ptr_eq(existing, ctrl))
        {
            guard.by_batch.remove(batch_id);
            if guard.by_user.get(user_id).is_some_and(|id| id == batch_id) {
                guard.by_user.remove(user_id);
            }
        }
        true
    }

    /// Returns the active `BatchControl` for `batch_id` if a worker is still alive, paused,
    /// and not cancelled.
    fn paused_control_for(&self, batch_id: &str) -> Option<Arc<BatchControl>> {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        guard.by_batch.get(batch_id).and_then(|ctrl| {
            if ctrl.paused.load(Ordering::SeqCst) && !ctrl.cancelled.load(Ordering::SeqCst) {
                Some(ctrl.clone())
            } else {
                None
            }
        })
    }

    /// Clears `paused` under the coordinator mutex if `ctrl` is still the active worker for
    /// `batch_id` and was not concurrently cancelled.
    fn unpause_if_active(&self, batch_id: &str, ctrl: &Arc<BatchControl>) -> UnpauseOutcome {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let still_active = guard
            .by_batch
            .get(batch_id)
            .is_some_and(|existing| Arc::ptr_eq(existing, ctrl));
        if !still_active {
            return UnpauseOutcome::WorkerExited;
        }
        if ctrl.cancelled.load(Ordering::SeqCst) {
            return UnpauseOutcome::Cancelled;
        }
        ctrl.paused.store(false, Ordering::SeqCst);
        UnpauseOutcome::Unpaused
    }

    fn control_for(&self, batch_id: &str) -> Option<Arc<BatchControl>> {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        guard.by_batch.get(batch_id).cloned()
    }

    fn has_active_for_user(&self, user_id: &str) -> bool {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        guard.by_user.contains_key(user_id)
    }

    pub(crate) fn track_resolving(self: &Arc<Self>, item_id: &str) -> ResolvingItemGuard {
        let mut guard = self
            .resolving_items
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.insert(item_id.to_string());
        ResolvingItemGuard {
            coordinator: self.clone(),
            item_id: item_id.to_string(),
        }
    }

    pub(crate) fn resolving_item_ids(&self) -> Vec<String> {
        let guard = self
            .resolving_items
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.iter().cloned().collect()
    }

    /// Resets any batches left `running`/`queued` and recovers items left `importing` by a prior process.
    pub async fn recover_on_startup(&self, db: &SqlitePool) {
        match recover_interrupted_in(db).await {
            Ok((0, 0)) => {}
            Ok((batches, items)) => info!(
                "Library import startup recovery: paused {batches} interrupted batch(es) and recovered {items} importing item(s)"
            ),
            Err(e) => warn!("Could not recover interrupted library import batches: {e}"),
        }
    }
}

/// Startup recovery hook wired from `web/src/main.rs`.
pub async fn recover_on_startup() {
    COORDINATOR.recover_on_startup(&DB).await;
    annotations::start();
}

fn already_running() -> Failure {
    Failure::new(
        FailureCode::AlreadyRunning,
        Stage::Import,
        RetryAdvice::SameSourceLater,
        "A library import batch is already running for this user",
    )
}

pub(crate) fn batch_not_found() -> Failure {
    Failure::new(
        FailureCode::UnknownHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Library import batch not found",
    )
}

pub(crate) fn wrong_batch_state(message: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::WrongJobState,
        Stage::Import,
        RetryAdvice::NotRetryable,
        message,
    )
}

/// Read-only preview of unimported files for the caller's library or an external source folder.
pub async fn scan_preview(
    actor: &UserCtx,
    source_path: Option<String>,
) -> Result<LibraryScanPreview, Failure> {
    scan_preview_in(&DB, &IMPORT_QUEUE, actor, source_path.as_deref()).await
}

pub async fn scan_preview_in(
    db: &SqlitePool,
    queue: &ImportQueue,
    actor: &UserCtx,
    source_path: Option<&str>,
) -> Result<LibraryScanPreview, Failure> {
    let target_folder = folders::for_user_in(db, &actor.user_id).await?;
    let (source_canon, target_canon, _in_place, exclude_dirs) =
        resolve_and_validate_source_path_in(db, actor, &target_folder, source_path).await?;

    let indexed = queue.indexed_paths(&target_canon).await.map_err(|e| {
        Failure::new(
            FailureCode::ImportBeetsFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            format!("Could not read indexed paths from beets database: {e}"),
        )
    })?;

    let (scanned, enrich) =
        scan_preview_units(&source_canon, &target_canon, &indexed, &exclude_dirs).await?;
    Ok(scanned.to_preview_with_enrich(enrich.as_ref()))
}

/// Starts a new persistent library import batch for `actor`.
pub async fn start_batch(
    actor: &UserCtx,
    source_path: Option<String>,
    mode: LibraryImportMode,
    origin: LibraryImportOrigin,
) -> Result<LibraryImportBatch, Failure> {
    start_batch_in(
        COORDINATOR.clone(),
        &DB,
        IMPORT_QUEUE.clone(),
        Arc::new(ServerNavidrome),
        actor,
        source_path.as_deref(),
        mode,
        origin,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_batch_in(
    coordinator: Arc<LibraryImportCoordinator>,
    db: &SqlitePool,
    queue: ImportQueue,
    navidrome: Arc<dyn NavidromeOf>,
    actor: &UserCtx,
    source_path: Option<&str>,
    mode: LibraryImportMode,
    origin: LibraryImportOrigin,
) -> Result<LibraryImportBatch, Failure> {
    let target_folder = folders::for_user_in(db, &actor.user_id).await?;
    let (source_canon, target_canon, in_place, exclude_dirs) =
        resolve_and_validate_source_path_in(db, actor, &target_folder, source_path).await?;

    if !in_place && mode != LibraryImportMode::TagAndOrganize {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Importing from an external folder requires tag_and_organize mode so files are copied into your library folder",
        ));
    }

    if coordinator.has_active_for_user(&actor.user_id)
        || get_active_batch_for_user_in(db, &actor.user_id)
            .await
            .map_err(|e| database_failure(Stage::Import, e))?
            .is_some()
    {
        return Err(already_running());
    }

    let indexed = queue.indexed_paths(&target_canon).await.map_err(|e| {
        Failure::new(
            FailureCode::ImportBeetsFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            format!("Could not read indexed paths from beets database: {e}"),
        )
    })?;

    let scanned = if mode == LibraryImportMode::EnrichInPlace {
        scan_all_library_units(&source_canon, &target_canon, &indexed, &exclude_dirs).await?
    } else {
        scan_unimported_units(&source_canon, &target_canon, &indexed, &exclude_dirs).await?
    };

    let batch_id = uuid::Uuid::new_v4().to_string();
    let new_items: Vec<NewLibraryImportItem> = scanned
        .units
        .iter()
        .enumerate()
        .map(|(idx, u)| NewLibraryImportItem {
            id: uuid::Uuid::new_v4().to_string(),
            seq: idx as u64,
            source_path: u.source_path.to_string_lossy().into_owned(),
            display_name: u.display_name.clone(),
            is_album_dir: u.is_album_dir,
            audio_files: u.audio_files.clone(),
        })
        .collect();

    if new_items.is_empty() {
        let new_batch = NewLibraryImportBatch {
            id: batch_id,
            user_id: actor.user_id.clone(),
            target_folder_id: target_folder.id,
            target_path: target_canon.to_string_lossy().into_owned(),
            source_path: source_canon.to_string_lossy().into_owned(),
            mode,
            status: LibraryImportBatchStatus::Completed,
            total_units: 0,
            total_files: 0,
            already_indexed_files: scanned.already_indexed_files,
            origin,
        };
        let batch = create_batch_with_items_in(db, &new_batch, &[])
            .await
            .map_err(|e| database_failure(Stage::Import, e))?;
        emit_batch_event(&batch, None).await;
        return Ok(batch);
    }

    let control = coordinator.reserve(&actor.user_id, &batch_id)?;
    let new_batch = NewLibraryImportBatch {
        id: batch_id.clone(),
        user_id: actor.user_id.clone(),
        target_folder_id: target_folder.id,
        target_path: target_canon.to_string_lossy().into_owned(),
        source_path: source_canon.to_string_lossy().into_owned(),
        mode,
        status: LibraryImportBatchStatus::Running,
        total_units: new_items.len() as u64,
        total_files: new_items
            .iter()
            .map(|item| item.audio_files.len() as u64)
            .sum(),
        already_indexed_files: scanned.already_indexed_files,
        origin,
    };

    let batch = match create_batch_with_items_in(db, &new_batch, &new_items).await {
        Ok(b) => b,
        Err(e) => {
            coordinator.release_ctrl(&batch_id, &actor.user_id, &control);
            return Err(database_failure(Stage::Import, e));
        }
    };

    emit_batch_event(&batch, None).await;
    spawn_worker(
        coordinator,
        control,
        db.clone(),
        queue,
        navidrome,
        batch.clone(),
    );
    Ok(batch)
}

fn spawn_worker(
    coordinator: Arc<LibraryImportCoordinator>,
    control: Arc<BatchControl>,
    db: SqlitePool,
    queue: ImportQueue,
    navidrome: Arc<dyn NavidromeOf>,
    batch: LibraryImportBatch,
) {
    tokio::spawn(async move {
        let _guard = ActiveGuard {
            coordinator: coordinator.clone(),
            batch_id: batch.id.clone(),
            user_id: batch.user_id.clone(),
            ctrl: control.clone(),
        };
        run_batch_worker(coordinator, db, queue, navidrome, batch, control).await;
    });
}

pub(crate) fn is_source_in_place(source_path: &str, target_path: &str) -> bool {
    let src = std::fs::canonicalize(source_path).unwrap_or_else(|_| PathBuf::from(source_path));
    let dst = std::fs::canonicalize(target_path).unwrap_or_else(|_| PathBuf::from(target_path));
    src == dst || src.starts_with(&dst)
}

/// A staged copy has a different path from its source. Staging preserves the
/// manifest order, so only map back by index after checking the exact path.
pub(crate) fn remaining_files(
    result: &ImportResult,
    originals: &[PathBuf],
    submitted: &[PathBuf],
) -> Vec<PathBuf> {
    if !matches!(result.outcome, ImportOutcome::Imported { .. }) {
        return Vec::new();
    }
    let imported: HashSet<_> = result.imported_source_paths.iter().collect();
    let skipped: HashSet<_> = result.skipped_source_paths.iter().collect();
    if imported.is_empty() && skipped.is_empty() && result.tasks.total > result.tasks.imported {
        // No confirmation of which files succeeded. Do not silently drop
        // skipped tracks or keep edits to unconfirmed originals.
        return originals.to_vec();
    }
    originals
        .iter()
        .zip(submitted)
        .filter(|(_, file)| {
            skipped.contains(file) || (!imported.is_empty() && !imported.contains(file))
        })
        .map(|(original, _)| original.clone())
        .collect()
}

/// Maps a beets `ImportResult` into a library import item status, optional skip kind,
/// typed failure, and optional match choices.
pub(crate) fn classify_import_result(
    result: &ImportResult,
    is_album_dir: bool,
    previous_choices: Option<&MatchChoices>,
    remaining_count: usize,
) -> (
    LibraryImportItemStatus,
    Option<String>,
    Option<Failure>,
    Option<MatchChoices>,
) {
    let default_kind = if is_album_dir {
        MatchKind::Album
    } else {
        MatchKind::Track
    };
    match &result.outcome {
        ImportOutcome::Imported { .. } if remaining_count > 0 => {
            let kind = if remaining_count == 1 {
                MatchKind::Track
            } else {
                MatchKind::Album
            };
            let choices =
                result
                    .choices
                    .clone()
                    .filter(|c| c.kind == kind)
                    .unwrap_or(MatchChoices {
                        kind,
                        candidates: Vec::new(),
                        missing_tags: false,
                        job: None,
                        files: None,
                    });
            (
                LibraryImportItemStatus::NeedsDecision,
                Some(SKIP_PARTLY_IMPORTED.into()),
                Some(Failure::new(
                    FailureCode::ImportNoMatch,
                    Stage::Import,
                    RetryAdvice::NeedsDecision,
                    "Some songs were skipped. Choose how to import the remaining music.",
                )),
                Some(choices),
            )
        }
        ImportOutcome::Imported { .. } => (LibraryImportItemStatus::Imported, None, None, None),
        ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { .. }) => (
            LibraryImportItemStatus::SkippedDuplicate,
            Some("already_in_library".to_string()),
            None,
            None,
        ),
        ImportOutcome::Skipped(SkipReason::NoMatch { .. }) => {
            let choices = result
                .choices
                .clone()
                .or_else(|| previous_choices.cloned())
                .unwrap_or(MatchChoices {
                    kind: default_kind,
                    candidates: vec![],
                    missing_tags: false,
                    job: None,
                    files: None,
                });
            (
                LibraryImportItemStatus::NeedsDecision,
                Some(SKIP_NO_MATCH.to_string()),
                import_failure(result),
                Some(choices),
            )
        }
        ImportOutcome::Failed {
            kind: FailKind::AsIsMissingTags,
            ..
        } => {
            let mut choices = result
                .choices
                .clone()
                .or_else(|| previous_choices.cloned())
                .unwrap_or(MatchChoices {
                    kind: default_kind,
                    candidates: vec![],
                    missing_tags: true,
                    job: None,
                    files: None,
                });
            choices.missing_tags = true;
            (
                LibraryImportItemStatus::NeedsDecision,
                Some(SKIP_AS_IS_MISSING_TAGS.to_string()),
                import_failure(result),
                Some(choices),
            )
        }
        ImportOutcome::Failed {
            kind: FailKind::ChoiceInvalid,
            ..
        } => {
            let choices = result
                .choices
                .clone()
                .or_else(|| previous_choices.cloned());
            (
                LibraryImportItemStatus::NeedsDecision,
                Some(SKIP_CHOICE_INVALID.to_string()),
                import_failure(result),
                choices,
            )
        }
        ImportOutcome::Skipped(SkipReason::NothingToImport)
        | ImportOutcome::LookupFailed { .. }
        | ImportOutcome::Failed { .. }
        | ImportOutcome::TimedOut { .. }
        | ImportOutcome::Refused { .. } => (
            LibraryImportItemStatus::Failed,
            None,
            import_failure(result),
            None,
        ),
    }
}

/// Navidrome user annotations captured before in-place `TagAndOrganize` moves and retags files.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedAnnotation {
    account: [u8; 32],
    baseline: Option<chrono::DateTime<chrono::Utc>>,
    old_song_id: String,
    rating: u8,
    starred: bool,
    /// `(playlist_id, occurrence_count)` for each user-owned static playlist containing the song.
    static_playlists: Vec<(String, usize)>,
}

/// A saved Navidrome annotation paired with its post-move imported destination path and metadata.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct PendingAnnotationRestore {
    identity: crate::core::delete_guard::unlink::FileId,
    item: soulbeet::ImportedItem,
    new_id: Option<String>,
    appended: HashSet<String>,
    new_path: PathBuf,
    saved: SavedAnnotation,
}

/// Paginates all present songs visible to `navi`. Returns `Err` if fetching fails.
async fn list_all_navidrome_songs(
    navi: &soulbeet::navidrome::NavidromeClient,
) -> Result<Vec<NativeSong>, soulbeet::NavidromeError> {
    let mut songs = Vec::new();
    let mut start = 0u32;
    loop {
        let page = navi
            .list_songs(start, start + ANNOTATION_SONG_PAGE_SIZE)
            .await?;
        let count = page.songs.len() as u32;
        songs.extend(page.songs);
        if count < ANNOTATION_SONG_PAGE_SIZE || songs.len() as u64 >= page.total {
            break;
        }
        start = start.saturating_add(ANNOTATION_SONG_PAGE_SIZE);
    }
    Ok(songs)
}

/// Snapshots Navidrome stars, ratings, and user-owned static playlist memberships for songs
/// under `source_root` belonging to `target_paths` (pending batch items or a single resolved item)
/// before in-place `TagAndOrganize` retags and moves files.
/// Fetches user-owned static playlists once in O(playlists) rather than querying per song.
/// Gracefully degrades with a warning if Navidrome is not linked or unreachable.
pub(crate) async fn snapshot_navidrome_annotations(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    user_id: &UserId,
    source_root: &Path,
    target_paths: &[PathBuf],
    music_path: Option<&Path>,
) -> HashMap<PathBuf, SavedAnnotation> {
    let mut snapshot = HashMap::new();
    if target_paths.is_empty() {
        return snapshot;
    }

    let navi = match navidrome.navidrome_of(user_id).await {
        Ok(client) => client,
        Err(e) => {
            warn!(
                "Skipping Navidrome annotation snapshot for in-place library import (user {}): {e}",
                user_id
            );
            return snapshot;
        }
    };

    let baseline = wait_for_idle_scan(&navi, ANNOTATION_IDLE_SCAN_WAIT_MAX)
        .await
        .map(|status| status.last_scan);
    let account = annotations::account(&navi);

    let songs = match list_all_navidrome_songs(&navi).await {
        Ok(songs) => songs,
        Err(e) => {
            warn!(
                "Could not list Navidrome songs to snapshot annotations before in-place library import (user {}): {e}",
                user_id
            );
            return snapshot;
        }
    };

    let source_canon = canonicalize_or_raw(source_root);
    let target_files: HashSet<_> = target_paths.iter().collect();
    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    let mut batch_songs: Vec<(PathBuf, NativeSong)> = Vec::new();
    for song in songs {
        let Ok((local, _)) =
            navidrome_paths::local_file_learning(db, &song, music_path, user_id).await
        else {
            continue;
        };
        let local = canonicalize_or_raw(&local);
        if !local.starts_with(&source_canon) {
            continue;
        }
        if !target_files.contains(&local) {
            continue;
        }
        if !seen.insert(local.clone()) {
            ambiguous.insert(local);
            continue;
        }
        batch_songs.push((local, song));
    }

    if batch_songs.is_empty() {
        return snapshot;
    }

    // Fetch user-owned static playlists once (O(playlists) HTTP calls) and index song_id ->
    // (playlist_id, occurrence_count) so duplicate entries in a static playlist are preserved.
    let mut playlists_by_song: HashMap<String, Vec<(String, usize)>> = HashMap::new();
    match navi.get_native_playlists().await {
        Ok(playlists) => {
            for playlist in playlists
                .into_iter()
                .filter(|p| annotations::owned_static(&navi, p))
            {
                match navi.playlist_tracks(&playlist.id).await {
                    Ok(Some(tracks)) => {
                        let mut counts_in_playlist: HashMap<String, usize> = HashMap::new();
                        for track in tracks {
                            *counts_in_playlist.entry(track.song.id).or_insert(0) += 1;
                        }
                        for (song_id, count) in counts_in_playlist {
                            playlists_by_song
                                .entry(song_id)
                                .or_default()
                                .push((playlist.id.clone(), count));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!(
                            "Could not read Navidrome tracks for playlist {} while snapshotting annotations: {e}",
                            playlist.id
                        );
                    }
                }
            }
        }
        Err(e) => {
            warn!(
                "Could not list Navidrome playlists while snapshotting annotations for user {}: {e}",
                user_id
            );
        }
    }

    for (local, song) in batch_songs {
        if ambiguous.contains(&local) {
            continue;
        }
        let rating = song.rating;
        let starred = song.starred;
        let static_playlists = playlists_by_song.remove(&song.id).unwrap_or_default();
        if rating > 0 || starred || !static_playlists.is_empty() {
            snapshot.insert(
                local,
                SavedAnnotation {
                    account,
                    baseline,
                    old_song_id: song.id,
                    rating,
                    starred,
                    static_playlists,
                },
            );
        }
    }

    if !snapshot.is_empty() {
        info!(
            "Snapshotted {} Navidrome annotation(s) before in-place library import for user {}",
            snapshot.len(),
            user_id
        );
    }
    snapshot
}

/// The driver records the original path of each *imported* item in result
/// order. Reject missing or ambiguous provenance. Titles, recording IDs and
/// the number of unmatched annotations cannot distinguish two copies.
pub(crate) fn match_annotations_to_imported(
    unit_files: &[PathBuf],
    target_path: &Path,
    result: &ImportResult,
    snapshot: &mut HashMap<PathBuf, SavedAnnotation>,
) -> Vec<PendingAnnotationRestore> {
    let ImportOutcome::Imported { items, .. } = &result.outcome else {
        return Vec::new();
    };
    if snapshot.is_empty() || items.is_empty() {
        return Vec::new();
    }
    if result.imported_source_paths.len() != items.len() {
        warn!("Cannot restore annotations without a source path for each imported song");
        return Vec::new();
    }

    let target = canonicalize_or_raw(target_path);
    let mut available: HashSet<_> = unit_files.iter().collect();
    let skipped: HashSet<_> = result.skipped_source_paths.iter().collect();
    let mut destinations = HashSet::new();
    let mut confirmed = Vec::new();
    for (source, item) in result.imported_source_paths.iter().zip(items) {
        let path = canonicalize_or_raw(&target.join(&item.path));
        if !available.remove(source)
            || skipped.contains(source)
            || !path.starts_with(&target)
            || !destinations.insert(path.clone())
        {
            warn!("Ambiguous song paths in import report, skipping annotation restore");
            return Vec::new();
        }
        confirmed.push((source, path, item));
    }
    confirmed
        .into_iter()
        .filter_map(|(source, new_path, item)| {
            let saved = snapshot.remove(source)?;
            let Ok(meta) = new_path.symlink_metadata() else {
                warn!(
                    "Missing destination for Navidrome annotations: {}",
                    new_path.display()
                );
                return None;
            };
            meta.is_file().then(|| PendingAnnotationRestore {
                identity: crate::core::delete_guard::unlink::FileId::of(&meta),
                item: item.clone(),
                new_id: None,
                appended: HashSet::new(),
                new_path,
                saved,
            })
        })
        .collect()
}

async fn fail_running_batch(db: &SqlitePool, batch_id: &str, message: &str) {
    if transition_batch_status_in(
        db,
        batch_id,
        LibraryImportBatchStatus::Running,
        LibraryImportBatchStatus::Failed,
        Some(message),
    )
    .await
    .unwrap_or(false)
    {
        if let Ok(Some(batch)) = get_batch_in(db, batch_id).await {
            emit_batch_event(&batch, None).await;
        }
    }
}

async fn run_batch_worker(
    coordinator: Arc<LibraryImportCoordinator>,
    db: SqlitePool,
    queue: ImportQueue,
    navidrome: Arc<dyn NavidromeOf>,
    initial_batch: LibraryImportBatch,
    control: Arc<BatchControl>,
) {
    let batch_id = initial_batch.id.clone();
    let target_path = PathBuf::from(&initial_batch.target_path);
    let source_root = PathBuf::from(&initial_batch.source_path);
    let in_place = is_source_in_place(&initial_batch.source_path, &initial_batch.target_path);
    let mode = initial_batch.mode;
    let user_id = UserId::new(&initial_batch.user_id);
    let music_path = crate::config::CONFIG.navidrome_music_path().map(PathBuf::from);

    if !in_place && mode != LibraryImportMode::TagAndOrganize {
        let msg = "In-place library import modes require the source folder to be inside your library folder";
        fail_running_batch(&db, &batch_id, msg).await;
        return;
    }

    // Before in-place Tag & Organize retags and moves files (which changes Navidrome's PID and
    // wipes stars, ratings, and static playlist memberships), snapshot existing annotations
    // only for pending items in this batch.
    let mut saved_annotations = if mode == LibraryImportMode::TagAndOrganize && in_place {
        let pending_paths = pending_audio_files_in(&db, &batch_id)
            .await
            .unwrap_or_else(|e| {
                warn!("Could not retrieve pending import files: {e}");
                Vec::new()
            });
        snapshot_navidrome_annotations(
            &db,
            navidrome.as_ref(),
            &user_id,
            &source_root,
            &pending_paths,
            music_path.as_deref(),
        )
        .await
    } else {
        HashMap::new()
    };
    let mut pending_restores: Vec<PendingAnnotationRestore> = Vec::new();
    let mut imported_in_run = false;
    let mut lookup_waits = coordinator.lookup_waits.iter();

    loop {
        if control.cancelled.load(Ordering::SeqCst) {
            let restored_via_scan = !pending_restores.is_empty();
            if restored_via_scan {
                restore_navidrome_annotations(
                    &db,
                    navidrome.as_ref(),
                    &user_id,
                    &target_path,
                    music_path.as_deref(),
                    &pending_restores,
                    ANNOTATION_RESTORE_SCAN_WAIT_MAX,
                )
                .await;
                pending_restores.clear();
            }
            if let Ok(Some(b)) = cancel_batch_cas_in(&db, &batch_id).await {
                emit_batch_event(&b, None).await;
            }
            if imported_in_run && !restored_via_scan {
                trigger_navidrome_scan_best_effort(db, navidrome, user_id);
            }
            return;
        }
        if control.paused.load(Ordering::SeqCst) {
            let restored_via_scan = !pending_restores.is_empty();
            if restored_via_scan {
                restore_navidrome_annotations(
                    &db,
                    navidrome.as_ref(),
                    &user_id,
                    &target_path,
                    music_path.as_deref(),
                    &pending_restores,
                    ANNOTATION_RESTORE_SCAN_WAIT_MAX,
                )
                .await;
                pending_restores.clear();
            }
            if coordinator.try_release_if_paused(&batch_id, &initial_batch.user_id, &control) {
                if imported_in_run && !restored_via_scan {
                    trigger_navidrome_scan_best_effort(db, navidrome, user_id);
                }
                return;
            }
            if restored_via_scan {
                // Annotations restored for items imported so far; reset so a subsequent
                // exit only scans if additional units are imported.
                imported_in_run = false;
            }
            // A cancellation during the scan also prevents releasing the paused
            // worker. Check both flags again before fetching the next item.
            continue;
        }

        let fetch_limit = if mode == LibraryImportMode::RegisterAsIs {
            REGISTER_CHUNK_SIZE as u32
        } else {
            1
        };
        let mut pending = match next_pending_items_in(&db, &batch_id, fetch_limit).await {
            Ok(items) => items,
            Err(e) => {
                warn!("Library import batch {batch_id} DB read error: {e}");
                fail_running_batch(&db, &batch_id, &e).await;
                break;
            }
        };
        let Some(first) = pending.first() else {
            if control.cancelled.load(Ordering::SeqCst) || control.paused.load(Ordering::SeqCst) {
                continue;
            }
            if let Some(wait) = lookup_waits.next() {
                match reset_refused_lookups_in(&db, &batch_id).await {
                    Ok(Some(batch)) => {
                        emit_batch_event(&batch, None).await;
                        control.wait(*wait).await;
                        continue;
                    }
                    Ok(None) => {}
                    Err(e) => warn!("Library import batch {batch_id} could not try again: {e}"),
                }
            }
            break;
        };
        // One explicit list in album mode represents exactly one album.
        // Batch adjacent loose tracks only, keeping each album together.
        let import_mode = if first.is_album_dir {
            pending.truncate(1);
            ImportMode::Album
        } else {
            pending.truncate(pending.iter().take_while(|item| !item.is_album_dir).count());
            ImportMode::Singleton
        };
        let ids: Vec<_> = pending.iter().map(|item| item.id.clone()).collect();
        match mark_items_importing_in(&db, &ids).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                warn!("Library import batch {batch_id} claim error: {e}");
                fail_running_batch(&db, &batch_id, &e).await;
                break;
            }
        }

        let mut valid = Vec::new();
        let mut manifest = Vec::new();
        for item in pending {
            match validated_unit_files_in(&db, &initial_batch, &item).await {
                Ok((_, audio_files)) => {
                    manifest.extend(audio_files);
                    valid.push(item);
                }
                Err(failure) => {
                    if let Ok((batch, updated)) = update_item_result_in(
                        &db,
                        &batch_id,
                        &item.id,
                        LibraryImportItemStatus::Failed,
                        None,
                        Some(&failure),
                        None,
                    )
                    .await
                    {
                        emit_batch_event(&batch, Some(updated)).await;
                    }
                }
            }
        }
        let Some(item) = valid.first() else {
            continue;
        };
        if control.cancelled.load(Ordering::SeqCst) || control.paused.load(Ordering::SeqCst) {
            if let Err(e) = reset_items_to_pending_in(&db, &ids).await {
                warn!("Could not release unstarted library imports for {batch_id}: {e}");
            }
            continue;
        }

        let files: Vec<_> = manifest.iter().map(|entry| entry.path.clone()).collect();
        let result = match mode {
            LibraryImportMode::TagAndOrganize => {
                let placement = if in_place {
                    ImportPlacement::MoveInPlace
                } else {
                    ImportPlacement::CopyOnly
                };
                // Existing library imports must never clean up their source directory.
                queue
                    .submit(ImportJob {
                        sources: files.clone(),
                        files: files.clone(),
                        stamps: None,
                        target: target_path.clone(),
                        mode: import_mode,
                        owner: None,
                        snapshot_target: false,
                        cleanup_root: None,
                        choice: DriverChoice::Auto,
                        choices: None,
                        duplicates: Duplicates::Skip,
                        last_run: None,
                        automatic_runs: Default::default(),
                        placement,
                    })
                    .await
                    .wait()
                    .await
                    .result
            }
            LibraryImportMode::TagInPlace => {
                queue
                    .import_in_place(
                        &target_path,
                        files.clone(),
                        import_mode,
                        DriverChoice::Auto,
                        DuplicateRun::Skip,
                    )
                    .await
            }
            LibraryImportMode::EnrichInPlace => {
                // Never forget the existing row before a successful rematch.
                queue
                    .rematch_in_place(
                        &target_path,
                        files.clone(),
                        import_mode,
                        DriverChoice::Auto,
                        false,
                    )
                    .await
            }
            LibraryImportMode::RegisterAsIs => {
                queue
                    .register_in_place_batch(
                        &target_path,
                        files.clone(),
                        import_mode,
                        RegisterDuplicates::Skip,
                    )
                    .await
            }
        };

        if valid.len() > 1 {
            imported_in_run |= process_register_chunk(
                &db,
                &queue,
                &initial_batch,
                &target_path,
                &valid,
                result,
                &control,
            )
            .await;
            continue;
        }
        imported_in_run |= matches!(result.outcome, ImportOutcome::Imported { .. });
        let moved =
            match_annotations_to_imported(&files, &target_path, &result, &mut saved_annotations);
        let remaining = remaining_files(&result, &files, &files);
        manifest.retain(|entry| remaining.contains(&entry.path));
        let (status, skip_kind, failure, choices) =
            classify_import_result(&result, item.is_album_dir, None, remaining.len());
        match record_import_result_in(
            &db,
            &initial_batch,
            item,
            status,
            skip_kind.as_deref(),
            failure.as_ref(),
            choices.as_ref(),
            (!manifest.is_empty()).then_some(manifest.as_slice()),
            &moved,
        )
        .await
        {
            Ok((batch, updated)) => {
                pending_restores.extend(moved);
                emit_batch_event(&batch, Some(updated)).await;
            }
            Err(e) => {
                warn!("Library import batch {batch_id} could not record outcome: {e}");
                fail_running_batch(&db, &batch_id, &e).await;
                break;
            }
        }
    }

    // Restore any snapshotted Navidrome annotations for files already moved during in-place
    // Tag & Organize before emitting final batch status (even on cancel/pause).
    let restored_via_scan = !pending_restores.is_empty();
    if restored_via_scan {
        restore_navidrome_annotations(
            &db,
            navidrome.as_ref(),
            &user_id,
            &target_path,
            music_path.as_deref(),
            &pending_restores,
            ANNOTATION_RESTORE_SCAN_WAIT_MAX,
        )
        .await;
    }

    // Do not overwrite a concurrent cancel or pause that landed during the last item.
    if control.cancelled.load(Ordering::SeqCst) {
        if let Ok(Some(b)) = cancel_batch_cas_in(&db, &batch_id).await {
            emit_batch_event(&b, None).await;
        }
        if imported_in_run {
            crate::events::notify_user(
                &user_id,
                &[
                    shared::events::StateDomain::Library,
                    shared::events::StateDomain::Mixes,
                ],
                None,
                Some(batch_id.clone()),
            );
        }
        if imported_in_run && !restored_via_scan {
            trigger_navidrome_scan_best_effort(db, navidrome, user_id);
        }
        return;
    }
    if control.paused.load(Ordering::SeqCst)
        && coordinator.try_release_if_paused(&batch_id, &initial_batch.user_id, &control)
    {
        if imported_in_run {
            crate::events::notify_user(
                &user_id,
                &[
                    shared::events::StateDomain::Library,
                    shared::events::StateDomain::Mixes,
                ],
                None,
                Some(batch_id.clone()),
            );
        }
        if imported_in_run && !restored_via_scan {
            trigger_navidrome_scan_best_effort(db, navidrome, user_id);
        }
        return;
    }

    if transition_batch_status_in(
        &db,
        &batch_id,
        LibraryImportBatchStatus::Running,
        LibraryImportBatchStatus::Completed,
        None,
    )
    .await
    .unwrap_or(false)
    {
        if let Ok(Some(final_batch)) = get_batch_in(&db, &batch_id).await {
            emit_batch_event(&final_batch, None).await;
            if imported_in_run {
                crate::events::notify_user(
                    &UserId::new(&final_batch.user_id),
                    &[
                        shared::events::StateDomain::Library,
                        shared::events::StateDomain::Mixes,
                    ],
                    None,
                    Some(final_batch.id.clone()),
                );
            }
            if imported_in_run && !restored_via_scan {
                trigger_navidrome_scan_best_effort(db, navidrome, UserId::new(&final_batch.user_id));
            }
        }
    }
}

fn canonicalize_or_raw(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Exact matching between a reported beets item path and a library import unit:
/// - For album-directory units, the reported item's immediate parent directory must equal the
///   unit directory, or be a direct disc subfolder (`Disc 1`, `CD1`, etc.) of the unit
///   directory, so unrelated nested directories never cross-match.
/// - For singleton units, the reported item path must equal the unit file path.
fn unit_matches_imported_path(unit: &LibraryImportItem, imported_canon: &Path) -> bool {
    let unit_canon = canonicalize_or_raw(Path::new(&unit.source_path));
    if unit.is_album_dir {
        let Some(parent) = imported_canon.parent() else {
            return false;
        };
        if parent == unit_canon.as_path() {
            return true;
        }
        parent.parent() == Some(unit_canon.as_path())
            && parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_disc_folder)
    } else {
        imported_canon == unit_canon
    }
}

async fn process_register_chunk(
    db: &SqlitePool,
    queue: &ImportQueue,
    batch: &LibraryImportBatch,
    target_path: &Path,
    chunk: &[LibraryImportItem],
    result: ImportResult,
    control: &BatchControl,
) -> bool {
    let batch_id = &batch.id;
    let mut imported_any = false;

    // For multi-unit chunks (len > 1), only mark a unit Imported when beets explicitly
    // reported a matching item path. All unmatched units (and the entire chunk when beets
    // returned AlreadyInLibrary, mixed results, or an error) fall back to 1-by-1 processing
    // so every unit gets its exact per-unit status.
    let mut fallback: Vec<&LibraryImportItem> = Vec::new();
    match &result.outcome {
        ImportOutcome::Imported { items, .. } => {
            let imported_full_paths: Vec<PathBuf> = items
                .iter()
                .map(|it| {
                    let full = if it.path.is_absolute() {
                        it.path.clone()
                    } else {
                        target_path.join(&it.path)
                    };
                    canonicalize_or_raw(&full)
                })
                .collect();

            for item in chunk {
                let matched = imported_full_paths
                    .iter()
                    .any(|p| unit_matches_imported_path(item, p));
                if matched {
                    imported_any = true;
                    if let Ok((b, updated)) = update_item_result_in(
                        db,
                        batch_id,
                        &item.id,
                        LibraryImportItemStatus::Imported,
                        None,
                        None,
                        None,
                    )
                    .await
                    {
                        emit_batch_event(&b, Some(updated)).await;
                    }
                } else {
                    fallback.push(item);
                }
            }
        }
        _ => {
            fallback.extend(chunk.iter());
        }
    }

    for (idx, item) in fallback.iter().enumerate() {
        if control.cancelled.load(Ordering::SeqCst) || control.paused.load(Ordering::SeqCst) {
            let remaining_ids: Vec<String> = fallback[idx..]
                .iter()
                .map(|it| it.id.clone())
                .collect();
            let _ = reset_items_to_pending_in(db, &remaining_ids).await;
            return imported_any;
        }
        let files = match validated_unit_files_in(db, batch, item).await {
            Ok((_, files)) => files.into_iter().map(|entry| entry.path).collect(),
            Err(failure) => {
                if let Ok((b, updated)) = update_item_result_in(
                    db,
                    batch_id,
                    &item.id,
                    LibraryImportItemStatus::Failed,
                    None,
                    Some(&failure),
                    None,
                )
                .await
                {
                    emit_batch_event(&b, Some(updated)).await;
                }
                continue;
            }
        };
        let import_mode = if item.is_album_dir {
            ImportMode::Album
        } else {
            ImportMode::Singleton
        };
        if control.cancelled.load(Ordering::SeqCst) || control.paused.load(Ordering::SeqCst) {
            let ids: Vec<_> = fallback[idx..].iter().map(|it| it.id.clone()).collect();
            let _ = reset_items_to_pending_in(db, &ids).await;
            return imported_any;
        }
        let single_res = queue
            .register_in_place_batch(target_path, files, import_mode, RegisterDuplicates::Skip)
            .await;
        let (status, skip_kind, failure, choices) =
            classify_import_result(&single_res, item.is_album_dir, None, 0);
        if status == LibraryImportItemStatus::Imported {
            imported_any = true;
        }
        if let Ok((b, updated)) = update_item_result_in(
            db,
            batch_id,
            &item.id,
            status,
            skip_kind.as_deref(),
            failure.as_ref(),
            choices.as_ref(),
        )
        .await
        {
            emit_batch_event(&b, Some(updated)).await;
        }
    }
    imported_any
}

pub(crate) async fn emit_batch_event(
    batch: &LibraryImportBatch,
    latest_item: Option<LibraryImportItem>,
) {
    let user = UserId::new(&batch.user_id);
    let event = DownloadEvent::LibraryImport(Box::new(LibraryImportEvent {
        batch: batch.clone(),
        latest_item,
    }));
    send_user_event(&user, event).await;
}

pub(crate) fn trigger_navidrome_scan_best_effort(
    db: SqlitePool,
    navidrome: Arc<dyn NavidromeOf>,
    user: UserId,
) {
    tokio::spawn(async move {
        let Ok(own) = navidrome.navidrome_of(&user).await else {
            return;
        };
        if let Err(e) = start_scan_for(&db, navidrome.as_ref(), &SCAN_ROLES, &user, &own).await {
            warn!("Library import post-scan failed for {user}: {e}");
        }
    });
}

pub async fn list_batches(actor: &UserCtx) -> Result<Vec<LibraryImportBatch>, Failure> {
    list_batches_for_user_in(&DB, &actor.user_id, 50)
        .await
        .map_err(|e| database_failure(Stage::Import, e))
}

pub async fn get_batch_detail(
    actor: &UserCtx,
    batch_id: &str,
    status: Option<LibraryImportItemStatus>,
    limit: u32,
    offset: u32,
) -> Result<LibraryImportBatchDetail, Failure> {
    get_batch_detail_in(&DB, actor, Some(batch_id), status, limit, offset).await
}

pub async fn get_batch_detail_in(
    db: &SqlitePool,
    actor: &UserCtx,
    batch_id: Option<&str>,
    status: Option<LibraryImportItemStatus>,
    limit: u32,
    offset: u32,
) -> Result<LibraryImportBatchDetail, Failure> {
    let batch = match batch_id {
        Some(id) => get_batch_in(db, id)
            .await
            .map_err(|e| database_failure(Stage::Import, e))?
            .filter(|b| actor.role.is_admin() || b.user_id == actor.user_id)
            .ok_or_else(batch_not_found)?,
        None => get_latest_batch_for_user_in(db, &actor.user_id)
            .await
            .map_err(|e| database_failure(Stage::Import, e))?
            .ok_or_else(batch_not_found)?,
    };

    let (items, total_matching_items) =
        list_items_for_batch_in(db, &batch.id, status, limit.clamp(1, 200), offset)
            .await
            .map_err(|e| database_failure(Stage::Import, e))?;

    Ok(LibraryImportBatchDetail {
        batch,
        items,
        total_matching_items,
    })
}

async fn load_owned_batch(
    db: &SqlitePool,
    actor: &UserCtx,
    batch_id: &str,
) -> Result<LibraryImportBatch, Failure> {
    get_batch_in(db, batch_id)
        .await
        .map_err(|e| database_failure(Stage::Import, e))?
        .filter(|b| actor.role.is_admin() || b.user_id == actor.user_id)
        .ok_or_else(batch_not_found)
}

pub async fn pause_batch(actor: &UserCtx, batch_id: &str) -> Result<LibraryImportBatch, Failure> {
    pause_batch_in(COORDINATOR.clone(), &DB, actor, batch_id).await
}

pub(crate) async fn pause_batch_in(
    coordinator: Arc<LibraryImportCoordinator>,
    db: &SqlitePool,
    actor: &UserCtx,
    batch_id: &str,
) -> Result<LibraryImportBatch, Failure> {
    let batch = load_owned_batch(db, actor, batch_id).await?;
    match batch.status {
        LibraryImportBatchStatus::Paused => Ok(batch),
        LibraryImportBatchStatus::Running | LibraryImportBatchStatus::Queued => {
            let transitioned = transition_batch_status_in(
                db,
                &batch.id,
                batch.status,
                LibraryImportBatchStatus::Paused,
                None,
            )
            .await
            .map_err(|e| database_failure(Stage::Import, e))?;
            if !transitioned {
                let current = load_owned_batch(db, actor, batch_id).await?;
                if current.status == LibraryImportBatchStatus::Paused {
                    return Ok(current);
                }
                return Err(wrong_batch_state(format!(
                    "Cannot pause library import batch in status {}",
                    current.status.as_str()
                )));
            }
            if let Some(ctrl) = coordinator.control_for(&batch.id) {
                ctrl.paused.store(true, Ordering::SeqCst);
            }
            let updated = get_batch_in(db, &batch.id)
                .await
                .map_err(|e| database_failure(Stage::Import, e))?
                .ok_or_else(batch_not_found)?;
            emit_batch_event(&updated, None).await;
            Ok(updated)
        }
        other => Err(wrong_batch_state(format!(
            "Cannot pause library import batch in status {}",
            other.as_str()
        ))),
    }
}

pub async fn resume_batch(actor: &UserCtx, batch_id: &str) -> Result<LibraryImportBatch, Failure> {
    resume_batch_in(
        COORDINATOR.clone(),
        &DB,
        IMPORT_QUEUE.clone(),
        Arc::new(ServerNavidrome),
        actor,
        batch_id,
    )
    .await
}

pub(crate) async fn resume_batch_in(
    coordinator: Arc<LibraryImportCoordinator>,
    db: &SqlitePool,
    queue: ImportQueue,
    navidrome: Arc<dyn NavidromeOf>,
    actor: &UserCtx,
    batch_id: &str,
) -> Result<LibraryImportBatch, Failure> {
    let batch = load_owned_batch(db, actor, batch_id).await?;
    if batch.mode != LibraryImportMode::TagAndOrganize
        && !is_source_in_place(&batch.source_path, &batch.target_path)
    {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "In-place library import modes require the source folder to be inside your library folder",
        ));
    }
    match batch.status {
        LibraryImportBatchStatus::Running => Ok(batch),
        LibraryImportBatchStatus::Paused => {
            // Fast path: if the worker for this exact batch is still finishing its last item
            // before exiting on pause, atomically transition Paused -> Running in DB and clear
            // its pause flag under the coordinator lock without spawning a second worker.
            if let Some(existing_ctrl) = coordinator.paused_control_for(&batch.id) {
                let transitioned = transition_batch_status_in(
                    db,
                    &batch.id,
                    LibraryImportBatchStatus::Paused,
                    LibraryImportBatchStatus::Running,
                    None,
                )
                .await
                .map_err(|e| database_failure(Stage::Import, e))?;
                if !transitioned {
                    let current = load_owned_batch(db, actor, batch_id).await?;
                    if current.status == LibraryImportBatchStatus::Running {
                        return Ok(current);
                    }
                    return Err(wrong_batch_state(format!(
                        "Cannot resume library import batch in status {}",
                        current.status.as_str()
                    )));
                }

                match coordinator.unpause_if_active(&batch.id, &existing_ctrl) {
                    UnpauseOutcome::Unpaused => {
                        let updated = get_batch_in(db, &batch.id)
                            .await
                            .map_err(|e| database_failure(Stage::Import, e))?
                            .ok_or_else(batch_not_found)?;
                        emit_batch_event(&updated, None).await;
                        return Ok(updated);
                    }
                    UnpauseOutcome::Cancelled => {
                        let _ = transition_batch_status_in(
                            db,
                            &batch.id,
                            LibraryImportBatchStatus::Running,
                            LibraryImportBatchStatus::Cancelled,
                            None,
                        )
                        .await;
                        return Err(wrong_batch_state(
                            "Cannot resume library import batch in status cancelled",
                        ));
                    }
                    UnpauseOutcome::WorkerExited => {
                        // The previous worker exited right while we ran the DB CAS.
                        // Reserve a fresh slot and spawn a replacement worker.
                        let control = match coordinator.reserve(&batch.user_id, &batch.id) {
                            Ok(ctrl) => ctrl,
                            Err(e) => {
                                let _ = transition_batch_status_in(
                                    db,
                                    &batch.id,
                                    LibraryImportBatchStatus::Running,
                                    LibraryImportBatchStatus::Paused,
                                    None,
                                )
                                .await;
                                return Err(e);
                            }
                        };
                        let resolving = coordinator.resolving_item_ids();
                        if let Err(e) =
                            reset_importing_items_for_batch_in(db, &batch.id, &resolving).await
                        {
                            coordinator.release_ctrl(&batch.id, &batch.user_id, &control);
                            let _ = transition_batch_status_in(
                                db,
                                &batch.id,
                                LibraryImportBatchStatus::Running,
                                LibraryImportBatchStatus::Paused,
                                None,
                            )
                            .await;
                            return Err(database_failure(Stage::Import, e));
                        }
                        let updated = get_batch_in(db, &batch.id)
                            .await
                            .map_err(|e| database_failure(Stage::Import, e))?
                            .ok_or_else(batch_not_found)?;
                        emit_batch_event(&updated, None).await;
                        spawn_worker(
                            coordinator,
                            control,
                            db.clone(),
                            queue,
                            navidrome,
                            updated.clone(),
                        );
                        return Ok(updated);
                    }
                }
            }

            if coordinator.has_active_for_user(&batch.user_id)
                || get_active_batch_for_user_in(db, &batch.user_id)
                    .await
                    .map_err(|e| database_failure(Stage::Import, e))?
                    .is_some()
            {
                return Err(already_running());
            }
            let control = coordinator.reserve(&batch.user_id, &batch.id)?;
            let transitioned = match transition_batch_status_in(
                db,
                &batch.id,
                LibraryImportBatchStatus::Paused,
                LibraryImportBatchStatus::Running,
                None,
            )
            .await
            {
                Ok(changed) => changed,
                Err(e) => {
                    coordinator.release_ctrl(&batch.id, &batch.user_id, &control);
                    return Err(database_failure(Stage::Import, e));
                }
            };
            if !transitioned {
                coordinator.release_ctrl(&batch.id, &batch.user_id, &control);
                let current = load_owned_batch(db, actor, batch_id).await?;
                if current.status == LibraryImportBatchStatus::Running {
                    return Ok(current);
                }
                return Err(wrong_batch_state(format!(
                    "Cannot resume library import batch in status {}",
                    current.status.as_str()
                )));
            }

            let resolving = coordinator.resolving_item_ids();
            if let Err(e) = reset_importing_items_for_batch_in(db, &batch.id, &resolving).await {
                coordinator.release_ctrl(&batch.id, &batch.user_id, &control);
                let _ = transition_batch_status_in(
                    db,
                    &batch.id,
                    LibraryImportBatchStatus::Running,
                    LibraryImportBatchStatus::Paused,
                    None,
                )
                .await;
                return Err(database_failure(Stage::Import, e));
            }

            let updated = match get_batch_in(db, &batch.id).await {
                Ok(Some(b)) => b,
                Ok(None) => {
                    coordinator.release_ctrl(&batch.id, &batch.user_id, &control);
                    return Err(batch_not_found());
                }
                Err(e) => {
                    coordinator.release_ctrl(&batch.id, &batch.user_id, &control);
                    return Err(database_failure(Stage::Import, e));
                }
            };
            emit_batch_event(&updated, None).await;
            spawn_worker(
                coordinator,
                control,
                db.clone(),
                queue,
                navidrome,
                updated.clone(),
            );
            Ok(updated)
        }
        other => Err(wrong_batch_state(format!(
            "Cannot resume library import batch in status {}",
            other.as_str()
        ))),
    }
}

pub async fn cancel_batch(actor: &UserCtx, batch_id: &str) -> Result<LibraryImportBatch, Failure> {
    cancel_batch_in(COORDINATOR.clone(), &DB, actor, batch_id).await
}

pub(crate) async fn cancel_batch_in(
    coordinator: Arc<LibraryImportCoordinator>,
    db: &SqlitePool,
    actor: &UserCtx,
    batch_id: &str,
) -> Result<LibraryImportBatch, Failure> {
    let batch = load_owned_batch(db, actor, batch_id).await?;
    match batch.status {
        LibraryImportBatchStatus::Cancelled => Ok(batch),
        LibraryImportBatchStatus::Running
        | LibraryImportBatchStatus::Queued
        | LibraryImportBatchStatus::Paused => {
            if let Some(ctrl) = coordinator.control_for(&batch.id) {
                ctrl.cancelled.store(true, Ordering::SeqCst);
            }
            match cancel_batch_cas_in(db, &batch.id)
                .await
                .map_err(|e| database_failure(Stage::Import, e))?
            {
                Some(updated) => {
                    emit_batch_event(&updated, None).await;
                    Ok(updated)
                }
                None => {
                    let current = load_owned_batch(db, actor, batch_id).await?;
                    if current.status == LibraryImportBatchStatus::Cancelled {
                        return Ok(current);
                    }
                    Err(wrong_batch_state(format!(
                        "Cannot cancel library import batch in status {}",
                        current.status.as_str()
                    )))
                }
            }
        }
        other => Err(wrong_batch_state(format!(
            "Cannot cancel library import batch in status {}",
            other.as_str()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Role;
    use crate::db::test_db;
    use crate::import_queue::test_support::{imported, RecordingDeps, StubImporter};
    use crate::test_navidrome::NavidromeFor;
    use soulbeet::ImportedItem;
    use std::time::Duration;

    fn alice_ctx() -> UserCtx {
        UserCtx {
            user_id: "alice".into(),
            username: "alice".into(),
            role: Role::User,
        }
    }

    async fn setup_db_and_folder(root: &Path) -> (SqlitePool, PathBuf, PathBuf) {
        let music_root = root.join("music");
        let alice_lib = music_root.join("alice");
        let external = music_root.join("incoming");
        std::fs::create_dir_all(&alice_lib).unwrap();
        std::fs::create_dir_all(&external).unwrap();

        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'x', 'user')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folder_roots (path) VALUES (?)")
            .bind(music_root.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)")
            .bind(alice_lib.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        (db, alice_lib, external)
    }

    fn test_navidrome() -> Arc<dyn NavidromeOf> {
        Arc::new(NavidromeFor(Err(|| {
            crate::services::NavidromeLookupError::NotLinked
        })))
    }

    #[test]
    fn what_is_left_of_an_album_is_told_from_an_album_without_a_match() {
        use crate::import_queue::test_support::no_match;
        let mark = |result: &ImportResult, left| {
            let (status, mark, ..) = classify_import_result(result, true, None, left);
            assert_eq!(status, LibraryImportItemStatus::NeedsDecision);
            mark
        };
        assert_eq!(mark(&imported(), 2).as_deref(), Some("partly_imported"));
        assert_eq!(mark(&no_match(1), 3).as_deref(), Some("no_match"));
    }

    #[tokio::test]
    async fn never_deletes_source_files_on_duplicate_skip_failure_or_cancel_and_uses_correct_placement() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, _alice_lib, external) = setup_db_and_folder(&root).await;

        let f1 = external.join("a_dup.flac");
        let f2 = external.join("b_fail.flac");
        std::fs::write(&f1, b"dup-bytes").unwrap();
        std::fs::write(&f2, b"fail-bytes").unwrap();

        let stub = Arc::new(StubImporter::new());
        stub.script(ImportResult {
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
        stub.script(ImportResult::failed(FailKind::Beets, "corrupt file".into()));
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let batch = start_batch_in(
            coord.clone(),
            &db,
            queue.clone(),
            test_navidrome(),
            &alice_ctx(),
            Some(external.to_str().unwrap()),
            LibraryImportMode::TagAndOrganize,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let b = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
                if b.status == LibraryImportBatchStatus::Completed {
                    assert_eq!(b.skipped_units, 1);
                    assert_eq!(b.failed_units, 1);
                    assert_eq!(b.completed_units, 2);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("batch did not finish");

        // External TagAndOrganize MUST use CopyOnly and NEVER delete source files.
        assert_eq!(
            stub.placements(),
            vec![ImportPlacement::CopyOnly, ImportPlacement::CopyOnly]
        );
        assert!(f1.exists());
        assert!(f2.exists());
    }

    #[tokio::test]
    async fn a_move_commits_its_annotations_before_the_next_item_or_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (db, lib, _) = setup_db_and_folder(&dir.path().canonicalize().unwrap()).await;
        let source = lib.join("incoming");
        std::fs::create_dir(&source).unwrap();
        let items: Vec<_> = ["01.flac", "02.flac"]
            .into_iter()
            .enumerate()
            .map(|(seq, name)| {
                let path = source.join(name);
                std::fs::write(&path, b"one").unwrap();
                NewLibraryImportItem {
                    id: name.into(),
                    seq: seq as u64,
                    source_path: path.to_string_lossy().into_owned(),
                    display_name: name.into(),
                    is_album_dir: false,
                    audio_files: vec![path],
                }
            })
            .collect();
        let batch = create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "interrupted".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: lib.to_string_lossy().into_owned(),
                source_path: source.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagAndOrganize,
                status: LibraryImportBatchStatus::Running,
                total_units: 2,
                total_files: 2,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &items,
        )
        .await
        .unwrap();
        let navi = navidrome_with_starred_track(&lib, "incoming/01.flac");
        let client = Arc::new(NavidromeFor(Ok(navi.client())));
        let stub = Arc::new(StubImporter::new().moving_files().held());
        let mut result = imported();
        result.imported_source_paths = vec![source.join("01.flac")];
        if let ImportOutcome::Imported { items, .. } = &mut result.outcome {
            items[0].path = "01.flac".into();
        }
        stub.script(result);
        stub.release(1);
        let worker = tokio::spawn(run_batch_worker(
            Arc::default(),
            db.clone(),
            ImportQueue::new(RecordingDeps::new(stub.clone())),
            client.clone(),
            batch.clone(),
            Arc::default(),
        ));
        tokio::time::timeout(Duration::from_secs(8), async {
            while stub.calls() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("second import never started");
        worker.abort();
        assert!(worker.await.unwrap_err().is_cancelled());
        assert!(!navi.asked().iter().any(|url| url == "/rest/startScan"));
        assert!(!source.join("01.flac").exists());
        assert_eq!(recover_interrupted_in(&db).await.unwrap(), (1, 1));
        let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items[0].status, LibraryImportItemStatus::Imported);
        assert_eq!(items[1].status, LibraryImportItemStatus::Pending);
        // The resumed batch will only snapshot 02. The retry worker has to
        // recover everything about 01 from the committed database rows.
        navi.answer(
            "/rest/getScanStatus",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":1,"lastScan":"2026-11-14T21:05:00Z"}}}"#],
        );
        let song = serde_json::json!({
            "id":"new", "title":"a", "artist":"Zzqx Artist", "album":"Qzz Album", "albumArtist":"Zzqx Artist",
            "path":"01.flac", "size":3, "libraryId":2, "libraryPath":lib,
            "missing":false, "updatedAt":"2026-11-14T21:05:00Z"
        });
        navi.answer("/api/song", &[&serde_json::json!([song]).to_string()]);
        for _ in 0..2 {
            annotations::retry(&db, client.as_ref(), None)
                .await
                .unwrap();
        }
        assert_eq!(navi.posted("/rest/setRating").len(), 1);
        assert_eq!(navi.posted("/rest/star").len(), 1);
    }

    #[tokio::test]
    async fn annotation_write_failure_rolls_back_the_item_and_its_counters() {
        let dir = tempfile::tempdir().unwrap();
        let (db, lib, _) = setup_db_and_folder(&dir.path().canonicalize().unwrap()).await;
        let track = lib.join("01.flac");
        std::fs::write(&track, b"one").unwrap();
        let navi = navidrome_with_starred_track(&lib, "01.flac");
        let stub = Arc::new(StubImporter::new());
        let mut result = imported();
        result.imported_source_paths = vec![track.clone()];
        if let ImportOutcome::Imported { items, .. } = &mut result.outcome {
            items[0].path = track;
        }
        stub.script(result);
        sqlx::query(
            "CREATE TRIGGER reject_restore BEFORE INSERT ON library_import_annotation_restores
             BEGIN SELECT RAISE(ABORT, 'annotation write failed'); END",
        )
        .execute(&db)
        .await
        .unwrap();
        let coord = Arc::new(LibraryImportCoordinator::default());
        let batch = start_batch_in(
            coord.clone(),
            &db,
            ImportQueue::new(RecordingDeps::new(stub)),
            Arc::new(NavidromeFor(Ok(navi.client()))),
            &alice_ctx(),
            None,
            LibraryImportMode::TagAndOrganize,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            while coord.has_active_for_user("alice") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("worker did not stop after the failed transaction");
        let saved = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
        assert_eq!(saved.status, LibraryImportBatchStatus::Failed);
        assert!(saved.error.unwrap().contains("annotation write failed"));
        assert_eq!((saved.completed_units, saved.imported_units), (0, 0));
        let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items[0].status, LibraryImportItemStatus::Importing);
    }

    #[tokio::test]
    async fn startup_recovery_pauses_running_batches_and_resets_importing_items_and_resumes_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let track = alice_lib.join("song.flac");
        std::fs::write(&track, b"audio").unwrap();

        // Simulate a batch left mid-flight by a crashed server process
        let batch_id = "b-interrupted";
        let item_id = "i-interrupted";
        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: batch_id.into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagInPlace,
                status: LibraryImportBatchStatus::Running,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: item_id.into(),
                seq: 0,
                source_path: track.to_string_lossy().into_owned(),
                display_name: "song.flac".into(),
                is_album_dir: false,
                audio_files: vec![track.to_path_buf()],
            }],
        )
        .await
        .unwrap();
        mark_items_importing_in(&db, &[item_id.into()])
            .await
            .unwrap();

        let coord = Arc::new(LibraryImportCoordinator::default());
        coord.recover_on_startup(&db).await;

        let recovered_batch = get_batch_in(&db, batch_id).await.unwrap().unwrap();
        assert_eq!(recovered_batch.status, LibraryImportBatchStatus::Paused);
        let (items, _) = list_items_for_batch_in(&db, batch_id, None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items[0].status, LibraryImportItemStatus::Pending);

        // Resuming the recovered batch completes it cleanly using InPlaceNoMove
        let stub = Arc::new(StubImporter::new());
        stub.script(imported());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));

        let resumed = resume_batch_in(
            coord,
            &db,
            queue,
            test_navidrome(),
            &alice_ctx(),
            batch_id,
        )
        .await
        .unwrap();
        assert_eq!(resumed.status, LibraryImportBatchStatus::Running);

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let b = get_batch_in(&db, batch_id).await.unwrap().unwrap();
                if b.status == LibraryImportBatchStatus::Completed {
                    assert_eq!(b.imported_units, 1);
                    assert_eq!(b.completed_units, 1);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("resumed batch did not complete");

        assert_eq!(stub.placements(), vec![ImportPlacement::InPlaceNoMove]);
        assert!(track.exists());
    }

    #[test]
    fn unit_matches_imported_path_requires_exact_parent_for_album_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let parent = root.join("Artist");
        let child_album = parent.join("Album1");
        std::fs::create_dir_all(&child_album).unwrap();
        let track = child_album.join("01.flac");
        std::fs::write(&track, b"a").unwrap();

        let make_unit = |p: &Path, is_album_dir: bool| LibraryImportItem {
            id: "i".into(),
            batch_id: "b".into(),
            seq: 0,
            source_path: p.to_string_lossy().into_owned(),
            display_name: "u".into(),
            is_album_dir,
            file_count: 1,
            status: LibraryImportItemStatus::Importing,
            skip_kind: None,
            failure: None,
            choices: None,
            updated_at: String::new(),
        };

        // Nested child track must NOT cross-match parent directory unit.
        assert!(!unit_matches_imported_path(&make_unit(&parent, true), &track));
        assert!(unit_matches_imported_path(&make_unit(&child_album, true), &track));
        assert!(unit_matches_imported_path(&make_unit(&track, false), &track));
        assert!(!unit_matches_imported_path(&make_unit(&child_album, false), &track));
    }

    #[tokio::test]
    async fn register_chunk_falls_back_one_by_one_on_duplicate_or_unmatched_items() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let f1 = alice_lib.join("a_dup.flac");
        let f2 = alice_lib.join("b_ok.mp3");
        std::fs::write(&f1, b"a").unwrap();
        std::fs::write(&f2, b"b").unwrap();

        let stub = Arc::new(StubImporter::new());
        // 1) Whole 2-item chunk returns AlreadyInLibrary -> MUST fall back 1-by-1!
        stub.script(ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { existing: vec![] }),
            output_tail: String::new(),
            tasks: soulbeet::TaskCount {
                imported: 0,
                total: 2,
            },
            choices: None,
            user_action: None,
            removals: vec![],
            files: vec![],
            imported_source_paths: vec![],
            skipped_source_paths: vec![],
        });
        // 2) Single fallback for f1 -> AlreadyInLibrary
        stub.script(ImportResult {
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
        // 3) Single fallback for f2 -> Imported (default StubImporter returns matching path)

        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());
        let batch = start_batch_in(
            coord,
            &db,
            queue,
            test_navidrome(),
            &alice_ctx(),
            None,
            LibraryImportMode::RegisterAsIs,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let b = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
                if b.status == LibraryImportBatchStatus::Completed {
                    assert_eq!(b.skipped_units, 1);
                    assert_eq!(b.imported_units, 1);
                    assert_eq!(b.completed_units, 2);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("register chunk fallback batch did not complete");

        // 1 chunk call + 2 individual fallback calls = 3 register calls.
        assert_eq!(stub.register_batches().len(), 3);
        assert_eq!(std::fs::read(&f2).unwrap(), b"b");
        let original = crate::core::delete_guard::PreviewedFile {
            song_id: "personal-file".into(),
            path: f2.clone(),
            file: crate::core::delete_guard::unlink::FileId::of(&std::fs::metadata(&f2).unwrap()),
        };
        assert!(crate::core::archival::imported_as_is_in(&db, "alice", &original)
            .await
            .unwrap());
        assert!(crate::core::archival::list_for_user_in(&db, &alice_ctx())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn register_chunk_fallback_honors_pause_and_resets_remaining_items_to_pending() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let f1 = alice_lib.join("01.flac");
        let f2 = alice_lib.join("02.flac");
        let f3 = alice_lib.join("03.flac");
        for f in [&f1, &f2, &f3] {
            std::fs::write(f, b"a").unwrap();
        }

        let batch = create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-pause-chunk".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::RegisterAsIs,
                status: LibraryImportBatchStatus::Running,
                total_units: 3,
                total_files: 3,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[
                NewLibraryImportItem {
                    id: "i1".into(),
                    seq: 0,
                    source_path: f1.to_string_lossy().into_owned(),
                    display_name: "01.flac".into(),
                    is_album_dir: false,
                    audio_files: vec![f1.to_path_buf()],
                },
                NewLibraryImportItem {
                    id: "i2".into(),
                    seq: 1,
                    source_path: f2.to_string_lossy().into_owned(),
                    display_name: "02.flac".into(),
                    is_album_dir: false,
                    audio_files: vec![f2.to_path_buf()],
                },
                NewLibraryImportItem {
                    id: "i3".into(),
                    seq: 2,
                    source_path: f3.to_string_lossy().into_owned(),
                    display_name: "03.flac".into(),
                    is_album_dir: false,
                    audio_files: vec![f3.to_path_buf()],
                },
            ],
        )
        .await
        .unwrap();
        let ids = ["i1".into(), "i2".into(), "i3".into()];
        assert!(
            !mark_items_importing_in(&db, &["i1".into(), "missing".into()])
                .await
                .unwrap()
        );
        assert!(mark_items_importing_in(&db, &ids).await.unwrap());
        assert!(!mark_items_importing_in(&db, &ids).await.unwrap());

        let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        let stub = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let control = BatchControl::default();
        control.paused.store(true, Ordering::SeqCst);

        // Chunk result fails -> fallback loop sees paused == true immediately and resets all 3 to pending.
        process_register_chunk(
            &db,
            &queue,
            &batch,
            &alice_lib,
            &items,
            ImportResult::failed(FailKind::Beets, "chunk error".into()),
            &control,
        )
        .await;

        assert_eq!(stub.register_batches().len(), 0);
        let (after, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        assert!(after
            .iter()
            .all(|it| it.status == LibraryImportItemStatus::Pending));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runner_refuses_album_dir_containing_symlink_without_invoking_beets() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let outside = root.join("secret.flac");
        std::fs::write(&outside, b"secret").unwrap();
        let album = alice_lib.join("Artist/BadAlbum");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("01.flac"), b"ok").unwrap();
        std::fs::write(album.join("02.flac"), b"ok").unwrap();
        std::os::unix::fs::symlink(&outside, album.join("03.flac")).unwrap();

        let stub = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());
        let batch = start_batch_in(
            coord,
            &db,
            queue,
            test_navidrome(),
            &alice_ctx(),
            None,
            LibraryImportMode::TagInPlace,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let b = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
                if b.status == LibraryImportBatchStatus::Completed {
                    assert_eq!(b.failed_units, 1);
                    assert_eq!(b.imported_units, 0);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("symlink refusal batch did not finish");

        // Beets was NEVER invoked for the symlink-tainted album directory.
        assert_eq!(stub.calls(), 0);
        let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items[0].status, LibraryImportItemStatus::Failed);
        assert_eq!(
            items[0].failure.as_ref().map(|f| f.code),
            Some(FailureCode::InvalidInput)
        );
    }

    fn navidrome_with_starred_track(
        library: &Path,
        relative: &str,
    ) -> crate::test_navidrome::NavidromeStub {
        let navi = crate::test_navidrome::NavidromeStub::start();
        navi.answer(
            "/rest/getUser",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","user":{"username":"alice","adminRole":true}}}"#],
        );
        navi.answer(
            "/rest/getScanStatus",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":1,"lastScan":"2026-11-14T21:00:00Z"}}}"#],
        );
        navi.answer(
            "/rest/startScan",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":true,"count":1}}}"#],
        );
        let songs = serde_json::json!([{
            "id": "starred-a", "title": "A", "artist": "Artist",
            "album": "Album", "albumArtist": "Artist", "path": relative,
            "size": std::fs::metadata(library.join(relative)).unwrap().len(),
            "libraryId": 2, "libraryPath": library, "missing": false,
            "updatedAt": "2026-11-14T21:00:00Z", "rating": 5, "starred": true
        }])
        .to_string();
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&songs]);
        navi.answer("/api/playlist", &["[]"]);
        navi
    }

    #[tokio::test]
    async fn annotation_retries_require_a_fresh_scan_the_same_file_and_an_unedited_song() {
        for case in ["timeout", "no-admin", "newer", "replaced", "wrong-song"] {
            let dir = tempfile::tempdir().unwrap();
            let (db, lib, _) = setup_db_and_folder(&dir.path().canonicalize().unwrap()).await;
            let file = lib.join("track.flac");
            std::fs::write(&file, b"one").unwrap();
            let navi = navidrome_with_starred_track(&lib, "track.flac");
            if case == "timeout" {
                navi.answer(
                    "/api/playlist",
                    &[r#"[{"id":"pl","name":"Favorites","ownerName":"alice"}]"#],
                );
                let initial = r#"{"id":"pl","name":"Favorites","ownerName":"alice","songCount":1}"#;
                let added = r#"{"id":"pl","name":"Favorites","ownerName":"alice","songCount":2}"#;
                navi.answer("/api/playlist/pl", &[initial, initial, added]);
                let old = serde_json::json!({
                    "id":"1","mediaFileId":"starred-a","title":"A","artist":"Artist",
                    "album":"Album","albumArtist":"Artist","path":"track.flac",
                    "size":3,"libraryId":2,"libraryPath":lib,"missing":false,
                    "updatedAt":"2026-11-14T21:00:00Z"
                });
                let mut new = old.clone();
                new["id"] = "2".into();
                new["mediaFileId"] = "new".into();
                let before = serde_json::json!([old]).to_string();
                let after = serde_json::json!([old, new]).to_string();
                new["id"] = "1".into();
                let final_rows = serde_json::json!([new]).to_string();
                // The append succeeds. Its read-back fails, then returns
                // stale rows before finally showing the new song.
                navi.answer_with_status(
                    "/api/playlist/pl/tracks",
                    &[
                        (200, &before),
                        (200, &before),
                        (500, "failed"),
                        (200, &before),
                        (200, &after),
                        (200, &final_rows),
                    ],
                );
                navi.answer_when(
                    "/api/playlist/pl/tracks",
                    "id=1",
                    200,
                    crate::test_navidrome::OK,
                );
            } else {
                navi.answer(
                    "/rest/getUser",
                    &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","user":{"username":"alice","adminRole":false}}}"#],
                );
            }
            let client = NavidromeFor(Ok(navi.client()));
            let user = UserId::new("alice");
            let files = std::slice::from_ref(&file);
            let mut snapshot =
                snapshot_navidrome_annotations(&db, &client, &user, &lib, files, None).await;
            let mut result = imported();
            result.imported_source_paths = files.to_vec();
            let ImportOutcome::Imported { items, .. } = &mut result.outcome else {
                unreachable!()
            };
            items[0].path = file.clone();
            let pending = match_annotations_to_imported(files, &lib, &result, &mut snapshot);
            assert_eq!(pending.len(), 1);
            annotations::save(&db, &user, &pending).await.unwrap();
            assert_eq!(
                restore_navidrome_annotations(
                    &db,
                    &client,
                    &user,
                    &lib,
                    None,
                    &pending,
                    Duration::ZERO
                )
                .await,
                0
            );
            drop(pending);
            assert_eq!(
                navi.asked().iter().any(|url| url == "/rest/startScan"),
                case == "timeout"
            );

            let mut song = serde_json::json!({
                "id":"new", "title":"a", "artist":"Zzqx Artist", "album":"Qzz Album", "albumArtist":"Zzqx Artist",
                "path":"track.flac", "size":3, "libraryId":2, "libraryPath":lib,
                "missing":false, "updatedAt":"2026-11-14T21:05:00Z"
            });
            match case {
                "wrong-song" => song["title"] = "Another song".into(),
                "newer" => {
                    song["rating"] = 3.into();
                    song["starredAt"] = "2026-11-14T21:06:00Z".into();
                }
                "replaced" => {
                    let replacement = lib.join("other");
                    std::fs::write(&replacement, b"two").unwrap();
                    std::fs::rename(replacement, &file).unwrap();
                }
                _ => {}
            }
            navi.answer("/api/song", &[&serde_json::json!([song]).to_string()]);
            navi.answer_with_status(
                "/rest/star",
                &[(500, "failed"), (200, crate::test_navidrome::OK)],
            );
            annotations::retry(&db, &client, None).await.unwrap();
            assert!(navi.posted("/rest/setRating").is_empty());
            navi.answer(
                "/rest/getScanStatus",
                &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":1,"lastScan":"2026-11-14T21:05:00Z"}}}"#],
            );
            if case == "no-admin" {
                let offline = lib.join("offline");
                std::fs::rename(&file, &offline).unwrap();
                annotations::retry(&db, &client, None).await.unwrap();
                std::fs::rename(offline, &file).unwrap();
            }
            // The first star request fails. Neither that retry nor a later
            // poll may repeat a successfully applied rating.
            for _ in 0..3 {
                annotations::retry(&db, &client, None).await.unwrap();
            }
            let eligible = matches!(case, "timeout" | "no-admin");
            assert_eq!(
                navi.posted("/rest/setRating").len(),
                usize::from(eligible),
                "{case}"
            );
            assert_eq!(
                navi.posted("/rest/star").len(),
                if eligible { 2 } else { 0 },
                "{case}"
            );
            let rows: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM library_import_annotation_restores")
                    .fetch_one(&db)
                    .await
                    .unwrap();
            assert_eq!(rows, i64::from(case == "wrong-song"), "{case}");
            if case == "timeout" {
                assert_eq!(navi.posted("/rest/updatePlaylist").len(), 1);
                assert!(navi
                    .asked_with_queries()
                    .iter()
                    .any(|url| url == "/api/playlist/pl/tracks?id=1"));
            }
            if case == "wrong-song" {
                // One snapshot and one failed match, then wait for a new scan.
                assert_eq!(
                    navi.asked()
                        .iter()
                        .filter(|url| *url == "/api/song")
                        .count(),
                    2
                );
            }
        }
    }

    #[tokio::test]
    async fn cancelling_while_pause_waits_for_scan_prevents_a_second_move() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, lib, _) = setup_db_and_folder(&root).await;
        let first = lib.join("01.flac");
        std::fs::write(&first, b"one").unwrap();
        std::fs::write(lib.join("02.flac"), b"two").unwrap();
        let stub = Arc::new(StubImporter::new().held());
        let mut result = imported();
        result.imported_source_paths = vec![first.clone()];
        if let ImportOutcome::Imported { items, .. } = &mut result.outcome {
            items[0].path = first.clone();
        }
        stub.script(result);
        let navi = navidrome_with_starred_track(&lib, "01.flac");
        let navidrome = Arc::new(NavidromeFor(Ok(navi.client())));
        let coord = Arc::new(LibraryImportCoordinator::default());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let batch = start_batch_in(
            coord.clone(),
            &db,
            queue,
            navidrome,
            &alice_ctx(),
            None,
            LibraryImportMode::TagAndOrganize,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(batch.total_units, 2);
        tokio::time::timeout(Duration::from_secs(8), async {
            while stub.active() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            pause_batch_in(coord.clone(), &db, &alice_ctx(), &batch.id).await.unwrap();
            stub.release(2);
            // Keep the scan on its baseline timestamp until the cancellation is durable.
            while !navi.asked().iter().any(|path| path == "/rest/startScan") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(coord.has_active_for_user("alice"));
            cancel_batch_in(coord.clone(), &db, &alice_ctx(), &batch.id).await.unwrap();
            navi.answer(
                "/rest/getScanStatus",
                &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":1,"lastScan":"2026-11-14T21:05:00Z"}}}"#],
            );
            while coord.has_active_for_user("alice") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("worker did not finish its pending scan");
        assert_eq!(stub.seen(), vec![(vec![first], lib)]);
        let saved = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
        assert_eq!(saved.status, LibraryImportBatchStatus::Cancelled);
        let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items[1].status, LibraryImportItemStatus::Pending);
        assert!(!mark_items_importing_in(&db, &[items[1].id.clone()])
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn songs_nobody_could_look_up_have_two_more_turns_before_a_person_is_asked() {
        use crate::core::jobs::test_support::lookup_refused;
        let short = Duration::from_millis(5);
        // The answers of the service, how often it was asked, and how the song and its batch end.
        let cases = [
            (1, 2, LibraryImportItemStatus::Imported, None),
            (
                3,
                3,
                LibraryImportItemStatus::Failed,
                Some(FailureCode::ImportLookupFailed),
            ),
        ];
        for (refusals, asked, status, code) in cases {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let (db, lib, _) = setup_db_and_folder(&root).await;
            std::fs::write(lib.join("song.flac"), b"audio").unwrap();
            let stub = Arc::new(StubImporter::new());
            for _ in 0..refusals {
                stub.script(lookup_refused());
            }
            stub.script(imported());
            let coord = Arc::new(LibraryImportCoordinator {
                lookup_waits: vec![short, short],
                ..Default::default()
            });
            let batch = start_batch_in(
                coord.clone(),
                &db,
                ImportQueue::new(RecordingDeps::new(stub.clone())),
                test_navidrome(),
                &alice_ctx(),
                None,
                LibraryImportMode::TagInPlace,
                LibraryImportOrigin::Ui,
            )
            .await
            .unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while coord.has_active_for_user("alice") {
                    tokio::time::sleep(short).await;
                }
            })
            .await
            .unwrap();
            let (items, _) = (list_items_for_batch_in(&db, &batch.id, None, 10, 0).await).unwrap();
            assert_eq!(stub.calls(), asked);
            assert_eq!(items[0].status, status);
            assert_eq!(items[0].failure.as_ref().map(|f| f.code), code);
            let batch = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
            assert_eq!(batch.status, LibraryImportBatchStatus::Completed);
            assert_eq!(batch.completed_units, 1);
        }
    }

    #[tokio::test]
    async fn a_batch_that_waits_for_a_lookup_can_be_cancelled_at_once() {
        use crate::core::jobs::test_support::lookup_refused;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (db, lib, _) = setup_db_and_folder(&root).await;
        std::fs::write(lib.join("song.flac"), b"audio").unwrap();
        let stub = Arc::new(StubImporter::new());
        stub.script(lookup_refused());
        let coord = Arc::new(LibraryImportCoordinator::default());
        let batch = start_batch_in(
            coord.clone(),
            &db,
            ImportQueue::new(RecordingDeps::new(stub.clone())),
            test_navidrome(),
            &alice_ctx(),
            None,
            LibraryImportMode::TagInPlace,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (items, _) =
                    (list_items_for_batch_in(&db, &batch.id, None, 10, 0).await).unwrap();
                if stub.calls() == 1 && items[0].status == LibraryImportItemStatus::Pending {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let control = coord.control_for(&batch.id).unwrap();
            control.cancelled.store(true, Ordering::SeqCst);
            while coord.has_active_for_user("alice") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("nobody waits for the lookup any more");
        let batch = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
        assert_eq!(batch.status, LibraryImportBatchStatus::Cancelled);
        assert_eq!(stub.calls(), 1);
    }

    #[tokio::test]
    async fn unmatched_shared_tracks_remain_retryable_in_every_mutating_mode() {
        use crate::core::library_import::resolve::resolve_item_in;
        use crate::import_queue::test_support::no_match;
        use shared::download::ImportChoice;
        use shared::library_import::LibraryImportResolveAction;
        use std::os::unix::fs::MetadataExt;

        for mode in [
            LibraryImportMode::TagInPlace,
            LibraryImportMode::EnrichInPlace,
            LibraryImportMode::TagAndOrganize,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let (db, lib, _) = setup_db_and_folder(&root).await;
            let song = lib.join("shared.flac");
            let peer = root.join("peer.flac");
            std::fs::write(&song, b"shared audio").unwrap();
            std::fs::hard_link(&song, &peer).unwrap();
            let stub = Arc::new(StubImporter::new());
            stub.script(no_match(0));
            stub.script(imported());
            let queue = ImportQueue::new(RecordingDeps::new(stub));
            let coord = Arc::new(LibraryImportCoordinator::default());
            let batch = start_batch_in(
                coord.clone(),
                &db,
                queue.clone(),
                test_navidrome(),
                &alice_ctx(),
                None,
                mode,
                LibraryImportOrigin::Ui,
            )
            .await
            .unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while coord.has_active_for_user("alice") {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
                .await
                .unwrap();
            assert_eq!(items[0].status, LibraryImportItemStatus::NeedsDecision);
            assert_eq!(
                song.metadata().unwrap().ino(),
                peer.metadata().unwrap().ino()
            );
            let detail = resolve_item_in(
                coord,
                &db,
                &queue,
                test_navidrome(),
                &alice_ctx(),
                &items[0].id,
                LibraryImportResolveAction::Choose(ImportChoice::AsIs),
            )
            .await
            .unwrap();
            assert_eq!(detail.items[0].status, LibraryImportItemStatus::Imported);
            assert_ne!(
                song.metadata().unwrap().ino(),
                peer.metadata().unwrap().ino()
            );
            assert_eq!(std::fs::read(&peer).unwrap(), b"shared audio");
            assert_eq!(lib.read_dir().unwrap().count(), 1);
        }
    }

    #[tokio::test]
    async fn skipped_starred_track_is_the_only_retry_and_never_annotates_its_sibling() {
        use crate::core::library_import::resolve::resolve_item_in;
        use crate::import_queue::test_support::{candidate, track_choices};
        use shared::download::ImportChoice;
        use shared::library_import::LibraryImportResolveAction;
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, lib, _) = setup_db_and_folder(&root).await;
        let album = lib.join("Album");
        std::fs::create_dir(&album).unwrap();
        let a = album.join("01.flac");
        let b = album.join("02.flac");
        std::fs::write(&a, b"A").unwrap();
        std::fs::write(&b, b"B").unwrap();
        let shared_a = root.join("shared-a.flac");
        let shared_b = root.join("shared-b.flac");
        std::fs::hard_link(&a, &shared_a).unwrap();
        std::fs::hard_link(&b, &shared_b).unwrap();
        let navi = navidrome_with_starred_track(&lib, "Album/01.flac");
        let navidrome = Arc::new(NavidromeFor(Ok(navi.client())));
        let stub = Arc::new(StubImporter::new());
        let mut result = imported();
        result.tasks.total = 2;
        result.imported_source_paths = vec![b.clone()];
        result.skipped_source_paths = vec![a.clone()];
        let choices = track_choices(vec![candidate("MusicBrainz", "recording-a")]);
        result.choices = Some(choices.clone());
        let ImportOutcome::Imported { items, .. } = &mut result.outcome else {
            unreachable!()
        };
        items[0].path = b.clone();
        items[0].recording_mbid = Some("recording-b".into());
        items[0].title = "B".into();
        let mut snapshot = HashMap::from([(
            a.clone(),
            SavedAnnotation {
                account: annotations::account(&navi.client()),
                baseline: None,
                old_song_id: "starred-a".into(),
                rating: 5,
                starred: true,
                static_playlists: vec![("favorites".into(), 1)],
            },
        )]);
        let files = vec![a.clone(), b.clone()];
        let pending = match_annotations_to_imported(&files, &lib, &result, &mut snapshot);
        assert!(pending.is_empty());
        assert!(snapshot.contains_key(&a));
        let mut ambiguous = result.clone();
        ambiguous.imported_source_paths.clear();
        ambiguous.skipped_source_paths.clear();
        assert!(match_annotations_to_imported(&files, &lib, &ambiguous, &mut snapshot).is_empty());
        assert_eq!(remaining_files(&ambiguous, &files, &files), files);
        stub.script(result);
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());
        let batch = start_batch_in(
            coord.clone(),
            &db,
            queue.clone(),
            navidrome,
            &alice_ctx(),
            None,
            LibraryImportMode::TagAndOrganize,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while coord.has_active_for_user("alice") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        let retry = &items[0];
        assert_eq!(retry.status, LibraryImportItemStatus::NeedsDecision);
        assert_eq!(retry.file_count, 1);
        assert!(!retry.is_album_dir);
        assert_eq!(Path::new(&retry.source_path), a);
        assert_eq!(retry.choices.as_ref(), Some(&choices));
        assert_eq!(
            a.metadata().unwrap().ino(),
            shared_a.metadata().unwrap().ino()
        );
        assert_ne!(
            b.metadata().unwrap().ino(),
            shared_b.metadata().unwrap().ino()
        );
        assert!(navi.posted("/rest/setRating").is_empty());
        assert!(navi.posted("/rest/star").is_empty());
        assert!(navi.posted("/rest/updatePlaylist").is_empty());
        resolve_item_in(
            coord,
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &retry.id,
            LibraryImportResolveAction::Choose(ImportChoice::AsIs),
        )
        .await
        .unwrap();
        assert_eq!(stub.seen()[0].0, files);
        assert_eq!(stub.seen()[1].0, vec![a]);
    }

    #[tokio::test]
    async fn quick_pause_resume_succeeds_without_already_running_and_cancel_prevents_resurrection() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        std::fs::write(alice_lib.join("01.flac"), b"a").unwrap();
        std::fs::write(alice_lib.join("02.flac"), b"b").unwrap();

        let stub = Arc::new(StubImporter::new().held());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let batch = start_batch_in(
            coord.clone(),
            &db,
            queue.clone(),
            test_navidrome(),
            &alice_ctx(),
            None,
            LibraryImportMode::TagInPlace,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();

        // Wait until worker is actively inside beets for item 1.
        tokio::time::timeout(Duration::from_secs(5), async {
            while stub.active() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("worker did not enter importer");

        // Pause while item 1 is still running, then immediately resume BEFORE item 1 finishes.
        let paused = pause_batch_in(coord.clone(), &db, &alice_ctx(), &batch.id)
            .await
            .unwrap();
        assert_eq!(paused.status, LibraryImportBatchStatus::Paused);

        let resumed = resume_batch_in(
            coord.clone(),
            &db,
            queue.clone(),
            test_navidrome(),
            &alice_ctx(),
            &batch.id,
        )
        .await
        .unwrap();
        assert_eq!(resumed.status, LibraryImportBatchStatus::Running);

        // Release both items: the original single worker continues and completes the batch!
        stub.release(2);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let b = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
                if b.status == LibraryImportBatchStatus::Completed {
                    assert_eq!(b.imported_units, 2);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("quick pause-resume batch did not complete");
        assert_eq!(stub.max_active(), 1);

        // Now verify cancel prevents resurrection via conditional CAS on a paused batch.
        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-cancel-cas".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagInPlace,
                status: LibraryImportBatchStatus::Paused,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-cancel-cas".into(),
                seq: 0,
                source_path: alice_lib.join("01.flac").to_string_lossy().into_owned(),
                display_name: "01.flac".into(),
                is_album_dir: false,
                audio_files: vec![alice_lib.join("01.flac")],
            }],
        )
        .await
        .unwrap();

        let cancelled = cancel_batch_in(coord.clone(), &db, &alice_ctx(), "b-cancel-cas")
            .await
            .unwrap();
        assert_eq!(cancelled.status, LibraryImportBatchStatus::Cancelled);
        assert!(!mark_items_importing_in(&db, &["i-cancel-cas".into()])
            .await
            .unwrap());

        // Attempting to CAS Paused -> Running after cancel returns false and never resurrects.
        assert!(!transition_batch_status_in(
            &db,
            "b-cancel-cas",
            LibraryImportBatchStatus::Paused,
            LibraryImportBatchStatus::Running,
            None,
        )
        .await
        .unwrap());
        let err = resume_batch_in(
            coord,
            &db,
            queue,
            test_navidrome(),
            &alice_ctx(),
            "b-cancel-cas",
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, FailureCode::WrongJobState);
        assert_eq!(
            get_batch_in(&db, "b-cancel-cas").await.unwrap().unwrap().status,
            LibraryImportBatchStatus::Cancelled
        );
    }

    #[tokio::test]
    async fn recovery_recovers_terminal_importing_items_and_resume_skips_actively_resolving_items() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let track = alice_lib.join("song.flac");
        std::fs::write(&track, b"a").unwrap();

        // Terminal batch with an item stuck in `importing` (e.g. crash during resolve_item_in)
        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-term".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagInPlace,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-term".into(),
                seq: 0,
                source_path: track.to_string_lossy().into_owned(),
                display_name: "song.flac".into(),
                is_album_dir: false,
                audio_files: vec![track.to_path_buf()],
            }],
        )
        .await
        .unwrap();
        assert!(!mark_items_importing_in(&db, &["i-term".into()])
            .await
            .unwrap());
        // Simulate an interrupted manual resolution on a completed batch.
        sqlx::query("UPDATE library_import_items SET status = 'importing' WHERE id = 'i-term'")
            .execute(&db)
            .await
            .unwrap();

        let coord = Arc::new(LibraryImportCoordinator::default());
        coord.recover_on_startup(&db).await;

        let term_batch = get_batch_in(&db, "b-term").await.unwrap().unwrap();
        assert_eq!(term_batch.status, LibraryImportBatchStatus::Completed);
        assert_eq!(term_batch.needs_decision_units, 1);
        assert_eq!(term_batch.completed_units, 1);
        let (term_items, _) = list_items_for_batch_in(&db, "b-term", None, 10, 0)
            .await
            .unwrap();
        assert_eq!(term_items[0].status, LibraryImportItemStatus::NeedsDecision);

        // Paused batch with 2 importing items: 1 actively resolving (must NOT be reset to pending).
        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-res".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagInPlace,
                status: LibraryImportBatchStatus::Paused,
                total_units: 2,
                total_files: 2,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[
                NewLibraryImportItem {
                    id: "i-resolving".into(),
                    seq: 0,
                    source_path: track.to_string_lossy().into_owned(),
                    display_name: "song.flac".into(),
                    is_album_dir: false,
                    audio_files: vec![track.to_path_buf()],
                },
                NewLibraryImportItem {
                    id: "i-stale".into(),
                    seq: 1,
                    source_path: track.to_string_lossy().into_owned(),
                    display_name: "song2.flac".into(),
                    is_album_dir: false,
                    audio_files: vec![track.to_path_buf()],
                },
            ],
        )
        .await
        .unwrap();
        assert!(
            !mark_items_importing_in(&db, &["i-resolving".into(), "i-stale".into()])
                .await
                .unwrap()
        );
        sqlx::query(
            "UPDATE library_import_items SET status = 'importing' WHERE batch_id = 'b-res'",
        )
        .execute(&db)
        .await
        .unwrap();

        let _guard = coord.track_resolving("i-resolving");
        let excluded = coord.resolving_item_ids();
        let reset = reset_importing_items_for_batch_in(&db, "b-res", &excluded)
            .await
            .unwrap();
        assert_eq!(reset, 1);

        let (items, _) = list_items_for_batch_in(&db, "b-res", None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items[0].status, LibraryImportItemStatus::Importing);
        assert_eq!(items[1].status, LibraryImportItemStatus::Pending);
    }

    #[test]
    fn unit_matches_imported_path_supports_collapsed_multidisc_subdirs() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let album = root.join("Pink Floyd/The Wall");
        let disc1 = album.join("Disc 1");
        let disc2 = album.join("CD2");
        let unrelated = album.join("BonusFolder");
        std::fs::create_dir_all(&disc1).unwrap();
        std::fs::create_dir_all(&disc2).unwrap();
        std::fs::create_dir_all(&unrelated).unwrap();
        let t1 = disc1.join("01.flac");
        let t2 = disc2.join("01.flac");
        let t3 = unrelated.join("01.flac");
        std::fs::write(&t1, b"a").unwrap();
        std::fs::write(&t2, b"a").unwrap();
        std::fs::write(&t3, b"a").unwrap();

        let album_unit = LibraryImportItem {
            id: "i".into(),
            batch_id: "b".into(),
            seq: 0,
            source_path: album.to_string_lossy().into_owned(),
            display_name: "Pink Floyd/The Wall".into(),
            is_album_dir: true,
            file_count: 2,
            status: LibraryImportItemStatus::Importing,
            skip_kind: None,
            failure: None,
            choices: None,
            updated_at: String::new(),
        };

        assert!(unit_matches_imported_path(&album_unit, &t1));
        assert!(unit_matches_imported_path(&album_unit, &t2));
        // Non-disc nested folder must still NOT cross-match.
        assert!(!unit_matches_imported_path(&album_unit, &t3));
    }

    #[tokio::test]
    async fn in_place_tag_and_organize_preserves_navidrome_stars_ratings_and_playlists() {
        use crate::test_navidrome::NavidromeStub;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let old_file = alice_lib.join("messy_song.flac");
        let untouched_file = alice_lib.join("already_indexed_other.flac");
        let new_dir = alice_lib.join("Artist/Album");
        let new_file = new_dir.join("01 Clean Title.flac");
        std::fs::write(&old_file, b"audio-bytes-here-1234").unwrap();
        std::fs::write(&untouched_file, b"other-audio-bytes-999").unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        std::fs::write(&new_file, b"audio-bytes-here-1234").unwrap();

        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getUser",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","user":{"username":"alice","adminRole":true}}}"#],
        );
        navi.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:05:00Z"}}}"#,
            ],
        );

        let before_songs = serde_json::json!([
            {
                "id": "old-song-id",
                "title": "Messy Song",
                "artist": "Old Artist",
                "album": "Old Album",
                "albumArtist": "Old Artist",
                "path": "messy_song.flac",
                "size": 21,
                "libraryId": 2,
                "libraryPath": alice_lib.to_string_lossy(),
                "missing": false,
                "updatedAt": "2026-11-14T21:00:00Z",
                "rating": 5,
                "starred": true
            },
            {
                "id": "untouched-song-id",
                "title": "Untouched Track",
                "artist": "Other Artist",
                "album": "Other Album",
                "albumArtist": "Other Artist",
                "path": "already_indexed_other.flac",
                "size": 21,
                "libraryId": 2,
                "libraryPath": alice_lib.to_string_lossy(),
                "missing": false,
                "updatedAt": "2026-11-14T21:00:00Z",
                "rating": 4,
                "starred": true
            }
        ])
        .to_string();
        let after_songs = serde_json::json!([{
            "id": "new-song-id",
            "title": "Clean Title",
            "artist": "Artist",
            "album": "Album",
            "albumArtist": "Artist",
            "path": "Artist/Album/01 Clean Title.flac",
            "size": 21,
            "libraryId": 2,
            "libraryPath": alice_lib.to_string_lossy(),
            "missing": false,
            "updatedAt": "2026-11-14T21:05:00Z",
            "rating": 0,
            "starred": false
        }])
        .to_string();
        navi.header("/api/song", "X-Total-Count", "2");
        navi.answer("/api/song", &[&before_songs, &after_songs]);
        // 1 user-owned static playlist, 1 smart playlist, 1 other-user playlist.
        navi.answer(
            "/api/playlist",
            &[r#"[
                {"id":"pl-fav","name":"Favorites","ownerName":"alice","public":false,"rules":null},
                {"id":"pl-smart","name":"Smart","ownerName":"alice","public":false,"rules":{"all":[{"is":{"loved":true}}]}},
                {"id":"pl-bob","name":"Bob's List","ownerName":"bob","public":true,"rules":null}
            ]"#],
        );
        // old-song-id appears TWICE in pl-fav (positions 1 and 3) to test duplicate preservation (L4).
        let pl_tracks = r#"[
            {"id":"1","playlistId":"pl-fav","mediaFileId":"old-song-id","title":"Messy Song","artist":"Old Artist","album":"Old Album","albumArtist":"Old Artist","path":"messy_song.flac","size":21,"libraryId":2,"libraryPath":"","missing":false,"updatedAt":"2026-11-14T21:00:00Z"},
            {"id":"2","playlistId":"pl-fav","mediaFileId":"untouched-song-id","title":"Untouched Track","artist":"Other Artist","album":"Other Album","albumArtist":"Other Artist","path":"already_indexed_other.flac","size":21,"libraryId":2,"libraryPath":"","missing":false,"updatedAt":"2026-11-14T21:00:00Z"},
            {"id":"3","playlistId":"pl-fav","mediaFileId":"old-song-id","title":"Messy Song","artist":"Old Artist","album":"Old Album","albumArtist":"Old Artist","path":"messy_song.flac","size":21,"libraryId":2,"libraryPath":"","missing":false,"updatedAt":"2026-11-14T21:00:00Z"}
        ]"#;
        let mut appended: Vec<serde_json::Value> = serde_json::from_str(pl_tracks).unwrap();
        // The native route keeps both old rows after their file moves.
        for pos in [0, 2] {
            appended[pos]["missing"] = true.into();
        }
        let missing = serde_json::to_string(&appended).unwrap();
        for id in ["4", "5"] {
            let mut song = appended[0].clone();
            song["missing"] = false.into();
            song["id"] = id.into();
            song["mediaFileId"] = "new-song-id".into();
            appended.push(song);
        }
        let rows = |order: &[usize]| {
            let mut rows = Vec::new();
            for (i, &source) in order.iter().enumerate() {
                let mut row = appended[source].clone();
                row["id"] = (i + 1).to_string().into();
                rows.push(row);
            }
            serde_json::to_string(&rows).unwrap()
        };
        navi.answer(
            "/api/playlist/pl-fav",
            &[r#"{"id":"pl-fav","name":"Favorites","ownerName":"alice","songCount":3}"#],
        );
        navi.answer(
            "/api/playlist/pl-fav/tracks",
            &[
                pl_tracks,
                &missing,
                &rows(&[0, 1, 2, 3, 4]),
                &rows(&[0, 4, 1, 2, 3]),
                &rows(&[4, 1, 3]),
            ],
        );
        navi.answer_when(
            "/api/playlist/pl-fav/tracks",
            "id=4&id=1",
            200,
            crate::test_navidrome::OK,
        );

        // Snapshot before beets moves & retags ONLY old_file (not untouched_file).
        let navidrome: Arc<dyn NavidromeOf> = Arc::new(NavidromeFor(Ok(navi.client())));
        let uid = UserId::new("alice");
        let mut snapshot = snapshot_navidrome_annotations(
            &db,
            navidrome.as_ref(),
            &uid,
            &alice_lib,
            std::slice::from_ref(&old_file),
            None,
        )
        .await;
        // Untouched already-indexed song must NOT be snapshotted.
        assert_eq!(snapshot.len(), 1);
        assert!(snapshot.contains_key(&old_file));
        assert!(!snapshot.contains_key(&untouched_file));
        assert_eq!(
            snapshot[&old_file].static_playlists,
            vec![("pl-fav".to_string(), 2)]
        );

        // Verify O(playlists) HTTP calls: zero per-song `/api/song/*/playlists` calls,
        // and smart/other-user playlists were never queried for tracks.
        let snapshot_urls = navi.asked_with_queries();
        assert!(
            !snapshot_urls.iter().any(|u| u.contains("/playlists")),
            "must not issue N+1 /api/song/*/playlists calls, got {snapshot_urls:?}"
        );
        assert!(
            !snapshot_urls.iter().any(|u| u.contains("pl-smart") || u.contains("pl-bob")),
            "must not query smart or other-user playlists, got {snapshot_urls:?}"
        );
        assert_eq!(
            snapshot_urls.iter().filter(|u| u.starts_with("/api/playlist/pl-fav/tracks")).count(),
            1
        );

        let imported_items = vec![ImportedItem {
            path: PathBuf::from("Artist/Album/01 Clean Title.flac"),
            recording_mbid: None,
            artist: "Artist".into(),
            title: "Clean Title".into(),
            album: "Album".into(),
            beets_id: Some(1),
            release_mbid: None,
            match_per_mille: Some(980),
        }];
        let mut result = crate::import_queue::test_support::imported();
        result.imported_source_paths = vec![old_file.clone()];
        let ImportOutcome::Imported { items, .. } = &mut result.outcome else {
            unreachable!()
        };
        *items = imported_items;
        let pending = match_annotations_to_imported(
            std::slice::from_ref(&old_file),
            &alice_lib,
            &result,
            &mut snapshot,
        );
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].new_path, new_file);
        annotations::save(&db, &uid, &pending).await.unwrap();

        let restored = restore_navidrome_annotations(
            &db,
            navidrome.as_ref(),
            &uid,
            &alice_lib,
            None,
            &pending,
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(restored, 1);

        let ratings = navi.posted("/rest/setRating");
        assert!(
            ratings
                .iter()
                .any(|b| b.contains("id=new-song-id") && b.contains("rating=5")),
            "expected setRating on new-song-id, got {ratings:?}"
        );
        let stars = navi.posted("/rest/star");
        assert!(
            stars.iter().any(|b| b.contains("id=new-song-id")),
            "expected star on new-song-id, got {stars:?}"
        );
        let updates = navi.posted("/rest/updatePlaylist");
        // Pair each stale occurrence with a replacement before removing it.
        assert!(
            updates.iter().any(|b| {
                b.contains("playlistId=pl-fav") && b.matches("songIdToAdd=new-song-id").count() == 2
            }),
            "expected duplicate songIdToAdd=new-song-id (x2) for pl-fav, got {updates:?}"
        );
        assert!(!updates.iter().any(|b| b.contains("songIndexToRemove")));
        assert_eq!(
            navi.posted("/api/playlist/pl-fav/tracks/5"),
            [r#"{"insert_before":"2"}"#]
        );
        let requests = navi.asked_with_queries();
        assert!(
            requests
                .iter()
                .any(|url| url == "/api/playlist/pl-fav/tracks?id=4&id=1"),
            "expected removal by native playlist positions 4 and 1, got {requests:?}",
        );
    }

    #[tokio::test]
    async fn in_place_tag_and_organize_gracefully_degrades_when_navidrome_is_unlinked() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let track = alice_lib.join("loose.flac");
        std::fs::write(&track, b"audio").unwrap();

        let stub = Arc::new(StubImporter::new());
        stub.script(imported());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let batch = start_batch_in(
            coord,
            &db,
            queue,
            test_navidrome(),
            &alice_ctx(),
            None,
            LibraryImportMode::TagAndOrganize,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let b = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
                if b.status == LibraryImportBatchStatus::Completed {
                    assert_eq!(b.imported_units, 1);
                    assert_eq!(b.failed_units, 0);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("in-place batch should complete cleanly when Navidrome is not linked");

        assert_eq!(stub.placements(), vec![ImportPlacement::MoveInPlace]);
    }

    #[tokio::test]
    async fn enrich_in_place_rejects_external_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, _alice_lib, external) = setup_db_and_folder(&root).await;
        std::fs::write(external.join("ext.flac"), b"audio").unwrap();

        let stub = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(stub));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let err = start_batch_in(
            coord,
            &db,
            queue,
            test_navidrome(),
            &alice_ctx(),
            Some(external.to_str().unwrap()),
            LibraryImportMode::EnrichInPlace,
            LibraryImportOrigin::Ui,
        )
        .await
        .expect_err("enrich_in_place must reject external folders");
        assert_eq!(err.code, FailureCode::InvalidInput);
    }

    #[tokio::test]
    async fn enrich_in_place_rematches_already_indexed_without_forget_and_triggers_scan_on_pause() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (db, alice_lib, _) = setup_db_and_folder(&root).await;

        let t1 = alice_lib.join("01_first.flac");
        let t2 = alice_lib.join("02_second.flac");
        std::fs::write(&t1, b"audio-1").unwrap();
        std::fs::write(&t2, b"audio-2").unwrap();

        // Mark BOTH files as already indexed in beets.
        let stub = Arc::new(StubImporter::new().held());
        stub.script_indexed(Ok([t1.clone(), t2.clone()].into_iter().collect()));
        stub.script(imported());
        stub.script(imported());

        // Wire a stub Navidrome server so we can verify startScan is triggered on pause after progress.
        let navi = crate::test_navidrome::NavidromeStub::start();
        navi.answer(
            "/rest/getUser",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","user":{"username":"alice","adminRole":true}}}"#],
        );
        navi.answer(
            "/rest/startScan",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":true,"count":2}}}"#],
        );
        let navidrome: Arc<dyn NavidromeOf> = Arc::new(NavidromeFor(Ok(navi.client())));
        // Make alice an admin so start_scan_for can use alice's Navidrome account.
        sqlx::query("UPDATE users SET role = 'admin' WHERE id = 'alice'")
            .execute(&db)
            .await
            .unwrap();

        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        // Scan preview must report 0 unindexed units, but 2 enrich units.
        let preview = scan_preview_in(&db, &queue, &alice_ctx(), None)
            .await
            .unwrap();
        assert_eq!(preview.total_units, 0);
        assert_eq!(preview.already_indexed_files, 2);
        assert_eq!(preview.enrich_total_units, 2);
        assert_eq!(preview.enrich_total_files, 2);

        let batch = start_batch_in(
            coord.clone(),
            &db,
            queue.clone(),
            navidrome.clone(),
            &alice_ctx(),
            None,
            LibraryImportMode::EnrichInPlace,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(batch.mode, LibraryImportMode::EnrichInPlace);
        assert_eq!(batch.total_units, 2);
        assert_eq!(batch.already_indexed_files, 2);

        // Wait until item 1 enters rematch_in_place, request pause, then release item 1.
        tokio::time::timeout(Duration::from_secs(5), async {
            while stub.active() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("worker did not enter rematch_in_place");

        let paused = pause_batch_in(coord.clone(), &db, &alice_ctx(), &batch.id)
            .await
            .unwrap();
        assert_eq!(paused.status, LibraryImportBatchStatus::Paused);

        // Release only item 1 so the worker pauses cleanly before item 2.
        stub.release(1);

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let b = get_batch_in(&db, &batch.id).await.unwrap().unwrap();
                if b.imported_units == 1 && !coord.has_active_for_user("alice") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("worker did not pause after importing item 1");

        // Verify Navidrome scan was triggered after partial enrichment on pause!
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if navi
                    .asked_with_queries()
                    .iter()
                    .any(|u| u.starts_with("/rest/startScan"))
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("expected Navidrome startScan after pausing batch with imported_units > 0");

        // Verify rematch_in_place was called (never forget, never default import).
        assert_eq!(stub.rematches().len(), 1);
        assert_eq!(stub.rematches()[0].1, vec![t1.clone()]);
        assert!(!stub.rematches()[0].2);
        assert!(stub.forgets().is_empty());
        assert!(stub.placements().is_empty());
        assert!(t1.exists() && t2.exists());
    }
}
