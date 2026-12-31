//! Startup: every job the ledger holds unfinished picks up where Soulful stopped.
//! Each slot resumes by its own state, since a job is only at its earliest
//! slot: downloads slskd still has are watched again, interrupted imports run
//! again, kept imports keep their Retry, queued files are enqueued again
//! into their job's batch (a new one when it had none) and auto-downloads
//! still searching search again.

use crate::auth::{UserCtx, UserId};
use crate::config::CONFIG;
use crate::core::acquire::{
    alternates_from, backend_of, catalog_expected_durations, discard_files_with_stamps,
    enqueue_and_watch_with_durations, fail_job, manual_batch_label, run_search, spawn_monitor,
    Acquisition, AutoRun, NewBatch, RequestBatch,
};
use crate::core::jobs::runner::{spawn_drive, ACQUIRE};
use crate::core::sources::{server_restarted_search, view, RECENT_FAILURES_SECS};
use crate::core::{backend_unavailable, database_failure, sources};
use crate::globals::{get_or_create_user_channel, send_user_event};
use crate::import_queue::{ImportHandle, ImportJob, ImportQueue, IMPORT_QUEUE};
use crate::ledger::store::{self, SlotRecord, StoredSearch, Unfinished, UnfinishedJob};
use crate::ledger::{
    DuplicateRule, JobEvent, JobState, Ledger, NewSearch, StoredImport, TransferPolicy, LEDGER,
};
use crate::models::folder::Folder;
use crate::server_fns::download::enqueue::{already_running, held_failure, transfer_key};
use crate::server_fns::download::failover::{alternates_for, SourcePool, MAX_SOURCES_PER_TRACK};
use crate::server_fns::download::monitor::{
    cancelled_on_request, source_changed, verify_with_stamp_for_cleanup, DownloadMonitor,
    FileStamp, WatchedTransfer,
};
use crate::server_fns::download::process::{
    find_on_disk, import_job, resolve_on_disk, unresolved_row, Downloaded, ResolvedSlot,
};
use crate::server_fns::download::utils::{FileId, Unresolved};
use crate::services::{BackendCache, Backends, Registry, DEFAULT_DOWNLOAD_BACKEND};
use crate::transfer_registry::{BatchRef, InboxReservation, TransferOwner, TransferRegistry};
use async_trait::async_trait;
use shared::download::{
    AskedAlbum, DownloadEvent, DownloadProgress, DownloadQuery, DownloadState, DownloadableGroup,
    DownloadableItem, JobSlot,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use soulbeet::{DownloadBackend, ImportMode};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tracing::{debug, info, warn};

/// A transfer Soulful watched before it stopped is gone from the backend whose texts name
/// `service`.
pub(crate) fn transfer_lost(service: &str) -> Failure {
    Failure::new(
        FailureCode::ServerRestarted,
        Stage::Transfer,
        RetryAdvice::SameSourceLater,
        format!("Soulbeet restarted and {service} no longer has this download"),
    )
}

/// The service a lost slot's text names: its pick's backend's, else its row's, else the default
/// backend's, which every row stored before rows named their backend came from.
fn lost_from(record: &SlotRecord) -> &str {
    let backend = current_pick(record)
        .map(|pick| pick.backend.as_str())
        .or_else(|| record.row.as_ref()?.backend.as_deref())
        .unwrap_or(DEFAULT_DOWNLOAD_BACKEND);
    shared::backends::service(backend)
}

/// An import Soulful ran when it stopped has no files left to import (D10).
pub(crate) fn import_lost() -> Failure {
    Failure::new(
        FailureCode::ServerRestarted,
        Stage::Import,
        RetryAdvice::NotRetryable,
        "Soulbeet restarted during this import and the downloaded files are gone",
    )
}

/// Imports recorded before file identities were saved cannot safely resume by path.
pub(crate) fn unconfirmed_import() -> Failure {
    Failure::new(
        FailureCode::ServerRestarted,
        Stage::Import,
        RetryAdvice::NeedsUser,
        "The original download could not be confirmed after restart. Check your library and download any missing tracks again.",
    )
}

/// The candidate `record`'s current pick started at: the attempts before it are an earlier
/// pick's.
fn current_pick(record: &SlotRecord) -> Option<&DownloadableItem> {
    let first = record.pick_n.saturating_sub(1) as usize;
    record.attempts.get(first)?.as_ref()
}

/// Earlier jobs and picks interrupted before their first send have no saved policy.
/// Match those picks as at enqueue: the first slot can be any track on an album.
fn resume_policy(job: &mut UnfinishedJob, search: Option<&StoredSearch>) -> TransferPolicy {
    job.transfer_policy.take().unwrap_or_else(|| {
        let picked: Vec<_> = job
            .slots
            .iter()
            .filter_map(|record| Some((record.slot, current_pick(record)?.clone())))
            .collect();
        let query = search
            .map(|s| &s.query)
            .filter(|query| !query.tracks.is_empty())
            .unwrap_or(&job.wanted);
        TransferPolicy {
            verify_policy: soulbeet::VerifyPolicy::Standard,
            duplicates: DuplicateRule::for_job(job.origin, job.options.as_ref()),
            expected_durations: catalog_expected_durations(&picked, query),
        }
    })
}

/// The sources each slot of `job` may use: its own for an MCP job (D7), the web UI's otherwise.
fn max_sources(job: &UnfinishedJob) -> usize {
    (job.options.as_ref()).map_or(MAX_SOURCES_PER_TRACK, |o| o.max_sources as usize)
}

/// The row `slot` shows, its `job` set: its last one, or before it had one a
/// queued row of its current pick.
fn shown_row(slot: &JobSlot, record: &SlotRecord) -> Option<DownloadProgress> {
    let row = record.row.clone().or_else(|| {
        let item = current_pick(record)?;
        Some(DownloadProgress::queued(
            item.id.clone(),
            item.source.clone(),
            item.id.clone(),
            item.size.unwrap_or(0),
        ))
    })?;
    Some(row.with_job(slot.clone()))
}

/// Whether `row` is a transfer of `item`: its file from its source.
fn is_from(row: &DownloadProgress, item: &DownloadableItem) -> bool {
    row.source == item.source && row.item == item.id
}

/// The transfer of `item` that `backend` made in the request `request`: what
/// a send Soulful stopped during left. A record of the same file from the
/// same source made in another request is another download's. None when it
/// holds none or cannot be asked.
async fn sent(
    backend: &Arc<dyn DownloadBackend>,
    item: &DownloadableItem,
    request: &str,
) -> Option<DownloadProgress> {
    let listed = match backend
        .get_downloads_for(std::slice::from_ref(&item.source))
        .await
    {
        Ok(listed) => listed,
        Err(e) => {
            debug!(
                "Could not ask {} for the transfers from {}: {e}",
                backend.name(),
                item.source
            );
            return None;
        }
    };
    // One request sends a file once.
    listed
        .into_iter()
        .find(|t| is_from(t, item) && t.request.as_deref() == Some(request))
}

/// Keep the identity read during verification. The file at this path can be
/// replaced while other transfers are being recovered.
type VerifiedSlot = (ResolvedSlot, FileStamp);

/// The downloading slots of one monitor batch, checked against the backend.
/// Every transfer, path and row carries the JobSlot its slot was given.
#[derive(Default)]
pub(crate) struct Resumed {
    /// Transfers the backend still has, finished ones included (a monitor hands each off on its
    /// first poll), or could not be asked about (the monitor's own unreadable-list deadline
    /// decides those).
    pub watch: Vec<WatchedTransfer>,
    /// Verified files of the batch on disk, with the path found: the transfers the backend no
    /// longer lists, whatever their last row said, whose file is in the batch folder (or
    /// anywhere in the download folder for an adopted one), and the queued files found in the
    /// batch folder.
    pub finished: Vec<VerifiedSlot>,
    /// transfer_lost rows for a transfer neither the backend nor the disk has, and
    /// unresolved_row for a missing finished file, or the verifier's failure.
    pub failed: Vec<DownloadProgress>,
    /// Rows of the slots whose failover had enqueued their next source when Soulful stopped:
    /// that transfer is the slot's now.
    pub rebound: Vec<DownloadProgress>,
    /// (source, transfer id) of the transfers those slots left, to stop.
    pub abandon: Vec<(String, String)>,
    /// Queued slots found on disk, including rejected files. Never resend a failed pick.
    pub on_disk: Vec<JobSlot>,
}

impl Resumed {
    /// A vanished backend row is not evidence that the file is complete. Both
    /// singleton and album handoffs must receive only verified files.
    async fn finish(
        &mut self,
        file: ResolvedSlot,
        batch: &BatchRef,
        base: &Path,
        expected_duration_s: Option<u32>,
    ) {
        match verify_with_stamp_for_cleanup(
            file.path.clone(),
            batch.verify_policy,
            expected_duration_s,
        )
        .await
        {
            Ok(stamp) => self.finished.push((file, stamp)),
            Err((failure, stamp)) => {
                if let Some(stamp) = stamp {
                    let stamps = HashMap::from([(file.path.clone(), stamp)]);
                    for (path, error) in
                        discard_files_with_stamps(&[file.path], base, Some(&stamps)).await
                    {
                        warn!(
                            "Could not discard rejected download {}: {error}",
                            path.display()
                        );
                    }
                }
                self.failed.push(file.row.failed_with(failure));
            }
        }
    }
}

/// A transfer the backend no longer lists, to look for on disk: its row and
/// the batch folder it was enqueued into (None for an adopted one).
struct Lookup {
    row: DownloadProgress,
    destination: Option<String>,
    expected_duration_s: Option<u32>,
}

/// Checks each downloading slot of `batch` against `backend`. A slot's
/// current transfer is its last row's, unless its newest attempt names
/// another source the backend holds a transfer of the file from in the
/// request that attempt was sent in: a failover records its next source and
/// request before it enqueues it. Its last attempt says whether it was
/// adopted. `base` is the download folder.
///
/// `queued` are queued slots of the batch's jobs whose file the backend does
/// not hold: one slskd finished and cleared while Soulful was down is in the
/// batch folder already. They are looked for there once, without the waits
/// of resolve_on_disk, which give a file the backend just reported finished
/// time to show through a mount: Soulful was down, so nothing just finished.
pub(crate) async fn resume_downloads(
    backend: &Arc<dyn DownloadBackend>,
    base: &Path,
    batch: &BatchRef,
    slots: Vec<(JobSlot, SlotRecord)>,
    queued: Vec<(JobSlot, SlotRecord)>,
    wanted_durations: &HashMap<JobSlot, u32>,
) -> Resumed {
    let mut resumed = Resumed::default();
    let mut unlisted = Vec::new();
    let expected = |slot: &JobSlot, record: &SlotRecord| {
        wanted_durations
            .get(slot)
            .copied()
            .or_else(|| current_pick(record).and_then(|pick| pick.duration))
    };
    for (slot, record) in slots {
        let expected_duration_s = expected(&slot, &record);
        // A slot is downloading only once a row put it there.
        let Some(row) = record.row else {
            continue;
        };
        let mut row = row.with_job(slot.clone());
        if let (Some(Some(next)), Some(request)) = (record.attempts.last(), &record.sent_in) {
            if !is_from(&row, next) {
                if let Some(transfer) = sent(backend, next, request).await {
                    resumed.abandon.push((row.source.clone(), row.id.clone()));
                    row = batch.mark(transfer).with_job(slot.clone());
                    resumed.rebound.push(row.clone());
                }
            }
        }
        let adopted = matches!(record.attempts.last(), Some(None));
        let watched = WatchedTransfer {
            source: row.source.clone(),
            filename: row.item.clone(),
            transfer_id: row.id.clone(),
            job: slot.clone(),
            adopted,
            sent: Vec::new(),
            expected_duration_s,
        };
        let destination = (!adopted).then(|| batch.destination.clone());
        match backend.get_download(&row.source, &row.id).await {
            Ok(Some(_)) => resumed.watch.push(watched),
            Err(e) => {
                debug!(
                    "Could not ask {} about transfer {}: {e}",
                    backend.name(),
                    row.id
                );
                resumed.watch.push(watched);
            }
            // A handoff removed the record before the import was queued, or
            // slskd dropped the record of a transfer that finished while
            // Soulful was down: the file says which.
            Ok(None) => unlisted.push(Lookup {
                row,
                destination,
                expected_duration_s,
            }),
        }
    }

    let claimed = Mutex::new(HashSet::new());
    let found = look_on_disk(&unlisted, base, &claimed).await;
    for (lookup, path) in unlisted.into_iter().zip(found) {
        match path {
            Ok(path) => {
                let file = ResolvedSlot {
                    row: lookup.row,
                    path,
                    destination: lookup.destination,
                };
                resumed
                    .finish(file, batch, base, lookup.expected_duration_s)
                    .await;
            }
            Err(why) if lookup.row.state == DownloadState::Completed => {
                resumed.failed.push(unresolved_row(lookup.row, base, why))
            }
            Err(_) => {
                let lost = transfer_lost(shared::backends::service(&batch.backend));
                resumed.failed.push(lookup.row.failed_with(lost))
            }
        }
    }
    for (slot, record) in queued {
        let Some(row) = shown_row(&slot, &record) else {
            continue;
        };
        let destination = batch.destination.clone();
        if let Ok(path) = find_on_disk(&row.item, base, Some(&destination), &claimed) {
            let expected_duration_s = expected(&slot, &record);
            resumed.on_disk.push(slot);
            let file = ResolvedSlot {
                row: batch.mark(row),
                path,
                destination: Some(destination),
            };
            resumed.finish(file, batch, base, expected_duration_s).await;
        }
    }
    resumed
}

/// Looks for each lookup's file on disk at once, no file found twice.
async fn look_on_disk(
    lookups: &[Lookup],
    base: &Path,
    claimed: &Mutex<HashSet<FileId>>,
) -> Vec<Result<PathBuf, Unresolved>> {
    futures::future::join_all(
        lookups
            .iter()
            .map(|l| resolve_on_disk(&l.row.item, base, l.destination.as_deref(), claimed)),
    )
    .await
}

/// What reconciliation starts.
#[async_trait]
pub(crate) trait Resume: Send + Sync {
    /// Where the backends the unfinished jobs ran on are looked up.
    fn backends(&self) -> &dyn Backends;
    /// Watches `transfers` for `batch`, failing slots over from `pool`, and
    /// the files requests deliver to its inbox; an album batch imports
    /// `found`, its files already finished, with them once every slot has
    /// settled.
    async fn watch(
        &self,
        ctx: &UserCtx,
        batch: BatchRef,
        transfers: Vec<WatchedTransfer>,
        pool: SourcePool,
        found: Vec<VerifiedSlot>,
    );
    /// Enqueues `acquisition`'s files into `batch` and watches them.
    async fn enqueue(
        &self,
        ctx: &UserCtx,
        backend: Arc<dyn DownloadBackend>,
        batch: RequestBatch,
        acquisition: Acquisition,
        expected_durations: HashMap<u32, u32>,
    );
    /// Runs the auto-download pipeline of `run`'s job.
    async fn search(&self, ctx: UserCtx, folder: Folder, query: DownloadQuery, run: AutoRun);
    /// Takes `ctx`'s MCP job `job` on with the job runner.
    async fn drive(&self, ctx: &UserCtx, job: String);
    /// Marks job `job` cancelled in the transfer registry (D9), so every monitor stops its slots.
    fn cancel_job(&self, job: &str);
}

/// The server's: its configured backends, real monitors, enqueues and searches.
struct Live;

#[async_trait]
impl Resume for Live {
    fn backends(&self) -> &dyn Backends {
        &Registry
    }

    async fn watch(
        &self,
        ctx: &UserCtx,
        batch: BatchRef,
        transfers: Vec<WatchedTransfer>,
        pool: SourcePool,
        found: Vec<VerifiedSlot>,
    ) {
        let _ = get_or_create_user_channel(&ctx.id()).await;
        let target = batch.target.clone();
        let monitor = DownloadMonitor::for_user(transfers, target, batch, LEDGER.clone());
        spawn_monitor(ctx, monitor.with_failover(pool).with_found(found)).await;
    }

    async fn enqueue(
        &self,
        ctx: &UserCtx,
        backend: Arc<dyn DownloadBackend>,
        batch: RequestBatch,
        acquisition: Acquisition,
        expected_durations: HashMap<u32, u32>,
    ) {
        let job = acquisition.job.clone();
        // Its failures are recorded on the job's slots.
        if let Err(failure) = enqueue_and_watch_with_durations(
            &LEDGER,
            ctx,
            backend,
            batch,
            acquisition,
            expected_durations,
        )
        .await
        {
            info!("Resumed job {job} could not enqueue: {}", failure.message);
        }
    }

    async fn search(&self, ctx: UserCtx, folder: Folder, query: DownloadQuery, run: AutoRun) {
        let usable = async {
            let lossy = crate::core::settings::get(&ctx).await?.lossy_fallback;
            sources::usable_backends(lossy).await
        };
        match usable.await {
            Ok(backends) => {
                tokio::spawn(run_search(
                    LEDGER.clone(),
                    ctx,
                    folder,
                    query,
                    backends,
                    &Registry,
                    run,
                ));
            }
            Err(failure) => fail_job(&LEDGER, &ctx, &run, failure).await,
        }
    }

    async fn drive(&self, ctx: &UserCtx, job: String) {
        spawn_drive(ACQUIRE.clone(), ctx.clone(), job);
    }

    fn cancel_job(&self, job: &str) {
        TransferRegistry::global().cancel_job(job);
    }
}

/// Shows `rows` (each with its slot) to `user` and records them Failed.
async fn fail_rows(ledger: &Ledger, user: &UserId, rows: Vec<DownloadProgress>) {
    end_rows(ledger, user, JobState::Failed, rows).await;
}

/// Fails the row each of `slots` shows with `failure`.
async fn fail_slots(
    ledger: &Ledger,
    user: &UserId,
    slots: &[(JobSlot, SlotRecord)],
    failure: &Failure,
) {
    let rows = (slots.iter())
        .filter_map(|(slot, record)| shown_row(slot, record))
        .map(|row| row.failed_with(failure.clone()))
        .collect();
    fail_rows(ledger, user, rows).await;
}

/// Shows `rows` (each with its slot) to `user` and records them in `state`.
async fn end_rows(ledger: &Ledger, user: &UserId, state: JobState, rows: Vec<DownloadProgress>) {
    if rows.is_empty() {
        return;
    }
    send_user_event(user, DownloadEvent::Progress(rows.clone())).await;
    ledger.record(JobEvent::Slots { state, rows });
}

/// One stored import the slots of unfinished jobs share, with their rows.
struct Interrupted {
    user: UserId,
    import: StoredImport,
    rows: Vec<DownloadProgress>,
}

/// Adds `row` to the import its slot shares with other slots, so each
/// import is run or kept once.
fn share(
    imports: &mut Vec<Interrupted>,
    user: &UserId,
    import: StoredImport,
    row: DownloadProgress,
) {
    match imports
        .iter_mut()
        // Different selections can share the same album directory.
        .find(|i| &i.user == user && i.import == import)
    {
        Some(shared) => shared.rows.push(row),
        None => imports.push(Interrupted {
            user: user.clone(),
            import,
            rows: vec![row],
        }),
    }
}

/// The downloading slots of one monitor batch, with each slot's pool entry.
struct Downloads {
    ctx: UserCtx,
    batch: BatchRef,
    slots: Vec<(JobSlot, SlotRecord)>,
    /// The queued slots of jobs whose files went into this batch that the
    /// backend does not hold, by job: each is looked for in the batch folder,
    /// and the others are sent again into this batch.
    queued: Vec<Queued>,
    pools: HashMap<JobSlot, (Vec<DownloadableItem>, usize, usize)>,
    /// Wanted track duration per selected slot, preferred over
    /// peer-reported candidate duration during post-download truncation checks.
    wanted_durations: HashMap<JobSlot, u32>,
}

impl Downloads {
    /// Adds `slot`, its pool entry being the alternates of its current pick
    /// among `candidates` it has not tried, the sources that pick used, and
    /// the `max_sources` it may use.
    fn add(
        &mut self,
        slot: JobSlot,
        record: SlotRecord,
        candidates: &[DownloadableGroup],
        max_sources: usize,
        wanted_duration_s: Option<u32>,
    ) {
        let tried: Vec<DownloadableItem> = record.attempts.iter().flatten().cloned().collect();
        let alternates = match current_pick(&record) {
            Some(first) => alternates_for(first, &alternates_from(candidates, &tried)),
            None => Vec::new(),
        };
        let earlier = record.pick_n.saturating_sub(1) as usize;
        let used = record.attempts.len().saturating_sub(earlier);
        self.pools
            .insert(slot.clone(), (alternates, used, max_sources));
        if let Some(dur) = wanted_duration_s.filter(|&s| s > 0) {
            self.wanted_durations.insert(slot.clone(), dur);
        }
        self.slots.push((slot, record));
    }
}

/// The monitor batch `batch_id` of `job`'s user on `backend` among
/// `downloads`, added with `label` when it is not there yet: an MCP job's,
/// and a lossy-only backend's, skips what the library has.
fn batch_of<'a>(
    downloads: &'a mut Vec<Downloads>,
    job: &UnfinishedJob,
    policy: &TransferPolicy,
    batch_id: &str,
    label: &str,
    album: Option<AskedAlbum>,
    backend: &str,
) -> &'a mut Downloads {
    let user = job.ctx.id();
    let at = match downloads.iter().position(|d| {
        d.batch.owner.user_id == user
            && d.batch.owner.batch_id == batch_id
            && d.batch.backend == backend
    }) {
        Some(at) => at,
        None => {
            let batch = BatchRef::new(
                TransferOwner {
                    user_id: user,
                    batch_id: batch_id.to_string(),
                },
                label.to_string(),
                PathBuf::from(&job.folder.path),
                job.import_mode,
                backend.to_string(),
            );
            downloads.push(Downloads {
                ctx: job.ctx.clone(),
                queued: Vec::new(),
                batch: batch
                    .with_album(album)
                    .with_duplicates(
                        policy
                            .duplicates
                            .clone()
                            .for_delivery(shared::backends::delivery(backend)),
                    )
                    .with_verify_policy(policy.verify_policy),
                slots: Vec::new(),
                pools: HashMap::new(),
                wanted_durations: HashMap::new(),
            });
            downloads.len() - 1
        }
    };
    &mut downloads[at]
}

/// The queued slots of one job, by their first source.
struct Queued {
    job: UnfinishedJob,
    policy: TransferPolicy,
    /// The backend its slots' current picks are on.
    backend: String,
    slots: Vec<(JobSlot, SlotRecord)>,
    candidates: Vec<DownloadableGroup>,
}

/// The stored search `id` of `user`, None when it is gone or unreadable.
async fn stored_search(db: &SqlitePool, id: &str, user: &UserId) -> Option<StoredSearch> {
    store::search_of(db, id, user).await.unwrap_or_else(|e| {
        warn!("Could not read search {id} to resume its job: {e}");
        None
    })
}

/// The jobs some of whose slots' stored state cannot be read.
fn partly_unreadable(slots: &[(JobSlot, sqlx::Error)]) -> HashSet<String> {
    slots.iter().map(|(slot, _)| slot.job.clone()).collect()
}

/// Why `job` ends without resuming when it is queued with no slot to resume: the stored state
/// of its files cannot be read (it is one of `partly_unreadable`), or it stopped before it had
/// files. None for any other job.
fn queued_without_files(
    job: &UnfinishedJob,
    partly_unreadable: &HashSet<String>,
) -> Option<&'static str> {
    if job.state != JobState::Queued || !job.slots.is_empty() {
        return None;
    }
    Some(match partly_unreadable.contains(&job.id) {
        true => "the stored state of its files cannot be read",
        false => "it stopped before it had files to download",
    })
}

/// Ends `job` failed at `stage`: Soulful stopped where nothing can pick it up again, `why`.
fn end_interrupted(ledger: &Ledger, job: &str, stage: Stage, why: &str) {
    warn!("Ending job {job}, which cannot resume: {why}");
    ledger.record(JobEvent::Ended {
        job: job.to_string(),
        state: JobState::Failed,
        failure: Some(Failure::new(
            FailureCode::ServerRestarted,
            stage,
            RetryAdvice::SameSourceLater,
            format!("Soulbeet restarted and could not resume this job: {why}"),
        )),
    });
}

/// Runs a searching job's pipeline again under a new UI batch id: from the
/// candidates its search stored while that search is live and has them, else
/// searching again, after renewing the search when it is gone or expired.
async fn resume_search(
    ledger: &Ledger,
    resume: &dyn Resume,
    mut job: UnfinishedJob,
    search_id: String,
    search: Option<StoredSearch>,
    now: i64,
) {
    if let Some(search) = search.as_ref().filter(|s| s.query.album == job.wanted.album) {
        if job.wanted.tracks.is_empty() {
            job.wanted.tracks = search.query.tracks.clone();
        }
    }
    let live = search.and_then(|s| sources::live_search(Some(s), now).ok());
    let run = AutoRun {
        batch_id: uuid::Uuid::new_v4().to_string(),
        job: job.id,
        search_id: search_id.clone(),
        import_mode: job.import_mode,
        found: live
            .as_ref()
            .and_then(|s| s.candidates.clone())
            .filter(|groups| !groups.is_empty()),
    };
    if live.is_none() {
        let renewed = ledger
            .record_search(NewSearch {
                id: search_id,
                user: job.ctx.id(),
                backend: None,
                query: job.wanted.clone(),
                spec: None,
            })
            .await;
        if let Err(e) = renewed {
            let failure = database_failure(Stage::SourceSearch, e);
            return fail_job(ledger, &job.ctx, &run, failure).await;
        }
    }
    resume.search(job.ctx, job.folder, job.wanted, run).await;
}

/// The unfinished jobs, read before Soulful serves a request, so no job a
/// request makes is taken for one left over. None when they cannot be read.
pub(crate) async fn read_unfinished(db: &SqlitePool) -> Option<Unfinished> {
    match store::unfinished(db).await {
        Ok(unfinished) => Some(unfinished),
        Err(e) => {
            warn!("Could not read the unfinished jobs to resume them: {e}");
            None
        }
    }
}

/// `resume_unfinished` of the jobs unfinished now.
#[cfg(test)]
pub(crate) async fn reconcile_in(
    db: &SqlitePool,
    ledger: &Ledger,
    queue: &ImportQueue,
    resume: &dyn Resume,
    download_base: &Path,
) {
    if let Some(unfinished) = read_unfinished(db).await {
        resume_unfinished(db, ledger, queue, resume, download_base, unfinished).await;
    }
}

/// Resumes every job of `unfinished`, each slot by its state; indexing
/// slots and jobs waiting for a source choice are left to the index runner
/// and the prune. An MCP job searching, or queued with nothing sent, goes to
/// the job runner. A job or slot whose stored state cannot be read ends
/// failed, and so does a job stopped before it had a search to resume or a
/// slot to download. First the MCP searches the restart cut off end, failed.
pub(crate) async fn resume_unfinished(
    db: &SqlitePool,
    ledger: &Ledger,
    queue: &ImportQueue,
    resume: &dyn Resume,
    download_base: &Path,
    unfinished: Unfinished,
) {
    let Unfinished {
        jobs,
        unreadable_jobs,
        unreadable_slots,
        cut_searches,
    } = unfinished;
    // D9: the marks a cancel set lived in memory; set again before any job resumes, so every
    // monitor started below stops the slots of a job cancelled before the restart.
    for job in jobs.iter().filter(|job| job.cancel_requested) {
        resume.cancel_job(&job.id);
    }
    for id in cut_searches {
        // The writer logs a write the database refused.
        let _ = (ledger.search_ended(&id, Err((server_restarted_search(), None)))).await;
    }
    for (job, e) in unreadable_jobs {
        end_interrupted(
            ledger,
            &job,
            Stage::Input,
            &format!("its stored state cannot be read: {e}"),
        );
    }
    let partly_unreadable = partly_unreadable(&unreadable_slots);
    if !unreadable_slots.is_empty() {
        for (slot, e) in &unreadable_slots {
            warn!("Ending {slot:?}, whose stored state cannot be read: {e}");
        }
        let slots = unreadable_slots.into_iter().map(|(slot, _)| slot).collect();
        ledger.record(JobEvent::Unreadable(slots));
    }
    if jobs.is_empty() {
        return;
    }
    info!("Resuming {} unfinished jobs", jobs.len());

    let now = chrono::Utc::now().timestamp();
    // Read once: an MCP job's failover passes flagged sources over (D5). Unread, no source can be
    // told flagged, so an MCP job resumes with its current transfers and no other source.
    let failures = match store::recent_failures(db, now - RECENT_FAILURES_SECS).await {
        Ok(failures) => Some(failures),
        Err(e) => {
            warn!("Could not read the sources' recent failures to resume jobs: {e}");
            None
        }
    };
    let mut kept = Vec::new();
    let mut importing = Vec::new();
    let mut downloads: Vec<Downloads> = Vec::new();
    let mut queued = Vec::new();
    for mut job in jobs {
        let user = job.ctx.id();
        if job.legacy_upgrade && matches!(job.state, JobState::Queued | JobState::Downloading) {
            end_interrupted(
                ledger,
                &job.id,
                Stage::Verify,
                "we couldn't confirm which copy to replace. Please try the upgrade again",
            );
            continue;
        }
        let search = match &job.search_id {
            Some(id) => stored_search(db, id, &user).await,
            None => None,
        };
        let mcp = job.origin.uses_job_runner();
        if job.state == JobState::Searching {
            // Every job searching is made with its search.
            match job.search_id.clone() {
                Some(_) if mcp => resume.drive(&job.ctx, job.id).await,
                Some(search_id) => resume_search(ledger, resume, job, search_id, search, now).await,
                None => end_interrupted(
                    ledger,
                    &job.id,
                    Stage::SourceSearch,
                    "it is searching without a search",
                ),
            }
            continue;
        }
        if let Some(why) = queued_without_files(&job, &partly_unreadable) {
            end_interrupted(ledger, &job.id, Stage::Enqueue, why);
            continue;
        }
        // Nothing was sent: the batch is stored before a send and dropped at every pick.
        if mcp && job.state == JobState::Queued && job.monitor_batch_id.is_none() {
            match job.cancel_requested {
                true => ledger.record(JobEvent::Ended {
                    job: job.id,
                    state: JobState::Cancelled,
                    failure: None,
                }),
                false => resume.drive(&job.ctx, job.id).await,
            }
            continue;
        }

        let policy = resume_policy(&mut job, search.as_ref());
        // An MCP job's alternates are its search's candidates as its own view keeps them.
        let candidates = match (search, &job.options, &failures) {
            (Some(search), Some(options), Some(failures)) => {
                let groups = search.candidates.unwrap_or_default();
                let filters = &options.filters;
                view(
                    &search.id,
                    &groups,
                    filters,
                    failures,
                    &job.excluded_sources,
                )
                .automatic_groups()
            }
            (_, Some(_), None) => Vec::new(),
            (search, None, _) => search.and_then(|s| s.candidates).unwrap_or_default(),
            (None, Some(_), Some(_)) => Vec::new(),
        };
        let cap = max_sources(&job);
        let mut waiting = Vec::new();
        for record in std::mem::take(&mut job.slots) {
            let slot = JobSlot {
                job: job.id.clone(),
                slot: record.slot,
            };
            match record.state {
                JobState::NeedsDecision | JobState::Importing => {
                    let Some(row) = shown_row(&slot, &record) else {
                        continue;
                    };
                    match record.import {
                        Some(import) if record.state == JobState::NeedsDecision => {
                            share(&mut kept, &user, import, row)
                        }
                        Some(import) => share(&mut importing, &user, import, row),
                        // Both states store their import with them.
                        None => {
                            let row = row.failed_with(import_lost());
                            fail_rows(ledger, &user, vec![row]).await
                        }
                    }
                }
                JobState::Downloading => {
                    // Its row names the batch that watched it; a job's later
                    // files may have gone to another batch.
                    let named = record.row.as_ref().and_then(|row| {
                        Some((
                            row.batch_id.clone()?,
                            row.batch_label.clone().unwrap_or_default(),
                        ))
                    });
                    let recorded = job
                        .monitor_batch_id
                        .clone()
                        .map(|id| (id, job.batch_label.clone().unwrap_or_default()));
                    // Every send of a pick goes to the pick's backend.
                    let backend = current_pick(&record).map(|pick| pick.backend.clone());
                    let (Some((batch_id, label)), Some(backend)) = (named.or(recorded), backend)
                    else {
                        let lost = transfer_lost(lost_from(&record));
                        fail_slots(ledger, &user, &[(slot, record)], &lost).await;
                        continue;
                    };
                    let wanted_duration_s = policy.expected_durations.get(&record.slot).copied();
                    let album = record.row.as_ref().and_then(|row| row.asked_album.clone());
                    batch_of(
                        &mut downloads,
                        &job,
                        &policy,
                        &batch_id,
                        &label,
                        album,
                        &backend,
                    )
                    .add(slot, record, &candidates, cap, wanted_duration_s);
                }
                JobState::Queued => waiting.push((slot, record)),
                _ => {}
            }
        }
        if waiting.is_empty() {
            continue;
        }
        let picks: Vec<DownloadableItem> = (waiting.iter())
            .filter_map(|(_, record)| current_pick(record).cloned())
            .collect();
        match backend_of(&picks) {
            Ok(backend) => queued.push(Queued {
                backend: backend.to_string(),
                job,
                policy,
                slots: waiting,
                candidates,
            }),
            Err(failure) => fail_slots(ledger, &user, &waiting, &failure).await,
        }
    }

    for Interrupted { user, import, rows } in kept {
        if let Err(refusal) = queue
            .restore(ImportJob::from_stored(import, user.clone()), &rows)
            .await
        {
            let rows = rows
                .into_iter()
                .map(|mut row| {
                    row.retryable = false;
                    row.local_path = None;
                    row.failed_with(refusal.failure.clone())
                })
                .collect();
            fail_rows(ledger, &user, rows).await;
        }
    }
    for Interrupted {
        user,
        mut import,
        rows,
    } in importing
    {
        let original = import.stamps.take();
        let import = ImportJob::from_stored(import, user.clone());
        // A valid recording at the same path can belong to a different
        // download. Keep the saved identities through the queue's final
        // check, including if this process stops again before dispatch.
        let failure = match (original, import.file_stamps().await) {
            (None, _) => unconfirmed_import(),
            (_, None) => import_lost(),
            (Some(original), Some(current)) if !original.is_empty() && original == current => {
                queue.submit_verified(import, original).await;
                continue;
            }
            _ => source_changed(),
        };
        let rows = rows
            .into_iter()
            .map(|row| row.failed_with(failure.clone()))
            .collect();
        fail_rows(ledger, &user, rows).await;
    }

    // A backend that cannot be had fails only the slots of its own batches and jobs.
    let mut backends = BackendCache::new(resume.backends());
    let mut fresh = Vec::new();
    for job in queued {
        let backend = match backends.get(&job.backend).await {
            Ok(backend) => backend,
            Err(e) => {
                let failure = backend_unavailable(Stage::Transfer, &e);
                fail_slots(ledger, &job.job.ctx.id(), &job.slots, &failure).await;
                continue;
            }
        };
        let Some(job) = adopt_sent(ledger, &backend, &mut downloads, job).await else {
            continue;
        };
        // Cancelled before it sent anything: nothing is sent now.
        if job.job.cancel_requested {
            ledger.record(JobEvent::Ended {
                job: job.job.id,
                state: JobState::Cancelled,
                failure: None,
            });
        } else {
            fresh.push((backend, job));
        }
    }
    // adopt_sent joins a job only to a batch on its own backend, so a batch
    // failed here holds no queued job.
    let mut batches = Vec::new();
    for batch in downloads {
        match backends.get(&batch.batch.backend).await {
            Ok(backend) => batches.push((backend, batch)),
            Err(e) => {
                let failure = backend_unavailable(Stage::Transfer, &e);
                fail_slots(ledger, &batch.ctx.id(), &batch.slots, &failure).await;
            }
        }
    }
    // One batch whose files are slow to find on disk holds up no other.
    futures::future::join_all(batches.into_iter().map(|(backend, batch)| {
        resume_batch(ledger, queue, resume, backend, download_base, batch)
    }))
    .await;
    futures::future::join_all(
        fresh
            .into_iter()
            .map(|(backend, job)| enqueue_anew(resume, backend, job)),
    )
    .await;
}

/// Moves the queued slots of `queued`'s job whose file the backend already
/// holds into the job's monitor batch, recording each as downloading, and
/// hands that batch the others: it imports the ones found in its folder with
/// the rest of it and sends the others again, unless the job's user cancelled
/// it, which ends them cancelled. The batch is stored before the backend
/// hears of a file, so a job without one sent nothing: it is given back, to
/// enqueue into a new batch.
async fn adopt_sent(
    ledger: &Ledger,
    backend: &Arc<dyn DownloadBackend>,
    downloads: &mut Vec<Downloads>,
    mut queued: Queued,
) -> Option<Queued> {
    let Some(batch_id) = queued.job.monitor_batch_id.clone() else {
        return Some(queued);
    };
    let label = queued.job.batch_label.clone().unwrap_or_default();
    let mut rest = Vec::new();
    let mut rows = Vec::new();
    let cap = max_sources(&queued.job);
    let files = queued.slots.len();
    for (slot, mut record) in std::mem::take(&mut queued.slots) {
        let held = match (current_pick(&record), &queued.job.request) {
            (Some(first), Some(request)) => sent(backend, first, request).await,
            _ => None,
        };
        let Some(transfer) = held else {
            rest.push((slot, record));
            continue;
        };
        let resumed = batch_of(
            downloads,
            &queued.job,
            &queued.policy,
            &batch_id,
            &label,
            queued.job.wanted.whole_album(files),
            &queued.backend,
        );
        let row = resumed.batch.mark(transfer).with_job(slot.clone());
        rows.push(row.clone());
        record.row = Some(row);
        record.state = JobState::Downloading;
        let wanted_duration_s = queued.policy.expected_durations.get(&record.slot).copied();
        resumed.add(slot, record, &queued.candidates, cap, wanted_duration_s);
    }
    if !rows.is_empty() {
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows,
        });
    }
    if rest.is_empty() {
        return None;
    }
    if queued.job.cancel_requested {
        // Its user cancelled it: what the backend does not hold is not sent again.
        let rows = (rest.iter())
            .filter_map(|(slot, record)| shown_row(slot, record))
            .map(|row| {
                (row.with_state(DownloadState::Cancelled)).with_failure(cancelled_on_request())
            })
            .collect();
        end_rows(ledger, &queued.job.ctx.id(), JobState::Cancelled, rows).await;
        return None;
    }
    queued.slots = rest;
    let album = (queued.slots.iter())
        .find_map(|(_, record)| record.row.as_ref()?.asked_album.clone());
    let resumed = batch_of(
        downloads,
        &queued.job,
        &queued.policy,
        &batch_id,
        &label,
        album,
        &queued.backend,
    );
    for (slot, _) in &queued.slots {
        if let Some(&duration) = queued.policy.expected_durations.get(&slot.slot) {
            resumed.wanted_durations.insert(slot.clone(), duration);
        }
    }
    resumed.queued.push(queued);
    None
}

async fn submit_singleton(
    queue: &ImportQueue,
    batch: &BatchRef,
    base: &Path,
    (file, stamp): VerifiedSlot,
) -> ImportHandle {
    let import = import_job(
        Downloaded::File(file.path),
        vec![file.row],
        &batch.target,
        &batch.owner.user_id,
        &batch.duplicates,
        base,
    );
    queue.submit_verified(import, vec![stamp]).await
}

/// Resumes one monitor batch: fails the transfers slskd lost, watches the
/// rest, and sends again into it the queued files of its jobs that neither
/// slskd nor its folder has. The files of the batch found on disk (finished
/// transfers slskd no longer lists, queued files in its folder) are finished
/// slots of it: a singleton batch imports each now, and an album batch hands
/// them to its monitor. That monitor is the one place the batch is found
/// finished, for its watched slots and the ones sent again alike: it imports
/// the album once every slot settled, or at once when none is left to watch.
/// A transfer a request made since startup now holds is that request's: its
/// slot is dismissed when the request downloads the file into the same
/// folder for the same user, and fails as that request's claim says
/// otherwise.
async fn resume_batch(
    ledger: &Ledger,
    queue: &ImportQueue,
    resume: &dyn Resume,
    backend: Arc<dyn DownloadBackend>,
    download_base: &Path,
    downloads: Downloads,
) {
    let Downloads {
        ctx,
        batch,
        slots,
        queued,
        mut pools,
        wanted_durations,
    } = downloads;
    let user = ctx.id();
    let waiting = queued
        .iter()
        .flat_map(|q| q.slots.iter().cloned())
        .collect();
    let Resumed {
        watch,
        finished,
        failed: lost,
        rebound,
        abandon,
        on_disk,
    } = resume_downloads(
        &backend,
        download_base,
        &batch,
        slots,
        waiting,
        &wanted_durations,
    )
    .await;
    if !rebound.is_empty() {
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: rebound,
        });
    }
    fail_rows(ledger, &user, lost).await;
    // As the failover would have once its next source was enqueued.
    for (source, id) in abandon {
        if let Err(e) = backend.cancel_download(&source, &id, false).await {
            warn!(
                "Failed to cancel abandoned transfer {id} in {}: {e}",
                backend.id()
            );
        }
    }
    let found = match batch.import_mode {
        ImportMode::Album => finished,
        ImportMode::Singleton => {
            for file in finished {
                submit_singleton(queue, &batch, download_base, file).await;
            }
            Vec::new()
        }
    };

    let registry = TransferRegistry::global();
    let mut watched = Vec::new();
    let mut dismissed = Vec::new();
    let mut held = Vec::new();
    for w in watch {
        let claim = registry.claim(
            &[transfer_key(backend.id(), &w.source, &w.filename)],
            &batch,
        );
        if !claim.claimed.is_empty() {
            watched.push(w);
            continue;
        }
        let failure = held_failure(&claim, &batch);
        // Another of the user's batches pursues it, unless this one skips duplicates.
        if failure == already_running() {
            dismissed.push(w.job);
        } else {
            let row = DownloadProgress::failed(w.transfer_id, w.source, w.filename, failure);
            held.push(batch.mark(row).with_job(w.job));
        }
    }
    if !dismissed.is_empty() {
        ledger.record(JobEvent::Dismiss(dismissed));
    }
    fail_rows(ledger, &user, held).await;

    let resend: Vec<Queued> = queued
        .into_iter()
        .filter_map(|mut q| {
            q.slots.retain(|(slot, _)| !on_disk.contains(slot));
            (!q.slots.is_empty()).then_some(q)
        })
        .collect();
    if watched.is_empty() && found.is_empty() && resend.is_empty() {
        return;
    }
    // Held open before the monitor runs, so it cannot finish before the files
    // sent again reach it.
    let joining: Vec<(Queued, InboxReservation)> = resend
        .into_iter()
        .map(|q| {
            let reservation = batch
                .inbox
                .reserve()
                .expect("a batch no monitor watches yet takes files");
            (q, reservation)
        })
        .collect();
    // Every watched transfer is one of the slots given, each with its entry.
    let pool = SourcePool::resumed(
        watched
            .iter()
            .map(|w| {
                pools
                    .remove(&w.job)
                    .unwrap_or_else(|| (Vec::new(), 0, MAX_SOURCES_PER_TRACK))
            })
            .collect(),
    );
    resume
        .watch(&ctx, batch.clone(), watched, pool, found)
        .await;
    futures::future::join_all(joining.into_iter().map(|(q, reservation)| {
        let (job, acquisition, policy) = q.acquisition();
        let into = RequestBatch::Running(batch.clone(), reservation);
        let backend = backend.clone();
        async move {
            resume
                .enqueue(
                    &job.ctx,
                    backend,
                    into,
                    acquisition,
                    policy.expected_durations,
                )
                .await
        }
    }))
    .await;
}

impl Queued {
    /// Its job, and what sending its slots again asks for: each by its current
    /// pick, the search's other candidates standing by as alternates.
    fn acquisition(self) -> (UnfinishedJob, Acquisition, TransferPolicy) {
        let Queued {
            job,
            policy,
            slots,
            candidates,
            ..
        } = self;
        let items: Vec<(u32, DownloadableItem)> = slots
            .iter()
            .filter_map(|(slot, record)| Some((slot.slot, current_pick(record)?.clone())))
            .collect();
        let picked: Vec<DownloadableItem> = items.iter().map(|(_, item)| item.clone()).collect();
        let acquisition = Acquisition {
            job: job.id.clone(),
            alternates: alternates_from(&candidates, &picked),
            items,
            max_sources: max_sources(&job),
        };
        (job, acquisition, policy)
    }
}

/// Enqueues the queued slots of a job that never had a batch into a new one
/// on `backend`, its picks' own, importing in the job's mode.
async fn enqueue_anew(resume: &dyn Resume, backend: Arc<dyn DownloadBackend>, queued: Queued) {
    let id = queued.backend.clone();
    let (job, acquisition, policy) = queued.acquisition();
    let picked: Vec<DownloadableItem> = acquisition
        .items
        .iter()
        .map(|(_, item)| item.clone())
        .collect();
    let duplicates = policy
        .duplicates
        .for_delivery(shared::backends::delivery(&id));
    let fresh = NewBatch {
        batch_id: uuid::Uuid::new_v4().to_string(),
        label: manual_batch_label(&picked),
        album: job.wanted.whole_album(picked.len()),
        backend: id,
        target: PathBuf::from(&job.folder.path),
        import_mode: job.import_mode,
        duplicates,
        verify_policy: policy.verify_policy,
    };
    resume
        .enqueue(
            &job.ctx,
            backend,
            fresh.into(),
            acquisition,
            policy.expected_durations,
        )
        .await;
}

/// Reads the server's unfinished jobs, then resumes them in the background.
/// Awaited before the server takes its first request; a second call (a hot
/// reload of the serve closure) resumes nothing.
pub async fn start() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(unfinished) = read_unfinished(&crate::db::DB).await else {
        return;
    };
    tokio::spawn(resume_unfinished(
        &crate::db::DB,
        &LEDGER,
        &IMPORT_QUEUE,
        &Live,
        CONFIG.download_path(),
        unfinished,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::jobs::runner::{Acquire, MCP_DOWNLOADS_PER_USER};
    use crate::core::jobs::test_support::{
        auto_options, downloading_track_job, downloading_track_job_with, file_of,
        importing_track_job, in_progress, kept_track_job, mcp_track_job, queued_track_jobs,
    };
    use crate::import_queue::test_support::{RecordingDeps, StubImporter};
    use crate::ledger::{
        store, ImportDone, IndexWait, JobKind, JobOptions, NewJob, NewSearch, StoredImport,
        StoredSpec, Transition, SEARCH_KEPT_SECS,
    };
    use crate::server_fns::download::enqueue::file_taken_by_another_download;
    use crate::server_fns::download::test_support::{
        batch, batch_on, group, item, item_on, track, transfer, StubBackend, StubBackends,
    };
    use crate::services::BackendLookupError;
    use shared::download::{DownloadQuery, DownloadState, DownloadableItem, JobSlot};
    use shared::failure::{FailureCode, RetryAdvice, Stage};
    use soulbeet::{DriverChoice, DuplicateRun, ImportedItem};
    use std::sync::Mutex;
    use std::time::Duration;

    fn test_audio(seconds: usize) -> Vec<u8> {
        let samples: Vec<_> = (0..8_000 * seconds)
            .map(|i| if i % 16 < 8 { 0.25 } else { -0.25 })
            .collect();
        soulbeet::verify::encode_test_wav_pcm16(8_000, &samples)
    }

    fn record(
        slot: u32,
        state: JobState,
        row: DownloadProgress,
        attempts: Vec<Option<DownloadableItem>>,
    ) -> SlotRecord {
        SlotRecord {
            slot,
            state,
            row: Some(row),
            import: None,
            attempts,
            sent_in: None,
            pick_n: 1,
        }
    }

    // Paused: resolve_on_disk backs off with tokio::time::sleep.
    #[tokio::test(start_paused = true)]
    async fn a_finished_download_slskd_no_longer_lists_is_imported_from_its_folder() {
        let base = tempfile::tempdir().unwrap();
        let b = batch("Come Over");
        std::fs::create_dir_all(base.path().join(&b.destination)).unwrap();
        std::fs::write(
            base.path().join(&b.destination).join("07 - Wake Up.flac"),
            test_audio(100),
        )
        .unwrap();
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![]);
        let row = transfer(
            "peer_a",
            "music\\Kowloon\\Come Over\\07 - Wake Up.flac",
            "t-07",
            DownloadState::Completed,
        );
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };

        let resumed = resume_downloads(
            &backend,
            base.path(),
            &b,
            vec![(
                slot.clone(),
                record(
                    0,
                    JobState::Downloading,
                    row,
                    vec![Some(item("peer_a", "Wake Up", "07.flac"))],
                ),
            )],
            vec![],
            &HashMap::new(),
        )
        .await;

        assert!(resumed.watch.is_empty() && resumed.failed.is_empty());
        assert_eq!(
            resumed
                .finished
                .iter()
                .map(|(f, _)| f.path.clone())
                .collect::<Vec<_>>(),
            vec![base.path().join(&b.destination).join("07 - Wake Up.flac")]
        );
        let (file, _) = &resumed.finished[0];
        assert_eq!(file.row.job, Some(slot));
    }

    #[test]
    fn a_recovered_preview_replaced_before_cleanup_keeps_the_new_file() {
        let base = tempfile::tempdir().unwrap();
        let b = batch("Come Over");
        let folder = base.path().join(&b.destination);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("01.flac");
        std::fs::write(&path, test_audio(2)).unwrap();
        let row = transfer("peer", "01.flac", "t-01", DownloadState::Completed);
        let file = ResolvedSlot {
            path: path.clone(),
            row: b.mark(row).with_job(slot_of_j1(0)),
            destination: Some(b.destination.clone()),
        };
        let mut resumed = Resumed::default();
        let replacement = test_audio(60);
        let incoming = base.path().join("replacement.flac");
        std::fs::write(&incoming, &replacement).unwrap();
        tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .unwrap()
            .block_on(async {
                // Drain verification on the sole blocking worker before polling cleanup.
                let (release, wait) = std::sync::mpsc::channel();
                let blocked = tokio::task::spawn_blocking(move || wait.recv().unwrap());
                let mut finish = Box::pin(resumed.finish(file, &b, base.path(), Some(60)));
                assert!(futures::poll!(&mut finish).is_pending());
                release.send(()).unwrap();
                blocked.await.unwrap();
                tokio::task::spawn_blocking(|| ()).await.unwrap();
                std::fs::rename(incoming, &path).unwrap();
                finish.await;
            });
        assert_eq!(
            resumed.failed[0].failure.as_ref().unwrap().code,
            FailureCode::AudioTruncated
        );
        assert!(
            std::fs::read(path).is_ok_and(|bytes| bytes == replacement),
            "cleanup must leave a replacement file intact"
        );
    }

    #[tokio::test]
    async fn a_recovered_file_replaced_before_handoff_is_neither_imported_nor_deleted() {
        let base = tempfile::tempdir().unwrap();
        let mut b = batch("Come Over");
        b.target = base.path().join("library");
        let folder = base.path().join(&b.destination);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("01.flac");
        let audio = test_audio(2);
        std::fs::write(&path, &audio).unwrap();
        let row = transfer("peer", "01.flac", "t-01", DownloadState::Completed);
        let file = ResolvedSlot {
            path: path.clone(),
            row: b.mark(row).with_job(slot_of_j1(0)),
            destination: Some(b.destination.clone()),
        };
        let mut resumed = Resumed::default();
        resumed.finish(file, &b, base.path(), Some(2)).await;
        let verified = resumed.finished.pop().expect("verified file");
        // Same contents and length, but an entirely different file.
        std::fs::rename(&path, base.path().join("original.flac")).unwrap();
        std::fs::write(&path, &audio).unwrap();
        assert_ne!(FileStamp::read(&path), Some(verified.1));

        let importer = Arc::new(StubImporter::new());
        let deps = RecordingDeps::new(importer.clone());
        let queue = ImportQueue::new(deps.clone());
        submit_singleton(&queue, &b, base.path(), verified)
            .await
            .wait()
            .await;
        assert_eq!(importer.calls(), 0);
        assert_eq!(std::fs::read(path).unwrap(), audio);
        assert!(deps
            .rows_for(&b.owner.user_id)
            .into_iter()
            .flatten()
            .any(|r| {
                r.failure
                    .is_some_and(|f| f.code == FailureCode::SourceFileChanged)
            }));
    }

    #[tokio::test(start_paused = true)]
    async fn a_download_slskd_still_has_is_watched_and_one_it_lost_fails() {
        let base = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        stub.set_listing(vec![transfer(
            "peer_a",
            "a/01.flac",
            "t-01",
            DownloadState::InProgress,
        )]);
        let backend: Arc<dyn DownloadBackend> = stub;
        let slot = |n| JobSlot {
            job: "j1".into(),
            slot: n,
        };
        let resumed = resume_downloads(
            &backend,
            base.path(),
            &batch("X"),
            vec![
                (
                    slot(0),
                    record(
                        0,
                        JobState::Downloading,
                        transfer("peer_a", "a/01.flac", "t-01", DownloadState::InProgress),
                        vec![Some(item("peer_a", "One", "a/01.flac"))],
                    ),
                ),
                (
                    slot(1),
                    record(
                        1,
                        JobState::Downloading,
                        transfer("peer_a", "a/02.flac", "t-02", DownloadState::Queued),
                        vec![None],
                    ),
                ),
            ],
            vec![],
            &HashMap::new(),
        )
        .await;
        assert_eq!(
            resumed
                .watch
                .iter()
                .map(|w| (w.transfer_id.as_str(), w.job.clone(), w.adopted))
                .collect::<Vec<_>>(),
            vec![("t-01", slot(0), false)]
        );
        assert_eq!(
            resumed
                .failed
                .iter()
                .map(|r| (r.item.as_str(), r.failure.clone()))
                .collect::<Vec<_>>(),
            vec![("a/02.flac", Some(transfer_lost("slskd")))]
        );
        assert_eq!(resumed.failed[0].job, Some(slot(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_download_another_backend_lost_names_that_backend() {
        let base = tempfile::tempdir().unwrap();
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![]);
        let resumed = resume_downloads(
            &backend,
            base.path(),
            &batch_on("stub-1", "X"),
            vec![(
                JobSlot {
                    job: "j1".into(),
                    slot: 0,
                },
                record(
                    0,
                    JobState::Downloading,
                    transfer("peer_a", "a/01.flac", "t-01", DownloadState::Queued),
                    vec![None],
                ),
            )],
            vec![],
            &HashMap::new(),
        )
        .await;
        assert_eq!(
            resumed
                .failed
                .iter()
                .map(|r| r.failure.as_ref().map(|f| f.message.as_str()))
                .collect::<Vec<_>>(),
            vec![Some(
                "Soulbeet restarted and stub-1 no longer has this download"
            )]
        );
    }

    #[test]
    fn a_lost_slot_names_the_backend_of_its_pick_else_of_its_row() {
        let row = || transfer("peer_a", "a/01.flac", "t-01", DownloadState::Queued);
        let picked = record(
            0,
            JobState::Downloading,
            row(),
            vec![Some(item_on("stub-1", "peer_a", "One", "a/01.flac"))],
        );
        assert_eq!(lost_from(&picked), "stub-1");
        let unpicked = record(
            0,
            JobState::Downloading,
            DownloadProgress {
                backend: Some("stub-2".into()),
                ..row()
            },
            vec![None],
        );
        assert_eq!(lost_from(&unpicked), "stub-2");
        let old = record(
            0,
            JobState::Downloading,
            DownloadProgress {
                backend: None,
                ..row()
            },
            vec![None],
        );
        assert_eq!(lost_from(&old), "slskd");
    }

    #[tokio::test(start_paused = true)]
    async fn an_album_stopped_while_importing_watches_its_listed_files_beside_the_gone_ones() {
        let base = tempfile::tempdir().unwrap();
        let b = BatchRef {
            import_mode: ImportMode::Album,
            ..batch("Come Over")
        };
        let folder = base.path().join(&b.destination);
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["01.flac", "02.flac"] {
            std::fs::write(folder.join(name), test_audio(100)).unwrap();
        }
        let stub = StubBackend::new(vec![]);
        stub.set_listing(vec![transfer(
            "peer_a",
            "a\\02.flac",
            "t-02",
            DownloadState::Completed,
        )]);
        let backend: Arc<dyn DownloadBackend> = stub;
        let slot = |n| JobSlot {
            job: "j1".into(),
            slot: n,
        };
        let resumed = resume_downloads(
            &backend,
            base.path(),
            &b,
            vec![
                (
                    slot(0),
                    record(
                        0,
                        JobState::Downloading,
                        transfer("peer_a", "a\\01.flac", "t-01", DownloadState::Completed),
                        vec![Some(item("peer_a", "One", "a\\01.flac"))],
                    ),
                ),
                (
                    slot(1),
                    record(
                        1,
                        JobState::Downloading,
                        transfer("peer_a", "a\\02.flac", "t-02", DownloadState::Completed),
                        vec![Some(item("peer_a", "Two", "a\\02.flac"))],
                    ),
                ),
            ],
            vec![],
            &HashMap::new(),
        )
        .await;
        assert!(resumed.failed.is_empty());
        // The monitor imports both on its first poll, 02 being Completed.
        assert_eq!(
            resumed
                .watch
                .iter()
                .map(|w| (w.transfer_id.as_str(), w.job.clone()))
                .collect::<Vec<_>>(),
            vec![("t-02", slot(1))]
        );
        assert_eq!(
            resumed
                .finished
                .iter()
                .map(|(f, _)| (f.path.clone(), f.row.job.clone()))
                .collect::<Vec<_>>(),
            vec![(folder.join("01.flac"), Some(slot(0)))]
        );
    }

    #[test]
    fn restart_failures_say_where_the_work_stopped() {
        for (f, stage, retry, message) in [
            (
                transfer_lost("slskd"),
                Stage::Transfer,
                RetryAdvice::SameSourceLater,
                "Soulbeet restarted and slskd no longer has this download",
            ),
            (
                import_lost(),
                Stage::Import,
                RetryAdvice::NotRetryable,
                "Soulbeet restarted during this import and the downloaded files are gone",
            ),
        ] {
            assert_eq!(
                (f.code, f.stage, f.retry, f.message.as_str()),
                (FailureCode::ServerRestarted, stage, retry, message)
            );
        }
    }

    /// batch id, label, (transfer id, slot)
    type WatchStart = (String, String, Vec<(String, JobSlot)>);
    /// job, (slot, item id), alternate sources, mode, the running batch joined (None: a new one)
    type EnqueueStart = (
        String,
        Vec<(u32, String)>,
        Vec<String>,
        ImportMode,
        Option<String>,
    );

    /// job, (slot, item id), the running batch joined (None: a new one)
    type Sent = (String, Vec<(u32, String)>, Option<String>);

    /// Records what reconciliation started, looking backends up in `backends`.
    struct Started {
        backends: StubBackends,
        watched: Mutex<Vec<WatchStart>>,
        /// Each watched batch's id and backend.
        watched_on: Mutex<Vec<(String, String)>>,
        /// The album each watched batch was asked for with.
        watched_albums: Mutex<Vec<Option<AskedAlbum>>>,
        /// Each enqueue's job, its batch's backend and the id of the backend it was handed.
        enqueued_on: Mutex<Vec<(String, String, &'static str)>>,
        watched_policy: Mutex<HashMap<JobSlot, (soulbeet::VerifyPolicy, Option<u32>)>>,
        enqueued_policy: Mutex<HashMap<String, TransferPolicy>>,
        /// The path and slot of each file a watched batch was handed found.
        found: Mutex<Vec<(PathBuf, Option<JobSlot>)>>,
        enqueued: Mutex<Vec<EnqueueStart>>,
        /// job, search id, stored groups
        searched: Mutex<Vec<(String, String, Option<usize>)>>,
        /// What each of them asks for.
        queries: Mutex<Vec<DownloadQuery>>,
        /// Each watched batch's id, duplicates rule and the cap of each slot of its pool.
        rules: Mutex<Vec<(String, DuplicateRule, Vec<usize>)>>,
        /// Each watched batch's slots, whether each has another source standing by.
        standing_by: Mutex<Vec<Vec<bool>>>,
        /// The jobs handed to the job runner.
        driven: Mutex<Vec<String>>,
        /// Each job marked cancelled ("cancel_job {job}") and each transfer watched ("watch
        /// {job}"), in the order they came.
        steps: Mutex<Vec<String>>,
    }

    impl Started {
        /// Started with `stub` registered under the default id.
        fn on(stub: Arc<StubBackend>) -> Started {
            Started {
                backends: StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, stub),
                watched: Mutex::default(),
                watched_on: Mutex::default(),
                watched_albums: Mutex::default(),
                enqueued_on: Mutex::default(),
                watched_policy: Mutex::default(),
                enqueued_policy: Mutex::default(),
                found: Mutex::default(),
                enqueued: Mutex::default(),
                searched: Mutex::default(),
                queries: Mutex::default(),
                rules: Mutex::default(),
                standing_by: Mutex::default(),
                driven: Mutex::default(),
                steps: Mutex::default(),
            }
        }

        /// It with `stub` registered under `id` too.
        fn with(self, id: &str, stub: Arc<StubBackend>) -> Started {
            Started {
                backends: self.backends.with(id, stub),
                ..self
            }
        }

        /// Each enqueue: its job, (slot, item id) and the running batch it joined.
        fn sent(&self) -> Vec<Sent> {
            self.enqueued
                .lock()
                .unwrap()
                .iter()
                .map(|(job, items, .., batch)| (job.clone(), items.clone(), batch.clone()))
                .collect()
        }

        fn nothing(&self) -> bool {
            self.watched.lock().unwrap().is_empty()
                && self.enqueued.lock().unwrap().is_empty()
                && self.searched.lock().unwrap().is_empty()
                && self.driven.lock().unwrap().is_empty()
        }
    }

    #[async_trait]
    impl Resume for Started {
        fn backends(&self) -> &dyn Backends {
            &self.backends
        }
        async fn watch(
            &self,
            _: &UserCtx,
            batch: BatchRef,
            transfers: Vec<WatchedTransfer>,
            pool: SourcePool,
            found: Vec<VerifiedSlot>,
        ) {
            self.found
                .lock()
                .unwrap()
                .extend(found.into_iter().map(|(f, _)| (f.path, f.row.job)));
            let caps = (0..pool.slot_count())
                .map(|s| pool.max_sources(s))
                .collect();
            let standing_by = (0..pool.slot_count()).map(|s| pool.has_next(s)).collect();
            self.standing_by.lock().unwrap().push(standing_by);
            self.watched_policy.lock().unwrap().extend(
                transfers
                    .iter()
                    .map(|t| (t.job.clone(), (batch.verify_policy, t.expected_duration_s))),
            );
            (self.rules.lock().unwrap()).push((
                batch.owner.batch_id.clone(),
                batch.duplicates,
                caps,
            ));
            (self.steps.lock().unwrap())
                .extend(transfers.iter().map(|t| format!("watch {}", t.job.job)));
            (self.watched_on.lock().unwrap())
                .push((batch.owner.batch_id.clone(), batch.backend.clone()));
            self.watched_albums.lock().unwrap().push(batch.album);
            self.watched.lock().unwrap().push((
                batch.owner.batch_id,
                batch.label,
                transfers
                    .into_iter()
                    .map(|t| (t.transfer_id, t.job))
                    .collect(),
            ));
        }
        async fn enqueue(
            &self,
            _: &UserCtx,
            backend: Arc<dyn DownloadBackend>,
            batch: RequestBatch,
            a: Acquisition,
            expected_durations: HashMap<u32, u32>,
        ) {
            let (verify_policy, duplicates) = match &batch {
                RequestBatch::New(b) => (b.verify_policy, b.duplicates.clone()),
                RequestBatch::Running(b, _) => (b.verify_policy, b.duplicates.clone()),
            };
            self.enqueued_policy.lock().unwrap().insert(
                a.job.clone(),
                TransferPolicy {
                    verify_policy,
                    duplicates,
                    expected_durations,
                },
            );
            let (mode, on, running) = match batch {
                RequestBatch::New(fresh) => (fresh.import_mode, fresh.backend, None),
                RequestBatch::Running(batch, _) => {
                    (batch.import_mode, batch.backend, Some(batch.owner.batch_id))
                }
            };
            (self.enqueued_on.lock().unwrap()).push((a.job.clone(), on, backend.id()));
            self.enqueued.lock().unwrap().push((
                a.job,
                a.items.into_iter().map(|(s, i)| (s, i.id)).collect(),
                a.alternates.into_iter().map(|g| g.source).collect(),
                mode,
                running,
            ));
        }
        async fn search(&self, _: UserCtx, _: Folder, query: DownloadQuery, run: AutoRun) {
            self.queries.lock().unwrap().push(query);
            self.searched.lock().unwrap().push((
                run.job,
                run.search_id,
                run.found.map(|g| g.len()),
            ));
        }
        async fn drive(&self, _: &UserCtx, job: String) {
            self.driven.lock().unwrap().push(job);
        }
        fn cancel_job(&self, job: &str) {
            self.steps.lock().unwrap().push(format!("cancel_job {job}"));
        }
    }

    /// alice's singleton job `id` in her folder in `state`, its slots picked from `items` when there are any.
    async fn job_of(
        ledger: &Ledger,
        db: &SqlitePool,
        id: &str,
        state: JobState,
        search: Option<&str>,
        items: Vec<(u32, DownloadableItem)>,
    ) {
        let folder_id = Folder::get_by_id_in(db, "alice-folder")
            .await
            .unwrap()
            .unwrap()
            .id;
        ledger
            .create(
                NewJob {
                    id: id.into(),
                    user: UserId::new("alice"),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state,
                    search_id: search.map(str::to_string),
                    picked: vec![],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        if !items.is_empty() {
            ledger.record(JobEvent::Picked {
                job: id.into(),
                items,
            });
        }
    }

    fn search(id: &str) -> NewSearch {
        NewSearch {
            id: id.into(),
            user: UserId::new("alice"),
            backend: None,
            query: DownloadQuery::new(vec![]),
            spec: None,
        }
    }

    /// A test database with alice and her folder, and a ledger writing to it.
    async fn ledger() -> (Ledger, SqlitePool) {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        (Ledger::start(db.clone()), db)
    }

    fn queue() -> ImportQueue {
        ImportQueue::new(RecordingDeps::new(Arc::new(StubImporter::new())))
    }

    #[tokio::test]
    async fn each_unfinished_state_resumes_its_own_way() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        stub.set_listing(vec![transfer(
            "peer_a",
            "d/01.flac",
            "t-d01",
            DownloadState::InProgress,
        )]);
        let started = Started::on(stub.clone());
        let importer = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(importer.clone()));

        // queued, its search holding another source
        ledger.record_search(search("s-q")).await.unwrap();
        ledger
            .store_candidates(
                "s-q",
                vec![
                    group("peer_a", vec![item("peer_a", "One", "q/01.flac")], 0.9),
                    group("peer_b", vec![item("peer_b", "One", "b/01.flac")], 0.8),
                ],
            )
            .await
            .unwrap();
        job_of(
            &ledger,
            &db,
            "queued",
            JobState::Queued,
            Some("s-q"),
            vec![(0, item("peer_a", "One", "q/01.flac"))],
        )
        .await;
        // searching, one search with candidates and one without
        ledger.record_search(search("s-found")).await.unwrap();
        ledger
            .store_candidates(
                "s-found",
                vec![group(
                    "peer_a",
                    vec![item("peer_a", "One", "f/01.flac")],
                    0.9,
                )],
            )
            .await
            .unwrap();
        job_of(
            &ledger,
            &db,
            "found",
            JobState::Searching,
            Some("s-found"),
            vec![],
        )
        .await;
        ledger.record_search(search("s-again")).await.unwrap();
        job_of(
            &ledger,
            &db,
            "again",
            JobState::Searching,
            Some("s-again"),
            vec![],
        )
        .await;
        // downloading in monitor batch b1
        job_of(
            &ledger,
            &db,
            "downloading",
            JobState::Queued,
            None,
            vec![(0, item("peer_a", "One", "d/01.flac"))],
        )
        .await;
        enqueued_in_b1(&ledger, "downloading");
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![
                transfer("peer_a", "d/01.flac", "t-d01", DownloadState::InProgress).with_job(
                    JobSlot {
                        job: "downloading".into(),
                        slot: 0,
                    },
                ),
            ],
        });
        // importing: one whose files are there, one whose files are gone
        for (id, present) in [("importing", true), ("import-gone", false)] {
            job_of(
                &ledger,
                &db,
                id,
                JobState::Queued,
                None,
                vec![(0, item("peer_a", "One", "i/01.flac"))],
            )
            .await;
            let source = tmp.path().join(id).join("01.flac");
            if present {
                std::fs::create_dir_all(source.parent().unwrap()).unwrap();
                std::fs::write(&source, b"flac").unwrap();
            }
            let slot = JobSlot {
                job: id.into(),
                slot: 0,
            };
            let row = DownloadProgress::queued(
                "t-i01".into(),
                "peer_a".into(),
                format!("{id}/01.flac"),
                4,
            )
            .with_state(DownloadState::ImportQueued(1))
            .with_job(slot.clone());
            ledger.record(JobEvent::ImportQueued(Box::new(StoredImport {
                stamps: FileStamp::read(&source).map(|stamp| vec![stamp]),
                sources: vec![source.clone()],
                files: vec![source],
                target: tmp.path().join("lib"),
                album: false,
                cleanup_root: None,
                choices: None,
                choice: DriverChoice::Auto,
                duplicates: DuplicateRule::Guarded,
                last_run: None,
                automatic_runs: Default::default(),
                rows: vec![(slot, row)],
            })));
        }
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        assert_eq!(
            *started.enqueued.lock().unwrap(),
            vec![(
                "queued".to_string(),
                vec![(0, "q/01.flac".to_string())],
                vec!["peer_b".to_string()],
                ImportMode::Singleton,
                None
            )]
        );
        assert_eq!(
            *started.searched.lock().unwrap(),
            vec![
                ("found".into(), "s-found".into(), Some(1)),
                ("again".into(), "s-again".into(), None)
            ]
        );
        assert_eq!(
            *started.watched.lock().unwrap(),
            vec![(
                "b1".into(),
                "Come Over".into(),
                vec![(
                    "t-d01".into(),
                    JobSlot {
                        job: "downloading".into(),
                        slot: 0
                    }
                )]
            )]
        );
        tokio::time::timeout(Duration::from_secs(10), async {
            while importer.calls() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await
            }
        })
        .await
        .expect("the interrupted import ran again");
        assert_eq!(
            store::job_state(&db, "import-gone").await,
            Some(JobState::Failed)
        );
    }

    #[tokio::test]
    async fn interrupted_imports_never_adopt_replaced_or_unconfirmed_files_after_restart() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let importer = Arc::new(StubImporter::new());
        let deps = RecordingDeps::new(importer.clone());
        let queue = ImportQueue::new(deps.clone());
        let audio = test_audio(2);
        for id in ["replaced", "missing", "legacy"] {
            job_of(
                &ledger,
                &db,
                id,
                JobState::Queued,
                None,
                vec![(0, item("peer_a", "One", "01.flac"))],
            )
            .await;
            let file = tmp.path().join(format!("{id}.flac"));
            std::fs::write(&file, &audio).unwrap();
            let row = transfer("peer_a", "01.flac", id, DownloadState::Completed)
                .with_job(JobSlot { job: id.into(), slot: 0 });
            let job = import_job(
                Downloaded::File(file.clone()),
                vec![row],
                &tmp.path().join("lib"),
                &UserId::new("alice"),
                &DuplicateRule::Guarded,
                tmp.path(),
            );
            let mut import = job.stored().unwrap();
            if id != "legacy" {
                import.stamps = job.file_stamps().await;
                std::fs::rename(&file, tmp.path().join(format!("old-{id}.flac"))).unwrap();
            }
            if id == "replaced" {
                // A different file with the same name, length and playable audio.
                std::fs::write(&file, &audio).unwrap();
            }
            ledger.record(JobEvent::ImportQueued(Box::new(import)));
        }
        ledger.settled().await;
        reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;
        for id in ["replaced", "missing", "legacy"] {
            assert_eq!(store::job_state(&db, id).await, Some(JobState::Failed));
        }
        assert!(deps.ledger_events().is_empty(), "nothing was requeued");
        assert_eq!(importer.calls(), 0);
        assert_eq!(std::fs::read(tmp.path().join("replaced.flac")).unwrap(), audio);
        assert_eq!(std::fs::read(tmp.path().join("legacy.flac")).unwrap(), audio);
    }

    #[tokio::test]
    async fn a_kept_import_is_kept_again_and_one_whose_files_are_gone_fails() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let queue = queue();
        for id in ["kept", "kept-gone", "kept-replaced", "kept-legacy"] {
            job_of(
                &ledger,
                &db,
                id,
                JobState::Queued,
                None,
                vec![(0, item("peer_a", "One", "k/01.flac"))],
            )
            .await;
            let source = tmp.path().join(id).join("01.flac");
            std::fs::create_dir_all(source.parent().unwrap()).unwrap();
            std::fs::write(&source, b"flac").unwrap();
            let stamps = (id != "kept-legacy").then(|| vec![FileStamp::read(&source).unwrap()]);
            if id == "kept-gone" || id == "kept-replaced" {
                std::fs::rename(&source, source.with_extension("old")).unwrap();
            }
            if id == "kept-replaced" {
                std::fs::write(&source, b"flac").unwrap();
            }
            let slot = JobSlot {
                job: id.into(),
                slot: 0,
            };
            let row = DownloadProgress::queued(
                "t-k01".into(),
                "peer_a".into(),
                format!("{id}/01.flac"),
                4,
            )
            .with_job(slot.clone());
            let import = StoredImport {
                stamps,
                sources: vec![source.clone()],
                files: vec![source],
                target: tmp.path().join("lib"),
                album: false,
                cleanup_root: None,
                choices: None,
                choice: DriverChoice::Auto,
                duplicates: DuplicateRule::Guarded,
                last_run: None,
                automatic_runs: Default::default(),
                rows: vec![(slot, row.clone().with_state(DownloadState::ImportQueued(1)))],
            };
            // As the import queue's finish records a kept import.
            ledger.record(JobEvent::ImportQueued(Box::new(import.clone())));
            ledger.record(JobEvent::ImportDone(Box::new(ImportDone {
                import,
                rows: vec![row.with_state(DownloadState::ImportSkipped)],
                next: JobState::NeedsDecision,
                index: None,
                results: vec![],
            })));
        }
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        assert!(queue
            .import_choices(&UserId::new("alice"), "kept/01.flac")
            .is_ok());
        assert_eq!(
            store::job_state(&db, "kept").await,
            Some(JobState::NeedsDecision)
        );
        assert_eq!(
            store::job_state(&db, "kept-gone").await,
            Some(JobState::Failed)
        );
        for id in ["kept-replaced", "kept-legacy"] {
            assert_eq!(store::job_state(&db, id).await, Some(JobState::Failed));
            assert!(queue
                .kept(&UserId::new("alice"), &format!("{id}/01.flac"))
                .is_err());
            assert_eq!(
                std::fs::read(tmp.path().join(id).join("01.flac")).unwrap(),
                b"flac"
            );
        }
        let row: String =
            sqlx::query_scalar("SELECT last_row FROM job_tracks WHERE job_id = 'kept-gone'")
                .fetch_one(&db)
                .await
                .unwrap();
        let row: DownloadProgress = serde_json::from_str(&row).unwrap();
        assert_eq!(
            row.failure.map(|f| f.code),
            Some(FailureCode::ImportFilesGone)
        );
        assert!(started.nothing());
    }

    #[tokio::test]
    async fn an_indexing_job_is_left_to_the_index_runner() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Queued,
            None,
            vec![(0, item("peer_a", "One", "01.flac"))],
        )
        .await;
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let row = DownloadProgress::queued("t-01".into(), "peer_a".into(), "01.flac".into(), 4)
            .with_state(DownloadState::Imported)
            .with_job(slot.clone());
        ledger.record(JobEvent::Slots {
            state: JobState::Indexing,
            rows: vec![row],
        });
        ledger.record(JobEvent::Indexing {
            slots: vec![slot],
            wait: Box::new(IndexWait {
                import: "/downloads/Come Over [1f2e3d4c]/01.flac".into(),
                library: "/music".into(),
                items: vec![ImportedItem {
                    path: "Kowloon/Come Over/01 One.flac".into(),
                    recording_mbid: None,
                    artist: "Kowloon".into(),
                    title: "One".into(),
                    album: "Come Over".into(),
                    beets_id: None,
                    release_mbid: None,
                    match_per_mille: None,
                }],
                since: 0,
                baseline: None,
                checked: None,
            }),
        });
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        assert!(started.nothing());
    }

    /// slskd's URL is not set, so no backend is available; nothing may start.
    struct Unavailable;

    /// The lookup error every id of Unavailable answers.
    fn not_configured() -> BackendLookupError {
        BackendLookupError::Backend(
            soulbeet::error::SoulseekError::NotConfigured(soulbeet::error::MissingSetting::Url)
                .into(),
        )
    }

    fn unset() -> Failure {
        backend_unavailable(Stage::Transfer, &not_configured())
    }

    #[async_trait]
    impl Backends for Unavailable {
        async fn get(&self, _: &str) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
            Err(not_configured())
        }
    }

    #[async_trait]
    impl Resume for Unavailable {
        fn backends(&self) -> &dyn Backends {
            self
        }
        async fn watch(
            &self,
            _: &UserCtx,
            _: BatchRef,
            _: Vec<WatchedTransfer>,
            _: SourcePool,
            _: Vec<VerifiedSlot>,
        ) {
            unreachable!("nothing is watched without a backend")
        }
        async fn enqueue(
            &self,
            _: &UserCtx,
            _: Arc<dyn DownloadBackend>,
            _: RequestBatch,
            _: Acquisition,
            _: HashMap<u32, u32>,
        ) {
            unreachable!("nothing is enqueued without a backend")
        }
        async fn search(&self, _: UserCtx, _: Folder, _: DownloadQuery, _: AutoRun) {
            unreachable!("no job here searches")
        }
        async fn drive(&self, _: &UserCtx, _: String) {
            unreachable!("no job here is an MCP job")
        }
        fn cancel_job(&self, _: &str) {
            unreachable!("no job here was cancelled")
        }
    }

    #[tokio::test]
    async fn without_a_backend_queued_and_downloading_slots_fail_with_its_failure() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        for (id, state) in [
            ("queued", None),
            ("downloading", Some(JobState::Downloading)),
        ] {
            job_of(
                &ledger,
                &db,
                id,
                JobState::Queued,
                None,
                vec![(0, item("peer_a", "One", "01.flac"))],
            )
            .await;
            if let Some(state) = state {
                enqueued_in_b1(&ledger, id);
                ledger.record(JobEvent::Slots {
                    state,
                    rows: vec![
                        transfer("peer_a", "01.flac", "t-01", DownloadState::InProgress).with_job(
                            JobSlot {
                                job: id.into(),
                                slot: 0,
                            },
                        ),
                    ],
                });
            }
        }
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &Unavailable, tmp.path()).await;
        ledger.settled().await;

        for id in ["queued", "downloading"] {
            assert_eq!(
                store::job_state(&db, id).await,
                Some(JobState::Failed),
                "{id}"
            );
            let row: String =
                sqlx::query_scalar("SELECT last_row FROM job_tracks WHERE job_id = ?")
                    .bind(id)
                    .fetch_one(&db)
                    .await
                    .unwrap();
            let row: DownloadProgress = serde_json::from_str(&row).unwrap();
            assert_eq!(
                (row.item.as_str(), row.failure),
                ("01.flac", Some(unset())),
                "{id}"
            );
        }
    }

    #[tokio::test]
    async fn a_searching_job_whose_search_was_pruned_searches_again_under_a_renewed_search() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let alice = UserId::new("alice");
        ledger.record_search(search("s-old")).await.unwrap();
        ledger
            .store_candidates(
                "s-old",
                vec![group(
                    "peer_a",
                    vec![item("peer_a", "One", "a/01.flac")],
                    0.9,
                )],
            )
            .await
            .unwrap();
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Searching,
            Some("s-old"),
            vec![],
        )
        .await;
        let later = chrono::Utc::now().timestamp() + SEARCH_KEPT_SECS + 1;
        assert_eq!(ledger.prune(later).await.unwrap().searches, 1);
        assert_eq!(store::search_of(&db, "s-old", &alice).await.unwrap(), None);

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;

        assert_eq!(
            *started.searched.lock().unwrap(),
            vec![("j1".into(), "s-old".into(), None)]
        );
        let renewed = store::search_of(&db, "s-old", &alice)
            .await
            .unwrap()
            .expect("the search is stored again");
        assert!(renewed.expires_at > chrono::Utc::now().timestamp());
        assert_eq!(renewed.candidates, None);
    }

    #[tokio::test]
    async fn an_album_that_was_queued_by_an_older_version_keeps_its_tracklist() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        job_of(&ledger, &db, "j1", JobState::Searching, Some("s1"), vec![]).await;
        ledger.record_search(search("s1")).await.unwrap();
        ledger.settled().await;
        // The older version kept the tracks with the search only, and ids of another catalog.
        let album = r#""album":{"id":"deezer:album:302127","title":"Discovery",
            "artist":"Daft Punk","release_date":"2001-03-07"}"#;
        let track = r#"{"id":"deezer:track:3135553","title":"One More Time",
            "artist":"Daft Punk","album_id":"deezer:album:302127","album_title":"Discovery",
            "release_date":null,"duration":"05:20"}"#;
        for (update, query) in [
            ("UPDATE jobs SET wanted = ? WHERE id = 'j1'", format!(r#"{{{album},"tracks":[]}}"#)),
            ("UPDATE searches SET query = ?", format!(r#"{{{album},"tracks":[{track}]}}"#)),
        ] {
            sqlx::query(update).bind(query).execute(&db).await.unwrap();
        }

        let started = Started::on(StubBackend::new(vec![]));
        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;

        let resumed = started.queries.lock().unwrap().clone();
        assert_eq!(resumed.len(), 1);
        assert_eq!(resumed[0].tracks[0].id, "deezer:track:3135553");
        assert_eq!(resumed[0].tracks[0].duration_secs(), Some(320));
    }

    /// `id`'s slot `slot` row as stored.
    async fn stored_row(db: &SqlitePool, id: &str, slot: u32) -> DownloadProgress {
        let row: String =
            sqlx::query_scalar("SELECT last_row FROM job_tracks WHERE job_id = ? AND slot = ?")
                .bind(id)
                .bind(slot)
                .fetch_one(db)
                .await
                .unwrap();
        serde_json::from_str(&row).unwrap()
    }

    /// The backend request `enqueued_in_b1` records.
    const B1_REQUEST: &str = "r-b1";

    /// Records `job` as the batch `b1` ("Come Over") took its files in B1_REQUEST.
    fn enqueued_in_b1(ledger: &Ledger, job: &str) {
        ledger.record(JobEvent::Enqueued {
            job: job.into(),
            monitor_batch_id: "b1".into(),
            batch_label: "Come Over".into(),
            request: B1_REQUEST.into(),
            transfer_policy: None,
        });
    }

    fn two_track_query() -> DownloadQuery {
        let mut one = track("Kowloon", "One");
        one.duration = Some("04:00".into());
        let mut two = track("Kowloon", "Two");
        two.duration = Some("00:45".into());
        DownloadQuery::new(vec![one, two])
    }

    #[tokio::test]
    async fn a_partial_album_pick_keeps_its_duration_before_during_and_after_a_send() {
        for state in ["not sent", "adopt", "resend", "watch", "on disk"] {
            let (ledger, db) = ledger().await;
            let tmp = tempfile::tempdir().unwrap();
            let stub = StubBackend::new(vec![]);
            let started = Started::on(stub.clone());
            let picked = item("peer", "Two", "02.flac");
            let b = album_in_b1(&ledger, &db, tmp.path(), vec![(0, picked)]).await;
            ledger.settled().await;
            sqlx::query("UPDATE jobs SET wanted = ? WHERE id = 'j1'")
                .bind(serde_json::to_string(&two_track_query()).unwrap())
                .execute(&db)
                .await
                .unwrap();
            let row = in_request(
                transfer("peer", "02.flac", "t-02", DownloadState::InProgress),
                B1_REQUEST,
            );
            match state {
                "not sent" => {
                    sqlx::query("UPDATE jobs SET monitor_batch_id = NULL, request = NULL")
                        .execute(&db)
                        .await
                        .unwrap();
                }
                "watch" => {
                    ledger.record(JobEvent::Slots {
                        state: JobState::Downloading,
                        rows: vec![b.mark(row.clone()).with_job(slot_of_j1(0))],
                    });
                    stub.set_listing(vec![row]);
                }
                "adopt" => stub.set_listing(vec![row]),
                "on disk" => {
                    let folder = tmp.path().join(&b.destination);
                    std::fs::create_dir_all(&folder).unwrap();
                    std::fs::write(folder.join("02.flac"), test_audio(45)).unwrap();
                }
                _ => {}
            }
            ledger.settled().await;
            reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
            match state {
                "not sent" | "resend" => assert_eq!(
                    started.enqueued_policy.lock().unwrap()["j1"].expected_durations,
                    HashMap::from([(0, 45)]),
                    "{state}"
                ),
                "on disk" => assert_eq!(started.found.lock().unwrap().len(), 1),
                _ => assert_eq!(
                    started.watched_policy.lock().unwrap()[&slot_of_j1(0)].1,
                    Some(45),
                    "{state}"
                ),
            }
        }
    }

    #[tokio::test]
    async fn a_recovered_preview_never_reaches_a_singleton_or_album_import() {
        for mode in [ImportMode::Singleton, ImportMode::Album] {
            let (ledger, db) = ledger().await;
            let tmp = tempfile::tempdir().unwrap();
            let mut first = item("peer", "One", "01.flac");
            let mut second = item("peer", "Two", "02.flac");
            first.duration = Some(30);
            second.duration = Some(30);
            let b = album_in_b1(&ledger, &db, tmp.path(), vec![(0, first), (1, second)]).await;
            ledger.record(JobEvent::Enqueued {
                job: "j1".into(),
                monitor_batch_id: "b1".into(),
                batch_label: b.label.clone(),
                request: B1_REQUEST.into(),
                transfer_policy: Some(Box::new(TransferPolicy {
                    verify_policy: soulbeet::VerifyPolicy::Standard,
                    duplicates: DuplicateRule::Guarded,
                    expected_durations: HashMap::from([(0, 240), (1, 240)]),
                })),
            });
            let row = transfer("peer", "01.flac", "t-01", DownloadState::Completed);
            ledger.record(JobEvent::Slots {
                state: JobState::Downloading,
                rows: vec![b.mark(row).with_job(slot_of_j1(0))],
            });
            ledger.settled().await;
            if mode == ImportMode::Singleton {
                sqlx::query("UPDATE jobs SET import_mode = 'singleton' WHERE id = 'j1'")
                    .execute(&db)
                    .await
                    .unwrap();
            }
            let folder = tmp.path().join(&b.destination);
            std::fs::create_dir_all(&folder).unwrap();
            for name in ["01.flac", "02.flac"] {
                std::fs::write(folder.join(name), test_audio(30)).unwrap();
            }
            let started = Started::on(StubBackend::new(vec![]));
            let deps = RecordingDeps::new(Arc::new(StubImporter::new()));
            let queue = ImportQueue::new(deps.clone());
            reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
            ledger.settled().await;
            assert!(started.nothing());
            assert!(deps.ledger_events().is_empty());
            for n in 0..2 {
                let failure = stored_row(&db, "j1", n).await.failure.unwrap();
                assert_eq!(failure.code, FailureCode::AudioTruncated);
                assert_eq!(failure.stage, Stage::Verify);
                assert!(!folder.join(format!("0{}.flac", n + 1)).exists());
            }
        }
    }

    #[tokio::test]
    async fn archival_policy_survives_before_and_after_a_transfer_is_sent() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("original.mp3");
        std::fs::write(&path, b"original").unwrap();
        let policy = TransferPolicy {
            verify_policy: soulbeet::VerifyPolicy::ArchivalLossless,
            duplicates: DuplicateRule::Archival(crate::ledger::ArchivalTarget {
                original: crate::core::delete_guard::test_support::previewed_file("song", &path),
                recording_mbid: "recording".into(),
            }),
            expected_durations: HashMap::from([(0, 18)]),
        };
        ledger
            .create_with_policy(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id: "alice-folder".into(),
                    wanted: two_track_query(),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Queued,
                    search_id: None,
                    picked: vec![(0, item("peer", "One", "01.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
                policy.clone(),
            )
            .await
            .unwrap();
        let stub = StubBackend::new(vec![]);
        let started = Started::on(stub.clone());
        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        assert_eq!(started.enqueued_policy.lock().unwrap()["j1"], policy);

        ledger.record(JobEvent::Enqueued {
            job: "j1".into(),
            monitor_batch_id: "b1".into(),
            batch_label: "Come Over".into(),
            request: B1_REQUEST.into(),
            transfer_policy: Some(Box::new(policy.clone())),
        });
        ledger.settled().await;
        stub.set_listing(vec![in_request(
            transfer("peer", "01.flac", "t-01", DownloadState::InProgress),
            B1_REQUEST,
        )]);
        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        assert_eq!(
            started.watched_policy.lock().unwrap()[&slot_of_j1(0)],
            (soulbeet::VerifyPolicy::ArchivalLossless, Some(18))
        );
        assert_eq!(started.rules.lock().unwrap()[0].1, policy.duplicates);

        // The transfer finishes and disappears during another restart. Two tones
        // at 4 and 15 kHz, with no energy above 16 kHz, pass normal verification
        // but fail the extra spectral test for a lossless upgrade.
        ledger.settled().await;
        stub.set_listing(vec![]);
        let folder = tmp
            .path()
            .join(shared::download::batch_folder("Come Over", "b1"));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("01.flac");
        let samples: Vec<_> = (0..48_000 * 18)
            .map(|i| {
                let phase = std::f32::consts::TAU * (i % 48) as f32 / 48.0;
                0.25 * ((4.0 * phase).sin() + (15.0 * phase).sin())
            })
            .collect();
        std::fs::write(
            &file,
            soulbeet::verify::encode_test_wav_pcm16(48_000, &samples),
        )
        .unwrap();
        soulbeet::verify_downloaded_audio(&file, soulbeet::VerifyPolicy::Standard, Some(18))
            .unwrap();
        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;
        assert_eq!(
            stored_row(&db, "j1", 0).await.failure.unwrap().code,
            FailureCode::AudioFakeLossless
        );
        assert_eq!(std::fs::read(path).unwrap(), b"original");
    }

    #[tokio::test]
    async fn an_older_upgrade_without_a_confirmed_target_cannot_resume_as_a_normal_download() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Queued,
            None,
            vec![(0, item("peer", "One", "01.flac"))],
        )
        .await;
        enqueued_in_b1(&ledger, "j1");
        ledger.settled().await;
        sqlx::query(
            "INSERT INTO archival_upgrade_jobs (id, user_id, folder_id, artist, title, \
                original_codec, original_backend, trigger_reason, status, job_id) \
             VALUES ('u1', 'alice', 'alice-folder', 'Kowloon', 'One', \
                'mp3', 'slskd', 'star', 'downloading', 'j1')",
        )
        .execute(&db)
        .await
        .unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;
        assert!(started.nothing());
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
    }

    #[tokio::test]
    async fn a_job_made_after_the_startup_read_is_not_resumed() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let one = || vec![(0, item("peer_a", "One", "01.flac"))];
        job_of(&ledger, &db, "before", JobState::Queued, None, one()).await;
        ledger.settled().await;
        let unfinished = read_unfinished(&db).await.unwrap();
        // A request served once the read was done.
        job_of(&ledger, &db, "after", JobState::Queued, None, one()).await;
        ledger.settled().await;

        resume_unfinished(&db, &ledger, &queue(), &started, tmp.path(), unfinished).await;

        let jobs: Vec<String> = started
            .enqueued
            .lock()
            .unwrap()
            .iter()
            .map(|(job, ..)| job.clone())
            .collect();
        assert_eq!(jobs, vec!["before".to_string()]);
    }

    #[tokio::test]
    async fn a_transfer_a_request_since_startup_holds_is_left_to_it() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        crate::core::folder_of(&db, "bob").await;
        let stub = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        stub.set_listing(vec![
            transfer("peer_a", "a/01.flac", "t-01", DownloadState::InProgress),
            transfer("peer_a", "a/02.flac", "t-02", DownloadState::InProgress),
            transfer("peer_a", "a/03.flac", "t-03", DownloadState::InProgress),
        ]);
        let files = ["a/01.flac", "a/02.flac", "a/03.flac"];
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Queued,
            None,
            (0..)
                .zip(files)
                .map(|(n, f)| (n, item("peer_a", "One", f)))
                .collect(),
        )
        .await;
        enqueued_in_b1(&ledger, "j1");
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: (0..)
                .zip(files)
                .map(|(n, f)| {
                    transfer(
                        "peer_a",
                        f,
                        &format!("t-0{}", n + 1),
                        DownloadState::InProgress,
                    )
                    .with_job(JobSlot {
                        job: "j1".into(),
                        slot: n,
                    })
                })
                .collect(),
        });
        ledger.settled().await;
        // Requests served since startup: alice's into her folder holds 01, bob's holds 02.
        let holder = |user: &str, target: &str| {
            BatchRef::new(
                TransferOwner {
                    user_id: UserId::new(user),
                    batch_id: uuid::Uuid::new_v4().to_string(),
                },
                "Come Over".into(),
                PathBuf::from(target),
                ImportMode::Singleton,
                DEFAULT_DOWNLOAD_BACKEND.to_string(),
            )
        };
        let registry = TransferRegistry::global();
        registry.claim(
            &[transfer_key(backend.id(), "peer_a", "a/01.flac")],
            &holder("alice", "/music/alice"),
        );
        registry.claim(
            &[transfer_key(backend.id(), "peer_a", "a/02.flac")],
            &holder("bob", "/music/bob"),
        );
        let started = Started::on(stub);

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        let watched: Vec<String> = started.watched.lock().unwrap()[0]
            .2
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        assert_eq!(watched, vec!["t-03".to_string()]);
        let states: Vec<String> =
            sqlx::query_scalar("SELECT state FROM job_tracks WHERE job_id = 'j1' ORDER BY slot")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(states, vec!["dismissed", "failed", "downloading"]);
        let held = stored_row(&db, "j1", 1).await;
        assert_eq!(
            (
                held.failure.map(|f| f.code),
                held.batch_id.as_deref(),
                held.backend.as_deref()
            ),
            (
                Some(FailureCode::AlreadyInFlightOtherUser),
                Some("b1"),
                Some(DEFAULT_DOWNLOAD_BACKEND)
            )
        );
    }

    #[tokio::test]
    async fn jobs_stopped_before_they_could_resume_end_failed() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        job_of(&ledger, &db, "no-search", JobState::Searching, None, vec![]).await;
        job_of(&ledger, &db, "no-files", JobState::Queued, None, vec![]).await;
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        for id in ["no-search", "no-files"] {
            assert_eq!(
                store::job_state(&db, id).await,
                Some(JobState::Failed),
                "{id}"
            );
        }
        assert!(started.nothing());
    }

    #[tokio::test]
    async fn a_queued_file_slskd_already_took_is_watched_and_the_rest_enqueued_again() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        let started = Started::on(stub.clone());
        let picked = || {
            vec![
                (0, item("peer_a", "One", "q/01.flac")),
                (1, item("peer_b", "Two", "q/02.flac")),
            ]
        };
        job_of(&ledger, &db, "sent", JobState::Queued, None, picked()).await;
        enqueued_in_b1(&ledger, "sent");
        // Stopped before its batch was recorded: slskd heard of nothing it holds.
        job_of(&ledger, &db, "unsent", JobState::Queued, None, picked()).await;
        ledger.settled().await;
        // Soulful stopped while slskd took the batch: it holds 01 but not 02.
        stub.set_listing(vec![in_request(
            transfer("peer_a", "q/01.flac", "t-q01", DownloadState::Queued),
            B1_REQUEST,
        )]);

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        assert_eq!(
            *started.watched.lock().unwrap(),
            vec![(
                "b1".into(),
                "Come Over".into(),
                vec![(
                    "t-q01".into(),
                    JobSlot {
                        job: "sent".into(),
                        slot: 0
                    }
                )]
            )]
        );
        let enqueued = started.sent();
        // 02 goes into the batch that holds 01; the job that sent nothing gets a new one.
        assert_eq!(
            enqueued,
            vec![
                (
                    "sent".to_string(),
                    vec![(1, "q/02.flac".to_string())],
                    Some("b1".to_string())
                ),
                (
                    "unsent".to_string(),
                    vec![(0, "q/01.flac".to_string()), (1, "q/02.flac".to_string())],
                    None
                ),
            ]
        );
        let row = stored_row(&db, "sent", 0).await;
        assert_eq!(
            (row.id.as_str(), row.batch_id.as_deref()),
            ("t-q01", Some("b1"))
        );
    }

    /// `row` as the backend lists a transfer it made in `request`.
    fn in_request(row: DownloadProgress, request: &str) -> DownloadProgress {
        DownloadProgress {
            request: Some(request.into()),
            ..row
        }
    }

    #[tokio::test]
    async fn a_record_of_the_file_another_request_made_is_not_the_jobs() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        let started = Started::on(stub.clone());
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Queued,
            None,
            vec![
                (0, item("peer_a", "One", "q/01.flac")),
                (1, item("peer_a", "Two", "q/02.flac")),
            ],
        )
        .await;
        enqueued_in_b1(&ledger, "j1");
        ledger.settled().await;
        // Earlier downloads of peer_a's 01 finished once, failed once and ran once from a request
        // that was no Soulful's; slskd took 02 in the job's request.
        stub.set_listing(vec![
            in_request(
                transfer("peer_a", "q/01.flac", "t-old1", DownloadState::Completed),
                "r-old",
            ),
            in_request(
                transfer(
                    "peer_a",
                    "q/01.flac",
                    "t-old2",
                    DownloadState::Failed("Transfer failed".into()),
                ),
                "r-older",
            ),
            transfer("peer_a", "q/01.flac", "t-old3", DownloadState::InProgress),
            in_request(
                transfer("peer_a", "q/02.flac", "t-q02", DownloadState::Queued),
                B1_REQUEST,
            ),
        ]);

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        let watched: Vec<Vec<(String, JobSlot)>> = started
            .watched
            .lock()
            .unwrap()
            .iter()
            .map(|(.., transfers)| transfers.clone())
            .collect();
        assert_eq!(
            watched,
            vec![vec![(
                "t-q02".to_string(),
                JobSlot {
                    job: "j1".into(),
                    slot: 1
                }
            )]]
        );
        let enqueued: Vec<(String, Vec<(u32, String)>)> = started
            .enqueued
            .lock()
            .unwrap()
            .iter()
            .map(|(job, items, ..)| (job.clone(), items.clone()))
            .collect();
        assert_eq!(
            enqueued,
            vec![("j1".to_string(), vec![(0, "q/01.flac".to_string())])]
        );
    }

    #[tokio::test]
    async fn a_queued_job_whose_files_cannot_be_read_ends_saying_so() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Queued,
            None,
            vec![(0, item("peer_a", "One", "01.flac"))],
        )
        .await;
        ledger.settled().await;
        sqlx::query("UPDATE job_tracks SET last_row = '{' WHERE job_id = 'j1'")
            .execute(&db)
            .await
            .unwrap();

        // j2 stopped before it had files at all.
        job_of(&ledger, &db, "j2", JobState::Queued, None, vec![]).await;
        ledger.settled().await;

        // Each job is read with no slot left to resume, and ends for its own reason.
        let unfinished = read_unfinished(&db).await.unwrap();
        let partly = partly_unreadable(&unfinished.unreadable_slots);
        let why = |id: &str| {
            let job = unfinished.jobs.iter().find(|job| job.id == id).unwrap();
            queued_without_files(job, &partly)
        };
        assert_eq!(
            (why("j1"), why("j2")),
            (
                Some("the stored state of its files cannot be read"),
                Some("it stopped before it had files to download")
            )
        );
        resume_unfinished(&db, &ledger, &queue(), &started, tmp.path(), unfinished).await;
        ledger.settled().await;

        for job in ["j1", "j2"] {
            assert_eq!(store::job_state(&db, job).await, Some(JobState::Failed));
        }
        assert!(started.nothing());
    }

    #[tokio::test]
    async fn a_queued_file_slskd_finished_and_cleared_is_imported_and_not_enqueued_again() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let b1 = BatchRef::new(
            TransferOwner {
                user_id: UserId::new("alice"),
                batch_id: "b1".into(),
            },
            "Come Over".into(),
            tmp.path().join("music"),
            ImportMode::Singleton,
            DEFAULT_DOWNLOAD_BACKEND.to_string(),
        );
        // slskd took both files of b1 and finished 01 while Soulful was down, and its record
        // was cleared; it holds nothing now.
        let folder = tmp.path().join(&b1.destination);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("01.flac"), test_audio(100)).unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let importer = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(importer.clone()));
        let library = tmp.path().join("music");
        sqlx::query("UPDATE folders SET path = ? WHERE id = 'alice-folder'")
            .bind(library.to_string_lossy())
            .execute(&db)
            .await
            .unwrap();
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Queued,
            None,
            vec![
                (0, item("peer_a", "One", "q\\01.flac")),
                (1, item("peer_a", "Two", "q\\02.flac")),
            ],
        )
        .await;
        enqueued_in_b1(&ledger, "j1");
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        tokio::time::timeout(Duration::from_secs(10), async {
            while importer.calls() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await
            }
        })
        .await
        .expect("the finished file was imported");
        assert_eq!(
            importer.seen().into_iter().collect::<Vec<_>>(),
            vec![(vec![folder.join("01.flac")], library)]
        );
        let enqueued = started.sent();
        assert_eq!(
            enqueued,
            vec![(
                "j1".to_string(),
                vec![(1, "q\\02.flac".to_string())],
                Some("b1".to_string())
            )]
        );
    }

    /// alice's album job `j1` with `slots` picked, its files sent into batch b1 in B1_REQUEST,
    /// her folder at `library`; gives b1 as its monitor resumes it.
    async fn album_in_b1(
        ledger: &Ledger,
        db: &SqlitePool,
        library: &Path,
        slots: Vec<(u32, DownloadableItem)>,
    ) -> BatchRef {
        sqlx::query("UPDATE folders SET path = ? WHERE id = 'alice-folder'")
            .bind(library.to_string_lossy())
            .execute(db)
            .await
            .unwrap();
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id: "alice-folder".into(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Album,
                    state: JobState::Queued,
                    search_id: None,
                    picked: slots,
                    kind: JobKind::Album,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        enqueued_in_b1(ledger, "j1");
        BatchRef::new(
            TransferOwner {
                user_id: UserId::new("alice"),
                batch_id: "b1".into(),
            },
            "Come Over".into(),
            library.to_path_buf(),
            ImportMode::Album,
            DEFAULT_DOWNLOAD_BACKEND.to_string(),
        )
    }

    fn slot_of_j1(slot: u32) -> JobSlot {
        JobSlot {
            job: "j1".into(),
            slot,
        }
    }

    #[tokio::test]
    async fn an_album_file_found_on_disk_waits_for_the_transfer_its_batch_still_runs() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("music");
        let b1 = album_in_b1(
            &ledger,
            &db,
            &library,
            vec![
                (0, item("peer_a", "One", "q\\01.flac")),
                (1, item("peer_a", "Two", "q\\02.flac")),
            ],
        )
        .await;
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![
                transfer("peer_a", "q\\02.flac", "t-02", DownloadState::InProgress)
                    .with_batch("b1".into(), "Come Over".into())
                    .with_job(slot_of_j1(1)),
            ],
        });
        ledger.settled().await;
        // slskd finished 01 and cleared its record while Soulful was down; 02 still downloads.
        let folder = tmp.path().join(&b1.destination);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("01.flac"), test_audio(100)).unwrap();
        let stub = StubBackend::new(vec![]);
        stub.set_listing(vec![in_request(
            transfer("peer_a", "q\\02.flac", "t-02", DownloadState::InProgress),
            B1_REQUEST,
        )]);
        let started = Started::on(stub.clone());
        let importer = Arc::new(StubImporter::new());
        let deps = RecordingDeps::new(importer.clone());
        let queue = ImportQueue::new(deps.clone());

        reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        assert_eq!(
            *started.watched.lock().unwrap(),
            vec![(
                "b1".into(),
                "Come Over".into(),
                vec![("t-02".into(), slot_of_j1(1))]
            )]
        );
        assert_eq!(
            *started.found.lock().unwrap(),
            vec![(folder.join("01.flac"), Some(slot_of_j1(0)))],
            "01 is a finished slot of the batch its monitor imports"
        );
        assert!(started.enqueued.lock().unwrap().is_empty());
        assert!(
            !deps
                .ledger_events()
                .iter()
                .any(|e| matches!(e, JobEvent::ImportQueued(_))),
            "an import was queued while 02 still downloads"
        );
        assert_eq!(importer.calls(), 0);
    }

    #[tokio::test]
    async fn an_album_file_found_on_disk_waits_for_the_files_its_job_sends_again() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("music");
        // One request sent 01 to peer_a and 02 to peer_b, as two slskd batches; Soulful stopped
        // after the first was sent.
        let b1 = album_in_b1(
            &ledger,
            &db,
            &library,
            vec![
                (0, item("peer_a", "One", "q\\01.flac")),
                (1, item("peer_b", "Two", "q\\02.flac")),
            ],
        )
        .await;
        ledger.settled().await;
        // 01 finished and slskd cleared its record while Soulful was down; slskd never had 02.
        let folder = tmp.path().join(&b1.destination);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("01.flac"), test_audio(100)).unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let importer = Arc::new(StubImporter::new());
        let deps = RecordingDeps::new(importer.clone());
        let queue = ImportQueue::new(deps.clone());

        reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        assert_eq!(
            *started.watched.lock().unwrap(),
            vec![("b1".into(), "Come Over".into(), vec![])],
            "b1's monitor holds the job's album"
        );
        assert_eq!(
            *started.found.lock().unwrap(),
            vec![(folder.join("01.flac"), Some(slot_of_j1(0)))]
        );
        assert!(
            !deps
                .ledger_events()
                .iter()
                .any(|e| matches!(e, JobEvent::ImportQueued(_))),
            "01 was imported before 02 was sent again"
        );
        assert_eq!(importer.calls(), 0);
        assert_eq!(
            *started.enqueued.lock().unwrap(),
            vec![(
                "j1".to_string(),
                vec![(1, "q\\02.flac".to_string())],
                vec![],
                ImportMode::Album,
                Some("b1".to_string())
            )],
            "02 is sent again into b1, whose monitor holds 01"
        );
    }

    #[tokio::test]
    async fn an_album_whose_every_file_is_on_disk_hands_them_all_to_its_monitor() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("music");
        let b1 = album_in_b1(
            &ledger,
            &db,
            &library,
            vec![
                (0, item("peer_a", "One", "q\\01.flac")),
                (1, item("peer_a", "Two", "q\\02.flac")),
            ],
        )
        .await;
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![
                transfer("peer_a", "q\\01.flac", "t-01", DownloadState::Completed)
                    .with_batch("b1".into(), "Come Over".into())
                    .with_job(slot_of_j1(0)),
            ],
        });
        ledger.settled().await;
        // Both finished while Soulful was down, and slskd cleared their records.
        let folder = tmp.path().join(&b1.destination);
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["01.flac", "02.flac"] {
            std::fs::write(folder.join(name), test_audio(100)).unwrap();
        }
        let started = Started::on(StubBackend::new(vec![]));
        let deps = RecordingDeps::new(Arc::new(StubImporter::new()));
        let queue = ImportQueue::new(deps.clone());

        reconcile_in(&db, &ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        // It has nothing to watch, so it imports them at once, as one album.
        assert_eq!(
            *started.watched.lock().unwrap(),
            vec![("b1".into(), "Come Over".into(), vec![])]
        );
        assert_eq!(
            *started.found.lock().unwrap(),
            vec![
                (folder.join("01.flac"), Some(slot_of_j1(0))),
                (folder.join("02.flac"), Some(slot_of_j1(1)))
            ]
        );
        assert!(started.enqueued.lock().unwrap().is_empty());
        assert!(!deps
            .ledger_events()
            .iter()
            .any(|e| matches!(e, JobEvent::ImportQueued(_))));
    }

    #[tokio::test]
    async fn a_downloading_slot_resumes_in_the_batch_its_row_names() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        stub.set_listing(vec![transfer(
            "peer_a",
            "d/01.flac",
            "t-d01",
            DownloadState::InProgress,
        )]);
        let started = Started::on(stub.clone());
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::Queued,
            None,
            vec![(0, item("peer_a", "One", "d/01.flac"))],
        )
        .await;
        // A later enqueue of the job's other files went to batch b2.
        ledger.record(JobEvent::Enqueued {
            job: "j1".into(),
            monitor_batch_id: "b2".into(),
            batch_label: "Other".into(),
            request: "r-b2".into(),
            transfer_policy: None,
        });
        let album = AskedAlbum {
            artist: "Kowloon".into(),
            title: "Come Over".into(),
        };
        let row = transfer("peer_a", "d/01.flac", "t-d01", DownloadState::InProgress);
        let row = DownloadProgress {
            asked_album: Some(album.clone()),
            ..row.with_batch("b1".into(), "Come Over".into())
        };
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row.with_job(JobSlot {
                job: "j1".into(),
                slot: 0,
            })],
        });
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;

        let watched: Vec<(String, String)> = started
            .watched
            .lock()
            .unwrap()
            .iter()
            .map(|(batch, label, _)| (batch.clone(), label.clone()))
            .collect();
        assert_eq!(watched, vec![("b1".to_string(), "Come Over".to_string())]);
        assert_eq!(*started.watched_albums.lock().unwrap(), vec![Some(album)]);
    }

    #[tokio::test]
    async fn a_backend_that_cannot_be_had_fails_only_the_slots_whose_picks_are_on_it() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let on_b = StubBackend::new(vec![]);
        on_b.set_listing(vec![transfer(
            "peer_b",
            "b/01.flac",
            "t-b01",
            DownloadState::InProgress,
        )]);
        let started = Started::on(StubBackend::new(vec![])).with("b", on_b.clone());
        let unknown = BackendLookupError::Unknown("a".into());
        started.backends.fail("a", unknown.clone());
        let slot = |job: &str, slot| JobSlot {
            job: job.into(),
            slot,
        };
        // j-a's picks are on a: one file downloads in bx, the other is still queued.
        job_of(
            &ledger,
            &db,
            "j-a",
            JobState::Queued,
            None,
            vec![
                (0, item_on("a", "peer_a", "One", "a/01.flac")),
                (1, item_on("a", "peer_a", "Two", "a/02.flac")),
            ],
        )
        .await;
        enqueued_in_b1(&ledger, "j-a");
        // j-b's are on b: its downloading file's row names bx too, and the job's later send
        // went to b2, which b does not hold.
        job_of(
            &ledger,
            &db,
            "j-b",
            JobState::Queued,
            None,
            vec![
                (0, item_on("b", "peer_b", "One", "b/01.flac")),
                (1, item_on("b", "peer_b", "Two", "b/02.flac")),
            ],
        )
        .await;
        ledger.record(JobEvent::Enqueued {
            job: "j-b".into(),
            monitor_batch_id: "b2".into(),
            batch_label: "Other".into(),
            request: "r-b2".into(),
            transfer_policy: None,
        });
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![
                transfer("peer_a", "a/01.flac", "t-a01", DownloadState::InProgress)
                    .with_batch("bx".into(), "Come Over".into())
                    .with_job(slot("j-a", 0)),
                transfer("peer_b", "b/01.flac", "t-b01", DownloadState::InProgress)
                    .with_batch("bx".into(), "Come Over".into())
                    .with_job(slot("j-b", 0)),
            ],
        });
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        let failure = backend_unavailable(Stage::Transfer, &unknown);
        for n in 0..2 {
            let row = stored_row(&db, "j-a", n).await;
            assert_eq!(row.failure, Some(failure.clone()), "slot {n}");
        }
        assert_eq!(store::job_state(&db, "j-a").await, Some(JobState::Failed));
        let states: Vec<String> =
            sqlx::query_scalar("SELECT state FROM job_tracks WHERE job_id = 'j-b' ORDER BY slot")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(states, vec!["downloading", "queued"]);
        let mut asked = started.backends.asked();
        asked.sort();
        assert_eq!(asked, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(
            on_b.download_lookups(),
            vec![("peer_b".to_string(), "t-b01".to_string())]
        );
        let mut watched_on = started.watched_on.lock().unwrap().clone();
        watched_on.sort();
        assert_eq!(
            watched_on,
            vec![
                ("b2".to_string(), "b".to_string()),
                ("bx".to_string(), "b".to_string())
            ]
        );
        let watched: Vec<WatchStart> = started.watched.lock().unwrap().clone();
        assert!(watched.contains(&(
            "bx".into(),
            "Come Over".into(),
            vec![("t-b01".into(), slot("j-b", 0))]
        )));
        assert_eq!(
            *started.enqueued_on.lock().unwrap(),
            vec![("j-b".to_string(), "b".to_string(), on_b.id())]
        );
    }

    #[tokio::test]
    async fn a_queued_job_whose_files_are_on_two_backends_fails_and_asks_neither() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let picks = vec![
            (0, item_on("a", "peer_a", "One", "a/01.flac")),
            (1, item_on("b", "peer_b", "Two", "b/02.flac")),
        ];
        let items: Vec<DownloadableItem> = picks.iter().map(|(_, item)| item.clone()).collect();
        let mixed = backend_of(&items).unwrap_err();
        job_of(&ledger, &db, "j1", JobState::Queued, None, picks).await;
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        for n in 0..2 {
            let row = stored_row(&db, "j1", n).await;
            assert_eq!(row.failure, Some(mixed.clone()), "slot {n}");
        }
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        assert!(started.nothing());
        assert!(started.backends.asked().is_empty());
    }

    #[tokio::test]
    async fn an_unreadable_job_or_slot_ends_failed_and_the_rest_resume() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let one = || vec![(0, item("peer_a", "One", "01.flac"))];
        job_of(&ledger, &db, "bad-job", JobState::Queued, None, one()).await;
        job_of(
            &ledger,
            &db,
            "bad-slot",
            JobState::Queued,
            None,
            vec![
                (0, item("peer_a", "One", "01.flac")),
                (1, item("peer_a", "Two", "02.flac")),
            ],
        )
        .await;
        ledger.settled().await;
        for (sql, id) in [
            ("UPDATE jobs SET wanted = '{' WHERE id = ?", "bad-job"),
            (
                "UPDATE job_tracks SET last_row = '{' WHERE job_id = ? AND slot = 0",
                "bad-slot",
            ),
        ] {
            sqlx::query(sql).bind(id).execute(&db).await.unwrap();
        }

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        assert_eq!(
            store::job_state(&db, "bad-job").await,
            Some(JobState::Failed)
        );
        // Its own record cannot be read: a failure of reading what was asked, at input.
        let failure: String = sqlx::query_scalar("SELECT failure FROM jobs WHERE id = 'bad-job'")
            .fetch_one(&db)
            .await
            .unwrap();
        let failure: Failure = serde_json::from_str(&failure).unwrap();
        assert_eq!(
            (failure.code, failure.stage),
            (FailureCode::ServerRestarted, Stage::Input)
        );
        let states: Vec<String> = sqlx::query_scalar(
            "SELECT state FROM job_tracks WHERE job_id = 'bad-slot' ORDER BY slot",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(states, vec!["failed", "queued"]);
        let enqueued: Vec<(String, Vec<(u32, String)>)> = started
            .enqueued
            .lock()
            .unwrap()
            .iter()
            .map(|(job, items, ..)| (job.clone(), items.clone()))
            .collect();
        assert_eq!(
            enqueued,
            vec![("bad-slot".to_string(), vec![(1, "02.flac".to_string())])]
        );
    }

    #[tokio::test]
    async fn a_job_waiting_for_a_source_is_left_waiting_and_can_still_be_picked() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        ledger.record_search(search("s1")).await.unwrap();
        job_of(
            &ledger,
            &db,
            "j1",
            JobState::NeedsSourceChoice,
            Some("s1"),
            vec![],
        )
        .await;
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        assert!(started.nothing());
        assert_eq!(
            store::job_state(&db, "j1").await,
            Some(JobState::NeedsSourceChoice)
        );
        let claimed = ledger
            .claim_source_choice(
                &UserId::new("alice"),
                "s1",
                "alice-folder",
                &DownloadQuery::new(vec![]),
                vec![],
                None,
            )
            .await
            .unwrap();
        assert_eq!(claimed.job.map(|c| c.id), Some("j1".to_string()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failover_cut_short_resumes_the_transfer_it_sent() {
        let base = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        // The failover enqueued peer_b's copy and Soulful stopped before it
        // recorded the row; peer_a's transfer was not cancelled yet. peer_b
        // also holds an earlier download of the file.
        stub.set_listing(vec![
            transfer("peer_a", "a/01.flac", "t-a01", DownloadState::InProgress),
            in_request(
                transfer("peer_b", "b/01.flac", "t-b00", DownloadState::Completed),
                "r-old",
            ),
            in_request(
                transfer("peer_b", "b/01.flac", "t-b01", DownloadState::Queued),
                "r-failover",
            ),
        ]);
        let backend: Arc<dyn DownloadBackend> = stub;
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let resumed = resume_downloads(
            &backend,
            base.path(),
            &batch("X"),
            vec![(
                slot.clone(),
                SlotRecord {
                    sent_in: Some("r-failover".into()),
                    ..record(
                        0,
                        JobState::Downloading,
                        transfer("peer_a", "a/01.flac", "t-a01", DownloadState::InProgress),
                        vec![
                            Some(item("peer_a", "One", "a/01.flac")),
                            Some(item("peer_b", "One", "b/01.flac")),
                        ],
                    )
                },
            )],
            vec![],
            &HashMap::new(),
        )
        .await;
        assert_eq!(
            resumed
                .watch
                .iter()
                .map(|w| (w.transfer_id.as_str(), w.job.clone()))
                .collect::<Vec<_>>(),
            vec![("t-b01", slot.clone())]
        );
        assert_eq!(
            resumed
                .rebound
                .iter()
                .map(|r| (r.id.as_str(), r.job.clone()))
                .collect::<Vec<_>>(),
            vec![("t-b01", Some(slot))]
        );
        assert_eq!(
            resumed.abandon,
            vec![("peer_a".to_string(), "t-a01".to_string())]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_download_slskd_dropped_is_imported_when_its_file_is_there() {
        let base = tempfile::tempdir().unwrap();
        let b = batch("Come Over");
        std::fs::create_dir_all(base.path().join(&b.destination)).unwrap();
        std::fs::write(
            base.path().join(&b.destination).join("01.flac"),
            test_audio(100),
        )
        .unwrap();
        // slskd finished it while Soulful was down, and its record was cleared.
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![]);
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let resumed = resume_downloads(
            &backend,
            base.path(),
            &b,
            vec![(
                slot.clone(),
                record(
                    0,
                    JobState::Downloading,
                    transfer("peer_a", "a\\01.flac", "t-01", DownloadState::InProgress),
                    vec![Some(item("peer_a", "One", "a\\01.flac"))],
                ),
            )],
            vec![],
            &HashMap::new(),
        )
        .await;
        assert!(resumed.watch.is_empty() && resumed.failed.is_empty());
        assert_eq!(
            resumed
                .finished
                .iter()
                .map(|(f, _)| (f.path.clone(), f.row.job.clone()))
                .collect::<Vec<_>>(),
            vec![(base.path().join(&b.destination).join("01.flac"), Some(slot))]
        );
    }

    #[tokio::test]
    async fn an_mcp_job_resumes_in_every_state() {
        let (acq, _) = Acquire::for_alice().await;
        let (ledger, db) = (&acq.ledger, &acq.db);
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        let started = Started::on(stub.clone());
        let importer = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(importer.clone()));
        let file = |name: &str| {
            let source = tmp.path().join(name).join("03.flac");
            std::fs::create_dir_all(source.parent().unwrap()).unwrap();
            std::fs::write(&source, b"flac").unwrap();
            source
        };

        let searching =
            mcp_track_job(&acq, "Marrow Choir", "Ding Dong Merrily", auto_options()).await;
        let [queued, cancel_requested] =
            <[String; 2]>::try_from(queued_track_jobs(&acq, 2).await).expect("two jobs");
        // Cancelled while it held its place, before it sent anything.
        assert!(ledger
            .claim_download(&cancel_requested, MCP_DOWNLOADS_PER_USER)
            .await
            .unwrap());
        ledger
            .transition(&UserId::new("alice"), &cancel_requested, Transition::Cancel)
            .await
            .unwrap();
        let two_sources = JobOptions {
            max_sources: 2,
            ..auto_options()
        };
        let downloading = downloading_track_job_with(&acq, "Silent Night", two_sources).await;
        // slskd still has its transfer.
        let listed = in_progress(&downloading, "Silent Night");
        stub.set_listing(vec![transfer(
            "peer_a",
            &listed.item,
            &listed.id,
            DownloadState::InProgress,
        )]);
        let importing = importing_track_job(&acq, "Coventry Carol", &file("importing")).await;
        let kept = kept_track_job(&acq, "The Holly and the Ivy", &file("kept")).await;
        let indexing = downloading_track_job(&acq).await;
        let slot = JobSlot {
            job: indexing.clone(),
            slot: 0,
        };
        ledger.record(JobEvent::Slots {
            state: JobState::Indexing,
            rows: vec![in_progress(&indexing, "O Holy Night").with_state(DownloadState::Imported)],
        });
        ledger.record(JobEvent::Indexing {
            slots: vec![slot],
            wait: Box::new(IndexWait {
                import: "/downloads/Come Over [1f2e3d4c]/03.flac".into(),
                library: "/music".into(),
                items: vec![ImportedItem {
                    path: "Marrow Choir/Winter Songs/03 O Holy Night.flac".into(),
                    recording_mbid: None,
                    artist: "Marrow Choir".into(),
                    title: "O Holy Night".into(),
                    album: "Winter Songs".into(),
                    beets_id: None,
                    release_mbid: None,
                    match_per_mille: None,
                }],
                since: 0,
                baseline: None,
                checked: None,
            }),
        });
        ledger.settled().await;

        reconcile_in(db, ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        assert_eq!(*started.driven.lock().unwrap(), vec![searching, queued]);
        assert!(started.enqueued.lock().unwrap().is_empty());
        assert!(started.searched.lock().unwrap().is_empty());
        assert_eq!(
            store::job_state(db, &cancel_requested).await,
            Some(JobState::Cancelled)
        );
        let watched = started.watched.lock().unwrap().clone();
        assert_eq!(
            (watched.iter())
                .map(|(_, _, transfers)| transfers.clone())
                .collect::<Vec<_>>(),
            vec![vec![(
                listed.id.clone(),
                JobSlot {
                    job: downloading.clone(),
                    slot: 0
                }
            )]]
        );
        assert_eq!(
            *started.rules.lock().unwrap(),
            vec![(watched[0].0.clone(), DuplicateRule::Skip, vec![2])]
        );
        tokio::time::timeout(Duration::from_secs(10), async {
            while importer.calls() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await
            }
        })
        .await
        .expect("the interrupted import ran again");
        assert_eq!(importer.duplicate_runs(), vec![DuplicateRun::Skip]);
        let alice = UserId::new("alice");
        let kept_file = file_of("a", "The Holly and the Ivy");
        assert!(queue.import_choices(&alice, &kept_file).is_ok());
        let restored = queue.kept(&alice, &kept_file).unwrap();
        queue.discard(&alice, &kept_file).await.unwrap();
        assert_eq!(
            restored.stored().map(|s| (s.sources, s.duplicates)),
            Some((vec![file("kept")], DuplicateRule::Skip))
        );
        assert_eq!(
            store::job_state(db, &importing).await,
            Some(JobState::Importing)
        );
        assert_eq!(
            store::job_state(db, &kept).await,
            Some(JobState::NeedsDecision)
        );
        assert_eq!(
            store::job_state(db, &indexing).await,
            Some(JobState::Indexing)
        );
    }

    #[tokio::test]
    async fn a_cancel_requested_before_a_restart_is_marked_again() {
        let (acq, _) = Acquire::for_alice().await;
        let (ledger, db) = (&acq.ledger, &acq.db);
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        let started = Started::on(stub.clone());
        let queue = ImportQueue::new(RecordingDeps::new(Arc::new(StubImporter::new())));
        let alice = UserId::new("alice");
        let downloading = downloading_track_job_with(&acq, "Gaudete", auto_options()).await;
        let listed = in_progress(&downloading, "Gaudete");
        stub.set_listing(vec![transfer(
            "peer_a",
            &listed.item,
            &listed.id,
            DownloadState::InProgress,
        )]);
        // Queued, its file recorded as sent, which slskd no longer holds.
        let sent = queued_track_jobs(&acq, 1).await.remove(0);
        assert!(ledger
            .claim_download(&sent, MCP_DOWNLOADS_PER_USER)
            .await
            .unwrap());
        ledger.record(JobEvent::Enqueued {
            job: sent.clone(),
            monitor_batch_id: uuid::Uuid::new_v4().to_string(),
            batch_label: "Song Number 1".into(),
            request: uuid::Uuid::new_v4().to_string(),
            transfer_policy: None,
        });
        for job in [&downloading, &sent] {
            ledger
                .transition(&alice, job, Transition::Cancel)
                .await
                .unwrap();
            // The restart lost the mark the cancel set.
            TransferRegistry::global().reopen_job(job);
        }
        ledger.settled().await;

        reconcile_in(db, ledger, &queue, &started, tmp.path()).await;
        ledger.settled().await;

        let steps = started.steps.lock().unwrap().clone();
        assert_eq!(
            steps,
            vec![
                format!("cancel_job {downloading}"),
                format!("cancel_job {sent}"),
                format!("watch {downloading}"),
            ]
        );
        assert!(
            started.enqueued.lock().unwrap().is_empty(),
            "nothing sent again"
        );
        assert_eq!(store::job_state(db, &sent).await, Some(JobState::Cancelled));
    }

    #[tokio::test]
    async fn an_mcp_job_whose_transfer_another_batch_holds_fails_and_is_not_dismissed() {
        let (acq, _) = Acquire::for_alice().await;
        let (ledger, db) = (&acq.ledger, &acq.db);
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let job = downloading_track_job_with(&acq, "In the Bleak Midwinter", auto_options()).await;
        let listed = in_progress(&job, "In the Bleak Midwinter");
        stub.set_listing(vec![transfer(
            "peer_a",
            &listed.item,
            &listed.id,
            DownloadState::InProgress,
        )]);
        // A request since startup: another of alice's batches downloads the file into her folder.
        let record = store::job_record(db, &job, &UserId::new("alice"))
            .await
            .unwrap()
            .unwrap();
        TransferRegistry::global().claim(
            &[transfer_key(backend.id(), "peer_a", &listed.item)],
            &BatchRef::new(
                TransferOwner {
                    user_id: UserId::new("alice"),
                    batch_id: uuid::Uuid::new_v4().to_string(),
                },
                "Winter Songs".into(),
                PathBuf::from(&record.folder.path),
                ImportMode::Singleton,
                DEFAULT_DOWNLOAD_BACKEND.to_string(),
            ),
        );
        let started = Started::on(stub);

        reconcile_in(db, ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        assert!(started.watched.lock().unwrap().is_empty());
        let slot: String =
            sqlx::query_scalar("SELECT state FROM job_tracks WHERE job_id = ? AND slot = 0")
                .bind(&job)
                .fetch_one(db)
                .await
                .unwrap();
        assert_eq!(slot, "failed");
        assert_eq!(store::job_state(db, &job).await, Some(JobState::Failed));
        assert_eq!(
            stored_row(db, &job, 0).await.failure,
            Some(file_taken_by_another_download())
        );
    }

    #[tokio::test]
    async fn an_mcp_job_resumes_without_other_sources_when_flagged_ones_cannot_be_told() {
        let (acq, _) = Acquire::for_alice().await;
        let (ledger, db) = (&acq.ledger, &acq.db);
        let tmp = tempfile::tempdir().unwrap();
        let stub = StubBackend::new(vec![]);
        // peer_a downloads; its search also found peer_b.
        let job = downloading_track_job_with(&acq, "Coventry Carol", auto_options()).await;
        let listed = in_progress(&job, "Coventry Carol");
        stub.set_listing(vec![transfer(
            "peer_a",
            &listed.item,
            &listed.id,
            DownloadState::InProgress,
        )]);
        // A finished attempt whose failure is not JSON: no source's recent failures can be read.
        sqlx::query(
            "INSERT INTO job_attempts (job_id, slot, n, source, ended_at, failure) \
             VALUES (?, 0, 99, 'peer_x', strftime('%s', 'now'), 'not json')",
        )
        .bind(&job)
        .execute(db)
        .await
        .unwrap();
        let started = Started::on(stub);

        reconcile_in(db, ledger, &queue(), &started, tmp.path()).await;

        assert_eq!(started.watched.lock().unwrap().len(), 1);
        assert_eq!(*started.standing_by.lock().unwrap(), vec![vec![false]]);
    }

    #[tokio::test]
    async fn a_find_sources_search_cut_off_by_a_restart_ends_and_a_jobs_search_is_left_to_it() {
        let (acq, _) = Acquire::for_alice().await;
        let (ledger, db) = (&acq.ledger, &acq.db);
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        let alice = UserId::new("alice");
        let job = mcp_track_job(&acq, "Marrow Choir", "O Holy Night", auto_options()).await;
        let job_search = store::job_record(db, &job, &alice)
            .await
            .unwrap()
            .unwrap()
            .search_id
            .unwrap();
        let running = |id: &str, spec: Option<StoredSpec>| NewSearch {
            id: id.into(),
            user: alice.clone(),
            backend: Some("slskd".into()),
            query: DownloadQuery::new(vec![]),
            spec,
        };
        for search in [
            running(&job_search, Some(StoredSpec::default())),
            running("find", Some(StoredSpec::default())),
            running("ui", None),
        ] {
            ledger.record_search(search).await.unwrap();
        }

        reconcile_in(db, ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        let failure_of = |id: &'static str| async move {
            let stored = store::search_of(db, id, &UserId::new("alice")).await;
            stored.unwrap().unwrap().failure
        };
        assert_eq!(failure_of("find").await, Some(server_restarted_search()));
        assert_eq!(
            failure_of("ui").await,
            None,
            "a web UI search is polled again"
        );
        let job_search = store::search_of(db, &job_search, &alice).await.unwrap();
        assert_eq!(job_search.unwrap().failure, None);
        assert_eq!(*started.driven.lock().unwrap(), vec![job]);
    }

    #[tokio::test]
    async fn a_job_ended_at_startup_keeps_why_as_its_failure() {
        let (ledger, db) = ledger().await;
        let tmp = tempfile::tempdir().unwrap();
        let started = Started::on(StubBackend::new(vec![]));
        job_of(&ledger, &db, "no-search", JobState::Searching, None, vec![]).await;
        job_of(&ledger, &db, "no-files", JobState::Queued, None, vec![]).await;
        ledger.settled().await;

        reconcile_in(&db, &ledger, &queue(), &started, tmp.path()).await;
        ledger.settled().await;

        for (id, stage, why) in [
            (
                "no-search",
                Stage::SourceSearch,
                "it is searching without a search",
            ),
            (
                "no-files",
                Stage::Enqueue,
                "it stopped before it had files to download",
            ),
        ] {
            let stored: String = sqlx::query_scalar("SELECT failure FROM jobs WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
            let f: Failure = serde_json::from_str(&stored).unwrap();
            assert_eq!(
                (f.code, f.stage, f.retry, f.message),
                (
                    FailureCode::ServerRestarted,
                    stage,
                    RetryAdvice::SameSourceLater,
                    format!("Soulbeet restarted and could not resume this job: {why}")
                )
            );
        }
    }

    #[test]
    fn a_slot_picked_again_resumes_from_its_current_pick() {
        let b = batch("Come Over");
        let mut downloads = Downloads {
            ctx: crate::core::test_ctx("alice"),
            batch: b,
            slots: Vec::new(),
            queued: Vec::new(),
            pools: HashMap::new(),
            wanted_durations: HashMap::new(),
        };
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        // An earlier search's pick, then this search's peer_a and its failover to peer_b.
        let record = SlotRecord {
            pick_n: 2,
            ..record(
                0,
                JobState::Downloading,
                transfer("peer_b", "b/01.flac", "t-b01", DownloadState::InProgress),
                vec![
                    Some(item("peer_x", "One", "x/01.flac")),
                    Some(item("peer_a", "One", "a/01.flac")),
                    Some(item("peer_b", "One", "b/01.flac")),
                ],
            )
        };
        let candidates = [
            group("peer_a", vec![item("peer_a", "One", "a/01.flac")], 0.9),
            group("peer_b", vec![item("peer_b", "One", "b/01.flac")], 0.8),
            group("peer_c", vec![item("peer_c", "One", "c/01.flac")], 0.7),
        ];
        downloads.add(slot.clone(), record, &candidates, 3, None);
        assert_eq!(
            downloads.pools[&slot],
            (vec![item("peer_c", "One", "c/01.flac")], 2, 3),
            "the earlier pick's source counts against no cap of this one"
        );
    }
}
