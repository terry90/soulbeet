//! User-to-user track and album sharing via filesystem hardlinks (with cross-FS
//! reflink/copy fallback), beets registration, Navidrome scan, and audit history.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use futures::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use shared::recommendation::normalize_for_matching;
use soulbeet::navidrome::models::NativeSong;
use soulbeet::{ImportMode, ImportOutcome, ImportedItem, SkipReason};
use sqlx::SqlitePool;
use tracing::{info, warn};

use super::link::{link_or_copy_file, predict_link_mode, share_sidecars};
use super::migrate_legacy::partition_paths_for_registration;
use super::{
    find_sidecars, trigger_and_wait_scan, wait_for_idle_scan, ScanWaitOutcome, TrackSelection,
    ALBUM_MAX_TRACKS, IDLE_SCAN_WAIT_MAX, SCAN_WAIT_MAX, SONGS_PER_CALL,
};
use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::{paths, rules, Guard};
use crate::core::index::NavidromeOf;
use crate::folder_policy::{canonical_folder_path, PolicyFolder, PolicyRows};
use crate::import_queue::ImportQueue;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::track_share::{LinkMode, NewTrackShare, ShareOrigin, TrackShareRow};
use crate::models::user::User;
use crate::models::user_settings::UserSettings;
use crate::services::NavidromeLookupError;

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

struct OwnershipTrack {
    song: NativeSong,
    rel_path: PathBuf,
}

struct RecipientCheckCtx {
    user_id: String,
    target_root: PathBuf,
    discovery_root: PathBuf,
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
        let pending_paths = pending
            .iter()
            .filter_map(|t| std::fs::canonicalize(&t.path).ok())
            .collect();
        let discovery_root = target_root.join("Discovery");
        Ok(Self {
            user_id: user_id.to_string(),
            target_root,
            discovery_root,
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
        return Ok(recipients);
    };
    if recipients.is_empty() {
        return Ok(recipients);
    }

    let sender = UserId::new(&ctx.user_id);

    // 1. Resolve song IDs for the selection.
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
                return Ok(recipients);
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
                return Ok(recipients);
            }
            let Some(album) = guard
                .listeners
                .album(&sender, trimmed)
                .await
                .map_err(|e| e.failure(Stage::Share, e.to_string()))?
            else {
                return Ok(recipients);
            };
            if album.song.is_empty() {
                return Ok(recipients);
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

    // 2. Load sender's folder policy & pending discovery tracks so we only count shareable tracks.
    let rows = PolicyRows::load_in(guard.db)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    let (policy_folders, _) = rows.inputs();

    let pending_discovery = DiscoveryTrackRow::pending_for_user_in(guard.db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    let pending_song_ids: HashSet<String> = pending_discovery
        .iter()
        .filter_map(|t| t.song_id.clone())
        .collect();
    let pending_paths: HashSet<PathBuf> = pending_discovery
        .iter()
        .filter_map(|t| std::fs::canonicalize(&t.path).ok())
        .collect();

    // 3. Fetch source NativeSongs concurrently and enforce the exact same
    //    ownership / shareability rules as `share_tracks` so callers cannot
    //    probe tracks they do not own or cannot share.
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

    let mut tracks: Vec<OwnershipTrack> = Vec::with_capacity(fetched.len());
    for item in fetched {
        let Some(song) = item? else {
            continue;
        };
        if pending_song_ids.contains(&song.id) {
            continue;
        }
        let Ok((source_file, _)) =
            paths::local_file_learning(guard.db, &song, guard.music_path, &sender).await
        else {
            continue;
        };
        if pending_paths.contains(&source_file) {
            continue;
        }
        let Ok(source_root) = rules::owning_folders(&source_file, &policy_folders, &sender) else {
            continue;
        };
        if rules::audio_file(&source_file).is_err() {
            continue;
        }
        let Ok(rel_path) = source_file.strip_prefix(source_root) else {
            continue;
        };
        if rel_path.as_os_str().is_empty() {
            continue;
        }
        tracks.push(OwnershipTrack {
            song,
            rel_path: rel_path.to_path_buf(),
        });
    }

    if tracks.is_empty() {
        return Ok(recipients);
    }

    let total_tracks = tracks.len();
    let mut valid_recipients: Vec<(usize, RecipientCheckCtx)> = Vec::new();
    for (idx, (u, folder)) in candidates.iter().enumerate() {
        if let Ok(root) = canonical_folder_path(Path::new(&folder.path)) {
            let rctx = RecipientCheckCtx::load(guard.db, &u.id, root).await?;
            valid_recipients.push((idx, rctx));
        }
    }

    // 4. Evaluate (recipient, track) ownership concurrently using the exact
    //    duplicate predicate. Disk checks run first; per-recipient Navidrome
    //    availability is cached on `RecipientCheckCtx` so unlinked users do not
    //    repeat DB/client lookups on every album track.
    let checks: Vec<(usize, usize)> = valid_recipients
        .iter()
        .enumerate()
        .flat_map(|(vr_idx, _)| (0..tracks.len()).map(move |t_idx| (vr_idx, t_idx)))
        .collect();

    let results: Vec<(usize, bool)> = stream::iter(checks)
        .map(|(vr_idx, t_idx)| {
            let (recip_idx, ref rctx) = valid_recipients[vr_idx];
            let track = &tracks[t_idx];
            let policy_ref = &policy_folders;
            async move {
                let (exists, _) = check_recipient_duplicate(
                    guard,
                    rctx,
                    policy_ref,
                    &track.song,
                    &track.rel_path,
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
        recipients[recip_idx].total_track_count = Some(total_tracks);
    }

    Ok(recipients)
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
        let target_root = canonical_folder_path(Path::new(&folder.path)).map_err(|e| {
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

    // 3. Load sender's folder policy & pending discovery tracks.
    let rows = PolicyRows::load_in(guard.db)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    let (policy_folders, _) = rows.inputs();

    let pending_discovery = DiscoveryTrackRow::pending_for_user_in(guard.db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Share, e))?;
    let pending_song_ids: HashSet<String> = pending_discovery
        .iter()
        .filter_map(|t| t.song_id.clone())
        .collect();
    let pending_paths: HashSet<PathBuf> = pending_discovery
        .iter()
        .filter_map(|t| std::fs::canonicalize(&t.path).ok())
        .collect();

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

        if pending_song_ids.contains(&song.id) {
            let fail = Failure::new(
                FailureCode::InvalidInput,
                Stage::Share,
                RetryAdvice::NeedsUser,
                "Pending discovery tracks must be promoted to your library before sharing",
            );
            for r in &recipients {
                entries.push(failed_entry(
                    &song.id,
                    &song.title,
                    &song.artist,
                    &song.album,
                    r,
                    fail.clone(),
                ));
            }
            continue;
        }

        let (source_file, _) = match paths::local_file_learning(
            guard.db,
            &song,
            guard.music_path,
            &sender,
        )
        .await
        {
            Ok(v) => v,
            Err(fail) => {
                for r in &recipients {
                    entries.push(failed_entry(
                        &song.id,
                        &song.title,
                        &song.artist,
                        &song.album,
                        r,
                        fail.clone(),
                    ));
                }
                continue;
            }
        };

        if pending_paths.contains(&source_file) {
            let fail = Failure::new(
                FailureCode::InvalidInput,
                Stage::Share,
                RetryAdvice::NeedsUser,
                "Pending discovery tracks must be promoted to your library before sharing",
            );
            for r in &recipients {
                entries.push(failed_entry(
                    &song.id,
                    &song.title,
                    &song.artist,
                    &song.album,
                    r,
                    fail.clone(),
                ));
            }
            continue;
        }

        let source_root = match rules::owning_folders(&source_file, &policy_folders, &sender) {
            Ok(root) => root.to_path_buf(),
            Err(fail) => {
                for r in &recipients {
                    entries.push(failed_entry(
                        &song.id,
                        &song.title,
                        &song.artist,
                        &song.album,
                        r,
                        fail.clone(),
                    ));
                }
                continue;
            }
        };

        if let Err(fail) = rules::audio_file(&source_file) {
            for r in &recipients {
                entries.push(failed_entry(
                    &song.id,
                    &song.title,
                    &song.artist,
                    &song.album,
                    r,
                    fail.clone(),
                ));
            }
            continue;
        }

        let rel_path = match source_file.strip_prefix(&source_root) {
            Ok(rel) if !rel.as_os_str().is_empty() => rel.to_path_buf(),
            _ => {
                let fail = Failure::new(
                    FailureCode::ShareFailed,
                    Stage::Share,
                    RetryAdvice::NotRetryable,
                    "Could not compute track relative path inside your library folder",
                );
                for r in &recipients {
                    entries.push(failed_entry(
                        &song.id,
                        &song.title,
                        &song.artist,
                        &song.album,
                        r,
                        fail.clone(),
                    ));
                }
                continue;
            }
        };

        checked_tracks.push(CheckedTrack {
            song,
            source_file,
            rel_path,
        });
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

            // Check duplicate on disk or in recipient's permanent Navidrome library.
            let (already_present, existing_song_id) = check_recipient_duplicate(
                guard,
                rctx,
                &policy_folders,
                &track.song,
                &track.rel_path,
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
                    .register_in_place_batch(&target_root, sources.clone(), mode)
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
                    ImportOutcome::Skipped(_) => None,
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
        for rec in &linked {
            let target_song_id = if outcome == ScanWaitOutcome::Completed {
                learn_recipient_song(guard, &rec.recipient_id, &rec.song, &rec.target_file).await
            } else {
                None
            };
            entries[rec.entry_idx].target_song_id = target_song_id.clone();
            let _ = TrackShareRow::insert_in(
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
            .await;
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

    Ok(ShareTracksReport {
        batch_id,
        dry_run: req.dry_run,
        shared_count,
        already_in_library_count,
        failed_count,
        scan_status,
        entries,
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
/// local stat), then falls back to Navidrome matching strictly inside the
/// recipient's owned permanent library (excluding pending discovery tracks and
/// nested folders owned by other users).
async fn check_recipient_duplicate(
    guard: &Guard<'_>,
    rctx: &RecipientCheckCtx,
    policy_folders: &[PolicyFolder],
    song: &NativeSong,
    rel_path: &Path,
) -> (bool, Option<String>) {
    let target_file = rctx.target_root.join(rel_path);
    if !target_file.starts_with(&rctx.discovery_root)
        && tokio::fs::try_exists(&target_file).await.unwrap_or(false)
    {
        let is_pending = tokio::fs::canonicalize(&target_file)
            .await
            .map(|c| rctx.pending_paths.contains(&c))
            .unwrap_or(false);
        if !is_pending {
            return (true, None);
        }
    }
    let existing_song_id = find_recipient_duplicate(guard, rctx, policy_folders, song).await;
    (existing_song_id.is_some(), existing_song_id)
}

/// Checks if the recipient already has a matching permanent song in their
/// Navidrome view owned strictly by `rctx.target_root` (by recording MBID or
/// normalized artist + title). Excludes pending discovery tracks and caches
/// permanent `NavidromeLookupError` states per recipient to avoid repeated DB
/// lookups across album tracks.
async fn find_recipient_duplicate(
    guard: &Guard<'_>,
    rctx: &RecipientCheckCtx,
    policy_folders: &[PolicyFolder],
    song: &NativeSong,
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
    let want_mbid = song.mbz_recording_id.as_deref().filter(|s| !s.is_empty());
    let want_artist = normalize_for_matching(&song.artist);
    let want_title = normalize_for_matching(&song.title);

    for cand in candidates {
        if rctx.pending_song_ids.contains(&cand.id) {
            continue;
        }
        let same_mbid = want_mbid.is_some()
            && cand
                .mbz_recording_id
                .as_deref()
                .filter(|s| !s.is_empty())
                == want_mbid;
        let same_name = !want_artist.is_empty()
            && !want_title.is_empty()
            && normalize_for_matching(&cand.artist) == want_artist
            && normalize_for_matching(&cand.title) == want_title;
        if !same_mbid && !same_name {
            continue;
        }
        if let Ok((local, _)) =
            paths::local_file_learning(guard.db, &cand, guard.music_path, &recipient).await
        {
            if local.starts_with(&rctx.discovery_root) || rctx.pending_paths.contains(&local) {
                continue;
            }
            if rules::owning_folders(&local, policy_folders, &recipient)
                .is_ok_and(|root| root == rctx.target_root)
            {
                return Some(cand.id);
            }
        }
    }
    None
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
    let canon_target = std::fs::canonicalize(target_file).ok()?;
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
    }
}
