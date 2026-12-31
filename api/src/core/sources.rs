//! Download source search: one backend's search started and polled for a
//! user, the every-backend ranked search an auto-download runs, and the MCP
//! searches, stored in the ledger, run one at a time and read as candidates.

use crate::auth::{UserCtx, UserId};
use crate::core::{backend_unavailable, database_failure, metadata};
use crate::db::DB;
use crate::ledger::store::{self, StoredSearch};
use crate::ledger::{
    Ledger, NewSearch, SearchOutcome, SourceFilters, StoredSpec, LEDGER, SEARCH_KEPT_SECS,
};
use crate::models::user_settings::LossyFallback;
use crate::services::{
    download_backend, enabled_download_backends, BackendLookupError, Backends, Registry,
    DEFAULT_DOWNLOAD_BACKEND,
};
use dioxus::logger::tracing::{debug, warn};
use serde::Serialize;
use shared::backends::{delivery, BackendMeta, Delivery};
use shared::download::{
    DownloadQuery, DownloadableGroup, DownloadableItem, SearchPriority, SearchResult, SearchSpec,
    SearchState, SearchStats,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::metadata::{Album, Track};
use soulbeet::matching::diagnostics::{RejectionCollector, REASON_FORMAT_FILTERED};
use soulbeet::DownloadBackend;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// Maximum time to wait for search results from a single backend. A safety
/// net above the slskd client's own deadline, which cancels a search at 120
/// seconds and gives it 15 more to end.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(180);

/// Poll interval when waiting for search results.
const SEARCH_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// A backend an auto-download searches, by its id in the settings.
pub type Searched = (String, Arc<dyn DownloadBackend>);

/// The search does not exist or is another user's.
pub fn search_not_found() -> Failure {
    Failure::new(
        FailureCode::UnknownHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Search not found",
    )
}

/// The search was found, and is older than SEARCH_KEPT_SECS.
pub fn search_expired() -> Failure {
    Failure::new(
        FailureCode::ExpiredHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Search expired",
    )
}

/// `stored` when it exists and has not expired at `now`.
pub(crate) fn live_search(stored: Option<StoredSearch>, now: i64) -> Result<StoredSearch, Failure> {
    let stored = stored.ok_or_else(search_not_found)?;
    if stored.expires_at <= now {
        return Err(search_expired());
    }
    Ok(stored)
}

/// `ctx`'s search `id`, while it has not expired. Another user's search
/// reads like a missing one.
pub(crate) async fn owned_search(
    db: &SqlitePool,
    ctx: &UserCtx,
    id: &str,
) -> Result<StoredSearch, Failure> {
    let stored = store::search_of(db, id, &ctx.id())
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?;
    live_search(stored, chrono::Utc::now().timestamp())
}

/// Starts a search on the named backend, or the default one, for `query`
/// with its album's tracklist (or raw direct query when `query.direct` is set),
/// and records it in the ledger as `ctx`'s.
pub async fn start(ctx: &UserCtx, query: DownloadQuery) -> Result<String, Failure> {
    let mut query = query;

    // Stored by the id the backend is looked up by, so a poll finds it again.
    let backend_id = query
        .backend
        .clone()
        .unwrap_or_else(|| DEFAULT_DOWNLOAD_BACKEND.to_string());

    let spec = if let Some(ref direct) = query.direct {
        let trimmed = direct.query.trim();
        if trimmed.is_empty() || !trimmed.chars().any(char::is_alphanumeric) {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Direct search query must contain at least one letter or number",
            ));
        }
        if !shared::backends::supports_direct_search(&backend_id) {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::SourceSearch,
                RetryAdvice::NotRetryable,
                format!(
                    "{} does not support catalog-free direct search",
                    shared::backends::name(&backend_id)
                ),
            ));
        }
        SearchSpec::direct(trimmed.to_string(), direct.scope)
    } else {
        metadata::hydrate_album_tracks(&mut query).await?;
        SearchSpec::of(query.album.clone(), query.tracks.clone())
    };

    let backend = download_backend(Some(&backend_id))
        .await
        .map_err(|e| backend_unavailable(Stage::SourceSearch, &e))?;

    let search_id = backend
        .start_search(&spec)
        .await
        .map_err(|e| e.failure(Stage::SourceSearch, e.to_string()))?;
    LEDGER
        .record_search(NewSearch {
            id: search_id.clone(),
            user: ctx.id(),
            backend: Some(backend_id),
            query,
            spec: None,
        })
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?;
    Ok(search_id)
}

/// The state and groups of `ctx`'s search `search_id`, on the backend it
/// was started on. A search that ended stores its groups as its candidates.
pub async fn poll(ctx: &UserCtx, search_id: &str) -> Result<SearchResult, Failure> {
    let stored = owned_search(&DB, ctx, search_id).await?;
    let backend = download_backend(stored.backend.as_deref())
        .await
        .map_err(|e| backend_unavailable(Stage::SourceSearch, &e))?;

    let result = backend
        .poll_search(search_id)
        .await
        .map_err(|e| e.failure(Stage::SourceSearch, e.to_string()))?;
    if result.state != SearchState::InProgress {
        LEDGER
            .store_candidates(search_id, result.groups.clone())
            .await
            .map_err(|e| database_failure(Stage::SourceSearch, e))?;
    }
    Ok(result)
}

/// How one backend's search ended.
enum SearchStop {
    /// The backend finished the search, having read what `stats` says.
    Finished { stats: SearchStats },
    /// SEARCH_TIMEOUT passed before the backend finished.
    TimedOut,
    /// Starting or polling the search failed.
    Failed(Failure),
}

/// One backend's search for `spec`, `id` naming it in the logs: the groups it
/// found and how it ended.
async fn search_backend(
    id: &str,
    backend: &Arc<dyn DownloadBackend>,
    spec: &SearchSpec,
) -> (Vec<DownloadableGroup>, SearchStop) {
    match start_backend_search(id, backend, spec).await {
        Ok(search_id) => poll_backend_search(id, backend, &search_id).await,
        Err(stop) => (Vec::new(), stop),
    }
}

/// Starts one backend's search for `spec`: the backend's id of it, or how it
/// ended when the backend refused it.
async fn start_backend_search(
    id: &str,
    backend: &Arc<dyn DownloadBackend>,
    spec: &SearchSpec,
) -> Result<String, SearchStop> {
    backend.start_search(spec).await.map_err(|e| {
        warn!("Backend {} search start failed: {}", id, e);
        SearchStop::Failed(e.failure(Stage::SourceSearch, e.to_string()))
    })
}

/// Polls the backend's search `search_id` until it ends: the groups it found
/// and how it ended. A search still running at SEARCH_TIMEOUT is stopped at
/// the backend, so it spends no more requests on results nobody reads.
async fn poll_backend_search(
    id: &str,
    backend: &Arc<dyn DownloadBackend>,
    search_id: &str,
) -> (Vec<DownloadableGroup>, SearchStop) {
    // Poll until results are ready or timeout. A backend may send
    // groups while the search is in progress, so keep the latest
    // non-empty batch. slskd sends its groups only in the completing
    // poll.
    let deadline = tokio::time::Instant::now() + SEARCH_TIMEOUT;
    let mut latest_groups = Vec::<DownloadableGroup>::new();
    loop {
        if tokio::time::Instant::now() >= deadline {
            warn!("Backend {} search timed out", id);
            stop_at_backend(backend, search_id).await;
            return (latest_groups, SearchStop::TimedOut);
        }
        tokio::time::sleep(SEARCH_POLL_INTERVAL).await;

        match backend.poll_search(search_id).await {
            Ok(result) => match result.state {
                SearchState::Completed | SearchState::TimedOut => {
                    if !result.groups.is_empty() {
                        latest_groups = result.groups;
                    }
                    let stop = SearchStop::Finished {
                        stats: result.stats,
                    };
                    return (latest_groups, stop);
                }
                SearchState::InProgress => {
                    if !result.groups.is_empty() {
                        latest_groups = result.groups;
                    }
                }
            },
            Err(e) => {
                warn!("Backend {} poll error: {}", id, e);
                let stop = SearchStop::Failed(e.failure(Stage::SourceSearch, e.to_string()));
                return (latest_groups, stop);
            }
        }
    }
}

/// Why a search of `first` and `rest` found nothing: when any backend
/// finished, an empty search, with what the backend says of a search no
/// source answered, or one whose files were all scored out when its
/// responses held files; else a timeout when any timed out, else the first
/// backend's own failure.
fn no_results_failure(first: &SearchStop, rest: &[SearchStop]) -> Failure {
    const MESSAGE: &str = "No results found";
    let rank = |stop: &SearchStop| match stop {
        SearchStop::Finished { .. } => 2,
        SearchStop::TimedOut => 1,
        SearchStop::Failed(_) => 0,
    };
    // The earliest of the highest rank.
    let stop = rest
        .iter()
        .fold(first, |best, s| if rank(s) > rank(best) { s } else { best });
    match stop {
        SearchStop::Finished {
            stats: SearchStats {
                file_count: 1.., ..
            },
        } => Failure::new(
            FailureCode::SearchAllFiltered,
            Stage::SourceSearch,
            RetryAdvice::OtherQuery,
            MESSAGE,
        ),
        SearchStop::Finished {
            stats:
                SearchStats {
                    file_count: 0,
                    unanswered_note,
                    ..
                },
        } => Failure::new(
            FailureCode::SearchNoResults,
            Stage::SourceSearch,
            RetryAdvice::OtherQuery,
            match unanswered_note {
                Some(note) => format!("{MESSAGE}. {note}"),
                None => MESSAGE.to_string(),
            },
        ),
        SearchStop::TimedOut => Failure::new(
            FailureCode::SearchTimeout,
            Stage::SourceSearch,
            RetryAdvice::SameSourceLater,
            MESSAGE,
        ),
        SearchStop::Failed(f) => f.clone().with_message(MESSAGE),
    }
}

/// No backend was available, `e` saying why the first lookup failed.
fn no_backends(e: &BackendLookupError) -> Failure {
    e.failure(Stage::SourceSearch, "No download backends available")
}

/// The backends an auto-download searches, by tier.
pub struct Usable {
    /// The backends that deliver files as found, the default one first: searched first.
    pub primary: Vec<Searched>,
    /// The backends whose files are lossy only: searched only when no primary group would be
    /// picked. Empty for a user who never takes lossy files.
    pub last_resort: Vec<Searched>,
    /// What the user takes from the last resort.
    pub lossy: LossyFallback,
}

/// The enabled backends in registry order, respecting the user's lossy fallback choice.
pub async fn usable_backends(lossy: LossyFallback) -> Result<Usable, Failure> {
    usable_from(&Registry, &enabled_download_backends().await, lossy).await
}

/// `usable_backends` of the backends `enabled` lists, looked up in `backends`, each in the tier
/// its delivery puts it in. One turned off since the list was read is left out quietly: being
/// off is no fault. A lossy-only backend is not looked up for a user who never takes its files.
pub(crate) async fn usable_from(
    backends: &dyn Backends,
    enabled: &[&BackendMeta],
    lossy: LossyFallback,
) -> Result<Usable, Failure> {
    let mut usable = Usable {
        primary: Vec::new(),
        last_resort: Vec::new(),
        lossy,
    };
    let mut first_failure = None;
    for meta in enabled {
        let Some(tier) = usable.tier(meta.delivery) else {
            continue;
        };
        match backends.get(meta.id).await {
            Ok(b) => tier.push((meta.id.to_string(), b)),
            Err(e @ BackendLookupError::Disabled(_)) => {
                debug!("Backend {} skipped: {}", meta.id, e)
            }
            Err(e) => {
                warn!("Backend {} unavailable for auto-download: {}", meta.id, e);
                first_failure.get_or_insert(e);
            }
        }
    }
    if !usable.primary.is_empty() || !usable.last_resort.is_empty() {
        return Ok(usable);
    }
    if let Some(e) = first_failure {
        return Err(no_backends(&e));
    }
    Err(Failure::new(
        FailureCode::BackendNotConfigured,
        Stage::SourceSearch,
        RetryAdvice::NeedsUser,
        "No enabled download source matches your audio preferences.",
    )
    .with_user_action(shared::failure::UserAction::new(
        shared::failure::UserActionCode::ConfigureBackend,
        "Choose a download source",
        crate::services::SWITCHES_AT,
    )))
}

impl Usable {
    /// The tier of backends that deliver `delivery`; None for lossy-only backends when the user
    /// never takes their files.
    fn tier(&mut self, delivery: Delivery) -> Option<&mut Vec<Searched>> {
        match delivery {
            Delivery::AsFound => Some(&mut self.primary),
            Delivery::LossyOnly if self.lossy == LossyFallback::Never => None,
            Delivery::LossyOnly => Some(&mut self.last_resort),
        }
    }
}

/// What a search of some backends found, and how each backend's search ended.
#[derive(Default)]
pub(crate) struct Found {
    /// Each tier best first, a later tier after every group of an earlier one.
    pub groups: Vec<DownloadableGroup>,
    stops: Vec<SearchStop>,
}

impl Found {
    /// `later`'s groups after every one found so far.
    pub(crate) fn then(mut self, later: Found) -> Found {
        self.groups.extend(later.groups);
        self.stops.extend(later.stops);
        self
    }

    /// Merged stats across all backends that finished; None when none finished.
    pub(crate) fn stats(&self) -> Option<SearchStats> {
        let mut merged: Option<SearchStats> = None;
        for stop in &self.stops {
            if let SearchStop::Finished { stats } = stop {
                match &mut merged {
                    Some(acc) => acc.merge(stats),
                    None => merged = Some(stats.clone()),
                }
            }
        }
        merged
    }

    /// Why nothing was found: the failure the stops give, the first backend's first.
    pub(crate) fn failure(&self) -> Failure {
        match self.stops.split_first() {
            Some((first, rest)) => no_results_failure(first, rest),
            None => Failure::new(
                FailureCode::SearchNoResults,
                Stage::SourceSearch,
                RetryAdvice::OtherQuery,
                "No results found",
            ),
        }
    }
}

/// Searches every backend of `tier` at once with `SearchPriority::Interactive`:
/// all groups found, best score first.
pub(crate) async fn search_tier(
    tier: &[Searched],
    album: Option<&Album>,
    tracks: &[Track],
) -> Found {
    search_tier_with_priority(tier, album, tracks, SearchPriority::Interactive).await
}

/// Searches every backend of `tier` at once using `priority`: all groups found, best score first.
pub(crate) async fn search_tier_with_priority(
    tier: &[Searched],
    album: Option<&Album>,
    tracks: &[Track],
    priority: SearchPriority,
) -> Found {
    let spec = SearchSpec::of(album.cloned(), tracks.to_vec()).with_priority(priority);
    let results = futures::future::join_all(
        tier.iter()
            .map(|(id, backend)| search_backend(id, backend, &spec)),
    )
    .await;
    let (groups, stops): (Vec<_>, Vec<_>) = results.into_iter().unzip();
    let mut groups: Vec<DownloadableGroup> = groups.into_iter().flatten().collect();
    best_first(&mut groups);
    Found { groups, stops }
}

/// Filter the whole ranked list, including retry sources. A preference-only
/// rejection must not count towards suppressing future searches for this song.
pub(crate) async fn search_discovery(
    searched: &Searched,
    tracks: &[Track],
    skip_live_recordings: bool,
) -> (Found, bool) {
    use shared::live::{is_live_file, is_live_recording};
    use soulbeet::matching::diagnostics::REASON_LIVE_RECORDING;

    let mut spec = SearchSpec::of(None, tracks.to_vec()).with_priority(SearchPriority::Background);
    spec.skip_live_recordings = skip_live_recordings;
    let (mut groups, stop) = search_backend(&searched.0, &searched.1, &spec).await;
    let mut skipped_live = false;
    if skip_live_recordings {
        skipped_live = matches!(
            &stop,
            SearchStop::Finished { stats } if stats.rejection_counts.contains_key(REASON_LIVE_RECORDING)
        );
        // slskd can reject paths before ranking. Other backends may only
        // provide the album or version in their returned group and item names.
        groups.retain_mut(|group| {
            let group_title_is_live = is_live_recording("", Some(&group.title), None);
            group.items.retain(|item| {
                let artist = tracks.first().map_or(item.artist.as_str(), |t| &t.artist);
                let live_album = group_title_is_live
                    && !group.title.trim().eq_ignore_ascii_case(artist.trim());
                let item_album = (!item.album.trim().eq_ignore_ascii_case(artist.trim()))
                    .then_some(item.album.as_str());
                let live = live_album
                    || is_live_recording(&item.title, item_album, None)
                    || is_live_file(&item.id, artist);
                skipped_live |= live;
                !live
            });
            group.item_count = group.items.len();
            !group.items.is_empty()
        });
    }
    best_first(&mut groups);
    (
        Found {
            groups,
            stops: vec![stop],
        },
        skipped_live,
    )
}

/// Sorts `groups` by score, best first, keeping the order of equal ones.
fn best_first(groups: &mut [DownloadableGroup]) {
    groups.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// D5: a source whose transfers failed this many times in the last 24 hours is flagged.
pub const FLAGGED_FAILURES: u32 = 3;

/// How far back a source's failed transfers count (D5).
pub const RECENT_FAILURES_SECS: i64 = 24 * 60 * 60;

/// How long find_sources waits for its search inside the call (design 11.4).
pub const FIND_WAIT: Duration = Duration::from_secs(45);

/// The most `find_sources` searches one user may have waiting for the turn; `start_find` past
/// it starts none.
pub const FINDS_WAITING_PER_USER: usize = 3;

/// A search with groups none of which `view` keeps. find_sources and the job runner both
/// answer it.
pub fn no_candidate_passed() -> Failure {
    Failure::new(
        FailureCode::SearchAllFiltered,
        Stage::SourceSearch,
        RetryAdvice::OtherQuery,
        "No candidate passed the filters",
    )
}

/// D9: a job's search stopped before it ran, because the job was cancelled.
pub fn search_stopped() -> Failure {
    Failure::new(
        FailureCode::SearchStopped,
        Stage::SourceSearch,
        RetryAdvice::NotRetryable,
        "The search was stopped because its job was cancelled",
    )
}

/// A stored search that no task runs any more: Soulful restarted while it ran.
pub fn server_restarted_search() -> Failure {
    Failure::new(
        FailureCode::ServerRestarted,
        Stage::SourceSearch,
        RetryAdvice::SameSourceLater,
        "Soulbeet restarted while this search ran",
    )
}

/// Where a stored search is.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchProgress {
    Running,
    /// Its groups, best first, and what it read when the backend finished it (None for groups
    /// found before a timeout or a failed poll, and for a web UI search, which stores none).
    Done(Vec<DownloadableGroup>, Option<SearchStats>),
    /// Why it found nothing, and what it read when the backend finished it.
    Failed(Failure, Option<SearchStats>),
}

impl SearchProgress {
    /// A stored search with neither candidates nor a failure is running.
    pub fn of(stored: &StoredSearch) -> SearchProgress {
        match (&stored.candidates, &stored.failure) {
            (Some(groups), _) => SearchProgress::Done(groups.clone(), stored.stats.clone()),
            (None, Some(failure)) => SearchProgress::Failed(failure.clone(), stored.stats.clone()),
            (None, None) => SearchProgress::Running,
        }
    }

    fn of_outcome(outcome: &SearchOutcome) -> SearchProgress {
        match outcome {
            Ok((groups, stats)) => SearchProgress::Done(groups.clone(), stats.clone()),
            Err((failure, stats)) => SearchProgress::Failed(failure.clone(), stats.clone()),
        }
    }
}

/// Who a stored search runs for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchFor {
    /// A `find_sources` call.
    Find,
    /// An MCP job's runner.
    Job,
}

/// A stored search a task of this process runs.
struct Run {
    id: String,
    user: UserId,
    purpose: SearchFor,
    holds_turn: bool,
    /// Backend search IDs and handles once the task started them.
    started: Vec<(String, Arc<dyn DownloadBackend>)>,
    /// `Searches::stop` asked for it: it never takes the turn, or is stopped at the backend.
    stop: bool,
}

/// The searches in line, and the ids stopped before a task ran them.
#[derive(Default)]
struct Line {
    /// In arrival order: the first holds the turn once its task took it, the rest wait.
    runs: Vec<Run>,
    /// Ids `Searches::stop` named while no task ran them, with when (unix seconds): a task that
    /// starts one of them afterwards stores it stopped without searching.
    stops: HashMap<String, i64>,
}

/// The MCP searches: one at a time, every MCP search holding the turn while it runs (design
/// 11.5). The server has one, in `Acquire`; each test makes its own. Web UI searches do not wait
/// for it.
#[derive(Default)]
pub struct Searches {
    line: Mutex<Line>,
    /// Notified when a search leaves or is stopped, so the next one takes the turn and a stopped
    /// one stops waiting for it.
    left: Notify,
}

impl Searches {
    /// Whether a task of this process runs stored search `id` now (start_stored registers it for
    /// the task's life). A stored search that reads Running and is not running here was cut off
    /// by a restart.
    pub fn runs(&self, id: &str) -> bool {
        self.line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .runs
            .iter()
            .any(|run| run.id == id)
    }

    /// Waits until no task of this process runs stored search `id`: its task stored how it
    /// ended, or could not.
    pub async fn until_left(&self, id: &str) {
        loop {
            let left = self.left.notified();
            tokio::pin!(left);
            // Registered before the look, so a search leaving after it still wakes this one.
            left.as_mut().enable();
            if !self.runs(id) {
                return;
            }
            left.await;
        }
    }

    /// The searches holding or waiting for the turn before search `id`; None once it holds the
    /// turn, and for a search no task runs.
    pub fn ahead_of(&self, id: &str) -> Option<usize> {
        let line = self
            .line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let place = line.runs.iter().position(|run| run.id == id)?;
        (!line.runs[place].holds_turn).then_some(place)
    }

    /// The ids of `user`'s `find_sources` searches waiting for the turn, in arrival order.
    pub fn waiting_finds(&self, user: &UserId) -> Vec<String> {
        waiting_finds_in(
            &self
                .line
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .runs,
            user,
        )
    }

    /// The backend's id of stored search `id`, once its task started it at the backend.
    #[cfg(test)]
    pub fn backend_search(&self, id: &str) -> Option<String> {
        let line = self
            .line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        line.runs
            .iter()
            .find(|run| run.id == id)
            .and_then(|run| run.started.first().map(|(search, _)| search.clone()))
    }

    /// D9: stops search `id` of a cancelled job when it is the job's own. One waiting for the
    /// turn never starts and is stored failed with `search_stopped`; one running is stopped at
    /// the backend and keeps what it found. A find_sources search the job reads (new_search with
    /// its search_id) is its caller's and runs on. For an id no task runs, it leaves a stop mark
    /// only when the search is not `recorded` yet (new_search records it after the job's write):
    /// the mark is taken under the lock `start_stored` registers with, so the task that starts
    /// that id afterwards stores it stopped without searching. A recorded search no task runs has
    /// ended, or a restart cut it off: nothing runs it again for a cancelled job. Marks older than
    /// SEARCH_KEPT_SECS are dropped when one is added. True when it stopped a task's search.
    pub async fn stop_job_search(&self, id: &str, recorded: bool) -> bool {
        let started = {
            let mut line = self
            .line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
            match line.runs.iter_mut().find(|run| run.id == id) {
                Some(run) if run.purpose == SearchFor::Job => {
                    run.stop = true;
                    run.started.clone()
                }
                Some(_) => return false,
                None => {
                    if !recorded {
                        let now = chrono::Utc::now().timestamp();
                        line.stops.retain(|_, at| *at > now - SEARCH_KEPT_SECS);
                        line.stops.insert(id.to_string(), now);
                    }
                    return false;
                }
            }
        };
        // A search waiting for the turn looks again, and leaves.
        self.left.notify_waiters();
        // One still starting is stopped by its task once the backend named it (`started`).
        for (search, backend) in started {
            stop_at_backend(&backend, &search).await;
        }
        true
    }

    /// Puts a job's search `id` in line; it leaves when the returned place is dropped.
    fn enter(self: &Arc<Self>, id: &str, user: UserId) -> Place {
        self.push(
            &mut self
                .line
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            id,
            user,
            SearchFor::Job,
        )
    }

    /// Puts `user`'s find_sources search `id` in line, unless `user` already has
    /// FINDS_WAITING_PER_USER waiting: then their ids. Counted and entered under one lock, so
    /// calls made together never pass the bound together.
    fn enter_find(self: &Arc<Self>, id: &str, user: UserId) -> Result<Place, Vec<String>> {
        let mut line = self
            .line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let waiting = waiting_finds_in(&line.runs, &user);
        if waiting.len() >= FINDS_WAITING_PER_USER {
            return Err(waiting);
        }
        Ok(self.push(&mut line, id, user, SearchFor::Find))
    }

    fn push(
        self: &Arc<Self>,
        line: &mut Line,
        id: &str,
        user: UserId,
        purpose: SearchFor,
    ) -> Place {
        let stop = line.stops.remove(id).is_some();
        line.runs.push(Run {
            id: id.to_string(),
            user,
            purpose,
            holds_turn: false,
            started: Vec::new(),
            stop,
        });
        Place {
            searches: self.clone(),
            id: id.to_string(),
        }
    }

    /// Waits until search `id` is first in line, and takes the turn: true then, false once it is
    /// stopped before.
    async fn take_turn(&self, id: &str) -> bool {
        loop {
            let left = self.left.notified();
            tokio::pin!(left);
            // Registered before the look, so a search leaving after it still wakes this one.
            left.as_mut().enable();
            {
                let mut line = self
                    .line
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if line.runs.iter().any(|run| run.id == id && run.stop) {
                    return false;
                }
                if let Some(first) = line.runs.first_mut() {
                    if first.id == id {
                        first.holds_turn = true;
                        return true;
                    }
                }
            }
            left.await;
        }
    }

    /// The backend started search `id` as `backend_search`: whether it was stopped meanwhile, so
    /// its task stops it at the backend now.
    fn started(&self, id: &str, backend_search: &str, backend: &Arc<dyn DownloadBackend>) -> bool {
        let mut line = self
            .line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match line.runs.iter_mut().find(|run| run.id == id) {
            Some(run) => {
                run.started
                    .push((backend_search.to_string(), backend.clone()));
                run.stop
            }
            None => false,
        }
    }

    fn is_stopped(&self, id: &str) -> bool {
        self.line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .runs
            .iter()
            .any(|run| run.id == id && run.stop)
    }

    /// Takes the turn with a search of its own until the returned place is dropped, so searches
    /// started meanwhile wait for it.
    #[cfg(test)]
    pub(crate) async fn hold_turn_for_test(self: &Arc<Self>) -> Place {
        let id = uuid::Uuid::new_v4().to_string();
        let place = self.enter(&id, UserId::new("tester"));
        self.take_turn(&id).await;
        place
    }
}

/// Asks the backend to stop its search `search`; a refusal is logged, the search then running to
/// its own end.
async fn stop_at_backend(backend: &Arc<dyn DownloadBackend>, search: &str) {
    if let Err(e) = backend.stop_search(search).await {
        warn!("Could not stop search {search} at the backend: {e}");
    }
}

fn waiting_finds_in(runs: &[Run], user: &UserId) -> Vec<String> {
    runs.iter()
        .filter(|run| &run.user == user && run.purpose == SearchFor::Find && !run.holds_turn)
        .map(|run| run.id.clone())
        .collect()
}

/// A search's place in `Searches`, given up when dropped (its task ended, however it ended).
pub(crate) struct Place {
    searches: Arc<Searches>,
    id: String,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut line = self
            .searches
            .line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(place) = line.runs.iter().position(|run| run.id == self.id) {
            line.runs.remove(place);
        }
        drop(line);
        self.searches.left.notify_waiters();
    }
}

/// A stored search for `start_stored` to run.
pub struct SearchRun {
    pub id: String,
    /// The album and tracks searched for and scored against.
    pub query: DownloadQuery,
    pub spec: StoredSpec,
}

/// Why `start_find` started no search.
#[derive(Debug)]
pub enum FindRefused {
    /// The user already has FINDS_WAITING_PER_USER find_sources searches waiting for the turn:
    /// their ids, in arrival order. Nothing was written.
    TooManyWaiting(Vec<String>),
    /// Recording the search failed.
    Failed(Failure),
}

/// Records a job's search `run.id` for `ctx` across `usable` backends and runs it in its own task
/// once it holds the turn, trying `usable.primary` first and falling back to `usable.last_resort`
/// only when no primary group passes `run.spec.filters`, `excluded`, and `failures` with score at
/// least `min_score` (and `lossless_only` is false).
#[allow(clippy::too_many_arguments)]
pub async fn start_stored_multi(
    searches: &Arc<Searches>,
    ledger: &Ledger,
    ctx: &UserCtx,
    usable: Usable,
    run: SearchRun,
    min_score: f64,
    excluded: Vec<String>,
    failures: HashMap<String, u32>,
) -> Result<JoinHandle<SearchProgress>, Failure> {
    let place = searches.enter(&run.id, ctx.id());
    run_usable_in_line(
        place, searches, ledger, ctx, usable, run, min_score, excluded, failures,
    )
    .await
}

/// Runs a single tier of backends in parallel, registering each started search with `searches`
/// so cancellation stops all active backend searches and ensuring every returned item carries
/// its backend id.
async fn search_tier_tracked(
    searches: &Searches,
    search_id: &str,
    tier: &[Searched],
    spec: &SearchSpec,
) -> Found {
    let results = futures::future::join_all(tier.iter().map(|(name, backend)| async move {
        let (mut groups, stop) = match start_backend_search(name, backend, spec).await {
            Ok(backend_search) => {
                if searches.started(search_id, &backend_search, backend) {
                    stop_at_backend(backend, &backend_search).await;
                }
                poll_backend_search(name, backend, &backend_search).await
            }
            Err(stop) => (Vec::new(), stop),
        };
        for group in &mut groups {
            for item in &mut group.items {
                if item.backend.is_empty() {
                    item.backend = name.clone();
                }
            }
        }
        (groups, stop)
    }))
    .await;
    let (groups, stops): (Vec<_>, Vec<_>) = results.into_iter().unzip();
    let mut groups: Vec<DownloadableGroup> = groups.into_iter().flatten().collect();
    best_first(&mut groups);
    Found { groups, stops }
}

#[allow(clippy::too_many_arguments)]
async fn run_usable_in_line(
    place: Place,
    searches: &Arc<Searches>,
    ledger: &Ledger,
    ctx: &UserCtx,
    usable: Usable,
    run: SearchRun,
    min_score: f64,
    excluded: Vec<String>,
    failures: HashMap<String, u32>,
) -> Result<JoinHandle<SearchProgress>, Failure> {
    let SearchRun { id, query, spec } = run;
    let total_backends = usable.primary.len() + usable.last_resort.len();
    let single_backend = if total_backends == 1 {
        usable
            .primary
            .first()
            .or_else(|| usable.last_resort.first())
            .map(|(name, _)| name.clone())
    } else {
        None
    };
    ledger
        .record_search(NewSearch {
            id: id.clone(),
            user: ctx.id(),
            backend: single_backend,
            query: query.clone(),
            spec: Some(spec.clone()),
        })
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?;
    let (searches, ledger) = (searches.clone(), ledger.clone());
    Ok(tokio::spawn(async move {
        let _place = place;
        if !searches.take_turn(&id).await {
            let outcome = Err((search_stopped(), None));
            return ended(&ledger, &id, outcome).await;
        }
        let search = SearchSpec {
            album: query.album,
            tracks: query.tracks,
            text: spec.text,
            keep_below_floor: spec.keep_below_floor,
            skip_live_recordings: false,
            priority: SearchPriority::Background,
            direct_scope: None,
        };
        let mut found = if usable.primary.is_empty() {
            Found::default()
        } else {
            search_tier_tracked(&searches, &id, &usable.primary, &search).await
        };
        let primary_view = view(&id, &found.groups, &spec.filters, &failures, &excluded);
        let query_tracks = search.tracks.len();
        let has_qualifying_primary = primary_view.candidates.iter().any(|c| {
            let expected = if query_tracks > 0 {
                u32::try_from(query_tracks).ok()
            } else {
                c.group.expected_count.filter(|&n| n > 0)
            };
            let complete = match expected {
                Some(n) if n > 1 => c.group.items.len() >= n as usize,
                _ => true,
            };
            c.automatic() && c.group.score >= min_score && complete
        });
        if !has_qualifying_primary
            && !usable.last_resort.is_empty()
            && !spec.filters.lossless_only
            && !searches.is_stopped(&id)
        {
            let last = search_tier_tracked(&searches, &id, &usable.last_resort, &search).await;
            found = found.then(last);
        }
        let stats = found.stats();
        let outcome = if found.groups.is_empty() {
            Err((found.failure(), stats))
        } else {
            Ok((found.groups, stats))
        };
        ended(&ledger, &id, outcome).await
    }))
}

/// Records a job's search `run.id` for `ctx` on the default backend and runs it in its own task
/// once it holds the turn, storing how it ended. The task's answer is how it ended.
///
/// Called only for a new id, or for a search stored Running that no task runs (a restart cut it
/// off), which runs again under its id. Recording a search again drops what it found, so the
/// candidate ids handed out from it would name other groups: a search that ended is read as
/// stored and never started again.
pub async fn start_stored(
    searches: &Arc<Searches>,
    ledger: &Ledger,
    ctx: &UserCtx,
    backend: Arc<dyn DownloadBackend>,
    run: SearchRun,
) -> Result<JoinHandle<SearchProgress>, Failure> {
    let place = searches.enter(&run.id, ctx.id());
    run_in_line(place, searches, ledger, ctx, backend, run).await
}

/// `start_stored` for a new find_sources search, refused before anything is written when the
/// user already has FINDS_WAITING_PER_USER find_sources searches waiting for the turn.
pub async fn start_find(
    searches: &Arc<Searches>,
    ledger: &Ledger,
    ctx: &UserCtx,
    backend: Arc<dyn DownloadBackend>,
    run: SearchRun,
) -> Result<JoinHandle<SearchProgress>, FindRefused> {
    let place = searches
        .enter_find(&run.id, ctx.id())
        .map_err(FindRefused::TooManyWaiting)?;
    run_in_line(place, searches, ledger, ctx, backend, run)
        .await
        .map_err(FindRefused::Failed)
}

/// Records search `run` and spawns its task, which keeps `place` for its life. The place is
/// taken before the search is recorded, so a stored Running search is never read as cut off.
async fn run_in_line(
    place: Place,
    searches: &Arc<Searches>,
    ledger: &Ledger,
    ctx: &UserCtx,
    backend: Arc<dyn DownloadBackend>,
    run: SearchRun,
) -> Result<JoinHandle<SearchProgress>, Failure> {
    let SearchRun { id, query, spec } = run;
    ledger
        .record_search(NewSearch {
            id: id.clone(),
            user: ctx.id(),
            backend: Some(DEFAULT_DOWNLOAD_BACKEND.into()),
            query: query.clone(),
            spec: Some(spec.clone()),
        })
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?;
    let (searches, ledger) = (searches.clone(), ledger.clone());
    Ok(tokio::spawn(async move {
        let _place = place;
        if !searches.take_turn(&id).await {
            let outcome = Err((search_stopped(), None));
            return ended(&ledger, &id, outcome).await;
        }
        let search = SearchSpec {
            album: query.album,
            tracks: query.tracks,
            text: spec.text,
            keep_below_floor: spec.keep_below_floor,
            skip_live_recordings: false,
            priority: SearchPriority::Interactive,
            direct_scope: None,
        };
        let name = DEFAULT_DOWNLOAD_BACKEND;
        let (mut groups, stop) = match start_backend_search(name, &backend, &search).await {
            Ok(backend_search) => {
                if searches.started(&id, &backend_search, &backend) {
                    stop_at_backend(&backend, &backend_search).await;
                }
                poll_backend_search(name, &backend, &backend_search).await
            }
            Err(stop) => (Vec::new(), stop),
        };
        let stats = match &stop {
            SearchStop::Finished { stats } => Some(stats.clone()),
            SearchStop::TimedOut | SearchStop::Failed(_) => None,
        };
        let outcome = if groups.is_empty() {
            Err((no_results_failure(&stop, &[]), stats))
        } else {
            // Groups found before a timeout or a failed poll come with no stats: the backend
            // reported none.
            best_first(&mut groups);
            Ok((groups, stats))
        };
        ended(&ledger, &id, outcome).await
    }))
}

/// Stores how search `id` ended: how it ended, or, when that cannot be stored, the database's
/// failure: what it found would not be kept, so no candidate id could name it.
async fn ended(ledger: &Ledger, id: &str, outcome: SearchOutcome) -> SearchProgress {
    let progress = SearchProgress::of_outcome(&outcome);
    match ledger.search_ended(id, outcome).await {
        Ok(()) => progress,
        Err(e) => {
            warn!("Could not store how search {id} ended: {e}");
            SearchProgress::Failed(database_failure(Stage::SourceSearch, e), None)
        }
    }
}

/// A stored group offered as a source, with its source's recent failed transfers (D5).
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// `{search_id}:{index}` (D3).
    pub id: String,
    /// Only its files that passed the filters.
    pub group: DownloadableGroup,
    pub recent_failures: u32,
}

impl Candidate {
    /// D5: never picked automatically.
    pub fn flagged(&self) -> bool {
        self.recent_failures >= FLAGGED_FAILURES
    }

    /// A file of it was scored below the floor, a match of another recording kept because the
    /// search asked for those: never taken unless the assistant names it (download_source).
    pub fn below_floor(&self) -> bool {
        self.group.items.iter().any(|item| item.below_floor)
    }

    /// Whether a job may take it without the assistant naming it: an automatic pick, next_source and
    /// failover take only a candidate neither flagged (D5) nor below the floor.
    pub fn automatic(&self) -> bool {
        !self.flagged() && !self.below_floor()
    }
}

/// Files the filters dropped, each under the first filter it failed (D6), and groups of an
/// excluded source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DroppedByFilter {
    pub format: u32,
    pub bitrate: u32,
    pub not_lossless: u32,
    pub queue_length: u32,
    /// Groups of a source the job excludes (a rejected result).
    pub excluded: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CandidateView {
    pub candidates: Vec<Candidate>,
    pub dropped_by_filter: DroppedByFilter,
    pub filter_rejections: RejectionCollector,
}

impl CandidateView {
    /// The groups of its candidates a job may take without the assistant naming them (`automatic`):
    /// what its failover may use (D4, D5).
    pub fn automatic_groups(&self) -> Vec<DownloadableGroup> {
        (self.candidates.iter())
            .filter(|c| c.automatic())
            .map(|c| c.group.clone())
            .collect()
    }

    /// Merge filter-stage rejection counts and top rejected candidates into `stats`.
    pub fn merge_rejections_into(&self, stats: &mut SearchStats) {
        self.filter_rejections.merge_into(stats);
    }
}

/// D6: extensions that are always lossless. `m4a` holds AAC or ALAC alike, so it is not one.
const LOSSLESS: [&str; 7] = ["flac", "alac", "wav", "aiff", "aif", "ape", "wv"];

fn item_extension(item: &DownloadableItem) -> Option<&str> {
    item.facts
        .extension
        .as_deref()
        .filter(|e| !e.is_empty())
        .or_else(|| {
            let base = item.id.rsplit(['/', '\\']).next().unwrap_or(&item.id);
            base.rsplit_once('.')
                .map(|(_, ext)| ext)
                .filter(|e| !e.is_empty())
        })
}

fn is_lossless_ext(ext: Option<&str>) -> bool {
    ext.is_some_and(|e| LOSSLESS.iter().any(|l| e.eq_ignore_ascii_case(l)))
}

fn is_lossless_item(item: &DownloadableItem) -> bool {
    if let Some(ext) = item_extension(item) {
        return is_lossless_ext(Some(ext));
    }
    shared::download::is_lossless_format(&item.quality)
}

fn backend_omits_bitrate(backend: &str) -> bool {
    matches!(
        backend,
        shared::airdcpp::BACKEND_ID | shared::archive::BACKEND_ID | shared::ytdlp::BACKEND_ID
    )
}

fn effective_bitrate_kbps(item: &DownloadableItem) -> Option<u32> {
    if let Some(kbps) = item.facts.bitrate_kbps.filter(|&b| b > 0) {
        return Some(kbps);
    }
    if let Some(kbps) = item
        .facts
        .backend_facts
        .get("estimated_kbps")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&b| b > 0)
    {
        return Some(kbps);
    }
    if let (Some(size), Some(duration)) = (item.size, item.duration) {
        if size > 0 && duration > 0 {
            let estimated = ((size as f64 * 8.0) / (f64::from(duration) * 1000.0)).round() as u32;
            if estimated > 0 {
                return Some(estimated);
            }
        }
    }
    None
}

fn passes_min_bitrate(item: &DownloadableItem, min_kbps: u32) -> bool {
    if is_lossless_item(item) {
        return true;
    }
    match effective_bitrate_kbps(item) {
        Some(kbps) => kbps >= min_kbps,
        None => backend_omits_bitrate(&item.backend) && item_extension(item).is_some(),
    }
}

/// Whether `item` passes `filters`; one that does not is counted in `dropped` under the first
/// filter it fails and returns a machine-readable rejection reason.
fn filter_rejection(
    item: &DownloadableItem,
    filters: &SourceFilters,
    dropped: &mut DroppedByFilter,
) -> Option<&'static str> {
    let facts = &item.facts;
    let extension = facts.extension.as_deref();
    let (failed, reason) = if !filters.formats.is_empty()
        && !extension.is_some_and(|e| filters.formats.iter().any(|f| f == e))
    {
        (&mut dropped.format, REASON_FORMAT_FILTERED)
    } else if filters
        .min_bitrate_kbps
        .is_some_and(|min| !passes_min_bitrate(item, min))
    {
        (&mut dropped.bitrate, "bitrate_filtered")
    } else if filters.lossless_only && !is_lossless_ext(extension) {
        (&mut dropped.not_lossless, REASON_FORMAT_FILTERED)
    } else if filters
        .max_queue_length
        .is_some_and(|max| facts.source_queue_length.is_none_or(|queue| queue > max))
    {
        (&mut dropped.queue_length, "queue_length")
    } else {
        return None;
    };
    *failed += 1;
    Some(reason)
}

/// The stored groups of search `search_id` that pass `filters` (D6) and whose source is not in
/// `excluded`, each keeping only the files that pass and its stored index in its id (D3),
/// recomputing group scores when items are filtered out and re-sorting best-score first within
/// each delivery tier, empty groups dropped. `failures` holds each source's recent failures.
pub fn view(
    search_id: &str,
    groups: &[DownloadableGroup],
    filters: &SourceFilters,
    failures: &HashMap<String, u32>,
    excluded: &[String],
) -> CandidateView {
    let mut dropped = DroppedByFilter::default();
    let mut filter_rejections = RejectionCollector::default();
    let mut candidates = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        if excluded.contains(&group.source) {
            dropped.excluded += 1;
            let label = if group.title.trim().is_empty() {
                group.group_id.clone()
            } else {
                group.title.clone()
            };
            filter_rejections.record(
                group.source.clone(),
                label,
                Some(group.score as f32),
                "excluded_source",
            );
            continue;
        }
        let mut items = Vec::with_capacity(group.items.len());
        for item in &group.items {
            if let Some(reason) = filter_rejection(item, filters, &mut dropped) {
                filter_rejections.record(
                    item.source.clone(),
                    item.id.clone(),
                    Some(item.match_score as f32),
                    reason,
                );
            } else {
                items.push(item.clone());
            }
        }
        if items.is_empty() {
            continue;
        }
        let group = if items.len() == group.items.len() {
            group.clone()
        } else {
            let item_count = items.len();
            let mean_match =
                items.iter().map(|i| i.match_score).sum::<f64>() / item_count as f64;
            let quality_score = soulbeet::matching::score::group_quality(
                items.iter().map(|i| (is_lossless_item(i), i.quality_score)),
            );
            let completeness = match group.expected_count.filter(|&n| n > 0) {
                Some(expected) => (item_count as f64 / f64::from(expected)).min(1.0),
                None => (item_count as f64 / group.items.len().max(1) as f64).min(1.0),
            };
            let score =
                soulbeet::matching::score::group_score(mean_match, completeness, quality_score);
            DownloadableGroup {
                item_count,
                total_size: items.iter().filter_map(|item| item.size).sum(),
                items,
                score,
                ..group.clone()
            }
        };
        candidates.push(Candidate {
            id: candidate_id(search_id, index),
            recent_failures: failures.get(&group.source).copied().unwrap_or(0),
            group,
        });
    }
    candidates.sort_by(|a, b| {
        let is_lossy = |c: &Candidate| {
            c.group
                .items
                .first()
                .is_some_and(|item| delivery(&item.backend) == Delivery::LossyOnly)
        };
        is_lossy(a).cmp(&is_lossy(b)).then_with(|| {
            b.group
                .score
                .partial_cmp(&a.group.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    CandidateView {
        candidates,
        dropped_by_filter: dropped,
        filter_rejections,
    }
}

/// D3: the id of the group at `index` of search `search_id`'s stored ranking.
pub fn candidate_id(search_id: &str, index: usize) -> String {
    format!("{search_id}:{index}")
}

/// The search id and index a candidate id names, split at its last ':'; None for text that is
/// not one.
pub fn parse_candidate_id(text: &str) -> Option<(String, usize)> {
    let (search_id, index) = text.rsplit_once(':')?;
    if search_id.is_empty() {
        return None;
    }
    Some((search_id.to_string(), index.parse().ok()?))
}

/// The candidate does not exist, or its search is another user's.
pub fn candidate_not_found() -> Failure {
    Failure::new(
        FailureCode::UnknownHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Candidate not found",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::UserId;
    use crate::core::test_ctx;
    use crate::ledger::{Ledger, NewSearch};
    use crate::server_fns::download::test_support::{
        group, item, item_on, search_result, StubBackend,
    };
    use shared::download::{DownloadableItem, FileFacts};
    use shared::failure::UserActionCode;
    use soulbeet::error::{MissingSetting, SoulseekError};

    /// The groups `stub`'s search found and the failure an empty one gives.
    async fn searched(stub: Arc<StubBackend>) -> (Vec<DownloadableGroup>, Failure) {
        let backend: Arc<dyn DownloadBackend> = stub;
        let (groups, stop) = search_backend("stub", &backend, &SearchSpec::default()).await;
        (groups, no_results_failure(&stop, &[]))
    }

    /// A search the backend finished with no file in its responses.
    fn finished_empty() -> SearchStop {
        SearchStop::Finished {
            stats: SearchStats::default(),
        }
    }

    fn advice(f: &Failure) -> (FailureCode, Stage, RetryAdvice, &str) {
        (f.code, f.stage, f.retry, f.message.as_str())
    }

    // Paused: every poll waits SEARCH_POLL_INTERVAL first.
    #[tokio::test(start_paused = true)]
    async fn a_search_slskd_refuses_to_start_is_not_an_empty_search() {
        let stub = StubBackend::new(vec![]);
        let refused = "The server connection must be connected and logged in to perform a search (currently: Disconnected)";
        stub.fail_search_start(SoulseekError::Api {
            status: 409,
            message: refused.into(),
        });

        let (groups, f) = searched(stub).await;

        assert!(groups.is_empty());
        assert_eq!(
            advice(&f),
            (
                FailureCode::BackendUnreachable,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "No results found"
            )
        );
        let cause = f.cause.expect("slskd's answer");
        assert_eq!((cause.status, cause.raw.as_str()), (Some(409), refused));
    }

    #[tokio::test(start_paused = true)]
    async fn a_search_whose_poll_fails_is_not_an_empty_search() {
        let stub = StubBackend::new(vec![]);
        stub.script_polls(vec![Err(SoulseekError::Api {
            status: 503,
            message: "Circuit breaker is open - slskd appears to be unavailable".into(),
        })]);

        let (_, f) = searched(stub).await;

        assert_eq!(
            advice(&f),
            (
                FailureCode::BackendUnreachable,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "No results found"
            )
        );
        assert_eq!(f.cause.and_then(|c| c.status), Some(503));
    }

    #[tokio::test(start_paused = true)]
    async fn a_search_that_finishes_empty_asks_for_another_query() {
        let stub = StubBackend::new(vec![]);
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            Vec::new(),
        ))]);

        let (groups, f) = searched(stub).await;

        assert!(groups.is_empty());
        assert_eq!(
            advice(&f),
            (
                FailureCode::SearchNoResults,
                Stage::SourceSearch,
                RetryAdvice::OtherQuery,
                "No results found"
            )
        );
        assert_eq!(f.cause, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_search_still_running_at_the_deadline_is_a_timeout_and_stopped() {
        let stub = StubBackend::new(vec![]);

        let (_, f) = searched(stub.clone()).await;

        assert_eq!(stub.stopped_searches(), ["search"]);
        assert_eq!(
            advice(&f),
            (
                FailureCode::SearchTimeout,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "No results found"
            )
        );
    }

    /// A backend may send groups while the search runs: those an earlier
    /// poll found are the result when the completing poll is empty.
    #[tokio::test(start_paused = true)]
    async fn a_search_keeps_the_groups_found_before_it_completed() {
        let stub = StubBackend::new(vec![]);
        let found = vec![group(
            "peer_a",
            vec![item("peer_a", "Wake Up", "a.flac")],
            0.9,
        )];
        stub.script_polls(vec![
            Ok(search_result(
                "search",
                SearchState::InProgress,
                found.clone(),
            )),
            Ok(search_result("search", SearchState::Completed, Vec::new())),
        ]);
        let backend: Arc<dyn DownloadBackend> = stub;

        let (groups, stop) = search_backend("stub", &backend, &SearchSpec::default()).await;

        assert_eq!(groups, found);
        assert!(matches!(stop, SearchStop::Finished { .. }));
    }

    #[test]
    fn a_search_whose_files_were_all_scored_out_is_all_filtered() {
        let f = no_results_failure(
            &SearchStop::Finished {
                stats: SearchStats {
                    file_count: 7,
                    ..Default::default()
                },
            },
            &[SearchStop::TimedOut],
        );
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::SearchAllFiltered,
                Stage::SourceSearch,
                RetryAdvice::OtherQuery,
                "No results found"
            )
        );
        assert_eq!(
            no_results_failure(&finished_empty(), &[]).code,
            FailureCode::SearchNoResults
        );
    }

    /// The backend knows why no source may have answered (slskd: the Soulseek server drops
    /// searches holding an excluded phrase); the failure says it in the backend's words.
    #[test]
    fn an_empty_search_no_source_answered_says_what_the_backend_says_of_it() {
        let unanswered = SearchStop::Finished {
            stats: SearchStats {
                retried_texts: vec!["*GMT *ids".into()],
                unanswered_note: Some("The server may be blocking this one.".into()),
                ..Default::default()
            },
        };
        let f = no_results_failure(&unanswered, &[]);
        assert_eq!(
            (f.code, f.retry, f.message.as_str()),
            (
                FailureCode::SearchNoResults,
                RetryAdvice::OtherQuery,
                "No results found. The server may be blocking this one."
            )
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_finished_search_reports_the_files_it_saw() {
        let stub = StubBackend::new(vec![]);
        stub.script_polls(vec![Ok(SearchResult {
            stats: SearchStats {
                file_count: 7,
                ..Default::default()
            },
            ..search_result("search", SearchState::Completed, Vec::new())
        })]);
        let backend: Arc<dyn DownloadBackend> = stub;
        let (_, stop) = search_backend("stub", &backend, &SearchSpec::default()).await;
        assert!(matches!(
            stop,
            SearchStop::Finished {
                stats: SearchStats { file_count: 7, .. }
            }
        ));
    }

    #[test]
    fn no_results_failure_tells_an_empty_search_from_a_dead_backend() {
        let dead = |message: &str| {
            SearchStop::Failed(
                SoulseekError::Api {
                    status: 503,
                    message: message.into(),
                }
                .failure(Stage::SourceSearch, "x"),
            )
        };
        let advice = |first: SearchStop, rest: Vec<SearchStop>| {
            let f = no_results_failure(&first, &rest);
            (f.code, f.retry)
        };
        use FailureCode::*;
        use RetryAdvice::*;
        assert_eq!(
            advice(finished_empty(), vec![]),
            (SearchNoResults, OtherQuery)
        );
        assert_eq!(
            advice(SearchStop::TimedOut, vec![]),
            (SearchTimeout, SameSourceLater)
        );
        assert_eq!(
            advice(dead("down"), vec![]),
            (BackendUnreachable, SameSourceLater)
        );
        assert_eq!(
            advice(dead("down"), vec![finished_empty()]),
            (SearchNoResults, OtherQuery)
        );
        // A timeout says more than a dead backend, an empty search more than both.
        assert_eq!(
            advice(dead("down"), vec![SearchStop::TimedOut]),
            (SearchTimeout, SameSourceLater)
        );
        assert_eq!(
            advice(SearchStop::TimedOut, vec![finished_empty()]),
            (SearchNoResults, OtherQuery)
        );
        let f = no_results_failure(&dead("first"), &[dead("second")]);
        assert_eq!(f.message, "No results found");
        assert_eq!(f.stage, Stage::SourceSearch);
        assert_eq!(f.cause.unwrap().raw, "first");
    }

    /// slskd lost the search: its 404 on the responses is a failed search
    /// to run again, not an empty one.
    #[tokio::test(start_paused = true)]
    async fn a_search_slskd_no_longer_has_is_not_an_empty_search() {
        let stub = StubBackend::new(vec![]);
        stub.script_polls(vec![Err(SoulseekError::SearchGone {
            body: String::new(),
        })]);

        let (_, f) = searched(stub).await;

        assert_eq!(
            advice(&f),
            (
                FailureCode::SearchLost,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "No results found"
            )
        );
        assert_eq!(f.cause.and_then(|c| c.status), Some(404));
    }

    /// slskd refused the query itself: another query, not a wait.
    #[tokio::test(start_paused = true)]
    async fn a_query_slskd_refuses_asks_for_another_query() {
        let stub = StubBackend::new(vec![]);
        let body = "Search query must contain at least one non-exclusion term (Parameter 'query')";
        stub.fail_search_start(SoulseekError::SearchQueryRejected { body: body.into() });

        let (_, f) = searched(stub).await;

        assert_eq!(
            advice(&f),
            (
                FailureCode::SearchQueryRejected,
                Stage::SourceSearch,
                RetryAdvice::OtherQuery,
                "No results found"
            )
        );
        let cause = f.cause.unwrap();
        assert_eq!((cause.status, cause.raw.as_str()), (Some(400), body));
    }

    #[test]
    fn a_search_is_readable_until_it_expires() {
        let stored = |expires_at| {
            Some(StoredSearch {
                id: "s1".into(),
                backend: Some("slskd".into()),
                query: DownloadQuery::new(vec![]),
                candidates: None,
                expires_at,
                spec: None,
                stats: None,
                failure: None,
            })
        };
        assert_eq!(live_search(None, 1_000).unwrap_err(), search_not_found());
        assert_eq!(
            live_search(stored(1_000), 1_000).unwrap_err(),
            search_expired()
        );
        assert_eq!(
            live_search(stored(1_001), 1_000).map(|s| s.expires_at),
            Ok(1_001)
        );
        let f = search_expired();
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::ExpiredHandle,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Search expired"
            )
        );
    }

    #[tokio::test]
    async fn another_users_search_reads_like_a_missing_one() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        crate::core::folder_of(&db, "bob").await;
        let ledger = Ledger::start(db.clone());
        ledger
            .record_search(NewSearch {
                id: "s1".into(),
                user: UserId::new("alice"),
                backend: Some("slskd".into()),
                query: DownloadQuery::new(vec![]),
                spec: None,
            })
            .await
            .unwrap();
        assert_eq!(
            owned_search(&db, &test_ctx("bob"), "s1").await.unwrap_err(),
            search_not_found()
        );
        assert_eq!(
            owned_search(&db, &test_ctx("alice"), "s1")
                .await
                .map(|s| s.backend),
            Ok(Some("slskd".into()))
        );
    }

    // Paused: every poll waits SEARCH_POLL_INTERVAL first.
    #[tokio::test(start_paused = true)]
    async fn a_tier_search_puts_the_best_group_of_every_backend_first() {
        // Each backend stamps its own id on the files it finds.
        let found = |backend: &str, peer: &str, score| {
            let items = vec![item_on(backend, peer, "Wake Up", "a.flac")];
            vec![group(peer, items, score)]
        };
        let (a, b) = (StubBackend::new(vec![]), StubBackend::new(vec![]));
        a.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            found("a", "peer_a", 0.5),
        ))]);
        b.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            found("b", "peer_b", 0.9),
        ))]);
        let tier: Vec<Searched> = vec![
            ("a".into(), a as Arc<dyn DownloadBackend>),
            ("b".into(), b as Arc<dyn DownloadBackend>),
        ];
        let groups = search_tier(&tier, None, &[]).await.groups;
        let ranked: Vec<(&str, f64, &str)> = groups
            .iter()
            .map(|g| (g.source.as_str(), g.score, g.items[0].backend.as_str()))
            .collect();
        assert_eq!(ranked, vec![("peer_b", 0.9, "b"), ("peer_a", 0.5, "a")]);
    }

    #[tokio::test(start_paused = true)]
    async fn discovery_removes_live_first_choices_and_backups_only_when_requested() {
        let stub = StubBackend::new(vec![]);
        let searched: Searched = ("slskd".into(), stub.clone());
        let mut concert = group("top", vec![item("top", "Wake Up", "a.flac")], 1.0);
        concert.title = "Live at Leeds".into();
        let mixed = group(
            "mixed",
            vec![
                item("mixed", "Wake Up (Live)", "b.flac"),
                item("mixed", "Wake Up", "c.flac"),
                item("mixed", "Wake Up", r"Music\Unplugged\Disc 2\d.flac"),
            ],
            0.8,
        );
        let backup = group("backup", vec![item("backup", "Wake Up", "e.flac")], 0.7);
        let results = vec![backup, concert, mixed];
        stub.script_polls(vec![
            Ok(search_result(
                "search",
                SearchState::Completed,
                results.clone(),
            )),
            Ok(search_result("search", SearchState::Completed, results)),
        ]);
        let (all, skipped) = search_discovery(&searched, &[], false).await;
        assert!(!skipped);
        assert_eq!(all.groups[0].source, "top");
        assert_eq!(all.groups[1].items.len(), 3);

        let (studio, skipped) = search_discovery(&searched, &[], true).await;
        assert!(skipped);
        assert_eq!(studio.groups.len(), 2);
        assert_eq!(studio.groups[0].item_count, 1);
        assert_eq!(studio.groups[0].items[0].id, "c.flac");
        assert_eq!(studio.groups[1].items[0].id, "e.flac");
        assert!(!stub.specs()[0].skip_live_recordings);
        assert!(stub.specs()[1].skip_live_recordings);
    }

    #[tokio::test(start_paused = true)]
    async fn artist_named_live_is_not_filtered_by_group_title_collision() {
        let stub = StubBackend::new(vec![]);
        let searched: Searched = ("slskd".into(), stub.clone());
        let mut studio_item = item("band", "I Alone", r"Music\Live\Throwing Copper\03.flac");
        studio_item.artist = "Live".into();
        studio_item.album = "Throwing Copper".into();
        let mut self_titled = item("band", "Lightning Crashes", r"Music\Live\Live\04.flac");
        self_titled.artist = "Live".into();
        self_titled.album = "Live".into();
        let mut live_cut = item("band", "I Alone (Live)", r"Music\Live\Concert\05.flac");
        live_cut.artist = "Live".into();
        live_cut.album = "Throwing Copper".into();

        let mut band_group = group("band", vec![studio_item, self_titled, live_cut], 0.9);
        band_group.title = "Live".into();
        let mut concert_group = group(
            "concert",
            vec![item("concert", "I Alone", r"Music\Live\Show\06.flac")],
            0.8,
        );
        concert_group.title = "Live at Wembley".into();

        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![band_group, concert_group],
        ))]);
        let query = vec![Track {
            id: "tr-live-1".into(),
            title: "I Alone".into(),
            artist: "Live".into(),
            album_id: None,
            album_title: Some("Throwing Copper".into()),
            release_date: None,
            duration: None,
            mbid: None,
            release_mbid: None,
            key: None,
            disc: None,
            position: None,
        }];
        let (found, skipped) = search_discovery(&searched, &query, true).await;
        assert!(skipped);
        assert_eq!(found.groups.len(), 1);
        assert_eq!(found.groups[0].title, "Live");
        let kept_ids: Vec<&str> = found.groups[0]
            .items
            .iter()
            .map(|i| i.id.as_str())
            .collect();
        assert_eq!(
            kept_ids,
            vec![
                r"Music\Live\Throwing Copper\03.flac",
                r"Music\Live\Live\04.flac",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn live_files_rejected_before_ranking_are_not_a_discovery_miss() {
        let stub = StubBackend::new(vec![]);
        let mut result = search_result("search", SearchState::Completed, Vec::new());
        result.stats.file_count = 1;
        result.stats.rejection_counts.insert(
            soulbeet::matching::diagnostics::REASON_LIVE_RECORDING.into(),
            1,
        );
        stub.script_polls(vec![Ok(result)]);
        let searched: Searched = ("slskd".into(), stub);
        let (found, skipped) = search_discovery(&searched, &[], true).await;
        assert!(skipped);
        assert!(found.groups.is_empty());
        assert_eq!(found.failure().code, FailureCode::SearchAllFiltered);
    }

    #[tokio::test(start_paused = true)]
    async fn a_search_with_nothing_found_fails_as_no_results() {
        let a = StubBackend::new(vec![]);
        a.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            Vec::new(),
        ))]);
        let tier: Vec<Searched> = vec![("a".into(), a as Arc<dyn DownloadBackend>)];
        let found = search_tier(&tier, None, &[]).await;
        assert!(found.groups.is_empty());
        let f = found.failure();
        assert_eq!(
            (f.code, f.message.as_str()),
            (FailureCode::SearchNoResults, "No results found")
        );
    }

    #[test]
    fn an_unknown_search_is_not_found() {
        let f = search_not_found();
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::UnknownHandle,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Search not found"
            )
        );
    }

    fn facts(ext: &str, kbps: Option<u32>, queue: u64) -> FileFacts {
        FileFacts {
            extension: Some(ext.into()),
            bitrate_kbps: kbps,
            source_queue_length: Some(queue),
            ..FileFacts::default()
        }
    }

    fn file(source: &str, id: &str, facts: FileFacts) -> DownloadableItem {
        DownloadableItem {
            facts,
            ..item(source, "One", id)
        }
    }

    fn run(id: &str, spec: StoredSpec) -> SearchRun {
        SearchRun {
            id: id.into(),
            query: DownloadQuery::new(vec![]),
            spec,
        }
    }

    fn ids(view: &CandidateView) -> Vec<&str> {
        view.candidates.iter().map(|c| c.id.as_str()).collect()
    }

    #[test]
    fn filters_drop_files_by_the_first_rule_they_fail_and_ids_keep_their_place() {
        let groups = vec![
            group(
                "peer_a",
                vec![file("peer_a", "a/01.flac", facts("flac", None, 0))],
                0.9,
            ),
            group(
                "peer_b",
                vec![file("peer_b", "b/01.mp3", facts("mp3", Some(320), 0))],
                0.8,
            ),
            group(
                "peer_c",
                vec![file("peer_c", "c/01.flac", facts("flac", Some(900), 40))],
                0.7,
            ),
        ];
        let lossless = SourceFilters {
            lossless_only: true,
            max_queue_length: Some(10),
            ..Default::default()
        };
        let shown = view("s1", &groups, &lossless, &HashMap::new(), &[]);
        assert_eq!(ids(&shown), vec!["s1:0"]);
        assert_eq!(
            shown.dropped_by_filter,
            DroppedByFilter {
                not_lossless: 1,
                queue_length: 1,
                ..Default::default()
            }
        );
        let bitrate = SourceFilters {
            min_bitrate_kbps: Some(256),
            ..Default::default()
        };
        assert_eq!(
            ids(&view("s1", &groups, &bitrate, &HashMap::new(), &[])),
            vec!["s1:0", "s1:1", "s1:2"],
            "lossless FLAC with bitrate_kbps: None still passes a bitrate filter"
        );
        // A lossy slskd file with no bitrate, no size, and no duration fails min_bitrate_kbps.
        let mut unknown_mp3 = file("peer_d", "d/01.mp3", facts("mp3", None, 0));
        unknown_mp3.size = None;
        unknown_mp3.duration = None;
        let unknown_view = view(
            "s1",
            &[group("peer_d", vec![unknown_mp3], 0.8)],
            &bitrate,
            &HashMap::new(),
            &[],
        );
        assert!(unknown_view.candidates.is_empty());
        assert_eq!(unknown_view.dropped_by_filter.bitrate, 1);
        let without_a = view(
            "s1",
            &groups,
            &SourceFilters::default(),
            &HashMap::new(),
            &["peer_a".to_string()],
        );
        assert_eq!(
            (
                without_a.candidates[0].id.as_str(),
                without_a.dropped_by_filter.excluded
            ),
            ("s1:1", 1)
        );
        assert_eq!(parse_candidate_id("s1:2"), Some(("s1".into(), 2)));
        assert_eq!(parse_candidate_id("s1"), None);
    }

    #[test]
    fn a_group_keeps_only_its_files_that_pass_and_a_format_filter_comes_first() {
        let groups = vec![group(
            "peer_a",
            vec![
                file("peer_a", "a/01.flac", facts("flac", Some(900), 0)),
                file("peer_a", "a/02.mp3", facts("mp3", Some(128), 0)),
                file("peer_a", "a/cover.m4a", facts("m4a", Some(256), 0)),
            ],
            0.9,
        )];
        let filters = SourceFilters {
            formats: vec!["flac".into(), "mp3".into()],
            min_bitrate_kbps: Some(192),
            lossless_only: true,
            max_queue_length: None,
        };
        let shown = view("s1", &groups, &filters, &HashMap::new(), &[]);
        let kept = &shown.candidates[0].group;
        assert_eq!(
            (kept.items.len(), kept.item_count, kept.total_size),
            (1, 1, 27_213_250)
        );
        assert_eq!(kept.items[0].id, "a/01.flac");
        assert_eq!(
            shown.dropped_by_filter,
            DroppedByFilter {
                format: 1,
                bitrate: 1,
                ..Default::default()
            }
        );
        let wav_only = SourceFilters {
            formats: vec!["wav".into()],
            ..Default::default()
        };
        let none = view("s1", &groups, &wav_only, &HashMap::new(), &[]);
        assert!(
            none.candidates.is_empty(),
            "a group left with no file is dropped"
        );
        assert_eq!(none.dropped_by_filter.format, 3);
    }

    #[test]
    fn candidates_show_recent_failures_and_flag_a_failing_source() {
        let groups = vec![
            group("peer_a", vec![item("peer_a", "One", "a/01.flac")], 0.9),
            group("peer_b", vec![item("peer_b", "One", "b/01.flac")], 0.8),
        ];
        let shown = view(
            "s1",
            &groups,
            &SourceFilters::default(),
            &HashMap::from([("peer_a".to_string(), 3)]),
            &[],
        );
        assert_eq!(
            shown
                .candidates
                .iter()
                .map(|c| (c.recent_failures, c.flagged()))
                .collect::<Vec<_>>(),
            vec![(3, true), (0, false)]
        );
    }

    #[test]
    fn a_candidate_id_names_its_search_and_place() {
        assert_eq!(candidate_id("s1", 4), "s1:4");
        assert_eq!(parse_candidate_id("a:b:7"), Some(("a:b".into(), 7)));
        assert_eq!(parse_candidate_id("s1:x"), None);
        assert_eq!(parse_candidate_id(":3"), None);
        let f = candidate_not_found();
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::UnknownHandle,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Candidate not found"
            )
        );
    }

    // Real time, in the tests of stored searches: the in-memory database answers from its own
    // thread, and a paused clock runs the pool's acquire timeout out while it waits. Each search
    // here polls once, SEARCH_POLL_INTERVAL after it starts.
    #[tokio::test]
    async fn a_stored_search_waits_for_the_one_before_it_and_keeps_its_outcome() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let stub = StubBackend::new(vec![]);
        let found = vec![group(
            "peer_a",
            vec![item("peer_a", "One", "a/01.flac")],
            0.9,
        )];
        stub.script_polls(vec![
            Ok(SearchResult {
                stats: SearchStats {
                    query_text: "Kowloon One".into(),
                    response_count: 1,
                    file_count: 1,
                    ..Default::default()
                },
                ..search_result("search", SearchState::Completed, found.clone())
            }),
            Ok(SearchResult {
                stats: SearchStats {
                    query_text: "Kowloon Two".into(),
                    response_count: 2,
                    file_count: 7,
                    below_floor: 7,
                    ..Default::default()
                },
                ..search_result("search", SearchState::Completed, vec![])
            }),
        ]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let ctx = test_ctx("alice");
        let searches: Arc<Searches> = Arc::default();
        let spec = StoredSpec {
            text: Some("Kowloon One".into()),
            ..Default::default()
        };
        let first = start_find(
            &searches,
            &ledger,
            &ctx,
            backend.clone(),
            run("s1", spec.clone()),
        )
        .await
        .unwrap();
        let second = start_stored(
            &searches,
            &ledger,
            &ctx,
            backend,
            run("s2", StoredSpec::default()),
        )
        .await
        .unwrap();
        assert!(matches!(first.await.unwrap(), SearchProgress::Done(g, _) if g == found));
        let SearchProgress::Failed(f, Some(stats)) = second.await.unwrap() else {
            panic!()
        };
        assert_eq!(
            (f.code, stats.below_floor),
            (FailureCode::SearchAllFiltered, 7)
        );
        assert_eq!(
            stub.specs()
                .iter()
                .map(|s| s.text.clone())
                .collect::<Vec<_>>(),
            vec![Some("Kowloon One".into()), None]
        );
        let stored = store::search_of(&db, "s2", &ctx.id())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            SearchProgress::of(&stored),
            SearchProgress::Failed(..)
        ));
        let done = store::search_of(&db, "s1", &ctx.id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (done.spec.clone(), SearchProgress::of(&done)),
            (
                Some(spec),
                SearchProgress::Done(
                    found,
                    Some(SearchStats {
                        query_text: "Kowloon One".into(),
                        response_count: 1,
                        file_count: 1,
                        ..Default::default()
                    })
                )
            )
        );
        assert!(!searches.runs("s1") && !searches.runs("s2"));
    }

    #[tokio::test]
    async fn a_stopped_search_never_runs_or_stops_at_the_backend_keeping_what_it_found() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let stub = StubBackend::new(vec![]);
        let found = vec![group(
            "peer_a",
            vec![item("peer_a", "One", "a/01.flac")],
            0.9,
        )];
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            found.clone(),
        ))]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let ctx = test_ctx("alice");
        let searches: Arc<Searches> = Arc::default();
        // A cancel that came before the runner recorded and started its job's search.
        assert!(
            !searches.stop_job_search("s1", false).await,
            "no task runs s1 yet"
        );
        let stopped = start_stored(
            &searches,
            &ledger,
            &ctx,
            backend.clone(),
            run("s1", StoredSpec::default()),
        )
        .await
        .unwrap();
        assert_eq!(
            stopped.await.unwrap(),
            SearchProgress::Failed(search_stopped(), None)
        );
        assert!(stub.specs().is_empty(), "it never searched");
        let stored = store::search_of(&db, "s1", &ctx.id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.failure, Some(search_stopped()));

        let running = start_stored(
            &searches,
            &ledger,
            &ctx,
            backend,
            run("s2", StoredSpec::default()),
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while searches.backend_search("s2").is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the backend started it");
        assert!(searches.stop_job_search("s2", true).await);
        assert_eq!(stub.stopped_searches(), vec!["search".to_string()]);
        assert_eq!(
            running.await.unwrap(),
            SearchProgress::Done(found, Some(SearchStats::default()))
        );
    }

    #[tokio::test]
    async fn groups_found_before_a_failed_poll_are_kept_without_counts() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let stub = StubBackend::new(vec![]);
        let found = vec![group(
            "peer_a",
            vec![item("peer_a", "One", "a/01.flac")],
            0.9,
        )];
        stub.script_polls(vec![
            Ok(search_result(
                "search",
                SearchState::InProgress,
                found.clone(),
            )),
            Err(SoulseekError::Api {
                status: 503,
                message: "Circuit breaker is open - slskd appears to be unavailable".into(),
            }),
        ]);
        let ctx = test_ctx("alice");
        let searches: Arc<Searches> = Arc::default();
        let task = start_stored(
            &searches,
            &ledger,
            &ctx,
            stub,
            run("s1", StoredSpec::default()),
        )
        .await
        .unwrap();
        assert_eq!(
            task.await.unwrap(),
            SearchProgress::Done(found.clone(), None)
        );
        let stored = store::search_of(&db, "s1", &ctx.id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (stored.candidates, stored.stats),
            (Some(found), None),
            "what it read is not known: the backend never finished it"
        );
    }

    #[tokio::test]
    async fn a_search_whose_end_cannot_be_stored_answers_the_databases_failure() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let stub = StubBackend::new(vec![]);
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![group(
                "peer_a",
                vec![item("peer_a", "One", "a/01.flac")],
                0.9,
            )],
        ))]);
        // The database refuses the search's end (a full disk, a lock held too long).
        sqlx::query(
            "CREATE TRIGGER no_end BEFORE UPDATE ON searches \
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
        )
        .execute(&db)
        .await
        .unwrap();
        let ctx = test_ctx("alice");
        let searches: Arc<Searches> = Arc::default();
        let task = start_stored(
            &searches,
            &ledger,
            &ctx,
            stub,
            run("s1", StoredSpec::default()),
        )
        .await
        .unwrap();
        let SearchProgress::Failed(failure, None) = task.await.unwrap() else {
            panic!("its candidates were not kept")
        };
        assert_eq!(
            (failure.code, failure.stage),
            (FailureCode::SettingsUnreadable, Stage::SourceSearch)
        );
    }

    #[tokio::test]
    async fn a_job_stops_only_its_own_search_and_marks_only_one_not_recorded_yet() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let stub = StubBackend::new(vec![]);
        let (reached, release) = stub.hold_searches();
        let found = vec![group(
            "peer_a",
            vec![item("peer_a", "One", "a/01.flac")],
            0.9,
        )];
        stub.script_polls(vec![
            Ok(search_result(
                "search",
                SearchState::Completed,
                found.clone(),
            )),
            Ok(search_result("search", SearchState::Completed, found)),
        ]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let ctx = test_ctx("alice");
        let searches: Arc<Searches> = Arc::default();
        // A job read a find_sources search, and was cancelled while it ran: it runs on.
        let find = start_find(
            &searches,
            &ledger,
            &ctx,
            backend.clone(),
            run("f1", StoredSpec::default()),
        )
        .await
        .unwrap();
        reached.notified().await;
        assert!(!searches.stop_job_search("f1", true).await);
        release.notify_one();
        assert!(matches!(find.await.unwrap(), SearchProgress::Done(..)));
        assert!(stub.stopped_searches().is_empty());
        // A recorded search no task runs leaves no mark: a later run of its id searches.
        assert!(!searches.stop_job_search("s1", true).await);
        let later = start_stored(
            &searches,
            &ledger,
            &ctx,
            backend,
            run("s1", StoredSpec::default()),
        )
        .await
        .unwrap();
        release.notify_one();
        assert!(matches!(later.await.unwrap(), SearchProgress::Done(..)));
    }

    #[tokio::test]
    async fn the_second_stored_search_starts_after_the_first_ended() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let stub = StubBackend::new(vec![]);
        let (reached, release) = stub.hold_searches();
        let found = vec![group(
            "peer_a",
            vec![item("peer_a", "One", "a/01.flac")],
            0.9,
        )];
        stub.script_polls(vec![
            Ok(search_result(
                "search",
                SearchState::Completed,
                found.clone(),
            )),
            Ok(search_result("search", SearchState::Completed, found)),
        ]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let ctx = test_ctx("alice");
        let searches: Arc<Searches> = Arc::default();
        let text = |text: &str| StoredSpec {
            text: Some(text.into()),
            ..Default::default()
        };
        let texts = || {
            stub.specs()
                .into_iter()
                .map(|s| s.text.unwrap_or_default())
                .collect::<Vec<_>>()
        };
        let first = start_stored(
            &searches,
            &ledger,
            &ctx,
            backend.clone(),
            run("s1", text("One")),
        )
        .await
        .unwrap();
        let second = start_find(
            &searches,
            &ledger,
            &ctx,
            backend.clone(),
            run("s2", text("Two")),
        )
        .await
        .unwrap();

        reached.notified().await;
        assert_eq!(texts(), vec!["One"]);
        assert_eq!(
            (searches.ahead_of("s1"), searches.ahead_of("s2")),
            (None, Some(1))
        );
        assert_eq!(searches.waiting_finds(&ctx.id()), vec!["s2".to_string()]);
        let waiting = store::search_of(&db, "s2", &ctx.id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(SearchProgress::of(&waiting), SearchProgress::Running);

        release.notify_one();
        reached.notified().await;
        assert_eq!(texts(), vec!["One", "Two"]);
        let ended = store::search_of(&db, "s1", &ctx.id())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            SearchProgress::of(&ended),
            SearchProgress::Done(..)
        ));
        assert!(!searches.runs("s1"));
        assert_eq!(searches.ahead_of("s2"), None);
        assert!(searches.waiting_finds(&ctx.id()).is_empty());

        // slskd ends a search it was told to stop.
        backend.stop_search("search").await.unwrap();
        assert_eq!(stub.stopped_searches(), vec!["search".to_string()]);
        assert!(matches!(first.await.unwrap(), SearchProgress::Done(..)));
        assert!(matches!(second.await.unwrap(), SearchProgress::Done(..)));
        assert!(!searches.runs("s2"));
    }

    // Paused: a search waiting for the turn is seen not to get it.
    #[tokio::test(start_paused = true)]
    async fn a_search_takes_the_turn_when_every_one_before_it_left() {
        let searches: Arc<Searches> = Arc::default();
        let alice = UserId::new("alice");
        let first = searches.enter("s1", alice.clone());
        let second = searches.enter_find("s2", alice.clone()).unwrap();
        let third = searches.enter_find("s3", UserId::new("bob")).unwrap();
        let ahead = || ["s1", "s2", "s3"].map(|id| searches.ahead_of(id));
        assert_eq!(ahead(), [Some(0), Some(1), Some(2)]);

        searches.take_turn("s1").await;
        let stub: Arc<dyn DownloadBackend> = StubBackend::new(vec![]);
        assert!(!searches.started("s1", "backend-1", &stub));
        assert_eq!(ahead(), [None, Some(1), Some(2)]);
        assert_eq!(
            (searches.backend_search("s1"), searches.backend_search("s2")),
            (Some("backend-1".to_string()), None)
        );
        assert_eq!(searches.waiting_finds(&alice), vec!["s2".to_string()]);
        let turn = tokio::time::timeout(Duration::from_secs(60), searches.take_turn("s3"));
        assert!(turn.await.is_err(), "s3 waits behind s1 and s2");

        // A search that leaves while it waits gives up its place.
        drop(second);
        assert_eq!(ahead(), [None, None, Some(1)]);
        let waiting = tokio::spawn({
            let searches = searches.clone();
            async move { searches.take_turn("s3").await }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!waiting.is_finished());
        drop(first);
        waiting.await.unwrap();
        assert_eq!(ahead(), [None, None, None]);
        assert!(!searches.runs("s1") && !searches.runs("s2") && searches.runs("s3"));
        drop(third);
        assert!(!searches.runs("s3"));
    }

    #[test]
    fn a_user_with_finds_waiting_up_to_the_bound_enters_no_more_and_writes_nothing() {
        let searches: Arc<Searches> = Arc::default();
        let (alice, bob) = (UserId::new("alice"), UserId::new("bob"));
        let mut places = vec![searches.enter("j1", alice.clone())];
        for id in ["f1", "f2", "f3"] {
            places.push(searches.enter_find(id, alice.clone()).unwrap());
        }
        let refused = searches.enter_find("f4", alice.clone()).err();
        assert_eq!(
            refused,
            Some(vec!["f1".to_string(), "f2".into(), "f3".into()])
        );
        assert!(!searches.runs("f4"), "a refused search is not in line");
        // Another user's finds and a job's searches have no bound of their own here.
        places.push(searches.enter_find("b1", bob).unwrap());
        places.push(searches.enter("j2", alice.clone()));
        // A find that holds the turn waits no more.
        places.remove(0);
        searches.line.lock().unwrap().runs[0].holds_turn = true;
        assert_eq!(
            searches.waiting_finds(&alice),
            vec!["f2".to_string(), "f3".into()]
        );
        places.push(searches.enter_find("f4", alice.clone()).unwrap());
        assert!(searches.enter_find("f5", alice).is_err());
    }

    #[tokio::test]
    async fn a_refused_find_records_nothing() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![]);
        let ctx = test_ctx("alice");
        let searches: Arc<Searches> = Arc::default();
        let _held: Vec<Place> = ["f1", "f2", "f3"]
            .map(|id| searches.enter_find(id, ctx.id()).unwrap())
            .into();
        let refused = start_find(
            &searches,
            &ledger,
            &ctx,
            backend,
            run("f4", StoredSpec::default()),
        )
        .await
        .err();
        assert!(matches!(refused, Some(FindRefused::TooManyWaiting(ids)) if ids.len() == 3));
        ledger.settled().await;
        assert!(store::search_of(&db, "f4", &ctx.id())
            .await
            .unwrap()
            .is_none());
        assert!(!searches.runs("f4"));
    }

    #[tokio::test]
    async fn automatic_search_only_looks_up_selected_sources() {
        use crate::server_fns::download::test_support::StubBackends;
        use shared::backends::ARCHIVE;
        let backends = StubBackends::default().with(ARCHIVE.id, StubBackend::new(vec![]));
        let empty = usable_from(&backends, &[], LossyFallback::Ask).await;
        assert_eq!(empty.err().unwrap().code, FailureCode::BackendNotConfigured);
        assert!(backends.asked().is_empty());
        let usable = usable_from(&backends, &[&ARCHIVE], LossyFallback::Ask)
            .await
            .unwrap();
        assert_eq!(backends.asked(), [ARCHIVE.id]);
        assert_eq!(usable.primary[0].0, ARCHIVE.id);
    }

    #[tokio::test]
    async fn a_backend_turned_off_is_skipped_without_a_warning() {
        use crate::server_fns::download::test_support::StubBackends;
        use shared::backends::{Switch, SLSKD};
        const ARCHIVE: BackendMeta = BackendMeta {
            id: "archive",
            name: "Internet Archive",
            switch: Switch::AdminToggle,
            ..SLSKD
        };
        const BROKEN: BackendMeta = BackendMeta {
            id: "broken",
            switch: Switch::AdminToggle,
            ..SLSKD
        };
        let slskd = StubBackend::new(vec![]);
        let backends = StubBackends::default().with(DEFAULT_DOWNLOAD_BACKEND, slskd.clone());
        backends.fail(
            "archive",
            BackendLookupError::Disabled("Internet Archive".into()),
        );
        backends.fail(
            "broken",
            BackendLookupError::Settings("database is locked".into()),
        );
        backends.fail(
            "ytdlp",
            BackendLookupError::Disabled("YouTube Music".into()),
        );
        let log = crate::test_log::LogCapture::start();

        let usable = usable_from(
            &backends,
            &[&SLSKD, &ARCHIVE, &BROKEN, &shared::backends::YTDLP],
            LossyFallback::Ask,
        )
        .await
        .unwrap();

        assert_eq!(usable.primary.len(), 1);
        assert_eq!(usable.primary[0].0, DEFAULT_DOWNLOAD_BACKEND);
        assert_eq!(usable.primary[0].1.id(), slskd.id());
        assert!(usable.last_resort.is_empty());
        let lines = log.lines();
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("archive unavailable") || l.contains("ytdlp unavailable")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l == "Backend broken unavailable for auto-download: database is locked"),
            "{lines:?}"
        );
    }

    #[tokio::test]
    async fn a_lossy_only_backend_is_a_last_resort_and_left_out_for_a_user_who_never_takes_it() {
        use crate::server_fns::download::test_support::StubBackends;
        use shared::backends::{SLSKD, YTDLP};
        let (slskd, youtube) = (StubBackend::new(vec![]), StubBackend::new(vec![]));
        let backends = StubBackends::default()
            .with(DEFAULT_DOWNLOAD_BACKEND, slskd)
            .with("ytdlp", youtube.clone());
        let usable = usable_from(&backends, &[&SLSKD, &YTDLP], LossyFallback::Ask)
            .await
            .unwrap();
        assert_eq!(usable.primary.len(), 1);
        let last: Vec<&str> = usable
            .last_resort
            .iter()
            .map(|(id, _)| id.as_str())
            .collect();
        assert_eq!(last, ["ytdlp"]);

        let never = StubBackends::default().with("ytdlp", youtube);
        never.fail(
            DEFAULT_DOWNLOAD_BACKEND,
            BackendLookupError::Settings("database is locked".into()),
        );
        // Without slskd and without lossy files there is nothing to search.
        let none = usable_from(&never, &[&SLSKD, &YTDLP], LossyFallback::Never).await;
        assert_eq!(
            none.err().map(|f| f.message),
            Some("No download backends available".to_string())
        );
        assert_eq!(never.asked(), [DEFAULT_DOWNLOAD_BACKEND]);
        // With them, YouTube Music alone is searched.
        let alone = usable_from(&never, &[&SLSKD, &YTDLP], LossyFallback::Auto)
            .await
            .unwrap();
        assert!(alone.primary.is_empty());
        assert_eq!(alone.last_resort.len(), 1);
    }

    #[test]
    fn no_backends_keeps_why_the_default_backend_was_unavailable() {
        let unset =
            BackendLookupError::Backend(SoulseekError::NotConfigured(MissingSetting::Url).into());
        let f = no_backends(&unset);
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::BackendNotConfigured,
                Stage::SourceSearch,
                RetryAdvice::NeedsUser,
                "No download backends available"
            )
        );
        assert_eq!(
            f.user_action.unwrap().code,
            UserActionCode::ConfigureBackend
        );
        assert_eq!(f.cause.unwrap().raw, "slskd URL not configured");
    }

    #[test]
    fn filtered_group_recomputes_score_below_threshold_and_ranks_below_complete_group() {
        // Group A originally had 16 tracks (4 FLAC + 12 low-bitrate 128k MP3) with a high pre-filter score.
        let mut mixed_items = Vec::new();
        for i in 1..=4 {
            let mut flac = file("peer_mixed", &format!("m/{i:02}.flac"), facts("flac", Some(900), 0));
            flac.match_score = 1.0;
            flac.quality_score = 1.0;
            mixed_items.push(flac);
        }
        for i in 5..=16 {
            let mut mp3 = file("peer_mixed", &format!("m/{i:02}.mp3"), facts("mp3", Some(128), 0));
            mp3.match_score = 1.0;
            mp3.quality_score = 0.5;
            mixed_items.push(mp3);
        }
        let mut mixed_group = group("peer_mixed", mixed_items, 0.95);
        mixed_group.expected_count = Some(16);

        // Group B has all 16 tracks in 320k MP3 with score 0.88.
        let mut complete_items = Vec::new();
        for i in 1..=16 {
            let mut mp3 = file("peer_full", &format!("f/{i:02}.mp3"), facts("mp3", Some(320), 0));
            mp3.match_score = 1.0;
            mp3.quality_score = 0.70;
            complete_items.push(mp3);
        }
        let mut complete_group = group("peer_full", complete_items, 0.88);
        complete_group.expected_count = Some(16);

        let filters = SourceFilters {
            min_bitrate_kbps: Some(256),
            ..Default::default()
        };
        let shown = view(
            "s1",
            &[mixed_group, complete_group],
            &filters,
            &HashMap::new(),
            &[],
        );

        assert_eq!(shown.candidates.len(), 2);
        // Complete 16/16 group (original index 1) must now rank ahead of filtered 4/16 group (original index 0).
        assert_eq!(shown.candidates[0].id, "s1:1");
        assert_eq!(shown.candidates[0].group.source, "peer_full");
        assert_eq!(shown.candidates[0].group.item_count, 16);

        assert_eq!(shown.candidates[1].id, "s1:0");
        assert_eq!(shown.candidates[1].group.source, "peer_mixed");
        assert_eq!(shown.candidates[1].group.item_count, 4);
        assert!(
            shown.candidates[1].group.score < 0.70,
            "filtered 4/16 group score should drop well below 0.70, got {}",
            shown.candidates[1].group.score
        );
        assert!(shown.candidates[0].group.score > shown.candidates[1].group.score);
    }

    #[test]
    fn min_bitrate_passes_lossless_estimated_320_and_non_reporting_backends_while_rejecting_128() {
        // 1. Lossless formats with bitrate_kbps: None always pass min_bitrate_kbps: Some(320).
        for ext in ["flac", "alac", "wav", "aiff", "ape", "wv"] {
            let mut lossless_item = file(
                "peer_lossless",
                &format!("l/01.{ext}"),
                facts(ext, None, 0),
            );
            lossless_item.size = None;
            lossless_item.duration = None;
            let shown = view(
                "s1",
                &[group("peer_lossless", vec![lossless_item], 0.9)],
                &SourceFilters {
                    min_bitrate_kbps: Some(320),
                    ..Default::default()
                },
                &HashMap::new(),
                &[],
            );
            assert_eq!(
                shown.candidates.len(),
                1,
                "{ext} with bitrate_kbps: None must pass min_bitrate_kbps: Some(320)"
            );
        }

        // 2. MP3 with bitrate_kbps: None + size/duration estimating 320 kbps passes 320 kbps floor.
        let mut est_320 = file("peer_est", "e/01.mp3", facts("mp3", None, 0));
        est_320.size = Some(8_000_000); // 8 MB over 200s = 320 kbps
        est_320.duration = Some(200);
        let shown_est = view(
            "s1",
            &[group("peer_est", vec![est_320], 0.85)],
            &SourceFilters {
                min_bitrate_kbps: Some(320),
                ..Default::default()
            },
            &HashMap::new(),
            &[],
        );
        assert_eq!(shown_est.candidates.len(), 1);

        // 3. MP3 128 kbps is rejected by min_bitrate_kbps: Some(192).
        let low_mp3 = file("peer_low", "low/01.mp3", facts("mp3", Some(128), 0));
        let shown_low = view(
            "s1",
            &[group("peer_low", vec![low_mp3], 0.85)],
            &SourceFilters {
                min_bitrate_kbps: Some(192),
                ..Default::default()
            },
            &HashMap::new(),
            &[],
        );
        assert!(shown_low.candidates.is_empty());
        assert_eq!(shown_low.dropped_by_filter.bitrate, 1);

        // 4. AirDC++, Internet Archive, and YouTube Music files with bitrate_kbps: None
        //    and no size/duration are not silently dropped by min_bitrate_kbps.
        for (backend, ext) in [
            (shared::airdcpp::BACKEND_ID, "mp3"),
            (shared::archive::BACKEND_ID, "mp3"),
            (shared::ytdlp::BACKEND_ID, "opus"),
        ] {
            let mut item = DownloadableItem {
                size: None,
                duration: None,
                facts: FileFacts {
                    extension: Some(ext.into()),
                    bitrate_kbps: None,
                    ..FileFacts::default()
                },
                ..item_on(backend, "src", "One", &format!("dir/01.{ext}"))
            };
            item.quality = ext.to_uppercase();
            let shown = view(
                "s1",
                &[group("src", vec![item], 0.85)],
                &SourceFilters {
                    min_bitrate_kbps: Some(256),
                    ..Default::default()
                },
                &HashMap::new(),
                &[],
            );
            assert_eq!(
                shown.candidates.len(),
                1,
                "{backend} file with bitrate_kbps: None must not be silently dropped"
            );
        }
    }

    #[test]
    fn view_rescores_completeness_proportionally_when_expected_count_is_none() {
        let mut flac = file("peer_mix", "mix/01.flac", facts("flac", Some(900), 0));
        flac.match_score = 1.0;
        flac.quality_score = 1.0;
        let mp3s: Vec<DownloadableItem> = (2..=4)
            .map(|i| {
                let mut m = file("peer_mix", &format!("mix/{i:02}.mp3"), facts("mp3", Some(320), 0));
                m.match_score = 1.0;
                m.quality_score = 0.8;
                m
            })
            .collect();
        let mut items = vec![flac];
        items.extend(mp3s);
        let mut g = group("peer_mix", items, 0.95);
        g.expected_count = None;

        let shown = view(
            "s1",
            &[g],
            &SourceFilters {
                formats: vec!["flac".into()],
                ..Default::default()
            },
            &HashMap::new(),
            &[],
        );
        assert_eq!(shown.candidates.len(), 1);
        let rescored = &shown.candidates[0].group;
        assert_eq!(rescored.item_count, 1);
        let expected_score = soulbeet::matching::score::group_score(1.0, 0.25, 1.0);
        assert!(
            (rescored.score - expected_score).abs() < 1e-9,
            "expected rescored completeness 1/4 ({expected_score}), got {}",
            rescored.score
        );
    }
}
