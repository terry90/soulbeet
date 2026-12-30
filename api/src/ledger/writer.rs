//! The writer task: the one place the ledger is written, applying each write
//! in the order it was sent.

use super::store::CONTINUED;
use super::{
    items_label, job_state, recording_keys, waiting, Admitted, BatchOrigin, Claim, ClaimedJob,
    ImportDone, IndexWait, JobEvent, JobState, KeyReservation, LedgerError, LiveRows, LookedAgain,
    NewJob, NewJobBatch, NewSearch, OrderEntry, Pruned, RecordingKeys, RequestKey, SearchOutcome,
    SlotResult, Transition, Transitioned, FILLABLE_SQL, JOB_KEPT_SECS, KEY_KEPT_SECS,
    MCP_UNFINISHED_JOBS_PER_USER, SEARCH_KEPT_SECS, TERMINAL_SQL,
};
use crate::auth::UserId;
use crate::core::library::DURATION_TOLERANCE_S;
use crate::transfer_registry::TransferRegistry;
use serde_json::{Map, Value};
use shared::download::{
    DownloadProgress, DownloadQuery, DownloadState, DownloadableGroup, DownloadableItem,
    IndexState, JobSlot, LibraryCheck, LibraryLook, SearchStats,
};
use shared::failure::{Failure, FailureCode, Stage};
use shared::metadata::Track;
use soulbeet::ImportMode;
use sqlx::sqlite::SqliteQueryResult;
use sqlx::{Sqlite, SqliteConnection, SqlitePool};
use std::collections::{HashMap, HashSet};
use std::mem::Discriminant;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::warn;

pub(super) type Reply<T> = oneshot::Sender<Result<T, LedgerError>>;

/// Maximum unfinished playlist-import jobs allowed per user at one time.
const IMPORT_UNFINISHED_JOBS_PER_USER: u32 = 500;

/// What the writer reads its writes from, sends its change numbers and freed places on and keeps
/// the live rows in.
pub(super) struct Inbox {
    pub(super) writes: mpsc::UnboundedReceiver<Write>,
    pub(super) changed: watch::Sender<i64>,
    pub(super) freed: watch::Sender<u64>,
    pub(super) live: LiveRows,
}

pub(super) enum Write {
    Create {
        job: Box<NewJob>,
        search: Option<Box<NewSearch>>,
        policy: Option<Box<super::TransferPolicy>>,
        reply: Reply<()>,
    },
    CreateBatch {
        batch: NewJobBatch,
        jobs: Vec<NewJob>,
        reply: Reply<Vec<Admitted>>,
    },
    ClaimDownload {
        job: String,
        limit: u32,
        reply: Reply<bool>,
    },
    Transition {
        user: UserId,
        job: String,
        change: Box<Transition>,
        reply: Reply<Transitioned>,
    },
    LookAgain {
        user: UserId,
        looks: Vec<LibraryLook>,
        /// The songs that are not looked for so soon again.
        just_missed: HashSet<JobSlot>,
        now: i64,
        reply: Reply<LookedAgain>,
    },
    RecordSearch {
        search: Box<NewSearch>,
        reply: Reply<()>,
    },
    StoreCandidates {
        search_id: String,
        groups: Vec<DownloadableGroup>,
        reply: Reply<()>,
    },
    KeepTracklist {
        search_id: String,
        album_id: String,
        tracks: Vec<Track>,
        reply: Reply<()>,
    },
    SearchEnded {
        id: String,
        outcome: SearchOutcome,
        reply: Reply<()>,
    },
    ClaimSourceChoice {
        user: UserId,
        search_id: String,
        folder_id: String,
        wanted: Box<DownloadQuery>,
        picked: Vec<(u32, DownloadableItem)>,
        override_import_mode: Option<ImportMode>,
        reply: Reply<Claim>,
    },
    Prune {
        now: i64,
        reply: Reply<Pruned>,
    },
    ReserveKey {
        key: RequestKey,
        args_hash: String,
        instance: String,
        now: i64,
        reply: Reply<KeyReservation>,
    },
    FinishKey {
        key: RequestKey,
        document: String,
        is_error: bool,
        reply: Reply<()>,
    },
    ReleaseKey {
        key: RequestKey,
        instance: String,
        reply: Reply<()>,
    },
    SetPlaylist {
        batch: String,
        playlist_id: String,
        order: Vec<OrderEntry>,
        reply: Reply<()>,
    },
    SetPlaylistOrder {
        batch: String,
        order: Vec<OrderEntry>,
        hidden_dropped: u32,
        reply: Reply<()>,
    },
    SetPlaylistFailure {
        batch: String,
        failure: Option<Failure>,
        reply: Reply<()>,
    },
    RemoveFollowlessBatch {
        batch: String,
        reply: Reply<()>,
    },
    Event(JobEvent),
    /// An event whose sender waits until it is stored.
    Stored {
        event: Box<JobEvent>,
        reply: Reply<()>,
    },
    /// Answered once every write sent before it is applied.
    Settled {
        reply: Reply<()>,
    },
}

impl From<sqlx::Error> for LedgerError {
    fn from(e: sqlx::Error) -> Self {
        LedgerError(e.to_string())
    }
}

impl From<serde_json::Error> for LedgerError {
    fn from(e: serde_json::Error) -> Self {
        LedgerError(e.to_string())
    }
}

/// Starts the writer on `db`, counting changes on from the last one stored and marking jobs in
/// `registry`.
pub(super) fn spawn(db: SqlitePool, inbox: Inbox, registry: &'static TransferRegistry) {
    let Inbox {
        mut writes,
        changed,
        freed,
        live,
    } = inbox;
    tokio::spawn(async move {
        let seq = sqlx::query_scalar("SELECT COALESCE(MAX(changed_seq), 0) FROM jobs")
            .fetch_one(&db)
            .await
            .unwrap_or_else(|e| {
                warn!("Could not read the job ledger's last change number, counting from 0: {e}");
                0
            });
        changed.send_if_modified(|last| std::mem::replace(last, seq) != seq);
        let mut writer = Writer {
            db,
            stored: HashMap::new(),
            registry,
            changed,
            freed,
            seq,
            pending: Pending::default(),
            live,
        };
        while let Some(write) = writes.recv().await {
            writer.apply(write).await;
        }
    });
}

/// What a slot's stored row is, as far as a new row of it is compared. A row
/// of another transfer is always stored: a failover or an adoption rebinds
/// the slot, and a restart must find the transfer it rebound to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowKey {
    state: JobState,
    row: Discriminant<DownloadState>,
    failure: Option<FailureCode>,
    index: Option<Discriminant<IndexState>>,
    tries_again_at: Option<i64>,
    /// The transfer's source and id.
    transfer: (String, String),
}

impl RowKey {
    fn of(state: JobState, row: &DownloadProgress) -> RowKey {
        RowKey {
            state,
            row: std::mem::discriminant(&row.state),
            failure: row.failure.as_ref().map(|f| f.code),
            index: row.index.as_ref().map(std::mem::discriminant),
            tries_again_at: row.tries_again_at,
            transfer: (row.source.clone(), row.id.clone()),
        }
    }
}

/// A job's cancel mark to set or drop in the transfer registry.
enum Mark {
    Cancel(String),
    Reopen(String),
}

/// What the write being made does once it commits.
#[derive(Default)]
struct Pending {
    /// Its change number, taken by its first change of a job.
    seq: Option<i64>,
    marks: Vec<Mark>,
    /// Whether it gave up a download place (D8).
    freed_place: bool,
    /// Each slot it may move, in the order first touched, with the timeline entry its state
    /// gave before. An event's write appends the entries of those that moved; a transition
    /// appends its own.
    moved: Vec<(JobSlot, Option<Entry>)>,
    /// Its changes to the live rows, in order, made once it commits: a write rolled back
    /// leaves the live rows as they were.
    live: Vec<LiveChange>,
}

/// A change to the live rows.
enum LiveChange {
    Set(JobSlot, Box<DownloadProgress>),
    Remove(JobSlot),
    /// Every live row of this job goes.
    Forget(String),
}

/// A timeline entry to append: what happened, at which stage, with the facts it names. Peer
/// text (a source, a file name, an upstream message) goes only in `facts`.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    stage: Stage,
    event: &'static str,
    facts: Map<String, Value>,
}

impl Entry {
    /// `event` at the stage of `state`.
    fn at(state: JobState, event: &'static str) -> Entry {
        let stage = match state {
            JobState::Downloading => Stage::Transfer,
            JobState::Importing | JobState::NeedsDecision => Stage::Import,
            JobState::Indexing | JobState::Done => Stage::Index,
            _ => Stage::Input,
        };
        Entry {
            stage,
            event,
            facts: Map::new(),
        }
    }

    fn fact(mut self, name: &str, value: impl Into<Value>) -> Entry {
        self.facts.insert(name.to_string(), value.into());
        self
    }

    fn slot(self, slot: u32) -> Entry {
        self.fact("slot", slot)
    }

    fn item(self, source: &str, item: &str) -> Entry {
        self.fact("source", source).fact("item", item)
    }

    /// At `failure`'s stage, with its code and message.
    fn failure(self, failure: &Failure) -> Entry {
        Entry {
            stage: failure.stage,
            ..self
                .fact("code", failure.code.as_str())
                .fact("message", failure.message.as_str())
        }
    }

    /// The entry a slot in `state` with `row` as its last row shows; None for a state before
    /// its download.
    fn of_slot(slot: u32, state: JobState, row: Option<&DownloadProgress>) -> Option<Entry> {
        if state == JobState::Downloading {
            if let Some(row) = row {
                if let Some(failure) = row.failure.as_ref().filter(|f| f.stage == Stage::Verify) {
                    return Some(
                        Entry::at(state, "verify_failed")
                            .slot(slot)
                            .item(&row.source, &row.item)
                            .failure(failure),
                    );
                }
            }
        }
        let event = match state {
            JobState::Downloading
                if row.is_some_and(|row| row.state == DownloadState::Completed) =>
            {
                "downloaded"
            }
            JobState::Downloading => "downloading",
            JobState::Importing => "importing",
            JobState::Indexing => "waiting_for_navidrome",
            JobState::Done => "in_navidrome",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
            JobState::Dismissed => "dismissed",
            JobState::NeedsDecision if state.tries_again_at(row).is_some() => {
                "waiting_to_try_again"
            }
            JobState::NeedsDecision => "waiting_for_decision",
            JobState::Searching | JobState::NeedsSourceChoice | JobState::Queued => return None,
        };
        let entry = Entry::at(state, event).slot(slot);
        Some(match (state, row) {
            (JobState::Downloading, Some(row)) => entry.item(&row.source, &row.item),
            (JobState::Failed | JobState::NeedsDecision, Some(row)) => match &row.failure {
                Some(failure) => entry.failure(failure),
                None => entry,
            },
            _ => entry,
        })
    }
}

/// Which of a job's slots `fail_slots` fails.
enum Failing {
    Unfinished,
    All,
}

struct Writer {
    db: SqlitePool,
    /// The key of the row last stored for each slot of an unfinished job. A
    /// slot missing here stores its next row.
    stored: HashMap<JobSlot, RowKey>,
    registry: &'static TransferRegistry,
    changed: watch::Sender<i64>,
    /// Counts the writes that gave up a download place.
    freed: watch::Sender<u64>,
    /// The change number of the last write that changed a job.
    seq: i64,
    pending: Pending,
    live: LiveRows,
}

impl Writer {
    async fn apply(&mut self, write: Write) {
        match write {
            Write::Create {
                job,
                search,
                policy,
                reply,
            } => {
                let created = self
                    .create(*job, search.map(|s| *s), policy.as_deref())
                    .await;
                self.finish(reply, "record a job", created)
            }
            Write::CreateBatch { batch, jobs, reply } => {
                let created = self.create_batch(batch, jobs).await;
                self.finish(reply, "record a batch of jobs", created)
            }
            Write::ClaimDownload { job, limit, reply } => {
                let claimed = claim_download(&self.db, &job, limit).await;
                self.finish(reply, "claim a download place", claimed)
            }
            Write::Transition {
                user,
                job,
                change,
                reply,
            } => {
                let changed = self.transition(&user, &job, *change).await;
                self.finish(reply, "change a job's state", changed)
            }
            Write::LookAgain {
                user,
                looks,
                just_missed,
                now,
                reply,
            } => {
                let looked = self.look_again(&user, &looks, &just_missed, now).await;
                self.finish(reply, "wait for Navidrome again", looked)
            }
            Write::RecordSearch { search, reply } => {
                let recorded = insert_search(&self.db, *search).await;
                self.finish(reply, "record a search", recorded)
            }
            Write::StoreCandidates {
                search_id,
                groups,
                reply,
            } => {
                let stored = store_candidates(&self.db, &search_id, &groups).await;
                self.finish(reply, "store a search's candidates", stored)
            }
            Write::KeepTracklist {
                search_id,
                album_id,
                tracks,
                reply,
            } => {
                let kept = keep_tracklist(&self.db, &search_id, &album_id, &tracks).await;
                self.finish(reply, "keep an album's tracklist", kept)
            }
            Write::SearchEnded { id, outcome, reply } => {
                let ended = self.search_ended(&id, outcome).await;
                self.finish(reply, "store how a search ended", ended)
            }
            Write::ClaimSourceChoice {
                user,
                search_id,
                folder_id,
                wanted,
                picked,
                override_import_mode,
                reply,
            } => {
                let claimed = self
                    .claim_source_choice(
                        &user,
                        &search_id,
                        &folder_id,
                        &wanted,
                        picked,
                        override_import_mode,
                    )
                    .await;
                self.finish(reply, "claim a job waiting for a source", claimed)
            }
            Write::Prune { now, reply } => {
                let pruned = self.prune(now).await;
                self.finish(reply, "remove expired rows", pruned)
            }
            Write::ReserveKey {
                key,
                args_hash,
                instance,
                now,
                reply,
            } => {
                let reserved = reserve_key(&self.db, &key, &args_hash, &instance, now).await;
                self.finish(reply, "reserve a request key", reserved)
            }
            Write::FinishKey {
                key,
                document,
                is_error,
                reply,
            } => {
                let stored = finish_key(&self.db, &key, &document, is_error).await;
                self.finish(reply, "store a request key's result", stored)
            }
            Write::ReleaseKey {
                key,
                instance,
                reply,
            } => {
                let released = release_key(&self.db, &key, &instance).await;
                self.finish(reply, "release a request key", released)
            }
            Write::SetPlaylist {
                batch,
                playlist_id,
                order,
                reply,
            } => {
                let set = set_playlist(&self.db, &batch, &playlist_id, &order).await;
                self.finish(reply, "store a batch's playlist", set)
            }
            Write::SetPlaylistOrder {
                batch,
                order,
                hidden_dropped,
                reply,
            } => {
                let set = set_playlist_order(&self.db, &batch, &order, hidden_dropped).await;
                self.finish(reply, "store a batch's playlist order", set)
            }
            Write::SetPlaylistFailure {
                batch,
                failure,
                reply,
            } => {
                let set = set_playlist_failure(&self.db, &batch, failure.as_ref()).await;
                self.finish(reply, "store a batch's playlist failure", set)
            }
            Write::RemoveFollowlessBatch { batch, reply } => {
                let removed = remove_followless_batch(&self.db, &batch).await;
                self.finish(reply, "remove a batch that follows nothing", removed)
            }
            Write::Event(event) => {
                let recorded = self.event(event).await;
                self.settle(recorded.is_ok());
                if let Err(e) = recorded {
                    warn!("Could not record a job's change in the job ledger: {e}");
                }
            }
            Write::Stored { event, reply } => {
                let stored = self.event(*event).await;
                self.finish(reply, "record a job's change", stored)
            }
            Write::Settled { reply } => {
                let _ = reply.send(Ok(()));
            }
        }
    }

    /// Settles the write, then logs a failure and answers its sender.
    fn finish<T>(&mut self, reply: Reply<T>, what: &str, result: Result<T, LedgerError>) {
        self.settle(result.is_ok());
        answer(reply, what, result);
    }

    /// After a write: when it committed, sets and drops its cancel marks, changes the live rows,
    /// sends its change number and counts the place it freed; otherwise forgets them.
    fn settle(&mut self, committed: bool) {
        let Pending {
            seq,
            marks,
            freed_place,
            live,
            ..
        } = std::mem::take(&mut self.pending);
        if !committed {
            return;
        }
        let mut rows = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for change in live {
            match change {
                LiveChange::Set(slot, row) => {
                    rows.insert(slot, *row);
                }
                LiveChange::Remove(slot) => {
                    rows.remove(&slot);
                }
                LiveChange::Forget(job) => rows.retain(|slot, _| slot.job != job),
            }
        }
        drop(rows);
        for mark in marks {
            match mark {
                Mark::Cancel(job) => self.registry.cancel_job(&job),
                Mark::Reopen(job) => self.registry.reopen_job(&job),
            }
        }
        if let Some(seq) = seq {
            self.seq = seq;
            self.changed.send_replace(seq);
        }
        if freed_place {
            self.freed.send_modify(|count| *count += 1);
        }
    }

    /// Records `event`, forgetting the stored row keys when it fails.
    async fn event(&mut self, event: JobEvent) -> Result<(), LedgerError> {
        let recorded = self.record(event).await;
        if recorded.is_err() {
            // The keys may name rows the failed transaction did not
            // store; a slot without one stores its next row.
            self.stored.clear();
        }
        recorded
    }

    async fn record(&mut self, event: JobEvent) -> Result<(), LedgerError> {
        if let JobEvent::Slots { state, rows } = &event {
            // Most rows are progress ticks of a stored state: they only move the live rows,
            // without a connection taken.
            let mut changed = false;
            for row in rows {
                let Some(slot) = &row.job else { continue };
                if self.changes(slot, *state, row) {
                    changed = true;
                } else if !state.is_terminal() {
                    self.live
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(slot.clone(), row.clone());
                }
            }
            if !changed {
                return Ok(());
            }
        }
        let mut tx = begin(&self.db).await?;
        let mut jobs = HashSet::new();
        match event {
            JobEvent::NeedsSourceChoice { job } => {
                self.set_job(&mut tx, &job, JobState::NeedsSourceChoice)
                    .await?;
                let entry = Entry::at(JobState::NeedsSourceChoice, waiting::WAITED);
                append(&mut tx, &job, entry).await?;
            }
            JobEvent::Picked { job, items } => {
                self.pick_slots(&mut tx, &job, &items).await?;
                for (slot, candidate) in &items {
                    let entry = Entry::at(JobState::Queued, "picked")
                        .slot(*slot)
                        .item(&candidate.source, &candidate.id);
                    append(&mut tx, &job, entry).await?;
                }
                jobs.insert(job);
            }
            JobEvent::Enqueued {
                job,
                monitor_batch_id,
                batch_label,
                request,
                transfer_policy,
            } => {
                sqlx::query(
                    "UPDATE jobs SET monitor_batch_id = ?, batch_label = ?, request = ?, \
                        transfer_policy = COALESCE(?, transfer_policy) WHERE id = ?",
                )
                .bind(monitor_batch_id)
                .bind(batch_label)
                .bind(request)
                .bind(
                    transfer_policy
                        .as_deref()
                        .map(serde_json::to_string)
                        .transpose()?,
                )
                .bind(&job)
                .execute(&mut *tx)
                .await?;
                self.touch(&mut tx, &job, None, now()).await?;
            }
            JobEvent::Slots { state, rows } => {
                for row in &rows {
                    if let Some(slot) = &row.job {
                        if self.store_row(&mut tx, slot, state, row).await? {
                            jobs.insert(slot.job.clone());
                        }
                    }
                }
            }
            JobEvent::Attempt {
                slot,
                candidate,
                request,
            } => {
                next_attempt(
                    &mut tx,
                    &slot,
                    candidate.as_deref(),
                    request.as_deref(),
                    None,
                )
                .await?;
                let entry = Entry::at(JobState::Downloading, "trying").slot(slot.slot);
                let entry = match &candidate {
                    Some(candidate) => entry.item(&candidate.source, &candidate.id),
                    None => entry,
                };
                append(&mut tx, &slot.job, entry).await?;
                self.touch(&mut tx, &slot.job, None, now()).await?;
            }
            JobEvent::Refused {
                slot,
                candidate,
                failure,
            } => {
                // A backend refusal ends the attempt stored before it was sent; an alternate
                // the registry refused was never sent and is a finished attempt of its own.
                let at = now();
                let sent = sqlx::query(
                    "UPDATE job_attempts SET started_at = COALESCE(started_at, ?), ended_at = ?, \
                         failure = ? \
                     WHERE job_id = ? AND slot = ? AND ended_at IS NULL AND source = ? \
                     AND json_extract(candidate, '$.id') = ? \
                     AND n = (SELECT MAX(n) FROM job_attempts WHERE job_id = ? AND slot = ?)",
                )
                .bind(at)
                .bind(at)
                .bind(serde_json::to_string(&failure)?)
                .bind(&slot.job)
                .bind(slot.slot)
                .bind(&candidate.source)
                .bind(&candidate.id)
                .bind(&slot.job)
                .bind(slot.slot)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if sent == 0 {
                    next_attempt(&mut tx, &slot, Some(&candidate), None, Some(&failure)).await?;
                }
                let entry = Entry::at(JobState::Downloading, "refused")
                    .slot(slot.slot)
                    .item(&candidate.source, &candidate.id)
                    .failure(&failure);
                append(&mut tx, &slot.job, entry).await?;
                self.touch(&mut tx, &slot.job, None, at).await?;
            }
            JobEvent::ImportQueued(import) => {
                let stored = serde_json::to_string(&*import)?;
                for (slot, row) in &import.rows {
                    self.store_row(&mut tx, slot, JobState::Importing, row)
                        .await?;
                    sqlx::query(&format!(
                        "UPDATE job_tracks SET import_job = ? \
                         WHERE job_id = ? AND slot = ? AND state NOT IN {TERMINAL_SQL}"
                    ))
                    .bind(&stored)
                    .bind(&slot.job)
                    .bind(slot.slot)
                    .execute(&mut *tx)
                    .await?;
                    jobs.insert(slot.job.clone());
                }
            }
            JobEvent::ImportDone(done) => {
                let ImportDone {
                    import,
                    rows,
                    next,
                    index,
                    results,
                } = *done;
                let kept = (next == JobState::NeedsDecision)
                    .then(|| serde_json::to_string(&import))
                    .transpose()?;
                let wait = index.map(|wait| serde_json::to_string(&wait)).transpose()?;
                // Before the slots move: `next` may end them.
                for (slot, result) in &results {
                    sqlx::query(&format!(
                        "UPDATE job_tracks SET result = ? \
                         WHERE job_id = ? AND slot = ? AND state NOT IN {TERMINAL_SQL}"
                    ))
                    .bind(serde_json::to_string(result)?)
                    .bind(&slot.job)
                    .bind(slot.slot)
                    .execute(&mut *tx)
                    .await?;
                }
                // Before the slots move too: a slot `next` ends would not store its row, and
                // with it the failure of a failed import.
                for row in &rows {
                    if let Some(slot) = &row.job {
                        if self.store_row(&mut tx, slot, next, row).await? {
                            jobs.insert(slot.job.clone());
                        }
                    }
                }
                for (slot, _) in &import.rows {
                    self.set_slot(&mut tx, slot, next).await?;
                    sqlx::query(&format!(
                        "UPDATE job_tracks SET import_job = ?, index_wait = ? \
                         WHERE job_id = ? AND slot = ? AND state NOT IN {TERMINAL_SQL}"
                    ))
                    .bind(&kept)
                    .bind(&wait)
                    .bind(&slot.job)
                    .bind(slot.slot)
                    .execute(&mut *tx)
                    .await?;
                    jobs.insert(slot.job.clone());
                }
            }
            JobEvent::Indexing { slots, wait } => {
                let wait = serde_json::to_string(&*wait)?;
                for slot in &slots {
                    self.set_slot(&mut tx, slot, JobState::Indexing).await?;
                    sqlx::query(&format!(
                        "UPDATE job_tracks SET index_wait = ? \
                         WHERE job_id = ? AND slot = ? AND state NOT IN {TERMINAL_SQL}"
                    ))
                    .bind(&wait)
                    .bind(&slot.job)
                    .bind(slot.slot)
                    .execute(&mut *tx)
                    .await?;
                    jobs.insert(slot.job.clone());
                }
            }
            JobEvent::Settled {
                state,
                rows,
                results,
            } => {
                for row in &rows {
                    let Some(slot) = &row.job else { continue };
                    let result = results
                        .iter()
                        .find(|(of, _)| of == slot)
                        .map(|(_, result)| result);
                    if self.put_row(&mut tx, slot, state, row, result).await? {
                        jobs.insert(slot.job.clone());
                    }
                }
            }
            JobEvent::Dismiss(slots) => {
                for slot in &slots {
                    self.set_slot(&mut tx, slot, JobState::Dismissed).await?;
                    jobs.insert(slot.job.clone());
                }
            }
            JobEvent::Continued { job, by } => {
                let entry = Entry::at(JobState::Searching, CONTINUED).fact("job", by);
                append(&mut tx, &job, entry).await?;
            }
            JobEvent::Unreadable(slots) => {
                for slot in &slots {
                    self.set_slot(&mut tx, slot, JobState::Failed).await?;
                    jobs.insert(slot.job.clone());
                }
            }
            JobEvent::Ended {
                job,
                state,
                failure,
            } => {
                self.end_slots(&mut tx, &job, state).await?;
                if let Some(failure) = failure {
                    sqlx::query("UPDATE jobs SET failure = ? WHERE id = ?")
                        .bind(serde_json::to_string(&failure)?)
                        .bind(&job)
                        .execute(&mut *tx)
                        .await?;
                    let mut entry = Entry::at(state, "failed").failure(&failure);
                    if failure.stage == Stage::SourceSearch {
                        attach_search_rejections(&mut tx, &job, &mut entry).await?;
                    }
                    append(&mut tx, &job, entry).await?;
                }
                self.set_job(&mut tx, &job, state).await?;
            }
        }
        for job in jobs {
            // A deleted job (D13) has no slots left to follow.
            if let Some(state) = self.followed_state(&mut tx, &job).await? {
                self.set_job(&mut tx, &job, state).await?;
            }
        }
        for (slot, before) in std::mem::take(&mut self.pending.moved) {
            let after = slot_entry(&mut tx, &slot).await?;
            if let Some(entry) = after.filter(|after| before.as_ref() != Some(after)) {
                append(&mut tx, &slot.job, entry).await?;
            }
        }
        Ok(tx.commit().await?)
    }

    /// Notes the timeline entry `slot` gives now, unless this write noted it already.
    async fn note(&mut self, tx: &mut SqliteConnection, slot: &JobSlot) -> Result<(), LedgerError> {
        if !self.pending.moved.iter().any(|(noted, _)| noted == slot) {
            let before = slot_entry(tx, slot).await?;
            self.pending.moved.push((slot.clone(), before));
        }
        Ok(())
    }

    /// `slot` reached a terminal state: it has no live row, and its open attempt ends, with
    /// `failure` when given.
    async fn slot_ended(
        &mut self,
        tx: &mut SqliteConnection,
        slot: &JobSlot,
        failure: Option<&Failure>,
    ) -> Result<(), LedgerError> {
        self.pending.live.push(LiveChange::Remove(slot.clone()));
        end_attempts(tx, slot, failure).await
    }

    /// The state `job`'s slots give it (D6); None when it has none. A job searching or waiting
    /// for a source choice whose slots all ended (a new search set them aside) keeps its state.
    async fn followed_state(
        &self,
        tx: &mut SqliteConnection,
        job: &str,
    ) -> Result<Option<JobState>, LedgerError> {
        let states: Vec<String> =
            sqlx::query_scalar("SELECT state FROM job_tracks WHERE job_id = ?")
                .bind(job)
                .fetch_all(&mut *tx)
                .await?;
        if states.is_empty() {
            return Ok(None);
        }
        let states = states
            .iter()
            .map(|s| state_named(s))
            .collect::<Result<Vec<_>, _>>()?;
        let current: String = sqlx::query_scalar("SELECT state FROM jobs WHERE id = ?")
            .bind(job)
            .fetch_one(&mut *tx)
            .await?;
        let current = state_named(&current)?;
        let set_aside = matches!(current, JobState::Searching | JobState::NeedsSourceChoice)
            && states.iter().all(|s| s.is_terminal());
        Ok(Some(if set_aside {
            current
        } else {
            job_state(&states)
        }))
    }

    /// Whether `row` of `slot`, now in `state`, differs from the row stored for it.
    fn changes(&self, slot: &JobSlot, state: JobState, row: &DownloadProgress) -> bool {
        self.stored.get(slot) != Some(&RowKey::of(state, row))
    }

    /// Puts `slot` in `state` with `row` as its last row, unless that row
    /// changes nothing the ledger keeps or the slot already ended: a slot in a
    /// terminal state never moves again. Whether it changed the slot.
    async fn store_row(
        &mut self,
        tx: &mut SqliteConnection,
        slot: &JobSlot,
        state: JobState,
        row: &DownloadProgress,
    ) -> Result<bool, LedgerError> {
        if !self.changes(slot, state, row) {
            return Ok(false);
        }
        self.put_row(tx, slot, state, row, None).await
    }

    /// Puts `slot` in `state` with `row` as its last row and `result`, when given, as its
    /// result, unless the slot already ended. Whether it changed the slot.
    async fn put_row(
        &mut self,
        tx: &mut SqliteConnection,
        slot: &JobSlot,
        state: JobState,
        row: &DownloadProgress,
        result: Option<&SlotResult>,
    ) -> Result<bool, LedgerError> {
        self.note(tx, slot).await?;
        let stored_row = serde_json::to_string(row)?;
        let result = result.map(serde_json::to_string).transpose()?;
        let stored = sqlx::query(&format!(
            "UPDATE job_tracks SET state = ?, last_row = ?, result = COALESCE(?, result) \
             WHERE job_id = ? AND slot = ? AND state NOT IN {TERMINAL_SQL}"
        ))
        .bind(state.as_str())
        .bind(&stored_row)
        .bind(&result)
        .bind(&slot.job)
        .bind(slot.slot)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if stored == 0 {
            self.pending.live.push(LiveChange::Remove(slot.clone()));
            return Ok(false);
        }
        self.stored.insert(slot.clone(), RowKey::of(state, row));
        follow_attempt(tx, slot, row, &stored_row).await?;
        if state.is_terminal() {
            self.slot_ended(tx, slot, row.failure.as_ref()).await?;
        } else {
            let row = Box::new(row.clone());
            self.pending.live.push(LiveChange::Set(slot.clone(), row));
        }
        Ok(true)
    }

    /// Puts `slot` in `state`, keeping its last row, unless it already ended.
    async fn set_slot(
        &mut self,
        tx: &mut SqliteConnection,
        slot: &JobSlot,
        state: JobState,
    ) -> Result<(), LedgerError> {
        self.note(tx, slot).await?;
        let moved = sqlx::query(&format!(
            "UPDATE job_tracks SET state = ? \
             WHERE job_id = ? AND slot = ? AND state NOT IN {TERMINAL_SQL}"
        ))
        .bind(state.as_str())
        .bind(&slot.job)
        .bind(slot.slot)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if moved > 0 {
            self.restate(slot, state);
            if state.is_terminal() {
                self.slot_ended(tx, slot, None).await?;
            }
        }
        Ok(())
    }

    /// `slot` is now in `state` and its stored row is unchanged.
    fn restate(&mut self, slot: &JobSlot, state: JobState) {
        if let Some(key) = self.stored.get_mut(slot) {
            key.state = state;
        }
    }

    /// Forgets the stored row keys and the live rows of `job`'s slots: their next rows are
    /// stored.
    fn forget(&mut self, job: &str) {
        self.stored.retain(|slot, _| slot.job != job);
        self.pending.live.push(LiveChange::Forget(job.to_string()));
    }

    /// Puts every unfinished slot of `job` in `state`.
    async fn end_slots(
        &mut self,
        tx: &mut SqliteConnection,
        job: &str,
        state: JobState,
    ) -> Result<(), LedgerError> {
        let ending: Vec<u32> = sqlx::query_scalar(&format!(
            "SELECT slot FROM job_tracks WHERE job_id = ? AND state NOT IN {TERMINAL_SQL}"
        ))
        .bind(job)
        .fetch_all(&mut *tx)
        .await?;
        for slot in ending {
            let slot = JobSlot {
                job: job.to_string(),
                slot,
            };
            self.set_slot(tx, &slot, state).await?;
        }
        Ok(())
    }

    /// Stores `items` as `job`'s slots, each queued with its candidate as its next attempt. A
    /// slot picked before (set aside by a new search, or failed) is reopened without its row,
    /// import, index wait and result, its current pick starting at that attempt.
    async fn pick_slots(
        &mut self,
        tx: &mut SqliteConnection,
        job: &str,
        items: &[(u32, DownloadableItem)],
    ) -> Result<(), LedgerError> {
        for (slot, candidate) in items {
            sqlx::query(
                "INSERT INTO job_tracks (job_id, slot, state, pick_n) VALUES (?, ?, ?, 1) \
                 ON CONFLICT (job_id, slot) DO UPDATE SET state = excluded.state, \
                     last_row = NULL, import_job = NULL, index_wait = NULL, result = NULL, \
                     pick_n = (SELECT COALESCE(MAX(n), 0) + 1 FROM job_attempts \
                               WHERE job_id = excluded.job_id AND slot = excluded.slot)",
            )
            .bind(job)
            .bind(slot)
            .bind(JobState::Queued.as_str())
            .execute(&mut *tx)
            .await?;
            let slot = JobSlot {
                job: job.to_string(),
                slot: *slot,
            };
            next_attempt(tx, &slot, Some(candidate), None, None).await?;
            self.pending.live.push(LiveChange::Remove(slot.clone()));
            self.stored.remove(&slot);
        }
        Ok(())
    }

    /// Puts `slots` of `job` in failed with `failure` on each row; a slot with no row yet gets
    /// one for its newest attempt's candidate. How many slots it failed.
    async fn fail_slots(
        &mut self,
        tx: &mut SqliteConnection,
        job: &str,
        slots: Failing,
        failure: &Failure,
    ) -> Result<usize, LedgerError> {
        let only_unfinished = match slots {
            Failing::Unfinished => format!("AND t.state NOT IN {TERMINAL_SQL}"),
            Failing::All => String::new(),
        };
        let failing: Vec<(u32, Option<String>, Option<String>)> = sqlx::query_as(&format!(
            "SELECT t.slot, t.last_row, \
                    (SELECT a.candidate FROM job_attempts a \
                     WHERE a.job_id = t.job_id AND a.slot = t.slot ORDER BY a.n DESC LIMIT 1) \
             FROM job_tracks t WHERE t.job_id = ? {only_unfinished}"
        ))
        .bind(job)
        .fetch_all(&mut *tx)
        .await?;
        for (slot, row, candidate) in &failing {
            let row = match (row, candidate) {
                (Some(row), _) => Some(serde_json::from_str::<DownloadProgress>(row)?),
                (None, Some(candidate)) => {
                    let item: DownloadableItem = serde_json::from_str(candidate)?;
                    Some(DownloadProgress::queued(
                        item.id.clone(),
                        item.source,
                        item.id,
                        0,
                    ))
                }
                // An adopted transfer that never sent a row.
                (None, None) => None,
            };
            // A stored row never holds its slot: its readers set it.
            let row = row
                .map(|row| serde_json::to_string(&row.failed_with(failure.clone())))
                .transpose()?;
            sqlx::query(
                "UPDATE job_tracks SET state = ?, last_row = COALESCE(?, last_row) \
                 WHERE job_id = ? AND slot = ?",
            )
            .bind(JobState::Failed.as_str())
            .bind(row)
            .bind(job)
            .bind(slot)
            .execute(&mut *tx)
            .await?;
            let slot = JobSlot {
                job: job.to_string(),
                slot: *slot,
            };
            end_attempts(tx, &slot, Some(failure)).await?;
        }
        self.forget(job);
        Ok(failing.len())
    }

    /// Stamps `job` as changed by this write at `at`: its change number and updated_at, its
    /// state when given, and its download place given up unless it is then queued or
    /// downloading (D8). The change number.
    async fn touch(
        &mut self,
        tx: &mut SqliteConnection,
        job: &str,
        state: Option<JobState>,
        at: i64,
    ) -> Result<i64, LedgerError> {
        let seq = self.next_seq();
        let state = state.map(JobState::as_str);
        let freed = sqlx::query(
            "UPDATE jobs SET gate_held = 0 \
             WHERE id = ? AND gate_held = 1 AND COALESCE(?, state) NOT IN ('queued', 'downloading')",
        )
        .bind(job)
        .bind(state)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        self.pending.freed_place |= freed > 0;
        // user_seq counts the job's user's changes alone: the job tools show it, never changed_seq.
        sqlx::query(
            "UPDATE jobs SET state = COALESCE(?, state), changed_seq = ?, updated_at = ?, \
             user_seq = (SELECT COALESCE(MAX(o.user_seq), 0) + 1 FROM jobs o \
                         WHERE o.user_id = jobs.user_id) \
             WHERE id = ?",
        )
        .bind(state)
        .bind(seq)
        .bind(at)
        .bind(job)
        .execute(&mut *tx)
        .await?;
        Ok(seq)
    }

    /// The change number of the write being made, taken by its first change.
    fn next_seq(&mut self) -> i64 {
        *self.pending.seq.get_or_insert(self.seq + 1)
    }

    /// Stores how search `id` ended: its candidates and stats, or its failure and the stats it
    /// has, in one statement. A search that was stored moves the change number on. When `stats`
    /// carries rejection diagnostics, also records a `Stage::SourceSearch` event on any job
    /// linked to `id`.
    async fn search_ended(&mut self, id: &str, outcome: SearchOutcome) -> Result<(), LedgerError> {
        let (candidates, stats, failure) = match outcome {
            Ok((groups, stats)) => (Some(groups), stats, None),
            Err((failure, stats)) => (None, stats, Some(failure)),
        };
        let mut tx = begin(&self.db).await?;
        let ended =
            sqlx::query("UPDATE searches SET candidates = ?, stats = ?, failure = ? WHERE id = ?")
                .bind(candidates.map(|c| serde_json::to_string(&c)).transpose()?)
                .bind(stats.as_ref().map(serde_json::to_string).transpose()?)
                .bind(failure.map(|f| serde_json::to_string(&f)).transpose()?)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        if let Some(ref s) = stats {
            if !s.rejection_counts.is_empty() || !s.top_rejected.is_empty() {
                let job_ids: Vec<String> =
                    sqlx::query_scalar("SELECT id FROM jobs WHERE search_id = ?")
                        .bind(id)
                        .fetch_all(&mut *tx)
                        .await?;
                for job_id in job_ids {
                    let mut entry = Entry {
                        stage: Stage::SourceSearch,
                        event: "search_diagnostics",
                        facts: Map::new(),
                    }
                    .fact("search_id", id)
                    .fact("response_count", s.response_count)
                    .fact("file_count", s.file_count)
                    .fact("locked_file_count", s.locked_file_count);
                    insert_rejection_facts(&mut entry.facts, s);
                    append(&mut tx, &job_id, entry).await?;
                }
            }
        }
        tx.commit().await?;
        if ended.rows_affected() > 0 {
            self.next_seq();
        }
        Ok(())
    }

    /// Puts `job` in `state` now. The change number.
    async fn set_job(
        &mut self,
        tx: &mut SqliteConnection,
        job: &str,
        state: JobState,
    ) -> Result<i64, LedgerError> {
        self.set_job_at(tx, job, state, now()).await
    }

    /// Puts `job` in `state` at `at`. A finished job's slots need no stored keys and the job no
    /// cancel mark. The change number.
    async fn set_job_at(
        &mut self,
        tx: &mut SqliteConnection,
        job: &str,
        state: JobState,
        at: i64,
    ) -> Result<i64, LedgerError> {
        let seq = self.touch(tx, job, Some(state), at).await?;
        if state.is_terminal() {
            self.forget(job);
            self.pending.marks.push(Mark::Reopen(job.to_string()));
        }
        Ok(seq)
    }

    /// Records `job` in `batch` with its picked slots.
    async fn insert_job(
        &mut self,
        tx: &mut SqliteConnection,
        job: NewJob,
        batch: &str,
        keys: RecordingKeys,
    ) -> Result<(), LedgerError> {
        let at = now();
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, import_mode, \
             state, search_id, batch_id, kind, options, mbid_key, text_key) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&job.id)
        .bind(job.user.to_string())
        .bind(job.folder_id)
        .bind(at)
        .bind(at)
        .bind(serde_json::to_string(&job.wanted)?)
        .bind(import_mode_name(job.import_mode))
        .bind(job.state.as_str())
        .bind(job.search_id)
        .bind(batch)
        .bind(job.kind.as_str())
        .bind(job.options.map(|o| serde_json::to_string(&o)).transpose()?)
        .bind(keys.mbid)
        .bind(keys.text)
        .execute(&mut *tx)
        .await?;
        self.pick_slots(tx, &job.id, &job.picked).await?;
        append(tx, &job.id, Entry::at(job.state, "requested")).await?;
        // A job made with its picks (a web UI download, download_source) has them on its
        // timeline as one picked later has.
        for (slot, candidate) in &job.picked {
            let entry = Entry::at(JobState::Queued, "picked")
                .slot(*slot)
                .item(&candidate.source, &candidate.id);
            append(tx, &job.id, entry).await?;
        }
        self.touch(tx, &job.id, None, at).await?;
        Ok(())
    }

    /// Records the web UI's `job` as a batch of its own, and first `search` when given.
    async fn create(
        &mut self,
        job: NewJob,
        search: Option<NewSearch>,
        policy: Option<&super::TransferPolicy>,
    ) -> Result<(), LedgerError> {
        let mut tx = begin(&self.db).await?;
        if let Some(search) = search {
            insert_search(&mut *tx, search).await?;
        }
        let batch = NewJobBatch {
            id: job.id.clone(),
            user: job.user.clone(),
            label: (job.wanted.album.as_ref().map(|a| &a.title))
                .or(job.wanted.tracks.first().map(|t| &t.title))
                .or(job.wanted.direct.as_ref().map(|d| &d.query))
                .cloned(),
            origin: BatchOrigin::Ui,
            for_playlist: false,
        };
        insert_batch(&mut tx, &batch).await?;
        let keys = recording_keys(&job.wanted, job.kind);
        self.insert_job(&mut tx, job, &batch.id, keys).await?;
        if let Some(policy) = policy {
            sqlx::query("UPDATE jobs SET transfer_policy = ? WHERE id = ?")
                .bind(serde_json::to_string(policy)?)
                .bind(&batch.id)
                .execute(&mut *tx)
                .await?;
        }
        Ok(tx.commit().await?)
    }

    async fn create_batch(
        &mut self,
        batch: NewJobBatch,
        jobs: Vec<NewJob>,
    ) -> Result<Vec<Admitted>, LedgerError> {
        let mut tx = begin(&self.db).await?;
        let mut written = false;
        let mut admitted = Vec::with_capacity(jobs.len());
        // What the jobs taken want, for a batch the caller did not name.
        let mut taken: Vec<DownloadQuery> = Vec::new();
        for job in jobs {
            let keys = recording_keys(&job.wanted, job.kind);
            if let Some((running, state)) = same_recording(&mut tx, &job.user, &keys).await? {
                admitted.push(Admitted::AlreadyRunning {
                    job: running,
                    state,
                });
                continue;
            }
            if matches!(batch.origin, BatchOrigin::Mcp | BatchOrigin::Import) {
                let cap = if batch.origin == BatchOrigin::Import {
                    IMPORT_UNFINISHED_JOBS_PER_USER
                } else {
                    MCP_UNFINISHED_JOBS_PER_USER
                };
                let unfinished = unfinished_origin_jobs(&mut tx, &job.user, batch.origin).await?;
                if unfinished >= cap {
                    admitted.push(Admitted::OverLimit { unfinished });
                    continue;
                }
            }
            if !written {
                insert_batch(&mut tx, &batch).await?;
                written = true;
            }
            taken.push(job.wanted.clone());
            self.insert_job(&mut tx, job, &batch.id, keys).await?;
            admitted.push(Admitted::Created);
        }
        // An import's batch keeps the places of its refused tracks too.
        let follows = batch.origin == BatchOrigin::Import
            || (admitted.iter()).any(|a| matches!(a, Admitted::AlreadyRunning { .. }));
        if !written && batch.for_playlist && follows {
            insert_batch(&mut tx, &batch).await?;
        }
        if written && batch.label.is_none() {
            // Named after the jobs it holds, not those refused.
            let wanted: Vec<&DownloadQuery> = taken.iter().collect();
            sqlx::query("UPDATE batches SET label = ? WHERE id = ?")
                .bind(items_label(&wanted))
                .bind(&batch.id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(admitted)
    }

    async fn transition(
        &mut self,
        user: &UserId,
        job: &str,
        change: Transition,
    ) -> Result<Transitioned, LedgerError> {
        let mut tx = begin(&self.db).await?;
        // `sent`: a monitor batch or a backend request is recorded for the job's current pick,
        // so its files may have reached the backend.
        type Found = (
            String,
            bool,
            bool,
            Option<String>,
            bool,
            bool,
            Option<String>,
            i64,
        );
        let found: Option<Found> = sqlx::query_as(
            "SELECT j.state, j.gate_held, j.cancel_requested, b.origin, \
                    j.monitor_batch_id IS NOT NULL OR j.request IS NOT NULL, \
                    j.options IS NOT NULL, j.search_id, j.changed_seq \
             FROM jobs j LEFT JOIN batches b ON b.id = j.batch_id \
             WHERE j.id = ? AND j.user_id = ?",
        )
        .bind(job)
        .bind(user.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((
            state,
            gate_held,
            cancel_requested,
            origin,
            sent,
            has_options,
            search_id,
            changed_seq,
        )) = found
        else {
            return Ok(Transitioned::Unknown);
        };
        let from = state_named(&state)?;
        if !change.allowed_from().contains(&from) {
            return Ok(Transitioned::Refused { state: from });
        }
        // D15: decided on a search the job no longer searches with.
        if (change.decided_on()).is_some_and(|read| search_id.as_deref() != Some(read)) {
            return Ok(Transitioned::Refused { state: from });
        }
        // Decided on the job at a change number it has moved on from.
        if (change.decided_at()).is_some_and(|read| changed_seq != read) {
            return Ok(Transitioned::Refused { state: from });
        }
        // Only a job runner batch (MCP or playlist import) holds a place before it sends, and
        // records the send first: a queued runner job without a place and without a recorded send
        // cannot have transfers. A web UI job's pipeline sends without either.
        let runner_job = matches!(
            origin.as_deref(),
            Some(o) if o == BatchOrigin::Mcp.as_str() || o == BatchOrigin::Import.as_str()
        );
        let may_have_transfers = match from {
            JobState::Downloading => true,
            JobState::Queued => !runner_job || gate_held || sent,
            _ => false,
        };
        // The slots a transition moves are on the timeline as the transition's entries.
        let picked = |event, items: &[(u32, DownloadableItem)]| -> Vec<Entry> {
            (items.iter())
                .map(|(slot, candidate)| {
                    Entry::at(JobState::Queued, event)
                        .slot(*slot)
                        .item(&candidate.source, &candidate.id)
                })
                .collect()
        };
        let mut stopped_search = None;
        let (to, entries) = match change {
            Transition::Cancel if may_have_transfers => {
                // Its transfers may exist: every monitor stops them on its next poll.
                sqlx::query("UPDATE jobs SET cancel_requested = 1 WHERE id = ?")
                    .bind(job)
                    .execute(&mut *tx)
                    .await?;
                self.pending.marks.push(Mark::Cancel(job.to_string()));
                (from, vec![Entry::at(from, "cancel_requested")])
            }
            Transition::Cancel => {
                self.end_slots(&mut tx, job, JobState::Cancelled).await?;
                if from == JobState::Searching {
                    stopped_search = search_id;
                }
                let to = JobState::Cancelled;
                (to, vec![Entry::at(to, "cancelled")])
            }
            Transition::Dismiss => {
                self.end_slots(&mut tx, job, JobState::Dismissed).await?;
                let to = JobState::Dismissed;
                (to, vec![Entry::at(to, "dismissed")])
            }
            Transition::Pick { items, .. } => {
                self.pick_slots(&mut tx, job, &items).await?;
                forget_send(&mut tx, job).await?;
                (JobState::Queued, picked("picked", &items))
            }
            Transition::AwaitChoice { .. } => {
                let to = JobState::NeedsSourceChoice;
                (to, vec![Entry::at(to, waiting::WAITED)])
            }
            Transition::SearchAgain { search_id, .. } => {
                sqlx::query("UPDATE jobs SET search_id = ? WHERE id = ?")
                    .bind(search_id)
                    .bind(job)
                    .execute(&mut *tx)
                    .await?;
                (from, vec![Entry::at(from, "searching_again")])
            }
            Transition::Fail { .. } if cancel_requested => {
                // Its user cancelled it before it could fail.
                self.end_slots(&mut tx, job, JobState::Cancelled).await?;
                let to = JobState::Cancelled;
                (to, vec![Entry::at(to, "cancelled")])
            }
            Transition::Fail { failure, .. } => {
                if self
                    .fail_slots(&mut tx, job, Failing::Unfinished, &failure)
                    .await?
                    == 0
                {
                    sqlx::query("UPDATE jobs SET failure = ? WHERE id = ?")
                        .bind(serde_json::to_string(&failure)?)
                        .bind(job)
                        .execute(&mut *tx)
                        .await?;
                }
                let to = JobState::Failed;
                let mut entry = Entry::at(to, "failed").failure(&failure);
                if failure.stage == Stage::SourceSearch {
                    attach_search_rejections(&mut tx, job, &mut entry).await?;
                }
                (to, vec![entry])
            }
            Transition::Search {
                filters: Some(_), ..
            } if !has_options => return Ok(Transitioned::NoOptions),
            Transition::Search { search_id, filters } => {
                // Every slot, ended ones too: the new search's pick reopens those it fills.
                sqlx::query("UPDATE job_tracks SET state = ? WHERE job_id = ?")
                    .bind(JobState::Dismissed.as_str())
                    .bind(job)
                    .execute(&mut *tx)
                    .await?;
                let filters = filters.map(|f| serde_json::to_string(&f)).transpose()?;
                sqlx::query(
                    "UPDATE jobs SET search_id = ?, cancel_requested = 0, failure = NULL, \
                     options = CASE WHEN ? IS NULL THEN options \
                                    ELSE json_set(options, '$.filters', json(?)) END \
                     WHERE id = ?",
                )
                .bind(search_id)
                .bind(&filters)
                .bind(&filters)
                .bind(job)
                .execute(&mut *tx)
                .await?;
                forget_send(&mut tx, job).await?;
                self.forget(job);
                self.pending.marks.push(Mark::Reopen(job.to_string()));
                let to = JobState::Searching;
                (to, vec![Entry::at(to, "searching_again")])
            }
            Transition::Queue { items, search_id } => {
                self.pick_slots(&mut tx, job, &items).await?;
                sqlx::query(
                    "UPDATE jobs SET search_id = COALESCE(?, search_id), cancel_requested = 0, \
                     failure = NULL WHERE id = ?",
                )
                .bind(search_id)
                .bind(job)
                .execute(&mut *tx)
                .await?;
                forget_send(&mut tx, job).await?;
                self.pending.marks.push(Mark::Reopen(job.to_string()));
                (JobState::Queued, picked("queued", &items))
            }
            Transition::Reject { source, failure } => {
                self.fail_slots(&mut tx, job, Failing::All, &failure)
                    .await?;
                sqlx::query(
                    "UPDATE jobs SET excluded_sources = json_insert(excluded_sources, '$[#]', ?) \
                     WHERE id = ?",
                )
                .bind(&source)
                .bind(job)
                .execute(&mut *tx)
                .await?;
                let to = JobState::Failed;
                let entry = Entry::at(to, "result_rejected")
                    .fact("source", source)
                    .failure(&failure);
                (to, vec![entry])
            }
            Transition::Reindex { now } => {
                if self.reindex(&mut tx, job, now).await? == 0 {
                    // No slot failed waiting for Navidrome: nothing changes.
                    return Ok(Transitioned::Refused { state: from });
                }
                let to = self.followed_state(&mut tx, job).await?.unwrap_or(from);
                (to, vec![Entry::at(to, "waiting_for_navidrome_again")])
            }
        };
        let seq = self.set_job(&mut tx, job, to).await?;
        for entry in entries {
            append(&mut tx, job, entry).await?;
        }
        tx.commit().await?;
        Ok(Transitioned::Applied {
            from,
            to,
            seq,
            stopped_search,
        })
    }

    /// Moves each failed slot of `job` whose row's wait for Navidrome failed at the index stage
    /// back to indexing, waiting from `now` as if its import had just ended: how many it moved.
    async fn reindex(
        &mut self,
        tx: &mut SqliteConnection,
        job: &str,
        now: i64,
    ) -> Result<usize, LedgerError> {
        let failed: Vec<(u32, String, String)> = sqlx::query_as(
            "SELECT slot, last_row, index_wait FROM job_tracks \
             WHERE job_id = ? AND state = ? AND last_row IS NOT NULL AND index_wait IS NOT NULL",
        )
        .bind(job)
        .bind(JobState::Failed.as_str())
        .fetch_all(&mut *tx)
        .await?;
        let mut moved = 0;
        for (slot, row, wait) in failed {
            let row: DownloadProgress = serde_json::from_str(&row)?;
            if !matches!(&row.index, Some(IndexState::Failed(f)) if f.stage == Stage::Index) {
                continue;
            }
            moved += 1;
            let wait = IndexWait {
                since: now,
                baseline: None,
                checked: None,
                ..serde_json::from_str(&wait)?
            };
            sqlx::query(
                "UPDATE job_tracks SET state = ?, index_wait = ? WHERE job_id = ? AND slot = ?",
            )
            .bind(JobState::Indexing.as_str())
            .bind(serde_json::to_string(&wait)?)
            .bind(job)
            .bind(slot)
            .execute(&mut *tx)
            .await?;
        }
        if moved > 0 {
            self.forget(job);
        }
        Ok(moved)
    }

    /// Moves the songs of `looks` that failed waiting for Navidrome back to indexing, each noted as
    /// looked for again, and says how every song asked for stands. A song of another user's job, of
    /// one that is no longer there or picked another file since, or whose wait cannot be read, is
    /// gone.
    async fn look_again(
        &mut self,
        user: &UserId,
        looks: &[LibraryLook],
        just_missed: &HashSet<JobSlot>,
        now: i64,
    ) -> Result<LookedAgain, LedgerError> {
        let mut tx = begin(&self.db).await?;
        let mut looked = LookedAgain::default();
        let mut jobs: Vec<&str> = Vec::new();
        for look in looks {
            type Found = (u32, String, String, Option<String>, Option<String>);
            let found: Option<Found> = sqlx::query_as(
                "SELECT t.slot, t.state, t.last_row, t.index_wait, t.result \
                 FROM job_tracks t JOIN jobs j ON j.id = t.job_id \
                 WHERE j.id = ? AND j.user_id = ? \
                   AND 'dismissed' NOT IN (j.state, t.state) \
                   AND CASE WHEN json_valid(t.last_row) \
                            THEN json_extract(t.last_row, '$.item') END = ? \
                 ORDER BY t.slot LIMIT 1",
            )
            .bind(&look.job_id)
            .bind(user.to_string())
            .bind(&look.item)
            .fetch_optional(&mut *tx)
            .await?;
            let song = found.and_then(|(slot, state, row, wait, result)| {
                let row: DownloadProgress = serde_json::from_str(&row).ok()?;
                let slot = JobSlot {
                    job: look.job_id.clone(),
                    slot,
                };
                Some((state, row.with_job(slot.clone()), slot, wait, result))
            });
            let Some((state, row, slot, wait, result)) = song else {
                looked.answer.gone.push(look.item.clone());
                continue;
            };
            if state != JobState::Failed.as_str() || !row.is_missed() || just_missed.contains(&slot)
            {
                looked.answer.rows.push(row);
                continue;
            }
            let wait = wait.and_then(|wait| serde_json::from_str::<IndexWait>(&wait).ok());
            let result = result.and_then(|it| serde_json::from_str::<SlotResult>(&it).ok());
            let (Some(wait), Some(_)) = (wait, result) else {
                looked.answer.gone.push(look.item.clone());
                continue;
            };
            let last = match row.library_check {
                Some(LibraryCheck::Missed { at }) => at,
                _ => None,
            };
            let row = DownloadProgress {
                library_check: Some(LibraryCheck::Again { last }),
                ..row
            };
            let wait = IndexWait {
                // The runner tells this wait from the one before by its time.
                since: now.max(wait.since + 1),
                baseline: None,
                checked: None,
                ..wait
            };
            sqlx::query(
                "UPDATE job_tracks SET state = ?, last_row = ?, index_wait = ? \
                 WHERE job_id = ? AND slot = ?",
            )
            .bind(JobState::Indexing.as_str())
            .bind(serde_json::to_string(&row)?)
            .bind(serde_json::to_string(&wait)?)
            .bind(&slot.job)
            .bind(slot.slot)
            .execute(&mut *tx)
            .await?;
            self.stored.remove(&slot);
            (self.pending.live).push(LiveChange::Set(slot, Box::new(row.clone())));
            if !jobs.contains(&look.job_id.as_str()) {
                jobs.push(&look.job_id);
            }
            looked.answer.rows.push(row.clone());
            looked.moved.push(row);
        }
        for job in jobs {
            let to = (self.followed_state(&mut tx, job).await?).unwrap_or(JobState::Indexing);
            self.set_job(&mut tx, job, to).await?;
            let again = Entry::at(JobState::Indexing, "waiting_for_navidrome_again");
            append(&mut tx, job, again).await?;
        }
        tx.commit().await?;
        Ok(looked)
    }

    async fn claim_source_choice(
        &mut self,
        user: &UserId,
        search_id: &str,
        folder_id: &str,
        wanted: &DownloadQuery,
        mut picked: Vec<(u32, DownloadableItem)>,
        override_import_mode: Option<ImportMode>,
    ) -> Result<Claim, LedgerError> {
        let mut tx = begin(&self.db).await?;
        let recent = waiting::recent_jobs(&mut tx, user, now()).await?;
        let of_search = |job: &waiting::RecentJob| job.search_id.as_deref() == Some(search_id);
        let related: Vec<&waiting::RecentJob> = (recent.iter())
            .filter(|job| of_search(job) || job.is_for(wanted))
            .collect();
        if !related.iter().any(|job| job.waited) {
            return Ok(Claim::default());
        }
        let taken = waiting::on_their_way(&mut tx, &related, search_id, wanted, &picked).await?;
        let (gone, left): (Vec<_>, Vec<_>) =
            (picked.drain(..).zip(taken)).partition(|(_, is_taken)| *is_taken);
        let on_their_way: Vec<u32> = gone.into_iter().map(|((slot, _), _)| slot).collect();
        let picked: Vec<_> = left.into_iter().map(|(pick, _)| pick).collect();
        let nothing_left = picked.is_empty() && !on_their_way.is_empty();
        // The runner of a playlist or an assistant sends for its own jobs.
        let can_take = |job: &&&waiting::RecentJob| {
            job.waits && job.origin == BatchOrigin::Ui && job.folder_id == folder_id
        };
        let of_this_search = related.iter().filter(|job| of_search(job)).filter(can_take);
        let job = match oldest(&mut tx, of_this_search.map(|job| job.id.as_str())).await? {
            Some(id) => related.iter().find(|job| job.id == id),
            None => related.iter().find(can_take),
        };
        let Some(job) = job.filter(|_| !nothing_left) else {
            return Ok(Claim {
                job: None,
                on_their_way,
            });
        };
        let import_mode = override_import_mode.unwrap_or(job.import_mode);
        if job.state == JobState::NeedsSourceChoice && !has_waited(&mut tx, &job.id).await? {
            // It began to wait before the timeline told of it.
            append(&mut tx, &job.id, Entry::at(job.state, waiting::WAITED)).await?;
        }
        self.pick_slots(&mut tx, &job.id, &picked).await?;
        sqlx::query(
            "UPDATE jobs SET import_mode = ?, search_id = ?, cancel_requested = 0, failure = NULL \
             WHERE id = ?",
        )
        .bind(import_mode_name(import_mode))
        .bind(search_id)
        .bind(&job.id)
        .execute(&mut *tx)
        .await?;
        forget_send(&mut tx, &job.id).await?;
        self.pending.marks.push(Mark::Reopen(job.id.clone()));
        self.set_job(&mut tx, &job.id, JobState::Queued).await?;
        tx.commit().await?;
        let id = job.id.clone();
        Ok(Claim {
            job: Some(ClaimedJob { id, import_mode }),
            on_their_way,
        })
    }

    async fn prune(&mut self, now: i64) -> Result<Pruned, LedgerError> {
        let mut tx = begin(&self.db).await?;
        let searches = sqlx::query("DELETE FROM searches WHERE expires_at <= ?")
            .bind(now)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        // Every search left is unexpired, so a waiting job without one has
        // nothing left to pick from.
        let waiting: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM jobs \
             WHERE state = ? AND NOT EXISTS (SELECT 1 FROM searches s WHERE s.id = jobs.search_id)",
        )
        .bind(JobState::NeedsSourceChoice.as_str())
        .fetch_all(&mut *tx)
        .await?;
        for job in &waiting {
            self.set_job_at(&mut tx, job, JobState::Dismissed, now)
                .await?;
        }
        // Keep only results songs_of_job can place. A failed scan or rejected
        // pick still has an import in result, but cannot supply a playlist song.
        let jobs = sqlx::query(&format!(
            "DELETE FROM jobs WHERE state IN {TERMINAL_SQL} AND updated_at < ? \
             AND (state IN ('cancelled', 'dismissed') \
                  OR NOT EXISTS (SELECT 1 FROM job_tracks t \
                                 WHERE t.job_id = jobs.id AND t.result IS NOT NULL \
                                   AND (t.state = 'done' OR (t.state = 'failed' AND \
                                        json_type(t.result, '$.already_in_library') = 'object'))) \
                  OR (user_id, id) NOT IN (\
                      SELECT b.user_id, json_extract(e.value, '$.job_id') \
                      FROM batches b, json_each(b.playlist_order) e \
                      WHERE {FILLABLE_SQL} AND json_extract(e.value, '$.settled') = 0 \
                      AND json_extract(e.value, '$.job_id') IS NOT NULL))"
        ))
        .bind(now - JOB_KEPT_SECS)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        // A batch with no job left goes once it is older than JOB_KEPT_SECS, which one whose
        // jobs were pruned always is. A playlist batch whose jobs all run for earlier calls never
        // held one, nor a playlist order until `set_playlist`: it is kept that long, and longer
        // while its playlist waits for one of those jobs and can still be filled.
        sqlx::query(&format!(
            "DELETE FROM batches AS b WHERE NOT EXISTS (SELECT 1 FROM jobs WHERE jobs.batch_id = b.id) \
             AND b.created_at < ? \
             AND NOT ({FILLABLE_SQL} AND EXISTS (SELECT 1 FROM json_each(b.playlist_order) e \
                                                 WHERE json_extract(e.value, '$.settled') = 0))",
        ))
        .bind(now - JOB_KEPT_SECS)
        .execute(&mut *tx)
        .await?;
        // One with no job and no playlist order never got either: its call stopped between
        // create_batch and set_playlist. Only that call's request key could still lead to it, so
        // it goes once the key does.
        sqlx::query(
            "DELETE FROM batches WHERE NOT EXISTS (SELECT 1 FROM jobs WHERE jobs.batch_id = batches.id) \
             AND playlist_order IS NULL AND created_at < ?",
        )
        .bind(now - KEY_KEPT_SECS)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM request_keys WHERE created_at < ?")
            .bind(now - KEY_KEPT_SECS)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Pruned {
            searches,
            dismissed: waiting.len() as u64,
            jobs,
        })
    }
}

/// D12 as ruled: `key` for the call hashing to `args_hash` in process `instance`. A key with
/// another hash is another call's; one whose first call stored its result answers it; one whose
/// first call runs in this process is running; an unused key, or one whose first call ran in a
/// process that stopped before storing its result, is reserved for this call now.
async fn reserve_key(
    db: &SqlitePool,
    key: &RequestKey,
    args_hash: &str,
    instance: &str,
    now: i64,
) -> Result<KeyReservation, LedgerError> {
    let row: Option<(String, String, Option<String>, Option<bool>)> = sqlx::query_as(
        "SELECT args_hash, instance, document, is_error FROM request_keys \
         WHERE user_id = ? AND grant_id = ? AND tool = ? AND key = ?",
    )
    .bind(key.user.to_string())
    .bind(&key.grant_id)
    .bind(&key.tool)
    .bind(&key.key)
    .fetch_optional(db)
    .await?;
    match row {
        Some((stored, ..)) if stored != args_hash => return Ok(KeyReservation::OtherCall),
        Some((_, _, Some(document), is_error)) => {
            return Ok(KeyReservation::Done {
                document,
                is_error: is_error.unwrap_or(false),
            })
        }
        Some((_, reserved_by, None, _)) if reserved_by == instance => {
            return Ok(KeyReservation::Running)
        }
        _ => {}
    }
    sqlx::query(
        "INSERT INTO request_keys (user_id, grant_id, tool, key, args_hash, created_at, instance) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (user_id, grant_id, tool, key) DO UPDATE SET \
         args_hash = excluded.args_hash, created_at = excluded.created_at, \
         instance = excluded.instance, document = NULL, is_error = NULL",
    )
    .bind(key.user.to_string())
    .bind(&key.grant_id)
    .bind(&key.tool)
    .bind(&key.key)
    .bind(args_hash)
    .bind(now)
    .bind(instance)
    .execute(db)
    .await?;
    Ok(KeyReservation::Fresh)
}

/// Stores the result of `key`'s first call.
async fn finish_key(
    db: &SqlitePool,
    key: &RequestKey,
    document: &str,
    is_error: bool,
) -> Result<(), LedgerError> {
    sqlx::query(
        "UPDATE request_keys SET document = ?, is_error = ? \
         WHERE user_id = ? AND grant_id = ? AND tool = ? AND key = ?",
    )
    .bind(document)
    .bind(is_error)
    .bind(key.user.to_string())
    .bind(&key.grant_id)
    .bind(&key.tool)
    .bind(&key.key)
    .execute(db)
    .await?;
    Ok(())
}

/// Removes `key`'s reservation made by process `instance` while it holds no result, so the
/// key's next call runs as its first.
async fn release_key(db: &SqlitePool, key: &RequestKey, instance: &str) -> Result<(), LedgerError> {
    sqlx::query(
        "DELETE FROM request_keys WHERE user_id = ? AND grant_id = ? AND tool = ? AND key = ? \
         AND instance = ? AND document IS NULL",
    )
    .bind(key.user.to_string())
    .bind(&key.grant_id)
    .bind(&key.tool)
    .bind(&key.key)
    .bind(instance)
    .execute(db)
    .await?;
    Ok(())
}

/// `batch` fills `playlist_id` in `order`, with no fill failure.
async fn set_playlist(
    db: &SqlitePool,
    batch: &str,
    playlist_id: &str,
    order: &[OrderEntry],
) -> Result<(), LedgerError> {
    let done = sqlx::query(
        "UPDATE batches SET playlist_id = ?, playlist_order = ?, playlist_failure = NULL \
         WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(serde_json::to_string(order)?)
    .bind(batch)
    .execute(db)
    .await?;
    batch_updated(done, batch)
}

async fn set_playlist_order(
    db: &SqlitePool,
    batch: &str,
    order: &[OrderEntry],
    hidden_dropped: u32,
) -> Result<(), LedgerError> {
    let done = sqlx::query(
        "UPDATE batches SET playlist_order = ?, \
         playlist_hidden_dropped = playlist_hidden_dropped + ? WHERE id = ?",
    )
    .bind(serde_json::to_string(order)?)
    .bind(hidden_dropped)
    .bind(batch)
    .execute(db)
    .await?;
    batch_updated(done, batch)
}

async fn set_playlist_failure(
    db: &SqlitePool,
    batch: &str,
    failure: Option<&Failure>,
) -> Result<(), LedgerError> {
    let done = sqlx::query("UPDATE batches SET playlist_failure = ? WHERE id = ?")
        .bind(failure.map(serde_json::to_string).transpose()?)
        .bind(batch)
        .execute(db)
        .await?;
    batch_updated(done, batch)
}

/// An update of `batch`'s row that found none failed: the batch is gone.
fn batch_updated(done: SqliteQueryResult, batch: &str) -> Result<(), LedgerError> {
    match done.rows_affected() {
        0 => Err(LedgerError(format!("batch {batch} is gone"))),
        _ => Ok(()),
    }
}

/// Removes `batch` when it holds no job and fills no playlist.
async fn remove_followless_batch(db: &SqlitePool, batch: &str) -> Result<(), LedgerError> {
    sqlx::query(
        "DELETE FROM batches WHERE id = ? AND playlist_order IS NULL \
         AND NOT EXISTS (SELECT 1 FROM jobs WHERE jobs.batch_id = batches.id)",
    )
    .bind(batch)
    .execute(db)
    .await?;
    Ok(())
}

/// Logs a failed write and answers its sender, who may have stopped waiting.
fn answer<T>(reply: Reply<T>, what: &str, result: Result<T, LedgerError>) {
    if let Err(e) = &result {
        warn!("Could not {what} in the job ledger: {e}");
    }
    let _ = reply.send(result);
}

/// Begins one of the writer's transactions holding the write lock, so it waits up to the busy
/// timeout for another connection's write. Begun deferred, one that reads first fails at once
/// with "database is locked" when another connection writes before its first write: SQLite
/// does not wait there, since waiting could deadlock.
async fn begin(db: &SqlitePool) -> Result<sqlx::Transaction<'static, Sqlite>, sqlx::Error> {
    db.begin_with("BEGIN IMMEDIATE").await
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn state_named(name: &str) -> Result<JobState, LedgerError> {
    JobState::parse(name).ok_or_else(|| LedgerError(format!("unknown job state {name:?}")))
}

fn import_mode_name(mode: ImportMode) -> &'static str {
    match mode {
        ImportMode::Album => "album",
        ImportMode::Singleton => "singleton",
    }
}

pub(super) fn import_mode_named(name: &str) -> Result<ImportMode, LedgerError> {
    match name {
        "album" => Ok(ImportMode::Album),
        "singleton" => Ok(ImportMode::Singleton),
        other => Err(LedgerError(format!("unknown import mode {other:?}"))),
    }
}

/// `job` has no send of its files yet: reconcile must not take its queued slots for ones the
/// last send made. `Enqueued` names the next one.
async fn forget_send(tx: &mut SqliteConnection, job: &str) -> Result<(), LedgerError> {
    sqlx::query(
        "UPDATE jobs SET monitor_batch_id = NULL, batch_label = NULL, request = NULL, \
                         transfer_policy = NULL WHERE id = ?",
    )
    .bind(job)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Starts `slot`'s next attempt with `candidate` (None for a transfer it adopted), sent in
/// `request`, ending the one before it. A `refused` attempt starts and ends now with that
/// failure. Selected from the slot, so a deleted job's attempt adds nothing.
async fn next_attempt(
    tx: &mut SqliteConnection,
    slot: &JobSlot,
    candidate: Option<&DownloadableItem>,
    request: Option<&str>,
    refused: Option<&Failure>,
) -> Result<(), LedgerError> {
    end_attempts(tx, slot, None).await?;
    let at = refused.map(|_| now());
    sqlx::query(
        "INSERT INTO job_attempts \
             (job_id, slot, n, candidate, source, request, started_at, ended_at, failure) \
         SELECT job_id, slot, (SELECT COALESCE(MAX(n), 0) + 1 FROM job_attempts \
                               WHERE job_id = t.job_id AND slot = t.slot), ?, ?, ?, ?, ?, ? \
         FROM job_tracks t WHERE job_id = ? AND slot = ?",
    )
    .bind(candidate.map(serde_json::to_string).transpose()?)
    .bind(candidate.map(|c| &c.source))
    .bind(request)
    .bind(at)
    .bind(at)
    .bind(refused.map(serde_json::to_string).transpose()?)
    .bind(&slot.job)
    .bind(slot.slot)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Ends `slot`'s open attempt now, with `failure` when given.
async fn end_attempts(
    tx: &mut SqliteConnection,
    slot: &JobSlot,
    failure: Option<&Failure>,
) -> Result<(), LedgerError> {
    sqlx::query(
        "UPDATE job_attempts SET ended_at = ?, failure = ? \
         WHERE job_id = ? AND slot = ? AND ended_at IS NULL",
    )
    .bind(now())
    .bind(failure.map(serde_json::to_string).transpose()?)
    .bind(&slot.job)
    .bind(slot.slot)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// `row`, stored as `stored_row`, is the last row of the open attempt of `slot` whose candidate
/// is its transfer's file from its source: a late row of a transfer the slot left matches no
/// open attempt. Its first InProgress row starts the attempt; a Failed, Cancelled or Completed
/// row ends it, with the row's failure.
async fn follow_attempt(
    tx: &mut SqliteConnection,
    slot: &JobSlot,
    row: &DownloadProgress,
    stored_row: &str,
) -> Result<(), LedgerError> {
    let starts = row.state == DownloadState::InProgress;
    let ends = matches!(
        row.state,
        DownloadState::Failed(_) | DownloadState::Cancelled | DownloadState::Completed
    );
    let at = now();
    // An adopted transfer's attempt (a restart found it, its candidate unknown) is followed by
    // the slot's rows, and takes their source.
    let updated = sqlx::query(
        "UPDATE job_attempts SET last_row = ?, \
             started_at = CASE WHEN ? THEN COALESCE(started_at, ?) ELSE started_at END, \
             ended_at = CASE WHEN ? THEN ? END, \
             failure = CASE WHEN ? THEN ? END, \
             source = COALESCE(source, ?) \
         WHERE job_id = ? AND slot = ? AND ended_at IS NULL \
         AND ((source = ? AND json_extract(candidate, '$.id') = ?) OR candidate IS NULL)",
    )
    .bind(stored_row)
    .bind(starts)
    .bind(at)
    .bind(ends)
    .bind(at)
    .bind(ends)
    .bind(
        row.failure
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?,
    )
    .bind(&row.source)
    .bind(&slot.job)
    .bind(slot.slot)
    .bind(&row.source)
    .bind(&row.item)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    if updated == 0 {
        if let Some(failure) = row.failure.as_ref().filter(|f| f.stage == Stage::Verify) {
            // Post-download verification runs after the transfer already reported
            // `DownloadState::Completed` (closing the open attempt with `failure = NULL`).
            // Attach the verification failure to that most recent completed attempt so
            // job diagnostics reflect why the peer failed instead of showing "downloaded".
            sqlx::query(
                "UPDATE job_attempts SET last_row = ?, failure = ? \
                 WHERE job_id = ? AND slot = ? AND n = ( \
                     SELECT MAX(n) FROM job_attempts \
                     WHERE job_id = ? AND slot = ? AND failure IS NULL \
                     AND ((source = ? AND json_extract(candidate, '$.id') = ?) OR candidate IS NULL) \
                 )",
            )
            .bind(stored_row)
            .bind(serde_json::to_string(failure)?)
            .bind(&slot.job)
            .bind(slot.slot)
            .bind(&slot.job)
            .bind(slot.slot)
            .bind(&row.source)
            .bind(&row.item)
            .execute(&mut *tx)
            .await?;
        }
    }
    Ok(())
}

/// The timeline entry `slot` gives as stored now; None for a slot that is not there or whose
/// state this version does not know.
async fn slot_entry(
    tx: &mut SqliteConnection,
    slot: &JobSlot,
) -> Result<Option<Entry>, LedgerError> {
    let found: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT state, last_row FROM job_tracks WHERE job_id = ? AND slot = ?")
            .bind(&slot.job)
            .bind(slot.slot)
            .fetch_optional(&mut *tx)
            .await?;
    // A slot whose stored state cannot be read still moves (an Unreadable event fails it): its
    // entry has what can be read.
    let Some(state) = found.as_ref().and_then(|(state, _)| JobState::parse(state)) else {
        return Ok(None);
    };
    let row: Option<DownloadProgress> =
        (found.and_then(|(_, row)| row)).and_then(|row| serde_json::from_str(&row).ok());
    Ok(Entry::of_slot(slot.slot, state, row.as_ref()))
}

/// Inserts non-empty `rejection_counts` and `top_rejected` from `stats` into `facts`.
fn insert_rejection_facts(facts: &mut Map<String, Value>, stats: &SearchStats) {
    if !stats.rejection_counts.is_empty() {
        if let Ok(v) = serde_json::to_value(&stats.rejection_counts) {
            facts.insert("rejection_counts".into(), v);
        }
    }
    if !stats.top_rejected.is_empty() {
        if let Ok(v) = serde_json::to_value(&stats.top_rejected) {
            facts.insert("top_rejected".into(), v);
        }
    }
}

/// If `job`'s stored search has rejection diagnostics in `searches.stats`, attach them to `entry`.
async fn attach_search_rejections(
    tx: &mut SqliteConnection,
    job: &str,
    entry: &mut Entry,
) -> Result<(), LedgerError> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT s.stats FROM jobs j JOIN searches s ON s.id = j.search_id \
         WHERE j.id = ? AND s.stats IS NOT NULL",
    )
    .bind(job)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(raw) = raw {
        if let Ok(stats) = serde_json::from_str::<SearchStats>(&raw) {
            insert_rejection_facts(&mut entry.facts, &stats);
        }
    }
    Ok(())
}

/// The one of `jobs` that was made first.
async fn oldest<'a>(
    tx: &mut SqliteConnection,
    jobs: impl Iterator<Item = &'a str>,
) -> Result<Option<String>, LedgerError> {
    let ids = serde_json::to_string(&jobs.collect::<Vec<_>>())?;
    // created_at has one-second resolution: insertion order breaks its ties.
    Ok(sqlx::query_scalar(
        "SELECT id FROM jobs WHERE id IN (SELECT value FROM json_each(?)) \
         ORDER BY created_at, rowid LIMIT 1",
    )
    .bind(ids)
    .fetch_optional(tx)
    .await?)
}

async fn has_waited(tx: &mut SqliteConnection, job: &str) -> Result<bool, LedgerError> {
    let told = "SELECT EXISTS (SELECT 1 FROM job_events WHERE job_id = ? AND event = ?)";
    let told = sqlx::query_scalar(told).bind(job).bind(waiting::WAITED);
    Ok(told.fetch_one(tx).await?)
}

/// Appends `entry` to `job`'s timeline under its next number. Selected from the job, so a
/// deleted job's entry adds nothing.
async fn append(tx: &mut SqliteConnection, job: &str, entry: Entry) -> Result<(), LedgerError> {
    let Value::String(stage) = serde_json::to_value(entry.stage)? else {
        return Err(LedgerError(format!("stage {:?} is not named", entry.stage)));
    };
    sqlx::query(
        "INSERT INTO job_events (job_id, seq, at, stage, event, facts) \
         SELECT id, (SELECT COALESCE(MAX(seq), 0) + 1 FROM job_events WHERE job_id = jobs.id), \
                ?, ?, ?, ? \
         FROM jobs WHERE id = ?",
    )
    .bind(now())
    .bind(stage)
    .bind(entry.event)
    .bind(Value::Object(entry.facts).to_string())
    .bind(job)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

async fn insert_batch(tx: &mut SqliteConnection, batch: &NewJobBatch) -> Result<(), LedgerError> {
    sqlx::query(
        "INSERT INTO batches (id, user_id, created_at, label, origin) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&batch.id)
    .bind(batch.user.to_string())
    .bind(now())
    .bind(&batch.label)
    .bind(batch.origin.as_str())
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Prefer matching recording IDs, then the oldest compatible text match. A short edit
/// and an extended mix can share a name; check every candidate before admitting a new job.
async fn same_recording(
    tx: &mut SqliteConnection,
    user: &UserId,
    keys: &RecordingKeys,
) -> Result<Option<(String, JobState)>, LedgerError> {
    let found: Vec<(String, String, bool, String)> = sqlx::query_as(&format!(
        "SELECT id, state, COALESCE(mbid_key = ?, 0) AS exact, wanted FROM jobs \
         WHERE user_id = ? AND state NOT IN {TERMINAL_SQL} \
         AND (mbid_key = ? OR ((mbid_key IS NULL OR ? IS NULL) AND text_key = ?)) \
         ORDER BY exact DESC, created_at, rowid"
    ))
    .bind(&keys.mbid)
    .bind(user.to_string())
    .bind(&keys.mbid)
    .bind(&keys.mbid)
    .bind(&keys.text)
    .fetch_all(&mut *tx)
    .await?;
    for (id, state, exact, wanted) in found {
        if let (false, Some(duration)) = (exact, keys.duration_s) {
            let query: DownloadQuery = serde_json::from_str(&wanted)?;
            let length = query.tracks.first().and_then(|track| track.duration_secs());
            if length.is_some_and(|s| s.abs_diff(duration) > DURATION_TOLERANCE_S) {
                continue;
            }
        }
        return Ok(Some((id, state_named(&state)?)));
    }
    Ok(None)
}

/// How many of `user`'s unfinished jobs belong to batches of `origin`.
async fn unfinished_origin_jobs(
    tx: &mut SqliteConnection,
    user: &UserId,
    origin: BatchOrigin,
) -> Result<u32, LedgerError> {
    let count: u32 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM jobs j JOIN batches b ON b.id = j.batch_id \
         WHERE j.user_id = ? AND b.origin = ? AND j.state NOT IN {TERMINAL_SQL}"
    ))
    .bind(user.to_string())
    .bind(origin.as_str())
    .fetch_one(&mut *tx)
    .await?;
    Ok(count)
}

/// D8: whether `job`, queued, holds a download place now, taking one when its user's runner
/// jobs (MCP and playlist import) hold fewer than `limit`.
async fn claim_download(db: &SqlitePool, job: &str, limit: u32) -> Result<bool, LedgerError> {
    // A place is only ever held while queued or downloading (`touch`), so one held is still
    // counted in the limit.
    let claimed: Option<String> = sqlx::query_scalar(
        "UPDATE jobs SET gate_held = 1 WHERE id = ? AND state = ? AND (gate_held = 1 OR \
             (SELECT COUNT(*) FROM jobs j JOIN batches b ON b.id = j.batch_id \
              WHERE j.user_id = jobs.user_id AND b.origin IN (?, ?) AND j.gate_held = 1 \
              AND j.state IN ('queued', 'downloading')) < ?) \
         RETURNING id",
    )
    .bind(job)
    .bind(JobState::Queued.as_str())
    .bind(BatchOrigin::Mcp.as_str())
    .bind(BatchOrigin::Import.as_str())
    .bind(limit)
    .fetch_optional(db)
    .await?;
    Ok(claimed.is_some())
}

/// Records `search`, renewing a search of the same id: it expires a day from
/// now and has no candidates, stats or failure until it ends again.
async fn insert_search(
    db: impl sqlx::Executor<'_, Database = Sqlite>,
    search: NewSearch,
) -> Result<(), LedgerError> {
    sqlx::query(
        "INSERT INTO searches (id, user_id, backend, expires_at, query, spec) \
         VALUES (?, ?, ?, ?, ?, ?) \
         ON CONFLICT (id) DO UPDATE SET expires_at = excluded.expires_at, \
         backend = excluded.backend, query = excluded.query, spec = excluded.spec, \
         candidates = NULL, stats = NULL, failure = NULL",
    )
    .bind(search.id)
    .bind(search.user.to_string())
    .bind(search.backend)
    .bind(now() + SEARCH_KEPT_SECS)
    .bind(serde_json::to_string(&search.query)?)
    .bind(search.spec.map(|s| serde_json::to_string(&s)).transpose()?)
    .execute(db)
    .await?;
    Ok(())
}

async fn store_candidates(
    db: &SqlitePool,
    search_id: &str,
    groups: &[DownloadableGroup],
) -> Result<(), LedgerError> {
    sqlx::query("UPDATE searches SET candidates = ? WHERE id = ?")
        .bind(serde_json::to_string(groups)?)
        .bind(search_id)
        .execute(db)
        .await?;
    Ok(())
}

async fn keep_tracklist(
    db: &SqlitePool,
    search_id: &str,
    album_id: &str,
    tracks: &[Track],
) -> Result<(), LedgerError> {
    let tracks = serde_json::to_string(tracks)?;
    let mut tx = begin(db).await?;
    for update in [
        "UPDATE searches SET query = json_set(query, '$.tracks', json(?1)) \
         WHERE id = ?2 AND json_extract(query, '$.album.id') = ?3 \
         AND json_array_length(query, '$.tracks') = 0",
        "UPDATE jobs SET wanted = json_set(wanted, '$.tracks', json(?1)) \
         WHERE search_id = ?2 AND json_extract(wanted, '$.album.id') = ?3 \
         AND json_array_length(wanted, '$.tracks') = 0",
    ] {
        (sqlx::query(update).bind(&tracks).bind(search_id).bind(album_id))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{
        store, Admitted, BatchOrigin, JobEvent, JobKind, JobState, Ledger, NewJob, NewJobBatch,
        NewSearch,
    };
    use super::IMPORT_UNFINISHED_JOBS_PER_USER;
    use crate::auth::UserId;
    use crate::server_fns::download::test_support::item;
    use shared::download::{DownloadProgress, DownloadQuery, DownloadState, JobSlot};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use shared::metadata::Track;
    use soulbeet::ImportMode;

    #[tokio::test]
    async fn a_claim_continues_the_job_waiting_longest_for_the_source() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        for id in ["first", "second"] {
            ledger
                .create(
                    NewJob {
                        id: id.into(),
                        user: UserId::new("alice"),
                        folder_id: folder.clone(),
                        wanted: DownloadQuery::new(vec![]),
                        import_mode: ImportMode::Singleton,
                        state: JobState::NeedsSourceChoice,
                        search_id: Some("s1".into()),
                        picked: vec![],
                        kind: JobKind::Track,
                        options: None,
                    },
                    Some(NewSearch {
                        id: "s1".into(),
                        user: UserId::new("alice"),
                        backend: None,
                        query: DownloadQuery::new(vec![]),
                        spec: None,
                    }),
                )
                .await
                .unwrap();
        }
        // Stored second, but made first.
        sqlx::query("UPDATE jobs SET created_at = created_at - 10 WHERE id = 'second'")
            .execute(&db)
            .await
            .unwrap();
        let claimed = ledger
            .claim_source_choice(
                &UserId::new("alice"),
                "s1",
                &folder,
                &DownloadQuery::new(vec![]),
                vec![],
                None,
            )
            .await
            .unwrap();
        assert_eq!(claimed.job.map(|c| c.id), Some("second".to_string()));
        assert_eq!(
            store::job_state(&db, "first").await,
            Some(JobState::NeedsSourceChoice)
        );
    }

    #[tokio::test]
    async fn claim_source_choice_overrides_import_mode_atomically() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        ledger
            .create(
                NewJob {
                    id: "album-job".into(),
                    user: UserId::new("alice"),
                    folder_id: folder.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Album,
                    state: JobState::NeedsSourceChoice,
                    search_id: Some("s-override".into()),
                    picked: vec![],
                    kind: JobKind::Album,
                    options: None,
                },
                Some(NewSearch {
                    id: "s-override".into(),
                    user: UserId::new("alice"),
                    backend: None,
                    query: DownloadQuery::new(vec![]),
                    spec: None,
                }),
            )
            .await
            .unwrap();

        let seq_before: i64 =
            sqlx::query_scalar("SELECT changed_seq FROM jobs WHERE id = 'album-job'")
                .fetch_one(&db)
                .await
                .unwrap();

        let picked = vec![(0, item("peer_a", "One", "a/01.flac"))];
        let claimed = ledger
            .claim_source_choice(
                &UserId::new("alice"),
                "s-override",
                &folder,
                &DownloadQuery::new(vec![]),
                picked,
                Some(ImportMode::Singleton),
            )
            .await
            .unwrap()
            .job
            .expect("job should be claimed");

        assert_eq!(claimed.id, "album-job");
        assert_eq!(claimed.import_mode, ImportMode::Singleton);

        let (stored_mode, stored_state, seq_after): (String, String, i64) = sqlx::query_as(
            "SELECT import_mode, state, changed_seq FROM jobs WHERE id = 'album-job'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(stored_mode, "singleton");
        assert_eq!(stored_state, JobState::Queued.as_str());
        assert!(seq_after > seq_before);
    }

    #[tokio::test]
    async fn verify_failure_during_failover_records_verify_event_and_updates_completed_attempt() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let picked = item("peer_a", "One", "a/01.flac");
        let slot = JobSlot {
            job: "j-verify".into(),
            slot: 0,
        };
        ledger
            .create(
                NewJob {
                    id: slot.job.clone(),
                    user: UserId::new("alice"),
                    folder_id: folder,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Queued,
                    search_id: None,
                    picked: vec![(0, picked.clone())],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();

        // 1. Transfer completes, which closes the open attempt with ended_at != NULL, failure = NULL.
        let completed = DownloadProgress::queued(
            "t-1".into(),
            picked.source.clone(),
            picked.id.clone(),
            1024,
        )
        .with_state(DownloadState::Completed)
        .with_job(slot.clone());
        ledger
            .record_stored(JobEvent::Slots {
                state: JobState::Downloading,
                rows: vec![completed.clone()],
            })
            .await
            .unwrap();

        // 2. Post-download verification fails and failover records the failed row
        //    while the slot stays in JobState::Downloading.
        let verify_err = Failure::new(
            FailureCode::AudioCorrupt,
            Stage::Verify,
            RetryAdvice::OtherSource,
            "corrupt audio frames",
        );
        let failed = completed.failed_with(verify_err);
        ledger
            .record_stored(JobEvent::Slots {
                state: JobState::Downloading,
                rows: vec![failed],
            })
            .await
            .unwrap();

        let timeline = store::timeline_of(&db, &slot.job).await.unwrap();
        let verify_event = timeline
            .iter()
            .find(|e| e.stage == Stage::Verify && e.event == "verify_failed")
            .expect("job_events must record a Stage::Verify verify_failed event during failover");
        assert_eq!(
            verify_event.facts.get("code").and_then(|v| v.as_str()),
            Some("audio_corrupt")
        );

        let attempt_failure: Option<String> = sqlx::query_scalar(
            "SELECT failure FROM job_attempts WHERE job_id = ? AND slot = 0 AND n = 1",
        )
        .bind(&slot.job)
        .fetch_one(&db)
        .await
        .unwrap();
        let parsed: Failure = serde_json::from_str(
            attempt_failure
                .as_deref()
                .expect("completed job_attempt must have verification failure attached"),
        )
        .unwrap();
        assert_eq!(parsed.stage, Stage::Verify);
        assert_eq!(parsed.code, FailureCode::AudioCorrupt);
    }

    #[tokio::test]
    async fn import_origin_batches_enforce_unfinished_job_cap() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let alice = UserId::new("alice");

        let make_job = |i: u32| {
            let track = Track {
                id: format!("t-{i}"),
                title: format!("Unique Song {i}"),
                artist: "Import Artist".into(),
                album_id: None,
                album_title: None,
                release_date: None,
                duration: None,
                mbid: None,
                release_mbid: None,
                key: None,
                disc: None,
                position: None,
            };
            NewJob {
                id: format!("imp-job-{i}"),
                user: alice.clone(),
                folder_id: folder.clone(),
                wanted: DownloadQuery::new(vec![track]),
                import_mode: ImportMode::Singleton,
                state: JobState::Queued,
                search_id: None,
                picked: vec![],
                kind: JobKind::Track,
                options: None,
            }
        };

        let first_batch: Vec<NewJob> = (0..IMPORT_UNFINISHED_JOBS_PER_USER)
            .map(make_job)
            .collect();
        let admitted = ledger
            .create_batch(
                NewJobBatch {
                    id: "imp-batch-1".into(),
                    user: alice.clone(),
                    label: Some("Big Playlist".into()),
                    origin: BatchOrigin::Import,
                    for_playlist: true,
                },
                first_batch,
            )
            .await
            .unwrap();
        assert_eq!(admitted.len(), IMPORT_UNFINISHED_JOBS_PER_USER as usize);
        assert!(admitted.iter().all(|a| matches!(a, Admitted::Created)));

        let overflow = ledger
            .create_batch(
                NewJobBatch {
                    id: "imp-batch-2".into(),
                    user: alice.clone(),
                    label: Some("Overflow Playlist".into()),
                    origin: BatchOrigin::Import,
                    for_playlist: true,
                },
                vec![make_job(IMPORT_UNFINISHED_JOBS_PER_USER + 1)],
            )
            .await
            .unwrap();
        assert_eq!(
            overflow,
            vec![Admitted::OverLimit {
                unfinished: IMPORT_UNFINISHED_JOBS_PER_USER
            }]
        );
    }
}
