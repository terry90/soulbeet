//! The job ledger: every download request as a job with its track slots, and
//! the source searches jobs come from, kept in SQLite so they survive a
//! restart. Every write goes through one writer task, so writes apply in the
//! order they were made; reads go to the pool (`store`).

use crate::auth::UserId;
use crate::core::delete_guard::{PreviewedFile, ReplaceSet};
use crate::core::library::SongFacts;
use crate::import_queue::{AutomaticRuns, KeptRun};
use crate::transfer_registry::TransferRegistry;
use serde::{Deserialize, Serialize};
use shared::backends::Delivery;
use shared::download::{
    DownloadProgress, DownloadQuery, DownloadableGroup, DownloadableItem, JobSlot, LibraryLook,
    LibraryLookAnswer, MatchChoices, SearchStats,
};
use shared::failure::Failure;
use shared::recommendation::normalize_for_matching;
use soulbeet::{DriverChoice, ImportMode, ImportedItem};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{info, warn};

pub mod store;
pub mod transfer_book;
pub(crate) mod waiting;
mod writer;

use writer::{Inbox, Reply, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobState {
    Searching,
    NeedsSourceChoice,
    Queued,
    Downloading,
    Importing,
    Indexing,
    NeedsDecision,
    Done,
    Failed,
    Cancelled,
    Dismissed,
}

/// The states a job never leaves.
const TERMINAL: [JobState; 4] = [
    JobState::Done,
    JobState::Failed,
    JobState::Cancelled,
    JobState::Dismissed,
];

/// TERMINAL as an SQL list, for the `state IN` and `state NOT IN` clauses of the reads and the
/// writer.
pub(crate) const TERMINAL_SQL: &str = "('done', 'failed', 'cancelled', 'dismissed')";

/// A batch `b` can still fill its playlist. Only these batches need their
/// unsettled entries and job results kept past the normal retention window.
const FILLABLE_SQL: &str = "b.playlist_id IS NOT NULL AND (b.playlist_failure IS NULL \
    OR json_extract(b.playlist_failure, '$.retry') IN ('same_source_later', 'needs_user'))";

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Searching => "searching",
            JobState::NeedsSourceChoice => "needs_source_choice",
            JobState::Queued => "queued",
            JobState::Downloading => "downloading",
            JobState::Importing => "importing",
            JobState::Indexing => "indexing",
            JobState::NeedsDecision => "needs_decision",
            JobState::Done => "done",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
            JobState::Dismissed => "dismissed",
        }
    }

    pub fn parse(text: &str) -> Option<JobState> {
        Some(match text {
            "searching" => JobState::Searching,
            "needs_source_choice" => JobState::NeedsSourceChoice,
            "queued" => JobState::Queued,
            "downloading" => JobState::Downloading,
            "importing" => JobState::Importing,
            "indexing" => JobState::Indexing,
            "needs_decision" => JobState::NeedsDecision,
            "done" => JobState::Done,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            "dismissed" => JobState::Dismissed,
            _ => return None,
        })
    }

    pub fn is_terminal(self) -> bool {
        TERMINAL.contains(&self)
    }

    /// A state the job leaves without anyone acting: searching, queued, downloading, importing
    /// or indexing. A job needing a source choice or an import decision waits for a person.
    pub fn moves_on_its_own(self) -> bool {
        use JobState::*;
        matches!(
            self,
            Searching | Queued | Downloading | Importing | Indexing
        )
    }

    /// When the import that a slot in this state keeps runs again by itself, as its last `row`
    /// says.
    pub fn tries_again_at(self, row: Option<&DownloadProgress>) -> Option<i64> {
        match self {
            JobState::NeedsDecision => row?.tries_again_at,
            _ => None,
        }
    }
}

/// The state of a job whose slots are in `slots` (D6). `slots` is never empty.
pub fn job_state(slots: &[JobState]) -> JobState {
    use JobState::*;
    // While a slot is unfinished the job is at its earliest one; once all
    // ended, a failure outweighs a done file, which outweighs a cancel.
    [
        Searching,
        NeedsSourceChoice,
        Queued,
        Downloading,
        Importing,
        Indexing,
        NeedsDecision,
        Failed,
        Done,
        Cancelled,
    ]
    .into_iter()
    .find(|state| slots.contains(state))
    .unwrap_or(Dismissed)
}

/// An import as the ledger keeps it, to run it again after a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredImport {
    pub sources: Vec<PathBuf>,
    /// `ImportJob::files`; none in a row stored before they were kept, whose discard deletes
    /// nothing.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// File identities in exactly the order of `files`, captured before enqueue.
    /// Older import records did not retain the identity of the verified audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stamps: Option<Vec<crate::server_fns::download::monitor::FileStamp>>,
    pub target: PathBuf,
    pub album: bool,
    pub cleanup_root: Option<PathBuf>,
    pub choices: Option<MatchChoices>,
    /// How the run decides on a match: a retry the user chose for runs that way again.
    pub choice: DriverChoice,
    pub rows: Vec<(JobSlot, DownloadProgress)>,
    /// How the run treats the library's earlier copy; a row stored before the rule was kept
    /// reads as `Guarded`.
    #[serde(default)]
    pub duplicates: DuplicateRule,
    /// What the import's last run knew; None before it first ran, and in a row stored before
    /// runs were kept.
    #[serde(default)]
    pub last_run: Option<KeptRun>,
    /// The runs the queue made of it by itself. A row stored before they were counted reads as
    /// none.
    #[serde(default, skip_serializing_if = "AutomaticRuns::is_none")]
    pub automatic_runs: AutomaticRuns,
}

/// One archival upgrade can replace only this particular copy of the recording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivalTarget {
    pub original: PreviewedFile,
    pub recording_mbid: String,
}

/// How a batch's imports treat what the library already has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateRule {
    /// The web UI's: beets as configured, removals through the delete guard.
    #[default]
    Guarded,
    /// Old archival imports had no target. Decode them without granting removal permission.
    GuardedReplace,
    /// A lossless upgrade of one file, still subject to all delete guard checks.
    Archival(ArchivalTarget),
    /// MCP jobs': beets skips what the library has.
    Skip,
    /// A replacing MCP job's (D9): beets reports every duplicate, and only the previewed copies
    /// of `set` are deleted, for the app that confirmed them, until it runs out.
    Replace(ReplaceSet),
    /// An import the web UI's rule kept for a decision that a connected app with deletion on
    /// decided (grant id): removals through the delete guard as that app's deletions. Never a
    /// batch's rule.
    GuardedForApp(String),
}

impl DuplicateRule {
    /// The rule of the batches of a job from `origin` with `options`, wherever such a batch is
    /// made again: a replacing job's set, else the origin's rule.
    pub fn for_job(origin: BatchOrigin, options: Option<&JobOptions>) -> DuplicateRule {
        match (origin, options.and_then(|o| o.replace.clone())) {
            (_, Some(set)) => DuplicateRule::Replace(set),
            (BatchOrigin::Ui, None) => DuplicateRule::Guarded,
            (BatchOrigin::Mcp | BatchOrigin::Import, None) => DuplicateRule::Skip,
        }
    }

    /// This rule for a batch on a backend that delivers `delivery`: a lossy-only backend's batch
    /// skips what the library has, whatever its origin, so a lossy file never replaces a copy.
    pub fn for_delivery(self, delivery: Delivery) -> DuplicateRule {
        match delivery {
            Delivery::AsFound => self,
            Delivery::LossyOnly => DuplicateRule::Skip,
        }
    }
}

/// Navidrome's two scan times at the first look with Navidrome idle (D8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanBaseline {
    pub last_scan: chrono::DateTime<chrono::Utc>,
    pub started: chrono::DateTime<chrono::Utc>,
}

/// What an index wait knows so far (Task 10 reads and advances it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexWait {
    /// The import's first source, which names it: the slots of one import wait together.
    pub import: String,
    /// The library folder the items are relative to.
    pub library: PathBuf,
    /// Never empty: an import with no items is done at once (D14).
    pub items: Vec<ImportedItem>,
    /// When the import ended, on Soulful's clock.
    pub since: i64,
    /// Set at the first idle look, when the runner asks for a scan (D8).
    pub baseline: Option<ScanBaseline>,
    /// Navidrome's lastScan when the items were last looked up.
    pub checked: Option<chrono::DateTime<chrono::Utc>>,
}

/// What a slot's import gave, held by each slot of the import.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotResult {
    /// beets imported `applied`, in its order. `listed` holds the songs Navidrome lists for the
    /// slots whose wait ended together, in `applied` order; None while the slot waits, when
    /// Navidrome does not list its file, and for a user without Navidrome. A song's rating, star
    /// and play count are as of the listing.
    Imported {
        applied: Vec<ImportedItem>,
        untagged: bool,
        listed: Option<Vec<SongFacts>>,
        /// What became of each earlier copy beets wanted removed, in the import's order.
        #[serde(default)]
        replaced: Vec<Replacement>,
        /// A replacing import's previewed songs whose copy it did not delete (D9).
        #[serde(default)]
        not_replaced: Vec<String>,
        /// The slot each applied item is the file of, in `applied` order. None when beets named no
        /// file for an item, and for an import stored before this was kept: each of its slots waits
        /// for every item.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slots: Option<Vec<JobSlot>>,
    },
    /// beets skipped the slot's files as `existing`, the library's own copies.
    AlreadyInLibrary { existing: Vec<ImportedItem> },
}

/// One removal of earlier copies an import wanted, and what became of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Replacement {
    /// The earlier items, their paths relative to the library folder as beets names them.
    pub existing: Vec<ImportedItem>,
    pub outcome: ReplacementOutcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReplacementOutcome {
    /// Every earlier copy deleted.
    Replaced,
    /// None deleted; why.
    Kept { failure: Failure },
    /// `removed` deleted before `failure` stopped the rest, their paths as `existing` gives them;
    /// a removal that stopped before it reported is not in `removed`, and its failure says the
    /// file may be gone.
    PartlyRemoved {
        removed: Vec<PathBuf>,
        failure: Failure,
    },
}

/// The instructions for the current pick, durable before the backend can accept it.
/// Slot numbers belong to the pick, not to the catalog's track list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferPolicy {
    pub verify_policy: soulbeet::VerifyPolicy,
    pub duplicates: DuplicateRule,
    pub expected_durations: HashMap<u32, u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JobEvent {
    NeedsSourceChoice {
        job: String,
    },
    /// Slots and their first attempts of a job made without them (an auto-download's pick): the
    /// job is queued.
    Picked {
        job: String,
        items: Vec<(u32, DownloadableItem)>,
    },
    /// The monitor batch the job's files go into and the backend request they are sent in,
    /// recorded before the backend hears of them.
    Enqueued {
        job: String,
        monitor_batch_id: String,
        batch_label: String,
        request: String,
        transfer_policy: Option<Box<TransferPolicy>>,
    },
    /// Rows of slots now in `state`, each carrying its slot. Rows without a job are ignored.
    Slots {
        state: JobState,
        rows: Vec<DownloadProgress>,
    },
    /// The slot's next source and the backend request it is sent in, recorded before it is sent;
    /// both None for a transfer it adopted.
    Attempt {
        slot: JobSlot,
        candidate: Option<Box<DownloadableItem>>,
        request: Option<String>,
    },
    /// An alternate of the slot the backend or the transfer registry refused, a finished
    /// attempt with `failure`.
    Refused {
        slot: JobSlot,
        candidate: Box<DownloadableItem>,
        failure: Failure,
    },
    ImportQueued(Box<StoredImport>),
    /// `next` is Indexing (with `index`), Done (an import with no items, D14), NeedsDecision
    /// (the import is kept) or Failed.
    ImportDone(Box<ImportDone>),
    Indexing {
        slots: Vec<JobSlot>,
        wait: Box<IndexWait>,
    },
    /// Slots that end in `state` with their `results`, rows stored as given.
    Settled {
        state: JobState,
        rows: Vec<DownloadProgress>,
        results: Vec<(JobSlot, SlotResult)>,
    },
    Dismiss(Vec<JobSlot>),
    /// The request of `job`, which no source sent, goes on under the job `by`.
    Continued {
        job: String,
        by: String,
    },
    /// Slots whose stored state cannot be read: they end failed, their stored row kept.
    Unreadable(Vec<JobSlot>),
    /// A job ended before or without its slots: every unfinished slot takes `state` too. A
    /// `failure`, when given, is stored as the job's (one that failed before it had a slot).
    Ended {
        job: String,
        state: JobState,
        failure: Option<Failure>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportDone {
    pub import: StoredImport,
    pub rows: Vec<DownloadProgress>,
    pub next: JobState,
    pub index: Option<IndexWait>,
    /// Each slot's result, for an import that gave one.
    pub results: Vec<(JobSlot, SlotResult)>,
}

/// How long a search stays its starter's to poll and pick from.
pub const SEARCH_KEPT_SECS: i64 = 24 * 60 * 60;
/// How long a finished job stays in the ledger after its last change.
pub const JOB_KEPT_SECS: i64 = 30 * 24 * 60 * 60;
const PRUNE_EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// How long a request key keeps its call's result (design 10.3).
pub const KEY_KEPT_SECS: i64 = 7 * 24 * 60 * 60;

/// A request key as a write tool takes it: one user's, through one app (grant), for one tool.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequestKey {
    pub user: UserId,
    pub grant_id: String,
    pub tool: String,
    pub key: String,
}

/// What `reserve_key` found for a call with a request key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum KeyReservation {
    /// The key is this call's now: it was unused, or its first call ran in a process that
    /// stopped before it stored its result.
    #[default]
    Fresh,
    /// The first call with the key runs in this process.
    Running,
    /// The first call ended with this result document.
    Done { document: String, is_error: bool },
    /// The key belongs to a call with other arguments.
    OtherCall,
}

/// The most unfinished MCP jobs one user may have; a request past it makes no job.
pub const MCP_UNFINISHED_JOBS_PER_USER: u32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Track,
    Album,
}

impl JobKind {
    /// The kind of a web UI request: an album when it names one.
    pub fn of(wanted: &DownloadQuery) -> JobKind {
        match wanted.album {
            Some(_) => JobKind::Album,
            None => JobKind::Track,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            JobKind::Track => "track",
            JobKind::Album => "album",
        }
    }
}

/// Where a batch was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchOrigin {
    Ui,
    Mcp,
    Import,
}

impl BatchOrigin {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            BatchOrigin::Ui => "ui",
            BatchOrigin::Mcp => "mcp",
            BatchOrigin::Import => "import",
        }
    }

    /// True for batch origins whose jobs are driven by `core::jobs::runner`.
    pub fn uses_job_runner(self) -> bool {
        matches!(self, BatchOrigin::Mcp | BatchOrigin::Import)
    }
}

/// Whether an MCP job takes its best source itself or waits for the assistant's choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    Auto,
    Review,
}

/// D6. Stored with an MCP search and with its job.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceFilters {
    pub formats: Vec<String>,
    pub min_bitrate_kbps: Option<u32>,
    pub lossless_only: bool,
    pub max_queue_length: Option<u64>,
}

/// What an MCP search was asked for, stored with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredSpec {
    /// Sent in place of the text the backend builds from the query.
    pub text: Option<String>,
    pub keep_below_floor: bool,
    pub filters: SourceFilters,
    /// The reference as the caller sent it (`mcp::refs::reference_value`: D1's fields as read,
    /// `kind` always named, a field not given left out), so a call made again names the same one.
    /// Null for a job's search, which no tool call made.
    pub reference: serde_json::Value,
}

/// How an MCP job picks and keeps sources (design 11.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobOptions {
    pub pick: Pick,
    pub min_score: f64,
    pub filters: SourceFilters,
    pub max_sources: u32,
    /// The previewed copies a replacing job deletes once its new copy is imported (D9). Only
    /// `ensure` sets it, from a token it took; no rewrite of the options changes it.
    #[serde(default)]
    pub replace: Option<ReplaceSet>,
}

/// D2. Equal MBIDs identify a recording. When either is missing, the names must match
/// and any known track lengths must agree within the library's tolerance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingKeys {
    pub mbid: Option<String>,
    pub text: Option<String>,
    pub duration_s: Option<u32>,
}

/// The keys of `wanted` as a job of `kind`: a track's are its recording MBID and its first
/// track's artist and title, an album's its release MBID and its artist and title. A web UI
/// request of several tracks and no album is a track job keyed by its first track only, so an
/// MCP request for that track answers already_running naming the whole web UI job, and one for
/// any of its other tracks makes a job of its own.
pub fn recording_keys(wanted: &DownloadQuery, kind: JobKind) -> RecordingKeys {
    let (prefix, mbid_prefix, named) = match kind {
        JobKind::Track => (
            "track",
            "recording",
            wanted
                .tracks
                .first()
                .map(|t| (t.mbid.as_deref(), &t.artist, &t.title, t.duration_secs())),
        ),
        JobKind::Album => (
            "album",
            "release",
            wanted
                .album
                .as_ref()
                .map(|a| (a.mbid.as_deref(), &a.artist, &a.title, None)),
        ),
    };
    let Some((mbid, artist, title, duration_s)) = named else {
        return RecordingKeys {
            mbid: None,
            text: None,
            duration_s: None,
        };
    };
    RecordingKeys {
        duration_s,
        mbid: mbid.map(|mbid| format!("{mbid_prefix}:{}", mbid.to_lowercase())),
        text: Some(format!(
            "{prefix}:{}\u{1f}{}",
            normalize_for_matching(artist),
            normalize_for_matching(title)
        )),
    }
}

/// A ledger batch to write (`core::acquire::NewBatch` is the monitor's batch, another thing).
pub struct NewJobBatch {
    pub id: String,
    pub user: UserId,
    /// None for an MCP batch the caller did not name: `create_batch` names it after the jobs it
    /// takes (`items_label`).
    pub label: Option<String>,
    pub origin: BatchOrigin,
    /// The batch of an `ensure_in_library` call with a playlist: written also when every job it
    /// is given is already running for an earlier call, to hold the order the fill places them
    /// in (D17).
    pub for_playlist: bool,
}

/// One item of a batch whose playlist fills as its jobs finish, in the batch's `playlist_order`
/// at the item's index (D17).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderEntry {
    /// The job that gets the item; None for one the library had or that was refused.
    pub job_id: Option<String>,
    /// The songs the item put into the playlist, once settled.
    pub song_ids: Vec<String>,
    /// Placed in the playlist, or ended with nothing to place.
    pub settled: bool,
}

/// What a batch of jobs for `wanted` is called when its caller named none: the first one's
/// "{artist} - {title}", and how many more there are. None for no job.
pub fn items_label(wanted: &[&DownloadQuery]) -> Option<String> {
    let name = |query: &DownloadQuery| match (&query.album, query.tracks.first(), &query.direct) {
        (Some(album), _, _) => format!("{} - {}", album.artist, album.title),
        (None, Some(track), _) => format!("{} - {}", track.artist, track.title),
        (None, None, Some(direct)) => direct.query.clone(),
        (None, None, None) => String::new(),
    };
    let first = name(wanted.first()?);
    Some(match wanted.len() {
        1 => first,
        n => format!("{first} and {} more", n - 1),
    })
}

pub struct NewJob {
    pub id: String,
    pub user: UserId,
    pub folder_id: String,
    pub wanted: DownloadQuery,
    pub import_mode: ImportMode,
    pub state: JobState,
    pub search_id: Option<String>,
    /// The slots and their first attempts, stored with the job: a request dropped while it waits
    /// for the job cannot leave it without them.
    pub picked: Vec<(u32, DownloadableItem)>,
    pub kind: JobKind,
    /// None for a web UI job.
    pub options: Option<JobOptions>,
}

/// What `create_batch` did with one job.
#[derive(Debug, Clone, PartialEq)]
pub enum Admitted {
    Created,
    /// The user's unfinished job `job` is the same recording.
    AlreadyRunning {
        job: String,
        state: JobState,
    },
    /// The user has `unfinished` MCP jobs, MCP_UNFINISHED_JOBS_PER_USER or more.
    OverLimit {
        unfinished: u32,
    },
}

/// The state change a tool or the job runner asks for, checked against the job's state in the
/// writer.
#[derive(Debug, Clone, PartialEq)]
pub enum Transition {
    /// D9: a job with no transfer ends cancelled; one that may have transfers is marked
    /// cancel_requested and keeps its state.
    Cancel,
    /// A job that will not be pursued ends dismissed.
    Dismiss,
    /// D15, the runner after it read search `search_id`: the job is queued with `items` as its
    /// slots.
    Pick {
        items: Vec<(u32, DownloadableItem)>,
        search_id: String,
    },
    /// D15, the runner after it read search `search_id`: the job waits for the assistant's choice.
    AwaitChoice { search_id: String },
    /// The runner, for a searching job whose search `from` ended and expired: the job searches
    /// again under `search_id`, so the expired search's candidate ids keep naming what they named.
    SearchAgain { from: String, search_id: String },
    /// D15: the job ends failed: a job without unfinished slots with `failure` in `jobs.failure`,
    /// one with them (picked, then the backend or its folder failed) with `failure` on every
    /// unfinished slot's row. A job whose user asked to cancel it ends cancelled instead.
    /// `search_id`: the search the failure came of, when it came of one. `change`: the job's
    /// change number the failure was decided on, for a runner that holds no download place: a job
    /// cancelled and queued again meanwhile keeps its search, so only this tells it moved on.
    Fail {
        failure: Failure,
        search_id: Option<String>,
        change: Option<i64>,
    },
    /// Searching again under `search_id`; the job's slots are set aside (dismissed), their
    /// attempts kept. `filters`, when given, become the job's filters; a job without options (a
    /// web UI job) takes none, and the write fails.
    Search {
        search_id: String,
        filters: Option<SourceFilters>,
    },
    /// Queued with these items as its slots' next attempts, under `search_id` when given
    /// (a candidate of another search, download_source).
    Queue {
        items: Vec<(u32, DownloadableItem)>,
        search_id: Option<String>,
    },
    /// A done job's result is rejected: its slots fail with `failure` and `source` is excluded.
    Reject { source: String, failure: Failure },
    /// The slots whose wait for Navidrome failed (their row's `index`) wait again from `now`.
    Reindex { now: i64 },
}

impl Transition {
    /// The states the job may be in (D11, the one list `next` reads too).
    pub fn allowed_from(&self) -> &'static [JobState] {
        use JobState::*;
        match self {
            Transition::Cancel => &[Searching, NeedsSourceChoice, Queued, Downloading],
            Transition::Dismiss => &[Failed, Cancelled, NeedsSourceChoice, NeedsDecision],
            Transition::Pick { .. }
            | Transition::AwaitChoice { .. }
            | Transition::SearchAgain { .. } => &[Searching],
            Transition::Fail { .. } => &[Searching, Queued],
            Transition::Search { .. } | Transition::Queue { .. } => {
                &[Failed, Cancelled, NeedsSourceChoice]
            }
            Transition::Reject { .. } => &[Done],
            Transition::Reindex { .. } => &[Failed],
        }
    }

    /// The search the change was decided on, which the job must still search with when the
    /// writer applies it (D15): a job cancelled and searched again under another search while
    /// its runner read the first one is the new search's, not that runner's.
    pub(crate) fn decided_on(&self) -> Option<&str> {
        match self {
            Transition::Pick { search_id, .. }
            | Transition::AwaitChoice { search_id }
            | Transition::SearchAgain {
                from: search_id, ..
            } => Some(search_id),
            Transition::Fail { search_id, .. } => search_id.as_deref(),
            _ => None,
        }
    }

    /// The job's change number the change was decided on, which the job must still be at when
    /// the writer applies it.
    pub(crate) fn decided_at(&self) -> Option<i64> {
        match self {
            Transition::Fail { change, .. } => *change,
            _ => None,
        }
    }
}

/// What `transition` did.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Transitioned {
    /// Made under change number `seq`.
    Applied {
        from: JobState,
        to: JobState,
        seq: i64,
        /// A Cancel that ended a searching job: the search it was waiting on, as the job held it
        /// in the same write, for the caller to stop (D9).
        stopped_search: Option<String>,
    },
    /// The job is in `state`, which the change is not allowed from, or in which it changes
    /// nothing (a Reindex of a job none of whose slots failed waiting for Navidrome).
    Refused { state: JobState },
    /// No job of the user has that id.
    #[default]
    Unknown,
    /// A Search with filters for a job that keeps no options to hold them in (a web UI job):
    /// dropping them would search without what the caller asked for.
    NoOptions,
}

/// How long a song is left alone after a look at Navidrome that did not find it.
const LOOK_PAUSE_SECS: i64 = 5;

/// Whether LOOK_PAUSE_SECS are not over at `now`, both cut to whole seconds.
fn is_just_missed(at: i64, now: i64) -> bool {
    (0..=LOOK_PAUSE_SECS).contains(&(now - at))
}

/// What `look_again` did.
#[derive(Debug, Default)]
pub struct LookedAgain {
    pub answer: LibraryLookAnswer,
    /// The rows of the songs that wait for Navidrome again because of it.
    pub moved: Vec<DownloadProgress>,
}

pub struct NewSearch {
    pub id: String,
    pub user: UserId,
    pub backend: Option<String>,
    pub query: DownloadQuery,
    /// None for a web UI search.
    pub spec: Option<StoredSpec>,
}

/// How a search ended: its groups, best first, or its failure, each with what it read when the
/// backend finished it (None for a search that timed out or whose poll failed, the groups found
/// before kept).
pub type SearchOutcome =
    Result<(Vec<DownloadableGroup>, Option<SearchStats>), (Failure, Option<SearchStats>)>;

/// What one prune removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pruned {
    pub searches: u64,
    pub dismissed: u64,
    pub jobs: u64,
}

/// A job a source pick continues: now queued, importing in the mode it was
/// recorded with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedJob {
    pub id: String,
    pub import_mode: ImportMode,
}

/// What a pick of sources gets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Claim {
    /// The job it continues, or none when a new one is to be made.
    pub job: Option<ClaimedJob>,
    /// The slots of the picks that are on their way already, which nothing is sent for.
    pub on_their_way: Vec<u32>,
}

/// A ledger write that could not be made: the database's error, or the writer stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerError(pub String);

impl std::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The last row sent for each slot that is not in a terminal state, kept in memory only (design
/// 8.3): progress ticks never reach the disk.
type LiveRows = Arc<Mutex<HashMap<JobSlot, DownloadProgress>>>;

/// Jobs with rows on their way to their user. While this lives the wait for Navidrome leaves them
/// alone, so that how it ends is told last.
#[must_use]
pub struct Untold {
    held: Arc<Mutex<Vec<String>>>,
    jobs: HashSet<String>,
}

impl Drop for Untold {
    fn drop(&mut self) {
        let mut held = (self.held.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        for job in &self.jobs {
            if let Some(at) = held.iter().position(|it| it == job) {
                held.swap_remove(at);
            }
        }
    }
}

#[derive(Clone)]
pub struct Ledger {
    writes: mpsc::UnboundedSender<Write>,
    changes: watch::Receiver<i64>,
    places: watch::Receiver<u64>,
    live: LiveRows,
    /// Pool backing this ledger for read-only lookups (None on recording test ledgers).
    db: Option<SqlitePool>,
    /// The jobs whose failure the database kept refusing, or that their runner could not read
    /// (`strand`), in memory only.
    stranded: Arc<Mutex<HashSet<String>>>,
    /// When the wait for Navidrome failed of the songs it failed for a moment ago.
    missed: Arc<Mutex<HashMap<JobSlot, i64>>>,
    /// The jobs of every `Untold`, once for each.
    untold: Arc<Mutex<Vec<String>>>,
    /// No writer reads `writes`: requests are answered at once, events wait for `Recorded`.
    #[cfg(test)]
    recording: bool,
}

impl Ledger {
    fn channel() -> (Ledger, Inbox) {
        let (writes, inbox) = mpsc::unbounded_channel();
        let (changed, changes) = watch::channel(0);
        let (freed, places) = watch::channel(0);
        let live = LiveRows::default();
        let ledger = Ledger {
            writes,
            changes,
            places,
            live: live.clone(),
            db: None,
            stranded: Arc::default(),
            missed: Arc::default(),
            untold: Arc::default(),
            #[cfg(test)]
            recording: false,
        };
        (
            ledger,
            Inbox {
                writes: inbox,
                changed,
                freed,
                live,
            },
        )
    }

    /// Pool backing this ledger when started against SQLite; None for a recording test ledger.
    pub fn db(&self) -> Option<&SqlitePool> {
        self.db.as_ref()
    }

    /// The last row sent for `slot`, while the slot is not terminal ("Live byte counts are read
    /// from memory", design 8.3).
    pub fn live_row(&self, slot: &JobSlot) -> Option<DownloadProgress> {
        self.live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(slot)
            .cloned()
    }

    /// `job`'s failure could not be written, or its runner could not read it: it waits, searching
    /// or queued, with no runner until the next start of the server, which forgets this, or until
    /// a transition of it is applied.
    pub fn strand(&self, job: &str) {
        self.stranded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(job.to_string());
    }

    /// Whether `job` waits with no runner until the next start (`strand`).
    pub fn stranded(&self, job: &str) -> bool {
        self.stranded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(job)
    }

    /// A ledger with no writer whose events a test reads. Requests that wait for a reply
    /// (create, record_search, search_ended, store_candidates, claim_source_choice, prune,
    /// settled) are answered at once with Ok and the empty answer (no claimed job, nothing
    /// pruned) and are not recorded.
    #[cfg(test)]
    pub fn recording() -> (Ledger, Recorded) {
        let (ledger, inbox) = Ledger::channel();
        let ledger = Ledger {
            recording: true,
            ..ledger
        };
        (
            ledger,
            Recorded {
                inbox: inbox.writes,
            },
        )
    }

    /// Records `event`. The writer logs one the database refused.
    pub fn record(&self, event: JobEvent) {
        // The writer stops only with the runtime.
        let _ = self.writes.send(Write::Event(event));
    }

    /// Records `event` and waits until the writer has stored it, after every write sent before
    /// it. The writer logs one the database refused. A recording ledger records it and answers
    /// at once.
    pub async fn record_stored(&self, event: JobEvent) -> Result<(), LedgerError> {
        #[cfg(test)]
        if self.recording {
            self.record(event);
            return Ok(());
        }
        self.write(|reply| Write::Stored {
            event: Box::new(event),
            reply,
        })
        .await
    }

    /// A ledger whose writer runs on `db` (tests, and start_server_ledger).
    pub fn start(db: SqlitePool) -> Ledger {
        let (mut ledger, inbox) = Ledger::channel();
        ledger.db = Some(db.clone());
        writer::spawn(db, inbox, TransferRegistry::global());
        ledger
    }

    /// Sends the write `make` builds around its reply and waits for the answer. A writer that
    /// stopped is logged here; the writer logs what the database refused.
    async fn write<T: Default>(
        &self,
        make: impl FnOnce(Reply<T>) -> Write,
    ) -> Result<T, LedgerError> {
        #[cfg(test)]
        if self.recording {
            return Ok(T::default());
        }
        let stopped = || {
            let e = LedgerError("the job ledger's writer has stopped".into());
            warn!("{e}");
            e
        };
        let (reply, answer) = oneshot::channel();
        self.writes.send(make(reply)).map_err(|_| stopped())?;
        answer.await.map_err(|_| stopped())?
    }

    /// Records the web UI's `job` as a batch of its own (its id the job's, its label the wanted
    /// album's title, else the first track's), with the job's kind and recording keys, and
    /// first the search it came from when given.
    pub async fn create(&self, job: NewJob, search: Option<NewSearch>) -> Result<(), LedgerError> {
        self.create_with_policy(job, search, None).await
    }

    /// Also records instructions that must survive a restart even before the first
    /// send, such as an archival upgrade's original duration and replacement target.
    pub async fn create_with_policy(
        &self,
        job: NewJob,
        search: Option<NewSearch>,
        policy: impl Into<Option<TransferPolicy>>,
    ) -> Result<(), LedgerError> {
        let policy = policy.into();
        self.write(|reply| Write::Create {
            job: Box::new(job),
            search: search.map(Box::new),
            policy: policy.map(Box::new),
            reply,
        })
        .await
    }

    /// Records `batch` and its `jobs`, in order, each with its recording keys. A job that is the
    /// same recording as an unfinished job of its user (one earlier in this call included) is
    /// not made, nor one past MCP_UNFINISHED_JOBS_PER_USER in an MCP batch. The batch is
    /// written only when one of its jobs is made, or, `for_playlist`, one is already running.
    pub async fn create_batch(
        &self,
        batch: NewJobBatch,
        jobs: Vec<NewJob>,
    ) -> Result<Vec<Admitted>, LedgerError> {
        self.write(|reply| Write::CreateBatch { batch, jobs, reply })
            .await
    }

    /// The last change number; it moves on with every write that changes a job.
    pub fn changes(&self) -> watch::Receiver<i64> {
        self.changes.clone()
    }

    /// Counts the download places given up: it moves on after every write that freed one, so a
    /// runner waiting for a place tries again only then.
    pub fn places(&self) -> watch::Receiver<u64> {
        self.places.clone()
    }

    /// D8: true when `job` (queued) already holds a download place or takes one now, its user's
    /// MCP jobs holding fewer than `limit`.
    pub async fn claim_download(&self, job: &str, limit: u32) -> Result<bool, LedgerError> {
        let job = job.to_string();
        self.write(|reply| Write::ClaimDownload { job, limit, reply })
            .await
    }

    /// `user`'s job `job` changed as `change` says when its state is one `allowed_from` lists.
    /// Once applied, the job is no longer stranded (`strand`): the call that moved it starts its
    /// runner, or ends it.
    pub async fn transition(
        &self,
        user: &UserId,
        job: &str,
        change: Transition,
    ) -> Result<Transitioned, LedgerError> {
        let (user, id) = (user.clone(), job.to_string());
        let changed = self
            .write(|reply| Write::Transition {
                user,
                job: id,
                change: Box::new(change),
                reply,
            })
            .await?;
        if let Transitioned::Applied { .. } = changed {
            self.stranded
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(job);
        }
        Ok(changed)
    }

    /// Notes that the wait of `slots` for Navidrome failed at `now`, so that `look_again` leaves
    /// them alone for a moment.
    pub fn note_missed(&self, slots: Vec<JobSlot>, now: i64) {
        let mut missed = (self.missed.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        missed.retain(|_, at| is_just_missed(*at, now));
        missed.extend(slots.into_iter().map(|slot| (slot, now)));
    }

    /// Holds `jobs` back from the wait for Navidrome. Taken before what makes them wait is
    /// recorded, and kept until the rows that say so were sent.
    pub fn untold(&self, jobs: HashSet<String>) -> Untold {
        (self.untold.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(jobs.iter().cloned());
        Untold {
            held: self.untold.clone(),
            jobs,
        }
    }

    pub fn is_untold(&self, job: &str) -> bool {
        (self.untold.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|held| held == job)
    }

    /// The songs of `looks` as they stand. One of `user`'s whose wait for Navidrome failed more
    /// than LOOK_PAUSE_SECS ago waits again from `now`; nothing else changes, so asking twice is
    /// asking once.
    pub async fn look_again(
        &self,
        user: &UserId,
        looks: Vec<LibraryLook>,
        now: i64,
    ) -> Result<LookedAgain, LedgerError> {
        let user = user.clone();
        let just_missed = (self.missed.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(_, at)| is_just_missed(**at, now))
            .map(|(slot, _)| slot.clone())
            .collect();
        self.write(|reply| Write::LookAgain {
            user,
            looks,
            just_missed,
            now,
            reply,
        })
        .await
    }

    /// Records `search` as its user's for SEARCH_KEPT_SECS. A search of the same
    /// id is renewed instead: kept SEARCH_KEPT_SECS from now, its candidates
    /// dropped until it ends again.
    pub async fn record_search(&self, search: NewSearch) -> Result<(), LedgerError> {
        self.write(|reply| Write::RecordSearch {
            search: Box::new(search),
            reply,
        })
        .await
    }

    /// The search ended as `outcome` says. Moves the change number on, as a job change does,
    /// so a reader waiting on `changes` wakes.
    pub async fn search_ended(&self, id: &str, outcome: SearchOutcome) -> Result<(), LedgerError> {
        let id = id.to_string();
        self.write(|reply| Write::SearchEnded { id, outcome, reply })
            .await
    }

    pub async fn store_candidates(
        &self,
        search_id: &str,
        groups: Vec<DownloadableGroup>,
    ) -> Result<(), LedgerError> {
        let search_id = search_id.to_string();
        self.write(|reply| Write::StoreCandidates {
            search_id,
            groups,
            reply,
        })
        .await
    }

    /// Keeps the tracklist that was read for the album in `query` with its search and with the
    /// jobs that wait for it. One that has a tracklist, or asks for another edition, keeps what
    /// it has.
    pub async fn keep_tracklist(
        &self,
        search_id: &str,
        query: &DownloadQuery,
    ) -> Result<(), LedgerError> {
        let Some(album) = query.album.as_ref().filter(|_| !query.tracks.is_empty()) else {
            return Ok(());
        };
        let (search_id, album_id) = (search_id.to_string(), album.id.clone());
        let tracks = query.tracks.clone();
        self.write(|reply| Write::KeepTracklist {
            search_id,
            album_id,
            tracks,
            reply,
        })
        .await
    }

    /// Takes `picked`, found by `search_id` for `wanted`, for the job of `user` that waits for a
    /// source for it in `folder_id`: the oldest one of that search, else the one of the same
    /// song or album. It is queued then with what is not on its way yet as its slots. One
    /// conditional write in the writer, so of two claims only one gets the job. When
    /// `override_import_mode` is `Some`, `jobs.import_mode` is updated in the same transaction.
    pub async fn claim_source_choice(
        &self,
        user: &UserId,
        search_id: &str,
        folder_id: &str,
        wanted: &DownloadQuery,
        picked: Vec<(u32, DownloadableItem)>,
        override_import_mode: Option<ImportMode>,
    ) -> Result<Claim, LedgerError> {
        let (user, search_id, folder_id, wanted) = (
            user.clone(),
            search_id.to_string(),
            folder_id.to_string(),
            Box::new(wanted.clone()),
        );
        self.write(|reply| Write::ClaimSourceChoice {
            user,
            search_id,
            folder_id,
            wanted,
            picked,
            override_import_mode,
            reply,
        })
        .await
    }

    /// Reserves `key` for a call whose arguments hash to `args_hash`, made by the process
    /// `instance` at `now` (D12 as ruled: a reservation belongs to its process, not to a time).
    pub async fn reserve_key(
        &self,
        key: &RequestKey,
        args_hash: &str,
        instance: &str,
        now: i64,
    ) -> Result<KeyReservation, LedgerError> {
        let (key, args_hash, instance) = (key.clone(), args_hash.to_string(), instance.to_string());
        self.write(|reply| Write::ReserveKey {
            key,
            args_hash,
            instance,
            now,
            reply,
        })
        .await
    }

    /// Stores the result `document` of the call that reserved `key`.
    pub async fn finish_key(
        &self,
        key: &RequestKey,
        document: String,
        is_error: bool,
    ) -> Result<(), LedgerError> {
        let key = key.clone();
        self.write(|reply| Write::FinishKey {
            key,
            document,
            is_error,
            reply,
        })
        .await
    }

    /// Lets go of `key` while process `instance` holds it with no result stored: the key's next
    /// call runs as its first. A stored result stays.
    pub async fn release_key(&self, key: &RequestKey, instance: &str) -> Result<(), LedgerError> {
        let (key, instance) = (key.clone(), instance.to_string());
        self.write(|reply| Write::ReleaseKey {
            key,
            instance,
            reply,
        })
        .await
    }

    /// At `now`: deletes searches with expires_at <= now, dismisses jobs
    /// waiting for a source whose search is gone or expired (D11) and stamps
    /// their updated_at with `now`, deletes terminal jobs with
    /// updated_at < now - JOB_KEPT_SECS unless a playlist needs their results, then
    /// empty batches made before now - JOB_KEPT_SECS with no pending fill, those with
    /// no job and no playlist order made before now - KEY_KEPT_SECS, and
    /// request keys reserved before now - KEY_KEPT_SECS.
    pub async fn prune(&self, now: i64) -> Result<Pruned, LedgerError> {
        self.write(|reply| Write::Prune { now, reply }).await
    }

    /// `batch` fills playlist `playlist_id` in `order`, with no fill failure yet. Like the other
    /// playlist writes, it leaves the change number as it is: the fill runner wakes on it. Each
    /// of them fails when the batch is gone.
    pub async fn set_playlist(
        &self,
        batch: &str,
        playlist_id: &str,
        order: Vec<OrderEntry>,
    ) -> Result<(), LedgerError> {
        let (batch, playlist_id) = (batch.to_string(), playlist_id.to_string());
        self.write(|reply| Write::SetPlaylist {
            batch,
            playlist_id,
            order,
            reply,
        })
        .await
    }

    /// `batch`'s playlist order is now `order`, and the fill that settled it dropped
    /// `hidden_dropped` more hidden entries.
    pub async fn set_playlist_order(
        &self,
        batch: &str,
        order: Vec<OrderEntry>,
        hidden_dropped: u32,
    ) -> Result<(), LedgerError> {
        let batch = batch.to_string();
        self.write(|reply| Write::SetPlaylistOrder {
            batch,
            order,
            hidden_dropped,
            reply,
        })
        .await
    }

    /// The failure of `batch`'s last fill, None once a fill succeeded.
    pub async fn set_playlist_failure(
        &self,
        batch: &str,
        failure: Option<Failure>,
    ) -> Result<(), LedgerError> {
        let batch = batch.to_string();
        self.write(|reply| Write::SetPlaylistFailure {
            batch,
            failure,
            reply,
        })
        .await
    }

    /// Removes `batch` when it holds no job and fills no playlist: a playlist batch whose jobs
    /// all run for earlier calls, once its playlist could not be begun.
    pub async fn remove_followless_batch(&self, batch: &str) -> Result<(), LedgerError> {
        let batch = batch.to_string();
        self.write(|reply| Write::RemoveFollowlessBatch { batch, reply })
            .await
    }

    /// Waits until every write sent before it is applied, so a read after it sees the events
    /// another part (the import queue) recorded before.
    pub async fn applied(&self) -> Result<(), LedgerError> {
        self.write(|reply| Write::Settled { reply }).await
    }

    /// `applied`, in a test whose writer runs.
    #[cfg(test)]
    pub async fn settled(&self) {
        self.applied().await.expect("the ledger writer runs");
    }
}

/// The events a `Ledger::recording` was given.
#[cfg(test)]
pub struct Recorded {
    inbox: mpsc::UnboundedReceiver<Write>,
}

#[cfg(test)]
impl Recorded {
    /// Every event recorded since the last call.
    pub fn events(&mut self) -> Vec<JobEvent> {
        std::iter::from_fn(|| self.inbox.try_recv().ok())
            .map(|write| match write {
                Write::Event(event) => event,
                _ => unreachable!("a recording ledger sends only its events"),
            })
            .collect()
    }
}

/// LEDGER's writer inbox, until start_server_ledger takes it.
static SERVER_INBOX: Mutex<Option<Inbox>> = Mutex::new(None);

/// The server's ledger. Writes wait in its channel until start_server_ledger starts the writer.
pub static LEDGER: LazyLock<Ledger> = LazyLock::new(|| {
    let (ledger, inbox) = Ledger::channel();
    *SERVER_INBOX.lock().unwrap() = Some(inbox);
    ledger
});

/// Starts LEDGER's writer on crate::db::DB, and a task that prunes it now and
/// every PRUNE_EVERY, logging what it removed.
pub fn start_server_ledger() {
    // Making LEDGER first puts its inbox in SERVER_INBOX.
    let ledger = LEDGER.clone();
    let Some(inbox) = SERVER_INBOX.lock().unwrap().take() else {
        return;
    };
    writer::spawn((*crate::db::DB).clone(), inbox, TransferRegistry::global());
    tokio::spawn(async move {
        let mut every = tokio::time::interval(PRUNE_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            // A refused prune and a stopped writer are both logged on their way back.
            if let Ok(Pruned {
                searches,
                dismissed,
                jobs,
            }) = ledger.prune(chrono::Utc::now().timestamp()).await
            {
                if searches + dismissed + jobs > 0 {
                    info!(
                        "Pruned the job ledger: {searches} expired searches removed, \
                         {dismissed} source choices dismissed, {jobs} finished jobs removed"
                    );
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_fns::download::test_support::{group, item};
    use shared::download::{DownloadProgress, DownloadState, IndexState, LibraryCheck};
    use shared::failure::{FailureCode, RetryAdvice, Stage};

    async fn ledger() -> (Ledger, SqlitePool, String, String) {
        let db = crate::db::test_db::migrated().await;
        let (alice, bob) = (
            crate::core::folder_of(&db, "alice").await,
            crate::core::folder_of(&db, "bob").await,
        );
        (Ledger::start(db.clone()), db, alice, bob)
    }

    fn job(id: &str, user: &str, folder: &str, state: JobState, search: Option<&str>) -> NewJob {
        NewJob {
            id: id.into(),
            user: UserId::new(user),
            folder_id: folder.into(),
            wanted: DownloadQuery::new(vec![]),
            import_mode: ImportMode::Singleton,
            state,
            search_id: search.map(str::to_string),
            picked: vec![],
            kind: JobKind::Track,
            options: None,
        }
    }

    fn search(id: &str, user: &str) -> NewSearch {
        NewSearch {
            id: id.into(),
            user: UserId::new(user),
            backend: Some("slskd".into()),
            query: DownloadQuery::new(vec![]),
            spec: None,
        }
    }

    #[tokio::test]
    async fn a_search_is_its_starters_for_a_day_and_keeps_its_candidates() {
        let (ledger, db, _, _) = ledger().await;
        ledger.record_search(search("s1", "alice")).await.unwrap();
        let found = store::search_of(&db, "s1", &UserId::new("alice"))
            .await
            .unwrap()
            .expect("alice's");
        let left = found.expires_at - chrono::Utc::now().timestamp();
        assert!(
            (SEARCH_KEPT_SECS - 5..=SEARCH_KEPT_SECS).contains(&left),
            "{left}"
        );
        assert_eq!(found.candidates, None);
        assert!(store::search_of(&db, "s1", &UserId::new("bob"))
            .await
            .unwrap()
            .is_none());
        let groups = vec![group(
            "peer_a",
            vec![item("peer_a", "One", "a/01.flac")],
            0.9,
        )];
        ledger.store_candidates("s1", groups.clone()).await.unwrap();
        assert_eq!(
            store::search_of(&db, "s1", &UserId::new("alice"))
                .await
                .unwrap()
                .unwrap()
                .candidates,
            Some(groups)
        );
    }

    #[tokio::test]
    async fn a_search_that_ended_keeps_its_spec_stats_and_failure_and_wakes_readers() {
        let (ledger, db, _, _) = ledger().await;
        let spec = StoredSpec {
            text: Some("Kowloon One".into()),
            keep_below_floor: true,
            filters: SourceFilters {
                lossless_only: true,
                ..Default::default()
            },
            reference: serde_json::json!({"artist": "Kowloon", "title": "One"}),
        };
        ledger
            .record_search(NewSearch {
                spec: Some(spec.clone()),
                ..search("s1", "alice")
            })
            .await
            .unwrap();
        let read = || async {
            store::search_of(&db, "s1", &UserId::new("alice"))
                .await
                .unwrap()
                .expect("alice's")
        };
        let mut changes = ledger.changes();
        changes.mark_unchanged();
        let stats = SearchStats {
            query_text: "Kowloon One".into(),
            file_count: 7,
            below_floor: 7,
            ..Default::default()
        };
        let failure = Failure::new(
            FailureCode::SearchAllFiltered,
            Stage::SourceSearch,
            RetryAdvice::OtherQuery,
            "No results found",
        );
        ledger
            .search_ended("s1", Err((failure.clone(), Some(stats.clone()))))
            .await
            .unwrap();
        assert!(changes.has_changed().unwrap(), "a waiting reader wakes");
        let ended = read().await;
        assert_eq!(
            (ended.spec, ended.stats, ended.failure, ended.candidates),
            (Some(spec.clone()), Some(stats.clone()), Some(failure), None)
        );

        // Run again under its id after a restart cut it off, with its own spec: it ends anew.
        ledger
            .record_search(NewSearch {
                spec: Some(spec.clone()),
                ..search("s1", "alice")
            })
            .await
            .unwrap();
        let renewed = read().await;
        assert_eq!(
            (renewed.spec, renewed.stats, renewed.failure),
            (Some(spec), None, None)
        );
        let groups = vec![group(
            "peer_a",
            vec![item("peer_a", "One", "a/01.flac")],
            0.9,
        )];
        ledger
            .search_ended("s1", Ok((groups.clone(), Some(stats.clone()))))
            .await
            .unwrap();
        let found = read().await;
        assert_eq!(
            (found.candidates, found.stats, found.failure),
            (Some(groups), Some(stats), None)
        );
    }

    #[tokio::test]
    async fn an_album_keeps_the_first_whole_tracklist_of_its_own_edition() {
        let (ledger, db, alice, _) = ledger().await;
        let of = |id: &str, songs: &[&str]| {
            let album = shared::metadata::Album {
                id: id.into(),
                title: "Winter Songs".into(),
                artist: "Marrow Choir".into(),
                release_date: None,
                mbid: None,
                cover_url: None,
                release_types: None,
                first_release_date: None,
            };
            let songs = songs.iter().flat_map(|song| wanted_track("Marrow Choir", song, None).tracks);
            DownloadQuery::new(songs.collect()).album(album)
        };
        let waiting = NewJob {
            wanted: of("r1", &[]),
            kind: JobKind::Album,
            ..job("j1", "alice", &alice, JobState::Searching, Some("s1"))
        };
        let asked = NewSearch {
            query: of("r1", &[]),
            ..search("s1", "alice")
        };
        ledger.create(waiting, Some(asked)).await.unwrap();
        let kept = || async {
            let user = UserId::new("alice");
            let job = store::job_record(&db, "j1", &user).await.unwrap().unwrap();
            let search = store::search_of(&db, "s1", &user).await.unwrap().unwrap();
            assert_eq!(job.wanted, search.query);
            job.wanted
        };

        // Another edition, then none at all.
        ledger.keep_tracklist("s1", &of("r2", &["Night"])).await.unwrap();
        ledger.keep_tracklist("s1", &of("r1", &[])).await.unwrap();
        assert_eq!(kept().await, of("r1", &[]));

        let whole = of("r1", &["Night", "Snow", "Night"]);
        ledger.keep_tracklist("s1", &whole).await.unwrap();
        assert_eq!(kept().await, whole);

        ledger.keep_tracklist("s1", &of("r1", &["Night"])).await.unwrap();
        assert_eq!(kept().await, whole);
    }

    #[tokio::test]
    async fn a_search_recorded_again_is_renewed_without_its_candidates() {
        let (ledger, db, _, _) = ledger().await;
        ledger.record_search(search("s1", "alice")).await.unwrap();
        ledger
            .store_candidates(
                "s1",
                vec![group(
                    "peer_a",
                    vec![item("peer_a", "One", "a/01.flac")],
                    0.9,
                )],
            )
            .await
            .unwrap();
        // Run again with what it is run with now.
        let spec = StoredSpec {
            text: Some("Kowloon One live".into()),
            ..StoredSpec::default()
        };
        let again = NewSearch {
            spec: Some(spec.clone()),
            query: wanted_track("Kowloon", "One", None),
            ..search("s1", "alice")
        };
        let query = again.query.clone();
        ledger.record_search(again).await.unwrap();
        let renewed = store::search_of(&db, "s1", &UserId::new("alice"))
            .await
            .unwrap()
            .expect("alice's");
        assert_eq!(renewed.candidates, None);
        assert_eq!((renewed.spec, renewed.query), (Some(spec), query));
        let left = renewed.expires_at - chrono::Utc::now().timestamp();
        assert!(
            (SEARCH_KEPT_SECS - 5..=SEARCH_KEPT_SECS).contains(&left),
            "{left}"
        );
    }

    #[tokio::test]
    async fn only_one_pick_continues_a_job_waiting_for_a_source() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(
                job(
                    "j1",
                    "alice",
                    &alice,
                    JobState::NeedsSourceChoice,
                    Some("s1"),
                ),
                Some(search("s1", "alice")),
            )
            .await
            .unwrap();
        let user = UserId::new("alice");
        let picked = || vec![(0, item("peer_a", "One", "a/01.flac"))];
        let wanted = DownloadQuery::new(vec![]);
        let (a, b) = tokio::join!(
            ledger.claim_source_choice(&user, "s1", &alice, &wanted, picked(), None),
            ledger.claim_source_choice(&user, "s1", &alice, &wanted, picked(), None)
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!([&a.on_their_way[..], &b.on_their_way[..]].concat(), [0]);
        let (a, b) = (a.job, b.job);
        let mode = a
            .iter()
            .chain(b.iter())
            .map(|c| c.import_mode)
            .collect::<Vec<_>>();
        assert_eq!(mode, vec![ImportMode::Singleton]);
        let mut got = vec![a.map(|c| c.id), b.map(|c| c.id)];
        got.sort();
        assert_eq!(got, vec![None, Some("j1".to_string())]);
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Queued));
        // Only the claim that got the job stored its picks.
        let slots: Vec<u32> = sqlx::query_scalar("SELECT slot FROM job_tracks WHERE job_id = 'j1'")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(slots, vec![0]);
    }

    #[tokio::test]
    async fn a_job_is_stored_with_its_picked_slots_and_their_first_attempts() {
        let (ledger, db, alice, _) = ledger().await;
        let one = item("peer_a", "One", "a/01.flac");
        ledger
            .create(
                NewJob {
                    picked: vec![(0, one.clone())],
                    ..job("j1", "alice", &alice, JobState::Queued, None)
                },
                None,
            )
            .await
            .unwrap();
        let jobs = store::unfinished(&db).await.unwrap().jobs;
        assert_eq!(
            jobs[0]
                .slots
                .iter()
                .map(|s| (s.slot, s.state, s.attempts.clone()))
                .collect::<Vec<_>>(),
            vec![(0, JobState::Queued, vec![Some(one)])]
        );
    }

    #[tokio::test]
    async fn a_pick_continues_only_the_users_own_job_into_its_folder() {
        let (ledger, db, alice, bob) = ledger().await;
        ledger
            .create(
                job(
                    "j1",
                    "alice",
                    &alice,
                    JobState::NeedsSourceChoice,
                    Some("s1"),
                ),
                Some(search("s1", "alice")),
            )
            .await
            .unwrap();
        assert_eq!(
            ledger
                .claim_source_choice(
                    &UserId::new("bob"),
                    "s1",
                    &bob,
                    &DownloadQuery::new(vec![]),
                    vec![],
                    None
                )
                .await,
            Ok(Claim::default())
        );
        assert_eq!(
            ledger
                .claim_source_choice(
                    &UserId::new("alice"),
                    "s1",
                    &bob,
                    &DownloadQuery::new(vec![]),
                    vec![],
                    None
                )
                .await,
            Ok(Claim::default())
        );
        assert_eq!(
            store::job_state(&db, "j1").await,
            Some(JobState::NeedsSourceChoice)
        );
    }

    #[tokio::test]
    async fn pruning_drops_old_searches_dead_choices_and_old_finished_jobs() {
        let (ledger, db, alice, _) = ledger().await;
        let now = chrono::Utc::now().timestamp();
        ledger
            .create(
                job(
                    "waiting",
                    "alice",
                    &alice,
                    JobState::NeedsSourceChoice,
                    Some("s1"),
                ),
                Some(search("s1", "alice")),
            )
            .await
            .unwrap();
        ledger
            .create(job("done", "alice", &alice, JobState::Done, None), None)
            .await
            .unwrap();
        ledger
            .create(
                job("running", "alice", &alice, JobState::Downloading, None),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            ledger.prune(now + SEARCH_KEPT_SECS - 60).await,
            Ok(Pruned {
                searches: 0,
                dismissed: 0,
                jobs: 0
            })
        );
        let dismissed_at = now + SEARCH_KEPT_SECS + 60;
        assert_eq!(
            ledger.prune(dismissed_at).await,
            Ok(Pruned {
                searches: 1,
                dismissed: 1,
                jobs: 0
            })
        );
        assert_eq!(
            store::job_state(&db, "waiting").await,
            Some(JobState::Dismissed)
        );
        // "waiting" was stamped at dismissed_at, so only "done" is a month old here.
        assert_eq!(
            ledger.prune(now + JOB_KEPT_SECS + 60).await,
            Ok(Pruned {
                searches: 0,
                dismissed: 0,
                jobs: 1
            })
        );
        assert_eq!(store::job_state(&db, "done").await, None);
        assert_eq!(
            store::job_state(&db, "waiting").await,
            Some(JobState::Dismissed)
        );
        assert_eq!(
            ledger.prune(dismissed_at + JOB_KEPT_SECS + 1).await,
            Ok(Pruned {
                searches: 0,
                dismissed: 0,
                jobs: 1
            })
        );
        assert_eq!(store::job_state(&db, "waiting").await, None);
        assert_eq!(
            store::job_state(&db, "running").await,
            Some(JobState::Downloading)
        );
        // Their batches went with them: only the running job's is kept.
        let batches: Vec<String> = sqlx::query_scalar("SELECT id FROM batches")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(batches, vec!["running".to_string()]);
    }

    #[tokio::test]
    async fn a_search_expires_at_its_expiry_and_not_a_second_before() {
        let (ledger, db, _, _) = ledger().await;
        ledger.record_search(search("s1", "alice")).await.unwrap();
        let expires_at = store::search_of(&db, "s1", &UserId::new("alice"))
            .await
            .unwrap()
            .expect("alice's")
            .expires_at;
        assert_eq!(ledger.prune(expires_at - 1).await.unwrap().searches, 0);
        assert_eq!(ledger.prune(expires_at).await.unwrap().searches, 1);
    }

    #[test]
    fn a_job_follows_its_earliest_unfinished_slot_and_ends_with_the_last() {
        use JobState::*;
        for (slots, job) in [
            (vec![Downloading, NeedsDecision, Done], Downloading),
            (vec![Indexing, Importing], Importing),
            (vec![NeedsDecision, Failed], NeedsDecision),
            (vec![Done, Failed, Cancelled], Failed),
            (vec![Done, Dismissed, Cancelled], Done),
            (vec![Cancelled, Dismissed], Cancelled),
            (vec![Dismissed, Dismissed], Dismissed),
        ] {
            assert_eq!(job_state(&slots), job, "{slots:?}");
        }
    }

    fn row_of(
        job: &str,
        slot: u32,
        item: &str,
        state: DownloadState,
        transferred: u64,
    ) -> DownloadProgress {
        DownloadProgress {
            transferred,
            ..DownloadProgress::queued(format!("t-{item}"), "peer_a".into(), item.into(), 100)
                .with_state(state)
                .with_job(JobSlot {
                    job: job.into(),
                    slot,
                })
        }
    }

    #[tokio::test]
    async fn slot_rows_move_the_slot_and_its_job() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![
                (0, item("peer_a", "One", "01.flac")),
                (1, item("peer_a", "Two", "02.flac")),
            ],
        });
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of("j1", 0, "01.flac", DownloadState::InProgress, 10)],
        });
        ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![row_of(
                "j1",
                1,
                "02.flac",
                DownloadState::Failed("Per-track timeout".into()),
                0,
            )],
        });
        ledger.settled().await;
        assert_eq!(
            store::job_state(&db, "j1").await,
            Some(JobState::Downloading)
        );
        ledger.record(JobEvent::Slots {
            state: JobState::Cancelled,
            rows: vec![row_of("j1", 0, "01.flac", DownloadState::Cancelled, 10)],
        });
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
    }

    #[tokio::test]
    async fn a_slot_that_ended_never_moves_again() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![
                (0, item("peer_a", "One", "01.flac")),
                (1, item("peer_a", "Two", "02.flac")),
            ],
        });
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        ledger.record(JobEvent::Dismiss(vec![slot.clone()]));
        // A later row, a retry's import and an index wait leave the dismissed slot alone.
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of("j1", 0, "01.flac", DownloadState::InProgress, 10)],
        });
        let import = StoredImport {
            stamps: None,
            sources: vec!["/downloads/b/01.flac".into()],
            files: vec!["/downloads/b/01.flac".into()],
            target: "/music".into(),
            album: false,
            cleanup_root: None,
            choices: None,
            choice: DriverChoice::Auto,
            duplicates: DuplicateRule::Guarded,
            last_run: None,
            automatic_runs: Default::default(),
            rows: vec![(
                slot.clone(),
                row_of("j1", 0, "01.flac", DownloadState::ImportQueued(1), 100),
            )],
        };
        ledger.record(JobEvent::ImportQueued(Box::new(import)));
        ledger.settled().await;
        let states: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT state, last_row, import_job FROM job_tracks WHERE job_id = 'j1' ORDER BY slot",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            states,
            vec![
                ("dismissed".to_string(), None, None),
                ("queued".to_string(), None, None)
            ]
        );
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Queued));
    }

    #[tokio::test]
    async fn a_row_of_another_transfer_is_stored_in_the_same_state() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "01.flac"))],
        });
        let first = row_of("j1", 0, "01.flac", DownloadState::Queued, 0);
        // The slot failed over to peer_b's transfer, which is queued too.
        let next = DownloadProgress {
            id: "t-b01".into(),
            source: "peer_b".into(),
            item: "b/01.flac".into(),
            ..first.clone()
        };
        for row in [first, next.clone()] {
            ledger.record(JobEvent::Slots {
                state: JobState::Downloading,
                rows: vec![row],
            });
        }
        ledger.settled().await;
        assert_eq!(
            store::open_rows(&db, &UserId::new("alice")).await.unwrap(),
            vec![next]
        );
    }

    #[tokio::test]
    async fn progress_ticks_reach_the_disk_only_when_the_state_changes() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "01.flac"))],
        });
        for transferred in [10, 20, 30] {
            ledger.record(JobEvent::Slots {
                state: JobState::Downloading,
                rows: vec![row_of(
                    "j1",
                    0,
                    "01.flac",
                    DownloadState::InProgress,
                    transferred,
                )],
            });
        }
        ledger.settled().await;
        let rows = store::open_rows(&db, &UserId::new("alice")).await.unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| (r.state.clone(), r.transferred))
                .collect::<Vec<_>>(),
            vec![(DownloadState::InProgress, 10)]
        );
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of("j1", 0, "01.flac", DownloadState::Completed, 100)],
        });
        ledger.settled().await;
        let rows = store::open_rows(&db, &UserId::new("alice")).await.unwrap();
        assert_eq!(
            (rows[0].state.clone(), rows[0].transferred),
            (DownloadState::Completed, 100)
        );
    }

    #[tokio::test]
    async fn an_index_change_reaches_the_disk() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "01.flac"))],
        });
        let imported = row_of("j1", 0, "01.flac", DownloadState::Imported, 100);
        let waiting = DownloadProgress {
            index: Some(IndexState::Waiting),
            ..imported.clone()
        };
        for row in [imported, waiting.clone()] {
            ledger.record(JobEvent::Slots {
                state: JobState::Indexing,
                rows: vec![row],
            });
        }
        ledger.settled().await;
        assert_eq!(
            store::open_rows(&db, &UserId::new("alice")).await.unwrap(),
            vec![waiting]
        );
    }

    #[tokio::test]
    async fn open_rows_are_the_rows_of_unfinished_slots() {
        let (ledger, db, alice, _) = ledger().await;
        for id in ["open", "finished"] {
            ledger
                .create(job(id, "alice", &alice, JobState::Queued, None), None)
                .await
                .unwrap();
            ledger.record(JobEvent::Picked {
                job: id.into(),
                items: vec![
                    (0, item("peer_a", "One", "01.flac")),
                    (1, item("peer_a", "Two", "02.flac")),
                    (2, item("peer_a", "Three", "03.flac")),
                ],
            });
            // Every slot has a row, so only the state keeps one out.
            ledger.record(JobEvent::Slots {
                state: JobState::Downloading,
                rows: ["01.flac", "02.flac", "03.flac"]
                    .into_iter()
                    .zip(0..)
                    .map(|(file, slot)| row_of(id, slot, file, DownloadState::InProgress, 10))
                    .collect(),
            });
        }
        ledger.record(JobEvent::Dismiss(vec![JobSlot {
            job: "open".into(),
            slot: 1,
        }]));
        ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![row_of(
                "open",
                2,
                "03.flac",
                DownloadState::Failed("Per-track timeout".into()),
                10,
            )],
        });
        ledger.record(JobEvent::Ended {
            job: "finished".into(),
            state: JobState::Failed,
            failure: None,
        });
        ledger.settled().await;
        let rows = store::open_rows(&db, &UserId::new("alice")).await.unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| (r.item.as_str(), r.job.clone()))
                .collect::<Vec<_>>(),
            vec![(
                "01.flac",
                Some(JobSlot {
                    job: "open".into(),
                    slot: 0
                })
            )]
        );
        assert!(store::open_rows(&db, &UserId::new("bob"))
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_failed_import_keeps_the_failure_of_its_row() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "01.flac"))],
        });
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let import = StoredImport {
            stamps: None,
            sources: vec![PathBuf::from("/downloads/b/01.flac")],
            files: vec![PathBuf::from("/downloads/b/01.flac")],
            target: "/music".into(),
            album: false,
            cleanup_root: None,
            choices: None,
            choice: DriverChoice::Auto,
            duplicates: DuplicateRule::Skip,
            last_run: None,
            automatic_runs: Default::default(),
            rows: vec![(
                slot.clone(),
                row_of("j1", 0, "01.flac", DownloadState::ImportQueued(1), 100),
            )],
        };
        ledger.record(JobEvent::ImportQueued(Box::new(import.clone())));
        // Soulful's text for an import beets skipped as a duplicate (ImportOutcome's Display).
        let failure = Failure::new(
            FailureCode::ImportAlreadyInLibrary,
            Stage::Import,
            RetryAdvice::NotRetryable,
            "Already in library",
        );
        let skipped = row_of("j1", 0, "01.flac", DownloadState::ImportSkipped, 100)
            .with_failure(failure.clone());
        ledger.record(JobEvent::ImportDone(Box::new(ImportDone {
            import,
            rows: vec![skipped.clone()],
            next: JobState::Failed,
            index: None,
            results: vec![],
        })));
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        let row: String = sqlx::query_scalar("SELECT last_row FROM job_tracks WHERE job_id = 'j1'")
            .fetch_one(&db)
            .await
            .unwrap();
        let row: DownloadProgress = serde_json::from_str(&row).unwrap();
        assert_eq!(
            (row.state, row.failure),
            (DownloadState::ImportSkipped, Some(failure))
        );
        // Its timeline names the failure too.
        let timeline = store::timeline_of(&db, "j1").await.unwrap();
        let failed = timeline.last().unwrap();
        assert_eq!(
            (
                failed.event.as_str(),
                failed.stage,
                failed.facts.get("code")
            ),
            (
                "failed",
                Stage::Import,
                Some(&serde_json::json!("import_already_in_library"))
            )
        );
    }

    #[tokio::test]
    async fn an_import_is_kept_only_for_a_decision_and_an_indexed_one_keeps_its_wait() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![
                (0, item("peer_a", "One", "01.flac")),
                (1, item("peer_a", "Two", "02.flac")),
            ],
        });
        let import = |slot: u32, file: &str| StoredImport {
            stamps: None,
            sources: vec![PathBuf::from(format!("/downloads/b/{file}"))],
            files: vec![PathBuf::from(format!("/downloads/b/{file}"))],
            target: "/music".into(),
            album: false,
            cleanup_root: None,
            choices: None,
            choice: DriverChoice::Auto,
            duplicates: DuplicateRule::Guarded,
            last_run: None,
            automatic_runs: Default::default(),
            rows: vec![(
                JobSlot {
                    job: "j1".into(),
                    slot,
                },
                DownloadProgress::queued(format!("t-{file}"), "peer_a".into(), file.into(), 100)
                    .with_state(DownloadState::ImportQueued(1)),
            )],
        };
        for (slot, file) in [(0, "01.flac"), (1, "02.flac")] {
            ledger.record(JobEvent::ImportQueued(Box::new(import(slot, file))));
        }
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Importing));
        let wait = IndexWait {
            import: "/downloads/b/01.flac".into(),
            library: "/music".into(),
            items: vec![ImportedItem {
                path: "Zzqx Artist/Qzz Album/01 One.flac".into(),
                recording_mbid: None,
                artist: "Zzqx Artist".into(),
                title: "One".into(),
                album: "Qzz Album".into(),
                beets_id: None,
                release_mbid: None,
                match_per_mille: None,
            }],
            since: 0,
            baseline: None,
            checked: None,
        };
        let applied = SlotResult::Imported {
            applied: wait.items.clone(),
            untagged: true,
            listed: None,
            replaced: vec![],
            not_replaced: vec![],
            slots: None,
        };
        ledger.record(JobEvent::ImportDone(Box::new(ImportDone {
            import: import(0, "01.flac"),
            rows: vec![row_of("j1", 0, "01.flac", DownloadState::Imported, 100)],
            next: JobState::Indexing,
            index: Some(wait.clone()),
            results: vec![(
                JobSlot {
                    job: "j1".into(),
                    slot: 0,
                },
                applied.clone(),
            )],
        })));
        ledger.record(JobEvent::ImportDone(Box::new(ImportDone {
            import: import(1, "02.flac"),
            rows: vec![row_of(
                "j1",
                1,
                "02.flac",
                DownloadState::ImportSkipped,
                100,
            )],
            next: JobState::NeedsDecision,
            index: None,
            results: vec![],
        })));
        ledger.settled().await;
        let slots: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT state, import_job, index_wait FROM job_tracks WHERE job_id = 'j1' ORDER BY slot",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        let parsed = slots
            .iter()
            .map(|(state, import, wait)| {
                (
                    state.as_str(),
                    import.as_deref().map(|j| serde_json::from_str(j).unwrap()),
                    wait.as_deref().map(|j| serde_json::from_str(j).unwrap()),
                )
            })
            .collect::<Vec<(&str, Option<StoredImport>, Option<IndexWait>)>>();
        assert_eq!(
            parsed,
            vec![
                ("indexing", None, Some(wait)),
                ("needs_decision", Some(import(1, "02.flac")), None),
            ]
        );
        let results: Vec<Option<String>> =
            sqlx::query_scalar("SELECT result FROM job_tracks WHERE job_id = 'j1' ORDER BY slot")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            results
                .iter()
                .map(|r| r.as_deref().map(|r| serde_json::from_str(r).unwrap()))
                .collect::<Vec<Option<SlotResult>>>(),
            vec![Some(applied), None]
        );
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        let rows = store::open_rows(&db, &UserId::new("alice")).await.unwrap();
        assert_eq!(
            rows.iter().map(|r| r.state.clone()).collect::<Vec<_>>(),
            vec![DownloadState::Imported, DownloadState::ImportSkipped]
        );
    }

    #[test]
    fn an_import_result_is_read_by_the_versions_before_and_after_its_slots() {
        /// SlotResult as versions without `slots` have it.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Earlier {
            Imported {
                applied: Vec<ImportedItem>,
                untagged: bool,
                listed: Option<Vec<SongFacts>>,
                #[serde(default)]
                replaced: Vec<Replacement>,
                #[serde(default)]
                not_replaced: Vec<String>,
            },
            AlreadyInLibrary {
                existing: Vec<ImportedItem>,
            },
        }
        // As a version without `slots` stored it.
        let stored = r#"{"imported":{"applied":[{"path":"Zzqx Artist/Qzz Album/01 One.flac","recording_mbid":null,"artist":"Zzqx Artist","title":"One","beets_id":null,"release_mbid":null,"album":"Qzz Album","match_per_mille":null}],"untagged":false,"listed":null,"replaced":[],"not_replaced":[]}}"#;
        let result: SlotResult = serde_json::from_str(stored).unwrap();
        assert_eq!(serde_json::to_string(&result).unwrap(), stored);
        let SlotResult::Imported {
            applied,
            slots: None,
            ..
        } = result
        else {
            panic!("{result:?}")
        };
        let slot = JobSlot {
            job: "j1".into(),
            slot: 1,
        };
        let now = SlotResult::Imported {
            applied: applied.clone(),
            untagged: false,
            listed: None,
            replaced: vec![],
            not_replaced: vec![],
            slots: Some(vec![slot]),
        };
        let written = serde_json::to_string(&now).unwrap();
        assert_eq!(serde_json::from_str::<SlotResult>(&written).unwrap(), now);
        let earlier: Earlier = serde_json::from_str(&written).unwrap();
        assert_eq!(serde_json::to_string(&earlier).unwrap(), stored);
    }

    #[tokio::test]
    async fn an_unreadable_slot_ends_failed() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(
                NewJob {
                    picked: vec![
                        (0, item("peer_a", "One", "01.flac")),
                        (1, item("peer_a", "Two", "02.flac")),
                    ],
                    ..job("j1", "alice", &alice, JobState::Queued, None)
                },
                None,
            )
            .await
            .unwrap();
        ledger.record(JobEvent::Unreadable(vec![JobSlot {
            job: "j1".into(),
            slot: 0,
        }]));
        ledger.settled().await;
        let states: Vec<String> =
            sqlx::query_scalar("SELECT state FROM job_tracks WHERE job_id = 'j1' ORDER BY slot")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(states, vec!["failed", "queued"]);
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Queued));
    }

    #[tokio::test]
    async fn a_recording_ledger_answers_requests_at_once_and_keeps_only_events() {
        let (ledger, mut recorded) = Ledger::recording();
        ledger
            .create(job("j1", "alice", "f1", JobState::Queued, None), None)
            .await
            .unwrap();
        assert_eq!(
            ledger
                .claim_source_choice(
                    &UserId::new("alice"),
                    "s1",
                    "f1",
                    &DownloadQuery::new(vec![]),
                    vec![],
                    None
                )
                .await,
            Ok(Claim::default())
        );
        assert_eq!(ledger.prune(0).await, Ok(Pruned::default()));
        ledger.settled().await;
        let ended = JobEvent::Ended {
            job: "j1".into(),
            state: JobState::Failed,
            failure: None,
        };
        ledger.record(ended.clone());
        assert_eq!(recorded.events(), vec![ended]);
        assert!(recorded.events().is_empty());
    }

    #[test]
    fn every_state_has_its_design_name() {
        use JobState::*;
        for (state, name, terminal) in [
            (Searching, "searching", false),
            (NeedsSourceChoice, "needs_source_choice", false),
            (Queued, "queued", false),
            (Downloading, "downloading", false),
            (Importing, "importing", false),
            (Indexing, "indexing", false),
            (NeedsDecision, "needs_decision", false),
            (Done, "done", true),
            (Failed, "failed", true),
            (Cancelled, "cancelled", true),
            (Dismissed, "dismissed", true),
        ] {
            assert_eq!(
                (state.as_str(), JobState::parse(name), state.is_terminal()),
                (name, Some(state), terminal)
            );
        }
        let names: Vec<String> = TERMINAL
            .iter()
            .map(|s| format!("'{}'", s.as_str()))
            .collect();
        assert_eq!(TERMINAL_SQL, format!("({})", names.join(", ")));
    }

    fn wanted_track(artist: &str, title: &str, mbid: Option<&str>) -> DownloadQuery {
        DownloadQuery::new(vec![shared::metadata::Track {
            id: String::new(),
            title: title.into(),
            artist: artist.into(),
            album_id: None,
            album_title: None,
            release_date: None,
            duration: Some("4:23".into()),
            mbid: mbid.map(str::to_string),
            release_mbid: None,
            key: None,
            disc: None,
            position: None,
        }])
    }

    /// alice's searching MCP job `id`, under search `search-{id}`.
    fn mcp_job(id: &str, folder: &str, wanted: DownloadQuery) -> NewJob {
        NewJob {
            search_id: Some(format!("search-{id}")),
            wanted,
            kind: JobKind::Track,
            options: Some(JobOptions {
                pick: Pick::Auto,
                min_score: 0.7,
                filters: SourceFilters::default(),
                max_sources: 4,
                replace: None,
            }),
            ..job(id, "alice", folder, JobState::Searching, None)
        }
    }

    fn batch_of(id: &str) -> NewJobBatch {
        NewJobBatch {
            id: id.into(),
            user: UserId::new("alice"),
            label: Some("Christmas".into()),
            origin: BatchOrigin::Mcp,
            for_playlist: false,
        }
    }

    /// `n` queued MCP jobs of alice, each for its own carol, under new uuids.
    fn queued_carols(n: usize, folder: &str) -> Vec<NewJob> {
        (0..n)
            .map(|n| NewJob {
                state: JobState::Queued,
                ..mcp_job(
                    &uuid::Uuid::new_v4().to_string(),
                    folder,
                    wanted_track("Marrow Choir", &format!("Carol {n}"), None),
                )
            })
            .collect()
    }

    #[test]
    fn a_recording_is_keyed_by_its_mbid_and_its_normalized_names() {
        let keys = recording_keys(
            &wanted_track(
                "Marrow Choir",
                "O Holy Night!",
                Some("0A2F7E4B-6C1D-4E8A-9B3F-5D7C1E2A4B6C"),
            ),
            JobKind::Track,
        );
        assert_eq!(
            keys.mbid.as_deref(),
            Some("recording:0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c")
        );
        assert_eq!(
            keys,
            recording_keys(
                &wanted_track(
                    "marrow choir",
                    "O Holy Night",
                    Some("0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c")
                ),
                JobKind::Track
            )
        );
        assert_eq!(
            recording_keys(
                &wanted_track("Marrow Choir", "O Holy Night", None),
                JobKind::Track
            )
            .mbid,
            None
        );
    }

    #[test]
    fn an_album_is_keyed_by_its_release() {
        let album = shared::metadata::Album {
            id: "r1".into(),
            title: "Winter Songs".into(),
            artist: "Marrow Choir".into(),
            release_date: None,
            mbid: Some("5D7C1E2A-4B6C-4E8A-9B3F-0A2F7E4B6C1D".into()),
            cover_url: None,
            release_types: None,
            first_release_date: None,
        };
        let keys = recording_keys(&DownloadQuery::new(vec![]).album(album), JobKind::Album);
        assert_eq!(
            keys,
            RecordingKeys {
                duration_s: None,
                mbid: Some("release:5d7c1e2a-4b6c-4e8a-9b3f-0a2f7e4b6c1d".into()),
                text: Some("album:marrow choir\u{1f}winter songs".into()),
            }
        );
    }

    #[tokio::test]
    async fn two_requests_for_one_recording_make_one_job() {
        let (ledger, db, alice, _) = ledger().await;
        let night = || wanted_track("Marrow Choir", "O Holy Night", None);
        let (a, b) = tokio::join!(
            ledger.create_batch(batch_of("b1"), vec![mcp_job("j1", &alice, night())]),
            ledger.create_batch(batch_of("b2"), vec![mcp_job("j2", &alice, night())])
        );
        let mut answers = vec![a.unwrap().remove(0), b.unwrap().remove(0)];
        answers.sort_by_key(|a| matches!(a, Admitted::AlreadyRunning { .. }));
        assert_eq!(answers[0], Admitted::Created);
        let Admitted::AlreadyRunning { job, state } = &answers[1] else {
            panic!("{answers:?}")
        };
        assert_eq!(state, &JobState::Searching);
        assert_eq!(store::job_state(&db, job).await, Some(JobState::Searching));
        // In one call, the second of two equal items is the first one's.
        let both = ledger
            .create_batch(
                batch_of("b3"),
                vec![
                    mcp_job(
                        "j3",
                        &alice,
                        wanted_track("Marrow Choir", "Silent Night", None),
                    ),
                    mcp_job(
                        "j4",
                        &alice,
                        wanted_track("Marrow Choir", "Silent Night", None),
                    ),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            both[1],
            Admitted::AlreadyRunning {
                job: "j3".into(),
                state: JobState::Searching
            }
        );
    }

    #[tokio::test]
    async fn text_matches_check_track_lengths_and_prefer_an_exact_recording_id() {
        let (ledger, _, alice, _) = ledger().await;
        let take = |job, duration: &str, mbid| {
            let mut query = wanted_track("Marrow Choir", "O Holy Night", mbid);
            query.tracks[0].duration = Some(duration.into());
            mcp_job(job, &alice, query)
        };
        let mbid = Some("0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c");
        let admitted = ledger
            .create_batch(
                batch_of("b1"),
                vec![
                    take("short", "3:00", None),
                    take("long", "6:45", None),
                    take("duplicate", "6:45", None),
                    take("close", "3:05", None),
                    take("different", "3:06", None),
                    take("live", "8:00", mbid),
                    take("identified", "3:00", mbid),
                ],
            )
            .await
            .unwrap();
        let running = |job: &str| Admitted::AlreadyRunning {
            job: job.into(),
            state: JobState::Searching,
        };
        assert_eq!(
            admitted,
            vec![
                Admitted::Created,
                Admitted::Created,
                running("long"),
                running("short"),
                Admitted::Created,
                Admitted::Created,
                running("live"),
            ]
        );
    }

    #[tokio::test]
    async fn two_takes_with_their_own_mbids_are_two_recordings() {
        let (ledger, _, alice, _) = ledger().await;
        let take = |mbid| wanted_track("Marrow Choir", "O Holy Night", Some(mbid));
        let made = ledger
            .create_batch(
                batch_of("b1"),
                vec![
                    mcp_job(
                        "studio",
                        &alice,
                        take("0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c"),
                    ),
                    mcp_job("live", &alice, take("9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f")),
                    // No MBID: the names decide.
                    mcp_job(
                        "unknown",
                        &alice,
                        wanted_track("Marrow Choir", "O Holy Night", None),
                    ),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            made,
            vec![
                Admitted::Created,
                Admitted::Created,
                Admitted::AlreadyRunning {
                    job: "studio".into(),
                    state: JobState::Searching
                }
            ]
        );
    }

    #[tokio::test]
    async fn a_batch_whose_every_item_runs_already_is_not_written() {
        let (ledger, db, alice, _) = ledger().await;
        let night = || wanted_track("Marrow Choir", "O Holy Night", None);
        ledger
            .create_batch(batch_of("b1"), vec![mcp_job("j1", &alice, night())])
            .await
            .unwrap();
        ledger
            .create_batch(batch_of("b2"), vec![mcp_job("j2", &alice, night())])
            .await
            .unwrap();
        let batches: Vec<(String, Option<String>, String)> =
            sqlx::query_as("SELECT id, label, origin FROM batches ORDER BY id")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            batches,
            vec![("b1".into(), Some("Christmas".into()), "mcp".into())]
        );
    }

    #[tokio::test]
    async fn a_web_ui_job_blocks_an_mcp_request_until_it_ends() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(
                NewJob {
                    wanted: wanted_track("Marrow Choir", "O Holy Night", None),
                    ..job("ui", "alice", &alice, JobState::Queued, None)
                },
                None,
            )
            .await
            .unwrap();
        let first = ledger
            .create_batch(
                batch_of("b1"),
                vec![mcp_job(
                    "j1",
                    &alice,
                    wanted_track("Marrow Choir", "O Holy Night", None),
                )],
            )
            .await
            .unwrap();
        assert_eq!(
            first,
            vec![Admitted::AlreadyRunning {
                job: "ui".into(),
                state: JobState::Queued
            }]
        );
        ledger.record(JobEvent::Ended {
            job: "ui".into(),
            state: JobState::Failed,
            failure: None,
        });
        let again = ledger
            .create_batch(
                batch_of("b2"),
                vec![mcp_job(
                    "j2",
                    &alice,
                    wanted_track("Marrow Choir", "O Holy Night", None),
                )],
            )
            .await
            .unwrap();
        assert_eq!(again, vec![Admitted::Created]);
        // The web UI job is a batch of its own, named by what it asked for.
        let batch: (String, Option<String>, String, String) = sqlx::query_as(
            "SELECT b.id, b.label, b.origin, j.kind FROM jobs j JOIN batches b ON b.id = j.batch_id \
             WHERE j.id = 'ui'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(
            batch,
            (
                "ui".into(),
                Some("O Holy Night".into()),
                "ui".into(),
                "track".into()
            )
        );
    }

    #[tokio::test]
    async fn a_user_at_the_bound_of_unfinished_jobs_gets_no_more() {
        let (ledger, _, alice, _) = ledger().await;
        let jobs = queued_carols(MCP_UNFINISHED_JOBS_PER_USER as usize, &alice);
        let first = jobs[0].id.clone();
        let at_bound = ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        assert!(at_bound.iter().all(|a| a == &Admitted::Created));
        let next = || {
            vec![mcp_job(
                &uuid::Uuid::new_v4().to_string(),
                &alice,
                wanted_track("Marrow Choir", "O Holy Night", None),
            )]
        };
        assert_eq!(
            ledger.create_batch(batch_of("b2"), next()).await.unwrap(),
            vec![Admitted::OverLimit {
                unfinished: MCP_UNFINISHED_JOBS_PER_USER
            }]
        );
        ledger.record(JobEvent::Ended {
            job: first,
            state: JobState::Failed,
            failure: None,
        });
        assert_eq!(
            ledger.create_batch(batch_of("b3"), next()).await.unwrap(),
            vec![Admitted::Created]
        );
    }

    #[tokio::test]
    async fn only_one_transition_wins_a_race() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create_batch(
                batch_of("b1"),
                vec![mcp_job(
                    "j1",
                    &alice,
                    wanted_track("Marrow Choir", "O Holy Night", None),
                )],
            )
            .await
            .unwrap();
        ledger.record(JobEvent::Ended {
            job: "j1".into(),
            state: JobState::Failed,
            failure: None,
        });
        let user = UserId::new("alice");
        let (a, b) = tokio::join!(
            ledger.transition(
                &user,
                "j1",
                Transition::Search {
                    search_id: "s2".into(),
                    filters: None
                }
            ),
            ledger.transition(&user, "j1", Transition::Dismiss)
        );
        let mut got = vec![a.unwrap(), b.unwrap()];
        got.sort_by_key(|t| matches!(t, Transitioned::Refused { .. }));
        assert!(
            matches!(
                got[0],
                Transitioned::Applied {
                    from: JobState::Failed,
                    to: JobState::Searching | JobState::Dismissed,
                    ..
                }
            ),
            "{got:?}"
        );
        assert!(
            matches!(
                got[1],
                Transitioned::Refused {
                    state: JobState::Searching | JobState::Dismissed
                }
            ),
            "{got:?}"
        );
        assert_eq!(
            ledger
                .transition(&UserId::new("bob"), "j1", Transition::Dismiss)
                .await
                .unwrap(),
            Transitioned::Unknown
        );
        assert!(matches!(
            store::job_state(&db, "j1").await,
            Some(JobState::Searching | JobState::Dismissed)
        ));
    }

    // Each of these writes reads before it writes: begun with BEGIN IMMEDIATE it waits for
    // another writer, a plain BEGIN fails.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn writes_that_read_first_wait_for_another_writer() {
        use crate::connection::test_util::behind_a_writer;
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::test_db::migrated_file(dir.path()).await;
        let alice = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let user = UserId::new("alice");
        // create_batch reads the jobs of the same recording first.
        let carol = NewJob {
            picked: vec![(0, item("peer_a", "Carol 0", "01.flac"))],
            ..queued_carols(1, &alice).remove(0)
        };
        let id = carol.id.clone();
        let created = behind_a_writer(&db, {
            let ledger = ledger.clone();
            async move { ledger.create_batch(batch_of("b1"), vec![carol]).await }
        })
        .await;
        assert_eq!(created, Ok(vec![Admitted::Created]));
        // A slot's row reads the slot's timeline entry first.
        let stored = behind_a_writer(&db, {
            let ledger = ledger.clone();
            let row = row_of(&id, 0, "01.flac", DownloadState::InProgress, 10);
            async move {
                let event = JobEvent::Slots {
                    state: JobState::Downloading,
                    rows: vec![row],
                };
                ledger.record_stored(event).await
            }
        })
        .await;
        assert_eq!(stored, Ok(()));
        // A transition reads the job first.
        let cancelled = behind_a_writer(&db, {
            let (ledger, user, id) = (ledger.clone(), user.clone(), id.clone());
            async move { ledger.transition(&user, &id, Transition::Cancel).await }
        })
        .await;
        assert!(
            matches!(
                cancelled,
                Ok(Transitioned::Applied {
                    from: JobState::Downloading,
                    to: JobState::Downloading,
                    ..
                })
            ),
            "{cancelled:?}"
        );
        // A claim reads the job waiting for the source first.
        ledger
            .create(
                job(
                    "j2",
                    "alice",
                    &alice,
                    JobState::NeedsSourceChoice,
                    Some("s1"),
                ),
                Some(search("s1", "alice")),
            )
            .await
            .unwrap();
        let claimed = behind_a_writer(&db, {
            let (ledger, user, alice) = (ledger.clone(), user.clone(), alice.clone());
            async move {
                let picked = vec![(0, item("peer_a", "Two", "02.flac"))];
                ledger
                    .claim_source_choice(
                        &user,
                        "s1",
                        &alice,
                        &DownloadQuery::new(vec![]),
                        picked,
                        None,
                    )
                    .await
            }
        })
        .await;
        assert_eq!(
            claimed.map(|c| c.job.map(|c| c.id)),
            Ok(Some("j2".to_string()))
        );
    }

    #[tokio::test]
    async fn a_new_search_with_filters_keeps_the_jobs_replace_set() {
        let (ledger, db, alice, _) = ledger().await;
        let dir = tempfile::tempdir().unwrap();
        let earlier = dir.path().join("x.flac");
        std::fs::write(&earlier, b"audio").unwrap();
        let set = ReplaceSet {
            grant_id: "g1".into(),
            files: vec![crate::core::delete_guard::test_support::previewed_file(
                "s1", &earlier,
            )],
            expires_at: 1_800_000_000,
        };
        let mut job = mcp_job(
            "j1",
            &alice,
            wanted_track("Marrow Choir", "O Holy Night", None),
        );
        if let Some(options) = job.options.as_mut() {
            options.replace = Some(set.clone());
        }
        ledger
            .create_batch(batch_of("b1"), vec![job])
            .await
            .unwrap();
        ledger.record(JobEvent::Ended {
            job: "j1".into(),
            state: JobState::Failed,
            failure: None,
        });
        // retry_job with new filters, as it searches again.
        let filters = SourceFilters {
            formats: vec!["flac".into()],
            ..SourceFilters::default()
        };
        ledger
            .transition(
                &UserId::new("alice"),
                "j1",
                Transition::Search {
                    search_id: "s2".into(),
                    filters: Some(filters.clone()),
                },
            )
            .await
            .unwrap();
        let options: String = sqlx::query_scalar("SELECT options FROM jobs WHERE id = 'j1'")
            .fetch_one(&db)
            .await
            .unwrap();
        let options: JobOptions = serde_json::from_str(&options).unwrap();
        assert_eq!(
            (&options.filters, &options.replace),
            (&filters, &Some(set.clone()))
        );
        // A restart rebuilds the job's batch with the same set.
        assert_eq!(
            DuplicateRule::for_job(BatchOrigin::Mcp, Some(&options)),
            DuplicateRule::Replace(set)
        );
        assert_eq!(
            DuplicateRule::for_job(BatchOrigin::Mcp, None),
            DuplicateRule::Skip
        );
    }

    #[test]
    fn a_lossy_only_batch_skips_what_the_library_has_from_every_origin() {
        let set = ReplaceSet {
            grant_id: "g1".into(),
            files: vec![],
            expires_at: 1,
        };
        for rule in [
            DuplicateRule::Guarded,
            DuplicateRule::Skip,
            DuplicateRule::Replace(set.clone()),
        ] {
            assert_eq!(
                rule.clone().for_delivery(Delivery::LossyOnly),
                DuplicateRule::Skip,
                "{rule:?}"
            );
            assert_eq!(rule.clone().for_delivery(Delivery::AsFound), rule);
        }
    }

    #[tokio::test]
    async fn a_new_search_sets_the_slots_aside_and_the_next_pick_reopens_them() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create_batch(
                batch_of("b1"),
                vec![mcp_job(
                    "j1",
                    &alice,
                    wanted_track("Marrow Choir", "O Holy Night", None),
                )],
            )
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "O Holy Night", "a/03.flac"))],
        });
        ledger.record(JobEvent::Enqueued {
            job: "j1".into(),
            monitor_batch_id: "m1".into(),
            batch_label: "O Holy Night".into(),
            request: "r1".into(),
            transfer_policy: None,
        });
        ledger.record(JobEvent::Ended {
            job: "j1".into(),
            state: JobState::Failed,
            failure: None,
        });
        let user = UserId::new("alice");
        let filters = SourceFilters {
            formats: vec!["flac".into()],
            ..SourceFilters::default()
        };
        ledger
            .transition(
                &user,
                "j1",
                Transition::Search {
                    search_id: "s2".into(),
                    filters: Some(filters.clone()),
                },
            )
            .await
            .unwrap();
        let (search, sent, options): (Option<String>, Option<String>, String) =
            sqlx::query_as("SELECT search_id, monitor_batch_id, options FROM jobs WHERE id = 'j1'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!((search.as_deref(), sent), (Some("s2"), None));
        assert_eq!(
            serde_json::from_str::<JobOptions>(&options)
                .unwrap()
                .filters,
            filters
        );
        // A late event of the set-aside slot leaves the job searching.
        ledger.record(JobEvent::Dismiss(vec![JobSlot {
            job: "j1".into(),
            slot: 0,
        }]));
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Searching));
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_b", "O Holy Night", "b/03.flac"))],
        });
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Queued));
        let attempts: Vec<(u32, Option<String>)> =
            sqlx::query_as("SELECT n, source FROM job_attempts WHERE job_id = 'j1' ORDER BY n")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            attempts,
            vec![(1, Some("peer_a".into())), (2, Some("peer_b".into()))]
        );
        let pick_n: u32 = sqlx::query_scalar("SELECT pick_n FROM job_tracks WHERE job_id = 'j1'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(pick_n, 2);
    }

    #[tokio::test]
    async fn a_user_holds_at_most_the_limit_of_download_places() {
        let (ledger, _, alice, _) = ledger().await;
        let jobs = queued_carols(3, &alice);
        let ids: Vec<String> = jobs.iter().map(|j| j.id.clone()).collect();
        ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        assert!(ledger.claim_download(&ids[0], 2).await.unwrap());
        assert!(
            ledger.claim_download(&ids[0], 2).await.unwrap(),
            "a held place is held"
        );
        assert!(ledger.claim_download(&ids[1], 2).await.unwrap());
        assert!(!ledger.claim_download(&ids[2], 2).await.unwrap());
        ledger.record(JobEvent::Ended {
            job: ids[0].clone(),
            state: JobState::Failed,
            failure: None,
        });
        assert!(
            ledger.claim_download(&ids[2], 2).await.unwrap(),
            "a place frees when its job moves on"
        );
    }

    #[tokio::test]
    async fn places_move_on_only_when_a_held_place_is_given_up() {
        let (ledger, _, alice, _) = ledger().await;
        let jobs = queued_carols(2, &alice);
        let ids: Vec<String> = jobs.iter().map(|j| j.id.clone()).collect();
        ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        let mut places = ledger.places();
        places.borrow_and_update();
        assert!(ledger.claim_download(&ids[0], 2).await.unwrap());
        ledger.record(JobEvent::Ended {
            job: ids[1].clone(),
            state: JobState::Failed,
            failure: None,
        });
        ledger.settled().await;
        assert!(
            !places.has_changed().unwrap(),
            "neither a claim nor a job ending without a place gives one up"
        );
        ledger.record(JobEvent::Ended {
            job: ids[0].clone(),
            state: JobState::Failed,
            failure: None,
        });
        ledger.settled().await;
        assert!(places.has_changed().unwrap());
    }

    #[tokio::test]
    async fn a_job_that_failed_holding_a_place_queues_again_without_it() {
        let (ledger, db, alice, _) = ledger().await;
        let jobs = queued_carols(3, &alice);
        let ids: Vec<String> = jobs.iter().map(|j| j.id.clone()).collect();
        ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        assert!(ledger.claim_download(&ids[0], 2).await.unwrap());
        ledger.record(JobEvent::Ended {
            job: ids[0].clone(),
            state: JobState::Failed,
            failure: None,
        });
        let user = UserId::new("alice");
        ledger
            .transition(
                &user,
                &ids[0],
                Transition::Search {
                    search_id: "s2".into(),
                    filters: None,
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            ledger
                .transition(
                    &user,
                    &ids[0],
                    Transition::Pick {
                        items: vec![(0, item("peer_b", "Carol 0", "b/01.flac"))],
                        search_id: "s2".into(),
                    }
                )
                .await
                .unwrap(),
            Transitioned::Applied {
                from: JobState::Searching,
                to: JobState::Queued,
                ..
            }
        ));
        assert!(ledger.claim_download(&ids[1], 2).await.unwrap());
        assert!(ledger.claim_download(&ids[2], 2).await.unwrap());
        assert!(
            !ledger.claim_download(&ids[0], 2).await.unwrap(),
            "the limit is reached and the job holds no stale place"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT gate_held FROM jobs WHERE id = ?")
                .bind(&ids[0])
                .fetch_one(&db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn a_cancel_ends_a_job_without_transfers_and_marks_one_that_holds_a_place() {
        let (ledger, db, alice, _) = ledger().await;
        let jobs = queued_carols(2, &alice);
        let (idle, placed) = (jobs[0].id.clone(), jobs[1].id.clone());
        ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        let user = UserId::new("alice");
        let marks = TransferRegistry::global();
        assert!(matches!(
            ledger
                .transition(&user, &idle, Transition::Cancel)
                .await
                .unwrap(),
            Transitioned::Applied {
                from: JobState::Queued,
                to: JobState::Cancelled,
                ..
            }
        ));
        assert!(!marks.job_cancelled(&idle));
        assert!(ledger.claim_download(&placed, 6).await.unwrap());
        assert!(matches!(
            ledger
                .transition(&user, &placed, Transition::Cancel)
                .await
                .unwrap(),
            Transitioned::Applied {
                from: JobState::Queued,
                to: JobState::Queued,
                ..
            }
        ));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT cancel_requested FROM jobs WHERE id = ?")
                .bind(&placed)
                .fetch_one(&db)
                .await
                .unwrap(),
            1
        );
        assert!(marks.job_cancelled(&placed));
        // Its enqueue then failed: the user still cancelled it.
        let failed_enqueue = crate::server_fns::download::enqueue::nothing_enqueued();
        assert!(matches!(
            ledger
                .transition(
                    &user,
                    &placed,
                    Transition::Fail {
                        failure: failed_enqueue,
                        search_id: None,
                        change: None,
                    }
                )
                .await
                .unwrap(),
            Transitioned::Applied {
                from: JobState::Queued,
                to: JobState::Cancelled,
                ..
            }
        ));
        assert!(!marks.job_cancelled(&placed), "an ended job keeps no mark");
    }

    #[tokio::test]
    async fn a_batch_given_no_name_is_named_after_the_jobs_it_takes() {
        let (ledger, db, alice, _) = ledger().await;
        let night = || wanted_track("Marrow Choir", "O Holy Night", None);
        ledger
            .create_batch(batch_of("b1"), vec![mcp_job("j1", &alice, night())])
            .await
            .unwrap();
        let unnamed = NewJobBatch {
            label: None,
            ..batch_of("b2")
        };
        let jobs = vec![
            mcp_job("j2", &alice, night()),
            mcp_job(
                "j3",
                &alice,
                wanted_track("Marrow Choir", "Silent Night", None),
            ),
            mcp_job(
                "j4",
                &alice,
                wanted_track("Marrow Choir", "Coventry Carol", None),
            ),
        ];
        let admitted = ledger.create_batch(unnamed, jobs).await.unwrap();
        assert!(matches!(admitted[0], Admitted::AlreadyRunning { .. }));
        let label: Option<String> = sqlx::query_scalar("SELECT label FROM batches WHERE id = 'b2'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(
            label.as_deref(),
            Some("Marrow Choir - Silent Night and 1 more")
        );
    }

    #[tokio::test]
    async fn the_runner_cannot_bring_back_a_job_cancelled_while_it_searched() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create_batch(
                batch_of("b1"),
                vec![mcp_job(
                    "j1",
                    &alice,
                    wanted_track("Marrow Choir", "O Holy Night", None),
                )],
            )
            .await
            .unwrap();
        let user = UserId::new("alice");
        ledger
            .transition(&user, "j1", Transition::Cancel)
            .await
            .unwrap();
        for change in [
            Transition::Pick {
                items: vec![(0, item("peer_a", "O Holy Night", "a/03.flac"))],
                search_id: "search-j1".into(),
            },
            Transition::AwaitChoice {
                search_id: "search-j1".into(),
            },
            // Soulful's own text for an empty search (core/sources.rs).
            Transition::Fail {
                failure: Failure::new(
                    FailureCode::SearchNoResults,
                    Stage::SourceSearch,
                    RetryAdvice::OtherQuery,
                    "No results found",
                ),
                search_id: Some("search-j1".into()),
                change: None,
            },
        ] {
            assert_eq!(
                ledger.transition(&user, "j1", change).await.unwrap(),
                Transitioned::Refused {
                    state: JobState::Cancelled
                }
            );
        }
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Cancelled));
    }

    #[tokio::test]
    async fn every_job_change_moves_the_change_number_on() {
        let (ledger, _, alice, _) = ledger().await;
        let mut changes = ledger.changes();
        let before = *changes.borrow_and_update();
        ledger
            .create_batch(
                batch_of("b1"),
                vec![mcp_job(
                    "j1",
                    &alice,
                    wanted_track("Marrow Choir", "O Holy Night", None),
                )],
            )
            .await
            .unwrap();
        changes.changed().await.unwrap();
        let created = *changes.borrow_and_update();
        assert!(created > before);
        let applied = ledger
            .transition(
                &UserId::new("alice"),
                "j1",
                Transition::AwaitChoice {
                    search_id: "search-j1".into(),
                },
            )
            .await
            .unwrap();
        let Transitioned::Applied { seq, .. } = applied else {
            panic!("{applied:?}")
        };
        assert!(seq > created);
        assert_eq!(*changes.borrow(), seq);
    }

    #[tokio::test]
    async fn a_failed_search_is_the_jobs_and_a_failed_send_is_its_slots() {
        let (ledger, db, alice, _) = ledger().await;
        let jobs = vec![
            mcp_job(
                "searched",
                &alice,
                wanted_track("Marrow Choir", "Carol 0", None),
            ),
            NewJob {
                state: JobState::Queued,
                picked: vec![(0, item("peer_a", "Carol 1", "a/01.flac"))],
                ..mcp_job(
                    "sent",
                    &alice,
                    wanted_track("Marrow Choir", "Carol 1", None),
                )
            },
        ];
        ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        let user = UserId::new("alice");
        let none_found = Failure::new(
            FailureCode::SearchNoResults,
            Stage::SourceSearch,
            RetryAdvice::OtherQuery,
            "No results found",
        );
        let unsent = crate::server_fns::download::enqueue::nothing_enqueued();
        for (job, failure) in [("searched", &none_found), ("sent", &unsent)] {
            let failure = failure.clone();
            assert!(matches!(
                ledger
                    .transition(
                        &user,
                        job,
                        Transition::Fail {
                            failure,
                            search_id: None,
                            change: None,
                        },
                    )
                    .await
                    .unwrap(),
                Transitioned::Applied {
                    to: JobState::Failed,
                    ..
                }
            ));
        }
        let failure: Option<String> =
            sqlx::query_scalar("SELECT failure FROM jobs WHERE id = 'searched'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<Failure>(&failure.unwrap()).unwrap(),
            none_found
        );
        let (state, row): (String, String) =
            sqlx::query_as("SELECT state, last_row FROM job_tracks WHERE job_id = 'sent'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(state, "failed");
        assert_eq!(
            serde_json::from_str::<DownloadProgress>(&row).unwrap(),
            DownloadProgress::failed(
                "a/01.flac".into(),
                "peer_a".into(),
                "a/01.flac".into(),
                unsent
            )
        );
        let failure: Option<String> =
            sqlx::query_scalar("SELECT failure FROM jobs WHERE id = 'sent'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(failure, None);
    }

    #[tokio::test]
    async fn a_failed_job_queued_again_takes_its_next_attempt_and_a_new_send() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create_batch(
                batch_of("b1"),
                vec![NewJob {
                    state: JobState::Queued,
                    picked: vec![(0, item("peer_a", "O Holy Night", "a/03.flac"))],
                    ..mcp_job(
                        "j1",
                        &alice,
                        wanted_track("Marrow Choir", "O Holy Night", None),
                    )
                }],
            )
            .await
            .unwrap();
        ledger.record(JobEvent::Enqueued {
            job: "j1".into(),
            monitor_batch_id: "m1".into(),
            batch_label: "O Holy Night".into(),
            request: "r1".into(),
            transfer_policy: None,
        });
        ledger.record(JobEvent::Ended {
            job: "j1".into(),
            state: JobState::Failed,
            failure: None,
        });
        let applied = ledger
            .transition(
                &UserId::new("alice"),
                "j1",
                Transition::Queue {
                    items: vec![(0, item("peer_b", "O Holy Night", "b/03.flac"))],
                    search_id: Some("s2".into()),
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            applied,
            Transitioned::Applied {
                from: JobState::Failed,
                to: JobState::Queued,
                ..
            }
        ));
        let job: (String, Option<String>, Option<String>) =
            sqlx::query_as("SELECT state, search_id, request FROM jobs WHERE id = 'j1'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(job, ("queued".into(), Some("s2".into()), None));
        let slots = store::unfinished(&db).await.unwrap().jobs.remove(0).slots;
        assert_eq!(
            slots
                .iter()
                .map(|s| (s.state, s.attempts.len()))
                .collect::<Vec<_>>(),
            vec![(JobState::Queued, 2)]
        );
    }

    #[tokio::test]
    async fn a_rejected_result_fails_every_slot_and_excludes_its_source() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create_batch(
                batch_of("b1"),
                vec![NewJob {
                    state: JobState::Queued,
                    picked: vec![(0, item("peer_a", "O Holy Night", "a/03.flac"))],
                    ..mcp_job(
                        "j1",
                        &alice,
                        wanted_track("Marrow Choir", "O Holy Night", None),
                    )
                }],
            )
            .await
            .unwrap();
        ledger.record(JobEvent::Slots {
            state: JobState::Done,
            rows: vec![row_of("j1", 0, "a/03.flac", DownloadState::Imported, 100)],
        });
        let rejected = Failure::new(
            FailureCode::ResultRejected,
            Stage::Import,
            RetryAdvice::OtherSource,
            "Rejected by the user",
        );
        assert!(matches!(
            ledger
                .transition(
                    &UserId::new("alice"),
                    "j1",
                    Transition::Reject {
                        source: "peer_a".into(),
                        failure: rejected.clone(),
                    },
                )
                .await
                .unwrap(),
            Transitioned::Applied {
                from: JobState::Done,
                to: JobState::Failed,
                ..
            }
        ));
        let excluded: String =
            sqlx::query_scalar("SELECT excluded_sources FROM jobs WHERE id = 'j1'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<String>>(&excluded).unwrap(),
            vec!["peer_a".to_string()]
        );
        let (state, row): (String, String) =
            sqlx::query_as("SELECT state, last_row FROM job_tracks WHERE job_id = 'j1'")
                .fetch_one(&db)
                .await
                .unwrap();
        let row: DownloadProgress = serde_json::from_str(&row).unwrap();
        assert_eq!((state.as_str(), row.failure), ("failed", Some(rejected)));
    }

    #[tokio::test]
    async fn a_reindex_sends_the_slots_lost_at_the_index_back_to_wait_from_now() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create_batch(
                batch_of("b1"),
                vec![NewJob {
                    state: JobState::Queued,
                    picked: vec![(0, item("peer_a", "O Holy Night", "a/03.flac"))],
                    ..mcp_job(
                        "j1",
                        &alice,
                        wanted_track("Marrow Choir", "O Holy Night", None),
                    )
                }],
            )
            .await
            .unwrap();
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let imported = row_of("j1", 0, "a/03.flac", DownloadState::Imported, 100);
        let wait = IndexWait {
            import: "/downloads/a/03.flac".into(),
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
            since: 10,
            baseline: Some(ScanBaseline {
                last_scan: chrono::DateTime::from_timestamp(20, 0).unwrap(),
                started: chrono::DateTime::from_timestamp(15, 0).unwrap(),
            }),
            checked: chrono::DateTime::from_timestamp(30, 0),
        };
        ledger.record(JobEvent::ImportDone(Box::new(ImportDone {
            import: StoredImport {
                stamps: None,
                sources: vec!["/downloads/a/03.flac".into()],
                files: vec!["/downloads/a/03.flac".into()],
                target: "/music".into(),
                album: false,
                cleanup_root: None,
                choices: None,
                choice: DriverChoice::Auto,
                duplicates: DuplicateRule::Guarded,
                last_run: None,
                automatic_runs: Default::default(),
                rows: vec![(slot.clone(), imported.clone())],
            },
            rows: vec![imported.clone()],
            next: JobState::Indexing,
            index: Some(wait.clone()),
            results: vec![(
                slot.clone(),
                SlotResult::Imported {
                    applied: wait.items.clone(),
                    untagged: false,
                    listed: None,
                    replaced: vec![],
                    not_replaced: vec![],
                    slots: None,
                },
            )],
        })));
        // As the index runner ends a wait that failed: the row keeps its state, its index fails.
        let lost = DownloadProgress {
            index: Some(IndexState::Failed(
                crate::core::index::not_found_after_scan(),
            )),
            ..imported.clone()
        };
        ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![lost],
        });
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        assert!(matches!(
            ledger
                .transition(&UserId::new("alice"), "j1", Transition::Reindex { now: 77 })
                .await
                .unwrap(),
            Transitioned::Applied {
                from: JobState::Failed,
                to: JobState::Indexing,
                ..
            }
        ));
        let waiting = store::indexing_slots(&db).await.unwrap().slots;
        assert_eq!(
            waiting
                .iter()
                .map(|s| (&s.slot, &s.wait))
                .collect::<Vec<_>>(),
            vec![(
                &slot,
                &IndexWait {
                    since: 77,
                    baseline: None,
                    checked: None,
                    ..wait
                }
            )]
        );
    }

    /// Job `id` of `user`: slot 0 missed by the library, slot 1 still downloading, slot 2 listed.
    async fn partly_missed(ledger: &Ledger, id: &str, user: &str, folder: &str) {
        let items = ["a/01.flac", "a/02.flac", "a/03.flac"];
        let picked = (0..).zip(items.map(|it| item("peer_a", "Carol", it)));
        ledger
            .create(
                NewJob {
                    picked: picked.collect(),
                    ..job(id, user, folder, JobState::Queued, None)
                },
                None,
            )
            .await
            .unwrap();
        for slot in [0, 2] {
            let row = row_of(id, slot, items[slot as usize], DownloadState::Imported, 100);
            let wait = IndexWait {
                import: format!("/downloads/{}", items[slot as usize]),
                library: "/music".into(),
                items: vec![],
                since: 10,
                baseline: None,
                checked: chrono::DateTime::from_timestamp(30, 0),
            };
            ledger.record(JobEvent::ImportDone(Box::new(ImportDone {
                import: StoredImport {
                    stamps: None,
                    sources: vec![wait.import.clone().into()],
                    files: vec![wait.import.clone().into()],
                    target: "/music".into(),
                    album: false,
                    cleanup_root: None,
                    choices: None,
                    choice: DriverChoice::Auto,
                    duplicates: DuplicateRule::Guarded,
                    last_run: None,
                    automatic_runs: Default::default(),
                    rows: vec![(row.job.clone().unwrap(), row.clone())],
                },
                results: vec![(
                    row.job.clone().unwrap(),
                    SlotResult::Imported {
                        applied: vec![],
                        untagged: false,
                        listed: None,
                        replaced: vec![],
                        not_replaced: vec![],
                        slots: None,
                    },
                )],
                rows: vec![row.clone()],
                next: JobState::Indexing,
                index: Some(wait),
            })));
            let (state, index) = match slot {
                0 => (
                    JobState::Failed,
                    IndexState::Failed(crate::core::index::not_found_after_scan()),
                ),
                _ => (JobState::Done, IndexState::Listed),
            };
            let row = DownloadProgress {
                library_check: (slot == 0).then_some(LibraryCheck::Missed { at: Some(20) }),
                index: Some(index),
                ..row
            };
            ledger.record(JobEvent::Slots {
                state,
                rows: vec![row],
            });
        }
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of(id, 1, items[1], DownloadState::InProgress, 40)],
        });
        ledger.settled().await;
    }

    fn look(job: &str, item: &str) -> LibraryLook {
        LibraryLook {
            job_id: job.into(),
            item: item.into(),
        }
    }

    #[tokio::test]
    async fn looking_again_moves_only_the_missed_songs_of_their_owner_and_only_once() {
        let (ledger, db, alice, bob) = ledger().await;
        partly_missed(&ledger, "j1", "alice", &alice).await;
        partly_missed(&ledger, "j2", "bob", &bob).await;
        let user = UserId::new("alice");
        let looks = vec![
            look("j1", "a/01.flac"),
            look("j1", "a/02.flac"),
            look("j1", "a/03.flac"),
            look("j1", "picked before.flac"),
            look("j2", "a/01.flac"),
            look("no such job", "a/01.flac"),
        ];
        let count = "SELECT (SELECT COUNT(*) FROM jobs) || ' ' || (SELECT COUNT(*) FROM searches) \
                     || ' ' || (SELECT COUNT(*) FROM job_attempts)";
        let before: String = sqlx::query_scalar(count).fetch_one(&db).await.unwrap();

        let looked = ledger.look_again(&user, looks.clone(), 77).await.unwrap();
        let said = |rows: &[DownloadProgress]| {
            (rows.iter())
                .map(|row| (row.item.clone(), row.library_check, row.is_missed()))
                .collect::<Vec<_>>()
        };
        let again = Some(LibraryCheck::Again { last: Some(20) });
        assert_eq!(said(&looked.moved), [("a/01.flac".into(), again, true)]);
        let rows = [
            ("a/01.flac".to_string(), again, true),
            ("a/02.flac".into(), None, false),
            ("a/03.flac".into(), None, false),
        ];
        assert_eq!(said(&looked.answer.rows), rows);
        let gone = ["picked before.flac", "a/01.flac", "a/01.flac"];
        assert_eq!(looked.answer.gone, gone);
        assert_eq!(
            store::job_state(&db, "j1").await,
            Some(JobState::Downloading)
        );

        // Pressed again, here or on another device, while it is looked for.
        let changes = *ledger.changes().borrow();
        let looked = ledger.look_again(&user, looks, 78).await.unwrap();
        assert!(looked.moved.is_empty());
        assert_eq!(said(&looked.answer.rows), rows);
        assert_eq!(*ledger.changes().borrow(), changes);

        let waiting = store::indexing_slots(&db).await.unwrap().slots;
        let waits: Vec<_> = (waiting.iter())
            .map(|s| {
                (
                    s.slot.job.as_str(),
                    s.slot.slot,
                    s.wait.since,
                    s.wait.checked,
                )
            })
            .collect();
        assert_eq!(waits, [("j1", 0, 77, None)]);
        // A list read anew says it too, and the song that still downloads is as it was.
        let open = store::open_rows(&db, &user).await.unwrap();
        assert_eq!(said(&open), [rows[0].clone(), rows[1].clone()]);
        assert_eq!(open[1].transferred, 40);
        let after: String = sqlx::query_scalar(count).fetch_one(&db).await.unwrap();
        assert_eq!(after, before);
    }

    #[tokio::test]
    async fn a_song_missed_before_an_upgrade_is_looked_for_again() {
        let (ledger, db, alice, _) = ledger().await;
        partly_missed(&ledger, "j1", "alice", &alice).await;
        let user = UserId::new("alice");
        let set = |change: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query(&format!(
                    "UPDATE job_tracks SET {change} WHERE job_id = 'j1' AND slot = 0"
                ))
                .execute(&db)
                .await
                .unwrap();
            }
        };
        let looks = || vec![look("j1", "a/01.flac")];
        // A row as every version before this one stored it.
        set("last_row = json_remove(last_row, '$.library_check')").await;
        let looked = ledger.look_again(&user, looks(), 77).await.unwrap();
        let again = Some(LibraryCheck::Again { last: None });
        assert_eq!(looked.moved[0].library_check, again);

        // The runner tells one wait from the next by its time, so no two have the same.
        set("state = 'failed'").await;
        ledger.look_again(&user, looks(), 77).await.unwrap();
        let waiting = store::indexing_slots(&db).await.unwrap().slots;
        assert_eq!(waiting[0].wait.since, 78);

        // What cannot be waited for again is said to be gone, and nothing is stuck.
        for lost in [
            "result = NULL",
            "index_wait = '{'",
            "index_wait = NULL",
            "last_row = '{'",
        ] {
            set("state = 'failed'").await;
            set(lost).await;
            let looked = ledger.look_again(&user, looks(), 90).await.unwrap();
            assert!(looked.moved.is_empty(), "{lost}");
            assert_eq!(looked.answer.gone, ["a/01.flac"], "{lost}");
        }
    }

    #[tokio::test]
    async fn a_reindex_of_a_job_that_did_not_fail_at_the_index_changes_nothing() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create_batch(
                batch_of("b1"),
                vec![NewJob {
                    state: JobState::Queued,
                    picked: vec![(0, item("peer_a", "O Holy Night", "a/03.flac"))],
                    ..mcp_job(
                        "j1",
                        &alice,
                        wanted_track("Marrow Choir", "O Holy Night", None),
                    )
                }],
            )
            .await
            .unwrap();
        // Its transfer failed, with a failure at the index stage on the row itself: only a wait
        // for Navidrome that failed is waited for again.
        let failed = row_of("j1", 0, "a/03.flac", DownloadState::Queued, 0)
            .failed_with(crate::core::index::not_found_after_scan());
        ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![failed],
        });
        ledger.settled().await;
        let before = *ledger.changes().borrow();
        assert_eq!(
            ledger
                .transition(&UserId::new("alice"), "j1", Transition::Reindex { now: 77 })
                .await
                .unwrap(),
            Transitioned::Refused {
                state: JobState::Failed
            }
        );
        assert_eq!(*ledger.changes().borrow(), before);
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
    }

    #[tokio::test]
    async fn a_queued_job_that_may_have_sent_its_files_is_marked_not_ended() {
        let (ledger, db, alice, _) = ledger().await;
        let jobs = queued_carols(1, &alice);
        let sent = jobs[0].id.clone();
        ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        // Its files were recorded as sent; a restart left it queued without its place.
        ledger.record(JobEvent::Enqueued {
            job: sent.clone(),
            monitor_batch_id: "m1".into(),
            batch_label: "Christmas".into(),
            request: "r1".into(),
            transfer_policy: None,
        });
        // A web UI job's pipeline sends without a place and records its send itself.
        let ui = uuid::Uuid::new_v4().to_string();
        ledger
            .create(job(&ui, "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        let user = UserId::new("alice");
        for job in [&sent, &ui] {
            assert!(matches!(
                ledger
                    .transition(&user, job, Transition::Cancel)
                    .await
                    .unwrap(),
                Transitioned::Applied {
                    from: JobState::Queued,
                    to: JobState::Queued,
                    ..
                }
            ));
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT cancel_requested FROM jobs WHERE id = ?")
                    .bind(job)
                    .fetch_one(&db)
                    .await
                    .unwrap(),
                1
            );
            assert!(TransferRegistry::global().job_cancelled(job));
        }
    }

    #[tokio::test]
    async fn filters_for_a_job_without_options_are_refused_not_dropped() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(
                job("j1", "alice", &alice, JobState::Searching, Some("s1")),
                None,
            )
            .await
            .unwrap();
        let user = UserId::new("alice");
        ledger
            .transition(
                &user,
                "j1",
                Transition::AwaitChoice {
                    search_id: "s1".into(),
                },
            )
            .await
            .unwrap();
        let filters = SourceFilters {
            lossless_only: true,
            ..SourceFilters::default()
        };
        let refused = ledger
            .transition(
                &user,
                "j1",
                Transition::Search {
                    search_id: "s2".into(),
                    filters: Some(filters),
                },
            )
            .await;
        assert_eq!(refused, Ok(Transitioned::NoOptions));
        assert_eq!(
            store::job_state(&db, "j1").await,
            Some(JobState::NeedsSourceChoice)
        );
    }

    #[tokio::test]
    async fn a_failed_over_slot_keeps_each_attempts_row_and_failure() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "a/01.flac"))],
        });
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of("j1", 0, "a/01.flac", DownloadState::InProgress, 10)],
        });
        // slskd's text for a peer's daily failure limit (slskd Application.cs:808).
        let limit = Failure::new(
            FailureCode::TransferRejectedFailureLimit,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "Transfer rejected: Too many failed transfers today",
        );
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of(
                "j1",
                0,
                "a/01.flac",
                DownloadState::Failed(String::new()),
                10,
            )
            .with_failure(limit.clone())],
        });
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        ledger.record(JobEvent::Attempt {
            slot: slot.clone(),
            candidate: Some(Box::new(item("peer_b", "One", "b/01.flac"))),
            request: None,
        });
        // A late row of the abandoned transfer ends nothing of the new attempt.
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of("j1", 0, "a/01.flac", DownloadState::Cancelled, 10)],
        });
        ledger.settled().await;
        let [(0, attempts)] = &store::attempts_of(&db, "j1").await.unwrap()[..] else {
            panic!("one slot")
        };
        assert_eq!(
            attempts
                .iter()
                .map(|a| (a.n, a.source.clone(), a.failure.clone()))
                .collect::<Vec<_>>(),
            vec![
                (1, Some("peer_a".into()), Some(limit)),
                (2, Some("peer_b".into()), None)
            ]
        );
        assert!(
            attempts[0].started_at.is_some()
                && attempts[0].ended_at.is_some()
                && attempts[1].ended_at.is_none()
        );
        assert_eq!(
            attempts[0].last_row.as_ref().map(|r| r.transferred),
            Some(10)
        );
        assert_eq!(attempts[1].last_row, None);
        let since = chrono::Utc::now().timestamp() - 60;
        assert_eq!(
            store::recent_failures(&db, since).await.unwrap(),
            HashMap::from([("peer_a".to_string(), 1)])
        );
    }

    #[tokio::test]
    async fn a_refused_alternate_is_one_finished_attempt_and_only_a_peers_failure_counts() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "a/01.flac"))],
        });
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let stuck = Failure::new(
            FailureCode::TransferStuckInRemoteQueue,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            // The monitor's own text (stuck_in_remote_queue).
            "Waited 15 minutes in the source's queue",
        );
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of(
                "j1",
                0,
                "a/01.flac",
                DownloadState::Failed(String::new()),
                0,
            )
            .with_failure(stuck.clone())],
        });
        // Sent, then refused by the backend: its stored attempt ends.
        ledger.record(JobEvent::Attempt {
            slot: slot.clone(),
            candidate: Some(Box::new(item("peer_b", "One", "b/01.flac"))),
            request: Some("r2".into()),
        });
        let offline = Failure::new(
            FailureCode::PeerOffline,
            Stage::Enqueue,
            RetryAdvice::OtherSource,
            "peer offline",
        );
        ledger.record(JobEvent::Refused {
            slot: slot.clone(),
            candidate: Box::new(item("peer_b", "One", "b/01.flac")),
            failure: offline.clone(),
        });
        // Never sent: another batch of the user holds it.
        let held = crate::server_fns::download::enqueue::another_folder(RetryAdvice::OtherSource);
        ledger.record(JobEvent::Refused {
            slot: slot.clone(),
            candidate: Box::new(item("peer_c", "One", "c/01.flac")),
            failure: held.clone(),
        });
        ledger.record(JobEvent::Attempt {
            slot: slot.clone(),
            candidate: Some(Box::new(item("peer_d", "One", "d/01.flac"))),
            request: Some("r4".into()),
        });
        ledger.settled().await;
        let [(0, attempts)] = &store::attempts_of(&db, "j1").await.unwrap()[..] else {
            panic!("one slot")
        };
        assert_eq!(
            attempts
                .iter()
                .map(|a| (
                    a.n,
                    a.source.clone(),
                    a.failure.clone(),
                    a.ended_at.is_some()
                ))
                .collect::<Vec<_>>(),
            vec![
                (1, Some("peer_a".into()), Some(stuck), true),
                (2, Some("peer_b".into()), Some(offline.clone()), true),
                (3, Some("peer_c".into()), Some(held), true),
                (4, Some("peer_d".into()), None, false),
            ]
        );
        // Reconcile still finds the newest attempt and the request it went in.
        let unfinished = store::unfinished(&db).await.unwrap().jobs;
        assert_eq!(unfinished[0].slots[0].attempts.len(), 4);
        assert_eq!(unfinished[0].slots[0].sent_in.as_deref(), Some("r4"));
        // A slow peer, a refused enqueue and a held file are not the peer failing a transfer.
        let since = chrono::Utc::now().timestamp() - 60;
        assert_eq!(
            store::recent_failures(&db, since).await.unwrap(),
            HashMap::new()
        );
        let timeline = store::timeline_of(&db, "j1").await.unwrap();
        assert_eq!(
            timeline
                .iter()
                .map(|e| e.event.as_str())
                .collect::<Vec<_>>(),
            vec![
                "requested",
                "picked",
                "downloading",
                "trying",
                "refused",
                "refused",
                "trying"
            ]
        );
        assert_eq!(
            timeline.iter().map(|e| e.seq).collect::<Vec<_>>(),
            (1..=7).collect::<Vec<u32>>()
        );
        let refused = &timeline[4];
        assert_eq!(refused.stage, Stage::Enqueue);
        assert_eq!(
            serde_json::Value::Object(refused.facts.clone()),
            serde_json::json!({
                "slot": 0,
                "source": "peer_b",
                "item": "b/01.flac",
                "code": "peer_offline",
                "message": "peer offline",
            })
        );
    }

    #[tokio::test]
    async fn an_adopted_transfers_attempt_follows_its_rows_to_its_end() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "a/01.flac"))],
        });
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        // A restart found the slot's transfer from peer_b, not the one it picked.
        ledger.record(JobEvent::Attempt {
            slot: slot.clone(),
            candidate: None,
            request: None,
        });
        let from_b = || DownloadProgress {
            source: "peer_b".into(),
            ..row_of("j1", 0, "b/01.flac", DownloadState::InProgress, 10)
        };
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![from_b()],
        });
        // Soulseek.NET's text for a peer that is not logged in (src/SoulseekClient.cs:3790).
        let offline = Failure::new(
            FailureCode::PeerOffline,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "User peer_b appears to be offline",
        );
        let ended = from_b().failed_with(offline.clone());
        ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![ended.clone()],
        });
        ledger.settled().await;
        let attempts = store::attempts_of(&db, "j1").await.unwrap();
        let adopted = &attempts[0].1[1];
        assert_eq!(
            (
                adopted.source.as_deref(),
                adopted.failure.as_ref(),
                adopted.last_row.as_ref().map(|r| &r.item)
            ),
            (Some("peer_b"), Some(&offline), Some(&ended.item))
        );
        assert!(adopted.started_at.is_some() && adopted.ended_at.is_some());
    }

    #[tokio::test]
    async fn a_write_rolled_back_leaves_the_live_rows_as_they_were() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "a/01.flac"))],
        });
        let downloading = row_of("j1", 0, "a/01.flac", DownloadState::InProgress, 10);
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![downloading.clone()],
        });
        ledger.settled().await;
        // The database refuses the timeline entry the next move writes, after the slot's row.
        sqlx::query(
            "CREATE TRIGGER no_entry BEFORE INSERT ON job_events \
             BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END",
        )
        .execute(&db)
        .await
        .unwrap();
        ledger.record(JobEvent::Slots {
            state: JobState::Importing,
            rows: vec![row_of(
                "j1",
                0,
                "a/01.flac",
                DownloadState::ImportQueued(1),
                10,
            )],
        });
        ledger.settled().await;
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        assert_eq!(ledger.live_row(&slot), Some(downloading));
        assert_eq!(
            store::job_state(&db, "j1").await,
            Some(JobState::Downloading)
        );
    }

    #[tokio::test]
    async fn live_rows_follow_every_tick_and_a_finished_slot_stays_finished() {
        let (ledger, db, alice, _) = ledger().await;
        ledger
            .create(job("j1", "alice", &alice, JobState::Queued, None), None)
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(0, item("peer_a", "One", "a/01.flac"))],
        });
        for transferred in [10, 20] {
            ledger.record(JobEvent::Slots {
                state: JobState::Downloading,
                rows: vec![row_of(
                    "j1",
                    0,
                    "a/01.flac",
                    DownloadState::InProgress,
                    transferred,
                )],
            });
        }
        ledger.settled().await;
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        assert_eq!(ledger.live_row(&slot).map(|r| r.transferred), Some(20));
        ledger.record(JobEvent::Slots {
            state: JobState::Cancelled,
            rows: vec![row_of("j1", 0, "a/01.flac", DownloadState::Cancelled, 20)],
        });
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![row_of("j1", 0, "a/01.flac", DownloadState::InProgress, 30)],
        });
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Cancelled));
        assert_eq!(ledger.live_row(&slot), None);
        let timeline = store::timeline_of(&db, "j1").await.unwrap();
        assert_eq!(
            timeline
                .iter()
                .map(|e| e.event.as_str())
                .collect::<Vec<_>>(),
            vec!["requested", "picked", "downloading", "cancelled"]
        );
        assert_eq!(
            timeline[1].facts.get("source"),
            Some(&serde_json::json!("peer_a"))
        );
        assert_eq!(
            timeline.iter().map(|e| e.stage).collect::<Vec<_>>(),
            vec![Stage::Input, Stage::Input, Stage::Transfer, Stage::Input]
        );
    }

    #[tokio::test]
    async fn each_applied_transition_is_on_the_timeline_once() {
        let (ledger, db, alice, _) = ledger().await;
        // An MCP job, which a cancel before its runner sent anything ends at once.
        let wanted = wanted_track("Marrow Choir", "One", None);
        ledger
            .create_batch(batch_of("b1"), vec![mcp_job("j1", &alice, wanted)])
            .await
            .unwrap();
        let alice_id = UserId::new("alice");
        let picked = vec![(0, item("peer_a", "One", "a/01.flac"))];
        ledger
            .transition(
                &alice_id,
                "j1",
                Transition::Pick {
                    items: picked,
                    search_id: "search-j1".into(),
                },
            )
            .await
            .unwrap();
        ledger
            .transition(&alice_id, "j1", Transition::Cancel)
            .await
            .unwrap();
        // Refused: a cancelled job cannot be cancelled again.
        ledger
            .transition(&alice_id, "j1", Transition::Cancel)
            .await
            .unwrap();
        let timeline = store::timeline_of(&db, "j1").await.unwrap();
        assert_eq!(
            timeline
                .iter()
                .map(|e| (e.event.as_str(), e.facts.get("source").cloned()))
                .collect::<Vec<_>>(),
            vec![
                ("requested", None),
                ("picked", Some(serde_json::json!("peer_a"))),
                ("cancelled", None),
            ]
        );
    }

    #[tokio::test]
    async fn a_ledger_started_again_counts_on_from_its_last_change() {
        let (ledger, db, alice, _) = ledger().await;
        let night = wanted_track("Marrow Choir", "O Holy Night", None);
        ledger
            .create_batch(batch_of("b1"), vec![mcp_job("j1", &alice, night)])
            .await
            .unwrap();
        let last = *ledger.changes().borrow();
        assert!(last > 0);
        // Soulful restarted: a new writer on the same database.
        let again = Ledger::start(db.clone());
        let mut changes = again.changes();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            changes.wait_for(|seq| *seq == last),
        )
        .await
        .expect("it reads the last change number")
        .unwrap();
        let applied = again
            .transition(
                &UserId::new("alice"),
                "j1",
                Transition::AwaitChoice {
                    search_id: "search-j1".into(),
                },
            )
            .await
            .unwrap();
        assert!(matches!(applied, Transitioned::Applied { seq, .. } if seq > last));
    }

    #[tokio::test]
    async fn each_change_names_what_it_did_on_the_timeline() {
        let (ledger, db, alice, _) = ledger().await;
        let events = |job: &'static str| {
            let db = db.clone();
            async move {
                (store::timeline_of(&db, job).await.unwrap().into_iter())
                    .map(|e| {
                        let fact = |name: &str| {
                            e.facts.get(name).and_then(|v| v.as_str()).map(String::from)
                        };
                        (e.event, fact("source"), fact("code"))
                    })
                    .collect::<Vec<_>>()
            }
        };
        let entry = |event: &str, source: Option<&str>, code: Option<&str>| {
            (
                event.to_string(),
                source.map(String::from),
                code.map(String::from),
            )
        };
        // A web UI download made with its pick.
        let made = NewJob {
            picked: vec![(0, item("peer_a", "One", "a/01.flac"))],
            ..job("ui", "alice", &alice, JobState::Queued, None)
        };
        ledger.create(made, None).await.unwrap();
        assert_eq!(
            events("ui").await,
            vec![
                entry("requested", None, None),
                entry("picked", Some("peer_a"), None)
            ]
        );
        // An MCP job: chosen, cancelled holding a place, then failed while it was.
        let user = UserId::new("alice");
        let night = wanted_track("Marrow Choir", "O Holy Night", None);
        let snow = wanted_track("Marrow Choir", "In the Bleak Midwinter", None);
        let jobs = vec![mcp_job("j1", &alice, night), mcp_job("j2", &alice, snow)];
        ledger.create_batch(batch_of("b1"), jobs).await.unwrap();
        let choose = Transition::AwaitChoice {
            search_id: "search-j1".into(),
        };
        let queue = Transition::Queue {
            items: vec![(0, item("peer_b", "O Holy Night", "b/03.flac"))],
            search_id: None,
        };
        for change in [choose, queue] {
            ledger.transition(&user, "j1", change).await.unwrap();
        }
        assert!(ledger.claim_download("j1", 6).await.unwrap());
        ledger
            .transition(&user, "j1", Transition::Cancel)
            .await
            .unwrap();
        let unsent = crate::server_fns::download::enqueue::nothing_enqueued();
        let fail = Transition::Fail {
            failure: unsent,
            search_id: None,
            change: None,
        };
        ledger.transition(&user, "j1", fail).await.unwrap();
        assert_eq!(
            events("j1").await,
            vec![
                entry("requested", None, None),
                entry("waiting_for_source_choice", None, None),
                entry("queued", Some("peer_b"), None),
                entry("cancel_requested", None, None),
                entry("cancelled", None, None),
            ]
        );
        // A search that found nothing, then another search.
        let none_found = Failure::new(
            FailureCode::SearchNoResults,
            Stage::SourceSearch,
            RetryAdvice::OtherQuery,
            "No results found",
        );
        let fail = Transition::Fail {
            failure: none_found,
            search_id: Some("search-j2".into()),
            change: None,
        };
        ledger.transition(&user, "j2", fail).await.unwrap();
        let again = Transition::Search {
            search_id: "s2".into(),
            filters: None,
        };
        ledger.transition(&user, "j2", again).await.unwrap();
        assert_eq!(
            events("j2").await,
            vec![
                entry("requested", None, None),
                entry("failed", None, Some("search_no_results")),
                entry("searching_again", None, None),
            ]
        );
    }

    /// The id of the grant `user` holds for `resource`, made with an access token.
    async fn grant_of(db: &SqlitePool, user: &str, resource: &str) -> String {
        crate::connection::test_util::grant_id_of(db, user, resource).await
    }

    #[tokio::test]
    async fn a_request_key_answers_once_and_then_repeats_its_result() {
        let (ledger, db, _, _) = ledger().await;
        let other_app = "https://tunnel.example.net/mcp";
        let (alice, alice_elsewhere, bob) = (
            grant_of(&db, "alice", crate::connection::test_util::RESOURCE).await,
            grant_of(&db, "alice", other_app).await,
            grant_of(&db, "bob", crate::connection::test_util::RESOURCE).await,
        );
        let key = |user: &str, grant: &str, tool: &str, key: &str| RequestKey {
            user: UserId::new(user),
            grant_id: grant.to_string(),
            tool: tool.to_string(),
            key: key.to_string(),
        };
        let k1 = key("alice", &alice, "ensure_in_library", "k1");
        assert_eq!(
            ledger.reserve_key(&k1, "h1", "i1", 1_000).await,
            Ok(KeyReservation::Fresh)
        );
        assert_eq!(
            ledger.reserve_key(&k1, "h1", "i1", 1_010).await,
            Ok(KeyReservation::Running)
        );
        // Keys are the user's through one app: another app of hers and another user start afresh.
        for other in [
            key("alice", &alice_elsewhere, "ensure_in_library", "k1"),
            key("bob", &bob, "ensure_in_library", "k1"),
        ] {
            assert_eq!(
                ledger.reserve_key(&other, "h1", "i1", 1_010).await,
                Ok(KeyReservation::Fresh)
            );
        }
        ledger
            .finish_key(&k1, r#"{"ok":true}"#.into(), false)
            .await
            .unwrap();
        assert_eq!(
            ledger.reserve_key(&k1, "h1", "i1", 1_020).await,
            Ok(KeyReservation::Done {
                document: r#"{"ok":true}"#.into(),
                is_error: false
            })
        );
        // The same key on other arguments is another call.
        assert_eq!(
            ledger.reserve_key(&k1, "h2", "i1", 1_020).await,
            Ok(KeyReservation::OtherCall)
        );

        // A first call of another process never stored its result: Soulful stopped while it ran.
        let k2 = key("alice", &alice, "retry_job", "k2");
        assert_eq!(
            ledger.reserve_key(&k2, "h1", "i0", 1_000).await,
            Ok(KeyReservation::Fresh)
        );
        assert_eq!(
            ledger.reserve_key(&k2, "h1", "i1", 1_000).await,
            Ok(KeyReservation::Fresh)
        );
        assert_eq!(
            ledger.reserve_key(&k2, "h1", "i1", 1_001).await,
            Ok(KeyReservation::Running)
        );
        ledger
            .finish_key(&k2, r#"{"ok":false}"#.into(), true)
            .await
            .unwrap();
        assert_eq!(
            ledger.reserve_key(&k2, "h1", "i1", 1_002).await,
            Ok(KeyReservation::Done {
                document: r#"{"ok":false}"#.into(),
                is_error: true
            })
        );

        // A prune drops keys older than KEY_KEPT_SECS, so they are fresh again.
        ledger.prune(1_000 + KEY_KEPT_SECS + 1).await.unwrap();
        assert_eq!(
            ledger
                .reserve_key(&k1, "h1", "i1", 1_000 + KEY_KEPT_SECS + 2)
                .await,
            Ok(KeyReservation::Fresh)
        );
    }

    #[tokio::test]
    async fn a_released_reservation_is_fresh_again_and_a_stored_result_stays() {
        let (ledger, db, _, _) = ledger().await;
        let key = RequestKey {
            user: UserId::new("alice"),
            grant_id: grant_of(&db, "alice", crate::connection::test_util::RESOURCE).await,
            tool: "find_sources".into(),
            key: "k1".into(),
        };
        assert_eq!(
            ledger.reserve_key(&key, "h1", "i1", 1_000).await,
            Ok(KeyReservation::Fresh)
        );
        // Only the process that holds a reservation lets it go.
        ledger.release_key(&key, "i0").await.unwrap();
        assert_eq!(
            ledger.reserve_key(&key, "h1", "i1", 1_001).await,
            Ok(KeyReservation::Running)
        );
        ledger.release_key(&key, "i1").await.unwrap();
        assert_eq!(
            ledger.reserve_key(&key, "h1", "i1", 1_002).await,
            Ok(KeyReservation::Fresh)
        );
        // A stored result is never let go.
        ledger
            .finish_key(&key, r#"{"ok":true}"#.into(), false)
            .await
            .unwrap();
        ledger.release_key(&key, "i1").await.unwrap();
        assert_eq!(
            ledger.reserve_key(&key, "h1", "i1", 1_003).await,
            Ok(KeyReservation::Done {
                document: r#"{"ok":true}"#.into(),
                is_error: false
            })
        );
    }
}
