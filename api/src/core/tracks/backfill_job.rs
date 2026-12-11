//! Per-user non-blocking, cancellable background runner for fetching missing album cover art
//! and track lyrics.
//!
//! Uses an in-memory per-user coordinator (`BACKFILL_JOBS`) plus `UserTaskGuard` and cooperative
//! cancellation via `tokio::sync::watch`. Already-written files remain safely on disk across
//! cancellations or restarts, and a single Navidrome scan runs at the end of the batch followed
//! by `events::notify_user` so all connected clients refresh immediately.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use shared::events::StateDomain;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_care::{
    BackfillEntrySummary, BackfillItemStatus, BackfillJobState, BackfillJobStatus,
    BackfillPreviewReport, BackfillRequest, CareTrackSelection, MAX_BACKFILL_LIMIT,
};
use sqlx::SqlitePool;
use tokio::sync::{watch, RwLock};
use tracing::{info, warn};

use super::audit::audit_library_with_max_sample;
use super::extras::{
    fetch_artwork_and_lyrics_with_options, ArtworkOutcome, ExtrasEntry, ExtrasFetcher,
    ExtrasRequest, LiveExtrasFetcher, LyricsOutcome,
};
use super::{trigger_and_wait_scan, ScanWaitOutcome, TrackSelection, SCAN_WAIT_MAX, SONGS_PER_CALL};
use crate::auth::UserCtx;
use crate::core::delete_guard::{Guard, Listeners, LiveListeners};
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
}

/// Per-user coordinator storing the latest or active backfill job, keyed by `user_id`.
static BACKFILL_JOBS: LazyLock<RwLock<HashMap<String, ActiveBackfillJob>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Returns the caller's latest or currently active backfill job status, if any.
pub(crate) async fn status_for_user(user_id: &str) -> Option<BackfillJobStatus> {
    let map = BACKFILL_JOBS.read().await;
    map.get(user_id).map(|job| job.status.clone())
}

/// Requests cooperative cancellation of the caller's active backfill job.
pub(crate) async fn cancel_for_user(user_id: &str) -> Option<BackfillJobStatus> {
    let map = BACKFILL_JOBS.read().await;
    let job = map.get(user_id)?;
    if !job.status.state.is_terminal() {
        job.cancel.cancel();
    }
    Some(job.status.clone())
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

/// Resolves a `CareTrackSelection` into a deduplicated, bounded list of Navidrome song IDs
/// belonging to the caller's scope.
pub(crate) async fn resolve_selection_song_ids(
    db: &SqlitePool,
    listeners: &dyn Listeners,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    req: &BackfillRequest,
) -> Result<Vec<String>, Failure> {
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
                cap,
                MAX_BACKFILL_LIMIT,
                true,
            )
            .await?;

            if req.artwork {
                for issue in &report.missing_cover_art {
                    if let Some(ref sid) = issue.sample_song_id {
                        push_unique(&mut ordered, &mut seen, sid.clone());
                    } else if let Some(ref aid) = issue.album_id {
                        if let Ok(Some(album)) = listeners.album(&user, aid).await {
                            if let Some(first) = album.song.first() {
                                push_unique(&mut ordered, &mut seen, first.id.clone());
                            }
                        }
                    }
                    if ordered.len() >= cap {
                        break;
                    }
                }
            }
            if req.lyrics && ordered.len() < cap {
                for issue in &report.missing_lyrics {
                    push_unique(&mut ordered, &mut seen, issue.song_id.clone());
                    if ordered.len() >= cap {
                        break;
                    }
                }
            }
            ordered.truncate(cap);
        }
    }

    Ok(ordered)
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
    )
    .await?;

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

/// Starts a non-blocking, throttled, cancellable background backfill job for `ctx` using live
/// server dependencies.
pub(crate) async fn start_backfill_job(
    ctx: UserCtx,
    req: BackfillRequest,
) -> Result<BackfillJobStatus, Failure> {
    let fetcher: Arc<dyn ExtrasFetcher> = Arc::new(LiveExtrasFetcher::new());
    let listeners: Arc<dyn Listeners> = Arc::new(LiveListeners);
    let navidrome: Arc<dyn NavidromeOf> = Arc::new(ServerNavidrome);
    let music_path = crate::config::CONFIG
        .navidrome_music_path()
        .map(Path::to_path_buf);

    start_backfill_job_with(
        crate::db::DB.clone(),
        listeners,
        navidrome,
        IMPORT_QUEUE.clone(),
        fetcher,
        music_path,
        ctx,
        req,
        TRACK_POLITENESS_DELAY,
    )
    .await
}

/// Injectable variant of `start_backfill_job` used by both production and integration tests.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_backfill_job_with(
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
    // Reject if a job is already active for this user.
    {
        let map = BACKFILL_JOBS.read().await;
        if let Some(existing) = map.get(&ctx.user_id) {
            if !existing.status.state.is_terminal() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::SameSourceLater,
                    "A cover art and lyrics update is already running for your account.",
                ));
            }
        }
    }

    let song_ids = resolve_selection_song_ids(
        &db,
        listeners.as_ref(),
        navidrome.as_ref(),
        music_path.as_deref(),
        &ctx,
        &req,
    )
    .await?;

    let job_id = uuid::Uuid::new_v4().to_string();
    let total = song_ids.len();

    if total == 0 {
        let done = BackfillJobStatus {
            job_id,
            state: BackfillJobState::Completed,
            total: 0,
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
        };
        let mut map = BACKFILL_JOBS.write().await;
        map.insert(
            ctx.user_id.clone(),
            ActiveBackfillJob {
                status: done.clone(),
                cancel: CancellationToken::new(),
            },
        );
        crate::events::broadcast_library_care_progress(&ctx.id(), done.clone());
        return Ok(done);
    }

    let cancel = CancellationToken::new();
    let initial = BackfillJobStatus {
        job_id,
        state: BackfillJobState::Running,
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
    };

    // Acquire task guard BEFORE marking the job as Running so HTTP cancellation while
    // awaiting the guard cannot strand a phantom Running entry in BACKFILL_JOBS.
    let task_guard = UserTaskGuard::acquire(ctx.id()).await;

    // Atomically insert after re-checking to prevent TOCTOU double-start races.
    {
        let mut map = BACKFILL_JOBS.write().await;
        if let Some(existing) = map.get(&ctx.user_id) {
            if !existing.status.state.is_terminal() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::SameSourceLater,
                    "A cover art and lyrics update is already running for your account.",
                ));
            }
        }
        map.insert(
            ctx.user_id.clone(),
            ActiveBackfillJob {
                status: initial.clone(),
                cancel: cancel.clone(),
            },
        );
    }

    crate::events::broadcast_library_care_progress(&ctx.id(), initial.clone());

    let worker_status = initial.clone();
    let cleanup_guard = BackfillCleanupGuard {
        user_id: ctx.user_id.clone(),
        ctx: ctx.clone(),
        job_id: initial.job_id.clone(),
        completed: false,
    };
    tokio::spawn(async move {
        let _task_guard = task_guard;
        let mut cleanup_guard = cleanup_guard;
        run_backfill_worker(
            db,
            listeners,
            navidrome,
            queue,
            fetcher,
            music_path,
            ctx,
            req,
            song_ids,
            worker_status,
            cancel,
            politeness_delay,
        )
        .await;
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

async fn publish_status(user_id: &str, ctx: &UserCtx, status: &BackfillJobStatus) {
    {
        let mut map = BACKFILL_JOBS.write().await;
        if let Some(job) = map.get_mut(user_id) {
            if job.status.job_id == status.job_id {
                job.status = status.clone();
            }
        }
    }
    crate::events::broadcast_library_care_progress(&ctx.id(), status.clone());
}

#[allow(clippy::too_many_arguments)]
async fn run_backfill_worker(
    db: SqlitePool,
    listeners: Arc<dyn Listeners>,
    navidrome: Arc<dyn NavidromeOf>,
    queue: ImportQueue,
    fetcher: Arc<dyn ExtrasFetcher>,
    music_path: Option<PathBuf>,
    ctx: UserCtx,
    req: BackfillRequest,
    song_ids: Vec<String>,
    mut status: BackfillJobStatus,
    mut cancel: CancellationToken,
    politeness_delay: Duration,
) {
    let guard = Guard::new(&db, listeners.as_ref(), music_path.as_deref());
    let mut art_cache: HashMap<PathBuf, ArtworkOutcome> = HashMap::new();
    let user_id = ctx.user_id.clone();

    for (idx, song_id) in song_ids.into_iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }

        // Fetch lightweight display label for progress indicator when available.
        if let Ok(Some(song)) = guard.read_song(&ctx.id(), &song_id).await {
            let label = if song.artist.trim().is_empty() {
                song.title.clone()
            } else {
                format!("{} - {}", song.artist.trim(), song.title.trim())
            };
            status.current_label = Some(label);
            publish_status(&user_id, &ctx, &status).await;
        }

        let single_req = ExtrasRequest {
            selection: TrackSelection::Songs(vec![song_id.clone()]),
            artwork: req.artwork,
            lyrics: req.lyrics,
            dry_run: false,
            overwrite: req.overwrite,
        };

        match fetch_artwork_and_lyrics_with_options(
            &guard,
            navidrome.as_ref(),
            &queue,
            &ctx,
            fetcher.as_ref(),
            single_req,
            true,
            Some(&mut art_cache),
        )
        .await
        {
            Ok(report) => {
                status.artwork_written += report.artwork_files_written;
                status.lyrics_written += report.lyrics_files_written;
                for entry in &report.entries {
                    let summary = summarize_entry(entry);
                    let mut track_had_write = false;
                    let mut track_had_error = entry.outcome.is_err();
                    let mut track_had_not_found = false;
                    let mut track_had_skip = false;

                    for st in [summary.artwork_status, summary.lyrics_status]
                        .into_iter()
                        .flatten()
                    {
                        match st {
                            BackfillItemStatus::Written => track_had_write = true,
                            BackfillItemStatus::AlreadyPresent | BackfillItemStatus::Skipped => {
                                track_had_skip = true
                            }
                            BackfillItemStatus::NotFound => track_had_not_found = true,
                            BackfillItemStatus::Error => track_had_error = true,
                            BackfillItemStatus::WouldWrite => {}
                        }
                    }

                    if track_had_error {
                        status.errors += 1;
                    } else if !track_had_write {
                        if track_had_not_found {
                            status.not_found += 1;
                        } else if track_had_skip {
                            status.skipped += 1;
                        }
                    }

                    status.recent_entries.push(summary);
                    if status.recent_entries.len() > MAX_RECENT_ENTRIES {
                        let excess = status.recent_entries.len() - MAX_RECENT_ENTRIES;
                        status.recent_entries.drain(0..excess);
                    }
                }
            }
            Err(failure) => {
                warn!(
                    "Library care backfill track {} failed for user {}: {}",
                    song_id, user_id, failure.message
                );
                status.errors += 1;
                status.recent_entries.push(BackfillEntrySummary {
                    song_id,
                    title: String::new(),
                    artist: String::new(),
                    album: String::new(),
                    artwork_status: None,
                    lyrics_status: None,
                    synced_lyrics: None,
                    note: sanitize_note(Some(&failure.message)),
                });
                if status.recent_entries.len() > MAX_RECENT_ENTRIES {
                    let excess = status.recent_entries.len() - MAX_RECENT_ENTRIES;
                    status.recent_entries.drain(0..excess);
                }
            }
        }

        status.processed = idx + 1;
        publish_status(&user_id, &ctx, &status).await;

        if !politeness_delay.is_zero() && status.processed < status.total {
            tokio::select! {
                _ = tokio::time::sleep(politeness_delay) => {}
                _ = cancel.cancelled() => {
                    break;
                }
            }
        }
    }

    let was_cancelled = cancel.is_cancelled();
    status.current_label = None;

    if status.artwork_written > 0 || status.lyrics_written > 0 {
        status.state = BackfillJobState::Scanning;
        publish_status(&user_id, &ctx, &status).await;

        let scan_status = match navidrome.navidrome_of(&ctx.id()).await {
            Ok(own_navi) => {
                let outcome = trigger_and_wait_scan(
                    &db,
                    navidrome.as_ref(),
                    &ctx.id(),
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
        status.scan_status = Some(scan_status);
        crate::events::notify_user(&ctx.id(), &[StateDomain::Library], None, None);
    }

    status.state = if was_cancelled {
        BackfillJobState::Cancelled
    } else {
        BackfillJobState::Completed
    };
    info!(
        "Library care backfill {} finished for user {} (state={:?}, art={}, lyrics={}, errors={})",
        status.job_id,
        user_id,
        status.state,
        status.artwork_written,
        status.lyrics_written,
        status.errors
    );
    publish_status(&user_id, &ctx, &status).await;
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use shared::download::DownloadEvent;
    use shared::library_care::BackfillItemStatus;

    use super::*;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::jobs::runner::Acquire;
    use crate::core::test_ctx;
    use crate::core::tracks::extras::{FetchedArt, FetchedLyrics};
    use crate::test_navidrome::{NavidromeFor, NavidromeStub};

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
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            self.lyrics_calls.fetch_add(1, Ordering::SeqCst);
            Ok(Some(FetchedLyrics {
                content: "[00:01.00] Hello world".into(),
                synced: true,
                source: "lrclib".into(),
            }))
        }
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

        // Concurrent second start for the same user must be refused with InvalidInput (409).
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
        assert_eq!(dup_err.code, FailureCode::InvalidInput);

        // Cancel cleanly while running.
        let cancelled_ack = cancel_for_user(&uid).await;
        assert!(cancelled_ack.is_some());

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
        )
        .await
        .unwrap();

        assert_eq!(
            ids.len(),
            120,
            "AllMissingFromAudit must collect beyond AUDIT_MAX_SAMPLE (100) up to limit"
        );
    }
}
