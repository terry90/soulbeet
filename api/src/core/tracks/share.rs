//! User-to-user track and album sharing via filesystem hardlinks (with cross-FS
//! reflink/copy fallback), beets registration, Navidrome scan, and audit history.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use shared::notifications::{
    NotificationKind, ShareBatchDetailDto, ShareBatchTrackDto, ShareBatchTrackStatus,
    ShareNotificationPayload, UserNotificationDto,
};
use shared::recommendation::normalize_for_matching;
use soulbeet::navidrome::models::NativeSong;
use soulbeet::{ImportMode, ImportOutcome, ImportedItem, RegisterDuplicates, SkipReason};
use sqlx::SqlitePool;
use tracing::{info, warn};

use super::link::{link_or_copy_file, predict_link_mode, share_sidecars};
use super::migrate_legacy::partition_paths_for_registration;
use super::{
    find_sidecars, is_inside_discovery, is_under_discovery_root, trigger_and_wait_scan,
    wait_for_idle_scan, ScanWaitOutcome, TrackSelection, ALBUM_MAX_TRACKS, IDLE_SCAN_WAIT_MAX,
    SCAN_WAIT_MAX, SONGS_PER_CALL,
};
use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::{paths, rules, Guard};
use crate::core::index::NavidromeOf;
use crate::folder_policy::{canonical_folder_path, PolicyFolder, PolicyRows};
use crate::import_queue::ImportQueue;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::legacy_folder::LegacyFolder;
use crate::models::track_share::{LinkMode, NewTrackShare, ShareOrigin, TrackShareRow};
use crate::models::user::User;
use crate::models::user_settings::UserSettings;
use crate::services::NavidromeLookupError;

/// Why a source track or album cannot be shared (or why some tracks in an album will be skipped).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareBlockReason {
    LegacyFolder,
    PendingDiscovery,
    OtherUsersLibrary,
    OutsideLibrary,
    FileUnavailable,
    NotAudio,
    NotFound,
}

impl ShareBlockReason {
    /// Deterministic priority so multi-track albums with mixed block reasons report a consistent
    /// dominant reason even under concurrent fetching.
    fn priority(self) -> u8 {
        match self {
            Self::LegacyFolder => 1,
            Self::PendingDiscovery => 2,
            Self::OtherUsersLibrary => 3,
            Self::OutsideLibrary => 4,
            Self::FileUnavailable => 5,
            Self::NotAudio => 6,
            Self::NotFound => 7,
        }
    }

    /// Clear user-facing explanation that never leaks another user's username or filesystem paths.
    pub fn user_message(self, is_album: bool, partial: bool) -> String {
        match (self, is_album, partial) {
            (Self::LegacyFolder, _, true) => {
                "Some tracks in this album are still in a legacy shared folder and will be skipped until an administrator migrates them."
            }
            (Self::LegacyFolder, true, false) => {
                "This album is in a legacy shared folder and cannot be shared until an administrator migrates it to your personal library."
            }
            (Self::LegacyFolder, false, false) => {
                "This track is in a legacy shared folder and cannot be shared until an administrator migrates it to your personal library."
            }
            (Self::PendingDiscovery, _, true) => {
                "Some tracks in this album are still in Discovery and will be skipped until promoted to your library."
            }
            (Self::PendingDiscovery, _, false) => {
                "Discovery tracks must be promoted to your personal library before sharing."
            }
            (Self::OtherUsersLibrary, _, true) => {
                "Some tracks in this album belong to another user's library and will be skipped."
            }
            (Self::OtherUsersLibrary, true, false) => {
                "This album belongs to another user's library and cannot be shared from your account."
            }
            (Self::OtherUsersLibrary, false, false) => {
                "This track belongs to another user's library and cannot be shared from your account."
            }
            (Self::OutsideLibrary, _, true) => {
                "Some tracks in this album are outside your personal library folder and will be skipped."
            }
            (Self::OutsideLibrary, true, false) => {
                "This album is outside your personal library folder and cannot be shared."
            }
            (Self::OutsideLibrary, false, false) => {
                "This track is outside your personal library folder and cannot be shared."
            }
            (Self::FileUnavailable, _, true) => {
                "Some tracks in this album could not be located on disk and will be skipped."
            }
            (Self::FileUnavailable, true, false) => {
                "The audio files for this album are currently unavailable on disk and cannot be shared."
            }
            (Self::FileUnavailable, false, false) => {
                "The audio file for this track is currently unavailable on disk and cannot be shared."
            }
            (Self::NotAudio, _, true) => {
                "Some items in this album are not supported audio files and will be skipped."
            }
            (Self::NotAudio, _, false) => {
                "This file is not a supported audio track and cannot be shared."
            }
            (Self::NotFound, true, false) => {
                "This album could not be found in your Navidrome library."
            }
            (Self::NotFound, _, true) => {
                "Some tracks in this album could not be found in your Navidrome library and will be skipped."
            }
            (Self::NotFound, false, false) => {
                "This track could not be found in your Navidrome library."
            }
        }
        .to_string()
    }
}

/// Pre-check result for sharing a track or album: eligible recipients (with duplicate
/// counts when at least one track is shareable) plus source shareability counts and reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTargetCheck {
    pub recipients: Vec<ShareRecipient>,
    pub shareable_track_count: usize,
    pub unshareable_track_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<ShareBlockReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_message: Option<String>,
}

/// Public recipient summary safe to return to non-admin users.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareRecipient {
    pub user_id: String,
    pub username: String,
    /// When queried for a specific track or album, how many of the target's
    /// shareable tracks are already present in this recipient's library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_track_count: Option<usize>,
    /// When queried for a specific track or album, total shareable tracks
    /// checked (1 for a track, N for an album).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_track_count: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareItemStatus {
    Shared,
    WouldShare,
    AlreadyInLibrary,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShareResultEntry {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub recipient_user_id: String,
    pub recipient_username: String,
    pub status: ShareItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_mode: Option<LinkMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_song_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShareTracksReport {
    pub batch_id: String,
    pub dry_run: bool,
    pub shared_count: usize,
    pub already_in_library_count: usize,
    pub failed_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_status: Option<String>,
    pub entries: Vec<ShareResultEntry>,
    /// Notifications persisted to `user_notifications` in `guard.db` for each recipient.
    /// Callers broadcast these over WebSocket and spawn async Web Push delivery.
    #[serde(skip)]
    pub created_notifications: Vec<(String, UserNotificationDto)>,
}

pub struct ShareTracksRequest {
    pub selection: TrackSelection,
    pub recipient_user_ids: Vec<String>,
    pub dry_run: bool,
    pub origin: ShareOrigin,
}

/// Lists eligible share recipients and, when `selection` is provided, annotates
/// each recipient with how many of the target's shareable tracks are already in
/// their personal library.
pub async fn list_recipients_with_status(
    ctx: &UserCtx,
    selection: Option<TrackSelection>,
) -> Result<Vec<ShareRecipient>, Failure> {
    let guard = Guard::live();
    list_recipients_for_target(&guard, ctx, selection).await
}

/// Evaluates source-track shareability and recipient ownership for `selection`.
pub async fn check_share_target_with_status(
    ctx: &UserCtx,
    selection: Option<TrackSelection>,
) -> Result<ShareTargetCheck, Failure> {
    let guard = Guard::live();
    check_share_target_in(&guard, ctx, selection).await
}

async fn recipient_candidates_in(
    db: &SqlitePool,
    ctx: &UserCtx,
) -> Result<Vec<(User, Folder)>, Failure> {
    let users = User::get_all_in(db)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    let mut candidates = Vec::new();
    for u in users {
        if u.id == ctx.user_id {
            continue;
        }
        let settings = UserSettings::get_in(db, &u.id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?;
        if !settings.accept_shares {
            continue;
        }
        if let Some(folder) = Folder::get_for_user_in(db, &u.id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?
        {
            candidates.push((u, folder));
        }
    }
    candidates.sort_by_key(|(u, _)| u.username.to_lowercase());
    Ok(candidates)
}

pub(crate) async fn list_recipients_in(
    db: &SqlitePool,
    ctx: &UserCtx,
) -> Result<Vec<ShareRecipient>, Failure> {
    let candidates = recipient_candidates_in(db, ctx).await?;
    Ok(candidates
        .into_iter()
        .map(|(u, _)| ShareRecipient {
            user_id: u.id,
            username: u.username,
            owned_track_count: None,
            total_track_count: None,
        })
        .collect())
}

struct SourceShareContext {
    policy_folders: Vec<PolicyFolder>,
    pending_song_ids: HashSet<String>,
    pending_paths: HashSet<PathBuf>,
    unmigrated_legacy_roots: Vec<PathBuf>,
}

impl SourceShareContext {
    async fn load(db: &SqlitePool, user_id: &str) -> Result<Self, Failure> {
        let rows = PolicyRows::load_in(db)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?;
        let (policy_folders, _) = rows.inputs();

        let pending_discovery = DiscoveryTrackRow::pending_for_user_in(db, user_id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?;
        let pending_song_ids = pending_discovery
            .iter()
            .filter_map(|t| t.song_id.clone())
            .collect();
        let pending_raw_paths: Vec<String> = pending_discovery
            .into_iter()
            .map(|t| t.path)
            .collect();

        let legacy_raw = LegacyFolder::unmigrated_paths_for_user_in(db, user_id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?;

        let (pending_paths, unmigrated_legacy_roots) = tokio::task::spawn_blocking(move || {
            let pending_paths: HashSet<PathBuf> = pending_raw_paths
                .into_iter()
                .filter_map(|raw| std::fs::canonicalize(&raw).ok())
                .collect();
            let mut unmigrated_legacy_roots = Vec::new();
            for raw in legacy_raw {
                let p =
                    canonical_folder_path(Path::new(&raw)).unwrap_or_else(|_| PathBuf::from(raw));
                if !unmigrated_legacy_roots.contains(&p) {
                    unmigrated_legacy_roots.push(p);
                }
            }
            (pending_paths, unmigrated_legacy_roots)
        })
        .await
        .map_err(|e| {
            Failure::new(
                FailureCode::ShareFailed,
                Stage::Share,
                RetryAdvice::SameSourceLater,
                format!("Could not resolve library paths: {e}"),
            )
        })?;

        Ok(Self {
            policy_folders,
            pending_song_ids,
            pending_paths,
            unmigrated_legacy_roots,
        })
    }

    fn is_inside_unmigrated_legacy(&self, file: &Path) -> bool {
        self.unmigrated_legacy_roots
            .iter()
            .any(|root| file != root && file.starts_with(root))
    }
}

struct TrackBlock {
    reason: ShareBlockReason,
    failure: Failure,
}

/// Shared classifier validating whether `song` (already fetched for `sender`) is shareable
/// from `sender`'s personal library, or returning the exact [`ShareBlockReason`] and
/// non-leaking [`Failure`] explaining why it is blocked.
async fn classify_source_song(
    guard: &Guard<'_>,
    src_ctx: &SourceShareContext,
    sender: &UserId,
    song: NativeSong,
) -> Result<CheckedTrack, (NativeSong, TrackBlock)> {
    if src_ctx.pending_song_ids.contains(&song.id) {
        let reason = ShareBlockReason::PendingDiscovery;
        return Err((
            song,
            TrackBlock {
                reason,
                failure: Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NeedsUser,
                    reason.user_message(false, false),
                ),
            },
        ));
    }

    let legacy_refs: Vec<&Path> = src_ctx
        .unmigrated_legacy_roots
        .iter()
        .map(PathBuf::as_path)
        .collect();
    let (source_file, _) = match paths::local_file_learning_in_roots(
        guard.db,
        &song,
        guard.music_path,
        sender,
        &legacy_refs,
    )
    .await
    {
        Ok(found) => found,
        Err(fail) => {
            let reason = if fail.code == FailureCode::DeleteNotATrack {
                ShareBlockReason::NotAudio
            } else {
                ShareBlockReason::FileUnavailable
            };
            return Err((song, TrackBlock { reason, failure: fail }));
        }
    };

    if src_ctx.pending_paths.contains(&source_file)
        || is_inside_discovery(&source_file, &src_ctx.policy_folders)
    {
        let reason = ShareBlockReason::PendingDiscovery;
        return Err((
            song,
            TrackBlock {
                reason,
                failure: Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NeedsUser,
                    reason.user_message(false, false),
                ),
            },
        ));
    }

    let source_root = match rules::owning_folders(&source_file, &src_ctx.policy_folders, sender) {
        Ok(root) => root.to_path_buf(),
        Err(fail) => {
            let reason = if src_ctx.is_inside_unmigrated_legacy(&source_file) {
                ShareBlockReason::LegacyFolder
            } else if rules::deepest_registered_folder(
                &source_file,
                &src_ctx.policy_folders,
                sender,
            )
            .is_ok_and(|(folder, _)| folder.user_id != sender.to_string())
                || fail.message.contains("another user")
            {
                ShareBlockReason::OtherUsersLibrary
            } else {
                ShareBlockReason::OutsideLibrary
            };
            let retry = match reason {
                ShareBlockReason::LegacyFolder => RetryAdvice::NeedsUser,
                _ => RetryAdvice::NotRetryable,
            };
            let failure = Failure::new(
                FailureCode::DeleteOutsideLibrary,
                Stage::Share,
                retry,
                reason.user_message(false, false),
            );
            return Err((song, TrackBlock { reason, failure }));
        }
    };

    if let Err(fail) = rules::audio_file(&source_file) {
        return Err((
            song,
            TrackBlock {
                reason: ShareBlockReason::NotAudio,
                failure: fail,
            },
        ));
    }

    let rel_path = match source_file.strip_prefix(&source_root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_path_buf(),
        _ => {
            let reason = ShareBlockReason::OutsideLibrary;
            return Err((
                song,
                TrackBlock {
                    reason,
                    failure: Failure::new(
                        FailureCode::ShareFailed,
                        Stage::Share,
                        RetryAdvice::NotRetryable,
                        "Could not compute track relative path inside your library folder",
                    ),
                },
            ));
        }
    };

    Ok(CheckedTrack {
        song,
        source_root,
        source_file,
        rel_path,
    })
}

struct RecipientCheckCtx {
    user_id: String,
    target_root: PathBuf,
    pending_song_ids: HashSet<String>,
    pending_paths: HashSet<PathBuf>,
    navidrome_unavailable: AtomicBool,
}

impl RecipientCheckCtx {
    async fn load(db: &SqlitePool, user_id: &str, target_root: PathBuf) -> Result<Self, Failure> {
        let pending = DiscoveryTrackRow::pending_for_user_in(db, user_id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?;
        let pending_song_ids = pending.iter().filter_map(|t| t.song_id.clone()).collect();
        let pending_raw_paths: Vec<String> = pending.into_iter().map(|t| t.path).collect();
        let pending_paths = tokio::task::spawn_blocking(move || {
            pending_raw_paths
                .into_iter()
                .filter_map(|raw| std::fs::canonicalize(&raw).ok())
                .collect()
        })
        .await
        .map_err(|e| {
            Failure::new(
                FailureCode::ShareFailed,
                Stage::Share,
                RetryAdvice::SameSourceLater,
                format!("Could not resolve pending discovery paths: {e}"),
            )
        })?;
        Ok(Self {
            user_id: user_id.to_string(),
            target_root,
            pending_song_ids,
            pending_paths,
            navidrome_unavailable: AtomicBool::new(false),
        })
    }
}

const OWNERSHIP_CHECK_CONCURRENCY: usize = 8;

/// Lists eligible share recipients and optionally checks how many tracks of
/// `selection` each recipient already owns, using the same ownership and
/// duplicate predicates as [`share_tracks`].
pub(crate) async fn list_recipients_for_target(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    selection: Option<TrackSelection>,
) -> Result<Vec<ShareRecipient>, Failure> {
    check_share_target_in(guard, ctx, selection)
        .await
        .map(|check| check.recipients)
}

/// Evaluates source-track shareability BEFORE short-circuiting on empty recipients
/// and checks recipient duplicate counts ONLY for shareable tracks (skipping
/// `check_recipient_duplicate` completely when `shareable_track_count == 0` to
/// prevent cross-user probing).
pub(crate) async fn check_share_target_in(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    selection: Option<TrackSelection>,
) -> Result<ShareTargetCheck, Failure> {
    let candidates = recipient_candidates_in(guard.db, ctx).await?;
    let mut recipients: Vec<ShareRecipient> = candidates
        .iter()
        .map(|(u, _)| ShareRecipient {
            user_id: u.id.clone(),
            username: u.username.clone(),
            owned_track_count: None,
            total_track_count: None,
        })
        .collect();

    let Some(selection) = selection else {
        return Ok(ShareTargetCheck {
            recipients,
            shareable_track_count: 0,
            unshareable_track_count: 0,
            blocked_reason: None,
            blocked_message: None,
        });
    };

    let sender = UserId::new(&ctx.user_id);
    let is_album = matches!(selection, TrackSelection::Album(_));

    // 1. Resolve song IDs for the selection BEFORE short-circuiting on empty recipients.
    let song_ids: Vec<String> = match selection {
        TrackSelection::Songs(ids) => {
            let mut dedup = Vec::with_capacity(ids.len());
            let mut seen = HashSet::new();
            for raw in ids {
                let trimmed = raw.trim();
                if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                    dedup.push(trimmed.to_string());
                }
            }
            if dedup.is_empty() {
                return Ok(ShareTargetCheck {
                    recipients,
                    shareable_track_count: 0,
                    unshareable_track_count: 0,
                    blocked_reason: None,
                    blocked_message: None,
                });
            }
            if dedup.len() > SONGS_PER_CALL {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    format!("At most {SONGS_PER_CALL} songs may be checked per call"),
                ));
            }
            dedup
        }
        TrackSelection::Album(album_id) => {
            let trimmed = album_id.trim();
            if trimmed.is_empty() {
                return Ok(ShareTargetCheck {
                    recipients,
                    shareable_track_count: 0,
                    unshareable_track_count: 0,
                    blocked_reason: None,
                    blocked_message: None,
                });
            }
            let Some(album) = guard
                .listeners
                .album(&sender, trimmed)
                .await
                .map_err(|e| e.failure(Stage::Share, e.to_string()))?
            else {
                let reason = ShareBlockReason::NotFound;
                return Ok(ShareTargetCheck {
                    recipients,
                    shareable_track_count: 0,
                    unshareable_track_count: 0,
                    blocked_reason: Some(reason),
                    blocked_message: Some(reason.user_message(true, false)),
                });
            };
            if album.song.is_empty() {
                let reason = ShareBlockReason::NotFound;
                return Ok(ShareTargetCheck {
                    recipients,
                    shareable_track_count: 0,
                    unshareable_track_count: 0,
                    blocked_reason: Some(reason),
                    blocked_message: Some(reason.user_message(true, false)),
                });
            }
            if album.song.len() > ALBUM_MAX_TRACKS {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    format!("Album exceeds maximum {ALBUM_MAX_TRACKS} tracks per share call"),
                ));
            }
            let mut dedup = Vec::with_capacity(album.song.len());
            let mut seen = HashSet::new();
            for s in album.song {
                if seen.insert(s.id.clone()) {
                    dedup.push(s.id);
                }
            }
            dedup
        }
    };

    // 2. Load sender's folder policy, pending discovery tracks, and unmigrated legacy folders.
    let src_ctx = SourceShareContext::load(guard.db, &ctx.user_id).await?;

    // 3. Fetch source NativeSongs concurrently and classify shareability with the exact
    //    same rules as `share_tracks`.
    let fetched: Vec<Result<Option<NativeSong>, Failure>> = stream::iter(song_ids)
        .map(|sid| {
            let sender_ref = &sender;
            async move {
                guard
                    .listeners
                    .native_song(sender_ref, &sid)
                    .await
                    .map_err(|e| e.failure(Stage::Share, e.to_string()))
            }
        })
        .buffer_unordered(OWNERSHIP_CHECK_CONCURRENCY)
        .collect()
        .await;

    let mut tracks: Vec<CheckedTrack> = Vec::with_capacity(fetched.len());
    let mut unshareable_track_count = 0usize;
    let mut dominant_block: Option<ShareBlockReason> = None;
    let mut record_block = |reason: ShareBlockReason| {
        unshareable_track_count += 1;
        dominant_block = match dominant_block {
            Some(prev) if prev.priority() <= reason.priority() => Some(prev),
            _ => Some(reason),
        };
    };

    for item in fetched {
        let Some(song) = item? else {
            record_block(ShareBlockReason::NotFound);
            continue;
        };
        match classify_source_song(guard, &src_ctx, &sender, song).await {
            Ok(checked) => tracks.push(checked),
            Err((_, block)) => record_block(block.reason),
        }
    }

    let shareable_track_count = tracks.len();
    let partial = shareable_track_count > 0 && unshareable_track_count > 0;
    let blocked_reason = dominant_block;
    let blocked_message = blocked_reason.map(|r| r.user_message(is_album, partial));

    // When zero tracks are shareable (or there are no eligible recipients), skip
    // `check_recipient_duplicate` completely to prevent cross-user probing.
    if shareable_track_count == 0 || recipients.is_empty() {
        return Ok(ShareTargetCheck {
            recipients,
            shareable_track_count,
            unshareable_track_count,
            blocked_reason,
            blocked_message,
        });
    }

    let mut valid_recipients: Vec<(usize, RecipientCheckCtx)> = Vec::new();
    for (idx, (u, folder)) in candidates.iter().enumerate() {
        let folder_path = PathBuf::from(&folder.path);
        if let Ok(Ok(root)) =
            tokio::task::spawn_blocking(move || canonical_folder_path(&folder_path)).await
        {
            let rctx = RecipientCheckCtx::load(guard.db, &u.id, root).await?;
            valid_recipients.push((idx, rctx));
        }
    }

    // 4. Evaluate (recipient, track) ownership concurrently using the exact
    //    duplicate predicate.
    let checks: Vec<(usize, usize)> = valid_recipients
        .iter()
        .enumerate()
        .flat_map(|(vr_idx, _)| (0..tracks.len()).map(move |t_idx| (vr_idx, t_idx)))
        .collect();

    let results: Vec<(usize, bool)> = stream::iter(checks)
        .map(|(vr_idx, t_idx)| {
            let (recip_idx, ref rctx) = valid_recipients[vr_idx];
            let track = &tracks[t_idx];
            let policy_ref = &src_ctx.policy_folders;
            async move {
                let (exists, _) = check_recipient_duplicate(
                    guard,
                    rctx,
                    policy_ref,
                    &track.song,
                    &track.rel_path,
                    false,
                )
                .await;
                (recip_idx, exists)
            }
        })
        .buffer_unordered(OWNERSHIP_CHECK_CONCURRENCY)
        .collect()
        .await;

    let mut owned_counts = vec![0usize; recipients.len()];
    for (recip_idx, has_track) in results {
        if has_track {
            owned_counts[recip_idx] += 1;
        }
    }

    for (recip_idx, _) in valid_recipients {
        recipients[recip_idx].owned_track_count = Some(owned_counts[recip_idx]);
        recipients[recip_idx].total_track_count = Some(shareable_track_count);
    }

    Ok(ShareTargetCheck {
        recipients,
        shareable_track_count,
        unshareable_track_count,
        blocked_reason,
        blocked_message,
    })
}

/// Resolves usernames (case-insensitive) or user IDs to distinct Soulbeet user IDs.
pub(crate) async fn resolve_recipient_ids_in(
    db: &SqlitePool,
    ids: &[String],
    usernames: &[String],
) -> Result<Vec<String>, Failure> {
    let users = User::get_all_in(db)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for id in ids {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(u) = users.iter().find(|u| u.id == trimmed) else {
            return Err(Failure::new(
                FailureCode::UnknownHandle,
                Stage::Share,
                RetryAdvice::NotRetryable,
                format!("Unknown recipient user id '{trimmed}'"),
            ));
        };
        if seen.insert(u.id.clone()) {
            out.push(u.id.clone());
        }
    }

    for name in usernames {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(u) = users
            .iter()
            .find(|u| u.username.eq_ignore_ascii_case(trimmed))
        else {
            return Err(Failure::new(
                FailureCode::UnknownHandle,
                Stage::Share,
                RetryAdvice::NotRetryable,
                format!("Unknown recipient username '{trimmed}'"),
            ));
        };
        if seen.insert(u.id.clone()) {
            out.push(u.id.clone());
        }
    }

    if out.is_empty() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Share,
            RetryAdvice::NotRetryable,
            "Select at least one recipient user to share with",
        ));
    }

    Ok(out)
}

struct CheckedRecipient {
    user: User,
    target_root: PathBuf,
}

struct CheckedTrack {
    song: NativeSong,
    source_root: PathBuf,
    source_file: PathBuf,
    rel_path: PathBuf,
}

/// Shares tracks or an entire album from `ctx`'s library into one or more
/// recipient users' libraries via hardlinks (with cross-FS reflink/copy fallback).
pub(crate) async fn share_tracks(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    ctx: &UserCtx,
    req: ShareTracksRequest,
) -> Result<ShareTracksReport, Failure> {
    if req.recipient_user_ids.is_empty() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Share,
            RetryAdvice::NotRetryable,
            "Select at least one recipient user to share with",
        ));
    }

    let sender = UserId::new(&ctx.user_id);
    let batch_id = uuid::Uuid::new_v4().to_string();

    // 1. Validate recipients (consent + configured library folder + not self).
    let mut recipients: Vec<CheckedRecipient> = Vec::new();
    let mut seen_recipients = HashSet::new();
    for raw_id in &req.recipient_user_ids {
        if !seen_recipients.insert(raw_id.clone()) {
            continue;
        }
        if raw_id == &ctx.user_id {
            return Err(Failure::new(
                FailureCode::ShareSelfDisallowed,
                Stage::Share,
                RetryAdvice::NotRetryable,
                "You cannot share tracks to your own account",
            ));
        }
        let user = User::find_by_id_in(guard.db, raw_id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?
            .ok_or_else(|| {
                Failure::new(
                    FailureCode::UnknownHandle,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    format!("Recipient user '{raw_id}' not found"),
                )
            })?;
        let settings = UserSettings::get_in(guard.db, &user.id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?;
        if !settings.accept_shares {
            return Err(Failure::new(
                FailureCode::ShareRecipientDisabled,
                Stage::Share,
                RetryAdvice::NeedsUser,
                format!("{} has disabled incoming track shares", user.username),
            ));
        }
        let folder = Folder::get_for_user_in(guard.db, &user.id)
            .await
            .map_err(|e| database_failure(Stage::Share, e))?
            .ok_or_else(|| {
                Failure::new(
                    FailureCode::ShareNoTargetFolder,
                    Stage::Share,
                    RetryAdvice::NeedsUser,
                    format!("{} does not have a music library folder configured", user.username),
                )
            })?;
        let folder_path = PathBuf::from(&folder.path);
        let target_root = tokio::task::spawn_blocking(move || canonical_folder_path(&folder_path))
            .await
            .map_err(|e| {
                Failure::new(
                    FailureCode::ShareFailed,
                    Stage::Share,
                    RetryAdvice::SameSourceLater,
                    format!(
                        "Recipient {}'s library folder path could not be resolved: {e}",
                        user.username
                    ),
                )
            })?
            .map_err(|e| {
                Failure::new(
                    FailureCode::ShareFailed,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    format!(
                        "Recipient {}'s library folder path could not be resolved: {e}",
                        user.username
                    ),
                )
            })?;
        recipients.push(CheckedRecipient { user, target_root });
    }

    // 2. Resolve source song IDs from selection.
    let song_ids: Vec<String> = match &req.selection {
        TrackSelection::Songs(ids) => {
            if ids.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    "At least one song_id is required",
                ));
            }
            if ids.len() > SONGS_PER_CALL {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    format!("At most {SONGS_PER_CALL} songs may be shared per call"),
                ));
            }
            let mut dedup = Vec::with_capacity(ids.len());
            let mut seen = HashSet::new();
            for id in ids {
                if seen.insert(id.clone()) {
                    dedup.push(id.clone());
                }
            }
            dedup
        }
        TrackSelection::Album(album_id) => {
            let album = guard
                .listeners
                .album(&sender, album_id)
                .await
                .map_err(|e| e.failure(Stage::Share, e.to_string()))?
                .ok_or_else(|| {
                    Failure::new(
                        FailureCode::UnknownHandle,
                        Stage::Share,
                        RetryAdvice::NotRetryable,
                        "Album not found in your Navidrome library",
                    )
                })?;
            if album.song.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    "Album has no tracks to share",
                ));
            }
            if album.song.len() > ALBUM_MAX_TRACKS {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    format!("Album exceeds maximum {ALBUM_MAX_TRACKS} tracks per share call"),
                ));
            }
            album.song.into_iter().map(|s| s.id).collect()
        }
    };

    // 3. Load sender's folder policy, pending discovery tracks, and unmigrated legacy folders.
    let src_ctx = SourceShareContext::load(guard.db, &ctx.user_id).await?;
    let policy_folders = &src_ctx.policy_folders;

    let mut checked_tracks: Vec<CheckedTrack> = Vec::new();
    let mut entries: Vec<ShareResultEntry> = Vec::new();

    for song_id in &song_ids {
        let song = match guard.listeners.native_song(&sender, song_id).await {
            Ok(Some(s)) => s,
            Ok(None) => {
                for r in &recipients {
                    entries.push(failed_entry(
                        song_id,
                        "",
                        "",
                        "",
                        r,
                        Failure::new(
                            FailureCode::UnknownHandle,
                            Stage::Share,
                            RetryAdvice::NotRetryable,
                            "Song not found in your Navidrome library",
                        ),
                    ));
                }
                continue;
            }
            Err(e) => {
                let fail = e.failure(Stage::Share, e.to_string());
                for r in &recipients {
                    entries.push(failed_entry(song_id, "", "", "", r, fail.clone()));
                }
                continue;
            }
        };

        match classify_source_song(guard, &src_ctx, &sender, song).await {
            Ok(checked) => checked_tracks.push(checked),
            Err((song, block)) => {
                for r in &recipients {
                    entries.push(failed_entry(
                        &song.id,
                        &song.title,
                        &song.artist,
                        &song.album,
                        r,
                        block.failure.clone(),
                    ));
                }
            }
        }
    }

    // 4. Plan (and execute if !dry_run) each (track, recipient) pair.
    if !req.dry_run && !checked_tracks.is_empty() {
        if let Ok(own_navi) = navidrome.navidrome_of(&sender).await {
            let _ = wait_for_idle_scan(&own_navi, IDLE_SCAN_WAIT_MAX).await;
        }
    }

    struct LinkedRecord {
        entry_idx: usize,
        recipient_id: String,
        target_root: PathBuf,
        target_file: PathBuf,
        song: NativeSong,
        source_file: PathBuf,
        link_mode: LinkMode,
    }
    let mut linked: Vec<LinkedRecord> = Vec::new();
    let mut recipient_ctxs: Vec<RecipientCheckCtx> = Vec::with_capacity(recipients.len());
    for r in &recipients {
        recipient_ctxs.push(
            RecipientCheckCtx::load(guard.db, &r.user.id, r.target_root.clone()).await?,
        );
    }

    for track in &checked_tracks {
        for (r, rctx) in recipients.iter().zip(recipient_ctxs.iter()) {
            let target_file = r.target_root.join(&track.rel_path);
            let target_str = target_file.to_string_lossy().into_owned();

            // Defense-in-depth: never share into a recipient's Discovery folder.
            if is_under_discovery_root(&target_file, &r.target_root) {
                entries.push(failed_entry(
                    &track.song.id,
                    &track.song.title,
                    &track.song.artist,
                    &track.song.album,
                    r,
                    Failure::new(
                        FailureCode::InvalidInput,
                        Stage::Share,
                        RetryAdvice::NotRetryable,
                        "Refusing to share track into a recipient's Discovery folder",
                    ),
                ));
                continue;
            }

            // Check duplicate on disk or in recipient's permanent Navidrome library.
            let (already_present, existing_song_id) = check_recipient_duplicate(
                guard,
                rctx,
                policy_folders,
                &track.song,
                &track.rel_path,
                true,
            )
            .await;

            if already_present {
                entries.push(ShareResultEntry {
                    song_id: track.song.id.clone(),
                    title: track.song.title.clone(),
                    artist: track.song.artist.clone(),
                    album: track.song.album.clone(),
                    recipient_user_id: r.user.id.clone(),
                    recipient_username: r.user.username.clone(),
                    status: ShareItemStatus::AlreadyInLibrary,
                    link_mode: None,
                    target_path: Some(target_str),
                    target_song_id: existing_song_id,
                    failure: None,
                    warnings: Vec::new(),
                });
                continue;
            }

            if req.dry_run {
                let predicted = predict_link_mode(&track.source_file, &r.target_root);
                entries.push(ShareResultEntry {
                    song_id: track.song.id.clone(),
                    title: track.song.title.clone(),
                    artist: track.song.artist.clone(),
                    album: track.song.album.clone(),
                    recipient_user_id: r.user.id.clone(),
                    recipient_username: r.user.username.clone(),
                    status: ShareItemStatus::WouldShare,
                    link_mode: Some(predicted),
                    target_path: Some(target_str),
                    target_song_id: None,
                    failure: None,
                    warnings: Vec::new(),
                });
                continue;
            }

            let src_clone = track.source_file.clone();
            let dst_clone = target_file.clone();
            let folder_guards = queue
                .folder_locks()
                .read_pair(&track.source_root, &r.target_root)
                .await;
            let link_res = tokio::task::spawn_blocking(move || -> std::io::Result<(LinkMode, Vec<String>)> {
                let mode = link_or_copy_file(&src_clone, &dst_clone)?;
                let sidecars = find_sidecars(&src_clone);
                let warnings = match dst_clone.parent() {
                    Some(dst_dir) => share_sidecars(&sidecars, dst_dir, dst_clone.file_stem()),
                    None => Vec::new(),
                };
                Ok((mode, warnings))
            })
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))
            .and_then(|r| r);
            drop(folder_guards);

            match link_res {
                Ok((mode, warnings)) => {
                    let entry_idx = entries.len();
                    entries.push(ShareResultEntry {
                        song_id: track.song.id.clone(),
                        title: track.song.title.clone(),
                        artist: track.song.artist.clone(),
                        album: track.song.album.clone(),
                        recipient_user_id: r.user.id.clone(),
                        recipient_username: r.user.username.clone(),
                        status: ShareItemStatus::Shared,
                        link_mode: Some(mode),
                        target_path: Some(target_str),
                        target_song_id: None,
                        failure: None,
                        warnings,
                    });
                    linked.push(LinkedRecord {
                        entry_idx,
                        recipient_id: r.user.id.clone(),
                        target_root: r.target_root.clone(),
                        target_file,
                        song: track.song.clone(),
                        source_file: track.source_file.clone(),
                        link_mode: mode,
                    });
                }
                Err(e) => {
                    let code = if e.kind() == std::io::ErrorKind::AlreadyExists {
                        FailureCode::ShareTargetExists
                    } else {
                        FailureCode::ShareFailed
                    };
                    entries.push(failed_entry(
                        &track.song.id,
                        &track.song.title,
                        &track.song.artist,
                        &track.song.album,
                        r,
                        Failure::new(
                            code,
                            Stage::Share,
                            RetryAdvice::NotRetryable,
                            format!("Could not share track to {}: {e}", r.user.username),
                        )
                        .with_cause(Service::Filesystem, None, e.to_string()),
                    ));
                }
            }
        }
    }

    // 4b. Batch-register newly linked files into each recipient's beets library in place.
    // Multi-track albums are registered in `ImportMode::Album` so beets keeps album grouping
    // intact; single-track shares stay in `ImportMode::Singleton`.
    if !req.dry_run && !linked.is_empty() {
        let is_album_selection = matches!(req.selection, TrackSelection::Album(_));
        let mut by_root: Vec<(PathBuf, Vec<usize>)> = Vec::new();
        let mut root_pos: HashMap<PathBuf, usize> = HashMap::new();
        for (i, rec) in linked.iter().enumerate() {
            let idx = *root_pos.entry(rec.target_root.clone()).or_insert_with(|| {
                let pos = by_root.len();
                by_root.push((rec.target_root.clone(), Vec::new()));
                pos
            });
            by_root[idx].1.push(i);
        }

        for (target_root, rec_indices) in by_root {
            let linked_paths: Vec<PathBuf> = rec_indices
                .iter()
                .map(|&i| linked[i].target_file.clone())
                .collect();
            let (album_dirs, singleton_files) =
                partition_paths_for_registration(&target_root, &linked_paths, is_album_selection);

            for (mode, sources) in [
                (ImportMode::Album, album_dirs),
                (ImportMode::Singleton, singleton_files),
            ] {
                if sources.is_empty() {
                    continue;
                }
                let result = queue
                    .register_in_place_batch(
                        &target_root,
                        sources.clone(),
                        mode,
                        RegisterDuplicates::KeepNoRemove,
                    )
                    .await;
                let batch_warning: Option<String> = match result.outcome {
                    ImportOutcome::Imported {
                        warnings: batch_warnings,
                        ..
                    } => {
                        if batch_warnings.is_empty() {
                            None
                        } else {
                            Some(format!(
                                "Shared file, but beets registration warned: {}",
                                batch_warnings.join("; ")
                            ))
                        }
                    }
                    ImportOutcome::Skipped(SkipReason::NothingToImport) => Some(
                        "Shared file, but beets registration found nothing to import".to_string(),
                    ),
                    ImportOutcome::Skipped(reason) => Some(format!(
                        "Shared file, but beets registration skipped: {}",
                        ImportOutcome::Skipped(reason)
                    )),
                    ImportOutcome::Refused { issue } => Some(format!(
                        "Shared file, but beets registration skipped: {issue}"
                    )),
                    ImportOutcome::Failed { message, .. }
                    | ImportOutcome::LookupFailed { message, .. } => Some(format!(
                        "Shared file, but beets registration warned: {message}"
                    )),
                    ImportOutcome::TimedOut { .. } => {
                        Some("Shared file, but beets registration timed out".to_string())
                    }
                };
                if let Some(warning) = batch_warning {
                    for &i in &rec_indices {
                        let target_file = &linked[i].target_file;
                        let matches_batch = match mode {
                            ImportMode::Album => {
                                sources.iter().any(|dir| target_file.starts_with(dir))
                            }
                            ImportMode::Singleton => sources.iter().any(|f| f == target_file),
                        };
                        if matches_batch {
                            entries[linked[i].entry_idx].warnings.push(warning.clone());
                        }
                    }
                }
            }
        }
    }

    // 5. Trigger one Navidrome scan and learn recipient library roots + target song IDs.
    let mut persisted_share_recipients: HashSet<String> = HashSet::new();
    let scan_status = if !req.dry_run && !linked.is_empty() {
        let outcome = match navidrome.navidrome_of(&sender).await {
            Ok(own_navi) => {
                trigger_and_wait_scan(
                    guard.db,
                    navidrome,
                    &sender,
                    &own_navi,
                    Stage::Share,
                    SCAN_WAIT_MAX,
                )
                .await
            }
            Err(_) => ScanWaitOutcome::NoScanAccount,
        };
        let label = match &outcome {
            ScanWaitOutcome::Completed => "completed",
            ScanWaitOutcome::NoScanAccount => "no_scan_account",
            ScanWaitOutcome::TimedOut => "timed_out",
            ScanWaitOutcome::Failed(_) => "failed",
        }
        .to_string();

        // Learn recipient Navidrome library roots and record target song IDs in audit rows.
        // Run opportunistically even on TimedOut or NoScanAccount because Navidrome's fsnotify
        // watcher or a concurrent scan may already have indexed the hardlinked file.
        for rec in &linked {
            let target_song_id = if matches!(
                outcome,
                ScanWaitOutcome::Completed
                    | ScanWaitOutcome::TimedOut
                    | ScanWaitOutcome::NoScanAccount
            ) {
                learn_recipient_song(guard, &rec.recipient_id, &rec.song, &rec.target_file).await
            } else {
                None
            };
            entries[rec.entry_idx].target_song_id = target_song_id.clone();
            match TrackShareRow::insert_in(
                guard.db,
                &NewTrackShare {
                    batch_id: &batch_id,
                    sender_user_id: &ctx.user_id,
                    recipient_user_id: &rec.recipient_id,
                    source_song_id: &rec.song.id,
                    target_song_id: target_song_id.as_deref(),
                    source_path: &rec.source_file.to_string_lossy(),
                    target_path: &rec.target_file.to_string_lossy(),
                    artist: &rec.song.artist,
                    album: &rec.song.album,
                    title: &rec.song.title,
                    link_mode: rec.link_mode,
                    origin: req.origin,
                },
            )
            .await
            {
                Ok(_) => {
                    persisted_share_recipients.insert(rec.recipient_id.clone());
                }
                Err(e) => {
                    warn!(
                        "Could not persist track_shares row for batch {batch_id}, recipient {}, song {}: {e}",
                        rec.recipient_id, rec.song.id
                    );
                }
            }
            info!(
                "Shared '{}' to {} via {} ({})",
                rec.song.title,
                entries[rec.entry_idx].recipient_username,
                rec.link_mode.as_str(),
                rec.target_root.display()
            );
        }

        Some(label)
    } else {
        None
    };

    let shared_count = entries
        .iter()
        .filter(|e| matches!(e.status, ShareItemStatus::Shared | ShareItemStatus::WouldShare))
        .count();
    let already_in_library_count = entries
        .iter()
        .filter(|e| e.status == ShareItemStatus::AlreadyInLibrary)
        .count();
    let failed_count = entries
        .iter()
        .filter(|e| e.status == ShareItemStatus::Failed)
        .count();

    let mut created_notifications: Vec<(String, UserNotificationDto)> = Vec::new();
    if !req.dry_run
        && req.origin != ShareOrigin::Migration
        && !persisted_share_recipients.is_empty()
    {
        let is_album_selection = matches!(req.selection, TrackSelection::Album(_));
        created_notifications = create_share_notifications_in(
            guard.db,
            ctx,
            &batch_id,
            is_album_selection,
            &entries,
            Some(&persisted_share_recipients),
        )
        .await;
    }

    if !req.dry_run && shared_count > 0 {
        let mut affected: Vec<crate::auth::UserId> = vec![crate::auth::UserId::new(&ctx.user_id)];
        for entry in &entries {
            if entry.status == ShareItemStatus::Shared {
                affected.push(crate::auth::UserId::new(&entry.recipient_user_id));
            }
        }
        crate::events::notify_users(
            &affected,
            &[
                shared::events::StateDomain::Library,
                shared::events::StateDomain::Mixes,
            ],
            Some(batch_id.clone()),
        );
    }

    Ok(ShareTracksReport {
        batch_id,
        dry_run: req.dry_run,
        shared_count,
        already_in_library_count,
        failed_count,
        scan_status,
        entries,
        created_notifications,
    })
}

fn failed_entry(
    song_id: &str,
    title: &str,
    artist: &str,
    album: &str,
    r: &CheckedRecipient,
    failure: Failure,
) -> ShareResultEntry {
    ShareResultEntry {
        song_id: song_id.to_string(),
        title: title.to_string(),
        artist: artist.to_string(),
        album: album.to_string(),
        recipient_user_id: r.user.id.clone(),
        recipient_username: r.user.username.clone(),
        status: ShareItemStatus::Failed,
        link_mode: None,
        target_path: None,
        target_song_id: None,
        failure: Some(failure),
        warnings: Vec::new(),
    }
}

fn item_for_song(song: &NativeSong, path: &Path) -> ImportedItem {
    ImportedItem {
        path: path.to_path_buf(),
        recording_mbid: song.mbz_recording_id.clone(),
        artist: song.artist.clone(),
        title: song.title.clone(),
        album: song.album.clone(),
        beets_id: None,
        release_mbid: None,
        match_per_mille: None,
    }
}

/// Shared duplicate check used by both [`list_recipients_for_target`] and
/// [`share_tracks`]: checks the recipient's target path on disk first (instant
/// local stat, verifying policy ownership), then falls back to Navidrome
/// matching strictly inside the recipient's owned permanent library (excluding
/// discovery tracks and nested folders owned by other users).
async fn check_recipient_duplicate(
    guard: &Guard<'_>,
    rctx: &RecipientCheckCtx,
    policy_folders: &[PolicyFolder],
    song: &NativeSong,
    rel_path: &Path,
    resolve_song_id: bool,
) -> (bool, Option<String>) {
    let target_file = rctx.target_root.join(rel_path);
    if !is_under_discovery_root(&target_file, &rctx.target_root)
        && tokio::fs::try_exists(&target_file).await.unwrap_or(false)
    {
        if let Ok(canon) = tokio::fs::canonicalize(&target_file).await {
            let recipient = UserId::new(&rctx.user_id);
            let owned_by_recipient = rules::owning_folders(&canon, policy_folders, &recipient)
                .is_ok_and(|root| root == rctx.target_root);
            if owned_by_recipient
                && !is_under_discovery_root(&canon, &rctx.target_root)
                && !rctx.pending_paths.contains(&canon)
            {
                let song_id = if resolve_song_id {
                    find_recipient_duplicate(guard, rctx, policy_folders, song, Some(&canon)).await
                } else {
                    None
                };
                return (true, song_id);
            }
        }
    }
    let existing_song_id =
        find_recipient_duplicate(guard, rctx, policy_folders, song, None).await;
    (existing_song_id.is_some(), existing_song_id)
}

/// Checks if the recipient already has a matching permanent song in their
/// Navidrome view owned strictly by `rctx.target_root` (by recording MBID or
/// normalized artist + title, with conflicting non-empty recording MBIDs vetoing
/// artist+title matches unless normalized albums also match). Excludes discovery
/// tracks and caches permanent `NavidromeLookupError` states per recipient to
/// avoid repeated DB lookups across album tracks.
async fn find_recipient_duplicate(
    guard: &Guard<'_>,
    rctx: &RecipientCheckCtx,
    policy_folders: &[PolicyFolder],
    song: &NativeSong,
    preferred_path: Option<&Path>,
) -> Option<String> {
    if rctx.navidrome_unavailable.load(Ordering::Relaxed) {
        return None;
    }
    let recipient = UserId::new(&rctx.user_id);
    let item = item_for_song(song, Path::new(&song.path));
    let candidates = match guard.listeners.songs_for_item(&recipient, &item).await {
        Ok(Some(c)) => c,
        Ok(None) => return None,
        Err(
            NavidromeLookupError::UserNotFound
            | NavidromeLookupError::NotLinked
            | NavidromeLookupError::PasswordUnreadable
            | NavidromeLookupError::NoServer,
        ) => {
            rctx.navidrome_unavailable.store(true, Ordering::Relaxed);
            return None;
        }
        Err(_) => return None,
    };
    let want_mbid = song
        .mbz_recording_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let want_artist = normalize_for_matching(&song.artist);
    let want_title = normalize_for_matching(&song.title);
    let want_album = normalize_for_matching(&song.album);

    let mut fallback_id: Option<String> = None;
    for cand in candidates {
        if rctx.pending_song_ids.contains(&cand.id) {
            continue;
        }
        let cand_mbid = cand
            .mbz_recording_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let same_mbid = want_mbid.is_some() && cand_mbid == want_mbid;
        let conflicting_mbid = matches!((want_mbid, cand_mbid), (Some(a), Some(b)) if a != b);
        let same_album =
            !want_album.is_empty() && normalize_for_matching(&cand.album) == want_album;
        let same_name = !want_artist.is_empty()
            && !want_title.is_empty()
            && normalize_for_matching(&cand.artist) == want_artist
            && normalize_for_matching(&cand.title) == want_title
            && (!conflicting_mbid || same_album);
        if preferred_path.is_none() && !same_mbid && !same_name {
            continue;
        }
        if let Ok((local, _)) =
            paths::local_file_learning(guard.db, &cand, guard.music_path, &recipient).await
        {
            if is_under_discovery_root(&local, &rctx.target_root)
                || rctx.pending_paths.contains(&local)
            {
                continue;
            }
            if !rules::owning_folders(&local, policy_folders, &recipient)
                .is_ok_and(|root| root == rctx.target_root)
            {
                continue;
            }
            if preferred_path.is_some_and(|pref| local == pref) {
                return Some(cand.id);
            }
            if (same_mbid || same_name) && fallback_id.is_none() {
                if preferred_path.is_none() {
                    return Some(cand.id);
                }
                fallback_id = Some(cand.id);
            }
        }
    }
    fallback_id
}

/// Finds the recipient's newly scanned `NativeSong` matching `target_file` and
/// teaches `navidrome_libraries` the recipient's library root so delete_guard
/// always resolves it locally.
async fn learn_recipient_song(
    guard: &Guard<'_>,
    recipient_id: &str,
    source_song: &NativeSong,
    target_file: &Path,
) -> Option<String> {
    let recipient = UserId::new(recipient_id);
    let item = item_for_song(source_song, target_file);
    let candidates = match guard.listeners.songs_for_item(&recipient, &item).await {
        Ok(Some(c)) => c,
        _ => return None,
    };
    if let Err(e) = paths::learn_in(guard.db, &candidates, target_file).await {
        warn!("Could not learn recipient Navidrome library root: {e}");
    }
    let canon_target = tokio::fs::canonicalize(target_file).await.ok()?;
    for cand in candidates {
        if let Ok((local, _)) =
            paths::local_file_learning(guard.db, &cand, guard.music_path, &recipient).await
        {
            if local == canon_target {
                return Some(cand.id);
            }
        }
    }
    None
}

/// Helper to summarize share counts by link mode for logs/UI.
pub fn summarize_link_modes(entries: &[ShareResultEntry]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for e in entries {
        if let Some(mode) = e.link_mode {
            *counts.entry(mode.as_str().to_string()).or_insert(0) += 1;
        }
    }
    counts
}

/// Inserts one `user_notifications` row per recipient that received at least one newly
/// shared track in `batch_id`. Uses `db` (`guard.db`) exclusively so tests stay isolated.
async fn create_share_notifications_in(
    db: &SqlitePool,
    sender: &UserCtx,
    batch_id: &str,
    is_album_selection: bool,
    entries: &[ShareResultEntry],
    persisted_recipients: Option<&HashSet<String>>,
) -> Vec<(String, UserNotificationDto)> {
    let mut recipient_order: Vec<String> = Vec::new();
    let mut shared_by_recipient: HashMap<String, Vec<&ShareResultEntry>> = HashMap::new();
    let mut owned_by_recipient: HashMap<String, usize> = HashMap::new();

    for entry in entries {
        if !recipient_order.contains(&entry.recipient_user_id) {
            recipient_order.push(entry.recipient_user_id.clone());
        }
        match entry.status {
            ShareItemStatus::Shared => {
                shared_by_recipient
                    .entry(entry.recipient_user_id.clone())
                    .or_default()
                    .push(entry);
            }
            ShareItemStatus::AlreadyInLibrary => {
                *owned_by_recipient
                    .entry(entry.recipient_user_id.clone())
                    .or_insert(0) += 1;
            }
            ShareItemStatus::WouldShare | ShareItemStatus::Failed => {}
        }
    }

    let sender_name = {
        let trimmed = sender.username.trim();
        if trimmed.is_empty() {
            "Someone"
        } else {
            trimmed
        }
    };
    let dedup_key = format!("share:{batch_id}");
    let mut created = Vec::new();

    for recipient_id in recipient_order {
        if persisted_recipients.is_some_and(|set| !set.contains(&recipient_id)) {
            continue;
        }
        let Some(shared_entries) = shared_by_recipient.get(&recipient_id) else {
            continue;
        };
        if shared_entries.is_empty() {
            continue;
        }
        let already_owned_count = owned_by_recipient.get(&recipient_id).copied().unwrap_or(0);
        let n = shared_entries.len();

        let distinct_albums: HashSet<String> = shared_entries
            .iter()
            .map(|e| normalize_for_matching(&e.album))
            .filter(|a| !a.is_empty())
            .collect();
        let is_single_album_multi = n > 1 && distinct_albums.len() == 1;
        let is_album = is_album_selection || is_single_album_multi;

        let lead = shared_entries[0];
        let lead_title = {
            let t = lead.title.trim();
            if t.is_empty() { "Untitled Track" } else { t }
        };
        let lead_artist = {
            let a = lead.artist.trim();
            if a.is_empty() { "Unknown Artist" } else { a }
        };
        let lead_album = {
            let a = lead.album.trim();
            if a.is_empty() { "Album" } else { a }
        };

        let (title, body) = if is_album && (n > 1 || is_album_selection) {
            let title = format!("{sender_name} shared an album");
            let body = if already_owned_count > 0 {
                let noun = if n == 1 { "new track" } else { "new tracks" };
                format!("{lead_album} · {lead_artist} ({n} {noun})")
            } else if n > 1 {
                format!("{lead_album} · {lead_artist} ({n} tracks)")
            } else {
                format!("{lead_album} · {lead_artist}")
            };
            (title, body)
        } else if n == 1 {
            (
                format!("{sender_name} shared a track"),
                format!("{lead_title} · {lead_artist}"),
            )
        } else {
            (
                format!("{sender_name} shared {n} tracks"),
                format!("{lead_title} and {} more", n - 1),
            )
        };

        // Strictly use the recipient's own target_song_id (never sender's source_song_id).
        let recipient_lead_song_id = shared_entries
            .iter()
            .find_map(|e| e.target_song_id.clone());

        let payload = ShareNotificationPayload {
            batch_id: batch_id.to_string(),
            sender_user_id: sender.user_id.clone(),
            sender_username: sender_name.to_string(),
            is_album,
            track_count: n,
            already_owned_count,
            lead_title: lead.title.clone(),
            lead_artist: lead.artist.clone(),
            lead_album: lead.album.clone(),
            lead_song_id: recipient_lead_song_id.clone(),
            cover_art_id: recipient_lead_song_id,
        };
        let Ok(payload_json) = serde_json::to_string(&payload) else {
            continue;
        };

        match crate::models::notification::insert_in(
            db,
            &crate::models::notification::NewNotification {
                user_id: &recipient_id,
                kind: NotificationKind::ShareReceived,
                dedup_key: Some(&dedup_key),
                title: &title,
                body: &body,
                payload_json: &payload_json,
            },
        )
        .await
        {
            Ok(Some(dto)) => created.push((recipient_id, dto)),
            Ok(None) => {}
            Err(e) => warn!("Could not persist share notification for user {recipient_id}: {e}"),
        }
    }

    created
}

const LAZY_RESOLVE_COOLDOWN: Duration = Duration::from_secs(3);
const MAX_LAZY_ITEM_LOOKUPS: usize = 5;

static LAZY_RESOLVE_COOLDOWNS: LazyLock<Mutex<HashMap<(String, String), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn try_claim_lazy_resolve_cooldown(user_id: &str, batch_id: &str) -> bool {
    let now = Instant::now();
    let mut map = LAZY_RESOLVE_COOLDOWNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    map.retain(|_, ts| now.saturating_duration_since(*ts) < Duration::from_secs(60));
    let key = (user_id.to_string(), batch_id.to_string());
    if let Some(prev) = map.get(&key) {
        if now.saturating_duration_since(*prev) < LAZY_RESOLVE_COOLDOWN {
            return false;
        }
    }
    map.insert(key, now);
    true
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ShareBatchQueryRow {
    id: String,
    sender_user_id: String,
    sender_username: String,
    recipient_user_id: String,
    recipient_username: String,
    source_song_id: String,
    target_song_id: Option<String>,
    target_path: String,
    artist: String,
    album: String,
    title: String,
    created_at: String,
}

fn non_empty_owned(s: &str) -> Option<String> {
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn song_duration_secs(song: &NativeSong) -> Option<u32> {
    (song.duration > 0.0 && song.duration.is_finite()).then(|| song.duration.round() as u32)
}

/// Role-safe preview loader for `GET /api/shares/batch/{batch_id}`.
///
/// - Excludes `origin = 'migration'` rows (returns `Ok(None)` -> 404).
/// - Uses `LEFT JOIN users` with `"Former user"` fallback so deleted senders do not break views.
/// - Returns `Ok(None)` when caller is neither sender nor recipient of `batch_id`.
/// - Recipient view enriches strictly against the caller's own Navidrome and own `target_path`,
///   lazily backfilling `NULL` `target_song_id` values in one SQLite transaction.
/// - Sender view enriches strictly against the sender's own Navidrome using `source_song_id`
///   and never queries another user's Navidrome or stats another user's disk paths.
pub async fn get_share_batch_in(
    guard: &Guard<'_>,
    caller: &UserCtx,
    batch_id: &str,
    recipient_user_id_filter: Option<&str>,
) -> Result<Option<ShareBatchDetailDto>, Failure> {
    let batch_id = batch_id.trim();
    if batch_id.is_empty() {
        return Ok(None);
    }

    let rows = sqlx::query_as::<_, ShareBatchQueryRow>(
        "SELECT ts.id, COALESCE(ts.sender_user_id, '') AS sender_user_id,
                COALESCE(NULLIF(TRIM(su.username), ''), 'Former user') AS sender_username,
                ts.recipient_user_id,
                COALESCE(NULLIF(TRIM(ru.username), ''), 'Former user') AS recipient_username,
                ts.source_song_id, ts.target_song_id, ts.target_path,
                ts.artist, ts.album, ts.title, ts.created_at
         FROM track_shares ts
         LEFT JOIN users su ON su.id = ts.sender_user_id
         LEFT JOIN users ru ON ru.id = ts.recipient_user_id
         WHERE ts.batch_id = ?
           AND ts.origin != 'migration'
           AND (ts.recipient_user_id = ? OR ts.sender_user_id = ?)
         ORDER BY ts.rowid ASC",
    )
    .bind(batch_id)
    .bind(&caller.user_id)
    .bind(&caller.user_id)
    .fetch_all(guard.db)
    .await
    .map_err(|e| database_failure(Stage::Share, e))?;

    if rows.is_empty() {
        return Ok(None);
    }

    let caller_uid = UserId::new(&caller.user_id);
    let recently_deleted =
        crate::core::catalog::load_recently_deleted_song_ids(Some(guard.db), &caller.user_id).await;

    let is_recipient = rows.iter().any(|r| r.recipient_user_id == caller.user_id);

    if is_recipient {
        let recipient_rows: Vec<ShareBatchQueryRow> = rows
            .into_iter()
            .filter(|r| r.recipient_user_id == caller.user_id)
            .collect();
        if recipient_rows.is_empty() {
            return Ok(None);
        }

        let sender_username = recipient_rows[0].sender_username.clone();
        let created_at = recipient_rows[0].created_at.clone();
        let recipient_usernames = vec![recipient_rows[0].recipient_username.clone()];

        // Look up optional stored share notification payload for already_owned_count / is_album hint.
        let notif_hint: Option<ShareNotificationPayload> = sqlx::query_scalar::<_, String>(
            "SELECT payload_json FROM user_notifications WHERE user_id = ? AND dedup_key = ?",
        )
        .bind(&caller.user_id)
        .bind(format!("share:{batch_id}"))
        .fetch_optional(guard.db)
        .await
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok());

        // 1. Batch-fetch all known target_song_ids in 1 HTTP call.
        let known_ids: Vec<String> = recipient_rows
            .iter()
            .filter_map(|r| r.target_song_id.as_deref())
            .filter(|id| !id.trim().is_empty())
            .map(str::to_string)
            .collect();

        let (navi_reachable, mut songs_by_id): (bool, HashMap<String, NativeSong>) =
            if known_ids.is_empty() {
                (true, HashMap::new())
            } else {
                match guard.listeners.native_songs(&caller_uid, &known_ids).await {
                    Ok(list) => (
                        true,
                        list.into_iter().map(|s| (s.id.clone(), s)).collect(),
                    ),
                    Err(e) => {
                        warn!("Could not batch-fetch recipient songs for share batch {batch_id}: {e}");
                        (false, HashMap::new())
                    }
                }
            };

        // 2. Check disk existence for each recipient target_path.
        let mut exists_on_disk = Vec::with_capacity(recipient_rows.len());
        for row in &recipient_rows {
            let exists = tokio::fs::try_exists(&row.target_path)
                .await
                .unwrap_or(false);
            exists_on_disk.push(exists);
        }

        // 3. Lazily resolve NULL target_song_id rows whose files exist on disk (3s cooldown).
        let unresolved_indices: Vec<usize> = recipient_rows
            .iter()
            .enumerate()
            .filter(|(idx, r)| {
                r.target_song_id
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                    && exists_on_disk[*idx]
            })
            .map(|(idx, _)| idx)
            .collect();

        let mut backfilled_ids: HashMap<usize, String> = HashMap::new();
        if !unresolved_indices.is_empty()
            && try_claim_lazy_resolve_cooldown(&caller.user_id, batch_id)
        {
            backfilled_ids = lazy_resolve_recipient_rows(
                guard,
                &caller_uid,
                &recipient_rows,
                &unresolved_indices,
                &recently_deleted,
                &mut songs_by_id,
            )
            .await;
        }

        let mut tracks = Vec::with_capacity(recipient_rows.len());
        for (idx, row) in recipient_rows.iter().enumerate() {
            let effective_id = row
                .target_song_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| backfilled_ids.get(&idx).cloned());

            if !exists_on_disk[idx] {
                tracks.push(ShareBatchTrackDto {
                    share_id: row.id.clone(),
                    title: row.title.clone(),
                    artist: row.artist.clone(),
                    album: row.album.clone(),
                    duration_s: None,
                    song_id: None,
                    album_id: None,
                    cover_art_id: None,
                    status: ShareBatchTrackStatus::Removed,
                });
                continue;
            }

            match effective_id {
                Some(song_id) => {
                    if recently_deleted.contains(&song_id) {
                        tracks.push(ShareBatchTrackDto {
                            share_id: row.id.clone(),
                            title: row.title.clone(),
                            artist: row.artist.clone(),
                            album: row.album.clone(),
                            duration_s: None,
                            song_id: None,
                            album_id: None,
                            cover_art_id: None,
                            status: ShareBatchTrackStatus::Removed,
                        });
                    } else if let Some(song) = songs_by_id.get(&song_id) {
                        if song.missing {
                            tracks.push(ShareBatchTrackDto {
                                share_id: row.id.clone(),
                                title: row.title.clone(),
                                artist: row.artist.clone(),
                                album: row.album.clone(),
                                duration_s: None,
                                song_id: None,
                                album_id: None,
                                cover_art_id: None,
                                status: ShareBatchTrackStatus::Removed,
                            });
                        } else {
                            tracks.push(ShareBatchTrackDto {
                                share_id: row.id.clone(),
                                title: non_empty_owned(&song.title)
                                    .unwrap_or_else(|| row.title.clone()),
                                artist: non_empty_owned(&song.artist)
                                    .unwrap_or_else(|| row.artist.clone()),
                                album: non_empty_owned(&song.album)
                                    .unwrap_or_else(|| row.album.clone()),
                                duration_s: song_duration_secs(song),
                                song_id: Some(song.id.clone()),
                                album_id: non_empty_owned(&song.album_id),
                                cover_art_id: Some(song.id.clone()),
                                status: ShareBatchTrackStatus::Ready,
                            });
                        }
                    } else if navi_reachable {
                        tracks.push(ShareBatchTrackDto {
                            share_id: row.id.clone(),
                            title: row.title.clone(),
                            artist: row.artist.clone(),
                            album: row.album.clone(),
                            duration_s: None,
                            song_id: None,
                            album_id: None,
                            cover_art_id: None,
                            status: ShareBatchTrackStatus::Removed,
                        });
                    } else {
                        tracks.push(ShareBatchTrackDto {
                            share_id: row.id.clone(),
                            title: row.title.clone(),
                            artist: row.artist.clone(),
                            album: row.album.clone(),
                            duration_s: None,
                            song_id: None,
                            album_id: None,
                            cover_art_id: None,
                            status: ShareBatchTrackStatus::Indexing,
                        });
                    }
                }
                None => {
                    tracks.push(ShareBatchTrackDto {
                        share_id: row.id.clone(),
                        title: row.title.clone(),
                        artist: row.artist.clone(),
                        album: row.album.clone(),
                        duration_s: None,
                        song_id: None,
                        album_id: None,
                        cover_art_id: None,
                        status: ShareBatchTrackStatus::Indexing,
                    });
                }
            }
        }

        let already_owned_count = notif_hint
            .as_ref()
            .map(|h| h.already_owned_count)
            .unwrap_or(0);
        let hint_is_album = notif_hint.as_ref().map(|h| h.is_album);

        return Ok(Some(assemble_batch_detail(
            batch_id.to_string(),
            sender_username,
            recipient_usernames,
            true,
            created_at,
            already_owned_count,
            hint_is_album,
            tracks,
        )));
    }

    // Sender view: strictly uses sender's own Navidrome + source_song_id, never recipient state.
    let filter_recip = recipient_user_id_filter
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let sender_rows: Vec<ShareBatchQueryRow> = rows
        .into_iter()
        .filter(|r| {
            r.sender_user_id == caller.user_id
                && filter_recip.is_none_or(|want| r.recipient_user_id == want)
        })
        .collect();
    if sender_rows.is_empty() {
        return Ok(None);
    }

    let sender_username = sender_rows[0].sender_username.clone();
    let created_at = sender_rows[0].created_at.clone();

    let mut recipient_usernames: Vec<String> = Vec::new();
    let mut seen_song_ids: HashSet<String> = HashSet::new();
    let mut deduped_rows: Vec<ShareBatchQueryRow> = Vec::new();
    for row in sender_rows {
        if !recipient_usernames.contains(&row.recipient_username) {
            recipient_usernames.push(row.recipient_username.clone());
        }
        if seen_song_ids.insert(row.source_song_id.clone()) {
            deduped_rows.push(row);
        }
    }

    let source_ids: Vec<String> = deduped_rows
        .iter()
        .map(|r| r.source_song_id.clone())
        .filter(|id| !id.trim().is_empty())
        .collect();

    let (navi_reachable, songs_by_id): (bool, HashMap<String, NativeSong>) =
        if source_ids.is_empty() {
            (true, HashMap::new())
        } else {
            match guard.listeners.native_songs(&caller_uid, &source_ids).await {
                Ok(list) => (
                    true,
                    list.into_iter().map(|s| (s.id.clone(), s)).collect(),
                ),
                Err(e) => {
                    warn!("Could not batch-fetch sender songs for share batch {batch_id}: {e}");
                    (false, HashMap::new())
                }
            }
        };

    let mut tracks = Vec::with_capacity(deduped_rows.len());
    for row in &deduped_rows {
        if recently_deleted.contains(&row.source_song_id) {
            tracks.push(ShareBatchTrackDto {
                share_id: row.id.clone(),
                title: row.title.clone(),
                artist: row.artist.clone(),
                album: row.album.clone(),
                duration_s: None,
                song_id: None,
                album_id: None,
                cover_art_id: None,
                status: ShareBatchTrackStatus::Removed,
            });
        } else if let Some(song) = songs_by_id.get(&row.source_song_id) {
            if song.missing {
                tracks.push(ShareBatchTrackDto {
                    share_id: row.id.clone(),
                    title: row.title.clone(),
                    artist: row.artist.clone(),
                    album: row.album.clone(),
                    duration_s: None,
                    song_id: None,
                    album_id: None,
                    cover_art_id: None,
                    status: ShareBatchTrackStatus::Removed,
                });
            } else {
                tracks.push(ShareBatchTrackDto {
                    share_id: row.id.clone(),
                    title: non_empty_owned(&song.title).unwrap_or_else(|| row.title.clone()),
                    artist: non_empty_owned(&song.artist).unwrap_or_else(|| row.artist.clone()),
                    album: non_empty_owned(&song.album).unwrap_or_else(|| row.album.clone()),
                    duration_s: song_duration_secs(song),
                    song_id: Some(song.id.clone()),
                    album_id: non_empty_owned(&song.album_id),
                    cover_art_id: Some(song.id.clone()),
                    status: ShareBatchTrackStatus::Ready,
                });
            }
        } else {
            let status = if navi_reachable {
                ShareBatchTrackStatus::Removed
            } else {
                ShareBatchTrackStatus::Indexing
            };
            tracks.push(ShareBatchTrackDto {
                share_id: row.id.clone(),
                title: row.title.clone(),
                artist: row.artist.clone(),
                album: row.album.clone(),
                duration_s: None,
                song_id: None,
                album_id: None,
                cover_art_id: None,
                status,
            });
        }
    }

    Ok(Some(assemble_batch_detail(
        batch_id.to_string(),
        sender_username,
        recipient_usernames,
        false,
        created_at,
        0,
        None,
        tracks,
    )))
}

#[allow(clippy::too_many_arguments)]
fn assemble_batch_detail(
    batch_id: String,
    sender_username: String,
    recipient_usernames: Vec<String>,
    is_recipient: bool,
    created_at: String,
    already_owned_count: usize,
    hint_is_album: Option<bool>,
    tracks: Vec<ShareBatchTrackDto>,
) -> ShareBatchDetailDto {
    let indexing_count = tracks
        .iter()
        .filter(|t| t.status == ShareBatchTrackStatus::Indexing)
        .count();

    let distinct_albums: HashSet<String> = tracks
        .iter()
        .map(|t| normalize_for_matching(&t.album))
        .filter(|a| !a.is_empty())
        .collect();
    let inferred_album = tracks.len() > 1 && distinct_albums.len() == 1;
    let is_album = hint_is_album.unwrap_or(inferred_album);

    let album_name = if is_album {
        tracks
            .iter()
            .find_map(|t| non_empty_owned(&t.album))
    } else {
        None
    };

    let ready_album_ids: HashSet<&str> = tracks
        .iter()
        .filter(|t| t.status == ShareBatchTrackStatus::Ready)
        .filter_map(|t| t.album_id.as_deref())
        .collect();
    let album_id = if ready_album_ids.len() == 1 {
        ready_album_ids.into_iter().next().map(str::to_string)
    } else {
        None
    };

    let cover_art_id = tracks
        .iter()
        .find(|t| t.status == ShareBatchTrackStatus::Ready)
        .and_then(|t| t.cover_art_id.clone());

    ShareBatchDetailDto {
        batch_id,
        sender_username,
        recipient_usernames,
        is_recipient,
        created_at,
        is_album,
        album_name,
        album_id,
        cover_art_id,
        already_owned_count,
        indexing_count,
        tracks,
    }
}

/// Resolves unresolved `target_song_id IS NULL` recipient rows by matching canonical disk paths
/// against coalesced Navidrome queries, strictly enforcing ownership and non-discovery rules,
/// and batch-backfills all matches in one SQLite transaction.
async fn lazy_resolve_recipient_rows(
    guard: &Guard<'_>,
    caller_uid: &UserId,
    rows: &[ShareBatchQueryRow],
    unresolved_indices: &[usize],
    recently_deleted: &HashSet<String>,
    songs_by_id: &mut HashMap<String, NativeSong>,
) -> HashMap<usize, String> {
    let mut target_by_canon: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for &idx in unresolved_indices {
        if let Ok(canon) = tokio::fs::canonicalize(&rows[idx].target_path).await {
            target_by_canon.entry(canon).or_default().push(idx);
        }
    }
    if target_by_canon.is_empty() {
        return HashMap::new();
    }

    let policy_folders = match PolicyRows::load_in(guard.db).await {
        Ok(r) => r.inputs().0,
        Err(e) => {
            warn!("Could not load policy folders during lazy share resolution: {e}");
            return HashMap::new();
        }
    };

    let mut candidate_pool: Vec<NativeSong> = Vec::new();
    let mut seen_cand_ids: HashSet<String> = HashSet::new();

    // 1. Coalesced newest_songs fetch (1 HTTP call covers recently scanned single tracks and albums).
    if let Ok(newest) = guard.listeners.newest_songs(caller_uid, 0, 200).await {
        for cand in newest {
            if !cand.missing
                && !recently_deleted.contains(&cand.id)
                && seen_cand_ids.insert(cand.id.clone())
            {
                candidate_pool.push(cand);
            }
        }
    }

    let mut matched: HashMap<usize, NativeSong> = HashMap::new();
    match_candidates_to_paths(
        guard,
        caller_uid,
        &policy_folders,
        &target_by_canon,
        &candidate_pool,
        &mut matched,
    )
    .await;

    // 2. For any still-unresolved rows, perform bounded coalesced songs_for_item queries.
    let mut queried_keys: HashSet<(String, String)> = HashSet::new();
    let mut lookup_count = 0usize;
    for &idx in unresolved_indices {
        if matched.contains_key(&idx) || lookup_count >= MAX_LAZY_ITEM_LOOKUPS {
            continue;
        }
        let row = &rows[idx];
        let dedup_key = (
            normalize_for_matching(&row.artist),
            normalize_for_matching(&row.title),
        );
        if !queried_keys.insert(dedup_key) {
            continue;
        }
        lookup_count += 1;
        let item = ImportedItem {
            path: PathBuf::from(&row.target_path),
            recording_mbid: None,
            artist: row.artist.clone(),
            title: row.title.clone(),
            album: row.album.clone(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        if let Ok(Some(cands)) = guard.listeners.songs_for_item(caller_uid, &item).await {
            let fresh: Vec<NativeSong> = cands
                .into_iter()
                .filter(|c| {
                    !c.missing
                        && !recently_deleted.contains(&c.id)
                        && seen_cand_ids.insert(c.id.clone())
                })
                .collect();
            if !fresh.is_empty() {
                match_candidates_to_paths(
                    guard,
                    caller_uid,
                    &policy_folders,
                    &target_by_canon,
                    &fresh,
                    &mut matched,
                )
                .await;
            }
        }
    }

    if matched.is_empty() {
        return HashMap::new();
    }

    // Batch-backfill resolved target_song_id values in a single SQLite transaction.
    let mut backfilled_ids: HashMap<usize, String> = HashMap::with_capacity(matched.len());
    if let Ok(mut tx) = guard.db.begin().await {
        for (idx, song) in &matched {
            let _ = sqlx::query(
                "UPDATE track_shares SET target_song_id = ? WHERE id = ? AND target_song_id IS NULL",
            )
            .bind(&song.id)
            .bind(&rows[*idx].id)
            .execute(&mut *tx)
            .await;
        }
        let _ = tx.commit().await;
    }

    for (idx, song) in matched {
        backfilled_ids.insert(idx, song.id.clone());
        songs_by_id.insert(song.id.clone(), song);
    }

    backfilled_ids
}

async fn match_candidates_to_paths(
    guard: &Guard<'_>,
    caller_uid: &UserId,
    policy_folders: &[PolicyFolder],
    target_by_canon: &HashMap<PathBuf, Vec<usize>>,
    candidates: &[NativeSong],
    matched: &mut HashMap<usize, NativeSong>,
) {
    for cand in candidates {
        let Ok((local, _)) =
            paths::local_file_learning(guard.db, cand, guard.music_path, caller_uid).await
        else {
            continue;
        };
        let Ok(owning_root) = rules::owning_folders(&local, policy_folders, caller_uid) else {
            continue;
        };
        if is_under_discovery_root(&local, owning_root) {
            continue;
        }
        if let Some(indices) = target_by_canon.get(&local) {
            for &idx in indices {
                matched.entry(idx).or_insert_with(|| cand.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::delete_guard::test_support::FakeNavidrome;
    use crate::core::test_ctx;
    use crate::db::test_db;

    #[allow(clippy::too_many_arguments)]
    fn make_native_song(
        id: &str,
        title: &str,
        artist: &str,
        album: &str,
        library_id: i64,
        library_path: &Path,
        rel_path: &str,
        size: u64,
        mbid: Option<&str>,
    ) -> NativeSong {
        NativeSong {
            id: id.into(),
            library_id,
            library_path: library_path.to_string_lossy().into_owned(),
            path: rel_path.into(),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            album_artist: artist.into(),
            size,
            mbz_recording_id: mbid.map(str::to_string),
            rating: 0,
            average_rating: None,
            missing: false,
            updated_at: chrono::DateTime::UNIX_EPOCH,
            album_id: "alb-1".into(),
            track_number: 1,
            year: 2024,
            duration: 180.0,
            suffix: "flac".into(),
            bit_rate: 1000,
            starred: false,
            starred_at: None,
            rated_at: None,
            play_count: 0,
            play_date: None,
            mbz_artist_id: None,
            mbz_album_artist_id: None,
            participants: Default::default(),
            rg_album_gain: None,
            rg_album_peak: None,
            rg_track_gain: None,
            rg_track_peak: None,
            bpm: 0,
            original_year: 0,
            release_year: 0,
            tags: Default::default(),
        }
    }

    async fn insert_user_with_folder(db: &SqlitePool, user: &str, dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
            .bind(user)
            .bind(user)
            .execute(db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES (?, ?, ?, ?)")
            .bind(format!("f-{user}"))
            .bind(user)
            .bind(user)
            .bind(dir.to_string_lossy().as_ref())
            .execute(db)
            .await
            .unwrap();
    }

    fn write_audio(root: &Path, rel: &str, bytes: &[u8]) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
    }

    #[tokio::test]
    async fn list_recipients_excludes_self_opted_out_and_folderless_users() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        crate::core::folder_of(&db, "bob").await;
        crate::core::folder_of(&db, "carol").await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('dave', 'dave', 'x')")
            .execute(&db)
            .await
            .unwrap();
        UserSettings::upsert_in(
            &db,
            "carol",
            crate::models::user_settings::UpdateUserSettings {
                accept_shares: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let recipients = list_recipients_in(&db, &test_ctx("alice")).await.unwrap();
        assert_eq!(
            recipients,
            vec![ShareRecipient {
                user_id: "bob".into(),
                username: "bob".into(),
                owned_track_count: None,
                total_track_count: None,
            }]
        );
    }

    #[tokio::test]
    async fn list_recipients_for_target_reports_track_ownership_via_disk_and_navidrome() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        let carol_dir = tmp.path().join("carol");
        let dave_dir = tmp.path().join("dave");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;
        insert_user_with_folder(&db, "carol", &carol_dir).await;
        insert_user_with_folder(&db, "dave", &dave_dir).await;

        let rel = "Artist/Album/01 Song.flac";
        let bytes = b"audio-bytes-alice";
        write_audio(&alice_dir, rel, bytes);
        // Bob has the exact same relative path on disk (e.g. previously shared).
        write_audio(&bob_dir, rel, bytes);
        // Carol has the same song in a different format & folder in Navidrome.
        let carol_rel = "Artist/Deluxe/01 Song.mp3";
        let carol_bytes = b"mp3-bytes-carol";
        write_audio(&carol_dir, carol_rel, carol_bytes);

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song(
                "s-alice",
                "Song",
                "Artist",
                "Album",
                2,
                &alice_dir,
                rel,
                bytes.len() as u64,
                Some("mbid-1"),
            ),
            "alb-1",
        );
        fake.sees("alice", "s-alice");

        fake.file(
            make_native_song(
                "s-carol",
                "Song",
                "Artist",
                "Deluxe",
                3,
                &carol_dir,
                carol_rel,
                carol_bytes.len() as u64,
                Some("mbid-1"),
            ),
            "alb-carol",
        );
        fake.sees("carol", "s-carol");

        let guard = Guard::new(&db, &fake, None);
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-alice".into()])),
        )
        .await
        .unwrap();

        assert_eq!(
            recipients,
            vec![
                ShareRecipient {
                    user_id: "bob".into(),
                    username: "bob".into(),
                    owned_track_count: Some(1),
                    total_track_count: Some(1),
                },
                ShareRecipient {
                    user_id: "carol".into(),
                    username: "carol".into(),
                    owned_track_count: Some(1),
                    total_track_count: Some(1),
                },
                ShareRecipient {
                    user_id: "dave".into(),
                    username: "dave".into(),
                    owned_track_count: Some(0),
                    total_track_count: Some(1),
                },
            ]
        );
    }

    #[tokio::test]
    async fn list_recipients_for_target_reports_album_complete_partial_and_none() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        let carol_dir = tmp.path().join("carol");
        let dave_dir = tmp.path().join("dave");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;
        insert_user_with_folder(&db, "carol", &carol_dir).await;
        insert_user_with_folder(&db, "dave", &dave_dir).await;

        let rel1 = "Artist/Album/01 One.flac";
        let rel2 = "Artist/Album/02 Two.flac";
        write_audio(&alice_dir, rel1, b"track-1");
        write_audio(&alice_dir, rel2, b"track-2");

        // Bob has both tracks.
        write_audio(&bob_dir, rel1, b"track-1");
        write_audio(&bob_dir, rel2, b"track-2");
        // Carol has only track 1.
        write_audio(&carol_dir, rel1, b"track-1");
        // Dave has neither.

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song("s1", "One", "Artist", "Album", 2, &alice_dir, rel1, 7, None),
            "alb-1",
        );
        fake.file(
            make_native_song("s2", "Two", "Artist", "Album", 2, &alice_dir, rel2, 7, None),
            "alb-1",
        );
        fake.sees("alice", "s1");
        fake.sees("alice", "s2");

        let guard = Guard::new(&db, &fake, None);
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Album("alb-1".into())),
        )
        .await
        .unwrap();

        assert_eq!(
            recipients,
            vec![
                ShareRecipient {
                    user_id: "bob".into(),
                    username: "bob".into(),
                    owned_track_count: Some(2),
                    total_track_count: Some(2),
                },
                ShareRecipient {
                    user_id: "carol".into(),
                    username: "carol".into(),
                    owned_track_count: Some(1),
                    total_track_count: Some(2),
                },
                ShareRecipient {
                    user_id: "dave".into(),
                    username: "dave".into(),
                    owned_track_count: Some(0),
                    total_track_count: Some(2),
                },
            ]
        );
    }

    #[tokio::test]
    async fn list_recipients_for_target_ignores_empty_artist_title_false_matches() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;

        write_audio(&alice_dir, "a.flac", b"aaaa");
        write_audio(&bob_dir, "b.flac", b"bbbb");

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song("s-a", "", "", "Alb", 2, &alice_dir, "a.flac", 4, None),
            "alb-a",
        );
        fake.file(
            make_native_song("s-b", "", "", "Alb", 3, &bob_dir, "b.flac", 4, None),
            "alb-b",
        );
        fake.sees("alice", "s-a");
        fake.sees("bob", "s-b");

        let guard = Guard::new(&db, &fake, None);
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-a".into()])),
        )
        .await
        .unwrap();

        assert_eq!(recipients.len(), 1);
        assert_eq!(recipients[0].owned_track_count, Some(0));
        assert_eq!(recipients[0].total_track_count, Some(1));
    }

    #[tokio::test]
    async fn list_recipients_for_target_blocks_cross_user_probing_of_unowned_tracks() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        let carol_dir = tmp.path().join("carol");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;
        insert_user_with_folder(&db, "carol", &carol_dir).await;

        let rel = "Artist/Album/01 Secret.flac";
        write_audio(&bob_dir, rel, b"bob-audio");
        write_audio(&carol_dir, rel, b"carol-audio");

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song("s-bob", "Secret", "Artist", "Album", 3, &bob_dir, rel, 9, Some("mbid-s")),
            "alb-bob",
        );
        fake.file(
            make_native_song("s-carol", "Secret", "Artist", "Album", 4, &carol_dir, rel, 11, Some("mbid-s")),
            "alb-carol",
        );
        // Alice (e.g. a Navidrome admin) can see Bob's song in Navidrome, but does not own it.
        fake.sees("alice", "s-bob");
        fake.sees("bob", "s-bob");
        fake.sees("carol", "s-carol");

        let guard = Guard::new(&db, &fake, None);
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-bob".into()])),
        )
        .await
        .unwrap();

        assert_eq!(recipients.len(), 2);
        assert!(recipients.iter().all(|r| r.owned_track_count.is_none()));
        assert!(recipients.iter().all(|r| r.total_track_count.is_none()));
    }

    #[tokio::test]
    async fn list_recipients_for_target_excludes_recipient_pending_discovery_tracks() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;

        let rel = "Artist/Album/01 Song.flac";
        write_audio(&alice_dir, rel, b"alice-audio");
        let bob_disc_rel = "Discovery/Balanced/Artist - Song.flac";
        write_audio(&bob_dir, bob_disc_rel, b"bob-disc-audio");

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song("s-alice", "Song", "Artist", "Album", 2, &alice_dir, rel, 11, Some("mbid-d")),
            "alb-1",
        );
        fake.file(
            make_native_song(
                "s-bob-disc",
                "Song",
                "Artist",
                "Album",
                3,
                &bob_dir,
                bob_disc_rel,
                14,
                Some("mbid-d"),
            ),
            "alb-bob-disc",
        );
        fake.sees("alice", "s-alice");
        fake.sees("bob", "s-bob-disc");

        let guard = Guard::new(&db, &fake, None);
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-alice".into()])),
        )
        .await
        .unwrap();

        assert_eq!(recipients.len(), 1);
        assert_eq!(recipients[0].user_id, "bob");
        assert_eq!(recipients[0].owned_track_count, Some(0));
        assert_eq!(recipients[0].total_track_count, Some(1));
    }

    #[tokio::test]
    async fn list_recipients_for_target_respects_nested_folder_ownership() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let root_dir = tmp.path().join("music");
        let nested_bob_dir = root_dir.join("bob");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        // Parent owns `/music`, Bob owns nested `/music/bob`.
        insert_user_with_folder(&db, "parent", &root_dir).await;
        insert_user_with_folder(&db, "bob", &nested_bob_dir).await;

        let rel = "Artist/Album/01 Nested.flac";
        write_audio(&alice_dir, rel, b"alice-audio");
        let bob_rel = "Other/01 Nested.mp3";
        write_audio(&nested_bob_dir, bob_rel, b"bob-mp3-audio");

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song("s-alice", "Nested", "Artist", "Album", 2, &alice_dir, rel, 11, Some("mbid-n")),
            "alb-1",
        );
        fake.file(
            make_native_song(
                "s-bob-nested",
                "Nested",
                "Artist",
                "Other",
                3,
                &root_dir,
                "bob/Other/01 Nested.mp3",
                13,
                Some("mbid-n"),
            ),
            "alb-bob",
        );
        fake.sees("alice", "s-alice");
        // Parent sees Bob's nested file inside `/music/bob`, but policy attributes it strictly to Bob.
        fake.sees("parent", "s-bob-nested");
        fake.sees("bob", "s-bob-nested");

        let guard = Guard::new(&db, &fake, None);
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-alice".into()])),
        )
        .await
        .unwrap();

        assert_eq!(
            recipients,
            vec![
                ShareRecipient {
                    user_id: "bob".into(),
                    username: "bob".into(),
                    owned_track_count: Some(1),
                    total_track_count: Some(1),
                },
                ShareRecipient {
                    user_id: "parent".into(),
                    username: "parent".into(),
                    owned_track_count: Some(0),
                    total_track_count: Some(1),
                },
            ]
        );
    }

    #[tokio::test]
    async fn sharing_an_album_batch_registers_in_album_mode_and_single_track_stays_singleton() {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::jobs::runner::Acquire;
        use crate::test_navidrome::NavidromeFor;

        let lib = Library::new().await;
        let (acq, effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        // Add a second track in the same album folder A/ so al1 is a 2-track album.
        lib.song("s2", "alice/A/y.flac", b"audio2");
        let bob_dir = std::fs::canonicalize(lib.root.join("music/bob")).unwrap();

        // 1. Whole-album share registers the album directory once in ImportMode::Album.
        let report = share_tracks(
            &guard,
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            ShareTracksRequest {
                selection: TrackSelection::Album("al1".into()),
                recipient_user_ids: vec!["bob".into()],
                dry_run: false,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.shared_count, 2);
        assert_eq!(report.failed_count, 0);
        assert!(
            effects.importer().registers().is_empty(),
            "album share must not spawn per-track register_in_place calls"
        );
        let batches = effects.importer().register_batches();
        assert_eq!(batches.len(), 1, "expected 1 album batch, got {batches:?}");
        assert_eq!(batches[0].0, bob_dir);
        assert_eq!(batches[0].1, vec![bob_dir.join("A")]);
        assert_eq!(batches[0].2, ImportMode::Album);

        // 2. Single-track share in a separate folder stays ImportMode::Singleton.
        lib.song("s3", "alice/Solo/z.flac", b"solo-audio");
        let single_report = share_tracks(
            &guard,
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            ShareTracksRequest {
                selection: TrackSelection::Songs(vec!["s3".into()]),
                recipient_user_ids: vec!["bob".into()],
                dry_run: false,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();

        assert_eq!(single_report.shared_count, 1);
        assert_eq!(single_report.failed_count, 0);
        assert!(effects.importer().registers().is_empty());
        let batches = effects.importer().register_batches();
        assert_eq!(batches.len(), 2, "expected 1 new singleton batch, got {batches:?}");
        assert_eq!(batches[1].0, bob_dir);
        assert_eq!(batches[1].1, vec![bob_dir.join("Solo/z.flac")]);
        assert_eq!(batches[1].2, ImportMode::Singleton);
        assert_eq!(
            effects.importer().register_batch_duplicates(),
            vec![
                RegisterDuplicates::KeepNoRemove,
                RegisterDuplicates::KeepNoRemove,
            ]
        );
    }

    #[tokio::test]
    async fn share_warns_when_beets_batch_registration_returns_skipped() {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::jobs::runner::Acquire;
        use crate::test_navidrome::NavidromeFor;

        let lib = Library::new().await;
        let (acq, effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        effects.importer().script(soulbeet::ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { existing: vec![] }),
            output_tail: String::new(),
            tasks: soulbeet::TaskCount {
                imported: 0,
                total: 1,
            },
            choices: None,
            user_action: None,
            removals: vec![],
            files: vec![],
            imported_source_paths: vec![],
            skipped_source_paths: vec![],
        });

        let report = share_tracks(
            &guard,
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            ShareTracksRequest {
                selection: TrackSelection::Songs(vec!["s1".into()]),
                recipient_user_ids: vec!["bob".into()],
                dry_run: false,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.shared_count, 1);
        assert!(
            report.entries[0]
                .warnings
                .iter()
                .any(|w| w.contains("beets registration skipped")),
            "expected warning on Skipped(AlreadyInLibrary), got {:?}",
            report.entries[0].warnings
        );
    }

    #[tokio::test]
    async fn share_and_list_recipients_block_non_pending_discovery_folder_files_case_insensitively()
    {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::jobs::runner::Acquire;
        use crate::test_navidrome::NavidromeFor;

        let lib = Library::new().await;
        // Lowercase `discovery/` folder with NO row in `discovery_tracks`.
        lib.song("s-disc", "alice/discovery/Balanced/d.flac", b"disc-audio");
        let (acq, _) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        // 1. list_recipients_for_target must not count it as shareable.
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-disc".into()])),
        )
        .await
        .unwrap();
        assert!(recipients.iter().all(|r| r.total_track_count.is_none()));

        // 2. share_tracks must fail the entry with InvalidInput and never write into Bob's Discovery/.
        let report = share_tracks(
            &guard,
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            ShareTracksRequest {
                selection: TrackSelection::Songs(vec!["s-disc".into()]),
                recipient_user_ids: vec!["bob".into()],
                dry_run: false,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();
        assert_eq!(report.shared_count, 0);
        assert_eq!(report.failed_count, 1);
        assert_eq!(
            report.entries[0].failure.as_ref().unwrap().code,
            FailureCode::InvalidInput
        );
        assert!(!lib.root.join("music/bob/discovery/Balanced/d.flac").exists());
    }

    #[tokio::test]
    async fn find_recipient_duplicate_vetoes_conflicting_mbids_unless_albums_match() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        let carol_dir = tmp.path().join("carol");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;
        insert_user_with_folder(&db, "carol", &carol_dir).await;

        let alice_rel = "Artist/Studio Album/01 Song.flac";
        let bob_rel = "Artist/Live Album/01 Song.flac";
        let carol_rel = "Artist/Studio Album/01 Song.mp3";
        write_audio(&alice_dir, alice_rel, b"alice-studio");
        write_audio(&bob_dir, bob_rel, b"bob-live");
        write_audio(&carol_dir, carol_rel, b"carol-studio-remaster");

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song(
                "s-alice",
                "Song",
                "Artist",
                "Studio Album",
                2,
                &alice_dir,
                alice_rel,
                12,
                Some("mbid-studio"),
            ),
            "alb-a",
        );
        // Bob has same artist+title, DIFFERENT recording MBID, DIFFERENT album -> NOT a duplicate!
        fake.file(
            make_native_song(
                "s-bob-live",
                "Song",
                "Artist",
                "Live Album",
                3,
                &bob_dir,
                bob_rel,
                8,
                Some("mbid-live"),
            ),
            "alb-b",
        );
        // Carol has same artist+title, DIFFERENT recording MBID, SAME album -> IS a duplicate!
        fake.file(
            make_native_song(
                "s-carol-same-alb",
                "Song",
                "Artist",
                "Studio Album",
                4,
                &carol_dir,
                carol_rel,
                21,
                Some("mbid-remaster"),
            ),
            "alb-c",
        );
        fake.sees("alice", "s-alice");
        fake.sees("bob", "s-bob-live");
        fake.sees("carol", "s-carol-same-alb");

        let guard = Guard::new(&db, &fake, None);
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-alice".into()])),
        )
        .await
        .unwrap();

        let bob = recipients.iter().find(|r| r.user_id == "bob").unwrap();
        let carol = recipients.iter().find(|r| r.user_id == "carol").unwrap();
        assert_eq!(
            bob.owned_track_count,
            Some(0),
            "conflicting recording MBID on a different album must veto artist+title match"
        );
        assert_eq!(
            carol.owned_track_count,
            Some(1),
            "conflicting recording MBID on the same normalized album should still match"
        );
    }

    #[tokio::test]
    async fn disk_hit_verifies_owning_folders_and_resolves_target_song_id_in_share_tracks() {
        use crate::core::jobs::runner::Acquire;
        use crate::test_navidrome::NavidromeFor;

        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let parent_dir = tmp.path().join("music");
        let bob_dir = parent_dir.join("bob");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        // `parent` owns `/music`, `bob` owns nested `/music/bob`.
        insert_user_with_folder(&db, "parent", &parent_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;

        // 1. Nested ownership check on disk hit: Alice has `bob/01.flac`, Bob has `/music/bob/01.flac`.
        //    When checking `parent` (`/music`), `/music/bob/01.flac` exists on disk, but
        //    `owning_folders` attributes it to `bob`, NOT `parent`.
        let nested_rel = "bob/01.flac";
        write_audio(&alice_dir, nested_rel, b"alice-nested");
        write_audio(&bob_dir, "01.flac", b"bob-nested-audio");

        // 2. Exact path preference on disk hit in `share_tracks`: Alice shares `Artist/Album/01.flac`
        //    to Bob, who already has BOTH `Other/01.mp3` (earlier Navidrome candidate) AND the
        //    exact disk hit `Artist/Album/01.flac`.
        let shared_rel = "Artist/Album/01.flac";
        let bob_other_rel = "Other/01.mp3";
        write_audio(&alice_dir, shared_rel, b"alice-flac");
        write_audio(&bob_dir, bob_other_rel, b"bob-mp3");
        write_audio(&bob_dir, shared_rel, b"bob-exact-flac");

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song(
                "s-alice-nested",
                "Nested",
                "Artist",
                "Album",
                2,
                &alice_dir,
                nested_rel,
                12,
                Some("mbid-nested"),
            ),
            "alb-n",
        );
        fake.sees("alice", "s-alice-nested");

        fake.file(
            make_native_song(
                "s-alice-exact",
                "Exact",
                "Artist",
                "Album",
                2,
                &alice_dir,
                shared_rel,
                10,
                Some("mbid-exact"),
            ),
            "alb-e",
        );
        // Insert `s-bob-other` before `s-bob-exact` so `songs_for_item` sees `Other/01.mp3` first.
        fake.file(
            make_native_song(
                "s-bob-other",
                "Exact",
                "Artist",
                "Other",
                3,
                &bob_dir,
                bob_other_rel,
                7,
                Some("mbid-exact"),
            ),
            "alb-bo",
        );
        fake.file(
            make_native_song(
                "s-bob-exact",
                "Exact",
                "Artist",
                "Album",
                3,
                &bob_dir,
                shared_rel,
                14,
                Some("mbid-exact"),
            ),
            "alb-be",
        );
        fake.sees("alice", "s-alice-exact");
        fake.sees("bob", "s-bob-other");
        fake.sees("bob", "s-bob-exact");

        let guard = Guard::new(&db, &fake, None);

        // Verify `parent` is NOT counted as owning Bob's nested file via disk hit.
        let recipients = list_recipients_for_target(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-alice-nested".into()])),
        )
        .await
        .unwrap();
        let parent = recipients.iter().find(|r| r.user_id == "parent").unwrap();
        assert_eq!(
            parent.owned_track_count,
            Some(0),
            "disk hit inside another user's nested folder must not count as parent's ownership"
        );

        // Verify `share_tracks` resolves `target_song_id` on disk hit preferring `canon` (`s-bob-exact`).
        let (acq, _) = Acquire::for_test(db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let report = share_tracks(
            &guard,
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            ShareTracksRequest {
                selection: TrackSelection::Songs(vec!["s-alice-exact".into()]),
                recipient_user_ids: vec!["bob".into()],
                dry_run: false,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();
        assert_eq!(report.already_in_library_count, 1);
        assert_eq!(report.entries[0].status, ShareItemStatus::AlreadyInLibrary);
        assert_eq!(
            report.entries[0].target_song_id.as_deref(),
            Some("s-bob-exact"),
            "disk hit in share_tracks must resolve target_song_id preferring the exact path match"
        );
    }

    #[tokio::test]
    async fn check_share_target_classifies_legacy_other_user_discovery_and_partial_albums() {
        use crate::core::jobs::runner::Acquire;
        use crate::test_navidrome::NavidromeFor;

        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        let legacy_dir = tmp.path().join("common_legacy");
        let outside_dir = tmp.path().join("stray_outside");
        insert_user_with_folder(&db, "alice", &alice_dir).await;
        insert_user_with_folder(&db, "bob", &bob_dir).await;
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        // Register unmigrated legacy folder for Alice (NOT in active `folders`).
        sqlx::query(
            "INSERT INTO legacy_folders (id, user_id, name, path, was_shared, target_folder_id) \
             VALUES ('leg-1', 'alice', 'Common', ?, 1, 'f-alice')",
        )
        .bind(legacy_dir.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();

        write_audio(&alice_dir, "Artist/Alb/01.flac", b"alice-track-1");
        write_audio(&alice_dir, "Discovery/Mix/02.flac", b"alice-disc-2");
        write_audio(&bob_dir, "Artist/Alb/01.flac", b"alice-track-1");
        write_audio(&bob_dir, "Secret/03.flac", b"bob-secret-3");
        write_audio(&legacy_dir, "Band/Old/01.flac", b"legacy-track-1");
        write_audio(&outside_dir, "X/01.flac", b"outside-1");

        let fake = FakeNavidrome::default();
        fake.file(
            make_native_song("s-ok", "Track 1", "Artist", "Alb", 2, &alice_dir, "Artist/Alb/01.flac", 13, None),
            "alb-mix",
        );
        fake.file(
            make_native_song("s-disc", "Disc 2", "Artist", "Alb", 2, &alice_dir, "Discovery/Mix/02.flac", 12, None),
            "alb-mix",
        );
        fake.file(
            make_native_song("s-leg", "Legacy", "Band", "Old", 9, &legacy_dir, "Band/Old/01.flac", 14, None),
            "alb-leg",
        );
        fake.file(
            make_native_song("s-bob", "Secret", "BobArt", "Sec", 3, &bob_dir, "Secret/03.flac", 12, None),
            "alb-bob",
        );
        fake.file(
            make_native_song("s-out", "Out", "OutArt", "Out", 8, &outside_dir, "X/01.flac", 9, None),
            "alb-out",
        );
        for sid in ["s-ok", "s-disc", "s-leg", "s-bob", "s-out"] {
            fake.sees("alice", sid);
        }
        fake.sees("bob", "s-bob");

        let guard = Guard::new(&db, &fake, None);

        // 1. Legacy folder track -> LegacyFolder, shareable=0, skips duplicate checks
        let leg_check = check_share_target_in(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-leg".into()])),
        )
        .await
        .unwrap();
        assert_eq!(leg_check.shareable_track_count, 0);
        assert_eq!(leg_check.unshareable_track_count, 1);
        assert_eq!(leg_check.blocked_reason, Some(ShareBlockReason::LegacyFolder));
        assert!(leg_check.blocked_message.as_deref().unwrap().contains("legacy shared folder"));
        assert!(leg_check
            .recipients
            .iter()
            .all(|r| r.owned_track_count.is_none() && r.total_track_count.is_none()));

        // `share_tracks` reuses the same classifier and returns the clear legacy reason
        let (acq, _) = Acquire::for_test(db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let leg_share = share_tracks(
            &guard,
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            ShareTracksRequest {
                selection: TrackSelection::Songs(vec!["s-leg".into()]),
                recipient_user_ids: vec!["bob".into()],
                dry_run: false,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();
        assert_eq!(leg_share.failed_count, 1);
        assert!(leg_share.entries[0]
            .failure
            .as_ref()
            .unwrap()
            .message
            .contains("legacy shared folder"));

        // 2. Another user's track -> OtherUsersLibrary, never leaks "bob" or path
        let other_check = check_share_target_in(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-bob".into()])),
        )
        .await
        .unwrap();
        assert_eq!(other_check.shareable_track_count, 0);
        assert_eq!(other_check.blocked_reason, Some(ShareBlockReason::OtherUsersLibrary));
        let msg = other_check.blocked_message.as_deref().unwrap();
        assert!(!msg.contains("bob") && !msg.contains(bob_dir.to_str().unwrap()));

        // 3. Outside library -> OutsideLibrary
        let out_check = check_share_target_in(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-out".into()])),
        )
        .await
        .unwrap();
        assert_eq!(out_check.blocked_reason, Some(ShareBlockReason::OutsideLibrary));

        // 4. Partial album (1 shareable + 1 discovery) -> runs duplicate checks for shareable track AND reports skipped track
        let partial_check = check_share_target_in(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Album("alb-mix".into())),
        )
        .await
        .unwrap();
        assert_eq!(partial_check.shareable_track_count, 1);
        assert_eq!(partial_check.unshareable_track_count, 1);
        assert_eq!(
            partial_check.blocked_reason,
            Some(ShareBlockReason::PendingDiscovery)
        );
        let bob = partial_check
            .recipients
            .iter()
            .find(|r| r.user_id == "bob")
            .unwrap();
        assert_eq!(bob.owned_track_count, Some(1));
        assert_eq!(bob.total_track_count, Some(1));

        // 5. Validates shareability even when recipients list is empty!
        UserSettings::upsert_in(
            &db,
            "bob",
            crate::models::user_settings::UpdateUserSettings {
                accept_shares: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let no_recips_check = check_share_target_in(
            &guard,
            &test_ctx("alice"),
            Some(TrackSelection::Songs(vec!["s-leg".into()])),
        )
        .await
        .unwrap();
        assert!(no_recips_check.recipients.is_empty());
        assert_eq!(no_recips_check.shareable_track_count, 0);
        assert_eq!(
            no_recips_check.blocked_reason,
            Some(ShareBlockReason::LegacyFolder)
        );
    }

    #[tokio::test]
    async fn share_notifications_cover_single_album_partial_mixed_and_blank_sender() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        crate::core::folder_of(&db, "bob").await;
        crate::core::folder_of(&db, "carol").await;

        let make_entry = |song_id: &str,
                          title: &str,
                          artist: &str,
                          album: &str,
                          recip: &str,
                          status: ShareItemStatus,
                          target_song_id: Option<&str>| {
            ShareResultEntry {
                song_id: song_id.into(),
                title: title.into(),
                artist: artist.into(),
                album: album.into(),
                recipient_user_id: recip.into(),
                recipient_username: recip.into(),
                status,
                link_mode: Some(LinkMode::Hardlink),
                target_path: Some(format!("/music/{recip}/{title}.flac")),
                target_song_id: target_song_id.map(str::to_string),
                failure: None,
                warnings: Vec::new(),
            }
        };

        // 1. Single track with target_song_id == None -> cover_art_id MUST be None (never source_song_id).
        let created = create_share_notifications_in(
            &db,
            &test_ctx("alice"),
            "batch-single",
            false,
            &[make_entry(
                "src-1",
                "Teardrop",
                "Massive Attack",
                "Mezzanine",
                "bob",
                ShareItemStatus::Shared,
                None,
            )],
            None,
        )
        .await;
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].0, "bob");
        assert_eq!(created[0].1.title, "alice shared a track");
        assert_eq!(created[0].1.body, "Teardrop · Massive Attack");
        let p1 = created[0].1.share_payload().unwrap();
        assert!(!p1.is_album);
        assert_eq!(p1.cover_art_id, None);
        assert_eq!(p1.lead_song_id, None);

        // 2. Partial album (2 shared + 3 already owned for bob, 5 already owned for carol -> only bob notified).
        let partial_entries = vec![
            make_entry("s1", "Track 1", "Massive Attack", "Mezzanine", "bob", ShareItemStatus::Shared, Some("bob-t1")),
            make_entry("s2", "Track 2", "Massive Attack", "Mezzanine", "bob", ShareItemStatus::Shared, Some("bob-t2")),
            make_entry("s3", "Track 3", "Massive Attack", "Mezzanine", "bob", ShareItemStatus::AlreadyInLibrary, Some("bob-t3")),
            make_entry("s4", "Track 4", "Massive Attack", "Mezzanine", "bob", ShareItemStatus::AlreadyInLibrary, None),
            make_entry("s5", "Track 5", "Massive Attack", "Mezzanine", "bob", ShareItemStatus::AlreadyInLibrary, None),
            make_entry("s1", "Track 1", "Massive Attack", "Mezzanine", "carol", ShareItemStatus::AlreadyInLibrary, None),
        ];
        let created2 = create_share_notifications_in(
            &db,
            &test_ctx("alice"),
            "batch-partial-album",
            true,
            &partial_entries,
            None,
        )
        .await;
        assert_eq!(created2.len(), 1);
        assert_eq!(created2[0].0, "bob");
        assert_eq!(created2[0].1.title, "alice shared an album");
        assert_eq!(
            created2[0].1.body,
            "Mezzanine · Massive Attack (2 new tracks)"
        );
        let p2 = created2[0].1.share_payload().unwrap();
        assert!(p2.is_album);
        assert_eq!(p2.track_count, 2);
        assert_eq!(p2.already_owned_count, 3);
        assert_eq!(p2.cover_art_id.as_deref(), Some("bob-t1"));

        // 3. Mixed multi-track with blank sender username -> "Someone" fallback.
        let mut blank_sender = test_ctx("alice");
        blank_sender.username = "   ".into();
        let created3 = create_share_notifications_in(
            &db,
            &blank_sender,
            "batch-mixed",
            false,
            &[
                make_entry("s1", "Song One", "Artist A", "Album A", "carol", ShareItemStatus::Shared, Some("c1")),
                make_entry("s2", "Song Two", "Artist B", "Album B", "carol", ShareItemStatus::Shared, Some("c2")),
            ],
            None,
        )
        .await;
        assert_eq!(created3.len(), 1);
        assert_eq!(created3[0].1.title, "Someone shared 2 tracks");
        assert_eq!(created3[0].1.body, "Song One and 1 more");
        assert!(!created3[0].1.share_payload().unwrap().is_album);

        // 4. Recipients without persisted track_shares rows are not notified.
        let mut persisted = HashSet::new();
        persisted.insert("bob".to_string());
        let created4 = create_share_notifications_in(
            &db,
            &test_ctx("alice"),
            "batch-filtered-persisted",
            false,
            &[
                make_entry("s1", "Song One", "Artist A", "Album A", "bob", ShareItemStatus::Shared, None),
                make_entry("s1", "Song One", "Artist A", "Album A", "carol", ShareItemStatus::Shared, None),
            ],
            Some(&persisted),
        )
        .await;
        assert_eq!(created4.len(), 1);
        assert_eq!(created4[0].0, "bob");
    }

    #[tokio::test]
    async fn get_share_batch_enforces_role_isolation_lazy_backfill_and_removed_detection() {
        let db = test_db::migrated().await;
        let tmp = tempfile::tempdir().unwrap();
        // Use unique per-test user and song IDs so process-wide recently-deleted caches
        // populated by other parallel tests (which also use "alice"/"s1") cannot interfere.
        let run = uuid::Uuid::new_v4().simple().to_string();
        let alice = format!("batch-alice-{run}");
        let bob = format!("batch-bob-{run}");
        let carol = format!("batch-carol-{run}");
        let s1 = format!("batch-s1-{run}");
        let s2 = format!("batch-s2-{run}");
        let s3 = format!("batch-s3-{run}");
        let s4 = format!("batch-s4-{run}");
        let b1 = format!("batch-b1-{run}");
        let b2 = format!("batch-b2-{run}");
        let b3 = format!("batch-b3-{run}");

        let alice_dir = tmp.path().join("alice");
        let bob_dir = tmp.path().join("bob");
        let carol_dir = tmp.path().join("carol");
        insert_user_with_folder(&db, &alice, &alice_dir).await;
        insert_user_with_folder(&db, &bob, &bob_dir).await;
        insert_user_with_folder(&db, &carol, &carol_dir).await;

        let rel1 = "Artist/Album/01 Ready.flac";
        let rel2 = "Artist/Album/02 Backfill.flac";
        let rel3 = "Artist/Album/03 Deleted.flac";
        let rel4 = "Artist/Album/04 Indexing.flac";
        write_audio(&alice_dir, rel1, b"flac-1");
        write_audio(&alice_dir, rel2, b"flac-2");
        write_audio(&bob_dir, rel1, b"flac-1");
        write_audio(&bob_dir, rel2, b"flac-2");
        // rel3 intentionally missing from bob_dir on disk -> Removed
        write_audio(&bob_dir, rel4, b"flac-4");

        let fake = FakeNavidrome::default();
        // Sender's Navidrome has source songs s1, s2
        fake.file(
            make_native_song(&s1, "Track 1", "Artist", "Album", 1, &alice_dir, rel1, 6, None),
            "alb-a",
        );
        fake.sees(&alice, &s1);
        fake.file(
            make_native_song(&s2, "Track 2", "Artist", "Album", 1, &alice_dir, rel2, 6, None),
            "alb-a",
        );
        fake.sees(&alice, &s2);
        // Recipient's Navidrome has b1 (known) and b2 (indexed after share -> lazy backfill), not b4.
        fake.file(
            make_native_song(&b1, "Track 1", "Artist", "Album", 2, &bob_dir, rel1, 6, None),
            "alb-b",
        );
        fake.sees(&bob, &b1);
        fake.file(
            make_native_song(&b2, "Track 2", "Artist", "Album", 2, &bob_dir, rel2, 6, None),
            "alb-b",
        );
        fake.sees(&bob, &b2);

        let batch_id = format!("batch-test-{run}");
        let rows_to_insert = [
            (s1.as_str(), Some(b1.as_str()), rel1, "Track 1"),
            (s2.as_str(), None, rel2, "Track 2"),
            (s3.as_str(), Some(b3.as_str()), rel3, "Track 3"),
            (s4.as_str(), None, rel4, "Track 4"),
        ];
        for (src_id, tgt_id, rel, title) in rows_to_insert {
            TrackShareRow::insert_in(
                &db,
                &NewTrackShare {
                    batch_id: &batch_id,
                    sender_user_id: &alice,
                    recipient_user_id: &bob,
                    source_song_id: src_id,
                    target_song_id: tgt_id,
                    source_path: &alice_dir.join(rel).to_string_lossy(),
                    target_path: &bob_dir.join(rel).to_string_lossy(),
                    artist: "Artist",
                    album: "Album",
                    title,
                    link_mode: LinkMode::Hardlink,
                    origin: ShareOrigin::Ui,
                },
            )
            .await
            .unwrap();
        }
        // Also insert a migration batch -> must return None (404).
        let migration_batch_id = format!("batch-migration-hidden-{run}");
        TrackShareRow::insert_in(
            &db,
            &NewTrackShare {
                batch_id: &migration_batch_id,
                sender_user_id: &alice,
                recipient_user_id: &bob,
                source_song_id: &s1,
                target_song_id: Some(&b1),
                source_path: &alice_dir.join(rel1).to_string_lossy(),
                target_path: &bob_dir.join(rel1).to_string_lossy(),
                artist: "Artist",
                album: "Album",
                title: "Migrated",
                link_mode: LinkMode::Hardlink,
                origin: ShareOrigin::Migration,
            },
        )
        .await
        .unwrap();

        let guard = Guard::new(&db, &fake, None);

        // 1. Third-party user (carol) gets None (404).
        assert!(
            get_share_batch_in(&guard, &test_ctx(&carol), &batch_id, None)
                .await
                .unwrap()
                .is_none()
        );
        // 2. Migration batch gets None (404) even for participants.
        assert!(
            get_share_batch_in(&guard, &test_ctx(&bob), &migration_batch_id, None)
                .await
                .unwrap()
                .is_none()
        );

        // 3. Recipient (bob) view: b1 Ready, b2 lazily backfilled -> Ready, b3 missing on disk -> Removed, b4 unindexed -> Indexing.
        let bob_view = get_share_batch_in(&guard, &test_ctx(&bob), &batch_id, None)
            .await
            .unwrap()
            .expect("bob view");
        assert!(bob_view.is_recipient);
        assert_eq!(bob_view.sender_username, alice);
        assert!(bob_view.is_album);
        assert_eq!(bob_view.indexing_count, 1);
        assert_eq!(bob_view.tracks.len(), 4);
        assert_eq!(bob_view.tracks[0].status, ShareBatchTrackStatus::Ready);
        assert_eq!(bob_view.tracks[0].song_id.as_deref(), Some(b1.as_str()));
        assert_eq!(bob_view.tracks[1].status, ShareBatchTrackStatus::Ready);
        assert_eq!(bob_view.tracks[1].song_id.as_deref(), Some(b2.as_str()));
        assert_eq!(bob_view.tracks[2].status, ShareBatchTrackStatus::Removed);
        assert_eq!(bob_view.tracks[2].song_id, None);
        assert_eq!(bob_view.tracks[3].status, ShareBatchTrackStatus::Indexing);
        assert_eq!(bob_view.tracks[3].song_id, None);

        // Verify target_song_id was backfilled in SQLite for Track 2!
        let persisted_b2: Option<String> = sqlx::query_scalar(
            "SELECT target_song_id FROM track_shares WHERE batch_id = ? AND source_song_id = ?",
        )
        .bind(&batch_id)
        .bind(&s2)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(persisted_b2.as_deref(), Some(b2.as_str()));

        // 4. Sender (alice) view: strictly uses sender's own source_song_id (s1, s2 Ready; s3, s4 absent in alice's Navi -> Removed).
        let alice_view = get_share_batch_in(&guard, &test_ctx(&alice), &batch_id, None)
            .await
            .unwrap()
            .expect("alice view");
        assert!(!alice_view.is_recipient);
        assert_eq!(alice_view.recipient_usernames, vec![bob.clone()]);
        assert_eq!(alice_view.tracks[0].song_id.as_deref(), Some(s1.as_str()));
        assert_eq!(alice_view.tracks[0].status, ShareBatchTrackStatus::Ready);
        assert_eq!(alice_view.tracks[1].song_id.as_deref(), Some(s2.as_str()));
        assert_eq!(alice_view.tracks[1].status, ShareBatchTrackStatus::Ready);
        assert_eq!(alice_view.tracks[2].status, ShareBatchTrackStatus::Removed);
        assert_eq!(alice_view.tracks[3].status, ShareBatchTrackStatus::Removed);
    }

    #[tokio::test]
    async fn deleting_sender_preserves_recipient_share_batch_and_history_with_former_user_fallback()
    {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::jobs::runner::Acquire;
        use crate::models::track_share::ShareDirection;
        use crate::test_navidrome::NavidromeFor;

        let lib = Library::new().await;
        let (acq, _effects) = Acquire::for_test(lib.db.clone());
        let navidrome = NavidromeFor(Err(|| crate::services::NavidromeLookupError::NotLinked));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        // Execute a real share from alice to bob through share_tracks.
        let report = share_tracks(
            &guard,
            &navidrome,
            &acq.queue,
            &test_ctx("alice"),
            ShareTracksRequest {
                selection: TrackSelection::Songs(vec!["s1".into()]),
                recipient_user_ids: vec!["bob".into()],
                dry_run: false,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();
        assert_eq!(report.shared_count, 1);
        assert_eq!(report.created_notifications.len(), 1);

        // Delete the sender account through the real user deletion pipeline.
        crate::server_fns::user::delete_user_in(&lib.db, &acq.queue, "bob", "alice")
            .await
            .unwrap();
        assert!(User::find_by_id_in(&lib.db, "alice").await.unwrap().is_none());

        // Recipient's batch detail view still succeeds with "Former user" fallback.
        let bob_batch = get_share_batch_in(&guard, &test_ctx("bob"), &report.batch_id, None)
            .await
            .unwrap()
            .expect("recipient batch survives sender deletion");
        assert!(bob_batch.is_recipient);
        assert_eq!(bob_batch.sender_username, "Former user");
        assert_eq!(bob_batch.tracks.len(), 1);

        // Recipient's share history (Incoming and All) still succeeds with "Former user".
        for dir in [ShareDirection::Incoming, ShareDirection::All] {
            let page = TrackShareRow::page_for_user_in(&lib.db, "bob", dir, 50, 0)
                .await
                .unwrap();
            assert_eq!(page.entries.len(), 1, "expected 1 entry for {dir:?}");
            assert_eq!(page.entries[0].batch_id, report.batch_id);
            assert_eq!(page.entries[0].sender_username, "Former user");
            assert_eq!(page.entries[0].sender_user_id, "");
        }

        // Recipient's notification remains intact.
        let notifs = crate::models::notification::list_for_user_in(&lib.db, "bob", 10, 0, false)
            .await
            .unwrap();
        assert_eq!(notifs.items.len(), 1);
    }
}
