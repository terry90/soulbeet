use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchChoices};
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, ImportJobSummary, ImportOutcome,
    PlaylistImportPreview, RetryPlaylistImportRequest,
};

#[cfg(feature = "server")]
use crate::{server_fns::failure_error, AuthSession};

/// Resolves an external playlist URL (Spotify, YouTube Music, Deezer, or ListenBrainz)
/// and checks each track against the user's Navidrome library.
#[post("/api/playlists/import/preview", auth: AuthSession)]
pub async fn preview_playlist_import(url: String) -> Result<PlaylistImportPreview, ServerFnError> {
    crate::core::playlists::import::preview_playlist_import(
        &crate::core::index::ServerNavidrome,
        &auth.0,
        &url,
    )
    .await
    .map_err(failure_error)
}

/// Creates or appends to a Navidrome playlist with already-owned tracks and queues missing
/// tracks across enabled download backends. Goes on when the browser disconnects; the same
/// request with the same `request_id` gets the answer of the first. Refused when the review was
/// opened by another account than the one signed in now; older clients do not name theirs.
#[post("/api/playlists/import/commit", auth: AuthSession)]
pub async fn commit_playlist_import(
    req: CommitPlaylistImportRequest,
    expected_user_id: Option<String>,
) -> Result<CommitPlaylistImportResponse, ServerFnError> {
    super::check_account(&auth.0.user_id, expected_user_id.as_deref())?;
    let ctx = auth.0.clone();
    crate::core::playlists::import_outcomes::commit_once(&auth.0, req, |req| async move {
        crate::core::playlists::import::commit_playlist_import(
            &crate::core::jobs::runner::ACQUIRE,
            &crate::core::index::ServerNavidrome,
            &ctx,
            req,
        )
        .await
    })
    .await
    .map_err(crate::server_fns::server_error)?
    .map_err(failure_error)
}

/// Asks again for refused tracks of an import, each at the place it had in the playlist, and
/// answers one outcome per position.
#[post("/api/playlists/import/retry-refused", auth: AuthSession)]
pub async fn retry_refused_imports(
    req: RetryPlaylistImportRequest,
) -> Result<Vec<ImportOutcome>, ServerFnError> {
    let ctx = auth.0.clone();
    tokio::spawn(async move {
        crate::core::playlists::import_outcomes::retry_refused(
            &crate::core::jobs::runner::ACQUIRE,
            &crate::core::index::ServerNavidrome,
            &ctx,
            req,
        )
        .await
    })
    .await
    .map_err(crate::server_fns::server_error)?
    .map_err(failure_error)
}

/// Lists the caller's active and recent (last 24h) playlist import jobs (`BatchOrigin::Import`),
/// including selectable source candidates for jobs waiting in `needs_source_choice`.
#[get("/api/playlists/import/jobs", auth: AuthSession)]
pub async fn list_import_jobs() -> Result<Vec<ImportJobSummary>, ServerFnError> {
    crate::core::playlists::import::list_import_jobs(
        &crate::core::jobs::runner::ACQUIRE,
        &auth.0,
    )
    .await
    .map_err(failure_error)
}

/// Resolves a playlist import job waiting for source choice: downloads the chosen candidate
/// (`Some(candidate_index)`) or skips/cancels the job (`None`).
#[post("/api/playlists/import/jobs/resolve", auth: AuthSession)]
pub async fn resolve_import_job_choice(
    job_id: String,
    candidate_index: Option<usize>,
) -> Result<(), ServerFnError> {
    crate::core::playlists::import::resolve_import_job_choice(
        &crate::core::jobs::runner::ACQUIRE,
        &auth.0,
        &job_id,
        candidate_index,
    )
    .await
    .map_err(failure_error)
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PlaylistImportDecision {
    Import(ImportChoice),
    Discard,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PlaylistImportOutcome {
    Importing,
    Dismissed { files_left: usize },
}

/// Load beets matches only when the listener opens this track's picker.
#[post("/api/playlists/import/jobs/choices", auth: AuthSession)]
pub async fn playlist_import_choices(job_id: String) -> Result<MatchChoices, ServerFnError> {
    crate::core::playlists::import::playlist_import_choices(
        &crate::core::jobs::runner::ACQUIRE,
        &auth.0,
        &job_id,
    )
    .await
    .map_err(failure_error)
}

/// Decide a downloaded track without needing a live Transfers subscription.
#[post("/api/playlists/import/jobs/decide", auth: AuthSession)]
pub async fn decide_playlist_import(
    job_id: String,
    decision: PlaylistImportDecision,
) -> Result<PlaylistImportOutcome, ServerFnError> {
    // Finish the handoff from the retry store even if the browser disconnects.
    let ctx = auth.0.clone();
    tokio::spawn(async move {
        crate::core::playlists::import::decide_playlist_import(
            &crate::core::jobs::runner::ACQUIRE,
            &ctx,
            &job_id,
            decision,
        )
        .await
    })
    .await
    .map_err(crate::server_fns::server_error)?
    .map_err(failure_error)
}

/// Takes the finished (`HISTORY_STATES`) playlist imports of the signed-in user off the list and
/// returns how many. Their songs, downloads and playlist order stay.
#[post("/api/playlists/import/jobs/clear-finished", auth: AuthSession)]
pub async fn clear_finished_import_jobs() -> Result<u64, ServerFnError> {
    crate::core::playlists::import::clear_finished_import_jobs(
        &crate::core::jobs::runner::ACQUIRE,
        &auth.0,
    )
    .await
    .map_err(failure_error)
}

/// Takes one failed playlist import off the list. A retry brings it back.
#[post("/api/playlists/import/jobs/dismiss", auth: AuthSession)]
pub async fn dismiss_import_job(job_id: String) -> Result<bool, ServerFnError> {
    crate::core::playlists::import::dismiss_import_job(
        &crate::core::jobs::runner::ACQUIRE,
        &auth.0,
        &job_id,
    )
    .await
    .map_err(failure_error)
}

/// Retries a failed or cancelled playlist import job (trying the next untried candidate or a
/// fresh search).
#[post("/api/playlists/import/jobs/retry", auth: AuthSession)]
pub async fn retry_import_job(job_id: String) -> Result<(), ServerFnError> {
    crate::core::playlists::import::retry_import_job(
        &crate::core::jobs::runner::ACQUIRE,
        &auth.0,
        &job_id,
    )
    .await
    .map_err(failure_error)
}
