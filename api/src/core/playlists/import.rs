//! URL playlist import orchestration: preview against Navidrome library and commit into
//! `core::jobs::ensure_with_origin` + `core::playlists::fill`.

use std::sync::Arc;

use futures::StreamExt;
use shared::backends::{delivery, Delivery};
use shared::download::MatchChoices;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, CommitPlaylistImportTrack,
    ExternalPlaylist, ImportJobCandidate, ImportJobSummary, ImportMatchStatus, ImportPreviewTrack,
    PlaylistImportPreview, PlaylistImportTarget, ResolvedShareUrl, HISTORY_STATES,
};
use soulbeet::playlist_import::share_url::{resolve_share_text, ResolvedExternalShare};
use soulbeet::playlist_import::{resolve_playlist_url, PlaylistImportError, MAX_PLAYLIST_TRACKS};
use tracing::warn;

use super::fill::{self, PlaylistTarget};
use super::import_outcomes::outcome_of;
use super::NewPlaylist;
use crate::auth::UserCtx;
use crate::core::acquire::AUTO_SELECT_SCORE_THRESHOLD;
use crate::core::database_failure;
use crate::core::folders::for_user_in;
use crate::core::index::NavidromeOf;
use crate::core::jobs::retry::{
    cancel, download_source, retry, NewSearchArgs, RetryAnswer, SourceTarget,
};
use crate::core::jobs::runner::Acquire;
use crate::core::jobs::{
    allowed, ensure_with_origin, job_failure, job_not_found, job_view, recent_failures, untried,
    untried_given, views_of, EnsureItem, EnsureRefusal, Ensured, RetryMode, Wanted,
};
use crate::core::library::{find, navidrome_for, MatchKind, Reference};
use crate::core::sources::{candidate_id, parse_candidate_id};
use crate::import_queue::RetryKey;
use crate::ledger::store;
use crate::ledger::{BatchOrigin, JobKind, JobOptions, JobState, Pick, SourceFilters};
use crate::server_fns::download::failover::MAX_SOURCES_PER_TRACK;
use crate::server_fns::{PlaylistImportDecision, PlaylistImportOutcome};
use crate::services::NavidromeLookupError;

const PREVIEW_LOOKUP_CONCURRENCY: usize = 8;
const MAX_PLAYLIST_NAME_CHARS: usize = 255;
const MAX_PLAYLIST_COMMENT_CHARS: usize = 2000;
const RECENT_IMPORT_JOBS_WINDOW_SECS: i64 = 24 * 60 * 60;
const MAX_IMPORT_JOBS_LISTED: usize = 50;
const MAX_IMPORT_JOB_CANDIDATES: usize = 5;
const LOSSLESS_EXTS: [&str; 6] = ["flac", "wav", "aiff", "aif", "ape", "wv"];

fn map_import_error(err: PlaylistImportError) -> Failure {
    match err {
        PlaylistImportError::InvalidUrl(msg) => {
            Failure::new(FailureCode::InvalidInput, Stage::Input, RetryAdvice::NotRetryable, msg)
        }
        PlaylistImportError::NotFound(msg) => Failure::new(
            FailureCode::UnknownHandle,
            Stage::Input,
            RetryAdvice::NotRetryable,
            msg,
        ),
        PlaylistImportError::EmptyPlaylist => Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "This playlist contains no importable tracks.",
        ),
        PlaylistImportError::Upstream(msg) => Failure::new(
            FailureCode::MetadataUnavailable,
            Stage::Input,
            RetryAdvice::SameSourceLater,
            msg,
        ),
    }
}

/// Resolves a shared external link or free-form share message for `ctx`, checking
/// library ownership for single tracks or producing a playlist/album import preview.
pub(crate) async fn resolve_share_text_for_user(
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    raw_text: &str,
) -> Result<ResolvedShareUrl, Failure> {
    let resolved = resolve_share_text(raw_text)
        .await
        .map_err(map_import_error)?;
    resolve_share_external(navidrome, ctx, resolved).await
}

/// Annotates an already-resolved external share target against the caller's Navidrome library.
pub(crate) async fn resolve_share_external(
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    resolved: ResolvedExternalShare,
) -> Result<ResolvedShareUrl, Failure> {
    match resolved {
        ResolvedExternalShare::Track(track) => {
            let already_owned_song_id = match navidrome.navidrome_of(&ctx.id()).await {
                Ok(navi) => {
                    let reference = Reference {
                        artist: track.artist.clone(),
                        title: track.title.clone(),
                        album: track.album.clone(),
                        recording_mbid: track.recording_mbid.clone(),
                        duration_s: track.duration_s,
                    };
                    match find(&navi, &reference).await {
                        Ok(found) => found
                            .matches
                            .into_iter()
                            .find(|m| matches!(m.how.kind, MatchKind::Mbid | MatchKind::Exact))
                            .map(|m| m.song.song_id),
                        Err(failure) => {
                            warn!(
                                "Share capture library lookup failed for {} - {}: {}",
                                track.artist, track.title, failure.message
                            );
                            None
                        }
                    }
                }
                Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => None,
                Err(e) => {
                    warn!(
                        "Share capture could not load Navidrome client for user {}: {}",
                        ctx.user_id, e
                    );
                    None
                }
            };

            Ok(ResolvedShareUrl::Track {
                platform: track.platform,
                source_url: track.source_url,
                artist: track.artist,
                title: track.title,
                album: track.album,
                duration_s: track.duration_s,
                cover_url: track.cover_url,
                recording_mbid: track.recording_mbid,
                already_owned_song_id,
            })
        }
        ResolvedExternalShare::Collection {
            collection_kind,
            playlist,
        } => {
            let preview = preview_external_playlist(navidrome, ctx, playlist).await?;
            Ok(ResolvedShareUrl::Collection {
                collection_kind,
                preview,
            })
        }
    }
}

/// Resolves an external playlist URL and annotates every track against the caller's Navidrome
/// library using bounded concurrency.
pub(crate) async fn preview_playlist_import(
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    url: &str,
) -> Result<PlaylistImportPreview, Failure> {
    let external = resolve_playlist_url(url).await.map_err(map_import_error)?;
    preview_external_playlist(navidrome, ctx, external).await
}

/// Annotates an already-resolved `ExternalPlaylist` against the caller's Navidrome library.
pub(crate) async fn preview_external_playlist(
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    external: ExternalPlaylist,
) -> Result<PlaylistImportPreview, Failure> {
    let navi = match navidrome.navidrome_of(&ctx.id()).await {
        Ok(navi) => Some(navi),
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => None,
        Err(e) => return Err(e.failure(Stage::LibraryCheck, e.to_string())),
    };

    let linked = navi.is_some();
    let total = external.tracks.len();

    let tracks: Vec<ImportPreviewTrack> = if let Some(navi) = navi {
        let mut results: Vec<(usize, ImportPreviewTrack)> =
            futures::stream::iter(external.tracks.into_iter().enumerate().map(|(index, t)| {
                let navi = navi.clone();
                async move {
                    let reference = Reference {
                        artist: t.artist.clone(),
                        title: t.title.clone(),
                        album: t.album.clone(),
                        recording_mbid: t.recording_mbid.clone(),
                        duration_s: t.duration_s,
                    };
                    let mut lookup_failed = false;
                    let (match_status, matched_song_id, matched_label) =
                        match find(&navi, &reference).await {
                            Ok(found) => match found.matches.into_iter().next() {
                                Some(m) => {
                                    let status = match m.how.kind {
                                        MatchKind::Mbid | MatchKind::Exact => {
                                            ImportMatchStatus::InLibrary
                                        }
                                        MatchKind::Fuzzy => ImportMatchStatus::Fuzzy,
                                    };
                                    let label = match m.song.artist {
                                        Some(ref a) if !a.is_empty() => {
                                            format!("{a} - {}", m.song.title)
                                        }
                                        _ => m.song.title.clone(),
                                    };
                                    (status, Some(m.song.song_id), Some(label))
                                }
                                None => (ImportMatchStatus::Missing, None, None),
                            },
                            Err(failure) => {
                                warn!(
                                    "Playlist preview library lookup failed for {} - {}: {}",
                                    t.artist, t.title, failure.message
                                );
                                lookup_failed = true;
                                (ImportMatchStatus::Missing, None, None)
                            }
                        };
                    (
                        index,
                        ImportPreviewTrack {
                            index,
                            artist: t.artist,
                            title: t.title,
                            album: t.album,
                            duration_s: t.duration_s,
                            recording_mbid: t.recording_mbid,
                            match_status,
                            matched_song_id,
                            matched_label,
                            lookup_failed,
                        },
                    )
                }
            }))
            .buffer_unordered(PREVIEW_LOOKUP_CONCURRENCY)
            .collect()
            .await;
        results.sort_by_key(|(idx, _)| *idx);
        results.into_iter().map(|(_, track)| track).collect()
    } else {
        let mut out = Vec::with_capacity(total);
        for (index, t) in external.tracks.into_iter().enumerate() {
            out.push(ImportPreviewTrack {
                index,
                artist: t.artist,
                title: t.title,
                album: t.album,
                duration_s: t.duration_s,
                recording_mbid: t.recording_mbid,
                match_status: ImportMatchStatus::Missing,
                matched_song_id: None,
                matched_label: None,
                lookup_failed: false,
            });
        }
        out
    };
    // A library that answered for no track at all was not checked.
    let library_checked = linked && !tracks.iter().all(|track| track.lookup_failed);

    Ok(PlaylistImportPreview {
        platform: external.platform,
        source_url: external.source_url,
        title: external.title,
        description: external.description,
        truncated_note: external.truncated_note,
        library_checked,
        tracks,
    })
}

/// A submitted track as the library and the backends look for it.
pub(super) fn wanted_track(track: CommitPlaylistImportTrack) -> Result<Wanted, Failure> {
    let artist = track.artist.trim().to_string();
    let title = track.title.trim().to_string();
    if artist.is_empty() || title.is_empty() {
        return Err(invalid_input(
            "Every selected track must have an artist and a title.",
        ));
    }
    let album = track
        .album
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    let recording_mbid = track
        .recording_mbid
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty());
    Ok(Wanted::Track(Reference {
        artist,
        title,
        album,
        recording_mbid,
        duration_s: track.duration_s.filter(|&d| d > 0),
    }))
}

/// Starts the downloads of an import, one answer per item in order.
pub(super) async fn ensure_import(
    acquire: &Arc<Acquire>,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    folder_id: &str,
    label: Option<String>,
    items: Vec<Wanted>,
    for_playlist: bool,
) -> Result<Ensured, Failure> {
    let options = JobOptions {
        pick: Pick::Auto,
        min_score: AUTO_SELECT_SCORE_THRESHOLD,
        filters: SourceFilters::default(),
        max_sources: MAX_SOURCES_PER_TRACK as u32,
        replace: None,
    };
    ensure_with_origin(
        acquire,
        navidrome,
        ctx,
        Some(folder_id),
        label,
        items,
        options,
        for_playlist,
        None,
        BatchOrigin::Import,
    )
    .await
    .map_err(|refusal| match refusal {
        EnsureRefusal::Call(c) => c.failure,
        EnsureRefusal::Token(t) => t.failure,
        EnsureRefusal::Taken { failure, .. } => failure,
    })
}

fn invalid_input(msg: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        msg,
    )
}

/// Validates input, checks playlist target and folder ownership, starts download jobs for
/// missing tracks (with `BatchOrigin::Import` and `DuplicateRule::Skip`), and creates/fills
/// the Navidrome playlist in track order.
pub(crate) async fn commit_playlist_import(
    acquire: &Arc<Acquire>,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    req: CommitPlaylistImportRequest,
) -> Result<CommitPlaylistImportResponse, Failure> {
    if req.tracks.is_empty() {
        return Err(invalid_input("Select at least one track to import."));
    }
    if req.tracks.len() > MAX_PLAYLIST_TRACKS {
        return Err(invalid_input(format!(
            "Playlists are capped at {MAX_PLAYLIST_TRACKS} tracks per import."
        )));
    }

    // Resolve the user's single personal library folder up front before touching Navidrome or the ledger.
    let folder = for_user_in(&acquire.db, &ctx.user_id).await?;

    let (target, batch_label) = match req.target {
        PlaylistImportTarget::Create {
            name,
            comment,
            allow_duplicate_name,
        } => {
            let trimmed = name.trim().to_string();
            if trimmed.is_empty() {
                return Err(invalid_input("Playlist name cannot be empty."));
            }
            if trimmed.chars().count() > MAX_PLAYLIST_NAME_CHARS {
                return Err(invalid_input(format!(
                    "Playlist name must be {MAX_PLAYLIST_NAME_CHARS} characters or fewer."
                )));
            }
            let comment = comment
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty());
            if let Some(ref c) = comment {
                if c.chars().count() > MAX_PLAYLIST_COMMENT_CHARS {
                    return Err(invalid_input(format!(
                        "Playlist comment must be {MAX_PLAYLIST_COMMENT_CHARS} characters or fewer."
                    )));
                }
            }
            let label = format!("Import: {trimmed}");
            let target = PlaylistTarget::Create(NewPlaylist {
                name: trimmed,
                comment,
                public: None,
                song_ids: vec![],
                allow_duplicate_name,
            });
            (target, label)
        }
        PlaylistImportTarget::Existing { playlist_id } => {
            let trimmed = playlist_id.trim().to_string();
            if trimmed.is_empty() {
                return Err(invalid_input("Playlist ID cannot be empty."));
            }
            let label = "Playlist import".to_string();
            (PlaylistTarget::Existing(trimmed), label)
        }
    };

    let mut items = Vec::with_capacity(req.tracks.len());
    for track in req.tracks {
        items.push(wanted_track(track)?);
    }

    let navi = navidrome_for(navidrome, ctx, Stage::Playlist).await?;
    // Pre-flight target validation without holding the playlist mutex across library lookups.
    {
        let _preflight_locks = fill::prepare(&navi, ctx, &target)
            .await
            .map_err(|r| r.failure())?;
    }

    let mut ensured = ensure_import(
        acquire,
        navidrome,
        ctx,
        &folder.id,
        Some(batch_label),
        items,
        true,
    )
    .await?;

    // Re-acquire the playlist mutex only for the actual playlist creation/update.
    // If re-validation or playlist creation fails after jobs were created, cancel those newly
    // created jobs so they are not silently orphaned.
    let _locks = match fill::prepare(&navi, ctx, &target).await {
        Ok(locks) => locks,
        Err(refusal) => {
            cancel_created_jobs(acquire, ctx, &ensured.items).await;
            return Err(refusal.failure());
        }
    };

    let written = match fill::begin(
        &acquire.ledger,
        &navi,
        ctx,
        &mut ensured.batch_id,
        &target,
        &ensured.items,
    )
    .await
    {
        Ok(written) => written,
        Err(refusal) => {
            cancel_created_jobs(acquire, ctx, &ensured.items).await;
            return Err(refusal.failure());
        }
    };

    let mut already_in_library = 0usize;
    let mut queued_for_download = 0usize;
    let mut already_running = 0usize;
    let mut refused = 0usize;
    for item in &ensured.items {
        match item {
            EnsureItem::InLibrary { .. } => already_in_library += 1,
            EnsureItem::Created { .. } => queued_for_download += 1,
            EnsureItem::AlreadyRunning { .. } => already_running += 1,
            EnsureItem::Refused(..) => refused += 1,
        }
    }
    let keeps_order = ensured.batch_id.is_some();
    let outcomes = (ensured.items.iter().enumerate())
        .map(|(position, item)| outcome_of(position, item, keeps_order))
        .collect();

    crate::events::notify_user(
        &ctx.id(),
        &[shared::events::StateDomain::Playlists],
        None,
        Some(written.playlist.playlist_id.clone()),
    );

    Ok(CommitPlaylistImportResponse {
        batch_id: ensured.batch_id,
        playlist_id: written.playlist.playlist_id,
        playlist_name: written.playlist.name,
        already_in_library,
        queued_for_download,
        already_running,
        refused,
        outcomes,
    })
}

pub(super) async fn cancel_created_jobs(acquire: &Acquire, ctx: &UserCtx, items: &[EnsureItem]) {
    for item in items {
        if let EnsureItem::Created { job_id, .. } = item {
            if let Err(err) = cancel(acquire, ctx, job_id).await {
                warn!(
                    "Could not cancel orphaned playlist import job {job_id} after playlist failure: {}",
                    err.message
                );
            }
        }
    }
}

fn candidate_quality(item: Option<&shared::download::DownloadableItem>) -> (String, bool) {
    let Some(item) = item else {
        return ("Unknown".to_string(), false);
    };
    let lossy_backend = delivery(&item.backend) == Delivery::LossyOnly;
    let ext = item
        .facts
        .extension
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty());
    let is_lossy = lossy_backend
        || ext.is_some_and(|e| !LOSSLESS_EXTS.contains(&e.to_ascii_lowercase().as_str()));
    let quality = match (ext, item.facts.bitrate_kbps) {
        (Some(e), Some(kbps)) if !LOSSLESS_EXTS.contains(&e.to_ascii_lowercase().as_str()) => {
            format!("{} {}k", e.to_ascii_uppercase(), kbps)
        }
        (Some(e), _) => e.to_ascii_uppercase(),
        (None, Some(kbps)) => format!("{kbps}k"),
        (None, None) => shared::backends::meta(&item.backend)
            .map(|m| m.name.to_string())
            .unwrap_or_else(|| item.backend.clone()),
    };
    (quality, is_lossy)
}

/// Lists the caller's active and recent (last 24h) `BatchOrigin::Import` jobs, capped at 50,
/// including selectable candidates for any job waiting in `needs_source_choice`.
pub(crate) async fn list_import_jobs(
    acquire: &Acquire,
    ctx: &UserCtx,
) -> Result<Vec<ImportJobSummary>, Failure> {
    let now = chrono::Utc::now().timestamp();
    let cutoff = now - RECENT_IMPORT_JOBS_WINDOW_SECS;

    let records = store::visible_import_jobs(&acquire.db, &ctx.id(), cutoff, MAX_IMPORT_JOBS_LISTED)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let views = views_of(&acquire.db, &acquire.ledger, ctx, records).await?;
    let needs_choice = views
        .iter()
        .any(|v| v.job.state == JobState::NeedsSourceChoice);
    let failures = if needs_choice {
        recent_failures(&acquire.db, now).await?
    } else {
        std::collections::HashMap::new()
    };

    let mut summaries = Vec::with_capacity(views.len());
    for view in views {
        let (artist, title) = if let Some(track) = view.job.wanted.tracks.first() {
            (track.artist.clone(), track.title.clone())
        } else if let Some(album) = &view.job.wanted.album {
            (album.artist.clone(), album.title.clone())
        } else {
            (String::new(), "Unknown Track".to_string())
        };

        let candidates = if view.job.state == JobState::NeedsSourceChoice {
            let untried = untried_given(&view, &failures, now);
            untried
                .candidates
                .into_iter()
                .filter_map(|c| {
                    let (_, candidate_index) = parse_candidate_id(&c.id)?;
                    let first_item = c.group.items.first();
                    let (quality, is_lossy) = candidate_quality(first_item);
                    let source = if !c.group.source.trim().is_empty() {
                        c.group.source.clone()
                    } else {
                        first_item
                            .map(|i| i.backend.clone())
                            .unwrap_or_else(|| "source".to_string())
                    };
                    let label = if !c.group.title.trim().is_empty() {
                        c.group.title.clone()
                    } else {
                        first_item
                            .map(|i| i.title.clone())
                            .filter(|t| !t.trim().is_empty())
                            .unwrap_or_else(|| c.group.group_id.clone())
                    };
                    Some(ImportJobCandidate {
                        candidate_index,
                        source,
                        label,
                        quality,
                        is_lossy,
                    })
                })
                .take(MAX_IMPORT_JOB_CANDIDATES)
                .collect()
        } else {
            Vec::new()
        };

        let (error, failure) = if view.job.state == JobState::NeedsDecision {
            let undecided = (view.slots.iter()).find(|slot| slot.state == JobState::NeedsDecision);
            (undecided.and_then(|slot| slot.row.as_ref()?.error.clone()), None)
        } else {
            let failure = job_failure(&view);
            (failure.as_ref().map(|f| f.message.clone()), failure)
        };
        summaries.push(ImportJobSummary {
            job_id: view.job.id.clone(),
            batch_id: view.job.batch_id.clone(),
            artist,
            title,
            state: view.job.state.as_str().to_string(),
            error,
            failure,
            tries_again_at: view.job.tries_again_at,
            candidates,
        });
    }

    Ok(summaries)
}

/// Resolves a `BatchOrigin::Import` job waiting for a source choice: downloads the chosen
/// candidate (`Some(candidate_index)`) or cancels/skips the job (`None`), enforcing job ownership.
pub(crate) async fn resolve_import_job_choice(
    acquire: &Arc<Acquire>,
    ctx: &UserCtx,
    job_id: &str,
    candidate_index: Option<usize>,
) -> Result<(), Failure> {
    let view = job_view(acquire, ctx, job_id)
        .await?
        .ok_or_else(job_not_found)?;
    if view.job.origin != BatchOrigin::Import {
        return Err(job_not_found());
    }

    let answer = match candidate_index {
        Some(idx) => {
            let search_id = view.job.search_id.as_deref().ok_or_else(|| {
                Failure::new(
                    FailureCode::UnknownHandle,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "No search results available for this import job",
                )
            })?;
            let cid = candidate_id(search_id, idx);
            download_source(acquire, ctx, SourceTarget::Job(job_id.to_string()), &cid).await?
        }
        None => cancel(acquire, ctx, job_id).await?,
    };

    match answer {
        RetryAnswer::Applied(_) | RetryAnswer::AppliedUnread { .. } => Ok(()),
        RetryAnswer::Refused(f, _) | RetryAnswer::Unavailable(f, _) => Err(f),
        RetryAnswer::InvalidInput { field, expected } => Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            format!("Invalid {field}: {expected}"),
        )),
    }
}

async fn waiting_track<'a>(
    acquire: &Acquire,
    ctx: &UserCtx,
    job_id: &'a str,
) -> Result<RetryKey<'a>, Failure> {
    let job = store::job_record(&acquire.db, job_id, &ctx.id())
        .await
        .map_err(|e| database_failure(Stage::Import, e))?
        .filter(|j| j.origin == BatchOrigin::Import && j.kind == JobKind::Track)
        .ok_or_else(job_not_found)?;
    if job.state != JobState::NeedsDecision {
        return Err(crate::import_queue::nothing_to_retry().failure);
    }
    Ok(RetryKey::TrackJob(job_id))
}

pub(crate) async fn playlist_import_choices(
    acquire: &Acquire,
    ctx: &UserCtx,
    job_id: &str,
) -> Result<MatchChoices, Failure> {
    let key = waiting_track(acquire, ctx, job_id).await?;
    acquire
        .queue
        .choices_by(&ctx.id(), key)
        .map_err(|e| e.failure)
}

pub(crate) async fn decide_playlist_import(
    acquire: &Acquire,
    ctx: &UserCtx,
    job_id: &str,
    decision: PlaylistImportDecision,
) -> Result<PlaylistImportOutcome, Failure> {
    let key = waiting_track(acquire, ctx, job_id).await?;
    let result = match decision {
        PlaylistImportDecision::Import(choice) => acquire
            .queue
            .retry_by(&ctx.id(), key, choice)
            .await
            .map(|()| PlaylistImportOutcome::Importing),
        PlaylistImportDecision::Discard => {
            acquire.queue.discard_by(&ctx.id(), key).await.map(|d| {
                PlaylistImportOutcome::Dismissed {
                    files_left: d.files_left.len(),
                }
            })
        }
    };
    // A refusal can also change the job when the staged file has disappeared.
    acquire
        .ledger
        .applied()
        .await
        .map_err(|e| database_failure(Stage::Import, e))?;
    result.map_err(|e| e.failure)
}

/// Takes every import that is history off the list.
pub(crate) async fn clear_finished_import_jobs(
    acquire: &Acquire,
    ctx: &UserCtx,
) -> Result<u64, Failure> {
    hide_import_jobs(acquire, ctx, &HISTORY_STATES, None).await
}

/// Takes one failed import off the list, until it is retried.
pub(crate) async fn dismiss_import_job(
    acquire: &Acquire,
    ctx: &UserCtx,
    job_id: &str,
) -> Result<bool, Failure> {
    let hidden = hide_import_jobs(acquire, ctx, &["failed"], Some(job_id)).await?;
    Ok(hidden > 0)
}

/// Hides the current revision of each import in one of `states`, or of `only`. A playlist may
/// still need the job's result, even if it belongs to a different batch or has not yet stored its
/// order.
async fn hide_import_jobs(
    acquire: &Acquire,
    ctx: &UserCtx,
    states: &[&str],
    only: Option<&str>,
) -> Result<u64, Failure> {
    let states = states.join("', '");
    let hidden = sqlx::query(&format!(
        "UPDATE jobs SET import_cleared_seq = user_seq \
         WHERE user_id = ?1 AND state IN ('{states}') AND import_cleared_seq IS NOT user_seq \
           AND id = COALESCE(?2, id) \
           AND batch_id IN (SELECT id FROM batches WHERE user_id = ?1 AND origin = 'import')"
    ))
    .bind(ctx.id().to_string())
    .bind(only)
    .execute(&acquire.db)
    .await
    .map_err(|e| database_failure(Stage::Input, e))?;
    Ok(hidden.rows_affected())
}

/// Retry the library scan for a song already imported. For a failed or cancelled
/// download, try the next untried source or launch a fresh search.
pub(crate) async fn retry_import_job(
    acquire: &Arc<Acquire>,
    ctx: &UserCtx,
    job_id: &str,
) -> Result<(), Failure> {
    let view = job_view(acquire, ctx, job_id)
        .await?
        .ok_or_else(job_not_found)?;
    if view.job.origin != BatchOrigin::Import {
        return Err(job_not_found());
    }
    let now = chrono::Utc::now().timestamp();
    let available = untried(&acquire.db, &view, now).await?;
    let (mode, args) = if allowed(&view, &available, RetryMode::IndexOnly) {
        (RetryMode::IndexOnly, None)
    } else if allowed(&view, &available, RetryMode::NextSource) {
        (RetryMode::NextSource, None)
    } else {
        (RetryMode::NewSearch, Some(NewSearchArgs::default()))
    };
    let answer = retry(acquire, ctx, job_id, mode, args).await?;
    match answer {
        RetryAnswer::Applied(_) | RetryAnswer::AppliedUnread { .. } => Ok(()),
        RetryAnswer::Refused(f, _) | RetryAnswer::Unavailable(f, _) => Err(f),
        RetryAnswer::InvalidInput { field, expected } => Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            format!("Invalid {field}: {expected}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_ctx;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::{
        native_song, native_songs, playlist_body, playlist_rows, playlists_body, NavidromeFor,
        NavidromeStub, ADVENT, HOLY,
    };
    use shared::playlist_import::{CommitPlaylistImportTrack, ExternalTrack, PlaylistPlatform};

    #[tokio::test]
    async fn preview_classifies_exact_fuzzy_and_missing_tracks_in_order() {
        let navi = NavidromeStub::start();
        let holy = native_song(HOLY.0, "Marrow Choir", HOLY.1, 263.0, None);
        navi.answer_when(
            "/api/song",
            "title=Marrow+Choir+O+Holy+Night",
            200,
            &format!("[{holy}]"),
        );
        navi.answer_when(
            "/api/song",
            "title=Marrow+Choir+O+Holy+Night+Live",
            200,
            &format!("[{holy}]"),
        );
        navi.answer_when("/api/song", "title=Unknown+Artist+Missing+Song", 200, "[]");

        let external = ExternalPlaylist {
            platform: PlaylistPlatform::Spotify,
            source_url: "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M".into(),
            title: "Winter Favorites".into(),
            description: None,
            tracks: vec![
                ExternalTrack {
                    artist: "Marrow Choir".into(),
                    title: "O Holy Night".into(),
                    album: None,
                    duration_s: Some(263),
                    recording_mbid: None,
                },
                ExternalTrack {
                    artist: "Marrow Choir".into(),
                    title: "O Holy Night Live".into(),
                    album: None,
                    duration_s: None,
                    recording_mbid: None,
                },
                ExternalTrack {
                    artist: "Unknown Artist".into(),
                    title: "Missing Song".into(),
                    album: None,
                    duration_s: Some(200),
                    recording_mbid: None,
                },
            ],
            truncated_note: None,
        };

        let ctx = test_ctx("alice");
        let preview =
            preview_external_playlist(&NavidromeFor(Ok(navi.client())), &ctx, external)
                .await
                .unwrap();

        assert!(preview.library_checked);
        assert_eq!(preview.tracks.len(), 3);
        assert_eq!(preview.tracks[0].index, 0);
        assert_eq!(preview.tracks[0].match_status, ImportMatchStatus::InLibrary);
        assert_eq!(preview.tracks[0].matched_song_id.as_deref(), Some(HOLY.0));

        assert_eq!(preview.tracks[1].index, 1);
        assert_eq!(preview.tracks[1].match_status, ImportMatchStatus::Fuzzy);

        assert_eq!(preview.tracks[2].index, 2);
        assert_eq!(preview.tracks[2].match_status, ImportMatchStatus::Missing);
    }

    #[tokio::test]
    async fn preview_marks_a_song_the_library_did_not_answer_for() {
        let external = |titles: &[&str]| ExternalPlaylist {
            platform: PlaylistPlatform::Deezer,
            source_url: "https://www.deezer.com/playlist/908622995".into(),
            title: "Test".into(),
            description: None,
            tracks: (titles.iter())
                .map(|title| ExternalTrack {
                    artist: "Marrow Choir".into(),
                    title: title.to_string(),
                    album: None,
                    duration_s: None,
                    recording_mbid: None,
                })
                .collect(),
            truncated_note: None,
        };
        let navi = NavidromeStub::start();
        navi.answer_when("/api/song", "title=Marrow+Choir+Snow", 500, "busy");
        navi.answer_when("/api/song", "title=Marrow+Choir+Embers", 200, "[]");
        let ctx = test_ctx("alice");
        let navidrome = NavidromeFor(Ok(navi.client()));
        let preview = preview_external_playlist(&navidrome, &ctx, external(&["Snow", "Embers"]))
            .await
            .unwrap();
        assert!(preview.library_checked);
        let failed: Vec<bool> = preview.tracks.iter().map(|t| t.lookup_failed).collect();
        assert_eq!(failed, [true, false]);

        // With no answer at all, the library was not checked.
        let preview = preview_external_playlist(&navidrome, &ctx, external(&["Snow"]))
            .await
            .unwrap();
        assert!(!preview.library_checked);
    }

    #[tokio::test]
    async fn preview_works_without_navidrome_link() {
        let external = ExternalPlaylist {
            platform: PlaylistPlatform::Deezer,
            source_url: "https://www.deezer.com/playlist/908622995".into(),
            title: "Test".into(),
            description: None,
            tracks: vec![ExternalTrack {
                artist: "Daft Punk".into(),
                title: "Around the World".into(),
                album: None,
                duration_s: Some(429),
                recording_mbid: None,
            }],
            truncated_note: None,
        };

        let ctx = test_ctx("alice");
        let preview = preview_external_playlist(
            &NavidromeFor(Err(|| NavidromeLookupError::NotLinked)),
            &ctx,
            external,
        )
        .await
        .unwrap();

        assert!(!preview.library_checked);
        assert_eq!(preview.tracks.len(), 1);
        assert_eq!(preview.tracks[0].match_status, ImportMatchStatus::Missing);
    }

    #[tokio::test]
    async fn commit_creates_import_batch_and_playlist_and_queues_missing_tracks() {
        let (acq, _effects) = Acquire::for_alice().await;
        let ctx = test_ctx("alice");
        let navi = NavidromeStub::start();
        let holy = native_song(HOLY.0, "Marrow Choir", HOLY.1, 263.0, None);

        navi.answer(
            "/rest/getPlaylists",
            &[&playlists_body(&[]), &playlists_body(&[])],
        );
        navi.answer_when(
            "/api/song",
            "title=Marrow+Choir+O+Holy+Night",
            200,
            &format!("[{holy}]"),
        );
        navi.answer_when(
            "/api/song",
            "title=Carbon+Based+Lifeforms+Fauna",
            200,
            "[]",
        );
        navi.answer_when(
            "/api/song",
            &format!("id={}", HOLY.0),
            200,
            &native_songs(&[(HOLY.0, false)]),
        );
        navi.answer(
            "/rest/createPlaylist",
            &[&playlist_body(
                ADVENT,
                "Imported Mix",
                "alice",
                false,
                "",
                &[HOLY],
            )],
        );
        navi.answer(
            "/rest/updatePlaylist",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#],
        );
        navi.answer(
            &format!("/api/playlist/{ADVENT}/tracks"),
            &[&playlist_rows(&[(1, HOLY.0, HOLY.1, false)])],
        );
        navi.answer(
            "/rest/getPlaylist",
            &[&playlist_body(
                ADVENT,
                "Imported Mix",
                "alice",
                false,
                "Imported from Spotify",
                &[HOLY],
            )],
        );

        let req = CommitPlaylistImportRequest {
            target: PlaylistImportTarget::Create {
                name: "Imported Mix".into(),
                comment: Some("Imported from Spotify".into()),
                allow_duplicate_name: false,
            },
            tracks: vec![
                CommitPlaylistImportTrack {
                    artist: "Marrow Choir".into(),
                    title: "O Holy Night".into(),
                    album: None,
                    duration_s: Some(263),
                    recording_mbid: None,
                },
                CommitPlaylistImportTrack {
                    artist: "Carbon Based Lifeforms".into(),
                    title: "Fauna".into(),
                    album: None,
                    duration_s: Some(312),
                    recording_mbid: None,
                },
            ],
            request_id: None,
        };

        let resp = commit_playlist_import(&acq, &NavidromeFor(Ok(navi.client())), &ctx, req)
            .await
            .unwrap();

        assert!(resp.batch_id.is_some());
        assert_eq!(resp.playlist_id, ADVENT);
        assert_eq!(resp.playlist_name, "Imported Mix");
        assert_eq!(resp.already_in_library, 1);
        assert_eq!(resp.queued_for_download, 1);
        assert_eq!(resp.already_running, 0);
        assert_eq!(resp.refused, 0);

        let batch_id = resp.batch_id.unwrap();
        let origin: String = sqlx::query_scalar("SELECT origin FROM batches WHERE id = ?")
            .bind(&batch_id)
            .fetch_one(&acq.db)
            .await
            .unwrap();
        assert_eq!(origin, "import");
        assert_eq!(
            crate::ledger::DuplicateRule::for_job(BatchOrigin::Import, None),
            crate::ledger::DuplicateRule::Skip
        );

        // CHECK constraint still rejects arbitrary invalid origins.
        let invalid = sqlx::query(
            "INSERT INTO batches (id, user_id, created_at, origin) VALUES ('bad-b', 'alice', 1, 'unknown')",
        )
        .execute(&acq.db)
        .await;
        assert!(invalid.is_err());
    }

    #[tokio::test]
    async fn commit_cancels_created_jobs_when_playlist_creation_fails() {
        let (acq, _effects) = Acquire::for_alice().await;
        // Hold the search turn so the spawned runner stays in Searching while playlist creation fails.
        let _hold = acq.searches.hold_turn_for_test().await;
        let ctx = test_ctx("alice");
        let navi = NavidromeStub::start();

        navi.answer(
            "/rest/getPlaylists",
            &[&playlists_body(&[]), &playlists_body(&[])],
        );
        navi.answer_when(
            "/api/song",
            "title=Carbon+Based+Lifeforms+Fauna",
            200,
            "[]",
        );
        navi.answer_with_status("/rest/createPlaylist", &[(500, "internal error")]);

        let req = CommitPlaylistImportRequest {
            target: PlaylistImportTarget::Create {
                name: "Will Fail".into(),
                comment: None,
                allow_duplicate_name: false,
            },
            tracks: vec![CommitPlaylistImportTrack {
                artist: "Carbon Based Lifeforms".into(),
                title: "Fauna".into(),
                album: None,
                duration_s: Some(312),
                recording_mbid: None,
            }],
            request_id: None,
        };

        let err = commit_playlist_import(&acq, &NavidromeFor(Ok(navi.client())), &ctx, req)
            .await
            .unwrap_err();
        assert_eq!(err.stage, Stage::Playlist);

        // Every created job must have been cancelled rather than left searching/orphaned.
        let jobs = store::jobs_of(&acq.db, &ctx.id(), None, None, &[])
            .await
            .unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, JobState::Cancelled);
    }

    #[tokio::test]
    async fn retrying_an_import_after_a_failed_scan_keeps_the_download() {
        use crate::core::jobs::test_support::{index_failed_track_job, view_of};

        let (acq, effects) = Acquire::for_alice().await;
        let ctx = test_ctx("alice");
        let job = index_failed_track_job(&acq).await;
        let before = view_of(&acq, &job).await;
        sqlx::query("UPDATE batches SET origin = 'import' WHERE id = ?")
            .bind(&before.job.batch_id)
            .execute(&acq.db)
            .await
            .unwrap();
        assert_eq!(clear_finished_import_jobs(&acq, &ctx).await.unwrap(), 0);
        retry_import_job(&acq, &ctx, &job).await.unwrap();
        let after = view_of(&acq, &job).await;
        assert_eq!(after.job.state, JobState::Indexing);
        assert_eq!(after.job.search_id, before.job.search_id);
        assert_eq!(after.slots[0].result, before.slots[0].result);
        assert!(effects.enqueued().is_empty());
        assert_eq!(list_import_jobs(&acq, &ctx).await.unwrap()[0].job_id, job);
    }

    #[tokio::test]
    async fn cleared_imports_fill_both_playlists_after_an_outage_then_expire() {
        use crate::core::jobs::test_support::{
            batch_of_downloads, playlist_batch_of_running, settle_done,
        };
        use crate::ledger::{OrderEntry, JOB_KEPT_SECS};
        use crate::test_navidrome::native_playlist;

        let (acq, _effects) = Acquire::for_alice().await;
        let ctx = test_ctx("alice");
        let (batch, jobs) = batch_of_downloads(&acq, 1).await;
        let linked = "linked";
        playlist_batch_of_running(&acq, linked).await;
        playlist_batch_of_running(&acq, "creating").await;
        sqlx::query("UPDATE batches SET origin = 'import' WHERE user_id = 'alice'")
            .execute(&acq.db)
            .await
            .unwrap();
        let order = vec![OrderEntry {
            job_id: Some(jobs[0].clone()),
            song_ids: vec![],
            settled: false,
        }];
        acq.ledger
            .set_playlist(&batch, ADVENT, order.clone())
            .await
            .unwrap();
        let other = "4sG8kPq0WmZ1xYbN4vTcDe";
        acq.ledger.set_playlist(linked, other, order).await.unwrap();
        assert_eq!(clear_finished_import_jobs(&acq, &ctx).await.unwrap(), 0);
        settle_done(&acq, &jobs[0], HOLY.0).await;
        let bob = test_ctx("bob");
        assert_eq!(clear_finished_import_jobs(&acq, &bob).await.unwrap(), 0);
        assert_eq!(list_import_jobs(&acq, &ctx).await.unwrap().len(), 1);
        assert_eq!(clear_finished_import_jobs(&acq, &ctx).await.unwrap(), 1);
        assert!(list_import_jobs(&acq, &ctx).await.unwrap().is_empty());

        // An import still creating its playlist survives the clear too.
        assert!(store::batch_of(&acq.db, "creating", &ctx.id())
            .await
            .unwrap()
            .is_some());
        let offline = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        fill::round(&acq.db, &acq.ledger, &offline).await;
        assert_eq!(clear_finished_import_jobs(&acq, &ctx).await.unwrap(), 0);
        assert_eq!(store::batches_to_fill(&acq.db).await.unwrap().len(), 2);

        // A prune before each fill must retain the result even once only the link needs it.
        let later = chrono::Utc::now().timestamp() + JOB_KEPT_SECS + 60;
        for (batch_id, playlist) in [(batch.as_str(), ADVENT), (linked, other)] {
            assert_eq!(acq.ledger.prune(later).await.unwrap().jobs, 0);
            let navi = NavidromeStub::start();
            navi.answer("/api/song", &[&native_songs(&[(HOLY.0, false)])]);
            navi.answer(
                "/rest/getPlaylist",
                &[&playlist_body(playlist, "Advent", "alice", false, "", &[])],
            );
            navi.answer(
                &format!("/api/playlist/{playlist}"),
                &[&native_playlist(playlist, "Advent", 0, false, None)],
            );
            navi.answer(
                &format!("/api/playlist/{playlist}/tracks"),
                &["[]", &playlist_rows(&[(1, HOLY.0, HOLY.1, false)])],
            );
            let count = fill::fill_in(&acq.db, &acq.ledger, &navi.client(), &ctx, batch_id)
                .await
                .unwrap();
            assert_eq!(count, 1);
            assert_eq!(
                navi.posted("/rest/updatePlaylist"),
                vec![format!("playlistId={playlist}&songIdToAdd={}", HOLY.0)]
            );
        }
        assert!(store::batches_to_fill(&acq.db).await.unwrap().is_empty());
        assert_eq!(clear_finished_import_jobs(&acq, &ctx).await.unwrap(), 0);
        assert_eq!(acq.ledger.prune(later).await.unwrap().jobs, 1);
        assert!(store::batches_of(&acq.db, &ctx.id(), None, None)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn clearing_playlist_history_leaves_every_track_that_still_needs_someone() {
        use crate::core::jobs::test_support::{
            batch_of_downloads, fail_slot, index_failed_track_job, settle_done, view_of,
        };
        use crate::core::sources::server_restarted_search;

        let (acq, _effects) = Acquire::for_alice().await;
        let ctx = test_ctx("alice");
        let (_, jobs) = batch_of_downloads(&acq, 4).await;
        let missed_scan = index_failed_track_job(&acq).await;
        sqlx::query("UPDATE batches SET origin = 'import' WHERE user_id = 'alice'")
            .execute(&acq.db)
            .await
            .unwrap();
        settle_done(&acq, &jobs[0], HOLY.0).await;
        acq.ledger.record(crate::ledger::JobEvent::Ended {
            job: jobs[1].clone(),
            state: JobState::Cancelled,
            failure: None,
        });
        fail_slot(&acq, &jobs[2], server_restarted_search()).await;

        assert_eq!(clear_finished_import_jobs(&acq, &ctx).await.unwrap(), 2);
        let left = list_import_jobs(&acq, &ctx).await.unwrap();
        // A client says why in its own words, from the kind of the failure.
        let failed = left.iter().find(|job| job.job_id == jobs[2]).unwrap();
        assert_eq!(failed.failure, Some(server_restarted_search()));
        assert_eq!(
            failed.error.as_ref(),
            failed.failure.as_ref().map(|failure| &failure.message)
        );
        let mut left: Vec<String> = left.into_iter().map(|job| job.job_id).collect();
        left.sort();
        let mut unresolved = vec![jobs[2].clone(), jobs[3].clone(), missed_scan];
        unresolved.sort();
        assert_eq!(left, unresolved);

        // One by one, only a failed track goes, and only for its owner.
        let bob = test_ctx("bob");
        assert!(!dismiss_import_job(&acq, &bob, &jobs[2]).await.unwrap());
        assert!(!dismiss_import_job(&acq, &ctx, &jobs[3]).await.unwrap());
        assert!(dismiss_import_job(&acq, &ctx, &jobs[2]).await.unwrap());
        let left = list_import_jobs(&acq, &ctx).await.unwrap();
        assert!(left.len() == 2 && left.iter().all(|job| job.job_id != jobs[2]));
        assert_eq!(view_of(&acq, &jobs[2]).await.job.state, JobState::Failed);
    }

    #[tokio::test]
    async fn cancelled_and_failed_imports_without_usable_results_expire_and_settle_empty() {
        use crate::core::jobs::test_support::{batch_of_downloads, fail_slot, index_failed_track_job};
        use crate::core::sources::server_restarted_search;
        use crate::ledger::{JobEvent, OrderEntry, JOB_KEPT_SECS};

        let (acq, _effects) = Acquire::for_alice().await;
        let ctx = test_ctx("alice");
        let (batch, mut jobs) = batch_of_downloads(&acq, 2).await;
        // A linked job whose scan failed retains an import result for a retry.
        jobs.push(index_failed_track_job(&acq).await);
        sqlx::query("UPDATE batches SET origin = 'import' WHERE user_id = 'alice'")
            .execute(&acq.db)
            .await
            .unwrap();
        let order = jobs
            .iter()
            .map(|job| OrderEntry {
                job_id: Some(job.clone()),
                song_ids: vec![],
                settled: false,
            })
            .collect();
        acq.ledger.set_playlist(&batch, ADVENT, order).await.unwrap();
        acq.ledger.record(JobEvent::Ended {
            job: jobs[0].clone(),
            state: JobState::Cancelled,
            failure: None,
        });
        fail_slot(&acq, &jobs[1], server_restarted_search()).await;
        assert_eq!(clear_finished_import_jobs(&acq, &ctx).await.unwrap(), 1);

        let expiry = chrono::Utc::now().timestamp() + JOB_KEPT_SECS;
        assert_eq!(acq.ledger.prune(expiry - 60).await.unwrap().jobs, 0);
        let navi = NavidromeStub::start();
        let client = navi.client();
        let fill = || fill::fill_in(&acq.db, &acq.ledger, &client, &ctx, &batch);
        assert_eq!(fill().await.unwrap(), 0, "all imports can still be retried");
        assert_eq!(acq.ledger.prune(expiry + 60).await.unwrap().jobs, 3);
        assert_eq!(fill().await.unwrap(), 3);
        let stored = store::playlist_of(&acq.db, &batch, &ctx.id())
            .await
            .unwrap()
            .unwrap();
        assert!(stored.order.iter().all(|e| e.settled && e.song_ids.is_empty()));
        assert!(store::batches_to_fill(&acq.db).await.unwrap().is_empty());
        assert!(navi.posted("/rest/updatePlaylist").is_empty());
        acq.ledger.prune(expiry + 60).await.unwrap();
        assert!(store::batch_of(&acq.db, &batch, &ctx.id())
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn playlist_decisions_require_the_owners_waiting_import_and_take_it_once() {
        use crate::core::jobs::test_support::{kept_track_job_with, no_match_with_files, view_of};
        use shared::download::ImportChoice;
        use PlaylistImportDecision::{Discard, Import};

        let (acq, effects) = Acquire::for_alice().await;
        let alice = test_ctx("alice");
        let bob = test_ctx("bob");
        let job = kept_track_job_with(&acq, &effects, no_match_with_files(2)).await;
        let view = view_of(&acq, &job).await;
        assert!(playlist_import_choices(&acq, &alice, &job).await.is_err());
        assert!(decide_playlist_import(&acq, &alice, &job, Discard)
            .await
            .is_err());
        sqlx::query("UPDATE batches SET origin = 'import' WHERE id = ?")
            .bind(&view.job.batch_id)
            .execute(&acq.db)
            .await
            .unwrap();
        assert!(playlist_import_choices(&acq, &bob, &job).await.is_err());
        assert!(decide_playlist_import(&acq, &bob, &job, Discard)
            .await
            .is_err());
        let listed = list_import_jobs(&acq, &alice).await.unwrap();
        assert_eq!(listed[0].state, "needs_decision");
        assert_eq!(
            listed[0].error.as_deref(),
            Some("No close match (2 candidates)")
        );
        assert!(listed[0].candidates.is_empty());

        let invalid = Import(ImportChoice::MusicBrainz("bad link".into()));
        let failure = decide_playlist_import(&acq, &alice, &job, invalid)
            .await
            .unwrap_err();
        assert_eq!(failure.code, FailureCode::InvalidInput);
        let matches = playlist_import_choices(&acq, &alice, &job).await.unwrap();
        assert_eq!(matches.candidates.len(), 2);

        let file = crate::core::jobs::test_support::undeletable_kept_file(&acq);
        let (a, b) = tokio::join!(
            decide_playlist_import(&acq, &alice, &job, Discard),
            decide_playlist_import(&acq, &alice, &job, Discard),
        );
        assert_ne!(a.is_ok(), b.is_ok());
        assert_eq!(
            a.or(b).unwrap(),
            PlaylistImportOutcome::Dismissed { files_left: 1 }
        );
        assert!(acq.download_base.join(file).exists());
        assert_eq!(
            store::job_state(&acq.db, &job).await,
            Some(JobState::Dismissed)
        );
        assert!(playlist_import_choices(&acq, &alice, &job).await.is_err());
        let retry = Import(ImportChoice::Auto);
        assert!(decide_playlist_import(&acq, &alice, &job, retry)
            .await
            .is_err());
        assert_eq!(effects.importer().calls(), 1);
    }

    #[tokio::test]
    async fn discarding_a_playlist_download_from_transfers_ends_its_import() {
        use crate::core::jobs::test_support::{
            in_progress, kept_track_job_with, no_match_with_files,
        };
        use shared::download::DiscardOutcome;

        let (acq, effects) = Acquire::for_alice().await;
        let alice = test_ctx("alice");
        let job = kept_track_job_with(&acq, &effects, no_match_with_files(2)).await;
        sqlx::query("UPDATE batches SET origin = 'import'")
            .execute(&acq.db)
            .await
            .unwrap();
        let item = in_progress(&job, "Song Number 1").item;
        let kept = || RetryKey::Item(&item);
        let shown = (acq.queue.preview_discard(&alice.id(), kept()).await).unwrap();
        let done = (acq.queue)
            .discard_reviewed(&alice.id(), kept(), &shown.scope)
            .await;
        assert!(matches!(done, Ok(DiscardOutcome::Discarded(r)) if r.deleted == 1));
        acq.ledger.applied().await.unwrap();

        let listed = list_import_jobs(&acq, &alice).await.unwrap();
        assert_eq!(listed[0].state, "dismissed");
        assert!(playlist_import_choices(&acq, &alice, &job).await.is_err());
    }

    #[tokio::test]
    async fn playlist_decision_reports_a_missing_download_before_the_list_is_refreshed() {
        use crate::core::jobs::test_support::{kept_track_job_with, no_match_with_files, view_of};
        use shared::download::ImportChoice;

        let (acq, effects) = Acquire::for_alice().await;
        let alice = test_ctx("alice");
        let job = kept_track_job_with(&acq, &effects, no_match_with_files(0)).await;
        let view = view_of(&acq, &job).await;
        sqlx::query("UPDATE batches SET origin = 'import' WHERE id = ?")
            .bind(&view.job.batch_id)
            .execute(&acq.db)
            .await
            .unwrap();

        let matches = playlist_import_choices(&acq, &alice, &job).await.unwrap();
        assert!(matches.candidates.is_empty());
        let kept = view.slots[0].kept.as_ref().unwrap();
        std::fs::remove_file(&kept.files[0]).unwrap();
        let decision = PlaylistImportDecision::Import(ImportChoice::AsIs);
        let err = decide_playlist_import(&acq, &alice, &job, decision)
            .await
            .unwrap_err();
        assert_eq!(err.code, FailureCode::ImportFilesGone);
        assert_eq!(
            list_import_jobs(&acq, &alice).await.unwrap()[0].state,
            "failed"
        );
        assert_eq!(effects.importer().calls(), 1);
    }

    #[tokio::test]
    async fn playlist_decisions_stay_visible_ahead_of_newer_source_choices() {
        use crate::core::jobs::test_support::{
            choosing_track_job, kept_track_job_with, no_match_with_files,
        };

        let (acq, effects) = Acquire::for_alice().await;
        let job = kept_track_job_with(&acq, &effects, no_match_with_files(1)).await;
        let source = choosing_track_job(&acq).await;
        sqlx::query("UPDATE batches SET origin = 'import'")
            .execute(&acq.db)
            .await
            .unwrap();
        sqlx::query("UPDATE jobs SET updated_at = updated_at + 1000 WHERE id = ?")
            .bind(&source)
            .execute(&acq.db)
            .await
            .unwrap();

        let listed = store::visible_import_jobs(&acq.db, &test_ctx("alice").id(), 0, 1)
            .await
            .unwrap();
        assert_eq!(listed[0].id, job);
    }

    #[tokio::test]
    async fn list_and_resolve_import_jobs_supports_choice_cancel_and_ownership() {
        use crate::core::jobs::test_support::{choosing_track_job, view_of};

        let (acq, _effects) = Acquire::for_alice().await;
        let alice_ctx = test_ctx("alice");
        let bob_ctx = test_ctx("bob");

        // Create a job in NeedsSourceChoice and flip its batch origin to 'import'.
        let job_id = choosing_track_job(&acq).await;
        let view = view_of(&acq, &job_id).await;
        sqlx::query("UPDATE batches SET origin = 'import' WHERE id = ?")
            .bind(&view.job.batch_id)
            .execute(&acq.db)
            .await
            .unwrap();

        let listed = list_import_jobs(&acq, &alice_ctx).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].job_id, job_id);
        assert_eq!(listed[0].state, "needs_source_choice");
        assert!(!listed[0].candidates.is_empty());

        // Another user cannot see or resolve Alice's import job.
        assert!(list_import_jobs(&acq, &bob_ctx).await.unwrap().is_empty());
        let err = resolve_import_job_choice(&acq, &bob_ctx, &job_id, None)
            .await
            .unwrap_err();
        assert_eq!(err.code, FailureCode::UnknownHandle);

        // Alice can skip/cancel the NeedsSourceChoice import job.
        resolve_import_job_choice(&acq, &alice_ctx, &job_id, None)
            .await
            .unwrap();
        let after = view_of(&acq, &job_id).await;
        assert_eq!(after.job.state, JobState::Cancelled);
        assert_eq!(clear_finished_import_jobs(&acq, &alice_ctx).await.unwrap(), 1);
        assert!(list_import_jobs(&acq, &alice_ctx).await.unwrap().is_empty());

        // Clearing the previous revision must not hide a later result of the same job.
        acq.ledger
            .transition(&alice_ctx.id(), &job_id, crate::ledger::Transition::Dismiss)
            .await
            .unwrap();
        let visible = list_import_jobs(&acq, &alice_ctx).await.unwrap();
        assert_eq!(visible[0].state, "dismissed");

        // Second NeedsSourceChoice job: Alice approves candidate 0 to queue download.
        let job_id_2 = choosing_track_job(&acq).await;
        let view_2 = view_of(&acq, &job_id_2).await;
        sqlx::query("UPDATE batches SET origin = 'import' WHERE id = ?")
            .bind(&view_2.job.batch_id)
            .execute(&acq.db)
            .await
            .unwrap();
        let listed_2 = list_import_jobs(&acq, &alice_ctx).await.unwrap();
        let summary_2 = listed_2.iter().find(|j| j.job_id == job_id_2).unwrap();
        let cand_idx = summary_2.candidates[0].candidate_index;
        resolve_import_job_choice(&acq, &alice_ctx, &job_id_2, Some(cand_idx))
            .await
            .unwrap();
        let after_2 = view_of(&acq, &job_id_2).await;
        assert_ne!(after_2.job.state, JobState::NeedsSourceChoice);
    }

    #[tokio::test]
    async fn resolve_share_external_detects_owned_vs_missing_tracks_and_album_collections() {
        use shared::playlist_import::ShareCollectionKind;
        use soulbeet::playlist_import::share_url::{ResolvedExternalShare, ResolvedExternalTrack};

        let navi = NavidromeStub::start();
        let holy = native_song(HOLY.0, "Marrow Choir", HOLY.1, 263.0, None);
        navi.answer_when(
            "/api/song",
            "title=Marrow+Choir+O+Holy+Night",
            200,
            &format!("[{holy}]"),
        );
        navi.answer_when("/api/song", "title=Daft+Punk+Digital+Love", 200, "[]");

        let ctx = test_ctx("alice");

        // 1. Owned single track returns already_owned_song_id.
        let owned = resolve_share_external(
            &NavidromeFor(Ok(navi.client())),
            &ctx,
            ResolvedExternalShare::Track(ResolvedExternalTrack {
                platform: PlaylistPlatform::Spotify,
                source_url: "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT".into(),
                artist: "Marrow Choir".into(),
                title: "O Holy Night".into(),
                album: None,
                duration_s: Some(263),
                cover_url: Some("https://i.scdn.co/image/abc".into()),
                recording_mbid: None,
            }),
        )
        .await
        .unwrap();
        match owned {
            ResolvedShareUrl::Track {
                already_owned_song_id,
                cover_url,
                ..
            } => {
                assert_eq!(already_owned_song_id.as_deref(), Some(HOLY.0));
                assert_eq!(cover_url.as_deref(), Some("https://i.scdn.co/image/abc"));
            }
            other => panic!("expected Track, got {other:?}"),
        }

        // 2. Unowned single track returns None (ready for Acquire & Play).
        let missing = resolve_share_external(
            &NavidromeFor(Ok(navi.client())),
            &ctx,
            ResolvedExternalShare::Track(ResolvedExternalTrack {
                platform: PlaylistPlatform::Spotify,
                source_url: "https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym".into(),
                artist: "Daft Punk".into(),
                title: "Digital Love".into(),
                album: Some("Discovery".into()),
                duration_s: Some(298),
                cover_url: None,
                recording_mbid: None,
            }),
        )
        .await
        .unwrap();
        assert!(matches!(
            missing,
            ResolvedShareUrl::Track {
                already_owned_song_id: None,
                ..
            }
        ));

        // 3. Album collection returns ShareCollectionKind::Album with library-checked preview.
        let album = resolve_share_external(
            &NavidromeFor(Ok(navi.client())),
            &ctx,
            ResolvedExternalShare::Collection {
                collection_kind: ShareCollectionKind::Album,
                playlist: ExternalPlaylist {
                    platform: PlaylistPlatform::Deezer,
                    source_url: "https://www.deezer.com/album/302127".into(),
                    title: "Winter Album".into(),
                    description: Some("Marrow Choir".into()),
                    tracks: vec![ExternalTrack {
                        artist: "Marrow Choir".into(),
                        title: "O Holy Night".into(),
                        album: Some("Winter Album".into()),
                        duration_s: Some(263),
                        recording_mbid: None,
                    }],
                    truncated_note: None,
                },
            },
        )
        .await
        .unwrap();
        match album {
            ResolvedShareUrl::Collection {
                collection_kind,
                preview,
            } => {
                assert_eq!(collection_kind, ShareCollectionKind::Album);
                assert!(preview.library_checked);
                assert_eq!(preview.tracks[0].match_status, ImportMatchStatus::InLibrary);
            }
            other => panic!("expected Collection, got {other:?}"),
        }
    }
}
