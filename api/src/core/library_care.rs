//! Core orchestration for Library Care Studio and plain-English System Readiness.
//!
//! Bridges Soulbeet's existing core maintenance modules (`tracks::audit`, `tracks::inspect`,
//! `tracks::retag`, `library::duplicates_with_folders`, `browse::browse_library`, `archival`,
//! `delete_guard`, `health`, `scan`, and `sonic`) into listener-safe, strictly scoped DTOs
//! with zero technical jargon or host path leakage for regular users.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use shared::client::{DeleteGuardPreview, ListenerProtection, ListenerProtectionKind};
use shared::download::{is_lossless_format, is_lossy_format, ArchivalUpgradeJob};
use shared::events::StateDomain;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_care::{
    clearly_lower_quality, AuditedFolderSummary, BatchDeleteConfirmation, BatchDeleteItemResult,
    BatchDeleteOutcomeKind, BatchDeletePreview, BatchDeletePreviewItem, BatchDeleteResult,
    DuplicateCopyView, DuplicateGroupView, DuplicateSelection, DuplicatesReport,
    LibraryAuditReport, LibraryAuditSummary, LowBitrateQuery, LowBitrateReport,
    LowBitrateTrackItem, MissingCoverArtItem, MissingLyricsItem, MissingMatchItem,
    MissingTrackItem, SplitAlbumItem, TrackInspectView, TrackRetagEntryResult, TrackRetagMode,
    TrackRetagRequest, TrackRetagResponse, UntrackedFileItem, MAX_DUPLICATE_DELETE_BATCH,
};
use shared::navidrome::{DeletionReason, UnreadableListener};
use shared::recommendation::normalize_for_matching;
use shared::system::{
    HealthLevel, ReadinessCheckItem, ReadinessSeverity, SystemHealth, SystemReadiness,
};
use soulbeet::navidrome::{models::NativeSong, NavidromeClient};
use soulbeet::{DriverChoice, TagEdits};
use sqlx::SqlitePool;

use crate::auth::{UserCtx, UserId};
use crate::core::archival;
use crate::core::browse::{self, BrowseItems, BrowseKind, BrowseQuery, BrowseSort};
use crate::core::delete_guard::{
    paths, rules, Checked, ForgetVia, Guard, Listeners, NotRemoved, Origin, PreviewedFile, Verdict,
};
use crate::core::folders;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::library::{self, FolderResolver, SongGroup};
use crate::core::navidrome_libraries::NavidromeLibraryWarning;
use crate::core::scan::{self, ScanBy, SCAN_ROLES};
use crate::core::tracks::audit::{self, AUDIT_DEFAULT_SAMPLE, AUDIT_MAX_SAMPLE};
use crate::core::tracks::inspect;
use crate::core::tracks::retag::{self, RetagMode, RetagRequest};
use crate::core::tracks::{can_trigger_scan, is_under_discovery_root, TrackSelection};
use crate::folder_policy::{PolicyFolder, PolicyRows};
use crate::import_queue::ImportQueue;

/// Default page size for Low-Bitrate & Format Finder.
const LOW_BITRATE_DEFAULT_LIMIT: usize = 50;
/// Hard cap on page size for Low-Bitrate & Format Finder.
const LOW_BITRATE_MAX_LIMIT: usize = 200;
/// Default bitrate cutoff when neither `format` nor `max_bitrate_kbps` is specified.
const LOW_BITRATE_DEFAULT_MAX_KBPS: u32 = 256;

// --- Library Health Audit ---

/// Runs a read-only library health audit scoped strictly to `ctx`'s owned folders.
pub(crate) async fn run_audit_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    folder_id: Option<&str>,
    sample_limit: Option<usize>,
) -> Result<LibraryAuditReport, Failure> {
    let limit = sample_limit
        .unwrap_or(AUDIT_DEFAULT_SAMPLE)
        .clamp(1, AUDIT_MAX_SAMPLE);
    let raw = audit::audit_library_with_options(
        db, navi, music_path, ctx, folder_id, limit, true,
    )
    .await?;

    let is_admin = ctx.role.is_admin();
    let folder_meta: HashMap<String, (String, String)> = raw
        .folders_audited
        .iter()
        .map(|f| (f.folder_id.clone(), (f.name.clone(), f.path.clone())))
        .collect();

    let folders_audited = raw
        .folders_audited
        .into_iter()
        .map(|f| AuditedFolderSummary {
            folder_id: f.folder_id,
            name: f.name,
            exists: f.exists,
            path: is_admin.then_some(f.path),
        })
        .collect();

    let untracked_on_disk = raw
        .untracked_on_disk
        .into_iter()
        .map(|item| {
            let (folder_name, folder_root) = folder_meta
                .get(&item.folder_id)
                .cloned()
                .unwrap_or_else(|| ("Library folder".into(), String::new()));
            let p = Path::new(&item.path);
            let filename = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| item.path.clone());
            let relative_path = if !folder_root.is_empty() {
                p.strip_prefix(&folder_root)
                    .map(|r| r.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| filename.clone())
            } else {
                filename.clone()
            };
            UntrackedFileItem {
                filename,
                relative_path,
                folder_id: item.folder_id,
                folder_name,
            }
        })
        .collect();

    let missing_in_navidrome = raw
        .missing_in_navidrome
        .into_iter()
        .map(|item| MissingTrackItem {
            song_id: item.song_id,
            title: item.title,
            artist: item.artist,
            album: item.album,
            folder_id: item.folder_id,
        })
        .collect();

    let split_albums = raw
        .split_albums
        .into_iter()
        .map(|item| {
            let folder_names = item
                .folders
                .iter()
                .map(|fid| {
                    folder_meta
                        .get(fid)
                        .map(|(name, _)| name.clone())
                        .unwrap_or_else(|| "Library folder".into())
                })
                .collect();
            SplitAlbumItem {
                album: item.album,
                artist: item.artist,
                folders: item.folders,
                folder_names,
                track_count: item.track_count,
            }
        })
        .collect();

    let missing_mbids = raw
        .missing_mbids
        .into_iter()
        .map(|item| MissingMatchItem {
            song_id: item.song_id,
            title: item.title,
            artist: item.artist,
            album: item.album,
            folder_id: item.folder_id,
        })
        .collect();

    let missing_cover_art = raw
        .missing_cover_art
        .into_iter()
        .map(|item| {
            let folder_name = folder_meta
                .get(&item.folder_id)
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| "Library folder".into());
            MissingCoverArtItem {
                album: item.album,
                artist: item.artist,
                album_id: item.album_id,
                folder_id: item.folder_id,
                folder_name,
                track_count: item.track_count,
                sample_song_id: item.sample_song_id,
            }
        })
        .collect();

    let missing_lyrics = raw
        .missing_lyrics
        .into_iter()
        .map(|item| MissingLyricsItem {
            song_id: item.song_id,
            title: item.title,
            artist: item.artist,
            album: item.album,
            folder_id: item.folder_id,
        })
        .collect();

    Ok(LibraryAuditReport {
        audited_at: chrono::Utc::now().to_rfc3339(),
        sample_limit: raw.sample_limit,
        folders_audited,
        summary: LibraryAuditSummary {
            total_songs_in_navidrome: raw.summary.total_songs_in_navidrome,
            total_audio_files_on_disk: raw.summary.total_audio_files_on_disk,
            untracked_on_disk: raw.summary.untracked_on_disk,
            missing_in_navidrome: raw.summary.missing_in_navidrome,
            split_albums: raw.summary.split_albums,
            missing_mbids: raw.summary.missing_mbids,
            missing_cover_art: raw.summary.missing_cover_art,
            missing_lyrics: raw.summary.missing_lyrics,
        },
        truncated: raw.truncated,
        untracked_on_disk,
        missing_in_navidrome,
        split_albums,
        missing_mbids,
        missing_cover_art,
        missing_lyrics,
    })
}

// --- Duplicate Finder & Multi-Listener Delete Guard Batch Cleanup ---

fn copy_keep_rank(copy: &DuplicateCopyView) -> (bool, u32, u64, bool, u8, u64, bool) {
    (
        copy.is_lossless,
        copy.bitrate_kbps.unwrap_or(0),
        copy.file_size_bytes.unwrap_or(0),
        copy.starred,
        copy.rating,
        copy.play_count,
        copy.is_own_folder,
    )
}

fn map_duplicate_group(group: SongGroup) -> DuplicateGroupView {
    let group_key = format!(
        "{}::{}",
        normalize_for_matching(&group.artist),
        normalize_for_matching(&group.title)
    );
    let mut copies: Vec<DuplicateCopyView> = group
        .songs
        .into_iter()
        .map(|song| {
            let is_lossless = song
                .format
                .as_deref()
                .is_some_and(is_lossless_format);
            let is_own_folder = song.folder.is_some();
            let folder_id = song.folder.as_ref().map(|f| f.folder_id.clone());
            let folder_label = song.folder.as_ref().map(|f| f.name.clone());
            DuplicateCopyView {
                song_id: song.song_id,
                title: song.title,
                artist: song.artist.unwrap_or_default(),
                album: song.album.unwrap_or_default(),
                album_id: song.album_id,
                format: song.format,
                bitrate_kbps: song.bitrate_kbps,
                duration_secs: song.duration_s,
                file_size_bytes: song.size_bytes,
                starred: song.starred,
                rating: song.rating,
                play_count: song.play_count,
                is_lossless,
                is_own_folder,
                folder_id,
                folder_label,
            }
        })
        .collect();

    // Rank by quality, but never recommend relying on another listener's file.
    copies.sort_by(|a, b| {
        copy_keep_rank(b)
            .cmp(&copy_keep_rank(a))
            .then_with(|| a.song_id.cmp(&b.song_id))
    });

    DuplicateGroupView {
        group_key,
        artist: group.artist,
        title: group.title,
        same_recording: group.same_recording,
        recommended_keep_song_id: None,
        copies,
    }
}

/// A keeper need not be deletable (another listener may love it), but it must
/// be a real file in this listener's library. Discovery files can expire.
async fn permanent_copy(
    db: &SqlitePool,
    music_path: Option<&Path>,
    user: &UserId,
    folders: &[PolicyFolder],
    song: &NativeSong,
) -> Option<PreviewedFile> {
    let (path, file) = paths::local_file_in(db, song, music_path).await.ok()?;
    let folder = rules::owning_folders(&path, folders, user).ok()?;
    if is_under_discovery_root(&path, folder) || song.size == 0 {
        return None;
    }
    rules::audio_file(&path).ok()?;
    Some(PreviewedFile {
        song_id: song.id.clone(),
        path,
        file,
    })
}

/// Lists duplicate track groups touching the caller's owned folders (or one requested `folder_id`).
pub(crate) async fn list_duplicates_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    folder_id: Option<&str>,
) -> Result<DuplicatesReport, Failure> {
    if let Some(fid) = folder_id {
        folders::owned_in(db, ctx, fid).await?;
    }

    let resolver = FolderResolver::load_for_in(db, &ctx.user_id, music_path, false).await;
    let raw_groups = library::duplicate_songs(navi).await?;
    let user = ctx.id();
    let (folders, _) = PolicyRows::load_in(db)
        .await
        .map_err(|e| crate::core::database_failure(Stage::LibraryCheck, e))?
        .inputs();
    let recently_deleted =
        crate::core::catalog::load_recently_deleted_song_ids(Some(db), &ctx.user_id).await;

    let mut groups = Vec::new();
    let mut total_extra_copies = 0usize;

    for mut raw in raw_groups {
        raw.retain(|c| !recently_deleted.contains(&c.id));
        if raw.len() < 2 {
            continue;
        }
        let mut mapped = map_duplicate_group(library::duplicate_group(&raw, Some(&resolver)));
        let matches_scope = match folder_id {
            Some(fid) => mapped
                .copies
                .iter()
                .any(|c| c.folder_id.as_deref() == Some(fid)),
            None => mapped.copies.iter().any(|c| c.is_own_folder),
        };
        if !matches_scope {
            continue;
        }
        if mapped.same_recording == Some(true) {
            for copy in mapped.copies.iter().filter(|copy| copy.is_own_folder) {
                let Some(song) = raw.iter().find(|song| song.id == copy.song_id) else {
                    continue;
                };
                if permanent_copy(db, music_path, &user, &folders, song)
                    .await
                    .is_some()
                {
                    mapped.recommended_keep_song_id = Some(copy.song_id.clone());
                    break;
                }
            }
        }
        total_extra_copies += mapped.copies.len().saturating_sub(1);
        groups.push(mapped);
    }

    Ok(DuplicatesReport {
        total_groups: groups.len(),
        total_extra_copies,
        groups,
    })
}

fn validate_selections(selections: &[DuplicateSelection]) -> Result<(), Failure> {
    if selections.is_empty() || selections.len() > MAX_DUPLICATE_DELETE_BATCH {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            format!(
                "Select between 1 and {MAX_DUPLICATE_DELETE_BATCH} tracks to review or remove."
            ),
        ));
    }
    let ids: HashSet<_> = selections.iter().map(|s| s.song_id.trim()).collect();
    if ids.len() != selections.len()
        || ids.contains("")
        || selections.iter().any(|s| {
            s.keep_song_id
                .as_deref()
                .is_some_and(|id| id.trim().is_empty() || ids.contains(id.trim()))
        })
    {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Check your selection. Each suggested copy needs a separate copy to keep.",
        ));
    }
    Ok(())
}

fn is_delete_guard_code(code: FailureCode) -> bool {
    matches!(
        code,
        FailureCode::DeletePathUnresolved
            | FailureCode::DeleteOutsideLibrary
            | FailureCode::DeleteNotATrack
            | FailureCode::DeleteBlockedByOtherUser
            | FailureCode::DeleteVetoUnknown
            | FailureCode::DeleteInUse
            | FailureCode::DeleteChangedSincePreview
            | FailureCode::DeleteFailed
            | FailureCode::DeleteDailyLimit
    )
}

fn human_guard_message(failure: &Failure) -> String {
    match failure.code {
        FailureCode::DeleteBlockedByOtherUser => {
            "Protected because another household listener rated this track, added it to favorites, or saved it."
                .into()
        }
        FailureCode::DeleteVetoUnknown => {
            "Kept safe because another household listener's account could not be checked right now."
                .into()
        }
        FailureCode::DeleteOutsideLibrary => {
            "This file is outside your personal library folders and cannot be removed here.".into()
        }
        FailureCode::DeletePathUnresolved => {
            "Soulbeet could not match this library entry to a file on storage.".into()
        }
        FailureCode::DeleteInUse => {
            "This track is currently part of an active download or import.".into()
        }
        FailureCode::DeleteChangedSincePreview => {
            "This file changed on disk since the preview ran. Refresh and review again.".into()
        }
        FailureCode::DeleteNotATrack => {
            "This entry does not point to a removable audio file.".into()
        }
        FailureCode::DeleteFailed => {
            "Could not remove the file from storage right now.".into()
        }
        _ => "Cannot remove this track right now.".into(),
    }
}

fn protection_from_guard_failure(failure: &Failure) -> ListenerProtection {
    let kind = match failure.code {
        FailureCode::DeleteBlockedByOtherUser => ListenerProtectionKind::OtherListenerMark,
        FailureCode::DeleteVetoUnknown => ListenerProtectionKind::UnreadableListener,
        FailureCode::DeleteOutsideLibrary => ListenerProtectionKind::OutsideLibrary,
        FailureCode::DeletePathUnresolved => ListenerProtectionKind::PathUnresolved,
        FailureCode::DeleteInUse => ListenerProtectionKind::InUse,
        _ => ListenerProtectionKind::Other,
    };
    ListenerProtection {
        kind,
        summary: human_guard_message(failure),
    }
}

fn blocked_preview(song_id: &str, failure: &Failure) -> DeleteGuardPreview {
    let is_listener_protection = matches!(
        failure.code,
        FailureCode::DeleteBlockedByOtherUser | FailureCode::DeleteVetoUnknown
    );
    let reason = human_guard_message(failure);
    DeleteGuardPreview {
        song_id: song_id.to_string(),
        is_pending_discovery: false,
        discovery_track_id: None,
        can_delete: false,
        sole_owner: false,
        other_listeners: if is_listener_protection {
            vec![protection_from_guard_failure(failure)]
        } else {
            Vec::new()
        },
        own_playlists: Vec::new(),
        block_reason: Some(reason),
    }
}

#[derive(PartialEq, Eq)]
struct KeptCopy {
    file: PreviewedFile,
    recording: String,
}

struct ReviewedCopy {
    remove: PreviewedFile,
    keep: Option<KeptCopy>,
}

const KEEPER_UNAVAILABLE: &str =
    "We couldn't confirm a higher-quality copy in your library, so this copy will stay.";

/// Re-read the paired recording at both preview and execution. Never use a
/// different copy of the recording to replace a keeper that disappeared.
async fn verify_keeper(
    guard: &Guard<'_>,
    user: &UserId,
    remove: &Checked,
    keep_id: &str,
) -> Option<KeptCopy> {
    let keep = guard.read_song(user, keep_id).await.ok()??;
    let recording = keep.mbz_recording_id.as_deref()?.trim();
    if keep.id != keep_id
        || recording.is_empty()
        || !recording.eq_ignore_ascii_case(remove.song.mbz_recording_id.as_deref()?.trim())
        || !clearly_lower_quality(
            &remove.song.suffix,
            remove.song.bit_rate,
            &keep.suffix,
            keep.bit_rate,
        )
    {
        return None;
    }
    let (folders, _) = PolicyRows::load_in(guard.db).await.ok()?.inputs();
    let file = permanent_copy(guard.db, guard.music_path, user, &folders, &keep).await?;
    (file.path != remove.path).then(|| KeptCopy {
        file,
        recording: recording.to_ascii_lowercase(),
    })
}

// Keep file identities and paths on the server. An expired, evicted or already
// used review always requires a fresh preview, including after a server restart.
struct DuplicateReview {
    id: String,
    user: UserId,
    files: Vec<ReviewedCopy>,
    created: Instant,
}

const REVIEW_LIFETIME: Duration = Duration::from_secs(10 * 60);
const MAX_PENDING_REVIEWS: usize = 256;
static DUPLICATE_REVIEWS: LazyLock<Mutex<VecDeque<DuplicateReview>>> =
    LazyLock::new(Default::default);

fn store_review(user: UserId, files: Vec<ReviewedCopy>) -> BatchDeleteConfirmation {
    let confirmation = BatchDeleteConfirmation {
        review_id: uuid::Uuid::new_v4().to_string(),
        song_ids: files
            .iter()
            .map(|file| file.remove.song_id.clone())
            .collect(),
    };
    let mut reviews = DUPLICATE_REVIEWS.lock().unwrap_or_else(|e| e.into_inner());
    reviews.retain(|review| review.created.elapsed() < REVIEW_LIFETIME);
    if reviews.len() >= MAX_PENDING_REVIEWS {
        reviews.pop_front();
    }
    reviews.push_back(DuplicateReview {
        id: confirmation.review_id.clone(),
        user,
        files,
        created: Instant::now(),
    });
    confirmation
}

fn take_review(
    user: &UserId,
    confirmation: &BatchDeleteConfirmation,
) -> Result<Vec<ReviewedCopy>, Failure> {
    let mut reviews = DUPLICATE_REVIEWS.lock().unwrap_or_else(|e| e.into_inner());
    let index = reviews.iter().position(|review| {
        review.id == confirmation.review_id
            && &review.user == user
            && review.created.elapsed() < REVIEW_LIFETIME
            && review
                .files
                .iter()
                .map(|f| &f.remove.song_id)
                .eq(&confirmation.song_ids)
    });
    index
        .and_then(|i| reviews.remove(i))
        .map(|review| review.files)
        .ok_or_else(|| {
            Failure::new(
                FailureCode::DeleteChangedSincePreview,
                Stage::Delete,
                RetryAdvice::NotRetryable,
                "This review is no longer valid. Review your selection again before removing copies.",
            )
        })
}

/// Runs Soulbeet's full 6-rule Multi-Listener Delete Guard preview across up to 50 selected
/// duplicate tracks without mutating disk or library state.
pub(crate) async fn preview_duplicate_delete_in(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    selections: &[DuplicateSelection],
) -> Result<BatchDeletePreview, Failure> {
    validate_selections(selections)?;
    let user = ctx.id();

    let mut preview = BatchDeletePreview::default();
    let mut files = Vec::new();

    for selection in selections {
        let song_id = selection.song_id.trim().to_owned();
        let Some(song) = guard.read_song(&user, &song_id).await? else {
            preview.blocked_count += 1;
            preview.entries.push(BatchDeletePreviewItem {
                song_id: song_id.clone(),
                title: "Unavailable track".into(),
                artist: String::new(),
                album: String::new(),
                format: None,
                bitrate_kbps: None,
                file_size_bytes: 0,
                guard: DeleteGuardPreview {
                    song_id,
                    is_pending_discovery: false,
                    discovery_track_id: None,
                    can_delete: false,
                    sole_owner: false,
                    other_listeners: Vec::new(),
                    own_playlists: Vec::new(),
                    block_reason: Some(
                        "This track is no longer available in your library.".into(),
                    ),
                },
            });
            continue;
        };

        let title = song.title.clone();
        let artist = song.artist.clone();
        let album = song.album.clone();
        let format = (!song.suffix.trim().is_empty()).then(|| song.suffix.clone());
        let bitrate_kbps = (song.bit_rate > 0).then_some(song.bit_rate);
        let file_size_bytes = song.size;

        let guard_view = match guard.check_record(&user, song).await {
            Ok(Verdict::Library(checked)) => {
                let keep = match &selection.keep_song_id {
                    Some(id) => verify_keeper(guard, &user, &checked, id.trim()).await,
                    None => None,
                };
                let can_delete = selection.keep_song_id.is_none() || keep.is_some();
                if can_delete {
                    files.push(ReviewedCopy {
                        remove: checked.previewed(),
                        keep,
                    });
                    preview.deletable_count += 1;
                    preview.reclaimable_bytes =
                        preview.reclaimable_bytes.saturating_add(file_size_bytes);
                } else {
                    preview.blocked_count += 1;
                }
                DeleteGuardPreview {
                    song_id: song_id.clone(),
                    is_pending_discovery: false,
                    discovery_track_id: None,
                    can_delete,
                    sole_owner: true,
                    other_listeners: Vec::new(),
                    own_playlists: checked.playlists.into_iter().map(|p| p.name).collect(),
                    block_reason: (!can_delete).then(|| KEEPER_UNAVAILABLE.to_string()),
                }
            }
            Ok(Verdict::Discovery { track, .. }) => {
                preview.blocked_count += 1;
                DeleteGuardPreview {
                    song_id: song_id.clone(),
                    is_pending_discovery: true,
                    discovery_track_id: Some(track.id),
                    can_delete: false,
                    sole_owner: true,
                    other_listeners: Vec::new(),
                    own_playlists: Vec::new(),
                    block_reason: Some(
                        "This track is still in your Discovery picks. Review or remove it from Discovery instead."
                            .into(),
                    ),
                }
            }
            Err(failure)
                if matches!(
                    failure.code,
                    FailureCode::DeleteBlockedByOtherUser | FailureCode::DeleteVetoUnknown
                ) =>
            {
                preview.protected_count += 1;
                blocked_preview(&song_id, &failure)
            }
            Err(failure) if is_delete_guard_code(failure.code) => {
                preview.blocked_count += 1;
                blocked_preview(&song_id, &failure)
            }
            Err(failure) => return Err(failure),
        };

        preview.entries.push(BatchDeletePreviewItem {
            song_id,
            title,
            artist,
            album,
            format,
            bitrate_kbps,
            file_size_bytes,
            guard: guard_view,
        });
    }

    if !files.is_empty() {
        preview.confirmation = Some(store_review(user, files));
    }
    Ok(preview)
}

/// Executes duplicate removal for up to 50 tracks by re-verifying every Delete Guard rule LIVE
/// per song immediately before unlinking. Protected or blocked tracks are always skipped safely.
///
/// Returns `(result, should_trigger_scan)`.
pub(crate) async fn execute_duplicate_delete_in(
    guard: &Guard<'_>,
    queue: &ImportQueue,
    ctx: &UserCtx,
    confirmation: &BatchDeleteConfirmation,
) -> Result<(BatchDeleteResult, bool), Failure> {
    let user = ctx.id();
    let files = take_review(&user, confirmation)?;

    let mut result = BatchDeleteResult::default();

    for ReviewedCopy { remove: file, keep } in files {
        let song_id = file.song_id.clone();
        let Some(song) = guard.read_song(&user, &song_id).await? else {
            result.blocked_count += 1;
            result.entries.push(BatchDeleteItemResult {
                song_id,
                outcome: BatchDeleteOutcomeKind::Blocked,
                message: "This track is no longer available in your library.".into(),
            });
            continue;
        };

        let size_bytes = song.size;
        match guard.check_record(&user, song).await {
            Ok(Verdict::Library(checked)) => {
                if checked.previewed() != file {
                    result.blocked_count += 1;
                    result.entries.push(BatchDeleteItemResult {
                        song_id,
                        outcome: BatchDeleteOutcomeKind::Blocked,
                        message: "This copy changed since your review, so we kept it.".into(),
                    });
                    continue;
                }
                if let Some(expected) = keep {
                    let current =
                        verify_keeper(guard, &user, &checked, &expected.file.song_id).await;
                    if current != Some(expected) {
                        result.blocked_count += 1;
                        result.entries.push(BatchDeleteItemResult {
                            song_id,
                            outcome: BatchDeleteOutcomeKind::Blocked,
                            message: "The copy you planned to keep changed or is unavailable. We kept this copy too.".into(),
                        });
                        continue;
                    }
                }
                match guard
                    .carry_out(
                        &user,
                        checked,
                        DeletionReason::Cleanup,
                        &Origin::Ui,
                        ForgetVia::Queue(queue.clone()),
                    )
                    .await
                {
                    Ok(_) => {
                        result.deleted_count += 1;
                        result.reclaimed_bytes =
                            result.reclaimed_bytes.saturating_add(size_bytes);
                        result.entries.push(BatchDeleteItemResult {
                            song_id,
                            outcome: BatchDeleteOutcomeKind::Deleted,
                            message: "Removed from your library and storage.".into(),
                        });
                    }
                    Err(NotRemoved::Kept(failure))
                        if matches!(
                            failure.code,
                            FailureCode::DeleteBlockedByOtherUser
                                | FailureCode::DeleteVetoUnknown
                        ) =>
                    {
                        result.protected_count += 1;
                        result.entries.push(BatchDeleteItemResult {
                            song_id,
                            outcome: BatchDeleteOutcomeKind::Protected,
                            message: human_guard_message(&failure),
                        });
                    }
                    Err(NotRemoved::Kept(failure)) => {
                        result.blocked_count += 1;
                        result.entries.push(BatchDeleteItemResult {
                            song_id,
                            outcome: BatchDeleteOutcomeKind::Blocked,
                            message: human_guard_message(&failure),
                        });
                    }
                    Err(NotRemoved::Unconfirmed(failure)) => {
                        result.blocked_count += 1;
                        result.entries.push(BatchDeleteItemResult {
                            song_id,
                            outcome: BatchDeleteOutcomeKind::Blocked,
                            message: human_guard_message(&failure),
                        });
                    }
                }
            }
            Ok(Verdict::Discovery { .. }) => {
                result.blocked_count += 1;
                result.entries.push(BatchDeleteItemResult {
                    song_id,
                    outcome: BatchDeleteOutcomeKind::Blocked,
                    message:
                        "This track is still in your Discovery picks. Review or remove it from Discovery instead."
                            .into(),
                });
            }
            Err(failure)
                if matches!(
                    failure.code,
                    FailureCode::DeleteBlockedByOtherUser | FailureCode::DeleteVetoUnknown
                ) =>
            {
                result.protected_count += 1;
                result.entries.push(BatchDeleteItemResult {
                    song_id,
                    outcome: BatchDeleteOutcomeKind::Protected,
                    message: human_guard_message(&failure),
                });
            }
            Err(failure) if is_delete_guard_code(failure.code) => {
                result.blocked_count += 1;
                result.entries.push(BatchDeleteItemResult {
                    song_id,
                    outcome: BatchDeleteOutcomeKind::Blocked,
                    message: human_guard_message(&failure),
                });
            }
            Err(failure) => return Err(failure),
        }
    }

    let should_scan = result.deleted_count > 0;
    if should_scan {
        crate::events::notify_user(
            &user,
            &[
                StateDomain::Curation,
                StateDomain::Library,
                StateDomain::Mixes,
                StateDomain::Discovery,
            ],
            None,
            None,
        );
    }

    result.message = match (result.deleted_count, result.protected_count, result.blocked_count) {
        (0, p, b) if p > 0 && b > 0 => format!(
            "No files were removed ({p} protected by household listeners, {b} skipped)."
        ),
        (0, p, _) if p > 0 => format!(
            "No files were removed ({p} protected by household listeners)."
        ),
        (0, _, b) => format!("No files were removed ({b} skipped)."),
        (d, 0, 0) => format!(
            "Removed {d} duplicate {} from your library.",
            if d == 1 { "copy" } else { "copies" }
        ),
        (d, p, b) => format!(
            "Removed {d} duplicate {}; kept {p} protected and skipped {b}.",
            if d == 1 { "copy" } else { "copies" }
        ),
    };

    Ok((result, should_scan))
}

// --- Low-Bitrate & Format Finder ---

// A badge replaces the upgrade button. A job for a different release, or one
// without an exact song ID, must not hide a copy's own upgrade action.
fn find_upgrade_status(jobs: &[ArchivalUpgradeJob], song_id: &str) -> Option<String> {
    jobs.iter()
        .find(|j| j.navidrome_song_id.as_deref() == Some(song_id))
        .map(|j| j.status.as_str().to_string())
}

/// Lists low-bitrate or format-filtered tracks inside the caller's owned folders, annotated with
/// verified MusicBrainz match eligibility (`archival_eligible`) and active FLAC upgrade status.
pub(crate) async fn list_low_bitrate_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    query: &LowBitrateQuery,
) -> Result<LowBitrateReport, Failure> {
    if let Some(ref fid) = query.folder_id {
        folders::owned_in(db, ctx, fid).await?;
    }

    let format_filter = query
        .format
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let exclude_lossless = format_filter.is_none();
    let max_bitrate = match (query.max_bitrate_kbps, format_filter.as_ref()) {
        (Some(kbps), _) => Some(kbps),
        (None, Some(_)) => None,
        (None, None) => Some(LOW_BITRATE_DEFAULT_MAX_KBPS),
    };

    let browse_res = browse::browse_library(
        db,
        navi,
        ctx,
        music_path,
        BrowseQuery {
            kind: BrowseKind::Songs,
            folder_id: query.folder_id.clone(),
            format: format_filter,
            max_bitrate_kbps: max_bitrate,
            missing: Some(false),
            sort: BrowseSort::Artist,
            ..Default::default()
        },
    )
    .await?;

    let recently_deleted =
        crate::core::catalog::load_recently_deleted_song_ids(Some(db), &ctx.user_id).await;
    let upgrade_jobs = archival::list_for_user_in(db, ctx)
        .await
        .unwrap_or_default();

    let BrowseItems::Songs(songs) = browse_res.items else {
        return Ok(LowBitrateReport::default());
    };

    let mut filtered: Vec<LowBitrateTrackItem> = songs
        .into_iter()
        .filter_map(|row| {
            if recently_deleted.contains(&row.song.song_id) {
                return None;
            }
            let folder = row.song.folder?;
            let format = row.song.format.unwrap_or_default();
            if exclude_lossless && is_lossless_format(&format) {
                return None;
            }
            let bitrate_kbps = row.song.bitrate_kbps.unwrap_or(0);
            let artist = row.song.artist.unwrap_or_default();
            let album = row.song.album.unwrap_or_default();
            let recording_mbid = row
                .song
                .recording_mbid
                .filter(|m| !m.trim().is_empty());
            let has_musicbrainz_match = recording_mbid.is_some();
            let is_own_folder = true;
            let archival_eligible =
                has_musicbrainz_match && is_own_folder && is_lossy_format(&format);
            let active_upgrade_status = find_upgrade_status(&upgrade_jobs, &row.song.song_id);

            Some(LowBitrateTrackItem {
                song_id: row.song.song_id,
                title: row.song.title,
                artist,
                album,
                album_id: row.song.album_id,
                format,
                bitrate_kbps,
                duration_secs: row.song.duration_s,
                folder_id: Some(folder.folder_id),
                folder_name: Some(folder.name),
                recording_mbid,
                has_musicbrainz_match,
                is_own_folder,
                archival_eligible,
                active_upgrade_status,
            })
        })
        .collect();

    // Sort lowest bitrate first so the worst-quality tracks are easiest to spot and upgrade.
    filtered.sort_by(|a, b| {
        a.bitrate_kbps
            .cmp(&b.bitrate_kbps)
            .then_with(|| a.artist.cmp(&b.artist))
            .then_with(|| a.title.cmp(&b.title))
    });

    let total = filtered.len();
    let limit = query
        .limit
        .unwrap_or(LOW_BITRATE_DEFAULT_LIMIT)
        .clamp(1, LOW_BITRATE_MAX_LIMIT);
    let offset = query.offset.min(total);
    let items = filtered.into_iter().skip(offset).take(limit).collect();

    Ok(LowBitrateReport {
        total,
        offset,
        limit,
        items,
    })
}

// --- Track Inspect & Retag / Rematch ---

/// Inspects a single track for the Track Inspector or Retag modal without exposing raw host OS
/// paths, internal importer error strings, or other household members' identities.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn inspect_track_in(
    db: &SqlitePool,
    listeners: &dyn Listeners,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    song_id: &str,
) -> Result<TrackInspectView, Failure> {
    let song_id = song_id.trim();
    if song_id.is_empty() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Track id is required.",
        ));
    }

    let entries = inspect::inspect_tracks(
        db,
        listeners,
        queue,
        music_path,
        ctx,
        &[song_id.to_string()],
        ctx.role.is_admin(),
    )
    .await?;

    let entry = entries.into_iter().next().ok_or_else(|| {
        Failure::new(
            FailureCode::UnknownHandle,
            Stage::LibraryCheck,
            RetryAdvice::NotRetryable,
            "This track could not be found in your library.",
        )
    })?;

    let inspected = entry.outcome?;
    let is_own_folder = if ctx.role.is_admin() {
        inspected
            .folder
            .as_ref()
            .and_then(|f| f.is_own)
            .unwrap_or(false)
    } else {
        inspected.folder.is_some()
    };
    let is_pending_discovery = inspected.pending_discovery.is_some();

    let can_relocate = if is_own_folder && !is_pending_discovery {
        match navidrome.navidrome_of(&ctx.id()).await {
            Ok(own_navi) => can_trigger_scan(db, navidrome, &ctx.id(), &own_navi)
                .await
                .unwrap_or(false),
            Err(_) => false,
        }
    } else {
        false
    };

    let has_synced_lyrics = inspected.sidecars.iter().any(|name| {
        Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lrc"))
    });
    let has_musicbrainz_match = inspected
        .song
        .recording_mbid
        .as_deref()
        .is_some_and(|m| !m.trim().is_empty())
        || inspected
            .beets
            .as_ref()
            .and_then(|b| b.recording_mbid.as_deref())
            .is_some_and(|m| !m.trim().is_empty());

    let album_artist = inspected
        .beets
        .as_ref()
        .map(|b| b.album_artist.clone())
        .filter(|s| !s.trim().is_empty());
    let disc_number = inspected.beets.as_ref().and_then(|b| b.disc).filter(|&d| d > 0);
    let genre = inspected
        .beets
        .as_ref()
        .map(|b| b.genre.clone())
        .filter(|s| !s.trim().is_empty());

    Ok(TrackInspectView {
        song_id: inspected.song_id,
        title: inspected.song.title,
        artist: inspected.song.artist.unwrap_or_default(),
        album: inspected.song.album.unwrap_or_default(),
        album_id: inspected.song.album_id,
        album_artist,
        year: inspected.song.year,
        track_number: inspected.song.track,
        disc_number,
        genre,
        format: inspected.song.format,
        bitrate_kbps: inspected.song.bitrate_kbps,
        duration_secs: inspected.song.duration_s.unwrap_or(0),
        has_cover_art: !inspected.album_art.is_empty(),
        has_synced_lyrics,
        has_musicbrainz_match,
        is_own_folder,
        folder_name: inspected.folder.map(|f| f.name),
        is_pending_discovery,
        can_relocate,
        visible_to_other_users: inspected.visible_to_other_users,
        own_playlists: inspected.playlists.into_iter().map(|p| p.name).collect(),
    })
}

fn sanitize_retag_warning(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("song_id") {
        "Your library is still refreshing the updated tags.".into()
    } else if lower.contains("sidecar") || lower.contains("cover") {
        "Track tags were updated, though a companion lyrics or cover file could not be moved."
            .into()
    } else if lower.contains("relocat") || lower.contains("scan") {
        "Tags were saved in place while waiting for your music server to finish scanning.".into()
    } else {
        "Tags were saved with a minor warning.".into()
    }
}

fn sanitize_retag_error(failure: &Failure) -> String {
    match failure.code {
        FailureCode::UnknownHandle => "This track could not be found in your library.".into(),
        FailureCode::DeleteOutsideLibrary => {
            "You can only edit tracks inside your own library folders.".into()
        }
        FailureCode::DeleteInUse => {
            "This track is currently part of an active download or import.".into()
        }
        FailureCode::InvalidInput => {
            let lower = failure.message.to_ascii_lowercase();
            if lower.contains("discovery") {
                "Keep this discovery pick in your library before editing its tags.".into()
            } else {
                failure.message.clone()
            }
        }
        _ => {
            let lower = failure.message.to_ascii_lowercase();
            if lower.contains("scan") {
                "Moving files requires automatic library refresh. Turn off file moving or add a library admin account in Settings."
                    .into()
            } else if lower.contains("match") || lower.contains("candidate") {
                "No close match was found automatically. Try picking a release or editing details directly."
                    .into()
            } else {
                "Could not update tags for this track right now.".into()
            }
        }
    }
}

/// Runs direct tag edits or automatic MusicBrainz rematching (with optional `dry_run` preview and
/// `relocate` 2-scan ID preservation) through `core::tracks::retag::retag_tracks`.
pub(crate) async fn retag_track_in(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    ctx: &UserCtx,
    req: TrackRetagRequest,
) -> Result<TrackRetagResponse, Failure> {
    let use_album_selection = matches!(
        req.mode,
        TrackRetagMode::Rematch {
            album_mode: true,
            ..
        }
    );
    let selection = match req
        .album_id
        .as_deref()
        .map(str::trim)
        .filter(|s| use_album_selection && !s.is_empty())
    {
        Some(aid) => TrackSelection::Album(aid.to_string()),
        None => {
            let sid = req.song_id.trim();
            if sid.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "Choose a track or album to update.",
                ));
            }
            TrackSelection::Songs(vec![sid.to_string()])
        }
    };

    let mode = match req.mode {
        TrackRetagMode::Direct(edits) => {
            if edits.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "Change at least one detail before saving.",
                ));
            }
            RetagMode::Direct(TagEdits {
                title: edits.title,
                artist: edits.artist,
                album: edits.album,
                album_artist: edits.album_artist,
                year: edits.year,
                track: edits.track_number,
                disc: edits.disc_number,
                genre: edits.genre,
                comment: None,
            })
        }
        TrackRetagMode::Rematch {
            album_mode,
            candidate,
        } => {
            let choice = match candidate {
                Some(pick) => DriverChoice::Pick {
                    data_source: pick.data_source,
                    id: pick.id,
                },
                None => DriverChoice::Auto,
            };
            RetagMode::Rematch { choice, album_mode }
        }
    };

    let core_req = RetagRequest {
        selection,
        mode,
        dry_run: req.dry_run,
        relocate: req.relocate,
    };

    let report = retag::retag_tracks(guard, navidrome, queue, ctx, &Origin::Ui, core_req).await?;

    let entries = report
        .entries
        .into_iter()
        .map(|entry| match entry.outcome {
            Ok(item) => TrackRetagEntryResult {
                song_id: item.song_id,
                status: item.status,
                title: item.song.title,
                artist: item.song.artist.unwrap_or_default(),
                album: item.song.album.unwrap_or_default(),
                year: item.song.year,
                track_number: item.song.track,
                song_id_preserved: item.song_id_preserved,
                candidates: item.candidates.or(entry.candidates),
                warnings: item
                    .warnings
                    .iter()
                    .map(|w| sanitize_retag_warning(w))
                    .collect(),
                error: None,
            },
            Err(failure) => TrackRetagEntryResult {
                song_id: entry.song_id,
                status: "error".into(),
                title: String::new(),
                artist: String::new(),
                album: String::new(),
                year: None,
                track_number: None,
                song_id_preserved: None,
                candidates: entry.candidates,
                warnings: Vec::new(),
                error: Some(sanitize_retag_error(&failure)),
            },
        })
        .collect();

    Ok(TrackRetagResponse {
        dry_run: report.dry_run,
        relocated: report.relocated,
        scan_status: report.scan_status,
        entries,
    })
}

// --- Plain-English System Readiness ---

/// Inputs gathered for composing the plain-English System Readiness checklist.
#[derive(Debug, Clone)]
pub(crate) struct ReadinessInputs {
    pub health: SystemHealth,
    pub scan_by: Option<ScanBy>,
    pub audio_analysis_available: bool,
    pub audio_analysis_analyzed: u64,
    pub audio_analysis_total: u64,
    pub audio_analysis_state: shared::endless::SonicIndexerState,
    pub music_path_problem: Option<String>,
    pub library_warning: Option<NavidromeLibraryWarning>,
    pub unreadable_listeners: Vec<UnreadableListener>,
}

/// Pure, unit-testable composer for `GET /api/system/readiness`.
///
/// Guarantees:
/// - Zero technical/ML jargon in any listener-facing text.
/// - Zero em dashes.
/// - Non-admin callers never receive host OS paths, env var names, raw `last_error` text,
///   or other household listeners' usernames.
pub(crate) fn compose_system_readiness(
    inputs: ReadinessInputs,
    is_admin: bool,
) -> SystemReadiness {
    let mut checks = Vec::with_capacity(8);

    // 1. Music Library Connection
    let music_server_check = if inputs.health.navidrome_online {
        ReadinessCheckItem {
            id: "music_server".into(),
            title: "Music Library Connection".into(),
            severity: ReadinessSeverity::Ready,
            summary: "Connected to your music server and ready to browse and play.".into(),
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        }
    } else {
        let tech = is_admin
            .then(|| {
                inputs
                    .health
                    .navidrome_failure
                    .as_ref()
                    .map(|f| f.message.clone())
            })
            .flatten();
        ReadinessCheckItem {
            id: "music_server".into(),
            title: "Music Library Connection".into(),
            severity: ReadinessSeverity::ActionNeeded,
            summary: "Your music server account is not connected right now.".into(),
            impact: Some(
                "Browsing your library, streaming playback, and Library Care tools need an active music server connection."
                    .into(),
            ),
            fix_hint: Some(
                "Connect your music server in Settings > Account to browse and play your music."
                    .into(),
            ),
            action_label: Some("Open Account".into()),
            action_route: Some("/settings?tab=account".into()),
            admin_only_fix: false,
            technical_detail: tech,
        }
    };
    checks.push(music_server_check);

    // 2. Automatic Library Refresh (Navidrome admin scanner access)
    let scanner_check = match inputs.scan_by {
        Some(ScanBy::Own) | Some(ScanBy::Another) => ReadinessCheckItem {
            id: "library_scanner".into(),
            title: "Automatic Library Refresh".into(),
            severity: ReadinessSeverity::Ready,
            summary: "New downloads, updated artwork, and tag edits appear automatically.".into(),
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        },
        Some(ScanBy::Unknown) => ReadinessCheckItem {
            id: "library_scanner".into(),
            title: "Automatic Library Refresh".into(),
            severity: ReadinessSeverity::Optional,
            summary: "Soulbeet will confirm automatic refresh access on your next library update."
                .into(),
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        },
        Some(ScanBy::Nobody) => ReadinessCheckItem {
            id: "library_scanner".into(),
            title: "Automatic Library Refresh".into(),
            severity: ReadinessSeverity::Attention,
            summary: "Automatic library refresh is not active yet.".into(),
            impact: Some(
                "New downloads, shared tracks, and file moves will wait for your music server's next scheduled scan."
                    .into(),
            ),
            fix_hint: Some(if is_admin {
                "Set up the Navidrome Admin Service in Settings > Connections for instant updates."
                    .into()
            } else {
                "Ask your server admin to link a library admin account for instant updates.".into()
            }),
            action_label: is_admin.then(|| "Open Connections".into()),
            action_route: is_admin.then(|| "/settings?tab=connections".into()),
            admin_only_fix: true,
            technical_detail: None,
        },
        None => ReadinessCheckItem {
            id: "library_scanner".into(),
            title: "Automatic Library Refresh".into(),
            severity: ReadinessSeverity::Attention,
            summary: "Could not verify automatic library refresh while the music server is offline."
                .into(),
            impact: Some(
                "Soulbeet checks automatic refresh access as soon as your music server reconnects."
                    .into(),
            ),
            fix_hint: Some("Reconnect your music server in Settings > Account.".into()),
            action_label: Some("Open Account".into()),
            action_route: Some("/settings?tab=account".into()),
            admin_only_fix: false,
            technical_detail: None,
        },
    };
    checks.push(scanner_check);

    // 3. Music Downloads
    let any_downloader_online =
        inputs.health.downloader_online || inputs.health.downloaders.iter().any(|d| d.online);
    let downloads_check = if any_downloader_online {
        let online_count = inputs
            .health
            .downloaders
            .iter()
            .filter(|d| d.online)
            .count();
        let total_count = inputs.health.downloaders.len();
        if total_count > 1 && online_count < total_count {
            let offline_names: Vec<&str> = inputs
                .health
                .downloaders
                .iter()
                .filter(|d| !d.online)
                .map(|d| d.name.as_str())
                .collect();
            ReadinessCheckItem {
                id: "downloads".into(),
                title: "Music Downloads".into(),
                severity: ReadinessSeverity::Attention,
                summary: format!(
                    "{online_count} of {total_count} download sources are currently reachable."
                ),
                impact: Some(
                    "Downloads will continue using your reachable sources, though fewer results may appear."
                        .into(),
                ),
                fix_hint: Some(if is_admin {
                    "Check offline download sources in Settings > Connections.".into()
                } else {
                    "Downloads are still working; ask your server admin if a secondary source stays offline."
                        .into()
                }),
                action_label: is_admin.then(|| "Open Connections".into()),
                action_route: is_admin.then(|| "/settings?tab=connections".into()),
                admin_only_fix: true,
                technical_detail: is_admin
                    .then(|| format!("Offline sources: {}", offline_names.join(", "))),
            }
        } else {
            ReadinessCheckItem {
                id: "downloads".into(),
                title: "Music Downloads".into(),
                severity: ReadinessSeverity::Ready,
                summary: "Download sources are online and ready to fetch music.".into(),
                impact: None,
                fix_hint: None,
                action_label: None,
                action_route: None,
                admin_only_fix: false,
                technical_detail: None,
            }
        }
    } else if inputs.health.downloaders.is_empty() && inputs.health.downloader_failure.is_none() {
        ReadinessCheckItem {
            id: "downloads".into(),
            title: "Music Downloads".into(),
            severity: ReadinessSeverity::Optional,
            summary: "Download sources are turned off.".into(),
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        }
    } else {
        let tech = is_admin
            .then(|| {
                inputs
                    .health
                    .downloader_failure
                    .as_ref()
                    .or_else(|| {
                        inputs
                            .health
                            .downloaders
                            .iter()
                            .find_map(|d| d.failure.as_ref())
                    })
                    .map(|f| f.message.clone())
            })
            .flatten();
        ReadinessCheckItem {
            id: "downloads".into(),
            title: "Music Downloads".into(),
            severity: ReadinessSeverity::ActionNeeded,
            summary: "No download source is currently reachable.".into(),
            impact: Some(
                "Searching for new downloads, Instant Play, and lossless upgrades cannot start until a download source is online."
                    .into(),
            ),
            fix_hint: Some(if is_admin {
                "Check your download sources in Settings > Connections.".into()
            } else {
                "Ask your server admin to check the download connection.".into()
            }),
            action_label: is_admin.then(|| "Open Connections".into()),
            action_route: is_admin.then(|| "/settings?tab=connections".into()),
            admin_only_fix: true,
            technical_detail: tech,
        }
    };
    checks.push(downloads_check);

    // 4. Library Tagging & Import
    let organizer_check = match inputs.health.importer.level {
        HealthLevel::Ready | HealthLevel::Checking => ReadinessCheckItem {
            id: "library_organizer".into(),
            title: "Library Tagging & Import".into(),
            severity: ReadinessSeverity::Ready,
            summary: "Track tagging, album matching, and library imports are ready.".into(),
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        },
        HealthLevel::Degraded => {
            let tech = is_admin.then(|| {
                inputs
                    .health
                    .importer
                    .issues
                    .iter()
                    .map(|i| format!("{}: {}", i.title, i.detail))
                    .collect::<Vec<_>>()
                    .join(" | ")
            });
            ReadinessCheckItem {
                id: "library_organizer".into(),
                title: "Library Tagging & Import".into(),
                severity: ReadinessSeverity::Attention,
                summary: "Track tagging is working with minor limitations.".into(),
                impact: Some(
                    "Some automatic artwork, lyrics, or volume leveling steps may be skipped during imports."
                        .into(),
                ),
                fix_hint: Some(if is_admin {
                    "Review importer diagnostics in Settings > System.".into()
                } else {
                    "Imports still work; ask your server admin to review the importer setup."
                        .into()
                }),
                action_label: None,
                action_route: None,
                admin_only_fix: true,
                technical_detail: tech.filter(|s| !s.is_empty()),
            }
        }
        HealthLevel::Broken => {
            let tech = is_admin.then(|| {
                inputs
                    .health
                    .importer
                    .issues
                    .iter()
                    .map(|i| format!("{}: {}", i.title, i.detail))
                    .collect::<Vec<_>>()
                    .join(" | ")
            });
            ReadinessCheckItem {
                id: "library_organizer".into(),
                title: "Library Tagging & Import".into(),
                severity: ReadinessSeverity::ActionNeeded,
                summary: "Track tagging and importing need attention before new files can be added."
                    .into(),
                impact: Some(
                    "New downloads and tag edits cannot finish until the library organizer is repaired."
                        .into(),
                ),
                fix_hint: Some(if is_admin {
                    "Check the server importer diagnostics and configuration.".into()
                } else {
                    "Ask your server admin to check the library organizer setup.".into()
                }),
                action_label: None,
                action_route: None,
                admin_only_fix: true,
                technical_detail: tech.filter(|s| !s.is_empty()),
            }
        }
    };
    checks.push(organizer_check);

    // 5. Audio Analysis (never red/alarmist when optional add-on is not installed)
    let audio_check = if !inputs.audio_analysis_available {
        ReadinessCheckItem {
            id: "audio_analysis".into(),
            title: "Audio Analysis".into(),
            severity: ReadinessSeverity::Optional,
            summary: if inputs.audio_analysis_state == shared::endless::SonicIndexerState::Disabled
            {
                "Audio analysis is turned off on this server. Your library, mixes, and Endless Playback still work normally.".into()
            } else {
                "The full edition can match songs by how they sound. Your library, mixes, and Endless Playback still work normally.".into()
            },
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        }
    } else {
        let summary = match inputs.audio_analysis_state {
            shared::endless::SonicIndexerState::Indexing if inputs.audio_analysis_total > 0 => {
                format!(
                    "Analyzing your library in the background ({} of {} tracks ready).",
                    inputs.audio_analysis_analyzed, inputs.audio_analysis_total
                )
            }
            shared::endless::SonicIndexerState::Paused => {
                "Audio analysis is currently paused.".into()
            }
            shared::endless::SonicIndexerState::Yielding => {
                "Audio analysis is waiting for active downloads to finish.".into()
            }
            _ if inputs.audio_analysis_total > 0 => format!(
                "Ready ({} of {} tracks analyzed).",
                inputs.audio_analysis_analyzed, inputs.audio_analysis_total
            ),
            _ => "Audio analysis is enabled and ready.".into(),
        };
        ReadinessCheckItem {
            id: "audio_analysis".into(),
            title: "Audio Analysis".into(),
            severity: ReadinessSeverity::Ready,
            summary,
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        }
    };
    checks.push(audio_check);

    // 6. Storage & Folder Access
    let storage_check = match inputs.health.storage.level {
        HealthLevel::Ready | HealthLevel::Checking => ReadinessCheckItem {
            id: "storage".into(),
            title: "Storage & Folder Access".into(),
            severity: ReadinessSeverity::Ready,
            summary: "Music storage and download folders are writable and healthy.".into(),
            impact: None,
            fix_hint: None,
            action_label: None,
            action_route: None,
            admin_only_fix: false,
            technical_detail: None,
        },
        HealthLevel::Degraded => {
            let tech = is_admin.then(|| {
                inputs
                    .health
                    .storage
                    .issues
                    .iter()
                    .map(|i| format!("{}: {}", i.title, i.detail))
                    .collect::<Vec<_>>()
                    .join(" | ")
            });
            ReadinessCheckItem {
                id: "storage".into(),
                title: "Storage & Folder Access".into(),
                severity: ReadinessSeverity::Attention,
                summary: "Library storage is working with a configuration warning.".into(),
                impact: Some(
                    "Sharing tracks or moving downloads may take extra time or disk space.".into(),
                ),
                fix_hint: Some(if is_admin {
                    "Make sure your downloads and library folders share the same storage mount and are writable."
                        .into()
                } else {
                    "Library storage needs attention from your server admin.".into()
                }),
                action_label: None,
                action_route: None,
                admin_only_fix: true,
                technical_detail: tech.filter(|s| !s.is_empty()),
            }
        }
        HealthLevel::Broken => {
            let tech = is_admin.then(|| {
                inputs
                    .health
                    .storage
                    .issues
                    .iter()
                    .map(|i| format!("{}: {}", i.title, i.detail))
                    .collect::<Vec<_>>()
                    .join(" | ")
            });
            ReadinessCheckItem {
                id: "storage".into(),
                title: "Storage & Folder Access".into(),
                severity: ReadinessSeverity::ActionNeeded,
                summary: "Music storage folders are not writable right now.".into(),
                impact: Some(
                    "Saving new downloads, cover art, lyrics, and tag edits will fail until storage is writable."
                        .into(),
                ),
                fix_hint: Some(if is_admin {
                    "Make sure your downloads and library folders share the same storage mount and are writable."
                        .into()
                } else {
                    "Library storage needs attention from your server admin.".into()
                }),
                action_label: None,
                action_route: None,
                admin_only_fix: true,
                technical_detail: tech.filter(|s| !s.is_empty()),
            }
        }
    };
    checks.push(storage_check);

    // 7 & 8. Admin-only path isolation & household delete protection checks
    if is_admin {
        let mut path_details = Vec::new();
        if let Some(ref prob) = inputs.music_path_problem {
            path_details.push(prob.clone());
        }
        if let Some(ref warn) = inputs.library_warning {
            path_details.push(warn.message.clone());
        }
        if path_details.is_empty() {
            checks.push(ReadinessCheckItem {
                id: "library_paths".into(),
                title: "Folder Isolation & Path Mapping".into(),
                severity: ReadinessSeverity::Ready,
                summary: "Library paths align cleanly with your music server.".into(),
                impact: None,
                fix_hint: None,
                action_label: None,
                action_route: None,
                admin_only_fix: true,
                technical_detail: None,
            });
        } else {
            let (label, route) = if inputs.library_warning.is_some() {
                ("Open Users & Libraries", "/settings?tab=users")
            } else {
                ("Open My Library", "/settings?tab=library")
            };
            checks.push(ReadinessCheckItem {
                id: "library_paths".into(),
                title: "Folder Isolation & Path Mapping".into(),
                severity: ReadinessSeverity::Attention,
                summary: "Library path alignment or personal folder isolation needs review.".into(),
                impact: Some(
                    "Personal libraries may overlap the shared default library, or file edits may miss tracks."
                        .into(),
                ),
                fix_hint: Some(
                    "Check that your library path matches your music server and personal folders do not overlap the shared default library."
                        .into(),
                ),
                action_label: Some(label.into()),
                action_route: Some(route.into()),
                admin_only_fix: true,
                technical_detail: Some(path_details.join(" | ")),
            });
        }

        if inputs.unreadable_listeners.is_empty() {
            checks.push(ReadinessCheckItem {
                id: "household_protection".into(),
                title: "Household Delete Protection".into(),
                severity: ReadinessSeverity::Ready,
                summary: "All linked household accounts can be checked before shared tracks are removed."
                    .into(),
                impact: None,
                fix_hint: None,
                action_label: None,
                action_route: None,
                admin_only_fix: true,
                technical_detail: None,
            });
        } else {
            let count = inputs.unreadable_listeners.len();
            let detail = inputs
                .unreadable_listeners
                .iter()
                .map(|u| format!("{} ({})", u.username, u.error))
                .collect::<Vec<_>>()
                .join(", ");
            checks.push(ReadinessCheckItem {
                id: "household_protection".into(),
                title: "Household Delete Protection".into(),
                severity: ReadinessSeverity::Attention,
                summary: format!(
                    "{count} household {} could not be checked for shared track ratings.",
                    if count == 1 { "account" } else { "accounts" }
                ),
                impact: Some(
                    "Shared tracks stay safely protected from deletion until every linked household account is readable."
                        .into(),
                ),
                fix_hint: Some(
                    "Review the affected accounts under Deletion Checks in Settings > My Library."
                        .into(),
                ),
                action_label: Some("Open My Library".into()),
                action_route: Some("/settings?tab=library".into()),
                admin_only_fix: true,
                technical_detail: Some(detail),
            });
        }
    }

    let overall = ReadinessSeverity::worst_actionable(checks.iter().map(|c| c.severity));
    SystemReadiness {
        overall,
        checks,
        checked_at: chrono::Utc::now().to_rfc3339(),
    }
}

/// Probes live system health, scanner capability, audio analysis, and (for admins) path/library/
/// household protection checks in parallel, returning a unified plain-English `SystemReadiness`.
pub(crate) async fn gather_system_readiness(ctx: &UserCtx) -> SystemReadiness {
    let is_admin = ctx.role.is_admin();

    let (health, scan_access, library_warning, unreadable_listeners) = tokio::join!(
        crate::core::health::system_health(ctx),
        probe_scan_by(ctx),
        async {
            if is_admin {
                crate::core::navidrome_libraries::inspect_library_warning().await
            } else {
                None
            }
        },
        async {
            if is_admin {
                crate::models::navidrome_read_failure::NavidromeReadFailureRow::all_in(
                    &crate::db::DB,
                )
                .await
                .unwrap_or_default()
            } else {
                Vec::new()
            }
        },
    );

    let sonic_status = crate::core::sonic::SONIC.status();
    let music_path_problem = if is_admin {
        crate::config::CONFIG.navidrome_music_path_problem()
    } else {
        None
    };

    compose_system_readiness(
        ReadinessInputs {
            health,
            scan_by: scan_access,
            audio_analysis_available: sonic_status.available,
            audio_analysis_analyzed: sonic_status.analyzed_tracks,
            audio_analysis_total: sonic_status.total_tracks,
            audio_analysis_state: sonic_status.state,
            music_path_problem,
            library_warning,
            unreadable_listeners,
        },
        is_admin,
    )
}

async fn probe_scan_by(ctx: &UserCtx) -> Option<ScanBy> {
    let client = crate::services::navidrome_client_for_user(&ctx.user_id)
        .await
        .ok()?;
    let own_user = client.get_own_user().await.ok()?;
    let user_id = ctx.id();
    SCAN_ROLES.learn(
        &user_id,
        &client,
        own_user.admin_role,
        std::time::Instant::now(),
    );
    scan::scan_by(
        &crate::db::DB,
        &ServerNavidrome,
        &SCAN_ROLES,
        &user_id,
        own_user.admin_role,
    )
    .await
    .ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use shared::download::{ArchivalUpgradeOutcome, TriggerArchivalUpgradeRequest};
    use shared::endless::SonicIndexerState;
    use shared::system::{DownloaderHealth, HealthIssue, ImporterHealth, StorageHealth};

    use super::*;
    use crate::auth::{Role, UserCtx};
    use crate::core::delete_guard::test_support::{mtime, Library};
    use crate::core::jobs::runner::Acquire;
    use crate::core::test_ctx;
    use crate::models::deletion_review::DeletionReviewRow;
    use crate::test_navidrome::{NavidromeFor, NavidromeStub};

    fn admin_ctx(user_id: &str) -> UserCtx {
        UserCtx {
            user_id: user_id.into(),
            username: user_id.into(),
            role: Role::Admin,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn native_song_json(
        id: &str,
        path: &str,
        title: &str,
        artist: &str,
        album: &str,
        library_path: &str,
        suffix: &str,
        bit_rate: u32,
        size: u64,
        mbid: Option<&str>,
    ) -> serde_json::Value {
        json!({
            "id": id,
            "path": path,
            "title": title,
            "artist": artist,
            "album": album,
            "albumArtist": artist,
            "albumId": format!("al-{id}"),
            "size": size,
            "libraryId": 1,
            "libraryPath": library_path,
            "missing": false,
            "updatedAt": mtime(),
            "suffix": suffix,
            "bitRate": bit_rate,
            "trackNumber": 1,
            "year": 2021,
            "duration": 210.0,
            "mbzRecordingID": mbid,
        })
    }

    #[tokio::test]
    async fn audit_enforces_per_user_scoping_and_rejects_foreign_folder() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music").to_string_lossy().into_owned();
        lib.write("alice/AlbA/01.flac", b"alice-audio");
        lib.write("bob/AlbB/01.flac", b"bob-audio");

        let songs = json!([
            native_song_json(
                "s-alice",
                "alice/AlbA/01.flac",
                "Alice Song",
                "Artist A",
                "Album A",
                &music_root,
                "flac",
                900,
                1000,
                None,
            ),
            native_song_json(
                "s-bob",
                "bob/AlbB/01.flac",
                "Bob Song",
                "Artist B",
                "Album B",
                &music_root,
                "mp3",
                128,
                500,
                None,
            ),
        ]);

        let stub = NavidromeStub::start();
        let body = songs.to_string();
        stub.answer("/api/song", &[&body, &body]);
        stub.header("/api/song", "X-Total-Count", "2");

        // Regular user Alice auditing all her folders must NEVER see Bob's missing MBID or lyrics.
        let report = run_audit_in(
            &lib.db,
            &stub.client(),
            None,
            &test_ctx("alice"),
            None,
            Some(25),
        )
        .await
        .unwrap();

        assert_eq!(report.summary.total_songs_in_navidrome, 1);
        assert_eq!(report.summary.missing_mbids, 1);
        assert_eq!(report.missing_mbids[0].song_id, "s-alice");
        assert!(
            report.folders_audited[0].path.is_none(),
            "non-admin audit must not expose raw host filesystem paths"
        );

        // Passing Bob's folder_id as Alice must fail with UnknownHandle (409).
        let err = run_audit_in(
            &lib.db,
            &stub.client(),
            None,
            &test_ctx("alice"),
            Some("bob-music"),
            Some(25),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, FailureCode::UnknownHandle);

        // Admin auditing own folder receives host path metadata.
        let admin_report = run_audit_in(
            &lib.db,
            &stub.client(),
            None,
            &admin_ctx("alice"),
            None,
            Some(25),
        )
        .await
        .unwrap();
        assert!(admin_report.folders_audited[0].path.is_some());
    }

    #[tokio::test]
    async fn duplicates_rank_lossless_keep_and_reject_foreign_folder() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music").to_string_lossy().into_owned();
        lib.write("alice/Radiohead/flac.flac", b"flac-data");
        lib.write("alice/Radiohead/mp3.mp3", b"mp3");
        lib.write("bob/Other/a.mp3", b"a");
        lib.write("bob/Other/b.mp3", b"b");

        let songs = json!([
            native_song_json(
                "s-mp3",
                "alice/Radiohead/mp3.mp3",
                "Weird Fishes",
                "Radiohead",
                "In Rainbows",
                &music_root,
                "mp3",
                192,
                3,
                Some("rec-1"),
            ),
            native_song_json(
                "s-flac",
                "alice/Radiohead/flac.flac",
                "Weird Fishes",
                "Radiohead",
                "In Rainbows",
                &music_root,
                "flac",
                942,
                9,
                Some("rec-1"),
            ),
            native_song_json(
                "s-bob-1",
                "bob/Other/a.mp3",
                "Bob Track",
                "Bob Artist",
                "Bob Album",
                &music_root,
                "mp3",
                192,
                3_000_000,
                None,
            ),
            native_song_json(
                "s-bob-2",
                "bob/Other/b.mp3",
                "Bob Track",
                "Bob Artist",
                "Bob Album",
                &music_root,
                "mp3",
                320,
                5_000_000,
                None,
            ),
        ]);

        let stub = NavidromeStub::start();
        let body = songs.to_string();
        stub.answer("/api/song", &[&body]);
        stub.header("/api/song", "X-Total-Count", "4");

        let report = list_duplicates_in(&lib.db, &stub.client(), None, &test_ctx("alice"), None)
            .await
            .unwrap();

        assert_eq!(
            report.total_groups, 1,
            "Bob-only duplicate group must be hidden from Alice"
        );
        assert_eq!(report.total_extra_copies, 1);
        assert_eq!(
            report.groups[0].recommended_keep_song_id.as_deref(),
            Some("s-flac")
        );
        assert_eq!(report.groups[0].copies[0].song_id, "s-flac");
        assert!(report.groups[0].copies[0].is_lossless);
        assert!(report.groups[0].copies[0].is_own_folder);
        let group = &report.groups[0];
        assert_eq!(
            group.lower_quality_copies().map(|c| c.song_id.as_str()).collect::<Vec<_>>(),
            ["s-mp3"]
        );

        let mut uncertain = group.clone();
        uncertain.same_recording = None;
        assert!(uncertain.lower_quality_copies().next().is_none());
        let mut missing_keeper = group.clone();
        missing_keeper.recommended_keep_song_id = Some("gone".into());
        assert!(missing_keeper.lower_quality_copies().next().is_none());
        let mut foreign_keeper = group.clone();
        foreign_keeper.copies[0].is_own_folder = false;
        assert!(foreign_keeper.lower_quality_copies().next().is_none());
        let mut tied = group.clone();
        tied.copies[0].format = Some("mp3".into());
        tied.copies[0].is_lossless = false;
        tied.copies[0].bitrate_kbps = Some(192);
        assert!(tied.lower_quality_copies().next().is_none());
        tied.copies[0].bitrate_kbps = Some(320);
        assert_eq!(tied.lower_quality_copies().count(), 1);

        let err = list_duplicates_in(
            &lib.db,
            &stub.client(),
            None,
            &test_ctx("alice"),
            Some("bob-music"),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, FailureCode::UnknownHandle);
    }

    #[tokio::test]
    async fn different_recordings_with_matching_titles_are_left_for_individual_review() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music").to_string_lossy().into_owned();
        lib.write("alice/Choir/live.mp3", b"live");
        lib.write("alice/Choir/studio.flac", b"studio");
        let songs = json!([
            native_song_json(
                "a", "alice/Choir/live.mp3", "Silent Night", "Marrow Choir", "Live",
                &music_root, "mp3", 192, 4_000_000, Some("6a09041b-0f79-3278-88d9-0552dd28d37f"),
            ),
            native_song_json(
                "b", "alice/Choir/studio.flac", "Silent Night", "Marrow Choir", "Winter Songs",
                &music_root, "flac", 942, 32_000_000, Some("0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c"),
            ),
        ]);
        let stub = NavidromeStub::start();
        stub.answer("/api/song", &[&songs.to_string()]);
        stub.header("/api/song", "X-Total-Count", "2");
        let report = list_duplicates_in(&lib.db, &stub.client(), None, &test_ctx("alice"), None)
            .await
            .unwrap();
        let group = &report.groups[0];
        assert_eq!(group.same_recording, Some(false));
        assert_eq!(group.copies.len(), 2);
        assert!(group.recommended_keep_song_id.is_none());
        assert!(group.lower_quality_copies().next().is_none());
    }

    fn manual_copy(id: &str) -> DuplicateSelection {
        DuplicateSelection {
            song_id: id.into(),
            keep_song_id: None,
        }
    }

    fn suggested_copy(id: &str, keep: &str) -> DuplicateSelection {
        DuplicateSelection {
            song_id: id.into(),
            keep_song_id: Some(keep.into()),
        }
    }

    #[tokio::test]
    async fn discovery_and_missing_copies_cannot_justify_deleting_the_permanent_copy() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music");
        let staged = "alice/Discovery/Balanced/sample.flac";
        let permanent = "alice/Dups/song.mp3";
        lib.pending_track(
            "t1",
            "alice-music",
            "Balanced",
            &music_root.join(staged),
            Some("temp"),
        )
        .await;
        let records = [
            ("temp", staged, "flac", 942),
            ("gone", "alice/Dups/gone.flac", "flac", 980),
            ("permanent", permanent, "mp3", 128),
        ];
        let mut songs = Vec::new();
        for (id, path, format, bitrate) in records {
            let song = native_song_json(
                id,
                path,
                "Song",
                "Band",
                "Debut",
                music_root.to_str().unwrap(),
                format,
                bitrate,
                5,
                Some("rec-1"),
            );
            lib.song(id, path, b"audio");
            lib.fake
                .file(serde_json::from_value(song.clone()).unwrap(), "al1");
            songs.push(song);
        }
        std::fs::remove_file(music_root.join("alice/Dups/gone.flac")).unwrap();
        let stub = NavidromeStub::start();
        stub.answer("/api/song", &[&json!(songs).to_string()]);
        stub.header("/api/song", "X-Total-Count", "3");
        let alice = test_ctx("alice");
        let report = list_duplicates_in(&lib.db, &stub.client(), None, &alice, None)
            .await
            .unwrap();
        assert_eq!(
            report.groups[0].recommended_keep_song_id.as_deref(),
            Some("permanent")
        );
        assert!(report.groups[0].lower_quality_copies().next().is_none());
        let guard = lib.guard();
        for keeper in ["temp", "gone"] {
            let preview =
                preview_duplicate_delete_in(&guard, &alice, &[suggested_copy("permanent", keeper)])
                    .await
                    .unwrap();
            assert_eq!(preview.blocked_count, 1);
            assert!(preview.confirmation.is_none());
        }
        let manual = preview_duplicate_delete_in(&guard, &alice, &[manual_copy("permanent")])
            .await
            .unwrap();
        assert_eq!(manual.confirmation.unwrap().song_ids, ["permanent"]);
    }

    #[tokio::test]
    async fn automatic_removal_rechecks_the_exact_keeper_and_recording() {
        let lib = Library::new().await;
        let keeper = "alice/Dups/better.flac";
        let target = "alice/Dups/song.mp3";
        lib.song("best", keeper, b"flac");
        lib.song("low", target, b"mp3");
        let best = NativeSong {
            mbz_recording_id: Some("rec-1".into()),
            ..lib.record("best")
        };
        lib.fake.file(best.clone(), "al1");
        lib.fake.file(
            NativeSong {
                mbz_recording_id: Some("rec-1".into()),
                suffix: "mp3".into(),
                bit_rate: 128,
                ..lib.record("low")
            },
            "al1",
        );
        let guard = lib.guard();
        let alice = test_ctx("alice");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let batch = [suggested_copy("low", "best")];
        assert!(preview_duplicate_delete_in(
            &guard,
            &alice,
            &[batch[0].clone(), manual_copy("best")],
        )
        .await
        .is_err());
        for change in ["recording", "file", "missing", "none"] {
            lib.write(keeper, b"flac");
            lib.fake.file(best.clone(), "al1");
            let preview = preview_duplicate_delete_in(&guard, &alice, &batch)
                .await
                .unwrap();
            let confirmation = preview.confirmation.unwrap();
            let path = lib.root.join("music").join(keeper);
            match change {
                "recording" => lib.fake.file(
                    NativeSong {
                        mbz_recording_id: Some("rec-2".into()),
                        ..best.clone()
                    },
                    "al1",
                ),
                "file" => {
                    std::fs::rename(&path, path.with_extension("old")).unwrap();
                    lib.write(keeper, b"swap");
                }
                "missing" => std::fs::remove_file(path).unwrap(),
                _ => {}
            }
            let (result, scan) =
                execute_duplicate_delete_in(&guard, &acq.queue, &alice, &confirmation)
                    .await
                    .unwrap();
            assert_eq!(scan, change == "none", "{change}");
            assert_eq!(
                result.blocked_count,
                usize::from(change != "none"),
                "{change}"
            );
            assert_eq!(
                lib.root.join("music").join(target).exists(),
                change != "none"
            );
        }
    }

    #[tokio::test]
    async fn duplicate_delete_guard_preview_and_execute_enforce_live_multi_listener_veto_and_toctou() {
        let lib = Library::new().await;
        lib.song("s-unshared", "alice/Dups/unshared.mp3", b"1234567890");
        lib.song("s-shared", "alice/Dups/shared.mp3", b"1234567890");
        lib.song("s-raced", "alice/Dups/raced.mp3", b"1234567890");

        lib.fake.rates("bob", "s-shared", 5);

        let guard = lib.guard();
        let alice = test_ctx("alice");
        let batch = vec![
            manual_copy("s-unshared"),
            manual_copy("s-shared"),
            manual_copy("s-raced"),
        ];

        // 1. Preview detects 2 deletable (s-unshared, s-raced) and 1 protected (s-shared).
        let preview = preview_duplicate_delete_in(&guard, &alice, &batch)
            .await
            .unwrap();
        assert_eq!(preview.deletable_count, 2);
        assert_eq!(preview.protected_count, 1);
        assert_eq!(preview.blocked_count, 0);
        assert_eq!(preview.reclaimable_bytes, 20);
        let shared_preview = preview
            .entries
            .iter()
            .find(|e| e.song_id == "s-shared")
            .unwrap();
        assert!(!shared_preview.guard.can_delete);
        assert!(!shared_preview.guard.other_listeners.is_empty());
        assert!(
            !shared_preview
                .guard
                .block_reason
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("bob"),
            "guard preview must never leak another listener's username"
        );

        let confirmed = preview.confirmation.unwrap();
        assert_eq!(confirmed.song_ids, ["s-unshared", "s-raced"]);

        // Bob changes both songs between review and execution. A fresh review
        // would now allow the previously protected song, but this one must not.
        lib.fake.rates("bob", "s-shared", 0);
        lib.fake.stars("bob", "s-raced");
        let fresh = preview_duplicate_delete_in(&guard, &alice, &batch).await.unwrap();
        assert_eq!(fresh.confirmation.unwrap().song_ids, ["s-unshared", "s-shared"]);

        let (acq, _) = Acquire::for_test(lib.db.clone());
        let mut expanded = confirmed.clone();
        expanded.song_ids = batch.into_iter().map(|s| s.song_id).collect();
        assert!(execute_duplicate_delete_in(&guard, &acq.queue, &alice, &expanded).await.is_err());
        assert!(take_review(&test_ctx("bob").id(), &confirmed).is_err());
        let (exec, should_scan) = execute_duplicate_delete_in(&guard, &acq.queue, &alice, &confirmed)
            .await
            .unwrap();

        assert!(should_scan);
        assert_eq!(exec.deleted_count, 1);
        assert_eq!(exec.protected_count, 1);
        assert_eq!(exec.entries.len(), 2);
        assert!(!exec.entries.iter().any(|e| e.song_id == "s-shared"));
        assert!(take_review(&alice.id(), &confirmed).is_err(), "single use");
        assert_eq!(exec.blocked_count, 0);
        assert_eq!(exec.reclaimed_bytes, 10);

        // Both the initially protected and newly protected copies remain.
        assert!(!lib.root.join("music/alice/Dups/unshared.mp3").exists());
        assert!(lib.root.join("music/alice/Dups/shared.mp3").exists());
        assert!(lib.root.join("music/alice/Dups/raced.mp3").exists());

        // Deletion audit row was recorded for s-unshared only.
        let history = DeletionReviewRow::history_in(&lib.db, "alice", 10)
            .await
            .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].song_id, "s-unshared");
    }

    #[tokio::test]
    async fn duplicate_review_rejects_replaced_files_and_has_no_action_for_blocked_only() {
        let lib = Library::new().await;
        lib.song("reviewed", "alice/Dups/first.mp3", b"first");
        let guard = lib.guard();
        let alice = test_ctx("alice");
        let batch = [manual_copy("reviewed")];
        let preview = preview_duplicate_delete_in(&guard, &alice, &batch).await.unwrap();
        let confirmed = preview.confirmation.unwrap();
        lib.song("reviewed", "alice/Dups/other.mp3", b"other");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let (result, scan) = execute_duplicate_delete_in(&guard, &acq.queue, &alice, &confirmed)
            .await
            .unwrap();
        assert!(!scan);
        assert_eq!(result.blocked_count, 1);
        assert!(lib.root.join("music/alice/Dups/other.mp3").exists());
        assert!(lib.root.join("music/alice/Dups/first.mp3").exists());

        lib.fake.stars("bob", "reviewed");
        let blocked = preview_duplicate_delete_in(&guard, &alice, &batch).await.unwrap();
        assert!(blocked.confirmation.is_none());
    }

    #[tokio::test]
    async fn low_bitrate_flags_unmatched_tracks_ineligible_and_joins_active_upgrades() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music").to_string_lossy().into_owned();
        lib.write("alice/Lo/matched.mp3", b"a");
        lib.write("alice/Lo/anthology.mp3", b"d");
        lib.write("alice/Lo/unmatched.mp3", b"b");
        lib.write("bob/Lo/bob.mp3", b"c");

        let songs = json!([
            native_song_json(
                "s-matched",
                "alice/Lo/matched.mp3",
                "Matched Song",
                "Artist A",
                "Album A",
                &music_root,
                "mp3",
                128,
                2_000_000,
                Some("rec-mbid-1"),
            ),
            native_song_json(
                "s-anthology",
                "alice/Lo/anthology.mp3",
                "Matched Song",
                "Artist A",
                "Anthology",
                &music_root,
                "mp3",
                128,
                2_000_000,
                Some("rec-mbid-1"),
            ),
            native_song_json(
                "s-unmatched",
                "alice/Lo/unmatched.mp3",
                "Unmatched Song",
                "Artist A",
                "Album A",
                &music_root,
                "mp3",
                192,
                3_000_000,
                None,
            ),
            native_song_json(
                "s-bob",
                "bob/Lo/bob.mp3",
                "Bob Low",
                "Artist B",
                "Album B",
                &music_root,
                "mp3",
                128,
                2_000_000,
                Some("rec-mbid-bob"),
            ),
        ]);

        // Execute the real archival upgrade pipeline on both tracks:
        // 1. Matched track enqueues cleanly;
        // 2. Unmatched track returns SkippedUnmatched (matching our archival_eligible = false flag).
        let alice = test_ctx("alice");
        let enqueued = archival::enqueue_on_keep_in(
            &lib.db,
            &alice,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("s-matched".into()),
                discovery_track_id: None,
                artist: "Artist A".into(),
                title: "Matched Song".into(),
                album: Some("Album A".into()),
                recording_mbid: Some("rec-mbid-1".into()),
                folder_id: Some("alice-music".into()),
                codec: Some("mp3".into()),
                duration_s: Some(210),
                trigger_reason: "manual".into(),
            },
        )
        .await
        .unwrap();
        assert!(matches!(enqueued, ArchivalUpgradeOutcome::Enqueued { .. }));

        let skipped = archival::enqueue_on_keep_in(
            &lib.db,
            &alice,
            &TriggerArchivalUpgradeRequest {
                navidrome_song_id: Some("s-unmatched".into()),
                discovery_track_id: None,
                artist: "Artist A".into(),
                title: "Unmatched Song".into(),
                album: Some("Album A".into()),
                recording_mbid: None,
                folder_id: Some("alice-music".into()),
                codec: Some("mp3".into()),
                duration_s: Some(210),
                trigger_reason: "manual".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(skipped, ArchivalUpgradeOutcome::SkippedUnmatched);

        let stub = NavidromeStub::start();
        let body = songs.to_string();
        stub.answer("/api/song", &[&body]);
        stub.header("/api/song", "X-Total-Count", "4");

        let report = list_low_bitrate_in(
            &lib.db,
            &stub.client(),
            None,
            &test_ctx("alice"),
            &LowBitrateQuery {
                max_bitrate_kbps: Some(256),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(
            report.total, 3,
            "Bob's low-bitrate track must be excluded from Alice's results"
        );
        let matched = report
            .items
            .iter()
            .find(|i| i.song_id == "s-matched")
            .unwrap();
        assert!(matched.has_musicbrainz_match);
        assert!(matched.archival_eligible);
        assert_eq!(matched.active_upgrade_status.as_deref(), Some("queued"));

        let anthology = report
            .items
            .iter()
            .find(|i| i.song_id == "s-anthology")
            .unwrap();
        assert!(anthology.archival_eligible);
        assert!(anthology.active_upgrade_status.is_none());

        let unmatched = report
            .items
            .iter()
            .find(|i| i.song_id == "s-unmatched")
            .unwrap();
        assert!(!unmatched.has_musicbrainz_match);
        assert!(
            !unmatched.archival_eligible,
            "unmatched track must be flagged ineligible so UI offers Fix Match First"
        );
    }

    #[test]
    fn system_readiness_classifies_optional_calmly_and_redacts_admin_details_for_listeners() {
        // 1. Healthy server with optional audio analysis absent => overall Ready.
        let healthy = compose_system_readiness(
            ReadinessInputs {
                health: SystemHealth {
                    downloader_online: true,
                    downloader_failure: None,
                    downloaders: vec![DownloaderHealth {
                        id: "slskd".into(),
                        name: "Soulseek".into(),
                        online: true,
                        failure: None,
                    }],
                    importer: ImporterHealth {
                        level: HealthLevel::Ready,
                        issues: vec![],
                        facts: vec![],
                    },
                    navidrome_online: true,
                    navidrome_failure: None,
                    storage: StorageHealth {
                        level: HealthLevel::Ready,
                        issues: vec![],
                        facts: vec![],
                    },
                },
                scan_by: Some(ScanBy::Own),
                audio_analysis_available: false,
                audio_analysis_analyzed: 0,
                audio_analysis_total: 0,
                audio_analysis_state: SonicIndexerState::Unavailable,
                music_path_problem: None,
                library_warning: None,
                unreadable_listeners: vec![],
            },
            false,
        );
        assert_eq!(healthy.overall, ReadinessSeverity::Ready);
        let audio = healthy
            .checks
            .iter()
            .find(|c| c.id == "audio_analysis")
            .unwrap();
        assert_eq!(audio.severity, ReadinessSeverity::Optional);

        // 2. Degraded server with sensitive host paths, env var names, and usernames.
        let degraded_inputs = ReadinessInputs {
            health: SystemHealth {
                downloader_online: false,
                downloader_failure: Some(Failure::new(
                    FailureCode::BackendUnreachable,
                    Stage::SourceSearch,
                    RetryAdvice::SameSourceLater,
                    "slskd http://10.0.0.5:5030 connection refused",
                )),
                downloaders: vec![],
                importer: ImporterHealth {
                    level: HealthLevel::Broken,
                    issues: vec![HealthIssue {
                        severity: HealthLevel::Broken,
                        title: "beets config".into(),
                        detail: "/data/beets/config.yaml missing".into(),
                    }],
                    facts: vec![],
                },
                navidrome_online: true,
                navidrome_failure: None,
                storage: StorageHealth {
                    level: HealthLevel::Degraded,
                    issues: vec![HealthIssue {
                        severity: HealthLevel::Degraded,
                        title: "mount mismatch".into(),
                        detail: "/mnt/secret_storage != /downloads".into(),
                    }],
                    facts: vec![],
                },
            },
            scan_by: Some(ScanBy::Nobody),
            audio_analysis_available: false,
            audio_analysis_analyzed: 0,
            audio_analysis_total: 0,
            audio_analysis_state: SonicIndexerState::Unavailable,
            music_path_problem: Some("NAVIDROME_MUSIC_PATH does not exist at /srv/music".into()),
            library_warning: Some(NavidromeLibraryWarning {
                default_library_path: "/srv/music".into(),
                overlapping_user_paths: vec!["/srv/music/bob".into()],
                message: "Default library overlaps /srv/music/bob".into(),
            }),
            unreadable_listeners: vec![UnreadableListener {
                username: "secret_bob".into(),
                error: "invalid password".into(),
                since: "2026-12-01T00:00:00Z".into(),
            }],
        };

        let mut no_sources = degraded_inputs.clone();
        no_sources.health.downloader_failure = None;
        let report = compose_system_readiness(no_sources, true);
        let downloads = report.checks.iter().find(|c| c.id == "downloads").unwrap();
        assert_eq!(downloads.severity, ReadinessSeverity::Optional);
        assert!(downloads.action_route.is_none());

        let listener_view = compose_system_readiness(degraded_inputs.clone(), false);
        assert_eq!(listener_view.overall, ReadinessSeverity::ActionNeeded);
        assert_eq!(listener_view.checks.len(), 6);
        assert!(listener_view.checks.iter().all(|check| {
            !check.admin_only_fix || (check.action_label.is_none() && check.action_route.is_none())
        }));
        let listener_json = serde_json::to_string(&listener_view).unwrap();
        for forbidden in [
            "secret_bob",
            "/mnt/secret_storage",
            "/data/beets",
            "NAVIDROME_MUSIC_PATH",
            "10.0.0.5",
            "Sonic",
            "embedding",
            "Beets",
            "OpenSubsonic",
            "\u{2014}",
        ] {
            assert!(
                !listener_json.contains(forbidden),
                "listener readiness leaked forbidden string '{forbidden}': {listener_json}"
            );
        }

        let admin_view = compose_system_readiness(degraded_inputs.clone(), true);
        assert_eq!(admin_view.checks.len(), 8);
        for (id, label, tab) in [
            ("library_scanner", "Open Connections", "connections"),
            ("downloads", "Open Connections", "connections"),
            ("library_paths", "Open Users & Libraries", "users"),
            ("household_protection", "Open My Library", "library"),
        ] {
            let check = admin_view.checks.iter().find(|c| c.id == id).unwrap();
            assert_eq!(check.action_label.as_deref(), Some(label), "{id}");
            assert_eq!(
                check.action_route,
                Some(format!("/settings?tab={tab}")),
                "{id}"
            );
        }
        assert!(admin_view
            .checks
            .iter()
            .any(|c| c.id == "library_paths" && c.technical_detail.is_some()));
        assert!(admin_view
            .checks
            .iter()
            .any(|c| c.id == "household_protection" && c.technical_detail.is_some()));
        let admin_json = serde_json::to_string(&admin_view).unwrap();
        assert!(!admin_json.contains('\u{2014}'));

        let mut offline = degraded_inputs;
        offline.library_warning = None;
        offline.health.navidrome_online = false;
        offline.scan_by = None;
        let admin = compose_system_readiness(offline.clone(), true);
        let paths = admin
            .checks
            .iter()
            .find(|c| c.id == "library_paths")
            .unwrap();
        assert_eq!(paths.action_route.as_deref(), Some("/settings?tab=library"));
        let listener = compose_system_readiness(offline, false);
        for id in ["music_server", "library_scanner"] {
            let check = listener.checks.iter().find(|c| c.id == id).unwrap();
            assert_eq!(check.action_label.as_deref(), Some("Open Account"));
            assert_eq!(check.action_route.as_deref(), Some("/settings?tab=account"));
        }
    }

    #[tokio::test]
    async fn retag_track_rejects_empty_edits_and_foreign_folder_in_integration() {
        let lib = Library::new().await;
        let stub = NavidromeStub::start();
        let navi_of = NavidromeFor(Ok(stub.client()));
        let (acq, _) = Acquire::for_test(lib.db.clone());

        // Empty direct edits rejected upfront.
        let empty_err = retag_track_in(
            &lib.guard(),
            &navi_of,
            &acq.queue,
            &test_ctx("alice"),
            TrackRetagRequest {
                song_id: "s1".into(),
                album_id: None,
                mode: TrackRetagMode::Direct(Default::default()),
                dry_run: true,
                relocate: false,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(empty_err.code, FailureCode::InvalidInput);

        // Non-admin Alice attempting to retag a song in Bob's folder receives a per-entry error.
        lib.song("s-bob", "bob/B/y.flac", b"audio");

        let resp = retag_track_in(
            &lib.guard(),
            &navi_of,
            &acq.queue,
            &test_ctx("alice"),
            TrackRetagRequest {
                song_id: "s-bob".into(),
                album_id: None,
                mode: TrackRetagMode::Direct(shared::library_care::DirectTagEdits {
                    title: Some("Hijacked".into()),
                    ..Default::default()
                }),
                dry_run: true,
                relocate: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(resp.entries.len(), 1);
        assert_eq!(resp.entries[0].status, "error");
        assert!(resp.entries[0].error.is_some());
    }

    #[tokio::test]
    async fn direct_retag_ignores_album_id_and_targets_only_single_song() {
        let lib = Library::new().await;
        let stub = NavidromeStub::start();
        let navi_of = NavidromeFor(Ok(stub.client()));
        let (acq, _) = Acquire::for_test(lib.db.clone());

        lib.song("s-a1", "alice/Alb/01.flac", b"audio-1");
        lib.song("s-a2", "alice/Alb/02.flac", b"audio-2");

        // Even if a caller passes `album_id: Some("al1")` (which contains s1, s-a1, s-a2) with
        // Direct mode, only `song_id` must be updated so sibling album tracks are never overwritten.
        let resp = retag_track_in(
            &lib.guard(),
            &navi_of,
            &acq.queue,
            &test_ctx("alice"),
            TrackRetagRequest {
                song_id: "s-a1".into(),
                album_id: Some("al1".into()),
                mode: TrackRetagMode::Direct(shared::library_care::DirectTagEdits {
                    title: Some("Only Track One".into()),
                    track_number: Some(1),
                    ..Default::default()
                }),
                dry_run: true,
                relocate: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(resp.entries.len(), 1);
        assert_eq!(resp.entries[0].song_id, "s-a1");
        assert_eq!(resp.entries[0].status, "would_retag");
    }

    #[tokio::test]
    async fn recently_deleted_songs_are_excluded_from_duplicates_audit_and_low_bitrate() {
        let lib = Library::new().await;
        let uid = format!("del-race-{}", uuid::Uuid::new_v4());
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) VALUES (?, ?, 'x', 'cipher')",
        )
        .bind(&uid)
        .bind(&uid)
        .execute(&lib.db)
        .await
        .unwrap();
        lib.folder(&uid, "u-music", "music/delrace", false).await;

        let music_root = lib.root.join("music").to_string_lossy().into_owned();
        lib.write("delrace/A/keep.flac", b"audio-keep");
        // Note: `gone.mp3` was already unlinked from disk, but Navidrome hasn't rescanned yet.
        crate::core::catalog::record_recently_deleted_songs(&uid, &["s-gone".into()]);

        let songs = json!([
            native_song_json(
                "s-keep",
                "delrace/A/keep.flac",
                "Ghost Song",
                "Artist X",
                "Album X",
                &music_root,
                "flac",
                900,
                20_000_000,
                Some("rec-x"),
            ),
            native_song_json(
                "s-gone",
                "delrace/A/gone.mp3",
                "Ghost Song",
                "Artist X",
                "Album X",
                &music_root,
                "mp3",
                128,
                2_000_000,
                Some("rec-x"),
            ),
        ]);

        let stub = NavidromeStub::start();
        let body = songs.to_string();
        stub.answer("/api/song", &[&body, &body, &body]);
        stub.header("/api/song", "X-Total-Count", "2");

        let ctx = test_ctx(&uid);

        let dups = list_duplicates_in(&lib.db, &stub.client(), None, &ctx, None)
            .await
            .unwrap();
        assert_eq!(
            dups.total_groups, 0,
            "deleted copy must not resurrect a duplicate group before Navidrome rescans"
        );

        let audit = run_audit_in(&lib.db, &stub.client(), None, &ctx, None, None)
            .await
            .unwrap();
        assert_eq!(
            audit.summary.missing_in_navidrome, 0,
            "recently deleted song must not appear as File missing in audit"
        );

        let low = list_low_bitrate_in(
            &lib.db,
            &stub.client(),
            None,
            &ctx,
            &LowBitrateQuery {
                max_bitrate_kbps: Some(256),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            low.total, 0,
            "recently deleted low-bitrate track must be hidden before Navidrome rescans"
        );
    }

    #[tokio::test]
    async fn default_low_bitrate_excludes_lossless_codecs_unless_explicitly_requested() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music").to_string_lossy().into_owned();
        lib.write("alice/Lo/mono.flac", b"a");
        lib.write("alice/Lo/lossy.mp3", b"b");

        let songs = json!([
            native_song_json(
                "s-mono-flac",
                "alice/Lo/mono.flac",
                "Quiet Ambient Mono",
                "Artist M",
                "Album M",
                &music_root,
                "flac",
                192,
                5_000_000,
                Some("rec-m1"),
            ),
            native_song_json(
                "s-mp3",
                "alice/Lo/lossy.mp3",
                "Compressed Track",
                "Artist M",
                "Album M",
                &music_root,
                "mp3",
                192,
                3_000_000,
                Some("rec-m2"),
            ),
        ]);

        let stub = NavidromeStub::start();
        let body = songs.to_string();
        stub.answer("/api/song", &[&body, &body]);
        stub.header("/api/song", "X-Total-Count", "2");

        let default_report = list_low_bitrate_in(
            &lib.db,
            &stub.client(),
            None,
            &test_ctx("alice"),
            &LowBitrateQuery {
                format: None,
                max_bitrate_kbps: Some(256),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(default_report.total, 1);
        assert_eq!(default_report.items[0].song_id, "s-mp3");

        let explicit_flac = list_low_bitrate_in(
            &lib.db,
            &stub.client(),
            None,
            &test_ctx("alice"),
            &LowBitrateQuery {
                format: Some("flac".into()),
                max_bitrate_kbps: Some(256),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(explicit_flac.total, 1);
        assert_eq!(explicit_flac.items[0].song_id, "s-mono-flac");
    }
}
