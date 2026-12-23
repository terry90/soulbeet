use dioxus::prelude::*;
use shared::library_care::{
    BackfillJobStatus, BackfillPreviewReport, BackfillRequest, BatchDeleteConfirmation,
    BatchDeletePreview, BatchDeleteResult, DuplicateSelection, DuplicatesReport,
    LibraryAuditReport, LowBitrateQuery, LowBitrateReport, ReplacementConfirmation,
    ReplacementReview, ReplacementReviewRequest, TrackInspectView, TrackRetagRequest,
    TrackRetagResponse,
};

#[cfg(feature = "server")]
use super::failure_error;
#[cfg(feature = "server")]
use crate::core::delete_guard::{Guard, LiveListeners};
#[cfg(feature = "server")]
use crate::core::index::ServerNavidrome;
#[cfg(feature = "server")]
use crate::core::library;
#[cfg(feature = "server")]
use crate::core::library_care;
#[cfg(feature = "server")]
use crate::core::tracks::backfill_job;
#[cfg(feature = "server")]
use crate::core::tracks::extras::LiveExtrasFetcher;
#[cfg(feature = "server")]
use crate::core::tracks::replacement;
#[cfg(feature = "server")]
use crate::import_queue::IMPORT_QUEUE;
#[cfg(feature = "server")]
use crate::AuthSession;
#[cfg(feature = "server")]
use shared::failure::Stage;

/// Runs a read-only library health scan strictly scoped to the caller's owned folders.
#[post("/api/library-care/audit", auth: AuthSession)]
pub async fn library_care_audit(
    folder_id: Option<String>,
    sample_limit: Option<usize>,
) -> Result<LibraryAuditReport, ServerFnError> {
    let navi = library::navidrome_for(&ServerNavidrome, &auth.0, Stage::LibraryCheck)
        .await
        .map_err(failure_error)?;
    let fid = folder_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    library_care::run_audit_in(
        &crate::db::DB,
        &navi,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        fid,
        sample_limit,
    )
    .await
    .map_err(failure_error)
}

/// Runs a safe dry-run preview of cover art and lyrics updates without writing any files.
#[post("/api/library-care/backfill/preview", auth: AuthSession)]
pub async fn library_care_backfill_preview(
    req: BackfillRequest,
) -> Result<BackfillPreviewReport, ServerFnError> {
    let guard = Guard::live();
    let fetcher = LiveExtrasFetcher::new();
    backfill_job::preview_backfill_in(
        &guard,
        &ServerNavidrome,
        &IMPORT_QUEUE,
        &fetcher,
        &auth.0,
        &req,
    )
    .await
    .map_err(failure_error)
}

/// Starts a non-blocking, throttled, cancellable background job to fetch missing cover art and
/// lyrics for the selected tracks or audit findings.
#[post("/api/library-care/backfill/start", auth: AuthSession)]
pub async fn library_care_backfill_start(
    req: BackfillRequest,
) -> Result<BackfillJobStatus, ServerFnError> {
    backfill_job::start_backfill_job(auth.0, req)
        .await
        .map_err(failure_error)
}

/// Lists the exact existing covers and lyrics the caller could replace. Changes nothing.
#[post("/api/library-care/replace/review", auth: AuthSession)]
pub async fn library_care_replace_review(
    req: ReplacementReviewRequest,
) -> Result<ReplacementReview, ServerFnError> {
    replacement::review_library_in(&Guard::live(), &ServerNavidrome, &auth.0, &req)
        .await
        .map_err(failure_error)
}

/// Replaces the files picked from the caller's own review, once and before it expires. Each file
/// is checked again right before it is replaced. Progress and Stop are those of a backfill.
#[post("/api/library-care/replace/start", auth: AuthSession)]
pub async fn library_care_replace_start(
    confirmation: ReplacementConfirmation,
) -> Result<BackfillJobStatus, ServerFnError> {
    backfill_job::start_replacement_job(auth.0, confirmation)
        .await
        .map_err(failure_error)
}

/// Returns the caller's current or most recent background backfill job status.
#[get("/api/library-care/backfill/status", auth: AuthSession)]
pub async fn library_care_backfill_status() -> Result<Option<BackfillJobStatus>, ServerFnError> {
    Ok(backfill_job::status_for_user(&auth.0.user_id).await)
}

/// Requests cooperative cancellation of the caller's active background backfill job.
#[post("/api/library-care/backfill/cancel", auth: AuthSession)]
pub async fn library_care_backfill_cancel() -> Result<Option<BackfillJobStatus>, ServerFnError> {
    Ok(backfill_job::cancel_for_user(&auth.0.id()).await)
}

/// Lists duplicate track groups touching the caller's owned folders (or one requested folder).
#[get("/api/library-care/duplicates?folder_id", auth: AuthSession)]
pub async fn library_care_duplicates(
    folder_id: Option<String>,
) -> Result<DuplicatesReport, ServerFnError> {
    let navi = library::navidrome_for(&ServerNavidrome, &auth.0, Stage::LibraryCheck)
        .await
        .map_err(failure_error)?;
    let fid = folder_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    library_care::list_duplicates_in(
        &crate::db::DB,
        &navi,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        fid,
    )
    .await
    .map_err(failure_error)
}

/// Previews Soulbeet's Multi-Listener Delete Guard verdict across up to 50 selected duplicate
/// copies without mutating disk or library state.
#[post("/api/library-care/duplicates/preview-delete", auth: AuthSession)]
pub async fn library_care_duplicates_preview_delete(
    selections: Vec<DuplicateSelection>,
) -> Result<BatchDeletePreview, ServerFnError> {
    let guard = Guard::live();
    library_care::preview_duplicate_delete_in(&guard, &auth.0, &selections)
        .await
        .map_err(failure_error)
}

/// Removes selected duplicate copies through Soulbeet's live Multi-Listener Delete Guard.
/// Re-evaluates all 6 safety rules immediately before unlinking and skips any protected track.
#[post("/api/library-care/duplicates/execute-delete", auth: AuthSession)]
pub async fn library_care_duplicates_execute_delete(
    confirmation: BatchDeleteConfirmation,
) -> Result<BatchDeleteResult, ServerFnError> {
    let guard = Guard::live();
    let (result, should_scan) =
        library_care::execute_duplicate_delete_in(&guard, &IMPORT_QUEUE, &auth.0, &confirmation)
            .await
            .map_err(failure_error)?;
    if should_scan {
        if let Ok(own_navi) = crate::services::navidrome_client_for_user(&auth.0.user_id).await {
            let outcome = crate::core::tracks::trigger_and_wait_scan(
                &crate::db::DB,
                &ServerNavidrome,
                &auth.0.id(),
                &own_navi,
                Stage::LibraryCheck,
                std::time::Duration::from_secs(8),
            )
            .await;
            if outcome == crate::core::tracks::ScanWaitOutcome::Completed {
                crate::events::notify_user(
                    &auth.0.id(),
                    &[
                        shared::events::StateDomain::Library,
                        shared::events::StateDomain::Curation,
                    ],
                    None,
                    None,
                );
            }
        } else {
            crate::core::scan::spawn_quick_scan(auth.0.id());
        }
    }
    Ok(result)
}

/// Lists low-bitrate or format-filtered tracks in the caller's owned folders, annotated with
/// verified match eligibility and active lossless upgrade status.
#[post("/api/library-care/low-bitrate", auth: AuthSession)]
pub async fn library_care_low_bitrate(
    query: LowBitrateQuery,
) -> Result<LowBitrateReport, ServerFnError> {
    let navi = library::navidrome_for(&ServerNavidrome, &auth.0, Stage::LibraryCheck)
        .await
        .map_err(failure_error)?;
    library_care::list_low_bitrate_in(
        &crate::db::DB,
        &navi,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        &query,
    )
    .await
    .map_err(failure_error)
}

/// Inspects a track for the Track Inspector or Fix Metadata modal without leaking raw host paths.
#[get("/api/library-care/inspect/{song_id}", auth: AuthSession)]
pub async fn library_care_inspect_track(song_id: String) -> Result<TrackInspectView, ServerFnError> {
    library_care::inspect_track_in(
        &crate::db::DB,
        &LiveListeners,
        &ServerNavidrome,
        &IMPORT_QUEUE,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        &song_id,
    )
    .await
    .map_err(failure_error)
}

/// Applies direct tag edits or automatic MusicBrainz rematching (supporting dry-run preview and
/// safe two-scan file relocation) on tracks inside the caller's owned folders.
#[post("/api/library-care/retag", auth: AuthSession)]
pub async fn library_care_retag(
    req: TrackRetagRequest,
) -> Result<TrackRetagResponse, ServerFnError> {
    let guard = Guard::live();
    library_care::retag_track_in(&guard, &ServerNavidrome, &IMPORT_QUEUE, &auth.0, req)
        .await
        .map_err(failure_error)
}
