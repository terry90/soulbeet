//! Per-user non-blocking, cancellable background runner for fetching missing album cover art
//! and track lyrics.
//!
//! Uses an in-memory per-user coordinator (`BACKFILL_JOBS`) plus `UserTaskGuard` and cooperative
//! cancellation via `tokio::sync::watch`. Already-written files remain safely on disk across
//! cancellations or restarts, and a single Navidrome scan runs at the end of the batch followed
//! by `events::notify_user` so all connected clients refresh immediately.
//!
//! The same job slot, progress and Stop also carry a confirmed replacement (tracks::replacement).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use shared::events::StateDomain;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_care::{
    BackfillEntrySummary, BackfillItemStatus, BackfillJobState, BackfillJobStatus,
    BackfillPreviewReport, BackfillRequest, CareAsset, CareTrackSelection, ReplacementConfirmation,
    MAX_BACKFILL_LIMIT,
};
use sqlx::SqlitePool;
use tokio::sync::{watch, RwLock};
use tracing::{info, warn};

use super::audit::audit_library_with_max_sample;
use super::extras::{
    fetch_artwork_and_lyrics_with_options, review_required, ArtworkOutcome, ExtrasEntry,
    ExtrasFetcher, ExtrasRequest, LiveExtrasFetcher, LyricsOutcome,
};
use super::replacement::{replace_one, take, Replaced, ReviewedFile};
use super::{trigger_and_wait_scan, ScanWaitOutcome, TrackSelection, SCAN_WAIT_MAX, SONGS_PER_CALL};
use crate::auth::{UserCtx, UserId};
use crate::core::delete_guard::{Guard, Listeners, LiveListeners, Origin};
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::library::{album_not_found, navidrome_for};
use crate::globals::UserTaskGuard;
use crate::import_queue::{ImportQueue, IMPORT_QUEUE};

/// Maximum number of recent track entries retained in `BackfillJobStatus`.
const MAX_RECENT_ENTRIES: usize = 50;
/// Politeness delay between tracks so Cover Art Archive and LRCLIB are never hammered.
const TRACK_POLITENESS_DELAY: Duration = Duration::from_millis(200);

/// Cooperative cancellation handle built on `tokio::sync::watch` (zero extra dependencies).
#[derive(Clone)]
pub(crate) struct CancellationToken {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl CancellationToken {
    pub(crate) fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
            rx,
        }
    }

    pub(crate) fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    pub(crate) async fn cancelled(&mut self) {
        if *self.rx.borrow() {
            return;
        }
        while self.rx.changed().await.is_ok() {
            if *self.rx.borrow() {
                return;
            }
        }
    }
}

struct ActiveBackfillJob {
    status: BackfillJobStatus,
    cancel: CancellationToken,
    /// What this listener's runs since the server started looked up in vain.
    tried: TriedLookups,
}

/// Per-user coordinator storing the latest or active backfill job, keyed by `user_id`.
static BACKFILL_JOBS: LazyLock<RwLock<HashMap<String, ActiveBackfillJob>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Returns the caller's latest or currently active backfill job status, if any.
pub(crate) async fn status_for_user(user_id: &str) -> Option<BackfillJobStatus> {
    let map = BACKFILL_JOBS.read().await;
    map.get(user_id).map(|job| job.status.clone())
}

/// Requests cooperative cancellation of the caller's active backfill job, and says so on every
/// connected client while the current song is finished.
pub(crate) async fn cancel_for_user(user: &UserId) -> Option<BackfillJobStatus> {
    let status = {
        let mut map = BACKFILL_JOBS.write().await;
        let job = map.get_mut(&user.to_string())?;
        if !job.status.state.is_terminal() {
            job.cancel.cancel();
            job.status.stopping = true;
        }
        job.status.clone()
    };
    if status.stopping {
        crate::events::broadcast_library_care_progress(user, status.clone());
    }
    Some(status)
}

/// Clears a test user's job entry from the coordinator (test helper only).
#[cfg(test)]
pub(crate) async fn clear_for_user(user_id: &str) {
    let mut map = BACKFILL_JOBS.write().await;
    map.remove(user_id);
}

fn map_artwork_status(outcome: &ArtworkOutcome) -> BackfillItemStatus {
    match outcome.status.as_str() {
        "already_present" => BackfillItemStatus::AlreadyPresent,
        "would_write" => BackfillItemStatus::WouldWrite,
        "written" => BackfillItemStatus::Written,
        "not_found" => BackfillItemStatus::NotFound,
        "skipped" => BackfillItemStatus::Skipped,
        _ => BackfillItemStatus::Error,
    }
}

fn map_lyrics_status(outcome: &LyricsOutcome) -> BackfillItemStatus {
    match outcome.status.as_str() {
        "already_present" => BackfillItemStatus::AlreadyPresent,
        "would_write" => BackfillItemStatus::WouldWrite,
        "written" => BackfillItemStatus::Written,
        "not_found" => BackfillItemStatus::NotFound,
        _ => BackfillItemStatus::Error,
    }
}

fn sanitize_note(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("discovery") {
        return Some("Pending discovery track skipped until kept in your library.".into());
    }
    if lower.contains("folder") || lower.contains("outside") || lower.contains("not own") {
        return Some("Track is outside your personal library folders.".into());
    }
    if lower.contains("no song") || lower.contains("not found") {
        return Some("Track could not be found in your library.".into());
    }
    if lower.contains("http") || lower.contains("timeout") || lower.contains("failed") {
        return Some("Could not reach artwork or lyrics lookup right now.".into());
    }
    Some("Skipped for safety.".into())
}

fn summarize_entry(entry: &ExtrasEntry) -> BackfillEntrySummary {
    match &entry.outcome {
        Ok(item) => {
            let artwork_status = item.artwork.as_ref().map(map_artwork_status);
            let lyrics_status = item.lyrics.as_ref().map(map_lyrics_status);
            let synced_lyrics = item.lyrics.as_ref().and_then(|l| l.synced);
            let raw_err = item
                .artwork
                .as_ref()
                .and_then(|a| a.error.as_deref())
                .or_else(|| item.lyrics.as_ref().and_then(|l| l.error.as_deref()));
            BackfillEntrySummary {
                song_id: item.song_id.clone(),
                title: item.song.title.clone(),
                artist: item.song.artist.clone().unwrap_or_default(),
                album: item.song.album.clone().unwrap_or_default(),
                artwork_status,
                lyrics_status,
                synced_lyrics,
                note: sanitize_note(raw_err),
            }
        }
        Err(failure) => BackfillEntrySummary {
            song_id: entry.song_id.clone(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            artwork_status: None,
            lyrics_status: None,
            synced_lyrics: None,
            note: sanitize_note(Some(&failure.message)),
        },
    }
}

/// What a selection comes to: the songs to look at, and how many more wait for a later run.
#[derive(Debug, Default)]
pub(crate) struct ChosenSongs {
    pub song_ids: Vec<String>,
    pub waiting: usize,
}

/// Lookups that found nothing or failed, with when each was last tried.
type TriedLookups = HashMap<(CareAsset, String), Instant>;

/// Resolves a `CareTrackSelection` into a deduplicated, bounded list of Navidrome song IDs
/// belonging to the caller's scope. What `tried` holds comes last, so runs that find nothing for
/// the first songs still reach the others.
pub(crate) async fn resolve_selection_song_ids(
    db: &SqlitePool,
    listeners: &dyn Listeners,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    req: &BackfillRequest,
    tried: &TriedLookups,
) -> Result<ChosenSongs, Failure> {
    if !req.artwork && !req.lyrics {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Choose at least cover art or lyrics before running a backfill.",
        ));
    }

    let user = ctx.id();
    let mut ordered = Vec::new();
    let mut seen = HashSet::new();
    fn push_unique(ordered: &mut Vec<String>, seen: &mut HashSet<String>, id: String) {
        let trimmed = id.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            ordered.push(trimmed.to_string());
        }
    }

    match &req.selection {
        CareTrackSelection::Songs { song_ids } => {
            for id in song_ids {
                push_unique(&mut ordered, &mut seen, id.clone());
            }
            if ordered.is_empty() || ordered.len() > MAX_BACKFILL_LIMIT {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!(
                        "Select between 1 and {MAX_BACKFILL_LIMIT} tracks for a backfill run."
                    ),
                ));
            }
        }
        CareTrackSelection::Album { album_id } => {
            let aid = album_id.trim();
            if aid.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "Choose an album before running a backfill.",
                ));
            }
            let album = listeners
                .album(&user, aid)
                .await
                .map_err(|e| e.failure(Stage::Retag, e.to_string()))?
                .ok_or_else(|| album_not_found(aid))?;
            if album.song.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "This album has no tracks to update.",
                ));
            }
            for s in album.song {
                push_unique(&mut ordered, &mut seen, s.id);
            }
            ordered.truncate(MAX_BACKFILL_LIMIT);
        }
        CareTrackSelection::AllMissingFromAudit { folder_id, limit } => {
            let cap = (*limit).clamp(1, MAX_BACKFILL_LIMIT);
            let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck).await?;
            let report = audit_library_with_max_sample(
                db,
                &navi,
                music_path,
                ctx,
                folder_id.as_deref(),
                usize::MAX,
                usize::MAX,
                true,
            )
            .await?;

            let mut missing = Vec::new();
            if req.artwork {
                for issue in report.missing_cover_art {
                    let song_id = match (issue.sample_song_id, issue.album_id) {
                        (Some(song_id), _) => Some(song_id),
                        (None, Some(album_id)) => match listeners.album(&user, &album_id).await {
                            Ok(Some(album)) => album.song.into_iter().next().map(|s| s.id),
                            _ => None,
                        },
                        (None, None) => None,
                    };
                    missing.extend(song_id.map(|id| (CareAsset::Artwork, id)));
                }
            }
            if req.lyrics {
                let songs = report.missing_lyrics.into_iter();
                missing.extend(songs.map(|issue| (CareAsset::Lyrics, issue.song_id)));
            }
            let (mut known, fresh): (Vec<_>, Vec<_>) = missing
                .into_iter()
                .partition(|lookup| tried.contains_key(lookup));
            // The longest ago first, so that every song has its turn again.
            known.sort_by_key(|lookup| tried.get(lookup).copied());
            for (_, id) in fresh {
                push_unique(&mut ordered, &mut seen, id);
            }
            let waiting = ordered.len().saturating_sub(cap);
            for (_, id) in known {
                push_unique(&mut ordered, &mut seen, id);
            }
            ordered.truncate(cap);
            return Ok(ChosenSongs {
                song_ids: ordered,
                waiting,
            });
        }
    }

    Ok(ChosenSongs {
        song_ids: ordered,
        waiting: 0,
    })
}

/// Runs a safe dry-run preview (`writes zero bytes`) across up to `SONGS_PER_CALL` (25) tracks.
pub(crate) async fn preview_backfill_in(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    fetcher: &dyn ExtrasFetcher,
    ctx: &UserCtx,
    req: &BackfillRequest,
) -> Result<BackfillPreviewReport, Failure> {
    let all_ids = resolve_selection_song_ids(
        guard.db,
        guard.listeners,
        navidrome,
        guard.music_path,
        ctx,
        req,
        &TriedLookups::new(),
    )
    .await?
    .song_ids;

    let total_matching = all_ids.len();
    if total_matching == 0 {
        return Ok(BackfillPreviewReport::default());
    }

    let sample_ids: Vec<String> = all_ids.into_iter().take(SONGS_PER_CALL).collect();
    let extras_req = ExtrasRequest {
        selection: TrackSelection::Songs(sample_ids),
        artwork: req.artwork,
        lyrics: req.lyrics,
        dry_run: true,
        overwrite: req.overwrite,
    };

    let report = fetch_artwork_and_lyrics_with_options(
        guard, navidrome, queue, ctx, fetcher, extras_req, true, None,
    )
    .await?;

    let mut preview = BackfillPreviewReport {
        total_matching,
        previewed_count: report.entries.len(),
        ..Default::default()
    };

    for entry in &report.entries {
        let summary = summarize_entry(entry);
        match summary.artwork_status {
            Some(BackfillItemStatus::WouldWrite) => preview.would_write_artwork += 1,
            Some(BackfillItemStatus::AlreadyPresent) => preview.already_present += 1,
            Some(BackfillItemStatus::NotFound) => preview.not_found += 1,
            Some(BackfillItemStatus::Error) => preview.errors += 1,
            _ => {}
        }
        match summary.lyrics_status {
            Some(BackfillItemStatus::WouldWrite) => preview.would_write_lyrics += 1,
            Some(BackfillItemStatus::AlreadyPresent) => preview.already_present += 1,
            Some(BackfillItemStatus::NotFound) => preview.not_found += 1,
            Some(BackfillItemStatus::Error) => preview.errors += 1,
            _ => {}
        }
        if entry.outcome.is_err() {
            preview.errors += 1;
        }
        preview.entries.push(summary);
    }

    Ok(preview)
}

/// What a run works with: live services in production, fakes in tests.
struct JobDeps {
    db: SqlitePool,
    listeners: Arc<dyn Listeners>,
    navidrome: Arc<dyn NavidromeOf>,
    queue: ImportQueue,
    fetcher: Arc<dyn ExtrasFetcher>,
    music_path: Option<PathBuf>,
    politeness_delay: Duration,
}

impl JobDeps {
    fn live() -> JobDeps {
        JobDeps {
            db: crate::db::DB.clone(),
            listeners: Arc::new(LiveListeners),
            navidrome: Arc::new(ServerNavidrome),
            queue: IMPORT_QUEUE.clone(),
            fetcher: Arc::new(LiveExtrasFetcher::new()),
            music_path: crate::config::CONFIG
                .navidrome_music_path()
                .map(Path::to_path_buf),
            politeness_delay: TRACK_POLITENESS_DELAY,
        }
    }
}

/// What one run does, in the order it does it.
enum Work {
    Add {
        req: BackfillRequest,
        chosen: ChosenSongs,
    },
    Replace(Vec<ReviewedFile>),
}

impl Work {
    fn first_status(&self) -> BackfillJobStatus {
        let (total, artwork, lyrics, waiting) = match self {
            Work::Add { req, chosen } => (
                chosen.song_ids.len(),
                req.artwork,
                req.lyrics,
                chosen.waiting,
            ),
            Work::Replace(files) => {
                let any = |asset| files.iter().any(|f| f.shown.asset == asset);
                (
                    files.len(),
                    any(CareAsset::Artwork),
                    any(CareAsset::Lyrics),
                    0,
                )
            }
        };
        BackfillJobStatus {
            job_id: uuid::Uuid::new_v4().to_string(),
            state: match total {
                0 => BackfillJobState::Completed,
                _ => BackfillJobState::Running,
            },
            total,
            processed: 0,
            artwork_written: 0,
            lyrics_written: 0,
            skipped: 0,
            not_found: 0,
            errors: 0,
            current_label: None,
            scan_status: None,
            error_message: None,
            recent_entries: Vec::new(),
            artwork,
            lyrics,
            replacing: matches!(self, Work::Replace(_)),
            stopping: false,
            artwork_not_found: 0,
            lyrics_not_found: 0,
            waiting,
            kept_changed: 0,
            kept_better: 0,
            missed: Vec::new(),
        }
    }
}

fn already_running() -> Failure {
    Failure::new(
        FailureCode::AlreadyRunning,
        Stage::Input,
        RetryAdvice::SameSourceLater,
        "A cover art and lyrics update is already running for your account.",
    )
}

fn is_running(jobs: &HashMap<String, ActiveBackfillJob>, user_id: &str) -> bool {
    jobs.get(user_id)
        .is_some_and(|job| !job.status.state.is_terminal())
}

/// Starts a non-blocking, throttled, cancellable background backfill job for `ctx` using live
/// server dependencies.
pub(crate) async fn start_backfill_job(
    ctx: UserCtx,
    req: BackfillRequest,
) -> Result<BackfillJobStatus, Failure> {
    start_adding(JobDeps::live(), ctx, req).await
}

/// Replaces the confirmed files of the web or desktop review `confirmation` names, as a job.
pub(crate) async fn start_replacement_job(
    ctx: UserCtx,
    confirmation: ReplacementConfirmation,
) -> Result<BackfillJobStatus, Failure> {
    start_replacing(JobDeps::live(), ctx, confirmation, Instant::now()).await
}

async fn start_adding(
    deps: JobDeps,
    ctx: UserCtx,
    req: BackfillRequest,
) -> Result<BackfillJobStatus, Failure> {
    if req.overwrite {
        return Err(review_required());
    }
    let tried = {
        let jobs = BACKFILL_JOBS.read().await;
        if is_running(&jobs, &ctx.user_id) {
            return Err(already_running());
        }
        (jobs.get(&ctx.user_id).map(|job| job.tried.clone())).unwrap_or_default()
    };
    let chosen = resolve_selection_song_ids(
        &deps.db,
        deps.listeners.as_ref(),
        deps.navidrome.as_ref(),
        deps.music_path.as_deref(),
        &ctx,
        &req,
        &tried,
    )
    .await?;
    start_job(deps, ctx, move || Ok(Work::Add { req, chosen })).await
}

async fn start_replacing(
    deps: JobDeps,
    ctx: UserCtx,
    confirmation: ReplacementConfirmation,
    now: Instant,
) -> Result<BackfillJobStatus, Failure> {
    let user = ctx.id();
    // Taken only once the slot is free, so a refused start never uses up the review.
    let work = move || {
        let picked = Some(&confirmation.file_ids[..]);
        take(&user, &Origin::Ui, &confirmation.review_id, picked, now).map(Work::Replace)
    };
    start_job(deps, ctx, work).await
}

/// Runs what `work` hands out in the listener's one job slot. `work` is asked while the slot is
/// held, so of two starts at once only one gets it.
async fn start_job(
    deps: JobDeps,
    ctx: UserCtx,
    work: impl FnOnce() -> Result<Work, Failure>,
) -> Result<BackfillJobStatus, Failure> {
    // Acquire task guard BEFORE marking the job as Running so HTTP cancellation while
    // awaiting the guard cannot strand a phantom Running entry in BACKFILL_JOBS.
    let task_guard = UserTaskGuard::acquire(ctx.id()).await;
    let cancel = CancellationToken::new();
    let (work, initial) = {
        let mut map = BACKFILL_JOBS.write().await;
        if is_running(&map, &ctx.user_id) {
            return Err(already_running());
        }
        let work = work()?;
        let initial = work.first_status();
        let tried = (map.remove(&ctx.user_id).map(|job| job.tried)).unwrap_or_default();
        map.insert(
            ctx.user_id.clone(),
            ActiveBackfillJob {
                status: initial.clone(),
                cancel: cancel.clone(),
                tried,
            },
        );
        (work, initial)
    };
    crate::events::broadcast_library_care_progress(&ctx.id(), initial.clone());
    if initial.state.is_terminal() {
        return Ok(initial);
    }

    let status = initial.clone();
    let cleanup_guard = BackfillCleanupGuard {
        user_id: ctx.user_id.clone(),
        ctx: ctx.clone(),
        job_id: initial.job_id.clone(),
        completed: false,
    };
    tokio::spawn(async move {
        let _task_guard = task_guard;
        let mut cleanup_guard = cleanup_guard;
        let mut job = Job {
            deps,
            ctx,
            cancel,
            status,
        };
        match work {
            Work::Add { req, chosen } => job.add(req, chosen.song_ids).await,
            Work::Replace(files) => job.replace(files).await,
        }
        job.finish().await;
        cleanup_guard.completed = true;
    });

    Ok(initial)
}

/// RAII safety guard that transitions an active backfill job to `Failed` if the worker task
/// unwinds on panic or is aborted before reaching a terminal state, preventing permanent per-user
/// lockout in `BACKFILL_JOBS`.
struct BackfillCleanupGuard {
    user_id: String,
    ctx: UserCtx,
    job_id: String,
    completed: bool,
}

impl Drop for BackfillCleanupGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        let user_id = self.user_id.clone();
        let ctx = self.ctx.clone();
        let job_id = self.job_id.clone();
        let fail_msg =
            "Cover art and lyrics update stopped unexpectedly. You can start it again.".to_string();

        if let Ok(mut map) = BACKFILL_JOBS.try_write() {
            if let Some(job) = map.get_mut(&user_id) {
                if job.status.job_id == job_id && !job.status.state.is_terminal() {
                    job.status.state = BackfillJobState::Failed;
                    job.status.current_label = None;
                    job.status.error_message = Some(fail_msg);
                    crate::events::broadcast_library_care_progress(&ctx.id(), job.status.clone());
                }
            }
            return;
        }

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut map = BACKFILL_JOBS.write().await;
                if let Some(job) = map.get_mut(&user_id) {
                    if job.status.job_id == job_id && !job.status.state.is_terminal() {
                        job.status.state = BackfillJobState::Failed;
                        job.status.current_label = None;
                        job.status.error_message = Some(fail_msg);
                        crate::events::broadcast_library_care_progress(
                            &ctx.id(),
                            job.status.clone(),
                        );
                    }
                }
            });
        }
    }
}

/// A running job. `status` is what every client is told.
struct Job {
    deps: JobDeps,
    ctx: UserCtx,
    cancel: CancellationToken,
    status: BackfillJobStatus,
}

impl Job {
    /// The songs that were missed are many and only read at the end, so they wait for it.
    async fn publish(&mut self) {
        let running = !self.status.state.is_terminal();
        self.status.stopping = running && self.cancel.is_cancelled();
        let mut told = self.status.clone();
        if running {
            told.missed.clear();
        }
        if let Some(job) = BACKFILL_JOBS.write().await.get_mut(&self.ctx.user_id) {
            if job.status.job_id == told.job_id {
                job.status = told.clone();
            }
        }
        crate::events::broadcast_library_care_progress(&self.ctx.id(), told);
    }

    async fn name(&mut self, artist: &str, title: &str) {
        self.status.current_label = Some(match artist.trim() {
            "" => title.trim().to_string(),
            artist => format!("{artist} - {}", title.trim()),
        });
        self.publish().await;
    }

    /// `failed` is a song that could not be looked at. `shares_cover` is one whose album's cover
    /// an earlier song of the run already answered for.
    async fn record(&mut self, summary: BackfillEntrySummary, failed: bool, shares_cover: bool) {
        use BackfillItemStatus::{AlreadyPresent, Error, NotFound, Skipped, Written};
        let assets = [
            (CareAsset::Artwork, summary.artwork_status),
            (CareAsset::Lyrics, summary.lyrics_status),
        ];
        let any = |wanted: &[BackfillItemStatus]| {
            (assets.iter()).any(|(_, status)| status.is_some_and(|st| wanted.contains(&st)))
        };
        if failed || any(&[Error]) {
            self.status.errors += 1;
        } else if !any(&[Written]) {
            if any(&[NotFound]) {
                self.status.not_found += 1;
            } else if any(&[AlreadyPresent, Skipped]) {
                self.status.skipped += 1;
            }
        }

        let missed = BackfillEntrySummary {
            artwork_status: summary.artwork_status.filter(|_| !shares_cover),
            ..summary.clone()
        };
        let is = |status, wanted| usize::from(status == Some(wanted));
        self.status.artwork_not_found += is(missed.artwork_status, NotFound);
        self.status.lyrics_not_found += is(missed.lyrics_status, NotFound);
        let unsettled = |status| matches!(status, Some(NotFound | Error));
        if failed || unsettled(missed.artwork_status) || unsettled(missed.lyrics_status) {
            self.status.missed.push(missed);
        }

        let wanted = [self.status.artwork, self.status.lyrics];
        if let Some(job) = BACKFILL_JOBS.write().await.get_mut(&self.ctx.user_id) {
            for ((asset, status), wanted) in assets.into_iter().zip(wanted) {
                if unsettled(status) || (failed && wanted) {
                    (job.tried).insert((asset, summary.song_id.clone()), Instant::now());
                }
            }
        }
        self.status.recent_entries.push(summary);
        let excess = self
            .status
            .recent_entries
            .len()
            .saturating_sub(MAX_RECENT_ENTRIES);
        self.status.recent_entries.drain(0..excess);
    }

    async fn item_done(&mut self) {
        self.status.processed += 1;
        self.publish().await;
        let delay = self.deps.politeness_delay;
        if !delay.is_zero() && self.status.processed < self.status.total {
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = self.cancel.cancelled() => {}
            }
        }
    }

    async fn add(&mut self, req: BackfillRequest, song_ids: Vec<String>) {
        let mut art_cache: HashMap<PathBuf, ArtworkOutcome> = HashMap::new();
        for song_id in song_ids {
            if self.cancel.is_cancelled() {
                break;
            }
            let (db, listeners) = (self.deps.db.clone(), self.deps.listeners.clone());
            let music_path = self.deps.music_path.clone();
            let guard = Guard::new(&db, listeners.as_ref(), music_path.as_deref());
            let song = guard
                .read_song(&self.ctx.id(), &song_id)
                .await
                .ok()
                .flatten();
            if let Some(song) = &song {
                self.name(&song.artist, &song.title).await;
            }
            let covers_answered = art_cache.len();
            let single_req = ExtrasRequest {
                selection: TrackSelection::Songs(vec![song_id.clone()]),
                artwork: req.artwork,
                lyrics: req.lyrics,
                dry_run: false,
                overwrite: false,
            };
            let entries = match fetch_artwork_and_lyrics_with_options(
                &guard,
                self.deps.navidrome.as_ref(),
                &self.deps.queue,
                &self.ctx,
                self.deps.fetcher.as_ref(),
                single_req,
                true,
                Some(&mut art_cache),
            )
            .await
            {
                Ok(report) => {
                    self.status.artwork_written += report.artwork_files_written;
                    self.status.lyrics_written += report.lyrics_files_written;
                    report.entries
                }
                Err(failure) => {
                    warn!(
                        "Library care backfill track {} failed for user {}: {}",
                        song_id, self.ctx.user_id, failure.message
                    );
                    vec![ExtrasEntry {
                        song_id,
                        outcome: Err(failure),
                    }]
                }
            };
            for entry in &entries {
                let mut summary = summarize_entry(entry);
                if let (true, Some(song)) = (entry.outcome.is_err(), &song) {
                    summary.title = song.title.clone();
                    summary.artist = song.artist.clone();
                    summary.album = song.album.clone();
                }
                let shares_cover = art_cache.len() == covers_answered;
                self.record(summary, entry.outcome.is_err(), shares_cover)
                    .await;
            }
            self.item_done().await;
        }
    }

    async fn replace(&mut self, files: Vec<ReviewedFile>) {
        for file in files {
            if self.cancel.is_cancelled() {
                break;
            }
            self.name(&file.shown.artist, &file.shown.title).await;
            let (db, listeners) = (self.deps.db.clone(), self.deps.listeners.clone());
            let music_path = self.deps.music_path.clone();
            let guard = Guard::new(&db, listeners.as_ref(), music_path.as_deref());
            let outcome = replace_one(
                &guard,
                &self.deps.queue,
                self.deps.fetcher.as_ref(),
                &self.ctx,
                &Origin::Ui,
                &file,
            )
            .await;
            let item = match &outcome {
                Replaced::Written => BackfillItemStatus::Written,
                Replaced::NotFound => BackfillItemStatus::NotFound,
                Replaced::Changed | Replaced::NoBetter => BackfillItemStatus::Skipped,
                Replaced::Failed(_) => BackfillItemStatus::Error,
            };
            let written = usize::from(outcome == Replaced::Written);
            self.status.kept_changed += usize::from(outcome == Replaced::Changed);
            self.status.kept_better += usize::from(outcome == Replaced::NoBetter);
            let mut summary = BackfillEntrySummary {
                song_id: file.shown.song_id,
                title: file.shown.title,
                artist: file.shown.artist,
                album: file.shown.album,
                artwork_status: None,
                lyrics_status: None,
                synced_lyrics: None,
                note: None,
            };
            match file.shown.asset {
                CareAsset::Artwork => {
                    self.status.artwork_written += written;
                    summary.artwork_status = Some(item);
                }
                CareAsset::Lyrics => {
                    self.status.lyrics_written += written;
                    summary.lyrics_status = Some(item);
                }
            }
            self.record(summary, false, false).await;
            self.item_done().await;
        }
    }

    async fn finish(&mut self) {
        let was_cancelled = self.cancel.is_cancelled();
        self.status.current_label = None;

        if self.status.artwork_written > 0 || self.status.lyrics_written > 0 {
            self.status.state = BackfillJobState::Scanning;
            self.publish().await;

            let user = self.ctx.id();
            let scan_status = match self.deps.navidrome.navidrome_of(&user).await {
                Ok(own_navi) => {
                    let outcome = trigger_and_wait_scan(
                        &self.deps.db,
                        self.deps.navidrome.as_ref(),
                        &user,
                        &own_navi,
                        Stage::Index,
                        SCAN_WAIT_MAX,
                    )
                    .await;
                    match outcome {
                        ScanWaitOutcome::Completed => "completed",
                        ScanWaitOutcome::NoScanAccount => "no_scan_account",
                        ScanWaitOutcome::TimedOut => "timed_out",
                        ScanWaitOutcome::Failed(_) => "failed",
                    }
                    .to_string()
                }
                Err(_) => "no_scan_account".to_string(),
            };
            self.status.scan_status = Some(scan_status);
            crate::events::notify_user(&user, &[StateDomain::Library], None, None);
        }

        self.status.state = if was_cancelled {
            BackfillJobState::Cancelled
        } else {
            BackfillJobState::Completed
        };
        info!(
            "Library care backfill {} finished for user {} (state={:?}, art={}, lyrics={}, errors={})",
            self.status.job_id,
            self.ctx.user_id,
            self.status.state,
            self.status.artwork_written,
            self.status.lyrics_written,
            self.status.errors
        );
        self.publish().await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use shared::download::DownloadEvent;
    use shared::library_care::{BackfillItemStatus, ReplacementReview, ReplacementReviewRequest};
    use soulbeet::navidrome::models::NativeSong;

    use super::*;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::jobs::runner::Acquire;
    use crate::core::test_ctx;
    use crate::core::tracks::extras::{FetchedArt, FetchedLyrics};
    use crate::core::tracks::replacement::{
        review_library_in, review_songs_in, reviewed_picture, REVIEW_LIFETIME,
    };
    use crate::test_navidrome::{NavidromeFor, NavidromeStub};

    /// A picture of `side` by `side` pixels.
    fn picture(side: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(side, side)
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    /// Finds these for every song.
    struct Finds {
        art: Result<Option<Vec<u8>>, &'static str>,
        lyrics: Result<Option<&'static str>, &'static str>,
    }

    #[async_trait]
    impl ExtrasFetcher for Finds {
        async fn fetch_cover_art(
            &self,
            _: Option<&str>,
            _: Option<&str>,
            _: &str,
            _: &str,
        ) -> Result<Option<FetchedArt>, String> {
            let art = |bytes| FetchedArt {
                bytes,
                ext: "jpg",
                source: "coverartarchive:test".into(),
            };
            Ok(self.art.clone()?.map(art))
        }

        async fn fetch_lyrics(
            &self,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: Option<u32>,
        ) -> Result<Option<FetchedLyrics>, String> {
            let lyrics = |content: &str| FetchedLyrics {
                lyricsfile: None,
                content: content.into(),
                synced: content.starts_with('['),
                source: "lrclib".into(),
            };
            Ok(self.lyrics?.map(lyrics))
        }
    }

    struct TestExtrasFetcher {
        delay: Duration,
        art_calls: AtomicUsize,
        lyrics_calls: AtomicUsize,
    }

    impl TestExtrasFetcher {
        fn fast() -> Self {
            Self {
                delay: Duration::ZERO,
                art_calls: AtomicUsize::new(0),
                lyrics_calls: AtomicUsize::new(0),
            }
        }

        fn slow(delay: Duration) -> Self {
            Self {
                delay,
                art_calls: AtomicUsize::new(0),
                lyrics_calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl ExtrasFetcher for TestExtrasFetcher {
        async fn fetch_cover_art(
            &self,
            _release_mbid: Option<&str>,
            _recording_mbid: Option<&str>,
            _artist: &str,
            _album: &str,
        ) -> Result<Option<FetchedArt>, String> {
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            self.art_calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some(FetchedArt {
                bytes: picture(8),
                ext: "jpg",
                source: "coverartarchive:test".into(),
            }))
        }

        async fn fetch_lyrics(
            &self,
            _artist: &str,
            _title: &str,
            _album: Option<&str>,
            _duration_s: Option<u32>,
        ) -> Result<Option<FetchedLyrics>, String> {
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            self.lyrics_calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some(FetchedLyrics {
                lyricsfile: None,
                content: "[00:01.00] Hello world".into(),
                synced: true,
                source: "lrclib".into(),
            }))
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_backfill_job_with(
        db: SqlitePool,
        listeners: Arc<dyn Listeners>,
        navidrome: Arc<dyn NavidromeOf>,
        queue: ImportQueue,
        fetcher: Arc<dyn ExtrasFetcher>,
        music_path: Option<PathBuf>,
        ctx: UserCtx,
        req: BackfillRequest,
        politeness_delay: Duration,
    ) -> Result<BackfillJobStatus, Failure> {
        let deps = JobDeps {
            db,
            listeners,
            navidrome,
            queue,
            fetcher,
            music_path,
            politeness_delay,
        };
        start_adding(deps, ctx, req).await
    }

    async fn wait_until_terminal(user_id: &str) -> BackfillJobStatus {
        for _ in 0..100 {
            if let Some(st) = status_for_user(user_id).await {
                if st.state.is_terminal() {
                    return st;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("backfill job for {user_id} did not reach terminal state in time");
    }

    #[tokio::test]
    async fn preview_writes_zero_bytes_and_reports_would_write() {
        let lib = Library::new().await;
        let stub = NavidromeStub::start();
        let navi_of = NavidromeFor(Ok(stub.client()));
        let fetcher = TestExtrasFetcher::fast();
        let (acq, _) = Acquire::for_test(lib.db.clone());

        let preview = preview_backfill_in(
            &lib.guard(),
            &navi_of,
            &acq.queue,
            &fetcher,
            &test_ctx("alice"),
            &BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["s1".into()],
                },
                artwork: true,
                lyrics: true,
                overwrite: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(preview.total_matching, 1);
        assert_eq!(preview.previewed_count, 1);
        assert_eq!(preview.would_write_artwork, 1);
        assert_eq!(preview.would_write_lyrics, 1);
        assert_eq!(
            preview.entries[0].artwork_status,
            Some(BackfillItemStatus::WouldWrite)
        );
        assert_eq!(
            preview.entries[0].lyrics_status,
            Some(BackfillItemStatus::WouldWrite)
        );
        assert!(!lib.root.join("music/alice/A/cover.jpg").exists());
        assert!(!lib.root.join("music/alice/A/x.lrc").exists());
    }

    #[tokio::test]
    async fn overwrite_never_starts_a_job_or_touches_an_existing_file() {
        let lib = Library::new().await;
        let uid = lib.listener("bf-over", &["A/x.flac"]).await;
        let dir = lib.root.join("music").join(&uid).join("A");
        std::fs::write(dir.join("cover.jpg"), b"old-art").unwrap();
        std::fs::write(dir.join("x.lrc"), b"old-lyrics").unwrap();
        let stub = NavidromeStub::start();
        let (acq, _) = Acquire::for_test(lib.db.clone());

        let refused = start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            Arc::new(NavidromeFor(Ok(stub.client()))),
            acq.queue.clone(),
            Arc::new(TestExtrasFetcher::fast()),
            None,
            test_ctx(&uid),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec![format!("{uid}-0")],
                },
                artwork: true,
                lyrics: true,
                overwrite: true,
            },
            Duration::ZERO,
        )
        .await;

        assert_eq!(refused.unwrap_err().code, FailureCode::InvalidInput);
        assert!(status_for_user(&uid).await.is_none());
        assert_eq!(std::fs::read(dir.join("cover.jpg")).unwrap(), b"old-art");
        assert_eq!(std::fs::read(dir.join("x.lrc")).unwrap(), b"old-lyrics");
    }

    #[tokio::test]
    async fn a_file_that_appears_during_the_lookup_is_kept() {
        let lib = Library::new().await;
        let uid = lib.listener("bf-appear", &["A/x.flac"]).await;
        let dir = lib.root.join("music").join(&uid).join("A");
        let stub = NavidromeStub::start();
        let (acq, _) = Acquire::for_test(lib.db.clone());

        start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            Arc::new(NavidromeFor(Ok(stub.client()))),
            acq.queue.clone(),
            Arc::new(TestExtrasFetcher::slow(Duration::from_millis(150))),
            None,
            test_ctx(&uid),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec![format!("{uid}-0")],
                },
                artwork: true,
                lyrics: true,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        std::fs::write(dir.join("cover.jpg"), b"their-art").unwrap();
        std::fs::write(dir.join("x.lrc"), b"their-lyrics").unwrap();

        let done = wait_until_terminal(&uid).await;
        assert_eq!((done.artwork_written, done.lyrics_written), (0, 0));
        assert_eq!(done.errors, 0);
        assert_eq!(std::fs::read(dir.join("cover.jpg")).unwrap(), b"their-art");
        assert_eq!(std::fs::read(dir.join("x.lrc")).unwrap(), b"their-lyrics");
        clear_for_user(&uid).await;
    }

    #[tokio::test]
    async fn covers_alone_never_ask_for_lyrics() {
        let lib = Library::new().await;
        let uid = lib.listener("bf-covers", &["A/x.flac", "B/y.flac"]).await;
        let stub = NavidromeStub::start();
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let fetcher = Arc::new(TestExtrasFetcher::fast());

        start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            Arc::new(NavidromeFor(Ok(stub.client()))),
            acq.queue.clone(),
            fetcher.clone(),
            None,
            test_ctx(&uid),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec![format!("{uid}-0"), format!("{uid}-1")],
                },
                artwork: true,
                lyrics: false,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();

        let done = wait_until_terminal(&uid).await;
        assert_eq!(done.artwork_written, 2);
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 0);
        clear_for_user(&uid).await;
    }

    #[tokio::test]
    async fn background_backfill_writes_files_emits_ws_progress_and_notifies_library_domain() {
        let lib = Library::new().await;
        let uid = format!("bf-ok-{}", uuid::Uuid::new_v4());
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) VALUES (?, ?, 'x', 'cipher')",
        )
        .bind(&uid)
        .bind(&uid)
        .execute(&lib.db)
        .await
        .unwrap();
        lib.folder(&uid, "u-music", "music/bf-ok", false).await;
        lib.song("s-ok", "bf-ok/A/x.flac", b"audio");
        lib.fake.sees(&uid, "s-ok");

        let ctx = test_ctx(&uid);
        let sender = crate::globals::get_or_create_user_channel(&ctx.id()).await;
        let mut rx = sender.subscribe();
        let rev_before = crate::events::current_revisions(&ctx.id()).library;

        let stub = NavidromeStub::start();
        let navi_of: Arc<dyn NavidromeOf> = Arc::new(NavidromeFor(Ok(stub.client())));
        let fetcher: Arc<dyn ExtrasFetcher> = Arc::new(TestExtrasFetcher::fast());
        let (acq, _) = Acquire::for_test(lib.db.clone());

        let started = start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            navi_of,
            acq.queue.clone(),
            fetcher,
            None,
            ctx.clone(),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["s-ok".into()],
                },
                artwork: true,
                lyrics: true,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
        assert_eq!(started.state, BackfillJobState::Running);

        let final_status = wait_until_terminal(&uid).await;
        assert_eq!(final_status.state, BackfillJobState::Completed);
        assert_eq!(final_status.processed, 1);
        assert_eq!(final_status.artwork_written, 1);
        assert_eq!(final_status.lyrics_written, 1);
        assert_eq!(final_status.errors, 0);

        assert!(lib.root.join("music/bf-ok/A/cover.jpg").exists());
        assert!(lib.root.join("music/bf-ok/A/x.lrc").exists());

        let rev_after = crate::events::current_revisions(&ctx.id()).library;
        assert!(
            rev_after > rev_before,
            "StateDomain::Library must advance after writing artwork/lyrics"
        );

        let mut saw_progress = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, DownloadEvent::LibraryCareProgress(_)) {
                saw_progress = true;
            }
        }
        assert!(saw_progress, "expected LibraryCareProgress WS frames");

        clear_for_user(&uid).await;
    }

    #[tokio::test]
    async fn backfill_rejects_concurrent_job_and_honors_cooperative_cancellation() {
        let lib = Library::new().await;
        let uid = format!("bf-cancel-{}", uuid::Uuid::new_v4());
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) VALUES (?, ?, 'x', 'cipher')",
        )
        .bind(&uid)
        .bind(&uid)
        .execute(&lib.db)
        .await
        .unwrap();
        lib.folder(&uid, "u-music", "music/bf-cancel", false).await;

        lib.song("sc1", "bf-cancel/A/t1.flac", b"audio1");
        lib.song("sc2", "bf-cancel/A/t2.flac", b"audio2");
        lib.song("sc3", "bf-cancel/A/t3.flac", b"audio3");
        for sid in ["sc1", "sc2", "sc3"] {
            lib.fake.sees(&uid, sid);
        }

        let ctx = test_ctx(&uid);
        let stub = NavidromeStub::start();
        let navi_of: Arc<dyn NavidromeOf> = Arc::new(NavidromeFor(Ok(stub.client())));
        let fetcher: Arc<dyn ExtrasFetcher> =
            Arc::new(TestExtrasFetcher::slow(Duration::from_millis(80)));
        let (acq, _) = Acquire::for_test(lib.db.clone());

        let started = start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            navi_of.clone(),
            acq.queue.clone(),
            fetcher.clone(),
            None,
            ctx.clone(),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["sc1".into(), "sc2".into(), "sc3".into()],
                },
                artwork: true,
                lyrics: true,
                overwrite: false,
            },
            Duration::from_millis(50),
        )
        .await
        .unwrap();
        assert_eq!(started.state, BackfillJobState::Running);

        // A second start for the same user is refused while the first one runs.
        let dup_err = start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            navi_of,
            acq.queue.clone(),
            fetcher,
            None,
            ctx.clone(),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["sc1".into()],
                },
                artwork: true,
                lyrics: false,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap_err();
        assert_eq!(dup_err.code, FailureCode::AlreadyRunning);

        // Cancel cleanly while running.
        let cancelled_ack = cancel_for_user(&ctx.id()).await.unwrap();
        assert!(
            cancelled_ack.stopping,
            "every client learns that Stop was heard"
        );

        let final_status = wait_until_terminal(&uid).await;
        assert_eq!(final_status.state, BackfillJobState::Cancelled);
        assert!(
            final_status.processed < final_status.total,
            "cancellation should halt before processing every track (processed={}, total={})",
            final_status.processed,
            final_status.total
        );

        clear_for_user(&uid).await;
    }

    #[tokio::test]
    async fn backfill_panic_marks_job_failed_and_releases_user_slot() {
        struct PanickingFetcher;

        #[async_trait]
        impl ExtrasFetcher for PanickingFetcher {
            async fn fetch_cover_art(
                &self,
                _release_mbid: Option<&str>,
                _recording_mbid: Option<&str>,
                _artist: &str,
                _album: &str,
            ) -> Result<Option<FetchedArt>, String> {
                panic!("simulated unexpected fetcher panic");
            }

            async fn fetch_lyrics(
                &self,
                _artist: &str,
                _title: &str,
                _album: Option<&str>,
                _duration_s: Option<u32>,
            ) -> Result<Option<FetchedLyrics>, String> {
                Ok(None)
            }
        }

        let lib = Library::new().await;
        let uid = format!("bf-panic-{}", uuid::Uuid::new_v4());
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) VALUES (?, ?, 'x', 'cipher')",
        )
        .bind(&uid)
        .bind(&uid)
        .execute(&lib.db)
        .await
        .unwrap();
        lib.folder(&uid, "u-music", "music/bf-panic", false).await;
        lib.song("sp1", "bf-panic/A/t1.flac", b"audio1");
        lib.fake.sees(&uid, "sp1");

        let ctx = test_ctx(&uid);
        let stub = NavidromeStub::start();
        let navi_of: Arc<dyn NavidromeOf> = Arc::new(NavidromeFor(Ok(stub.client())));
        let (acq, _) = Acquire::for_test(lib.db.clone());

        let started = start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            navi_of.clone(),
            acq.queue.clone(),
            Arc::new(PanickingFetcher),
            None,
            ctx.clone(),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["sp1".into()],
                },
                artwork: true,
                lyrics: false,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
        assert_eq!(started.state, BackfillJobState::Running);

        let failed = wait_until_terminal(&uid).await;
        assert_eq!(failed.state, BackfillJobState::Failed);
        assert!(failed.error_message.is_some());

        // Starting a fresh job after the panic must succeed immediately without lockout.
        let restarted = start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            navi_of,
            acq.queue.clone(),
            Arc::new(TestExtrasFetcher::fast()),
            None,
            ctx.clone(),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["sp1".into()],
                },
                artwork: true,
                lyrics: false,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
        assert_eq!(restarted.state, BackfillJobState::Running);
        let completed = wait_until_terminal(&uid).await;
        assert_eq!(completed.state, BackfillJobState::Completed);

        clear_for_user(&uid).await;
    }

    #[tokio::test]
    async fn sibling_album_tracks_do_not_double_count_artwork_or_mask_missing_lyrics() {
        struct ArtOnlyFetcher;

        #[async_trait]
        impl ExtrasFetcher for ArtOnlyFetcher {
            async fn fetch_cover_art(
                &self,
                _release_mbid: Option<&str>,
                _recording_mbid: Option<&str>,
                _artist: &str,
                _album: &str,
            ) -> Result<Option<FetchedArt>, String> {
                Ok(Some(FetchedArt {
                    bytes: vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3],
                    ext: "jpg",
                    source: "coverartarchive:test".into(),
                }))
            }

            async fn fetch_lyrics(
                &self,
                _artist: &str,
                _title: &str,
                _album: Option<&str>,
                _duration_s: Option<u32>,
            ) -> Result<Option<FetchedLyrics>, String> {
                Ok(None)
            }
        }

        let lib = Library::new().await;
        let uid = format!("bf-sib-{}", uuid::Uuid::new_v4());
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) VALUES (?, ?, 'x', 'cipher')",
        )
        .bind(&uid)
        .bind(&uid)
        .execute(&lib.db)
        .await
        .unwrap();
        lib.folder(&uid, "u-music", "music/bf-sib", false).await;
        lib.song("sib1", "bf-sib/Album/01.flac", b"audio1");
        lib.song("sib2", "bf-sib/Album/02.flac", b"audio2");
        lib.fake.sees(&uid, "sib1");
        lib.fake.sees(&uid, "sib2");

        let ctx = test_ctx(&uid);
        let stub = NavidromeStub::start();
        let navi_of: Arc<dyn NavidromeOf> = Arc::new(NavidromeFor(Ok(stub.client())));
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let fetcher = ArtOnlyFetcher;

        // Dry-run preview must count 1 album cover write (not 2) and downgrade sibling to AlreadyPresent.
        let preview = preview_backfill_in(
            &lib.guard(),
            navi_of.as_ref(),
            &acq.queue,
            &fetcher,
            &ctx,
            &BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["sib1".into(), "sib2".into()],
                },
                artwork: true,
                lyrics: true,
                overwrite: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(preview.would_write_artwork, 1);
        assert_eq!(
            preview.entries[0].artwork_status,
            Some(BackfillItemStatus::WouldWrite)
        );
        assert_eq!(
            preview.entries[1].artwork_status,
            Some(BackfillItemStatus::AlreadyPresent)
        );
        assert_eq!(preview.not_found, 2);

        // Live worker must write 1 cover art file and count sib2's missing lyrics under not_found.
        let _ = start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            navi_of,
            acq.queue.clone(),
            Arc::new(ArtOnlyFetcher),
            None,
            ctx.clone(),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec!["sib1".into(), "sib2".into()],
                },
                artwork: true,
                lyrics: true,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
        let done = wait_until_terminal(&uid).await;
        assert_eq!(done.state, BackfillJobState::Completed);
        assert_eq!(done.artwork_written, 1);
        assert_eq!(done.lyrics_written, 0);
        assert_eq!(
            done.not_found, 1,
            "second track whose cover was already written by sibling must report its missing lyrics"
        );

        clear_for_user(&uid).await;
    }

    #[tokio::test]
    async fn all_missing_from_audit_collects_more_than_100_songs_up_to_cap() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music").to_string_lossy().into_owned();
        let mut songs_json = Vec::new();
        for i in 0..120 {
            let rel = format!("alice/Big/t{i:03}.flac");
            lib.write(&rel, b"audio");
            songs_json.push(serde_json::json!({
                "id": format!("s-{i:03}"),
                "title": format!("Track {i}"),
                "artist": "Big Artist",
                "album": "Big Album",
                "albumArtist": "Big Artist",
                "albumId": "alb-big",
                "path": rel,
                "libraryPath": music_root,
                "libraryId": 1,
                "suffix": "flac",
                "bitRate": 900,
                "size": 1000,
                "duration": 180.0,
                "trackNumber": i + 1,
                "year": 2021,
                "updatedAt": "2026-01-01T00:00:00Z",
                "missing": false,
                "hasLyrics": false,
                "mbzRecordingID": "rec-1"
            }));
        }

        let stub = NavidromeStub::start();
        let body = serde_json::Value::Array(songs_json).to_string();
        stub.answer("/api/song", &[&body]);
        stub.header("/api/song", "X-Total-Count", "120");
        let navi_of = NavidromeFor(Ok(stub.client()));

        let ids = resolve_selection_song_ids(
            &lib.db,
            lib.fake.as_ref(),
            &navi_of,
            None,
            &test_ctx("alice"),
            &BackfillRequest {
                selection: CareTrackSelection::AllMissingFromAudit {
                    folder_id: None,
                    limit: 150,
                },
                artwork: false,
                lyrics: true,
                overwrite: false,
            },
            &TriedLookups::new(),
        )
        .await
        .unwrap()
        .song_ids;

        assert_eq!(
            ids.len(),
            120,
            "AllMissingFromAudit must collect beyond AUDIT_MAX_SAMPLE (100) up to limit"
        );
    }

    /// Lets Navidrome list the first `n` songs of `uid` as the library has them now.
    fn tell_of_songs(lib: &Library, uid: &str, n: usize, stub: &NavidromeStub) {
        let songs: Vec<_> = (0..n)
            .map(|i| {
                let song = lib.record(&format!("{uid}-{i}"));
                serde_json::json!({
                    "id": song.id, "title": song.title, "artist": song.artist,
                    "album": song.album, "albumArtist": song.album_artist,
                    "albumId": song.album_id, "path": song.path,
                    "libraryPath": song.library_path, "libraryId": 1, "suffix": "flac",
                    "size": song.size, "updatedAt": "2026-01-01T00:00:00Z", "missing": false
                })
            })
            .collect();
        stub.answer("/api/song", &[&serde_json::Value::Array(songs).to_string()]);
        stub.header("/api/song", "X-Total-Count", &n.to_string());
    }

    /// A listener with two albums: one has two covers and lyrics for its first song, one nothing.
    struct Shelf {
        lib: Library,
        uid: String,
        stub: NavidromeStub,
        queue: ImportQueue,
    }

    impl Shelf {
        async fn new(prefix: &str) -> Shelf {
            let lib = Library::new().await;
            let uid = lib
                .listener(prefix, &["A/x.flac", "A/y.flac", "B/z.flac"])
                .await;
            let shelf = Shelf {
                stub: NavidromeStub::start(),
                queue: Acquire::for_test(lib.db.clone()).0.queue.clone(),
                lib,
                uid,
            };
            shelf.put("A/cover.jpg", b"old-art");
            shelf.put("A/folder.jpg", b"second-art");
            shelf.put("A/x.lrc", b"old-lyrics");
            tell_of_songs(&shelf.lib, &shelf.uid, 3, &shelf.stub);
            shelf
        }

        /// Moves song `i` to another album.
        fn put_on_album(&self, i: usize, album: &str) {
            let song = NativeSong {
                album: album.into(),
                album_id: album.into(),
                ..self.lib.record(&format!("{}-{i}", self.uid))
            };
            self.lib.fake.file(song, album);
            tell_of_songs(&self.lib, &self.uid, 3, &self.stub);
        }

        fn at(&self, file: &str) -> PathBuf {
            self.lib.root.join("music").join(&self.uid).join(file)
        }

        fn put(&self, file: &str, bytes: &[u8]) {
            std::fs::write(self.at(file), bytes).unwrap();
        }

        fn read(&self, file: &str) -> Vec<u8> {
            std::fs::read(self.at(file)).unwrap()
        }

        async fn review(&self) -> ReplacementReview {
            review_library_in(
                &self.lib.guard(),
                &NavidromeFor(Ok(self.stub.client())),
                &test_ctx(&self.uid),
                &ReplacementReviewRequest {
                    folder_id: None,
                    artwork: true,
                    lyrics: true,
                    offset: 0,
                },
            )
            .await
            .unwrap()
        }

        async fn confirm_as(
            &self,
            user: &str,
            fetcher: Arc<dyn ExtrasFetcher>,
            confirmation: ReplacementConfirmation,
            now: Instant,
        ) -> Result<BackfillJobStatus, Failure> {
            let deps = JobDeps {
                db: self.lib.db.clone(),
                listeners: self.lib.fake.clone(),
                navidrome: Arc::new(NavidromeFor(Ok(self.stub.client()))),
                queue: self.queue.clone(),
                fetcher,
                music_path: None,
                politeness_delay: Duration::ZERO,
            };
            start_replacing(deps, test_ctx(user), confirmation, now).await
        }

        async fn confirm(
            &self,
            confirmation: ReplacementConfirmation,
        ) -> Result<BackfillJobStatus, Failure> {
            let fetcher = Arc::new(TestExtrasFetcher::fast());
            self.confirm_as(&self.uid, fetcher, confirmation, Instant::now())
                .await
        }

        fn untouched(&self) {
            assert_eq!(self.read("A/cover.jpg"), b"old-art");
            assert_eq!(self.read("A/folder.jpg"), b"second-art");
            assert_eq!(self.read("A/x.lrc"), b"old-lyrics");
        }
    }

    fn all_of(review: &ReplacementReview) -> ReplacementConfirmation {
        ReplacementConfirmation {
            review_id: review.review_id.clone().unwrap(),
            file_ids: review.files.iter().map(|f| f.file_id.clone()).collect(),
        }
    }

    #[tokio::test]
    async fn a_review_lists_the_exact_files_and_only_the_picked_one_changes() {
        let shelf = Shelf::new("rp-pick").await;
        let review = shelf.review().await;
        let listed: Vec<_> = review
            .files
            .iter()
            .map(|f| (f.asset, f.title.as_str(), f.file_name.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                (CareAsset::Artwork, "Winter Songs", "cover.jpg"),
                (CareAsset::Lyrics, "Song 0", "x.lrc")
            ]
        );
        assert_eq!(review.total, 2);
        shelf.untouched();

        let mut only_cover = all_of(&review);
        only_cover.file_ids.truncate(1);
        let started = shelf.confirm(only_cover).await.unwrap();
        assert!(started.replacing && started.artwork && !started.lyrics);
        assert_eq!(started.total, 1);
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.lyrics_written), (1, 0));
        assert_eq!(shelf.read("A/cover.jpg"), picture(8));
        assert_eq!(shelf.read("A/folder.jpg"), b"second-art");
        assert_eq!(shelf.read("A/x.lrc"), b"old-lyrics");
        assert!(!shelf.at("A/y.lrc").exists() && !shelf.at("B/cover.jpg").exists());
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn a_review_offers_only_what_can_be_replaced() {
        let shelf = Shelf::new("rp-offer").await;
        shelf.put("A/x.flac", b"tagged since the last Navidrome scan");
        let review = shelf.review().await;
        let listed: Vec<_> = review.files.iter().map(|f| f.file_name.as_str()).collect();
        assert_eq!(listed, ["cover.jpg"]);
        shelf.confirm(all_of(&review)).await.unwrap();
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.kept_changed), (1, 0));

        std::fs::rename(shelf.at("A/y.flac"), shelf.at("kept.flac")).unwrap();
        std::os::unix::fs::symlink(shelf.at("kept.flac"), shelf.at("A/y.flac")).unwrap();
        assert!(shelf.review().await.files.is_empty());
        assert_eq!(shelf.read("A/x.lrc"), b"old-lyrics");
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn a_cover_beside_songs_of_several_albums_is_not_offered() {
        let shelf = Shelf::new("rp-mixed").await;
        let offered = |review: ReplacementReview| {
            let names = review.files.into_iter().map(|f| f.file_name);
            names.collect::<Vec<_>>()
        };
        assert_eq!(offered(shelf.review().await), ["cover.jpg", "x.lrc"]);
        shelf.put_on_album(1, "Another Album");
        assert_eq!(offered(shelf.review().await), ["x.lrc"]);
        // A song that cannot be replaced itself still counts.
        shelf.put("A/y.flac", b"tagged since the last Navidrome scan");
        assert_eq!(offered(shelf.review().await), ["x.lrc"]);

        let (guard, ctx) = (shelf.lib.guard(), test_ctx(&shelf.uid));
        let navi = NavidromeFor(Ok(shelf.stub.client()));
        let songs = [format!("{}-0", shelf.uid)];
        let app = shelf.lib.app("rp-mixed-g1", &shelf.uid, true).await;
        let review = review_songs_in(&guard, &navi, &ctx, app, &songs, true, true).await;
        assert_eq!(offered(review.unwrap()), ["x.lrc"]);
    }

    #[tokio::test]
    async fn discs_with_covers_of_their_own_are_told_apart() {
        let shelf = Shelf::new("rp-discs").await;
        shelf.put("B/cover.jpg", b"second disc");
        let review = shelf.review().await;
        let covers: Vec<_> = (review.files.iter())
            .filter(|f| f.asset == CareAsset::Artwork)
            .map(|f| (f.title.as_str(), f.place.as_deref()))
            .collect();
        let discs = [("Winter Songs", Some("A")), ("Winter Songs", Some("B"))];
        assert_eq!(covers, discs);
    }

    #[tokio::test]
    async fn a_poorer_version_never_takes_the_place_of_a_better_one() {
        let shelf = Shelf::new("rp-poorer").await;
        let utf16 = "\u{feff}[00:01.00] Old words".encode_utf16();
        let timed: Vec<u8> = utf16.flat_map(u16::to_le_bytes).collect();
        let large = picture(40);
        shelf.put("A/cover.jpg", &large);
        shelf.put("A/x.lrc", &timed);
        let review = all_of(&shelf.review().await);
        let poorer = Finds {
            art: Ok(Some(picture(20))),
            lyrics: Ok(Some("New words without times")),
        };
        shelf
            .confirm_as(&shelf.uid, Arc::new(poorer), review, Instant::now())
            .await
            .unwrap();
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.lyrics_written), (0, 0));
        assert_eq!(
            (done.kept_better, done.errors, done.missed.len()),
            (2, 0, 0)
        );
        assert_eq!(shelf.read("A/cover.jpg"), large);
        assert_eq!(shelf.read("A/x.lrc"), timed);
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn the_picture_of_a_row_is_the_reviewed_file_for_its_listener_only() {
        use axum::http::{header, StatusCode};
        let shelf = Shelf::new("rp-picture").await;
        shelf.put("A/cover.jpg", &picture(400));
        let review = shelf.review().await;
        let id = review.review_id.clone().unwrap();
        let ask = |user: &str, id: &str, file: &str| {
            let user = test_ctx(user).id();
            crate::cover_art::reviewed_cover(user, (id.to_string(), file.to_string()))
        };
        let shown = ask(&shelf.uid, &id, "0").await;
        assert_eq!(shown.status(), StatusCode::OK);
        assert_eq!(shown.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(shown.headers()[header::CONTENT_TYPE], "image/jpeg");
        let bytes = axum::body::to_bytes(shown.into_body(), usize::MAX).await;
        let small = image::load_from_memory(&bytes.unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (160, 160));

        for (user, id, file) in [
            ("bob", id.as_str(), "0"),
            (&shelf.uid, "another", "0"),
            (&shelf.uid, &id, "1"),
            (&shelf.uid, &id, "../../A/cover.jpg"),
        ] {
            let refused = ask(user, id, file).await;
            assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{user} {file}");
            assert_eq!(refused.headers()[header::CACHE_CONTROL], "no-store");
        }
        let late = Instant::now() + REVIEW_LIFETIME;
        let expired = reviewed_picture(test_ctx(&shelf.uid).id(), id.clone(), "0".into(), late);
        assert!(expired.await.is_none());
        shelf.put("A/cover.jpg", &picture(300));
        let changed = ask(&shelf.uid, &id, "0").await;
        assert_eq!(changed.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_file_that_changes_between_review_and_execution_is_kept() {
        let shelf = Shelf::new("rp-stale").await;
        let review = shelf.review().await;
        shelf.put("A/cover.jpg", b"a cover the listener made");
        shelf.confirm(all_of(&review)).await.unwrap();
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.lyrics_written), (0, 1));
        assert_eq!((done.kept_changed, done.errors), (1, 0));
        assert_eq!(shelf.read("A/cover.jpg"), b"a cover the listener made");
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn a_file_that_changes_during_the_lookup_is_kept() {
        let shelf = Shelf::new("rp-late").await;
        let mut review = all_of(&shelf.review().await);
        review.file_ids.truncate(1);
        let slow = Arc::new(TestExtrasFetcher::slow(Duration::from_millis(150)));
        shelf
            .confirm_as(&shelf.uid, slow, review, Instant::now())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        shelf.put("A/cover.jpg", b"saved meanwhile");
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.kept_changed), (0, 1));
        assert_eq!(shelf.read("A/cover.jpg"), b"saved meanwhile");
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn a_song_that_moved_since_the_review_leaves_the_files_beside_its_old_place() {
        let shelf = Shelf::new("rp-moved").await;
        let review = all_of(&shelf.review().await);
        let song = format!("{}-0", shelf.uid);
        let moved = NativeSong {
            path: format!("{}/B/x.flac", shelf.uid),
            ..shelf.lib.record(&song)
        };
        std::fs::rename(shelf.at("A/x.flac"), shelf.at("B/x.flac")).unwrap();
        shelf.lib.fake.file(moved, "al1");
        shelf.confirm(review).await.unwrap();
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.lyrics_written), (0, 0));
        assert_eq!((done.kept_changed, done.errors), (2, 0));
        shelf.untouched();
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn losing_the_folder_during_the_lookup_keeps_the_file() {
        let shelf = Shelf::new("rp-rights").await;
        let mut review = all_of(&shelf.review().await);
        review.file_ids.truncate(1);
        let slow = Arc::new(TestExtrasFetcher::slow(Duration::from_millis(150)));
        shelf
            .confirm_as(&shelf.uid, slow, review, Instant::now())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        sqlx::query("DELETE FROM folders WHERE user_id = ?")
            .bind(&shelf.uid)
            .execute(&shelf.lib.db)
            .await
            .unwrap();
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.kept_changed), (0, 1));
        shelf.untouched();
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn another_account_cannot_use_a_review() {
        let shelf = Shelf::new("rp-other").await;
        let review = shelf.review().await;
        let fetcher = Arc::new(TestExtrasFetcher::fast());
        let refused = shelf
            .confirm_as("bob", fetcher.clone(), all_of(&review), Instant::now())
            .await
            .unwrap_err();
        assert_eq!(refused.code, FailureCode::DeleteChangedSincePreview);
        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 0);
        assert!(status_for_user("bob").await.is_none());
        shelf.untouched();
        shelf.confirm(all_of(&review)).await.unwrap();
        wait_until_terminal(&shelf.uid).await;
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn an_expired_or_replaced_review_changes_nothing() {
        let shelf = Shelf::new("rp-old").await;
        let first = all_of(&shelf.review().await);
        let second = all_of(&shelf.review().await);
        let fetcher = Arc::new(TestExtrasFetcher::fast());
        for (confirmation, now) in [
            (first, Instant::now()),
            (second, Instant::now() + REVIEW_LIFETIME),
        ] {
            let refused = shelf
                .confirm_as(&shelf.uid, fetcher.clone(), confirmation, now)
                .await
                .unwrap_err();
            assert_eq!(refused.code, FailureCode::DeleteChangedSincePreview);
        }
        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 0);
        shelf.untouched();
    }

    #[tokio::test]
    async fn a_second_press_replaces_nothing_twice() {
        let shelf = Shelf::new("rp-twice").await;
        let review = all_of(&shelf.review().await);
        let fetcher = Arc::new(TestExtrasFetcher::slow(Duration::from_millis(40)));
        let now = Instant::now();
        let (a, b) = tokio::join!(
            shelf.confirm_as(&shelf.uid, fetcher.clone(), review.clone(), now),
            shelf.confirm_as(&shelf.uid, fetcher.clone(), review.clone(), now)
        );
        assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
        wait_until_terminal(&shelf.uid).await;
        let again = shelf
            .confirm_as(&shelf.uid, fetcher.clone(), review, now)
            .await
            .unwrap_err();
        assert_eq!(again.code, FailureCode::DeleteChangedSincePreview);
        assert_eq!(fetcher.art_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 1);
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn files_outside_the_review_and_empty_picks_are_refused_without_using_it_up() {
        let shelf = Shelf::new("rp-ids").await;
        let good = all_of(&shelf.review().await);
        for file_ids in [
            vec![],
            vec!["0".into(), "0".into()],
            vec!["0".into(), "7".into()],
        ] {
            let refused = shelf
                .confirm(ReplacementConfirmation {
                    file_ids,
                    ..good.clone()
                })
                .await
                .unwrap_err();
            assert_eq!(refused.code, FailureCode::InvalidInput);
        }
        shelf.untouched();
        shelf.confirm(good).await.unwrap();
        wait_until_terminal(&shelf.uid).await;
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn a_running_job_refuses_the_replacement_and_leaves_the_review_usable() {
        let shelf = Shelf::new("rp-busy").await;
        let review = all_of(&shelf.review().await);
        start_backfill_job_with(
            shelf.lib.db.clone(),
            shelf.lib.fake.clone(),
            Arc::new(NavidromeFor(Ok(shelf.stub.client()))),
            shelf.queue.clone(),
            Arc::new(TestExtrasFetcher::slow(Duration::from_millis(80))),
            None,
            test_ctx(&shelf.uid),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: vec![format!("{}-2", shelf.uid)],
                },
                artwork: true,
                lyrics: false,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
        let busy = shelf.confirm(review.clone()).await.unwrap_err();
        assert_eq!(busy.code, FailureCode::AlreadyRunning);
        wait_until_terminal(&shelf.uid).await;
        shelf.untouched();
        shelf.confirm(review).await.unwrap();
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_written, done.lyrics_written), (1, 1));
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn nothing_found_or_a_link_in_place_of_the_file_keeps_what_is_there() {
        let nothing = Finds {
            art: Ok(None),
            lyrics: Err("LRCLIB returned HTTP 503"),
        };
        let shelf = Shelf::new("rp-none").await;
        let review = all_of(&shelf.review().await);
        shelf
            .confirm_as(&shelf.uid, Arc::new(nothing), review, Instant::now())
            .await
            .unwrap();
        let done = wait_until_terminal(&shelf.uid).await;
        assert_eq!((done.artwork_not_found, done.errors), (1, 1));
        assert_eq!(done.missed.len(), 2, "both are named once the run ends");
        shelf.untouched();

        std::fs::remove_file(shelf.at("A/folder.jpg")).unwrap();
        std::fs::rename(shelf.at("A/cover.jpg"), shelf.at("kept.bin")).unwrap();
        std::os::unix::fs::symlink(shelf.at("kept.bin"), shelf.at("A/cover.jpg")).unwrap();
        let assets: Vec<_> = shelf.review().await.files.iter().map(|f| f.asset).collect();
        assert_eq!(assets, [CareAsset::Lyrics], "a link is never offered");
        clear_for_user(&shelf.uid).await;
    }

    #[tokio::test]
    async fn a_foreign_folder_cannot_be_reviewed() {
        let shelf = Shelf::new("rp-folder").await;
        let refused = review_library_in(
            &shelf.lib.guard(),
            &NavidromeFor(Ok(shelf.stub.client())),
            &test_ctx(&shelf.uid),
            &ReplacementReviewRequest {
                folder_id: Some("bob-music".into()),
                artwork: true,
                lyrics: true,
                offset: 0,
            },
        )
        .await;
        assert!(refused.is_err());
    }

    #[tokio::test]
    async fn a_song_with_new_lyrics_and_no_cover_still_counts_the_missing_cover() {
        let lyrics_only = Finds {
            art: Ok(None),
            lyrics: Ok(Some("words")),
        };
        let lib = Library::new().await;
        let names: Vec<String> = (0..60).map(|i| format!("{:02}/{i}.flac", i / 2)).collect();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let uid = lib.listener("bf-mixed", &files).await;
        let stub = NavidromeStub::start();
        let (acq, _) = Acquire::for_test(lib.db.clone());
        start_backfill_job_with(
            lib.db.clone(),
            lib.fake.clone(),
            Arc::new(NavidromeFor(Ok(stub.client()))),
            acq.queue.clone(),
            Arc::new(lyrics_only),
            None,
            test_ctx(&uid),
            BackfillRequest {
                selection: CareTrackSelection::Songs {
                    song_ids: (0..60).map(|i| format!("{uid}-{i}")).collect(),
                },
                artwork: true,
                lyrics: true,
                overwrite: false,
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
        let done = wait_until_terminal(&uid).await;
        assert_eq!((done.lyrics_written, done.artwork_not_found), (60, 30));
        assert_eq!(done.not_found, 0, "the old count keeps its meaning");
        assert_eq!(done.missed.len(), 30, "one song for every album");
        assert_eq!(done.recent_entries.len(), MAX_RECENT_ENTRIES);
        clear_for_user(&uid).await;
    }

    /// `n` songs in folders of three.
    fn in_albums(n: usize) -> Vec<String> {
        (0..n)
            .map(|i| format!("{:03}/{i:03}.flac", i / 3))
            .collect()
    }

    /// One listener's songs without covers or lyrics.
    async fn bare_library(prefix: &str, names: &[String]) -> (Library, String, NavidromeStub) {
        let lib = Library::new().await;
        let n = names.len();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let uid = lib.listener(prefix, &files).await;
        let stub = NavidromeStub::start();
        tell_of_songs(&lib, &uid, n, &stub);
        (lib, uid, stub)
    }

    fn all_missing(artwork: bool, lyrics: bool) -> BackfillRequest {
        BackfillRequest {
            selection: CareTrackSelection::AllMissingFromAudit {
                folder_id: None,
                limit: 100,
            },
            artwork,
            lyrics,
            overwrite: false,
        }
    }

    #[tokio::test]
    async fn a_preview_looks_at_25_songs_and_a_run_at_100() {
        for (songs, matching, previewed) in [
            (0, 0, 0),
            (25, 25, 25),
            (26, 26, 25),
            (72, 72, 25),
            (104, 100, 25),
        ] {
            let (lib, uid, stub) =
                bare_library(&format!("bf-size-{songs}"), &in_albums(songs)).await;
            let (acq, _) = Acquire::for_test(lib.db.clone());
            let fetcher = TestExtrasFetcher::fast();
            let navi_of = NavidromeFor(Ok(stub.client()));
            let preview = preview_backfill_in(
                &lib.guard(),
                &navi_of,
                &acq.queue,
                &fetcher,
                &test_ctx(&uid),
                &all_missing(true, true),
            )
            .await
            .unwrap();
            assert_eq!(
                (preview.total_matching, preview.previewed_count),
                (matching, previewed),
                "{songs} songs"
            );
            assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), previewed);
            assert!(
                songs == 0
                    || !lib
                        .root
                        .join("music")
                        .join(&uid)
                        .join("000/cover.jpg")
                        .exists()
            );
        }
    }

    #[tokio::test]
    async fn loose_songs_are_not_an_album_without_a_cover() {
        let names = ["loose.flac".to_string(), "A/x.flac".to_string()];
        let (lib, uid, stub) = bare_library("bf-loose", &names).await;
        let covers = resolve_selection_song_ids(
            &lib.db,
            lib.fake.as_ref(),
            &NavidromeFor(Ok(stub.client())),
            None,
            &test_ctx(&uid),
            &all_missing(true, false),
            &TriedLookups::new(),
        )
        .await
        .unwrap();
        assert_eq!(covers.song_ids, [format!("{uid}-1")]);
    }

    #[tokio::test]
    async fn songs_without_a_match_make_room_for_the_ones_not_looked_up_yet() {
        let (lib, uid, stub) = bare_library("bf-turns", &in_albums(140)).await;
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let run = |req| {
            start_backfill_job_with(
                lib.db.clone(),
                lib.fake.clone(),
                Arc::new(NavidromeFor(Ok(stub.client()))),
                acq.queue.clone(),
                Arc::new(Finds {
                    art: Ok(None),
                    lyrics: Ok(None),
                }),
                None,
                test_ctx(&uid),
                req,
                Duration::ZERO,
            )
        };
        run(all_missing(false, true)).await.unwrap();
        let first = wait_until_terminal(&uid).await;
        assert_eq!((first.total, first.waiting), (100, 40));
        assert_eq!((first.lyrics_not_found, first.missed.len()), (100, 100));
        run(all_missing(false, true)).await.unwrap();
        let second = wait_until_terminal(&uid).await;
        assert_eq!((second.total, second.waiting), (100, 0));
        let looked_up: HashSet<_> = (first.missed.iter().chain(&second.missed))
            .map(|song| &song.song_id)
            .collect();
        assert_eq!(looked_up.len(), 140, "two runs reach every song");
        // Nothing is known about the covers yet.
        run(all_missing(true, false)).await.unwrap();
        let covers = wait_until_terminal(&uid).await;
        assert_eq!((covers.total, covers.waiting), (47, 0));
        clear_for_user(&uid).await;
    }

    #[tokio::test]
    async fn every_song_has_its_turn_again_and_again_even_after_failures() {
        for (case, lyrics) in [("none", Ok(None)), ("fails", Err("LRCLIB is down"))] {
            let (lib, uid, stub) = bare_library(&format!("bf-again-{case}"), &in_albums(140)).await;
            let (acq, _) = Acquire::for_test(lib.db.clone());
            let mut reached = Vec::new();
            for _ in 0..4 {
                start_backfill_job_with(
                    lib.db.clone(),
                    lib.fake.clone(),
                    Arc::new(NavidromeFor(Ok(stub.client()))),
                    acq.queue.clone(),
                    Arc::new(Finds {
                        art: Ok(None),
                        lyrics,
                    }),
                    None,
                    test_ctx(&uid),
                    all_missing(false, true),
                    Duration::ZERO,
                )
                .await
                .unwrap();
                let done = wait_until_terminal(&uid).await;
                assert_eq!(done.missed.len(), 100, "{case}");
                reached.push(done.missed.into_iter().map(|song| song.song_id));
            }
            for _ in 0..2 {
                let two_runs: HashSet<String> = reached.drain(..2).flatten().collect();
                assert_eq!(two_runs.len(), 140, "{case}");
            }
            clear_for_user(&uid).await;
        }
    }

    #[tokio::test]
    async fn an_app_replaces_only_from_its_own_review_and_while_it_may() {
        let shelf = Shelf::new("rp-app").await;
        let ctx = test_ctx(&shelf.uid);
        let guard = shelf.lib.guard();
        let app = shelf.lib.app("rp-app-g1", &shelf.uid, true).await;
        let other = shelf.lib.app("rp-app-g2", &shelf.uid, true).await;
        let songs = [format!("{}-0", shelf.uid), "s1".to_string()];
        let navi = NavidromeFor(Ok(shelf.stub.client()));
        let review = review_songs_in(&guard, &navi, &ctx, app.clone(), &songs, true, true)
            .await
            .unwrap();
        assert_eq!(review.files.len(), 2, "alice's song s1 is not theirs");
        let id = review.review_id.clone().unwrap();
        let now = Instant::now();

        let from_ui = shelf.confirm(all_of(&review)).await.unwrap_err();
        assert_eq!(from_ui.code, FailureCode::DeleteChangedSincePreview);
        let on_screen = shelf.review().await.review_id.unwrap();
        for (origin, id) in [(&other, &id), (&app, &on_screen)] {
            let refused = take(&ctx.id(), origin, id, None, now).unwrap_err();
            assert_eq!(refused.code, FailureCode::DeleteChangedSincePreview);
        }

        let files = take(&ctx.id(), &app, &id, None, now).unwrap();
        assert!(take(&ctx.id(), &app, &id, None, now).is_err(), "once");
        let fetcher = TestExtrasFetcher::fast();
        let replace = |file: ReviewedFile| {
            let (guard, ctx, app) = (&guard, &ctx, &app);
            let (queue, fetcher) = (&shelf.queue, &fetcher);
            async move { replace_one(guard, queue, fetcher, ctx, app, &file).await }
        };
        assert_eq!(replace(files[0].clone()).await, Replaced::Written);
        assert_eq!(shelf.read("A/cover.jpg"), picture(8));
        sqlx::query("UPDATE oauth_grants SET allow_delete = 0 WHERE id = 'rp-app-g1'")
            .execute(&shelf.lib.db)
            .await
            .unwrap();
        assert_eq!(replace(files[1].clone()).await, Replaced::Changed);
        assert_eq!(shelf.read("A/x.lrc"), b"old-lyrics");
        assert_eq!(fetcher.lyrics_calls.load(Ordering::SeqCst), 0);
    }
}
