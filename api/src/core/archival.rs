//! Background lossless upgrades for eligible downloads and explicit requests.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use shared::download::{
    is_lossless_format, is_lossy_format, ArchivalUpgradeJob, ArchivalUpgradeOutcome,
    ArchivalUpgradeStatus, DownloadQuery, DownloadableGroup, DownloadableItem, EnqueueStatus,
    IndexState, SearchPriority, TriggerArchivalUpgradeRequest,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::metadata::Track;
use shared::navidrome::DiscoveryTrack;
use shared::recommendation::normalize_for_matching;
use soulbeet::{
    audio_duration_secs, ImportMode, ImportOutcome, ImportedItem, RegisterDuplicates,
    RegisterOutcome, TagEdits, VerifyPolicy,
};
use sqlx::SqlitePool;
use tracing::{debug, info, warn};

use crate::auth::{Role, UserCtx, UserId};
use crate::core::acquire::{
    enqueue_and_watch_with_durations, numbered, prepare_target, Acquisition, NewBatch,
    AUTO_SELECT_SCORE_THRESHOLD,
};
use crate::core::database_failure;
use crate::core::delete_guard::{paths, PreviewedFile};
use crate::core::folders;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::sources;
use crate::core::tracks::migrate_legacy::{
    replace_playlist_tracks_in_place, restore_song_rating_and_star, try_snapshot_song_annotations,
    NavidromeAnnotationSnapshot,
};
use crate::core::tracks::{
    atomic_move_file, find_sidecars, transfer_sidecars, trigger_and_wait_scan, SCAN_WAIT_MAX,
};
use crate::folder_policy::{below_stored, canonical_folder_path};
use crate::import_queue::{ImportQueue, IMPORT_QUEUE};
use crate::ledger::{
    job_state, store, ArchivalTarget, DuplicateRule, JobKind, JobState, Ledger, NewJob, NewSearch,
    ReplacementOutcome, SlotResult,
};
use crate::models::app_config::AppConfig;
use crate::models::archival_upgrade::{
    ArchivalUpgradeRow, FastAcquisitionRow, NewArchivalUpgrade, NewFastAcquisition,
};
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::user::User;
use crate::models::user_settings::{ArchivalUpgradeMode, UserSettings};
use crate::server_fns::download::enqueue::not_enqueued_failure;
use crate::server_fns::download::failover::MAX_SOURCES_PER_TRACK;
use crate::services::{
    default_download_switch, BackendLookupError, Backends, DEFAULT_DOWNLOAD_BACKEND,
};

/// Maximum background search/enqueue attempts for one archival upgrade job.
pub const MAX_UPGRADE_ATTEMPTS: i64 = 3;

/// Maximum concurrent in-flight archival FLAC downloads so bulk album/playlist auto-upgrades
/// do not flood Soulseek peers at once.
pub const MAX_CONCURRENT_ARCHIVAL_DOWNLOADS: i64 = 3;

/// Maximum attempts for album registration and indexing, and separately for playlist updates.
pub const MAX_FINALIZE_RETRIES: u32 = 5;

/// Background polling interval for low-priority archival FLAC upgrades.
pub const ARCHIVAL_WORKER_INTERVAL: Duration = Duration::from_secs(120);

/// Album metadata captured from an existing lossy track when it belongs to a multi-track
/// album, so replacing it with FLAC preserves album membership, release tags, and `$track $title`
/// filename conventions instead of demoting it into a detached singleton.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ArchivalAlbumMembership {
    pub album_id: String,
    pub album: String,
    pub album_artist: String,
    pub track_number: Option<u32>,
    pub year: Option<u32>,
    pub existing_path: Option<PathBuf>,
}

/// Pre-upgrade snapshot persisted across download/import so Navidrome annotations and
/// album membership survive replacement even across server restarts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ArchivalTrackContext {
    pub annotations: Option<NavidromeAnnotationSnapshot>,
    pub album_membership: Option<ArchivalAlbumMembership>,
    /// Final canonical path after `preserve_album_membership` relocated the upgraded file,
    /// persisted across reconciliation retries while waiting for Navidrome to index the new path.
    #[serde(default)]
    pub relocated_path: Option<PathBuf>,
    /// True once `preserve_album_membership` has cleanly re-registered the album directory in beets.
    #[serde(default)]
    pub album_registered: bool,
    /// Number of deferred post-import finalization attempts (bounded by `MAX_FINALIZE_RETRIES`).
    #[serde(default)]
    pub finalize_attempts: u32,
    /// Once the audio is verified, retries only touch the remaining playlists.
    #[serde(default)]
    pending_playlists: Option<PendingPlaylists>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PendingPlaylists {
    source_id: String,
    target_id: String,
    target_path: PathBuf,
    playlist_ids: Vec<String>,
}

fn context_config_key(upgrade_id: &str) -> String {
    format!("archival_context:{upgrade_id}")
}

async fn save_track_context_in(
    db: &SqlitePool,
    upgrade_id: &str,
    ctx: &ArchivalTrackContext,
) {
    if ctx.annotations.is_none()
        && ctx.album_membership.is_none()
        && ctx.relocated_path.is_none()
        && ctx.pending_playlists.is_none()
        && ctx.finalize_attempts == 0
    {
        return;
    }
    if let Err(e) = persist_track_context_in(db, upgrade_id, ctx).await {
        warn!("Could not persist archival track context for {upgrade_id}: {e}");
    }
}

async fn persist_track_context_in(
    db: &SqlitePool,
    upgrade_id: &str,
    ctx: &ArchivalTrackContext,
) -> Result<(), String> {
    let json = serde_json::to_string(ctx).map_err(|e| e.to_string())?;
    AppConfig::set_in(db, &context_config_key(upgrade_id), &json).await
}

async fn load_track_context_in(
    db: &SqlitePool,
    upgrade_id: &str,
) -> Result<ArchivalTrackContext, String> {
    let raw = AppConfig::get_in(db, &context_config_key(upgrade_id)).await?;
    match raw {
        Some(raw) => serde_json::from_str(&raw).map_err(|e| e.to_string()),
        None => Ok(ArchivalTrackContext::default()),
    }
}

async fn clear_track_context_in(db: &SqlitePool, upgrade_id: &str) {
    let _ = AppConfig::delete_in(db, &context_config_key(upgrade_id)).await;
}

/// Clear persisted context only after the terminal status has been saved.
async fn mark_upgrade_status_in(
    db: &SqlitePool,
    upgrade_id: &str,
    status: ArchivalUpgradeStatus,
    job_id: Option<&str>,
    attempts_delta: i64,
    last_error: Option<&str>,
) -> Result<(), String> {
    ArchivalUpgradeRow::mark_status_in(db, upgrade_id, status, job_id, attempts_delta, last_error)
        .await?;
    if matches!(
        status,
        ArchivalUpgradeStatus::Completed | ArchivalUpgradeStatus::Failed
    ) {
        clear_track_context_in(db, upgrade_id).await;
    }
    if let Ok(Some(uid)) =
        sqlx::query_scalar::<_, String>("SELECT user_id FROM archival_upgrade_jobs WHERE id = ?")
            .bind(upgrade_id)
            .fetch_optional(db)
            .await
    {
        let domains: &[shared::events::StateDomain] = match status {
            ArchivalUpgradeStatus::Completed => &[
                shared::events::StateDomain::Discovery,
                shared::events::StateDomain::Library,
                shared::events::StateDomain::Mixes,
            ],
            _ => &[shared::events::StateDomain::Discovery],
        };
        crate::events::notify_user(
            &crate::auth::UserId::new(&uid),
            domains,
            None,
            Some(upgrade_id.to_string()),
        );
    }
    Ok(())
}

fn count_dir_audio_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            let p = e.path();
            p.is_file() && soulbeet::audio::is_audio_path(&p)
        })
        .count()
}

enum TrackContextLookup {
    Found(Box<ArchivalTrackContext>, PreviewedFile),
    ImportedAsIs,
    /// Navidrome was reachable and confirmed the original track no longer exists in the library.
    DeletedInLibrary,
    /// Navidrome was unreachable or errored, so existence could not be confirmed.
    Unavailable,
}

async fn untagged_acquisition_in(
    db: &SqlitePool,
    user_id: &str,
    acquisition_id: Option<&str>,
    song_id: Option<&str>,
) -> Result<bool, String> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM fast_acquisitions \
         WHERE user_id = ? AND imported_as_is != 0 AND (id = ? OR navidrome_song_id = ?))",
    )
    .bind(user_id)
    .bind(acquisition_id)
    .bind(song_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())
}

/// A queued download can outlive the original file. Check both download retries
/// and personal folder registrations, which have no acquisition row of their own.
pub(crate) async fn imported_as_is_in(
    db: &SqlitePool,
    user_id: &str,
    original: &PreviewedFile,
) -> Result<bool, String> {
    if untagged_acquisition_in(db, user_id, None, Some(&original.song_id)).await? {
        return Ok(true);
    }

    // A unit is a single file, an album, or an album containing disc folders.
    let path = &original.path;
    let parent = path.parent();
    let album = parent
        .filter(|dir| {
            dir.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(soulbeet::matching::path::is_disc_folder)
        })
        .and_then(Path::parent);
    let manifests: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT i.audio_files_json FROM library_import_batches b \
         JOIN library_import_items i ON i.batch_id = b.id \
         WHERE b.user_id = ? AND b.mode = 'register_as_is' \
           AND i.source_path IN (?, ?, ?) \
           AND (i.status IN ('importing', 'imported') OR \
                (i.status = 'pending' AND b.status IN ('queued', 'running', 'paused')))",
    )
    .bind(user_id)
    .bind(path.to_str())
    .bind(parent.and_then(Path::to_str))
    .bind(album.and_then(Path::to_str))
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    for manifest in manifests {
        let Some(json) = manifest else {
            // Legacy registrations stored only the unit path.
            return Ok(true);
        };
        let files: Vec<crate::models::library_import::ManifestFile> =
            serde_json::from_str(&json).map_err(|e| e.to_string())?;
        if files
            .iter()
            .any(|file| file.path == original.path && file.identity == original.file)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Captures Navidrome annotations (rating, star, static playlists) and album membership
/// for the existing lossy copy before the archival FLAC download/replacement starts.
async fn capture_track_context(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    folder_root: &Path,
    upgrade: &ArchivalUpgradeRow,
) -> TrackContextLookup {
    let uid = ctx.id();
    let Ok(navi) = navidrome.navidrome_of(&uid).await else {
        return TrackContextLookup::Unavailable;
    };

    let song_id = upgrade
        .navidrome_song_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(recording) = upgrade
        .recording_mbid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return TrackContextLookup::Unavailable;
    };
    let album = upgrade
        .album
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let song = if let Some(song_id) = song_id {
        // A missing song cannot be substituted with another release of the recording.
        match navi.get_native_song(song_id).await {
            Ok(Some(song)) if song.id == song_id => song,
            Ok(None) => {
                if navi
                    .get_scan_status()
                    .await
                    .is_ok_and(|status| status.scanning)
                {
                    return TrackContextLookup::Unavailable;
                }
                return TrackContextLookup::DeletedInLibrary;
            }
            _ => return TrackContextLookup::Unavailable,
        }
    } else {
        // Older acquisitions without a song ID need a unique match. Do not select
        // the first result of a recording lookup, even if its title also matches.
        let probe = ImportedItem {
            path: PathBuf::new(),
            recording_mbid: upgrade.recording_mbid.clone(),
            artist: upgrade.artist.clone(),
            title: upgrade.title.clone(),
            album: upgrade.album.clone().unwrap_or_default(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let Ok(Some(candidates)) = crate::core::index::candidates(&navi, &probe).await else {
            return TrackContextLookup::Unavailable;
        };
        let mut matches = candidates.into_iter().filter(|song| {
            song.mbz_recording_id
                .as_deref()
                .is_some_and(|id| id.trim().eq_ignore_ascii_case(recording))
                && normalize_for_matching(&song.artist) == normalize_for_matching(&upgrade.artist)
                && normalize_for_matching(&song.title) == normalize_for_matching(&upgrade.title)
                && album.is_none_or(|a| {
                    normalize_for_matching(a) == normalize_for_matching(&song.album)
                })
        });
        let (Some(song), None) = (matches.next(), matches.next()) else {
            return TrackContextLookup::Unavailable;
        };
        song
    };
    if song.id.is_empty()
        || !is_lossy_format(&song.suffix)
        || song
            .mbz_recording_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty() && !id.trim().eq_ignore_ascii_case(recording))
        || album.is_some_and(|a| {
            !song.album.trim().is_empty()
                && normalize_for_matching(a) != normalize_for_matching(&song.album)
        })
    {
        return TrackContextLookup::Unavailable;
    }
    let Ok((path, file)) = paths::local_file_learning(
        db,
        &song,
        crate::config::CONFIG.navidrome_music_path(),
        &uid,
    )
    .await
    else {
        return TrackContextLookup::Unavailable;
    };
    if !path.starts_with(folder_root) {
        return TrackContextLookup::Unavailable;
    }
    let original = PreviewedFile {
        song_id: song.id.clone(),
        path,
        file,
    };
    if upgrade.trigger_reason != "manual" {
        match imported_as_is_in(db, uid.as_str(), &original).await {
            Ok(true) => return TrackContextLookup::ImportedAsIs,
            Err(_) => return TrackContextLookup::Unavailable,
            Ok(false) => {}
        }
    }

    let annotations = match try_snapshot_song_annotations(&navi, &song, &ctx.username).await {
        Ok(capture) => {
            if !capture.synced_playlist_names.is_empty() {
                warn!(
                    "Archival upgrade for '{} - {}': song belongs to file-synced (.m3u) playlist(s) ({}) which cannot be updated via Navidrome's HTTP API",
                    upgrade.artist,
                    upgrade.title,
                    capture.synced_playlist_names.join(", ")
                );
            }
            capture.snapshot
        }
        Err(e) => {
            warn!(
                "Could not read playlists for song '{}' during archival upgrade snapshot ({}): {e}",
                song.id, upgrade.title
            );
            if song.rating > 0 || song.starred {
                Some(NavidromeAnnotationSnapshot {
                    source_song_id: song.id.clone(),
                    rating: song.rating,
                    starred: song.starred,
                    static_playlist_ids: Vec::new(),
                })
            } else {
                None
            }
        }
    };

    let album_from_navi = if !song.album_id.is_empty() {
        navi.get_album(&song.album_id)
            .await
            .ok()
            .flatten()
            .is_some_and(|a| a.song.len() > 1)
    } else {
        false
    };
    let album_from_disk = original
        .path
        .parent()
        .is_some_and(|dir| dir != folder_root && count_dir_audio_files(dir) > 1);

    let album_membership = if album_from_navi || album_from_disk {
        Some(ArchivalAlbumMembership {
            album_id: song.album_id.clone(),
            album: song.album.clone(),
            album_artist: if song.album_artist.trim().is_empty() {
                song.artist.clone()
            } else {
                song.album_artist.clone()
            },
            track_number: (song.track_number > 0).then_some(song.track_number),
            year: (song.year > 0).then_some(song.year),
            existing_path: Some(original.path.clone()),
        })
    } else {
        None
    };

    TrackContextLookup::Found(
        Box::new(ArchivalTrackContext {
            annotations,
            album_membership,
            ..Default::default()
        }),
        original,
    )
}

/// Returns a clear explanation when a completed ledger job's replacement was blocked or
/// only partially removed by `delete_guard`, or when beets skipped the file as already
/// present instead of importing the FLAC.
fn blocked_replacement_reason(tracks: &[store::JobTrack]) -> Option<String> {
    let mut saw_imported = false;
    let mut saw_already_in_library = false;

    for track in tracks {
        match &track.result {
            Some(SlotResult::Imported { replaced, .. }) => {
                saw_imported = true;
                if replaced.is_empty() {
                    return Some(
                        "The original song was not replaced. Both copies were kept.".to_string(),
                    );
                }
                for rep in replaced {
                    match &rep.outcome {
                        ReplacementOutcome::Replaced => {}
                        ReplacementOutcome::Kept { failure } => {
                            return Some(format!(
                                "Imported FLAC copy, but existing lossy file was kept by delete guard: {}",
                                failure.message
                            ));
                        }
                        ReplacementOutcome::PartlyRemoved { failure, .. } => {
                            return Some(format!(
                                "Imported FLAC copy, but replacement only partially removed earlier files: {}",
                                failure.message
                            ));
                        }
                    }
                }
            }
            Some(SlotResult::AlreadyInLibrary { .. }) => {
                saw_already_in_library = true;
            }
            None => {}
        }
    }

    if !saw_imported && saw_already_in_library {
        return Some(
            "Beets skipped the FLAC download because the track is already in the library"
                .to_string(),
        );
    }

    (!saw_imported).then(|| "The replacement could not be confirmed.".to_string())
}

/// What a finished job imported, and where the copy it replaced was, both as beets names them.
fn import_of(tracks: &[store::JobTrack]) -> (Option<ImportedItem>, Option<PathBuf>) {
    let import = tracks.iter().find_map(|t| match &t.result {
        Some(SlotResult::Imported {
            applied, replaced, ..
        }) => {
            let old = replaced.iter().flat_map(|r| &r.existing).next();
            Some((applied.first()?.clone(), old.map(|item| item.path.clone())))
        }
        _ => None,
    });
    import.map_or((None, None), |(item, old)| (Some(item), old))
}

/// Detects failures that occurred AFTER the FLAC audio was already downloaded and imported
/// into the library (at `Stage::Index`), so the worker never re-downloads the audio 3 times.
fn post_import_index_failure(
    tracks: &[store::JobTrack],
    job_failure: Option<&Failure>,
) -> Option<Failure> {
    for track in tracks {
        if let Some(row) = &track.row {
            if let Some(IndexState::Failed(f)) = &row.index {
                return Some(f.clone());
            }
            if let Some(f) = &row.failure {
                if f.stage == Stage::Index {
                    return Some(f.clone());
                }
            }
        }
    }
    if let Some(f) = job_failure {
        if f.stage == Stage::Index {
            return Some(f.clone());
        }
    }
    if tracks
        .iter()
        .any(|t| matches!(t.result, Some(SlotResult::Imported { .. })))
    {
        return Some(Failure::new(
            FailureCode::ScanFailed,
            Stage::Index,
            RetryAdvice::SameSourceLater,
            "Navidrome indexing did not complete after import",
        ));
    }
    None
}

/// Error returned when `preserve_album_membership` could not re-register the album folder in beets.
#[derive(Debug)]
struct AlbumPreserveError {
    /// Set if the upgraded file was already relocated before batch registration failed.
    moved_path: Option<PathBuf>,
    failure: Failure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinalizeOutcome {
    Completed,
    Deferred,
    Failed,
}

/// Restores album tags, `$track $title` path inside the original album directory, and
/// beets album grouping when an archival upgrade replaced a track inside a multi-track album.
/// Returns the final audio path if the file was moved (so Navidrome can be re-scanned).
///
/// Surfaces any `register_in_place_batch` failure instead of discarding it, and attempts
/// per-file fallback registration so album tracks are never left forgotten in beets DB.
async fn preserve_album_membership(
    queue: &ImportQueue,
    folder_root: &Path,
    imported_item: &ImportedItem,
    album_ctx: &ArchivalAlbumMembership,
) -> Result<Option<PathBuf>, AlbumPreserveError> {
    let imported_path = if imported_item.path.is_absolute() {
        imported_item.path.clone()
    } else {
        folder_root.join(&imported_item.path)
    };
    let imported_path = std::fs::canonicalize(&imported_path).unwrap_or(imported_path);

    let edits = TagEdits {
        album: (!album_ctx.album.trim().is_empty()).then(|| album_ctx.album.clone()),
        album_artist: (!album_ctx.album_artist.trim().is_empty())
            .then(|| album_ctx.album_artist.clone()),
        track: album_ctx.track_number,
        year: album_ctx.year,
        ..Default::default()
    };
    if !edits.is_empty() {
        if let Err(f) = queue.modify_tags(folder_root, &imported_path, edits).await {
            warn!(
                "Archival upgrade could not restore album tags on {}: {}",
                imported_path.display(),
                f.message
            );
        }
    }

    let Some(album_dir) = album_ctx
        .existing_path
        .as_deref()
        .and_then(Path::parent)
        .filter(|dir| *dir != folder_root && dir.starts_with(folder_root))
        .map(Path::to_path_buf)
        .or_else(|| {
            imported_path
                .parent()
                .filter(|dir| *dir != folder_root && dir.starts_with(folder_root))
                .map(Path::to_path_buf)
        })
    else {
        return Ok(None);
    };

    let mut final_path = imported_path.clone();
    let mut moved = false;

    if let Some(orig_stem) = album_ctx
        .existing_path
        .as_deref()
        .and_then(Path::file_stem)
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
    {
        if let Some(ext) = imported_path.extension().and_then(|e| e.to_str()) {
            let desired = album_dir.join(format!("{orig_stem}.{ext}"));
            if desired != imported_path && imported_path.is_file() && !desired.exists() {
                let src_move = imported_path.clone();
                let dst_move = desired.clone();
                let stem_owned = orig_stem.to_string();
                let move_res = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                    let sidecars = find_sidecars(&src_move);
                    atomic_move_file(&src_move, &dst_move)?;
                    if let (Some(src_dir), Some(dst_dir)) = (src_move.parent(), dst_move.parent()) {
                        let _ = transfer_sidecars(&sidecars, src_dir, dst_dir, Some(&stem_owned));
                    }
                    Ok(())
                })
                .await
                .map_err(|e| std::io::Error::other(e.to_string()))
                .and_then(|r| r);

                match move_res {
                    Ok(()) => {
                        let _ = queue.forget(folder_root, &imported_path).await;
                        final_path = std::fs::canonicalize(&desired).unwrap_or(desired);
                        moved = true;
                    }
                    Err(e) => {
                        warn!(
                            "Archival upgrade could not restore album track filename {} -> {}: {e}",
                            imported_path.display(),
                            desired.display()
                        );
                    }
                }
            }
        }
    }

    // Re-register the album folder in `ImportMode::Album` so the upgraded FLAC stays
    // attached to the beets album record instead of a detached `album_id = NULL` singleton.
    let album_dir_scan = album_dir.clone();
    let album_audio_files: Vec<PathBuf> = tokio::task::spawn_blocking(move || {
        let Ok(entries) = std::fs::read_dir(&album_dir_scan) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && soulbeet::audio::is_audio_path(p))
            .collect();
        files.sort();
        files
    })
    .await
    .unwrap_or_default();

    if !album_audio_files.is_empty() {
        for audio_file in &album_audio_files {
            let _ = queue.forget(folder_root, audio_file).await;
        }
        let batch_res = queue
            .register_in_place_batch(
                folder_root,
                vec![album_dir.clone()],
                ImportMode::Album,
                RegisterDuplicates::KeepNoRemove,
            )
            .await;
        match batch_res.outcome {
            ImportOutcome::Imported { .. } => {}
            other => {
                warn!(
                    "Archival upgrade could not re-register album '{}' in beets ({other}); attempting per-file recovery",
                    album_dir.display()
                );
                let mut recovery_failures = 0usize;
                for audio_file in &album_audio_files {
                    if let RegisterOutcome::Failed(e) =
                        queue.register_in_place(folder_root, audio_file).await
                    {
                        recovery_failures += 1;
                        warn!(
                            "Archival upgrade fallback register_in_place failed for {}: {e}",
                            audio_file.display()
                        );
                    }
                }
                let msg = if recovery_failures == 0 {
                    format!(
                        "Could not re-register album '{}' in beets ({other}); restored individual tracks as fallback",
                        album_dir.display()
                    )
                } else {
                    format!(
                        "Could not re-register album '{}' in beets ({other}); fallback recovery also failed for {recovery_failures} track(s)",
                        album_dir.display()
                    )
                };
                return Err(AlbumPreserveError {
                    moved_path: moved.then_some(final_path),
                    failure: Failure::new(
                        FailureCode::ImportBeetsFailed,
                        Stage::Import,
                        RetryAdvice::SameSourceLater,
                        msg,
                    ),
                });
            }
        }
    }

    Ok(moved.then_some(final_path))
}

/// A size and relative path can match across Navidrome libraries. Only a
/// unique song naming the actual final file and recording can inherit the old song's data.
async fn verified_upgrade_song(
    db: &SqlitePool,
    row: &ArchivalUpgradeRow,
    navi: &soulbeet::navidrome::NavidromeClient,
    path: &Path,
) -> Option<(String, String)> {
    let recording = row.recording_mbid.as_deref()?.trim();
    if recording.is_empty() {
        return None;
    }
    let folder = Folder::get_by_id_in(db, &row.folder_id).await.ok()??;
    let root = canonical_folder_path(Path::new(&folder.path)).ok()?;
    let expected = root.join(path);
    let probe = ImportedItem {
        path: expected.strip_prefix(&root).ok()?.to_path_buf(),
        recording_mbid: row.recording_mbid.clone(),
        artist: row.artist.clone(),
        title: row.title.clone(),
        album: row.album.clone().unwrap_or_default(),
        beets_id: None,
        release_mbid: None,
        match_per_mille: None,
    };
    let found = crate::core::index::library_songs(navi, &root, &probe)
        .await
        .ok()?;
    let mut verified = None;
    for song in found {
        if !is_lossless_format(&song.suffix)
            || !paths::local_file_in(db, &song, crate::config::CONFIG.navidrome_music_path())
                .await
                .is_ok_and(|(path, _)| path == expected)
        {
            continue;
        }
        // library_songs also searches by artist and title when the recording
        // lookup has no matches. A different recording can now occupy this path.
        if verified.is_some()
            || song.id.trim().is_empty()
            || !song
                .mbz_recording_id
                .as_deref()?
                .trim()
                .eq_ignore_ascii_case(recording)
        {
            return None;
        }
        verified = Some((song.id, song.suffix));
    }
    verified
}

#[allow(clippy::too_many_arguments)]
async fn finalize_completed_upgrade(
    db: &SqlitePool,
    row: &ArchivalUpgradeRow,
    mut track_ctx: ArchivalTrackContext,
    navidrome: Option<&dyn NavidromeOf>,
    queue: Option<&ImportQueue>,
    imported_item: Option<ImportedItem>,
    replaced_path: Option<PathBuf>,
    mut new_song_id: Option<String>,
    mut listed_codec: Option<String>,
) -> Result<FinalizeOutcome, Failure> {
    let uid = UserId::new(&row.user_id);

    if let (Some(album_ctx), Some(queue), Some(item)) =
        (&track_ctx.album_membership, queue, imported_item.as_ref())
    {
        if !track_ctx.album_registered {
            if let Ok(Some(folder)) = Folder::get_by_id_in(db, &row.folder_id).await {
                let folder_root = canonical_folder_path(Path::new(&folder.path))
                    .unwrap_or_else(|_| PathBuf::from(&folder.path));
                let effective_item = match &track_ctx.relocated_path {
                    Some(moved_path) => ImportedItem {
                        path: moved_path.clone(),
                        ..item.clone()
                    },
                    None => item.clone(),
                };
                match preserve_album_membership(queue, &folder_root, &effective_item, album_ctx)
                    .await
                {
                    Ok(moved_now) => {
                        if let Some(moved_path) = moved_now {
                            track_ctx.relocated_path = Some(moved_path);
                        }
                        track_ctx.album_registered = true;
                        save_track_context_in(db, &row.id, &track_ctx).await;
                    }
                    Err(err) => {
                        if let Some(moved_path) = err.moved_path {
                            track_ctx.relocated_path = Some(moved_path);
                        }
                        track_ctx.finalize_attempts = track_ctx.finalize_attempts.saturating_add(1);
                        if track_ctx.finalize_attempts < MAX_FINALIZE_RETRIES {
                            save_track_context_in(db, &row.id, &track_ctx).await;
                            let _ = mark_upgrade_status_in(
                                db,
                                &row.id,
                                ArchivalUpgradeStatus::Downloading,
                                row.job_id.as_deref(),
                                0,
                                Some(&err.failure.message),
                            )
                            .await;
                            warn!(
                                "Archival FLAC upgrade {} deferred album re-registration (attempt {}/{}): {}",
                                row.id,
                                track_ctx.finalize_attempts,
                                MAX_FINALIZE_RETRIES,
                                err.failure.message
                            );
                            return Ok(FinalizeOutcome::Deferred);
                        }
                        mark_upgrade_status_in(
                            db,
                            &row.id,
                            ArchivalUpgradeStatus::Failed,
                            None,
                            0,
                            Some(&err.failure.message),
                        )
                        .await
                        .map_err(|e| database_failure(Stage::Import, e))?;
                        warn!(
                            "Archival FLAC upgrade {} failed album re-registration after {} attempts: {}",
                            row.id, MAX_FINALIZE_RETRIES, err.failure.message
                        );
                        return Ok(FinalizeOutcome::Failed);
                    }
                }
            }
        }
    }

    let mut verified_target = None;
    if let Some(navi_of) = navidrome {
        let path = track_ctx
            .relocated_path
            .as_deref()
            .or_else(|| imported_item.as_ref().map(|item| item.path.as_path()));
        let verified = if let (Ok(navi), Some(path)) = (navi_of.navidrome_of(&uid).await, path) {
            if track_ctx.relocated_path.is_some() {
                let _ =
                    trigger_and_wait_scan(db, navi_of, &uid, &navi, Stage::Index, SCAN_WAIT_MAX)
                        .await;
            }
            verified_upgrade_song(db, row, &navi, path)
                .await
                .map(|(id, codec)| (id, codec, navi, path.to_path_buf()))
        } else {
            None
        };
        if let Some((id, codec, navi, path)) = verified {
            verified_target = Some((navi, path));
            new_song_id = Some(id);
            listed_codec = Some(codec);
        } else {
            track_ctx.finalize_attempts = track_ctx.finalize_attempts.saturating_add(1);
            let retry = track_ctx.finalize_attempts < MAX_FINALIZE_RETRIES;
            if retry {
                save_track_context_in(db, &row.id, &track_ctx).await;
            }
            let reason = if retry {
                "Waiting for the upgraded song to appear in your library."
            } else {
                "Could not confirm the upgraded song in your library. Your ratings and playlists were left unchanged."
            };
            mark_upgrade_status_in(
                db,
                &row.id,
                if retry {
                    ArchivalUpgradeStatus::Downloading
                } else {
                    ArchivalUpgradeStatus::Failed
                },
                row.job_id.as_deref(),
                0,
                Some(reason),
            )
            .await
            .map_err(|e| database_failure(Stage::Index, e))?;
            return Ok(if retry {
                FinalizeOutcome::Deferred
            } else {
                FinalizeOutcome::Failed
            });
        }
    }

    let upgraded_codec = listed_codec
        .as_deref()
        .filter(|c| is_lossless_format(c))
        .unwrap_or("flac");
    let updated =
        FastAcquisitionRow::mark_upgraded_in(db, row, upgraded_codec, new_song_id.as_deref())
            .await
            .map_err(|e| database_failure(Stage::Index, e))?;
    if !updated {
        mark_upgrade_status_in(
            db,
            &row.id,
            ArchivalUpgradeStatus::Failed,
            None,
            0,
            Some("The original song changed while the upgrade was running."),
        )
        .await
        .map_err(|e| database_failure(Stage::Index, e))?;
        return Ok(FinalizeOutcome::Failed);
    }

    if let Some(old_sid) = row.navidrome_song_id.as_deref() {
        crate::navidrome_proxy::invalidate_transcode_song(old_sid);
    }
    if let Some(new_sid) = new_song_id.as_deref() {
        crate::navidrome_proxy::invalidate_transcode_song(new_sid);
    }
    if let (Some(old_sid), Some((_, path)), Some(navi_of)) =
        (row.navidrome_song_id.as_deref(), &verified_target, navidrome)
    {
        // A song alone in its album has no membership.
        let old_path = (track_ctx.album_membership.as_ref())
            .and_then(|album| album.existing_path.as_deref())
            .or(replaced_path.as_deref());
        follow_kept_pick(db, row, navi_of, old_sid, old_path, path).await;
    }

    if let (Some(snapshot), Some(target_id), Some((navi, target_path))) =
        (track_ctx.annotations, new_song_id, verified_target)
    {
        if let Err(errs) = restore_song_rating_and_star(&navi, &snapshot, &target_id).await {
            warn!(
                "Could not restore rating or star for '{target_id}': {}",
                errs.join("; ")
            );
        }
        if snapshot.source_song_id != target_id && !snapshot.static_playlist_ids.is_empty() {
            let pending = PendingPlaylists {
                source_id: snapshot.source_song_id,
                target_id,
                target_path,
                playlist_ids: snapshot.static_playlist_ids,
            };
            // From here on a restart must never replay the import or the listener's ratings.
            save_pending_playlists(db, row, &pending, 0).await?;
            return finish_upgrade_playlists(db, row, Some(&navi), pending, 0).await;
        }
    }

    complete_upgrade(db, row).await
}

/// A pick the listener kept as `song_id`, or at `old_path`, stays known at `path` and in the
/// playlist of its season. Both paths are in the folder of `row`: relative to it, or absolute.
async fn follow_kept_pick(
    db: &SqlitePool,
    row: &ArchivalUpgradeRow,
    navidrome: &dyn NavidromeOf,
    song_id: &str,
    old_path: Option<&Path>,
    path: &Path,
) {
    let moved = async {
        let Some(folder) = Folder::get_by_id_in(db, &row.folder_id).await? else {
            return Ok(());
        };
        let stored = Path::new(&folder.path);
        let root = canonical_folder_path(stored).unwrap_or_else(|_| stored.to_path_buf());
        let old_path = old_path.map(|path| below_stored(stored, &root, path));
        let path = below_stored(stored, &root, path);
        let season =
            DiscoveryTrackRow::move_kept_in(db, &row.user_id, song_id, old_path.as_deref(), &path)
                .await?;
        if season.is_some() {
            crate::server_fns::discovery::reconcile_in(
                db,
                navidrome,
                crate::config::CONFIG.navidrome_music_path(),
                &UserId::new(&row.user_id),
            )
            .await?;
        }
        Ok::<_, String>(())
    };
    if let Err(e) = moved.await {
        warn!("Archival FLAC upgrade {}: its seasonal mix was not updated: {e}", row.id);
    }
}

async fn save_pending_playlists(
    db: &SqlitePool,
    row: &ArchivalUpgradeRow,
    pending: &PendingPlaylists,
    attempts: u32,
) -> Result<(), Failure> {
    let ctx = ArchivalTrackContext {
        pending_playlists: Some(pending.clone()),
        finalize_attempts: attempts,
        ..Default::default()
    };
    persist_track_context_in(db, &row.id, &ctx)
        .await
        .map_err(|e| database_failure(Stage::Index, e))
}

async fn finish_upgrade_playlists(
    db: &SqlitePool,
    row: &ArchivalUpgradeRow,
    verified_client: Option<&soulbeet::navidrome::NavidromeClient>,
    mut pending: PendingPlaylists,
    attempts: u32,
) -> Result<FinalizeOutcome, Failure> {
    if let Some(navi) = verified_client {
        let subs = HashMap::from([(pending.source_id.clone(), pending.target_id.clone())]);
        // Re-read the live order under the playlist lock. Never append a song
        // the listener removed after the original snapshot was taken.
        let mut failed = Vec::new();
        for id in pending.playlist_ids {
            if let Err(errors) = replace_playlist_tracks_in_place(navi, &id, &subs, false).await {
                warn!(
                    "Archival upgrade {} deferred playlist {id}: {}",
                    row.id,
                    errors.join("; ")
                );
                failed.push(id);
            }
        }
        pending.playlist_ids = failed;
    }
    if pending.playlist_ids.is_empty() {
        return complete_upgrade(db, row).await;
    }
    let attempts = attempts.saturating_add(1);
    let retry = attempts < MAX_FINALIZE_RETRIES;
    if retry {
        save_pending_playlists(db, row, &pending, attempts).await?;
    }
    let (status, reason, outcome) = if retry {
        (
            ArchivalUpgradeStatus::Downloading,
            "Your song was upgraded. Still trying to update your playlists.",
            FinalizeOutcome::Deferred,
        )
    } else {
        (
            ArchivalUpgradeStatus::Failed,
            "Your song was upgraded, but some playlists could not be updated. Check them in Navidrome.",
            FinalizeOutcome::Failed,
        )
    };
    mark_upgrade_status_in(db, &row.id, status, None, 0, Some(reason))
        .await
        .map_err(|e| database_failure(Stage::Index, e))?;
    Ok(outcome)
}

async fn complete_upgrade(
    db: &SqlitePool,
    row: &ArchivalUpgradeRow,
) -> Result<FinalizeOutcome, Failure> {
    mark_upgrade_status_in(db, &row.id, ArchivalUpgradeStatus::Completed, None, 0, None)
        .await
        .map_err(|e| database_failure(Stage::Index, e))?;

    info!(
        "Archival FLAC upgrade {} completed for '{} - {}'",
        row.id, row.artist, row.title
    );
    Ok(FinalizeOutcome::Completed)
}

/// Records a download without scheduling an upgrade.
pub async fn record_fast_acquisition_in(
    db: &SqlitePool,
    item: NewFastAcquisition<'_>,
) -> Result<FastAcquisitionRow, Failure> {
    FastAcquisitionRow::insert_in(db, item)
        .await
        .map_err(|e| database_failure(Stage::Import, e))
}

/// Records an acquired library track into `fast_acquisitions` and, when the user has
/// `ArchivalUpgradeMode::AllLossy` enabled and the track is lossy & matched, immediately
/// queues a background archival FLAC upgrade (`trigger_reason = "auto_upgrade"`).
pub async fn record_and_maybe_auto_upgrade_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    item: NewFastAcquisition<'_>,
) -> Result<(FastAcquisitionRow, Option<ArchivalUpgradeOutcome>), Failure> {
    let row = record_fast_acquisition_in(db, item).await?;

    if row.is_lossy == 0
        || row.imported_as_is != 0
        || is_lossless_format(&row.codec)
        || !is_lossy_format(&row.codec)
    {
        return Ok((row, None));
    }

    let settings = UserSettings::get_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Import, e))?;
    if settings.archival_upgrade_mode != ArchivalUpgradeMode::AllLossy {
        return Ok((row, None));
    }

    let req = TriggerArchivalUpgradeRequest {
        navidrome_song_id: row.navidrome_song_id.clone(),
        discovery_track_id: row.discovery_track_id.clone(),
        artist: row.artist.clone(),
        title: row.title.clone(),
        album: row.album.clone(),
        recording_mbid: row.recording_mbid.clone(),
        folder_id: Some(row.folder_id.clone()),
        codec: Some(row.codec.clone()),
        duration_s: row
            .duration_s
            .and_then(|s| u32::try_from(s).ok())
            .filter(|&s| s > 0),
        trigger_reason: "auto_upgrade".to_string(),
    };
    let outcome = enqueue_upgrade_inner(db, ctx, &req, "auto_upgrade").await?;
    Ok((row, Some(outcome)))
}

/// Central post-index hook called from `core::index` whenever an owned library download
/// finishes Navidrome indexing (covering Acquire & Play, Auto-Download, Album Download,
/// Manual Download, Playlist Imports, and MCP jobs, while excluding archival upgrades
/// themselves and ownerless Discovery staging).
pub(crate) async fn record_indexed_import_in(
    db: &SqlitePool,
    user: &crate::auth::UserId,
    items: &[ImportedItem],
    songs: &[crate::core::library::SongFacts],
    rows: &[shared::download::DownloadProgress],
    untagged_per_item: &[bool],
    job_ids: &[String],
) {
    if songs.is_empty() || songs.len() != items.len() || songs.len() != untagged_per_item.len() {
        return;
    }

    let mut unique_jobs: Vec<&str> = Vec::new();
    for job_id in job_ids {
        if !job_id.is_empty() && !unique_jobs.contains(&job_id.as_str()) {
            unique_jobs.push(job_id.as_str());
        }
    }

    // Never re-record or re-queue an archival upgrade's own ledger job.
    for job_id in &unique_jobs {
        if !matches!(
            ArchivalUpgradeRow::is_archival_job_in(db, job_id).await,
            Ok(false)
        ) {
            return;
        }
    }

    // Resolve target folder from the first ledger job or the user's single personal library folder.
    let mut folder_id: Option<String> = None;
    for job_id in &unique_jobs {
        if let Ok(Some(fid)) =
            sqlx::query_scalar::<_, String>("SELECT folder_id FROM jobs WHERE id = ?")
                .bind(job_id)
                .fetch_optional(db)
                .await
        {
            if !fid.trim().is_empty() {
                folder_id = Some(fid);
                break;
            }
        }
    }
    let folder_id = match folder_id {
        Some(fid) => fid,
        None => match Folder::get_for_user_in(db, user.as_str()).await {
            Ok(Some(f)) => f.id,
            _ => return,
        },
    };

    let ctx = UserCtx {
        user_id: user.as_str().to_string(),
        username: String::new(),
        role: Role::User,
    };

    // If all rows came from a single backend (the common case), use it directly; otherwise
    // match each item by filename stem before falling back.
    let distinct_backends: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.backend.as_deref().map(str::trim).filter(|b| !b.is_empty()))
        .fold(Vec::new(), |mut acc, b| {
            if !acc.contains(&b) {
                acc.push(b);
            }
            acc
        });
    let uniform_backend = if distinct_backends.len() == 1 {
        Some(distinct_backends[0])
    } else {
        None
    };
    let fallback_backend = distinct_backends
        .first()
        .copied()
        .unwrap_or(DEFAULT_DOWNLOAD_BACKEND);

    // A look at the library starts no download, not even the upgrade of a lossy song.
    let upgrades = !rows
        .iter()
        .any(shared::download::DownloadProgress::is_checking);
    for ((song, item), &untagged) in songs.iter().zip(items).zip(untagged_per_item) {
        if song.song_id.trim().is_empty() {
            continue;
        }
        let row_backend = if let Some(b) = uniform_backend {
            b
        } else {
            let item_stem = item
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase());
            item_stem
                .as_deref()
                .and_then(|stem| {
                    rows.iter().find_map(|r| {
                        let r_stem = std::path::Path::new(&r.item)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_ascii_lowercase());
                        (r_stem.as_deref() == Some(stem))
                            .then(|| r.backend.as_deref().map(str::trim).filter(|b| !b.is_empty()))
                            .flatten()
                    })
                })
                .unwrap_or(fallback_backend)
        };

        let codec = song
            .format
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown");

        let is_lossy_backend = shared::backends::meta(row_backend)
            .is_some_and(|meta| meta.delivery == shared::backends::Delivery::LossyOnly);
        let is_lossy = !is_lossless_format(codec) && (is_lossy_backend || is_lossy_format(codec));

        let artist = song
            .artist
            .as_deref()
            .filter(|a| !a.trim().is_empty())
            .or_else(|| (!item.artist.trim().is_empty()).then_some(item.artist.as_str()));
        let Some(artist) = artist else {
            continue;
        };
        let title = if !song.title.trim().is_empty() {
            song.title.as_str()
        } else if !item.title.trim().is_empty() {
            item.title.as_str()
        } else {
            continue;
        };
        let album = song
            .album
            .as_deref()
            .filter(|a| !a.trim().is_empty())
            .or_else(|| (!item.album.trim().is_empty()).then_some(item.album.as_str()));

        let recording_mbid = if untagged {
            None
        } else {
            item.recording_mbid.as_deref()
                .filter(|m| !m.trim().is_empty())
                .or_else(|| {
                    song.recording_mbid
                        .as_deref()
                        .filter(|m| !m.trim().is_empty())
                })
        };

        let acquired = NewFastAcquisition {
            user_id: user.as_str(),
            folder_id: &folder_id,
            navidrome_song_id: Some(song.song_id.as_str()),
            discovery_track_id: None,
            artist,
            title,
            album,
            recording_mbid,
            backend_id: row_backend,
            codec,
            is_lossy,
            duration_s: song.duration_s,
            imported_as_is: untagged,
        };
        let recorded = match upgrades {
            true => (record_and_maybe_auto_upgrade_in(db, &ctx, acquired).await).map(|_| ()),
            false => (record_fast_acquisition_in(db, acquired).await).map(|_| ()),
        };
        if let Err(f) = recorded {
            warn!(
                "Failed to record indexed import for archival upgrade ('{} - {}'): {}",
                artist,
                title,
                crate::core::logged(&f)
            );
        }
    }
}

/// Evaluates whether a newly promoted Discovery track was fast-acquired lossy and,
/// if so, schedules a low-priority background archival FLAC upgrade.
pub async fn maybe_enqueue_for_promoted_discovery_in(
    db: &SqlitePool,
    user_id: &str,
    target_folder_id: &str,
    track: &DiscoveryTrack,
) -> Result<ArchivalUpgradeOutcome, Failure> {
    let ctx = UserCtx {
        user_id: user_id.to_string(),
        username: String::new(),
        role: Role::User,
    };
    let path = std::path::PathBuf::from(&track.path);
    let duration_s = tokio::task::spawn_blocking(move || audio_duration_secs(&path))
        .await
        .ok()
        .flatten();
    let req = TriggerArchivalUpgradeRequest {
        navidrome_song_id: track.song_id.clone(),
        discovery_track_id: Some(track.id.clone()),
        artist: track.artist.clone(),
        title: track.title.clone(),
        album: Some(track.album.clone()).filter(|a| !a.trim().is_empty()),
        recording_mbid: None,
        folder_id: Some(target_folder_id.to_string()),
        codec: None,
        duration_s,
        trigger_reason: "promote".to_string(),
    };
    enqueue_on_keep_in(db, &ctx, &req).await
}

async fn has_pending_discovery_track(
    db: &SqlitePool,
    user_id: &str,
    discovery_track_id: Option<&str>,
    navidrome_song_id: Option<&str>,
) -> Result<bool, String> {
    if let Some(dt_id) = discovery_track_id.map(str::trim).filter(|s| !s.is_empty()) {
        let pending: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM discovery_tracks t \
             JOIN folders f ON f.id = t.folder_id \
             WHERE f.user_id = ? AND t.id = ? AND t.status = 'Pending' \
             LIMIT 1",
        )
        .bind(user_id)
        .bind(dt_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        if pending.is_some() {
            return Ok(true);
        }
    }
    if let Some(song_id) = navidrome_song_id.map(str::trim).filter(|s| !s.is_empty()) {
        let pending: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM discovery_tracks t \
             JOIN folders f ON f.id = t.folder_id \
             WHERE f.user_id = ? AND t.song_id = ? AND t.status = 'Pending' \
             LIMIT 1",
        )
        .bind(user_id)
        .bind(song_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        if pending.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Enforces the user's archival FLAC upgrade policy for keep/star/promote/manual actions.
///
/// Respects `UserSettings::archival_upgrade_mode` (`Off` disables automatic triggers while
/// still allowing explicit `"manual"` retries).
pub async fn enqueue_on_keep_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: &TriggerArchivalUpgradeRequest,
) -> Result<ArchivalUpgradeOutcome, Failure> {
    let reason = req.trigger_reason.trim().to_ascii_lowercase();
    if !matches!(reason.as_str(), "keep" | "star" | "promote" | "manual") {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            format!(
                "Archival FLAC upgrades only trigger on keep, star, promote, or manual request (got '{}')",
                req.trigger_reason
            ),
        ));
    }

    if reason != "manual" {
        let settings = UserSettings::get_in(db, &ctx.user_id)
            .await
            .map_err(|e| database_failure(Stage::Input, e))?;
        if settings.archival_upgrade_mode == ArchivalUpgradeMode::Off {
            return Ok(ArchivalUpgradeOutcome::Disabled);
        }
    }

    enqueue_upgrade_inner(db, ctx, req, &reason).await
}

/// Internal server-side entry point for auto-upgrading any newly acquired lossy library track
/// when the user enabled `ArchivalUpgradeMode::AllLossy`.
pub async fn enqueue_auto_upgrade_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: &TriggerArchivalUpgradeRequest,
) -> Result<ArchivalUpgradeOutcome, Failure> {
    let settings = UserSettings::get_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    if settings.archival_upgrade_mode != ArchivalUpgradeMode::AllLossy {
        return Ok(ArchivalUpgradeOutcome::Disabled);
    }
    enqueue_upgrade_inner(db, ctx, req, "auto_upgrade").await
}

async fn enqueue_upgrade_inner(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: &TriggerArchivalUpgradeRequest,
    reason: &str,
) -> Result<ArchivalUpgradeOutcome, Failure> {

    let artist = req.artist.trim();
    let title = req.title.trim();
    if artist.is_empty() || title.is_empty() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Both artist and title are required to trigger an archival upgrade",
        ));
    }

    let requested_folder_id = req
        .folder_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(folder_id) = requested_folder_id {
        folders::owned_in(db, ctx, folder_id).await?;
    }

    if let Err(e) = default_download_switch(db).await {
        if reason != "manual" && matches!(e, BackendLookupError::Disabled(_)) {
            return Ok(ArchivalUpgradeOutcome::Disabled);
        }
        return Err(e.failure(Stage::Input, e.to_string()));
    }

    // Never allow upgrading a discovery track that is still Pending (unpromoted).
    if has_pending_discovery_track(
        db,
        &ctx.user_id,
        req.discovery_track_id.as_deref(),
        req.navidrome_song_id.as_deref(),
    )
    .await
    .map_err(|e| database_failure(Stage::Input, e))?
    {
        return Ok(ArchivalUpgradeOutcome::SkippedNotKept);
    }

    // Look up whether this track came from a fast acquisition.
    let fast = FastAcquisitionRow::find_matching_in(
        db,
        &ctx.user_id,
        req.navidrome_song_id.as_deref(),
        req.discovery_track_id.as_deref(),
        artist,
        title,
    )
    .await
    .map_err(|e| database_failure(Stage::Input, e))?;

    // A name alone is not enough to associate a legacy row with a new song ID.
    // An explicit manual upgrade can still run without changing an unrelated acquisition.
    let fast = fast.filter(|row| {
        let known_song = req.navidrome_song_id.as_deref().is_some_and(|id| {
            !id.trim().is_empty() && Some(id) == row.navidrome_song_id.as_deref()
        });
        let known_discovery = req.discovery_track_id.as_deref().is_some_and(|id| {
            !id.trim().is_empty() && Some(id) == row.discovery_track_id.as_deref()
        });
        if known_song || known_discovery {
            return true;
        }
        requested_folder_id == Some(row.folder_id.as_str())
            && req
                .recording_mbid
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
            && row
                .recording_mbid
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
            && req.album.as_deref().is_some_and(|a| !a.trim().is_empty())
            && row.album.as_deref().is_some_and(|a| !a.trim().is_empty())
    });
    let fast_acquisition_id = fast.as_ref().map(|row| row.id.clone());
    let song_id = req
        .navidrome_song_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| fast.as_ref().and_then(|row| row.navidrome_song_id.clone()));

    let (codec, backend_id, folder_id, recording_mbid, album, original_duration_s) = match fast {
        Some(record) => {
            let other_folder = reason != "promote"
                && requested_folder_id.is_some_and(|folder| folder != record.folder_id);
            let other_recording = req
                .recording_mbid
                .as_deref()
                .zip(record.recording_mbid.as_deref())
                .is_some_and(|(a, b)| {
                    !a.trim().is_empty()
                        && !b.trim().is_empty()
                        && !a.trim().eq_ignore_ascii_case(b.trim())
                });
            let other_album = req
                .album
                .as_deref()
                .zip(record.album.as_deref())
                .is_some_and(|(a, b)| {
                    !a.trim().is_empty()
                        && !b.trim().is_empty()
                        && normalize_for_matching(a) != normalize_for_matching(b)
                });
            if other_folder || other_recording || other_album {
                return Ok(ArchivalUpgradeOutcome::SkippedUnmatched);
            }
            // Re-check pending discovery status using IDs stored on the fast acquisition record too.
            if has_pending_discovery_track(
                db,
                &ctx.user_id,
                record.discovery_track_id.as_deref(),
                record.navidrome_song_id.as_deref(),
            )
            .await
            .map_err(|e| database_failure(Stage::Input, e))?
            {
                return Ok(ArchivalUpgradeOutcome::SkippedNotKept);
            }
            if is_lossless_format(&record.codec) {
                return Ok(ArchivalUpgradeOutcome::AlreadyLossless {
                    codec: record.codec,
                });
            }
            if record.is_lossy == 0 || !is_lossy_format(&record.codec) {
                return Ok(ArchivalUpgradeOutcome::NotFastAcquired);
            }
            if record.imported_as_is != 0 {
                return Ok(ArchivalUpgradeOutcome::SkippedUnmatched);
            }
            let folder_id = requested_folder_id
                .map(str::to_string)
                .unwrap_or_else(|| record.folder_id.clone());
            let fast_duration_s = record
                .duration_s
                .and_then(|s| u32::try_from(s).ok())
                .filter(|&s| s > 0);
            (
                record.codec,
                record.backend_id,
                folder_id,
                req.recording_mbid.clone().or(record.recording_mbid),
                req.album.clone().or(record.album),
                req.duration_s.filter(|&s| s > 0).or(fast_duration_s),
            )
        }
        // A codec and recording ID on a personal file do not identify a Soulbeet download.
        None if reason != "manual" => return Ok(ArchivalUpgradeOutcome::NotFastAcquired),
        None => {
            let Some(codec) = req.codec.as_deref().map(str::trim).filter(|c| !c.is_empty()) else {
                return Ok(ArchivalUpgradeOutcome::NotFastAcquired);
            };
            if is_lossless_format(codec) {
                return Ok(ArchivalUpgradeOutcome::AlreadyLossless {
                    codec: codec.to_string(),
                });
            }
            if !is_lossy_format(codec) {
                return Ok(ArchivalUpgradeOutcome::NotFastAcquired);
            }
            let Some(folder_id) = requested_folder_id.map(str::to_string) else {
                return Ok(ArchivalUpgradeOutcome::NotFastAcquired);
            };
            (
                codec.to_string(),
                "fast_path".to_string(),
                folder_id,
                req.recording_mbid.clone(),
                req.album.clone(),
                req.duration_s.filter(|&s| s > 0),
            )
        }
    };

    // Never auto-upgrade tracks without a MusicBrainz recording ID so bootlegs,
    // live cuts, or custom edits cannot be silently overwritten by a studio FLAC.
    let recording_mbid = recording_mbid
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty());
    let Some(recording_mbid) = recording_mbid else {
        return Ok(ArchivalUpgradeOutcome::SkippedUnmatched);
    };

    // Always verify folder ownership before inserting to prevent FK errors or cross-user targeting.
    folders::owned_in(db, ctx, &folder_id).await?;

    if let Some(existing) = ArchivalUpgradeRow::find_active_or_completed_in(
        db,
        &ctx.user_id,
        song_id.as_deref(),
        artist,
        title,
    )
    .await
    .map_err(|e| database_failure(Stage::Input, e))?
    {
        return Ok(ArchivalUpgradeOutcome::AlreadyScheduled {
            upgrade_id: existing.id,
        });
    }

    let inserted = match ArchivalUpgradeRow::insert_in(
        db,
        NewArchivalUpgrade {
            fast_acquisition_id: fast_acquisition_id.as_deref(),
            user_id: &ctx.user_id,
            folder_id: &folder_id,
            navidrome_song_id: song_id.as_deref(),
            artist,
            title,
            album: album.as_deref(),
            recording_mbid: Some(&recording_mbid),
            original_codec: &codec,
            original_backend: &backend_id,
            original_duration_s,
            trigger_reason: reason,
        },
    )
    .await
    {
        Ok(row) => row,
        Err(err) => {
            if let Ok(Some(existing)) = ArchivalUpgradeRow::find_active_or_completed_in(
                db,
                &ctx.user_id,
                song_id.as_deref(),
                artist,
                title,
            )
            .await
            {
                return Ok(ArchivalUpgradeOutcome::AlreadyScheduled {
                    upgrade_id: existing.id,
                });
            }
            return Err(database_failure(Stage::Input, err));
        }
    };

    info!(
        "Queued archival FLAC upgrade {} for '{} - {}' (was {} from {}, reason: {})",
        inserted.id, inserted.artist, inserted.title, inserted.original_codec, inserted.original_backend, reason
    );

    crate::events::notify_user(
        &ctx.id(),
        &[shared::events::StateDomain::Discovery],
        None,
        Some(inserted.id.clone()),
    );

    Ok(ArchivalUpgradeOutcome::Enqueued {
        job: Box::new(inserted.into()),
    })
}

/// Lists archival FLAC upgrade jobs for `ctx`, newest first.
pub async fn list_for_user_in(
    db: &SqlitePool,
    ctx: &UserCtx,
) -> Result<Vec<ArchivalUpgradeJob>, Failure> {
    let rows = ArchivalUpgradeRow::list_for_user_in(db, &ctx.user_id, 50)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    Ok(rows.into_iter().map(Into::into).collect())
}

fn item_is_lossless(item: &DownloadableItem) -> bool {
    match item
        .facts
        .extension
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(ext) => is_lossless_format(ext) && !is_lossy_format(&item.quality),
        None => is_lossless_format(&item.quality),
    }
}

/// Picks the best lossless group scoring at least `AUTO_SELECT_SCORE_THRESHOLD`.
/// Requires `g.items` non-empty and EVERY item's extension/quality to explicitly satisfy
/// `is_lossless_format(...)`, rejecting empty strings, unknown codecs, and mixed groups.
pub fn pick_lossless_group(
    groups: Vec<DownloadableGroup>,
) -> Option<(DownloadableGroup, Vec<DownloadableGroup>)> {
    let mut lossless: Vec<DownloadableGroup> = groups
        .into_iter()
        .filter(|g| {
            !g.items.is_empty()
                && g.score >= AUTO_SELECT_SCORE_THRESHOLD
                && g.items.iter().all(item_is_lossless)
        })
        .collect();
    lossless.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if lossless.is_empty() {
        return None;
    }
    let best = lossless.remove(0);
    Some((best, lossless))
}

/// Reconciles all `status = 'downloading'` archival upgrade jobs against their ledger jobs.
///
/// - When the ledger job reaches `JobState::Done`:
///   - Verifies that `ReplacementOutcome` did not keep the old lossy file via `delete_guard`
///     (or skip the FLAC as already present). Blocked replacements are reported as `Failed`
///     with the guard's explanation rather than falsely marking `Completed`.
///   - Preserves album membership and `$track $title` naming when the original track belonged
///     to a multi-track album.
///   - Restores snapshotted Navidrome annotations (star, rating, static playlists) onto the
///     newly indexed FLAC song ID.
///   - Marks `Completed` and updates matching `fast_acquisitions` rows to lossless.
/// - When the ledger job fails at `Stage::Index` (audio already imported into the library):
///   - Never re-queues for another download; attempts one Navidrome index check/recovery and
///     otherwise marks `Failed` with a clear message without re-downloading.
/// - When a pre-import download/import fails:
///   - Increments `attempts` and marks `Queued` if `attempts < MAX_UPGRADE_ATTEMPTS`, else `Failed`.
pub async fn reconcile_downloading_upgrades_in(db: &SqlitePool) -> Result<usize, Failure> {
    reconcile_downloading_upgrades_with_deps_in(db, None, None).await
}

pub(crate) async fn reconcile_downloading_upgrades_with_deps_in(
    db: &SqlitePool,
    navidrome: Option<&dyn NavidromeOf>,
    queue: Option<&ImportQueue>,
) -> Result<usize, Failure> {
    let downloading = ArchivalUpgradeRow::list_downloading_in(db)
        .await
        .map_err(|e| database_failure(Stage::Index, e))?;
    let mut reconciled = 0;

    for row in downloading {
        let track_ctx = match load_track_context_in(db, &row.id).await {
            Ok(ctx) => ctx,
            Err(e) => {
                warn!("Could not read archival context for {}: {e}", row.id);
                continue;
            }
        };
        // The original ledger job can expire while a playlist is unavailable.
        // Only retry the pending writes, and only for the same verified file.
        if let Some(pending) = track_ctx.pending_playlists {
            let client = match navidrome {
                Some(navi) => navi.navidrome_of(&UserId::new(&row.user_id)).await.ok(),
                None => None,
            };
            let verified = if let Some(navi) = client.as_deref() {
                verified_upgrade_song(db, &row, navi, &pending.target_path)
                    .await
                    .filter(|(id, _)| id == &pending.target_id)
                    .map(|_| navi)
            } else {
                None
            };
            if finish_upgrade_playlists(db, &row, verified, pending, track_ctx.finalize_attempts)
                .await?
                != FinalizeOutcome::Deferred
            {
                reconciled += 1;
            }
            continue;
        }
        let Some(ref ledger_job_id) = row.job_id else {
            let reason = "Archival upgrade is downloading without a ledger job_id";
            let next_attempts = row.attempts + 1;
            let next_status = if next_attempts >= MAX_UPGRADE_ATTEMPTS {
                ArchivalUpgradeStatus::Failed
            } else {
                ArchivalUpgradeStatus::Queued
            };
            mark_upgrade_status_in(db, &row.id, next_status, None, 1, Some(reason))
                .await
                .map_err(|e| database_failure(Stage::Index, e))?;
            reconciled += 1;
            continue;
        };

        let tracks = store::tracks_of(db, ledger_job_id)
            .await
            .map_err(|e| database_failure(Stage::Index, e))?;
        // Its import comes by itself: another download would only be a second one.
        let tries_again =
            |track: &store::JobTrack| track.state.tries_again_at(track.row.as_ref()).is_some();
        if tracks.iter().any(tries_again) {
            continue;
        }

        let (state, fallback_reason, job_failure) = if !tracks.is_empty() {
            let slot_states: Vec<JobState> = tracks.iter().map(|t| t.state).collect();
            let reason = tracks
                .iter()
                .find_map(|t| {
                    t.row.as_ref().and_then(|r| {
                        r.failure.as_ref().or(match &r.index {
                            Some(IndexState::Failed(f)) => Some(f),
                            _ => None,
                        })
                    })
                })
                .map(|f| f.message.clone());
            (job_state(&slot_states), reason, None)
        } else {
            let job_row: Option<(String, Option<String>)> =
                sqlx::query_as("SELECT state, failure FROM jobs WHERE id = ?")
                    .bind(ledger_job_id)
                    .fetch_optional(db)
                    .await
                    .map_err(|e| database_failure(Stage::Index, e))?;
            match job_row {
                Some((state_str, failure_json)) => {
                    let parsed = JobState::parse(&state_str).unwrap_or(JobState::Failed);
                    let fail = failure_json
                        .as_deref()
                        .and_then(|j| serde_json::from_str::<Failure>(j).ok());
                    let reason = fail.as_ref().map(|f| f.message.clone());
                    (parsed, reason, fail)
                }
                None => (
                    JobState::Failed,
                    Some(format!("Ledger job '{ledger_job_id}' no longer exists")),
                    None,
                ),
            }
        };

        match state {
            JobState::Done => {
                if let Some(blocked_reason) = blocked_replacement_reason(&tracks) {
                    mark_upgrade_status_in(
                        db,
                        &row.id,
                        ArchivalUpgradeStatus::Failed,
                        None,
                        0,
                        Some(&blocked_reason),
                    )
                    .await
                    .map_err(|e| database_failure(Stage::Index, e))?;
                    warn!(
                        "Archival FLAC upgrade {} ({} - {}) did not replace original file: {}",
                        row.id, row.artist, row.title, blocked_reason
                    );
                    reconciled += 1;
                    continue;
                }

                let (imported_item, replaced_path) = import_of(&tracks);
                let (new_song_id, listed_codec) = tracks
                    .into_iter()
                    .find_map(|t| match t.result {
                        Some(SlotResult::Imported {
                            listed: Some(songs),
                            ..
                        }) => songs
                            .into_iter()
                            .next()
                            .map(|s| (Some(s.song_id), s.format)),
                        _ => None,
                    })
                    .unwrap_or((None, None));

                if finalize_completed_upgrade(
                    db,
                    &row,
                    track_ctx,
                    navidrome,
                    queue,
                    imported_item,
                    replaced_path,
                    new_song_id,
                    listed_codec,
                )
                .await?
                    != FinalizeOutcome::Deferred
                {
                    reconciled += 1;
                }
            }
            JobState::Failed
            | JobState::Cancelled
            | JobState::NeedsDecision
            | JobState::Dismissed => {
                // If audio was ALREADY imported into the library and only Navidrome indexing
                // failed (`Stage::Index`), never re-download the audio 3 times. Attempt one
                // index check/recovery; otherwise record the index failure clearly and stop.
                if state == JobState::Failed {
                    if let Some(index_fail) =
                        post_import_index_failure(&tracks, job_failure.as_ref())
                    {
                        if let Some(reason) = blocked_replacement_reason(&tracks) {
                            mark_upgrade_status_in(
                                db,
                                &row.id,
                                ArchivalUpgradeStatus::Failed,
                                None,
                                0,
                                Some(&reason),
                            )
                            .await
                            .map_err(|e| database_failure(Stage::Index, e))?;
                            reconciled += 1;
                            continue;
                        }
                        let (imported_item, replaced_path) = import_of(&tracks);
                        if track_ctx.relocated_path.is_some() {
                            if finalize_completed_upgrade(
                                db,
                                &row,
                                track_ctx,
                                navidrome,
                                queue,
                                imported_item,
                                replaced_path,
                                None,
                                None,
                            )
                            .await?
                                != FinalizeOutcome::Deferred
                            {
                                reconciled += 1;
                            }
                            continue;
                        }
                        if let (Some(navi_of), Some(_)) = (navidrome, imported_item.as_ref()) {
                            let uid = UserId::new(&row.user_id);
                            if let Ok(navi) = navi_of.navidrome_of(&uid).await {
                                let _ = trigger_and_wait_scan(
                                    db,
                                    navi_of,
                                    &uid,
                                    &navi,
                                    Stage::Index,
                                    SCAN_WAIT_MAX,
                                )
                                .await;
                            }
                            if finalize_completed_upgrade(
                                db,
                                &row,
                                track_ctx,
                                navidrome,
                                queue,
                                imported_item,
                                replaced_path,
                                None,
                                None,
                            )
                            .await?
                                != FinalizeOutcome::Deferred
                            {
                                reconciled += 1;
                            }
                            continue;
                        }

                        let reason = format!(
                            "FLAC audio was imported into your library, but Navidrome indexing failed ({}); not re-downloading audio",
                            index_fail.message
                        );
                        mark_upgrade_status_in(
                            db,
                            &row.id,
                            ArchivalUpgradeStatus::Failed,
                            None,
                            0,
                            Some(&reason),
                        )
                        .await
                        .map_err(|e| database_failure(Stage::Index, e))?;
                        warn!(
                            "Archival FLAC upgrade {} ({} - {}) stopped without re-downloading: {}",
                            row.id, row.artist, row.title, reason
                        );
                        reconciled += 1;
                        continue;
                    }
                }

                let reason = fallback_reason.unwrap_or_else(|| {
                    format!("Ledger job '{ledger_job_id}' ended in state {}", state.as_str())
                });
                let next_attempts = row.attempts + 1;
                let next_status = if next_attempts >= MAX_UPGRADE_ATTEMPTS {
                    ArchivalUpgradeStatus::Failed
                } else {
                    ArchivalUpgradeStatus::Queued
                };
                mark_upgrade_status_in(
                    db,
                    &row.id,
                    next_status,
                    None,
                    1,
                    Some(&reason),
                )
                .await
                .map_err(|e| database_failure(Stage::Index, e))?;
                warn!(
                    "Archival FLAC upgrade {} ({} - {}) {} after ledger state {}: {}",
                    row.id,
                    row.artist,
                    row.title,
                    next_status.as_str(),
                    state.as_str(),
                    reason
                );
                reconciled += 1;
            }
            _ => {}
        }
    }

    Ok(reconciled)
}

/// Outcome of one background archival worker tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerTickOutcome {
    Idle,
    Enqueued { upgrade_id: String, job_id: String },
    Deferred { upgrade_id: String, reason: String },
    Failed { upgrade_id: String, reason: String },
}

/// Processes the oldest queued archival FLAC upgrade job using `backends` (looking up
/// `archival_backend_id`, which defaults to Soulseek / `DEFAULT_DOWNLOAD_BACKEND`).
pub async fn process_next_upgrade_in(
    db: &SqlitePool,
    ledger: &Ledger,
    backends: &dyn Backends,
    archival_backend_id: &str,
) -> Result<WorkerTickOutcome, Failure> {
    process_next_upgrade_with_deps_in(
        db,
        ledger,
        backends,
        Some(&ServerNavidrome),
        None,
        archival_backend_id,
    )
    .await
}

pub(crate) async fn process_next_upgrade_with_deps_in(
    db: &SqlitePool,
    ledger: &Ledger,
    backends: &dyn Backends,
    navidrome: Option<&dyn NavidromeOf>,
    queue: Option<&ImportQueue>,
    archival_backend_id: &str,
) -> Result<WorkerTickOutcome, Failure> {
    reconcile_downloading_upgrades_with_deps_in(db, navidrome, queue).await?;

    // Keep existing requests queued while the owner has opted out of this source.
    if archival_backend_id == DEFAULT_DOWNLOAD_BACKEND {
        match default_download_switch(db).await {
            Ok(()) => {}
            Err(BackendLookupError::Disabled(_)) => return Ok(WorkerTickOutcome::Idle),
            Err(e) => return Err(e.failure(Stage::SourceSearch, e.to_string())),
        }
    }

    let active_downloads = ArchivalUpgradeRow::count_downloading_in(db)
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?;
    if active_downloads >= MAX_CONCURRENT_ARCHIVAL_DOWNLOADS {
        debug!(
            "Archival FLAC worker: {active_downloads} downloads already active (cap {MAX_CONCURRENT_ARCHIVAL_DOWNLOADS}); waiting before starting another"
        );
        return Ok(WorkerTickOutcome::Idle);
    }

    let Some(upgrade) = ArchivalUpgradeRow::next_queued_in(db, MAX_UPGRADE_ATTEMPTS)
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?
    else {
        return Ok(WorkerTickOutcome::Idle);
    };

    // A settings read failure must leave automatic work queued.
    if upgrade.trigger_reason != "manual" {
        let settings = UserSettings::get_in(db, &upgrade.user_id)
            .await
            .map_err(|e| database_failure(Stage::SourceSearch, e))?;
        let cancelled = settings.archival_upgrade_mode == ArchivalUpgradeMode::Off
            || (settings.archival_upgrade_mode == ArchivalUpgradeMode::KeptOnly
                && upgrade.trigger_reason == "auto_upgrade");
        let untagged = untagged_acquisition_in(
            db,
            &upgrade.user_id,
            upgrade.fast_acquisition_id.as_deref(),
            upgrade.navidrome_song_id.as_deref(),
        )
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?;
        if cancelled || untagged {
            let reason = if untagged {
                "This song was imported with its original tags."
            } else {
                "Automatic upgrades are turned off for this song."
            }
            .to_string();
            mark_upgrade_status_in(
                db,
                &upgrade.id,
                ArchivalUpgradeStatus::Failed,
                None,
                MAX_UPGRADE_ATTEMPTS,
                Some(&reason),
            )
            .await
            .map_err(|e| database_failure(Stage::SourceSearch, e))?;
            return Ok(WorkerTickOutcome::Failed {
                upgrade_id: upgrade.id,
                reason,
            });
        }
    }

    let backend = match backends.get(archival_backend_id).await {
        Ok(b) => b,
        Err(BackendLookupError::Disabled(_)) => return Ok(WorkerTickOutcome::Idle),
        Err(e) => {
            // Do not burn retry attempts on transient backend lookup/connectivity downtime;
            // keep the upgrade queued and defer until the archival backend comes back.
            let reason = format!("Archival backend '{archival_backend_id}' unavailable: {e}");
            let _ = mark_upgrade_status_in(
                db,
                &upgrade.id,
                ArchivalUpgradeStatus::Queued,
                None,
                0,
                Some(&reason),
            )
            .await;
            return Ok(WorkerTickOutcome::Deferred {
                upgrade_id: upgrade.id,
                reason,
            });
        }
    };

    let Some(user) = User::find_by_id_in(db, &upgrade.user_id)
        .await
        .map_err(|e| database_failure(Stage::SourceSearch, e))?
    else {
        let _ = mark_upgrade_status_in(
            db,
            &upgrade.id,
            ArchivalUpgradeStatus::Failed,
            None,
            1,
            Some("User no longer exists"),
        )
        .await;
        return Ok(WorkerTickOutcome::Failed {
            upgrade_id: upgrade.id,
            reason: "User no longer exists".to_string(),
        });
    };

    let ctx = UserCtx {
        user_id: user.id.clone(),
        username: user.username.clone(),
        role: user.role,
    };

    let folder: Folder = match folders::owned_in(db, &ctx, &upgrade.folder_id).await {
        Ok(f) => f,
        Err(f) => {
            let _ = mark_upgrade_status_in(
                db,
                &upgrade.id,
                ArchivalUpgradeStatus::Failed,
                None,
                1,
                Some(&f.message),
            )
            .await;
            return Ok(WorkerTickOutcome::Failed {
                upgrade_id: upgrade.id,
                reason: f.message,
            });
        }
    };

    // Defense in depth: never search/overwrite a queued upgrade row that lacks a recording MBID.
    let verified_mbid = upgrade
        .recording_mbid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let Some(verified_mbid) = verified_mbid else {
        let reason =
            "Skipped archival upgrade: track lacks a verified MusicBrainz recording ID".to_string();
        let _ = mark_upgrade_status_in(
            db,
            &upgrade.id,
            ArchivalUpgradeStatus::Failed,
            None,
            MAX_UPGRADE_ATTEMPTS,
            Some(&reason),
        )
        .await;
        return Ok(WorkerTickOutcome::Failed {
            upgrade_id: upgrade.id,
            reason,
        });
    };

    let _ = mark_upgrade_status_in(
        db,
        &upgrade.id,
        ArchivalUpgradeStatus::Searching,
        None,
        0,
        None,
    )
    .await;

    let formatted_duration = upgrade
        .original_duration_s
        .and_then(|s| u32::try_from(s).ok())
        .filter(|&s| s > 0)
        .map(|s| format!("{}:{:02}", s / 60, s % 60));

    let track = Track {
        id: verified_mbid.clone(),
        title: upgrade.title.clone(),
        artist: upgrade.artist.clone(),
        album_id: None,
        album_title: upgrade.album.clone(),
        release_date: None,
        duration: formatted_duration,
        mbid: Some(verified_mbid.clone()),
        release_mbid: None,
        key: None,
        disc: None,
        position: None,
    };
    let query = DownloadQuery::new(vec![track.clone()]).backend(archival_backend_id);
    let searched = (archival_backend_id.to_string(), backend.clone());

    let found = sources::search_tier_with_priority(
        std::slice::from_ref(&searched),
        None,
        &[track],
        SearchPriority::Background,
    )
    .await;
    if found.groups.is_empty() {
        let failure = found.failure();
        let next_attempts = upgrade.attempts + 1;
        let next_status = if next_attempts >= MAX_UPGRADE_ATTEMPTS {
            ArchivalUpgradeStatus::Failed
        } else {
            ArchivalUpgradeStatus::Queued
        };
        let _ = mark_upgrade_status_in(
            db,
            &upgrade.id,
            next_status,
            None,
            1,
            Some(&failure.message),
        )
        .await;
        return Ok(if next_status == ArchivalUpgradeStatus::Failed {
            WorkerTickOutcome::Failed {
                upgrade_id: upgrade.id,
                reason: failure.message,
            }
        } else {
            WorkerTickOutcome::Deferred {
                upgrade_id: upgrade.id,
                reason: failure.message,
            }
        });
    }
    let groups = found.groups;

    let Some((picked, alternates)) = pick_lossless_group(groups) else {
        let reason = "No lossless (FLAC) candidate met the quality threshold".to_string();
        let next_attempts = upgrade.attempts + 1;
        let next_status = if next_attempts >= MAX_UPGRADE_ATTEMPTS {
            ArchivalUpgradeStatus::Failed
        } else {
            ArchivalUpgradeStatus::Queued
        };
        let _ = mark_upgrade_status_in(
            db,
            &upgrade.id,
            next_status,
            None,
            1,
            Some(&reason),
        )
        .await;
        return Ok(if next_status == ArchivalUpgradeStatus::Failed {
            WorkerTickOutcome::Failed {
                upgrade_id: upgrade.id,
                reason,
            }
        } else {
            WorkerTickOutcome::Deferred {
                upgrade_id: upgrade.id,
                reason,
            }
        });
    };

    let target = match prepare_target(&folder).await {
        Ok(t) => t,
        Err(failure) => {
            let _ = mark_upgrade_status_in(
                db,
                &upgrade.id,
                ArchivalUpgradeStatus::Failed,
                None,
                1,
                Some(&failure.message),
            )
            .await;
            return Ok(WorkerTickOutcome::Failed {
                upgrade_id: upgrade.id,
                reason: failure.message,
            });
        }
    };

    // Snapshot Navidrome annotations (star, rating, static playlists) and album membership
    // BEFORE downloading/replacing the lossy track, and persist it once download enqueue succeeds
    // (before entering `Downloading`) so pre-download failures never leak `archival_context`.
    let lookup = if let Some(navi_of) = navidrome {
        let folder_root = canonical_folder_path(Path::new(&folder.path))
            .unwrap_or_else(|_| PathBuf::from(&folder.path));
        capture_track_context(db, navi_of, &ctx, &folder_root, &upgrade).await
    } else {
        TrackContextLookup::Unavailable
    };
    let (captured_track_ctx, original) = match lookup {
        TrackContextLookup::Found(track_ctx, original) => (track_ctx, original),
        TrackContextLookup::ImportedAsIs => {
            let reason = "The original was imported with its files left untouched.".to_string();
            mark_upgrade_status_in(
                db,
                &upgrade.id,
                ArchivalUpgradeStatus::Failed,
                None,
                MAX_UPGRADE_ATTEMPTS,
                Some(&reason),
            )
            .await
            .map_err(|e| database_failure(Stage::Enqueue, e))?;
            return Ok(WorkerTickOutcome::Failed {
                upgrade_id: upgrade.id,
                reason,
            });
        }
        TrackContextLookup::Unavailable => {
            let reason = "Could not confirm the original song in your library".to_string();
            let exhausted = upgrade.attempts + 1 >= MAX_UPGRADE_ATTEMPTS;
            let status = if exhausted {
                ArchivalUpgradeStatus::Failed
            } else {
                ArchivalUpgradeStatus::Queued
            };
            mark_upgrade_status_in(db, &upgrade.id, status, None, 1, Some(&reason))
                .await
                .map_err(|e| database_failure(Stage::Enqueue, e))?;
            return Ok(if exhausted {
                WorkerTickOutcome::Failed {
                    upgrade_id: upgrade.id,
                    reason,
                }
            } else {
                WorkerTickOutcome::Deferred {
                    upgrade_id: upgrade.id,
                    reason,
                }
            });
        }
        TrackContextLookup::DeletedInLibrary => {
            // On a freshly promoted Discovery track, Navidrome may still be catching up after
            // beets moved the file out of Discovery/; defer one attempt before concluding it
            // was permanently deleted.
            if upgrade.trigger_reason == "promote" && upgrade.attempts == 0 {
                let reason =
                    "Waiting for Navidrome to finish indexing promoted track before upgrade"
                        .to_string();
                let _ = mark_upgrade_status_in(
                    db,
                    &upgrade.id,
                    ArchivalUpgradeStatus::Queued,
                    None,
                    1,
                    Some(&reason),
                )
                .await;
                return Ok(WorkerTickOutcome::Deferred {
                    upgrade_id: upgrade.id,
                    reason,
                });
            }
            let reason =
                "Original track was removed from library before upgrade started".to_string();
            let _ = mark_upgrade_status_in(
                db,
                &upgrade.id,
                ArchivalUpgradeStatus::Failed,
                None,
                MAX_UPGRADE_ATTEMPTS,
                Some(&reason),
            )
            .await;
            return Ok(WorkerTickOutcome::Failed {
                upgrade_id: upgrade.id,
                reason,
            });
        }
    };

    let job_id = uuid::Uuid::new_v4().to_string();
    let batch_id = uuid::Uuid::new_v4().to_string();
    let search_id = uuid::Uuid::new_v4().to_string();
    let picked_items = numbered(picked.items);

    let original_duration_s = upgrade
        .original_duration_s
        .and_then(|s| u32::try_from(s).ok())
        .filter(|&s| s > 0);
    let expected_durations: std::collections::HashMap<u32, u32> = original_duration_s
        .into_iter()
        .flat_map(|dur| picked_items.iter().map(move |(slot, _)| (*slot, dur)))
        .collect();

    let fresh = NewBatch {
        batch_id,
        label: format!("Archival FLAC: {} - {}", upgrade.artist, upgrade.title),
        album: None,
        backend: archival_backend_id.to_string(),
        target,
        import_mode: ImportMode::Singleton,
        duplicates: DuplicateRule::Archival(ArchivalTarget {
            original,
            recording_mbid: verified_mbid,
        }),
        verify_policy: VerifyPolicy::ArchivalLossless,
    };

    if let Err(e) = ledger
        .create_with_policy(
            NewJob {
                id: job_id.clone(),
                user: ctx.id(),
                folder_id: folder.id.clone(),
                wanted: query.clone(),
                import_mode: ImportMode::Singleton,
                state: JobState::Queued,
                search_id: Some(search_id.clone()),
                picked: picked_items.clone(),
                kind: JobKind::Track,
                options: None,
            },
            Some(NewSearch {
                id: search_id,
                user: ctx.id(),
                backend: Some(archival_backend_id.to_string()),
                query,
                spec: None,
            }),
            crate::ledger::TransferPolicy {
                duplicates: fresh.duplicates.clone(),
                verify_policy: fresh.verify_policy,
                expected_durations: expected_durations.clone(),
            },
        )
        .await
    {
        let failure = database_failure(Stage::Enqueue, e);
        let next_attempts = upgrade.attempts + 1;
        let next_status = if next_attempts >= MAX_UPGRADE_ATTEMPTS {
            ArchivalUpgradeStatus::Failed
        } else {
            ArchivalUpgradeStatus::Queued
        };
        let _ = mark_upgrade_status_in(
            db,
            &upgrade.id,
            next_status,
            None,
            1,
            Some(&failure.message),
        )
        .await;
        return Err(failure);
    }

    let acquisition = Acquisition {
        job: job_id.clone(),
        items: picked_items,
        alternates,
        max_sources: MAX_SOURCES_PER_TRACK,
    };

    match enqueue_and_watch_with_durations(
        ledger,
        &ctx,
        Arc::clone(&backend),
        fresh,
        acquisition,
        expected_durations,
    )
    .await
    {
        Ok(results) if results.iter().any(|d| d.status == EnqueueStatus::Enqueued) => {
            save_track_context_in(db, &upgrade.id, &captured_track_ctx).await;
            let _ = mark_upgrade_status_in(
                db,
                &upgrade.id,
                ArchivalUpgradeStatus::Downloading,
                Some(&job_id),
                0,
                None,
            )
            .await;
            info!(
                "Started archival FLAC upgrade {} (job {}) for '{} - {}'",
                upgrade.id, job_id, upgrade.artist, upgrade.title
            );
            Ok(WorkerTickOutcome::Enqueued {
                upgrade_id: upgrade.id,
                job_id,
            })
        }
        Ok(results) => {
            let failure = not_enqueued_failure(&results);
            ledger.record(crate::ledger::JobEvent::Ended {
                job: job_id.clone(),
                state: JobState::Failed,
                failure: Some(failure.clone()),
            });
            let next_attempts = upgrade.attempts + 1;
            let next_status = if next_attempts >= MAX_UPGRADE_ATTEMPTS {
                ArchivalUpgradeStatus::Failed
            } else {
                ArchivalUpgradeStatus::Queued
            };
            let _ = mark_upgrade_status_in(
                db,
                &upgrade.id,
                next_status,
                Some(&job_id),
                1,
                Some(&failure.message),
            )
            .await;
            Ok(if next_status == ArchivalUpgradeStatus::Failed {
                WorkerTickOutcome::Failed {
                    upgrade_id: upgrade.id,
                    reason: failure.message,
                }
            } else {
                WorkerTickOutcome::Deferred {
                    upgrade_id: upgrade.id,
                    reason: failure.message,
                }
            })
        }
        Err(failure) => {
            ledger.record(crate::ledger::JobEvent::Ended {
                job: job_id.clone(),
                state: JobState::Failed,
                failure: Some(failure.clone()),
            });
            let next_attempts = upgrade.attempts + 1;
            let next_status = if next_attempts >= MAX_UPGRADE_ATTEMPTS {
                ArchivalUpgradeStatus::Failed
            } else {
                ArchivalUpgradeStatus::Queued
            };
            let _ = mark_upgrade_status_in(
                db,
                &upgrade.id,
                next_status,
                Some(&job_id),
                1,
                Some(&failure.message),
            )
            .await;
            Ok(if next_status == ArchivalUpgradeStatus::Failed {
                WorkerTickOutcome::Failed {
                    upgrade_id: upgrade.id,
                    reason: failure.message,
                }
            } else {
                WorkerTickOutcome::Deferred {
                    upgrade_id: upgrade.id,
                    reason: failure.message,
                }
            })
        }
    }
}

/// Runs one low-priority tick against the live database, ledger, and backend registry.
pub async fn run_archival_worker_tick() {
    if let Some(failure) = crate::importer_health::blocking_failure().await {
        debug!(
            "Archival FLAC worker: skipping tick while importer is degraded ({})",
            failure.message
        );
        return;
    }
    match process_next_upgrade_with_deps_in(
        &crate::db::DB,
        &crate::ledger::LEDGER,
        &crate::services::Registry,
        Some(&ServerNavidrome),
        Some(&IMPORT_QUEUE),
        DEFAULT_DOWNLOAD_BACKEND,
    )
    .await
    {
        Ok(WorkerTickOutcome::Idle) => debug!("Archival FLAC worker: queue empty"),
        Ok(outcome) => info!("Archival FLAC worker tick: {outcome:?}"),
        Err(failure) => warn!("Archival FLAC worker error: {}", crate::core::logged(&failure)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::library::SongFacts;
    use crate::db::test_db;
    use crate::ledger::JobEvent;
    use crate::server_fns::download::test_support::{
        group, item_on, search_result, ScriptedOutcome, StubBackend, StubBackends,
    };
    use shared::download::{DownloadProgress, DownloadState, IndexState, JobSlot, SearchState};
    use shared::navidrome::DiscoveryStatus;
    use soulbeet::DownloadBackend;

    async fn seed_user_and_folder(db: &SqlitePool) -> (UserCtx, String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let user_id = "archival-u1".to_string();
        let folder_id = "archival-f1".to_string();
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, 'alice', 'x')")
            .bind(&user_id)
            .execute(db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES (?, ?, 'Music', ?)")
            .bind(&folder_id)
            .bind(&user_id)
            .bind(dir.path().to_str().unwrap())
            .execute(db)
            .await
            .unwrap();
        let ctx = UserCtx {
            user_id,
            username: "alice".into(),
            role: Role::User,
        };
        (ctx, folder_id, dir)
    }

    #[tokio::test]
    async fn opting_out_pauses_archival_requests_without_retrying_or_losing_them() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let mut req = TriggerArchivalUpgradeRequest {
            navidrome_song_id: Some("track-1".into()),
            discovery_track_id: None,
            artist: "Kowloon".into(),
            title: "Wake Up".into(),
            album: None,
            recording_mbid: Some("mbid-1".into()),
            folder_id: Some(folder_id),
            codec: Some("opus".into()),
            duration_s: Some(235),
            trigger_reason: "manual".into(),
        };
        assert!(matches!(
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap(),
            ArchivalUpgradeOutcome::Enqueued { .. }
        ));
        crate::models::app_config::AppConfig::set_in(&db, "slskd_enabled", "false")
            .await
            .unwrap();
        let ledger = Ledger::start(db.clone());
        let backends = StubBackends::default();
        let outcome = process_next_upgrade_in(&db, &ledger, &backends, DEFAULT_DOWNLOAD_BACKEND)
            .await
            .unwrap();
        assert_eq!(outcome, WorkerTickOutcome::Idle);
        assert!(backends.asked().is_empty());
        assert!(
            ArchivalUpgradeRow::next_queued_in(&db, MAX_UPGRADE_ATTEMPTS)
                .await
                .unwrap()
                .is_some()
        );
        req.navidrome_song_id = Some("track-2".into());
        assert_eq!(
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap_err().code,
            FailureCode::BackendNotConfigured
        );
        req.trigger_reason = "keep".into();
        assert_eq!(
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap(),
            ArchivalUpgradeOutcome::Disabled
        );
    }

    #[tokio::test]
    async fn recording_a_lossy_fast_acquisition_never_schedules_an_upgrade_until_kept() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;

        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-opus-1"),
                discovery_track_id: Some("disc-1"),
                artist: "Kowloon",
                title: "Wake Up",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-1"),
                backend_id: "fast-archive",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(235),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        // Still zero archival upgrade jobs before explicit Keep/Promote!
        assert!(ArchivalUpgradeRow::list_for_user_in(&db, &ctx.user_id, 10)
            .await
            .unwrap()
            .is_empty());

        // Non-keep trigger reasons are rejected.
        let rejected = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-opus-1".into()),
                discovery_track_id: Some("disc-1".into()),
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some(folder_id.clone()),
                codec: None,
                duration_s: None,
                trigger_reason: "preview".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(rejected.code, FailureCode::InvalidInput);

        // Explicit Keep schedules the archival FLAC upgrade once.
        let keep_req = TriggerArchivalUpgradeRequest {
            navidrome_song_id: Some("song-opus-1".into()),
            discovery_track_id: Some("disc-1".into()),
            artist: "Kowloon".into(),
            title: "Wake Up".into(),
            album: Some("Come Over".into()),
            recording_mbid: Some("mbid-1".into()),
            folder_id: Some(folder_id.clone()),
            codec: None,
            duration_s: None,
            trigger_reason: "keep".into(),
        };
        let first = enqueue_on_keep_in(&db, &ctx, &keep_req).await.unwrap();
        let upgrade_id = match first {
            ArchivalUpgradeOutcome::Enqueued { job } => {
                assert_eq!(job.original_codec, "opus");
                assert_eq!(job.original_backend, "fast-archive");
                assert_eq!(job.original_duration_s, Some(235));
                assert_eq!(job.status, ArchivalUpgradeStatus::Queued);
                job.id
            }
            other => panic!("expected Enqueued, got {other:?}"),
        };

        // Re-keeping or starring the same track is deduplicated.
        let second = enqueue_on_keep_in(&db, &ctx, &keep_req).await.unwrap();
        assert_eq!(
            second,
            ArchivalUpgradeOutcome::AlreadyScheduled { upgrade_id }
        );
    }

    #[tokio::test]
    async fn lossless_tracks_and_non_fast_tracks_skip_archival_upgrade() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;

        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-flac-1"),
                discovery_track_id: None,
                artist: "Daft Punk",
                title: "Veridis Quo",
                album: Some("Discovery"),
                recording_mbid: None,
                backend_id: "slskd",
                codec: "flac",
                is_lossy: false,
                duration_s: None,
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let flac_outcome = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-flac-1".into()),
                discovery_track_id: None,
                artist: "Daft Punk".into(),
                title: "Veridis Quo".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some(folder_id.clone()),
                codec: None,
                duration_s: None,
                trigger_reason: "star".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            flac_outcome,
            ArchivalUpgradeOutcome::AlreadyLossless {
                codec: "flac".into()
            }
        );

        let unknown_outcome = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-unknown".into()),
                discovery_track_id: None,
                artist: "Air".into(),
                title: "La Femme d'Argent".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some(folder_id.clone()),
                codec: Some("unknown".into()),
                duration_s: None,
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(unknown_outcome, ArchivalUpgradeOutcome::NotFastAcquired);
    }

    #[tokio::test]
    async fn a_personal_file_with_a_recording_id_requires_a_manual_upgrade() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let mut req = TriggerArchivalUpgradeRequest {
            navidrome_song_id: Some("personal-song".into()),
            discovery_track_id: None,
            artist: "Artist".into(),
            title: "Song".into(),
            album: Some("Album".into()),
            recording_mbid: Some("recording".into()),
            folder_id: Some(folder_id),
            codec: Some("mp3".into()),
            duration_s: Some(200),
            trigger_reason: "keep".into(),
        };
        assert_eq!(
            enqueue_auto_upgrade_in(&db, &ctx, &req).await.unwrap(),
            ArchivalUpgradeOutcome::NotFastAcquired
        );
        for reason in ["keep", "star", "promote"] {
            req.trigger_reason = reason.into();
            assert_eq!(
                enqueue_on_keep_in(&db, &ctx, &req).await.unwrap(),
                ArchivalUpgradeOutcome::NotFastAcquired
            );
        }
        assert!(list_for_user_in(&db, &ctx).await.unwrap().is_empty());
        req.trigger_reason = "manual".into();
        assert!(matches!(
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap(),
            ArchivalUpgradeOutcome::Enqueued { .. }
        ));
    }

    #[tokio::test]
    async fn enqueue_on_keep_rejects_pending_discovery_track_and_unauthorized_folder() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;

        // Seed another user & folder to test authorization.
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('other-u', 'bob', 'x')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('other-f', 'other-u', 'Bob', '/tmp/bob')")
            .execute(&db)
            .await
            .unwrap();

        // Empty artist or title is rejected.
        let empty_err = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: None,
                discovery_track_id: None,
                artist: "   ".into(),
                title: "Wake Up".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some(folder_id.clone()),
                codec: Some("mp3".into()),
                duration_s: None,
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(empty_err.code, FailureCode::InvalidInput);

        // Targeting another user's folder is rejected with UnknownHandle (folder not found).
        let unauth_err = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: None,
                discovery_track_id: None,
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some("other-f".into()),
                codec: Some("mp3".into()),
                duration_s: None,
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(unauth_err.code, FailureCode::UnknownHandle);

        // Insert a Pending discovery track and matching fast_acquisition.
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-pending', 'nd-pending', 'Wake Up', 'Kowloon', 'Come Over', '/music/disc.mp3', ?, 'balanced', 'Pending')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("nd-pending"),
                discovery_track_id: Some("dt-pending"),
                artist: "Kowloon",
                title: "Wake Up",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-pending"),
                backend_id: "fast-net",
                codec: "opus",
                is_lossy: true,
                duration_s: None,
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        // Even with trigger_reason == "keep", an unpromoted Pending discovery track is skipped.
        let by_dt = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: None,
                discovery_track_id: Some("dt-pending".into()),
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some(folder_id.clone()),
                codec: None,
                duration_s: None,
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(by_dt, ArchivalUpgradeOutcome::SkippedNotKept);

        // Even omitting discovery_track_id and only sending navidrome_song_id still catches Pending.
        let by_song = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("nd-pending".into()),
                discovery_track_id: None,
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some(folder_id),
                codec: None,
                duration_s: None,
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(by_song, ArchivalUpgradeOutcome::SkippedNotKept);
    }

    #[tokio::test]
    async fn promoted_discovery_hook_enqueues_upgrade_only_for_lossy_fast_track() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;

        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("nd-disc-42"),
                discovery_track_id: Some("dt-42"),
                artist: "L'Impératrice",
                title: "Agitations tropicales",
                album: Some("Odyssée"),
                recording_mbid: Some("mbid-agitations-42"),
                backend_id: "fast-net",
                codec: "mp3",
                is_lossy: true,
                duration_s: Some(248),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let track = DiscoveryTrack {
            id: "dt-42".into(),
            song_id: Some("nd-disc-42".into()),
            folder_id: folder_id.clone(),
            artist: "L'Impératrice".into(),
            title: "Agitations tropicales".into(),
            album: "Odyssée".into(),
            path: "/music/Discovery/Balanced/track.mp3".into(),
            profile: "balanced".into(),
            rating: None,
            status: DiscoveryStatus::Promoted,
            created_at: "2026-11-25 20:00:00".into(),
            exclude_from_core_taste: false,
            reason: None,
            culture_bucket: None,
            pack_slug: None,
        };

        let outcome =
            maybe_enqueue_for_promoted_discovery_in(&db, &ctx.user_id, &folder_id, &track)
                .await
                .unwrap();
        assert!(matches!(outcome, ArchivalUpgradeOutcome::Enqueued { .. }));
    }

    #[test]
    fn pick_lossless_group_rejects_empty_unknown_and_mixed_groups() {
        let mut empty_quality_item = item_on("slskd", "p1", "Wake Up", "wake");
        empty_quality_item.quality = String::new();
        let mut empty_group = group("p1", vec![empty_quality_item], 0.99);
        empty_group.quality = String::new();

        let mut tape_item = item_on("slskd", "p2", "Wake Up", "wake.tape");
        tape_item.quality = "tape".into();
        tape_item.facts.extension = Some("tape".into());
        let mut tape_group = group("p2", vec![tape_item], 0.98);
        tape_group.quality = "tape".into();

        // Mixed group: 1 FLAC + 1 MP3 even though group quality says FLAC
        let flac_item = item_on("slskd", "p3", "Wake Up", "01.flac");
        let mut mp3_item = item_on("slskd", "p3", "Bonus", "02.mp3");
        mp3_item.quality = "320kbps MP3".into();
        mp3_item.facts.extension = Some("mp3".into());
        let mixed_group = group("p3", vec![flac_item, mp3_item], 0.97);

        let no_items_group = group("p4", vec![], 0.99);

        assert!(pick_lossless_group(vec![
            empty_group,
            tape_group,
            mixed_group,
            no_items_group
        ])
        .is_none());

        let mut pure_flac = item_on("slskd", "p5", "Wake Up", "wake.flac");
        pure_flac.facts.extension = Some("flac".into());
        let pure_group = group("p5", vec![pure_flac], 0.91);
        let (picked, _) = pick_lossless_group(vec![pure_group]).expect("pure flac picked");
        assert_eq!(picked.source, "p5");
    }

    #[tokio::test]
    async fn reconcile_downloading_upgrades_transitions_to_completed_queued_and_failed() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());

        // 1. Track A: ledger job reaches Done -> upgrade Completed & fast_acquisitions updated to lossless.
        let acquisition = record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-a-old"),
                discovery_track_id: None,
                artist: "Artist A",
                title: "Track A",
                album: None,
                recording_mbid: Some("mbid-a"),
                backend_id: "fast-net",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(200),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();
        let up_a = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: Some(&acquisition.id),
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-a-old"),
                artist: "Artist A",
                title: "Track A",
                album: None,
                recording_mbid: Some("mbid-a"),
                original_codec: "opus",
                original_backend: "fast-net",
                original_duration_s: Some(200),
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();

        let job_a = "ledger-job-a".to_string();
        let slot_a = JobSlot {
            job: job_a.clone(),
            slot: 0,
        };
        ledger
            .create(
                NewJob {
                    id: job_a.clone(),
                    user: ctx.id(),
                    folder_id: folder_id.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Downloading,
                    search_id: None,
                    picked: vec![(0, item_on("slskd", "peer", "Track A", "a.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        let mut done_row = DownloadProgress::queued("t-a".into(), "peer".into(), "a.flac".into(), 10)
            .with_state(DownloadState::Imported)
            .with_job(slot_a.clone());
        done_row.index = Some(IndexState::Listed);
        ledger.record(JobEvent::Settled {
            state: JobState::Done,
            rows: vec![done_row],
            results: vec![(
                slot_a,
                SlotResult::Imported {
                    applied: vec![],
                    untagged: false,
                    listed: Some(vec![SongFacts {
                        song_id: "song-a-flac".into(),
                        title: "Track A".into(),
                        artist: Some("Artist A".into()),
                        album: None,
                        album_id: None,
                        year: None,
                        track: None,
                        duration_s: Some(200),
                        format: Some("flac".into()),
                        bitrate_kbps: Some(900),
                        size_bytes: Some(20_000_000),
                        path: Some("Artist A/Track A.flac".into()),
                        recording_mbid: None,
                        rating: 0,
                        starred: false,
                        starred_at: None,
                        play_count: 0,
                        folder: None,
                    }]),
                    replaced: vec![crate::ledger::Replacement {
                        existing: vec![],
                        outcome: ReplacementOutcome::Replaced,
                    }],
                    not_replaced: vec![],
                    slots: None,
                },
            )],
        });
        ledger.settled().await;

        ArchivalUpgradeRow::mark_status_in(
            &db,
            &up_a.id,
            ArchivalUpgradeStatus::Downloading,
            Some(&job_a),
            0,
            None,
        )
        .await
        .unwrap();

        // 2. Track B: ledger job Failed with attempts=0 -> returns to Queued with attempts=1.
        let up_b = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: None,
                artist: "Artist B",
                title: "Track B",
                album: None,
                recording_mbid: Some("mbid-b"),
                original_codec: "mp3",
                original_backend: "fast-net",
                original_duration_s: None,
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();
        let job_b = "ledger-job-b".to_string();
        let slot_b = JobSlot {
            job: job_b.clone(),
            slot: 0,
        };
        ledger
            .create(
                NewJob {
                    id: job_b.clone(),
                    user: ctx.id(),
                    folder_id: folder_id.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Downloading,
                    search_id: None,
                    picked: vec![(0, item_on("slskd", "peer", "Track B", "b.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        let fail_row = DownloadProgress::failed(
            "t-b".into(),
            "peer".into(),
            "b.flac".into(),
            Failure::new(
                FailureCode::TransferTimedOut,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                "Peer stalled",
            ),
        )
        .with_job(slot_b);
        ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![fail_row],
        });
        ledger.settled().await;
        ArchivalUpgradeRow::mark_status_in(
            &db,
            &up_b.id,
            ArchivalUpgradeStatus::Downloading,
            Some(&job_b),
            0,
            None,
        )
        .await
        .unwrap();

        // 3. Track C: ledger job Dismissed at attempts=2 -> hits MAX_UPGRADE_ATTEMPTS -> Failed.
        let up_c = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: None,
                artist: "Artist C",
                title: "Track C",
                album: None,
                recording_mbid: Some("mbid-c"),
                original_codec: "mp3",
                original_backend: "fast-net",
                original_duration_s: None,
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();
        let job_c = "ledger-job-c".to_string();
        let slot_c = JobSlot {
            job: job_c.clone(),
            slot: 0,
        };
        ledger
            .create(
                NewJob {
                    id: job_c.clone(),
                    user: ctx.id(),
                    folder_id: folder_id.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Downloading,
                    search_id: None,
                    picked: vec![(0, item_on("slskd", "peer", "Track C", "c.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        ledger.record(JobEvent::Dismiss(vec![slot_c]));
        ledger.settled().await;
        ArchivalUpgradeRow::mark_status_in(
            &db,
            &up_c.id,
            ArchivalUpgradeStatus::Downloading,
            Some(&job_c),
            MAX_UPGRADE_ATTEMPTS - 1,
            None,
        )
        .await
        .unwrap();

        let count = reconcile_downloading_upgrades_in(&db).await.unwrap();
        assert_eq!(count, 3);

        let a_after = ArchivalUpgradeRow::get_by_id_in(&db, &up_a.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&a_after.status),
            ArchivalUpgradeStatus::Completed
        );
        let fast_a = FastAcquisitionRow::find_matching_in(
            &db,
            &ctx.user_id,
            Some("song-a-flac"),
            None,
            "Artist A",
            "Track A",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(fast_a.codec, "flac");
        assert_eq!(fast_a.is_lossy, 0);

        let b_after = ArchivalUpgradeRow::get_by_id_in(&db, &up_b.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&b_after.status),
            ArchivalUpgradeStatus::Queued
        );
        assert_eq!(b_after.attempts, 1);
        assert_eq!(b_after.last_error.as_deref(), Some("Peer stalled"));

        let c_after = ArchivalUpgradeRow::get_by_id_in(&db, &up_c.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&c_after.status),
            ArchivalUpgradeStatus::Failed
        );
        assert_eq!(c_after.attempts, MAX_UPGRADE_ATTEMPTS);
    }

    #[tokio::test]
    async fn an_upgrade_whose_import_tries_again_by_itself_is_not_downloaded_again() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());
        let upgrade = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: None,
                artist: "Artist B",
                title: "Track B",
                album: None,
                recording_mbid: Some("mbid-b"),
                original_codec: "mp3",
                original_backend: "fast-net",
                original_duration_s: None,
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();
        let job = NewJob {
            id: "job-b".into(),
            user: ctx.id(),
            folder_id,
            wanted: DownloadQuery::new(vec![]),
            import_mode: ImportMode::Singleton,
            state: JobState::Downloading,
            search_id: None,
            picked: vec![(0, item_on("slskd", "peer", "Track B", "b.flac"))],
            kind: JobKind::Track,
            options: None,
        };
        ledger.create(job, None).await.unwrap();
        let downloading = ArchivalUpgradeStatus::Downloading;
        ArchivalUpgradeRow::mark_status_in(&db, &upgrade.id, downloading, Some("job-b"), 0, None)
            .await
            .unwrap();
        let refused = Failure::new(
            FailureCode::ImportLookupFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "Lookup failed in MusicBrainz: too many 503 error responses",
        );

        for (tries_again_at, reconciled) in [(Some(4_102_444_800), 0), (None, 1)] {
            let slot = JobSlot {
                job: "job-b".into(),
                slot: 0,
            };
            let row = DownloadProgress::failed(
                "t-b".into(),
                "peer".into(),
                "b.flac".into(),
                refused.clone(),
            );
            ledger.record(JobEvent::Slots {
                state: JobState::NeedsDecision,
                rows: vec![DownloadProgress {
                    tries_again_at,
                    ..row.with_job(slot)
                }],
            });
            ledger.settled().await;
            let count = reconcile_downloading_upgrades_in(&db).await.unwrap();
            assert_eq!(count, reconciled, "{tries_again_at:?}");
        }
    }

    #[tokio::test]
    async fn upgrading_one_release_leaves_another_lossy_and_eligible() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let request = |album: &str| TriggerArchivalUpgradeRequest {
            navidrome_song_id: Some(album.into()),
            discovery_track_id: None,
            artist: "Artist".into(),
            title: "Song".into(),
            album: Some(album.into()),
            recording_mbid: Some("shared-recording".into()),
            folder_id: Some(folder_id.clone()),
            codec: None,
            duration_s: Some(240),
            trigger_reason: "keep".into(),
        };
        let mut acquisitions = Vec::new();
        for album in ["Original", "Anthology"] {
            acquisitions.push(
                record_fast_acquisition_in(
                    &db,
                    NewFastAcquisition {
                        user_id: &ctx.user_id,
                        folder_id: &folder_id,
                        navidrome_song_id: Some(album),
                        discovery_track_id: None,
                        artist: "Artist",
                        title: "Song",
                        album: Some(album),
                        recording_mbid: Some("shared-recording"),
                        backend_id: "fast-net",
                        codec: "mp3",
                        is_lossy: true,
                        duration_s: Some(240),
                        imported_as_is: false,
                    },
                )
                .await
                .unwrap(),
            );
        }
        let ArchivalUpgradeOutcome::Enqueued { job } =
            enqueue_on_keep_in(&db, &ctx, &request("Original"))
                .await
                .unwrap()
        else {
            panic!("expected an upgrade for Original")
        };
        let up = ArchivalUpgradeRow::get_by_id_in(&db, &job.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(up.fast_acquisition_id.as_ref(), Some(&acquisitions[0].id));
        finalize_completed_upgrade(
            &db,
            &up,
            ArchivalTrackContext::default(),
            None,
            None,
            None,
            None,
            Some("new-song".into()),
            Some("flac".into()),
        )
        .await
        .unwrap();
        let original = FastAcquisitionRow::find_matching_in(
            &db,
            &ctx.user_id,
            Some("new-song"),
            None,
            "Artist",
            "Song",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(original.id, acquisitions[0].id);
        assert_eq!(original.codec, "flac");
        assert_eq!(original.is_lossy, 0);
        let sibling = FastAcquisitionRow::find_matching_in(
            &db,
            &ctx.user_id,
            Some("Anthology"),
            None,
            "Artist",
            "Song",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(sibling.id, acquisitions[1].id);
        assert_eq!(sibling.codec, "mp3");
        assert_eq!(sibling.is_lossy, 1);
        assert_eq!(sibling.navidrome_song_id.as_deref(), Some("Anthology"));
        assert!(matches!(
            enqueue_on_keep_in(&db, &ctx, &request("Anthology"))
                .await
                .unwrap(),
            ArchivalUpgradeOutcome::Enqueued { .. }
        ));

        // Ambiguous legacy records must never be treated as the latest acquisition.
        sqlx::query("UPDATE fast_acquisitions SET navidrome_song_id = NULL")
            .execute(&db)
            .await
            .unwrap();
        assert!(FastAcquisitionRow::find_matching_in(
            &db,
            &ctx.user_id,
            Some("other"),
            None,
            "Artist",
            "Song"
        )
        .await
        .unwrap()
        .is_none());
    }

    #[tokio::test]
    async fn legacy_acquisition_needs_matching_folder_and_release_evidence() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let legacy = record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: None,
                discovery_track_id: None,
                artist: "Artist",
                title: "Song",
                album: Some("Original"),
                recording_mbid: Some("recording"),
                backend_id: "fast-net",
                codec: "mp3",
                is_lossy: true,
                duration_s: Some(240),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();
        let mut req = TriggerArchivalUpgradeRequest {
            navidrome_song_id: Some("indexed-song".into()),
            discovery_track_id: None,
            artist: "Artist".into(),
            title: "Song".into(),
            album: Some("Original".into()),
            recording_mbid: Some("recording".into()),
            folder_id: None,
            codec: None,
            duration_s: Some(240),
            trigger_reason: "keep".into(),
        };
        assert_eq!(
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap(),
            ArchivalUpgradeOutcome::NotFastAcquired
        );
        req.folder_id = Some(folder_id);
        req.album = None;
        assert_eq!(
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap(),
            ArchivalUpgradeOutcome::NotFastAcquired
        );
        req.album = Some("Anthology".into());
        assert_eq!(
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap(),
            ArchivalUpgradeOutcome::SkippedUnmatched
        );
        req.album = Some("Original".into());
        let ArchivalUpgradeOutcome::Enqueued { job } =
            enqueue_on_keep_in(&db, &ctx, &req).await.unwrap()
        else {
            panic!("expected unique legacy match");
        };
        let row = ArchivalUpgradeRow::get_by_id_in(&db, &job.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.fast_acquisition_id, Some(legacy.id));
    }

    #[tokio::test]
    async fn worker_ignores_lossy_candidates_and_enqueues_flac_replacement() {
        use crate::test_navidrome::{NavidromeFor, NavidromeStub};

        let db = test_db::migrated().await;
        let (ctx, folder_id, dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());

        let acquisition = record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-99"),
                discovery_track_id: None,
                artist: "Kowloon",
                title: "Wake Up",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-kowloon-99"),
                backend_id: "fast-net",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(263),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let enqueued = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-99".into()),
                discovery_track_id: None,
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: Some("Come Over".into()),
                recording_mbid: None,
                folder_id: Some(folder_id),
                codec: None,
                duration_s: None,
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap();
        let upgrade_id = match enqueued {
            ArchivalUpgradeOutcome::Enqueued { job } => {
                assert_eq!(job.original_duration_s, Some(263));
                job.id
            }
            other => panic!("unexpected {other:?}"),
        };

        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend_id = stub.id();
        let mut lossy_item = item_on(backend_id, "peer_mp3", "Wake Up", "mp3/wake.mp3");
        lossy_item.quality = "320kbps MP3".into();
        let mut lossy_group = group("peer_mp3", vec![lossy_item], 0.99);
        lossy_group.quality = "320kbps MP3".into();

        let flac_item = item_on(backend_id, "peer_flac", "Wake Up", "flac/wake.flac");
        let flac_group = group("peer_flac", vec![flac_item], 0.92);

        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![lossy_group, flac_group],
        ))]);
        let backends = StubBackends::default().with(backend_id, stub.clone());

        let navi = NavidromeStub::start();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("Wake Up.opus"), b"lossy").unwrap();
        let song = format!(
            r#"[{{"id":"song-99","libraryId":1,"libraryPath":"{}","path":"Wake Up.opus","title":"Wake Up","album":"Come Over","artist":"Kowloon","albumArtist":"Kowloon","size":5,"suffix":"opus","missing":false,"updatedAt":"2026-11-15T10:01:30Z"}}]"#,
            root.display()
        );
        navi.answer_when("/api/song", "id=song-99", 200, &song);
        navi.answer("/api/song/song-99/playlists", &["[]"]);
        let navidrome = NavidromeFor(Ok(navi.client()));
        let tick = process_next_upgrade_with_deps_in(
            &db,
            &ledger,
            &backends,
            Some(&navidrome),
            None,
            backend_id,
        )
        .await
        .unwrap();
        match tick {
            WorkerTickOutcome::Enqueued {
                upgrade_id: got_id, ..
            } => assert_eq!(got_id, upgrade_id),
            other => panic!("expected Enqueued, got {other:?}"),
        }

        // Verify the archival search ran with Background priority and populated Track.duration!
        let specs = stub.specs();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].priority, SearchPriority::Background);
        assert_eq!(specs[0].tracks.len(), 1);
        assert_eq!(specs[0].tracks[0].duration.as_deref(), Some("4:23"));
        assert_eq!(specs[0].tracks[0].duration_secs(), Some(263));

        let stored = ArchivalUpgradeRow::get_by_id_in(&db, &upgrade_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&stored.status),
            ArchivalUpgradeStatus::Downloading
        );
        assert_eq!(stored.fast_acquisition_id, Some(acquisition.id));
        let policy: String = sqlx::query_scalar("SELECT transfer_policy FROM jobs WHERE id = ?")
            .bind(stored.job_id.unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
        let rule = serde_json::from_str::<crate::ledger::TransferPolicy>(&policy).unwrap();
        let DuplicateRule::Archival(target) = rule.duplicates else {
            panic!("missing target")
        };
        assert_eq!(target.original.song_id, "song-99");
        assert_eq!(target.original.path, root.join("Wake Up.opus"));
        assert_eq!(target.recording_mbid, "mbid-kowloon-99");
    }

    #[tokio::test]
    async fn tracks_without_recording_mbid_or_imported_as_is_are_skipped_for_archival_upgrade() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;

        // 1. Track without recording_mbid (e.g., bootleg / unreleased live cut) -> skipped.
        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-bootleg"),
                discovery_track_id: None,
                artist: "Radiohead",
                title: "Creep (Live Acoustic Bootleg)",
                album: None,
                recording_mbid: None,
                backend_id: "fast-net",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(310),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let no_mbid = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-bootleg".into()),
                discovery_track_id: None,
                artist: "Radiohead".into(),
                title: "Creep (Live Acoustic Bootleg)".into(),
                album: None,
                recording_mbid: None,
                folder_id: Some(folder_id.clone()),
                codec: None,
                duration_s: Some(310),
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(no_mbid, ArchivalUpgradeOutcome::SkippedUnmatched);

        // 2. Track imported AsIs (even if request passes an mbid) -> skipped.
        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-asis"),
                discovery_track_id: None,
                artist: "Daft Punk",
                title: "One More Time (DJ Edit)",
                album: None,
                recording_mbid: Some("mbid-studio"),
                backend_id: "fast-net",
                codec: "mp3",
                is_lossy: true,
                duration_s: Some(420),
                imported_as_is: true,
            },
        )
        .await
        .unwrap();

        let as_is = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-asis".into()),
                discovery_track_id: None,
                artist: "Daft Punk".into(),
                title: "One More Time (DJ Edit)".into(),
                album: None,
                recording_mbid: Some("mbid-studio".into()),
                folder_id: Some(folder_id),
                codec: None,
                duration_s: Some(420),
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(as_is, ArchivalUpgradeOutcome::SkippedUnmatched);

        assert!(ArchivalUpgradeRow::list_for_user_in(&db, &ctx.user_id, 10)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn reconcile_marks_blocked_replacement_as_failed_instead_of_completed() {
        use crate::ledger::Replacement;

        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());

        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-kept-old"),
                discovery_track_id: None,
                artist: "Artist K",
                title: "Track K",
                album: Some("Album K"),
                recording_mbid: Some("mbid-k"),
                backend_id: "fast-net",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(210),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let up = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-kept-old"),
                artist: "Artist K",
                title: "Track K",
                album: Some("Album K"),
                recording_mbid: Some("mbid-k"),
                original_codec: "opus",
                original_backend: "fast-net",
                original_duration_s: Some(210),
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();

        let job_id = "ledger-job-kept".to_string();
        let slot = JobSlot {
            job: job_id.clone(),
            slot: 0,
        };
        ledger
            .create(
                NewJob {
                    id: job_id.clone(),
                    user: ctx.id(),
                    folder_id: folder_id.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Downloading,
                    search_id: None,
                    picked: vec![(0, item_on("slskd", "peer", "Track K", "k.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();

        let mut done_row = DownloadProgress::queued("t-k".into(), "peer".into(), "k.flac".into(), 10)
            .with_state(DownloadState::Imported)
            .with_job(slot.clone());
        done_row.index = Some(IndexState::Listed);
        ledger.record(JobEvent::Settled {
            state: JobState::Done,
            rows: vec![done_row],
            results: vec![(
                slot,
                SlotResult::Imported {
                    applied: vec![ImportedItem {
                        path: "Artist K/Album K/Track K.flac".into(),
                        recording_mbid: Some("mbid-k".into()),
                        artist: "Artist K".into(),
                        title: "Track K".into(),
                        album: "Album K".into(),
                        beets_id: None,
                        release_mbid: None,
                        match_per_mille: None,
                    }],
                    untagged: false,
                    listed: Some(vec![SongFacts {
                        song_id: "song-k-flac".into(),
                        title: "Track K".into(),
                        artist: Some("Artist K".into()),
                        album: Some("Album K".into()),
                        album_id: None,
                        year: None,
                        track: None,
                        duration_s: Some(210),
                        format: Some("flac".into()),
                        bitrate_kbps: Some(900),
                        size_bytes: Some(20_000_000),
                        path: Some("Artist K/Album K/Track K.flac".into()),
                        recording_mbid: Some("mbid-k".into()),
                        rating: 0,
                        starred: false,
                        starred_at: None,
                        play_count: 0,
                        folder: None,
                    }]),
                    replaced: vec![Replacement {
                        existing: vec![ImportedItem {
                            path: "Artist K/Album K/Track K.opus".into(),
                            recording_mbid: Some("mbid-k".into()),
                            artist: "Artist K".into(),
                            title: "Track K".into(),
                            album: "Album K".into(),
                            beets_id: None,
                            release_mbid: None,
                            match_per_mille: None,
                        }],
                        outcome: ReplacementOutcome::Kept {
                            failure: Failure::new(
                                FailureCode::DeleteBlockedByOtherUser,
                                Stage::Delete,
                                RetryAdvice::NeedsUser,
                                "Another listener rated this track or has it in their favorites or a playlist",
                            ),
                        },
                    }],
                    not_replaced: vec![],
                    slots: None,
                },
            )],
        });
        ledger.settled().await;

        ArchivalUpgradeRow::mark_status_in(
            &db,
            &up.id,
            ArchivalUpgradeStatus::Downloading,
            Some(&job_id),
            0,
            None,
        )
        .await
        .unwrap();

        let count = reconcile_downloading_upgrades_in(&db).await.unwrap();
        assert_eq!(count, 1);

        let after = ArchivalUpgradeRow::get_by_id_in(&db, &up.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&after.status),
            ArchivalUpgradeStatus::Failed,
            "blocked replacement must not be reported as Completed"
        );
        assert!(
            after
                .last_error
                .as_deref()
                .is_some_and(|m| m.contains("kept by delete guard")),
            "expected delete guard explanation, got {:?}",
            after.last_error
        );

        // fast_acquisitions must remain lossy since the old file was kept.
        let fast = FastAcquisitionRow::find_matching_in(
            &db,
            &ctx.user_id,
            Some("song-kept-old"),
            None,
            "Artist K",
            "Track K",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(fast.codec, "opus");
        assert_eq!(fast.is_lossy, 1);
    }

    #[tokio::test]
    async fn reconcile_does_not_requeue_download_on_stage_index_failure() {
        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());

        let up = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-idx-old"),
                artist: "Artist I",
                title: "Track I",
                album: Some("Album I"),
                recording_mbid: Some("mbid-i"),
                original_codec: "opus",
                original_backend: "fast-net",
                original_duration_s: Some(190),
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();

        let job_id = "ledger-job-index-fail".to_string();
        let slot = JobSlot {
            job: job_id.clone(),
            slot: 0,
        };
        ledger
            .create(
                NewJob {
                    id: job_id.clone(),
                    user: ctx.id(),
                    folder_id: folder_id.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Indexing,
                    search_id: None,
                    picked: vec![(0, item_on("slskd", "peer", "Track I", "i.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();

        let mut idx_fail_row =
            DownloadProgress::queued("t-i".into(), "peer".into(), "i.flac".into(), 10)
                .with_state(DownloadState::Imported)
                .with_job(slot.clone());
        idx_fail_row.index = Some(IndexState::Failed(Failure::new(
            FailureCode::ScanFailed,
            Stage::Index,
            RetryAdvice::SameSourceLater,
            "Navidrome's scan failed: database is locked",
        )));
        ledger.record(JobEvent::Settled {
            state: JobState::Failed,
            rows: vec![idx_fail_row],
            results: vec![(
                slot,
                SlotResult::Imported {
                    applied: vec![ImportedItem {
                        path: "Artist I/Album I/Track I.flac".into(),
                        recording_mbid: Some("mbid-i".into()),
                        artist: "Artist I".into(),
                        title: "Track I".into(),
                        album: "Album I".into(),
                        beets_id: None,
                        release_mbid: None,
                        match_per_mille: None,
                    }],
                    untagged: false,
                    listed: None,
                    replaced: vec![crate::ledger::Replacement {
                        existing: vec![],
                        outcome: ReplacementOutcome::Replaced,
                    }],
                    not_replaced: vec![],
                    slots: None,
                },
            )],
        });
        ledger.settled().await;

        ArchivalUpgradeRow::mark_status_in(
            &db,
            &up.id,
            ArchivalUpgradeStatus::Downloading,
            Some(&job_id),
            0,
            None,
        )
        .await
        .unwrap();

        let count = reconcile_downloading_upgrades_in(&db).await.unwrap();
        assert_eq!(count, 1);

        let after = ArchivalUpgradeRow::get_by_id_in(&db, &up.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&after.status),
            ArchivalUpgradeStatus::Failed,
            "Stage::Index failure must NOT re-queue for audio re-download"
        );
        assert_eq!(after.attempts, 0);
        assert!(
            after
                .last_error
                .as_deref()
                .is_some_and(|m| m.contains("not re-downloading audio")),
            "expected non-redownload explanation, got {:?}",
            after.last_error
        );
    }

    #[tokio::test]
    async fn archival_upgrade_preserves_navidrome_annotations_and_album_membership() {
        use crate::core::jobs::runner::Acquire;
        use crate::test_navidrome::{
            native_playlist, playlist_rows, user_body, NavidromeFor, NavidromeStub,
        };

        let db = test_db::migrated().await;
        let (ctx, folder_id, dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());
        let (acq, effects) = Acquire::for_test(db.clone());

        // Set up an existing 2-track album on disk: 01 Intro.flac + 05 Wake Up.opus
        let album_dir = dir.path().join("Kowloon/Come Over");
        std::fs::create_dir_all(&album_dir).unwrap();
        std::fs::write(album_dir.join("01 Intro.flac"), b"intro-audio").unwrap();
        std::fs::write(album_dir.join("05 Wake Up.opus"), b"lossy-wake-up").unwrap();
        let root_str = std::fs::canonicalize(dir.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        // The opus file was a pick once, and Navidrome gave it another id after the keep of one.
        sqlx::query(
            "INSERT INTO discovery_tracks
             (id, song_id, title, artist, album, path, folder_id, profile, status, promoted_path)
             VALUES ('pick', 'song-old-opus', 'Wake Up', 'Kowloon', 'Come Over', '/staged', ?1,
                     'Balanced', 'Promoted', ?2),
                    ('pick-old-id', 'staged-wake-up', 'Wake Up', 'Kowloon', 'Come Over', '/staged',
                     ?1, 'Balanced', 'Promoted', ?2)",
        )
        .bind(&folder_id)
        .bind(album_dir.join("05 Wake Up.opus").to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();

        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-old-opus"),
                discovery_track_id: None,
                artist: "Kowloon",
                title: "Wake Up",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-wake-up"),
                backend_id: "fast-net",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(263),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let enqueued = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-old-opus".into()),
                discovery_track_id: None,
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: Some("Come Over".into()),
                recording_mbid: Some("mbid-wake-up".into()),
                folder_id: Some(folder_id.clone()),
                codec: None,
                duration_s: None,
                trigger_reason: "keep".into(),
            },
        )
        .await
        .unwrap();
        let upgrade_id = match enqueued {
            ArchivalUpgradeOutcome::Enqueued { job } => job.id,
            other => panic!("unexpected {other:?}"),
        };

        // Stub Navidrome returning the old opus song (rated 5, starred, in two static playlists,
        // and part of 2-track album al-1).
        let navi = NavidromeStub::start();
        let old_song_json = format!(
            r#"[{{"id":"song-old-opus","libraryId":1,"libraryPath":"{root_str}","path":"Kowloon/Come Over/05 Wake Up.opus","title":"Wake Up","album":"Come Over","artist":"Kowloon","albumArtist":"Kowloon","albumId":"al-1","trackNumber":5,"year":2021,"size":13,"suffix":"opus","missing":false,"rating":5,"starred":true,"updatedAt":"2026-11-15T10:01:30Z"}}]"#
        );
        navi.answer_when("/api/song", "id=song-old-opus", 200, &old_song_json);
        navi.answer(
            "/api/song/song-old-opus/playlists",
            &[r#"[{"id":"pl-1","name":"Favorites","ownerName":"alice","public":false,"rules":null},
                  {"id":"pl-2","name":"Party","ownerName":"alice","public":false,"rules":null}]"#],
        );
        navi.answer(
            "/rest/getAlbum",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"album":{"id":"al-1","name":"Come Over","song":[{"id":"song-intro","title":"Intro"},{"id":"song-old-opus","title":"Wake Up"}]}}}"#],
        );

        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend_id = stub.id();
        let flac_item = item_on(backend_id, "peer_flac", "Wake Up", "flac/wake.flac");
        let flac_group = group("peer_flac", vec![flac_item], 0.95);
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![flac_group],
        ))]);
        let backends = StubBackends::default().with(backend_id, stub.clone());
        let navidrome = NavidromeFor(Ok(navi.client()));

        // Phase 1: worker snapshots context and starts download.
        let tick = process_next_upgrade_with_deps_in(
            &db,
            &ledger,
            &backends,
            Some(&navidrome),
            Some(&acq.queue),
            backend_id,
        )
        .await
        .unwrap();
        let ledger_job_id = match tick {
            WorkerTickOutcome::Enqueued { job_id, .. } => job_id,
            other => panic!("expected Enqueued, got {other:?}"),
        };

        // Simulate beets singleton import writing `Wake Up.flac` and delete_guard removing `05 Wake Up.opus`.
        std::fs::remove_file(album_dir.join("05 Wake Up.opus")).unwrap();
        std::fs::write(album_dir.join("Wake Up.flac"), b"lossless-flac-bytes").unwrap();

        let slot = JobSlot {
            job: ledger_job_id.clone(),
            slot: 0,
        };
        let mut done_row =
            DownloadProgress::queued("t-w".into(), "peer_flac".into(), "flac/wake.flac".into(), 19)
                .with_state(DownloadState::Imported)
                .with_job(slot.clone());
        done_row.index = Some(IndexState::Listed);
        ledger.record(JobEvent::Settled {
            state: JobState::Done,
            rows: vec![done_row],
            results: vec![(
                slot,
                SlotResult::Imported {
                    applied: vec![ImportedItem {
                        path: "Kowloon/Come Over/Wake Up.flac".into(),
                        recording_mbid: Some("mbid-wake-up".into()),
                        artist: "Kowloon".into(),
                        title: "Wake Up".into(),
                        album: "Come Over".into(),
                        beets_id: None,
                        release_mbid: None,
                        match_per_mille: None,
                    }],
                    untagged: false,
                    listed: Some(vec![SongFacts {
                        song_id: "song-new-flac".into(),
                        title: "Wake Up".into(),
                        artist: Some("Kowloon".into()),
                        album: Some("Come Over".into()),
                        album_id: Some("al-1".into()),
                        year: Some(2021),
                        track: None,
                        duration_s: Some(263),
                        format: Some("flac".into()),
                        bitrate_kbps: Some(950),
                        size_bytes: Some(19),
                        path: Some("Kowloon/Come Over/Wake Up.flac".into()),
                        recording_mbid: Some("mbid-wake-up".into()),
                        rating: 0,
                        starred: false,
                        starred_at: None,
                        play_count: 0,
                        folder: None,
                    }]),
                    replaced: vec![crate::ledger::Replacement {
                        existing: vec![ImportedItem {
                            path: "Kowloon/Come Over/05 Wake Up.opus".into(),
                            recording_mbid: Some("mbid-wake-up".into()),
                            artist: "Kowloon".into(),
                            title: "Wake Up".into(),
                            album: "Come Over".into(),
                            beets_id: None,
                            release_mbid: None,
                            match_per_mille: None,
                        }],
                        outcome: ReplacementOutcome::Replaced,
                    }],
                    not_replaced: vec![],
                    slots: None,
                },
            )],
        });
        ledger.settled().await;

        // Stub Navidrome for post-move scan + playlist/rating/star restoration.
        navi.answer("/rest/getUser", &[&user_body(true)]);
        navi.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-15T10:02:00Z","elapsedTime":1000000000}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-15T10:03:00Z","elapsedTime":1000000000}}}"#,
            ],
        );
        let moved_song_json = format!(
            r#"[{{"id":"song-new-flac-moved","libraryId":1,"mbzRecordingID":"mbid-wake-up","libraryPath":"{root_str}","path":"Kowloon/Come Over/05 Wake Up.flac","title":"Wake Up","album":"Come Over","artist":"Kowloon","albumArtist":"Kowloon","albumId":"al-1","trackNumber":5,"year":2021,"size":19,"suffix":"flac","missing":false,"rating":0,"starred":false,"updatedAt":"2026-11-15T10:03:00Z"}}]"#
        );
        navi.answer("/api/song", &[&moved_song_json]);
        navi.answer(
            "/api/playlist/pl-1",
            &[&crate::test_navidrome::native_playlist(
                "pl-1",
                "Favorites",
                1,
                false,
                None,
            )],
        );
        navi.answer(
            "/api/playlist/pl-1/tracks",
            &[
                r#"[{"id":"1","mediaFileId":"song-old-opus","libraryId":1,"libraryPath":"/m","path":"Kowloon/Come Over/05 Wake Up.opus","title":"Wake Up","artist":"Kowloon","album":"Come Over","albumArtist":"Kowloon","size":10,"missing":false,"updatedAt":"2026-11-15T10:02:00Z"}]"#,
                r#"[{"id":"1","mediaFileId":"song-new-flac-moved","libraryId":1,"libraryPath":"/m","path":"Kowloon/Come Over/05 Wake Up.flac","title":"Wake Up","artist":"Kowloon","album":"Come Over","albumArtist":"Kowloon","size":19,"missing":false,"updatedAt":"2026-11-15T10:03:00Z"}]"#,
            ],
        );

        // A second playlist contains an unrelated unavailable song. Once it's back,
        // the listener has also reordered the list and added a new track.
        navi.answer(
            "/api/playlist/pl-2/tracks",
            &[
                &playlist_rows(&[
                    (1, "song-old-opus", "Wake Up", true),
                    (2, "other", "Other", true),
                ]),
                &playlist_rows(&[
                    (1, "added", "Added", false),
                    (2, "other", "Other", false),
                    (3, "song-old-opus", "Wake Up", true),
                ]),
                &playlist_rows(&[
                    (1, "added", "Added", false),
                    (2, "other", "Other", false),
                    (3, "song-new-flac-moved", "Wake Up", false),
                ]),
            ],
        );
        navi.answer(
            "/api/playlist/pl-2",
            &[&native_playlist("pl-2", "Party", 3, false, None)],
        );

        let reconciled =
            reconcile_downloading_upgrades_with_deps_in(&db, Some(&navidrome), Some(&acq.queue))
                .await
                .unwrap();
        assert_eq!(reconciled, 0);
        assert_eq!(navi.posted("/rest/createPlaylist").len(), 1);
        let pending = load_track_context_in(&db, &upgrade_id).await.unwrap();
        assert_eq!(pending.pending_playlists.unwrap().playlist_ids, ["pl-2"]);
        assert!(pending.annotations.is_none());
        assert_eq!(
            ArchivalUpgradeRow::count_downloading_in(&db).await.unwrap(),
            0
        );

        // The ledger job has expired. A different Navidrome ID at the same path
        // must not redirect the pending update or enqueue another download.
        sqlx::query("UPDATE archival_upgrade_jobs SET job_id = NULL WHERE id = ?")
            .bind(&upgrade_id)
            .execute(&db)
            .await
            .unwrap();
        let different = moved_song_json.replace("song-new-flac-moved", "another-song");
        navi.answer("/api/song", &[&different, &moved_song_json]);
        let deferred = reconcile_downloading_upgrades_with_deps_in(&db, Some(&navidrome), None)
            .await
            .unwrap();
        assert_eq!(deferred, 0);
        assert_eq!(navi.posted("/rest/createPlaylist").len(), 1);

        let reconciled =
            reconcile_downloading_upgrades_with_deps_in(&db, Some(&navidrome), Some(&acq.queue))
                .await
                .unwrap();
        assert_eq!(reconciled, 1);
        let writes = navi.posted("/rest/createPlaylist");
        assert_eq!(writes.len(), 2);
        assert_eq!(
            writes[1],
            "playlistId=pl-2&songId=added&songId=other&songId=song-new-flac-moved"
        );
        assert_eq!(navi.posted("/rest/setRating").len(), 1);
        assert_eq!(navi.posted("/rest/star").len(), 1);
        assert!(AppConfig::get_in(&db, &context_config_key(&upgrade_id))
            .await
            .unwrap()
            .is_none());

        // 1. Album tags were restored via modify_tags.
        let edits = effects.importer().tag_edits();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].2.album.as_deref(), Some("Come Over"));
        assert_eq!(edits[0].2.album_artist.as_deref(), Some("Kowloon"));
        assert_eq!(edits[0].2.track, Some(5));
        assert_eq!(edits[0].2.year, Some(2021));

        // 2. File was renamed back to `05 Wake Up.flac` and album dir registered in Album mode.
        assert!(!album_dir.join("Wake Up.flac").exists());
        assert!(album_dir.join("05 Wake Up.flac").exists());
        let batches = effects.importer().register_batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].2, ImportMode::Album);
        assert_eq!(
            batches[0].1,
            vec![std::fs::canonicalize(&album_dir).unwrap()]
        );

        // The kept picks are known at their new place.
        let kept: Vec<String> = sqlx::query_scalar("SELECT promoted_path FROM discovery_tracks")
            .fetch_all(&db)
            .await
            .unwrap();
        let new_place = album_dir.join("05 Wake Up.flac").to_str().unwrap().to_string();
        assert_eq!(kept, [new_place.clone(), new_place]);

        // 3. Navidrome rating, star, and playlist membership were restored onto the new song ID.
        let rating_posts = navi.posted("/rest/setRating");
        assert!(
            rating_posts
                .iter()
                .any(|body| body.contains("id=song-new-flac-moved") && body.contains("rating=5")),
            "expected setRating(5) on new song, got: {rating_posts:?}"
        );
        let star_posts = navi.posted("/rest/star");
        assert!(
            star_posts
                .iter()
                .any(|body| body.contains("id=song-new-flac-moved")),
            "expected star on new song, got: {star_posts:?}"
        );
        assert!(
            navi.asked()
                .iter()
                .any(|p| p == "/api/playlist/pl-1/tracks")
                && navi
                    .posted("/rest/createPlaylist")
                    .iter()
                    .any(|body| body.contains("playlistId=pl-1")
                        && body.contains("songId=song-new-flac-moved")),
            "expected in-place playlist replacement on pl-1 with song-new-flac-moved, got: {:?}",
            navi.posted("/rest/createPlaylist")
        );

        // 4. Upgrade marked Completed and fast_acquisitions marked lossless with new song_id.
        let after = ArchivalUpgradeRow::get_by_id_in(&db, &upgrade_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&after.status),
            ArchivalUpgradeStatus::Completed
        );
        let fast = FastAcquisitionRow::find_matching_in(
            &db,
            &ctx.user_id,
            Some("song-new-flac-moved"),
            None,
            "Kowloon",
            "Wake Up",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(fast.codec, "flac");
        assert_eq!(fast.is_lossy, 0);
    }

    /// Finishes the upgrade of a song that alice kept from the mix "polka" at `old`. The import put
    /// the FLAC at `imported`, and it stays at `new`; all are below her folder, stored as `home`.
    async fn finish_upgrade_of_kept_song(
        music: &Path,
        home: &Path,
        [old, imported, new]: [&str; 3],
        album_membership: Option<ArchivalAlbumMembership>,
    ) {
        use crate::core::discovery::test_support::{assert_polka_has, keep_from_polka};
        use crate::core::jobs::runner::Acquire;
        use crate::models::navidrome_library::NavidromeLibraryRow;
        use crate::test_navidrome::{user_body, NavidromeFor, NavidromeStub};

        let db = test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        sqlx::query("UPDATE folders SET path = ? WHERE id = ?")
            .bind(home.to_str().unwrap())
            .bind(&folder_id)
            .execute(&db)
            .await
            .unwrap();
        let root = music.to_str().unwrap().to_string();
        let library = NavidromeLibraryRow {
            library_id: 1,
            navidrome_path: root.clone(),
            local_path: root.clone(),
        };
        NavidromeLibraryRow::upsert_in(&db, &library).await.unwrap();
        let navi = NavidromeStub::start();
        keep_from_polka(&db, &navi, &folder_id, &home.join(old)).await;

        let up = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: "alice",
                folder_id: &folder_id,
                navidrome_song_id: Some("polka-opus"),
                artist: "Act",
                title: "Tune",
                album: Some("Album"),
                recording_mbid: Some("mbid-polka"),
                original_codec: "opus",
                original_backend: "fast-net",
                original_duration_s: Some(200),
                trigger_reason: "promote",
            },
        )
        .await
        .unwrap();
        let context = ArchivalTrackContext {
            album_membership,
            ..Default::default()
        };
        save_track_context_in(&db, &up.id, &context).await;

        let ledger = Ledger::start(db.clone());
        let slot = JobSlot {
            job: "polka-job".into(),
            slot: 0,
        };
        let job = NewJob {
            id: slot.job.clone(),
            user: UserId::new("alice"),
            folder_id: folder_id.clone(),
            wanted: DownloadQuery::new(vec![]),
            import_mode: ImportMode::Singleton,
            state: JobState::Downloading,
            search_id: None,
            picked: vec![(0, item_on("slskd", "peer", "Tune", "tune.flac"))],
            kind: JobKind::Track,
            options: None,
        };
        ledger.create(job, None).await.unwrap();
        let item = |path: &str| ImportedItem {
            path: path.into(),
            recording_mbid: Some("mbid-polka".into()),
            artist: "Act".into(),
            title: "Tune".into(),
            album: "Album".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let mut row = DownloadProgress::queued("t".into(), "peer".into(), "tune.flac".into(), 4)
            .with_state(DownloadState::Imported)
            .with_job(slot.clone());
        row.index = Some(IndexState::Listed);
        ledger.record(JobEvent::Settled {
            state: JobState::Done,
            rows: vec![row],
            results: vec![(
                slot.clone(),
                SlotResult::Imported {
                    applied: vec![item(imported)],
                    untagged: false,
                    listed: None,
                    replaced: vec![crate::ledger::Replacement {
                        existing: vec![item(old)],
                        outcome: ReplacementOutcome::Replaced,
                    }],
                    not_replaced: vec![],
                    slots: None,
                },
            )],
        });
        ledger.settled().await;
        let downloading = ArchivalUpgradeStatus::Downloading;
        ArchivalUpgradeRow::mark_status_in(&db, &up.id, downloading, Some(&slot.job), 0, None)
            .await
            .unwrap();

        let flac = music.join("alice").join(imported);
        std::fs::create_dir_all(flac.parent().unwrap()).unwrap();
        std::fs::write(&flac, b"flac").unwrap();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        let scans = ["00", "05"].map(|second| {
            format!(
                r#"{{"subsonic-response":{{"status":"ok","version":"1.16.1","scanStatus":{{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:{second}Z"}}}}}}"#
            )
        });
        navi.answer("/rest/getScanStatus", &scans.each_ref().map(String::as_str));
        let song = serde_json::json!([{
            "id": "polka-flac", "libraryId": 1, "libraryPath": root, "path": format!("alice/{new}"),
            "mbzRecordingID": "mbid-polka", "title": "Tune", "album": "Album", "artist": "Act",
            "albumArtist": "Act", "size": 4, "suffix": "flac", "missing": false,
            "updatedAt": "2026-11-14T21:00:05Z",
        }]);
        navi.answer("/api/song", &[&song.to_string()]);

        let of = NavidromeFor(Ok(navi.client()));
        let (acquire, _effects) = Acquire::for_test(db.clone());
        let finished =
            reconcile_downloading_upgrades_with_deps_in(&db, Some(&of), Some(&acquire.queue)).await;
        assert_eq!(finished.unwrap(), 1);
        let after = ArchivalUpgradeRow::get_by_id_in(&db, &up.id).await.unwrap().unwrap();
        assert_eq!(after.status, "completed", "{:?}", after.last_error);
        let known: String = sqlx::query_scalar("SELECT promoted_path FROM discovery_tracks")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(Path::new(&known), home.join(new));
        assert_polka_has(&db, &navi, &folder_id, &format!("alice/{new}")).await;
    }

    #[tokio::test]
    async fn a_kept_song_alone_in_its_album_stays_in_its_mix_after_the_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().canonicalize().unwrap();
        let places = ["Act/Tune.opus", "Act/Album/Tune.flac", "Act/Album/Tune.flac"];
        finish_upgrade_of_kept_song(&music, &music.join("alice"), places, None).await;
    }

    #[tokio::test]
    async fn a_kept_song_of_a_folder_stored_through_a_link_stays_in_its_mix_after_the_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (music, home) = (root.join("music"), root.join("home"));
        let album = music.join("alice/Act/Album");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("01 Intro.flac"), b"intro").unwrap();
        std::os::unix::fs::symlink(music.join("alice"), &home).unwrap();
        // The file is found at its real place before the upgrade.
        let membership = ArchivalAlbumMembership {
            album: "Album".into(),
            existing_path: Some(album.join("02 Tune.opus")),
            ..Default::default()
        };
        let places = ["Act/Album/02 Tune.opus", "Act/Album/Tune.flac", "Act/Album/02 Tune.flac"];
        finish_upgrade_of_kept_song(&music, &home, places, Some(membership)).await;
    }

    #[tokio::test]
    async fn playlist_retries_never_reinsert_a_removed_song_or_restart_the_download() {
        use crate::test_navidrome::{playlist_rows, NavidromeStub};

        let db = test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let row = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("old"),
                artist: "Kowloon",
                title: "Wake Up",
                album: None,
                recording_mbid: Some("mbid-wake-up"),
                original_codec: "opus",
                original_backend: "fast-net",
                original_duration_s: Some(263),
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();
        let stub = NavidromeStub::start();
        let client = stub.client();
        stub.answer(
            "/api/playlist/edited/tracks",
            &[&playlist_rows(&[(1, "other", "Other", false)])],
        );
        let pending = PendingPlaylists {
            source_id: "old".into(),
            target_id: "new".into(),
            target_path: "Wake Up.flac".into(),
            playlist_ids: vec!["edited".into()],
        };
        save_pending_playlists(&db, &row, &pending, 1)
            .await
            .unwrap();
        for attempt in 1..MAX_FINALIZE_RETRIES {
            let saved = load_track_context_in(&db, &row.id).await.unwrap();
            assert_eq!(saved.finalize_attempts, attempt);
            let outcome = finish_upgrade_playlists(
                &db,
                &row,
                Some(&client),
                saved.pending_playlists.unwrap(),
                saved.finalize_attempts,
            )
            .await
            .unwrap();
            if attempt + 1 == MAX_FINALIZE_RETRIES {
                assert_eq!(outcome, FinalizeOutcome::Failed);
            } else {
                assert_eq!(outcome, FinalizeOutcome::Deferred);
            }
        }
        assert!(stub.posted("/rest/updatePlaylist").is_empty());
        assert!(stub.posted("/rest/createPlaylist").is_empty());
        let after = ArchivalUpgradeRow::get_by_id_in(&db, &row.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.status, "failed");
        assert!(after.last_error.unwrap().contains("playlists"));
        assert_eq!(after.attempts, 0);
        assert_eq!(reconcile_downloading_upgrades_in(&db).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn preserve_album_membership_surfaces_register_in_place_batch_failure_and_recovers_tracks(
    ) {
        use crate::core::delete_guard::test_support::FakeNavidrome;
        use crate::core::delete_guard::Guard;
        use crate::import_queue::test_support::imported;
        use crate::import_queue::{ImportQueue, QueueDeps};
        use async_trait::async_trait;
        use shared::download::DownloadEvent;
        use shared::system::ImporterHealth;
        use soulbeet::{
            BeetsTrackInfo, DriverChoice, DuplicateRun, FailKind, ForgetOutcome, ImportResult,
            MusicImporter, PruneOutcome, Relocation,
        };
        use std::collections::HashSet;
        use std::sync::Mutex;

        struct FailingBatchImporter {
            forgets: Mutex<Vec<PathBuf>>,
            batch_calls: Mutex<Vec<(Vec<PathBuf>, ImportMode, RegisterDuplicates)>>,
            fallback_registers: Mutex<Vec<PathBuf>>,
            batch_outcome: ImportOutcome,
        }

        #[async_trait]
        impl MusicImporter for FailingBatchImporter {
            async fn import(
                &self,
                _sources: &[&Path],
                _target: &Path,
                _mode: ImportMode,
                _choice: &DriverChoice,
                _duplicates: DuplicateRun,
            ) -> ImportResult {
                imported()
            }
            async fn forget(&self, _library: &Path, file: &Path) -> ForgetOutcome {
                self.forgets.lock().unwrap().push(file.to_path_buf());
                ForgetOutcome::Removed
            }
            async fn relocate(&self, _library: &Path, _ids: &[u64]) -> Relocation {
                Relocation {
                    now: vec![],
                    failure: None,
                }
            }
            async fn relocate_file(&self, _library: &Path, _file: &Path) -> Relocation {
                Relocation {
                    now: vec![],
                    failure: None,
                }
            }
            fn refused(&self, issue: String) -> ImportResult {
                ImportResult {
                    outcome: ImportOutcome::Refused { issue },
                    ..imported()
                }
            }
            async fn register_in_place(&self, _library: &Path, file: &Path) -> RegisterOutcome {
                self.fallback_registers
                    .lock()
                    .unwrap()
                    .push(file.to_path_buf());
                RegisterOutcome::Registered
            }
            async fn register_in_place_batch(
                &self,
                sources: &[&Path],
                _library: &Path,
                mode: ImportMode,
                duplicates: RegisterDuplicates,
            ) -> ImportResult {
                self.batch_calls.lock().unwrap().push((
                    sources.iter().map(|p| p.to_path_buf()).collect(),
                    mode,
                    duplicates,
                ));
                ImportResult {
                    outcome: self.batch_outcome.clone(),
                    ..imported()
                }
            }
            async fn inspect_file(
                &self,
                _library: &Path,
                _file: &Path,
            ) -> Result<Option<BeetsTrackInfo>, String> {
                Ok(None)
            }
            async fn modify_tags(
                &self,
                _library: &Path,
                file: &Path,
                _edits: &TagEdits,
            ) -> Result<BeetsTrackInfo, Failure> {
                Ok(BeetsTrackInfo {
                    beets_id: 1,
                    path: file.to_path_buf(),
                    title: "Wake Up".into(),
                    artist: "Kowloon".into(),
                    album: "Come Over".into(),
                    album_artist: "Kowloon".into(),
                    year: Some(2021),
                    track: Some(5),
                    disc: Some(1),
                    genre: String::new(),
                    comments: String::new(),
                    recording_mbid: None,
                    release_mbid: None,
                })
            }
            async fn rematch_in_place(
                &self,
                _sources: &[&Path],
                _library: &Path,
                _mode: ImportMode,
                _choice: &DriverChoice,
                _pretend: bool,
            ) -> ImportResult {
                imported()
            }
            async fn prune(&self, _library: &Path) -> PruneOutcome {
                PruneOutcome::Pruned {
                    removed: 0,
                    kept: 0,
                }
            }
            async fn indexed_paths(&self, _library: &Path) -> Result<HashSet<PathBuf>, String> {
                Ok(HashSet::new())
            }
            fn health(&self) -> ImporterHealth {
                ImporterHealth::default()
            }
            async fn refresh_health(&self) -> ImporterHealth {
                ImporterHealth::default()
            }
            async fn health_stale(&self) -> bool {
                false
            }
        }

        struct LocalQueueDeps {
            db: SqlitePool,
            importer: Arc<FailingBatchImporter>,
            listeners: Arc<FakeNavidrome>,
        }

        #[async_trait]
        impl QueueDeps for LocalQueueDeps {
            async fn importer(&self) -> Result<Arc<dyn MusicImporter>, String> {
                Ok(self.importer.clone())
            }
            async fn emit(&self, _user: &UserId, _event: DownloadEvent) {}
            fn record(&self, _event: JobEvent) {}
            fn guard(&self) -> Guard<'_> {
                Guard::new(&self.db, self.listeners.as_ref(), None)
            }
        }

        let db = test_db::migrated().await;
        let (_ctx, _folder_id, dir) = seed_user_and_folder(&db).await;
        let folder_root = std::fs::canonicalize(dir.path()).unwrap();
        let album_dir = folder_root.join("Kowloon/Come Over");
        std::fs::create_dir_all(&album_dir).unwrap();
        std::fs::write(album_dir.join("01 Intro.flac"), b"intro").unwrap();
        std::fs::write(album_dir.join("Wake Up.flac"), b"upgraded-flac").unwrap();

        let importer = Arc::new(FailingBatchImporter {
            forgets: Mutex::new(Vec::new()),
            batch_calls: Mutex::new(Vec::new()),
            fallback_registers: Mutex::new(Vec::new()),
            batch_outcome: ImportOutcome::Failed {
                kind: FailKind::LibraryLocked,
                message: "sqlite database is locked".into(),
            },
        });
        let queue = ImportQueue::new(Arc::new(LocalQueueDeps {
            db,
            importer: importer.clone(),
            listeners: Arc::new(FakeNavidrome::default()),
        }));

        let imported_item = ImportedItem {
            path: "Kowloon/Come Over/Wake Up.flac".into(),
            recording_mbid: Some("mbid-wake".into()),
            artist: "Kowloon".into(),
            title: "Wake Up".into(),
            album: "Come Over".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let album_ctx = ArchivalAlbumMembership {
            album_id: "al-1".into(),
            album: "Come Over".into(),
            album_artist: "Kowloon".into(),
            track_number: Some(5),
            year: Some(2021),
            existing_path: Some(album_dir.join("05 Wake Up.opus")),
        };

        let err = preserve_album_membership(&queue, &folder_root, &imported_item, &album_ctx)
            .await
            .expect_err("register_in_place_batch failure must be surfaced, not discarded");

        assert_eq!(err.failure.code, FailureCode::ImportBeetsFailed);
        assert!(
            err.failure.message.contains("sqlite database is locked"),
            "error should report beets failure cause, got: {}",
            err.failure.message
        );
        assert_eq!(
            err.moved_path,
            Some(album_dir.join("05 Wake Up.flac")),
            "error must report moved_path when rename already succeeded"
        );

        let recovered = importer.fallback_registers.lock().unwrap().clone();
        assert_eq!(
            recovered,
            vec![
                album_dir.join("01 Intro.flac"),
                album_dir.join("05 Wake Up.flac"),
            ],
            "fallback per-file registration must restore every forgotten album track"
        );
        let calls = importer.batch_calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].2, RegisterDuplicates::KeepNoRemove);

        // Skipped(AlreadyInLibrary) must NOT be treated as success either: it must surface an
        // error and run per-file recovery so forgotten album tracks are restored.
        let skip_importer = Arc::new(FailingBatchImporter {
            forgets: Mutex::new(Vec::new()),
            batch_calls: Mutex::new(Vec::new()),
            fallback_registers: Mutex::new(Vec::new()),
            batch_outcome: ImportOutcome::Skipped(soulbeet::SkipReason::AlreadyInLibrary {
                existing: vec![],
            }),
        });
        let db2 = test_db::migrated().await;
        let skip_queue = ImportQueue::new(Arc::new(LocalQueueDeps {
            db: db2,
            importer: skip_importer.clone(),
            listeners: Arc::new(FakeNavidrome::default()),
        }));
        let skip_item = ImportedItem {
            path: "Kowloon/Come Over/05 Wake Up.flac".into(),
            ..imported_item
        };
        let skip_err = preserve_album_membership(&skip_queue, &folder_root, &skip_item, &album_ctx)
            .await
            .expect_err("Skipped(AlreadyInLibrary) must trigger recovery, not silently succeed");
        assert_eq!(skip_err.failure.code, FailureCode::ImportBeetsFailed);
        assert_eq!(
            skip_importer.fallback_registers.lock().unwrap().clone(),
            vec![
                album_dir.join("01 Intro.flac"),
                album_dir.join("05 Wake Up.flac"),
            ]
        );

        // When atomic_move_file fails (e.g. target album directory does not exist),
        // `imported_path` must remain registered in beets (never forgotten before move).
        let move_fail_importer = Arc::new(FailingBatchImporter {
            forgets: Mutex::new(Vec::new()),
            batch_calls: Mutex::new(Vec::new()),
            fallback_registers: Mutex::new(Vec::new()),
            batch_outcome: imported().outcome,
        });
        let db3 = test_db::migrated().await;
        let move_fail_queue = ImportQueue::new(Arc::new(LocalQueueDeps {
            db: db3,
            importer: move_fail_importer.clone(),
            listeners: Arc::new(FakeNavidrome::default()),
        }));
        let single_dir = folder_root.join("Kowloon/Single");
        std::fs::create_dir_all(&single_dir).unwrap();
        let single_file = single_dir.join("Wake Up.flac");
        std::fs::write(&single_file, b"upgraded-flac").unwrap();
        // A regular file occupying the target album directory path forces atomic_move_file to fail.
        let blocking_path = folder_root.join("Kowloon/NotADir");
        std::fs::write(&blocking_path, b"not-a-directory").unwrap();
        let move_fail_item = ImportedItem {
            path: "Kowloon/Single/Wake Up.flac".into(),
            ..skip_item
        };
        let blocked_album_ctx = ArchivalAlbumMembership {
            existing_path: Some(blocking_path.join("05 Wake Up.opus")),
            ..album_ctx
        };
        let moved_res = preserve_album_membership(
            &move_fail_queue,
            &folder_root,
            &move_fail_item,
            &blocked_album_ctx,
        )
        .await
        .expect("blocked album dir skips re-registration after failed move");
        assert_eq!(moved_res, None);
        assert!(single_file.exists());
        assert!(
            move_fail_importer.forgets.lock().unwrap().is_empty(),
            "imported_path must not be forgotten when atomic_move_file fails"
        );
    }

    #[tokio::test]
    async fn relocated_upgrade_waits_for_post_move_index_without_corrupting_stale_song_id() {
        use crate::core::jobs::runner::Acquire;
        use crate::test_navidrome::{user_body, NavidromeFor, NavidromeStub};

        let db = test_db::migrated().await;
        let (ctx, folder_id, dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());
        let (acq, _effects) = Acquire::for_test(db.clone());

        let album_dir = dir.path().join("Kowloon/Come Over");
        std::fs::create_dir_all(&album_dir).unwrap();
        std::fs::write(album_dir.join("01 Intro.flac"), b"intro-audio").unwrap();
        std::fs::write(album_dir.join("Wake Up.flac"), b"lossless-flac-bytes").unwrap();
        let root_str = std::fs::canonicalize(dir.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let canon_album_dir = std::fs::canonicalize(&album_dir).unwrap();

        let up = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-old-opus"),
                artist: "Kowloon",
                title: "Wake Up",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-wake-up"),
                original_codec: "opus",
                original_backend: "fast-net",
                original_duration_s: Some(263),
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();

        // Persist pre-upgrade context (annotations + album membership).
        save_track_context_in(
            &db,
            &up.id,
            &ArchivalTrackContext {
                annotations: Some(NavidromeAnnotationSnapshot {
                    source_song_id: "song-old-opus".into(),
                    rating: 5,
                    starred: true,
                    static_playlist_ids: vec!["pl-1".into()],
                }),
                album_membership: Some(ArchivalAlbumMembership {
                    album_id: "al-1".into(),
                    album: "Come Over".into(),
                    album_artist: "Kowloon".into(),
                    track_number: Some(5),
                    year: Some(2021),
                    existing_path: Some(canon_album_dir.join("05 Wake Up.opus")),
                }),
                ..Default::default()
            },
        )
        .await;

        let job_id = "ledger-job-reloc-wait".to_string();
        let slot = JobSlot {
            job: job_id.clone(),
            slot: 0,
        };
        ledger
            .create(
                NewJob {
                    id: job_id.clone(),
                    user: ctx.id(),
                    folder_id: folder_id.clone(),
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Downloading,
                    search_id: None,
                    picked: vec![(0, item_on("slskd", "peer", "Wake Up", "wake.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();

        let mut done_row =
            DownloadProgress::queued("t-rw".into(), "peer".into(), "wake.flac".into(), 19)
                .with_state(DownloadState::Imported)
                .with_job(slot.clone());
        done_row.index = Some(IndexState::Listed);
        ledger.record(JobEvent::Settled {
            state: JobState::Done,
            rows: vec![done_row],
            results: vec![(
                slot,
                SlotResult::Imported {
                    applied: vec![ImportedItem {
                        path: "Kowloon/Come Over/Wake Up.flac".into(),
                        recording_mbid: Some("mbid-wake-up".into()),
                        artist: "Kowloon".into(),
                        title: "Wake Up".into(),
                        album: "Come Over".into(),
                        beets_id: None,
                        release_mbid: None,
                        match_per_mille: None,
                    }],
                    untagged: false,
                    listed: Some(vec![SongFacts {
                        song_id: "song-stale-pre-move".into(),
                        title: "Wake Up".into(),
                        artist: Some("Kowloon".into()),
                        album: Some("Come Over".into()),
                        album_id: Some("al-1".into()),
                        year: Some(2021),
                        track: None,
                        duration_s: Some(263),
                        format: Some("flac".into()),
                        bitrate_kbps: Some(950),
                        size_bytes: Some(19),
                        path: Some("Kowloon/Come Over/Wake Up.flac".into()),
                        recording_mbid: Some("mbid-wake-up".into()),
                        rating: 0,
                        starred: false,
                        starred_at: None,
                        play_count: 0,
                        folder: None,
                    }]),
                    replaced: vec![crate::ledger::Replacement {
                        existing: vec![],
                        outcome: ReplacementOutcome::Replaced,
                    }],
                    not_replaced: vec![],
                    slots: None,
                },
            )],
        });
        ledger.settled().await;
        ArchivalUpgradeRow::mark_status_in(
            &db,
            &up.id,
            ArchivalUpgradeStatus::Downloading,
            Some(&job_id),
            0,
            None,
        )
        .await
        .unwrap();

        // Tick 1: Navidrome scan does NOT yet return the relocated `05 Wake Up.flac` path!
        let navi_unindexed = NavidromeStub::start();
        navi_unindexed.answer("/rest/getUser", &[&user_body(true)]);
        navi_unindexed.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-15T10:02:00Z","elapsedTime":1000000000}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-15T10:03:00Z","elapsedTime":1000000000}}}"#,
            ],
        );
        navi_unindexed.answer("/api/song", &["[]"]);
        let navidrome_1 = NavidromeFor(Ok(navi_unindexed.client()));

        let count_1 = reconcile_downloading_upgrades_with_deps_in(
            &db,
            Some(&navidrome_1),
            Some(&acq.queue),
        )
        .await
        .unwrap();
        assert_eq!(
            count_1, 0,
            "relocated upgrade must defer when post-move path is not indexed yet"
        );

        // Must NOT have applied annotations to the stale pre-move song ID!
        assert!(
            navi_unindexed.posted("/rest/setRating").is_empty(),
            "must never restore rating onto stale pre-move song ID"
        );
        assert!(
            navi_unindexed.posted("/rest/star").is_empty(),
            "must never restore star onto stale pre-move song ID"
        );
        assert!(
            navi_unindexed.posted("/rest/updatePlaylist").is_empty(),
            "must never update playlists with stale pre-move song ID"
        );

        // Must keep archival_context persisted and keep status in Downloading!
        let persisted_raw = AppConfig::get_in(&db, &context_config_key(&up.id))
            .await
            .unwrap();
        assert!(
            persisted_raw.is_some(),
            "archival_context must remain persisted while awaiting post-move index"
        );
        let ctx_after_1 = load_track_context_in(&db, &up.id).await.unwrap();
        assert_eq!(
            ctx_after_1.relocated_path,
            Some(canon_album_dir.join("05 Wake Up.flac"))
        );
        assert!(ctx_after_1.album_registered);
        assert_eq!(ctx_after_1.finalize_attempts, 1);

        let row_after_1 = ArchivalUpgradeRow::get_by_id_in(&db, &up.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&row_after_1.status),
            ArchivalUpgradeStatus::Downloading,
            "upgrade must stay in retryable Downloading state until post-move song ID is verified"
        );

        // Tick 2: Navidrome now indexes `05 Wake Up.flac` under `song-confirmed-post-move`!
        let navi_indexed = NavidromeStub::start();
        navi_indexed.answer("/rest/getUser", &[&user_body(true)]);
        navi_indexed.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-15T10:03:00Z","elapsedTime":1000000000}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":10,"lastScan":"2026-11-15T10:04:00Z","elapsedTime":1000000000}}}"#,
            ],
        );
        let moved_song_json = format!(
            r#"[{{"id":"song-confirmed-post-move","libraryId":1,"mbzRecordingID":"mbid-wake-up","libraryPath":"{root_str}","path":"Kowloon/Come Over/05 Wake Up.flac","title":"Wake Up","album":"Come Over","artist":"Kowloon","albumArtist":"Kowloon","albumId":"al-1","trackNumber":5,"year":2021,"size":19,"suffix":"flac","missing":false,"rating":0,"starred":false,"updatedAt":"2026-11-15T10:04:00Z"}}]"#
        );
        // A name search may find a different recording at exactly this path.
        // Even a single result cannot inherit the original's annotations.
        for recording in [Some("studio-version"), None] {
            let namesake = NavidromeStub::start();
            let mut rows: serde_json::Value = serde_json::from_str(&moved_song_json).unwrap();
            rows[0]["mbzRecordingID"] = serde_json::json!(recording);
            namesake.answer("/api/song", &["[]", &rows.to_string()]);
            let id = verified_upgrade_song(
                &db,
                &up,
                &namesake.client(),
                &canon_album_dir.join("05 Wake Up.flac"),
            )
            .await;
            assert!(id.is_none(), "accepted a namesake with ID {recording:?}");
        }
        // A second library reports the same size and relative path, sorted first by ID.
        let other_root = tempfile::tempdir().unwrap();
        let other_album = other_root.path().join("Kowloon/Come Over");
        std::fs::create_dir_all(&other_album).unwrap();
        std::fs::write(other_album.join("05 Wake Up.flac"), b"lossless-flac-bytes").unwrap();
        let other_song = moved_song_json
            .replace("song-confirmed-post-move", "another-song")
            .replace(&root_str, other_root.path().to_str().unwrap())
            .replace(r#""libraryId":1"#, r#""libraryId":2"#);
        let both = format!(
            "{},{}",
            other_song.trim_end_matches(']'),
            moved_song_json.trim_start_matches('[')
        );
        navi_indexed.answer("/api/song", &[&both]);
        navi_indexed.answer(
            "/api/playlist/pl-1",
            &[&crate::test_navidrome::native_playlist(
                "pl-1",
                "Favorites",
                1,
                false,
                None,
            )],
        );
        navi_indexed.answer(
            "/api/playlist/pl-1/tracks",
            &[
                r#"[{"id":"1","mediaFileId":"song-old-opus","libraryId":1,"libraryPath":"/m","path":"Kowloon/Come Over/05 Wake Up.opus","title":"Wake Up","artist":"Kowloon","album":"Come Over","albumArtist":"Kowloon","size":10,"missing":false,"updatedAt":"2026-11-15T10:02:00Z"}]"#,
                r#"[{"id":"1","mediaFileId":"song-confirmed-post-move","libraryId":1,"libraryPath":"/m","path":"Kowloon/Come Over/05 Wake Up.flac","title":"Wake Up","artist":"Kowloon","album":"Come Over","albumArtist":"Kowloon","size":19,"missing":false,"updatedAt":"2026-11-15T10:04:00Z"}]"#,
            ],
        );
        let navidrome_2 = NavidromeFor(Ok(navi_indexed.client()));

        let count_2 = reconcile_downloading_upgrades_with_deps_in(
            &db,
            Some(&navidrome_2),
            Some(&acq.queue),
        )
        .await
        .unwrap();
        assert_eq!(count_2, 1);

        assert!(navi_indexed
            .posted("/rest/setRating")
            .iter()
            .any(|b| b.contains("id=song-confirmed-post-move") && b.contains("rating=5")));
        assert!(navi_indexed
            .posted("/rest/star")
            .iter()
            .any(|b| b.contains("id=song-confirmed-post-move")));
        assert!(navi_indexed
            .posted("/rest/createPlaylist")
            .iter()
            .any(|b| b.contains("playlistId=pl-1")
                && b.contains("songId=song-confirmed-post-move")));

        assert_eq!(
            AppConfig::get_in(&db, &context_config_key(&up.id))
                .await
                .unwrap(),
            None,
            "archival_context must be cleared once Completed"
        );
        let row_after_2 = ArchivalUpgradeRow::get_by_id_in(&db, &up.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&row_after_2.status),
            ArchivalUpgradeStatus::Completed
        );
    }

    #[tokio::test]
    async fn pre_downloading_failure_cleans_up_archival_context_from_app_config() {
        use crate::test_navidrome::{NavidromeFor, NavidromeStub};

        let db = test_db::migrated().await;
        let (ctx, folder_id, dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());

        let up = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-cleanup-1"),
                artist: "Kowloon",
                title: "Wake Up",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-cleanup-1"),
                original_codec: "opus",
                original_backend: "fast-net",
                original_duration_s: Some(263),
                trigger_reason: "keep",
            },
        )
        .await
        .unwrap();

        // Simulate a final attempt (attempts == MAX_UPGRADE_ATTEMPTS - 1) that already had a
        // persisted archival_context from an earlier retry, and whose download enqueue now fails.
        ArchivalUpgradeRow::mark_status_in(
            &db,
            &up.id,
            ArchivalUpgradeStatus::Queued,
            None,
            MAX_UPGRADE_ATTEMPTS - 1,
            None,
        )
        .await
        .unwrap();
        save_track_context_in(
            &db,
            &up.id,
            &ArchivalTrackContext {
                annotations: Some(NavidromeAnnotationSnapshot {
                    source_song_id: "song-cleanup-1".into(),
                    rating: 4,
                    starred: true,
                    static_playlist_ids: vec!["pl-clean".into()],
                }),
                album_membership: None,
                ..Default::default()
            },
        )
        .await;
        assert!(
            AppConfig::get_in(&db, &context_config_key(&up.id))
                .await
                .unwrap()
                .is_some(),
            "precondition: archival_context exists before final failed attempt"
        );

        std::fs::create_dir(dir.path().join("Kowloon")).unwrap();
        std::fs::write(dir.path().join("Kowloon/Wake Up.opus"), b"lossy-wake-up").unwrap();
        let root_str = std::fs::canonicalize(dir.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let navi = NavidromeStub::start();
        let song_json = format!(
            r#"[{{"id":"song-cleanup-1","libraryId":1,"libraryPath":"{root_str}","path":"Kowloon/Wake Up.opus","title":"Wake Up","album":"Come Over","artist":"Kowloon","albumArtist":"Kowloon","albumId":"al-1","trackNumber":1,"year":2021,"size":13,"suffix":"opus","missing":false,"rating":4,"starred":true,"updatedAt":"2026-11-15T10:01:30Z"}}]"#
        );
        navi.answer_when("/api/song", "id=song-cleanup-1", 200, &song_json);
        navi.answer("/api/song/song-cleanup-1/playlists", &["[]"]);
        let navidrome = NavidromeFor(Ok(navi.client()));

        let stub = StubBackend::new(vec![ScriptedOutcome::Rejected]);
        let backend_id = stub.id();
        let flac_item = item_on(backend_id, "peer_flac", "Wake Up", "flac/wake.flac");
        let flac_group = group("peer_flac", vec![flac_item], 0.95);
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![flac_group],
        ))]);
        let backends = StubBackends::default().with(backend_id, stub);

        let outcome = process_next_upgrade_with_deps_in(
            &db,
            &ledger,
            &backends,
            Some(&navidrome),
            None,
            backend_id,
        )
        .await
        .unwrap();
        assert!(
            matches!(outcome, WorkerTickOutcome::Failed { .. }),
            "expected terminal Failed outcome, got {outcome:?}"
        );

        let after = ArchivalUpgradeRow::get_by_id_in(&db, &up.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&after.status),
            ArchivalUpgradeStatus::Failed
        );
        assert_eq!(
            AppConfig::get_in(&db, &context_config_key(&up.id))
                .await
                .unwrap(),
            None,
            "terminal Failed archival upgrade must remove archival_context from app_config"
        );
    }

    #[tokio::test]
    async fn archival_upgrade_mode_off_blocks_automatic_triggers_but_allows_manual() {
        let db = crate::db::test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;

        UserSettings::upsert_in(
            &db,
            &ctx.user_id,
            crate::models::user_settings::UpdateUserSettings {
                archival_upgrade_mode: Some(ArchivalUpgradeMode::Off),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        record_fast_acquisition_in(
            &db,
            NewFastAcquisition {
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-off-1"),
                discovery_track_id: None,
                artist: "Kowloon",
                title: "Wake Up",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-off-1"),
                backend_id: "ytdlp",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(263),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let keep_outcome = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-off-1".into()),
                discovery_track_id: None,
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: Some("Come Over".into()),
                recording_mbid: Some("mbid-off-1".into()),
                folder_id: Some(folder_id.clone()),
                codec: None,
                duration_s: Some(263),
                trigger_reason: "star".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(keep_outcome, ArchivalUpgradeOutcome::Disabled);

        let manual_outcome = enqueue_on_keep_in(
            &db,
            &ctx,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("song-off-1".into()),
                discovery_track_id: None,
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: Some("Come Over".into()),
                recording_mbid: Some("mbid-off-1".into()),
                folder_id: Some(folder_id),
                codec: None,
                duration_s: Some(263),
                trigger_reason: "manual".into(),
            },
        )
        .await
        .unwrap();
        assert!(matches!(manual_outcome, ArchivalUpgradeOutcome::Enqueued { .. }));
    }

    #[tokio::test]
    async fn default_mode_skips_untagged_imports_and_upgrades_each_matched_download_once() {
        let db = crate::db::test_db::migrated().await;
        let (ctx, _folder_id, _dir) = seed_user_and_folder(&db).await;

        let items = vec![ImportedItem {
            path: PathBuf::from("/music/Kowloon/Wake Up.opus"),
            recording_mbid: Some("mbid-yt-auto-1".into()),
            artist: "Kowloon".into(),
            title: "Wake Up".into(),
            album: "Come Over".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        }];
        let songs = vec![SongFacts {
            song_id: "song-yt-auto-1".into(),
            title: "Wake Up".into(),
            artist: Some("Kowloon".into()),
            album: Some("Come Over".into()),
            album_id: None,
            year: None,
            track: None,
            duration_s: Some(263),
            format: Some("opus".into()),
            bitrate_kbps: None,
            size_bytes: None,
            path: None,
            recording_mbid: None,
            rating: 0,
            starred: false,
            starred_at: None,
            play_count: 0,
            folder: None,
        }];
        let rows = vec![shared::download::DownloadProgress::queued(
            "t-1".into(),
            "ytdlp".into(),
            "Wake Up.opus".into(),
            1024,
        )
        .with_backend("ytdlp")];

        record_indexed_import_in(&db, &ctx.id(), &items, &songs, &rows, &[true], &[]).await;
        assert!(list_for_user_in(&db, &ctx).await.unwrap().is_empty());
        record_indexed_import_in(&db, &ctx.id(), &items, &songs, &rows, &[], &[]).await;
        assert!(list_for_user_in(&db, &ctx).await.unwrap().is_empty());
        // Found by a look at the library, which starts no download.
        let mut asked_for = rows.clone();
        asked_for[0].state = shared::download::DownloadState::Imported;
        asked_for[0].index = Some(IndexState::Failed(
            crate::core::index::not_found_after_scan(),
        ));
        asked_for[0].library_check = Some(shared::download::LibraryCheck::Again { last: None });
        record_indexed_import_in(&db, &ctx.id(), &items, &songs, &asked_for, &[false], &[]).await;
        assert!(list_for_user_in(&db, &ctx).await.unwrap().is_empty());
        // A later matched acquisition at the same song ID is eligible.
        record_indexed_import_in(&db, &ctx.id(), &items, &songs, &rows, &[false], &[]).await;
        // Calling a second time (e.g., acquire_play finalize_ready) must remain idempotent.
        record_indexed_import_in(&db, &ctx.id(), &items, &songs, &rows, &[false], &[]).await;

        let jobs = list_for_user_in(&db, &ctx).await.unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].trigger_reason, "auto_upgrade");
        assert_eq!(jobs[0].original_codec, "opus");
        assert_eq!(jobs[0].original_backend, "ytdlp");
        assert_eq!(jobs[0].recording_mbid.as_deref(), Some("mbid-yt-auto-1"));

        // A subsequent as-is import must stop the old job before any backend lookup.
        record_indexed_import_in(&db, &ctx.id(), &items, &songs, &rows, &[true], &[]).await;
        let outcome = process_next_upgrade_in(
            &db,
            &Ledger::start(db.clone()),
            &StubBackends::default(),
            "unavailable",
        )
        .await
        .unwrap();
        assert!(matches!(
            outcome,
            WorkerTickOutcome::Failed { upgrade_id, .. } if upgrade_id == jobs[0].id
        ));
    }

    #[tokio::test]
    async fn explicit_keep_prioritizes_ahead_of_auto_upgrade_and_respects_download_cap() {
        let db = crate::db::test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;

        let auto_row = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-auto-1"),
                artist: "Artist A",
                title: "Track Auto",
                album: None,
                recording_mbid: Some("mbid-auto-1"),
                original_codec: "opus",
                original_backend: "ytdlp",
                original_duration_s: Some(200),
                trigger_reason: "auto_upgrade",
            },
        )
        .await
        .unwrap();

        let keep_row = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-keep-1"),
                artist: "Artist B",
                title: "Track Kept",
                album: None,
                recording_mbid: Some("mbid-keep-1"),
                original_codec: "opus",
                original_backend: "ytdlp",
                original_duration_s: Some(200),
                trigger_reason: "star",
            },
        )
        .await
        .unwrap();

        let next = ArchivalUpgradeRow::next_queued_in(&db, MAX_UPGRADE_ATTEMPTS)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next.id, keep_row.id, "explicit star/keep must precede auto_upgrade");
        assert_ne!(next.id, auto_row.id);

        let ledger = Ledger::start(db.clone());
        // Mark MAX_CONCURRENT_ARCHIVAL_DOWNLOADS rows as actively downloading with in-flight
        // ledger jobs and verify the worker does not start another queued job while at capacity.
        for i in 0..MAX_CONCURRENT_ARCHIVAL_DOWNLOADS {
            let job_id = format!("active-dl-job-{i}");
            ledger
                .create(
                    NewJob {
                        id: job_id.clone(),
                        user: ctx.id(),
                        folder_id: folder_id.clone(),
                        wanted: DownloadQuery::new(vec![]),
                        import_mode: ImportMode::Singleton,
                        state: JobState::Downloading,
                        search_id: None,
                        picked: vec![],
                        kind: JobKind::Track,
                        options: None,
                    },
                    None,
                )
                .await
                .unwrap();
            let dl = ArchivalUpgradeRow::insert_in(
                &db,
                NewArchivalUpgrade {
                    fast_acquisition_id: None,
                    user_id: &ctx.user_id,
                    folder_id: &folder_id,
                    navidrome_song_id: Some(&format!("song-dl-{i}")),
                    artist: "Active",
                    title: &format!("Downloading {i}"),
                    album: None,
                    recording_mbid: Some(&format!("mbid-dl-{i}")),
                    original_codec: "opus",
                    original_backend: "ytdlp",
                    original_duration_s: Some(180),
                    trigger_reason: "auto_upgrade",
                },
            )
            .await
            .unwrap();
            ArchivalUpgradeRow::mark_status_in(
                &db,
                &dl.id,
                ArchivalUpgradeStatus::Downloading,
                Some(&job_id),
                0,
                None,
            )
            .await
            .unwrap();
        }
        let backends = StubBackends::default();
        let outcome = process_next_upgrade_with_deps_in(
            &db,
            &ledger,
            &backends,
            None,
            None,
            "slskd",
        )
        .await
        .unwrap();
        assert!(matches!(outcome, WorkerTickOutcome::Idle));
    }

    #[tokio::test]
    async fn worker_aborts_instead_of_resurrecting_deleted_track() {
        use crate::test_navidrome::{NavidromeFor, NavidromeStub};
        let db = crate::db::test_db::migrated().await;
        let (ctx, folder_id, _dir) = seed_user_and_folder(&db).await;
        let ledger = Ledger::start(db.clone());

        UserSettings::upsert_in(
            &db,
            &ctx.user_id,
            crate::models::user_settings::UpdateUserSettings {
                archival_upgrade_mode: Some(ArchivalUpgradeMode::AllLossy),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let up = ArchivalUpgradeRow::insert_in(
            &db,
            NewArchivalUpgrade {
                fast_acquisition_id: None,
                user_id: &ctx.user_id,
                folder_id: &folder_id,
                navidrome_song_id: Some("song-deleted-404"),
                artist: "Kowloon",
                title: "Gone Track",
                album: Some("Come Over"),
                recording_mbid: Some("mbid-deleted-404"),
                original_codec: "opus",
                original_backend: "ytdlp",
                original_duration_s: Some(210),
                trigger_reason: "auto_upgrade",
            },
        )
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]", "[]", "[]"]);
        let navidrome = NavidromeFor(Ok(navi.client()));

        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend_id = stub.id();
        let flac_item = item_on(backend_id, "peer_flac", "Gone Track", "flac/gone.flac");
        let flac_group = group("peer_flac", vec![flac_item], 0.95);
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![flac_group],
        ))]);
        let backends = StubBackends::default().with(backend_id, stub);

        let outcome = process_next_upgrade_with_deps_in(
            &db,
            &ledger,
            &backends,
            Some(&navidrome),
            None,
            backend_id,
        )
        .await
        .unwrap();
        assert!(
            matches!(outcome, WorkerTickOutcome::Failed { ref reason, .. } if reason.contains("removed from library")),
            "expected Failed for deleted track, got {outcome:?}"
        );
        let after = ArchivalUpgradeRow::get_by_id_in(&db, &up.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ArchivalUpgradeStatus::parse(&after.status),
            ArchivalUpgradeStatus::Failed
        );
    }
}
