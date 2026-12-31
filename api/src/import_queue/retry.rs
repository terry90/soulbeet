//! The last job of each row that was not imported, so the row can be
//! retried without the client naming any path. Kept in memory per user;
//! after a restart the ledger's kept imports are restored.

use super::choice::{
    another_import, files_gone, nothing_to_retry, resolve, validate_tag_overrides_for_mode,
};
use super::{
    source_changed, Duplicates, FileStamp, ImportHandle, ImportJob, ImportQueue, JobOwner,
    IMPORT_QUEUE,
};
use crate::auth::UserId;
use crate::core::acquire::discardable;
use crate::core::discovery::Replace;
use crate::core::folders::no_library_folder;
use crate::ledger::{self, JobEvent};
use sha2::{Digest, Sha256};
use shared::download::{
    AsIsTagOverrides, DiscardOutcome, DiscardPreview, DiscardReport, DownloadEvent,
    DownloadProgress, DownloadState, ImportChoice, ImportRefusal, JobSlot, KeptImport,
    MatchChoices, MatchKind,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use soulbeet::playlist_import::MAX_PLAYLIST_TRACKS;
use soulbeet::tags::{read_tags, write_tags_checked, WantedTags};
use soulbeet::{DriverChoice, ImportMode, ImportOutcome, ImportPlacement, SkipReason};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tracing::{info, warn};

/// Maximum number of distinct kept import jobs retained per user, far above what the largest
/// playlist can leave to decide. When exceeded, the oldest complete job is evicted as a whole (never
/// slicing an album in half), its staged files are deleted from disk and its rows say so.
const MAX_JOBS_PER_USER: usize = 4 * MAX_PLAYLIST_TRACKS;

/// Whether a job of `duplicates` that ended with `outcome` is kept for a retry.
/// Not when it imported, when nothing was left to import, or when it skipped
/// what the library has: no retry can fix those.
pub(super) fn keeps_retry(outcome: &ImportOutcome, duplicates: &Duplicates) -> bool {
    !matches!(
        outcome,
        ImportOutcome::Imported { .. } | ImportOutcome::Skipped(SkipReason::NothingToImport)
    ) && !skipped_duplicate(outcome, duplicates)
}

/// Whether a job of `duplicates` that ended with `outcome` skipped what the
/// library has because it was asked to.
pub(super) fn skipped_duplicate(outcome: &ImportOutcome, duplicates: &Duplicates) -> bool {
    matches!(duplicates, Duplicates::Skip)
        && matches!(
            outcome,
            ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { .. })
        )
}

/// When `rows` tell their person the queue runs their import again by itself, in Unix seconds.
fn promised_at(rows: &[DownloadProgress]) -> Option<i64> {
    // An older version promised it for a locked library only, without the time.
    let promised_before = |row: &DownloadProgress| {
        (row.failure.as_ref()).is_some_and(|failure| {
            failure.code == FailureCode::ImportLibraryLocked
                && failure.retry_after_seconds.is_some()
        })
    };
    let told = rows.iter().find_map(|row| row.tries_again_at);
    told.or_else(|| rows.iter().any(promised_before).then_some(0))
}

/// A kept import discarded: its rows' items, and its files that were not deleted.
#[derive(Debug)]
pub struct Discarded {
    pub items: Vec<String>,
    pub files_left: Vec<FileLeft>,
}

/// A downloaded file of a discarded import that is still on disk, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct FileLeft {
    pub path: PathBuf,
    pub failure: Failure,
}

/// A file of a discarded import was not deleted (`cause`): a person removes it.
fn not_deleted(cause: &str) -> Failure {
    Failure::new(
        FailureCode::DeleteFailed,
        Stage::Import,
        RetryAdvice::NeedsUser,
        "Soulbeet could not delete this downloaded file; it stays on disk",
    )
    .with_cause(Service::Filesystem, None, cause.to_string())
}

/// Why a kept import ended that had to make room for a newer one.
fn made_room() -> Failure {
    Failure::new(
        FailureCode::ImportFilesGone,
        Stage::Import,
        RetryAdvice::NotRetryable,
        "Too many downloads were waiting for a decision, so Soulbeet deleted the one that had \
         waited longest. Download the music again",
    )
}

/// A row whose kept import is gone: there is nothing left to decide.
fn let_go(row: DownloadProgress) -> DownloadProgress {
    DownloadProgress {
        retryable: false,
        local_path: None,
        ..row.without_failure().with_state(DownloadState::Cancelled)
    }
}

struct Kept {
    /// Order of recording, for dropping the oldest complete job.
    seq: u64,
    /// Shared by all rows of the job.
    job: Arc<ImportJob>,
}

/// Outcome of recording a job into [`RetryStore`].
#[derive(Default)]
pub(super) struct Recorded {
    /// Ledger slots of replaced or evicted entries that must be dismissed.
    pub(super) dropped: Vec<JobSlot>,
    /// Whole jobs evicted due to `MAX_JOBS_PER_USER` whose staged files should be deleted.
    pub(super) evicted: Vec<Arc<ImportJob>>,
    /// The rows that were still kept for the evicted jobs, as they end now.
    pub(super) ended: Vec<DownloadProgress>,
}

#[derive(Clone, Copy)]
pub(crate) enum RetryKey<'a> {
    Item(&'a str),
    TrackJob(&'a str),
}

impl RetryKey<'_> {
    fn find(self, user: &HashMap<String, Kept>) -> Option<&Kept> {
        match self {
            Self::Item(item) => user.get(item),
            // Resolve under the same lock as the take. An item name can be reused by a later job.
            Self::TrackJob(id) => user.values().find(|kept| {
                let Some(owner) = &kept.job.owner else { return false };
                matches!(owner.rows.as_slice(), [row] if row.job.as_ref().is_some_and(|s| s.job == id))
            }),
        }
    }
}

impl ImportJob {
    /// Names what a kept import would bring into the library. The same files, asked for by the
    /// same rows, keep it through every retry; the songs of a split album have names of their own.
    fn name(&self) -> String {
        let rows = self.owner.iter().flat_map(|owner| &owner.rows);
        let slots: Vec<_> = rows.map(|row| (&row.item, &row.job)).collect();
        let holds = format!("{:?}", (self.mode, slots, &self.sources, &self.files));
        format!("{:x}", Sha256::digest(holds))
    }

    /// Refuses when it is not the import its person saw. None from an older client says nothing.
    fn check_seen(&self, seen: Option<&str>) -> Result<(), ImportRefusal> {
        match seen {
            Some(name) if name != self.name() => Err(another_import()),
            _ => Ok(()),
        }
    }

    /// None when a folder stands for files nobody counted.
    fn file_count(&self) -> Option<u32> {
        let are_files = !self.files.is_empty() && self.files.iter().all(|file| !file.is_dir());
        (are_files.then_some(self.files.len())).and_then(|count| u32::try_from(count).ok())
    }

    /// The matches it can pick from.
    fn found(&self) -> MatchChoices {
        self.choices.as_deref().cloned().unwrap_or(MatchChoices {
            kind: match self.mode {
                ImportMode::Album => MatchKind::Album,
                ImportMode::Singleton => MatchKind::Track,
            },
            candidates: vec![],
            missing_tags: false,
            job: None,
            files: None,
        })
    }
}

impl Kept {
    fn row(&self, item: &str) -> Option<&DownloadProgress> {
        let owner = self.job.owner.as_ref()?;
        owner.rows.iter().find(|row| row.item == item)
    }

    /// The ledger slot of the job's row for `item`.
    fn slot(&self, item: &str) -> Option<JobSlot> {
        self.row(item)?.job.clone()
    }

    /// Whether taking `job` takes this entry too: both hold the same downloads.
    fn goes_with(&self, job: &ImportJob) -> bool {
        self.job.sources == job.sources
            && self.job.files == job.files
            && self.job.stamps == job.stamps
    }
}

/// A kept import with all that a discard of it takes.
#[derive(Clone)]
struct Held {
    job: Arc<ImportJob>,
    /// The rows still kept for these downloads, by item: not one a later job took over.
    rows: Vec<DownloadProgress>,
    /// The job's files that no other kept import needs.
    files: Vec<PathBuf>,
}

impl Held {
    fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.job, &other.job) && self.rows == other.rows && self.files == other.files
    }

    fn items(&self) -> Vec<String> {
        self.rows.iter().map(|row| row.item.clone()).collect()
    }

    /// The files a discard deletes now, and what its person is shown and confirms.
    async fn review(&self, user: &UserId) -> (Vec<PathBuf>, DiscardPreview) {
        let originals = self.job.originals();
        let files = match &self.job.cleanup_root {
            Some(root) => discardable(&self.files, root, &originals).await,
            None => vec![],
        };
        let stamped: Vec<_> = files
            .iter()
            .map(|file| (file, originals.get(file)))
            .collect();
        let slots: Vec<_> = self.rows.iter().map(|row| (&row.item, &row.job)).collect();
        let holds = format!("{:?}", (user, slots, &self.job.cleanup_root, stamped));
        let preview = DiscardPreview {
            scope: format!("{:x}", Sha256::digest(holds)),
            items: self.items(),
            files: names(&files, &files),
        };
        (files, preview)
    }
}

/// A kept import whose files were read, still kept for as long as `unchanged` is held.
struct Reviewed<'a> {
    held: Held,
    files: Vec<PathBuf>,
    preview: DiscardPreview,
    unchanged: tokio::sync::MutexGuard<'a, ()>,
}

/// Each of `files` as its person knows it, below the folder all of `among` share.
fn names(files: &[PathBuf], among: &[PathBuf]) -> Vec<String> {
    let shared = among.first().and_then(|first| {
        first
            .ancestors()
            .skip(1)
            .find(|folder| among.iter().all(|file| file.starts_with(folder)))
    });
    files
        .iter()
        .map(|file| {
            let name = shared.and_then(|folder| file.strip_prefix(folder).ok());
            name.unwrap_or(file).display().to_string()
        })
        .collect()
}

impl ImportJob {
    /// Validate before offering a decision after a restart, splitting an
    /// album, or allowing edits. The worker checks again after its queue wait.
    pub(crate) async fn check_kept_input(&self) -> Result<(), ImportRefusal> {
        if self.placement == ImportPlacement::CopyOnly {
            let Some(current) = self.file_stamps().await else {
                return Err(files_gone());
            };
            if current.is_empty() || self.stamps.as_ref() != Some(&current) {
                return Err(ImportRefusal {
                    failure: match &self.stamps {
                        None => crate::core::reconcile::unconfirmed_import(),
                        Some(_) => source_changed(),
                    },
                    kept: KeptImport::Gone,
                });
            }
        } else if !self.holds_audio().await {
            return Err(files_gone());
        }
        Ok(())
    }

    /// Whether one of the job's rows is `slot`.
    fn has_slot(&self, slot: &JobSlot) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|owner| owner.rows.iter().any(|row| row.job.as_ref() == Some(slot)))
    }
}

#[derive(Default)]
struct Store {
    next_seq: u64,
    /// user id -> row item -> job
    users: HashMap<UserId, HashMap<String, Kept>>,
}

#[derive(Default)]
pub(super) struct RetryStore {
    store: Mutex<Store>,
}

impl RetryStore {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keeps the job for each of its rows when `keep`, and drops what its
    /// rows kept before otherwise. Enforces `MAX_JOBS_PER_USER` by evicting the
    /// oldest complete job (all of its rows together) so albums are never
    /// sliced in half. Returns dismissed slots and evicted whole jobs so their
    /// staged files can be deleted outside the lock.
    pub(super) fn record(&self, job: &Arc<ImportJob>, keep: bool) -> Recorded {
        let Some(owner) = &job.owner else {
            return Recorded::default();
        };
        let mut dropped = vec![];
        let mut evicted = vec![];
        let mut ended = vec![];
        let mut store = self.store();
        let seq = store.next_seq;
        store.next_seq += 1;
        let user = store.users.entry(owner.user_id.clone()).or_default();
        for row in &owner.rows {
            let before = if keep {
                let kept = Kept {
                    seq,
                    job: job.clone(),
                };
                user.insert(row.item.clone(), kept)
            } else {
                user.remove(&row.item)
            };
            dropped.extend(
                before
                    .and_then(|kept| kept.slot(&row.item))
                    .filter(|slot| !job.has_slot(slot)),
            );
        }
        // No user has more jobs than rows, so the jobs are only counted when it can matter.
        while user.len() > MAX_JOBS_PER_USER {
            let mut distinct_jobs: HashMap<usize, (u64, Arc<ImportJob>)> = HashMap::new();
            for kept in user.values() {
                let ptr = Arc::as_ptr(&kept.job) as usize;
                distinct_jobs
                    .entry(ptr)
                    .and_modify(|(min_seq, _)| {
                        if kept.seq < *min_seq {
                            *min_seq = kept.seq;
                        }
                    })
                    .or_insert_with(|| (kept.seq, kept.job.clone()));
            }
            if distinct_jobs.len() <= MAX_JOBS_PER_USER {
                break;
            }
            let Some((_, (_, oldest_job))) =
                distinct_jobs.into_iter().min_by_key(|(_, (seq, _))| *seq)
            else {
                break;
            };
            user.retain(|item, kept| {
                if !Arc::ptr_eq(&kept.job, &oldest_job) {
                    return true;
                }
                dropped.extend(kept.slot(item).filter(|slot| !job.has_slot(slot)));
                let row = kept.row(item).cloned();
                ended.extend(row.map(|row| let_go(row).with_failure(made_room())));
                false
            });
            evicted.push(oldest_job);
        }
        if user.is_empty() {
            store.users.remove(&owner.user_id);
        }
        Recorded { dropped, evicted, ended }
    }

    /// Every staged file and source path currently referenced by any kept job
    /// across all users.
    pub(super) fn all_kept_paths(&self) -> HashSet<PathBuf> {
        let store = self.store();
        let mut paths = HashSet::new();
        for user in store.users.values() {
            for kept in user.values() {
                paths.extend(kept.job.files.iter().cloned());
                paths.extend(kept.job.sources.iter().cloned());
            }
        }
        paths
    }

    /// Removes and returns the job for `key` once `accept` takes it, along
    /// with every entry of its sources, so no row of it can resubmit it a
    /// second time. A job `accept` refuses stays kept. Also returns the slots
    /// of other jobs' rows whose entries went with it.
    fn take<T>(
        &self,
        owner: &UserId,
        key: RetryKey<'_>,
        accept: impl FnOnce(&ImportJob) -> Result<T, ImportRefusal>,
    ) -> Result<(Arc<ImportJob>, T, Vec<JobSlot>), ImportRefusal> {
        let mut store = self.store();
        let user = store.users.get_mut(owner).ok_or_else(nothing_to_retry)?;
        let kept = key.find(user).ok_or_else(nothing_to_retry)?;
        let accepted = accept(&kept.job)?;
        let job = kept.job.clone();
        let mut dropped = vec![];
        user.retain(|item, kept| {
            if !kept.goes_with(&job) {
                return true;
            }
            dropped.extend(kept.slot(item).filter(|slot| !job.has_slot(slot)));
            false
        });
        if user.is_empty() {
            store.users.remove(owner);
        }
        Ok((job, accepted, dropped))
    }

    fn peek(&self, owner: &UserId, key: RetryKey<'_>) -> Option<Arc<ImportJob>> {
        let store = self.store();
        Some(key.find(store.users.get(owner)?)?.job.clone())
    }

    /// What taking the job of `key` takes with it.
    fn held(&self, owner: &UserId, key: RetryKey<'_>) -> Option<Held> {
        let store = self.store();
        let user = store.users.get(owner)?;
        let job = key.find(user)?.job.clone();
        let mut rows: Vec<DownloadProgress> = (user.iter())
            .filter(|(_, kept)| kept.goes_with(&job))
            .filter_map(|(item, kept)| kept.row(item).cloned())
            .collect();
        rows.sort_by(|a, b| a.item.cmp(&b.item));
        let elsewhere: HashSet<&PathBuf> = (store.users.iter())
            .flat_map(|(id, user)| user.values().map(move |kept| (id, kept)))
            .filter(|(id, kept)| *id != owner || !kept.goes_with(&job))
            .flat_map(|(_, kept)| kept.job.files.iter().chain(&kept.job.sources))
            .collect();
        let files = (job.files.iter())
            .filter(|file| !elsewhere.contains(file))
            .cloned()
            .collect();
        Some(Held { job, rows, files })
    }
}

impl ImportQueue {
    /// A retry has already removed these rows from the store. Settle them
    /// even when the automatic retry has no caller to show the refusal.
    async fn check_taken(&self, job: &ImportJob) -> Result<(), ImportRefusal> {
        let Err(refusal) = job.check_kept_input().await else {
            return Ok(());
        };
        self.end_taken(job, refusal.failure.clone()).await;
        Err(refusal)
    }

    /// Tells the rows of `job`, which the store no longer has, that nothing is left to import.
    async fn end_taken(&self, job: &ImportJob, failure: Failure) {
        let Some(owner) = &job.owner else {
            return;
        };
        let rows = owner.rows.iter().map(|row| {
            DownloadProgress {
                retryable: false,
                local_path: None,
                ..row.clone()
            }
            .failed_with(failure.clone())
        });
        let rows: Vec<_> = rows.collect();
        self.shared.deps.record(JobEvent::Slots {
            state: ledger::JobState::Failed,
            rows: rows.clone(),
        });
        let told = DownloadEvent::Progress(rows);
        self.shared.deps.emit(&owner.user_id, told).await;
    }

    pub async fn retry(
        &self,
        user: &UserId,
        item: &str,
        choice: ImportChoice,
    ) -> Result<(), ImportRefusal> {
        self.retry_by(user, RetryKey::Item(item), choice).await
    }

    /// `retry` for a person who saw the matches of `job`: another import kept for `item` by now
    /// is not theirs to decide with that choice.
    pub async fn retry_seen(
        &self,
        user: &UserId,
        item: &str,
        choice: ImportChoice,
        job: Option<&str>,
    ) -> Result<(), ImportRefusal> {
        self.retry_with(user, RetryKey::Item(item), choice, job, |duplicates| {
            duplicates
        })
        .await
    }

    pub(crate) async fn retry_by(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
        choice: ImportChoice,
    ) -> Result<(), ImportRefusal> {
        self.retry_with(user, key, choice, None, |duplicates| duplicates)
            .await
    }

    /// `retry` decided by a connected app, which removes earlier copies only as `replace` says
    /// (`Duplicates::for_app`).
    pub(crate) async fn retry_for_app(
        &self,
        user: &UserId,
        item: &str,
        choice: ImportChoice,
        replace: Replace,
    ) -> Result<(), ImportRefusal> {
        self.retry_with(user, RetryKey::Item(item), choice, None, |duplicates| {
            duplicates.for_app(replace)
        })
        .await
    }

    /// `retry`, the kept import's duplicates rule passed through `rule`. Refused when it is not the
    /// one `seen` names, which then stays kept.
    async fn retry_with(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
        choice: ImportChoice,
        seen: Option<&str>,
        rule: impl FnOnce(Duplicates) -> Duplicates,
    ) -> Result<(), ImportRefusal> {
        if matches!(choice, ImportChoice::AsSingletons) {
            return self.resubmit_as_singletons(user, key, seen, rule).await;
        }
        let raw_overrides = match &choice {
            ImportChoice::AsIsWithTags(overrides) => Some(overrides.clone()),
            _ => None,
        };
        let (kept_original, job, validated_overrides) = {
            // A finish recording what it kept cannot be split by the take.
            let _emit = self.shared.emit_lock.lock().await;
            let (original, (job, validated), dropped) =
                self.shared.retries.take(user, key, |kept| {
                    kept.check_seen(seen)?;
                    let driver_choice = resolve(&choice, kept)?;
                    let validated = match &raw_overrides {
                        Some(ov) => Some(validate_tag_overrides_for_mode(ov, kept.mode)?),
                        None => None,
                    };
                    Ok((
                        ImportJob {
                            choice: driver_choice,
                            duplicates: rule(kept.duplicates.clone()),
                            // A person's retry gets every automatic run again.
                            automatic_runs: Default::default(),
                            ..kept.clone()
                        },
                        validated,
                    ))
                })?;
            self.shared.dismiss(dropped);
            (original, job, validated)
        };
        self.submit_taken(user, kept_original, job, validated_overrides)
            .await
    }

    /// Splits a skipped album import into per-file singleton imports (when its
    /// tracked files align 1-to-1 with its rows) or re-runs it in
    /// `ImportMode::Singleton`, clearing stale album match candidates.
    async fn resubmit_as_singletons(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
        seen: Option<&str>,
        rule: impl FnOnce(Duplicates) -> Duplicates,
    ) -> Result<(), ImportRefusal> {
        let (kept_original, duplicates) = {
            let _emit = self.shared.emit_lock.lock().await;
            let (original, duplicates, dropped) = self.shared.retries.take(user, key, |kept| {
                kept.check_seen(seen)?;
                let _ = resolve(&ImportChoice::AsSingletons, kept)?;
                Ok(rule(kept.duplicates.clone()))
            })?;
            self.shared.dismiss(dropped);
            (original, duplicates)
        };
        self.check_taken(&kept_original).await?;

        let per_file_jobs = kept_original
            .owner
            .as_ref()
            .filter(|owner| {
                !kept_original.files.is_empty()
                    && kept_original.files.len() == owner.rows.len()
                    && kept_original.files.iter().all(|p| !p.is_dir())
            })
            .map(|owner| {
                kept_original
                    .files
                    .iter()
                    .zip(owner.rows.iter())
                    .enumerate()
                    .map(|(i, (file, row))| ImportJob {
                        stamps: kept_original
                            .stamps
                            .as_ref()
                            .and_then(|stamps| stamps.get(i))
                            .map(|&stamp| vec![stamp]),
                        sources: vec![file.clone()],
                        files: vec![file.clone()],
                        target: kept_original.target.clone(),
                        mode: ImportMode::Singleton,
                        owner: Some(JobOwner {
                            user_id: owner.user_id.clone(),
                            rows: vec![row.clone()],
                        }),
                        snapshot_target: kept_original.snapshot_target,
                        cleanup_root: kept_original.cleanup_root.clone(),
                        choice: DriverChoice::Auto,
                        choices: None,
                        duplicates: duplicates.clone(),
                        last_run: None,
                        automatic_runs: Default::default(),
                        placement: kept_original.placement,
                    })
                    .collect::<Vec<_>>()
            });

        if let Some(jobs) = per_file_jobs {
            for single_job in jobs {
                let _ = self.submit_captured(single_job).await;
            }
        } else {
            let sources = if !kept_original.files.is_empty()
                && kept_original.files.iter().all(|p| !p.is_dir())
            {
                kept_original.files.clone()
            } else {
                kept_original.sources.clone()
            };
            let single_job = ImportJob {
                sources,
                mode: ImportMode::Singleton,
                choice: DriverChoice::Auto,
                choices: None,
                duplicates,
                last_run: None,
                automatic_runs: Default::default(),
                ..(*kept_original).clone()
            };
            let _ = self.submit_captured(single_job).await;
        }
        Ok(())
    }

    /// Starts `run_again` of `job` after `wait`. Not async, as `enqueue` is not: the run's
    /// future awaits a finish, so the check that it is `Send` cannot sit in a finish.
    pub(super) fn retry_later(self, job: Arc<ImportJob>, wait: Duration) {
        tokio::spawn(self.run_again(job, wait));
    }

    /// Runs `job`, kept for its rows' Retry, again after `wait`, as a retry would, unless a
    /// person retried, discarded or replaced it meanwhile. It goes where its folder is by then.
    async fn run_again(self, job: Arc<ImportJob>, wait: Duration) {
        tokio::time::sleep(wait).await;
        let Some(owner) = &job.owner else {
            return;
        };
        let Some(row) = owner.rows.first() else {
            return;
        };
        let library = self.shared.deps.library_of(&job).await;
        let taken = {
            // A finish recording what it kept cannot be split by the take.
            let _emit = self.shared.emit_lock.lock().await;
            let is_it = |kept: &ImportJob| match std::ptr::eq(kept, Arc::as_ptr(&job)) {
                true => Ok(()),
                false => Err(nothing_to_retry()),
            };
            let taken = (self.shared.retries).take(&owner.user_id, RetryKey::Item(&row.item), is_it);
            taken.map(|(.., dropped)| self.shared.dismiss(dropped))
        };
        let retried = match (taken, library) {
            (Ok(()), Some(target)) => {
                let next = ImportJob {
                    target,
                    ..(*job).clone()
                };
                self.submit_taken(&owner.user_id, job.clone(), next, None).await
            }
            (Ok(()), None) => {
                self.end_taken(&job, no_library_folder()).await;
                Ok(())
            }
            (Err(refusal), _) => Err(refusal),
        };
        if let Err(refusal) = retried {
            info!(
                "No automatic run of {:?}: {}",
                job.sources, refusal.failure.message
            );
        }
    }

    async fn submit_taken(
        &self,
        user: &UserId,
        kept_original: Arc<ImportJob>,
        mut job: ImportJob,
        tag_overrides: Option<AsIsTagOverrides>,
    ) -> Result<(), ImportRefusal> {
        self.check_taken(&job).await?;
        let is_as_is = job.choice == DriverChoice::AsIs;
        let user_id = user.to_string();
        if let Some(ref overrides) = tag_overrides {
            let fallback_root = crate::config::CONFIG.download_path();
            if let Err(err_msg) =
                stamp_tags_on_job(&mut job, overrides, Some(fallback_root.as_path())).await
            {
                let mut kept_original = kept_original;
                // Earlier tracks in an album may already have been retagged.
                let is_changed = kept_original.stamps != job.stamps;
                if is_changed {
                    Arc::make_mut(&mut kept_original).stamps = job.stamps;
                }
                let evicted = {
                    let _emit = self.shared.emit_lock.lock().await;
                    self.shared.keep(&kept_original, true).await
                };
                self.shared.cleanup_evicted(evicted).await;
                // Its run that waits looks for the job as it was before.
                if is_changed && !kept_original.automatic_runs.is_none() {
                    let soon = self.shared.waits.after_restart(0, 0);
                    self.clone().retry_later(kept_original, soon);
                }
                return Err(ImportRefusal {
                    failure: Failure::new(
                        FailureCode::ImportChoiceInvalid,
                        Stage::Import,
                        RetryAdvice::NeedsDecision,
                        format!("Could not write tags before as-is import: {err_msg}"),
                    ),
                    kept: KeptImport::Kept,
                });
            }
        }
        let handle = self.submit_captured(job).await;
        if is_as_is && Arc::ptr_eq(&self.shared, &IMPORT_QUEUE.shared) {
            tokio::spawn(mark_as_is_on_success(handle, user_id, tag_overrides));
        }
        Ok(())
    }

    /// Keeps `job` for its rows' Retry as a finished automatic run would have
    /// (a kept import read back after a restart), only while the original
    /// files are still present and unchanged. When `shown`, the rows its last
    /// run left, say the queue runs it again by itself, the queue does.
    pub async fn restore(
        &self,
        job: ImportJob,
        shown: &[DownloadProgress],
    ) -> Result<(), ImportRefusal> {
        job.check_kept_input().await?;
        let job = Arc::new(job);
        let evicted = {
            let _emit = self.shared.emit_lock.lock().await;
            let evicted = self.shared.keep(&job, true).await;
            if let Some(at) = promised_at(shown) {
                let now = chrono::Utc::now().timestamp();
                let wait = self.shared.waits.after_restart(at, now);
                // The Arc the store keeps, which `run_again` looks for.
                self.clone().retry_later(job, wait);
            }
            evicted
        };
        self.shared.cleanup_evicted(evicted).await;
        Ok(())
    }

    /// The kept job of `item`, left kept: its sources, mode, matches and last run.
    pub fn kept(&self, user: &UserId, item: &str) -> Result<Arc<ImportJob>, ImportRefusal> {
        self.kept_by(user, RetryKey::Item(item))
    }

    fn kept_by(&self, user: &UserId, key: RetryKey<'_>) -> Result<Arc<ImportJob>, ImportRefusal> {
        self.shared
            .retries
            .peek(user, key)
            .ok_or_else(nothing_to_retry)
    }

    /// What the kept job of `item` can pick from, leaving it kept.
    pub fn import_choices(&self, user: &UserId, item: &str) -> Result<MatchChoices, ImportRefusal> {
        self.choices_by(user, RetryKey::Item(item))
    }

    /// `import_choices` with what names the import, for `retry_seen`, and its number of files.
    pub fn choices_seen(&self, user: &UserId, item: &str) -> Result<MatchChoices, ImportRefusal> {
        let job = self.kept_by(user, RetryKey::Item(item))?;
        Ok(MatchChoices {
            job: Some(job.name()),
            files: job.file_count(),
            ..job.found()
        })
    }

    pub(crate) fn choices_by(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
    ) -> Result<MatchChoices, ImportRefusal> {
        Ok(self.kept_by(user, key)?.found())
    }

    /// Takes the kept job of `item` as a retry takes it, so a retry after it
    /// finds nothing, dismisses its rows' slots and deletes its own downloaded
    /// files under its cleanup root (a job without one keeps them). Taken before the
    /// delete, so a deleted file was never also resubmitted. The job with the
    /// files it could not delete, which stay on disk, or nothing_to_retry().
    pub async fn discard(&self, user: &UserId, item: &str) -> Result<Discarded, ImportRefusal> {
        self.discard_by(user, RetryKey::Item(item)).await
    }

    pub(crate) async fn discard_by(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
    ) -> Result<Discarded, ImportRefusal> {
        let held = {
            let _emit = self.shared.emit_lock.lock().await;
            let held = self.held_by(user, key)?;
            self.stop(user, key, &held).await?;
            held
        };
        let files_left = self.delete_downloads(&held.job, &held.files).await;
        Ok(Discarded {
            items: held.items(),
            files_left,
        })
    }

    /// What a discard of the kept job of `key` would delete now, for its person to look at.
    pub(crate) async fn preview_discard(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
    ) -> Result<DiscardPreview, ImportRefusal> {
        Ok(self.review(user, key).await?.preview)
    }

    /// `discard_by`, only of what the person confirmed: while `scope` is still the one
    /// `preview_discard` gives, and nothing outside its files.
    pub(crate) async fn discard_reviewed(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
        scope: &str,
    ) -> Result<DiscardOutcome, ImportRefusal> {
        let Reviewed {
            held,
            files,
            preview,
            unchanged,
        } = self.review(user, key).await?;
        if preview.scope != scope {
            return Ok(DiscardOutcome::Changed(preview));
        }
        self.stop(user, key, &held).await?;
        drop(unchanged);
        let left: Vec<PathBuf> = (self.delete_downloads(&held.job, &files).await)
            .into_iter()
            .map(|file| file.path)
            .collect();
        Ok(DiscardOutcome::Discarded(DiscardReport {
            items: preview.items,
            deleted: files.len() - left.len(),
            left: names(&left, &files),
        }))
    }

    /// The kept job of `key` with what its discard would delete. Its files are read outside the
    /// lock, and a discard that took it meanwhile deletes them, so they count only while the job
    /// is still kept.
    async fn review(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
    ) -> Result<Reviewed<'_>, ImportRefusal> {
        loop {
            let held = self.held_by(user, key)?;
            let (files, preview) = held.review(user).await;
            let unchanged = self.shared.emit_lock.lock().await;
            if self.held_by(user, key)?.is(&held) {
                return Ok(Reviewed {
                    held,
                    files,
                    preview,
                    unchanged,
                });
            }
        }
    }

    fn held_by(&self, user: &UserId, key: RetryKey<'_>) -> Result<Held, ImportRefusal> {
        (self.shared.retries)
            .held(user, key)
            .ok_or_else(nothing_to_retry)
    }

    /// Takes `held`, the kept job of `key`, out of the store, dismisses its slots and tells its
    /// person's rows. Under the emit lock, as `held` was read.
    async fn stop(
        &self,
        user: &UserId,
        key: RetryKey<'_>,
        held: &Held,
    ) -> Result<(), ImportRefusal> {
        let (job, (), dropped) = self.shared.retries.take(user, key, |_| Ok(()))?;
        let own = job.owner.iter().flat_map(|owner| &owner.rows);
        let mut slots: Vec<JobSlot> = own.filter_map(|row| row.job.clone()).collect();
        slots.extend(dropped);
        self.shared.dismiss(slots);
        let cancelled: Vec<DownloadProgress> = held.rows.iter().cloned().map(let_go).collect();
        self.shared
            .deps
            .emit(user, DownloadEvent::Progress(cancelled))
            .await;
        Ok(())
    }

    /// Deletes `files` of a stopped `job`, except any an import needs since. Those still on disk.
    async fn delete_downloads(&self, job: &ImportJob, files: &[PathBuf]) -> Vec<FileLeft> {
        let Some(root) = &job.cleanup_root else {
            return vec![];
        };
        let needed = self.shared.active_staging_paths();
        let (keep, delete): (Vec<PathBuf>, Vec<PathBuf>) = files
            .iter()
            .cloned()
            .partition(|file| needed.contains(file));
        let mut left: Vec<FileLeft> = keep
            .into_iter()
            .map(|path| FileLeft {
                path,
                failure: not_deleted("another import needs it"),
            })
            .collect();
        for (path, e) in job.discard_staged(&delete, root).await {
            warn!(
                "Could not delete the discarded import {}: {e}",
                path.display()
            );
            // A file gone already is not left, nor is a folder left behind.
            if e.kind() != std::io::ErrorKind::NotFound && delete.contains(&path) {
                left.push(FileLeft {
                    path,
                    failure: not_deleted(&e.to_string()),
                });
            }
        }
        left
    }
}

/// Infers a track number and human-readable title from an audio filename stem
/// when an album file lacks embedded tags.
pub(crate) fn infer_track_from_filename(path: &Path, fallback_index: u32) -> (u32, String) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let normalized = if !stem.contains(' ') && stem.contains('_') {
        stem.replace('_', " ")
    } else {
        stem.to_string()
    };
    let s = normalized.trim();

    let (track_no, raw_title) = parse_leading_track_number(s).unwrap_or((fallback_index, s));

    let cleaned = raw_title
        .trim()
        .trim_start_matches(['-', '.', '_', ')', ':'])
        .trim();
    let title = if cleaned.is_empty() {
        format!("Track {:02}", track_no)
    } else {
        cleaned.to_string()
    };
    (track_no, title)
}

/// Parses a leading track number (including optional disc prefix such as `1-02`
/// or `2.03`) from a filename stem.
fn parse_leading_track_number(s: &str) -> Option<(u32, &str)> {
    let bytes = s.as_bytes();
    let first_digits_end = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if first_digits_end == 0 || first_digits_end > 3 {
        return None;
    }
    let after_first = &s[first_digits_end..];
    // Disc-Track format: e.g. `1-02 Title`, `1-02 - Title`, `2.03 Title`
    if first_digits_end <= 2 && after_first.starts_with(['-', '.']) {
        let rest_after_sep = &after_first[1..];
        let second_digits_end = rest_after_sep
            .as_bytes()
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if (1..=3).contains(&second_digits_end) {
            let after_second = &rest_after_sep[second_digits_end..];
            if after_second.is_empty()
                || after_second.starts_with([' ', '-', '.', '_', ')'])
            {
                let track = rest_after_sep[..second_digits_end].parse::<u32>().ok()?;
                if track > 0 {
                    return Some((track, after_second));
                }
            }
        }
    }
    // Simple Track format: e.g. `01 - Title`, `01. Title`, `01 Title`, `01`
    if after_first.is_empty() || after_first.starts_with([' ', '-', '.', '_', ')']) {
        let track = s[..first_digits_end].parse::<u32>().ok()?;
        if track > 0 {
            return Some((track, after_first));
        }
    }
    None
}

/// Infers a disc number from a parent folder name such as `CD1`, `CD 2`, `CD02`,
/// `Disc 1`, `Disc2`, `Disk 2`, or `CD2 - Bonus`.
pub(crate) fn infer_disc_from_path(path: &Path) -> Option<u32> {
    let dir_name = path.parent()?.file_name()?.to_str()?.trim();
    let lower = dir_name.to_ascii_lowercase();
    for prefix in ["disc", "disk", "cd"] {
        let Some(rest) = lower.strip_prefix(prefix) else {
            continue;
        };
        let rest = rest.trim_start_matches([' ', '-', '_', '.']);
        let digits_end = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if (1..=2).contains(&digits_end) {
            let after = &rest[digits_end..];
            if after.is_empty()
                || after.starts_with([' ', '-', '_', '.', '(', '[', ':'])
            {
                let disc = rest[..digits_end].parse::<u32>().ok()?;
                if disc > 0 {
                    return Some(disc);
                }
            }
        }
    }
    None
}

type LibraryTagWriter<'a> = dyn FnMut(&Path, &WantedTags) -> Result<(), String> + 'a;

enum TagTarget<'a> {
    Download(&'a mut HashMap<PathBuf, FileStamp>),
    Library(&'a mut LibraryTagWriter<'a>),
}

impl TagTarget<'_> {
    fn write(&mut self, path: &Path, tags: &WantedTags) -> Result<(), String> {
        match self {
            Self::Download(stamps) => {
                let expected = stamps.get_mut(path).ok_or_else(|| source_changed().message)?;
                let output = write_tags_checked(path, tags, |metadata| {
                    FileStamp::from_metadata(metadata) == Some(*expected)
                })
                .map_err(|e| e.to_string())?;
                *expected =
                    FileStamp::from_metadata(&output).ok_or_else(|| source_changed().message)?;
                Ok(())
            }
            Self::Library(write) => write(path, tags),
        }
    }
}

/// Merges `overrides` into existing music, including staged copies of external
/// sources (blocking; call inside `spawn_blocking`). Only downloads start fresh.
///
/// For singletons, writes `artist`, `title`, optional `album`, `album_artist`,
/// and optional `year` onto `files[0]`.
/// For albums, preserves existing per-track titles, track numbers, disc numbers,
/// disc totals, and dates (or infers missing track numbers from filenames and
/// missing disc numbers from `CD1`/`Disc 2` parent folders). Compute missing
/// totals only from the validated file list and preserve any existing totals.
/// The caller controls each write so in-place imports can track and roll back
/// each completed edit, including when a later song fails.
pub(crate) fn stamp_tags_on_files(
    files: &[PathBuf],
    mode: ImportMode,
    overrides: &AsIsTagOverrides,
    mut write: impl FnMut(&Path, &WantedTags) -> Result<(), String>,
) -> Result<(), String> {
    stamp_tags(files, mode, overrides, TagTarget::Library(&mut write))
}

fn stamp_tags(
    files: &[PathBuf],
    mode: ImportMode,
    overrides: &AsIsTagOverrides,
    mut target: TagTarget<'_>,
) -> Result<(), String> {
    if files.is_empty() {
        return Err("Refused to write tags: no audio files provided".into());
    }
    let merging = matches!(target, TagTarget::Library(_));
    let album_artist = match &overrides.album_artist {
        Some(artist) => artist.clone(),
        None if merging => String::new(),
        None => overrides.artist.clone(),
    };
    match mode {
        ImportMode::Singleton => {
            if files.len() != 1 {
                return Err(
                    "Refused to write tags: single-track import must reference exactly one file"
                        .into(),
                );
            }
            let wanted = WantedTags {
                title: overrides.title.clone(),
                artist: overrides.artist.clone(),
                album: overrides.album.clone().unwrap_or_default(),
                album_artist,
                track_no: None,
                track_total: None,
                disc_no: None,
                disc_total: None,
                date: overrides.year.clone(),
                musicbrainz: None,
                comment: None,
            };
            target.write(&files[0], &wanted)
        }
        ImportMode::Album => {
            let mut sorted: Vec<PathBuf> = files.to_vec();
            sorted.sort();

            struct FilePlan {
                path: PathBuf,
                existing: soulbeet::tags::ExistingTags,
                disc_no: Option<u32>,
            }

            let mut plans = Vec::with_capacity(sorted.len());
            let mut distinct_discs: HashSet<u32> = HashSet::new();
            let mut per_disc_counts: HashMap<Option<u32>, u32> = HashMap::new();
            let mut max_existing_disc_total: Option<u32> = None;

            for file in sorted {
                let existing = read_tags(&file).map_err(|e| e.to_string())?;
                let disc_no = existing.disc_no.or_else(|| infer_disc_from_path(&file));
                if let Some(d) = disc_no {
                    distinct_discs.insert(d);
                }
                if let Some(dt) = existing.disc_total {
                    max_existing_disc_total =
                        Some(max_existing_disc_total.map_or(dt, |cur| cur.max(dt)));
                }
                *per_disc_counts.entry(disc_no).or_insert(0) += 1;
                plans.push(FilePlan {
                    path: file,
                    existing,
                    disc_no,
                });
            }

            let max_disc = distinct_discs.iter().copied().max();
            let is_multi_disc = distinct_discs.len() > 1
                || max_disc.is_some_and(|d| d > 1)
                || max_existing_disc_total.is_some_and(|t| t > 1);
            let inferred_disc_total = if is_multi_disc {
                match (max_existing_disc_total, max_disc) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                }
            } else {
                max_existing_disc_total
            };

            let total_all = u32::try_from(plans.len()).ok();
            let album_title = overrides.album.clone().unwrap_or_default();
            let is_various = overrides.artist.eq_ignore_ascii_case("various artists")
                || album_artist.eq_ignore_ascii_case("various artists");
            let mut per_disc_idx: HashMap<Option<u32>, u32> = HashMap::new();

            for plan in &plans {
                let fallback_idx = {
                    let counter = per_disc_idx.entry(plan.disc_no).or_insert(0);
                    *counter += 1;
                    *counter
                };
                let (inferred_no, inferred_title) =
                    infer_track_from_filename(&plan.path, fallback_idx);
                let title = plan.existing.title.clone().unwrap_or(inferred_title);
                let track_no = plan.existing.track_no.or(Some(inferred_no));
                let track_total = if is_multi_disc {
                    per_disc_counts.get(&plan.disc_no).copied()
                } else {
                    total_all
                };
                let disc_total = if is_multi_disc {
                    inferred_disc_total
                } else {
                    plan.existing.disc_total
                };
                let artist = if is_various {
                    plan.existing
                        .artist
                        .clone()
                        .unwrap_or_else(|| overrides.artist.clone())
                } else {
                    overrides.artist.clone()
                };
                let date = overrides
                    .year
                    .clone()
                    .or_else(|| plan.existing.date.clone());
                let mut wanted = WantedTags {
                    title,
                    artist,
                    album: album_title.clone(),
                    album_artist: album_artist.clone(),
                    track_no,
                    track_total,
                    disc_no: plan.disc_no,
                    disc_total,
                    date,
                    musicbrainz: None,
                    comment: None,
                };
                if merging {
                    // Skip existing fields entirely. Re-inserting a parsed
                    // value can lose additional artists, precision or padding.
                    if plan.existing.title.is_some() {
                        wanted.title.clear();
                    }
                    if is_various && plan.existing.artist.is_some() {
                        wanted.artist.clear();
                    }
                    if plan.existing.track_no.is_some() {
                        wanted.track_no = None;
                    }
                    if plan.existing.track_total.is_some() {
                        wanted.track_total = None;
                    }
                    if plan.existing.disc_no.is_some() {
                        wanted.disc_no = None;
                    }
                    if plan.existing.disc_total.is_some() {
                        wanted.disc_total = None;
                    }
                    wanted.date = overrides.year.clone();
                }
                target.write(&plan.path, &wanted)?;
            }
            Ok(())
        }
    }
}

/// Stamps `overrides` onto the staged downloaded file(s) of `job` (with
/// `musicbrainz: None` so beets trusts the user's tags).
///
/// For singletons, operates strictly on `job.files[0]` and writes the user's
/// `artist`, `title`, optional `album`, and optional `year`.
/// For albums, validates every file in `job.files` first (rejecting symlinks,
/// non-regular files, and any path escaping `job.cleanup_root` or
/// `fallback_root`), then stamps shared `album`, `album_artist`, `artist`, and
/// optional `year` while preserving existing per-track titles/track numbers/disc
/// tags or inferring missing ones from filenames and disc folders.
async fn stamp_tags_on_job(
    job: &mut ImportJob,
    overrides: &AsIsTagOverrides,
    fallback_root: Option<&Path>,
) -> Result<(), String> {
    if job.files.is_empty() {
        return Err("Refused to write tags: import job tracks no staged files".into());
    }
    if job.mode == ImportMode::Singleton && job.files.len() != 1 {
        return Err(
            "Refused to write tags: single-track import must reference exactly one file".into(),
        );
    }
    let Some(root) = job.cleanup_root.as_deref().or(fallback_root) else {
        return Err(
            "Refused to write tags: no download root configured for path containment check".into(),
        );
    };
    let canonical_root = tokio::fs::canonicalize(root)
        .await
        .map_err(|e| format!("Could not resolve download root before tagging: {e}"))?;

    // Validate EVERY file before mutating any file on disk.
    let mut canonical_files = Vec::with_capacity(job.files.len());
    let mut stamps = HashMap::new();
    for (index, path) in job.files.iter().enumerate() {
        let meta = tokio::fs::symlink_metadata(path)
            .await
            .map_err(|e| format!("Could not inspect file before tagging: {e}"))?;
        if !meta.file_type().is_file() {
            return Err("Refused to write tags: target is not a regular file".into());
        }
        let canonical_file = tokio::fs::canonicalize(path)
            .await
            .map_err(|e| format!("Could not resolve file path before tagging: {e}"))?;
        if !canonical_file.starts_with(&canonical_root) {
            return Err("Refused to write tags: file is outside the download directory".into());
        }
        let expected = job
            .stamps
            .as_ref()
            .and_then(|s| s.get(index))
            .copied()
            .ok_or_else(|| source_changed().message)?;
        if FileStamp::from_metadata(&meta) != Some(expected) {
            return Err(source_changed().message);
        }
        stamps.insert(canonical_file.clone(), expected);
        canonical_files.push(canonical_file);
    }

    let mode = job.mode;
    let overrides = overrides.clone();
    let (result, updated) = tokio::task::spawn_blocking(move || {
        let result = stamp_tags(
            &canonical_files,
            mode,
            &overrides,
            TagTarget::Download(&mut stamps),
        );
        // The album writer can sort tracks differently from the download.
        let updated = canonical_files.iter().map(|p| stamps[p]).collect();
        (result, updated)
    })
    .await
    .map_err(|e| format!("tag writer panicked: {e}"))?;
    job.stamps = Some(updated);
    result
}

/// Marks matching `fast_acquisitions` rows as `imported_as_is = 1` so background archival
/// upgrades never overwrite a track the user explicitly imported as-is.
pub(crate) async fn mark_fast_acquisitions_as_is_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
    items: &[(String, String)],
) {
    for (artist, title) in items {
        if artist.trim().is_empty() || title.trim().is_empty() {
            continue;
        }
        if let Err(e) = sqlx::query(
            "UPDATE fast_acquisitions \
             SET imported_as_is = 1 \
             WHERE user_id = ? AND lower(artist) = lower(?) AND lower(title) = lower(?)",
        )
        .bind(user_id)
        .bind(artist)
        .bind(title)
        .execute(db)
        .await
        {
            warn!(
                "Could not mark fast_acquisitions imported_as_is for {} - {}: {e}",
                artist, title
            );
        }
    }
}

async fn mark_as_is_on_success(
    handle: ImportHandle,
    user_id: String,
    overrides: Option<AsIsTagOverrides>,
) {
    let outcome = handle.wait().await;
    let ImportOutcome::Imported { items, .. } = outcome.result.outcome else {
        return;
    };
    let mut pairs: Vec<(String, String)> = items
        .into_iter()
        .map(|item| (item.artist, item.title))
        .collect();
    if let Some(ov) = overrides {
        if !ov.title.trim().is_empty()
            && !pairs.iter().any(|(a, t)| {
                a.eq_ignore_ascii_case(&ov.artist) && t.eq_ignore_ascii_case(&ov.title)
            })
        {
            pairs.push((ov.artist, ov.title));
        }
    }
    if pairs.is_empty() {
        return;
    }
    mark_fast_acquisitions_as_is_in(&crate::db::DB, &user_id, &pairs).await;
}

pub async fn retry_import_for(
    user: &UserId,
    item: &str,
    choice: ImportChoice,
    job: Option<&str>,
) -> Result<(), ImportRefusal> {
    IMPORT_QUEUE.retry_seen(user, item, choice, job).await
}

pub fn import_choices_for(user: &UserId, item: &str) -> Result<MatchChoices, ImportRefusal> {
    IMPORT_QUEUE.choices_seen(user, item)
}

pub async fn discard_import_for(user: &UserId, item: &str) -> Result<Discarded, ImportRefusal> {
    IMPORT_QUEUE.discard(user, item).await
}

pub async fn preview_discard_for(
    user: &UserId,
    item: &str,
) -> Result<DiscardPreview, ImportRefusal> {
    IMPORT_QUEUE
        .preview_discard(user, RetryKey::Item(item))
        .await
}

pub async fn discard_reviewed_for(
    user: &UserId,
    item: &str,
    scope: &str,
) -> Result<DiscardOutcome, ImportRefusal> {
    IMPORT_QUEUE
        .discard_reviewed(user, RetryKey::Item(item), scope)
        .await
}

#[cfg(test)]
mod tests {
    use super::RetryKey;
    use crate::auth::UserId;
    use crate::import_queue::choice::{
        another_import, files_gone, no_choices, not_an_id, nothing_to_retry, unknown_candidate,
    };
    use crate::import_queue::test_support::{
        alice, bob, broken, candidate, no_match, ready, track_choices, RecordingDeps, StubImporter,
    };
    use crate::import_queue::tests::{file, finish, job, owned, queue};
    use crate::import_queue::{AutomaticRuns, ImportJob, ImportMode, ImportQueue, Waits};
    use crate::ledger::{JobEvent, JobState as LedgerState};
    use shared::download::{
        AsIsTagOverrides, DiscardOutcome, DiscardReport, DownloadProgress, DownloadState,
        ImportChoice, JobSlot, KeptImport, MatchChoices, MatchKind,
    };
    use shared::failure::FailureCode;
    use soulbeet::{DriverChoice, FailKind, ImportOutcome, ImportResult};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    async fn until_imported(deps: &RecordingDeps, item: &str) {
        let done = || {
            deps.progress_for(&alice())
                .iter()
                .flatten()
                .any(|(i, s)| i == item && *s == DownloadState::Imported)
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("retried job never imported");
    }

    /// Waits for the `runs`th finished row of `item` and returns it.
    async fn done_row(deps: &RecordingDeps, item: &str, runs: usize) -> DownloadProgress {
        let done = || {
            deps.rows_for(&alice())
                .into_iter()
                .flatten()
                .filter(|r| {
                    r.item == item
                        && !matches!(
                            r.state,
                            DownloadState::ImportQueued(_) | DownloadState::Importing
                        )
                })
                .nth(runs - 1)
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(row) = done() {
                    return row;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("job never finished")
    }

    fn found() -> MatchChoices {
        track_choices(vec![candidate("FakeSrc", "w1"), candidate("FakeSrc", "w2")])
    }

    /// Submits `a` as a singleton job that skips with `found()`, and waits
    /// for its row.
    async fn skipped(
        tmp: &std::path::Path,
    ) -> (
        ImportQueue,
        Arc<StubImporter>,
        Arc<RecordingDeps>,
        ImportJob,
    ) {
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(ImportResult {
            choices: Some(found()),
            ..no_match(2)
        });
        let skipping = owned(
            job(file(tmp, "dl/a.flac"), &tmp.join("lib")),
            &alice(),
            &["a"],
        );
        finish(queue.submit(skipping.clone()).await).await;
        (queue, stub, deps, skipping)
    }

    #[tokio::test]
    async fn a_skipped_automatic_import_offers_its_matches_until_one_is_picked() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps, _) = skipped(tmp.path()).await;

        assert!(done_row(&deps, "a", 1).await.retryable);
        // Looking does not use up the row.
        assert_eq!(queue.import_choices(&alice(), "a"), Ok(found()));
        assert_eq!(queue.import_choices(&alice(), "a"), Ok(found()));

        let pick = ImportChoice::Candidate {
            data_source: "FakeSrc".into(),
            id: "w2".into(),
        };
        assert_eq!(queue.retry(&alice(), "a", pick).await, Ok(()));
        until_imported(&deps, "a").await;
        assert_eq!(
            stub.choices(),
            vec![
                DriverChoice::Auto,
                DriverChoice::Pick {
                    data_source: "FakeSrc".into(),
                    id: "w2".into()
                }
            ]
        );
        assert_eq!(queue.import_choices(&alice(), "a"), Err(nothing_to_retry()));
    }

    #[tokio::test]
    async fn a_refused_choice_leaves_the_row_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps, _) = skipped(tmp.path()).await;

        let unknown = ImportChoice::Candidate {
            data_source: "OtherSrc".into(),
            id: "w1".into(),
        };
        assert_eq!(
            queue.retry(&alice(), "a", unknown).await,
            Err(unknown_candidate())
        );
        assert_eq!(
            queue
                .retry(&alice(), "a", ImportChoice::MusicBrainz("nope".into()))
                .await,
            Err(not_an_id())
        );
        assert_eq!(queue.import_choices(&alice(), "a"), Ok(found()));

        assert_eq!(queue.retry(&alice(), "a", ImportChoice::AsIs).await, Ok(()));
        until_imported(&deps, "a").await;
        assert_eq!(stub.choices(), vec![DriverChoice::Auto, DriverChoice::AsIs]);
    }

    #[tokio::test]
    async fn a_chosen_run_keeps_the_matches_and_an_automatic_run_replaces_them() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps, _) = skipped(tmp.path()).await;

        stub.script(ImportResult::failed(
            FailKind::ChoiceInvalid,
            "FakeSrc has no recording w1".into(),
        ));
        let pick = ImportChoice::Candidate {
            data_source: "FakeSrc".into(),
            id: "w1".into(),
        };
        assert_eq!(queue.retry(&alice(), "a", pick).await, Ok(()));
        let failed_pick = done_row(&deps, "a", 2).await;
        assert!(failed_pick.retryable);
        assert_eq!(queue.import_choices(&alice(), "a"), Ok(found()));

        stub.script(ImportResult::failed(
            FailKind::AsIsMissingTags,
            "Import as-is needs tags".into(),
        ));
        assert_eq!(queue.retry(&alice(), "a", ImportChoice::AsIs).await, Ok(()));
        assert!(done_row(&deps, "a", 3).await.retryable);

        // An automatic run that ends some other way leaves nothing to pick.
        stub.script(ImportResult::failed(
            FailKind::Beets,
            "beets exited with code 1".into(),
        ));
        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        let failed_auto = done_row(&deps, "a", 4).await;
        assert!(failed_auto.retryable);
        assert_eq!(
            queue.import_choices(&alice(), "a"),
            Ok(MatchChoices {
                kind: MatchKind::Track,
                candidates: vec![],
                missing_tags: false,
                job: None,
                files: None,
            })
        );
        let pick = ImportChoice::Candidate {
            data_source: "FakeSrc".into(),
            id: "w1".into(),
        };
        assert_eq!(queue.retry(&alice(), "a", pick).await, Err(no_choices()));
        assert_eq!(queue.retry(&alice(), "a", ImportChoice::AsIs).await, Ok(()));
    }

    #[tokio::test]
    async fn an_automatic_retry_the_importer_never_ran_keeps_the_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps, _) = skipped(tmp.path()).await;

        stub.set_health(broken());
        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        let refused = done_row(&deps, "a", 2).await;
        assert!(refused.retryable);
        assert_eq!(queue.import_choices(&alice(), "a"), Ok(found()));

        stub.set_health(ready());
        stub.panic_next();
        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        let stopped = done_row(&deps, "a", 3).await;
        assert!(stopped.retryable);
        assert_eq!(queue.import_choices(&alice(), "a"), Ok(found()));
    }

    #[tokio::test]
    async fn a_musicbrainz_link_picks_its_id() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps, _) = skipped(tmp.path()).await;
        let mbid = "6a09041b-cc7f-45d3-b302-39752c525af6";

        let link = format!("https://musicbrainz.org/recording/{mbid}");
        assert_eq!(
            queue
                .retry(&alice(), "a", ImportChoice::MusicBrainz(link))
                .await,
            Ok(())
        );
        until_imported(&deps, "a").await;
        assert_eq!(
            stub.choices()[1],
            DriverChoice::Pick {
                data_source: "MusicBrainz".into(),
                id: mbid.into()
            }
        );
    }

    #[tokio::test]
    async fn choices_need_a_kept_job_of_this_user() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _, _) = skipped(tmp.path()).await;
        assert_eq!(queue.import_choices(&bob(), "a"), Err(nothing_to_retry()));
        assert_eq!(queue.import_choices(&alice(), "b"), Err(nothing_to_retry()));

        stub.script(ImportResult::failed(
            FailKind::Beets,
            "beets exited with code 1".into(),
        ));
        let failing = owned(
            job(file(tmp.path(), "dl/b.flac"), &tmp.path().join("lib")),
            &alice(),
            &["b"],
        );
        finish(queue.submit(failing).await).await;
        assert_eq!(
            queue.import_choices(&alice(), "b"),
            Ok(MatchChoices {
                kind: MatchKind::Track,
                candidates: vec![],
                missing_tags: false,
                job: None,
                files: None,
            })
        );
    }

    fn locked() -> ImportResult {
        ImportResult::failed(
            FailKind::LibraryLocked,
            "The beets library database is locked: sqlite3.OperationalError: database is locked"
                .into(),
        )
    }

    fn refused() -> ImportResult {
        ImportResult {
            outcome: ImportOutcome::LookupFailed {
                source: "MusicBrainz".into(),
                message: "too many 503 error responses".into(),
            },
            ..locked()
        }
    }

    /// A queue whose runs after a locked library db, and after a refused lookup, wait `waits`.
    fn waiting_queue(waits: Vec<Duration>) -> (ImportQueue, Arc<StubImporter>, Arc<RecordingDeps>) {
        let stub = Arc::new(StubImporter::new());
        let deps = RecordingDeps::new(stub.clone());
        let waits = Waits {
            locked: waits.clone(),
            lookup: waits,
        };
        (ImportQueue::with_waits(deps.clone(), waits), stub, deps)
    }

    #[tokio::test]
    async fn a_refused_lookup_is_asked_again_by_the_queue_until_it_is_answered() {
        let tmp = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(20);
        let (queue, stub, deps) = waiting_queue(vec![wait, wait]);
        stub.script(refused());
        stub.script(refused());
        let source = file(tmp.path(), "dl/a.flac");
        let import = owned(job(source, &tmp.path().join("lib")), &alice(), &["a"]);
        finish(queue.submit(import).await).await;

        until_imported(&deps, "a").await;
        assert_eq!(stub.calls(), 3);
        for runs in [1, 2] {
            let row = done_row(&deps, "a", runs).await;
            assert!(row.tries_again_at.is_some() && row.retryable);
            let failure = row.failure.unwrap();
            assert_eq!(failure.code, FailureCode::ImportLookupFailed);
        }
    }

    #[tokio::test]
    async fn a_lookup_refused_to_the_end_is_left_for_a_person() {
        let tmp = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(20);
        let (queue, stub, deps) = waiting_queue(vec![wait]);
        stub.script(refused());
        stub.script(refused());
        let source = file(tmp.path(), "dl/a.flac");
        let import = owned(job(source, &tmp.path().join("lib")), &alice(), &["a"]);
        finish(queue.submit(import).await).await;

        let last = done_row(&deps, "a", 2).await;
        assert_eq!(last.tries_again_at, None);
        assert_eq!(last.state, DownloadState::Failed(refused().to_string()));
        assert!(last.retryable);
        tokio::time::sleep(wait * 5).await;
        assert_eq!(stub.calls(), 2);
    }

    #[tokio::test]
    async fn a_choice_made_while_a_lookup_waits_is_the_last_word() {
        let tmp = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(100);
        let (queue, stub, deps) = waiting_queue(vec![wait]);
        stub.script(refused());
        let source = file(tmp.path(), "dl/a.flac");
        let import = owned(job(source, &tmp.path().join("lib")), &alice(), &["a"]);
        finish(queue.submit(import).await).await;

        assert_eq!(queue.retry(&alice(), "a", ImportChoice::AsIs).await, Ok(()));
        until_imported(&deps, "a").await;
        tokio::time::sleep(wait * 3).await;
        assert_eq!(stub.choices(), vec![DriverChoice::Auto, DriverChoice::AsIs]);
    }

    /// A file no tag can be written to, and an album whose first song was tagged before.
    #[tokio::test]
    async fn a_waiting_import_whose_tags_could_not_be_written_is_still_run_again() {
        for tagged_before in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let (queue, stub, deps) = waiting_queue(vec![Duration::from_millis(300)]);
            stub.script(refused());
            let source = file(tmp.path(), "dl/a.flac");
            let mut import = owned(job(source, &tmp.path().join("lib")), &alice(), &["a"]);
            import.cleanup_root = Some(tmp.path().join("dl"));
            if tagged_before {
                let good = tmp.path().join("dl/0.flac");
                std::fs::write(&good, minimal_flac()).unwrap();
                import.files.insert(0, good);
                import.mode = ImportMode::Album;
            }
            finish(queue.submit(import).await).await;

            let tags = AsIsTagOverrides {
                artist: "Burial".into(),
                title: "Unreleased Edit".into(),
                album: Some("White Label".into()),
                album_artist: None,
                year: None,
            };
            let tag = ImportChoice::AsIsWithTags(tags);
            let failed = queue.retry(&alice(), "a", tag).await.unwrap_err();
            assert_eq!(failed.failure.code, FailureCode::ImportChoiceInvalid);
            until_imported(&deps, "a").await;
            assert_eq!(stub.choices(), vec![DriverChoice::Auto; 2]);
        }
    }

    #[tokio::test]
    async fn an_import_that_nobody_watches_answers_a_refused_lookup_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = waiting_queue(vec![Duration::from_secs(3600)]);
        stub.script(refused());
        let import = job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib"));
        let outcome = finish(queue.submit(import).await).await;
        assert_eq!(outcome.result, refused());
        assert_eq!(stub.calls(), 1);
    }

    #[tokio::test]
    async fn songs_waiting_for_a_lookup_never_hold_up_the_others() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new().held());
        let lib = tmp.path().join("lib");
        let named = |name: &str| {
            let source = file(tmp.path(), &format!("dl/{name}.flac"));
            owned(job(source, &lib), &alice(), &[name])
        };
        let again = |name: &str| ImportJob {
            automatic_runs: AutomaticRuns {
                locked: 0,
                lookup: 1,
            },
            ..named(name)
        };
        let mut handles = vec![queue.submit(named("running")).await];
        while stub.calls() == 0 {
            tokio::task::yield_now().await;
        }
        for import in [
            again("again-1"),
            named("new"),
            again("again-2"),
            ImportJob {
                choice: DriverChoice::AsIs,
                ..named("as-is")
            },
            named("newest"),
        ] {
            handles.push(queue.submit(import).await);
        }
        stub.release(handles.len());
        for handle in handles {
            finish(handle).await;
        }
        let order: Vec<String> = (stub.seen().into_iter())
            .map(|(sources, _)| sources[0].file_stem().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            order,
            ["running", "as-is", "new", "newest", "again-1", "again-2"]
        );
    }

    #[tokio::test]
    async fn a_locked_library_is_imported_again_by_the_queue_after_each_wait() {
        let tmp = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(20);
        let (queue, stub, deps) = waiting_queue(vec![wait, wait]);
        stub.script(locked());
        stub.script(locked());
        let locking = owned(
            job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        finish(queue.submit(locking).await).await;

        until_imported(&deps, "a").await;
        assert_eq!(stub.calls(), 3);
        assert_eq!(stub.choices(), vec![DriverChoice::Auto; 3]);
        for runs in [1, 2] {
            let row = done_row(&deps, "a", runs).await;
            let failure = row.failure.expect("a failure");
            assert_eq!(failure.code, FailureCode::ImportLibraryLocked);
            assert_eq!(
                failure.message,
                format!("{}; Soulbeet tries again in 0 s", locked())
            );
            assert_eq!(failure.retry_after_seconds, Some(0));
            assert!(row.retryable);
        }
        assert_eq!(queue.import_choices(&alice(), "a"), Err(nothing_to_retry()));
    }

    #[tokio::test]
    async fn a_lock_that_outlasts_the_waits_is_left_for_a_person_to_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(20);
        let (queue, stub, deps) = waiting_queue(vec![wait]);
        stub.script(locked());
        stub.script(locked());
        let locking = owned(
            job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        finish(queue.submit(locking).await).await;

        let last = done_row(&deps, "a", 2).await;
        assert_eq!(last.state, DownloadState::Failed(locked().to_string()));
        assert!(last.retryable);
        tokio::time::sleep(wait * 5).await;
        assert_eq!(stub.calls(), 2);

        // A person's retry gets the automatic runs again.
        stub.script(locked());
        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        until_imported(&deps, "a").await;
        assert_eq!(stub.calls(), 4);
    }

    #[tokio::test]
    async fn a_retry_during_the_wait_leaves_the_queue_nothing_to_run() {
        let tmp = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(100);
        let (queue, stub, deps) = waiting_queue(vec![wait]);
        stub.script(locked());
        let locking = owned(
            job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        finish(queue.submit(locking).await).await;

        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        until_imported(&deps, "a").await;
        tokio::time::sleep(wait * 3).await;
        assert_eq!(stub.calls(), 2);
    }

    /// An ownerless import (such as Discovery staging or background promotes) retries
    /// bounded library-lock errors inline before finishing so transient SQLite locks do not
    /// immediately drop the import.
    #[tokio::test]
    async fn a_locked_import_without_rows_retries_inline_within_bounds() {
        let tmp = tempfile::tempdir().unwrap();
        let wait = Duration::from_millis(10);
        let (queue, stub, _) = waiting_queue(vec![wait]);
        stub.script(locked());
        let outcome = finish(
            queue
                .submit(job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")))
                .await,
        )
        .await;
        assert!(matches!(
            outcome.result.outcome,
            soulbeet::ImportOutcome::Imported { .. }
        ));
        assert_eq!(stub.calls(), 2);

        // When the library stays locked past all configured waits, stops cleanly at 1 + waits.len().
        let (queue2, stub2, _) = waiting_queue(vec![wait, wait]);
        stub2.script(locked());
        stub2.script(locked());
        stub2.script(locked());
        let outcome2 = finish(
            queue2
                .submit(job(file(tmp.path(), "dl/b.flac"), &tmp.path().join("lib")))
                .await,
        )
        .await;
        assert_eq!(outcome2.result, locked());
        assert_eq!(stub2.calls(), 3);
    }

    /// An import kept after `result` by a queue that waits `waits`, as the ledger gives it back,
    /// with the row its run left.
    async fn kept_before_a_restart(
        tmp: &std::path::Path,
        result: ImportResult,
        waits: Vec<Duration>,
    ) -> (ImportJob, DownloadProgress) {
        let (queue, stub, deps) = waiting_queue(waits);
        stub.script(result);
        let mut import = owned(
            job(file(tmp, "dl/a.flac"), &tmp.join("lib")),
            &alice(),
            &["a"],
        );
        import.placement = soulbeet::ImportPlacement::CopyOnly;
        finish(queue.submit(import).await).await;
        let Some(JobEvent::ImportDone(done)) = deps.ledger_events().pop() else {
            panic!("missing kept import");
        };
        assert!(done.import.stamps.is_some());
        let stored = serde_json::to_string(&done.import).unwrap();
        let restored = ImportJob::from_stored(serde_json::from_str(&stored).unwrap(), alice());
        (restored, done_row(&deps, "a", 1).await)
    }

    #[tokio::test]
    async fn a_lock_retry_never_adopts_a_replacement_after_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let delay = Duration::from_secs(3600);
        let (restored, shown) = kept_before_a_restart(tmp.path(), locked(), vec![delay]).await;
        let path = restored.files[0].clone();
        let (queue, stub, deps) = waiting_queue(vec![delay]);
        queue.restore(restored, &[shown]).await.unwrap();
        let kept = queue.kept(&alice(), "a").unwrap();
        std::fs::rename(&path, tmp.path().join("original.flac")).unwrap();
        std::fs::write(&path, b"").unwrap();

        queue.clone().run_again(kept, Duration::ZERO).await;
        let row = done_row(&deps, "a", 1).await;
        assert_eq!(row.failure.unwrap().code, FailureCode::SourceFileChanged);
        assert!(!row.retryable);
        assert_eq!(stub.calls(), 0);
        assert!(path.exists());
        assert!(queue.kept(&alice(), "a").is_err());
    }

    #[tokio::test]
    async fn replaced_downloads_are_never_retagged_retried_or_discarded() {
        for action in ["retry", "tag", "discard", "evict", "split"] {
            let tmp = tempfile::tempdir().unwrap();
            let (queue, stub, _) = queue(StubImporter::new());
            let root = tmp.path().join("dl");
            let path = file(&root, "album/a.flac");
            let mut download = owned(job(path.clone(), &tmp.path().join("lib")), &alice(), &["a"]);
            download.placement = soulbeet::ImportPlacement::CopyOnly;
            download.cleanup_root = Some(root);
            if action == "split" {
                download.mode = ImportMode::Album;
                download.sources = vec![path.parent().unwrap().to_path_buf()];
            }
            stub.script(no_match(1));
            finish(queue.submit(download).await).await;
            std::fs::rename(&path, tmp.path().join("original.flac")).unwrap();
            let replacement = minimal_flac();
            std::fs::write(&path, &replacement).unwrap();
            match action {
                "discard" => {
                    let discarded = queue.discard(&alice(), "a").await.unwrap();
                    assert_eq!(discarded.files_left[0].path, path);
                }
                "evict" => {
                    let evicted = queue.kept(&alice(), "a").unwrap();
                    let taken = |_: &ImportJob| Ok(());
                    (queue.shared.retries)
                        .take(&alice(), RetryKey::Item("a"), taken)
                        .unwrap();
                    queue.shared.cleanup_evicted(vec![evicted]).await;
                }
                _ => {
                    let choice = match action {
                        "tag" => ImportChoice::AsIsWithTags(AsIsTagOverrides {
                            artist: "Burial".into(),
                            title: "Archangel".into(),
                            album: None,
                            album_artist: None,
                            year: None,
                        }),
                        "split" => ImportChoice::AsSingletons,
                        _ => ImportChoice::Auto,
                    };
                    let refusal = queue.retry(&alice(), "a", choice).await.unwrap_err();
                    assert_eq!(refusal.failure.code, FailureCode::SourceFileChanged);
                    assert_eq!(refusal.kept, KeptImport::Gone);
                }
            }
            assert_eq!(stub.calls(), 1);
            assert_eq!(std::fs::read(path).unwrap(), replacement);
        }
    }

    #[tokio::test]
    async fn a_waiting_import_goes_on_where_it_was_after_a_restart() {
        for result in [locked(), refused()] {
            let tmp = tempfile::tempdir().unwrap();
            let hour = Duration::from_secs(3600);
            let (restored, shown) =
                kept_before_a_restart(tmp.path(), result.clone(), vec![hour]).await;
            let runs = restored.automatic_runs;
            assert_eq!(runs.locked + runs.lookup, 1);
            let overdue = DownloadProgress {
                tries_again_at: shown.tries_again_at.map(|at| at - 2 * 3600),
                ..shown.clone()
            };

            // Its time has not come: it only waits.
            let (queue, stub, _) = waiting_queue(vec![Duration::from_millis(20)]);
            assert_eq!(queue.restore(restored.clone(), &[shown]).await, Ok(()));
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(stub.calls(), 0);

            // The runs of before count: nothing is left once this one is refused.
            let (queue, stub, deps) = waiting_queue(vec![Duration::from_millis(20)]);
            stub.script(result.clone());
            assert_eq!(queue.restore(restored.clone(), &[overdue]).await, Ok(()));
            let last = done_row(&deps, "a", 1).await;
            assert_eq!(last.state, DownloadState::Failed(result.to_string()));
            assert_eq!(last.tries_again_at, None);
            assert_eq!(stub.calls(), 1);
        }
    }

    /// An older version told how long a locked library waits, not until when.
    #[tokio::test]
    async fn a_locked_import_an_older_version_kept_is_imported_again_by_the_queue() {
        let tmp = tempfile::tempdir().unwrap();
        let hour = Duration::from_secs(3600);
        let (kept, shown) = kept_before_a_restart(tmp.path(), locked(), vec![hour]).await;
        let mut stored = serde_json::to_value(kept.stored().unwrap()).unwrap();
        stored.as_object_mut().unwrap().remove("automatic_runs").unwrap();
        let old = ImportJob::from_stored(serde_json::from_value(stored).unwrap(), alice());
        assert!(old.automatic_runs.is_none());
        let shown = DownloadProgress {
            tries_again_at: None,
            ..shown
        };

        let (queue, stub, deps) = waiting_queue(vec![Duration::from_millis(20)]);
        assert_eq!(queue.restore(old, &[shown]).await, Ok(()));
        until_imported(&deps, "a").await;
        assert_eq!(stub.calls(), 1);
        assert_eq!(queue.import_choices(&alice(), "a"), Err(nothing_to_retry()));
    }

    #[tokio::test]
    async fn a_locked_import_out_of_tries_is_only_kept_after_a_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let (restored, shown) = kept_before_a_restart(tmp.path(), locked(), vec![]).await;
        assert_eq!(shown.failure.as_ref().unwrap().retry_after_seconds, None);

        let wait = Duration::from_millis(20);
        let (queue, stub, _) = waiting_queue(vec![wait]);
        assert_eq!(queue.restore(restored, &[shown]).await, Ok(()));
        tokio::time::sleep(wait * 5).await;
        assert_eq!(stub.calls(), 0);
        assert!(queue.import_choices(&alice(), "a").is_ok());
    }

    #[tokio::test]
    async fn retry_resubmits_the_stored_job_and_forgets_it() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let album = tmp.path().join("dl/X");
        file(&album, "1.flac");
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(ImportResult::failed(
            FailKind::Beets,
            "beets exited with code 1".into(),
        ));

        let mut failing = owned(job(album.clone(), &lib), &alice(), &["a", "b"]);
        failing.mode = ImportMode::Album;
        finish(queue.submit(failing.clone()).await).await;

        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        until_imported(&deps, "a").await;
        assert_eq!(stub.calls(), 2);
        assert_eq!(stub.seen()[1].0, vec![album]);
        // The whole album went back in, so its other row has nothing left.
        assert_eq!(
            queue.retry(&alice(), "b", ImportChoice::Auto).await,
            Err(nothing_to_retry())
        );

        // An import that succeeds later drops the stored job too.
        stub.script(ImportResult::failed(
            FailKind::Beets,
            "beets exited with code 1".into(),
        ));
        finish(queue.submit(failing.clone()).await).await;
        finish(queue.submit(failing).await).await;
        assert_eq!(
            queue.retry(&alice(), "a", ImportChoice::Auto).await,
            Err(nothing_to_retry())
        );
    }

    #[tokio::test]
    async fn a_second_retry_click_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.set_health(broken());
        let refused = owned(
            job(file(tmp.path(), "dl/a.flac"), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        finish(queue.submit(refused).await).await;
        stub.set_health(ready());

        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        assert_eq!(
            queue.retry(&alice(), "a", ImportChoice::Auto).await,
            Err(nothing_to_retry())
        );
        until_imported(&deps, "a").await;
        assert_eq!(stub.calls(), 1);
    }

    #[tokio::test]
    async fn a_retry_whose_files_are_gone_is_refused_without_importing() {
        let tmp = tempfile::tempdir().unwrap();
        let source = file(tmp.path(), "dl/a.flac");
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(ImportResult::failed(
            FailKind::Beets,
            "beets exited with code 1".into(),
        ));
        let failing = owned(
            job(source.clone(), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        finish(queue.submit(failing).await).await;
        std::fs::remove_file(&source).unwrap();

        assert_eq!(
            queue.retry(&alice(), "a", ImportChoice::Auto).await,
            Err(files_gone())
        );
        // The job is no longer kept, so its slot fails with the refusal.
        let events = deps.ledger_events();
        let Some(JobEvent::Slots {
            state: LedgerState::Failed,
            rows,
        }) = events.last()
        else {
            panic!("{events:?}")
        };
        let ended: Vec<_> = rows
            .iter()
            .map(|row| (row.job.clone(), row.failure.clone()))
            .collect();
        assert_eq!(ended, vec![(Some(first("j1")), Some(files_gone().failure))]);
        assert_eq!(
            queue.retry(&alice(), "a", ImportChoice::Auto).await,
            Err(nothing_to_retry())
        );
        assert_eq!(stub.calls(), 1);
    }

    #[tokio::test]
    async fn nothing_to_import_is_not_kept_for_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let source = file(tmp.path(), "dl/a.flac");
        let (queue, stub, _) = queue(StubImporter::new());
        stub.script(ImportResult::failed(
            FailKind::Beets,
            "beets exited with code 1".into(),
        ));
        let failing = owned(job(source.clone(), &lib), &alice(), &["a"]);
        finish(queue.submit(failing.clone()).await).await;
        std::fs::remove_file(&source).unwrap();

        // The same job again, now with nothing on disk, drops the stored one.
        finish(queue.submit(failing).await).await;

        assert_eq!(
            queue.retry(&alice(), "a", ImportChoice::Auto).await,
            Err(nothing_to_retry())
        );
        assert_eq!(stub.calls(), 1);
    }

    #[test]
    fn playlist_decision_cannot_take_a_replacement_with_the_same_item_name() {
        let store = super::RetryStore::default();
        let user = alice();
        let key = super::RetryKey::TrackJob;
        for id in ["first", "replacement"] {
            let slot = JobSlot {
                job: id.into(),
                slot: 0,
            };
            store.record(&single(&user, "song.flac", slot), true);
        }
        assert!(store.peek(&user, key("first")).is_none());
        assert!(store.take(&user, key("first"), |_| Ok(())).is_err());
        assert!(store.take(&user, key("replacement"), |_| Ok(())).is_ok());
    }

    /// A singleton job of `user` for `item`, its row the ledger's `slot`.
    fn single(user: &UserId, item: &str, slot: JobSlot) -> Arc<ImportJob> {
        use crate::import_queue::test_support::row;
        use crate::import_queue::JobOwner;
        Arc::new(ImportJob {
            stamps: None,
            sources: vec![std::path::PathBuf::from(format!("/dl/{item}.flac"))],
            files: vec![std::path::PathBuf::from(format!("/dl/{item}.flac"))],
            target: std::path::PathBuf::from("/music"),
            mode: ImportMode::Singleton,
            owner: Some(JobOwner {
                user_id: user.clone(),
                rows: vec![row(item).with_job(slot)],
            }),
            snapshot_target: false,
            cleanup_root: None,
            choice: DriverChoice::Auto,
            choices: None,
            duplicates: crate::import_queue::Duplicates::AsConfigured,
            last_run: None,
            automatic_runs: Default::default(),
            placement: soulbeet::ImportPlacement::Default,
        })
    }

    /// `job` with its rows moved to the ledger job `id`.
    fn under(mut job: ImportJob, id: &str) -> ImportJob {
        for row in &mut job.owner.as_mut().unwrap().rows {
            row.job.as_mut().unwrap().job = id.into();
        }
        job
    }

    /// Every slot the queue recorded as dismissed, in order.
    fn dismissed(deps: &RecordingDeps) -> Vec<JobSlot> {
        deps.ledger_events()
            .into_iter()
            .filter_map(|event| match event {
                JobEvent::Dismiss(slots) => Some(slots),
                _ => None,
            })
            .flatten()
            .collect()
    }

    fn first(id: &str) -> JobSlot {
        JobSlot {
            job: id.into(),
            slot: 0,
        }
    }

    #[test]
    fn a_row_another_job_kept_hands_back_that_jobs_slot() {
        let store = super::RetryStore::default();
        let a = |id: &str| single(&alice(), "a", first(id));
        assert!(store.record(&a("j1"), true).dropped.is_empty());
        // The same job kept again replaces only itself.
        assert!(store.record(&a("j1"), true).dropped.is_empty());
        assert_eq!(store.record(&a("j2"), true).dropped, vec![first("j1")]);
        assert_eq!(store.record(&a("j3"), false).dropped, vec![first("j2")]);
        assert!(store.record(&a("j3"), false).dropped.is_empty());
    }

    #[tokio::test]
    async fn a_later_job_for_the_same_row_dismisses_the_earlier_kept_slot() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let (queue, stub, deps) = queue(StubImporter::new());
        let submit = |id: &str, dir: &str| {
            let source = file(tmp.path(), &format!("{dir}/a.flac"));
            under(owned(job(source, &lib), &alice(), &["a"]), id)
        };
        stub.script(no_match(1));
        finish(queue.submit(submit("j1", "dl1")).await).await;
        stub.script(no_match(1));
        finish(queue.submit(submit("j2", "dl2")).await).await;
        assert_eq!(dismissed(&deps), vec![first("j1")]);

        // A later job that imports drops the kept one too.
        finish(queue.submit(submit("j3", "dl3")).await).await;
        assert_eq!(dismissed(&deps), vec![first("j1"), first("j2")]);
        assert_eq!(queue.import_choices(&alice(), "a"), Err(nothing_to_retry()));
    }

    #[tokio::test]
    async fn a_restored_import_dismisses_the_kept_row_it_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("lib");
        let (queue, _, deps) = queue(StubImporter::new());
        for (id, dir) in [("j1", "dl1"), ("j2", "dl2")] {
            let source = file(tmp.path(), &format!("{dir}/a.flac"));
            let mut kept = under(owned(job(source, &lib), &alice(), &["a"]), id);
            kept.stamps = kept.file_stamps().await;
            let restored = ImportJob::from_stored(kept.stored().unwrap(), alice());
            assert_eq!(queue.restore(restored, &[]).await, Ok(()));
        }
        assert_eq!(dismissed(&deps), vec![first("j1")]);
    }

    #[tokio::test]
    async fn a_retry_dismisses_other_jobs_rows_of_the_same_files() {
        let tmp = tempfile::tempdir().unwrap();
        let source = file(tmp.path(), "dl/a.flac");
        let lib = tmp.path().join("lib");
        let (queue, stub, deps) = queue(StubImporter::new());
        for (id, item) in [("j1", "a"), ("j2", "b")] {
            stub.script(no_match(1));
            let kept = under(owned(job(source.clone(), &lib), &alice(), &[item]), id);
            finish(queue.submit(kept).await).await;
        }
        assert!(dismissed(&deps).is_empty());

        assert_eq!(queue.retry(&alice(), "a", ImportChoice::Auto).await, Ok(()));
        assert_eq!(dismissed(&deps), vec![first("j2")]);
        assert_eq!(
            queue.retry(&alice(), "b", ImportChoice::Auto).await,
            Err(nothing_to_retry())
        );
    }

    #[test]
    fn each_user_keeps_only_the_newest_whole_jobs() {
        use super::{RetryStore, MAX_JOBS_PER_USER};
        use crate::import_queue::test_support::row;
        use crate::import_queue::JobOwner;

        let store = RetryStore::default();
        let slot = |item: &str| JobSlot {
            job: format!("j-{item}"),
            slot: 0,
        };
        // First job is a 3-track album; when evicted, ALL 3 rows must be evicted together.
        let album_job = Arc::new(ImportJob {
            stamps: None,
            sources: vec![std::path::PathBuf::from("/dl/album0")],
            files: vec![
                std::path::PathBuf::from("/dl/album0/01.flac"),
                std::path::PathBuf::from("/dl/album0/02.flac"),
                std::path::PathBuf::from("/dl/album0/03.flac"),
            ],
            target: std::path::PathBuf::from("/music"),
            mode: ImportMode::Album,
            owner: Some(JobOwner {
                user_id: alice(),
                rows: vec![
                    row("alb-0").with_job(JobSlot {
                        job: "j-alb".into(),
                        slot: 0,
                    }),
                    row("alb-1").with_job(JobSlot {
                        job: "j-alb".into(),
                        slot: 1,
                    }),
                    row("alb-2").with_job(JobSlot {
                        job: "j-alb".into(),
                        slot: 2,
                    }),
                ],
            }),
            snapshot_target: false,
            cleanup_root: Some(std::path::PathBuf::from("/dl")),
            choice: DriverChoice::Auto,
            choices: None,
            duplicates: crate::import_queue::Duplicates::AsConfigured,
            last_run: None,
            automatic_runs: Default::default(),
            placement: soulbeet::ImportPlacement::CopyOnly,
        });
        assert!(store.record(&album_job, true).dropped.is_empty());

        let record =
            |user: &UserId, item: &str| store.record(&single(user, item, slot(item)), true);
        for i in 1..MAX_JOBS_PER_USER {
            let rec = record(&alice(), &format!("{i}"));
            assert!(rec.dropped.is_empty());
            assert!(rec.evicted.is_empty());
        }
        // Adding one more job evicts the entire 3-track album as one whole job.
        let rec = record(&alice(), &format!("{MAX_JOBS_PER_USER}"));
        assert_eq!(rec.dropped.len(), 3);
        assert_eq!(rec.evicted.len(), 1);
        assert!(Arc::ptr_eq(&rec.evicted[0], &album_job));
        assert!(record(&bob(), "0").dropped.is_empty());

        let take =
            |user: &UserId, item: &str| store.take(user, super::RetryKey::Item(item), |_| Ok(()));
        for k in ["alb-0", "alb-1", "alb-2"] {
            assert_eq!(take(&alice(), k).unwrap_err(), nothing_to_retry());
        }
        for i in 1..=MAX_JOBS_PER_USER {
            assert!(take(&alice(), &format!("{i}")).is_ok(), "job {i}");
        }
        assert!(take(&bob(), "0").is_ok());
    }

    #[test]
    fn every_song_of_the_longest_playlist_can_wait_for_a_decision() {
        let store = super::RetryStore::default();
        let songs = soulbeet::playlist_import::MAX_PLAYLIST_TRACKS;
        for i in 0..songs {
            let item = i.to_string();
            let recorded = store.record(&single(&alice(), &item, first(&item)), true);
            assert!(recorded.evicted.is_empty(), "song {i} pushed another one out");
        }
        let kept = |i: &usize| store.peek(&alice(), super::RetryKey::Item(&i.to_string())).is_some();
        assert_eq!((0..songs).filter(kept).count(), songs);
    }

    #[tokio::test]
    async fn an_import_that_makes_room_for_a_newer_one_tells_its_listener() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        let lib = tmp.path().join("lib");
        let source = file(tmp.path(), "dl/oldest/a.flac");
        let mut oldest = under(owned(job(source.clone(), &lib), &alice(), &["oldest"]), "j-oldest");
        oldest.cleanup_root = Some(tmp.path().join("dl"));
        stub.script(no_match(1));
        finish(queue.submit(oldest).await).await;
        for i in 1..super::MAX_JOBS_PER_USER {
            let item = i.to_string();
            let recorded = (queue.shared.retries).record(&single(&alice(), &item, first(&item)), true);
            assert!(recorded.evicted.is_empty());
        }
        assert!(queue.kept(&alice(), "oldest").is_ok() && source.exists());

        stub.script(no_match(1));
        let newest = job(file(tmp.path(), "dl/newest/a.flac"), &lib);
        finish(queue.submit(under(owned(newest, &alice(), &["newest"]), "j-newest")).await).await;

        assert_eq!(queue.kept(&alice(), "oldest").unwrap_err(), nothing_to_retry());
        assert!(!source.exists());
        assert_eq!(dismissed(&deps), [first("j-oldest")]);
        let rows = deps.rows_for(&alice()).concat();
        let last = rows.iter().rfind(|row| row.item == "oldest").unwrap();
        assert_eq!(last.state, DownloadState::Cancelled);
        assert!(!last.retryable && last.local_path.is_none());
        let why = last.failure.as_ref().unwrap();
        assert_eq!(why.code, FailureCode::ImportFilesGone);
        assert_eq!(why.retry, shared::failure::RetryAdvice::NotRetryable);
        assert!(why.message.starts_with("Too many downloads were waiting"), "{}", why.message);
    }

    #[tokio::test]
    async fn a_kept_import_is_found_by_the_owners_id_only() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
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

        assert_eq!(
            queue
                .retry(&UserId::new("alice"), "a", ImportChoice::Auto)
                .await,
            Err(nothing_to_retry())
        );
        assert_ne!(
            queue.retry(&alice, "a", ImportChoice::Auto).await,
            Err(nothing_to_retry())
        );
    }

    /// Minimal valid 1-frame silent FLAC for testing tag stamping end-to-end.
    fn minimal_flac() -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend([0x80, 0, 0, 34]);
        out.extend(4096u16.to_be_bytes());
        out.extend(4096u16.to_be_bytes());
        out.extend([0; 6]);
        let packed: u64 = (44_100u64 << 44) | (15 << 36) | 4096;
        out.extend(packed.to_be_bytes());
        out.extend([0; 16]);
        // Frame 0 with valid CRC-8 and CRC-16.
        let mut frame = vec![0xFF, 0xF8, 0xC9, 0x08, 0];
        let mut crc8 = 0u8;
        for &b in &frame {
            crc8 ^= b;
            for _ in 0..8 {
                crc8 = if crc8 & 0x80 != 0 {
                    (crc8 << 1) ^ 0x07
                } else {
                    crc8 << 1
                };
            }
        }
        frame.push(crc8);
        frame.extend([0x00, 0x00, 0x00]);
        let mut crc16 = 0u16;
        for &b in &frame {
            crc16 ^= u16::from(b) << 8;
            for _ in 0..8 {
                crc16 = if crc16 & 0x8000 != 0 {
                    (crc16 << 1) ^ 0x8005
                } else {
                    crc16 << 1
                };
            }
        }
        frame.extend(crc16.to_be_bytes());
        out.extend(frame);
        out
    }

    #[tokio::test]
    async fn as_is_with_tags_validates_stamps_tags_and_runs_as_is() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("dl/bootleg.flac");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, minimal_flac()).unwrap();

        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(ImportResult::failed(
            FailKind::AsIsMissingTags,
            "Import as-is needs artist and title tags".into(),
        ));
        let mut failing = owned(job(src.clone(), &tmp.path().join("lib")), &alice(), &["a"]);
        failing.cleanup_root = Some(tmp.path().join("dl"));
        failing.placement = soulbeet::ImportPlacement::CopyOnly;
        finish(queue.submit(failing).await).await;

        let choices = queue.import_choices(&alice(), "a").unwrap();
        assert!(choices.missing_tags);

        // Blank artist or title is refused while keeping the job.
        let refused = queue
            .retry(
                &alice(),
                "a",
                ImportChoice::AsIsWithTags(AsIsTagOverrides {
                    artist: "   ".into(),
                    title: "Dub Edit".into(),
                    album: None,
                    album_artist: None,
                    year: None,
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.failure.code, FailureCode::InvalidInput);
        assert_eq!(refused.kept, KeptImport::Kept);

        // Valid overrides stamp tags onto the FLAC file and invoke DriverChoice::AsIs.
        queue
            .retry(
                &alice(),
                "a",
                ImportChoice::AsIsWithTags(AsIsTagOverrides {
                    artist: "Burial".into(),
                    title: "Unreleased Edit".into(),
                    album: Some("White Label".into()),
                    album_artist: None,
                    year: Some("2007".into()),
                }),
            )
            .await
            .unwrap();
        until_imported(&deps, "a").await;
        assert_eq!(
            stub.choices(),
            vec![DriverChoice::Auto, DriverChoice::AsIs]
        );
    }

    #[tokio::test]
    async fn as_is_with_tags_supports_albums_and_infers_missing_track_titles_and_numbers() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("dl/album");
        std::fs::create_dir_all(&dir).unwrap();
        let f1 = dir.join("01 - Archangel.flac");
        let f2 = dir.join("02_Near_Dark.flac");
        let bytes = minimal_flac();
        std::fs::write(&f1, &bytes).unwrap();
        std::fs::write(&f2, &bytes).unwrap();

        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(ImportResult::failed(
            FailKind::AsIsMissingTags,
            "Import as-is needs tags".into(),
        ));
        let mut album = owned(job(dir.clone(), &tmp.path().join("lib")), &alice(), &["a", "b"]);
        album.mode = ImportMode::Album;
        album.files = vec![f1.clone(), f2.clone()];
        album.cleanup_root = Some(tmp.path().join("dl"));
        finish(queue.submit(album).await).await;

        // Missing album title is refused without mutating staged files.
        let refused = queue
            .retry(
                &alice(),
                "a",
                ImportChoice::AsIsWithTags(AsIsTagOverrides {
                    artist: "Burial".into(),
                    title: String::new(),
                    album: None,
                    album_artist: None,
                    year: None,
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.failure.code, FailureCode::InvalidInput);
        assert_eq!(refused.kept, KeptImport::Kept);
        assert_eq!(std::fs::read(&f1).unwrap(), bytes);
        assert_eq!(std::fs::read(&f2).unwrap(), bytes);
        assert_eq!(stub.calls(), 1);

        // Valid album overrides stamp shared artist/album/year and infer track titles/numbers.
        queue
            .retry(
                &alice(),
                "a",
                ImportChoice::AsIsWithTags(AsIsTagOverrides {
                    artist: "Burial".into(),
                    title: String::new(),
                    album: Some("Untrue".into()),
                    album_artist: Some("Burial".into()),
                    year: Some("2007".into()),
                }),
            )
            .await
            .unwrap();
        until_imported(&deps, "a").await;
        assert_eq!(
            stub.choices(),
            vec![DriverChoice::Auto, DriverChoice::AsIs]
        );

        let t1 = soulbeet::tags::read_tags(&f1).unwrap();
        assert_eq!(t1.artist.as_deref(), Some("Burial"));
        assert_eq!(t1.album.as_deref(), Some("Untrue"));
        assert_eq!(t1.title.as_deref(), Some("Archangel"));
        assert_eq!(t1.track_no, Some(1));
        assert_eq!(t1.date.as_deref(), Some("2007"));

        let t2 = soulbeet::tags::read_tags(&f2).unwrap();
        assert_eq!(t2.artist.as_deref(), Some("Burial"));
        assert_eq!(t2.album.as_deref(), Some("Untrue"));
        assert_eq!(t2.title.as_deref(), Some("Near Dark"));
        assert_eq!(t2.track_no, Some(2));
    }

    #[tokio::test]
    async fn as_singletons_splits_skipped_album_into_per_file_singleton_imports() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("dl/bootleg [1a2b3c4d]");
        let f1 = file(&dir, "01.flac");
        let f2 = file(&dir, "02.flac");
        let lib = tmp.path().join("lib");
        let (queue, stub, deps) = queue(StubImporter::new());
        stub.script(no_match(2));

        let mut album = owned(job(dir.clone(), &lib), &alice(), &["t1", "t2"]);
        album.mode = ImportMode::Album;
        album.files = vec![f1.clone(), f2.clone()];
        album.cleanup_root = Some(tmp.path().join("dl"));
        finish(queue.submit(album).await).await;

        queue
            .retry(&alice(), "t1", ImportChoice::AsSingletons)
            .await
            .unwrap();
        until_imported(&deps, "t1").await;
        until_imported(&deps, "t2").await;

        let seen = stub.seen();
        let modes = stub.modes();
        assert_eq!(seen.len(), 3);
        assert_eq!(
            modes,
            vec![
                ImportMode::Album,
                ImportMode::Singleton,
                ImportMode::Singleton
            ]
        );
        assert_eq!(seen[1].0, vec![f1]);
        assert_eq!(seen[2].0, vec![f2]);
    }

    /// An album kept for `user` with a match to pick: its files under `folder`, one row each.
    async fn kept_album(
        queue: &ImportQueue,
        stub: &StubImporter,
        root: &Path,
        user: &UserId,
        files: &[&str],
    ) -> Vec<PathBuf> {
        let paths: Vec<PathBuf> = files.iter().map(|name| file(root, name)).collect();
        let mut album = owned(job(root.join("album"), &root.join("lib")), user, files);
        album.mode = ImportMode::Album;
        album.files = paths.clone();
        album.cleanup_root = Some(root.to_path_buf());
        stub.script(no_match(2));
        finish(queue.submit(album).await).await;
        paths
    }

    #[tokio::test]
    async fn a_choice_made_for_another_import_of_the_item_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        let user = alice();
        let names = ["album/01.flac", "album/02.flac"];
        kept_album(&queue, &stub, tmp.path(), &user, &names).await;
        let item = names[0];
        let seen = || queue.choices_seen(&user, item).unwrap();
        let album = seen();
        assert_eq!(album.files, Some(2));

        // The same files stay the same import, however often they are tried.
        stub.script(no_match(2));
        let again = queue.retry_seen(&user, item, ImportChoice::Auto, album.job.as_deref());
        assert_eq!(again.await, Ok(()));
        done_row(&deps, item, 2).await;
        assert_eq!(seen().job, album.job);

        // Split on another device, its first song is kept under the item of the album.
        stub.script(no_match(1));
        stub.script(no_match(1));
        let split = ImportChoice::AsSingletons;
        assert_eq!(queue.retry(&user, item, split.clone()).await, Ok(()));
        for name in names {
            done_row(&deps, name, 3).await;
        }
        let song = seen();
        assert_ne!(song.job, album.job);
        assert_eq!(song.files, Some(1));
        let link = "https://musicbrainz.org/recording/6a09041b-cc7f-45d3-b302-39752c525af6";
        for choice in [
            split,
            ImportChoice::MusicBrainz(link.into()),
            ImportChoice::AsIs,
        ] {
            let answer = queue.retry_seen(&user, item, choice, album.job.as_deref());
            let refusal = answer.await.unwrap_err();
            assert_eq!(refusal.kept, KeptImport::Kept, "it can still be imported");
            assert_eq!(refusal, another_import());
        }
        assert_eq!(seen(), song, "it stays kept");
        assert_eq!(stub.calls(), 4);

        let own = queue.retry_seen(&user, item, ImportChoice::AsIs, song.job.as_deref());
        assert_eq!(own.await, Ok(()));
        until_imported(&deps, item).await;
    }

    #[tokio::test]
    async fn a_choice_made_before_a_restart_still_names_its_import_after_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (before, stub, _) = queue(StubImporter::new());
        let user = alice();
        let names = ["album/01.flac", "album/02.flac"];
        kept_album(&before, &stub, tmp.path(), &user, &names).await;
        let seen = before.choices_seen(&user, names[0]).unwrap().job;
        assert!(seen.is_some());

        let mut kept = ImportJob::clone(&before.kept(&user, names[0]).unwrap());
        kept.stamps = kept.file_stamps().await;
        let row = serde_json::to_string(&kept.stored().unwrap()).unwrap();
        let (after, _, deps) = queue(StubImporter::new());
        let restored = ImportJob::from_stored(serde_json::from_str(&row).unwrap(), user.clone());
        assert_eq!(after.restore(restored, &[]).await, Ok(()));
        assert_eq!(after.choices_seen(&user, names[0]).unwrap().job, seen);
        let choice = after.retry_seen(&user, names[0], ImportChoice::AsIs, seen.as_deref());
        assert_eq!(choice.await, Ok(()));
        until_imported(&deps, names[0]).await;
    }

    #[tokio::test]
    async fn a_reviewed_discard_deletes_what_was_shown_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        let names = [
            "album/CD1/01.flac",
            "album/CD1/02.flac",
            "album/CD2/01.flac",
        ];
        let files = kept_album(&queue, &stub, tmp.path(), &alice(), &names).await;
        let neighbour = file(tmp.path(), "album/CD1/someone else.flac");
        let song = file(tmp.path(), "lib/Night Garden/01.flac");
        let key = RetryKey::Item(names[1]);

        assert_eq!(
            queue.preview_discard(&bob(), key).await.unwrap_err(),
            nothing_to_retry()
        );
        let preview = queue.preview_discard(&alice(), key).await.unwrap();
        assert_eq!(preview.items, names);
        assert_eq!(preview.files, ["CD1/01.flac", "CD1/02.flac", "CD2/01.flac"]);
        assert!(files.iter().all(|file| file.exists()));
        assert!(queue.import_choices(&alice(), names[0]).is_ok());

        let confirm = |user: UserId| {
            let (queue, scope) = (&queue, &preview.scope);
            async move { queue.discard_reviewed(&user, key, scope).await }
        };
        assert_eq!(confirm(bob()).await, Err(nothing_to_retry()));
        // Confirmed several times at once, it runs once. The others are not shown the files on
        // their way out as changed ones.
        let answers = futures::future::join_all((0..8).map(|_| confirm(alice()))).await;
        let report = DiscardReport {
            items: names.map(String::from).into(),
            deleted: 3,
            left: vec![],
        };
        let done = Ok(DiscardOutcome::Discarded(report));
        let (done, refused): (Vec<_>, Vec<_>) = answers.into_iter().partition(|a| *a == done);
        assert_eq!(done.len(), 1, "{refused:?}");
        assert_eq!(refused, vec![Err(nothing_to_retry()); 7]);
        assert!(!files.iter().any(|file| file.exists()));
        assert!(neighbour.exists() && song.exists());
        let last = deps.rows_for(&alice()).pop().unwrap();
        assert!(last
            .iter()
            .all(|row| row.state == DownloadState::Cancelled && !row.retryable));
        assert_eq!(last.len(), 3);
        assert_eq!(stub.calls(), 1);
    }

    #[tokio::test]
    async fn a_discard_spares_what_a_running_or_waiting_import_needs() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new().held());
        stub.release(1);
        let names = ["album/01.flac", "album/02.flac", "album/03.flac"];
        let files = kept_album(&queue, &stub, tmp.path(), &alice(), &names).await;
        let import = |file: &PathBuf, row| {
            let next = job(file.clone(), &tmp.path().join("lib"));
            queue.submit(owned(next, &alice(), &[row]))
        };
        let running = import(&files[0], "running").await;
        while stub.active() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let waiting = import(&files[1], "waiting").await;

        let key = RetryKey::Item(names[2]);
        let shown = queue.preview_discard(&alice(), key).await.unwrap();
        let answer = queue.discard_reviewed(&alice(), key, &shown.scope).await;
        let report = DiscardReport {
            items: names.map(String::from).into(),
            deleted: 1,
            left: vec!["01.flac".into(), "02.flac".into()],
        };
        assert_eq!(answer, Ok(DiscardOutcome::Discarded(report)));
        assert!(files[0].exists() && files[1].exists() && !files[2].exists());

        stub.release(2);
        finish(running).await;
        finish(waiting).await;
        assert_eq!(stub.calls(), 3);
    }

    #[tokio::test]
    async fn a_discard_is_refused_once_a_file_shown_is_another_one() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let names = ["album/01.flac", "album/02.flac"];
        let files = kept_album(&queue, &stub, tmp.path(), &alice(), &names).await;
        let key = RetryKey::Item(names[0]);
        let shown = queue.preview_discard(&alice(), key).await.unwrap();

        std::fs::rename(&files[1], tmp.path().join("original.flac")).unwrap();
        std::fs::write(&files[1], b"another download").unwrap();
        let answer = queue.discard_reviewed(&alice(), key, &shown.scope).await;
        let Ok(DiscardOutcome::Changed(now)) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(now.files, ["01.flac"]);
        assert!(files.iter().all(|file| file.exists()));
        assert!(queue.import_choices(&alice(), names[0]).is_ok());

        // Confirmed again, the file that took its place stays.
        let answer = queue.discard_reviewed(&alice(), key, &now.scope).await;
        assert!(matches!(answer, Ok(DiscardOutcome::Discarded(r)) if r.deleted == 1));
        assert!(!files[0].exists());
        assert_eq!(std::fs::read(&files[1]).unwrap(), b"another download");
    }

    #[tokio::test]
    async fn a_song_kept_again_since_is_left_out_of_the_old_albums_discard() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        let names = ["album/01.flac", "album/02.flac"];
        let files = kept_album(&queue, &stub, tmp.path(), &alice(), &names).await;
        let key = RetryKey::Item(names[0]);
        let shown = queue.preview_discard(&alice(), key).await.unwrap();

        // The same song and path, kept by an import of its own.
        stub.script(no_match(1));
        let mut later = owned(
            job(files[1].clone(), &tmp.path().join("lib")),
            &alice(),
            &[names[1]],
        );
        later.owner.as_mut().unwrap().rows[0].job = Some(JobSlot {
            job: "j2".into(),
            slot: 0,
        });
        later.cleanup_root = Some(tmp.path().to_path_buf());
        finish(queue.submit(later).await).await;

        let answer = queue.discard_reviewed(&alice(), key, &shown.scope).await;
        let Ok(DiscardOutcome::Changed(now)) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(now.items, names[..1]);
        assert_eq!(now.files, ["01.flac"]);
        assert!(files.iter().all(|file| file.exists()));

        let answer = queue.discard_reviewed(&alice(), key, &now.scope).await;
        assert!(matches!(answer, Ok(DiscardOutcome::Discarded(_))));
        assert!(!files[0].exists() && files[1].exists());
        assert!(queue.import_choices(&alice(), names[1]).is_ok());
        let last = deps.rows_for(&alice()).pop().unwrap();
        assert_eq!(last.iter().map(|r| &r.item).collect::<Vec<_>>(), [names[0]]);
    }

    #[tokio::test]
    async fn a_file_another_listener_still_waits_on_is_not_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let names = ["album/01.flac", "album/02.flac"];
        let files = kept_album(&queue, &stub, tmp.path(), &alice(), &names).await;
        stub.script(no_match(1));
        let theirs = owned(
            job(files[1].clone(), &tmp.path().join("bob")),
            &bob(),
            &[names[1]],
        );
        finish(queue.submit(theirs).await).await;

        let key = RetryKey::Item(names[1]);
        let shown = queue.preview_discard(&alice(), key).await.unwrap();
        assert_eq!(shown.items, names);
        assert_eq!(shown.files, ["01.flac"]);
        let answer = queue.discard_reviewed(&alice(), key, &shown.scope).await;
        assert!(matches!(answer, Ok(DiscardOutcome::Discarded(_))));
        assert!(!files[0].exists() && files[1].exists());
        assert!(queue.import_choices(&bob(), names[1]).is_ok());
    }

    #[tokio::test]
    async fn a_retry_that_came_first_wins_over_a_discard() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, deps) = queue(StubImporter::new());
        let names = ["album/01.flac", "album/02.flac"];
        let files = kept_album(&queue, &stub, tmp.path(), &alice(), &names).await;
        let (key, alice) = (RetryKey::Item(names[0]), alice());
        let shown = queue.preview_discard(&alice, key).await.unwrap();

        let (retried, discarded) = tokio::join!(
            queue.retry(&alice, names[1], ImportChoice::Auto),
            queue.discard_reviewed(&alice, key, &shown.scope),
        );
        assert_eq!(retried, Ok(()));
        assert_eq!(discarded, Err(nothing_to_retry()));
        until_imported(&deps, names[0]).await;
        assert!(files.iter().all(|file| file.exists()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_discard_names_each_file_it_could_not_delete() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let names = ["album/CD1/01.flac", "album/CD2/01.flac"];
        let files = kept_album(&queue, &stub, tmp.path(), &alice(), &names).await;
        let key = RetryKey::Item(names[0]);
        let shown = queue.preview_discard(&alice(), key).await.unwrap();

        let locked = tmp.path().join("album/CD2");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let answer = queue.discard_reviewed(&alice(), key, &shown.scope).await;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        let report = DiscardReport {
            items: names.map(String::from).into(),
            deleted: 1,
            left: vec!["CD2/01.flac".into()],
        };
        assert_eq!(answer, Ok(DiscardOutcome::Discarded(report)));
        assert!(!files[0].exists() && files[1].exists());
        // Its matching stopped all the same.
        assert_eq!(
            queue.preview_discard(&alice(), key).await,
            Err(nothing_to_retry())
        );
    }

    /// Files Soulbeet did not download, such as an upload's, are not its to delete.
    #[tokio::test]
    async fn a_kept_import_of_other_files_only_stops() {
        let tmp = tempfile::tempdir().unwrap();
        let (queue, stub, _) = queue(StubImporter::new());
        let source = file(tmp.path(), "mine/a.flac");
        stub.script(no_match(1));
        let kept = owned(
            job(source.clone(), &tmp.path().join("lib")),
            &alice(),
            &["a"],
        );
        finish(queue.submit(kept).await).await;

        let key = RetryKey::Item("a");
        let shown = queue.preview_discard(&alice(), key).await.unwrap();
        assert!(shown.files.is_empty());
        let answer = queue.discard_reviewed(&alice(), key, &shown.scope).await;
        let report = DiscardReport {
            items: vec!["a".into()],
            deleted: 0,
            left: vec![],
        };
        assert_eq!(answer, Ok(DiscardOutcome::Discarded(report)));
        assert!(source.exists());
    }

    #[test]
    fn filename_track_inference_handles_common_patterns() {
        use std::path::Path;
        assert_eq!(
            super::infer_track_from_filename(Path::new("/dl/01 - Archangel.flac"), 9),
            (1, "Archangel".into())
        );
        assert_eq!(
            super::infer_track_from_filename(Path::new("/dl/1-03_Ghost_Hardware.flac"), 9),
            (3, "Ghost Hardware".into())
        );
        assert_eq!(
            super::infer_track_from_filename(Path::new("/dl/04. Etched Headplate.mp3"), 9),
            (4, "Etched Headplate".into())
        );
        assert_eq!(
            super::infer_track_from_filename(Path::new("/dl/02.flac"), 9),
            (2, "Track 02".into())
        );
        assert_eq!(
            super::infer_track_from_filename(Path::new("/dl/Untitled Dub.flac"), 5),
            (5, "Untitled Dub".into())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn as_is_with_tags_rejects_symlinks_and_out_of_root_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let dl_root = tmp.path().join("dl");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&dl_root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let real_target = outside.join("secret.flac");
        let bytes = minimal_flac();
        std::fs::write(&real_target, &bytes).unwrap();
        let link = dl_root.join("linked.flac");
        std::os::unix::fs::symlink(&real_target, &link).unwrap();

        let (queue, _stub, _) = queue(StubImporter::new());
        _stub.script(ImportResult::failed(
            FailKind::AsIsMissingTags,
            "Import as-is needs tags".into(),
        ));
        let mut linked_job = owned(job(link.clone(), &tmp.path().join("lib")), &alice(), &["s"]);
        linked_job.cleanup_root = Some(dl_root.clone());
        finish(queue.submit(linked_job).await).await;

        let refused = queue
            .retry(
                &alice(),
                "s",
                ImportChoice::AsIsWithTags(AsIsTagOverrides {
                    artist: "Artist".into(),
                    title: "Title".into(),
                    album: None,
                    album_artist: None,
                    year: None,
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.failure.code, FailureCode::ImportChoiceInvalid);
        assert_eq!(refused.kept, KeptImport::Kept);
        assert_eq!(std::fs::read(&real_target).unwrap(), bytes);

        // Regular file outside cleanup_root is also rejected.
        let mut outside_job = owned(
            job(real_target.clone(), &tmp.path().join("lib")),
            &alice(),
            &["o"],
        );
        outside_job.cleanup_root = Some(dl_root);
        let err = super::stamp_tags_on_job(
            &mut outside_job,
            &AsIsTagOverrides {
                artist: "Artist".into(),
                title: "Title".into(),
                album: None,
                album_artist: None,
                year: None,
            },
            None,
        )
        .await
        .unwrap_err();
        assert!(err.contains("outside the download directory"), "{err}");
        assert_eq!(std::fs::read(&real_target).unwrap(), bytes);
    }

    #[tokio::test]
    async fn mark_fast_acquisitions_as_is_updates_matching_rows() {
        let pool = crate::db::test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('u1', 'alice', 'h', 'user')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f1', 'u1', 'Music', '/music')")
            .execute(&pool)
            .await
            .unwrap();
        crate::models::archival_upgrade::FastAcquisitionRow::insert_in(
            &pool,
            crate::models::archival_upgrade::NewFastAcquisition {
                user_id: "u1",
                folder_id: "f1",
                navidrome_song_id: None,
                discovery_track_id: None,
                artist: "Burial",
                title: "Unreleased Edit",
                album: None,
                recording_mbid: None,
                backend_id: "ytdlp",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(240),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        super::mark_fast_acquisitions_as_is_in(
            &pool,
            "u1",
            &[("burial".into(), "unreleased edit".into())],
        )
        .await;

        let flag: i64 = sqlx::query_scalar(
            "SELECT imported_as_is FROM fast_acquisitions WHERE user_id = 'u1' AND artist = 'Burial'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(flag, 1);
    }

    #[tokio::test]
    async fn album_as_is_with_tags_preserves_and_infers_disc_tags_and_per_disc_totals() {
        let tmp = tempfile::tempdir().unwrap();
        let dl_root = tmp.path().join("dl");
        let album_dir = dl_root.join("Double Album [8888bbbb]");
        let cd1_dir = album_dir.join("CD1");
        let cd2_dir = album_dir.join("CD2");
        std::fs::create_dir_all(&cd1_dir).unwrap();
        std::fs::create_dir_all(&cd2_dir).unwrap();

        let cd1_t1 = cd1_dir.join("01 - Opening.flac");
        let cd1_t2 = cd1_dir.join("02 - Middle.flac");
        let cd2_t1 = cd2_dir.join("01 - Finale.flac");
        let bytes = minimal_flac();
        std::fs::write(&cd1_t1, &bytes).unwrap();
        std::fs::write(&cd1_t2, &bytes).unwrap();
        std::fs::write(&cd2_t1, &bytes).unwrap();

        let mut album_job = owned(
            job(album_dir.clone(), &tmp.path().join("lib")),
            &alice(),
            &["t1", "t2", "t3"],
        );
        album_job.mode = ImportMode::Album;
        album_job.files = vec![cd1_t1.clone(), cd1_t2.clone(), cd2_t1.clone()];
        album_job.cleanup_root = Some(dl_root.clone());
        album_job.stamps = album_job.file_stamps().await;

        super::stamp_tags_on_job(
            &mut album_job,
            &AsIsTagOverrides {
                artist: "Boards of Canada".into(),
                title: String::new(),
                album: Some("Geogaddi".into()),
                album_artist: Some("Boards of Canada".into()),
                year: Some("2002".into()),
            },
            None,
        )
        .await
        .unwrap();

        let check = |path: &std::path::Path,
                     want_title: &str,
                     want_track: u32,
                     want_track_total: u32,
                     want_disc: u32,
                     want_disc_total: u32| {
            let tag = soulbeet::tags::read_tags(path).unwrap();
            assert_eq!(tag.title.as_deref(), Some(want_title));
            assert_eq!(tag.track_no, Some(want_track));
            assert_eq!(tag.track_total, Some(want_track_total));
            assert_eq!(tag.disc_no, Some(want_disc));
            assert_eq!(tag.disc_total, Some(want_disc_total));
            assert_eq!(tag.album.as_deref(), Some("Geogaddi"));
            assert_eq!(tag.date.as_deref(), Some("2002"));
        };
        check(&cd1_t1, "Opening", 1, 2, 1, 2);
        check(&cd1_t2, "Middle", 2, 2, 1, 2);
        check(&cd2_t1, "Finale", 1, 1, 2, 2);

        // Re-running with pre-existing embedded disc tags in a flat folder preserves them too.
        let flat = dl_root.join("Flat Multi [9999cccc]");
        std::fs::create_dir_all(&flat).unwrap();
        let f1 = flat.join("a.flac");
        let f2 = flat.join("b.flac");
        std::fs::write(&f1, &bytes).unwrap();
        std::fs::write(&f2, &bytes).unwrap();
        soulbeet::tags::write_tags(
            &f1,
            &soulbeet::tags::WantedTags {
                title: "First".into(),
                artist: "Old".into(),
                album: "Old".into(),
                album_artist: "Old".into(),
                track_no: Some(1),
                track_total: Some(1),
                disc_no: Some(1),
                disc_total: Some(2),
                date: None,
                musicbrainz: None,
                comment: None,
            },
        )
        .unwrap();
        soulbeet::tags::write_tags(
            &f2,
            &soulbeet::tags::WantedTags {
                title: "Second".into(),
                artist: "Old".into(),
                album: "Old".into(),
                album_artist: "Old".into(),
                track_no: Some(1),
                track_total: Some(1),
                disc_no: Some(2),
                disc_total: Some(2),
                date: None,
                musicbrainz: None,
                comment: None,
            },
        )
        .unwrap();

        let mut flat_job = owned(
            job(flat.clone(), &tmp.path().join("lib")),
            &alice(),
            &["f1", "f2"],
        );
        flat_job.mode = ImportMode::Album;
        flat_job.files = vec![f1.clone(), f2.clone()];
        flat_job.cleanup_root = Some(dl_root);
        flat_job.stamps = flat_job.file_stamps().await;
        super::stamp_tags_on_job(
            &mut flat_job,
            &AsIsTagOverrides {
                artist: "Boards of Canada".into(),
                title: String::new(),
                album: Some("Geogaddi".into()),
                album_artist: None,
                year: Some("2002".into()),
            },
            None,
        )
        .await
        .unwrap();
        check(&f1, "First", 1, 1, 1, 2);
        check(&f2, "Second", 1, 1, 2, 2);
    }
}
