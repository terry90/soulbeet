use serde::{Deserialize, Serialize};

use crate::failure::{Cause, Failure, FailureCode, RetryAdvice, Stage};
use crate::metadata::{Album, Track};
use crate::transfers::{history_items, misses_in_library, transfer_cards};
use std::collections::BTreeMap;

pub use crate::events::{CurationPatch, DomainRevisions, StateDomain};
pub use crate::slskd::SearchPriority;

/// Scope for a catalog-free direct search across P2P and archive backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DirectSearchScope {
    /// Return peer folders / releases with all importable audio files.
    /// On Direct Connect, loads partial filelists for the top matched folders.
    #[default]
    Folders,
    /// Return matching audio files without loading full album filelists.
    Files,
}

/// A catalog-free direct search request (no Deezer or MusicBrainz entry required).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectSearch {
    pub query: String,
    #[serde(default)]
    pub scope: DirectSearchScope,
}

#[derive(Serialize, Clone, PartialEq, Deserialize, Debug, Default)]
pub struct DownloadQuery {
    pub album: Option<Album>,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub backend: Option<String>,
    /// When set, bypasses catalog metadata hydration and searches backends directly
    /// with the raw query text in the requested scope.
    #[serde(default)]
    pub direct: Option<DirectSearch>,
}

impl DownloadQuery {
    pub fn new(tracks: Vec<Track>) -> Self {
        Self {
            album: None,
            tracks,
            backend: None,
            direct: None,
        }
    }

    pub fn direct(query: impl Into<String>, scope: DirectSearchScope) -> Self {
        Self {
            album: None,
            tracks: Vec::new(),
            backend: None,
            direct: Some(DirectSearch {
                query: query.into(),
                scope,
            }),
        }
    }

    pub fn is_direct(&self) -> bool {
        self.direct.is_some()
    }

    pub fn album(mut self, album: Album) -> Self {
        self.album = Some(album);
        self
    }

    /// The album this asks for when `picked` files are the whole of it.
    pub fn whole_album(&self, picked: usize) -> Option<AskedAlbum> {
        let album = self.album.as_ref()?;
        // Without its songs nobody knows how many it has, but one file is rarely all of it.
        let whole = match self.tracks.len() {
            0 => picked > 1,
            songs => picked >= songs,
        };
        let named = !album.artist.trim().is_empty() && !album.title.trim().is_empty();
        (whole && named).then(|| AskedAlbum {
            artist: album.artist.clone(),
            title: album.title.clone(),
        })
    }

    pub fn backend(mut self, backend: impl Into<String>) -> Self {
        self.backend = Some(backend.into());
        self
    }
}

impl From<Track> for DownloadQuery {
    fn from(track: Track) -> Self {
        Self::new(vec![track])
    }
}

/// A downloadable item from a search result
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadableItem {
    /// Unique identifier for this item (backend-specific format)
    pub id: String,
    /// Id of the download backend that found this item and takes it for download.
    pub backend: String,
    /// Source identifier (e.g., username for P2P, service for streaming)
    pub source: String,
    /// Display name for the track
    pub title: String,
    /// Artist name
    pub artist: String,
    /// Album name
    pub album: String,
    /// File size in bytes (if known)
    pub size: Option<u64>,
    /// Duration in seconds (if known)
    pub duration: Option<u32>,
    /// Quality descriptor (e.g., "FLAC", "320kbps MP3")
    pub quality: String,
    /// Quality score 0.0-1.0 for ranking
    pub quality_score: f64,
    /// Backend-specific data (JSON serialized)
    #[serde(default)]
    pub backend_data: Option<String>,
    /// How well the file matched what was searched, 0.0-1.0.
    #[serde(default)]
    pub match_score: f64,
    /// Scored below the backend's floor, kept because the search asked to.
    #[serde(default)]
    pub below_floor: bool,
    #[serde(default)]
    pub facts: FileFacts,
}

/// One file and its source as the backend reported them; None for what it did not report.
/// Stored with each search's candidates: a field added later reads as its default in what was
/// stored before.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileFacts {
    /// Lowercase, from the remote file name.
    pub extension: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub variable_bitrate: Option<bool>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    /// Audio files in the same remote folder in the source's answer.
    pub folder_audio_files: Option<u32>,
    pub source_has_free_slot: Option<bool>,
    /// Bytes per second.
    pub source_upload_speed: Option<u64>,
    pub source_queue_length: Option<u64>,
    /// Facts only this backend has, by name.
    pub backend_facts: serde_json::Map<String, serde_json::Value>,
}

/// What a download search asks a backend for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchSpec {
    pub album: Option<Album>,
    pub tracks: Vec<Track>,
    /// Sent in place of the text the backend builds from `album` and `tracks`;
    /// results are still scored against them.
    #[serde(default)]
    pub text: Option<String>,
    /// Keep files scored below the backend's floor, each flagged `below_floor`.
    #[serde(default)]
    pub keep_below_floor: bool,
    /// Discovery only. Discard live recordings before selecting a best match per folder.
    #[serde(default)]
    pub skip_live_recordings: bool,
    /// Pacing priority for rate-limited backends such as slskd.
    #[serde(default)]
    pub priority: SearchPriority,
    /// When set, runs a catalog-free direct search using `text` without requiring
    /// `album` or `tracks` to match against.
    #[serde(default)]
    pub direct_scope: Option<DirectSearchScope>,
}

impl SearchSpec {
    /// A search for `album` and `tracks` with the backend's own text, below-floor files dropped.
    pub fn of(album: Option<Album>, tracks: Vec<Track>) -> Self {
        Self {
            album,
            tracks,
            text: None,
            keep_below_floor: false,
            skip_live_recordings: false,
            priority: SearchPriority::Interactive,
            direct_scope: None,
        }
    }

    /// A catalog-free direct search for raw `text` in the requested folder or file scope.
    pub fn direct(text: impl Into<String>, scope: DirectSearchScope) -> Self {
        Self {
            album: None,
            tracks: Vec::new(),
            text: Some(text.into()),
            keep_below_floor: false,
            skip_live_recordings: false,
            priority: SearchPriority::Interactive,
            direct_scope: Some(scope),
        }
    }

    /// Sets the pacing priority for this search.
    pub fn with_priority(mut self, priority: SearchPriority) -> Self {
        self.priority = priority;
        self
    }
}

/// Maximum number of closest rejected candidates retained per search for diagnostics.
pub const MAX_TOP_REJECTED: usize = 5;

/// One rejected search candidate kept for pre-enqueue diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RejectedCandidateSummary {
    pub source: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
    pub reason: String,
}

/// What a finished search read, so an empty one says why. Stored with each search: a field
/// added later reads as its default in what was stored before.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchStats {
    pub query_text: String,
    pub response_count: u32,
    pub file_count: u32,
    pub locked_file_count: u32,
    /// Files with an extension that is not audio.
    pub not_audio: u32,
    /// Audio files scored below the floor, kept or not.
    pub below_floor: u32,
    /// The texts the backend sent after `query_text` drew no response at all, in order; the
    /// counts are those of the last text sent.
    pub retried_texts: Vec<String>,
    /// Why a search no source answered may have found nothing, in the backend's words; None
    /// when a source answered or the backend has nothing to add.
    pub unanswered_note: Option<String>,
    /// Pre-enqueue candidate rejection counts keyed by machine-readable reason
    /// (e.g. "version_veto", "duration_delta", "artist_gate", "title_mismatch",
    /// "below_threshold", "format_filtered", "locked_only").
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rejection_counts: BTreeMap<String, u32>,
    /// Up to `MAX_TOP_REJECTED` (5) closest rejected candidates with the reason each was dropped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_rejected: Vec<RejectedCandidateSummary>,
}

/// Rank score descending, with `Some(finite)` ahead of `None` or non-finite values.
fn rejected_score_cmp(a: &RejectedCandidateSummary, b: &RejectedCandidateSummary) -> std::cmp::Ordering {
    let key = |s: Option<f32>| match s {
        Some(v) if v.is_finite() => (1u8, v),
        _ => (0u8, f32::NEG_INFINITY),
    };
    let (ak, av) = key(a.score);
    let (bk, bv) = key(b.score);
    bk.cmp(&ak)
        .then_with(|| bv.partial_cmp(&av).unwrap_or(std::cmp::Ordering::Equal))
}

impl SearchStats {
    /// Record one rejected candidate in `rejection_counts` and maintain `top_rejected`
    /// bounded to the `MAX_TOP_REJECTED` highest-scoring rejected candidates.
    pub fn record_rejection(
        &mut self,
        source: impl Into<String>,
        label: impl Into<String>,
        score: Option<f32>,
        reason: impl Into<String>,
    ) {
        let reason = reason.into();
        let entry = self.rejection_counts.entry(reason.clone()).or_default();
        *entry = entry.saturating_add(1);
        self.push_top_rejected(RejectedCandidateSummary {
            source: source.into(),
            label: label.into(),
            score: score.filter(|s| s.is_finite()),
            reason,
        });
    }

    /// Insert `summary` into `top_rejected`, keeping at most `MAX_TOP_REJECTED` closest items.
    pub fn push_top_rejected(&mut self, summary: RejectedCandidateSummary) {
        self.top_rejected.push(summary);
        self.top_rejected.sort_by(rejected_score_cmp);
        self.top_rejected.truncate(MAX_TOP_REJECTED);
    }

    /// Merge another backend's `SearchStats` into this one (used for multi-backend searches).
    pub fn merge(&mut self, other: &SearchStats) {
        if self.query_text.is_empty() && !other.query_text.is_empty() {
            self.query_text = other.query_text.clone();
        }
        self.response_count = self.response_count.saturating_add(other.response_count);
        self.file_count = self.file_count.saturating_add(other.file_count);
        self.locked_file_count = self
            .locked_file_count
            .saturating_add(other.locked_file_count);
        self.not_audio = self.not_audio.saturating_add(other.not_audio);
        self.below_floor = self.below_floor.saturating_add(other.below_floor);
        for text in &other.retried_texts {
            if !self.retried_texts.contains(text) {
                self.retried_texts.push(text.clone());
            }
        }
        if self.unanswered_note.is_none() {
            self.unanswered_note = other.unanswered_note.clone();
        }
        for (reason, count) in &other.rejection_counts {
            let entry = self.rejection_counts.entry(reason.clone()).or_default();
            *entry = entry.saturating_add(*count);
        }
        for rejected in &other.top_rejected {
            self.push_top_rejected(rejected.clone());
        }
    }
}

/// One source attempt recorded for a job, exposed in diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticAttempt {
    pub slot: u32,
    pub attempt: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    pub outcome: String,
    /// None too for a reason of a later server.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::failure::one_that_is_known"
    )]
    pub failure: Option<Failure>,
}

/// One stage event in a job's audit timeline, exposed in diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticEvent {
    pub seq: u32,
    pub at: i64,
    /// None for a step of a later server.
    #[serde(
        default,
        deserialize_with = "crate::failure::stage_that_is_known"
    )]
    pub stage: Option<Stage>,
    pub event: String,
    #[serde(default)]
    pub facts: serde_json::Map<String, serde_json::Value>,
}

impl DiagnosticAttempt {
    pub fn seconds(&self) -> Option<u64> {
        u64::try_from((self.ended_at? - self.started_at?).max(0)).ok()
    }
}

impl DiagnosticEvent {
    /// Its source and its reason, in the words of the server.
    pub fn told(&self) -> Vec<&str> {
        (["source", "code", "message"].iter())
            .filter_map(|fact| self.facts.get(*fact)?.as_str())
            .collect()
    }

    /// How many responses with how many files a search had.
    pub fn found(&self) -> Option<(u64, u64)> {
        let count = |fact| self.facts.get(fact).and_then(|n| n.as_u64()).unwrap_or(0);
        (self.event == "search_diagnostics").then(|| (count("response_count"), count("file_count")))
    }
}

/// Full decision audit trail and diagnostics for a single ledger job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobDiagnostics {
    pub job_id: String,
    pub state: String,
    /// The job its request goes on under, after no source of this one sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued_by: Option<String>,
    /// None too for a reason of a later server.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::failure::one_that_is_known"
    )]
    pub failure: Option<Failure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_stats: Option<SearchStats>,
    #[serde(default)]
    pub attempts: Vec<DiagnosticAttempt>,
    #[serde(default)]
    pub timeline: Vec<DiagnosticEvent>,
}

/// What became of the job of a request for one song, for a client that missed the news. What its
/// files say in between is `RequestEnd`.
#[derive(Debug, Clone, PartialEq)]
pub enum JobEnd {
    /// It goes on, and the news of it still comes.
    Running,
    InLibrary,
    NeedsSource,
    Failed(Option<Failure>),
}

impl JobDiagnostics {
    /// None for a state this client does not know.
    pub fn end(&self) -> Option<JobEnd> {
        match self.state.as_str() {
            "searching" | "queued" | "downloading" | "importing" | "indexing" => {
                Some(JobEnd::Running)
            }
            "done" => Some(JobEnd::InLibrary),
            "needs_source_choice" => Some(JobEnd::NeedsSource),
            "needs_decision" | "failed" | "cancelled" | "dismissed" => {
                Some(JobEnd::Failed(self.failure.clone()))
            }
            _ => None,
        }
    }

    /// The row of a song that was imported, which the server does not list any more.
    pub fn finished_row(&self, artist: &str, title: &str) -> DownloadProgress {
        let name = format!("{artist} - {title}").replace(['/', '\\'], " ");
        let last = self.attempts.last();
        let source = last.and_then(|attempt| attempt.source.clone());
        let missed = self.failure.clone().filter(misses_in_library);
        // The server finds the song by its file when it looks for it again.
        let item = (last.filter(|_| missed.is_some()))
            .and_then(|attempt| attempt.item.clone())
            .unwrap_or_else(|| name.clone());
        DownloadProgress {
            backend: last.and_then(|attempt| attempt.backend.clone()),
            library_check: (missed.is_some()).then_some(LibraryCheck::Missed { at: None }),
            failure: (self.failure.clone()).filter(|failure| !misses_in_library(failure)),
            index: Some(missed.map_or(IndexState::Listed, IndexState::Failed)),
            job_id: Some(self.job_id.clone()),
            percent: 100.0,
            batch_label: Some(name),
            ..DownloadProgress::queued(item.clone(), source.unwrap_or_default(), item, 0)
                .with_state(DownloadState::Imported)
        }
    }
}

/// How long the live news of a song, which can be played with it, may take once its end is on
/// record.
pub const LIVE_NEWS_MS: u32 = 3_000;

/// How long to wait before a question about a request that got no answer is asked again over the
/// same connection, after `repeats` such questions.
pub fn asks_again_after_ms(repeats: u32) -> u32 {
    match repeats {
        0 => 5_000,
        1 => 30_000,
        _ => 60_000,
    }
}

/// Whether the end of the request `job` may have been missed: the complete list has nothing of it
/// that still moves.
pub fn is_out_of_sight<'a>(
    job: &str,
    listed: impl IntoIterator<Item = &'a DownloadProgress>,
) -> bool {
    !listed
        .into_iter()
        .any(|row| row.in_flight() && row.job_id.as_deref() == Some(job))
}

/// A group of downloadable items (e.g., album from one source)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadableGroup {
    /// Source identifier
    pub source: String,
    /// Group identifier (e.g., folder path, album ID)
    pub group_id: String,
    /// Display title for the group
    pub title: String,
    /// Artist name
    pub artist: Option<String>,
    /// Number of items in group
    pub item_count: usize,
    /// Number of tracks requested by the search query, when known (e.g. 16 for a 16-track album).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_count: Option<u32>,
    /// Total size in bytes
    pub total_size: u64,
    /// Items in this group
    pub items: Vec<DownloadableItem>,
    /// Dominant quality in the group
    pub quality: String,
    /// Overall score for ranking
    pub score: f64,
}

impl DownloadableGroup {
    pub fn size_mb(&self) -> u64 {
        self.total_size / (1024 * 1024)
    }

    /// Fraction of expected tracks present in this group, in `0.0..=1.0`, when `expected_count`
    /// is known and non-zero.
    pub fn completeness(&self) -> Option<f64> {
        let expected = self.expected_count.filter(|&n| n > 0)?;
        Some((self.item_count as f64 / f64::from(expected)).min(1.0))
    }

    /// Whether every file, some files (`None`) or no file of the group is lossless. A group
    /// without files goes by its label.
    pub fn all_lossless(&self) -> Option<bool> {
        let lossless = self.items.iter().filter(|i| i.is_lossless()).count();
        match lossless {
            0 if self.items.is_empty() => Some(is_lossless_format(&self.quality)),
            0 => Some(false),
            n if n == self.items.len() => Some(true),
            _ => None,
        }
    }

    /// The group's format for display: `quality`, or each format its files have, most common
    /// first (`flac + mp3`), when it mixes lossless and lossy files.
    pub fn format_label(&self) -> String {
        if self.all_lossless().is_some() {
            return self.quality.clone();
        }
        let mut formats: Vec<(String, usize)> = Vec::new();
        for item in &self.items {
            let format = item.format().to_ascii_lowercase();
            match formats.iter_mut().find(|(known, _)| *known == format) {
                Some((_, count)) => *count += 1,
                None => formats.push((format, 1)),
            }
        }
        formats.sort_by(|a, b| b.1.cmp(&a.1));
        let names: Vec<String> = formats.into_iter().map(|(name, _)| name).collect();
        names.join(" + ")
    }
}

impl DownloadableItem {
    /// The file's extension, or its quality label when the backend reported none.
    fn format(&self) -> &str {
        self.facts.extension.as_deref().unwrap_or(&self.quality)
    }

    pub fn is_lossless(&self) -> bool {
        is_lossless_format(self.format())
    }
}

/// State of a search operation
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SearchState {
    InProgress,
    Completed,
    TimedOut,
}

/// Result of a download search
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub search_id: String,
    pub groups: Vec<DownloadableGroup>,
    pub has_more: bool,
    pub state: SearchState,
    /// What the backend read; all empty while in progress.
    #[serde(default)]
    pub stats: SearchStats,
}

/// State of a download operation
#[derive(Debug, Clone, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum DownloadState {
    Queued,
    InProgress,
    Completed,
    /// Waiting for the library importer; payload is the jobs ahead, including the running one (always >= 1)
    ImportQueued(u32),
    Importing,
    Imported,
    ImportSkipped,
    Failed(String),
    Cancelled,
}

/// Progress of a single download
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadProgress {
    /// Unique identifier
    pub id: String,
    /// Source identifier
    pub source: String,
    /// Item being downloaded (title or filename)
    pub item: String,
    /// Total size in bytes
    pub size: u64,
    /// Bytes transferred
    pub transferred: u64,
    /// Current state
    pub state: DownloadState,
    /// Progress percentage (0.0-100.0)
    pub percent: f64,
    /// Average download speed in bytes per second
    #[serde(default)]
    pub speed: f64,
    /// Error message if failed
    pub error: Option<String>,
    /// Which download backend owns this transfer
    #[serde(default)]
    pub backend: Option<String>,
    /// Groups this download with others from the same batch
    #[serde(default)]
    pub batch_id: Option<String>,
    /// Human-readable batch label (album name)
    #[serde(default)]
    pub batch_label: Option<String>,
    /// The whole album this row was asked for with, as the catalog names it. The label is what its
    /// source calls it. None for songs, and from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_album: Option<AskedAlbum>,
    /// Where the downloaded file sits on disk once known
    #[serde(default)]
    pub local_path: Option<String>,
    /// Tail of the importer's output for this row
    #[serde(default)]
    pub import_output: Option<String>,
    /// The server keeps this row's import job, so Retry import can resubmit it
    #[serde(default)]
    pub retryable: bool,
    /// Why the row failed or was skipped, typed; on an imported row, the step after the import
    /// that failed, which its note also says
    #[serde(default, deserialize_with = "crate::failure::one_that_is_known")]
    pub failure: Option<Failure>,
    /// When the server imports the files again by itself, in Unix seconds. None from an older
    /// server, and for a row that is left for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries_again_at: Option<i64>,
    /// Which kind of skip an ImportSkipped row is
    #[serde(default)]
    pub skip: Option<SkipKind>,
    /// The transfer waits in the source's own queue, not in the backend's
    #[serde(default)]
    pub queued_at_source: bool,
    /// How many times the backend tried this transfer.
    #[serde(default)]
    pub attempts: u32,
    /// The transfer's place in the source's queue, when last asked.
    #[serde(default)]
    pub queue_position: Option<u32>,
    /// A failed attempt slskd says it will retry, which the row reads as
    /// Queued: the failure that attempt stated. Never sent to the browser. A
    /// watcher reads the row as this failure once it has held it pending for
    /// `RETRY_PENDING_FOR`.
    #[serde(skip)]
    pub pending_retry: Option<Failure>,
    /// The ledger job slot this row is the file of. Never sent to the browser.
    #[serde(skip)]
    pub job: Option<JobSlot>,
    /// Public ledger job id associated with this row (used for on-demand diagnostics lookup).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// The id of the backend request (`DownloadBackend::new_request`) that made this transfer;
    /// None for one Soulful did not make. Never sent to the browser.
    #[serde(skip)]
    pub request: Option<String>,
    /// For an imported row, whether Navidrome lists its file; None before its wait and without Navidrome
    #[serde(default)]
    pub index: Option<IndexState>,
    /// What else is known of an imported row's place in the library. An older server says nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_check: Option<LibraryCheck>,
    /// This client asked for another import, and the server has not sent the row again since.
    #[serde(skip)]
    pub import_sent: bool,
    /// The same for another look at the library.
    #[serde(skip)]
    pub check_sent: bool,
}

/// An album by the names the catalog gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedAlbum {
    pub artist: String,
    pub title: String,
}

/// Whether Navidrome lists an imported row's file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexState {
    Waiting,
    Listed,
    Failed(#[serde(deserialize_with = "crate::failure::why_not_listed")] Failure),
}

/// Whether an imported row's file can be looked for in the library, beside what `index` says.
/// Times are Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryCheck {
    /// The server does not look for it, so the import was the last step.
    NotNeeded,
    /// It was not found, and the server can look again.
    Missed { at: Option<i64> },
    /// The server looks again, for its listener. `last` is the look before this one.
    Again { last: Option<i64> },
    /// The server does not know the download any more. A client reads this from its answer.
    Gone,
}

/// How a request for a file ended. The server and every client read it from the file's row, so
/// that they never say two things of one song.
#[derive(Debug, Clone, PartialEq)]
pub enum RequestEnd {
    /// The server works on it, it waits for its listener to decide, or nothing is known yet.
    OnItsWay,
    /// Imported, also when Navidrome does not list it, or skipped because the library has it.
    Here,
    /// Nothing comes of it, for this reason.
    WontCome(Failure),
}

/// One file of a ledger job: the job's id and the file's slot in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JobSlot {
    pub job: String,
    pub slot: u32,
}

/// Whether a source is online now, as its backend reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourcePresence {
    Online,
    Away,
    Offline,
    /// The backend will not give this source's files.
    Blocked,
}

/// Why an import was skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipKind {
    AlreadyInLibrary,
    NoMatch { candidates: Option<u32> },
    NothingToImport,
}

impl DownloadProgress {
    pub fn queued(id: String, source: String, item: String, size: u64) -> Self {
        Self {
            id,
            source,
            item,
            size,
            transferred: 0,
            state: DownloadState::Queued,
            percent: 0.0,
            speed: 0.0,
            error: None,
            backend: None,
            batch_id: None,
            batch_label: None,
            asked_album: None,
            local_path: None,
            import_output: None,
            retryable: false,
            failure: None,
            tries_again_at: None,
            skip: None,
            queued_at_source: false,
            attempts: 0,
            queue_position: None,
            pending_retry: None,
            job: None,
            job_id: None,
            request: None,
            index: None,
            library_check: None,
            import_sent: false,
            check_sent: false,
        }
    }

    pub fn failed(id: String, source: String, item: String, failure: Failure) -> Self {
        Self::queued(id, source, item, 0).failed_with(failure)
    }

    /// This row Failed with `failure`, any earlier failure or skip dropped.
    pub fn failed_with(self, failure: Failure) -> Self {
        self.without_failure()
            .with_state(DownloadState::Failed(String::new()))
            .with_failure(failure)
    }

    /// The one writer of `error` for a failure: error = Some(failure.message),
    /// a Failed(_) state gets failure.message as its payload, other states are kept.
    pub fn with_failure(mut self, failure: Failure) -> Self {
        self.error = Some(failure.message.clone());
        if let DownloadState::Failed(note) = &mut self.state {
            note.clone_from(&failure.message);
        }
        self.failure = Some(failure);
        self
    }

    /// This row with no failure and no skip, and without the note when
    /// `with_failure` wrote it. A note with no failure, the one on an
    /// imported row, stays.
    pub fn without_failure(mut self) -> Self {
        if self.failure.take().is_some() {
            self.error = None;
        }
        self.skip = None;
        self.tries_again_at = None;
        self
    }

    pub fn with_backend(mut self, backend: impl Into<String>) -> Self {
        self.backend = Some(backend.into());
        self
    }

    pub fn with_state(mut self, state: DownloadState) -> Self {
        self.state = state;
        self
    }

    pub fn with_batch(mut self, batch_id: String, batch_label: String) -> Self {
        self.batch_id = Some(batch_id);
        self.batch_label = Some(batch_label);
        self
    }

    pub fn with_job(mut self, job: JobSlot) -> Self {
        self.job_id = Some(job.job.clone());
        self.job = Some(job);
        self
    }

    pub fn with_import_details(
        mut self,
        local_path: Option<String>,
        import_output: Option<String>,
    ) -> Self {
        self.local_path = local_path;
        self.import_output = import_output;
        self
    }

    /// Whether the server still moves this row on by itself: its transfer, its import or its
    /// wait for Navidrome is not over. Any other row changes only when its user acts on it.
    pub fn in_flight(&self) -> bool {
        match self.state {
            DownloadState::Queued
            | DownloadState::InProgress
            | DownloadState::Completed
            | DownloadState::ImportQueued(_)
            | DownloadState::Importing => true,
            DownloadState::Imported => {
                self.index == Some(IndexState::Waiting) || self.is_looked_for_again()
            }
            DownloadState::ImportSkipped | DownloadState::Failed(_) | DownloadState::Cancelled => {
                false
            }
        }
    }

    /// How the request for this row's file ended.
    pub fn request_end(&self) -> RequestEnd {
        let (code, stage, retry, message) = match self.state {
            DownloadState::Imported => return RequestEnd::Here,
            DownloadState::ImportSkipped if self.skip == Some(SkipKind::AlreadyInLibrary) => {
                return RequestEnd::Here
            }
            _ if !self.is_over() => return RequestEnd::OnItsWay,
            DownloadState::Cancelled => (
                FailureCode::TransferCancelled,
                Stage::Transfer,
                RetryAdvice::NotRetryable,
                "Cancelled",
            ),
            DownloadState::ImportSkipped => (
                FailureCode::ImportNothingToImport,
                Stage::Import,
                RetryAdvice::OtherSource,
                "Nothing was imported",
            ),
            _ => (
                FailureCode::TransferAborted,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                "Download failed",
            ),
        };
        let unnamed = || Failure::new(code, stage, retry, message);
        RequestEnd::WontCome(self.failure.clone().unwrap_or_else(unnamed))
    }

    /// Whether the server still holds this row's downloaded files for another import. Never for an
    /// import the library does not show: its files can be the only copy.
    pub fn keeps_download(&self) -> bool {
        self.retryable && !self.in_flight() && !self.is_missed() && !self.is_unconfirmed()
    }

    /// Whether the library did not list this row's file when the server last looked.
    pub fn is_missed(&self) -> bool {
        self.state == DownloadState::Imported && matches!(self.index, Some(IndexState::Failed(_)))
    }

    /// Whether this row was imported and nobody says if the library lists its file.
    pub fn is_unconfirmed(&self) -> bool {
        self.state == DownloadState::Imported
            && self.failure.is_none()
            && self.index.is_none()
            && self.library_check != Some(LibraryCheck::NotNeeded)
    }

    fn is_looked_for_again(&self) -> bool {
        self.is_missed() && matches!(self.library_check, Some(LibraryCheck::Again { .. }))
    }

    /// Whether another look at the library is on its way or was just asked for.
    pub fn is_checking(&self) -> bool {
        self.is_looked_for_again() || (self.is_missed() && self.check_sent)
    }

    /// Whether the server can look for this row's file in the library again.
    pub fn can_check(&self) -> bool {
        self.is_missed()
            && !self.is_checking()
            && self.job_id.is_some()
            && matches!(self.library_check, Some(LibraryCheck::Missed { .. }))
    }

    /// Whether nothing is left to finish, decide or lose here: the library lists the song, or
    /// had it before, or its listener cancelled it, or the server does not look for imports.
    pub fn is_history(&self) -> bool {
        self.is_over()
            && match self.state {
                DownloadState::Imported => {
                    self.failure.is_none() && !self.is_missed() && !self.is_unconfirmed()
                }
                DownloadState::ImportSkipped => self.skip == Some(SkipKind::AlreadyInLibrary),
                DownloadState::Cancelled => true,
                _ => false,
            }
    }

    /// Whether this row is no history but its listener may still take it off the list, such as a
    /// failed download: nothing of it is kept.
    pub fn can_dismiss(&self) -> bool {
        self.is_over() && !self.is_history() && !self.is_checking() && !self.is_unconfirmed()
    }

    pub(crate) fn is_over(&self) -> bool {
        !self.in_flight() && !self.keeps_download()
    }

    /// What it failed with last: a file is looked for in the library after everything else.
    pub fn last_failure(&self) -> Option<&Failure> {
        match &self.index {
            Some(IndexState::Failed(failure)) => Some(failure),
            _ => self.failure.as_ref(),
        }
    }
}

/// Applies `rows`, a `DownloadEvent::Snapshot`, to the panel's rows. The snapshot has every row
/// of a job that is in flight or whose download is kept, so one it leaves out ended in a row the
/// panel never got, and goes. The rows already over stay until the user clears them, and so does
/// a song the library was asked for again: how that went is not known, so it is still missed.
pub fn apply_snapshot(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    rows: Vec<DownloadProgress>,
) {
    for row in panel.values_mut() {
        if let Some(LibraryCheck::Again { last }) = row.library_check {
            row.library_check = Some(LibraryCheck::Missed { at: last });
        }
        // What became of a request sent before is not known any more.
        row.import_sent = false;
        row.check_sent = false;
    }
    let has_to_be_listed = |row: &DownloadProgress| {
        row.in_flight() || (row.keeps_download() && row.job_id.is_some())
    };
    panel.retain(|_, row| !has_to_be_listed(row) && !row.is_unconfirmed());
    for row in rows {
        panel.insert(row.item.clone(), row);
    }
}

/// Notes that an import of `item` is on its way. False when one is already, so that no second one
/// is sent. A row the server sends again starts over.
pub fn begin_import(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    item: &str,
) -> bool {
    match panel.get_mut(item) {
        Some(row) => !std::mem::replace(&mut row.import_sent, true),
        None => true,
    }
}

/// Takes back what `begin_import` noted, for an import the server did not take.
pub fn undo_import(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    item: &str,
) {
    if let Some(row) = panel.get_mut(item) {
        row.import_sent = false;
    }
}

/// How many songs a server looks for in the library again for one request.
pub const MAX_LIBRARY_LOOKS: usize = 500;

/// One song to look for in the library again.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LibraryLook {
    pub job_id: String,
    pub item: String,
}

/// The server's answer to a request to look again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryLookAnswer {
    /// The songs asked for as they stand now, whether they are looked for or were found already.
    pub rows: Vec<DownloadProgress>,
    /// The items it knows nothing of any more.
    pub gone: Vec<String>,
}

impl LibraryLookAnswer {
    /// Adds the answer to another part of the same looks.
    pub fn join(&mut self, part: Self) {
        self.rows.extend(part.rows);
        self.gone.extend(part.gone);
    }
}

/// Notes that the songs of `items` which the server can look for again are asked for, and returns
/// them. None are left when all are looked for already, so that nothing is sent twice.
pub fn begin_check(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    items: &[String],
) -> Vec<LibraryLook> {
    let mut looks = Vec::new();
    for item in items {
        let Some(row) = panel.get_mut(item).filter(|row| row.can_check()) else {
            continue;
        };
        row.check_sent = true;
        looks.extend(row.job_id.clone().map(|job_id| LibraryLook {
            job_id,
            item: item.clone(),
        }));
    }
    looks
}

/// Takes back what `begin_check` noted, for a request that was not answered.
pub fn undo_check(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    looks: &[LibraryLook],
) {
    for look in looks {
        if let Some(row) = panel.get_mut(&look.item) {
            row.check_sent = false;
        }
    }
}

/// Brings the panel in line with the answer to `begin_check`. A row the server sent again since
/// is newer than the answer.
pub fn apply_check(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    answer: LibraryLookAnswer,
) {
    let asked = |panel: &std::collections::HashMap<String, DownloadProgress>, item: &str| {
        panel.get(item).is_some_and(|row| row.check_sent)
    };
    for row in answer.rows {
        if asked(panel, &row.item) {
            panel.insert(row.item.clone(), row);
        }
    }
    for item in answer.gone {
        if let Some(row) = panel.get_mut(&item).filter(|row| row.check_sent) {
            row.check_sent = false;
            row.library_check = Some(LibraryCheck::Gone);
        }
    }
}

/// Notes whether the server looks for songs again when asked, `checks`. It can be another one than
/// the one that sent the rows.
pub fn note_checks(panel: &mut std::collections::HashMap<String, DownloadProgress>, checks: bool) {
    for row in panel.values_mut().filter(|row| row.is_missed()) {
        match row.library_check {
            None if checks => row.library_check = Some(LibraryCheck::Missed { at: None }),
            Some(LibraryCheck::Missed { .. } | LibraryCheck::Again { .. }) if !checks => {
                row.library_check = None;
                row.check_sent = false;
            }
            _ => {}
        }
    }
}

/// The album of a batch label, which reads "Artist - Album" when both are known.
pub fn batch_album(label: &str) -> &str {
    label
        .split_once(" - ")
        .map_or(label, |(_, album)| album)
        .trim()
}

/// Takes those of `items` off the panel whose whole download is finished history now. Only the
/// panel changes: no download, kept import or library file does. Returns how many were taken off.
pub fn clear_history(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    items: &[String],
) -> usize {
    let finished = history_items(&transfer_cards(panel.values()));
    take_off(panel, items, |row| finished.contains(&row.item))
}

/// Takes those of `items` off the panel that ended with nothing kept and are no history. Only the
/// panel changes. Returns how many were taken off.
pub fn dismiss_rows(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    items: &[String],
) -> usize {
    take_off(panel, items, DownloadProgress::can_dismiss)
}

fn take_off(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    items: &[String],
    may: impl Fn(&DownloadProgress) -> bool,
) -> usize {
    let before = panel.len();
    panel.retain(|item, row| !items.contains(item) || !may(row));
    before - panel.len()
}

/// What discarding a kept import would delete, as the server holds it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardPreview {
    /// Stands for exactly these rows and files. Sent back to confirm, it is refused once either
    /// has changed.
    pub scope: String,
    /// Every row whose import stops with it.
    pub items: Vec<String>,
    /// The files it deletes, by name.
    pub files: Vec<String>,
}

/// A discard that went through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardReport {
    /// Every row whose import stopped.
    pub items: Vec<String>,
    pub deleted: usize,
    /// The files still on disk, by name.
    pub left: Vec<String>,
}

/// The server's answer to a confirmed discard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiscardOutcome {
    /// Nothing was touched: the rows or files are no longer the ones confirmed.
    Changed(DiscardPreview),
    Discarded(DiscardReport),
}

/// Where a client stands after asking to discard a kept import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscardReply {
    /// To be looked at before anything is deleted.
    Review(DiscardPreview),
    Discarded(DiscardReport),
    /// The server keeps nothing for it any more.
    Gone,
    /// The server cannot say first what it would delete, so nothing is asked of it.
    Unsupported,
    /// No answer came back, so the files may or may not be deleted.
    Unconfirmed,
}

impl From<DiscardOutcome> for DiscardReply {
    fn from(outcome: DiscardOutcome) -> Self {
        match outcome {
            DiscardOutcome::Changed(preview) => Self::Review(preview),
            DiscardOutcome::Discarded(report) => Self::Discarded(report),
        }
    }
}

/// Brings the panel in line with the answer to a discard of `item`: the rows it stopped go, except
/// one downloading again since, and a row whose download is gone offers nothing more on it.
pub fn apply_discard(
    panel: &mut std::collections::HashMap<String, DownloadProgress>,
    item: &str,
    reply: &DiscardReply,
) {
    match reply {
        DiscardReply::Discarded(report) => {
            for item in &report.items {
                if panel.get(item).is_some_and(|row| !row.in_flight()) {
                    panel.remove(item);
                }
            }
        }
        DiscardReply::Gone => {
            if let Some(row) = panel.get_mut(item).filter(|row| row.keeps_download()) {
                row.retryable = false;
            }
        }
        DiscardReply::Review(_) | DiscardReply::Unsupported | DiscardReply::Unconfirmed => {}
    }
}

/// User-provided tags stamped onto staged audio files before an as-is import.
/// For singletons, `artist` and `title` are required. For albums, `artist` (or
/// `album_artist`) and `album` are required while missing track titles and numbers
/// are inferred from filenames.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsIsTagOverrides {
    pub artist: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
}

/// How a skipped import is run again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportChoice {
    /// Let beets decide, as the first import did.
    Auto,
    /// Import with the files' own tags.
    AsIs,
    /// Stamp minimal tags onto staged audio files, then import as-is.
    AsIsWithTags(AsIsTagOverrides),
    /// Re-run a skipped album's staged files track-by-track in singleton mode.
    AsSingletons,
    /// One of the candidates beets found for this import.
    Candidate { data_source: String, id: String },
    /// A MusicBrainz link or ID as the user typed it.
    MusicBrainz(String),
}

/// What the server still keeps for a row after it refused a retry or a
/// matches request. A refusal carries it as its details, so the row offers
/// only what the server can still do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeptImport {
    /// Nothing: the kept import is gone.
    Gone,
    /// The import stays kept, with whatever matches beets recorded for it.
    /// Only the choice sent, if any, was refused.
    Kept,
}

/// A refused retry or matches request: why, and what the server still keeps for the row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRefusal {
    pub failure: Failure,
    pub kept: KeptImport,
}

impl KeptImport {
    /// Reads the details of a refusal, also when its failure is one this client does not know.
    pub fn of(details: &serde_json::Value) -> Option<Self> {
        Self::deserialize(details.get("kept")?).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchKind {
    Track,
    Album,
}

/// A match beets weighed for a skipped import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchCandidate {
    pub data_source: String,
    pub id: String,
    pub artist: String,
    /// The track title, or the album name for an album match.
    pub title: String,
    /// The album a track match belongs to.
    pub album: Option<String>,
    pub year: Option<u32>,
    pub country: Option<String>,
    pub disambig: Option<String>,
    /// How close the match is, 1000 being exact.
    pub per_mille: u16,
    /// What differs, by beets' penalty names, the weightiest first.
    pub differs: Vec<String>,
    pub length_secs: Option<u32>,
    /// How the files fit an album match's tracks.
    pub tracks: Option<TrackFit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackFit {
    pub matched: u32,
    pub total: u32,
    /// Files no track matched, which an import of this match leaves behind.
    pub extra_files: u32,
}

/// The matches an import skipped for, best first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchChoices {
    pub kind: MatchKind,
    pub candidates: Vec<MatchCandidate>,
    /// True when the last import failed because the files lacked artist/title tags for as-is import.
    #[serde(default)]
    pub missing_tags: bool,
    /// Names the import they are for, and goes back with the choice. None from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// How many files that import has, where the server knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<u32>,
}

const MAX_LABEL_BYTES: usize = 200;

/// Folder name for a download batch: `<label> [<first 8 alphanumerics of batch_id>]`,
/// safe on Windows and Unix file systems.
pub fn batch_folder(label: &str, batch_id: &str) -> String {
    let mut label: String = label
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    if label.len() > MAX_LABEL_BYTES {
        let mut end = MAX_LABEL_BYTES;
        while !label.is_char_boundary(end) {
            end -= 1;
        }
        label.truncate(end);
    }
    let label = label.trim_end_matches(['.', ' ']);
    let label = if label.is_empty() { "Download" } else { label };
    let short: String = batch_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    format!("{label} [{short}]")
}

/// How good a file's format is, on the one scale every backend scores on.
///
/// Lossless formats sit below `1.0` (e.g., `0.85` for FLAC) and never receive a lossy bitrate
/// bonus so backends keep headroom (`0.15`) to differentiate peers by free upload slots, upload
/// speed, and queue length without clamping every lossless file to `1.0`.
pub fn format_score(extension: &str, bitrate_kbps: Option<u32>) -> f64 {
    let ext = extension.trim().trim_start_matches('.').to_ascii_lowercase();
    match ext.as_str() {
        // Lossless formats: bitrate reflects audio complexity/bit-depth, not lossy quality.
        "flac" | "alac" | "ape" | "wv" | "wavpack" => return 0.85,
        "wav" | "aiff" | "aif" | "dsd" | "dsf" | "dff" | "pcm" => return 0.80,
        _ => {}
    }
    let mut score = match ext.as_str() {
        "m4a" | "aac" => 0.60,
        "ogg" => 0.57,
        "mp3" => 0.55,
        "wma" => 0.40,
        _ => 0.30,
    };
    if let Some(br) = bitrate_kbps {
        if br >= 320 {
            score += 0.15;
        } else if br >= 256 {
            score += 0.08;
        } else if br < 128 {
            score -= 0.30;
        }
    }
    score
}

/// Replace characters that are invalid in filenames with `_`.
/// Mirrors slskd's `ReplaceInvalidFileNameCharacters` on Windows hosts and,
/// since slskd sanitizes idempotently, produces names slskd will not alter
/// again on either OS. Used both to pre-sanitize the batch enqueue
/// `destination` and to predict where a backend placed a downloaded file.
pub fn sanitize_filename(name: &str) -> String {
    let invalid = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let mut result = String::with_capacity(name.len());
    for c in name.chars() {
        if invalid.contains(&c) || c == '\0' {
            result.push('_');
        } else {
            result.push(c);
        }
    }
    result
}

/// Sanitize like slskd running on a Unix host: only `/` and NUL are invalid.
/// slskd 0.26 sanitizes basenames with the host OS's invalid set, so a Linux
/// slskd keeps characters like `:` that [`sanitize_filename`] would replace;
/// path resolution has to try both candidates.
fn sanitize_filename_unix(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    for c in name.chars() {
        if c == '/' || c == '\0' {
            result.push('_');
        } else {
            result.push(c);
        }
    }
    result
}

/// The names a file whose remote basename is `remote_basename` may land under in its batch
/// folder: sanitized with the Windows-invalid set (slskd on Windows, and what Soulful's own
/// destinations use) or with the Unix set (slskd on Linux keeps characters like `:`), the first
/// one first. One name when they agree. A taken name lands as a `ticks_copy` of one of them.
pub fn landing_names(remote_basename: &str) -> Vec<String> {
    let windows = sanitize_filename(remote_basename);
    let unix = sanitize_filename_unix(remote_basename);
    if unix == windows {
        vec![windows]
    } else {
        vec![windows, unix]
    }
}

/// The copy slskd writes when `name` is taken: `<stem>_<ticks, 18 digits><ext>`.
pub fn ticks_copy(name: &str, ticks: u64) -> String {
    let (stem, ext) = stem_and_ext(name);
    format!("{stem}_{ticks:018}{ext}")
}

/// Whether `name` is a `ticks_copy` of `original`.
pub fn is_ticks_copy(name: &str, original: &str) -> bool {
    let (stem, ext) = stem_and_ext(original);
    !stem.is_empty()
        && name
            .strip_prefix(stem)
            .and_then(|rest| rest.strip_prefix('_'))
            .and_then(|rest| rest.strip_suffix(ext))
            .is_some_and(|ticks| ticks.len() == 18 && ticks.bytes().all(|b| b.is_ascii_digit()))
}

/// A file name's stem and its extension with the dot, as `Path::file_stem` and
/// `Path::extension` split it: a leading dot starts the stem, not an extension.
fn stem_and_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    }
}

/// .NET ticks (100 ns since 0001-01-01) at `at`, as slskd stamps a copy.
pub fn dotnet_ticks(at: std::time::SystemTime) -> u64 {
    const AT_UNIX_EPOCH: u64 = 621_355_968_000_000_000;
    let ticks = |d: std::time::Duration| (d.as_nanos() / 100) as u64;
    match at.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => AT_UNIX_EPOCH + ticks(after),
        Err(before) => AT_UNIX_EPOCH.saturating_sub(ticks(before.duration())),
    }
}

/// What the backend did with one file of an enqueue request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnqueueStatus {
    Enqueued,
    /// The backend already has an unfinished transfer of this file from this
    /// peer and did not start another one. The cause is the backend's own
    /// answer.
    AlreadyInFlight(Cause),
    /// One of the user's batches is already downloading this file into the
    /// requested folder, so it was not enqueued again. That batch shows its
    /// row.
    AlreadyRunning,
    Failed(Failure),
}

/// Response from queueing downloads
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedDownload {
    /// The backend's transfer id when `Enqueued`, else the remote filename.
    pub id: String,
    pub source: String,
    pub item: String,
    pub size: u64,
    pub status: EnqueueStatus,
}

/// How many files the server says something of in one answer.
pub const MAX_SENT_FILES: usize = 1000;

/// One file of an enqueue request, as the search named it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentFile {
    pub source: String,
    pub item: String,
}

/// What became of a file of an enqueue request, for a client that never got the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentFileState {
    /// The server was never asked for it.
    Unknown,
    /// Its backend did not answer yet.
    Undecided,
    /// It is on its way, or it was downloaded.
    Queued,
    /// Another batch of the user already downloads it.
    AlreadyRunning,
    /// Its backend already fetches it for somebody else than Soulbeet.
    AlreadyInFlight,
    /// It failed, and nothing goes on trying.
    Refused(Failure),
}

/// Wrapper for all download-related WebSocket events
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DownloadEvent {
    /// Standard download progress updates
    Progress(Vec<DownloadProgress>),
    /// The rows of every unfinished file, first on each socket opened with `snapshot=true` and
    /// again after the socket missed events. The client applies it with `apply_snapshot`.
    Snapshot(Vec<DownloadProgress>),
    /// A track moved to another peer. The client keys rows by remote path and
    /// every peer serves the track under its own, so a plain progress update
    /// would leave the abandoned transfer's row sitting next to the retry's.
    /// Failover rebinds one download rather than starting a second, and the
    /// panel has to show it that way.
    Replaced {
        previous_item: String,
        entry: Box<DownloadProgress>,
    },
    /// Auto-download lifecycle events (displayed inline on search rows, not in download panel)
    AutoDownload(AutoDownloadEvent),
    /// 1-tap Acquire & Play lifecycle events (`Acquiring -> Importing -> Indexing -> Ready`)
    /// used by clients to animate the `seam-light` sweep and start playback the instant
    /// Navidrome indexes the track.
    AcquireAndPlay(AcquireAndPlayEvent),
    /// Existing library import batch progress and item decision events.
    LibraryImport(Box<crate::library_import::LibraryImportEvent>),
    /// The server's build id, the first frame on a socket whose client asked
    /// for it. A bundle from another build may misread every event after it.
    Build(String),
    /// Initial handshake and post-lag reconciliation frame carrying the server build id,
    /// ephemeral process epoch, and the user's current monotonic domain revisions.
    Hello {
        build_id: String,
        server_epoch: String,
        revisions: DomainRevisions,
        /// Whether the server looks for an imported song in the library again when asked.
        #[serde(default)]
        checks_library: bool,
    },
    /// Monotonic domain invalidation event emitted whenever server-side state changes.
    DomainChanged {
        domain: StateDomain,
        rev: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curation_patch: Option<CurationPatch>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resource_id: Option<String>,
    },
    /// Live discovery generation progress pushed directly over WebSocket.
    DiscoveryProgress(Box<crate::navidrome::DiscoveryProgress>),
    /// Live Library Care artwork/lyrics backfill progress pushed over WebSocket.
    LibraryCareProgress(Box<crate::library_care::BackfillJobStatus>),
    /// Real-time user notification pushed over WebSocket (requires `events=true&notifications=true`).
    Notification {
        notification: Box<crate::notifications::UserNotificationDto>,
        rev: u64,
    },
}

/// Request payload for `POST /api/acquire-and-play`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcquireAndPlayRequest {
    pub artist: String,
    pub title: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub recording_mbid: Option<String>,
    #[serde(default)]
    pub release_mbid: Option<String>,
    #[serde(default)]
    pub duration_s: Option<u32>,
    /// Those of the catalog row, so that a song that waits can still be told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    /// Prefer fast secondary backends before falling back to archival P2P (Soulseek).
    #[serde(default = "default_prefer_fast")]
    pub prefer_fast: bool,
    /// Whether somebody waits to hear it. An app that does not say so yet may be waiting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_now: Option<bool>,
}

fn default_prefer_fast() -> bool {
    true
}

/// Initial response from `POST /api/acquire-and-play`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcquireAndPlayResponse {
    pub request_id: String,
    pub status: AcquireAndPlayInitialStatus,
}

/// Whether the requested track was already playable in Navidrome or entered acquisition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AcquireAndPlayInitialStatus {
    /// Already present in the caller's Navidrome library — play immediately without downloading.
    AlreadyOwned {
        navidrome_song_id: String,
        codec: Option<String>,
        is_lossy: bool,
    },
    /// Acquisition pipeline started; progress arrives over `/api/downloads/updates` as
    /// `DownloadEvent::AcquireAndPlay`.
    Started {
        batch_id: String,
        job_id: String,
        backend_ids: Vec<String>,
    },
}

/// Real-time stage progression for an in-flight Acquire & Play request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum AcquireAndPlayStage {
    /// Searching or transferring the file from a download backend.
    Acquiring {
        backend_id: String,
        backend_name: String,
        source: Option<String>,
        quality: Option<String>,
        /// The job it downloads as, told with its source. The one the request started with, or
        /// another when that one came to nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job_id: Option<String>,
    },
    /// Tagging and moving into the library via beets.
    Importing,
    /// Waiting for Navidrome to scan and expose the playable song ID.
    Indexing,
    /// Track is indexed and ready to stream from Navidrome.
    Ready {
        navidrome_song_id: Option<String>,
        codec: Option<String>,
        is_lossy: bool,
        already_owned: bool,
        backend_id: Option<String>,
    },
    /// Best candidate scored below the automatic threshold; prompt the user to pick a source.
    NeedsManualChoice {
        search_id: String,
        results: Vec<DownloadableGroup>,
        best_score: f64,
        threshold: f64,
    },
    /// Pipeline terminated with an error.
    Failed {
        #[serde(deserialize_with = "crate::failure::why_not_downloaded")]
        failure: Failure,
    },
}

/// WebSocket event pushed on the user's download channel during Acquire & Play.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcquireAndPlayEvent {
    pub request_id: String,
    pub artist: String,
    pub title: String,
    #[serde(default)]
    pub recording_mbid: Option<String>,
    pub stage: AcquireAndPlayStage,
}

/// Lifecycle state of an On-Keep background archival FLAC upgrade job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchivalUpgradeStatus {
    Queued,
    Searching,
    Downloading,
    Completed,
    SkippedAlreadyLossless,
    Failed,
}

impl ArchivalUpgradeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ArchivalUpgradeStatus::Queued => "queued",
            ArchivalUpgradeStatus::Searching => "searching",
            ArchivalUpgradeStatus::Downloading => "downloading",
            ArchivalUpgradeStatus::Completed => "completed",
            ArchivalUpgradeStatus::SkippedAlreadyLossless => "skipped_already_lossless",
            ArchivalUpgradeStatus::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "searching" => ArchivalUpgradeStatus::Searching,
            "downloading" => ArchivalUpgradeStatus::Downloading,
            "completed" => ArchivalUpgradeStatus::Completed,
            "skipped_already_lossless" => ArchivalUpgradeStatus::SkippedAlreadyLossless,
            "failed" => ArchivalUpgradeStatus::Failed,
            _ => ArchivalUpgradeStatus::Queued,
        }
    }
}

/// An On-Keep-only background archival FLAC upgrade job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchivalUpgradeJob {
    pub id: String,
    pub user_id: String,
    pub folder_id: String,
    pub navidrome_song_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub recording_mbid: Option<String>,
    pub original_codec: String,
    pub original_backend: String,
    #[serde(default)]
    pub original_duration_s: Option<u32>,
    pub trigger_reason: String,
    pub status: ArchivalUpgradeStatus,
    pub job_id: Option<String>,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Request to trigger an archival FLAC upgrade when a user explicitly keeps/stars a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerArchivalUpgradeRequest {
    pub navidrome_song_id: Option<String>,
    pub discovery_track_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub recording_mbid: Option<String>,
    pub folder_id: Option<String>,
    /// Reported codec of the kept track (e.g., "opus", "mp3", "flac"), when known.
    pub codec: Option<String>,
    /// Known duration of the kept track in seconds, when available.
    #[serde(default)]
    pub duration_s: Option<u32>,
    /// Reason that gated this upgrade (`"keep"`, `"star"`, `"promote"`, `"auto_upgrade"`, `"manual"`).
    pub trigger_reason: String,
}

/// Outcome of evaluating an On-Keep archival FLAC upgrade hook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ArchivalUpgradeOutcome {
    Enqueued { job: Box<ArchivalUpgradeJob> },
    AlreadyScheduled { upgrade_id: String },
    AlreadyLossless { codec: String },
    NotFastAcquired,
    /// Track is still a pending (unpromoted) discovery track, so it cannot be upgraded yet.
    SkippedNotKept,
    /// Track lacks a verified MusicBrainz recording ID or was imported as-is, so auto-upgrading
    /// could overwrite a bootleg, live cut, or custom edit with a studio release.
    SkippedUnmatched,
    /// User has automatic archival FLAC upgrades turned off in Settings.
    Disabled,
}

fn has_format_token(input: &str, tokens: &[&str]) -> bool {
    input
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .any(|tok| tokens.iter().any(|known| tok.eq_ignore_ascii_case(known)))
}

/// Returns `true` when an audio format/codec/extension label explicitly names a lossless
/// format (`flac`, `alac`, `wav`, `aiff`, `aif`, `ape`, `wv`, `wavpack`, `dsd`, `dsf`,
/// `dff`, `pcm`, `lossless`). Returns `false` for empty or unknown strings and avoids
/// substring false positives such as `"tape"` or `"wave"`.
pub fn is_lossless_format(codec_or_ext: &str) -> bool {
    const LOSSLESS_TOKENS: &[&str] = &[
        "flac", "alac", "wav", "aiff", "aif", "ape", "wv", "wavpack", "dsd", "dsf", "dff", "pcm",
        "lossless",
    ];
    has_format_token(codec_or_ext, LOSSLESS_TOKENS)
}

/// Returns `true` when an audio format/codec label explicitly names a lossy format
/// (and does not name a lossless codec). Returns `false` for empty or unknown strings
/// so unknown codecs are never blindly classified as lossy or lossless.
pub fn is_lossy_format(codec_or_quality: &str) -> bool {
    const LOSSY_TOKENS: &[&str] = &[
        "mp3", "opus", "ogg", "oga", "vorbis", "aac", "m4a", "m4b", "mp4", "wma", "mpc",
        "musepack", "ac3", "eac3", "mp2", "spx", "speex", "amr", "lossy",
    ];
    if is_lossless_format(codec_or_quality) {
        return false;
    }
    has_format_token(codec_or_quality, LOSSY_TOKENS)
}

/// Events from the auto-download pipeline, sent over WebSocket
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AutoDownloadEvent {
    /// Backend search started
    Searching {
        batch_id: String,
        query: String,
        backend_count: usize,
    },
    /// Results scored and ranked
    ScoringResults {
        batch_id: String,
        result_count: usize,
        best_score: f64,
    },
    /// Source selected for download
    PickedSource {
        batch_id: String,
        source: String,
        score: f64,
        quality: String,
        track_count: usize,
    },
    /// Download queued with the picked source
    Downloading { batch_id: String },
    /// No source was picked on its own, client should show manual source picker
    FallbackToManual {
        batch_id: String,
        /// The stored search `results` came from, which a pick names.
        #[serde(default)]
        search_id: String,
        results: Vec<DownloadableGroup>,
        best_score: f64,
        threshold: f64,
        #[serde(default)]
        reason: ManualReason,
    },
    /// Auto-download pipeline failed
    Failed {
        batch_id: String,
        #[serde(deserialize_with = "crate::failure::why_not_downloaded")]
        failure: Failure,
    },
}

impl AutoDownloadEvent {
    pub fn batch_id(&self) -> &str {
        match self {
            Self::Searching { batch_id, .. }
            | Self::ScoringResults { batch_id, .. }
            | Self::PickedSource { batch_id, .. }
            | Self::Downloading { batch_id }
            | Self::FallbackToManual { batch_id, .. }
            | Self::Failed { batch_id, .. } => batch_id,
        }
    }
}

/// Why an auto download left the pick to the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualReason {
    /// No source scores at the pick floor.
    #[default]
    NoConfidentMatch,
    /// Only groups of the lossy-only `backend` score at the floor, and the user is asked before
    /// lossy files are taken.
    LossyOnly { backend: String },
    /// An album search only found partial track coverage (`found` of `expected` tracks), so
    /// auto-download paused for manual source selection instead of downloading an incomplete album.
    IncompleteAlbum { found: u32, expected: u32 },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::{FailureCode, RetryAdvice, Stage};

    #[test]
    fn a_request_for_a_song_sent_before_it_said_who_waits_reads_and_stays_the_same() {
        let old = concat!(
            r#"{"artist":"Hollow Pines","title":"Tin Roof","album":null,"recording_mbid":null,"#,
            r#""release_mbid":null,"duration_s":200,"prefer_fast":false}"#,
        );
        let request: AcquireAndPlayRequest = serde_json::from_str(old).unwrap();
        assert_eq!(request.play_now, None);
        assert_eq!(serde_json::to_string(&request).unwrap(), old);
    }

    #[test]
    fn a_download_kept_by_the_previous_build_still_reads_and_stays_the_same() {
        let old = concat!(
            r#"{"album":null,"tracks":[{"id":"deezer:track:1","title":"Tin Roof","#,
            r#""artist":"Hollow Pines","album_id":null,"album_title":null,"release_date":null,"#,
            r#""duration":"3:20"}],"backend":null,"direct":null}"#,
        );
        let query: DownloadQuery = serde_json::from_str(old).unwrap();
        let song = &query.tracks[0];
        assert_eq!((&song.key, song.disc, song.position), (&None, None, None));
        assert_eq!(serde_json::to_string(&query).unwrap(), old);
    }

    #[test]
    fn a_fallback_says_why_and_one_sent_before_it_did_reads_as_no_confident_match() {
        let old = r#"{"FallbackToManual": {"batch_id": "b1", "results": [], "best_score": 0.4, "threshold": 0.7}}"#;
        let AutoDownloadEvent::FallbackToManual { reason, .. } = serde_json::from_str(old).unwrap()
        else {
            panic!("not a fallback");
        };
        assert_eq!(reason, ManualReason::NoConfidentMatch);
        assert_eq!(
            serde_json::to_value(ManualReason::NoConfidentMatch).unwrap(),
            serde_json::json!("no_confident_match")
        );
        let lossy = ManualReason::LossyOnly {
            backend: "ytdlp".into(),
        };
        let wire = serde_json::json!({"lossy_only": {"backend": "ytdlp"}});
        assert_eq!(serde_json::to_value(&lossy).unwrap(), wire);
        assert_eq!(serde_json::from_value::<ManualReason>(wire).unwrap(), lossy);
        let incomplete = ManualReason::IncompleteAlbum {
            found: 4,
            expected: 16,
        };
        let incomplete_wire = serde_json::json!({"incomplete_album": {"found": 4, "expected": 16}});
        assert_eq!(serde_json::to_value(&incomplete).unwrap(), incomplete_wire);
        assert_eq!(
            serde_json::from_value::<ManualReason>(incomplete_wire).unwrap(),
            incomplete
        );
    }

    fn row(item: &str, batch: Option<&str>, state: DownloadState) -> DownloadProgress {
        DownloadProgress {
            batch_id: batch.map(str::to_string),
            ..DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state)
        }
    }

    fn panel(rows: Vec<DownloadProgress>) -> std::collections::HashMap<String, DownloadProgress> {
        rows.into_iter()
            .map(|row| (row.item.clone(), row))
            .collect()
    }

    fn failure() -> Failure {
        Failure::new(
            FailureCode::ImportBeetsFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "stopped",
        )
    }

    fn job(answer: serde_json::Value) -> JobDiagnostics {
        serde_json::from_value(answer).unwrap()
    }

    #[test]
    fn a_missed_end_is_read_from_what_the_server_recorded() {
        let end = |state: &str| job(serde_json::json!({ "job_id": "j", "state": state })).end();
        for state in ["searching", "queued", "downloading", "importing"] {
            assert_eq!(end(state), Some(JobEnd::Running), "{state}");
        }
        assert_eq!(end("indexing"), Some(JobEnd::Running));
        assert_eq!(end("done"), Some(JobEnd::InLibrary));
        assert_eq!(end("needs_source_choice"), Some(JobEnd::NeedsSource));
        for state in ["needs_decision", "failed", "cancelled", "dismissed"] {
            assert_eq!(end(state), Some(JobEnd::Failed(None)), "{state}");
        }
        assert_eq!(end("of a newer server"), None);

        let failed = JobDiagnostics {
            failure: Some(failure()),
            ..job(serde_json::json!({ "job_id": "j", "state": "failed" }))
        };
        assert_eq!(failed.end(), Some(JobEnd::Failed(Some(failure()))));
    }

    #[test]
    fn a_song_that_was_missed_is_in_the_library_under_its_own_name() {
        let done = job(serde_json::json!({
            "job_id": "j",
            "state": "done",
            "attempts": [
                { "slot": 0, "attempt": 1, "source": "first", "outcome": "failed" },
                { "slot": 0, "attempt": 2, "source": "peer", "backend": "slskd", "outcome": "done" },
            ],
        }));
        let row = done.finished_row("AC/DC", "Night Prowler");
        assert!(row.is_history());
        assert_eq!(row.source, "peer");
        assert_eq!(row.job_id.as_deref(), Some("j"));
        let cards = transfer_cards([&row]);
        assert_eq!(cards[0].artist, "AC DC");
        assert_eq!(cards[0].title, "Night Prowler");
        assert_eq!(history_items(&cards), std::slice::from_ref(&row.item));

        let half_done = JobDiagnostics {
            failure: Some(failure()),
            ..done
        };
        let row = half_done.finished_row("Artist", "Title");
        assert!(!row.is_history());
        assert!(!row.is_missed(), "the library lists it");
    }

    #[test]
    fn a_song_whose_end_was_missed_and_that_the_library_does_not_show_can_be_looked_for() {
        let why = Failure::new(
            FailureCode::IndexNotFoundAfterScan,
            Stage::Index,
            RetryAdvice::NotRetryable,
            "",
        );
        let item = "Music/Highway/10 Night Prowler.flac";
        let missed = JobDiagnostics {
            failure: Some(why),
            ..job(serde_json::json!({
                "job_id": "j",
                "state": "failed",
                "attempts": [
                    { "slot": 0, "attempt": 1, "source": "peer", "item": item, "outcome": "done" },
                ],
            }))
        };
        let row = missed.finished_row("AC/DC", "Night Prowler");
        assert!(row.is_missed());
        let mut panel = std::collections::HashMap::from([(row.item.clone(), row)]);
        let look = LibraryLook {
            job_id: "j".into(),
            item: item.into(),
        };
        assert_eq!(begin_check(&mut panel, &[item.to_string()]), [look]);
    }

    #[test]
    fn a_request_is_out_of_sight_once_nothing_of_it_moves() {
        let moving = |state| DownloadProgress {
            job_id: Some("j".into()),
            ..row("a.flac", None, state)
        };
        let other = row("b.flac", None, DownloadState::InProgress);
        assert!(is_out_of_sight("j", []));
        assert!(is_out_of_sight("j", [&other]));
        let queued = moving(DownloadState::Queued);
        assert!(!is_out_of_sight("j", [&other, &queued]));
        let kept = moving(DownloadState::ImportSkipped);
        assert!(is_out_of_sight("j", [&kept]));
    }

    #[test]
    fn a_question_without_an_answer_is_asked_again_less_and_less_often() {
        let waits = [0, 1, 2, 3, 50].map(asks_again_after_ms);
        assert_eq!(waits, [5_000, 30_000, 60_000, 60_000, 60_000]);
    }

    #[test]
    fn a_row_says_which_album_it_was_asked_for_with_and_an_older_one_still_loads() {
        let album = AskedAlbum {
            artist: "Static Harbor".into(),
            title: "Glass Atlas".into(),
        };
        let asked = DownloadProgress {
            asked_album: Some(album.clone()),
            ..row("a", Some("b1"), DownloadState::Queued)
        };
        let mut wire = serde_json::to_value(&asked).unwrap();
        assert_eq!(
            serde_json::from_value::<DownloadProgress>(wire.clone()).unwrap(),
            asked
        );
        wire.as_object_mut().unwrap().remove("asked_album").unwrap();
        let older: DownloadProgress = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(older.asked_album, None);
        assert_eq!(serde_json::to_value(&older).unwrap(), wire);
    }

    #[test]
    fn only_all_songs_of_an_album_are_the_album() {
        let track = |title: &str| Track {
            id: title.into(),
            title: title.into(),
            artist: "Static Harbor".into(),
            album_id: None,
            album_title: None,
            release_date: None,
            duration: None,
            mbid: None,
            release_mbid: None,
            disc: None,
            key: None,
            position: None,
        };
        let album = |title: &str| Album {
            id: "a1".into(),
            title: title.into(),
            artist: "Static Harbor".into(),
            release_date: None,
            mbid: None,
            cover_url: None,
            release_types: None,
            first_release_date: None,
        };
        let known = DownloadQuery::new(vec![track("One"), track("Two")]).album(album("Glass Atlas"));
        let named = |album: Option<AskedAlbum>| album.map(|album| (album.artist, album.title));
        let whole = Some(("Static Harbor".to_string(), "Glass Atlas".to_string()));
        assert_eq!(named(known.whole_album(2)), whole);
        assert_eq!(named(known.whole_album(1)), None);
        let unknown = DownloadQuery::new(vec![]).album(album("Glass Atlas"));
        assert_eq!(named(unknown.whole_album(2)), whole);
        assert_eq!(named(unknown.whole_album(1)), None);
        assert_eq!(named(DownloadQuery::new(vec![track("One")]).whole_album(1)), None);
        let nameless = DownloadQuery::new(vec![]).album(album(" "));
        assert_eq!(named(nameless.whole_album(9)), None);
    }

    #[test]
    fn history_is_only_what_has_nothing_left_to_finish_decide_or_lose() {
        use DownloadState::*;
        let imported = |index| DownloadProgress {
            index,
            ..row("a", None, Imported)
        };
        let skipped = |skip| DownloadProgress {
            skip: Some(skip),
            ..row("a", None, ImportSkipped)
        };
        let owned = skipped(SkipKind::AlreadyInLibrary);
        let checked = |library_check| DownloadProgress {
            library_check: Some(library_check),
            ..imported(Some(IndexState::Failed(failure())))
        };
        let unneeded = DownloadProgress {
            library_check: Some(LibraryCheck::NotNeeded),
            ..imported(None)
        };
        for over in [
            unneeded.clone(),
            imported(Some(IndexState::Listed)),
            DownloadProgress {
                index: Some(IndexState::Listed),
                ..checked(LibraryCheck::Again { last: None })
            },
            owned.clone(),
            row("a", None, Cancelled),
        ] {
            assert!(over.is_history() && !over.can_dismiss(), "{over:?}");
            let kept = DownloadProgress {
                retryable: true,
                ..over
            };
            assert!(!kept.is_history() && !kept.can_dismiss(), "{kept:?}");
        }
        for unresolved in [
            row("a", None, Failed("peer offline".into())),
            skipped(SkipKind::NothingToImport),
            skipped(SkipKind::NoMatch { candidates: None }),
            row("a", None, ImportSkipped),
            unneeded.with_failure(failure()),
            imported(Some(IndexState::Listed)).with_failure(failure()),
            imported(Some(IndexState::Failed(failure()))),
            checked(LibraryCheck::Missed { at: Some(1) }),
            checked(LibraryCheck::Gone),
        ] {
            assert!(
                !unresolved.is_history() && unresolved.can_dismiss(),
                "{unresolved:?}"
            );
        }
        for moving in [
            row("a", None, Queued),
            row("a", None, InProgress),
            row("a", None, Completed),
            row("a", None, ImportQueued(1)),
            row("a", None, Importing),
            imported(Some(IndexState::Waiting)),
            imported(None),
            checked(LibraryCheck::Again { last: Some(1) }),
        ] {
            assert!(!moving.is_history() && !moving.can_dismiss(), "{moving:?}");
        }
    }

    #[test]
    fn clearing_takes_only_downloads_that_are_finished_as_a_whole() {
        use DownloadState::*;
        let listed = |item, batch| DownloadProgress {
            index: Some(IndexState::Listed),
            ..row(item, Some(batch), Imported)
        };
        let missed = DownloadProgress {
            index: Some(IndexState::Failed(failure())),
            ..row("missed", None, Imported)
        };
        let mut rows = panel(vec![
            listed("album/1", "b"),
            row("album/2", Some("b"), InProgress),
            row("single", None, Queued),
            listed("other/1", "c"),
            missed,
            row("unconfirmed", None, Imported),
        ]);
        let items = [
            "album/1",
            "single",
            "other/1",
            "missed",
            "unconfirmed",
            "missing",
        ];
        let items: Vec<String> = items.map(String::from).into();
        assert_eq!(clear_history(&mut rows, &items), 1);
        assert_eq!(rows.len(), 5);
        assert!(!rows.contains_key("other/1"));

        rows.insert("album/2".into(), listed("album/2", "b"));
        assert_eq!(clear_history(&mut rows, &items), 1);
        assert!(rows.contains_key("album/2") && !rows.contains_key("album/1"));
    }

    #[test]
    fn a_dismissed_row_is_one_with_nothing_kept() {
        let failed = row("a", None, DownloadState::Failed("peer offline".into()));
        let kept = DownloadProgress {
            retryable: true,
            ..failed.clone()
        };
        let mut rows = panel(vec![kept]);
        assert_eq!(dismiss_rows(&mut rows, &["a".into()]), 0);
        rows.insert("a".into(), failed);
        assert_eq!(dismiss_rows(&mut rows, &["a".into()]), 1);
        assert!(rows.is_empty());
    }

    #[test]
    fn a_discard_leaves_a_song_downloading_again() {
        let stopped = row("a", Some("album"), DownloadState::Cancelled);
        let again = row("b", None, DownloadState::InProgress);
        let mut rows = panel(vec![stopped, again]);
        let report = DiscardReport {
            items: vec!["a".into(), "b".into()],
            deleted: 2,
            left: vec![],
        };
        apply_discard(&mut rows, "a", &DiscardReply::Discarded(report));
        assert_eq!(rows.keys().collect::<Vec<_>>(), ["b"]);
    }

    /// Stats and file facts stored before a field was added still read.
    #[test]
    fn stored_stats_and_facts_missing_a_field_read_it_as_its_default() {
        let stats: SearchStats =
            serde_json::from_str(r#"{"query_text": "Kowloon Wake Up", "file_count": 23}"#).unwrap();
        assert_eq!(
            (stats.file_count, stats.not_audio, stats.below_floor),
            (23, 0, 0)
        );
        assert!(stats.retried_texts.is_empty() && stats.unanswered_note.is_none());
        let facts: FileFacts = serde_json::from_str(r#"{"extension": "flac"}"#).unwrap();
        assert_eq!(
            facts,
            FileFacts {
                extension: Some("flac".into()),
                ..FileFacts::default()
            }
        );
    }

    #[test]
    fn direct_query_and_spec_round_trip_and_preserve_legacy_wire_format() {
        let legacy: DownloadQuery =
            serde_json::from_str(r#"{"album":null,"tracks":[]}"#).unwrap();
        assert!(!legacy.is_direct());
        assert_eq!(legacy.direct, None);

        let direct = DownloadQuery::direct("Les Rallizes 77 Live", DirectSearchScope::Folders)
            .backend("airdcpp");
        assert!(direct.is_direct());
        let json = serde_json::to_string(&direct).unwrap();
        let parsed: DownloadQuery = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, direct);

        let legacy_spec: SearchSpec =
            serde_json::from_str(r#"{"album":null,"tracks":[]}"#).unwrap();
        assert_eq!(legacy_spec.direct_scope, None);

        let direct_spec = SearchSpec::direct("Les Rallizes 77 Live", DirectSearchScope::Files);
        assert_eq!(direct_spec.direct_scope, Some(DirectSearchScope::Files));
        assert_eq!(direct_spec.text.as_deref(), Some("Les Rallizes 77 Live"));
    }

    #[test]
    fn a_row_failed_with_a_failure_keeps_no_earlier_one() {
        let earlier = Failure::new(
            FailureCode::ImportNoMatch,
            Stage::Import,
            RetryAdvice::NeedsDecision,
            "beets found no matches.",
        );
        let now = Failure::new(
            FailureCode::ImportFilesGone,
            Stage::Import,
            RetryAdvice::NotRetryable,
            "The kept files are gone",
        );
        let kept = DownloadProgress {
            skip: Some(SkipKind::NoMatch { candidates: None }),
            ..DownloadProgress::queued("t-1".into(), "p".into(), "1.flac".into(), 4)
                .with_state(DownloadState::ImportSkipped)
                .with_failure(earlier)
        };
        let failed = kept.failed_with(now.clone());
        assert_eq!(
            (failed.state, failed.error, failed.failure, failed.skip),
            (
                DownloadState::Failed("The kept files are gone".into()),
                Some("The kept files are gone".into()),
                Some(now),
                None
            )
        );
    }

    #[test]
    fn a_query_that_names_a_metadata_provider_still_reads() {
        let old = serde_json::json!({"album": null, "tracks": [], "metadata_provider": "lastfm"});
        let q: DownloadQuery = serde_json::from_value(old).unwrap();
        assert_eq!(
            serde_json::to_value(&q).unwrap().get("metadata_provider"),
            None
        );
    }

    fn row_in(item: &str, state: DownloadState) -> DownloadProgress {
        DownloadProgress::queued(format!("t-{item}"), "p".into(), item.into(), 1).with_state(state)
    }

    #[test]
    fn only_a_row_the_server_still_moves_on_is_in_flight() {
        for state in [
            DownloadState::Queued,
            DownloadState::InProgress,
            DownloadState::Completed,
            DownloadState::ImportQueued(2),
            DownloadState::Importing,
        ] {
            assert!(row_in("a.flac", state.clone()).in_flight(), "{state:?}");
        }
        for state in [
            DownloadState::Imported,
            DownloadState::ImportSkipped,
            DownloadState::Failed("Per-track timeout".into()),
            DownloadState::Cancelled,
        ] {
            assert!(!row_in("a.flac", state.clone()).in_flight(), "{state:?}");
        }
        let imported = |index| DownloadProgress {
            index,
            ..row_in("a.flac", DownloadState::Imported)
        };
        assert!(imported(Some(IndexState::Waiting)).in_flight());
        assert!(!imported(Some(IndexState::Listed)).in_flight());
    }

    #[test]
    fn a_snapshot_replaces_the_rows_in_flight_and_keeps_the_rows_already_over() {
        let waiting = DownloadProgress {
            index: Some(IndexState::Waiting),
            ..row_in("waiting.flac", DownloadState::Imported)
        };
        let mut panel: std::collections::HashMap<String, DownloadProgress> = [
            // Ended while the socket missed its last row.
            row_in("ended.flac", DownloadState::InProgress),
            row_in("running.flac", DownloadState::InProgress),
            // Listed while the socket missed its last row.
            waiting,
            row_in(
                "failed.flac",
                DownloadState::Failed("Per-track timeout".into()),
            ),
            row_in("skipped.flac", DownloadState::ImportSkipped),
        ]
        .into_iter()
        .map(|row| (row.item.clone(), row))
        .collect();
        let running = DownloadProgress {
            percent: 60.0,
            ..row_in("running.flac", DownloadState::InProgress)
        };
        let new = row_in("new.flac", DownloadState::Queued);

        apply_snapshot(&mut panel, vec![running.clone(), new.clone()]);

        let mut items: Vec<&str> = panel.keys().map(String::as_str).collect();
        items.sort();
        assert_eq!(
            items,
            vec!["failed.flac", "new.flac", "running.flac", "skipped.flac"]
        );
        assert_eq!(panel["running.flac"], running);
        assert_eq!(panel["new.flac"], new);
    }

    #[test]
    fn a_snapshot_without_a_kept_download_takes_its_row_off() {
        let kept = |item: &str| DownloadProgress {
            retryable: true,
            ..row_in(item, DownloadState::ImportSkipped)
        };
        let of_job = |item: &str, slot| {
            let job = "job".into();
            // As a client gets it.
            let sent = serde_json::to_value(kept(item).with_job(JobSlot { job, slot }));
            serde_json::from_value::<DownloadProgress>(sent.unwrap()).unwrap()
        };
        let rows = [
            of_job("still kept.flac", 0),
            of_job("discarded elsewhere.flac", 1),
            // The server cannot list a row that belongs to no job.
            kept("without a job.flac"),
        ];
        let mut panel: std::collections::HashMap<_, _> =
            (rows.iter().cloned().map(|row| (row.item.clone(), row))).collect();
        apply_snapshot(&mut panel, vec![rows[0].clone()]);
        let mut items: Vec<&str> = panel.keys().map(String::as_str).collect();
        items.sort();
        assert_eq!(items, ["still kept.flac", "without a job.flac"]);
    }

    #[test]
    fn an_import_that_was_asked_for_is_not_asked_for_again_until_its_row_starts_over() {
        let kept = DownloadProgress {
            retryable: true,
            ..DownloadProgress::queued("1".into(), "peer".into(), "a.flac".into(), 1)
                .with_state(DownloadState::ImportSkipped)
        };
        let mut panel = std::collections::HashMap::from([(kept.item.clone(), kept.clone())]);
        assert!(begin_import(&mut panel, "a.flac"));
        assert!(!begin_import(&mut panel, "a.flac"));
        undo_import(&mut panel, "a.flac");
        assert!(begin_import(&mut panel, "a.flac"));
        // Reconnected: the row is as it was, and what became of the import is not known.
        apply_snapshot(&mut panel, vec![]);
        assert!(begin_import(&mut panel, "a.flac"));
        panel.insert(kept.item.clone(), kept);
        assert!(begin_import(&mut panel, "a.flac"));
        assert!(begin_import(&mut panel, "not on the list.flac"));
    }

    fn missed(item: &str, library_check: Option<LibraryCheck>) -> DownloadProgress {
        DownloadProgress {
            index: Some(IndexState::Failed(failure())),
            library_check,
            job_id: Some("j1".into()),
            ..row(item, None, DownloadState::Imported)
        }
    }

    const MISSED: Option<LibraryCheck> = Some(LibraryCheck::Missed { at: Some(3) });

    #[test]
    fn a_check_is_sent_once_and_only_for_songs_the_server_can_look_for() {
        let no_job = DownloadProgress {
            job_id: None,
            ..missed("no-job", MISSED)
        };
        let mut rows = panel(vec![
            missed("a", MISSED),
            missed("b", MISSED),
            missed("old-server", None),
            missed("gone", Some(LibraryCheck::Gone)),
            missed("running", Some(LibraryCheck::Again { last: None })),
            no_job,
            row("moving", None, DownloadState::InProgress),
        ]);
        let items: Vec<String> = rows.keys().cloned().chain(["missing".into()]).collect();
        let mut looks = begin_check(&mut rows, &items);
        looks.sort_by(|a, b| a.item.cmp(&b.item));
        let look = |item: &str| LibraryLook {
            job_id: "j1".into(),
            item: item.into(),
        };
        assert_eq!(looks, [look("a"), look("b")]);
        assert!(rows["a"].is_checking() && !rows["a"].can_dismiss());
        assert!(begin_check(&mut rows, &items).is_empty());

        undo_check(&mut rows, &looks);
        assert_eq!(rows["a"], missed("a", MISSED));
        assert_eq!(begin_check(&mut rows, &["a".into()]), [look("a")]);
    }

    #[test]
    fn the_answer_to_a_check_replaces_only_rows_nothing_newer_came_for() {
        let listed = |item| DownloadProgress {
            index: Some(IndexState::Listed),
            library_check: None,
            ..missed(item, None)
        };
        let again = |item| missed(item, Some(LibraryCheck::Again { last: Some(3) }));
        let mut rows = panel(["a", "b", "c", "d"].map(|item| missed(item, MISSED)).into());
        let items: Vec<String> = rows.keys().cloned().collect();
        begin_check(&mut rows, &items);
        // It was found before the answer came.
        rows.insert("b".into(), listed("b"));
        let answer = LibraryLookAnswer {
            rows: vec![again("a"), again("b"), listed("d"), again("not asked for")],
            gone: vec!["c".into(), "b".into()],
        };
        apply_check(&mut rows, answer);
        assert_eq!(rows["a"], again("a"));
        assert_eq!(rows["b"], listed("b"));
        assert_eq!(rows["c"], missed("c", Some(LibraryCheck::Gone)));
        assert_eq!(rows["d"], listed("d"));
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn a_song_that_was_looked_for_while_the_list_was_away_is_still_missed() {
        let sent = DownloadProgress {
            check_sent: true,
            ..missed("sent", MISSED)
        };
        let mut rows = panel(vec![
            missed("lost", Some(LibraryCheck::Again { last: Some(3) })),
            missed("running", Some(LibraryCheck::Again { last: Some(3) })),
            sent,
            row("unconfirmed", None, DownloadState::Imported),
        ]);
        let running = rows["running"].clone();
        apply_snapshot(&mut rows, vec![running.clone()]);
        assert_eq!(rows["lost"], missed("lost", MISSED));
        assert_eq!(rows["sent"], missed("sent", MISSED));
        assert_eq!(rows["running"], running);
        // The complete list of an older server had nothing more to say of it.
        assert!(!rows.contains_key("unconfirmed"));
    }

    #[test]
    fn only_a_server_that_looks_again_is_asked_for_the_songs_missed_before() {
        let mut rows = panel(vec![
            missed("a", None),
            missed("b", MISSED),
            missed("gone", Some(LibraryCheck::Gone)),
        ]);
        note_checks(&mut rows, true);
        assert!(rows["a"].can_check() && rows["b"].can_check());
        assert_eq!(rows["b"].library_check, MISSED);
        assert!(!rows["gone"].can_check());

        begin_check(&mut rows, &["a".into()]);
        note_checks(&mut rows, false);
        assert_eq!(rows["a"], missed("a", None));
        assert_eq!(rows["b"], missed("b", None));
        assert!(!rows["a"].can_check());
    }

    #[test]
    fn what_a_server_says_of_the_library_is_optional_both_ways() {
        let old = r#"{"Hello":{"build_id":"b","server_epoch":"e","revisions":{}}}"#;
        assert!(matches!(
            serde_json::from_str(old).unwrap(),
            DownloadEvent::Hello {
                checks_library: false,
                ..
            }
        ));
        let wire = serde_json::to_value(missed("a", MISSED)).unwrap();
        assert_eq!(
            wire["library_check"],
            serde_json::json!({"missed": {"at": 3}})
        );
        assert!(wire.get("check_sent").is_none());
        let plain = serde_json::to_value(row("a", None, DownloadState::Queued)).unwrap();
        assert!(plain.get("library_check").is_none());
    }

    #[test]
    fn rows_from_older_servers_deserialize() {
        let v = serde_json::json!({"id":"1","source":"p","item":"a.flac","size":1,"transferred":0,
            "state":"Queued","percent":0.0,"error":null});
        let row: DownloadProgress = serde_json::from_value(v).unwrap();
        assert_eq!(row.local_path, None);
        assert_eq!(row.import_output, None);
        assert_eq!(row.failure, None);
        assert_eq!(row.skip, None);
        assert!(!row.queued_at_source);
        assert_eq!(row.job, None);
        assert_eq!(row.index, None);
        assert_eq!(row.attempts, 0);
        assert_eq!(row.queue_position, None);
        let sent = serde_json::to_value(row.with_job(JobSlot {
            job: "j1".into(),
            slot: 0,
        }))
        .unwrap();
        assert!(sent.get("job").is_none(), "{sent}");
    }

    #[test]
    fn with_failure_writes_error_and_the_failed_payload_from_the_message() {
        let f = Failure::new(
            FailureCode::TransferNeverAppeared,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "Download never appeared in slskd",
        );
        let row = DownloadProgress::queued("1".into(), "p".into(), "a.flac".into(), 1)
            .with_state(DownloadState::Failed("old".into()))
            .with_failure(f.clone());
        assert_eq!(
            row.state,
            DownloadState::Failed("Download never appeared in slskd".into())
        );
        assert_eq!(
            row.error.as_deref(),
            Some("Download never appeared in slskd")
        );
        assert_eq!(row.failure, Some(f.clone()));
        let skipped = DownloadProgress::queued("1".into(), "p".into(), "a.flac".into(), 1)
            .with_state(DownloadState::ImportSkipped)
            .with_failure(f);
        assert_eq!(skipped.state, DownloadState::ImportSkipped);
    }

    #[test]
    fn without_failure_drops_the_failure_its_note_and_the_skip() {
        let f = Failure::new(
            FailureCode::ImportNoMatch,
            Stage::Import,
            RetryAdvice::NeedsDecision,
            "No close match",
        );
        let skipped = DownloadProgress {
            skip: Some(SkipKind::NoMatch { candidates: None }),
            ..DownloadProgress::queued("1".into(), "p".into(), "a.flac".into(), 1)
                .with_state(DownloadState::ImportSkipped)
                .with_failure(f)
        };
        let cleared = skipped.without_failure();
        assert_eq!(
            (&cleared.failure, cleared.skip, &cleared.error),
            (&None, None, &None)
        );

        let note = "Imported as-is (untagged)";
        let imported = DownloadProgress {
            error: Some(note.into()),
            ..DownloadProgress::queued("1".into(), "p".into(), "a.flac".into(), 1)
                .with_state(DownloadState::Imported)
        };
        assert_eq!(imported.without_failure().error.as_deref(), Some(note));
    }

    #[test]
    fn skip_kind_round_trips() {
        for (kind, wire) in [
            (
                SkipKind::NoMatch {
                    candidates: Some(2),
                },
                serde_json::json!({"no_match": {"candidates": 2}}),
            ),
            (
                SkipKind::NoMatch { candidates: None },
                serde_json::json!({"no_match": {"candidates": null}}),
            ),
            (
                SkipKind::AlreadyInLibrary,
                serde_json::json!("already_in_library"),
            ),
            (
                SkipKind::NothingToImport,
                serde_json::json!("nothing_to_import"),
            ),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), wire);
            assert_eq!(serde_json::from_value::<SkipKind>(wire).unwrap(), kind);
        }
    }

    #[test]
    fn import_queued_round_trips_and_sorts_between_completed_and_importing() {
        let s = DownloadState::ImportQueued(2);
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::json!({"ImportQueued":2})
        );
        assert!(DownloadState::Completed < DownloadState::ImportQueued(1));
        assert!(DownloadState::ImportQueued(1) < DownloadState::ImportQueued(3));
        assert!(DownloadState::ImportQueued(9) < DownloadState::Importing);
    }

    #[test]
    fn a_format_scores_lossless_with_headroom_and_lossy_below_lossless() {
        for (ext, bitrate, score) in [
            ("flac", None, 0.85),
            ("flac", Some(1411), 0.85),
            ("flac", Some(98), 0.85),
            ("FLAC", Some(956), 0.85),
            ("alac", Some(900), 0.85),
            ("ape", Some(1000), 0.85),
            ("wv", None, 0.85),
            ("wav", None, 0.80),
            ("wav", Some(1411), 0.80),
            ("aiff", Some(1411), 0.80),
            ("m4a", Some(320), 0.75),
            ("m4a", Some(256), 0.68),
            ("aac", None, 0.60),
            ("ogg", Some(160), 0.57),
            ("mp3", Some(320), 0.70),
            ("mp3", Some(256), 0.63),
            ("mp3", Some(192), 0.55),
            ("mp3", Some(96), 0.25),
            ("wma", None, 0.40),
            ("opus", None, 0.30),
        ] {
            assert!(
                (format_score(ext, bitrate) - score).abs() < 1e-12,
                "{ext} {bitrate:?}: got {}, expected {score}",
                format_score(ext, bitrate)
            );
        }
        // Lossless formats stay strictly below 1.0 so peer health signals are never clamped away,
        // and clearly above high-bitrate lossy formats.
        assert!(format_score("flac", Some(1411)) < 1.0);
        assert!(format_score("flac", Some(1411)) > format_score("mp3", Some(320)));
        assert!(format_score("wav", Some(1411)) > format_score("mp3", Some(320)));
    }

    #[test]
    fn downloadable_group_deserializes_legacy_json_without_expected_count() {
        let legacy = r#"{
            "source": "peer_a",
            "group_id": "Music/Album",
            "title": "Album",
            "artist": "Artist",
            "item_count": 4,
            "total_size": 1024,
            "items": [],
            "quality": "flac",
            "score": 0.5
        }"#;
        let parsed: DownloadableGroup = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.expected_count, None);
        assert_eq!(parsed.completeness(), None);

        let with_expected = DownloadableGroup {
            expected_count: Some(16),
            ..parsed
        };
        assert_eq!(with_expected.completeness(), Some(0.25));
    }

    #[test]
    fn landing_names_are_the_windows_and_the_unix_sanitized_name() {
        assert_eq!(landing_names("01 - Intro.flac"), vec!["01 - Intro.flac"]);
        assert_eq!(
            landing_names("AC: DC?.mp3"),
            vec!["AC_ DC_.mp3", "AC: DC?.mp3"]
        );
        assert_eq!(sanitize_filename("a/b\\c\0"), "a_b_c_");
        assert_eq!(sanitize_filename_unix("a/b\\c\0"), "a_b\\c_");
    }

    #[test]
    fn a_ticks_copy_is_read_back_as_a_copy_of_its_name_only() {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_790_000_000);
        let ticks = dotnet_ticks(at);
        assert_eq!(ticks, 621_355_968_000_000_000 + 17_900_000_000_000_000);
        for name in ["01.flac", "Track", "a.tar.gz", ".hidden"] {
            let copy = ticks_copy(name, ticks);
            assert!(is_ticks_copy(&copy, name), "{copy}");
            assert!(!is_ticks_copy(&copy, "02.flac"), "{copy}");
        }
        assert_eq!(ticks_copy("01.flac", ticks), "01_639255968000000000.flac");
        assert_eq!(ticks_copy("01.flac", 7), "01_000000000000000007.flac");
        for other in [
            "01_123.flac",
            "01_x.flac",
            "01_6392559680000000000.flac",
            "01.flac",
        ] {
            assert!(!is_ticks_copy(other, "01.flac"), "{other}");
        }
        assert_eq!(dotnet_ticks(std::time::UNIX_EPOCH), 621_355_968_000_000_000);
    }

    #[test]
    fn batch_folder_sanitizes_hostile_labels() {
        let id = "1f2e3d4c-aaaa-bbbb-cccc-ddddeeeeffff";
        assert_eq!(batch_folder("Blue Train", id), "Blue Train [1f2e3d4c]");
        assert_eq!(batch_folder("AC/DC: Live?", id), "AC_DC_ Live_ [1f2e3d4c]");
        assert_eq!(batch_folder("  dots... ", id), "dots [1f2e3d4c]");
        assert_eq!(batch_folder("tab\there\u{7}", id), "tab_here_ [1f2e3d4c]");
        assert_eq!(batch_folder("", id), "Download [1f2e3d4c]");
        let long = batch_folder(&"é".repeat(300), id);
        assert!(long.len() <= 200 + " [1f2e3d4c]".len());
        assert!(long.ends_with(" [1f2e3d4c]"));
        assert!(!long.contains('/'));
    }

    #[test]
    fn format_classification_uses_exact_tokens_and_rejects_unknown() {
        for lossless in [
            "flac",
            "FLAC",
            "FLAC 24/96",
            ".flac",
            "audio/flac",
            "alac",
            "m4a (ALAC)",
            "wav",
            "aiff",
            "aif",
            "ape",
            "wv",
            "wavpack",
            "dsd",
            "dsf",
            "dff",
            "pcm",
            "lossless",
        ] {
            assert!(is_lossless_format(lossless), "expected lossless: {lossless}");
            assert!(!is_lossy_format(lossless), "expected not lossy: {lossless}");
        }

        for lossy in [
            "mp3",
            "MP3 320",
            "320kbps MP3",
            "OPUS 160",
            "opus",
            "ogg",
            "vorbis",
            "aac",
            "m4a",
            "wma",
            "lossy",
        ] {
            assert!(!is_lossless_format(lossy), "expected not lossless: {lossy}");
            assert!(is_lossy_format(lossy), "expected lossy: {lossy}");
        }

        // Empty, unknown, and substring traps ("tape" contains "ape", "wave" contains "wav")
        // must be neither lossless nor lossy.
        for ambiguous in ["", "   ", "unknown", "UNKNOWN", "tape", "cassette tape", "wave", "synthwave"] {
            assert!(
                !is_lossless_format(ambiguous),
                "expected not lossless: {ambiguous:?}"
            );
            assert!(
                !is_lossy_format(ambiguous),
                "expected not lossy: {ambiguous:?}"
            );
        }
    }

    #[test]
    fn search_stats_deserializes_legacy_json_without_rejection_fields() {
        let legacy = r#"{
            "query_text": "Marrow Choir O Holy Night",
            "response_count": 4,
            "file_count": 9,
            "locked_file_count": 2,
            "not_audio": 1,
            "below_floor": 3,
            "retried_texts": [],
            "unanswered_note": null
        }"#;
        let parsed: SearchStats = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.query_text, "Marrow Choir O Holy Night");
        assert_eq!(parsed.response_count, 4);
        assert_eq!(parsed.file_count, 9);
        assert_eq!(parsed.locked_file_count, 2);
        assert_eq!(parsed.not_audio, 1);
        assert_eq!(parsed.below_floor, 3);
        assert!(parsed.rejection_counts.is_empty());
        assert!(parsed.top_rejected.is_empty());

        // Empty diagnostic fields are omitted when serialized.
        let serialized = serde_json::to_value(&parsed).unwrap();
        assert!(serialized.get("rejection_counts").is_none());
        assert!(serialized.get("top_rejected").is_none());
    }

    #[test]
    fn search_stats_bounds_top_rejected_to_five_closest_candidates() {
        let mut stats = SearchStats::default();
        for (i, score) in [0.15, 0.55, 0.42, 0.58, 0.20, 0.51, 0.49].into_iter().enumerate() {
            stats.record_rejection(
                format!("peer_{i}"),
                format!("track_{i}.flac"),
                Some(score),
                "below_threshold",
            );
        }
        stats.record_rejection("peer_locked", "3 locked files", None, "locked_only");

        assert_eq!(stats.rejection_counts.get("below_threshold"), Some(&7));
        assert_eq!(stats.rejection_counts.get("locked_only"), Some(&1));
        assert_eq!(stats.top_rejected.len(), MAX_TOP_REJECTED);
        let scores: Vec<Option<f32>> = stats.top_rejected.iter().map(|r| r.score).collect();
        assert_eq!(
            scores,
            vec![Some(0.58), Some(0.55), Some(0.51), Some(0.49), Some(0.42)]
        );
    }
}
