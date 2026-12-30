//! Reads of the ledger, straight from the pool.

use super::writer::import_mode_named;
use super::{
    BatchOrigin, IndexWait, JobKind, JobOptions, JobState, OrderEntry, SlotResult, StoredImport,
    StoredSpec, FILLABLE_SQL, TERMINAL_SQL,
};
use crate::auth::{Role, UserCtx, UserId};
use crate::models::folder::Folder;
use shared::download::{
    DownloadProgress, DownloadQuery, DownloadableGroup, DownloadableItem, JobSlot, SearchStats,
    SentFile,
};
use shared::failure::{Failure, Stage};
use soulbeet::ImportMode;
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap};
use tracing::warn;

/// A source search as stored: what it looked for, where, and what it found.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSearch {
    pub id: String,
    pub backend: Option<String>,
    pub query: DownloadQuery,
    /// None until the search ended.
    pub candidates: Option<Vec<DownloadableGroup>>,
    pub expires_at: i64,
    /// What an MCP search was asked for; None for a web UI search.
    pub spec: Option<StoredSpec>,
    /// What an MCP search read, once it ended; None when it failed before the backend finished.
    pub stats: Option<SearchStats>,
    /// Why an MCP search found nothing.
    pub failure: Option<Failure>,
}

fn json<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, sqlx::Error> {
    serde_json::from_str(text).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

/// `user`'s search `id`; None for an unknown id or another user's.
pub async fn search_of(
    db: &SqlitePool,
    id: &str,
    user: &UserId,
) -> Result<Option<StoredSearch>, sqlx::Error> {
    type Row = (
        Option<String>,
        String,
        Option<String>,
        i64,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT backend, query, candidates, expires_at, spec, stats, failure FROM searches \
         WHERE id = ? AND user_id = ?",
    )
    .bind(id)
    .bind(user.to_string())
    .fetch_optional(db)
    .await?;
    row.map(
        |(backend, query, candidates, expires_at, spec, stats, failure)| {
            Ok(StoredSearch {
                id: id.to_string(),
                backend,
                query: json(&query)?,
                candidates: candidates.as_deref().map(json).transpose()?,
                expires_at,
                spec: spec.as_deref().map(json).transpose()?,
                stats: stats.as_deref().map(json).transpose()?,
                failure: failure.as_deref().map(json).transpose()?,
            })
        },
    )
    .transpose()
}

/// A job as stored, with the user and folder it runs for.
#[derive(Debug, Clone, PartialEq)]
pub struct JobRecord {
    pub id: String,
    pub ctx: UserCtx,
    pub folder: Folder,
    pub batch_id: String,
    pub origin: BatchOrigin,
    pub kind: JobKind,
    pub import_mode: soulbeet::ImportMode,
    pub wanted: DownloadQuery,
    /// None for a web UI job.
    pub options: Option<JobOptions>,
    pub state: JobState,
    pub search_id: Option<String>,
    /// Sources whose result the user rejected, never offered to the job again.
    pub excluded_sources: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// The ledger's change number of the job's last change, over every user's jobs.
    pub changed_seq: i64,
    /// The job's last change counted over its user's jobs alone: what the job tools show and
    /// take (cursor, since), so no user learns how much other users' jobs change.
    pub user_seq: i64,
    /// The failure of a job that failed before it had a slot (its tracklist or its search).
    pub failure: Option<Failure>,
    /// Its current pick's send is recorded (a monitor batch or a backend request): the files are
    /// a monitor's, or reconciliation's after a restart, never the job runner's to send again.
    pub sent: bool,
    /// When the import queue next runs, by itself, an import the job keeps, in Unix seconds. None
    /// also when another import it keeps waits for a person.
    pub tries_again_at: Option<i64>,
}

impl JobRecord {
    /// The state an app is told. An import that only waits for its next run needs no decision,
    /// though one can still be made for it.
    pub fn told_state(&self) -> JobState {
        match self.tries_again_at {
            Some(_) => JobState::Importing,
            None => self.state,
        }
    }
}

#[derive(sqlx::FromRow)]
struct JobRow {
    id: String,
    user_id: String,
    username: String,
    role: Role,
    folder_id: String,
    folder_owner: String,
    folder_name: String,
    folder_path: String,
    batch_id: String,
    origin: String,
    kind: String,
    import_mode: String,
    wanted: String,
    options: Option<String>,
    state: String,
    search_id: Option<String>,
    excluded_sources: String,
    created_at: i64,
    updated_at: i64,
    changed_seq: i64,
    user_seq: i64,
    failure: Option<String>,
    sent: bool,
    tries_again_at: Option<i64>,
}

/// The query of a JobRow, from `jobs j` joined with its user `u`, folder `f` and batch `b`.
const JOB_SELECT: &str = "SELECT j.id, j.user_id, u.username, u.role, j.folder_id, \
            f.user_id AS folder_owner, f.name AS folder_name, f.path AS folder_path, \
            j.batch_id, b.origin, j.kind, j.import_mode, j.wanted, j.options, \
            j.state, j.search_id, j.excluded_sources, j.created_at, j.updated_at, \
            j.changed_seq, j.user_seq, j.failure, \
            j.monitor_batch_id IS NOT NULL OR j.request IS NOT NULL AS sent, \
            CASE j.state WHEN 'needs_decision' THEN (\
                SELECT CASE WHEN count(*) = count(json_extract(t.last_row, '$.tries_again_at')) \
                    THEN min(json_extract(t.last_row, '$.tries_again_at')) END \
                FROM job_tracks t WHERE t.job_id = j.id AND t.state = 'needs_decision') \
            END AS tries_again_at \
     FROM jobs j JOIN users u ON u.id = j.user_id JOIN folders f ON f.id = j.folder_id \
     JOIN batches b ON b.id = j.batch_id";

/// The change number of `user`'s last job change (`JobRecord::user_seq`), 0 before any.
pub async fn last_change_of(db: &SqlitePool, user: &UserId) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COALESCE(MAX(user_seq), 0) FROM jobs WHERE user_id = ?")
        .bind(user.to_string())
        .fetch_one(db)
        .await
}

/// `user`'s job `id`, or None for an unknown id or another user's.
pub async fn job_record(
    db: &SqlitePool,
    id: &str,
    user: &UserId,
) -> Result<Option<JobRecord>, sqlx::Error> {
    let row: Option<JobRow> =
        sqlx::query_as(&format!("{JOB_SELECT} WHERE j.id = ? AND j.user_id = ?"))
            .bind(id)
            .bind(user.to_string())
            .fetch_optional(db)
            .await?;
    row.map(job_of).transpose()
}

/// Any job by `id` without user scoping (for admin diagnostics only).
pub async fn job_record_by_id(
    db: &SqlitePool,
    id: &str,
) -> Result<Option<JobRecord>, sqlx::Error> {
    let row: Option<JobRow> = sqlx::query_as(&format!("{JOB_SELECT} WHERE j.id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await?;
    row.map(job_of).transpose()
}

// Use the same membership for batch summaries, job filters and waits. A playlist may
// link to another batch's jobs. IN counts a job once even if multiple entries use it,
// and the ownership check applies to both the batch and every linked job.
const BATCH_JOBS: &str = "j.user_id = selected.user_id AND j.id IN (\
    SELECT own.id FROM jobs own WHERE own.batch_id = selected.id \
    UNION ALL SELECT json_extract(e.value, '$.job_id') FROM json_each(selected.playlist_order) e)";

/// `user`'s jobs in creation order: those of `ids` when given (an id that is not one of the
/// user's is left out), else those owned or linked by `batch_id` when given, else all; with
/// `states` not empty, only those in one of `states`.
pub async fn jobs_of(
    db: &SqlitePool,
    user: &UserId,
    ids: Option<&[String]>,
    batch_id: Option<&str>,
    states: &[JobState],
) -> Result<Vec<JobRecord>, sqlx::Error> {
    let marks = |n: usize| vec!["?"; n].join(", ");
    let mut sql = JOB_SELECT.to_string();
    if batch_id.is_some() {
        sql += &format!(" JOIN batches selected ON selected.id = ? AND {BATCH_JOBS}");
    }
    sql += " WHERE j.user_id = ?";
    if let Some(ids) = ids {
        sql += &format!(" AND j.id IN ({})", marks(ids.len()));
    }
    if !states.is_empty() {
        sql += &format!(" AND j.state IN ({})", marks(states.len()));
    }
    // created_at has one-second resolution: insertion order breaks its ties.
    sql += " ORDER BY j.created_at, j.rowid";
    let mut query = sqlx::query_as::<_, JobRow>(&sql);
    if let Some(batch_id) = batch_id {
        query = query.bind(batch_id);
    }
    query = query.bind(user.to_string());
    for id in ids.unwrap_or_default() {
        query = query.bind(id);
    }
    for state in states {
        query = query.bind(state.as_str());
    }
    query.fetch_all(db).await?.into_iter().map(job_of).collect()
}

/// A playlist can reuse another batch's job. Count it once, but only direct
/// jobs appear on Activity's Imports tab (see visible_import_jobs).
pub(crate) async fn active_playlist_import_ids(
    db: &SqlitePool,
    user: &UserId,
) -> Result<(Vec<String>, bool), sqlx::Error> {
    let jobs: Vec<(String, String, bool)> = sqlx::query_as(&format!(
        "SELECT j.id, j.state, MAX(j.batch_id = selected.id) \
         FROM batches selected JOIN jobs j ON {BATCH_JOBS} \
         WHERE selected.user_id = ? AND selected.origin = 'import' \
           AND j.state NOT IN {TERMINAL_SQL} GROUP BY j.id ORDER BY j.id"
    ))
    .bind(user.as_str())
    .fetch_all(db)
    .await?;
    let mut ids = Vec::new();
    let mut has_direct = false;
    for (id, state, direct) in jobs {
        if state_named(&state)?.moves_on_its_own() {
            ids.push(id);
            has_direct |= direct;
        }
    }
    Ok((ids, has_direct))
}

/// List kept downloads before source choices so a large playlist cannot push them
/// past the limit. Other active jobs precede recent results the user has not cleared.
/// Retrying a job advances user_seq and shows its new result.
pub(crate) async fn visible_import_jobs(
    db: &SqlitePool,
    user: &UserId,
    cutoff: i64,
    limit: usize,
) -> Result<Vec<JobRecord>, sqlx::Error> {
    sqlx::query_as::<_, JobRow>(&format!(
        "{JOB_SELECT} WHERE j.user_id = ? AND b.origin = 'import' \
         AND (j.state NOT IN {TERMINAL_SQL} \
              OR (j.updated_at >= ? AND j.import_cleared_seq IS NOT j.user_seq)) \
         ORDER BY j.state = 'needs_decision' DESC, j.state = 'needs_source_choice' DESC, \
                  j.state IN {TERMINAL_SQL}, j.updated_at DESC, j.created_at, j.rowid LIMIT ?"
    ))
    .bind(user.to_string())
    .bind(cutoff)
    .bind(limit as i64)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(job_of)
    .collect()
}

fn job_of(row: JobRow) -> Result<JobRecord, sqlx::Error> {
    Ok(JobRecord {
        id: row.id,
        ctx: UserCtx {
            user_id: row.user_id,
            username: row.username,
            role: row.role,
        },
        folder: Folder {
            id: row.folder_id,
            user_id: row.folder_owner,
            name: row.folder_name,
            path: row.folder_path,
        },
        batch_id: row.batch_id,
        origin: origin_named(&row.origin)?,
        kind: kind_named(&row.kind)?,
        import_mode: import_mode_named(&row.import_mode)
            .map_err(|e| sqlx::Error::Decode(e.0.into()))?,
        wanted: json(&row.wanted)?,
        options: row.options.as_deref().map(json).transpose()?,
        state: state_named(&row.state)?,
        search_id: row.search_id,
        excluded_sources: json(&row.excluded_sources)?,
        created_at: row.created_at,
        updated_at: row.updated_at,
        changed_seq: row.changed_seq,
        user_seq: row.user_seq,
        failure: row.failure.as_deref().map(json).transpose()?,
        sent: row.sent,
        tries_again_at: row.tries_again_at,
    })
}

pub(super) fn kind_named(name: &str) -> Result<JobKind, sqlx::Error> {
    match name {
        "track" => Ok(JobKind::Track),
        "album" => Ok(JobKind::Album),
        other => Err(sqlx::Error::Decode(
            format!("unknown job kind {other:?}").into(),
        )),
    }
}

/// The queued slots of `job`, in order, each with the candidate its current pick starts at.
pub async fn queued_picks(
    db: &SqlitePool,
    job: &str,
) -> Result<Vec<(u32, DownloadableItem)>, sqlx::Error> {
    let rows: Vec<(u32, String)> = sqlx::query_as(
        "SELECT t.slot, a.candidate FROM job_tracks t \
         JOIN job_attempts a ON a.job_id = t.job_id AND a.slot = t.slot AND a.n = t.pick_n \
         WHERE t.job_id = ? AND t.state = ? AND a.candidate IS NOT NULL ORDER BY t.slot",
    )
    .bind(job)
    .bind(JobState::Queued.as_str())
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(slot, candidate)| Ok((slot, json(&candidate)?)))
        .collect()
}

/// The last row of every unfinished slot of `user`'s jobs, oldest job first, each with its `job`
/// set. A finished, failed, cancelled or dismissed slot has no row to show again, and neither has
/// a slot with no row yet. A job in a terminal state has only slots in one. A row that cannot be
/// read is logged and left out.
pub async fn open_rows(
    db: &SqlitePool,
    user: &UserId,
) -> Result<Vec<DownloadProgress>, sqlx::Error> {
    // created_at has one-second resolution: insertion order breaks its ties.
    let rows: Vec<(String, u32, String)> = sqlx::query_as(&format!(
        "SELECT t.job_id, t.slot, t.last_row FROM job_tracks t JOIN jobs j ON j.id = t.job_id \
         WHERE j.user_id = ? AND t.state NOT IN {TERMINAL_SQL} AND t.last_row IS NOT NULL \
         ORDER BY j.created_at, j.rowid, t.slot"
    ))
    .bind(user.to_string())
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(job, slot, row)| {
            let slot = JobSlot { job, slot };
            match json::<DownloadProgress>(&row) {
                Ok(row) => Some(row.with_job(slot)),
                Err(e) => {
                    warn!("Could not read the stored row of {slot:?}: {e}");
                    None
                }
            }
        })
        .collect())
}

/// A file picked from a search, with its slot as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct SentSlot {
    pub item: DownloadableItem,
    pub state: JobState,
    /// None before its backend answered for it.
    pub row: Option<DownloadProgress>,
}

/// The slots of `user`'s jobs from the search `search_id`, the newest job first. One that cannot
/// be read is logged and left out.
pub async fn sent_slots(
    db: &SqlitePool,
    user: &UserId,
    search_id: &str,
) -> Result<Vec<SentSlot>, sqlx::Error> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT a.candidate, t.state, t.last_row FROM jobs j \
         JOIN job_tracks t ON t.job_id = j.id \
         JOIN job_attempts a ON a.job_id = t.job_id AND a.slot = t.slot AND a.n = t.pick_n \
         WHERE j.search_id = ? AND j.user_id = ? AND a.candidate IS NOT NULL \
         ORDER BY j.created_at DESC, j.rowid DESC, t.slot",
    )
    .bind(search_id)
    .bind(user.to_string())
    .fetch_all(db)
    .await?;
    Ok(read_sent(rows))
}

/// The slots of `user`'s jobs that took one of `files`, whatever their search, the newest job
/// first. A slot dropped because another one had the file is left out.
pub async fn slots_with(
    db: &SqlitePool,
    user: &UserId,
    files: &[&SentFile],
) -> Result<Vec<SentSlot>, sqlx::Error> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT a.candidate, t.state, t.last_row FROM jobs j \
         JOIN job_tracks t ON t.job_id = j.id \
         JOIN job_attempts a ON a.job_id = t.job_id AND a.slot = t.slot \
         WHERE j.user_id = ? AND NOT (t.state = 'dismissed' AND t.last_row IS NULL) \
         AND (json_extract(a.candidate, '$.source'), json_extract(a.candidate, '$.id')) IN \
             (SELECT json_extract(value, '$.source'), json_extract(value, '$.item') \
              FROM json_each(?)) \
         ORDER BY j.created_at DESC, j.rowid DESC, t.slot",
    )
    .bind(user.to_string())
    .bind(serde_json::to_string(files).map_err(|e| sqlx::Error::Encode(e.into()))?)
    .fetch_all(db)
    .await?;
    Ok(read_sent(rows))
}

fn read_sent(rows: Vec<(String, String, Option<String>)>) -> Vec<SentSlot> {
    let read = |(item, state, row): (String, String, Option<String>)| {
        Ok::<_, sqlx::Error>(SentSlot {
            item: json(&item)?,
            state: state_named(&state)?,
            row: row.as_deref().map(json).transpose()?,
        })
    };
    rows.into_iter()
        .filter_map(|row| match read(row) {
            Ok(slot) => Some(slot),
            Err(e) => {
                warn!("Could not read the slot of a sent file: {e}");
                None
            }
        })
        .collect()
}

/// The id, state and `wanted` JSON of every job in one of `folder_ids` whose state is not
/// terminal, a state this version does not know included.
pub async fn open_wanted_in(
    db: &SqlitePool,
    folder_ids: &[&str],
) -> Result<Vec<(String, String, String)>, sqlx::Error> {
    let marks = vec!["?"; folder_ids.len()].join(", ");
    let sql = format!(
        "SELECT id, state, wanted FROM jobs WHERE folder_id IN ({marks}) \
         AND state NOT IN {TERMINAL_SQL} ORDER BY created_at, rowid"
    );
    let mut query = sqlx::query_as(&sql);
    for id in folder_ids {
        query = query.bind(*id);
    }
    query.fetch_all(db).await
}

/// A slot waiting for Navidrome to list its import, with its owner, its last row (its `job` set),
/// the wait and the import's result.
pub struct IndexingSlot {
    pub slot: JobSlot,
    pub user: UserId,
    pub row: DownloadProgress,
    pub wait: IndexWait,
    pub result: SlotResult,
}

/// The slots in `indexing`, and those whose row, wait or result cannot be read.
pub struct Indexing {
    /// Oldest job first.
    pub slots: Vec<IndexingSlot>,
    pub unreadable: Vec<(JobSlot, sqlx::Error)>,
}

/// Every slot in `indexing`. One whose row, wait or result cannot be read is in `unreadable`, so
/// the others still wait. Every import that waits stored its result with its wait.
pub async fn indexing_slots(db: &SqlitePool) -> Result<Indexing, sqlx::Error> {
    let rows: Vec<(String, u32, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT t.job_id, t.slot, j.user_id, t.last_row, t.index_wait, t.result \
         FROM job_tracks t JOIN jobs j ON j.id = t.job_id \
         WHERE t.state = ? AND t.last_row IS NOT NULL AND t.index_wait IS NOT NULL \
         ORDER BY j.created_at, j.rowid, t.slot",
    )
    .bind(JobState::Indexing.as_str())
    .fetch_all(db)
    .await?;
    let mut indexing = Indexing {
        slots: Vec::new(),
        unreadable: Vec::new(),
    };
    for (job, slot, user, row, wait, result) in rows {
        let slot = JobSlot { job, slot };
        let read = || -> Result<_, sqlx::Error> {
            let result = result.ok_or_else(|| sqlx::Error::Decode("no result stored".into()))?;
            Ok((
                json::<DownloadProgress>(&row)?,
                json(&wait)?,
                json(&result)?,
            ))
        };
        match read() {
            Ok((row, wait, result)) => indexing.slots.push(IndexingSlot {
                row: row.with_job(slot.clone()),
                slot,
                user: UserId::new(&user),
                wait,
                result,
            }),
            Err(e) => indexing.unreadable.push((slot, e)),
        }
    }
    Ok(indexing)
}

/// One slot of an unfinished job as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotRecord {
    pub slot: u32,
    pub state: JobState,
    pub row: Option<DownloadProgress>,
    pub import: Option<StoredImport>,
    /// In order; None for an adopted transfer.
    pub attempts: Vec<Option<DownloadableItem>>,
    /// The backend request a failover sent its newest attempt in; None when that attempt is its
    /// first source, which went in the job's request, or a transfer it adopted.
    pub sent_in: Option<String>,
    /// The number of the attempt its current pick started at (1 for the first): the attempts
    /// before it are of an earlier pick.
    pub pick_n: u32,
}

/// A job not in a terminal state, with the user and folder it runs for (a job whose user or folder
/// is gone was deleted with them, D13).
#[derive(Debug)]
pub struct UnfinishedJob {
    pub id: String,
    pub ctx: UserCtx,
    pub folder: Folder,
    pub wanted: DownloadQuery,
    pub import_mode: ImportMode,
    pub state: JobState,
    pub search_id: Option<String>,
    pub monitor_batch_id: Option<String>,
    pub batch_label: Option<String>,
    /// The backend request of the job's latest enqueue.
    pub request: Option<String>,
    pub transfer_policy: Option<super::TransferPolicy>,
    /// An upgrade started before the ledger could retain the exact copy to replace.
    pub legacy_upgrade: bool,
    pub slots: Vec<SlotRecord>,
    pub origin: BatchOrigin,
    /// None for a web UI job.
    pub options: Option<JobOptions>,
    /// Sources whose result the user rejected, never offered to the job again.
    pub excluded_sources: Vec<String>,
    /// Its user asked to cancel it while it may have had transfers (D9).
    pub cancel_requested: bool,
}

#[derive(sqlx::FromRow)]
struct UnfinishedRow {
    id: String,
    user_id: String,
    username: String,
    role: Role,
    folder_id: String,
    folder_owner: String,
    folder_name: String,
    folder_path: String,
    wanted: String,
    import_mode: String,
    state: String,
    search_id: Option<String>,
    monitor_batch_id: Option<String>,
    batch_label: Option<String>,
    request: Option<String>,
    transfer_policy: Option<String>,
    legacy_upgrade: bool,
    origin: String,
    options: Option<String>,
    excluded_sources: String,
    cancel_requested: bool,
}

#[derive(sqlx::FromRow)]
struct SlotRow {
    job_id: String,
    slot: u32,
    state: String,
    last_row: Option<String>,
    import_job: Option<String>,
    pick_n: u32,
}

pub(super) fn state_named(name: &str) -> Result<JobState, sqlx::Error> {
    JobState::parse(name)
        .ok_or_else(|| sqlx::Error::Decode(format!("unknown job state {name:?}").into()))
}

/// A batch's stored origin. Every job has its batch: the writer makes one with every job, and
/// the migration gave each earlier job one of its own.
pub(super) fn origin_named(name: &str) -> Result<BatchOrigin, sqlx::Error> {
    match name {
        "mcp" => Ok(BatchOrigin::Mcp),
        "ui" => Ok(BatchOrigin::Ui),
        "import" => Ok(BatchOrigin::Import),
        other => Err(sqlx::Error::Decode(
            format!("unknown batch origin {other:?}").into(),
        )),
    }
}

/// The unfinished jobs, and the jobs and slots among them whose stored state cannot be read.
#[derive(Debug, Default)]
pub struct Unfinished {
    /// Oldest first, each job's readable slots in order.
    pub jobs: Vec<UnfinishedJob>,
    /// Jobs whose own row cannot be read, with why; none of them is in `jobs`.
    pub unreadable_jobs: Vec<(String, sqlx::Error)>,
    /// Slots of the jobs in `jobs` whose row, import or attempts cannot be read, with why.
    pub unreadable_slots: Vec<(JobSlot, sqlx::Error)>,
    /// The MCP searches stored running that no unfinished job searching resumes: the restart
    /// cut them off.
    pub cut_searches: Vec<String>,
}

/// Every unfinished job, oldest first, its slots in order, and the MCP searches a restart cut
/// off. `ctx` comes from the job's user row (id, username, role), `folder` from its folder row.
/// A job or slot whose stored state cannot be read is set apart, so the others still resume.
pub async fn unfinished(db: &SqlitePool) -> Result<Unfinished, sqlx::Error> {
    // created_at has one-second resolution: insertion order breaks its ties.
    let jobs: Vec<UnfinishedRow> = sqlx::query_as(&format!(
        "SELECT j.id, j.user_id, u.username, u.role, j.folder_id, f.user_id AS folder_owner, \
                f.name AS folder_name, f.path AS folder_path, \
                j.wanted, j.import_mode, j.state, j.search_id, j.monitor_batch_id, j.batch_label, \
                j.request, j.transfer_policy, b.origin, j.options, j.excluded_sources, j.cancel_requested, \
                j.transfer_policy IS NULL AND EXISTS (SELECT 1 FROM archival_upgrade_jobs a \
                    WHERE a.job_id = j.id AND a.user_id = j.user_id) AS legacy_upgrade \
         FROM jobs j JOIN users u ON u.id = j.user_id JOIN folders f ON f.id = j.folder_id \
         JOIN batches b ON b.id = j.batch_id \
         WHERE j.state NOT IN {TERMINAL_SQL} ORDER BY j.created_at, j.rowid"
    ))
    .fetch_all(db)
    .await?;
    let cut_searches: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM searches \
         WHERE spec IS NOT NULL AND candidates IS NULL AND failure IS NULL \
         AND id NOT IN (SELECT j.search_id FROM jobs j JOIN batches b ON b.id = j.batch_id \
                        WHERE b.origin IN (?, ?) AND j.state = ? AND j.search_id IS NOT NULL)",
    )
    .bind(BatchOrigin::Mcp.as_str())
    .bind(BatchOrigin::Import.as_str())
    .bind(JobState::Searching.as_str())
    .fetch_all(db)
    .await?;
    let slots: Vec<SlotRow> = sqlx::query_as(&format!(
        "SELECT t.job_id, t.slot, t.state, t.last_row, t.import_job, t.pick_n \
         FROM job_tracks t JOIN jobs j ON j.id = t.job_id \
         WHERE j.state NOT IN {TERMINAL_SQL} ORDER BY t.job_id, t.slot"
    ))
    .fetch_all(db)
    .await?;
    let attempts: Vec<(String, u32, Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT a.job_id, a.slot, a.candidate, a.request \
         FROM job_attempts a JOIN jobs j ON j.id = a.job_id \
         WHERE j.state NOT IN {TERMINAL_SQL} ORDER BY a.job_id, a.slot, a.n"
    ))
    .fetch_all(db)
    .await?;

    let mut unfinished = Unfinished {
        cut_searches,
        ..Unfinished::default()
    };
    // Each slot's attempts, and the request of the newest.
    type Tried = (Vec<Option<DownloadableItem>>, Option<String>);
    let mut tried: HashMap<JobSlot, Result<Tried, sqlx::Error>> = HashMap::new();
    for (job, slot, candidate, request) in attempts {
        let candidate = candidate.as_deref().map(json).transpose();
        let entry = tried
            .entry(JobSlot { job, slot })
            .or_insert(Ok(Default::default()));
        match (entry, candidate) {
            (Ok((attempts, newest)), Ok(candidate)) => {
                attempts.push(candidate);
                *newest = request;
            }
            (entry @ Ok(_), Err(e)) => *entry = Err(e),
            (Err(_), _) => {}
        }
    }
    let mut by_job: HashMap<String, Vec<SlotRecord>> = HashMap::new();
    for row in slots {
        let slot = JobSlot {
            job: row.job_id,
            slot: row.slot,
        };
        let record = (|| {
            let (attempts, sent_in) = tried.remove(&slot).unwrap_or(Ok(Default::default()))?;
            Ok::<_, sqlx::Error>(SlotRecord {
                slot: row.slot,
                state: state_named(&row.state)?,
                row: row.last_row.as_deref().map(json).transpose()?,
                import: row.import_job.as_deref().map(json).transpose()?,
                attempts,
                sent_in,
                pick_n: row.pick_n,
            })
        })();
        match record {
            Ok(record) => by_job.entry(slot.job).or_default().push(record),
            Err(e) => unfinished.unreadable_slots.push((slot, e)),
        }
    }
    for row in jobs {
        let job = (|| {
            Ok::<_, sqlx::Error>(UnfinishedJob {
                wanted: json(&row.wanted)?,
                import_mode: import_mode_named(&row.import_mode)
                    .map_err(|e| sqlx::Error::Decode(e.0.into()))?,
                state: state_named(&row.state)?,
                ctx: UserCtx {
                    user_id: row.user_id,
                    username: row.username,
                    role: row.role,
                },
                folder: Folder {
                    id: row.folder_id,
                    user_id: row.folder_owner,
                    name: row.folder_name,
                    path: row.folder_path,
                },
                search_id: row.search_id,
                monitor_batch_id: row.monitor_batch_id,
                batch_label: row.batch_label,
                request: row.request,
                transfer_policy: row.transfer_policy.as_deref().map(json).transpose()?,
                legacy_upgrade: row.legacy_upgrade,
                origin: origin_named(&row.origin)?,
                options: row.options.as_deref().map(json).transpose()?,
                excluded_sources: json(&row.excluded_sources)?,
                cancel_requested: row.cancel_requested,
                slots: by_job.remove(&row.id).unwrap_or_default(),
                id: row.id.clone(),
            })
        })();
        match job {
            Ok(job) => unfinished.jobs.push(job),
            Err(e) => {
                // Its slots end with the job.
                unfinished
                    .unreadable_slots
                    .retain(|(slot, _)| slot.job != row.id);
                unfinished.unreadable_jobs.push((row.id, e));
            }
        }
    }
    Ok(unfinished)
}

/// One source a slot tried, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct AttemptRecord {
    pub n: u32,
    /// None for a transfer the slot adopted.
    pub candidate: Option<DownloadableItem>,
    pub source: Option<String>,
    /// At its transfer's first InProgress row.
    pub started_at: Option<i64>,
    /// When its transfer finished, failed or was cancelled, it was refused, or the slot moved
    /// on to its next attempt.
    pub ended_at: Option<i64>,
    /// The last row of its transfer the ledger stored.
    pub last_row: Option<DownloadProgress>,
    pub failure: Option<Failure>,
}

/// The timeline entry of a job whose request goes on under another one, which its fact `job` names.
pub const CONTINUED: &str = "continued";

/// One entry of a job's timeline. `event` is a snake_case name; `facts` holds `slot`, `source`,
/// `item`, `code` and `message` as they apply, text from peers only there.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineEntry {
    pub seq: u32,
    pub at: i64,
    pub stage: Stage,
    pub event: String,
    pub facts: serde_json::Map<String, serde_json::Value>,
}

#[derive(sqlx::FromRow)]
struct AttemptRow {
    slot: u32,
    n: u32,
    candidate: Option<String>,
    source: Option<String>,
    started_at: Option<i64>,
    ended_at: Option<i64>,
    last_row: Option<String>,
    failure: Option<String>,
}

/// Each slot of `job` with its attempts, oldest first.
pub async fn attempts_of(
    db: &SqlitePool,
    job: &str,
) -> Result<Vec<(u32, Vec<AttemptRecord>)>, sqlx::Error> {
    let rows: Vec<AttemptRow> = sqlx::query_as(
        "SELECT slot, n, candidate, source, started_at, ended_at, last_row, failure \
         FROM job_attempts WHERE job_id = ? ORDER BY slot, n",
    )
    .bind(job)
    .fetch_all(db)
    .await?;
    let mut slots: Vec<(u32, Vec<AttemptRecord>)> = Vec::new();
    for row in rows {
        let attempt = AttemptRecord {
            n: row.n,
            candidate: row.candidate.as_deref().map(json).transpose()?,
            source: row.source,
            started_at: row.started_at,
            ended_at: row.ended_at,
            last_row: row.last_row.as_deref().map(json).transpose()?,
            failure: row.failure.as_deref().map(json).transpose()?,
        };
        match slots.last_mut() {
            Some((slot, attempts)) if *slot == row.slot => attempts.push(attempt),
            _ => slots.push((row.slot, vec![attempt])),
        }
    }
    Ok(slots)
}

/// One slot of a job as stored, whatever its state.
#[derive(Debug, Clone, PartialEq)]
pub struct JobTrack {
    pub slot: u32,
    pub state: JobState,
    /// Its `job` set.
    pub row: Option<DownloadProgress>,
    /// Kept after the wait ends, so a slot failed at the index stage still has it.
    pub index_wait: Option<IndexWait>,
    pub result: Option<SlotResult>,
    /// The import a slot waiting for a decision keeps; None in any other state.
    pub kept: Option<StoredImport>,
}

/// `job`'s slots, in order.
pub async fn tracks_of(db: &SqlitePool, job: &str) -> Result<Vec<JobTrack>, sqlx::Error> {
    type Row = (
        u32,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT slot, state, last_row, index_wait, result, import_job FROM job_tracks \
         WHERE job_id = ? ORDER BY slot",
    )
    .bind(job)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(slot, state, row, index_wait, result, import)| {
            let row: Option<DownloadProgress> = row.as_deref().map(json).transpose()?;
            let state = state_named(&state)?;
            // Only a kept import is read here; a queued or running one is the import queue's.
            // One that cannot be read leaves the slot without it, not the whole job unread: its
            // decision is made from the import queue's own copy.
            let kept = match (state, import.as_deref()) {
                (JobState::NeedsDecision, Some(text)) => match json(text) {
                    Ok(kept) => Some(kept),
                    Err(e) => {
                        tracing::warn!("Slot {slot} of job {job} keeps an unreadable import: {e}");
                        None
                    }
                },
                _ => None,
            };
            Ok(JobTrack {
                slot,
                state,
                kept,
                row: row.map(|row| {
                    row.with_job(JobSlot {
                        job: job.to_string(),
                        slot,
                    })
                }),
                index_wait: index_wait.as_deref().map(json).transpose()?,
                result: result.as_deref().map(json).transpose()?,
            })
        })
        .collect()
}

/// `job`'s timeline, in order.
pub async fn timeline_of(db: &SqlitePool, job: &str) -> Result<Vec<TimelineEntry>, sqlx::Error> {
    let rows: Vec<(u32, i64, String, String, String)> = sqlx::query_as(
        "SELECT seq, at, stage, event, facts FROM job_events WHERE job_id = ? ORDER BY seq",
    )
    .bind(job)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(seq, at, stage, event, facts)| {
            Ok(TimelineEntry {
                seq,
                at,
                stage: serde_json::from_value(serde_json::Value::String(stage))
                    .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
                event,
                facts: json(&facts)?,
            })
        })
        .collect()
}

/// D5: per source, the attempts of any user that ended at or after `since` with the peer
/// failing the transfer. One slskd account serves every user, and a peer's daily limit of
/// failed transfers is on that account. A slow peer (stuck in its queue), a cancel, a refused
/// enqueue and Soulful's own refusals do not count.
pub async fn recent_failures(
    db: &SqlitePool,
    since: i64,
) -> Result<HashMap<String, u32>, sqlx::Error> {
    let rows: Vec<(String, u32)> = sqlx::query_as(
        "SELECT a.source, COUNT(*) FROM job_attempts a JOIN jobs j ON j.id = a.job_id \
         WHERE a.ended_at >= ? AND a.source IS NOT NULL \
         AND json_extract(a.failure, '$.stage') = 'transfer' \
         AND json_extract(a.failure, '$.retry') = 'other_source' \
         AND json_extract(a.failure, '$.code') \
             NOT IN ('transfer_stuck_in_remote_queue', 'transfer_cancelled') \
         GROUP BY a.source",
    )
    .bind(since)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// A batch as stored, with how many of its jobs are in each state.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchRecord {
    pub id: String,
    pub created_at: i64,
    pub label: Option<String>,
    pub origin: BatchOrigin,
    /// By state name; a state no job is in is left out.
    pub counts: BTreeMap<String, u32>,
}

/// `user`'s batches, newest first: only `id` when given, only those created at or after `since`
/// when given. Each has its jobs counted by state.
async fn batches_where(
    db: &SqlitePool,
    user: &UserId,
    id: Option<&str>,
    since: Option<i64>,
) -> Result<Vec<BatchRecord>, sqlx::Error> {
    let mut sql = format!(
        "SELECT selected.id, selected.created_at, selected.label, selected.origin, \
                j.state, COUNT(j.id) FROM batches selected \
         LEFT JOIN jobs j ON {BATCH_JOBS} WHERE selected.user_id = ?"
    );
    if id.is_some() {
        sql += " AND selected.id = ?";
    }
    if since.is_some() {
        sql += " AND selected.created_at >= ?";
    }
    // created_at has one-second resolution: insertion order breaks its ties.
    sql += " GROUP BY selected.id, j.state ORDER BY selected.created_at DESC, selected.rowid DESC";
    type Row = (String, i64, Option<String>, String, Option<String>, u32);
    let mut query = sqlx::query_as::<_, Row>(&sql).bind(user.to_string());
    if let Some(id) = id {
        query = query.bind(id);
    }
    if let Some(since) = since {
        query = query.bind(since);
    }
    let mut batches: Vec<BatchRecord> = Vec::new();
    for (id, created_at, label, origin, state, count) in query.fetch_all(db).await? {
        if batches.last().is_none_or(|b| b.id != id) {
            batches.push(BatchRecord {
                id,
                created_at,
                label,
                origin: origin_named(&origin)?,
                counts: BTreeMap::new(),
            });
        }
        if let (Some(state), Some(batch)) = (state, batches.last_mut()) {
            batch
                .counts
                .insert(state_named(&state)?.as_str().to_string(), count);
        }
    }
    Ok(batches)
}

/// `user`'s batch `id`; None for an unknown id or another user's.
pub async fn batch_of(
    db: &SqlitePool,
    id: &str,
    user: &UserId,
) -> Result<Option<BatchRecord>, sqlx::Error> {
    Ok(batches_where(db, user, Some(id), None).await?.pop())
}

/// `user`'s batches, newest first; `label` matches case-insensitively as a substring, `since` on
/// created_at.
pub async fn batches_of(
    db: &SqlitePool,
    user: &UserId,
    label: Option<&str>,
    since: Option<i64>,
) -> Result<Vec<BatchRecord>, sqlx::Error> {
    let mut batches = batches_where(db, user, None, since).await?;
    // Folded here: SQLite's lower() folds ASCII letters only.
    if let Some(label) = label.map(str::to_lowercase) {
        batches.retain(|b| (b.label.as_deref()).is_some_and(|l| l.to_lowercase().contains(&label)));
    }
    Ok(batches)
}

/// A batch with a job not yet in a terminal state.
#[derive(Clone, Debug, PartialEq)]
pub struct RunningBatch {
    pub batch_id: String,
    pub label: Option<String>,
    pub unfinished_jobs: u32,
}

/// D13: `user`'s batches with an unfinished job, newest first.
pub async fn running_batches(
    db: &SqlitePool,
    user: &UserId,
) -> Result<Vec<RunningBatch>, sqlx::Error> {
    // created_at has one-second resolution: insertion order breaks its ties.
    let rows: Vec<(String, Option<String>, u32)> = sqlx::query_as(&format!(
        "SELECT selected.id, selected.label, COUNT(*) FROM batches selected \
         JOIN jobs j ON {BATCH_JOBS} \
         WHERE selected.user_id = ? AND j.state NOT IN {TERMINAL_SQL} \
         GROUP BY selected.id ORDER BY selected.created_at DESC, selected.rowid DESC"
    ))
    .bind(user.to_string())
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(batch_id, label, unfinished_jobs)| RunningBatch {
            batch_id,
            label,
            unfinished_jobs,
        })
        .collect())
}

/// The playlist a batch fills as its jobs finish (D17).
#[derive(Debug, Clone, PartialEq)]
pub struct BatchPlaylist {
    pub playlist_id: String,
    /// One entry per item of the batch's call, in the order given.
    pub order: Vec<OrderEntry>,
    /// The failure of the last fill, None once one succeeded.
    pub failure: Option<Failure>,
    /// The entries of other libraries the fill dropped by rewriting the list whole.
    pub hidden_dropped: u32,
}

/// The playlist `user`'s batch `batch` fills; None for a batch without one, an unknown id or
/// another user's batch.
pub async fn playlist_of(
    db: &SqlitePool,
    batch: &str,
    user: &UserId,
) -> Result<Option<BatchPlaylist>, sqlx::Error> {
    let row: Option<(String, String, Option<String>, u32)> = sqlx::query_as(
        "SELECT playlist_id, playlist_order, playlist_failure, playlist_hidden_dropped \
         FROM batches WHERE id = ? AND user_id = ? AND playlist_id IS NOT NULL",
    )
    .bind(batch)
    .bind(user.to_string())
    .fetch_optional(db)
    .await?;
    row.map(|(playlist_id, order, failure, hidden_dropped)| {
        Ok(BatchPlaylist {
            playlist_id,
            order: json(&order)?,
            failure: failure.as_deref().map(json).transpose()?,
            hidden_dropped,
        })
    })
    .transpose()
}

/// A batch whose playlist has an item left to settle.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchToFill {
    pub batch_id: String,
    /// The batch's user, as their row stands.
    pub ctx: UserCtx,
    /// The failure of the last fill, None when it succeeded.
    pub failure: Option<Failure>,
}

/// The batches, oldest first, with a playlist, an item not settled, and no stored fill failure
/// whose retry is other than same_source_later or needs_user: one that is stops the fill. One
/// that needs the user (Navidrome no longer linked) is tried each round, so the fill goes on
/// once the user acted.
pub async fn batches_to_fill(db: &SqlitePool) -> Result<Vec<BatchToFill>, sqlx::Error> {
    let rows: Vec<(String, String, String, Role, Option<String>)> = sqlx::query_as(&format!(
        "SELECT b.id, b.user_id, u.username, u.role, b.playlist_failure \
         FROM batches b JOIN users u ON u.id = b.user_id \
         WHERE {FILLABLE_SQL} \
         AND EXISTS (SELECT 1 FROM json_each(b.playlist_order) e \
                     WHERE json_extract(e.value, '$.settled') = 0) \
         ORDER BY b.created_at, b.rowid",
    ))
    .fetch_all(db)
    .await?;
    (rows.into_iter())
        .map(|(batch_id, user_id, username, role, failure)| {
            Ok(BatchToFill {
                batch_id,
                ctx: UserCtx {
                    user_id,
                    username,
                    role,
                },
                failure: failure.as_deref().map(json).transpose()?,
            })
        })
        .collect()
}

#[cfg(test)]
pub async fn job_state(db: &SqlitePool, job: &str) -> Option<JobState> {
    let state: Option<String> = sqlx::query_scalar("SELECT state FROM jobs WHERE id = ?")
        .bind(job)
        .fetch_optional(db)
        .await
        .unwrap();
    state.map(|s| JobState::parse(&s).expect("a stored job state"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::jobs::runner::Acquire;
    use crate::core::jobs::test_support::{batch_of_downloads, named_batch, track_job_of};
    use crate::ledger::{DuplicateRule, JobEvent, JobKind, Ledger, NewJob};
    use crate::server_fns::download::test_support::item;
    use shared::download::DownloadState;
    use soulbeet::DriverChoice;

    #[tokio::test]
    async fn unfinished_jobs_come_back_with_their_slots_imports_and_attempts() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id: folder.clone(),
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
        let one = item("peer_a", "One", "01.flac");
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, one.clone()), (1, item("peer_a", "Two", "02.flac"))],
        });
        let slot = |slot| JobSlot {
            job: "j1".into(),
            slot,
        };
        ledger.record(JobEvent::Enqueued {
            job: "j1".into(),
            monitor_batch_id: "b1".into(),
            batch_label: "Come Over".into(),
            request: "r1".into(),
            transfer_policy: None,
        });
        ledger.record(JobEvent::Attempt {
            slot: slot(0),
            candidate: None,
            request: None,
        });
        let two_elsewhere = item("peer_b", "Two", "b/02.flac");
        ledger.record(JobEvent::Attempt {
            slot: slot(1),
            candidate: Some(Box::new(two_elsewhere.clone())),
            request: Some("r2".into()),
        });
        let import = StoredImport {
            stamps: None,
            sources: vec!["/downloads/b/02.flac".into()],
            files: vec!["/downloads/b/02.flac".into()],
            target: "/music".into(),
            album: false,
            cleanup_root: None,
            choices: None,
            choice: DriverChoice::Auto,
            duplicates: DuplicateRule::Guarded,
            last_run: None,
            automatic_runs: Default::default(),
            rows: vec![(
                slot(1),
                DownloadProgress::queued("t-02".into(), "peer_a".into(), "02.flac".into(), 100)
                    .with_state(DownloadState::ImportQueued(1)),
            )],
        };
        ledger.record(JobEvent::ImportQueued(Box::new(import.clone())));
        ledger.settled().await;

        let jobs = unfinished(&db).await.unwrap().jobs;
        assert_eq!(
            jobs.iter()
                .map(|j| (
                    j.id.as_str(),
                    j.ctx.username.as_str(),
                    j.folder.id.as_str(),
                    j.state
                ))
                .collect::<Vec<_>>(),
            vec![("j1", "alice", folder.as_str(), JobState::Queued)]
        );
        assert_eq!(jobs[0].request.as_deref(), Some("r1"));
        let slots = &jobs[0].slots;
        assert_eq!(
            slots
                .iter()
                .map(|s| (s.slot, s.state, s.attempts.clone(), s.sent_in.clone()))
                .collect::<Vec<_>>(),
            vec![
                (0, JobState::Queued, vec![Some(one), None], None),
                (
                    1,
                    JobState::Importing,
                    vec![Some(item("peer_a", "Two", "02.flac")), Some(two_elsewhere)],
                    Some("r2".into())
                ),
            ]
        );
        assert_eq!(slots[1].import, Some(import));

        ledger.record(JobEvent::Ended {
            job: "j1".into(),
            state: JobState::Failed,
            failure: None,
        });
        ledger.settled().await;
        assert!(unfinished(&db).await.unwrap().jobs.is_empty());
    }

    #[tokio::test]
    async fn active_playlist_imports_include_searches_and_deduplicate_owned_links() {
        use crate::core::jobs::test_support::{batch_of_searches, choosing_track_job};

        let (acq, _) = Acquire::for_alice().await;
        let batch = batch_of_searches(&acq, 55).await;
        let waiting = choosing_track_job(&acq).await;
        sqlx::query("UPDATE batches SET origin = 'import' WHERE user_id = 'alice'")
            .execute(&acq.db)
            .await
            .unwrap();
        let linked = track_job_of(&acq, "alice").await;
        crate::core::folder_of(&acq.db, "bob").await;
        let foreign = track_job_of(&acq, "bob").await;
        let order = [&linked, &linked, &foreign]
            .into_iter()
            .map(|job| OrderEntry {
                job_id: Some(job.clone()),
                song_ids: vec![],
                settled: false,
            })
            .collect();
        acq.ledger.set_playlist(&batch, "pl", order).await.unwrap();

        let (ids, direct) = active_playlist_import_ids(&acq.db, &UserId::new("alice"))
            .await
            .unwrap();
        assert!(direct);
        assert_eq!(ids.len(), 56);
        assert!(ids.contains(&linked));
        assert!(!ids.contains(&waiting));
        assert!(!ids.contains(&foreign));
        let bob = active_playlist_import_ids(&acq.db, &UserId::new("bob"))
            .await
            .unwrap();
        assert_eq!(bob, (Vec::<String>::new(), false));

        sqlx::query("UPDATE jobs SET state = ? WHERE batch_id = ?")
            .bind(JobState::Done.as_str())
            .bind(&batch)
            .execute(&acq.db)
            .await
            .unwrap();
        let linked_only = active_playlist_import_ids(&acq.db, &UserId::new("alice"))
            .await
            .unwrap();
        assert_eq!(linked_only, (vec![linked], false));
    }

    #[tokio::test]
    async fn running_batches_are_the_batches_with_unfinished_jobs() {
        use crate::core::jobs::test_support::playlist_batch_of_running;

        let (acq, _) = Acquire::for_alice().await;
        let db = acq.db.clone();
        crate::core::folder_of(&db, "bob").await;
        let (running, jobs) = batch_of_downloads(&acq, 2).await;
        let end = |job: &str, state| JobEvent::Ended {
            job: job.to_string(),
            state,
            failure: None,
        };
        acq.ledger.record(end(&jobs[1], JobState::Done));
        let ended = named_batch(&acq, "Advent").await;
        let advent = jobs_of(&db, &UserId::new("alice"), None, Some(&ended), &[])
            .await
            .unwrap();
        acq.ledger.record(end(&advent[0].id, JobState::Failed));
        let foreign = track_job_of(&acq, "bob").await;
        acq.ledger.settled().await;
        let linked = "linked";
        playlist_batch_of_running(&acq, linked).await;
        // The playlist requests the same unfinished job twice.
        let order = [&jobs[0], &jobs[0], &jobs[1], &foreign]
            .into_iter()
            .map(|job| OrderEntry {
                job_id: Some(job.clone()),
                song_ids: vec![],
                settled: false,
            })
            .collect();
        acq.ledger.set_playlist(linked, "pl", order).await.unwrap();
        assert_eq!(
            running_batches(&db, &UserId::new("alice")).await.unwrap(),
            vec![
                RunningBatch {
                    batch_id: linked.into(),
                    label: None,
                    unfinished_jobs: 1,
                },
                RunningBatch {
                    batch_id: running,
                    label: Some("Winter Songs".into()),
                    unfinished_jobs: 1,
                },
            ]
        );
    }

    #[tokio::test]
    async fn batches_are_read_newest_first_with_their_counts_and_found_by_label() {
        let (acq, _) = Acquire::for_alice().await;
        let db = acq.db.clone();
        let (downloads, _) = batch_of_downloads(&acq, 2).await;
        let advent = named_batch(&acq, "Été d'Advent").await;
        let alice = UserId::new("alice");
        let all = batches_of(&db, &alice, None, None).await.unwrap();
        assert_eq!(
            all.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
            vec![advent.as_str(), downloads.as_str()]
        );
        assert_eq!(
            (all[1].label.as_deref(), all[1].origin, &all[1].counts),
            (
                Some("Winter Songs"),
                BatchOrigin::Mcp,
                &BTreeMap::from([("downloading".to_string(), 2)])
            )
        );
        // Unicode letters fold too.
        let found = batches_of(&db, &alice, Some("ÉTÉ"), None).await.unwrap();
        assert_eq!(found.len(), 1);
        let later = all[0].created_at + 1;
        assert!(batches_of(&db, &alice, None, Some(later))
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            batch_of(&db, &downloads, &alice).await.unwrap().as_ref(),
            Some(&all[1])
        );
        assert_eq!(
            batch_of(&db, &downloads, &UserId::new("bob"))
                .await
                .unwrap(),
            None
        );
    }
}
