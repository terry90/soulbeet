//! Getting files: batches, enqueueing a request's files and watching them.
//! The manual download, the auto-download pipeline and cancelling a download
//! each have their own module.

mod auto;
mod cancel;
mod manual;
mod sent;
#[cfg(test)]
mod test_support;

pub use auto::auto_download;
pub(crate) use auto::{fail_job, run_search, AutoRun, AUTO_SELECT_SCORE_THRESHOLD};
pub use cancel::cancel;
pub use manual::download;
pub use sent::states_of_sent;

use crate::auth::UserCtx;
use crate::core::{database_failure, target_unwritable};
use crate::globals::{get_or_create_user_channel, send_user_event};
use crate::ledger::{DuplicateRule, JobEvent, JobState, Ledger, TransferPolicy};
use crate::models::folder::Folder;
use crate::models::user_settings::LossyFallback;
use crate::server_fns::download::enqueue::{
    another_folder, claim_into, claim_request, deliver, failed_reason, nothing_enqueued,
    request_refusal, stopped_rows, transfer_key, RequestEnqueue, Watcher,
};
use crate::server_fns::download::failover::{item_index, Sent, SourcePool};
use crate::server_fns::download::monitor::{
    cancelled_on_request, DownloadMonitor, FileStamp, WatchedTransfer,
};
use crate::services::Registry;
use crate::transfer_registry::{
    AddedSlot, BatchRef, InboxReservation, TransferOwner, TransferRegistry,
};
use dioxus::logger::tracing::info;
use shared::download::{
    AskedAlbum, DownloadEvent, DownloadProgress, DownloadQuery, DownloadState, DownloadableGroup,
    DownloadableItem, EnqueueStatus, JobSlot, QueuedDownload,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::metadata::Track;
use soulbeet::matching::score::MIN_SCORE_THRESHOLD;
use soulbeet::matching::text::{title_scores, CleanedText};
use soulbeet::{BackendError, DownloadBackend, ImportMode, VerifyPolicy};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Name for a manual download's batch: the album its items share, or the
/// first item's title when they span albums.
pub(crate) fn manual_batch_label(items: &[DownloadableItem]) -> String {
    match items.split_first() {
        Some((first, rest))
            if !first.album.trim().is_empty() && rest.iter().all(|i| i.album == first.album) =>
        {
            first.album.clone()
        }
        Some((first, _)) => first.title.clone(),
        None => String::new(),
    }
}

/// The one backend `items` name, which their send goes to. Files of more
/// than one backend, or none, are refused: a send goes to one backend.
pub(crate) fn backend_of(items: &[DownloadableItem]) -> Result<&str, Failure> {
    let mut ids = items.iter().map(|item| item.backend.as_str());
    match ids.next() {
        Some(first) if ids.all(|id| id == first) => Ok(first),
        _ => Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "The files to download must come from one download backend",
        )),
    }
}

/// The backend call that enqueues a request's files failed.
fn queue_failed(e: &BackendError) -> Failure {
    e.failure(Stage::Enqueue, format!("Download queue failed: {e}"))
}

/// The task that ran a request's enqueue and watch ended without an answer.
pub(super) fn request_stopped(e: &tokio::task::JoinError) -> Failure {
    Failure::new(
        FailureCode::EnqueueFailed,
        Stage::Enqueue,
        RetryAdvice::SameSourceLater,
        format!("Download request stopped: {e}"),
    )
}

/// The batch a request starts when it joins no running one. It downloads on
/// `backend` into `batch_folder(label, batch_id)` and imports into `target`
/// in `import_mode`, treating what the library has by `duplicates`; the
/// request's user owns it.
#[derive(Clone)]
pub struct NewBatch {
    pub batch_id: String,
    pub label: String,
    /// The whole album it brings, for the clients to know it by.
    pub album: Option<AskedAlbum>,
    pub backend: String,
    pub target: PathBuf,
    pub import_mode: ImportMode,
    pub duplicates: DuplicateRule,
    pub verify_policy: VerifyPolicy,
}

/// The batch a request's files go into.
pub enum RequestBatch {
    /// One of its own, unless the user already downloads some of its files
    /// into the same folder in the same mode: the rest then join that batch.
    New(NewBatch),
    /// A running batch whose inbox the reservation holds open for this
    /// request: a job resumed at startup sends the files slskd never got
    /// into the batch that holds the rest of it, so its monitor imports the
    /// job's album once.
    Running(BatchRef, InboxReservation),
}

impl From<NewBatch> for RequestBatch {
    fn from(fresh: NewBatch) -> Self {
        Self::New(fresh)
    }
}

impl NewBatch {
    fn owned_by(self, ctx: &UserCtx) -> BatchRef {
        let batch = BatchRef::new(
            TransferOwner {
                user_id: ctx.id(),
                batch_id: self.batch_id,
            },
            self.label,
            self.target,
            self.import_mode,
            self.backend,
        );
        batch
            .with_album(self.album)
            .with_duplicates(self.duplicates)
            .with_verify_policy(self.verify_policy)
    }
}

/// What one job asks the backend for: its files by slot, and other sources
/// for them.
#[derive(Clone)]
pub struct Acquisition {
    pub job: String,
    pub items: Vec<(u32, DownloadableItem)>,
    pub alternates: Vec<DownloadableGroup>,
    /// The most sources each of the job's files may use, the first being the
    /// one enqueued.
    pub max_sources: usize,
}

/// `items` as the slots 0..n of a job.
pub(crate) fn numbered(items: Vec<DownloadableItem>) -> Vec<(u32, DownloadableItem)> {
    (0..).zip(items).collect()
}

fn item_file_stem(id: &str) -> &str {
    let base = id.rsplit(['/', '\\']).next().unwrap_or(id);
    match base.rfind('.') {
        Some(dot) if dot > 0 => &base[..dot],
        _ => base,
    }
}

/// The catalog track of `query` that each picked slot `(slot, item)` is a file of, when known.
pub(crate) fn catalog_tracks<'q>(
    picked: &[(u32, DownloadableItem)],
    query: &'q DownloadQuery,
) -> HashMap<u32, &'q Track> {
    if let [only] = query.tracks.as_slice() {
        return picked.iter().map(|(slot, _)| (*slot, only)).collect();
    }
    let expected_cleaned: Vec<CleanedText> = query
        .tracks
        .iter()
        .map(|t| CleanedText::new(&t.title))
        .collect();
    let mut tracks = HashMap::new();
    for (slot, item) in picked {
        let title_trim = item.title.trim();
        let exact = if !title_trim.is_empty() {
            query
                .tracks
                .iter()
                .position(|t| t.title.trim().eq_ignore_ascii_case(title_trim))
        } else {
            None
        };
        let matched_idx = exact.or_else(|| {
            let mut best: Option<(usize, f64)> = None;
            let mut consider = |raw: &str| {
                if raw.trim().is_empty() {
                    return;
                }
                let scores = title_scores(&CleanedText::new(raw), &expected_cleaned);
                if let Some((idx, score)) = scores
                    .into_iter()
                    .enumerate()
                    .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                {
                    if score >= MIN_SCORE_THRESHOLD
                        && best.is_none_or(|(_, best_score)| score > best_score)
                    {
                        best = Some((idx, score));
                    }
                }
            };
            consider(title_trim);
            consider(item_file_stem(&item.id));
            best.map(|(idx, _)| idx)
        });
        if let Some(idx) = matched_idx {
            tracks.insert(*slot, &query.tracks[idx]);
        }
    }
    tracks
}

/// Maps each picked slot `(slot, item)` to its catalog track's duration in seconds from `query`,
/// when known. Catalog durations take precedence over peer-reported `item.duration` during
/// post-download truncation verification.
pub(crate) fn catalog_expected_durations(
    picked: &[(u32, DownloadableItem)],
    query: &DownloadQuery,
) -> HashMap<u32, u32> {
    (catalog_tracks(picked, query).into_iter())
        .filter_map(|(slot, track)| Some((slot, track.duration_secs()?)))
        .collect()
}

/// Creates `folder`'s directory, and returns its path as the import target.
pub(crate) async fn prepare_target(folder: &Folder) -> Result<PathBuf, Failure> {
    let target = PathBuf::from(&folder.path);
    tokio::fs::create_dir_all(&target)
        .await
        .map_err(|e| target_unwritable(&e, format!("Failed to create target directory: {e}")))?;
    Ok(target)
}

/// Claims and enqueues the files of `acquisition`'s job for `ctx`, shows
/// their rows on its user's channel, and hands the enqueued ones to a
/// monitor: the running batch's when the request joined one of the user's
/// or `batch` names one, else one of the new batch. Either fails a slot over
/// to its track's alternates.
///
/// A file whose answer refuses it where another source would do
/// (`RetryAdvice::OtherSource`: the peer left, it refused the file) is sent
/// from its slot's next alternates at once, each step stored as the
/// monitor's failover stores it (`SourcePool::fail_over`), and the slot
/// carries the sources it used to its monitor. With no alternate accepted
/// the slot fails with the first refusal.
///
/// Every row it sends carries its slot and is recorded in `ledger`: failed
/// files Failed, queued ones Downloading. The batch a file goes into and the
/// backend request it is sent in are stored before the backend hears of it,
/// so a restart knows where a file slskd took may be; when the ledger cannot
/// store them nothing is sent and the request fails with the database's
/// failure. A file one of the user's batches
/// already downloads into this folder dismisses its slot, as that batch
/// pursues it. A slot the request got no answer for is recorded Failed but
/// not sent, the request's own answer showing why: the same user downloads
/// it into another folder, the ledger could not store its batch, the backend
/// call failed, or the backend answered nothing for it.
///
/// Runs as its own task. Registry keys are claimed from its start, and the
/// client may disconnect at any await and drop the caller: dropping the
/// task's handle does not stop it, so the request always gets as far as a
/// monitor or a release.
#[cfg(test)]
pub(crate) async fn enqueue_and_watch(
    ledger: &Ledger,
    ctx: &UserCtx,
    backend: Arc<dyn DownloadBackend>,
    batch: impl Into<RequestBatch>,
    acquisition: Acquisition,
) -> Result<Vec<QueuedDownload>, Failure> {
    enqueue_and_watch_with_policy(
        ledger,
        ctx,
        backend,
        batch,
        acquisition,
        HashMap::new(),
        LossyFallback::default(),
    )
    .await
}

/// Like [`enqueue_and_watch`], but accepts caller-supplied per-slot wanted/original
/// track durations (`slot -> duration_s`) that take precedence over peer-reported
/// `DownloadableItem::duration` during post-download truncation verification.
pub(crate) async fn enqueue_and_watch_with_durations(
    ledger: &Ledger,
    ctx: &UserCtx,
    backend: Arc<dyn DownloadBackend>,
    batch: impl Into<RequestBatch>,
    acquisition: Acquisition,
    expected_durations: HashMap<u32, u32>,
) -> Result<Vec<QueuedDownload>, Failure> {
    enqueue_and_watch_with_policy(
        ledger,
        ctx,
        backend,
        batch,
        acquisition,
        expected_durations,
        LossyFallback::default(),
    )
    .await
}

/// Like [`enqueue_and_watch_with_durations`], also applying the user's `lossy_fallback`
/// policy when building failover `SourcePool` candidates.
pub(crate) async fn enqueue_and_watch_with_policy(
    ledger: &Ledger,
    ctx: &UserCtx,
    backend: Arc<dyn DownloadBackend>,
    batch: impl Into<RequestBatch>,
    acquisition: Acquisition,
    expected_durations: HashMap<u32, u32>,
    lossy_fallback: LossyFallback,
) -> Result<Vec<QueuedDownload>, Failure> {
    tokio::spawn(queue_and_watch_with_policy(
        ledger.clone(),
        ctx.clone(),
        backend,
        batch.into(),
        acquisition,
        expected_durations,
        lossy_fallback,
    ))
    .await
    .map_err(|e| request_stopped(&e))?
}

/// `enqueue_and_watch_with_policy`'s work, in the task it runs as.
pub(super) async fn queue_and_watch_with_policy(
    ledger: Ledger,
    ctx: UserCtx,
    backend: Arc<dyn DownloadBackend>,
    batch: RequestBatch,
    acquisition: Acquisition,
    expected_durations: HashMap<u32, u32>,
    lossy_fallback: LossyFallback,
) -> Result<Vec<QueuedDownload>, Failure> {
    let Acquisition {
        job,
        items: picked,
        alternates,
        max_sources,
    } = &acquisition;
    let items: Vec<DownloadableItem> = picked.iter().map(|(_, item)| item.clone()).collect();
    let claimed = match batch {
        RequestBatch::New(fresh) => claim_request(&backend, items.clone(), fresh.owned_by(&ctx)),
        RequestBatch::Running(batch, reservation) => {
            claim_into(&backend, items.clone(), batch, reservation)
        }
    };
    let request = backend.new_request();
    // Stored before the backend hears of a file, so a restart after it took one finds the batch
    // and tells the transfers of this send by its request. Nothing is sent when the ledger
    // cannot store it.
    let unstored = match claimed.sends() {
        true => ledger
            .record_stored(JobEvent::Enqueued {
                job: job.clone(),
                monitor_batch_id: claimed.batch().owner.batch_id.clone(),
                batch_label: claimed.batch().label.clone(),
                request: request.clone(),
                transfer_policy: Some(Box::new(TransferPolicy {
                    verify_policy: claimed.batch().verify_policy,
                    duplicates: claimed.batch().duplicates.clone(),
                    expected_durations: expected_durations.clone(),
                })),
            })
            .await
            .err()
            .map(|e| database_failure(Stage::Enqueue, e)),
        false => None,
    };
    let enq = match unstored {
        None => claimed.enqueue(&backend, &request, job).await,
        Some(_) => claimed.withdraw(&backend),
    };
    let RequestEnqueue {
        batch,
        mut results,
        watcher,
        error,
        elsewhere,
    } = enq;

    // The index in `results` of each slot's answer, by the slot's index in
    // `picked`. Every answer is for a file the request asked for: the enqueue
    // drops the others.
    let mut answers: Vec<Option<usize>> = vec![None; picked.len()];
    for (i, q) in results.iter().enumerate() {
        if let Some(at) = item_index(q, &items) {
            answers[at] = Some(i);
        }
    }
    let slot = |n: u32| JobSlot {
        job: job.clone(),
        slot: n,
    };

    // Each slot's other sources and its budget, by its index in `picked`. A
    // file refused where another source would do is sent from the slot's
    // next source, as the monitor does for a transfer that fails later; not
    // when the request could not be stored or its backend call failed, nor
    // once its job is cancelled.
    let tracks: Vec<Option<DownloadableItem>> = items.iter().cloned().map(Some).collect();
    let mut pool =
        SourcePool::from_tracks_with_policy(&tracks, alternates, *max_sources, lossy_fallback);
    let mut sent: Vec<Vec<Sent>> = vec![Vec::new(); picked.len()];
    let fails_over = unstored.is_none() && error.is_none();
    for (at, (n, _)) in picked.iter().enumerate() {
        let Some(i) = answers[at] else { continue };
        let Some(failure) = failed_reason(&results[i].status) else {
            continue;
        };
        // A busy source is worth another try only once the slot has no other one.
        let other_source_helps = failure.retry == RetryAdvice::OtherSource
            || failure.code == FailureCode::TransferRejectedPeerBusy;
        if !fails_over
            || !other_source_helps
            || !pool.has_next(at)
            || TransferRegistry::global().job_cancelled(job)
        {
            continue;
        }
        let refused = &results[i];
        let (source, file) = (refused.source.clone(), refused.item.clone());
        let left = DownloadProgress::failed(
            refused.id.clone(),
            source.clone(),
            file.clone(),
            failure.clone(),
        );
        let left = batch.mark(left).with_job(slot(*n));
        let (next, sends) = pool
            .fail_over(at, &backend, &batch, &ledger, &slot(*n), left)
            .await;
        sent[at] = sends;
        if let Some((_, queued)) = next.queued {
            info!(
                "{} for {} from {}, sending it from {} instead ({}/{})",
                failure.message,
                file,
                source,
                queued.source,
                pool.attempts_used(at),
                pool.max_sources(at)
            );
            results[i] = queued;
        }
    }
    let refusal = request_refusal(&results, &elsewhere);
    let answers: Vec<Option<&QueuedDownload>> =
        (answers.iter()).map(|i| i.map(|i| &results[i])).collect();

    // The enqueued slots: their index in `picked`, their slot and their download.
    let enqueued: Vec<(usize, u32, QueuedDownload)> = (picked.iter().zip(&answers).enumerate())
        .filter_map(|(at, ((n, _), answer))| {
            answer
                .filter(|q| q.status == EnqueueStatus::Enqueued)
                .map(|q| (at, *n, q.clone()))
        })
        .collect();

    // A request only ever joins a batch of its own user, so every row of it
    // goes to that user's live channel.
    let user = ctx.id();
    let _ = get_or_create_user_channel(&user).await;
    // A job can be cancelled while the backend is reconnecting. Its accepted
    // transfers still need the monitor to stop them and release their claims.
    let cancelled = TransferRegistry::global().job_cancelled(job);
    let row = |p: DownloadProgress, n: u32| {
        let p = if cancelled && matches!(p.state, DownloadState::Failed(_)) {
            p.with_state(DownloadState::Cancelled)
                .with_failure(cancelled_on_request())
        } else {
            p
        };
        batch.mark(p).with_job(slot(n))
    };

    let mut failed = Vec::new();
    let mut unanswered = Vec::new();
    let mut queued = Vec::new();
    let mut dismissed = Vec::new();
    for ((n, item), answer) in picked.iter().zip(answers) {
        let Some(q) = answer else {
            let failure = if elsewhere.contains(&transfer_key(backend.id(), &item.source, &item.id))
            {
                another_folder(RetryAdvice::OtherSource)
            } else if let Some(failure) = &unstored {
                failure.clone()
            } else if let Some(e) = &error {
                queue_failed(e)
            } else {
                nothing_enqueued()
            };
            let p = DownloadProgress::failed(
                item.id.clone(),
                item.source.clone(),
                item.id.clone(),
                failure,
            );
            unanswered.push(row(p, *n));
            continue;
        };
        match failed_reason(&q.status) {
            Some(reason) => failed.push(row(
                DownloadProgress::failed(q.id.clone(), q.source.clone(), q.item.clone(), reason),
                *n,
            )),
            None if q.status == EnqueueStatus::Enqueued => queued.push(row(
                DownloadProgress::queued(q.id.clone(), q.source.clone(), q.item.clone(), q.size),
                *n,
            )),
            None => dismissed.push(slot(*n)),
        }
    }

    if !failed.is_empty() {
        let _ = send_user_event(&user, DownloadEvent::Progress(failed.clone())).await;
    }
    failed.extend(unanswered);
    if !failed.is_empty() {
        ledger.record(JobEvent::Slots {
            state: if cancelled {
                JobState::Cancelled
            } else {
                JobState::Failed
            },
            rows: failed,
        });
    }
    // Send initial "Queued" state immediately so UI shows the downloads right away
    if !queued.is_empty() {
        let _ = send_user_event(&user, DownloadEvent::Progress(queued.clone())).await;
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: queued,
        });
    }
    if !dismissed.is_empty() {
        ledger.record(JobEvent::Dismiss(dismissed));
    }

    match watcher {
        Watcher::Joined(reservation) => {
            info!(
                "Added {} downloads to running batch {}",
                enqueued.len(),
                batch.owner.batch_id
            );
            let slots = (enqueued.into_iter())
                .map(|(at, n, q)| {
                    let (alternates, used, max_sources) = pool.sources_of(at);
                    AddedSlot {
                        source: q.source,
                        filename: q.item,
                        transfer_id: q.id,
                        alternates,
                        used,
                        max_sources,
                        sent: std::mem::take(&mut sent[at]),
                        job: slot(n),
                        expected_duration_s: expected_durations
                            .get(&n)
                            .copied()
                            .or(picked[at].1.duration),
                    }
                })
                .collect();
            let lost = deliver(reservation, slots, &backend, &batch).await;
            if !lost.is_empty() {
                let rows = stopped_rows(&lost, &batch);
                let _ = send_user_event(&user, DownloadEvent::Progress(rows.clone())).await;
                ledger.record(JobEvent::Slots {
                    state: JobState::Failed,
                    rows,
                });
            }
        }
        Watcher::Own if enqueued.is_empty() && batch.inbox.close_if_idle() => {}
        // Starts empty when nothing was enqueued but another request joined
        // the batch while this one was enqueueing.
        Watcher::Own => {
            info!(
                "Started monitoring downloads: {:?}",
                enqueued.iter().map(|(_, _, d)| &d.item).collect::<Vec<_>>()
            );
            // The monitor's slots follow `enqueued`, and so do their sources.
            let pool = SourcePool::resumed(
                (enqueued.iter())
                    .map(|(at, _, _)| pool.sources_of(*at))
                    .collect(),
            );
            let transfers = (enqueued.iter())
                .map(|(at, n, q)| WatchedTransfer {
                    sent: std::mem::take(&mut sent[*at]),
                    expected_duration_s: expected_durations
                        .get(n)
                        .copied()
                        .or(picked[*at].1.duration),
                    ..WatchedTransfer::enqueued(q, slot(*n))
                })
                .collect();
            let target = batch.target.clone();
            spawn_monitor(
                &ctx,
                DownloadMonitor::for_user(transfers, target, batch, ledger).with_failover(pool),
            )
            .await;
        }
    }

    if let Some(failure) = unstored {
        return Err(failure);
    }
    if let Some(e) = error {
        return Err(queue_failed(&e));
    }
    if let Some(failure) = refusal {
        return Err(failure);
    }
    Ok(results)
}

/// Registers `ctx`'s user task synchronously before spawning and runs `monitor` with an RAII
/// drop guard so panics never leak `active_tasks`.
pub(crate) async fn spawn_monitor(ctx: &UserCtx, mut monitor: DownloadMonitor) {
    let guard = crate::globals::UserTaskGuard::acquire(ctx.id()).await;
    tokio::spawn(async move {
        let _guard = guard;
        monitor.run(&Registry).await;
    });
}

/// Deletes `files`, a job's own downloaded files, and prunes the folders
/// they leave empty up to `base`; a file already gone still has its folder
/// pruned, or, when that folder is gone too, the nearest folder above it that
/// is left. Nothing but these files is deleted: a folder may hold other
/// downloads. A file whose folder (or nearest folder left) is not inside
/// `base`, symlinks resolved, is never touched: it is not a download. The
/// paths it could not delete, with the OS error: a file gone already is one,
/// with `NotFound`.
pub(crate) async fn discard_files(
    files: &[PathBuf],
    base: &Path,
) -> Vec<(PathBuf, std::io::Error)> {
    discard_files_with_stamps(files, base, None).await
}

/// Copy-only imports retain their sources until the ledger commits. Check
/// the original file at removal, after any wait for the import or commit.
pub(crate) async fn discard_files_with_stamps(
    files: &[PathBuf],
    base: &Path,
    stamps: Option<&HashMap<PathBuf, FileStamp>>,
) -> Vec<(PathBuf, std::io::Error)> {
    let mut failed = Vec::new();
    let real_base = match tokio::fs::canonicalize(base).await {
        Ok(real) => real,
        Err(e) => {
            let kind = e.kind();
            return files
                .iter()
                .map(|f| (f.clone(), std::io::Error::new(kind, e.to_string())))
                .collect();
        }
    };
    for file in files {
        let folder = match download_in(file, &real_base).await {
            Ok(Download::At { folder, name }) => {
                let path = folder.join(&name);
                let removed = if let Some(stamps) = stamps {
                    let original = stamps.get(file).copied();
                    tokio::task::spawn_blocking(move || {
                        check_unchanged(&path, original)?;
                        std::fs::remove_file(path)
                    })
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::other(e)))
                } else {
                    tokio::fs::remove_file(path).await
                };
                if let Err(e) = removed {
                    let gone = e.kind() == std::io::ErrorKind::NotFound;
                    failed.push((file.clone(), e));
                    if !gone {
                        continue;
                    }
                }
                folder
            }
            Ok(Download::FolderGone { gone, nearest }) => {
                failed.push((file.clone(), gone));
                nearest
            }
            Err(e) => {
                failed.push((file.clone(), e));
                continue;
            }
        };
        if let Err(e) = crate::server_fns::cleanup_empty_ancestors(&folder, &real_base).await {
            failed.push((folder, e));
        }
    }
    failed
}

fn check_unchanged(path: &Path, original: Option<FileStamp>) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    match original.is_some() && FileStamp::from_metadata(&metadata) == original {
        true => Ok(()),
        false => Err(std::io::Error::other("Download changed before cleanup")),
    }
}

/// Which of `files` `discard_files_with_stamps` would delete now.
pub(crate) async fn discardable(
    files: &[PathBuf],
    base: &Path,
    stamps: &HashMap<PathBuf, FileStamp>,
) -> Vec<PathBuf> {
    let Ok(real_base) = tokio::fs::canonicalize(base).await else {
        return vec![];
    };
    let mut found = Vec::new();
    for file in files {
        let Ok(Download::At { folder, name }) = download_in(file, &real_base).await else {
            continue;
        };
        let original = stamps.get(file).copied();
        let unchanged =
            tokio::task::spawn_blocking(move || check_unchanged(&folder.join(name), original));
        if matches!(unchanged.await, Ok(Ok(()))) {
            found.push(file.clone());
        }
    }
    found
}

/// Where a download is on disk.
enum Download {
    /// The real path of its folder, and its name.
    At {
        folder: PathBuf,
        name: std::ffi::OsString,
    },
    /// Its folder is gone (`gone`, `NotFound`); `nearest` is the real path of the nearest
    /// folder above it that is left.
    FolderGone {
        gone: std::io::Error,
        nearest: PathBuf,
    },
}

/// Where `file`, a download, is: refused unless the real path of its folder,
/// or of the nearest folder above it left when that one is gone, is
/// `real_base` or inside it, and the name is a plain one.
async fn download_in(file: &Path, real_base: &Path) -> std::io::Result<Download> {
    let outside = || {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("not inside the download folder {}", real_base.display()),
        )
    };
    let (Some(parent), Some(name)) = (file.parent(), file.file_name()) else {
        return Err(outside());
    };
    let inside = |real: PathBuf| match real.starts_with(real_base) {
        true => Ok(real),
        false => Err(outside()),
    };
    let gone = match tokio::fs::canonicalize(parent).await {
        Ok(folder) => {
            return Ok(Download::At {
                folder: inside(folder)?,
                name: name.to_os_string(),
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => e,
        Err(e) => return Err(e),
    };
    for above in parent.ancestors().skip(1) {
        match tokio::fs::canonicalize(above).await {
            // A file already gone under a folder outside the download folder is gone all the
            // same; nothing is pruned there.
            Ok(nearest) => {
                return match nearest.starts_with(real_base) {
                    true => Ok(Download::FolderGone { gone, nearest }),
                    false => Err(gone),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Err(gone)
}

/// The search's groups without the picked files, best score first, empty
/// groups dropped.
pub(crate) fn alternates_from(
    groups: &[DownloadableGroup],
    picked: &[DownloadableItem],
) -> Vec<DownloadableGroup> {
    let mut left: Vec<DownloadableGroup> = groups
        .iter()
        .map(|group| DownloadableGroup {
            items: group
                .items
                .iter()
                .filter(|item| {
                    !picked
                        .iter()
                        .any(|p| p.id == item.id && p.source == item.source)
                })
                .cloned()
                .collect(),
            ..group.clone()
        })
        .filter(|group| !group.items.is_empty())
        .collect();
    left.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    left
}

#[cfg(test)]
mod tests {
    use super::test_support::{ctx_of, own_ctx};
    use super::*;
    use crate::auth::UserId;
    use crate::ledger::{DuplicateRule, JobKind, NewJob};
    use crate::server_fns::download::failover::MAX_SOURCES_PER_TRACK;
    use crate::server_fns::download::test_support::{
        batch, group, item, key, ScriptedOutcome, StubBackend,
    };
    use crate::services::DEFAULT_DOWNLOAD_BACKEND;
    use crate::transfer_registry::TransferRegistry;
    use shared::download::DownloadQuery;
    use shared::failure::{Cause, Service};
    use soulbeet::error::SoulseekError;

    /// A new batch importing into `target` in `running`'s import mode.
    fn new_batch_beside(running: &BatchRef, target: PathBuf) -> NewBatch {
        NewBatch {
            batch_id: uuid::Uuid::new_v4().to_string(),
            label: "Come Over".to_string(),
            album: None,
            backend: running.backend.clone(),
            target,
            import_mode: running.import_mode,
            duplicates: DuplicateRule::Guarded,
            verify_policy: VerifyPolicy::Standard,
        }
    }

    /// Job `j1` asking for `items` as slots 0..n, with `alternates`.
    fn acquisition(
        items: Vec<DownloadableItem>,
        alternates: Vec<DownloadableGroup>,
    ) -> Acquisition {
        Acquisition {
            job: "j1".into(),
            items: numbered(items),
            alternates,
            max_sources: MAX_SOURCES_PER_TRACK,
        }
    }

    fn new_batch(label: &str) -> NewBatch {
        NewBatch {
            batch_id: uuid::Uuid::new_v4().to_string(),
            label: label.to_string(),
            album: None,
            backend: DEFAULT_DOWNLOAD_BACKEND.to_string(),
            target: PathBuf::from("/music"),
            import_mode: ImportMode::Singleton,
            duplicates: DuplicateRule::Guarded,
            verify_policy: VerifyPolicy::Standard,
        }
    }

    #[test]
    fn a_fresh_batch_carries_its_duplicates_rule() {
        let running = batch("Come Over");
        let ctx = ctx_of(&running);
        for rule in [DuplicateRule::Guarded, DuplicateRule::Skip] {
            let fresh = NewBatch {
                duplicates: rule.clone(),
                ..new_batch("Come Over")
            };
            assert_eq!(fresh.owned_by(&ctx).duplicates, rule);
        }
    }

    #[tokio::test]
    async fn discarding_deletes_only_the_jobs_files_and_names_what_it_could_not_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("dl");
        let file = base.join("X [1f2e3d4c]/01.flac");
        // An album folder slskd's default layout shares with another download of the same
        // remote folder name: that download's file and the album's cover stay.
        let album = base.join("Come Over");
        let others = album.join("05 - Other Song.flac");
        let gone = base.join("Z [3d4c5b6a]/01.flac");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"x").unwrap();
        std::fs::create_dir_all(&album).unwrap();
        for name in ["07.flac", "08.flac", "cover.jpg"] {
            std::fs::write(album.join(name), b"x").unwrap();
        }
        std::fs::write(&others, b"x").unwrap();
        std::fs::create_dir_all(gone.parent().unwrap()).unwrap();

        let files = [
            file.clone(),
            album.join("07.flac"),
            album.join("08.flac"),
            gone.clone(),
        ];
        let failed: Vec<(PathBuf, String)> = (discard_files(&files, &base).await.into_iter())
            .map(|(path, e)| (path, e.to_string()))
            .collect();

        assert_eq!(
            failed,
            vec![(
                gone.clone(),
                "No such file or directory (os error 2)".to_string()
            )]
        );
        assert!(!file.exists() && !file.parent().unwrap().exists());
        assert!(!album.join("07.flac").exists() && !album.join("08.flac").exists());
        assert!(others.exists() && album.join("cover.jpg").exists());
        assert!(
            !gone.parent().unwrap().exists(),
            "a gone file's empty folder is pruned"
        );
        assert!(base.exists());
    }

    #[tokio::test]
    async fn discarding_a_file_whose_folder_is_gone_prunes_the_nearest_folder_left() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("dl");
        // The album's disc folder is gone; the album folder is left, empty.
        let album = base.join("Y [2e3d4c5b]");
        let file = album.join("CD1/01.flac");
        std::fs::create_dir_all(&album).unwrap();
        // Outside the download folder, an empty folder above a gone one stays.
        let library = tmp.path().join("music/bob");
        let outside = library.join("Gone/01.flac");
        std::fs::create_dir_all(&library).unwrap();

        let failed: Vec<(PathBuf, std::io::ErrorKind)> =
            (discard_files(&[file.clone(), outside.clone()], &base)
                .await
                .into_iter())
            .map(|(path, e)| (path, e.kind()))
            .collect();

        assert_eq!(
            failed,
            vec![
                (file, std::io::ErrorKind::NotFound),
                (outside, std::io::ErrorKind::NotFound)
            ]
        );
        assert!(!album.exists(), "the empty album folder is pruned");
        assert!(base.exists() && library.exists());
    }

    #[tokio::test]
    async fn discarding_never_deletes_a_file_outside_the_download_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("dl");
        let library = tmp.path().join("music/bob/Album");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&library).unwrap();
        std::fs::write(library.join("01.flac"), b"bob's").unwrap();
        std::os::unix::fs::symlink(&library, base.join("Linked")).unwrap();

        let files = [
            library.join("01.flac"),
            base.join("../music/bob/Album/01.flac"),
            base.join("Linked/01.flac"),
        ];
        let failed = discard_files(&files, &base).await;

        assert_eq!(
            failed
                .iter()
                .map(|(p, e)| (p.clone(), e.kind()))
                .collect::<Vec<_>>(),
            files
                .iter()
                .map(|f| (f.clone(), std::io::ErrorKind::PermissionDenied))
                .collect::<Vec<_>>()
        );
        assert!(library.join("01.flac").exists());
    }

    #[test]
    fn manual_label_is_the_shared_album_else_the_first_title() {
        let same_album = vec![item("p", "One", "1.flac"), item("p", "Two", "2.flac")];
        assert_eq!(manual_batch_label(&same_album), "Come Over");

        let mut mixed = same_album.clone();
        mixed[1].album = "Other".to_string();
        assert_eq!(manual_batch_label(&mixed), "One");

        let mut no_album = same_album;
        for i in &mut no_album {
            i.album = " ".to_string();
        }
        assert_eq!(manual_batch_label(&no_album), "One");
    }

    #[tokio::test]
    async fn a_request_dropped_mid_enqueue_still_hands_its_transfers_over() {
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let (reached, release) = stub.hold_downloads();
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "p", "1.flac")], &running);
        let fresh = new_batch_beside(&running, running.target.clone());
        let items = vec![item("p", "One", "1.flac"), item("p", "Two", "2.flac")];

        // The handler is dropped while slskd is still answering the enqueue,
        // as when the client disconnects.
        let ctx = ctx_of(&running);
        let handler = tokio::spawn(async move {
            enqueue_and_watch(
                &Ledger::recording().0,
                &ctx,
                backend,
                fresh,
                acquisition(items, Vec::new()),
            )
            .await
        });
        reached.notified().await;
        handler.abort();
        assert!(handler.await.unwrap_err().is_cancelled());
        release.notify_one();

        let delivered = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let slots = running.inbox.take();
                if !slots.is_empty() {
                    break slots;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the enqueued transfer never reached the running batch");
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].filename, "2.flac");
        assert_eq!(delivered[0].transfer_id, "t-2.flac");
    }

    #[tokio::test]
    async fn a_request_that_joins_a_running_batch_hands_over_its_alternates() {
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "01.flac")], &running);
        let fresh = new_batch_beside(&running, running.target.clone());
        let rest = vec![group(
            "peer_b",
            vec![item("peer_b", "Two", "b/02.flac")],
            0.8,
        )];

        enqueue_and_watch(
            &Ledger::recording().0,
            &ctx_of(&running),
            backend,
            fresh,
            acquisition(
                vec![
                    item("peer_a", "One", "01.flac"),
                    item("peer_a", "Two", "02.flac"),
                ],
                rest,
            ),
        )
        .await
        .unwrap();

        let slots = running.inbox.take();
        assert_eq!(slots.len(), 1);
        assert_eq!(
            (slots[0].filename.as_str(), slots[0].alternates.clone()),
            ("02.flac", vec![item("peer_b", "Two", "b/02.flac")])
        );
    }

    #[tokio::test]
    async fn a_file_its_source_refuses_is_sent_from_the_next_source_of_its_slot() {
        // The picked peer left before its file was asked for; the next one has it.
        let stub = StubBackend::new(vec![ScriptedOutcome::Rejected, ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = own_ctx();
        let mut rx = get_or_create_user_channel(&ctx.id()).await.subscribe();
        let fresh = new_batch("Come Over");
        let rest = vec![group(
            "peer_b",
            vec![item("peer_b", "One", "b/01.flac")],
            0.8,
        )];

        let results = enqueue_and_watch(
            &ledger,
            &ctx,
            backend,
            fresh,
            acquisition(vec![item("peer_a", "One", "a/01.flac")], rest),
        )
        .await
        .unwrap();

        let answered: Vec<(&str, &str, &EnqueueStatus)> = (results.iter())
            .map(|q| (q.source.as_str(), q.item.as_str(), &q.status))
            .collect();
        assert_eq!(
            answered,
            vec![("peer_b", "b/01.flac", &EnqueueStatus::Enqueued)]
        );
        let requests = stub.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(stub.destinations()[0], stub.destinations()[1]);
        // The refusal ends the first source's attempt with the slot still downloading, the next
        // source is stored before it is sent, and its row is the slot's.
        let rows = |rows: Vec<DownloadProgress>| -> Vec<String> {
            (rows.iter())
                .map(|r| {
                    let code = r.failure.as_ref().map_or("-", |f| f.code.as_str());
                    format!("{}:{}:{code}", r.source, r.item)
                })
                .collect()
        };
        let steps: Vec<String> = (recorded.events().into_iter())
            .map(|e| match e {
                JobEvent::Enqueued { .. } => "enqueued".to_string(),
                JobEvent::Slots { state, rows: r } => format!("{state:?} {:?}", rows(r)),
                JobEvent::Attempt {
                    slot,
                    candidate: Some(c),
                    request: Some(request),
                } => format!(
                    "attempt {} {}:{} in the second request: {}",
                    slot.slot,
                    c.source,
                    c.id,
                    request == requests[1]
                ),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            steps,
            vec![
                "enqueued".to_string(),
                r#"Downloading ["peer_a:a/01.flac:peer_offline"]"#.to_string(),
                "attempt 0 peer_b:b/01.flac in the second request: true".to_string(),
                r#"Downloading ["peer_b:b/01.flac:-"]"#.to_string(),
            ]
        );
        // The user sees the file coming from the next source, never the refusal.
        let shown: Vec<(String, bool)> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|e| match e {
                DownloadEvent::Progress(rows) => Some(rows),
                _ => None,
            })
            .flatten()
            .map(|r| (r.source, r.failure.is_some()))
            .collect();
        assert_eq!(shown, vec![("peer_b".to_string(), false)]);
    }

    #[tokio::test]
    async fn a_busy_source_is_left_for_the_next_one_and_only_the_last_one_is_told_as_busy() {
        let send = |script, others: Vec<DownloadableGroup>| async move {
            let stub = StubBackend::new(script);
            let backend: Arc<dyn DownloadBackend> = stub.clone();
            let picked = vec![item("peer_a", "One", "a/01.flac")];
            let results = enqueue_and_watch(
                &Ledger::recording().0,
                &own_ctx(),
                backend,
                new_batch("Come Over"),
                acquisition(picked, others),
            )
            .await;
            (results, stub.requests().len())
        };
        let one = item("peer_b", "One", "b/01.flac");
        let (results, sends) = send(
            vec![ScriptedOutcome::Busy, ScriptedOutcome::Enqueued],
            vec![group("peer_b", vec![one], 0.8)],
        )
        .await;
        let results = results.unwrap();
        assert_eq!(
            (results[0].source.as_str(), &results[0].status, sends),
            ("peer_b", &EnqueueStatus::Enqueued, 2)
        );

        let (alone, sends) = send(vec![ScriptedOutcome::Busy], Vec::new()).await;
        let status = alone.unwrap().remove(0).status;
        let failure = failed_reason(&status).unwrap();
        assert_eq!(
            (failure.code, failure.retry, sends),
            (
                FailureCode::TransferRejectedPeerBusy,
                RetryAdvice::SameSourceLater,
                1
            )
        );
    }

    #[tokio::test]
    async fn a_refused_file_of_a_joining_request_reaches_the_running_batch_with_its_budget() {
        let stub = StubBackend::new(vec![
            ScriptedOutcome::Rejected,
            ScriptedOutcome::Rejected,
            ScriptedOutcome::Enqueued,
        ]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "01.flac")], &running);
        let fresh = new_batch_beside(&running, running.target.clone());
        let two = |peer: &str| item(peer, "Two", &format!("{}/02.flac", &peer[5..]));
        let rest = vec![
            group("peer_b", vec![two("peer_b")], 0.9),
            group("peer_c", vec![two("peer_c")], 0.8),
            group("peer_d", vec![two("peer_d")], 0.7),
        ];

        enqueue_and_watch(
            &Ledger::recording().0,
            &ctx_of(&running),
            backend,
            fresh,
            acquisition(
                vec![
                    item("peer_a", "One", "01.flac"),
                    item("peer_a", "Two", "02.flac"),
                ],
                rest,
            ),
        )
        .await
        .unwrap();

        // 02.flac and peer_b's copy were refused: peer_c's is the slot's third source.
        let slots = running.inbox.take();
        assert_eq!(slots.len(), 1);
        let slot = &slots[0];
        assert_eq!(
            (slot.source.as_str(), slot.filename.as_str(), slot.used),
            ("peer_c", "c/02.flac", 3)
        );
        assert_eq!(
            (slot.alternates.clone(), slot.max_sources),
            (vec![two("peer_d")], MAX_SOURCES_PER_TRACK)
        );
        let sent: Vec<&str> = (slot.sent.iter())
            .map(|s| s.candidate.id.as_str())
            .collect();
        assert_eq!(sent, vec!["b/02.flac", "c/02.flac"]);
        assert_eq!(
            slot.job,
            JobSlot {
                job: "j1".into(),
                slot: 1
            }
        );
    }

    #[tokio::test]
    async fn a_request_only_for_files_downloading_elsewhere_fails_as_another_folder() {
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "01.flac")], &running);
        let fresh = new_batch_beside(&running, PathBuf::from("/other-library"));
        let got = enqueue_and_watch(
            &Ledger::recording().0,
            &ctx_of(&running),
            backend,
            fresh,
            acquisition(vec![item("peer_a", "One", "01.flac")], Vec::new()),
        )
        .await;
        assert_eq!(got.unwrap_err(), another_folder(RetryAdvice::NotRetryable));
        assert!(stub.destinations().is_empty());
    }

    #[tokio::test]
    async fn a_failed_backend_call_is_the_requests_failure() {
        let backend: Arc<dyn DownloadBackend> =
            StubBackend::new(vec![ScriptedOutcome::TransportError]);
        let f = enqueue_and_watch(
            &Ledger::recording().0,
            &own_ctx(),
            backend,
            new_batch("X"),
            acquisition(vec![item("peer_a", "One", "01.flac")], Vec::new()),
        )
        .await
        .unwrap_err();
        let e = SoulseekError::InvalidResponse(
            "batch enqueue response: expected value at line 1 column 1 (body 20 bytes)".into(),
        );
        assert_eq!(
            (f.code, f.stage, f.message),
            (
                FailureCode::BackendResponseUnreadable,
                Stage::Enqueue,
                format!("Download queue failed: {e}")
            )
        );
    }

    #[tokio::test]
    async fn failed_rows_reach_the_users_channel_stamped_with_batch_and_backend() {
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![ScriptedOutcome::Rejected]);
        let ctx = own_ctx();
        let fresh = new_batch("Come Over");
        let batch_id = fresh.batch_id.clone();
        let mut rx = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let results = enqueue_and_watch(
            &Ledger::recording().0,
            &ctx,
            backend,
            fresh,
            acquisition(vec![item("peer_a", "One", "01.flac")], Vec::new()),
        )
        .await
        .unwrap();
        assert!(matches!(results[0].status, EnqueueStatus::Failed(_)));
        let Ok(DownloadEvent::Progress(rows)) = rx.try_recv() else {
            panic!("no row sent")
        };
        assert_eq!(
            (rows[0].batch_id.as_deref(), rows[0].backend.as_deref()),
            (Some(batch_id.as_str()), Some(DEFAULT_DOWNLOAD_BACKEND))
        );
        assert_eq!(
            rows[0].failure.as_ref().map(|f| f.code),
            Some(FailureCode::PeerOffline)
        );
    }

    #[test]
    fn a_hand_picked_download_keeps_the_other_sources_of_its_search() {
        let groups = vec![
            group(
                "peer_a",
                vec![
                    item("peer_a", "One", "a/01.flac"),
                    item("peer_a", "Two", "a/02.flac"),
                ],
                0.6,
            ),
            group("peer_b", vec![item("peer_b", "One", "b/01.flac")], 0.9),
            group("peer_c", vec![item("peer_c", "Two", "c/02.flac")], 0.4),
        ];
        let picked = vec![
            item("peer_a", "One", "a/01.flac"),
            item("peer_a", "Two", "a/02.flac"),
            item("peer_c", "Two", "c/02.flac"),
        ];
        let left = alternates_from(&groups, &picked);
        assert_eq!(
            left.iter()
                .map(|g| (g.source.as_str(), g.items.len()))
                .collect::<Vec<_>>(),
            vec![("peer_b", 1)]
        );
    }

    /// Each row's slot and failure.
    type SlotRows = Vec<(Option<JobSlot>, Option<Failure>)>;

    /// The Slots events of `events`: their state, and each row's slot and failure.
    fn slot_events(events: Vec<JobEvent>) -> Vec<(JobState, SlotRows)> {
        events
            .into_iter()
            .filter_map(|e| match e {
                JobEvent::Slots { state, rows } => Some((
                    state,
                    rows.into_iter().map(|r| (r.job, r.failure)).collect(),
                )),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn cancellation_during_enqueue_ends_unaccepted_slots_as_cancelled() {
        let (ledger, mut recorded) = Ledger::recording();
        let backend =
            StubBackend::new(vec![ScriptedOutcome::Rejected, ScriptedOutcome::Unanswered]);
        let (reached, release) = backend.hold_downloads();
        let job = uuid::Uuid::new_v4().to_string();
        let mut asked = acquisition(
            vec![
                item("peer", "One", "01.flac"),
                item("peer", "Two", "02.flac"),
            ],
            vec![],
        );
        asked.job = job.clone();
        let registry = TransferRegistry::global();
        let run = tokio::spawn(async move {
            enqueue_and_watch(&ledger, &own_ctx(), backend, new_batch("Album"), asked).await
        });
        reached.notified().await;
        registry.cancel_job(&job);
        release.notify_one();
        run.await.unwrap().unwrap();
        registry.reopen_job(&job);
        let events = slot_events(recorded.events());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, JobState::Cancelled);
        assert_eq!(events[0].1.len(), 2);
        for (_, failure) in &events[0].1 {
            assert_eq!(
                failure.as_ref().unwrap().code,
                FailureCode::TransferCancelled
            );
        }
    }

    #[tokio::test]
    async fn a_failed_file_of_a_request_is_recorded_on_its_slot() {
        let (ledger, mut recorded) = Ledger::recording();
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![ScriptedOutcome::Rejected]);
        enqueue_and_watch(
            &ledger,
            &own_ctx(),
            backend,
            new_batch("Come Over"),
            Acquisition {
                job: "j1".into(),
                items: vec![(0, item("peer_a", "One", "01.flac"))],
                alternates: vec![],
                max_sources: MAX_SOURCES_PER_TRACK,
            },
        )
        .await
        .unwrap();
        let failed: Vec<(JobState, Vec<Option<FailureCode>>)> = slot_events(recorded.events())
            .into_iter()
            .map(|(state, rows)| {
                (
                    state,
                    rows.into_iter().map(|(_, f)| f.map(|f| f.code)).collect(),
                )
            })
            .collect();
        assert_eq!(
            failed,
            vec![(JobState::Failed, vec![Some(FailureCode::PeerOffline)])]
        );
    }

    #[tokio::test]
    async fn files_a_request_got_no_answer_for_fail_their_slots() {
        // The backend call fails: both slots fail with the request's own failure.
        let (ledger, mut recorded) = Ledger::recording();
        let backend: Arc<dyn DownloadBackend> =
            StubBackend::new(vec![ScriptedOutcome::TransportError]);
        let returned = enqueue_and_watch(
            &ledger,
            &own_ctx(),
            backend,
            new_batch("Come Over"),
            Acquisition {
                job: "j1".into(),
                items: vec![
                    (0, item("peer_a", "One", "01.flac")),
                    (1, item("peer_a", "Two", "02.flac")),
                ],
                alternates: vec![],
                max_sources: MAX_SOURCES_PER_TRACK,
            },
        )
        .await
        .unwrap_err();
        let slot = |n| {
            Some(JobSlot {
                job: "j1".into(),
                slot: n,
            })
        };
        assert_eq!(
            slot_events(recorded.events()),
            vec![(
                JobState::Failed,
                vec![(slot(0), Some(returned.clone())), (slot(1), Some(returned))]
            )]
        );

        // The same user downloads the only file into another folder.
        let (ledger, mut recorded) = Ledger::recording();
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "01.flac")], &running);
        let fresh = new_batch_beside(&running, PathBuf::from("/elsewhere"));
        let refused = enqueue_and_watch(
            &ledger,
            &ctx_of(&running),
            backend,
            fresh,
            Acquisition {
                job: "j2".into(),
                items: vec![(0, item("peer_a", "One", "01.flac"))],
                alternates: vec![],
                max_sources: MAX_SOURCES_PER_TRACK,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(refused, another_folder(RetryAdvice::NotRetryable));
        assert_eq!(
            slot_events(recorded.events()),
            vec![(
                JobState::Failed,
                vec![(
                    Some(JobSlot {
                        job: "j2".into(),
                        slot: 0
                    }),
                    Some(another_folder(RetryAdvice::OtherSource))
                )]
            )]
        );
        assert!(stub.destinations().is_empty());
    }

    #[tokio::test]
    async fn a_request_whose_enqueue_fails_ends_its_job() {
        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Queued,
                    search_id: None,
                    picked: vec![],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        let items = vec![
            (0, item("peer_a", "One", "01.flac")),
            (1, item("peer_a", "Two", "02.flac")),
        ];
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: items.clone(),
        });
        let backend: Arc<dyn DownloadBackend> =
            StubBackend::new(vec![ScriptedOutcome::TransportError]);
        enqueue_and_watch(
            &ledger,
            &own_ctx(),
            backend,
            new_batch("Come Over"),
            Acquisition {
                job: "j1".into(),
                items,
                alternates: vec![],
                max_sources: MAX_SOURCES_PER_TRACK,
            },
        )
        .await
        .unwrap_err();
        ledger.settled().await;
        // Terminal, so Task 12's `unfinished` never returns it.
        assert_eq!(
            crate::ledger::store::job_state(&db, "j1").await,
            Some(JobState::Failed)
        );
    }

    #[tokio::test]
    async fn a_file_another_batch_already_downloads_dismisses_its_slot_and_names_that_batch() {
        let (ledger, mut recorded) = Ledger::recording();
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "01.flac")], &running);
        let fresh = new_batch_beside(&running, running.target.clone());
        enqueue_and_watch(
            &ledger,
            &ctx_of(&running),
            backend,
            fresh,
            Acquisition {
                job: "j2".into(),
                items: vec![
                    (0, item("peer_a", "One", "01.flac")),
                    (1, item("peer_a", "Two", "02.flac")),
                ],
                alternates: vec![],
                max_sources: MAX_SOURCES_PER_TRACK,
            },
        )
        .await
        .unwrap();
        let events = recorded.events();
        assert!(events.contains(&JobEvent::Dismiss(vec![JobSlot {
            job: "j2".into(),
            slot: 0
        }])));
        assert!(events.contains(&JobEvent::Enqueued {
            job: "j2".into(),
            monitor_batch_id: running.owner.batch_id.clone(),
            batch_label: "Come Over".into(),
            request: stub.requests()[0].clone(),
            transfer_policy: Some(Box::new(TransferPolicy {
                verify_policy: running.verify_policy,
                duplicates: running.duplicates.clone(),
                expected_durations: HashMap::new(),
            })),
        }));
        assert_eq!(
            running
                .inbox
                .take()
                .iter()
                .map(|s| s.job.clone())
                .collect::<Vec<_>>(),
            vec![JobSlot {
                job: "j2".into(),
                slot: 1
            }]
        );
    }

    #[tokio::test]
    async fn a_folder_that_cannot_be_created_is_an_unwritable_target() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("music");
        std::fs::write(&file, b"").unwrap();
        let folder = Folder {
            id: "f1".into(),
            user_id: "user-a".into(),
            name: "Music".into(),
            path: file.join("Come Over").to_string_lossy().into_owned(),
        };
        let f = prepare_target(&folder).await.unwrap_err();
        let os = std::io::Error::from_raw_os_error(20); // ENOTDIR: "Not a directory (os error 20)"
        assert_eq!(
            (f.code, f.stage, f.retry, f.message),
            (
                FailureCode::ImportTargetUnwritable,
                Stage::Import,
                RetryAdvice::NotRetryable,
                format!("Failed to create target directory: {os}")
            )
        );
        assert_eq!(
            f.cause,
            Some(Cause::new(Service::Filesystem, None, os.to_string()))
        );
    }

    #[tokio::test]
    async fn the_batch_is_recorded_before_the_backend_hears_of_a_file() {
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let (reached, release) = stub.hold_downloads();
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        // Joining a running batch, so no monitor starts.
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "p", "1.flac")], &running);
        let fresh = new_batch_beside(&running, running.target.clone());
        let (ledger, mut recorded) = Ledger::recording();
        let ctx = ctx_of(&running);
        let request = tokio::spawn(async move {
            let items = vec![item("p", "One", "1.flac"), item("p", "Two", "2.flac")];
            enqueue_and_watch_with_durations(
                &ledger,
                &ctx,
                backend,
                fresh,
                acquisition(items, vec![]),
                HashMap::from([(0, 240), (1, 45)]),
            )
            .await
        });

        reached.notified().await;
        let enqueued = JobEvent::Enqueued {
            job: "j1".into(),
            monitor_batch_id: running.owner.batch_id.clone(),
            batch_label: running.label.clone(),
            request: stub.requests()[0].clone(),
            transfer_policy: Some(Box::new(TransferPolicy {
                verify_policy: running.verify_policy,
                duplicates: running.duplicates.clone(),
                expected_durations: HashMap::from([(0, 240), (1, 45)]),
            })),
        };
        assert_eq!(recorded.events(), vec![enqueued]);
        release.notify_one();
        request.await.unwrap().unwrap();
        // 2.flac is queued; 1.flac, which the running batch downloads, is dismissed.
        let after: Vec<Option<JobState>> = recorded
            .events()
            .into_iter()
            .map(|e| match e {
                JobEvent::Slots { state, .. } => Some(state),
                JobEvent::Dismiss(_) => None,
                other => panic!("only rows follow the send: {other:?}"),
            })
            .collect();
        assert_eq!(after, vec![Some(JobState::Downloading), None]);
    }

    #[tokio::test]
    async fn a_request_whose_batch_the_ledger_cannot_store_sends_nothing_and_fails() {
        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let picked = numbered(vec![item("peer_a", "One", "01.flac")]);
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Queued,
                    search_id: None,
                    picked: picked.clone(),
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        sqlx::query(
            "CREATE TRIGGER refuse_batches BEFORE UPDATE OF monitor_batch_id ON jobs \
             BEGIN SELECT RAISE(ABORT, 'this test refuses the write'); END",
        )
        .execute(&db)
        .await
        .unwrap();
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();

        let f = enqueue_and_watch(
            &ledger,
            &own_ctx(),
            backend.clone(),
            new_batch("Come Over"),
            Acquisition {
                job: "j1".into(),
                items: picked,
                alternates: vec![],
                max_sources: MAX_SOURCES_PER_TRACK,
            },
        )
        .await
        .unwrap_err();

        assert_eq!(
            (f.code, f.stage, f.message.as_str()),
            (
                FailureCode::SettingsUnreadable,
                Stage::Enqueue,
                "Soulbeet's database is unavailable"
            )
        );
        assert!(stub.destinations().is_empty(), "a file was sent unstored");
        assert!(TransferRegistry::global()
            .may_adopt(&key(&backend, "peer_a", "01.flac"), &batch("Y").owner));
    }

    #[tokio::test]
    async fn the_backend_hears_of_a_file_only_once_its_batch_is_stored() {
        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Queued,
                    search_id: None,
                    picked: numbered(vec![
                        item("p", "Zero", "slow/0.flac"),
                        item("p", "One", "slow/1.flac"),
                    ]),
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let (reached, release) = stub.hold_downloads();
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        // Joining a running batch, so no monitor starts.
        let running = batch("Come Over");
        TransferRegistry::global().claim(&[key(&backend, "p", "slow/0.flac")], &running);
        let fresh = new_batch_beside(&running, running.target.clone());
        // A slow writer: the pool's one connection is taken until the test lets it go.
        let busy = db.acquire().await.unwrap();
        let ctx = ctx_of(&running);
        let request = tokio::spawn({
            let ledger = ledger.clone();
            async move {
                let items = vec![
                    item("p", "Zero", "slow/0.flac"),
                    item("p", "One", "slow/1.flac"),
                ];
                enqueue_and_watch(&ledger, &ctx, backend, fresh, acquisition(items, vec![])).await
            }
        });

        let early = tokio::time::timeout(std::time::Duration::from_millis(300), reached.notified());
        assert!(
            early.await.is_err(),
            "the backend heard of the file before its batch was stored"
        );
        drop(busy);
        reached.notified().await;
        let stored: Option<String> =
            sqlx::query_scalar("SELECT monitor_batch_id FROM jobs WHERE id = 'j1'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(stored, Some(running.owner.batch_id.clone()));
        release.notify_one();
        request.await.unwrap().unwrap();
    }

    #[test]
    fn catalog_expected_durations_maps_album_and_single_track_durations() {
        let track = |id: &str, title: &str, duration: Option<&str>| shared::metadata::Track {
            id: id.into(),
            title: title.into(),
            artist: "Kowloon".into(),
            album_id: Some("rel-1".into()),
            album_title: Some("Come Over".into()),
            release_date: None,
            duration: duration.map(str::to_string),
            mbid: None,
            release_mbid: None,
            key: None,
            disc: None,
            position: None,
        };

        // Album query: overrides peer `None` (AirDC++) and lying `30s` preview durations,
        // matches accented/punctuation/stem titles, and leaves tracks without catalog duration empty.
        let album_query = DownloadQuery::new(vec![
            track("t1", "Wake Up", Some("04:05")),
            track("t2", "Café Don't Stop", Some("03:20")),
            track("t3", "Mystery Interlude", None),
        ]);
        let mut lying_preview = item("peer_a", "Wake Up", "01 - Wake Up.flac");
        lying_preview.duration = Some(30);
        let mut airdcpp_none = item("peer_a", "", "02 Cafe Dont Stop.flac");
        airdcpp_none.duration = None;
        let mut no_catalog_dur = item("peer_a", "Mystery Interlude", "03 - Mystery Interlude.flac");
        no_catalog_dur.duration = Some(95);

        let picked = numbered(vec![lying_preview, airdcpp_none, no_catalog_dur]);
        let map = catalog_expected_durations(&picked, &album_query);
        assert_eq!(map.get(&0), Some(&245));
        assert_eq!(map.get(&1), Some(&200));
        assert_eq!(map.get(&2), None);

        // Single-track query: maps catalog duration regardless of peer filename/title quirks.
        let single_query = DownloadQuery::new(vec![track("t1", "Wake Up", Some("04:05"))]);
        let mut single_item = item("peer_a", "Something Slightly Different", "track.flac");
        single_item.duration = None;
        let single_map = catalog_expected_durations(&numbered(vec![single_item]), &single_query);
        assert_eq!(single_map.get(&0), Some(&245));
    }

    #[tokio::test]
    async fn enqueue_and_watch_with_policy_respects_lossy_fallback_in_failover_pool() {
        let (ledger, _recorded) = Ledger::recording();
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued, ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();

        let make_mp3_alt = |source: &str, id: &str| {
            let mut alt = item(source, "Two", id);
            alt.quality = "320kbps MP3".into();
            alt.facts.extension = Some("mp3".into());
            alt.facts.bitrate_kbps = Some(320);
            alt
        };

        // Joining a running batch so no monitor starts and we can inspect AddedSlot::alternates.
        let running_never = batch("Lossy Never");
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "n/01.flac")], &running_never);
        let fresh_never = new_batch_beside(&running_never, running_never.target.clone());
        let alts_never = vec![group(
            "peer_mp3",
            vec![make_mp3_alt("peer_mp3", "m/02.mp3")],
            0.7,
        )];
        let items_never = vec![
            item("peer_a", "One", "n/01.flac"),
            item("peer_a", "Two", "n/02.flac"),
        ];
        enqueue_and_watch_with_policy(
            &ledger,
            &ctx_of(&running_never),
            backend.clone(),
            fresh_never,
            acquisition(items_never, alts_never.clone()),
            HashMap::from([(1, 245)]),
            LossyFallback::Never,
        )
        .await
        .unwrap();
        let joined_never = running_never.inbox.take();
        assert_eq!(joined_never.len(), 1);
        assert_eq!(joined_never[0].expected_duration_s, Some(245));
        assert!(
            joined_never[0].alternates.is_empty(),
            "LossyFallback::Never must exclude lossy failover alternates for a FLAC track"
        );

        let running_auto = batch("Lossy Auto");
        TransferRegistry::global().claim(&[key(&backend, "peer_a", "a/01.flac")], &running_auto);
        let fresh_auto = new_batch_beside(&running_auto, running_auto.target.clone());
        let items_auto = vec![
            item("peer_a", "One", "a/01.flac"),
            item("peer_a", "Two", "a/02.flac"),
        ];
        enqueue_and_watch_with_policy(
            &ledger,
            &ctx_of(&running_auto),
            backend,
            fresh_auto,
            acquisition(items_auto, alts_never),
            HashMap::new(),
            LossyFallback::Auto,
        )
        .await
        .unwrap();
        let joined_auto = running_auto.inbox.take();
        assert_eq!(joined_auto.len(), 1);
        assert_eq!(joined_auto[0].alternates.len(), 1);
        assert_eq!(joined_auto[0].alternates[0].source, "peer_mp3");
    }
}
