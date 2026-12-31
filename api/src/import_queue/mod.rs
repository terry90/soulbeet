//! One import at a time per library. Downloads, discovery and promote all
//! import through here, so a row waiting for another job's import says so
//! instead of reading "Importing".

mod again;
mod asked;
mod choice;
mod prune;
mod reaper;
mod replace;
mod retry;
mod rows;
#[cfg(test)]
pub(crate) mod test_support;

pub use again::AutomaticRuns;
pub(crate) use choice::{musicbrainz_id, nothing_to_retry, validate_tag_overrides_for_mode};
pub use prune::start_library_prune;
pub use reaper::{reap_orphaned_downloads_in, start_orphan_reaper, ReapReport};
pub(crate) use retry::{stamp_tags_on_files, RetryKey};
pub use retry::{
    discard_import_for, discard_reviewed_for, import_choices_for, preview_discard_for,
    retry_import_for, Discarded, FileLeft,
};
pub(crate) use rows::import_failure;

use crate::auth::UserId;
use crate::core::acquire::discard_files_with_stamps;
use crate::core::delete_guard::{Guard, Origin, ReplaceSet};
use crate::core::discovery::Replace;
use crate::core::library_import::tag_edits::PendingTagEdits;
use crate::core::tracks::cow::FolderMutationLocks;
use crate::ledger::{
    self, ArchivalTarget, DuplicateRule, ImportDone, IndexWait, JobEvent, Replacement, SlotResult,
    StoredImport, Untold,
};
use crate::server_fns::download::monitor::{source_changed, FileStamp};
use crate::server_fns::download::utils::is_inside;
use async_trait::async_trait;
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use shared::download::{DownloadEvent, DownloadProgress, DownloadState, JobSlot, MatchChoices};
use shared::failure::Failure;
use soulbeet::audio::{collect_audio_files, count_audio_files, is_audio_path};
use soulbeet::{
    BeetsTrackInfo, DriverChoice, DuplicateRun, FailKind, ForgetOutcome, ImportMode, ImportOutcome,
    ImportPlacement, ImportResult, MusicImporter, PruneOutcome, RegisterDuplicates,
    RegisterOutcome, Relocation, SkipReason, SourceFile, TagEdits, TaskCount,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{oneshot, watch};
use tracing::{info, warn};

use again::Waits;
use replace::{Removals, Settled};
use retry::{keeps_retry, skipped_duplicate, Recorded, RetryStore};
use rows::{row_with_state, rows_for_done, rows_with_state};

const WORKER_STOPPED: &str = "import worker stopped";

/// Who a job reports to. The rows are already stamped with their batch.
#[derive(Debug, Clone)]
pub struct JobOwner {
    pub user_id: UserId,
    pub rows: Vec<DownloadProgress>,
}

#[derive(Debug, Clone)]
pub struct ImportJob {
    pub sources: Vec<PathBuf>,
    /// The downloaded files the job is of, which discarding it deletes: a singleton's file, an
    /// album's rows' files. Never the rest of an album's folder: with slskd's default layout,
    /// downloads from remote folders of one name share it, across jobs and users.
    pub files: Vec<PathBuf>,
    /// Ordered like `files`. A kept job must carry the same identities through
    /// every retry, including retries scheduled after a restart.
    pub(crate) stamps: Option<Vec<FileStamp>>,
    pub target: PathBuf,
    pub mode: ImportMode,
    /// None for discovery and promote, which have no rows.
    pub owner: Option<JobOwner>,
    /// List the target around the run and report the audio files it gained.
    pub snapshot_target: bool,
    /// Prune the emptied source folders up to (not including) this root.
    pub cleanup_root: Option<PathBuf>,
    /// How this run decides on a match.
    pub choice: DriverChoice,
    /// What the last automatic run of these files left to pick from.
    pub choices: Option<Arc<MatchChoices>>,
    /// What becomes of the library's earlier copy beets finds.
    pub duplicates: Duplicates,
    /// What the last run of these files knew; None before the importer first ran them.
    pub last_run: Option<Arc<KeptRun>>,
    /// The runs the queue already made of these files by itself; a person's retry starts again
    /// from none.
    pub automatic_runs: AutomaticRuns,
    /// Explicit copy/move placement policy for this import run.
    pub placement: ImportPlacement,
}

/// What the last run of a kept import knew (design 11.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptRun {
    pub tasks: TaskCount,
    pub output_tail: String,
    /// The files with their tags, from the last automatic run: the first KEPT_FILES_MAX.
    pub files: Vec<SourceFile>,
    /// How many more files that run read, not kept.
    #[serde(default)]
    pub files_left_out: u32,
}

/// How many files of a run a kept import keeps: their tags are a peer's text, stored with the
/// import, and an album folder rarely holds more.
const KEPT_FILES_MAX: usize = 200;

/// How an import treats the library's earlier copy of what it imports.
#[derive(Debug, Clone)]
pub enum Duplicates {
    /// beets acts as configured (discovery staging, section 13).
    AsConfigured,
    /// beets reports the removals it wants; the guard decides them for `actor`.
    Guarded { actor: UserId, origin: Origin },
    /// beets reports every duplicate, but only the original file may be replaced.
    Archival {
        actor: UserId,
        target: ArchivalTarget,
    },
    /// beets skips what the library already has (MCP jobs); a skip is not kept for a retry.
    Skip,
    /// beets reports every duplicate; the guard deletes only previewed copies, for the app that
    /// confirmed them (D9).
    Replace { actor: UserId, set: ReplaceSet },
}

impl Duplicates {
    /// The previewed copies a replacing import may delete.
    fn replace_set(&self) -> Option<&ReplaceSet> {
        match self {
            Duplicates::Replace { set, .. } => Some(set),
            _ => None,
        }
    }

    /// How the imports of a batch of `user` with `rule` treat earlier copies.
    pub fn of(rule: &DuplicateRule, user: &UserId) -> Duplicates {
        match rule {
            DuplicateRule::Guarded => Duplicates::Guarded {
                actor: user.clone(),
                origin: Origin::Ui,
            },
            DuplicateRule::Archival(target) => Duplicates::Archival {
                actor: user.clone(),
                target: target.clone(),
            },
            DuplicateRule::Skip | DuplicateRule::GuardedReplace => Duplicates::Skip,
            DuplicateRule::Replace(set) => Duplicates::Replace {
                actor: user.clone(),
                set: set.clone(),
            },
            DuplicateRule::GuardedForApp(grant_id) => Duplicates::Guarded {
                actor: user.clone(),
                origin: Origin::Mcp {
                    grant_id: grant_id.clone(),
                },
            },
        }
    }

    /// How a connected app's decision on an import kept with these duplicates treats earlier
    /// copies: one the web UI's rule kept removes them only as `replace` says, as the app's
    /// deletions or never (beets skips what the library has). Every other rule already is an
    /// app's, or removes nothing.
    pub(crate) fn for_app(self, replace: Replace) -> Duplicates {
        match (self, replace) {
            (Duplicates::Guarded { actor, .. }, Replace::Guarded(origin)) => {
                Duplicates::Guarded { actor, origin }
            }
            (Duplicates::Guarded { .. }, Replace::Never) | (Duplicates::Archival { .. }, _) => {
                Duplicates::Skip
            }
            (other, _) => other,
        }
    }
}

impl ImportJob {
    /// None for a job without an owner (discovery, promote): the ledger keeps only owned jobs.
    pub fn stored(&self) -> Option<StoredImport> {
        let owner = self.owner.as_ref()?;
        Some(StoredImport {
            stamps: self.stamps.clone(),
            sources: self.sources.clone(),
            files: self.files.clone(),
            target: self.target.clone(),
            album: matches!(self.mode, ImportMode::Album),
            cleanup_root: self.cleanup_root.clone(),
            choices: self.choices.as_deref().cloned(),
            choice: self.choice.clone(),
            // The writer ignores a row without a job, so none is stored.
            rows: owner
                .rows
                .iter()
                .filter_map(|row| Some((row.job.clone()?, row.clone())))
                .collect(),
            // A job with rows is a download or a retry of one, never AsConfigured.
            duplicates: match &self.duplicates {
                Duplicates::Skip => DuplicateRule::Skip,
                Duplicates::Archival { target, .. } => DuplicateRule::Archival(target.clone()),
                Duplicates::Replace { set, .. } => DuplicateRule::Replace(set.clone()),
                Duplicates::Guarded {
                    origin: Origin::Mcp { grant_id },
                    ..
                } => DuplicateRule::GuardedForApp(grant_id.clone()),
                Duplicates::Guarded { .. } | Duplicates::AsConfigured => DuplicateRule::Guarded,
            },
            last_run: self.last_run.as_deref().cloned(),
            automatic_runs: self.automatic_runs,
        })
    }

    /// The job `stored` describes, reporting to `user` through its rows (jobs set). Every
    /// stored import is a download or a retry, so its earlier copies are treated by its rule
    /// for `user`.
    pub fn from_stored(stored: StoredImport, user: UserId) -> ImportJob {
        ImportJob {
            duplicates: Duplicates::of(&stored.duplicates, &user),
            stamps: stored.stamps,
            sources: stored.sources,
            files: stored.files,
            target: stored.target,
            mode: match stored.album {
                true => ImportMode::Album,
                false => ImportMode::Singleton,
            },
            owner: Some(JobOwner {
                user_id: user,
                rows: stored
                    .rows
                    .into_iter()
                    .map(|(slot, row)| row.with_job(slot))
                    .collect(),
            }),
            snapshot_target: false,
            cleanup_root: stored.cleanup_root,
            choice: stored.choice,
            choices: stored.choices.map(Arc::new),
            last_run: stored.last_run.map(Arc::new),
            automatic_runs: stored.automatic_runs,
            placement: ImportPlacement::CopyOnly,
        }
    }

    /// Keep the album folder for retry and cleanup, but never let a copied
    /// import discover extra tracks by walking that folder.
    fn driver_sources(&self) -> &[PathBuf] {
        match self.placement {
            ImportPlacement::CopyOnly | ImportPlacement::MoveInPlace => &self.files,
            _ => &self.sources,
        }
    }

    /// Whether the job's sources still hold an audio file to import.
    pub(crate) async fn holds_audio(&self) -> bool {
        let sources: Vec<&Path> = self.driver_sources().iter().map(PathBuf::as_path).collect();
        count_audio_files(&sources).await > 0
    }

    /// Check the current files against the identities saved at handoff.
    pub(crate) async fn file_stamps(&self) -> Option<Vec<FileStamp>> {
        let files = self.files.clone();
        let root = self.cleanup_root.clone();
        tokio::task::spawn_blocking(move || {
            files
                .iter()
                .map(|path| {
                    if root.as_ref().is_some_and(|root| !is_inside(path, root)) {
                        return None;
                    }
                    FileStamp::read(path)
                })
                .collect()
        })
        .await
        .ok()?
    }

    fn originals(&self) -> HashMap<PathBuf, FileStamp> {
        self.files
            .iter()
            .cloned()
            .zip(self.stamps.iter().flatten().copied())
            .collect()
    }

    /// Never discard a replacement by name, even if an old record has no stamps.
    async fn discard_staged(
        &self,
        files: &[PathBuf],
        root: &Path,
    ) -> Vec<(PathBuf, std::io::Error)> {
        discard_files_with_stamps(files, root, Some(&self.originals())).await
    }
}

#[derive(Debug, Clone)]
pub struct JobOutcome {
    pub result: ImportResult,
    /// Audio files the run added, relative to the target. Only filled for
    /// `snapshot_target` jobs.
    pub new_files: Vec<PathBuf>,
    /// The importer ran. Only then does an automatic run's result say what
    /// can be picked.
    ran: bool,
    /// The original verified files cannot be retried by their names.
    input_changed: bool,
    /// What became of each earlier copy the run wanted removed (replace::Settled).
    replaced: Vec<Replacement>,
    /// A replacing run's previewed songs whose copy it did not delete (replace::Settled).
    not_replaced: Vec<String>,
    /// When the queue runs these files again by itself.
    retry_in: Option<Duration>,
}

impl JobOutcome {
    /// The outcome of a job the importer never ran.
    fn of(result: ImportResult) -> Self {
        JobOutcome {
            result,
            new_files: vec![],
            ran: false,
            input_changed: false,
            replaced: vec![],
            not_replaced: vec![],
            retry_in: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum JobState {
    /// `position` jobs are ahead, counting the running one.
    Queued {
        position: u32,
    },
    Running,
    Done(Box<JobOutcome>),
}

pub struct ImportHandle {
    rx: watch::Receiver<JobState>,
}

impl ImportHandle {
    pub async fn wait(mut self) -> JobOutcome {
        let done = match self.rx.wait_for(|s| matches!(s, JobState::Done(_))).await {
            Ok(state) => match &*state {
                JobState::Done(outcome) => Some(JobOutcome::clone(outcome)),
                _ => None,
            },
            Err(_) => None,
        };
        done.unwrap_or_else(|| {
            JobOutcome::of(ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into()))
        })
    }
}

#[async_trait]
pub trait QueueDeps: Send + Sync {
    async fn importer(&self) -> Result<Arc<dyn MusicImporter>, String>;
    async fn emit(&self, user: &UserId, event: DownloadEvent);
    /// Records `event` in the job ledger.
    fn record(&self, event: JobEvent);
    /// Waits until all events previously handed to `record` have been committed
    /// to SQLite. Used before deleting `CopyOnly` staged files after a
    /// successful import so a crash never leaves the ledger behind disk state.
    async fn ledger_applied(&self) {}
    /// Holds `jobs` back from the wait for Navidrome until their rows are out.
    fn untold(&self, _jobs: HashSet<String>) -> Option<Untold> {
        None
    }
    /// Best-effort trigger for a Navidrome library scan when a partial import
    /// imported some items while keeping its ledger slots in `NeedsDecision`.
    fn trigger_scan(&self, _user: &UserId) {}
    /// The recording or release that `job` was asked for by id, when it is known.
    async fn asked_for(&self, _job: &ImportJob) -> Option<String> {
        None
    }
    /// The library that `job` belongs in now, or None when its folder is gone.
    async fn library_of(&self, job: &ImportJob) -> Option<PathBuf> {
        Some(job.target.clone())
    }
    /// The guard that decides the removals beets wants.
    fn guard(&self) -> Guard<'_>;
}

struct Waiting {
    job: ImportJob,
    state: watch::Sender<JobState>,
}

fn library_files_changed() -> ImportResult {
    ImportResult::failed(
        FailKind::Beets,
        "The selected files changed while waiting to import. Scan the folder again.".into(),
    )
}

/// File selections keep their identities while queued. Other callers may
/// explicitly request a full directory for a rematch or a registration.
struct LibrarySources {
    paths: Vec<PathBuf>,
    stamps: Option<Vec<FileStamp>>,
}

impl LibrarySources {
    async fn read(paths: &[PathBuf]) -> Option<Vec<FileStamp>> {
        let paths = paths.to_vec();
        tokio::task::spawn_blocking(move || paths.iter().map(|p| FileStamp::read(p)).collect())
            .await
            .ok()?
    }

    async fn capture(paths: Vec<PathBuf>, directories_allowed: bool) -> Self {
        let stamps = if directories_allowed && !paths.iter().all(|p| is_audio_path(p)) {
            None
        } else {
            // An empty selection never matches a failed capture at execution time.
            Some(Self::read(&paths).await.unwrap_or_default())
        };
        Self { paths, stamps }
    }

    async fn checked(self) -> Option<Vec<PathBuf>> {
        if let Some(expected) = self.stamps {
            if expected.is_empty() || Self::read(&self.paths).await? != expected {
                return None;
            }
        }
        Some(self.paths)
    }
}

/// What a target's worker runs, one at a time.
enum Work {
    Import(Box<Waiting>),
    /// Drops `file` from the target's library.
    Forget {
        file: PathBuf,
        done: oneshot::Sender<ForgetOutcome>,
    },
    /// Registers an existing `file` inside the target's library without writing or moving it.
    RegisterInPlace {
        file: PathBuf,
        done: oneshot::Sender<RegisterOutcome>,
    },
    /// Reads beets metadata for `file` inside the target's library.
    InspectFile {
        file: PathBuf,
        done: oneshot::Sender<Result<Option<BeetsTrackInfo>, String>>,
    },
    /// Applies direct tag edits to `file` inside the target's library (`--nomove --write`).
    ModifyTags {
        file: PathBuf,
        edits: TagEdits,
        done: oneshot::Sender<Result<BeetsTrackInfo, Failure>>,
    },
    /// Re-matches `sources` in place (`--nocopy --nomove`) inside the target's library.
    RematchInPlace {
        sources: LibrarySources,
        mode: ImportMode,
        choice: DriverChoice,
        pretend: bool,
        done: oneshot::Sender<ImportResult>,
    },
    /// Relocates `file` inside the target's library according to beets' path template.
    RelocateFile {
        file: PathBuf,
        done: oneshot::Sender<Relocation>,
    },
    /// Drops the items whose file is gone from the target's library.
    Prune {
        done: oneshot::Sender<PruneOutcome>,
    },
    /// Reads all file paths currently indexed in the target's beets library database.
    IndexedPaths {
        done: oneshot::Sender<Result<HashSet<PathBuf>, String>>,
    },
    /// Registers a batch of existing `sources` in place (`-A -C -M -W`, no plugins).
    RegisterInPlaceBatch {
        sources: LibrarySources,
        mode: ImportMode,
        duplicates: RegisterDuplicates,
        done: oneshot::Sender<ImportResult>,
    },
    /// Autotags existing `sources` in place (`-C -M`) without copying or moving files.
    ImportInPlace {
        sources: LibrarySources,
        mode: ImportMode,
        choice: DriverChoice,
        duplicates: DuplicateRun,
        done: oneshot::Sender<ImportResult>,
    },
}

impl Work {
    /// Who the rows of an import belong to. Other work has no rows.
    fn owner(&self) -> Option<&JobOwner> {
        match self {
            Work::Import(waiting) => waiting.job.owner.as_ref(),
            Work::Forget { .. }
            | Work::RegisterInPlace { .. }
            | Work::InspectFile { .. }
            | Work::ModifyTags { .. }
            | Work::RematchInPlace { .. }
            | Work::RelocateFile { .. }
            | Work::Prune { .. }
            | Work::IndexedPaths { .. }
            | Work::RegisterInPlaceBatch { .. }
            | Work::ImportInPlace { .. } => None,
        }
    }
}

/// Where `item` goes in the line of its library. An import of files as they are asks nobody, so it
/// goes before those that may wait for an answer. One the queue makes again by itself comes after
/// all that a person or an app waits for. Everything else runs in the order it came.
fn place_in_line(line: &VecDeque<Work>, item: &Work) -> usize {
    let import = |work: &Work, is: fn(&ImportJob) -> bool| match work {
        Work::Import(waiting) => is(&waiting.job),
        _ => false,
    };
    let runs_again = |work: &Work| import(work, |job| !job.automatic_runs.is_none());
    let asks_nobody = |work: &Work| import(work, |job| job.choice == DriverChoice::AsIs);
    if runs_again(item) {
        return line.len();
    }
    let passes = |ahead: &&Work| {
        let may_wait = matches!(ahead, Work::Import(_)) && !asks_nobody(ahead);
        runs_again(ahead) || (asks_nobody(item) && may_wait)
    };
    line.len() - line.iter().rev().take_while(passes).count()
}

/// A target's worker and the work waiting for it. The entry exists exactly
/// as long as its worker runs.
struct TargetEntry {
    generation: u64,
    running: bool,
    /// Staged `sources` and `files` of the currently popped/executing `Work::Import`,
    /// cleared in `finish()` and when the worker exits.
    in_flight_paths: Vec<PathBuf>,
    queue: VecDeque<Work>,
}

/// Rows to send, grouped by user in first-seen order.
type UserRows = Vec<(UserId, Vec<DownloadProgress>)>;

struct Shared {
    targets: Mutex<HashMap<PathBuf, TargetEntry>>,
    next_generation: AtomicU64,
    /// Staged paths of ownerless jobs sleeping until the queue runs them again,
    /// keyed by a unique token so `active_staging_paths()` keeps protecting them from the
    /// orphan reaper without blocking the per-library worker.
    delayed_ownerless_paths: Mutex<HashMap<u64, Vec<PathBuf>>>,
    next_delayed_token: AtomicU64,
    deps: Arc<dyn QueueDeps>,
    /// Row events are built and sent under this lock, from the job states
    /// at that moment, so a late event can never show an older state.
    emit_lock: tokio::sync::Mutex<()>,
    retries: RetryStore,
    waits: Waits,
    /// Per-folder `RwLock` barrier coordinating CoW + in-place mutators (write)
    /// with hardlink creators like `share_tracks` and `migrate_legacy` (read).
    folder_locks: FolderMutationLocks,
}

/// Removes a sleeping ownerless job's paths from `delayed_ownerless_paths` once re-enqueued
/// or dropped.
struct DelayedPathsGuard {
    shared: Arc<Shared>,
    token: u64,
}

impl Drop for DelayedPathsGuard {
    fn drop(&mut self) {
        let mut map = self
            .shared
            .delayed_ownerless_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        map.remove(&self.token);
    }
}

/// A handle on the queue; clones share it.
#[derive(Clone)]
pub struct ImportQueue {
    shared: Arc<Shared>,
}

impl ImportQueue {
    pub fn new(deps: Arc<dyn QueueDeps>) -> Self {
        Self::with_waits(deps, Waits::default())
    }

    /// Per-folder `RwLock` barrier shared by queue mutators, in-place tag
    /// stamping, and hardlink creators.
    pub(crate) fn folder_locks(&self) -> &FolderMutationLocks {
        &self.shared.folder_locks
    }

    /// Whether any library currently has an active or queued beets import worker.
    pub fn is_busy(&self) -> bool {
        let targets = self
            .shared
            .targets
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        targets
            .values()
            .any(|entry| entry.running || !entry.queue.is_empty())
    }

    fn with_waits(deps: Arc<dyn QueueDeps>, waits: Waits) -> Self {
        ImportQueue {
            shared: Arc::new(Shared {
                targets: Mutex::new(HashMap::new()),
                next_generation: AtomicU64::new(0),
                delayed_ownerless_paths: Mutex::new(HashMap::new()),
                next_delayed_token: AtomicU64::new(0),
                deps,
                emit_lock: tokio::sync::Mutex::new(()),
                retries: RetryStore::default(),
                waits,
                folder_locks: FolderMutationLocks::new(),
            }),
        }
    }

    /// Only a new submission can capture its inputs by path. Retries and
    /// recovered imports go directly to submit_captured.
    pub async fn submit(&self, mut job: ImportJob) -> ImportHandle {
        if job.stamps.is_none()
            && (job.owner.is_some()
                || matches!(job.placement, ImportPlacement::CopyOnly | ImportPlacement::MoveInPlace))
        {
            job.stamps = job.file_stamps().await;
        }
        self.submit_captured(job).await
    }

    pub(crate) async fn submit_verified(
        &self,
        mut job: ImportJob,
        stamps: Vec<FileStamp>,
    ) -> ImportHandle {
        debug_assert_eq!(job.placement, ImportPlacement::CopyOnly);
        job.stamps = Some(stamps);
        self.submit_captured(job).await
    }

    async fn submit_captured(&self, job: ImportJob) -> ImportHandle {
        let key = match canonical_target(&job.target).await {
            Ok(key) => key,
            Err(e) => {
                let result = ImportResult::failed(
                    FailKind::TargetUnwritable,
                    format!("Could not create {}: {e}", job.target.display()),
                );
                let (state, rx) = watch::channel(JobState::Running);
                // A failure, so no index wait reads the library.
                self.shared
                    .finish(&job.target, &job, JobOutcome::of(result), &state)
                    .await;
                return ImportHandle { rx };
            }
        };

        let owner = job.owner.clone();
        let (state, rx) = watch::channel(JobState::Queued { position: 0 });
        self.enqueue(key, Work::Import(Box::new(Waiting { job, state })));

        if let Some(owner) = owner {
            let _emit = self.shared.emit_lock.lock().await;
            let position = match *rx.borrow() {
                JobState::Queued { position } => position,
                _ => 0,
            };
            if position > 0 {
                let rows = rows_with_state(&owner.rows, DownloadState::ImportQueued(position));
                self.shared
                    .deps
                    .emit(&owner.user_id, DownloadEvent::Progress(rows))
                    .await;
            }
        }
        ImportHandle { rx }
    }

    /// Drops `file` from the library of `library` once the work queued on
    /// that library before it has run. A library folder that does not exist
    /// is not created.
    pub async fn forget(&self, library: &Path, file: &Path) -> ForgetOutcome {
        let key = match existing_key(library).await {
            Ok(key) => key,
            Err(e) => return ForgetOutcome::Failed(e),
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::Forget {
                file: file.to_path_buf(),
                done,
            },
        );
        outcome
            .await
            .unwrap_or_else(|_| ForgetOutcome::Failed(WORKER_STOPPED.into()))
    }

    /// Drops the items whose file is gone from the library of `library` once the work queued
    /// on that library before it has run. A library folder that does not exist is not created.
    pub async fn prune(&self, library: &Path) -> PruneOutcome {
        let key = match existing_key(library).await {
            Ok(key) => key,
            Err(e) => return PruneOutcome::Failed(e),
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(key, Work::Prune { done });
        outcome
            .await
            .unwrap_or_else(|_| PruneOutcome::Failed(WORKER_STOPPED.into()))
    }

    /// Reads all file paths currently indexed in `library`'s beets database, serialized
    /// through the library's worker so it never races an in-flight import.
    pub async fn indexed_paths(&self, library: &Path) -> Result<HashSet<PathBuf>, String> {
        let key = match tokio::fs::canonicalize(library).await {
            Ok(key) => key,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashSet::new()),
            Err(e) => return Err(format!("Could not read {}: {e}", library.display())),
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(key, Work::IndexedPaths { done });
        outcome
            .await
            .unwrap_or_else(|_| Err(WORKER_STOPPED.into()))
    }

    /// Registers a batch of existing `sources` in `library`'s beets database in one run
    /// (`-A -C -M -W`, no plugins) using `duplicates` policy.
    pub async fn register_in_place_batch(
        &self,
        library: &Path,
        sources: Vec<PathBuf>,
        mode: ImportMode,
        duplicates: RegisterDuplicates,
    ) -> ImportResult {
        let key = match canonical_target(library).await {
            Ok(key) => key,
            Err(e) => {
                return ImportResult::failed(
                    FailKind::TargetUnwritable,
                    format!("Could not create {}: {e}", library.display()),
                );
            }
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::RegisterInPlaceBatch {
                sources: LibrarySources::capture(sources, duplicates == RegisterDuplicates::KeepNoRemove).await,
                mode,
                duplicates,
                done,
            },
        );
        outcome
            .await
            .unwrap_or_else(|_| ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into()))
    }

    /// Autotags existing `sources` in place (`-C -M`) inside `library`, detaching any shared
    /// hardlinks via copy-on-write before beets writes tags.
    pub async fn import_in_place(
        &self,
        library: &Path,
        sources: Vec<PathBuf>,
        mode: ImportMode,
        choice: DriverChoice,
        duplicates: DuplicateRun,
    ) -> ImportResult {
        let key = match canonical_target(library).await {
            Ok(key) => key,
            Err(e) => {
                return ImportResult::failed(
                    FailKind::TargetUnwritable,
                    format!("Could not create {}: {e}", library.display()),
                );
            }
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::ImportInPlace {
                sources: LibrarySources::capture(sources, false).await,
                mode,
                choice,
                duplicates,
                done,
            },
        );
        outcome
            .await
            .unwrap_or_else(|_| ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into()))
    }

    /// Registers an existing `file` inside `library`'s beets database without copying, moving,
    /// writing tags, or removing duplicates.
    pub async fn register_in_place(&self, library: &Path, file: &Path) -> RegisterOutcome {
        let key = match existing_key(library).await {
            Ok(key) => key,
            Err(e) => return RegisterOutcome::Failed(e),
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::RegisterInPlace {
                file: file.to_path_buf(),
                done,
            },
        );
        outcome
            .await
            .unwrap_or_else(|_| RegisterOutcome::Failed(WORKER_STOPPED.into()))
    }

    /// Reads beets' stored metadata for `file` inside `library`.
    pub async fn inspect_file(
        &self,
        library: &Path,
        file: &Path,
    ) -> Result<Option<BeetsTrackInfo>, String> {
        let key = existing_key(library).await?;
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::InspectFile {
                file: file.to_path_buf(),
                done,
            },
        );
        outcome
            .await
            .unwrap_or_else(|_| Err(WORKER_STOPPED.into()))
    }

    /// Applies direct tag modifications to `file` inside `library` in place (`--nomove --write`).
    pub async fn modify_tags(
        &self,
        library: &Path,
        file: &Path,
        edits: TagEdits,
    ) -> Result<BeetsTrackInfo, Failure> {
        let key = existing_key(library).await.map_err(|e| {
            Failure::new(
                shared::failure::FailureCode::RetagFailed,
                shared::failure::Stage::Retag,
                shared::failure::RetryAdvice::NotRetryable,
                e,
            )
        })?;
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::ModifyTags {
                file: file.to_path_buf(),
                edits,
                done,
            },
        );
        outcome.await.unwrap_or_else(|_| {
            Err(Failure::new(
                shared::failure::FailureCode::RetagFailed,
                shared::failure::Stage::Retag,
                shared::failure::RetryAdvice::SameSourceLater,
                WORKER_STOPPED,
            ))
        })
    }

    /// Re-matches `sources` in place inside `library` (`--nocopy --nomove`), optionally pretending.
    pub async fn rematch_in_place(
        &self,
        library: &Path,
        sources: Vec<PathBuf>,
        mode: ImportMode,
        choice: DriverChoice,
        pretend: bool,
    ) -> ImportResult {
        let key = match existing_key(library).await {
            Ok(key) => key,
            Err(e) => return ImportResult::failed(FailKind::TargetUnwritable, e),
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::RematchInPlace {
                sources: LibrarySources::capture(sources, true).await,
                mode,
                choice,
                pretend,
                done,
            },
        );
        outcome
            .await
            .unwrap_or_else(|_| ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into()))
    }

    /// Relocates `file` inside `library` according to beets' path template (`beet move`).
    pub async fn relocate_file(&self, library: &Path, file: &Path) -> Relocation {
        let key = match existing_key(library).await {
            Ok(key) => key,
            Err(e) => {
                return Relocation {
                    now: vec![],
                    failure: Some(Failure::new(
                        shared::failure::FailureCode::ImportBeetsFailed,
                        shared::failure::Stage::Retag,
                        shared::failure::RetryAdvice::NotRetryable,
                        e,
                    )),
                }
            }
        };
        let (done, outcome) = oneshot::channel();
        self.enqueue(
            key,
            Work::RelocateFile {
                file: file.to_path_buf(),
                done,
            },
        );
        outcome.await.unwrap_or_else(|_| Relocation {
            now: vec![],
            failure: Some(Failure::new(
                shared::failure::FailureCode::ImportBeetsFailed,
                shared::failure::Stage::Retag,
                shared::failure::RetryAdvice::SameSourceLater,
                WORKER_STOPPED,
            )),
        })
    }

    /// Queues `item` on `key`, starting the target's worker if none runs. An
    /// import's state is set to its position.
    fn enqueue(&self, key: PathBuf, item: Work) {
        let new_worker = {
            let mut targets = self.shared.targets();
            let spawn = !targets.contains_key(&key);
            let entry = targets.entry(key.clone()).or_insert_with(|| TargetEntry {
                generation: self.shared.next_generation.fetch_add(1, Ordering::Relaxed),
                running: false,
                in_flight_paths: Vec::new(),
                queue: VecDeque::new(),
            });
            let place = place_in_line(&entry.queue, &item);
            if let Work::Import(waiting) = &item {
                let position = u32::from(entry.running) + place as u32;
                waiting.state.send_replace(JobState::Queued { position });
                // Under the targets lock, so it reaches the ledger before anything
                // the worker records for this job.
                if let Some(mut import) = waiting.job.stored() {
                    for (_, row) in &mut import.rows {
                        *row = row_with_state(row.clone(), DownloadState::ImportQueued(position));
                    }
                    self.shared
                        .deps
                        .record(JobEvent::ImportQueued(Box::new(import)));
                }
            }
            entry.queue.insert(place, item);
            spawn.then_some(entry.generation)
        };
        if let Some(generation) = new_worker {
            tokio::spawn(work(self.shared.clone(), key, generation));
        }
    }

    /// Every staged source and file path currently referenced by a pending retry
    /// entry, a queued import job, or an in-flight import job. Used by the
    /// `/downloads` orphan reaper and evicted-job cleanup so active staging
    /// folders are never deleted.
    pub(crate) fn active_staging_paths(&self) -> HashSet<PathBuf> {
        self.shared.active_staging_paths()
    }
}

/// Removes the worker's entry if the worker dies without removing it itself.
struct ExitGuard {
    shared: Arc<Shared>,
    key: PathBuf,
    generation: u64,
}

impl Drop for ExitGuard {
    fn drop(&mut self) {
        let mut targets = self.shared.targets();
        if targets
            .get(&self.key)
            .is_some_and(|e| e.generation == self.generation)
        {
            targets.remove(&self.key);
        }
    }
}

async fn work(shared: Arc<Shared>, key: PathBuf, generation: u64) {
    let _guard = ExitGuard {
        shared: shared.clone(),
        key: key.clone(),
        generation,
    };
    while let Some((item, moved)) = shared.next_work(&key, generation) {
        {
            let _emit = shared.emit_lock.lock().await;
            if let Some(owner) = item.owner() {
                let rows = rows_with_state(&owner.rows, DownloadState::Importing);
                shared
                    .deps
                    .emit(&owner.user_id, DownloadEvent::Progress(rows.clone()))
                    .await;
                shared.deps.record(JobEvent::Slots {
                    state: ledger::JobState::Importing,
                    rows,
                });
            }
            for (user, rows) in moved {
                shared.deps.emit(&user, DownloadEvent::Progress(rows)).await;
            }
        }
        match item {
            Work::Import(waiting) => {
                let Waiting { mut job, state } = *waiting;
                let outcome = AssertUnwindSafe(shared.execute(&key, &job))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        warn!("Import into {} panicked", key.display());
                        JobOutcome::of(ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into()))
                    });
                // Ownerless imports (Discovery staging, background promotes) have no UI Retry
                // store, so they are rescheduled here instead of sleeping inline and starving
                // other queued jobs for this library.
                if job.owner.is_none() {
                    let again = (shared.waits)
                        .next_unwatched(&outcome.result.outcome, job.automatic_runs);
                    if let Some((wait, runs)) = again {
                        job.automatic_runs = runs;
                        warn!(
                            "Ownerless import into {} runs again in {wait:?}: {}",
                            key.display(),
                            outcome.result
                        );
                        let delayed_paths: Vec<PathBuf> = job
                            .sources
                            .iter()
                            .chain(job.files.iter())
                            .cloned()
                            .collect();
                        let token = shared.next_delayed_token.fetch_add(1, Ordering::Relaxed);
                        {
                            let mut delayed = shared
                                .delayed_ownerless_paths
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            delayed.insert(token, delayed_paths);
                        }
                        let delayed_guard = DelayedPathsGuard {
                            shared: shared.clone(),
                            token,
                        };
                        state.send_replace(JobState::Queued { position: 0 });
                        shared.clear_in_flight(&key);
                        let retry_queue = ImportQueue {
                            shared: shared.clone(),
                        };
                        let retry_key = key.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(wait).await;
                            retry_queue.enqueue(
                                retry_key,
                                Work::Import(Box::new(Waiting { job, state })),
                            );
                            drop(delayed_guard);
                        });
                        continue;
                    }
                }
                shared.finish(&key, &job, outcome, &state).await;
            }
            Work::Forget { file, done } => {
                let outcome = AssertUnwindSafe(shared.forget(&key, &file))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        warn!(
                            "Forgetting {} in {} panicked",
                            file.display(),
                            key.display()
                        );
                        ForgetOutcome::Failed(WORKER_STOPPED.into())
                    });
                let _ = done.send(outcome);
            }
            Work::RegisterInPlace { file, done } => {
                let outcome = AssertUnwindSafe(shared.register_in_place(&key, &file))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        warn!(
                            "Registering {} in {} panicked",
                            file.display(),
                            key.display()
                        );
                        RegisterOutcome::Failed(WORKER_STOPPED.into())
                    });
                let _ = done.send(outcome);
            }
            Work::InspectFile { file, done } => {
                let outcome = AssertUnwindSafe(shared.inspect_file(&key, &file))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        warn!("Inspecting {} in {} panicked", file.display(), key.display());
                        Err(WORKER_STOPPED.into())
                    });
                let _ = done.send(outcome);
            }
            Work::ModifyTags { file, edits, done } => {
                let _write_guard = shared.folder_locks.write(&key).await;
                let cow_file = file.clone();
                let cow_err = tokio::task::spawn_blocking(move || {
                    crate::core::tracks::cow::break_hardlink_if_shared(&cow_file)
                })
                .await
                .map_err(|e| std::io::Error::other(e.to_string()))
                .and_then(|r| r)
                .err();
                let outcome = if let Some(e) = cow_err {
                    Err(Failure::new(
                        shared::failure::FailureCode::RetagFailed,
                        shared::failure::Stage::Retag,
                        shared::failure::RetryAdvice::SameSourceLater,
                        format!("Could not isolate shared file before modifying tags: {e}"),
                    ))
                } else {
                    AssertUnwindSafe(shared.modify_tags(&key, &file, &edits))
                        .catch_unwind()
                        .await
                        .unwrap_or_else(|_| {
                            warn!(
                                "Modifying tags of {} in {} panicked",
                                file.display(),
                                key.display()
                            );
                            Err(Failure::new(
                                shared::failure::FailureCode::RetagFailed,
                                shared::failure::Stage::Retag,
                                shared::failure::RetryAdvice::SameSourceLater,
                                WORKER_STOPPED,
                            ))
                        })
                };
                drop(_write_guard);
                let _ = done.send(outcome);
            }
            Work::RematchInPlace {
                sources,
                mode,
                choice,
                pretend,
                done,
            } => {
                let _write_guard = if !pretend {
                    Some(shared.folder_locks.write(&key).await)
                } else {
                    None
                };
                let outcome = AssertUnwindSafe(
                    shared.rematch_in_place(&key, sources, mode, &choice, pretend),
                )
                .catch_unwind()
                .await
                .unwrap_or_else(|_| {
                    warn!("Re-matching in {} panicked", key.display());
                    ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into())
                });
                drop(_write_guard);
                let _ = done.send(outcome);
            }
            Work::RelocateFile { file, done } => {
                let _write_guard = shared.folder_locks.write(&key).await;
                let outcome = AssertUnwindSafe(shared.relocate_file(&key, &file))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        warn!("Relocating {} in {} panicked", file.display(), key.display());
                        Relocation {
                            now: vec![],
                            failure: Some(Failure::new(
                                shared::failure::FailureCode::ImportBeetsFailed,
                                shared::failure::Stage::Retag,
                                shared::failure::RetryAdvice::SameSourceLater,
                                WORKER_STOPPED,
                            )),
                        }
                    });
                drop(_write_guard);
                let _ = done.send(outcome);
            }
            Work::Prune { done } => {
                let outcome = AssertUnwindSafe(shared.prune(&key))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        warn!("Pruning the library of {} panicked", key.display());
                        PruneOutcome::Failed(WORKER_STOPPED.into())
                    });
                let _ = done.send(outcome);
            }
            Work::IndexedPaths { done } => {
                let outcome = AssertUnwindSafe(shared.indexed_paths(&key))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        warn!("Reading indexed paths of {} panicked", key.display());
                        Err(WORKER_STOPPED.into())
                    });
                let _ = done.send(outcome);
            }
            Work::RegisterInPlaceBatch {
                sources,
                mode,
                duplicates,
                done,
            } => {
                let Some(sources) = sources.checked().await else {
                    let _ = done.send(library_files_changed());
                    continue;
                };
                let outcome = AssertUnwindSafe(
                    shared.register_in_place_batch(&key, &sources, mode, duplicates),
                )
                .catch_unwind()
                .await
                .unwrap_or_else(|_| {
                    warn!("Registering batch in {} panicked", key.display());
                    ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into())
                });
                let _ = done.send(outcome);
            }
            Work::ImportInPlace {
                sources,
                mode,
                choice,
                duplicates,
                done,
            } => {
                let _write_guard = shared.folder_locks.write(&key).await;
                let outcome = AssertUnwindSafe(shared.import_in_place(
                    &key, sources, mode, &choice, duplicates,
                ))
                .catch_unwind()
                .await
                .unwrap_or_else(|_| {
                    warn!("In-place import in {} panicked", key.display());
                    ImportResult::failed(FailKind::Beets, WORKER_STOPPED.into())
                });
                drop(_write_guard);
                let _ = done.send(outcome);
            }
        }
    }
}

impl Shared {
    fn targets(&self) -> MutexGuard<'_, HashMap<PathBuf, TargetEntry>> {
        self.targets.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every staged source and file path currently referenced by a pending retry
    /// entry, a queued import job, an in-flight import job, or a sleeping ownerless
    /// lock-retry job.
    fn active_staging_paths(&self) -> HashSet<PathBuf> {
        let mut paths = self.retries.all_kept_paths();
        let targets = self.targets();
        for entry in targets.values() {
            paths.extend(entry.in_flight_paths.iter().cloned());
            for work in &entry.queue {
                if let Work::Import(waiting) = work {
                    paths.extend(waiting.job.sources.iter().cloned());
                    paths.extend(waiting.job.files.iter().cloned());
                }
            }
        }
        let delayed = self
            .delayed_ownerless_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for list in delayed.values() {
            paths.extend(list.iter().cloned());
        }
        paths
    }

    fn clear_in_flight(&self, key: &Path) {
        let mut targets = self.targets();
        if let Some(entry) = targets.get_mut(key) {
            entry.in_flight_paths.clear();
        }
    }

    /// Starts the next work on `key`, or removes the entry when none is left.
    /// Also returns the waiting rows whose position moved up.
    fn next_work(&self, key: &Path, generation: u64) -> Option<(Work, UserRows)> {
        let mut targets = self.targets();
        let entry = targets
            .get_mut(key)
            .filter(|e| e.generation == generation)?;
        entry.in_flight_paths.clear();
        let Some(next) = entry.queue.pop_front() else {
            targets.remove(key);
            return None;
        };
        // Positions count the running work, so they only move when some ran before.
        let moved_up = std::mem::replace(&mut entry.running, true);
        if let Work::Import(waiting) = &next {
            entry.in_flight_paths = waiting
                .job
                .sources
                .iter()
                .chain(waiting.job.files.iter())
                .cloned()
                .collect();
            waiting.state.send_replace(JobState::Running);
        }
        let mut moved: UserRows = Vec::new();
        for (i, item) in entry.queue.iter().enumerate() {
            let Work::Import(waiting) = item else {
                continue;
            };
            let position = i as u32 + 1;
            waiting.state.send_replace(JobState::Queued { position });
            if let (true, Some(owner)) = (moved_up, &waiting.job.owner) {
                let rows = rows_with_state(&owner.rows, DownloadState::ImportQueued(position));
                match moved.iter_mut().find(|(user, _)| *user == owner.user_id) {
                    Some((_, user_rows)) => user_rows.extend(rows),
                    None => moved.push((owner.user_id.clone(), rows)),
                }
            }
        }
        Some((next, moved))
    }

    async fn forget(&self, library: &Path, file: &Path) -> ForgetOutcome {
        match self.deps.importer().await {
            Ok(importer) => importer.forget(library, file).await,
            Err(e) => ForgetOutcome::Failed(e),
        }
    }

    async fn register_in_place(&self, library: &Path, file: &Path) -> RegisterOutcome {
        match self.deps.importer().await {
            Ok(importer) => importer.register_in_place(library, file).await,
            Err(e) => RegisterOutcome::Failed(e),
        }
    }

    async fn inspect_file(
        &self,
        library: &Path,
        file: &Path,
    ) -> Result<Option<BeetsTrackInfo>, String> {
        match self.deps.importer().await {
            Ok(importer) => importer.inspect_file(library, file).await,
            Err(e) => Err(e),
        }
    }

    async fn modify_tags(
        &self,
        library: &Path,
        file: &Path,
        edits: &TagEdits,
    ) -> Result<BeetsTrackInfo, Failure> {
        match self.deps.importer().await {
            Ok(importer) => importer.modify_tags(library, file, edits).await,
            Err(e) => Err(Failure::new(
                shared::failure::FailureCode::RetagFailed,
                shared::failure::Stage::Retag,
                shared::failure::RetryAdvice::SameSourceLater,
                e,
            )),
        }
    }

    async fn rematch_in_place(
        &self,
        library: &Path,
        sources: LibrarySources,
        mode: ImportMode,
        choice: &DriverChoice,
        pretend: bool,
    ) -> ImportResult {
        let importer = match self.deps.importer().await {
            Ok(importer) => importer,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        if !pretend {
            if let Some(issue) = crate::importer_health::refusal(importer.as_ref()).await {
                return importer.refused(issue);
            }
        }
        let Some(sources) = sources.checked().await else {
            return library_files_changed();
        };
        let isolated = if pretend {
            PendingTagEdits::default()
        } else {
            match break_hardlinks_in_sources(&sources).await {
                Ok(edits) => edits,
                Err(failure) => return failure,
            }
        };
        let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
        let result = importer
            .rematch_in_place(&refs, library, mode, choice, pretend)
            .await;
        isolated.finish_isolation(&result).await;
        result
    }

    async fn relocate_file(&self, library: &Path, file: &Path) -> Relocation {
        match self.deps.importer().await {
            Ok(importer) => importer.relocate_file(library, file).await,
            Err(e) => Relocation {
                now: vec![],
                failure: Some(Failure::new(
                    shared::failure::FailureCode::ImportBeetsFailed,
                    shared::failure::Stage::Retag,
                    shared::failure::RetryAdvice::SameSourceLater,
                    e,
                )),
            },
        }
    }

    async fn prune(&self, library: &Path) -> PruneOutcome {
        match self.deps.importer().await {
            Ok(importer) => importer.prune(library).await,
            Err(e) => PruneOutcome::Failed(e),
        }
    }

    async fn indexed_paths(&self, library: &Path) -> Result<HashSet<PathBuf>, String> {
        match self.deps.importer().await {
            Ok(importer) => importer.indexed_paths(library).await,
            Err(e) => Err(e),
        }
    }

    async fn register_in_place_batch(
        &self,
        library: &Path,
        sources: &[PathBuf],
        mode: ImportMode,
        duplicates: RegisterDuplicates,
    ) -> ImportResult {
        let importer = match self.deps.importer().await {
            Ok(importer) => importer,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        if let Some(issue) = crate::importer_health::refusal(importer.as_ref()).await {
            return importer.refused(issue);
        }
        let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
        importer
            .register_in_place_batch(&refs, library, mode, duplicates)
            .await
    }

    async fn import_in_place(
        &self,
        library: &Path,
        sources: LibrarySources,
        mode: ImportMode,
        choice: &DriverChoice,
        duplicates: DuplicateRun,
    ) -> ImportResult {
        let importer = match self.deps.importer().await {
            Ok(importer) => importer,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        if let Some(issue) = crate::importer_health::refusal(importer.as_ref()).await {
            return importer.refused(issue);
        }
        let Some(sources) = sources.checked().await else {
            return library_files_changed();
        };
        let isolated = match break_hardlinks_in_sources(&sources).await {
            Ok(edits) => edits,
            Err(failure) => return failure,
        };
        let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
        let result = importer
            .import_with_placement(
                &refs,
                library,
                mode,
                choice,
                duplicates,
                ImportPlacement::InPlaceNoMove,
            )
            .await;
        isolated.finish_isolation(&result).await;
        result
    }

    async fn execute(&self, target: &Path, job: &ImportJob) -> JobOutcome {
        let stamps = job.stamps.as_deref();
        if job.placement == ImportPlacement::Default && !job.holds_audio().await {
            return JobOutcome::of(ImportResult::nothing_to_import());
        }
        let _write_guard = if job.placement != ImportPlacement::CopyOnly {
            Some(self.folder_locks.write(target).await)
        } else {
            None
        };
        let sources: Vec<&Path> = job.driver_sources().iter().map(PathBuf::as_path).collect();
        let importer = match self.deps.importer().await {
            Ok(importer) => importer,
            Err(e) => return JobOutcome::of(ImportResult::failed(FailKind::Setup, e)),
        };
        if let Some(issue) = crate::importer_health::refusal(importer.as_ref()).await {
            return JobOutcome::of(importer.refused(issue));
        }
        let before = match job.snapshot_target {
            true => Some(audio_files_under(target).await),
            false => None,
        };
        let duplicates = match job.duplicates {
            Duplicates::AsConfigured => DuplicateRun::AsConfigured,
            Duplicates::Guarded { .. } => DuplicateRun::ReportRemovals,
            Duplicates::Archival { .. } => DuplicateRun::Replace,
            Duplicates::Skip => DuplicateRun::Skip,
            Duplicates::Replace { .. } => DuplicateRun::Replace,
        };
        if job.placement == ImportPlacement::CopyOnly {
            // A file can be replaced while another import holds this
            // library's queue. Refuse the changed input without touching it.
            if stamps.is_none() || job.file_stamps().await.as_deref() != stamps {
                let mut outcome = JobOutcome::of(ImportResult::failed(
                    FailKind::Beets,
                    source_changed().message,
                ));
                outcome.input_changed = true;
                return outcome;
            }
            if !sources.iter().any(|path| is_audio_path(path)) {
                return JobOutcome::of(ImportResult::nothing_to_import());
            }
        }
        let isolated = if job.placement == ImportPlacement::CopyOnly {
            PendingTagEdits::default()
        } else {
            if job.placement == ImportPlacement::MoveInPlace
                && (stamps.is_none() || job.file_stamps().await.as_deref() != stamps)
            {
                return JobOutcome::of(library_files_changed());
            }
            match break_hardlinks_in_sources(job.driver_sources()).await {
                Ok(edits) => edits,
                Err(failure) => return JobOutcome::of(failure),
            }
        };
        let choice = match &job.choice {
            DriverChoice::Auto => match self.deps.asked_for(job).await {
                Some(mbid) => DriverChoice::AutoFor { mbid },
                None => DriverChoice::Auto,
            },
            chosen => chosen.clone(),
        };
        let result = importer
            .import_with_placement(
                &sources,
                target,
                job.mode,
                &choice,
                duplicates,
                job.placement,
            )
            .await;
        isolated.finish_isolation(&result).await;
        drop(_write_guard);
        let removals = match &job.duplicates {
            Duplicates::Guarded { actor, origin } => Some((actor, Removals::Guarded(origin))),
            Duplicates::Archival { actor, target } => Some((actor, Removals::Archival(target))),
            Duplicates::Replace { actor, set } => Some((
                actor,
                Removals::Previewed {
                    set,
                    now: crate::oauth::now_unix(),
                },
            )),
            Duplicates::AsConfigured | Duplicates::Skip => None,
        };
        let Settled {
            result,
            replaced,
            not_replaced,
        } = match removals {
            Some((actor, removals)) if !result.removals.is_empty() => {
                // The import's own jobs want what it replaces.
                let mut exempt: Vec<String> = job
                    .owner
                    .iter()
                    .flat_map(|owner| &owner.rows)
                    .filter_map(|row| Some(row.job.as_ref()?.job.clone()))
                    .collect();
                exempt.sort();
                exempt.dedup();
                replace::settle_removals(
                    &self.deps.guard(),
                    importer.as_ref(),
                    actor,
                    removals,
                    &exempt,
                    target,
                    result,
                )
                .await
            }
            // Nothing to settle: a replacing job's previewed copies all stay.
            _ => Settled {
                result,
                replaced: vec![],
                not_replaced: replace::not_replaced(job.duplicates.replace_set(), &[]),
            },
        };
        let new_files = match before {
            Some(before) => {
                let mut new: Vec<PathBuf> = audio_files_under(target)
                    .await
                    .difference(&before)
                    .filter_map(|p| p.strip_prefix(target).ok().map(Path::to_path_buf))
                    .collect();
                new.sort();
                new
            }
            None => vec![],
        };
        JobOutcome {
            result,
            new_files,
            ran: true,
            input_changed: false,
            replaced,
            not_replaced,
            retry_in: None,
        }
    }

    /// Records the dropped slots of kept imports as dismissed.
    fn dismiss(&self, slots: Vec<JobSlot>) {
        if !slots.is_empty() {
            self.deps.record(JobEvent::Dismiss(slots));
        }
    }

    /// `RetryStore::record`, with what it let go told to the ledger and to the listener. Under the
    /// emit lock, so that no newer row of the same item is overwritten. Returns the evicted jobs,
    /// whose files `cleanup_evicted` deletes.
    async fn keep(&self, job: &Arc<ImportJob>, keep: bool) -> Vec<Arc<ImportJob>> {
        let Recorded { dropped, evicted, ended } = self.retries.record(job, keep);
        self.dismiss(dropped);
        if let Some(owner) = job.owner.as_ref().filter(|_| !ended.is_empty()) {
            warn!(
                "{} kept imports of user {} made room for a newer one",
                evicted.len(),
                owner.user_id
            );
            self.deps.emit(&owner.user_id, DownloadEvent::Progress(ended)).await;
        }
        evicted
    }

    /// Deletes staged files belonging to whole jobs evicted by `MAX_JOBS_PER_USER`,
    /// skipping any path still referenced by a remaining kept, queued, or in-flight job.
    pub(super) async fn cleanup_evicted(&self, evicted: Vec<Arc<ImportJob>>) {
        if evicted.is_empty() {
            return;
        }
        let still_active = self.active_staging_paths();
        for job in evicted {
            let Some(root) = &job.cleanup_root else {
                continue;
            };
            let to_delete: Vec<PathBuf> = job
                .files
                .iter()
                .filter(|path| !still_active.contains(*path))
                .cloned()
                .collect();
            if to_delete.is_empty() {
                continue;
            }
            for (path, e) in job.discard_staged(&to_delete, root).await {
                if e.kind() != std::io::ErrorKind::NotFound {
                    warn!(
                        "Could not delete evicted staged file {}: {e}",
                        path.display()
                    );
                }
            }
        }
    }

    /// Ends `job`, imported into `library` (its canonical target): settles the
    /// ledger and emits row updates, keeps skipped/failed (or partial-import
    /// remaining) jobs for retry, deletes `CopyOnly` staged files only after
    /// `ImportDone` commits, and schedules the run the queue makes by itself.
    async fn finish(
        self: &Arc<Self>,
        library: &Path,
        job: &ImportJob,
        mut outcome: JobOutcome,
        state: &watch::Sender<JobState>,
    ) {
        match &outcome.result.outcome {
            ImportOutcome::Imported { .. } => {
                info!(
                    "Imported {:?} into {}: {}",
                    job.sources,
                    job.target.display(),
                    outcome.result
                )
            }
            _ => warn!(
                "Import of {:?} into {}: {}",
                job.sources,
                job.target.display(),
                outcome.result
            ),
        }
        let partial = partial_files(job, &outcome.result);
        let keep = !outcome.input_changed && keeps_retry(&outcome.result.outcome, &job.duplicates);
        // Only a kept job with rows is run again from the retry store.
        let again = (keep && job.owner.is_some())
            .then(|| (self.waits).next(&outcome.result.outcome, job.automatic_runs))
            .flatten();
        outcome.retry_in = again.map(|(wait, _)| wait);
        // An automatic run of the importer finds what can be picked. A chosen
        // run keeps it, so a pick that failed still offers the others, and so
        // does a run the importer never got (broken, unavailable, panicked).
        let mut choices = match (&job.choice, outcome.ran) {
            (DriverChoice::Auto, true) => outcome.result.choices.clone().map(Arc::new),
            _ => job.choices.clone(),
        };
        if matches!(
            outcome.result.outcome,
            ImportOutcome::Failed {
                kind: FailKind::AsIsMissingTags,
                ..
            }
        ) {
            let mut updated = choices.as_deref().cloned().unwrap_or(MatchChoices {
                kind: match job.mode {
                    ImportMode::Album => shared::download::MatchKind::Album,
                    ImportMode::Singleton => shared::download::MatchKind::Track,
                },
                candidates: vec![],
                missing_tags: true,
                job: None,
                files: None,
            });
            updated.missing_tags = true;
            choices = Some(Arc::new(updated));
        }
        let last_run = match outcome.ran {
            true => Some(Arc::new(last_run(job, &outcome.result))),
            false => job.last_run.clone(),
        };
        let untold = (job.owner.as_ref()).and_then(|owner| {
            let slots = owner.rows.iter().filter_map(|row| row.job.as_ref());
            self.deps
                .untold(slots.map(|slot| slot.job.clone()).collect())
        });

        if let Some((imported_files, remaining_files)) = partial {
            let originals = job.originals();
            let stamps_for = |files: &[PathBuf]| -> Option<Vec<FileStamp>> {
                files.iter().map(|p| originals.get(p).copied()).collect()
            };
            let remaining_sources = sources_for_remaining(job, &remaining_files, &imported_files);
            let has_remaining = !remaining_files.is_empty() || job.holds_audio().await;
            let mut last_run = last_run;
            if let Some(run) = &mut last_run {
                let remaining = canonical_path_set(&remaining_files);
                Arc::make_mut(run)
                    .files
                    .retain(|file| path_in_set(&file.path, &remaining));
            }

            // If tracked files match rows 1-to-1 and partitioned cleanly, settle
            // imported rows as Imported/Indexing and skipped rows as ImportSkipped/NeedsDecision.
            let partitioned_rows = job.owner.as_ref().and_then(|owner| {
                if job.files.len() != owner.rows.len()
                    || imported_files.is_empty()
                    || remaining_files.is_empty()
                {
                    return None;
                }
                let imported_set: HashSet<&PathBuf> = imported_files.iter().collect();
                let mut imp_rows = Vec::new();
                let mut skip_rows = Vec::new();
                for (file, row) in job.files.iter().zip(owner.rows.iter()) {
                    if imported_set.contains(file) {
                        imp_rows.push(row.clone());
                    } else {
                        skip_rows.push(row.clone());
                    }
                }
                (!imp_rows.is_empty() && !skip_rows.is_empty())
                    .then_some((owner.user_id.clone(), imp_rows, skip_rows))
            });

            let copy_only_partial_cleanup = job.cleanup_root.is_some()
                && job.placement == ImportPlacement::CopyOnly
                && !imported_files.is_empty();

            let (mut evicted, deferred_emit, deferred_kept, scan_user) = {
                let _emit = self.emit_lock.lock().await;
                let mut deferred_emit: Option<(UserId, Vec<DownloadProgress>)> = None;
                let mut deferred_kept: Option<Arc<ImportJob>> = None;
                let mut scan_user: Option<UserId> = None;
                let evicted = if let Some((user_id, imp_rows, skip_rows)) = partitioned_rows {
                    let settled_job = ImportJob {
                        stamps: stamps_for(&imported_files),
                        files: imported_files.clone(),
                        owner: Some(JobOwner {
                            user_id: user_id.clone(),
                            rows: imp_rows.clone(),
                        }),
                        choices: None,
                        last_run: last_run.clone(),
                        ..job.clone()
                    };
                    let kept_job = Arc::new(ImportJob {
                        sources: remaining_sources,
                        stamps: stamps_for(&remaining_files),
                        files: remaining_files.clone(),
                        owner: Some(JobOwner {
                            user_id: user_id.clone(),
                            rows: skip_rows.clone(),
                        }),
                        choices,
                        last_run,
                        ..job.clone()
                    });
                    // Clear old retry entries for the already-imported rows.
                    let mut evicted = self.keep(&Arc::new(settled_job.clone()), false).await;

                    let done_imp_rows = rows_for_done(&imp_rows, &settled_job, &outcome);
                    if let Some(import) = settled_job.stored() {
                        let done = ledger_end(
                            library,
                            import,
                            done_imp_rows.clone(),
                            &outcome,
                            item_slots(job, &outcome.result),
                            false,
                        );
                        self.deps.record(JobEvent::ImportDone(Box::new(done)));
                    }

                    let done_skip_rows = partial_skipped_rows(&skip_rows, &kept_job, &outcome);
                    if let Some(import) = kept_job.stored() {
                        let skip_done = ImportDone {
                            import,
                            rows: done_skip_rows.clone(),
                            next: ledger::JobState::NeedsDecision,
                            index: None,
                            results: vec![],
                        };
                        self.deps.record(JobEvent::ImportDone(Box::new(skip_done)));
                    }

                    let mut all_rows = done_imp_rows;
                    all_rows.extend(done_skip_rows);
                    if copy_only_partial_cleanup {
                        // Defer inserting kept_job into retries until CopyOnly cleanup completes
                        // (under the second emit_lock alongside deferred_emit) so a fast retry
                        // cannot race ahead and get overwritten by stale ImportSkipped rows.
                        deferred_kept = Some(kept_job);
                        deferred_emit = Some((user_id, all_rows));
                    } else {
                        evicted.extend(self.keep(&kept_job, has_remaining).await);
                        self.deps
                            .emit(&user_id, DownloadEvent::Progress(all_rows))
                            .await;
                    }
                    evicted
                } else {
                    let files = if remaining_files.is_empty() {
                        job.files.clone()
                    } else {
                        remaining_files.clone()
                    };
                    let kept_job = Arc::new(ImportJob {
                        sources: remaining_sources,
                        stamps: stamps_for(&files),
                        files,
                        choices,
                        last_run,
                        ..job.clone()
                    });
                    let evicted = if copy_only_partial_cleanup {
                        deferred_kept = Some(kept_job.clone());
                        Vec::new()
                    } else {
                        self.keep(&kept_job, has_remaining).await
                    };
                    if let Some(owner) = &kept_job.owner {
                        let rows = if has_remaining {
                            partial_skipped_rows(&owner.rows, &kept_job, &outcome)
                        } else {
                            rows_for_done(&owner.rows, &kept_job, &outcome)
                        };
                        if let Some(import) = kept_job.stored() {
                            // Keep slots non-terminal (NeedsDecision) with kept_job.stored()
                            // whenever skipped files remain so retries survive restart and stay
                            // protected from the orphan reaper, while still recording IndexWait
                            // and triggering a Navidrome scan for the imported items.
                            let mut done = ledger_end(
                                library,
                                import,
                                rows.clone(),
                                &outcome,
                                item_slots(job, &outcome.result),
                                has_remaining,
                            );
                            if has_remaining {
                                done.next = ledger::JobState::NeedsDecision;
                                if done.index.is_some() {
                                    scan_user = Some(owner.user_id.clone());
                                }
                            }
                            self.deps.record(JobEvent::ImportDone(Box::new(done)));
                        }
                        if copy_only_partial_cleanup {
                            deferred_emit = Some((owner.user_id.clone(), rows));
                        } else {
                            self.deps
                                .emit(&owner.user_id, DownloadEvent::Progress(rows))
                                .await;
                        }
                    }
                    evicted
                };
                (evicted, deferred_emit, deferred_kept, scan_user)
            };

            if let Some(user) = scan_user {
                self.deps.trigger_scan(&user);
            }
            self.deps.ledger_applied().await;
            if let Some(root) = &job.cleanup_root {
                if job.placement == ImportPlacement::CopyOnly && !imported_files.is_empty() {
                    for (path, e) in
                        discard_files_with_stamps(&imported_files, root, Some(&originals)).await
                    {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            warn!(
                                "Could not delete already-imported staged file {}: {e}",
                                path.display()
                            );
                        }
                    }
                }
            }
            if deferred_kept.is_some() || deferred_emit.is_some() {
                let _emit = self.emit_lock.lock().await;
                if let Some(kept_job) = deferred_kept {
                    evicted.extend(self.keep(&kept_job, has_remaining).await);
                }
                if let Some((user_id, rows)) = deferred_emit {
                    self.deps
                        .emit(&user_id, DownloadEvent::Progress(rows))
                        .await;
                }
            }
            drop(untold);
            self.cleanup_evicted(evicted).await;
            self.clear_in_flight(library);
            state.send_replace(JobState::Done(Box::new(outcome)));
            return;
        }

        let job = Arc::new(ImportJob {
            choices,
            last_run,
            automatic_runs: again.map_or(job.automatic_runs, |(_, runs)| runs),
            ..job.clone()
        });
        let copy_only_imported = job.cleanup_root.is_some()
            && job.placement == ImportPlacement::CopyOnly
            && matches!(outcome.result.outcome, ImportOutcome::Imported { .. });
        // Stored before the rows go out, so their Retry button always finds
        // it, and under the lock, so the ledger hears what the store did in
        // the order the store did it. For CopyOnly successful imports, staged
        // files are deleted (after ImportDone commits) BEFORE emitting
        // DownloadState::Imported so callers never observe stale staging files.
        let (evicted, deferred_emit) = {
            let _emit = self.emit_lock.lock().await;
            let evicted = self.keep(&job, keep).await;
            let mut deferred_emit = None;
            if let Some(owner) = &job.owner {
                let rows = rows_for_done(&owner.rows, &job, &outcome);
                if let Some(import) = job.stored() {
                    let slots = item_slots(&job, &outcome.result);
                    let done = ledger_end(library, import, rows.clone(), &outcome, slots, keep);
                    self.deps.record(JobEvent::ImportDone(Box::new(done)));
                }
                if copy_only_imported {
                    deferred_emit = Some((owner.user_id.clone(), rows));
                } else {
                    self.deps
                        .emit(&owner.user_id, DownloadEvent::Progress(rows))
                        .await;
                }
            }
            (evicted, deferred_emit)
        };

        // Every owned download job has a cleanup root (`process::import_job`). A promote has
        // none: with Skip, its staged file stays where it is and the track goes back to pending.
        if let Some(root) = &job.cleanup_root {
            if skipped_duplicate(&outcome.result.outcome, &job.duplicates) {
                // No retry imports what the library has: the copy is Soulful's own download.
                for (path, e) in job.discard_staged(&job.files, root).await {
                    warn!("Could not delete the duplicate {}: {e}", path.display());
                }
            } else if copy_only_imported {
                // Crash-safe CopyOnly: wait until ImportDone commits to SQLite,
                // delete staged download files, and ONLY THEN emit Imported.
                self.deps.ledger_applied().await;
                for (path, e) in job.discard_staged(&job.files, root).await {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        warn!(
                            "Could not delete staged file {} after import: {e}",
                            path.display()
                        );
                    }
                }
                prune_source_ancestors(&job, root).await;
                if let Some((user_id, rows)) = deferred_emit {
                    let _emit = self.emit_lock.lock().await;
                    self.deps
                        .emit(&user_id, DownloadEvent::Progress(rows))
                        .await;
                }
            } else {
                // beets moves the files out but leaves their folders behind.
                prune_source_ancestors(&job, root).await;
            }
        }
        drop(untold);
        self.cleanup_evicted(evicted).await;
        if let Some(wait) = outcome.retry_in {
            let queue = ImportQueue {
                shared: self.clone(),
            };
            queue.retry_later(job.clone(), wait);
        }
        self.clear_in_flight(library);
        state.send_replace(JobState::Done(Box::new(outcome)));
    }
}

async fn prune_source_ancestors(job: &ImportJob, root: &Path) {
    for source in &job.sources {
        let dir = match job.mode {
            ImportMode::Album => Some(source.as_path()),
            ImportMode::Singleton => source.parent(),
        };
        if let Some(dir) = dir {
            let _ = crate::server_fns::cleanup_empty_ancestors(dir, root).await;
        }
    }
}

/// Builds UI rows for the skipped portion of a partial multi-task import so the
/// user sees the partial warning and can open Match Picker for the remaining files.
fn partial_skipped_rows(
    rows: &[DownloadProgress],
    kept_job: &ImportJob,
    done: &JobOutcome,
) -> Vec<DownloadProgress> {
    let text = if soulbeet::beets::is_partial_import(&done.result) {
        done.result.to_string()
    } else {
        "This track was left out of the album. You can import it separately.".to_string()
    };
    let local_path = kept_job.sources.first().and_then(|source| {
        let dir = match kept_job.mode {
            ImportMode::Album => Some(source.as_path()),
            ImportMode::Singleton => source.parent(),
        }?;
        Some(dir.to_string_lossy().into_owned())
    });
    let output = (!done.result.output_tail.is_empty()).then(|| done.result.output_tail.clone());
    let candidates = kept_job
        .choices
        .as_deref()
        .map(|c| u32::try_from(c.candidates.len()).unwrap_or(u32::MAX));
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            DownloadProgress {
                state: DownloadState::ImportSkipped,
                error: Some(text.clone()),
                failure: None,
                skip: Some(shared::download::SkipKind::NoMatch { candidates }),
                retryable: true,
                ..row.clone()
            }
            .with_import_details(local_path.clone(), output.clone().filter(|_| i == 0))
        })
        .collect()
}

fn canonical_path_set(paths: &[PathBuf]) -> HashSet<PathBuf> {
    let mut set = HashSet::with_capacity(paths.len() * 2);
    for path in paths {
        set.insert(path.clone());
        if let Ok(canon) = std::fs::canonicalize(path) {
            set.insert(canon);
        }
    }
    set
}

fn path_in_set(file: &Path, set: &HashSet<PathBuf>) -> bool {
    if set.is_empty() {
        return false;
    }
    if set.contains(file) {
        return true;
    }
    std::fs::canonicalize(file)
        .ok()
        .is_some_and(|canon| set.contains(&canon))
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// A successful album task may omit tracks. With an explicit source report,
/// only confirmed files can be removed from a downloaded album. An unreadable
/// track may be absent from both lists.
fn partial_files(job: &ImportJob, result: &ImportResult) -> Option<(Vec<PathBuf>, Vec<PathBuf>)> {
    let items = match &result.outcome {
        ImportOutcome::Imported { items, .. } => items.as_slice(),
        _ => return None,
    };
    if job.placement == ImportPlacement::CopyOnly
        && job.owner.is_some()
        && (!result.imported_source_paths.is_empty() || !result.skipped_source_paths.is_empty())
    {
        let imported = canonical_path_set(&result.imported_source_paths);
        let skipped = canonical_path_set(&result.skipped_source_paths);
        let (confirmed, remaining): (Vec<_>, Vec<_>) = job.files.iter().cloned().partition(|p| {
            path_in_set(p, &imported) && !path_in_set(p, &skipped)
        });
        return (!remaining.is_empty()).then_some((confirmed, remaining));
    }
    if !soulbeet::beets::is_partial_import(result) {
        return None;
    }
    let mut imported = Vec::new();
    let mut remaining = Vec::new();
    let mut existing = Vec::new();

    for file in &job.files {
        if !file.exists() {
            // In move mode, beets already moved this file out of staging.
            imported.push(file.clone());
        } else {
            existing.push(file.clone());
        }
    }

    if !existing.is_empty() {
        let mut matched_existing = Vec::new();
        let mut unmatched_existing = Vec::new();
        if !result.imported_source_paths.is_empty() || !result.skipped_source_paths.is_empty() {
            let imported_set = canonical_path_set(&result.imported_source_paths);
            let skipped_set = canonical_path_set(&result.skipped_source_paths);
            for file in &existing {
                if path_in_set(file, &imported_set) && !path_in_set(file, &skipped_set) {
                    matched_existing.push(file.clone());
                } else {
                    unmatched_existing.push(file.clone());
                }
            }
        } else {
            for file in &existing {
                if file_matches_imported(file, &existing, &result.files, items) {
                    matched_existing.push(file.clone());
                } else {
                    unmatched_existing.push(file.clone());
                }
            }
        }
        // Only treat matched_existing as imported when at least one existing
        // file remains skipped (otherwise keep all existing files safe).
        if !matched_existing.is_empty() && !unmatched_existing.is_empty() {
            imported.extend(matched_existing);
            remaining.extend(unmatched_existing);
        } else {
            remaining.extend(existing);
        }
    }

    Some((imported, remaining))
}

fn norm_meta(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn file_matches_imported(
    file: &Path,
    existing_files: &[PathBuf],
    source_files: &[SourceFile],
    items: &[soulbeet::ImportedItem],
) -> bool {
    if items.is_empty() {
        return false;
    }
    let file_name = file.file_name().and_then(|n| n.to_str());
    let existing_same_name = file_name.map_or(0, |name| {
        existing_files
            .iter()
            .filter(|p| p.file_name().and_then(|n| n.to_str()) == Some(name))
            .count()
    });
    // Pass 1: exact (or canonical) source path match.
    let exact_source = source_files.iter().find(|sf| same_path(&sf.path, file));
    // Pass 2: unique basename fallback only when neither source_files nor existing_files
    // has multiple files sharing this basename (e.g. never conflate CD1/01.flac and CD2/01.flac).
    let source = exact_source.or_else(|| {
        let name = file_name?;
        if existing_same_name > 1 {
            return None;
        }
        let mut by_name = source_files
            .iter()
            .filter(|sf| sf.path.file_name().and_then(|n| n.to_str()) == Some(name));
        let first = by_name.next()?;
        if by_name.next().is_some() {
            return None;
        }
        Some(first)
    });
    if let Some(sf) = source {
        let sf_artist = norm_meta(&sf.artist);
        let sf_title = norm_meta(&sf.title);
        if !sf_title.is_empty()
            && items.iter().any(|item| {
                norm_meta(&item.title) == sf_title
                    && (sf_artist.is_empty() || norm_meta(&item.artist) == sf_artist)
            })
        {
            return true;
        }
    }
    if existing_same_name > 1 {
        return false;
    }
    let file_stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .map(norm_meta)
        .unwrap_or_default();
    if !file_stem.is_empty() {
        return items.iter().any(|item| {
            let item_title = norm_meta(&item.title);
            let item_stem = item
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(norm_meta)
                .unwrap_or_default();
            (!item_stem.is_empty() && item_stem == file_stem)
                || (!item_title.is_empty() && file_stem == item_title)
        });
    }
    false
}

/// Computes `sources` for the remaining skipped files of a partial multi-task import.
fn sources_for_remaining(
    job: &ImportJob,
    remaining_files: &[PathBuf],
    imported_files: &[PathBuf],
) -> Vec<PathBuf> {
    if remaining_files.is_empty() {
        return job.sources.clone();
    }
    if job.mode == ImportMode::Singleton {
        return remaining_files.to_vec();
    }
    let imported_parents: HashSet<&Path> = imported_files
        .iter()
        .filter_map(|p| p.parent())
        .collect();
    let mut remaining_parents: Vec<PathBuf> = Vec::new();
    for file in remaining_files {
        if let Some(parent) = file.parent() {
            if !remaining_parents.iter().any(|p| p == parent) {
                remaining_parents.push(parent.to_path_buf());
            }
        }
    }
    // If skipped files live in distinct subdirectory(ies) from imported files
    // (for example, CD2 skipped while CD1 imported), point sources directly at
    // the skipped subdirectory(ies).
    if !remaining_parents.is_empty()
        && remaining_parents
            .iter()
            .all(|p| !imported_parents.contains(p.as_path()))
    {
        return remaining_parents;
    }
    job.sources.clone()
}

/// What a run of `job` that ended with `result` knew: its tasks and output, and the files an
/// automatic run read, which a chosen run (beets reads no files for it) keeps from before.
fn last_run(job: &ImportJob, result: &ImportResult) -> KeptRun {
    let (files, files_left_out) = match (&job.choice, &job.last_run) {
        (DriverChoice::Auto, _) => {
            let left_out = result.files.len().saturating_sub(KEPT_FILES_MAX);
            let kept = result.files.iter().take(KEPT_FILES_MAX).cloned().collect();
            (kept, u32::try_from(left_out).unwrap_or(u32::MAX))
        }
        (_, Some(before)) => (before.files.clone(), before.files_left_out),
        (_, None) => (Vec::new(), 0),
    };
    KeptRun {
        tasks: result.tasks,
        output_tail: result.output_tail.clone(),
        files,
        files_left_out,
    }
}

/// The slot of `job` each item of `result` is the file of, in the items' order. None unless beets
/// names a file of its own among the job's for every item.
fn item_slots(job: &ImportJob, result: &ImportResult) -> Option<Vec<JobSlot>> {
    let ImportOutcome::Imported { items, .. } = &result.outcome else {
        return None;
    };
    let rows = &job.owner.as_ref()?.rows;
    let named = result.imported_source_paths.len();
    if items.is_empty() || named != items.len() || rows.len() != job.files.len() {
        return None;
    }
    let mut files: HashMap<PathBuf, JobSlot> = (job.files.iter().zip(rows))
        .filter_map(|(file, row)| Some((where_it_was(file), row.job.clone()?)))
        .collect();
    (result.imported_source_paths.iter())
        .map(|file| files.remove(&where_it_was(file)))
        .collect()
}

/// `file` without the links of its folder, or as it is when the folder is gone. beets may have moved
/// the file itself.
fn where_it_was(file: &Path) -> PathBuf {
    let folder = file
        .parent()
        .and_then(|dir| std::fs::canonicalize(dir).ok());
    match (folder, file.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => file.to_path_buf(),
    }
}

/// How `import` ended for the ledger, its `rows` sent: the state its slots go
/// to after `done`'s outcome, kept for a retry when `keep`, the index wait of an
/// import into `library`, and each slot's result, an imported one with what the run
/// replaced and, in `slots`, whose file each of its items is.
fn ledger_end(
    library: &Path,
    import: StoredImport,
    rows: Vec<DownloadProgress>,
    done: &JobOutcome,
    slots: Option<Vec<JobSlot>>,
    keep: bool,
) -> ImportDone {
    let outcome = &done.result.outcome;
    let (next, index) = match (outcome, import.sources.first()) {
        // An import that ran had a source.
        (ImportOutcome::Imported { items, .. }, Some(first))
            if rows::waits_for_index(outcome, &import.sources) =>
        {
            (
                ledger::JobState::Indexing,
                Some(IndexWait {
                    import: first.display().to_string(),
                    library: library.to_path_buf(),
                    items: items.clone(),
                    since: chrono::Utc::now().timestamp(),
                    baseline: None,
                    checked: None,
                }),
            )
        }
        // beets left no report of what it imported (D14).
        (ImportOutcome::Imported { .. }, _) => (ledger::JobState::Done, None),
        _ if keep => (ledger::JobState::NeedsDecision, None),
        _ => (ledger::JobState::Failed, None),
    };
    let results = match outcome {
        ImportOutcome::Imported {
            untagged, items, ..
        } => import
            .rows
            .iter()
            .map(|(slot, _)| {
                let result = SlotResult::Imported {
                    applied: items.clone(),
                    untagged: *untagged,
                    listed: None,
                    replaced: done.replaced.clone(),
                    not_replaced: done.not_replaced.clone(),
                    slots: slots.clone(),
                };
                (slot.clone(), result)
            })
            .collect(),
        // Only a duplicate that is not kept ends with what the library has.
        ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { existing }) if !keep => import
            .rows
            .iter()
            .map(|(slot, _)| {
                let existing = existing.clone();
                (slot.clone(), SlotResult::AlreadyInLibrary { existing })
            })
            .collect(),
        _ => vec![],
    };
    ImportDone {
        import,
        rows,
        next,
        index,
        results,
    }
}

/// Audio files under `dir`, recursively, without following symlinked folders.
async fn audio_files_under(dir: &Path) -> HashSet<PathBuf> {
    let mut files = HashSet::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            match entry.file_type().await {
                Ok(kind) if kind.is_dir() => dirs.push(path),
                Ok(_) if is_audio_path(&path) => {
                    files.insert(path);
                }
                _ => {}
            }
        }
    }
    files
}

/// The key a library is queued under: `..`, relative paths and symlinks
/// would otherwise give one library several queues.
pub async fn canonical_target(target: &Path) -> std::io::Result<PathBuf> {
    tokio::fs::create_dir_all(target).await?;
    tokio::fs::canonicalize(target).await
}

/// The key of the library folder `library`, which must exist: it is not created.
async fn existing_key(library: &Path) -> Result<PathBuf, String> {
    tokio::fs::canonicalize(library)
        .await
        .map_err(|e| format!("Could not resolve {}: {e}", library.display()))
}

/// Breaks shared hardlinks (`st_nlink > 1`) on every audio file among `sources`
/// (recursing into album directories without following symlinks) before in-place mutations.
async fn break_hardlinks_in_sources(sources: &[PathBuf]) -> Result<PendingTagEdits, ImportResult> {
    let files = if sources.iter().all(|p| is_audio_path(p)) {
        // Never reinterpret a selected file as an album if its path was
        // replaced by a directory during the queue wait.
        sources.to_vec()
    } else {
        let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
        collect_audio_files(&refs).await
    };
    tokio::task::spawn_blocking(move || PendingTagEdits::isolate_shared(&files))
        .await
        .map_err(std::io::Error::other)
        .and_then(|result| result)
        .map_err(|e| {
            ImportResult::failed(
                FailKind::Beets,
                format!("Could not isolate shared file before import: {e}"),
            )
        })
}

/// Imports one file into a library folder and waits for it (promote), treating an earlier
/// copy by `duplicates`. Ok when the file imported, its warnings logged since no row shows
/// them, else the outcome's failure.
pub async fn import_to_library(
    src: &Path,
    target: &Path,
    duplicates: Duplicates,
) -> Result<Option<PathBuf>, Failure> {
    let outcome = IMPORT_QUEUE
        .submit(ImportJob {
            stamps: None,
            sources: vec![src.to_path_buf()],
            files: vec![src.to_path_buf()],
            target: target.to_path_buf(),
            mode: ImportMode::Singleton,
            owner: None,
            snapshot_target: false,
            cleanup_root: None,
            choice: DriverChoice::Auto,
            choices: None,
            duplicates,
            last_run: None,
            automatic_runs: Default::default(),
            placement: ImportPlacement::Default,
        })
        .await
        .wait()
        .await;
    if let Some(failure) = import_failure(&outcome.result) {
        return Err(failure);
    }
    if let ImportOutcome::Imported { warnings, items, .. } = &outcome.result.outcome {
        for note in warnings {
            warn!(
                "Promote of {} into {}: {note}",
                src.display(),
                target.display()
            );
        }
        if let [item] = items.as_slice() {
            return Ok(Some(target.join(&item.path)));
        }
    }
    Ok(None)
}

struct LiveDeps;

#[async_trait]
impl QueueDeps for LiveDeps {
    async fn importer(&self) -> Result<Arc<dyn MusicImporter>, String> {
        crate::services::music_importer(None).await
    }

    async fn emit(&self, user: &UserId, event: DownloadEvent) {
        crate::globals::send_user_event(user, event).await;
    }

    fn record(&self, event: JobEvent) {
        ledger::LEDGER.record(event);
    }

    async fn ledger_applied(&self) {
        let _ = ledger::LEDGER.applied().await;
    }

    fn untold(&self, jobs: HashSet<String>) -> Option<Untold> {
        Some(ledger::LEDGER.untold(jobs))
    }

    fn trigger_scan(&self, user: &UserId) {
        crate::core::library_import::runner::trigger_navidrome_scan_best_effort(
            crate::db::DB.clone(),
            Arc::new(crate::core::index::ServerNavidrome),
            user.clone(),
        );
    }

    async fn asked_for(&self, job: &ImportJob) -> Option<String> {
        asked::asked_for(&crate::db::DB, job).await
    }

    async fn library_of(&self, job: &ImportJob) -> Option<PathBuf> {
        asked::library_of(&crate::db::DB, job).await
    }

    fn guard(&self) -> Guard<'_> {
        Guard::live()
    }
}

pub static IMPORT_QUEUE: LazyLock<ImportQueue> =
    LazyLock::new(|| ImportQueue::new(Arc::new(LiveDeps)));

#[cfg(test)]
mod tests {
    use super::choice::{files_gone, nothing_to_retry};
    use super::test_support::{
        alice, bob, broken, candidate, imported, no_match, row, track_choices, RecordingDeps,
        StubImporter,
    };
    use super::*;
    use crate::core::delete_guard::test_support::{library_verdict, wanted, Library};
    use crate::core::deletion::REPLACE_CONSENT_SECS;
    use crate::ledger::ReplacementOutcome;
    use shared::download::{DownloadState, ImportChoice, JobSlot};
    use soulbeet::{
        ForgetOutcome, ImportOutcome, ImportedItem, PruneOutcome, SkipReason, SourceFile, TaskCount,
    };
    use std::time::Duration;

    pub(super) fn queue(
        stub: StubImporter,
    ) -> (ImportQueue, Arc<StubImporter>, Arc<RecordingDeps>) {
        let stub = Arc::new(stub);
        let deps = RecordingDeps::new(stub.clone());
        (ImportQueue::new(deps.clone()), stub, deps)
    }

    /// An empty file at `dir/name`, parents created.
    pub(super) fn file(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"").unwrap();
        path
    }

    pub(super) fn job(source: PathBuf, target: &Path) -> ImportJob {
        ImportJob {
            stamps: None,
            sources: vec![source.clone()],
            files: vec![source],
            target: target.to_path_buf(),
            mode: ImportMode::Singleton,
            owner: None,
            snapshot_target: false,
            cleanup_root: None,
            choice: DriverChoice::Auto,
            choices: None,
            duplicates: Duplicates::AsConfigured,
            last_run: None,
            automatic_runs: Default::default(),
            placement: ImportPlacement::Default,
        }
    }

    /// `job` reporting to `user` through a row per item, row `i` in slot `i` of job "j1".
    pub(super) fn owned(mut job: ImportJob, user: &UserId, items: &[&str]) -> ImportJob {
        job.owner = Some(JobOwner {
            user_id: user.clone(),
            rows: items
                .iter()
                .zip(0..)
                .map(|(item, slot)| {
                    row(item).with_job(JobSlot {
                        job: "j1".into(),
                        slot,
                    })
                })
                .collect(),
        });
        job
    }

    pub(super) async fn finish(handle: ImportHandle) -> JobOutcome {
        tokio::time::timeout(Duration::from_secs(10), handle.wait())
            .await
            .expect("job never finished")
    }

    fn is_imported(outcome: &JobOutcome) -> bool {
        matches!(outcome.result.outcome, ImportOutcome::Imported { .. })
    }

    #[tokio::test]
    async fn jobs_on_one_target_run_one_at_a_time_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let (queue, stub, _) = queue(StubImporter::new().with_delay(Duration::from_millis(30)));
        let sources: Vec<PathBuf> = (0..3)
            .map(|i| file(tmp.path(), &format!("dl/{i}.flac")))
            .collect();

        let mut handles = vec![];
        for source in &sources {
            handles.push(queue.submit(job(source.clone(), &lib)).await);
        }
        for handle in handles {
            assert!(is_imported(&finish(handle).await));
        }

        let order: Vec<PathBuf> = stub.seen().into_iter().map(|(s, _)| s[0].clone()).collect();
        assert_eq!(order, sources);
        assert_eq!(stub.max_active(), 1);
    }

    #[tokio::test]
    async fn library_imports_report_removals_and_staging_imports_keep_beets_handling() {
        let stub = Arc::new(StubImporter::new());
        let lib = Library::new().await;
        let queue = ImportQueue::new(RecordingDeps::with_guard(
            stub.clone(),
            lib.db.clone(),
            lib.fake.clone(),
        ));
        let dir = tempfile::tempdir().unwrap();
        let src = file(dir.path(), "in/01.flac");
        for duplicates in [
            Duplicates::Guarded {
                actor: lib.alice(),
                origin: Origin::Ui,
            },
            Duplicates::AsConfigured,
        ] {
            finish(
                queue
                    .submit(ImportJob {
                        duplicates,
                        ..job(src.clone(), &dir.path().join("lib"))
                    })
                    .await,
            )
            .await;
        }
        assert_eq!(
            stub.duplicate_runs(),
            vec![DuplicateRun::ReportRemovals, DuplicateRun::AsConfigured]
        );
    }

    /// The import's own job wants the track it replaces, and does not keep it.
    #[tokio::test]
    async fn a_library_import_settles_its_removals_for_the_jobs_it_works_for() {
        let stub = Arc::new(StubImporter::new());
        let lib = Library::new().await;
        lib.job(
            "j1",
            "alice-music",
            "importing",
            wanted("Marrow Choir", "O Holy Night", None),
        )
        .await;
        let queue = ImportQueue::new(RecordingDeps::with_guard(
            stub.clone(),
            lib.db.clone(),
            lib.fake.clone(),
        ));
        let dir = tempfile::tempdir().unwrap();
        let target = lib.root.join("music/alice");
        stub.script(ImportResult {
            removals: vec![soulbeet::WantedRemoval {
                existing: vec![soulbeet::ImportedItem {
                    path: "A/x.flac".into(),
                    recording_mbid: None,
                    artist: "Marrow Choir".into(),
                    title: "O Holy Night".into(),
                    album: "Winter Songs".into(),
                    beets_id: None,
                    release_mbid: None,
                    match_per_mille: None,
                }],
                imported: vec![(7, "Zzqx Artist/a.flac".into())],
            }],
            ..imported()
        });
        let guarded = ImportJob {
            duplicates: Duplicates::Guarded {
                actor: lib.alice(),
                origin: Origin::Ui,
            },
            ..owned(
                job(file(dir.path(), "in/01.flac"), &target),
                &lib.alice(),
                &["a"],
            )
        };
        let outcome = finish(queue.submit(guarded).await).await;
        let ImportOutcome::Imported { warnings, .. } = outcome.result.outcome else {
            panic!("{:?}", outcome.result)
        };
        assert_eq!(
            warnings,
            vec!["replaced the library's earlier copy A/x.flac".to_string()]
        );
        assert!(!target.join("A/x.flac").exists());
        assert_eq!(
            stub.relocations(),
            vec![(std::fs::canonicalize(&target).unwrap(), vec![7])]
        );
    }

    /// The earlier item `A/x.flac` the library holds of "O Holy Night", as beets reports it.
    fn holy_night() -> ImportedItem {
        ImportedItem {
            path: "A/x.flac".into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        }
    }

    #[tokio::test]
    async fn a_replacing_job_runs_beets_with_replace_and_survives_a_restart() {
        let stub = Arc::new(StubImporter::new());
        let lib = Library::new().await;
        lib.app("g1", "alice", true).await;
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        let set = ReplaceSet {
            grant_id: "g1".into(),
            files: vec![checked.previewed()],
            expires_at: crate::oauth::now_unix() + REPLACE_CONSENT_SECS,
        };
        let deps = RecordingDeps::with_guard(stub.clone(), lib.db.clone(), lib.fake.clone());
        let queue = ImportQueue::new(deps.clone());
        let dir = tempfile::tempdir().unwrap();
        let target = lib.root.join("music/alice");
        let replacing = |item: &str| ImportJob {
            duplicates: Duplicates::Replace {
                actor: lib.alice(),
                set: set.clone(),
            },
            ..owned(
                job(file(dir.path(), &format!("in/{item}.flac")), &target),
                &lib.alice(),
                &[item],
            )
        };
        let stored = replacing("a").stored().unwrap();
        assert_eq!(stored.duplicates, DuplicateRule::Replace(set.clone()));
        // What the restore after a restart does with the stored row.
        let rebuilt = ImportJob::from_stored(stored, lib.alice());
        assert!(
            matches!(&rebuilt.duplicates, Duplicates::Replace { actor, set: kept } if *actor == lib.alice() && *kept == set),
            "{:?}",
            rebuilt.duplicates
        );
        stub.script(ImportResult {
            removals: vec![soulbeet::WantedRemoval {
                existing: vec![holy_night()],
                imported: vec![(7, "Zzqx Artist/a.flac".into())],
            }],
            ..imported()
        });
        finish(queue.submit(rebuilt).await).await;
        assert_eq!(stub.duplicate_runs(), vec![DuplicateRun::Replace]);
        assert!(!target.join("A/x.flac").exists());
        let Some(JobEvent::ImportDone(done)) = deps.ledger_events().pop() else {
            panic!("{:?}", deps.ledger_events())
        };
        assert!(
            matches!(&done.results[..], [(_, SlotResult::Imported { replaced, not_replaced, .. })]
                if *replaced == vec![Replacement { existing: vec![holy_night()], outcome: ReplacementOutcome::Replaced }]
                    && not_replaced.is_empty()),
            "{:?}",
            done.results
        );
        // An import beets found no duplicate for replaces nothing and lists the previewed song.
        stub.script(imported());
        finish(queue.submit(replacing("b")).await).await;
        let Some(JobEvent::ImportDone(done)) = deps.ledger_events().pop() else {
            panic!("{:?}", deps.ledger_events())
        };
        assert!(
            matches!(&done.results[..], [(_, SlotResult::Imported { replaced, not_replaced, .. })]
                if replaced.is_empty() && *not_replaced == vec!["s1".to_string()]),
            "{:?}",
            done.results
        );
        let old: StoredImport = serde_json::from_value(serde_json::json!({
            "sources": ["/dl/a.flac"], "target": "/music", "album": false,
            "cleanup_root": null, "choices": null, "choice": "auto", "rows": [],
            "duplicates": "skip"
        }))
        .unwrap();
        assert_eq!(
            old.duplicates,
            DuplicateRule::Skip,
            "a row of step 9's shape"
        );
    }

    #[tokio::test]
    async fn changed_library_file_never_expands_into_a_directory_while_queued() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let track = file(&lib, "01.flac");
        let (queue, stub, _) = queue(StubImporter::new().held());
        let blocker = queue.submit(job(file(tmp.path(), "other.flac"), &lib)).await;
        let mut moving = job(track.clone(), &lib);
        moving.placement = ImportPlacement::MoveInPlace;
        let handle = queue.submit(moving).await;
        let tagged = LibrarySources::capture(vec![track.clone()], false).await;
        std::fs::rename(&track, lib.join("original.flac")).unwrap();
        let hidden = file(&track, "unrelated.flac");
        std::fs::hard_link(&hidden, lib.join("shared.flac")).unwrap();
        stub.release(2);
        finish(blocker).await;
        assert!(!finish(handle).await.ran);
        assert!(tagged.checked().await.is_none());
        assert_eq!(stub.calls(), 1);
        assert_eq!(std::os::unix::fs::MetadataExt::nlink(&hidden.metadata().unwrap()), 2);
    }

    #[tokio::test]
    async fn jobs_on_two_targets_run_in_parallel() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new().held());

        let a = queue
            .submit(job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib1")))
            .await;
        let b = queue
            .submit(job(file(tmp.path(), "dl/b.flac"), &tmp.path().join("lib2")))
            .await;
        // Both imports are held inside the importer, so they can only meet
        // there if the two targets run at once.
        tokio::time::timeout(Duration::from_secs(10), async {
            while stub.active() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the second target never started while the first ran");
        stub.release(2);
        finish(a).await;
        finish(b).await;

        assert_eq!(stub.max_active(), 2);
    }

    #[tokio::test]
    async fn positions_are_sent_as_one_batched_progress_per_user() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let (queue, _, deps) = queue(StubImporter::new().with_delay(Duration::from_millis(100)));

        let slow = queue
            .submit(job(file(tmp.path(), "dl/slow.flac"), &lib))
            .await;
        let mut handles = vec![slow];
        for name in ["a", "b", "c"] {
            let source = file(tmp.path(), &format!("dl/{name}.flac"));
            handles.push(
                queue
                    .submit(owned(job(source, &lib), &alice(), &[name]))
                    .await,
            );
        }
        for handle in handles {
            finish(handle).await;
        }

        use DownloadState::{ImportQueued, Imported, Importing};
        let s = |item: &str, state: DownloadState| (item.to_string(), state);
        assert_eq!(
            deps.progress_for(&alice()),
            vec![
                vec![s("a", ImportQueued(1))],
                vec![s("b", ImportQueued(2))],
                vec![s("c", ImportQueued(3))],
                vec![s("a", Importing)],
                vec![s("b", ImportQueued(1)), s("c", ImportQueued(2))],
                vec![s("a", Imported)],
                vec![s("b", Importing)],
                vec![s("c", ImportQueued(1))],
                vec![s("b", Imported)],
                vec![s("c", Importing)],
                vec![s("c", Imported)],
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_submit_racing_the_idle_exit_is_not_lost() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let source = file(tmp.path(), "dl/a.flac");
        let (queue, stub, _) = queue(StubImporter::new());

        for _ in 0..200 {
            let handle = queue.submit(job(source.clone(), &lib)).await;
            assert!(is_imported(&finish(handle).await));
        }
        assert_eq!(stub.calls(), 200);
    }

    #[tokio::test]
    async fn a_panicking_job_does_not_strand_the_target() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let source = file(tmp.path(), "dl/a.flac");
        let (queue, stub, _) = queue(StubImporter::new());
        stub.panic_next();

        let first = finish(queue.submit(job(source.clone(), &lib)).await).await;
        assert_eq!(
            first.result,
            ImportResult::failed(FailKind::Beets, "import worker stopped".into())
        );

        let second = finish(queue.submit(job(source, &lib)).await).await;
        assert!(is_imported(&second));
    }

    #[tokio::test]
    async fn a_source_without_audio_is_nothing_to_import() {
        let tmp = tempfile::tempdir().unwrap();
        let album = tmp.path().join("dl/X");
        file(&album, "cover.jpg");
        let (queue, stub, _) = queue(StubImporter::new());

        let mut album_job = job(album, &tmp.path().join("lib"));
        album_job.mode = ImportMode::Album;
        let outcome = finish(queue.submit(album_job).await).await;

        assert_eq!(
            outcome.result.outcome,
            ImportOutcome::Skipped(SkipReason::NothingToImport)
        );
        assert_eq!(stub.calls(), 0);
    }

    #[tokio::test]
    async fn a_broken_importer_is_refused_after_a_recheck() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        stub.set_health(broken());

        let outcome = finish(
            queue
                .submit(job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")))
                .await,
        )
        .await;

        assert_eq!(
            outcome.result.outcome,
            ImportOutcome::Refused {
                issue: "No metadata source plugin loaded".into()
            }
        );
        assert_eq!(stub.calls(), 0);
    }

    #[tokio::test]
    async fn a_missing_target_is_created_then_canonicalized() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());

        let target = tmp.path().join("a/../b");
        finish(
            queue
                .submit(job(file(tmp.path(), "dl/a.flac"), &target))
                .await,
        )
        .await;

        let canonical = std::fs::canonicalize(tmp.path().join("b")).unwrap();
        assert_eq!(stub.seen()[0].1, canonical);
        assert_eq!(canonical_target(&target).await.unwrap(), canonical);
    }

    #[tokio::test]
    async fn snapshot_returns_only_this_jobs_files_relative() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        file(&lib, "old.flac");
        let (queue, _, _) = queue(
            StubImporter::new()
                .moving_files()
                .with_delay(Duration::from_millis(50)),
        );

        let other = queue.submit(job(file(tmp.path(), "dl/a.flac"), &lib)).await;
        let mut mine = job(file(tmp.path(), "dl/b.flac"), &lib);
        mine.snapshot_target = true;
        let mine = queue.submit(mine).await;
        finish(other).await;

        assert_eq!(finish(mine).await.new_files, vec![PathBuf::from("b.flac")]);
    }

    #[tokio::test]
    async fn cleanup_root_prunes_empty_source_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("dl");
        let (queue, _, _) = queue(StubImporter::new().moving_files());

        let mut pruned = job(file(&base, "X/a.flac"), &tmp.path().join("lib"));
        pruned.cleanup_root = Some(base.clone());
        finish(queue.submit(pruned).await).await;

        assert!(!base.join("X").exists());
        assert!(base.exists());
    }

    #[tokio::test]
    async fn a_failed_import_reports_to_the_owners_id() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(ImportResult::failed(
            FailKind::Beets,
            "beets exited with code 1".into(),
        ));
        let alice = alice();
        let failing = owned(
            job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")),
            &alice,
            &["a"],
        );
        finish(queue.submit(failing).await).await;

        assert!(!deps.progress_for(&alice).is_empty());
        assert!(deps.progress_for(&UserId::new("alice")).is_empty());
    }

    #[tokio::test]
    async fn a_forget_waits_for_the_import_running_on_its_library() {
        let dir = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new().held());
        let queue = Arc::new(queue);
        let handle = queue
            .submit(job(file(dir.path(), "src/a.flac"), &dir.path().join("lib")))
            .await;
        let forget = tokio::spawn({
            let (queue, lib) = (queue.clone(), dir.path().join("lib"));
            async move { queue.forget(&lib, &lib.join("x.flac")).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(stub.forgets().is_empty());
        stub.release(1);
        handle.wait().await;
        assert_eq!(forget.await.unwrap(), ForgetOutcome::Removed);
        let lib = std::fs::canonicalize(dir.path().join("lib")).unwrap();
        assert_eq!(
            stub.forgets(),
            vec![(lib.clone(), dir.path().join("lib/x.flac"))]
        );
    }

    #[tokio::test]
    async fn a_forget_answers_what_the_importer_found() {
        let dir = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        stub.script_forget(ForgetOutcome::NotInLibrary);
        assert_eq!(
            queue.forget(dir.path(), &dir.path().join("x.flac")).await,
            ForgetOutcome::NotInLibrary
        );
    }

    #[tokio::test]
    async fn a_forget_on_a_missing_library_fails_without_creating_it() {
        let dir = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let lib = dir.path().join("lib");
        assert!(matches!(
            queue.forget(&lib, &lib.join("x.flac")).await,
            ForgetOutcome::Failed(_)
        ));
        assert!(!lib.exists());
        assert!(stub.forgets().is_empty());
    }

    #[tokio::test]
    async fn a_prune_waits_for_the_import_running_on_its_library_and_answers_what_it_found() {
        let dir = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new().held());
        stub.script_prune(PruneOutcome::Pruned {
            removed: 3,
            kept: 4,
        });
        let queue = Arc::new(queue);
        let handle = queue
            .submit(job(file(dir.path(), "src/a.flac"), &dir.path().join("lib")))
            .await;
        let prune = tokio::spawn({
            let (queue, lib) = (queue.clone(), dir.path().join("lib"));
            async move { queue.prune(&lib).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(stub.prunes().is_empty());
        stub.release(1);
        handle.wait().await;
        assert_eq!(
            prune.await.unwrap(),
            PruneOutcome::Pruned {
                removed: 3,
                kept: 4
            }
        );
        let lib = std::fs::canonicalize(dir.path().join("lib")).unwrap();
        assert_eq!(stub.prunes(), vec![lib]);
    }

    #[tokio::test]
    async fn a_prune_of_a_missing_library_fails_without_creating_it() {
        let dir = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let lib = dir.path().join("lib");
        assert!(matches!(queue.prune(&lib).await, PruneOutcome::Failed(_)));
        assert!(!lib.exists());
        assert!(stub.prunes().is_empty());
    }

    #[tokio::test]
    async fn an_owned_import_tells_the_ledger_it_queued_and_how_it_ended() {
        use crate::ledger::JobState as LedgerState;
        let tmp = tempfile::tempdir().unwrap();
        let no_items = ImportResult {
            outcome: ImportOutcome::Imported {
                untagged: false,
                warnings: vec![],
                items: vec![],
                failure: None,
            },
            ..imported()
        };
        let ImportOutcome::Imported { items, .. } = imported().outcome else {
            unreachable!()
        };
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let applied = |applied: Vec<ImportedItem>| {
            vec![(
                slot.clone(),
                SlotResult::Imported {
                    applied,
                    untagged: false,
                    listed: None,
                    replaced: vec![],
                    not_replaced: vec![],
                    slots: None,
                },
            )]
        };
        for (scripted, next, results) in [
            (imported(), LedgerState::Indexing, applied(items)),
            (no_items, LedgerState::Done, applied(vec![])),
            (no_match(2), LedgerState::NeedsDecision, vec![]),
            (
                ImportResult::nothing_to_import(),
                LedgerState::Failed,
                vec![],
            ),
        ] {
            let (queue, stub, deps) = queue(StubImporter::new());
            stub.script(scripted);
            let lib = tmp.path().join(format!("lib-{}", next.as_str()));
            finish(
                queue
                    .submit(owned(
                        job(file(tmp.path(), "dl/a.flac"), &lib),
                        &alice(),
                        &["a"],
                    ))
                    .await,
            )
            .await;
            let events = deps.ledger_events();
            assert!(
                matches!(&events[0], JobEvent::ImportQueued(import) if import.rows[0].0 == slot),
                "{events:?}"
            );
            assert!(
                matches!(&events[1], JobEvent::Slots { state: LedgerState::Importing, rows }
                    if rows[0].job.as_ref() == Some(&slot) && rows[0].state == DownloadState::Importing),
                "{events:?}"
            );
            let JobEvent::ImportDone(done) = &events[2] else {
                panic!("{events:?}")
            };
            assert_eq!(done.next, next);
            assert_eq!(done.results, results);
            assert_eq!(
                done.index
                    .as_ref()
                    .map(|w| (w.library.clone(), w.items.len())),
                (next == LedgerState::Indexing).then(|| (std::fs::canonicalize(&lib).unwrap(), 1))
            );
        }
    }

    #[tokio::test]
    async fn an_import_keeps_whose_file_each_of_its_items_is() {
        let tmp = tempfile::tempdir().unwrap();
        let batch = tmp.path().join("dl/Winter Songs [3333cccc]");
        let songs = ["a", "b", "c"];
        // The items in beets' order, the files it names for them, those it skipped, and whose they are.
        type Case<'a> = (&'a [usize], &'a [usize], &'a [usize], Option<Vec<u32>>);
        let cases: [Case; 5] = [
            (&[2, 0, 1], &[2, 0, 1], &[], Some(vec![2, 0, 1])),
            (&[2, 0], &[2, 0], &[1], Some(vec![2, 0])),
            (&[2, 0, 1], &[], &[], None),
            (&[2, 0, 1], &[2, 0, 0], &[], None),
            (&[], &[], &[], None),
        ];
        for (n, (items, named, skipped, expected)) in cases.into_iter().enumerate() {
            let files = songs.map(|song| file(&batch, &format!("{song}.flac")));
            let paths = |of: &[usize]| of.iter().map(|&at| files[at].clone()).collect::<Vec<_>>();
            let (queue, stub, deps) = queue(StubImporter::new());
            stub.script(ImportResult {
                outcome: ImportOutcome::Imported {
                    untagged: false,
                    warnings: vec![],
                    items: (items.iter())
                        .map(|&at| ImportedItem {
                            path: format!("Marrow Choir/{}.flac", songs[at]).into(),
                            ..holy_night()
                        })
                        .collect(),
                    failure: None,
                },
                imported_source_paths: paths(named),
                skipped_source_paths: paths(skipped),
                ..imported()
            });
            let lib = tmp.path().join(format!("lib-{n}"));
            let mut album = owned(job(batch.clone(), &lib), &alice(), &songs);
            album.mode = ImportMode::Album;
            album.files = files.to_vec();
            album.placement = ImportPlacement::CopyOnly;
            finish(queue.submit(album).await).await;
            let done = (deps.ledger_events().into_iter())
                .find_map(|event| match event {
                    JobEvent::ImportDone(done) if !done.results.is_empty() => Some(done),
                    _ => None,
                })
                .expect("an import that ended");
            for (_, result) in &done.results {
                let SlotResult::Imported { slots, .. } = result else {
                    panic!("{result:?}")
                };
                let slots = (slots.as_ref())
                    .map(|slots| slots.iter().map(|slot| slot.slot).collect::<Vec<_>>());
                assert_eq!(slots, expected, "{n}");
            }
        }
    }

    #[tokio::test]
    async fn a_kept_import_restored_after_a_restart_can_be_retried() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let mut kept = owned(
            job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        kept.stamps = kept.file_stamps().await;
        let stored = kept.stored().expect("an owned job is stored");
        assert_eq!(
            queue
                .restore(ImportJob::from_stored(stored, alice()), &[])
                .await,
            Ok(())
        );
        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        tokio::time::timeout(Duration::from_secs(10), async {
            while stub.calls() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await
            }
        })
        .await
        .expect("the restored import ran");
    }

    #[tokio::test]
    async fn a_kept_import_whose_files_are_gone_is_not_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, _, _) = queue(StubImporter::new());
        let gone = owned(
            job(tmp.path().join("dl/a.flac"), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        let refused = queue
            .restore(ImportJob::from_stored(gone.stored().unwrap(), alice()), &[])
            .await
            .unwrap_err();
        assert_eq!(refused, files_gone());
        assert_eq!(
            queue.import_choices(&alice(), "a").unwrap_err(),
            nothing_to_retry()
        );
    }

    #[tokio::test]
    async fn a_kept_import_remembers_its_last_run() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let source = file(tmp.path(), "dl/X [1f2e3d4c]/01 - Song Number 1.flac");
        let read = SourceFile {
            path: source.clone(),
            artist: "Zzqx Artist".into(),
            title: "Song Number 1".into(),
            album: "Qzz Album".into(),
            track: Some(1),
            length_secs: Some(214),
        };
        stub.script(ImportResult {
            choices: Some(track_choices(vec![candidate("FakeSrc", "w1")])),
            files: vec![read.clone()],
            ..no_match(1)
        });
        let kept = owned(job(source, &tmp.path().join("lib")), &alice(), &["a"]);
        finish(queue.submit(kept).await).await;
        let automatic = KeptRun {
            tasks: TaskCount {
                imported: 0,
                total: 1,
            },
            output_tail: "skipped tail".into(),
            files: vec![read.clone()],
            files_left_out: 0,
        };
        // None while a retry has the import.
        let last_run = |queue: &ImportQueue| {
            let job = queue.kept(&alice(), "a").ok()?;
            job.last_run.as_deref().cloned()
        };
        assert_eq!(last_run(&queue), Some(automatic));

        // A pick reads no files: the automatic run's stay, with the pick's own tail.
        stub.script(ImportResult {
            output_tail: "pick tail".into(),
            ..ImportResult::failed(
                FailKind::ChoiceInvalid,
                "FakeSrc has no recording w1".into(),
            )
        });
        let pick = ImportChoice::Candidate {
            data_source: "FakeSrc".into(),
            id: "w1".into(),
        };
        queue.retry(&alice(), "a", pick).await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while last_run(&queue).is_none_or(|run| run.output_tail != "pick tail") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the pick ran and was kept");
        let picked = KeptRun {
            tasks: TaskCount::default(),
            output_tail: "pick tail".into(),
            files: vec![read],
            files_left_out: 0,
        };
        assert_eq!(last_run(&queue), Some(picked.clone()));

        // Stored and read back after a restart, it keeps the run.
        let job = queue.kept(&alice(), "a").unwrap();
        let rebuilt = ImportJob::from_stored(job.stored().unwrap(), alice());
        assert_eq!(rebuilt.last_run.as_deref(), Some(&picked));
    }

    #[tokio::test]
    async fn a_skipped_duplicate_of_an_mcp_job_is_not_kept_and_its_copy_is_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        let existing = ImportedItem {
            path: "Zzqx Artist/Qzz Album/01 Song Number 1.mp3".into(),
            recording_mbid: Some("dfeb96a7-f78a-4b04-93ce-c39e28c9a173".into()),
            artist: "Zzqx Artist".into(),
            title: "Song Number 1".into(),
            beets_id: Some(7),
            release_mbid: None,
            album: "Qzz Album".into(),
            match_per_mille: None,
        };
        stub.script(ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::AlreadyInLibrary {
                existing: vec![existing.clone()],
            }),
            ..imported()
        });
        let source = file(tmp.path(), "dl/X [1f2e3d4c]/01.flac");
        let mut job = owned(
            job(source.clone(), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        job.duplicates = Duplicates::Skip;
        job.cleanup_root = Some(tmp.path().join("dl"));
        finish(queue.submit(job).await).await;

        assert_eq!(stub.duplicate_runs(), vec![DuplicateRun::Skip]);
        assert!(!source.exists() && !tmp.path().join("dl/X [1f2e3d4c]").exists());
        assert!(tmp.path().join("dl").exists());
        assert_eq!(
            queue.import_choices(&alice(), "a").unwrap_err(),
            nothing_to_retry()
        );
        let last = deps.rows_for(&alice()).pop().unwrap();
        assert!(!last[0].retryable, "{last:?}");
        let Some(JobEvent::ImportDone(done)) = deps.ledger_events().pop() else {
            panic!("{:?}", deps.ledger_events())
        };
        assert_eq!(
            (done.next, done.index, done.results),
            (
                ledger::JobState::Failed,
                None,
                vec![(
                    JobSlot {
                        job: "j1".into(),
                        slot: 0
                    },
                    SlotResult::AlreadyInLibrary {
                        existing: vec![existing]
                    }
                )]
            )
        );
    }

    /// A guarded job beets skipped as a duplicate stays kept, its files in place.
    #[tokio::test]
    async fn a_skipped_duplicate_of_a_guarded_job_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { existing: vec![] }),
            ..imported()
        });
        let source = file(tmp.path(), "dl/X [1f2e3d4c]/01.flac");
        let mut job = owned(
            job(source.clone(), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        job.duplicates = Duplicates::of(&DuplicateRule::Guarded, &alice());
        job.cleanup_root = Some(tmp.path().join("dl"));
        finish(queue.submit(job).await).await;

        assert!(source.exists());
        assert!(queue.import_choices(&alice(), "a").is_ok());
        let Some(JobEvent::ImportDone(done)) = deps.ledger_events().pop() else {
            panic!("{:?}", deps.ledger_events())
        };
        assert_eq!(
            (done.next, done.results),
            (ledger::JobState::NeedsDecision, vec![])
        );
    }

    #[tokio::test]
    async fn a_discarded_kept_import_is_gone_for_a_retry_and_from_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(no_match(2));
        let source = file(tmp.path(), "dl/X [1f2e3d4c]/a.flac");
        let mut kept = owned(
            job(source.clone(), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        kept.cleanup_root = Some(tmp.path().join("dl"));
        finish(queue.submit(kept).await).await;

        assert_eq!(
            queue.discard(&bob(), "a").await.unwrap_err(),
            nothing_to_retry()
        );
        let discarded = queue.discard(&alice(), "a").await.unwrap();
        assert_eq!(discarded.items, ["a"]);
        assert_eq!(discarded.files_left, vec![]);
        assert!(!source.exists() && !tmp.path().join("dl/X [1f2e3d4c]").exists());
        assert!(tmp.path().join("dl").exists());
        assert_eq!(
            deps.ledger_events().pop(),
            Some(JobEvent::Dismiss(vec![JobSlot {
                job: "j1".into(),
                slot: 0
            }]))
        );
        assert_eq!(
            queue
                .retry(&alice(), "a", ImportChoice::Auto)
                .await
                .unwrap_err(),
            nothing_to_retry()
        );
        assert_eq!(
            queue.discard(&alice(), "a").await.unwrap_err(),
            nothing_to_retry()
        );
    }

    #[tokio::test]
    async fn a_kept_mcp_import_rebuilt_after_a_restart_still_skips_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let source = file(tmp.path(), "dl/a.flac");
        let mut job = owned(job(source, &tmp.path().join("lib")), &alice(), &["a"]);
        job.duplicates = Duplicates::Skip;
        job.stamps = job.file_stamps().await;
        let stored = job.stored().unwrap();
        assert_eq!(stored.duplicates, DuplicateRule::Skip);
        // What the restore after a restart does with the stored row.
        queue
            .restore(ImportJob::from_stored(stored, alice()), &[])
            .await
            .unwrap();
        queue
            .retry(&alice(), "a", ImportChoice::Auto)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while stub.calls() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await
            }
        })
        .await
        .expect("the restored import ran");
        assert_eq!(stub.duplicate_runs(), vec![DuplicateRun::Skip]);

        let old: StoredImport = serde_json::from_value(serde_json::json!({
            "sources": ["/dl/a.flac"], "target": "/music", "album": false,
            "cleanup_root": null, "choices": null, "choice": "auto", "rows": []
        }))
        .unwrap();
        assert_eq!(
            old.duplicates,
            DuplicateRule::Guarded,
            "a row stored before the rule was kept"
        );
    }

    #[test]
    fn an_app_decides_a_web_page_import_only_within_its_switch_across_a_restart() {
        let ui = || Duplicates::Guarded {
            actor: alice(),
            origin: Origin::Ui,
        };
        let as_app = Replace::Guarded(Origin::Mcp {
            grant_id: "g1".into(),
        });
        assert!(matches!(ui().for_app(Replace::Never), Duplicates::Skip));
        let decided = ui().for_app(as_app.clone());
        assert!(
            matches!(&decided, Duplicates::Guarded { actor, origin: Origin::Mcp { grant_id } }
                if *actor == alice() && grant_id == "g1"),
            "{decided:?}"
        );
        // An MCP job's own rule is already the app's.
        assert!(matches!(Duplicates::Skip.for_app(as_app), Duplicates::Skip));

        let job = ImportJob {
            duplicates: decided,
            ..owned(
                job(
                    PathBuf::from("/dl/X [1f2e3d4c]/01.flac"),
                    Path::new("/music"),
                ),
                &alice(),
                &["a"],
            )
        };
        let stored = job.stored().unwrap();
        assert_eq!(stored.duplicates, DuplicateRule::GuardedForApp("g1".into()));
        let rebuilt = ImportJob::from_stored(
            serde_json::from_str(&serde_json::to_string(&stored).unwrap()).unwrap(),
            alice(),
        );
        assert!(
            matches!(&rebuilt.duplicates, Duplicates::Guarded { origin: Origin::Mcp { grant_id }, .. } if grant_id == "g1"),
            "{:?}",
            rebuilt.duplicates
        );
    }

    #[test]
    fn a_stored_import_rebuilds_the_same_job() {
        let mut original = owned(
            job(PathBuf::from("/dl/X [1f2e3d4c]"), Path::new("/music")),
            &alice(),
            &["a", "b"],
        );
        original.mode = ImportMode::Album;
        // A retry the user chose a match for.
        original.choice = DriverChoice::Pick {
            data_source: "MusicBrainz".into(),
            id: "c2b1f1c4-6c7f-4a77-8a44-4c3e0b8a9b11".into(),
        };
        let rebuilt = ImportJob::from_stored(original.stored().unwrap(), alice());
        assert!(
            matches!(&rebuilt.duplicates, Duplicates::Guarded { actor, origin: Origin::Ui } if *actor == alice()),
            "{:?}",
            rebuilt.duplicates
        );
        assert_eq!(
            (
                &rebuilt.sources,
                &rebuilt.target,
                rebuilt.mode,
                &rebuilt.cleanup_root,
                &rebuilt.choice
            ),
            (
                &original.sources,
                &original.target,
                original.mode,
                &original.cleanup_root,
                &original.choice
            )
        );
        let rows = |j: ImportJob| {
            j.owner
                .unwrap()
                .rows
                .into_iter()
                .map(|r| (r.item, r.job))
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(rebuilt), rows(original));
        assert!(owned(
            job(PathBuf::from("/dl/a.flac"), Path::new("/music")),
            &alice(),
            &[]
        )
        .stored()
        .is_some());
        assert!(job(PathBuf::from("/dl/a.flac"), Path::new("/music"))
            .stored()
            .is_none());
    }

    #[tokio::test]
    async fn a_closed_handle_reads_as_failed() {
        let (tx, rx) = watch::channel(JobState::Running);
        drop(tx);

        let outcome = ImportHandle { rx }.wait().await;

        assert_eq!(
            outcome.result,
            ImportResult::failed(FailKind::Beets, "import worker stopped".into())
        );
        assert!(outcome.new_files.is_empty());
    }

    #[tokio::test]
    async fn copied_albums_submit_only_the_verified_files_even_when_other_downloads_arrive() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let dl = tmp.path().join("dl");
        let folder = dl.join("Album");
        let first = file(&folder, "CD1/01.flac");
        let second = file(&folder, "CD2/01.flac");
        let rejected = file(&folder, "rejected.flac");
        let (queue, stub, deps) = queue(StubImporter::new().held());
        let blocker = queue.submit(job(file(&dl, "other.flac"), &lib)).await;
        let mut album = owned(job(folder.clone(), &lib), &alice(), &["first", "second"]);
        album.files = vec![first.clone(), second.clone()];
        album.mode = ImportMode::Album;
        album.placement = ImportPlacement::CopyOnly;
        album.cleanup_root = Some(dl);
        let stamps = album.file_stamps().await.unwrap();
        let handle = queue.submit_verified(album, stamps.clone()).await;
        assert!(deps.ledger_events().iter().any(|event| matches!(
            event,
            JobEvent::ImportQueued(import) if import.stamps.as_ref() == Some(&stamps)
        )));
        let late = file(&folder, "late.flac");
        stub.release(2);
        finish(blocker).await;
        assert!(is_imported(&finish(handle).await));
        assert_eq!(stub.seen()[1].0, vec![first, second]);
        assert_eq!(stub.modes()[1], ImportMode::Album);
        assert!(late.exists() && rejected.exists());
        assert!(deps.ledger_events().iter().any(|event| matches!(
            event,
            JobEvent::ImportDone(done) if done.import.sources == [folder.clone()]
        )));
    }

    #[tokio::test]
    async fn a_verified_file_replaced_while_queued_is_never_imported_or_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let dl = tmp.path().join("dl");
        let folder = dl.join("Album");
        let track = file(&folder, "01.flac");
        let (queue, stub, deps) = queue(StubImporter::new().held());
        let blocker = queue.submit(job(file(&dl, "other.flac"), &lib)).await;
        let mut album = owned(job(folder, &lib), &alice(), &["first"]);
        album.files = vec![track.clone()];
        album.mode = ImportMode::Album;
        album.placement = ImportPlacement::CopyOnly;
        album.cleanup_root = Some(dl.clone());
        let stamp = FileStamp::read(&track).unwrap();
        let handle = queue.submit_verified(album, vec![stamp]).await;
        std::fs::rename(&track, dl.join("original.flac")).unwrap();
        std::fs::write(&track, b"").unwrap();
        stub.release(2);
        finish(blocker).await;
        assert!(!finish(handle).await.ran);
        assert_eq!(stub.calls(), 1, "only the first job reached the importer");
        assert!(track.exists());
        assert_eq!(
            queue.import_choices(&alice(), "first"),
            Err(nothing_to_retry())
        );
        assert!(deps.rows_for(&alice()).into_iter().flatten().any(|row| {
            !row.retryable
                && row
                    .failure
                    .is_some_and(|f| f.code == shared::failure::FailureCode::SourceFileChanged)
        }));
    }

    #[tokio::test]
    async fn copied_file_replaced_during_import_is_preserved_by_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let dl = tmp.path().join("dl");
        let track = file(&dl, "Album/01.flac");
        let (queue, stub, _) = queue(StubImporter::new().held());
        let mut single = owned(job(track.clone(), &lib), &alice(), &["first"]);
        single.placement = ImportPlacement::CopyOnly;
        single.cleanup_root = Some(dl.clone());
        let handle = queue.submit(single).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while stub.active() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("importer never started");
        std::fs::rename(&track, dl.join("original.flac")).unwrap();
        std::fs::write(&track, b"new download").unwrap();
        stub.release(1);
        assert!(is_imported(&finish(handle).await));
        assert_eq!(std::fs::read(track).unwrap(), b"new download");
    }

    #[tokio::test]
    async fn copy_only_deletes_staged_files_after_import_done_and_keeps_them_on_skip() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let lib = tmp.path().join("lib");
        let (queue, stub, deps) = queue(StubImporter::new());

        // 1. Successful CopyOnly import deletes staged files & empty batch dir after commit.
        let ok_file = file(&dl, "Good Album [1111aaaa]/01.flac");
        let mut ok_job = owned(job(ok_file.clone(), &lib), &alice(), &["ok"]);
        ok_job.cleanup_root = Some(dl.clone());
        ok_job.placement = ImportPlacement::CopyOnly;
        finish(queue.submit(ok_job).await).await;

        assert_eq!(stub.placements(), vec![ImportPlacement::CopyOnly]);
        assert!(!ok_file.exists());
        assert!(!dl.join("Good Album [1111aaaa]").exists());
        assert!(deps
            .ledger_events()
            .iter()
            .any(|e| matches!(e, JobEvent::ImportDone(done) if done.next == ledger::JobState::Indexing && done.index.is_some())));

        // 2. Skipped CopyOnly import keeps staged files intact for recovery.
        stub.script(no_match(2));
        let skip_file = file(&dl, "Skip Album [2222bbbb]/01.flac");
        let mut skip_job = owned(job(skip_file.clone(), &lib), &alice(), &["skip"]);
        skip_job.cleanup_root = Some(dl.clone());
        skip_job.placement = ImportPlacement::CopyOnly;
        finish(queue.submit(skip_job).await).await;

        assert!(skip_file.exists());
        assert!(queue.import_choices(&alice(), "skip").is_ok());
    }

    #[tokio::test]
    async fn partial_multi_task_import_settles_imported_items_and_keeps_skipped_files_and_choices()
    {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let lib = tmp.path().join("lib");
        let batch = dl.join("Split Batch [3333cccc]");
        let imported_file = file(&batch, "CD1/01 - Archangel.flac");
        let skipped_file = file(&batch, "CD2/01 - Unmatched Dub.flac");

        let (queue, stub, deps) = queue(StubImporter::new());
        let skipped_choices = MatchChoices {
            kind: shared::download::MatchKind::Album,
            candidates: vec![candidate("MusicBrainz", "rel-cd2")],
            missing_tags: false,
            job: None,
            files: None,
        };
        stub.script(ImportResult {
            outcome: ImportOutcome::Imported {
                untagged: false,
                warnings: vec!["1 task(s) skipped (no close match)".into()],
                items: vec![ImportedItem {
                    path: "Burial/Untrue/01 Archangel.flac".into(),
                    recording_mbid: None,
                    artist: "Burial".into(),
                    title: "Archangel".into(),
                    beets_id: Some(1),
                    release_mbid: None,
                    album: "Untrue".into(),
                    match_per_mille: Some(980),
                }],
                failure: None,
            },
            output_tail: "partial tail".into(),
            tasks: TaskCount {
                imported: 1,
                total: 2,
            },
            choices: Some(skipped_choices.clone()),
            user_action: None,
            removals: vec![],
            files: vec![
                SourceFile {
                    path: imported_file.clone(),
                    artist: "Burial".into(),
                    title: "Archangel".into(),
                    album: "Untrue".into(),
                    track: Some(1),
                    length_secs: Some(238),
                },
                SourceFile {
                    path: skipped_file.clone(),
                    artist: "Unknown".into(),
                    title: "Unmatched Dub".into(),
                    album: "Bonus Disc".into(),
                    track: Some(1),
                    length_secs: Some(210),
                },
            ],
            imported_source_paths: vec![imported_file.clone()],
            skipped_source_paths: vec![skipped_file.clone()],
        });

        let mut album = owned(job(batch.clone(), &lib), &alice(), &["cd1", "cd2"]);
        album.mode = ImportMode::Album;
        album.files = vec![imported_file.clone(), skipped_file.clone()];
        album.cleanup_root = Some(dl.clone());
        album.placement = ImportPlacement::CopyOnly;
        finish(queue.submit(album).await).await;

        // 1. Imported file was cleaned up after ledger commit; skipped file remains on disk!
        assert!(!imported_file.exists());
        assert!(skipped_file.exists());

        // 2. Imported row settled with IndexWait; skipped row moved to NeedsDecision.
        let import_dones: Vec<ImportDone> = deps
            .ledger_events()
            .into_iter()
            .filter_map(|e| match e {
                JobEvent::ImportDone(done) => Some(*done),
                _ => None,
            })
            .collect();
        assert!(
            import_dones
                .iter()
                .any(|d| d.next == ledger::JobState::Indexing && d.index.is_some()),
            "expected Indexing ImportDone with IndexWait: {import_dones:?}"
        );
        assert!(
            import_dones
                .iter()
                .any(|d| d.next == ledger::JobState::NeedsDecision),
            "expected NeedsDecision ImportDone for skipped portion: {import_dones:?}"
        );

        // 3. Only the skipped portion stays in RetryStore, with its choices preserved!
        assert_eq!(queue.import_choices(&alice(), "cd1"), Err(nothing_to_retry()));
        assert_eq!(queue.import_choices(&alice(), "cd2"), Ok(skipped_choices));
        let kept = queue.kept(&alice(), "cd2").unwrap();
        let stamps = kept.file_stamps().await.unwrap();
        assert_eq!(kept.stamps.as_ref(), Some(&stamps));
        let saved = import_dones
            .iter()
            .find(|d| d.next == ledger::JobState::NeedsDecision)
            .unwrap();
        assert_eq!(saved.import.stamps.as_ref(), Some(&stamps));
        assert_eq!(kept.files, vec![skipped_file]);
        assert_eq!(kept.sources, vec![batch.join("CD2")]);
    }

    #[tokio::test]
    async fn archival_replacement_is_bound_to_one_copy_even_after_restart() {
        // Give the duration guard three identical 240s tracks. The RIFF ID3v2.3
        // chunk carries TRCK=1 and TPOS=1, so coverage alone would allow both.
        let mut audio = soulbeet::verify::encode_test_wav_pcm16(8_000, &vec![0.1; 8_000 * 240]);
        let tags = b"ID3\x03\0\0\0\0\0\x18TRCK\0\0\0\x02\0\0\x001TPOS\0\0\0\x02\0\0\x001";
        audio.extend_from_slice(b"id3 ");
        audio.extend_from_slice(&(tags.len() as u32).to_le_bytes());
        audio.extend_from_slice(tags);
        let size = audio.len() as u32 - 8;
        audio[4..8].copy_from_slice(&size.to_le_bytes());
        for case in [
            "starred",
            "changed",
            "different_recording",
            "different_song",
            "registered",
            "manual",
            "allowed",
        ] {
            let lib = Library::new().await;
            let target = lib.root.join("music/alice");
            let legacy: DuplicateRule = serde_json::from_str(r#""guarded_replace""#).unwrap();
            assert!(matches!(
                Duplicates::of(&legacy, &lib.alice()),
                Duplicates::Skip
            ));

            // Same recording, same track position and duration, on two distinct releases.
            let replace = matches!(case, "allowed" | "manual");
            let valid_audio = replace || case == "registered";
            let bytes: &[u8] = if valid_audio { &audio } else { b"lossy" };
            for album in ["Original", "Anthology"] {
                lib.song(album, &format!("alice/{album}/01.mp3"), bytes);
                let mut song = lib.record(album);
                song.album = album.into();
                song.album_id = album.into();
                song.suffix = "mp3".into();
                song.track_number = 1;
                song.duration = 240.0;
                song.mbz_recording_id = Some("recording".into());
                lib.fake.file(song, album);
            }
            let checked = library_verdict(lib.guard().check_song(&lib.alice(), "Original").await);
            let mut original = checked.previewed();
            match case {
                "starred" => lib.fake.stars("bob", "Original"),
                "changed" => lib.write("alice/Original/01.mp3", b"changed"),
                "different_song" => original.song_id = "Anthology".into(),
                _ => {}
            }
            let rule = DuplicateRule::Archival(ArchivalTarget {
                original,
                recording_mbid: "recording".into(),
            });
            let dir = tempfile::tempdir().unwrap();
            let src = file(dir.path(), "in/01.flac");
            let mut request = owned(job(src, &target), &lib.alice(), &["a"]);
            request.duplicates = Duplicates::of(&rule, &lib.alice());
            let json = serde_json::to_string(&request.stored().unwrap()).unwrap();
            let rebuilt = ImportJob::from_stored(serde_json::from_str(&json).unwrap(), lib.alice());
            assert_eq!(rebuilt.stored().unwrap().duplicates, rule);

            if matches!(case, "registered" | "manual") {
                let path = target.join("Original/01.mp3").canonicalize().unwrap();
                sqlx::query(
                    "INSERT INTO library_import_batches \
                     (id, user_id, target_folder_id, target_path, source_path, mode, status, origin) \
                     VALUES ('b', 'alice', 'alice-music', ?, ?, 'register_as_is', 'completed', 'ui')",
                )
                .bind(target.to_str())
                .bind(target.to_str())
                .execute(&lib.db)
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO library_import_items \
                     (id, batch_id, seq, source_path, display_name, status) \
                     VALUES ('i', 'b', 0, ?, '01.mp3', 'imported')",
                )
                .bind(path.to_str())
                .execute(&lib.db)
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO archival_upgrade_jobs \
                     (id, user_id, folder_id, navidrome_song_id, artist, title, original_codec, \
                      original_backend, job_id, trigger_reason) \
                     VALUES ('up', 'alice', 'alice-music', 'Original', 'A', 'T', 'mp3', 'fast', 'j1', ?)",
                )
                .bind(if case == "manual" { "manual" } else { "auto_upgrade" })
                .execute(&lib.db)
                .await
                .unwrap();
            }

            let stub = Arc::new(StubImporter::new());
            let deps = RecordingDeps::with_guard(stub.clone(), lib.db.clone(), lib.fake.clone());
            let queue = ImportQueue::new(deps);
            let existing = |album: &str| ImportedItem {
                path: format!("{album}/01.mp3").into(),
                album: album.into(),
                recording_mbid: Some("recording".into()),
                ..holy_night()
            };
            let mut result = imported();
            let ImportOutcome::Imported { items, .. } = &mut result.outcome else {
                unreachable!()
            };
            if valid_audio {
                let path = target.join(&items[0].path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, bytes).unwrap();
                let meta = soulbeet::verify::audio_track_meta(&path).unwrap();
                assert_eq!(
                    (meta.disc, meta.track, meta.duration_s),
                    (Some(1), Some(1), Some(240))
                );
            }
            items[0].recording_mbid = Some(if case == "different_recording" {
                "other".into()
            } else {
                "recording".into()
            });
            result.removals = vec![soulbeet::WantedRemoval {
                existing: vec![existing("Anthology"), existing("Original")],
                imported: vec![(7, items[0].path.clone())],
            }];
            stub.script(result);
            let outcome = finish(queue.submit(rebuilt).await).await;
            assert_eq!(stub.duplicate_runs(), vec![DuplicateRun::Replace]);
            assert!(std::fs::read(target.join("Anthology/01.mp3")).unwrap() == bytes);
            assert_eq!(
                target.join("Original/01.mp3").exists(),
                !replace,
                "{case}"
            );
            assert_eq!(outcome.replaced.len(), 1);
            assert_eq!(outcome.replaced[0].existing, vec![existing("Original")]);
            assert_eq!(
                matches!(outcome.replaced[0].outcome, ReplacementOutcome::Replaced),
                replace,
                "{case}"
            );
        }
    }

    #[tokio::test]
    async fn one_successful_album_task_keeps_only_the_unmatched_track_after_restart() {
        for explicit_skip in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let dl = tmp.path().join("dl");
            let folder = dl.join("Album");
            let first = file(&folder, "01.flac");
            let second = file(&folder, "02.flac");
            let (before, stub, deps) = queue(StubImporter::new());
            let mut album = owned(
                job(folder, &tmp.path().join("lib")),
                &alice(),
                &["first", "second"],
            );
            album.files = vec![first.clone(), second.clone()];
            album.mode = ImportMode::Album;
            album.placement = ImportPlacement::CopyOnly;
            album.cleanup_root = Some(dl);
            let mut report = imported(); // One completed task, one accepted track.
            report.imported_source_paths.push(first.clone());
            if explicit_skip {
                report.skipped_source_paths.push(second.clone());
            }
            stub.script(report);
            finish(before.submit(album).await).await;

            assert!(!first.exists());
            assert!(second.exists());
            assert!(before.kept(&alice(), "first").is_err());
            let events = deps.ledger_events();
            assert!(events.iter().any(|e| matches!(e, JobEvent::ImportDone(done)
                if done.next == ledger::JobState::Indexing
                    && done.rows.len() == 1 && done.rows[0].item == "first")));
            let kept = events.into_iter().find_map(|e| match e {
                JobEvent::ImportDone(done) if done.next == ledger::JobState::NeedsDecision => {
                    Some(*done)
                }
                _ => None,
            }).unwrap();
            assert_eq!(kept.import.files, vec![second.clone()]);
            assert_eq!(kept.rows.len(), 1);
            assert_eq!(kept.rows[0].item, "second");
            assert_eq!(kept.rows[0].state, DownloadState::ImportSkipped);
            assert!(kept.rows[0].retryable);

            // A new download reuses the first track's name before recovery.
            std::fs::write(&first, b"another download").unwrap();
            let (after, importer, _) = queue(StubImporter::new());
            let saved = serde_json::to_string(&kept.import).unwrap();
            let restored = ImportJob::from_stored(serde_json::from_str(&saved).unwrap(), alice());
            after.restore(restored, &kept.rows).await.unwrap();
            assert!(after.kept(&alice(), "first").is_err());
            after.retry(&alice(), "second", ImportChoice::AsSingletons).await.unwrap();
            tokio::time::timeout(Duration::from_secs(10), async {
                while second.exists() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("retried track imported and cleaned up");
            assert_eq!(importer.modes(), vec![ImportMode::Singleton]);
            assert_eq!(importer.seen()[0].0, vec![second]);
            assert_eq!(std::fs::read(first).unwrap(), b"another download");
        }
    }

    #[tokio::test]
    async fn partial_multi_task_same_basename_cd1_and_cd2_only_deletes_cd1() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let lib = tmp.path().join("lib");
        let batch = dl.join("Double Disc [4444dddd]");
        let cd1 = file(&batch, "CD1/01.flac");
        let cd2 = file(&batch, "CD2/01.flac");

        let (queue, stub, _) = queue(StubImporter::new());
        let skipped_choices = MatchChoices {
            kind: shared::download::MatchKind::Album,
            candidates: vec![candidate("MusicBrainz", "rel-cd2")],
            missing_tags: false,
            job: None,
            files: None,
        };
        stub.script(ImportResult {
            outcome: ImportOutcome::Imported {
                untagged: false,
                warnings: vec!["1 task(s) skipped (no close match)".into()],
                items: vec![ImportedItem {
                    path: "Artist/Album/01 Intro.flac".into(),
                    recording_mbid: None,
                    artist: "Artist".into(),
                    title: "Intro".into(),
                    beets_id: Some(1),
                    release_mbid: None,
                    album: "Album".into(),
                    match_per_mille: Some(990),
                }],
                failure: None,
            },
            output_tail: "partial tail".into(),
            tasks: TaskCount {
                imported: 1,
                total: 2,
            },
            choices: Some(skipped_choices.clone()),
            user_action: None,
            removals: vec![],
            files: vec![
                SourceFile {
                    path: cd1.clone(),
                    artist: "Artist".into(),
                    title: "Intro".into(),
                    album: "Album".into(),
                    track: Some(1),
                    length_secs: Some(120),
                },
                SourceFile {
                    path: cd2.clone(),
                    artist: "Artist".into(),
                    title: "Bonus Track".into(),
                    album: "Album".into(),
                    track: Some(1),
                    length_secs: Some(180),
                },
            ],
            imported_source_paths: vec![cd1.clone()],
            skipped_source_paths: vec![cd2.clone()],
        });

        let mut album = owned(job(batch.clone(), &lib), &alice(), &["cd1", "cd2"]);
        album.mode = ImportMode::Album;
        album.files = vec![cd1.clone(), cd2.clone()];
        album.cleanup_root = Some(dl.clone());
        album.placement = ImportPlacement::CopyOnly;
        finish(queue.submit(album).await).await;

        assert!(!cd1.exists(), "CD1/01.flac should be deleted after import");
        assert!(cd2.exists(), "CD2/01.flac MUST remain on disk");
        assert_eq!(queue.import_choices(&alice(), "cd1"), Err(nothing_to_retry()));
        assert_eq!(queue.import_choices(&alice(), "cd2"), Ok(skipped_choices));

        // Legacy fallback safety: never conflate shared basenames and never use ends_with substring.
        let cd1_b = file(&batch, "CD1/track.flac");
        let cd2_b = file(&batch, "CD2/track.flac");
        let existing_both = vec![cd1_b.clone(), cd2_b.clone()];
        let imported_item = vec![ImportedItem {
            path: "Artist/Album/01 A.flac".into(),
            recording_mbid: None,
            artist: "Artist".into(),
            title: "A".into(),
            beets_id: Some(1),
            release_mbid: None,
            album: "Album".into(),
            match_per_mille: Some(990),
        }];
        let sf_only_cd1 = vec![SourceFile {
            path: cd1_b.clone(),
            artist: "Artist".into(),
            title: "A".into(),
            album: "Album".into(),
            track: Some(1),
            length_secs: Some(100),
        }];
        assert!(file_matches_imported(
            &cd1_b,
            &existing_both,
            &sf_only_cd1,
            &imported_item
        ));
        assert!(!file_matches_imported(
            &cd2_b,
            &existing_both,
            &sf_only_cd1,
            &imported_item
        ));
        let zebra = file(&batch, "02_Zebra.flac");
        assert!(!file_matches_imported(
            &zebra,
            std::slice::from_ref(&zebra),
            &[],
            &imported_item
        ));
    }

    #[tokio::test]
    async fn partial_fallback_branch_keeps_needs_decision_with_stored_import_and_triggers_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let lib = tmp.path().join("lib");
        let batch = dl.join("Fallback Batch [5555eeee]");
        let cd1 = file(&batch, "CD1/01.flac");
        let cd2 = file(&batch, "CD2/01.flac");

        let (queue, stub, deps) = queue(StubImporter::new());
        let skipped_choices = MatchChoices {
            kind: shared::download::MatchKind::Album,
            candidates: vec![candidate("MusicBrainz", "rel-fallback")],
            missing_tags: false,
            job: None,
            files: None,
        };
        stub.script(ImportResult {
            outcome: ImportOutcome::Imported {
                untagged: false,
                warnings: vec!["1 task(s) skipped (no close match)".into()],
                items: vec![ImportedItem {
                    path: "Artist/Album/01 First.flac".into(),
                    recording_mbid: None,
                    artist: "Artist".into(),
                    title: "First".into(),
                    beets_id: Some(1),
                    release_mbid: None,
                    album: "Album".into(),
                    match_per_mille: Some(980),
                }],
                failure: None,
            },
            output_tail: "partial fallback tail".into(),
            tasks: TaskCount {
                imported: 1,
                total: 2,
            },
            choices: Some(skipped_choices.clone()),
            user_action: None,
            removals: vec![],
            files: vec![],
            imported_source_paths: vec![cd1.clone()],
            skipped_source_paths: vec![cd2.clone()],
        });

        // 2 files, 1 row -> job.files.len() != owner.rows.len() -> exercises fallback branch.
        let mut album = owned(job(batch.clone(), &lib), &alice(), &["whole-album"]);
        album.mode = ImportMode::Album;
        album.files = vec![cd1.clone(), cd2.clone()];
        album.cleanup_root = Some(dl.clone());
        album.placement = ImportPlacement::CopyOnly;
        finish(queue.submit(album).await).await;

        assert!(!cd1.exists());
        assert!(cd2.exists());
        assert_eq!(queue.import_choices(&alice(), "whole-album"), Ok(skipped_choices));

        let import_dones: Vec<ImportDone> = deps
            .ledger_events()
            .into_iter()
            .filter_map(|e| match e {
                JobEvent::ImportDone(done) => Some(*done),
                _ => None,
            })
            .collect();
        assert_eq!(import_dones.len(), 1);
        let done = &import_dones[0];
        assert_eq!(done.next, ledger::JobState::NeedsDecision);
        assert!(
            done.index.is_some(),
            "IndexWait must still be recorded for imported items"
        );
        assert_eq!(done.import.files, vec![cd2.clone()]);
        assert_eq!(deps.scans(), vec![alice()]);
    }

    #[tokio::test]
    async fn copy_only_deletes_staged_files_before_emitting_imported_event() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let lib = tmp.path().join("lib");
        let (queue, _stub, deps) = queue(StubImporter::new());

        let ok_file = file(&dl, "Ordered Album [6666ffff]/01.flac");
        let observed_exists_on_emit = Arc::new(Mutex::new(None::<bool>));
        let flag = observed_exists_on_emit.clone();
        let watched = ok_file.clone();
        deps.set_on_emit(move |_user, event| {
            if let DownloadEvent::Progress(rows) = event {
                if rows.iter().any(|r| r.state == DownloadState::Imported) {
                    *flag.lock().unwrap() = Some(watched.exists());
                }
            }
        });

        let mut ok_job = owned(job(ok_file.clone(), &lib), &alice(), &["ordered"]);
        ok_job.cleanup_root = Some(dl.clone());
        ok_job.placement = ImportPlacement::CopyOnly;
        finish(queue.submit(ok_job).await).await;

        assert_eq!(
            *observed_exists_on_emit.lock().unwrap(),
            Some(false),
            "staged CopyOnly file must already be deleted before DownloadState::Imported is emitted"
        );
    }

    #[tokio::test]
    async fn active_staging_paths_and_cleanup_evicted_protect_in_flight_job() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let lib = tmp.path().join("lib");
        let in_flight_file = file(&dl, "Running Batch [7777aaaa]/01.flac");

        let (queue, stub, _deps) = queue(StubImporter::new().held());
        let mut running = owned(job(in_flight_file.clone(), &lib), &alice(), &["run"]);
        running.cleanup_root = Some(dl.clone());
        let handle = queue.submit(running.clone()).await;

        tokio::time::timeout(Duration::from_secs(5), async {
            while stub.active() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("worker never started in-flight import");

        let active = queue.active_staging_paths();
        assert!(
            active.contains(&in_flight_file),
            "in-flight file missing from active_staging_paths: {active:?}"
        );

        queue
            .shared
            .cleanup_evicted(vec![Arc::new(running.clone())])
            .await;
        assert!(
            in_flight_file.exists(),
            "cleanup_evicted must not delete a file belonging to an in-flight import"
        );

        stub.release(1);
        finish(handle).await;

        assert!(
            !queue.active_staging_paths().contains(&in_flight_file),
            "completed job path should be cleared from active_staging_paths"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rematch_in_place_breaks_hardlinks_recursively_and_respects_pretend_and_write_lock() {
        use std::os::unix::fs::MetadataExt;

        let tmp = tempfile::tempdir().unwrap();
        let alice_lib = tmp.path().join("alice");
        let bob_lib = tmp.path().join("bob");
        let album_dir = alice_lib.join("Band/Double");
        let disc1 = album_dir.join("Disc 1");
        std::fs::create_dir_all(&disc1).unwrap();
        std::fs::create_dir_all(&bob_lib).unwrap();

        let a_track = disc1.join("01.flac");
        let b_track = bob_lib.join("01.flac");
        std::fs::write(&a_track, b"shared-album-audio").unwrap();
        std::fs::hard_link(&a_track, &b_track).unwrap();
        assert_eq!(std::fs::symlink_metadata(&a_track).unwrap().nlink(), 2);

        let (queue, stub, _deps) = queue(StubImporter::new());

        // 1. Pretend rematch leaves hardlinks untouched.
        let _ = queue
            .rematch_in_place(
                &alice_lib,
                vec![album_dir.clone()],
                ImportMode::Album,
                DriverChoice::Auto,
                true,
            )
            .await;
        assert_eq!(std::fs::symlink_metadata(&a_track).unwrap().nlink(), 2);

        // 2. Real rematch (!pretend) blocks while a read_pair guard is held on alice_lib,
        //    then recursively breaks hardlinks inside Disc 1/ once released.
        let read_guard = queue.folder_locks().read_pair(&alice_lib, &bob_lib).await;
        let q2 = queue.clone();
        let lib2 = alice_lib.clone();
        let dir2 = album_dir.clone();
        let task = tokio::spawn(async move {
            q2.rematch_in_place(&lib2, vec![dir2], ImportMode::Album, DriverChoice::Auto, false)
                .await
        });

        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            stub.rematches().len(),
            1,
            "real rematch must wait for folder read lock before mutating"
        );
        assert_eq!(std::fs::symlink_metadata(&a_track).unwrap().nlink(), 2);

        drop(read_guard);
        let _ = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("rematch should complete after read guard drops")
            .unwrap();
        assert_eq!(stub.rematches().len(), 2);
        assert_eq!(
            std::fs::symlink_metadata(&a_track).unwrap().nlink(),
            1,
            "rematch_in_place must recursively CoW-break nested Disc 1 hardlink"
        );
        assert_eq!(std::fs::symlink_metadata(&b_track).unwrap().nlink(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn import_with_default_placement_breaks_hardlinks_and_copy_only_preserves_them() {
        use std::os::unix::fs::MetadataExt;

        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let peer = tmp.path().join("peer");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&peer).unwrap();

        let (queue, _stub, _deps) = queue(StubImporter::new());

        // CopyOnly leaves hardlinked source intact.
        let src_copy = tmp.path().join("src_copy/01.flac");
        let peer_copy = peer.join("01_copy.flac");
        std::fs::create_dir_all(src_copy.parent().unwrap()).unwrap();
        std::fs::write(&src_copy, b"copy-only").unwrap();
        std::fs::hard_link(&src_copy, &peer_copy).unwrap();
        let mut copy_job = job(src_copy.clone(), &lib);
        copy_job.placement = ImportPlacement::CopyOnly;
        finish(queue.submit(copy_job).await).await;
        assert_eq!(std::fs::symlink_metadata(&src_copy).unwrap().nlink(), 2);

        // Default placement CoW-breaks hardlinked source before calling importer.
        let src_def = tmp.path().join("src_def/01.flac");
        let peer_def = peer.join("01_def.flac");
        std::fs::create_dir_all(src_def.parent().unwrap()).unwrap();
        std::fs::write(&src_def, b"default-placement").unwrap();
        std::fs::hard_link(&src_def, &peer_def).unwrap();
        let mut def_job = job(src_def.clone(), &lib);
        def_job.placement = ImportPlacement::Default;
        finish(queue.submit(def_job).await).await;
        assert_eq!(
            std::fs::symlink_metadata(&src_def).unwrap().nlink(),
            1,
            "ImportPlacement::Default must CoW-break shared hardlinks"
        );
        assert_eq!(std::fs::symlink_metadata(&peer_def).unwrap().nlink(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rematch_in_place_refuses_when_beets_broken_without_breaking_hardlinks() {
        use std::os::unix::fs::MetadataExt;

        let tmp = tempfile::tempdir().unwrap();
        let alice_lib = tmp.path().join("alice");
        let bob_lib = tmp.path().join("bob");
        std::fs::create_dir_all(&alice_lib).unwrap();
        std::fs::create_dir_all(&bob_lib).unwrap();

        let a_track = alice_lib.join("01.flac");
        let b_track = bob_lib.join("01.flac");
        std::fs::write(&a_track, b"shared").unwrap();
        std::fs::hard_link(&a_track, &b_track).unwrap();

        let stub = StubImporter::new();
        stub.set_health(shared::system::ImporterHealth {
            level: shared::system::HealthLevel::Broken,
            issues: vec![shared::system::HealthIssue {
                severity: shared::system::HealthLevel::Broken,
                title: "beets config broken".into(),
                detail: "fix config".into(),
            }],
            facts: vec![],
        });
        let (queue, stub, _deps) = queue(stub);

        let res = queue
            .rematch_in_place(
                &alice_lib,
                vec![a_track.clone()],
                ImportMode::Singleton,
                DriverChoice::Auto,
                false,
            )
            .await;

        assert!(
            matches!(res.outcome, ImportOutcome::Refused { .. }),
            "expected Refused when beets is broken, got {:?}",
            res.outcome
        );
        assert!(
            stub.rematches().is_empty(),
            "broken beets must be refused before invoking importer"
        );
        assert_eq!(
            std::fs::symlink_metadata(&a_track).unwrap().nlink(),
            2,
            "refused rematch must not needlessly break shared hardlinks"
        );
    }

    #[tokio::test]
    async fn relocate_file_waits_for_folder_write_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let peer = tmp.path().join("peer");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&peer).unwrap();
        let file = lib.join("track.flac");
        std::fs::write(&file, b"audio").unwrap();

        let (queue, _stub, _deps) = queue(StubImporter::new());
        let read_guard = queue.folder_locks().read_pair(&lib, &peer).await;

        let q2 = queue.clone();
        let lib2 = lib.clone();
        let file2 = file.clone();
        let handle = tokio::spawn(async move { q2.relocate_file(&lib2, &file2).await });

        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            !handle.is_finished(),
            "relocate_file must block while folder read lock is held"
        );

        drop(read_guard);
        let reloc = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("relocate_file should finish after read guard drops")
            .unwrap();
        assert!(reloc.failure.is_none(), "{:?}", reloc.failure);
    }

    #[tokio::test]
    async fn locked_ownerless_job_yields_worker_to_queued_job_while_waiting_to_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        let src1 = file(tmp.path(), "dl/ownerless_locked.flac");
        let src2 = file(tmp.path(), "dl/second_job.flac");

        let stub = Arc::new(StubImporter::new());
        // First call (job 1 attempt 1) hits LibraryLocked; second call (job 2) and third
        // call (job 1 retry) succeed immediately.
        stub.script(ImportResult::failed(
            FailKind::LibraryLocked,
            "sqlite3.OperationalError: database is locked".into(),
        ));
        let deps = RecordingDeps::new(stub.clone());
        let waits = Waits {
            locked: vec![Duration::from_millis(300)],
            lookup: vec![],
        };
        let queue = ImportQueue::with_waits(deps, waits);

        let h1 = queue.submit(job(src1.clone(), &lib)).await;
        let h2 = queue.submit(job(src2.clone(), &lib)).await;

        let started = std::time::Instant::now();
        let out2 = tokio::time::timeout(Duration::from_millis(150), h2.wait())
            .await
            .expect("second job must proceed without waiting for ownerless lock retry backoff");
        assert!(
            matches!(out2.result.outcome, ImportOutcome::Imported { .. }),
            "expected second job to import, got {:?}",
            out2.result.outcome
        );
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "second job waited too long: {:?}",
            started.elapsed()
        );
        // While job 1 is sleeping on its lock retry timer, its staged file remains protected.
        assert!(
            queue.active_staging_paths().contains(&src1),
            "sleeping ownerless job path must stay in active_staging_paths"
        );

        let out1 = tokio::time::timeout(Duration::from_secs(2), h1.wait())
            .await
            .expect("ownerless job should complete after retry backoff");
        assert!(
            matches!(out1.result.outcome, ImportOutcome::Imported { .. }),
            "expected ownerless job to import on retry, got {:?}",
            out1.result.outcome
        );
        assert_eq!(stub.calls(), 3);
    }
}
