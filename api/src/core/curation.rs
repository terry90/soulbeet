//! Unified track curation (Keep, Star, Rate, Drop) and Multi-Listener Delete Guard previews
//! shared by Web, Desktop, and Android clients.

use std::sync::Arc;

use async_trait::async_trait;
use shared::client::{
    AlbumCurationResult, AlbumDeleteGuardPreview, AlbumTrackGuardSummary, CurationAction,
    CurationResult, DeleteGuardPreview, DropAlbumRequest, DropTrackRequest, KeepTrackRequest,
    ListenerProtection, ListenerProtectionKind, RateTrackRequest, StarTrackRequest,
};
use shared::download::{ArchivalUpgradeOutcome, TriggerArchivalUpgradeRequest};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::navidrome::{DeletionReason, DiscoveryStatus, DiscoveryTrack};
use soulbeet::listenbrainz::models::FeedbackScore;
use soulbeet::navidrome::models::{SubsonicAlbum, SubsonicSong};
use soulbeet::navidrome::StarTarget;
use tracing::warn;

use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::core::delete_guard::{pending_track_of, song_not_found, ForgetVia, Guard, Origin, Verdict};
use crate::core::discovery::{
    is_not_pending, owned_discovery_track_in, promote_file_gone, promote_to_with_archival,
    remove_in_with_mbid, track_not_pending, DiscoveryEffects, NotDone, Replace,
};
use crate::core::index::NavidromeOf;
use crate::core::library::{album_not_found, navidrome_failure, navidrome_for};
use crate::core::listenbrainz_feedback;
use crate::import_queue::ImportQueue;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::user_settings::UserSettings;
use crate::services::NavidromeLookupError;

/// Serialize live annotation writes with a delayed import restore. Discovery
/// locks use a different ID and don't cover songs in the permanent library.
pub(crate) async fn lock_song_annotations(
    user: &crate::auth::UserId,
    song_id: &str,
) -> tokio::sync::OwnedMutexGuard<()> {
    crate::core::playlists::lock(&format!("song-annotations:{user}:{song_id}")).await
}

/// Navidrome annotation operations used by curation, abstracted for unit tests.
#[async_trait]
pub(crate) trait CurationNavidrome: Send + Sync {
    async fn get_song(&self, ctx: &UserCtx, song_id: &str) -> Result<Option<SubsonicSong>, Failure>;
    async fn get_album(
        &self,
        ctx: &UserCtx,
        album_id: &str,
    ) -> Result<Option<SubsonicAlbum>, Failure>;
    async fn set_star(&self, ctx: &UserCtx, song_id: &str, starred: bool) -> Result<(), Failure>;
    async fn set_rating(&self, ctx: &UserCtx, song_id: &str, rating: u8) -> Result<(), Failure>;
    /// Fills in the song id of a pick that was staged after Soulbeet last read the library. It
    /// stays empty while Navidrome does not list the file.
    async fn find_pick(
        &self,
        guard: &Guard<'_>,
        ctx: &UserCtx,
        pick: &mut DiscoveryTrack,
    ) -> Result<(), Failure>;
}

/// Live Navidrome implementation backed by each user's configured `NavidromeClient`.
pub(crate) struct LiveCurationNavidrome<'a>(pub &'a dyn NavidromeOf);

#[async_trait]
impl CurationNavidrome for LiveCurationNavidrome<'_> {
    async fn get_song(&self, ctx: &UserCtx, song_id: &str) -> Result<Option<SubsonicSong>, Failure> {
        let navi = navidrome_for(self.0, ctx, Stage::LibraryCheck).await?;
        navi.get_song(song_id)
            .await
            .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))
    }

    async fn get_album(
        &self,
        ctx: &UserCtx,
        album_id: &str,
    ) -> Result<Option<SubsonicAlbum>, Failure> {
        let navi = navidrome_for(self.0, ctx, Stage::LibraryCheck).await?;
        navi.get_album(album_id)
            .await
            .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))
    }

    async fn set_star(&self, ctx: &UserCtx, song_id: &str, starred: bool) -> Result<(), Failure> {
        let navi = navidrome_for(self.0, ctx, Stage::LibraryCheck).await?;
        let _guard = lock_song_annotations(&ctx.id(), song_id).await;
        navi.set_star(StarTarget::Song(song_id), starred)
            .await
            .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))
    }

    async fn set_rating(&self, ctx: &UserCtx, song_id: &str, rating: u8) -> Result<(), Failure> {
        let navi = navidrome_for(self.0, ctx, Stage::LibraryCheck).await?;
        let _guard = lock_song_annotations(&ctx.id(), song_id).await;
        navi.set_rating(song_id, rating)
            .await
            .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))
    }

    async fn find_pick(
        &self,
        guard: &Guard<'_>,
        ctx: &UserCtx,
        pick: &mut DiscoveryTrack,
    ) -> Result<(), Failure> {
        let navi = match self.0.navidrome_of(&ctx.id()).await {
            Ok(navi) => navi,
            // Nobody can have rated it.
            Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => return Ok(()),
            Err(e) => return Err(e.failure(Stage::LibraryCheck, e.to_string())),
        };
        let catalog = crate::core::catalog::fetch_user_catalog_cached(&ctx.user_id, &navi)
            .await
            .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))?;
        crate::core::contextual::reconcile_discovery_song_ids_in(
            guard.db,
            &catalog.subsonic,
            guard.music_path,
            std::slice::from_mut(pick),
        )
        .await;
        Ok(())
    }
}

fn invalid_rating() -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Rating must be between 0 and 5",
    )
}

fn protection_from_failure(failure: &Failure) -> ListenerProtection {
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
        summary: failure.message.clone(),
    }
}

fn preview_from_blocked(song_id: &str, failure: &Failure) -> DeleteGuardPreview {
    let is_listener_block = matches!(
        failure.code,
        FailureCode::DeleteBlockedByOtherUser | FailureCode::DeleteVetoUnknown
    );
    DeleteGuardPreview {
        song_id: song_id.to_string(),
        is_pending_discovery: false,
        discovery_track_id: None,
        can_delete: false,
        sole_owner: false,
        other_listeners: if is_listener_block {
            vec![protection_from_failure(failure)]
        } else {
            Vec::new()
        },
        own_playlists: Vec::new(),
        block_reason: Some(failure.message.clone()),
    }
}

fn is_delete_failure(code: FailureCode) -> bool {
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

fn effective_song_id(req_song_id: &str, track: &DiscoveryTrack) -> String {
    if !req_song_id.trim().is_empty() {
        req_song_id.to_string()
    } else {
        track.song_id.clone().unwrap_or_default()
    }
}

enum DiscoveryLookup {
    Pending(DiscoveryTrack),
    Already(DiscoveryTrack),
    NotDiscovery,
}

/// Fetches a discovery track by `(id, user_id)` regardless of status (verifying ownership
/// through its folder).
async fn find_user_discovery_by_id(
    db: &sqlx::SqlitePool,
    user_id: &str,
    track_id: &str,
) -> Result<Option<DiscoveryTrack>, Failure> {
    let row = sqlx::query_as::<_, DiscoveryTrackRow>(
        "SELECT t.* FROM discovery_tracks t \
         JOIN folders f ON f.id = t.folder_id \
         WHERE t.id = ? AND f.user_id = ?",
    )
    .bind(track_id)
    .bind(user_id)
    .fetch_optional(db)
    .await
    .map_err(|e| database_failure(Stage::LibraryCheck, e))?;
    Ok(row.map(Into::into))
}

pub(crate) enum RatingWrite {
    Attempt,
    /// One request was acknowledged or its change was seen on the server.
    Confirmed,
    /// Settle the marker without claiming any timed-out request has landed.
    Reconciled,
}

/// Keep the track's marker and its Navidrome identity in one transaction. A
/// verified song can be rated before the next scan fills in the staged ID.
pub(crate) async fn record_discovery_rating(
    db: &sqlx::SqlitePool,
    user_id: &str,
    track_id: &str,
    song_id: &str,
    rating: Option<u8>,
    write: RatingWrite,
) -> Result<(), Failure> {
    let failed = |e| database_failure(Stage::LibraryCheck, e);
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
    let (folder_id, previous) = sqlx::query_as::<_, (String, Option<i64>)>(
        "SELECT folder_id, rating FROM discovery_tracks \
         WHERE id = ? AND status = 'Pending' AND (NULLIF(song_id, '') IS NULL OR song_id = ?) \
         AND folder_id IN (SELECT id FROM folders WHERE user_id = ?)",
    )
    .bind(track_id)
    .bind(song_id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(failed)?
    .ok_or_else(track_not_pending)?;
    let unconfirmed = matches!(write, RatingWrite::Attempt);
    let alternate = if unconfirmed {
        Some(previous.unwrap_or(0))
    } else {
        None
    };
    sqlx::query(
        "INSERT INTO discovery_rating_origins \
            (folder_id, song_id, rating, unconfirmed, alternate_rating) VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(folder_id, song_id) DO UPDATE SET rating = excluded.rating, \
            unconfirmed = excluded.unconfirmed, alternate_rating = CASE \
                WHEN excluded.unconfirmed AND discovery_rating_origins.unconfirmed \
                THEN discovery_rating_origins.alternate_rating ELSE excluded.alternate_rating END",
    )
    .bind(&folder_id)
    .bind(song_id)
    .bind(rating.map(i64::from))
    .bind(unconfirmed)
    .bind(alternate)
    .execute(&mut *tx)
    .await
    .map_err(failed)?;
    // A newer success only resolves its own request. Older requests can
    // still arrive in any order, even after a restart or an ID rescan.
    let value = i64::from(rating.unwrap_or(0));
    match write {
        RatingWrite::Attempt => {
            sqlx::query(
                "INSERT INTO pending_discovery_ratings (folder_id, song_id, rating, outstanding) \
                 VALUES (?, ?, ?, 1) ON CONFLICT(folder_id, song_id, rating) \
                 DO UPDATE SET outstanding = outstanding + 1",
            )
            .bind(&folder_id)
            .bind(song_id)
            .bind(value)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        }
        RatingWrite::Confirmed => {
            for statement in [
                "DELETE FROM pending_discovery_ratings \
                 WHERE folder_id = ? AND song_id = ? AND rating = ? AND outstanding = 1",
                "UPDATE pending_discovery_ratings SET outstanding = outstanding - 1 \
                 WHERE folder_id = ? AND song_id = ? AND rating = ? AND outstanding > 1",
            ] {
                let result = sqlx::query(statement)
                    .bind(&folder_id)
                    .bind(song_id)
                    .bind(value)
                    .execute(&mut *tx)
                    .await
                    .map_err(failed)?;
                if result.rows_affected() != 0 {
                    break;
                }
            }
        }
        RatingWrite::Reconciled => {}
    }
    sqlx::query(
        "UPDATE discovery_tracks SET song_id = ?, rating = ?, rating_unconfirmed = ? WHERE id = ?",
    )
    .bind(song_id)
    .bind(rating.map(i64::from))
    .bind(unconfirmed)
    .bind(track_id)
    .execute(&mut *tx)
    .await
    .map_err(failed)?;
    tx.commit().await.map_err(failed)
}

/// Writes the rating of a pending pick, with a marker by which a rating sync knows it as
/// Soulbeet's own. Called under lock_rating.
async fn write_pick_rating(
    db: &sqlx::SqlitePool,
    navi: &dyn CurationNavidrome,
    ctx: &UserCtx,
    track_id: &str,
    song: &SubsonicSong,
    rating: u8,
) -> Result<(), Failure> {
    let requested = (rating > 0).then_some(rating);
    // Keep the intent durable until Navidrome acknowledges it. A timeout
    // does not tell us whether the server already applied the write.
    record_discovery_rating(
        db,
        &ctx.user_id,
        track_id,
        &song.id,
        requested,
        RatingWrite::Attempt,
    )
    .await?;
    let write = match navi.set_rating(ctx, &song.id, rating).await {
        Ok(()) => RatingWrite::Confirmed,
        Err(err) => match navi.get_song(ctx, &song.id).await {
            Ok(Some(observed)) if observed.user_rating.unwrap_or(0) == rating => {
                // A retry can already match before we send it. An unchanged
                // read-back doesn't establish that this request landed.
                if song.user_rating.unwrap_or(0) == rating {
                    RatingWrite::Reconciled
                } else {
                    RatingWrite::Confirmed
                }
            }
            // Even a read showing the old value can precede a delayed
            // commit. Keep the attempted marker unconfirmed until sync.
            _ => return Err(err),
        },
    };
    record_discovery_rating(
        db,
        &ctx.user_id,
        track_id,
        &song.id,
        requested,
        write,
    )
    .await
}

/// Resolves whether `song_id` (or explicit `discovery_track_id`) corresponds to a Pending or
/// already-transitioned discovery track owned by `ctx`.
async fn lookup_discovery(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    song_id: &str,
    explicit_discovery_id: Option<&str>,
) -> Result<DiscoveryLookup, Failure> {
    let pending = DiscoveryTrackRow::pending_for_user_in(guard.db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::LibraryCheck, e))?;

    let explicit = if let Some(track_id) = explicit_discovery_id.filter(|s| !s.is_empty()) {
        let Some(track) = pending.iter().find(|t| t.id == track_id) else {
            let existing = find_user_discovery_by_id(guard.db, &ctx.user_id, track_id)
                .await?
                .ok_or_else(track_not_pending)?;
            if !song_id.is_empty() && existing.song_id.as_deref().is_some_and(|id| id != song_id) {
                return Err(track_not_pending());
            }
            return Ok(DiscoveryLookup::Already(existing));
        };
        if !song_id.is_empty()
            && track
                .song_id
                .as_deref()
                .is_some_and(|id| !id.is_empty() && id != song_id)
        {
            return Err(track_not_pending());
        }
        Some(track)
    } else {
        None
    };

    // An unindexed staged track can be selected by its own ID alone. Once we have a
    // Navidrome ID (including one remembered from a previous scan), verify its file.
    let target = if song_id.trim().is_empty() {
        explicit
            .and_then(|t| t.song_id.as_deref())
            .unwrap_or_default()
    } else {
        song_id
    };
    if pending.is_empty() || target.is_empty() {
        return Ok(match explicit {
            Some(track) => DiscoveryLookup::Pending(track.clone()),
            None => DiscoveryLookup::NotDiscovery,
        });
    }
    let user = ctx.id();
    let Some(native) = guard.read_song(&user, target).await? else {
        if explicit.is_some() || pending.iter().any(|t| t.song_id.as_deref() == Some(target)) {
            return Err(song_not_found());
        }
        return Ok(DiscoveryLookup::NotDiscovery);
    };
    if native.id != target {
        return Err(song_not_found());
    }
    let matched = pending_track_of(guard.db, guard.music_path, &user, &native, &pending).await?;
    if explicit.is_some_and(|t| matched.is_none_or(|m| m.id != t.id)) {
        return Err(track_not_pending());
    }
    Ok(match matched {
        Some(track) => DiscoveryLookup::Pending(track.clone()),
        None => DiscoveryLookup::NotDiscovery,
    })
}

/// Use the same verified file identity for a rating as for a keep or drop.
async fn find_pending_for_rating(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    song_id: &str,
    explicit_discovery_id: Option<&str>,
) -> Result<Option<DiscoveryTrack>, Failure> {
    match lookup_discovery(guard, ctx, song_id, explicit_discovery_id).await? {
        DiscoveryLookup::Pending(track) => Ok(Some(track)),
        DiscoveryLookup::Already(_) => Err(track_not_pending()),
        DiscoveryLookup::NotDiscovery => Ok(None),
    }
}

async fn maybe_enqueue_archival_for_library_song(
    db: &sqlx::SqlitePool,
    ctx: &UserCtx,
    song: &SubsonicSong,
    folder_id: Option<String>,
    trigger_reason: &str,
) -> bool {
    let artist = song.artist.as_deref().map(str::trim).unwrap_or("");
    let title = song.title.trim();
    if artist.is_empty() || title.is_empty() {
        return false;
    }
    let req = TriggerArchivalUpgradeRequest {
        navidrome_song_id: Some(song.id.clone()),
        discovery_track_id: None,
        artist: artist.to_string(),
        title: title.to_string(),
        album: song.album.clone().filter(|a| !a.trim().is_empty()),
        recording_mbid: song
            .music_brainz_id
            .clone()
            .filter(|m| !m.trim().is_empty()),
        folder_id,
        codec: None,
        duration_s: song.duration.filter(|&d| d > 0),
        trigger_reason: trigger_reason.to_string(),
    };
    match crate::core::archival::enqueue_on_keep_in(db, ctx, &req).await {
        Ok(ArchivalUpgradeOutcome::Enqueued { .. }) => true,
        Ok(_) => false,
        Err(f) => {
            warn!(
                "Failed to evaluate archival FLAC upgrade on {} for '{}': {}",
                trigger_reason,
                song.title,
                crate::core::logged(&f)
            );
            false
        }
    }
}

/// Which pick is kept, where, and what happens to an earlier copy of the song.
pub(crate) struct KeepPick<'a> {
    pub track_id: &'a str,
    pub target_folder_id: Option<&'a str>,
    pub replace: Replace,
}

/// Every caller that keeps a pick for the listener comes through here. Its one star goes first,
/// as a rating sync could delete the kept song for it. While the star cannot be read or taken
/// away, nothing is imported.
pub(crate) async fn keep_pick_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    effects: &Arc<dyn DiscoveryEffects>,
    queue: &ImportQueue,
    ctx: &UserCtx,
    keep: KeepPick<'_>,
) -> Result<(DiscoveryTrack, Folder, bool), NotDone> {
    let user = ctx.id();
    let read = || async {
        owned_discovery_track_in(guard.db, keep.track_id, user.as_str(), Stage::Import)
            .await
            .map(|(track, _)| track)
            .map_err(NotDone::Unclaimed)
    };
    let mut _rating = None;
    let mut track = read().await?;
    if track.status == DiscoveryStatus::Pending {
        // Takes the same lock, so it goes before it.
        if crate::core::contextual::needs_song_id_reconciliation(&track) {
            navi.find_pick(guard, ctx, &mut track)
                .await
                .map_err(NotDone::Unclaimed)?;
        }
        // Held until the pick is imported, so no rating of it comes in between.
        _rating = Some(crate::core::ratings::lock_rating(keep.track_id).await);
        track = read().await?;
        if track.status == DiscoveryStatus::Pending {
            take_one_star_from_pick(guard, navi, ctx, &track)
                .await
                .map_err(NotDone::Unclaimed)?;
        }
    }
    promote_to_with_archival(
        guard.db,
        effects,
        queue,
        &user,
        keep.track_id,
        keep.target_folder_id,
        keep.replace,
    )
    .await
}

/// Called under lock_rating.
async fn take_one_star_from_pick(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    ctx: &UserCtx,
    track: &DiscoveryTrack,
) -> Result<(), Failure> {
    let Some(song_id) = track.song_id.as_deref().filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    let Some(song) = navi.get_song(ctx, song_id).await? else {
        return Err(match tokio::fs::try_exists(&track.path).await {
            Ok(false) => promote_file_gone(),
            _ => Failure::new(
                FailureCode::NavidromeUnreachable,
                Stage::LibraryCheck,
                RetryAdvice::SameSourceLater,
                "Navidrome does not find the song, so its rating cannot be read",
            ),
        });
    };
    if song.user_rating == Some(1) {
        write_pick_rating(guard.db, navi, ctx, &track.id, &song, 0).await?;
        tell_one_star_is_gone(guard.db, ctx, &song, song.starred.is_some());
    }
    Ok(())
}

/// A pick that was kept before loses its one star too. True when it had one.
async fn take_one_star_from_kept(
    db: &sqlx::SqlitePool,
    navi: &dyn CurationNavidrome,
    ctx: &UserCtx,
    song: &SubsonicSong,
    starred: bool,
) -> Result<bool, Failure> {
    if song.user_rating != Some(1) {
        return Ok(false);
    }
    navi.set_rating(ctx, &song.id, 0).await?;
    tell_one_star_is_gone(db, ctx, song, starred);
    Ok(true)
}

fn tell_one_star_is_gone(
    db: &sqlx::SqlitePool,
    ctx: &UserCtx,
    song: &SubsonicSong,
    starred: bool,
) {
    listenbrainz_feedback::spawn_publish_transition(
        db.clone(),
        &ctx.user_id,
        song.music_brainz_id.as_deref(),
        starred,
        song.user_rating,
        starred,
        None,
    );
    crate::events::notify_user(
        &ctx.id(),
        &[shared::events::StateDomain::Curation],
        Some(shared::events::CurationPatch {
            song_id: song.id.clone(),
            starred: None,
            rating: Some(0),
            dropped: None,
            kept: None,
        }),
        Some(song.id.clone()),
    );
}

/// Keep on a pick that was kept before, here or on another device.
async fn kept_before_result(
    db: &sqlx::SqlitePool,
    navi: &dyn CurationNavidrome,
    ctx: &UserCtx,
    req: &KeepTrackRequest,
    track: &DiscoveryTrack,
) -> Result<CurationResult, Failure> {
    let song_id = effective_song_id(&req.song_id, track);
    if !song_id.is_empty() && !req.leaves_rating {
        if let Some(song) = navi.get_song(ctx, &song_id).await? {
            take_one_star_from_kept(db, navi, ctx, &song, song.starred.is_some()).await?;
        }
    }
    Ok(kept_discovery_result(navi, ctx, &req.song_id, track, false).await)
}

/// Builds the `CurationResult` for a promoted (or already-promoted) discovery track with the
/// rating and the heart it has in Navidrome.
async fn kept_discovery_result(
    navi: &dyn CurationNavidrome,
    ctx: &UserCtx,
    req_song_id: &str,
    track: &DiscoveryTrack,
    archival_upgrade_queued: bool,
) -> CurationResult {
    let song_id = effective_song_id(req_song_id, track);
    let mut current_rating = track.rating.filter(|r| *r > 0);
    let mut fetched_starred = None;
    if !song_id.is_empty() {
        if let Ok(Some(song)) = navi.get_song(ctx, &song_id).await {
            fetched_starred = Some(song.starred.is_some());
            current_rating = song.user_rating.filter(|r| *r > 0);
        }
    }

    CurationResult {
        song_id,
        action: CurationAction::Kept,
        promoted_discovery: true,
        starred: fetched_starred,
        rating: current_rating,
        deleted_from_disk: false,
        archival_upgrade_queued,
        guard_preview: None,
        message: format!("Saved '{}' to your library", track.title),
    }
}

fn dropped_discovery_result(
    song_id: &str,
    track: &DiscoveryTrack,
    starred: Option<bool>,
) -> CurationResult {
    CurationResult {
        song_id: song_id.to_string(),
        action: CurationAction::DroppedDiscovery,
        promoted_discovery: false,
        starred,
        rating: None,
        deleted_from_disk: true,
        archival_upgrade_queued: false,
        guard_preview: None,
        message: format!("Dropped '{}' from Discovery", track.title),
    }
}

/// Evaluates Soulbeet's Multi-Listener Delete Guard for `song_id` without mutating anything.
/// Powers the Desktop Track Inspector and pre-delete confirmation sheet.
pub(crate) async fn guard_preview_in(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    song_id: &str,
) -> Result<DeleteGuardPreview, Failure> {
    let user = ctx.id();
    match guard.check_song(&user, song_id).await {
        Ok(Verdict::Discovery { track, .. }) => Ok(DeleteGuardPreview {
            song_id: song_id.to_string(),
            is_pending_discovery: true,
            discovery_track_id: Some(track.id),
            can_delete: true,
            sole_owner: true,
            other_listeners: Vec::new(),
            own_playlists: Vec::new(),
            block_reason: None,
        }),
        Ok(Verdict::Library(checked)) => Ok(DeleteGuardPreview {
            song_id: song_id.to_string(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: true,
            sole_owner: true,
            other_listeners: Vec::new(),
            own_playlists: checked.playlists.into_iter().map(|p| p.name).collect(),
            block_reason: None,
        }),
        Err(failure) if is_delete_failure(failure.code) => {
            Ok(preview_from_blocked(song_id, &failure))
        }
        Err(failure) => Err(failure),
    }
}

/// Keeps/promotes a track without altering its Navidrome star rating, except that a kept pick
/// loses one star.
/// Pending Discovery tracks are moved into the permanent library; duplicate calls on an
/// already-promoted (or currently promoting) discovery track succeed idempotently.
pub(crate) async fn keep_track_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    effects: &Arc<dyn DiscoveryEffects>,
    queue: &ImportQueue,
    ctx: &UserCtx,
    req: &KeepTrackRequest,
) -> Result<CurationResult, Failure> {
    match lookup_discovery(guard, ctx, &req.song_id, req.discovery_track_id.as_deref()).await? {
        DiscoveryLookup::Pending(track) => {
            let keep = KeepPick {
                track_id: &track.id,
                target_folder_id: req.target_folder_id.as_deref(),
                replace: Replace::Guarded(Origin::Ui),
            };
            match keep_pick_in(guard, navi, effects, queue, ctx, keep).await {
                Ok((promoted, _, archival_queued)) => {
                    let result = kept_discovery_result(
                        navi,
                        ctx,
                        &req.song_id,
                        &promoted,
                        archival_queued,
                    )
                    .await;
                    crate::events::notify_user(
                        &ctx.id(),
                        &[
                            shared::events::StateDomain::Curation,
                            shared::events::StateDomain::Mixes,
                            shared::events::StateDomain::Discovery,
                            shared::events::StateDomain::Library,
                        ],
                        Some(shared::events::CurationPatch {
                            song_id: result.song_id.clone(),
                            starred: result.starred,
                            rating: result.rating,
                            dropped: Some(false),
                            kept: Some(true),
                        }),
                        Some(result.song_id.clone()),
                    );
                    return Ok(result);
                }
                Err(not_done) => {
                    let failure = not_done.into_failure();
                    if is_not_pending(&failure) {
                        if let Some(existing) =
                            find_user_discovery_by_id(guard.db, &ctx.user_id, &track.id).await?
                        {
                            if matches!(
                                existing.status,
                                DiscoveryStatus::Promoted | DiscoveryStatus::Promoting
                            ) {
                                return kept_before_result(guard.db, navi, ctx, req, &existing)
                                    .await;
                            }
                        }
                    }
                    return Err(failure);
                }
            }
        }
        DiscoveryLookup::Already(track) => {
            if matches!(
                track.status,
                DiscoveryStatus::Promoted | DiscoveryStatus::Promoting
            ) {
                return kept_before_result(guard.db, navi, ctx, req, &track).await;
            }
            return Err(track_not_pending());
        }
        DiscoveryLookup::NotDiscovery => {}
    }

    let song = navi
        .get_song(ctx, &req.song_id)
        .await?
        .ok_or_else(song_not_found)?;

    let archival_upgrade_queued = maybe_enqueue_archival_for_library_song(
        guard.db,
        ctx,
        &song,
        req.target_folder_id.clone(),
        "keep",
    )
    .await;
    let starred = Some(song.starred.is_some());
    let rating = song.user_rating.filter(|r| *r > 0);
    crate::events::notify_user(
        &ctx.id(),
        &[
            shared::events::StateDomain::Curation,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
        ],
        Some(shared::events::CurationPatch {
            song_id: req.song_id.clone(),
            starred,
            rating,
            dropped: Some(false),
            kept: Some(true),
        }),
        Some(req.song_id.clone()),
    );

    Ok(CurationResult {
        song_id: req.song_id.clone(),
        action: CurationAction::Kept,
        promoted_discovery: false,
        starred,
        rating,
        deleted_from_disk: false,
        archival_upgrade_queued,
        guard_preview: None,
        message: format!("Kept '{}' in your library", song.title),
    })
}

/// Stars or unstars a track. Starring a Pending Discovery track automatically promotes/keeps it
/// into the permanent library without stamping an artificial star rating. Duplicate star+keep
/// calls on an already-promoted (or currently promoting) discovery track succeed idempotently.
pub(crate) async fn star_track_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    effects: &Arc<dyn DiscoveryEffects>,
    queue: &ImportQueue,
    ctx: &UserCtx,
    req: &StarTrackRequest,
) -> Result<CurationResult, Failure> {
    let discovery_lookup = if req.starred {
        let lookup =
            lookup_discovery(guard, ctx, &req.song_id, req.discovery_track_id.as_deref()).await?;
        if let DiscoveryLookup::Already(ref track) = lookup {
            if !matches!(
                track.status,
                DiscoveryStatus::Promoted | DiscoveryStatus::Promoting
            ) {
                return Err(track_not_pending());
            }
        }
        Some(lookup)
    } else {
        if let Some(id) = req.discovery_track_id.as_deref().filter(|id| !id.is_empty()) {
            lookup_discovery(guard, ctx, &req.song_id, Some(id)).await?;
        }
        None
    };

    let song_id = match &discovery_lookup {
        Some(DiscoveryLookup::Pending(track) | DiscoveryLookup::Already(track)) => {
            effective_song_id(&req.song_id, track)
        }
        _ => req.song_id.clone(),
    };

    let song = if song_id.is_empty() {
        None
    } else {
        navi.get_song(ctx, &song_id).await?
    };
    let song = match song {
        Some(song) => song,
        None => {
            if let Some(DiscoveryLookup::Already(track)) = discovery_lookup {
                return Ok(CurationResult {
                    song_id,
                    action: CurationAction::Starred,
                    promoted_discovery: true,
                    starred: None,
                    rating: track.rating.filter(|r| *r > 0),
                    deleted_from_disk: false,
                    archival_upgrade_queued: false,
                    guard_preview: None,
                    message: format!("Added '{}' to favorites and kept it in your library", track.title),
                });
            }
            return Err(song_not_found());
        }
    };
    navi.set_star(ctx, &song_id, req.starred).await?;
    listenbrainz_feedback::spawn_publish_transition(
        guard.db.clone(),
        &ctx.user_id,
        song.music_brainz_id.as_deref(),
        song.starred.is_some(),
        song.user_rating,
        req.starred,
        song.user_rating,
    );

    let mut promoted_discovery = false;
    let mut applied_rating = song.user_rating.filter(|r| *r > 0);
    let mut archival_upgrade_queued = false;

    if let Some(lookup) = discovery_lookup {
        match lookup {
            DiscoveryLookup::Pending(track) => {
                let keep = KeepPick {
                    track_id: &track.id,
                    target_folder_id: None,
                    replace: Replace::Guarded(Origin::Ui),
                };
                match keep_pick_in(guard, navi, effects, queue, ctx, keep).await {
                    Ok((_, _, queued)) => {
                        promoted_discovery = true;
                        archival_upgrade_queued = queued;
                        applied_rating = applied_rating.filter(|r| *r > 1);
                    }
                    Err(not_done) => {
                        let failure = not_done.into_failure();
                        if is_not_pending(&failure) {
                            if let Some(existing) =
                                find_user_discovery_by_id(guard.db, &ctx.user_id, &track.id).await?
                            {
                                if matches!(
                                    existing.status,
                                    DiscoveryStatus::Promoted | DiscoveryStatus::Promoting
                                ) {
                                    promoted_discovery = true;
                                    if !req.leaves_rating
                                        && take_one_star_from_kept(guard.db, navi, ctx, &song, true)
                                            .await?
                                    {
                                        applied_rating = None;
                                    }
                                } else {
                                    return Err(failure);
                                }
                            } else {
                                return Err(failure);
                            }
                        } else {
                            return Err(failure);
                        }
                    }
                }
            }
            DiscoveryLookup::Already(_) => {
                promoted_discovery = true;
                if !req.leaves_rating
                    && take_one_star_from_kept(guard.db, navi, ctx, &song, true).await?
                {
                    applied_rating = None;
                }
                archival_upgrade_queued =
                    maybe_enqueue_archival_for_library_song(guard.db, ctx, &song, None, "star")
                        .await;
            }
            DiscoveryLookup::NotDiscovery => {
                archival_upgrade_queued =
                    maybe_enqueue_archival_for_library_song(guard.db, ctx, &song, None, "star")
                        .await;
            }
        }
    }
    let domains: &[shared::events::StateDomain] = if promoted_discovery {
        &[
            shared::events::StateDomain::Curation,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Library,
        ]
    } else {
        &[
            shared::events::StateDomain::Curation,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
        ]
    };
    crate::events::notify_user(
        &ctx.id(),
        domains,
        Some(shared::events::CurationPatch {
            song_id: song_id.clone(),
            starred: Some(req.starred),
            rating: applied_rating,
            dropped: None,
            kept: promoted_discovery.then_some(true),
        }),
        Some(song_id.clone()),
    );

    let (action, message) = if req.starred && promoted_discovery {
        (
            CurationAction::Starred,
            format!("Added '{}' to favorites and kept it in your library", song.title),
        )
    } else if req.starred {
        (CurationAction::Starred, format!("Added '{}' to favorites", song.title))
    } else {
        (
            CurationAction::Unstarred,
            format!("Removed '{}' from favorites", song.title),
        )
    };

    Ok(CurationResult {
        song_id,
        action,
        promoted_discovery,
        starred: Some(req.starred),
        rating: applied_rating,
        deleted_from_disk: false,
        archival_upgrade_queued,
        guard_preview: None,
        message,
    })
}

/// Sets a pure 0-5 star quality rating on a track everywhere, including Pending Discovery tracks.
/// Never auto-promotes or auto-deletes pending discovery tracks; records Soulbeet's rating in
/// `discovery_tracks.rating` so external-client rating sync skips it.
pub(crate) async fn rate_track_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    _effects: &Arc<dyn DiscoveryEffects>,
    _queue: &ImportQueue,
    ctx: &UserCtx,
    req: &RateTrackRequest,
) -> Result<CurationResult, Failure> {
    if req.rating > 5 {
        return Err(invalid_rating());
    }
    let pending_track =
        find_pending_for_rating(guard, ctx, &req.song_id, req.discovery_track_id.as_deref())
            .await?;

    // The first lookup identifies the lock. Another write or sync could have
    // finished while we waited, so read the marker and identity again under it.
    // A song of the library is locked too, so that no rating lands between the read and the write.
    let lock = pending_track.as_ref().map_or(&req.song_id, |track| &track.id);
    let _rating = crate::core::ratings::lock_rating(lock).await;
    let pending_track = match pending_track {
        Some(track) => {
            let current = find_pending_for_rating(guard, ctx, &req.song_id, Some(&track.id))
                .await?
                .ok_or_else(track_not_pending)?;
            if current.song_id != track.song_id || current.path != track.path {
                return Err(track_not_pending());
            }
            Some(current)
        }
        None => None,
    };
    let effective_id = match &pending_track {
        Some(track) => effective_song_id(&req.song_id, track),
        None => req.song_id.clone(),
    };
    let song = navi
        .get_song(ctx, &effective_id)
        .await?
        .ok_or_else(song_not_found)?;

    let has = song.user_rating.unwrap_or(0);
    if (req.replaces.as_ref()).is_some_and(|seen| has != req.rating && !seen.contains(&has)) {
        return Ok(CurationResult {
            song_id: effective_id,
            action: CurationAction::NewerRatingKept,
            promoted_discovery: false,
            starred: Some(song.starred.is_some()),
            rating: (has > 0).then_some(has),
            deleted_from_disk: false,
            archival_upgrade_queued: false,
            guard_preview: None,
            message: format!("Kept the newer rating of '{}'", song.title),
        });
    }

    let is_pending_discovery = pending_track.is_some();
    if let Some(track) = &pending_track {
        write_pick_rating(guard.db, navi, ctx, &track.id, &song, req.rating).await?;
    } else {
        navi.set_rating(ctx, &effective_id, req.rating).await?;
    }

    listenbrainz_feedback::spawn_publish_transition(
        guard.db.clone(),
        &ctx.user_id,
        song.music_brainz_id.as_deref(),
        song.starred.is_some(),
        song.user_rating,
        song.starred.is_some(),
        (req.rating > 0).then_some(req.rating),
    );

    let guard_preview = if !is_pending_discovery && req.rating == 1 {
        let settings = UserSettings::get_in(guard.db, &ctx.user_id)
            .await
            .map_err(|e| database_failure(Stage::Input, e))?;
        if settings.auto_delete_enabled {
            guard_preview_in(guard, ctx, &effective_id).await.ok()
        } else {
            None
        }
    } else {
        None
    };

    crate::events::notify_user(
        &ctx.id(),
        &[
            shared::events::StateDomain::Curation,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
        ],
        Some(shared::events::CurationPatch {
            song_id: effective_id.clone(),
            starred: Some(song.starred.is_some()),
            rating: Some(req.rating),
            dropped: None,
            kept: None,
        }),
        Some(effective_id.clone()),
    );

    Ok(CurationResult {
        song_id: effective_id,
        action: CurationAction::Rated,
        promoted_discovery: false,
        starred: Some(song.starred.is_some()),
        rating: (req.rating > 0).then_some(req.rating),
        deleted_from_disk: false,
        archival_upgrade_queued: false,
        guard_preview,
        message: if req.rating == 0 {
            format!("Cleared rating on '{}'", song.title)
        } else {
            format!("Rated '{}' {}★", song.title, req.rating)
        },
    })
}

/// Internal outcome of `drop_track_with_outcome_in`, carrying the wire `CurationResult`
/// alongside server-only metadata (such as a dropped seasonal track's `pack_slug`) without
/// altering the external HTTP JSON contract.
pub(crate) struct DropOutcome {
    pub result: CurationResult,
    /// Non-empty seasonal `pack_slug` when a pending seasonal discovery track was freshly removed
    /// by this call (not idempotently already removed).
    pub dropped_seasonal_pack_slug: Option<String>,
}

/// Drops a Pending Discovery track (deleting its staged file + recording negative taste signal)
/// without stamping an artificial 1-star rating, or handles removal of a Permanent Library track
/// through Soulbeet's Multi-Listener Delete Guard:
/// - Sole owner + `confirm_delete == true`: deletes file via `Guard::carry_out`.
/// - Sole owner or protected + `confirm_delete == false`: returns `ConfirmationRequired` preview
///   without mutating disk or Navidrome.
/// - Protected by another listener + `confirm_delete == true`: never deletes the file; unstars &
///   sets 1★ for the caller.
/// - `DeleteVetoUnknown` and all other guard failures are always propagated as `Err`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn drop_track_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    queue: &ImportQueue,
    ctx: &UserCtx,
    req: &DropTrackRequest,
) -> Result<CurationResult, Failure> {
    drop_track_with_outcome_in(guard, navi, queue, ctx, req)
        .await
        .map(|outcome| outcome.result)
}

/// Like `drop_track_in`, returning `DropOutcome` so callers can trigger server-side follow-ups
/// (such as debounced seasonal pack refill) when a seasonal discovery track is freshly dropped.
pub(crate) async fn drop_track_with_outcome_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    queue: &ImportQueue,
    ctx: &UserCtx,
    req: &DropTrackRequest,
) -> Result<DropOutcome, Failure> {
    let user = ctx.id();

    // Direct drop by explicit discovery track id (idempotent if already removed/removing).
    match lookup_discovery(guard, ctx, &req.song_id, req.discovery_track_id.as_deref()).await? {
        DiscoveryLookup::Pending(track) => {
            let song_id = effective_song_id(&req.song_id, &track);
            return drop_pending_discovery(guard, navi, queue, ctx, &song_id, track).await;
        }
        DiscoveryLookup::Already(track) => {
            if matches!(
                track.status,
                DiscoveryStatus::Removed | DiscoveryStatus::Removing
            ) {
                let song_id = effective_song_id(&req.song_id, &track);
                return Ok(DropOutcome {
                    result: dropped_discovery_result(&song_id, &track, None),
                    dropped_seasonal_pack_slug: None,
                });
            }
            return Err(track_not_pending());
        }
        DiscoveryLookup::NotDiscovery => {}
    }

    match guard.check_song(&user, &req.song_id).await {
        Ok(Verdict::Discovery { track, .. }) => {
            let song_id = effective_song_id(&req.song_id, &track);
            drop_pending_discovery(guard, navi, queue, ctx, &song_id, track).await
        }
        Ok(Verdict::Library(checked)) => {
            let title = checked.song.title.clone();
            let preview = DeleteGuardPreview {
                song_id: req.song_id.clone(),
                is_pending_discovery: false,
                discovery_track_id: None,
                can_delete: true,
                sole_owner: true,
                other_listeners: Vec::new(),
                own_playlists: checked.playlists.iter().map(|p| p.name.clone()).collect(),
                block_reason: None,
            };

            if !req.confirm_delete {
                return Ok(DropOutcome {
                    result: CurationResult {
                        song_id: req.song_id.clone(),
                        action: CurationAction::ConfirmationRequired,
                        promoted_discovery: false,
                        starred: None,
                        rating: None,
                        deleted_from_disk: false,
                        archival_upgrade_queued: false,
                        guard_preview: Some(preview),
                        message: format!("Confirm removing '{}' from disk", title),
                    },
                    dropped_seasonal_pack_slug: None,
                });
            }

            let reason = req.reason.unwrap_or(DeletionReason::Cleanup);
            let recording_mbid = checked.song.mbz_recording_id.clone();
            guard
                .carry_out(
                    &user,
                    checked,
                    reason,
                    &Origin::Ui,
                    ForgetVia::Queue(queue.clone()),
                )
                .await
                .map_err(|e| e.into_failure())?;
            if reason == DeletionReason::Disliked {
                listenbrainz_feedback::spawn_publish_if_enabled(
                    guard.db.clone(),
                    &ctx.user_id,
                    recording_mbid.as_deref(),
                    FeedbackScore::Hate,
                );
            }
            crate::events::notify_user(
                &ctx.id(),
                &[
                    shared::events::StateDomain::Curation,
                    shared::events::StateDomain::Library,
                    shared::events::StateDomain::Mixes,
                    shared::events::StateDomain::Discovery,
                ],
                Some(shared::events::CurationPatch {
                    song_id: req.song_id.clone(),
                    starred: None,
                    rating: None,
                    dropped: Some(true),
                    kept: None,
                }),
                Some(req.song_id.clone()),
            );

            Ok(DropOutcome {
                result: CurationResult {
                    song_id: req.song_id.clone(),
                    action: CurationAction::DeletedFromLibrary,
                    promoted_discovery: false,
                    starred: None,
                    rating: None,
                    deleted_from_disk: true,
                    archival_upgrade_queued: false,
                    guard_preview: Some(preview),
                    message: format!("Deleted '{}' from library", title),
                },
                dropped_seasonal_pack_slug: None,
            })
        }
        Err(failure) if failure.code == FailureCode::DeleteBlockedByOtherUser => {
            let preview = preview_from_blocked(&req.song_id, &failure);
            if !req.confirm_delete {
                return Ok(DropOutcome {
                    result: CurationResult {
                        song_id: req.song_id.clone(),
                        action: CurationAction::ConfirmationRequired,
                        promoted_discovery: false,
                        starred: None,
                        rating: None,
                        deleted_from_disk: false,
                        archival_upgrade_queued: false,
                        guard_preview: Some(preview),
                        message:
                            "File is shared with another listener; confirm to remove it from favorites and hide it from your mixes"
                                .to_string(),
                    },
                    dropped_seasonal_pack_slug: None,
                });
            }

            // Protect the shared file: unstar and rate 1★ for this listener only so it drops
            // out of their personal mixes without affecting anyone else.
            let prev_song = navi.get_song(ctx, &req.song_id).await.ok().flatten();
            let starred = match navi.set_star(ctx, &req.song_id, false).await {
                Ok(()) => Some(false),
                Err(e) => {
                    warn!(
                        "Could not unstar protected song {} during drop: {}",
                        req.song_id, e.message
                    );
                    None
                }
            };
            let rating = match navi.set_rating(ctx, &req.song_id, 1).await {
                Ok(()) => Some(1),
                Err(e) => {
                    warn!(
                        "Could not set 1★ on protected song {} during drop: {}",
                        req.song_id, e.message
                    );
                    None
                }
            };
            if let Some(ref song) = prev_song {
                let prev_starred = song.starred.is_some();
                let prev_rating = song.user_rating;
                let next_starred = starred.unwrap_or(prev_starred);
                let next_rating = rating.or(prev_rating);
                listenbrainz_feedback::spawn_publish_transition(
                    guard.db.clone(),
                    &ctx.user_id,
                    song.music_brainz_id.as_deref(),
                    prev_starred,
                    prev_rating,
                    next_starred,
                    next_rating,
                );
            }
            crate::events::notify_user(
                &ctx.id(),
                &[
                    shared::events::StateDomain::Curation,
                    shared::events::StateDomain::Mixes,
                    shared::events::StateDomain::Discovery,
                ],
                Some(shared::events::CurationPatch {
                    song_id: req.song_id.clone(),
                    starred,
                    rating,
                    dropped: Some(false),
                    kept: None,
                }),
                Some(req.song_id.clone()),
            );

            Ok(DropOutcome {
                result: CurationResult {
                    song_id: req.song_id.clone(),
                    action: CurationAction::ProtectedAndUnstarred,
                    promoted_discovery: false,
                    starred,
                    rating,
                    deleted_from_disk: false,
                    archival_upgrade_queued: false,
                    guard_preview: Some(preview),
                    message:
                        "File kept because another listener uses it; removed from favorites and hidden from your mixes"
                            .to_string(),
                },
                dropped_seasonal_pack_slug: None,
            })
        }
        Err(failure) => Err(failure),
    }
}

async fn drop_pending_discovery(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    queue: &ImportQueue,
    ctx: &UserCtx,
    song_id: &str,
    track: DiscoveryTrack,
) -> Result<DropOutcome, Failure> {
    let user = ctx.id();
    let recording_mbid = if !song_id.is_empty() {
        navi.get_song(ctx, song_id)
            .await
            .ok()
            .flatten()
            .and_then(|s| s.music_brainz_id)
            .and_then(|raw| listenbrainz_feedback::normalize_recording_mbid(Some(&raw)))
    } else {
        None
    };
    if let Err(not_done) =
        remove_in_with_mbid(guard.db, queue, &user, &track.id, recording_mbid.as_deref()).await
    {
        let failure = not_done.into_failure();
        if is_not_pending(&failure) {
            if let Some(existing) =
                find_user_discovery_by_id(guard.db, &ctx.user_id, &track.id).await?
            {
                if matches!(
                    existing.status,
                    DiscoveryStatus::Removed | DiscoveryStatus::Removing
                ) {
                    return Ok(DropOutcome {
                        result: dropped_discovery_result(song_id, &existing, None),
                        dropped_seasonal_pack_slug: None,
                    });
                }
            }
        }
        return Err(failure);
    }

    listenbrainz_feedback::spawn_publish_if_enabled(
        guard.db.clone(),
        &ctx.user_id,
        recording_mbid.as_deref(),
        FeedbackScore::Hate,
    );

    if !song_id.is_empty() && track.song_id.as_deref() != Some(song_id) {
        crate::core::sonic::SONIC
            .remove_song_ids_in(guard.db, &[song_id.to_string()])
            .await;
        crate::navidrome_proxy::invalidate_transcode_song(song_id);
        crate::core::catalog::record_recently_deleted_songs(&ctx.user_id, &[song_id.to_string()]);
    }

    let starred = if !song_id.is_empty() {
        match navi.set_star(ctx, song_id, false).await {
            Ok(()) => Some(false),
            Err(e) => {
                warn!(
                    "Dropped discovery track '{}' but could not unstar in Navidrome: {}",
                    track.title, e.message
                );
                None
            }
        }
    } else {
        None
    };

    let patch_song_id = if !song_id.is_empty() {
        song_id.to_string()
    } else {
        track.song_id.clone().unwrap_or_default()
    };
    let patch = (!patch_song_id.is_empty()).then(|| shared::events::CurationPatch {
        song_id: patch_song_id.clone(),
        starred,
        rating: None,
        dropped: Some(true),
        kept: None,
    });
    crate::events::notify_user(
        &ctx.id(),
        &[
            shared::events::StateDomain::Curation,
            shared::events::StateDomain::Library,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
        ],
        patch,
        (!patch_song_id.is_empty()).then_some(patch_song_id),
    );
    let dropped_seasonal_pack_slug = track
        .pack_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(DropOutcome {
        result: dropped_discovery_result(song_id, &track, starred),
        dropped_seasonal_pack_slug,
    })
}

/// Outcome of `drop_album_with_outcome_in`, carrying any dropped seasonal pack slugs so the
/// server function can schedule refills.
#[derive(Debug)]
pub(crate) struct AlbumDropOutcome {
    pub result: AlbumCurationResult,
    pub dropped_seasonal_pack_slugs: Vec<String>,
}

fn push_unique_protection(target: &mut Vec<ListenerProtection>, item: ListenerProtection) {
    if !target
        .iter()
        .any(|existing| existing.kind == item.kind && existing.summary == item.summary)
    {
        target.push(item);
    }
}

fn push_unique_string(target: &mut Vec<String>, item: String) {
    if !target.iter().any(|existing| existing == &item) {
        target.push(item);
    }
}

fn album_display_name(album: &SubsonicAlbum) -> String {
    album
        .name
        .as_deref()
        .or(album.title.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown Album")
        .to_string()
}

/// Evaluates Soulbeet's Multi-Listener Delete Guard across every track in `album_id` without
/// mutating disk or Navidrome state.
pub(crate) async fn album_guard_preview_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    ctx: &UserCtx,
    album_id: &str,
) -> Result<AlbumDeleteGuardPreview, Failure> {
    let album_id = album_id.trim();
    if album_id.is_empty() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Album id must not be empty",
        ));
    }

    let album = navi
        .get_album(ctx, album_id)
        .await?
        .ok_or_else(|| album_not_found(album_id))?;

    let album_name = album_display_name(&album);
    let artist = album
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown Artist")
        .to_string();

    let user = ctx.id();
    let mut deletable_tracks: u32 = 0;
    let mut pending_discovery_tracks: u32 = 0;
    let mut protected_tracks: u32 = 0;
    let mut hard_blocked_tracks: u32 = 0;
    let mut deletable_bytes: u64 = 0;
    let mut other_listeners: Vec<ListenerProtection> = Vec::new();
    let mut own_playlists: Vec<String> = Vec::new();
    let mut block_reasons: Vec<String> = Vec::new();
    let mut tracks: Vec<AlbumTrackGuardSummary> = Vec::with_capacity(album.song.len());

    for song in &album.song {
        match guard.check_song(&user, &song.id).await {
            Ok(Verdict::Library(checked)) => {
                deletable_tracks += 1;
                deletable_bytes = deletable_bytes.saturating_add(checked.song.size);
                for pl in checked.playlists {
                    push_unique_string(&mut own_playlists, pl.name);
                }
                tracks.push(AlbumTrackGuardSummary {
                    song_id: song.id.clone(),
                    title: song.title.clone(),
                    can_delete: true,
                    is_pending_discovery: false,
                    protected_by_other_listener: false,
                    block_reason: None,
                });
            }
            Ok(Verdict::Discovery { .. }) => {
                pending_discovery_tracks += 1;
                tracks.push(AlbumTrackGuardSummary {
                    song_id: song.id.clone(),
                    title: song.title.clone(),
                    can_delete: true,
                    is_pending_discovery: true,
                    protected_by_other_listener: false,
                    block_reason: None,
                });
            }
            Err(failure) if failure.code == FailureCode::DeleteBlockedByOtherUser => {
                protected_tracks += 1;
                push_unique_protection(&mut other_listeners, protection_from_failure(&failure));
                tracks.push(AlbumTrackGuardSummary {
                    song_id: song.id.clone(),
                    title: song.title.clone(),
                    can_delete: false,
                    is_pending_discovery: false,
                    protected_by_other_listener: true,
                    block_reason: Some(failure.message),
                });
            }
            Err(failure) if is_delete_failure(failure.code) => {
                hard_blocked_tracks += 1;
                if failure.code == FailureCode::DeleteVetoUnknown {
                    push_unique_protection(&mut other_listeners, protection_from_failure(&failure));
                }
                push_unique_string(&mut block_reasons, failure.message.clone());
                tracks.push(AlbumTrackGuardSummary {
                    song_id: song.id.clone(),
                    title: song.title.clone(),
                    can_delete: false,
                    is_pending_discovery: false,
                    protected_by_other_listener: false,
                    block_reason: Some(failure.message),
                });
            }
            Err(failure) => return Err(failure),
        }
    }

    own_playlists.sort();

    Ok(AlbumDeleteGuardPreview {
        album_id: album.id,
        album_name,
        artist,
        total_tracks: album.song.len() as u32,
        deletable_tracks,
        pending_discovery_tracks,
        protected_tracks,
        hard_blocked_tracks,
        deletable_bytes,
        other_listeners,
        own_playlists,
        block_reasons,
        tracks,
    })
}

/// Deletes an album's tracks through Soulbeet's Multi-Listener Delete Guard:
/// - Sole-owner library tracks are unlinked from disk, forgotten from beets, and empty album/artist
///   directories plus orphaned sidecars/art are pruned.
/// - Pending discovery tracks are dropped from discovery staging.
/// - Tracks protected by another household listener are preserved on disk and unstarred/rated 1★
///   for the caller.
/// - Hard-blocked tracks are skipped and reported in `blocked_song_ids`. If every track in the
///   album is hard-blocked (zero deleted/dropped/protected), returns the first hard-block failure.
pub(crate) async fn drop_album_with_outcome_in(
    guard: &Guard<'_>,
    navi: &dyn CurationNavidrome,
    queue: &ImportQueue,
    ctx: &UserCtx,
    req: &DropAlbumRequest,
) -> Result<AlbumDropOutcome, Failure> {
    let album_id = req.album_id.trim();
    if album_id.is_empty() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Album id must not be empty",
        ));
    }
    if !req.confirm_delete {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Album deletion requires explicit confirmation",
        ));
    }

    let album = navi
        .get_album(ctx, album_id)
        .await?
        .ok_or_else(|| album_not_found(album_id))?;
    let album_name = album_display_name(&album);

    if album.song.is_empty() {
        return Ok(AlbumDropOutcome {
            result: AlbumCurationResult {
                album_id: album.id,
                album_name: album_name.clone(),
                deleted_tracks: 0,
                dropped_discovery_tracks: 0,
                protected_tracks: 0,
                blocked_tracks: 0,
                deleted_song_ids: Vec::new(),
                protected_song_ids: Vec::new(),
                blocked_song_ids: Vec::new(),
                message: format!("No tracks found in '{album_name}'"),
            },
            dropped_seasonal_pack_slugs: Vec::new(),
        });
    }

    // Protect-only mode (confirmed from a ProtectAll dialog): never touch files on disk even if
    // another listener removed their star/rating between preview and confirmation.
    if req.protect_only {
        let mut protected_tracks: u32 = 0;
        let mut protected_song_ids: Vec<String> = Vec::with_capacity(album.song.len());
        for song in &album.song {
            let unstarred_ok = match navi.set_star(ctx, &song.id, false).await {
                Ok(()) => true,
                Err(e) => {
                    warn!(
                        "Could not unstar song {} during protect-only album hide: {}",
                        song.id, e.message
                    );
                    false
                }
            };
            let rated_ok = match navi.set_rating(ctx, &song.id, 1).await {
                Ok(()) => true,
                Err(e) => {
                    warn!(
                        "Could not set 1★ on song {} during protect-only album hide: {}",
                        song.id, e.message
                    );
                    false
                }
            };
            let prev_starred = song.starred.is_some();
            let prev_rating = song.user_rating;
            let next_starred = if unstarred_ok { false } else { prev_starred };
            let next_rating = if rated_ok { Some(1) } else { prev_rating };
            listenbrainz_feedback::spawn_publish_transition(
                guard.db.clone(),
                &ctx.user_id,
                song.music_brainz_id.as_deref(),
                prev_starred,
                prev_rating,
                next_starred,
                next_rating,
            );
            protected_tracks += 1;
            protected_song_ids.push(song.id.clone());
        }
        for pid in &protected_song_ids {
            crate::events::notify_user(
                &ctx.id(),
                &[shared::events::StateDomain::Curation],
                Some(shared::events::CurationPatch {
                    song_id: pid.clone(),
                    starred: Some(false),
                    rating: Some(1),
                    dropped: Some(false),
                    kept: None,
                }),
                Some(pid.clone()),
            );
        }
        crate::events::notify_user(
            &ctx.id(),
            &[
                shared::events::StateDomain::Mixes,
                shared::events::StateDomain::Discovery,
            ],
            None,
            Some(album.id.clone()),
        );
        return Ok(AlbumDropOutcome {
            result: AlbumCurationResult {
                album_id: album.id,
                album_name: album_name.clone(),
                deleted_tracks: 0,
                dropped_discovery_tracks: 0,
                protected_tracks,
                blocked_tracks: 0,
                deleted_song_ids: Vec::new(),
                protected_song_ids,
                blocked_song_ids: Vec::new(),
                message: format!(
                    "Kept '{album_name}' on disk; removed {protected_tracks} track(s) from favorites and hid them from your mixes"
                ),
            },
            dropped_seasonal_pack_slugs: Vec::new(),
        });
    }

    let mut deleted_tracks: u32 = 0;
    let mut dropped_discovery_tracks: u32 = 0;
    let mut protected_tracks: u32 = 0;
    let mut blocked_tracks: u32 = 0;
    let mut deleted_song_ids: Vec<String> = Vec::new();
    let mut protected_song_ids: Vec<String> = Vec::new();
    let mut blocked_song_ids: Vec<String> = Vec::new();
    let mut dropped_seasonal_pack_slugs: Vec<String> = Vec::new();
    let mut first_block_failure: Option<Failure> = None;

    for song in &album.song {
        let track_req = DropTrackRequest {
            song_id: song.id.clone(),
            discovery_track_id: None,
            confirm_delete: true,
            reason: req.reason,
        };
        match drop_track_with_outcome_in(guard, navi, queue, ctx, &track_req).await {
            Ok(outcome) => {
                if let Some(slug) = outcome.dropped_seasonal_pack_slug {
                    push_unique_string(&mut dropped_seasonal_pack_slugs, slug);
                }
                match outcome.result.action {
                    CurationAction::DeletedFromLibrary => {
                        deleted_tracks += 1;
                        deleted_song_ids.push(song.id.clone());
                    }
                    CurationAction::DroppedDiscovery => {
                        dropped_discovery_tracks += 1;
                        deleted_song_ids.push(song.id.clone());
                    }
                    CurationAction::ProtectedAndUnstarred => {
                        protected_tracks += 1;
                        protected_song_ids.push(song.id.clone());
                    }
                    _ => {
                        blocked_tracks += 1;
                        blocked_song_ids.push(song.id.clone());
                    }
                }
            }
            Err(failure) if is_delete_failure(failure.code) => {
                warn!(
                    "Album delete skipped blocked track {} ({}) in album {}: {}",
                    song.id, song.title, album.id, failure.message
                );
                blocked_tracks += 1;
                blocked_song_ids.push(song.id.clone());
                if first_block_failure.is_none() {
                    first_block_failure = Some(failure);
                }
            }
            Err(failure) => {
                let mutated = deleted_tracks + dropped_discovery_tracks + protected_tracks > 0;
                if !mutated {
                    return Err(failure);
                }
                warn!(
                    "Album delete hit unexpected error on track {} ({}) after partial progress: {}",
                    song.id, song.title, failure.message
                );
                blocked_tracks += 1;
                blocked_song_ids.push(song.id.clone());
            }
        }
    }

    if deleted_tracks == 0 && dropped_discovery_tracks == 0 && protected_tracks == 0 {
        if let Some(failure) = first_block_failure {
            return Err(failure);
        }
    }

    let removed_total = deleted_tracks + dropped_discovery_tracks;
    let message = if removed_total > 0 && protected_tracks == 0 && blocked_tracks == 0 {
        let noun = if removed_total == 1 { "track" } else { "tracks" };
        format!("Deleted '{album_name}' ({removed_total} {noun})")
    } else if removed_total > 0 {
        let mut extras = Vec::new();
        if protected_tracks > 0 {
            extras.push(format!("{protected_tracks} kept for other listeners"));
        }
        if blocked_tracks > 0 {
            extras.push(format!("{blocked_tracks} could not be removed"));
        }
        format!(
            "Deleted {removed_total} track(s) from '{album_name}' ({})",
            extras.join(", ")
        )
    } else if protected_tracks > 0 {
        format!(
            "Kept '{album_name}' on disk for other listeners; removed {protected_tracks} track(s) from favorites and hid them from your mixes"
        )
    } else {
        format!("Could not delete '{album_name}'")
    };

    Ok(AlbumDropOutcome {
        result: AlbumCurationResult {
            album_id: album.id,
            album_name,
            deleted_tracks,
            dropped_discovery_tracks,
            protected_tracks,
            blocked_tracks,
            deleted_song_ids,
            protected_song_ids,
            blocked_song_ids,
            message,
        },
        dropped_seasonal_pack_slugs,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use shared::navidrome::{DiscoveryProgress, DiscoveryStatus};

    use super::*;
    use crate::auth::UserId;
    use crate::core::delete_guard::test_support::{FakeNavidrome, Library};
    use crate::core::delete_guard::Listeners;
    use crate::core::discovery::test_support::TestDiscovery;
    use crate::core::test_ctx;
    use crate::import_queue::test_support::{RecordingDeps, StubImporter};
    use crate::services::NavidromeLookupError;

    struct FakeCurationNavi {
        fake: Arc<FakeNavidrome>,
        stars_written: Mutex<Vec<(String, String, bool)>>,
        ratings_written: Mutex<Vec<(String, String, u8)>>,
        fail_set_rating: bool,
        silent: bool,
        lose_rating_reply: bool,
        /// Another device keeps this pick while its heart is set.
        kept_meanwhile: Option<(sqlx::SqlitePool, String)>,
        inspect_db: Option<(sqlx::SqlitePool, String)>,
        observed_db_rating_on_set: Mutex<Option<Option<u8>>>,
    }

    impl FakeCurationNavi {
        fn new(fake: Arc<FakeNavidrome>) -> Self {
            Self {
                fake,
                stars_written: Mutex::new(Vec::new()),
                ratings_written: Mutex::new(Vec::new()),
                fail_set_rating: false,
                silent: false,
                lose_rating_reply: false,
                kept_meanwhile: None,
                inspect_db: None,
                observed_db_rating_on_set: Mutex::new(None),
            }
        }
    }

    #[async_trait]
    impl CurationNavidrome for FakeCurationNavi {
        async fn get_song(
            &self,
            ctx: &UserCtx,
            song_id: &str,
        ) -> Result<Option<SubsonicSong>, Failure> {
            if self.silent {
                return Err(navidrome_down());
            }
            self.fake
                .song(&ctx.id(), song_id)
                .await
                .map_err(|e| e.failure(Stage::LibraryCheck, e.to_string()))
        }

        async fn get_album(
            &self,
            ctx: &UserCtx,
            album_id: &str,
        ) -> Result<Option<SubsonicAlbum>, Failure> {
            self.fake
                .album(&ctx.id(), album_id)
                .await
                .map_err(|e| e.failure(Stage::LibraryCheck, e.to_string()))
        }

        async fn set_star(
            &self,
            ctx: &UserCtx,
            song_id: &str,
            starred: bool,
        ) -> Result<(), Failure> {
            self.stars_written
                .lock()
                .unwrap()
                .push((ctx.user_id.clone(), song_id.to_string(), starred));
            if starred {
                self.fake.stars(&ctx.user_id, song_id);
            }
            if let Some((db, track_id)) = &self.kept_meanwhile {
                sqlx::query("UPDATE discovery_tracks SET status = 'Promoted' WHERE id = ?")
                    .bind(track_id)
                    .execute(db)
                    .await
                    .unwrap();
            }
            Ok(())
        }

        async fn set_rating(
            &self,
            ctx: &UserCtx,
            song_id: &str,
            rating: u8,
        ) -> Result<(), Failure> {
            if let Some((ref db, ref track_id)) = self.inspect_db {
                let row = DiscoveryTrackRow::get_by_id_in(db, track_id)
                    .await
                    .unwrap()
                    .unwrap();
                *self.observed_db_rating_on_set.lock().unwrap() = Some(row.rating);
            }
            if self.lose_rating_reply {
                self.fake.rates(&ctx.user_id, song_id, rating);
            }
            if self.fail_set_rating || self.lose_rating_reply {
                return Err(navidrome_down());
            }
            self.ratings_written
                .lock()
                .unwrap()
                .push((ctx.user_id.clone(), song_id.to_string(), rating));
            self.fake
                .set_rating(&ctx.id(), song_id, rating)
                .await
                .map_err(|e| e.failure(Stage::LibraryCheck, e.to_string()))
        }

        async fn find_pick(
            &self,
            _: &Guard<'_>,
            _: &UserCtx,
            _: &mut DiscoveryTrack,
        ) -> Result<(), Failure> {
            Ok(())
        }
    }

    fn navidrome_down() -> Failure {
        Failure::new(
            FailureCode::NavidromeUnreachable,
            Stage::LibraryCheck,
            RetryAdvice::SameSourceLater,
            "simulated outage",
        )
    }

    #[derive(Default)]
    struct StubDiscoveryEffects {
        imported: Mutex<Vec<(String, String)>>,
    }

    #[async_trait]
    impl DiscoveryEffects for StubDiscoveryEffects {
        async fn claim(&self, _: &UserId, _: DiscoveryProgress) -> Result<(), Failure> {
            Ok(())
        }

        async fn current(&self, _: &UserId) -> Option<DiscoveryProgress> {
            None
        }

        fn generate(&self, _: &UserId) {}

        async fn import(
            &self,
            src: &Path,
            target: &Path,
            _: &UserId,
            _: Replace,
        ) -> Result<Option<std::path::PathBuf>, Failure> {
            self.imported.lock().unwrap().push((
                src.to_string_lossy().into_owned(),
                target.to_string_lossy().into_owned(),
            ));
            // Simulate beets moving the staged file out of Discovery.
            let _ = tokio::fs::remove_file(src).await;
            Ok(None)
        }
    }

    fn test_queue() -> ImportQueue {
        ImportQueue::new(RecordingDeps::new(Arc::new(StubImporter::new())))
    }

    async fn insert_pending_discovery(
        lib: &Library,
        track_id: &str,
        song_id: &str,
        rel_path: &str,
    ) -> std::path::PathBuf {
        let rel = format!("alice/Discovery/Balanced/{rel_path}");
        lib.song(song_id, &rel, b"audio");
        let full = lib.root.join("music").join(&rel);

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES (?, ?, 'O Holy Night', 'Marrow Choir', 'Winter Songs', ?, 'alice-music', 'Balanced', 'Pending')",
        )
        .bind(track_id)
        .bind(song_id)
        .bind(full.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        full
    }

    #[tokio::test]
    async fn starring_a_pending_discovery_track_auto_promotes_it() {
        let lib = Library::new().await;
        let staged = insert_pending_discovery(&lib, "dt-1", "s1", "Marrow Choir/01.flac").await;
        lib.fake.rates("alice", "s1", 2);
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects_inner = Arc::new(StubDiscoveryEffects::default());
        let effects: Arc<dyn DiscoveryEffects> = effects_inner.clone();
        let queue = test_queue();
        let alice = test_ctx("alice");

        let res = star_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &StarTrackRequest {
                song_id: "s1".into(),
                starred: true,
                discovery_track_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(res.action, CurationAction::Starred);
        assert!(res.promoted_discovery);
        assert_eq!(res.starred, Some(true));
        // Starring must NOT artificially stamp 3 stars; it preserves the existing rating.
        assert_eq!(res.rating, Some(2));
        assert!(navi.ratings_written.lock().unwrap().is_empty());
        assert!(!res.deleted_from_disk);
        assert_eq!(effects_inner.imported.lock().unwrap().len(), 1);
        assert!(!staged.exists());

        let row = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, DiscoveryStatus::Promoted);
    }

    #[tokio::test]
    async fn drop_deletes_sole_owner_library_track_after_confirmation() {
        let lib = Library::new().await;
        let file = lib.root.join("music/alice/A/x.flac");
        assert!(file.exists());
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        // Preview first (confirm_delete = false) must not touch the file.
        let preview_res = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: None,
                confirm_delete: false,
                reason: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(preview_res.action, CurationAction::ConfirmationRequired);
        assert!(!preview_res.deleted_from_disk);
        assert!(preview_res.guard_preview.as_ref().unwrap().can_delete);
        assert!(preview_res.guard_preview.as_ref().unwrap().sole_owner);
        assert!(file.exists());

        // Confirmed delete removes the file cleanly.
        let deleted = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: None,
                confirm_delete: true,
                reason: Some(DeletionReason::Disliked),
            },
        )
        .await
        .unwrap();
        assert_eq!(deleted.action, CurationAction::DeletedFromLibrary);
        assert!(deleted.deleted_from_disk);
        assert_eq!(deleted.starred, None);
        assert_eq!(deleted.rating, None);
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn drop_protects_shared_track_and_unstars_for_caller_only() {
        let lib = Library::new().await;
        // Bob stars the shared track so Multi-Listener Delete Guard vetoes disk deletion.
        lib.fake.stars("bob", "s1");

        let file = lib.root.join("music/alice/A/x.flac");
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let preview = guard_preview_in(&guard, &alice, "s1").await.unwrap();
        assert!(!preview.can_delete);
        assert!(!preview.sole_owner);
        assert_eq!(preview.other_listeners.len(), 1);
        assert_eq!(
            preview.other_listeners[0].kind,
            ListenerProtectionKind::OtherListenerMark
        );

        let res = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: None,
                confirm_delete: true,
                reason: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(res.action, CurationAction::ProtectedAndUnstarred);
        assert!(!res.deleted_from_disk);
        assert_eq!(res.starred, Some(false));
        assert_eq!(res.rating, Some(1));
        assert!(file.exists(), "shared file must remain on disk");
        assert!(
            navi.stars_written
                .lock()
                .unwrap()
                .iter()
                .any(|(u, s, starred)| u == "alice" && s == "s1" && !*starred)
        );
        assert!(
            navi.ratings_written
                .lock()
                .unwrap()
                .iter()
                .any(|(u, s, r)| u == "alice" && s == "s1" && *r == 1)
        );
    }

    #[tokio::test]
    async fn stale_or_mismatched_discovery_ids_never_drop_another_file() {
        let lib = Library::new().await;
        let staged = insert_pending_discovery(&lib, "dt", "s2", "Way Home.flac").await;
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let other = lib.root.join("music/alice/A/x.flac");
        for (stored, explicit) in [("s2", Some("dt")), ("s1", Some("dt")), ("s1", None)] {
            DiscoveryTrackRow::update_song_id_in(&lib.db, "dt", stored)
                .await
                .unwrap();
            let req = DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: explicit.map(str::to_owned),
                confirm_delete: true,
                reason: None,
            };
            let error = drop_track_in(&lib.guard(), &navi, &queue, &test_ctx("alice"), &req)
                .await
                .unwrap_err();
            assert!(matches!(
                error.code,
                FailureCode::ExpiredHandle | FailureCode::DeletePathUnresolved
            ));
            assert!(staged.exists() && other.exists());
            assert!(navi.stars_written.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn drop_removes_pending_discovery_track_and_records_outcome() {
        let lib = Library::new().await;
        let staged = insert_pending_discovery(&lib, "dt-drop", "s1", "Marrow Choir/drop.flac").await;
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let res = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: None,
                confirm_delete: false,
                reason: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(res.action, CurationAction::DroppedDiscovery);
        assert!(res.deleted_from_disk);
        assert_eq!(res.rating, None);
        assert!(navi.ratings_written.lock().unwrap().is_empty());
        assert!(!staged.exists());
        let row = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-drop")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, DiscoveryStatus::Removed);
    }

    #[tokio::test]
    async fn drop_with_delete_veto_unknown_propagates_error_without_mutating_navidrome() {
        let lib = Library::new().await;
        // Bob's Navidrome account cannot be read, so Delete Guard returns DeleteVetoUnknown.
        lib.fake.unreadable("bob", || {
            NavidromeLookupError::Client(soulbeet::NavidromeError::Transport("offline".into()))
        });

        let file = lib.root.join("music/alice/A/x.flac");
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let err = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: None,
                confirm_delete: true,
                reason: None,
            },
        )
        .await
        .unwrap_err();

        assert_eq!(err.code, FailureCode::DeleteVetoUnknown);
        assert!(file.exists(), "file must remain on disk on veto unknown");
        assert!(navi.stars_written.lock().unwrap().is_empty());
        assert!(navi.ratings_written.lock().unwrap().is_empty());
    }

    /// Another client kept the song while this one still held its Drop for Undo.
    #[tokio::test]
    async fn a_late_drop_of_a_song_that_was_kept_changes_nothing() {
        let lib = Library::new().await;
        insert_pending_discovery(&lib, "dt-late", "s1", "Marrow Choir/late.flac").await;
        let file = lib.root.join("music/alice/A/x.flac");
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let queue = test_queue();
        let alice = test_ctx("alice");
        let keep = KeepTrackRequest {
            song_id: "s1".into(),
            discovery_track_id: Some("dt-late".into()),
            target_folder_id: None,
            leaves_rating: false,
        };
        keep_track_in(&guard, &navi, &effects, &queue, &alice, &keep).await.unwrap();
        lib.song("s1", "alice/A/x.flac", b"audio");
        // Keep takes the one star away, so that it cannot delete the song later.
        let by_keep = [("alice".to_string(), "s1".to_string(), 0)];
        assert_eq!(*navi.ratings_written.lock().unwrap(), by_keep);

        // With the Discovery ID the song is no pick any more, without it a library song that asks.
        for discovery_track_id in [Some("dt-late".to_string()), None] {
            let named = discovery_track_id.is_some();
            let late = DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id,
                confirm_delete: false,
                reason: None,
            };
            match drop_track_in(&guard, &navi, &queue, &alice, &late).await {
                Err(failure) if named => assert_eq!(failure.code, FailureCode::ExpiredHandle),
                Ok(asked) if !named => {
                    assert_eq!(asked.action, CurationAction::ConfirmationRequired);
                    assert!(!asked.deleted_from_disk);
                }
                other => panic!("{named}: {other:?}"),
            }
        }
        assert!(file.exists());
        assert!(navi.stars_written.lock().unwrap().is_empty());
        assert_eq!(*navi.ratings_written.lock().unwrap(), by_keep);
    }

    #[tokio::test]
    async fn drop_with_confirm_delete_false_never_mutates_navidrome_on_shared_track() {
        let lib = Library::new().await;
        lib.fake.stars("bob", "s1");

        let file = lib.root.join("music/alice/A/x.flac");
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let res = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: None,
                confirm_delete: false,
                reason: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(res.action, CurationAction::ConfirmationRequired);
        assert!(!res.deleted_from_disk);
        assert_eq!(res.starred, None);
        assert_eq!(res.rating, None);
        assert!(!res.guard_preview.as_ref().unwrap().can_delete);
        assert!(file.exists());
        assert!(navi.stars_written.lock().unwrap().is_empty());
        assert!(navi.ratings_written.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn guard_preview_propagates_non_delete_failures_and_explicit_non_pending_errors() {
        let lib = Library::new().await;
        lib.fake.unreadable("alice", || {
            NavidromeLookupError::Client(soulbeet::NavidromeError::Transport("down".into()))
        });
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let alice = test_ctx("alice");

        let err = guard_preview_in(&guard, &alice, "s1").await.unwrap_err();
        assert_eq!(err.code, FailureCode::NavidromeUnreachable);

        // Explicit discovery_track_id that is not pending returns ExpiredHandle (track_not_pending).
        lib.fake.readable("alice");
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let err = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: Some("missing-dt".into()),
                confirm_delete: true,
                reason: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, FailureCode::ExpiredHandle);
    }

    #[tokio::test]
    async fn keep_and_rate_report_truthful_navidrome_state() {
        let lib = Library::new().await;
        lib.fake.stars("alice", "s1");
        let _staged = insert_pending_discovery(&lib, "dt-keep", "s1", "Marrow Choir/k.flac").await;
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        lib.fake.rates("alice", "s1", 2);
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let queue = test_queue();
        let alice = test_ctx("alice");

        // Passing empty song_id with explicit discovery_track_id resolves fallback song_id = "s1".
        // The rating it has stays, the promote threshold (3) is never reported.
        let kept = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: String::new(),
                discovery_track_id: Some("dt-keep".into()),
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(kept.song_id, "s1");
        assert!(kept.promoted_discovery);
        assert_eq!(kept.starred, Some(true));
        assert_eq!(kept.rating, Some(2));

        // Clearing rating (0) normalizes rating to None.
        let cleared = rate_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &RateTrackRequest {
                song_id: "s1".into(),
                rating: 0,
                discovery_track_id: None,
                replaces: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(cleared.rating, None);
        assert_eq!(cleared.starred, Some(true));
    }

    #[tokio::test]
    async fn a_kept_pick_comes_into_the_library_without_its_one_star() {
        for heart in [false, true] {
            let lib = Library::new().await;
            insert_pending_discovery(&lib, "dt-one", "s1", "Marrow Choir/one.flac").await;
            lib.song("s4", "alice/A/lib.flac", b"audio");
            lib.fake.rates("alice", "s4", 1);
            let music_root = lib.root.join("music");
            let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
            let navi = FakeCurationNavi::new(lib.fake.clone());
            let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
            let (queue, alice) = (test_queue(), test_ctx("alice"));
            for (song, pick) in [("s1", Some("dt-one")), ("s4", None)] {
                let (song_id, discovery_track_id) = (song.to_string(), pick.map(String::from));
                let kept = if heart {
                    let req = StarTrackRequest {
                        song_id,
                        starred: true,
                        discovery_track_id,
                        leaves_rating: false,
                    };
                    star_track_in(&guard, &navi, &effects, &queue, &alice, &req).await
                } else {
                    let req = KeepTrackRequest {
                        song_id,
                        discovery_track_id,
                        target_folder_id: None,
                        leaves_rating: false,
                    };
                    keep_track_in(&guard, &navi, &effects, &queue, &alice, &req).await
                };
                let kept = kept.unwrap();
                assert_eq!(kept.promoted_discovery, pick.is_some());
                assert_eq!(kept.rating, pick.is_none().then_some(1), "{song} {heart}");
            }
            // A song of the library keeps the star it was given.
            assert_eq!(
                *navi.ratings_written.lock().unwrap(),
                [("alice".to_string(), "s1".to_string(), 0)]
            );
        }
    }

    #[tokio::test]
    async fn keep_promotes_discovery_and_affirms_library_without_stamping_stars() {
        let lib = Library::new().await;
        // s2 is an unrated pending discovery track; s3 is an unrated permanent library track.
        lib.song("s2", "alice/Discovery/Balanced/unrated.flac", b"audio");
        lib.song("s3", "alice/A/lib.flac", b"audio");
        let staged =
            insert_pending_discovery(&lib, "dt-unrated", "s2", "Marrow Choir/unrated.flac").await;
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects_inner = Arc::new(StubDiscoveryEffects::default());
        let effects: Arc<dyn DiscoveryEffects> = effects_inner.clone();
        let queue = test_queue();
        let alice = test_ctx("alice");

        let kept_disc = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: "s2".into(),
                discovery_track_id: Some("dt-unrated".into()),
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(kept_disc.action, CurationAction::Kept);
        assert!(kept_disc.promoted_discovery);
        assert_eq!(kept_disc.rating, None);
        assert!(!staged.exists());
        assert!(navi.ratings_written.lock().unwrap().is_empty());

        // Permanent library track: keep does not stamp threshold stars either.
        let kept_lib = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: "s3".into(),
                discovery_track_id: None,
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(kept_lib.action, CurationAction::Kept);
        assert!(!kept_lib.promoted_discovery);
        assert_eq!(kept_lib.rating, None);
        assert!(navi.ratings_written.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn rate_on_pending_discovery_records_rating_without_promoting_or_deleting() {
        let lib = Library::new().await;
        let staged =
            insert_pending_discovery(&lib, "dt-rate", "s1", "Marrow Choir/rate.flac").await;
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects_inner = Arc::new(StubDiscoveryEffects::default());
        let effects: Arc<dyn DiscoveryEffects> = effects_inner.clone();
        let queue = test_queue();
        let alice = test_ctx("alice");

        // Rating 5 stars (>= threshold) records rating = 5 and does NOT promote.
        let r5 = rate_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &RateTrackRequest {
                song_id: "s1".into(),
                rating: 5,
                discovery_track_id: Some("dt-rate".into()),
                replaces: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(r5.action, CurationAction::Rated);
        assert!(!r5.promoted_discovery);
        assert!(!r5.deleted_from_disk);
        assert_eq!(r5.rating, Some(5));
        assert!(staged.exists());
        assert!(effects_inner.imported.lock().unwrap().is_empty());
        let row = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-rate")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, DiscoveryStatus::Pending);
        assert_eq!(row.rating, Some(5));

        // Rating 1 star records rating = 1 and does NOT delete.
        let r1 = rate_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &RateTrackRequest {
                song_id: "s1".into(),
                rating: 1,
                discovery_track_id: Some("dt-rate".into()),
                replaces: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(r1.action, CurationAction::Rated);
        assert!(!r1.deleted_from_disk);
        assert_eq!(r1.rating, Some(1));
        assert_eq!(r1.guard_preview, None);
        assert!(staged.exists());
        let row = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-rate")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, DiscoveryStatus::Pending);
        assert_eq!(row.rating, Some(1));

        // Clearing rating (0) resets discovery_tracks.rating to NULL.
        let r0 = rate_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &RateTrackRequest {
                song_id: "s1".into(),
                rating: 0,
                discovery_track_id: Some("dt-rate".into()),
                replaces: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(r0.action, CurationAction::Rated);
        assert_eq!(r0.rating, None);
        let row = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-rate")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, DiscoveryStatus::Pending);
        assert_eq!(row.rating, None);
    }

    #[tokio::test]
    async fn a_rating_that_waited_never_replaces_a_newer_one_and_its_song_stays() {
        use crate::core::ratings::{sync_in, AutoDeletePermit, SyncDeps, SyncRuns};
        use crate::models::user_settings::UpdateUserSettings;
        use crate::test_navidrome::{native_song, NavidromeFor, NavidromeStub};

        let lib = Library::new().await;
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                auto_delete_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let file = lib.root.join("music/alice/A/x.flac");
        let (alice, guard, queue) = (test_ctx("alice"), lib.guard(), test_queue());
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let stub = NavidromeStub::start();
        stub.header("/api/song", "X-Total-Count", "1");
        let deps = SyncDeps {
            db: &lib.db,
            navidrome: &NavidromeFor(Ok(stub.client())),
            guard: &guard,
            queue: &queue,
            discovery: &effects,
            runs: &SyncRuns::default(),
        };
        let sync = |rating: u8| {
            let mut song: serde_json::Value =
                serde_json::from_str(&native_song("s1", "Band", "Song", 180., None)).unwrap();
            song["libraryPath"] = serde_json::json!(lib.root.join("music"));
            song["path"] = serde_json::json!("alice/A/x.flac");
            song["size"] = serde_json::json!(5);
            song["rating"] = serde_json::json!(rating);
            stub.answer("/api/song", &[&format!("[{song}]")]);
            sync_in(&deps, &alice, AutoDeletePermit::Allowed)
        };
        let request = |rating, replaces: &[u8]| RateTrackRequest {
            song_id: "s1".into(),
            rating,
            discovery_track_id: None,
            replaces: Some(replaces.to_vec()),
        };
        let written = || navi.ratings_written.lock().unwrap().len();

        // One star was given while the song had none, and since then another device gave five.
        lib.fake.rates("alice", "s1", 5);
        let kept = rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(1, &[0]))
            .await
            .unwrap();
        assert_eq!(
            (kept.action, kept.rating, written()),
            (CurationAction::NewerRatingKept, Some(5), 0)
        );
        sync(5).await.unwrap();
        assert!(file.exists(), "the song the listener gave five stars");

        // Taking a rating off is a change as well.
        lib.fake.rates("alice", "s1", 0);
        let kept = rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(1, &[4, 2]))
            .await
            .unwrap();
        assert_eq!(
            (kept.action, kept.rating, written()),
            (CurationAction::NewerRatingKept, None, 0)
        );

        // Both a rating and the one before it may be what the song has.
        lib.fake.rates("alice", "s1", 2);
        for replaces in [&[4, 2][..], &[4]] {
            // The second time the answer to the first one was lost.
            let rated = rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(1, replaces))
                .await
                .unwrap();
            assert_eq!((rated.action, rated.rating), (CurationAction::Rated, Some(1)));
        }
        sync(1).await.unwrap();
        assert!(!file.exists(), "nothing newer was there, so the setting counts");
    }

    #[tokio::test]
    async fn a_client_without_the_field_replaces_whatever_the_song_has() {
        let old: RateTrackRequest =
            serde_json::from_str(r#"{"song_id":"s1","rating":2,"discovery_track_id":null}"#).unwrap();
        assert_eq!(old.replaces, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("replaces"));
        let lib = Library::new().await;
        lib.fake.rates("alice", "s1", 5);
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let rated = rate_track_in(
            &lib.guard(),
            &navi,
            &effects,
            &test_queue(),
            &test_ctx("alice"),
            &old,
        )
        .await
        .unwrap();
        assert_eq!((rated.action, rated.rating), (CurationAction::Rated, Some(2)));
    }

    #[tokio::test]
    async fn keep_star_and_drop_are_idempotent_on_duplicate_requests() {
        let lib = Library::new().await;
        let _staged = insert_pending_discovery(&lib, "dt-dup", "s1", "Marrow Choir/dup.flac").await;
        let _staged_drop =
            insert_pending_discovery(&lib, "dt-dup-drop", "s2", "Marrow Choir/dup2.flac").await;
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects_inner = Arc::new(StubDiscoveryEffects::default());
        let effects: Arc<dyn DiscoveryEffects> = effects_inner.clone();
        let queue = test_queue();
        let alice = test_ctx("alice");

        // First keep promotes the track.
        let first = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: Some("dt-dup".into()),
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(first.action, CurationAction::Kept);
        assert!(first.promoted_discovery);
        assert_eq!(effects_inner.imported.lock().unwrap().len(), 1);

        // Second keep on already-Promoted track succeeds idempotently without re-importing.
        let second = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: Some("dt-dup".into()),
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(second.action, CurationAction::Kept);
        assert!(second.promoted_discovery);
        assert_eq!(effects_inner.imported.lock().unwrap().len(), 1);

        // Star + Keep on already-Promoted track also succeeds idempotently.
        let starred = star_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &StarTrackRequest {
                song_id: "s1".into(),
                starred: true,
                discovery_track_id: Some("dt-dup".into()),
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(starred.action, CurationAction::Starred);
        assert!(starred.promoted_discovery);
        assert_eq!(effects_inner.imported.lock().unwrap().len(), 1);

        // While status is Promoting (in-flight), keep also succeeds idempotently.
        sqlx::query("UPDATE discovery_tracks SET status = 'Promoting' WHERE id = 'dt-dup'")
            .execute(&lib.db)
            .await
            .unwrap();
        let in_flight = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: Some("dt-dup".into()),
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(in_flight.action, CurationAction::Kept);
        assert!(in_flight.promoted_discovery);

        // Explicit drop on a Promoted/Promoting track is still rejected with ExpiredHandle.
        let err = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s1".into(),
                discovery_track_id: Some("dt-dup".into()),
                confirm_delete: false,
                reason: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, FailureCode::ExpiredHandle);

        // First drop removes dt-dup-drop; duplicate drop succeeds idempotently.
        let d1 = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s2".into(),
                discovery_track_id: Some("dt-dup-drop".into()),
                confirm_delete: false,
                reason: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(d1.action, CurationAction::DroppedDiscovery);
        let d2 = drop_track_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropTrackRequest {
                song_id: "s2".into(),
                discovery_track_id: Some("dt-dup-drop".into()),
                confirm_delete: false,
                reason: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(d2.action, CurationAction::DroppedDiscovery);

        // Keep on a Removed track is still rejected with ExpiredHandle.
        let err = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: "s2".into(),
                discovery_track_id: Some("dt-dup-drop".into()),
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, FailureCode::ExpiredHandle);
    }

    #[tokio::test]
    async fn a_lost_rating_reply_keeps_the_marker_when_navidrome_committed_the_write() {
        let lib = Library::new().await;
        let staged =
            insert_pending_discovery(&lib, "lost-reply", "s1", "Marrow Choir/lost.flac").await;
        lib.fake.rates("alice", "s1", 4);
        let mut navi = FakeCurationNavi::new(lib.fake.clone());
        navi.lose_rating_reply = true;
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let result = rate_track_in(
            &lib.guard(),
            &navi,
            &effects,
            &test_queue(),
            &test_ctx("alice"),
            &RateTrackRequest {
                song_id: "s1".into(),
                rating: 1,
                discovery_track_id: Some("lost-reply".into()),
                replaces: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(result.rating, Some(1));
        let state: (i64, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 'lost-reply'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(state, (1, false));
        assert!(staged.exists());
    }

    #[tokio::test]
    async fn a_timeout_retains_the_attempted_marker_even_if_the_old_rating_is_still_visible() {
        let lib = Library::new().await;
        let staged =
            insert_pending_discovery(&lib, "dt-order", "s1", "Marrow Choir/order.flac").await;
        sqlx::query("UPDATE discovery_tracks SET rating = 4 WHERE id = 'dt-order'")
            .execute(&lib.db)
            .await
            .unwrap();

        lib.fake.rates("alice", "s1", 4);
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let mut navi = FakeCurationNavi::new(lib.fake.clone());
        navi.fail_set_rating = true;
        navi.inspect_db = Some((lib.db.clone(), "dt-order".into()));
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let err = rate_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &RateTrackRequest {
                song_id: "s1".into(),
                rating: 1,
                discovery_track_id: Some("dt-order".into()),
                replaces: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, FailureCode::NavidromeUnreachable);
        assert_eq!(
            *navi.observed_db_rating_on_set.lock().unwrap(),
            Some(Some(1))
        );
        let state: (i64, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 'dt-order'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(state, (1, true));

        // Sync still sees the old value. The delayed completion must remain
        // identifiable as our own rating after this reconciliation.
        let track = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-order")
            .await
            .unwrap()
            .unwrap();
        let _lock = crate::core::ratings::lock_rating(&track.id).await;
        assert_eq!(
            crate::core::ratings::confirmed_rating(&guard, &alice.id(), &track, "s1")
                .await
                .unwrap(),
            None
        );
        lib.fake.rates("alice", "s1", 1);
        let track = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-order")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(track.rating, Some(4));
        // The delayed write is also ours. The final live check consumes
        // it instead of authorizing deletion from the earlier listing.
        assert_eq!(
            crate::core::ratings::confirmed_rating(&guard, &alice.id(), &track, "s1")
                .await
                .unwrap(),
            None
        );
        let track = DiscoveryTrackRow::get_by_id_in(&lib.db, "dt-order")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(track.rating, Some(1));
        let song = navi.get_song(&alice, "s1").await.unwrap().unwrap();
        assert!(crate::core::ratings::pending_action(
            &song,
            &std::collections::HashMap::from([("s1".into(), &track)]),
            4,
        )
        .is_none());
        assert!(staged.exists());
    }

    #[tokio::test]
    async fn a_late_one_star_write_after_a_newer_rating_cannot_remove_a_pending_track() {
        use crate::core::ratings::{sync_in, AutoDeletePermit, SyncAction, SyncDeps, SyncRuns};
        use crate::models::user_settings::UpdateUserSettings;
        use crate::test_navidrome::{native_song, NavidromeFor, NavidromeStub};

        let lib = Library::new().await;
        let staged = insert_pending_discovery(&lib, "late", "s1", "late.flac").await;
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                discovery_promote_threshold: Some(4),
                auto_delete_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let alice = test_ctx("alice");
        let guard = lib.guard();
        let queue = test_queue();
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let mut navi = FakeCurationNavi::new(lib.fake.clone());
        let request = |rating| RateTrackRequest {
            song_id: "s1".into(),
            discovery_track_id: Some("late".into()),
            rating,
            replaces: None,
        };
        lib.fake.rates("alice", "s1", 2);
        navi.fail_set_rating = true;
        for rating in [1, 5, 1, 0] {
            let err = rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(rating))
                .await
                .unwrap_err();
            assert_eq!(err.code, FailureCode::NavidromeUnreachable);
        }
        navi.fail_set_rating = false;
        rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(3))
            .await
            .unwrap();

        let stub = NavidromeStub::start();
        stub.header("/api/song", "X-Total-Count", "1");
        let deps = SyncDeps {
            db: &lib.db,
            navidrome: &NavidromeFor(Ok(stub.client())),
            guard: &guard,
            queue: &queue,
            discovery: &effects,
            runs: &SyncRuns::default(),
        };
        let observe = |rating: u8| {
            lib.fake.rates("alice", "s1", rating);
            let mut song: serde_json::Value =
                serde_json::from_str(&native_song("s1", "Band", "Song", 180., None)).unwrap();
            song["libraryPath"] = serde_json::json!(lib.root.join("music"));
            song["path"] = serde_json::json!("alice/Discovery/Balanced/late.flac");
            song["size"] = serde_json::json!(5);
            song["rating"] = serde_json::json!(rating);
            stub.answer("/api/song", &[&format!("[{song}]")]);
        };
        // The timed-out requests commit after the acknowledged 3.
        // Repeated reads of one value must not consume two separate writes.
        for rating in [1, 1, 5, 1, 0] {
            observe(rating);
            let report = sync_in(&deps, &alice, AutoDeletePermit::Allowed)
                .await
                .unwrap();
            assert_eq!(report.scanned, 1);
            assert!(report.tracks.is_empty(), "{:?}", report.tracks);
            assert!(staged.exists());
            assert_eq!(lib.track_status("late").await, "Pending");
            let track = DiscoveryTrackRow::get_by_id_in(&lib.db, "late")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(track.rating.unwrap_or(0), rating);
        }

        // An unchanged read after a timeout is not proof the retry landed.
        observe(1);
        navi.fail_set_rating = true;
        rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(1))
            .await
            .unwrap();
        // A later failure still shows the old 1. Sync must not count this
        // unchanged value as the completion of the earlier retry.
        rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(5))
            .await
            .unwrap_err();
        let report = sync_in(&deps, &alice, AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert!(report.tracks.is_empty());
        navi.fail_set_rating = false;
        rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(3))
            .await
            .unwrap();
        observe(1);
        let report = sync_in(&deps, &alice, AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert!(report.tracks.is_empty());
        assert!(staged.exists());

        // All 1s have landed. The outstanding 5 cannot block an external 1.
        rate_track_in(&guard, &navi, &effects, &queue, &alice, &request(3))
            .await
            .unwrap();
        observe(1);
        let report = sync_in(&deps, &alice, AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(report.tracks.len(), 1);
        assert_eq!(report.tracks[0].action, SyncAction::RemoveFromDiscovery);
        assert!(!staged.exists());
    }

    /// Keep, the heart, and a caller that names only the pick, as the old route does.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum By {
        Keep,
        Heart,
        OldRoute,
    }

    async fn keep_by(
        by: By,
        guard: &Guard<'_>,
        navi: &FakeCurationNavi,
        effects: &Arc<dyn DiscoveryEffects>,
    ) -> Result<Option<u8>, Failure> {
        keep_late_by(by, false, guard, navi, effects).await
    }

    /// The same, for a Keep or a heart that waited when `leaves_rating`.
    async fn keep_late_by(
        by: By,
        leaves_rating: bool,
        guard: &Guard<'_>,
        navi: &FakeCurationNavi,
        effects: &Arc<dyn DiscoveryEffects>,
    ) -> Result<Option<u8>, Failure> {
        let (queue, alice) = (test_queue(), test_ctx("alice"));
        let (song_id, discovery_track_id) = ("s1".to_string(), Some("dt-one".to_string()));
        match by {
            By::Keep => {
                let req = KeepTrackRequest {
                    song_id,
                    discovery_track_id,
                    target_folder_id: None,
                    leaves_rating,
                };
                let kept = keep_track_in(guard, navi, effects, &queue, &alice, &req).await;
                kept.map(|k| k.rating)
            }
            By::Heart => {
                let req = StarTrackRequest {
                    song_id,
                    starred: true,
                    discovery_track_id,
                    leaves_rating,
                };
                let kept = star_track_in(guard, navi, effects, &queue, &alice, &req).await;
                kept.map(|k| k.rating)
            }
            By::OldRoute => {
                let keep = KeepPick {
                    track_id: "dt-one",
                    target_folder_id: None,
                    replace: Replace::Guarded(Origin::Ui),
                };
                let kept = keep_pick_in(guard, navi, effects, &queue, &alice, keep).await;
                kept.map(|(track, ..)| track.rating)
                    .map_err(NotDone::into_failure)
            }
        }
    }

    /// The pick `dt-one` with the one star alice gave it in Soulbeet.
    async fn one_star_pick(lib: &Library) {
        insert_pending_discovery(lib, "dt-one", "s1", "Marrow Choir/one.flac").await;
        lib.fake.rates("alice", "s1", 1);
        sqlx::query("UPDATE discovery_tracks SET rating = 1 WHERE id = 'dt-one'")
            .execute(&lib.db)
            .await
            .unwrap();
    }

    async fn marker(lib: &Library) -> (Option<i64>, bool) {
        sqlx::query_as("SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 'dt-one'")
            .fetch_one(&lib.db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn nothing_is_kept_while_its_one_star_cannot_go() {
        for by in [By::Keep, By::Heart, By::OldRoute] {
            for unread in [true, false] {
                let lib = Library::new().await;
                one_star_pick(&lib).await;
                let music_root = lib.root.join("music");
                let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
                let mut navi = FakeCurationNavi::new(lib.fake.clone());
                (navi.silent, navi.fail_set_rating) = (unread, !unread);
                let test = Arc::new(TestDiscovery::default());
                let effects: Arc<dyn DiscoveryEffects> = test.clone();
                let refused = keep_by(by, &guard, &navi, &effects).await.unwrap_err();
                assert_eq!(refused.code, FailureCode::NavidromeUnreachable, "{by:?}");
                assert!(test.imports().is_empty(), "{by:?} {unread}");
                assert_eq!(lib.track_status("dt-one").await, "Pending");

                // Navidrome answers again, and Keep works.
                (navi.silent, navi.fail_set_rating) = (false, false);
                assert_eq!(keep_by(by, &guard, &navi, &effects).await.unwrap(), None);
                assert_eq!(test.imports().len(), 1, "{by:?} {unread}");
                assert_eq!(navi.ratings_written.lock().unwrap().last().unwrap().2, 0);
            }
        }
    }

    #[tokio::test]
    async fn an_import_that_is_refused_leaves_a_pick_without_its_one_star() {
        for by in [By::Keep, By::Heart, By::OldRoute] {
            let lib = Library::new().await;
            one_star_pick(&lib).await;
            let music_root = lib.root.join("music");
            let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
            let navi = FakeCurationNavi::new(lib.fake.clone());
            let test = Arc::new(TestDiscovery::default());
            test.fail_imports(promote_file_gone());
            let effects: Arc<dyn DiscoveryEffects> = test.clone();
            let refused = keep_by(by, &guard, &navi, &effects).await.unwrap_err();
            assert_eq!(refused, promote_file_gone(), "{by:?}");
            assert_eq!(lib.track_status("dt-one").await, "Pending");
            assert_eq!(
                *navi.ratings_written.lock().unwrap(),
                [("alice".to_string(), "s1".to_string(), 0)],
                "{by:?}"
            );
            assert_eq!(marker(&lib).await, (None, false), "{by:?}");
        }
    }

    #[tokio::test]
    async fn a_pick_that_was_kept_before_loses_its_one_star_too() {
        for (by, meanwhile) in [(By::Keep, false), (By::Heart, false), (By::Heart, true)] {
            let lib = Library::new().await;
            one_star_pick(&lib).await;
            let music_root = lib.root.join("music");
            let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
            let mut navi = FakeCurationNavi::new(lib.fake.clone());
            if meanwhile {
                navi.kept_meanwhile = Some((lib.db.clone(), "dt-one".into()));
            } else {
                sqlx::query("UPDATE discovery_tracks SET status = 'Promoted' WHERE id = 'dt-one'")
                    .execute(&lib.db)
                    .await
                    .unwrap();
            }
            let test = Arc::new(TestDiscovery::default());
            let effects: Arc<dyn DiscoveryEffects> = test.clone();
            navi.fail_set_rating = true;
            let refused = keep_by(by, &guard, &navi, &effects).await.unwrap_err();
            assert_eq!(refused.code, FailureCode::NavidromeUnreachable, "{by:?}");
            navi.fail_set_rating = false;
            assert_eq!(keep_by(by, &guard, &navi, &effects).await.unwrap(), None);
            assert_eq!(
                *navi.ratings_written.lock().unwrap(),
                [("alice".to_string(), "s1".to_string(), 0)],
                "{by:?} {meanwhile}"
            );
            assert!(test.imports().is_empty());
        }
    }

    #[tokio::test]
    async fn a_keep_that_waited_leaves_the_star_a_kept_song_got_since() {
        for (by, meanwhile) in [(By::Keep, false), (By::Heart, false), (By::Heart, true)] {
            let lib = Library::new().await;
            one_star_pick(&lib).await;
            let music_root = lib.root.join("music");
            let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
            let mut navi = FakeCurationNavi::new(lib.fake.clone());
            if meanwhile {
                navi.kept_meanwhile = Some((lib.db.clone(), "dt-one".into()));
            } else {
                sqlx::query("UPDATE discovery_tracks SET status = 'Promoted' WHERE id = 'dt-one'")
                    .execute(&lib.db)
                    .await
                    .unwrap();
            }
            let effects: Arc<dyn DiscoveryEffects> = Arc::new(TestDiscovery::default());
            let kept = keep_late_by(by, true, &guard, &navi, &effects).await;
            assert_eq!(kept.unwrap(), Some(1), "{by:?} {meanwhile}");
            assert!(navi.ratings_written.lock().unwrap().is_empty(), "{by:?} {meanwhile}");
        }
    }

    /// Otherwise the song that was just saved could be deleted for its star.
    #[tokio::test]
    async fn a_pick_that_still_waits_loses_its_one_star_also_when_the_keep_waited() {
        for by in [By::Keep, By::Heart] {
            let lib = Library::new().await;
            one_star_pick(&lib).await;
            let music_root = lib.root.join("music");
            let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
            let navi = FakeCurationNavi::new(lib.fake.clone());
            let test = Arc::new(TestDiscovery::default());
            let effects: Arc<dyn DiscoveryEffects> = test.clone();
            let kept = keep_late_by(by, true, &guard, &navi, &effects).await;
            assert_eq!(kept.unwrap(), None, "{by:?}");
            assert_eq!(navi.ratings_written.lock().unwrap().last().unwrap().2, 0, "{by:?}");
            assert_eq!(test.imports().len(), 1, "{by:?}");
        }
    }

    #[tokio::test]
    async fn star_track_is_idempotent_when_promoted_track_song_id_was_rescanned() {
        let lib = Library::new().await;
        let _staged = insert_pending_discovery(
            &lib,
            "dt-moved",
            "old-gone-song-id",
            "Marrow Choir/moved.flac",
        )
        .await;
        sqlx::query("UPDATE discovery_tracks SET status = 'Promoted', rating = 4 WHERE id = 'dt-moved'")
            .execute(&lib.db)
            .await
            .unwrap();

        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let queue = test_queue();
        let alice = test_ctx("alice");

        // The old record is gone after Navidrome rescanned the promoted file.
        lib.fake.unsee("alice", "old-gone-song-id");
        let res = star_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &StarTrackRequest {
                song_id: "old-gone-song-id".into(),
                starred: true,
                discovery_track_id: Some("dt-moved".into()),
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(res.action, CurationAction::Starred);
        assert!(res.promoted_discovery);
        assert_eq!(res.rating, Some(4));
        assert!(navi.stars_written.lock().unwrap().is_empty());

        // Same for Promoting (in-flight) when old song_id is already gone.
        sqlx::query("UPDATE discovery_tracks SET status = 'Promoting' WHERE id = 'dt-moved'")
            .execute(&lib.db)
            .await
            .unwrap();
        let res_promoting = star_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &StarTrackRequest {
                song_id: "old-gone-song-id".into(),
                starred: true,
                discovery_track_id: Some("dt-moved".into()),
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(res_promoting.action, CurationAction::Starred);
        assert!(res_promoting.promoted_discovery);
    }

    #[tokio::test]
    async fn keep_and_star_on_fast_acquired_library_song_enqueues_archival_upgrade() {
        let lib = Library::new().await;
        let folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'alice' LIMIT 1")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        lib.write("alice/Fast/01.opus", b"fast-opus");
        lib.fake.file(
            soulbeet::navidrome::models::NativeSong {
                id: "s-fast-1".into(),
                path: "alice/Fast/01.opus".into(),
                size: 9,
                artist: "Fast Artist".into(),
                title: "Fast Track".into(),
                album: "LP".into(),
                ..lib.record("s1")
            },
            "al1",
        );
        lib.fake.sees("alice", "s-fast-1");

        lib.write("alice/Fast/02.mp3", b"fast-mp3");
        lib.fake.file(
            soulbeet::navidrome::models::NativeSong {
                id: "s-fast-2".into(),
                path: "alice/Fast/02.mp3".into(),
                size: 8,
                artist: "Fast Artist".into(),
                title: "Fast Track 2".into(),
                album: "LP".into(),
                ..lib.record("s1")
            },
            "al1",
        );
        lib.fake.sees("alice", "s-fast-2");

        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(StubDiscoveryEffects::default());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let s1 = navi.get_song(&alice, "s-fast-1").await.unwrap().unwrap();
        crate::core::archival::record_fast_acquisition_in(
            &lib.db,
            crate::models::archival_upgrade::NewFastAcquisition {
                user_id: "alice",
                folder_id: &folder_id,
                navidrome_song_id: Some("s-fast-1"),
                discovery_track_id: None,
                artist: s1.artist.as_deref().unwrap_or("Artist"),
                title: &s1.title,
                album: s1.album.as_deref(),
                recording_mbid: Some("11111111-1111-1111-1111-111111111111"),
                backend_id: "ytdlp",
                codec: "opus",
                is_lossy: true,
                duration_s: Some(200),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let kept = keep_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &KeepTrackRequest {
                song_id: "s-fast-1".into(),
                discovery_track_id: None,
                target_folder_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert!(kept.archival_upgrade_queued);

        let s2 = navi.get_song(&alice, "s-fast-2").await.unwrap().unwrap();
        crate::core::archival::record_fast_acquisition_in(
            &lib.db,
            crate::models::archival_upgrade::NewFastAcquisition {
                user_id: "alice",
                folder_id: &folder_id,
                navidrome_song_id: Some("s-fast-2"),
                discovery_track_id: None,
                artist: s2.artist.as_deref().unwrap_or("Artist"),
                title: &s2.title,
                album: s2.album.as_deref(),
                recording_mbid: Some("22222222-2222-2222-2222-222222222222"),
                backend_id: "ytdlp",
                codec: "mp3",
                is_lossy: true,
                duration_s: Some(210),
                imported_as_is: false,
            },
        )
        .await
        .unwrap();

        let starred = star_track_in(
            &guard,
            &navi,
            &effects,
            &queue,
            &alice,
            &StarTrackRequest {
                song_id: "s-fast-2".into(),
                starred: true,
                discovery_track_id: None,
                leaves_rating: false,
            },
        )
        .await
        .unwrap();
        assert!(starred.archival_upgrade_queued);
    }

    #[tokio::test]
    async fn drop_track_with_outcome_surfaces_pack_slug_only_on_fresh_seasonal_drop() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let rel = "alice/Discovery/Seasonal/winter_holiday/01.flac";
        lib.song("song-seas-1", rel, b"audio");
        let seasonal_file = music_root.join(rel);
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, pack_slug) \
             VALUES ('dt-seas-1', 'song-seas-1', 'Winter Tune', 'Choir', 'Winter', ?, \
                     'alice-music', 'Seasonal:winter_holiday', 'Pending', 'winter_holiday')",
        )
        .bind(seasonal_file.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        let req = DropTrackRequest {
            song_id: "song-seas-1".into(),
            discovery_track_id: Some("dt-seas-1".into()),
            confirm_delete: true,
            reason: None,
        };
        let first = drop_track_with_outcome_in(&guard, &navi, &queue, &alice, &req)
            .await
            .unwrap();
        assert_eq!(first.result.action, CurationAction::DroppedDiscovery);
        assert_eq!(
            first.dropped_seasonal_pack_slug.as_deref(),
            Some("winter_holiday")
        );

        assert!(!seasonal_file.exists());
        lib.fake.unsee("alice", "song-seas-1");
        // An idempotent retry after Navidrome rescans must not re-emit the pack slug.
        let second = drop_track_with_outcome_in(&guard, &navi, &queue, &alice, &req)
            .await
            .unwrap();
        assert_eq!(second.result.action, CurationAction::DroppedDiscovery);
        assert_eq!(second.dropped_seasonal_pack_slug, None);
    }

    fn add_album_track(lib: &Library, song_id: &str, rel_path: &str, title: &str, album_id: &str) {
        let mut song = lib.record("s1");
        song.id = song_id.to_string();
        song.path = rel_path.to_string();
        song.title = title.to_string();
        song.album_id = album_id.to_string();
        song.size = 7;
        lib.fake.file(song, album_id);
        lib.write(rel_path, b"audio22");
        lib.fake.sees("alice", song_id);
        lib.fake.sees("bob", song_id);
    }

    #[tokio::test]
    async fn album_guard_preview_and_drop_deletes_sole_owner_album_and_prunes_dir() {
        let lib = Library::new().await;
        add_album_track(&lib, "s2", "alice/A/y.flac", "Silent Night", "al1");

        let file1 = lib.root.join("music/alice/A/x.flac");
        let file2 = lib.root.join("music/alice/A/y.flac");
        let album_dir = lib.root.join("music/alice/A");
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let preview = album_guard_preview_in(&guard, &navi, &alice, "al1")
            .await
            .unwrap();
        assert_eq!(preview.album_id, "al1");
        assert_eq!(preview.total_tracks, 2);
        assert_eq!(preview.deletable_tracks, 2);
        assert_eq!(preview.protected_tracks, 0);
        assert_eq!(preview.hard_blocked_tracks, 0);
        assert_eq!(preview.deletable_bytes, 12);

        // Unconfirmed album delete must refuse without touching files.
        let unconfirmed = drop_album_with_outcome_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropAlbumRequest {
                album_id: "al1".into(),
                confirm_delete: false,
                protect_only: false,
                reason: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(unconfirmed.code, FailureCode::InvalidInput);
        assert!(file1.exists() && file2.exists());

        // Confirmed delete removes both files and prunes the now-empty album directory.
        let outcome = drop_album_with_outcome_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropAlbumRequest {
                album_id: "al1".into(),
                confirm_delete: true,
                protect_only: false,
                reason: Some(DeletionReason::Cleanup),
            },
        )
        .await
        .unwrap();
        assert_eq!(outcome.result.deleted_tracks, 2);
        assert_eq!(outcome.result.protected_tracks, 0);
        assert_eq!(outcome.result.blocked_tracks, 0);
        assert_eq!(outcome.result.deleted_song_ids.len(), 2);
        assert!(!file1.exists());
        assert!(!file2.exists());
        // `forget_queued` runs in a detached task on the import queue before pruning empty dirs.
        for _ in 0..40 {
            if !album_dir.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(!album_dir.exists(), "empty album directory should be pruned");
    }

    #[tokio::test]
    async fn album_drop_deletes_sole_owner_tracks_and_protects_shared_tracks() {
        let lib = Library::new().await;
        add_album_track(&lib, "s2", "alice/A/y.flac", "Silent Night", "al1");
        // Bob stars s1 so only s2 is sole-owner deletable.
        lib.fake.stars("bob", "s1");

        let file1 = lib.root.join("music/alice/A/x.flac");
        let file2 = lib.root.join("music/alice/A/y.flac");
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let preview = album_guard_preview_in(&guard, &navi, &alice, "al1")
            .await
            .unwrap();
        assert_eq!(preview.total_tracks, 2);
        assert_eq!(preview.deletable_tracks, 1);
        assert_eq!(preview.protected_tracks, 1);
        assert_eq!(preview.hard_blocked_tracks, 0);
        assert_eq!(preview.other_listeners.len(), 1);

        let outcome = drop_album_with_outcome_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropAlbumRequest {
                album_id: "al1".into(),
                confirm_delete: true,
                protect_only: false,
                reason: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(outcome.result.deleted_tracks, 1);
        assert_eq!(outcome.result.protected_tracks, 1);
        assert_eq!(outcome.result.blocked_tracks, 0);
        assert_eq!(outcome.result.deleted_song_ids, vec!["s2".to_string()]);
        assert_eq!(outcome.result.protected_song_ids, vec!["s1".to_string()]);
        assert!(file1.exists(), "shared track must remain on disk");
        assert!(!file2.exists(), "sole-owner track must be deleted");
    }

    #[tokio::test]
    async fn album_drop_protect_only_never_deletes_even_sole_owner_files() {
        let lib = Library::new().await;
        add_album_track(&lib, "s2", "alice/A/y.flac", "Silent Night", "al1");

        let file1 = lib.root.join("music/alice/A/x.flac");
        let file2 = lib.root.join("music/alice/A/y.flac");
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let outcome = drop_album_with_outcome_in(
            &guard,
            &navi,
            &queue,
            &alice,
            &DropAlbumRequest {
                album_id: "al1".into(),
                confirm_delete: true,
                protect_only: true,
                reason: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(outcome.result.deleted_tracks, 0);
        assert_eq!(outcome.result.protected_tracks, 2);
        assert_eq!(outcome.result.protected_song_ids.len(), 2);
        assert!(file1.exists(), "protect_only must never delete file1");
        assert!(file2.exists(), "protect_only must never delete file2");
    }

    #[tokio::test]
    async fn drop_pending_discovery_records_recording_mbid_in_rejections() {
        let lib = Library::new().await;
        let music_root = lib.root.join("music");
        let guard = Guard::new(&lib.db, &*lib.fake, Some(&music_root));
        let navi = FakeCurationNavi::new(lib.fake.clone());
        let queue = test_queue();
        let alice = test_ctx("alice");

        let rel_path = "alice/Discovery/Balanced/01.flac";
        let staged = lib.root.join("music").join(rel_path);
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio").unwrap();

        let mbid = "45f17c9f-41d0-42b7-82d4-f2be545aadbb";
        let mut song = lib.record("s1");
        song.id = "song-disc-mbid".into();
        song.path = rel_path.into();
        song.title = "Foglight".into();
        song.artist = "Vela Norte".into();
        song.mbz_recording_id = Some(mbid.to_uppercase());
        lib.fake.file(song, "al-disc");
        lib.fake.sees("alice", "song-disc-mbid");

        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-mbid-1', 'song-disc-mbid', 'Foglight', 'Vela Norte', 'Harbor', ?, \
                     'alice-music', 'Balanced', 'Pending')",
        )
        .bind(staged.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        let req = DropTrackRequest {
            song_id: "song-disc-mbid".into(),
            discovery_track_id: Some("dt-mbid-1".into()),
            confirm_delete: true,
            reason: None,
        };
        let res = drop_track_in(&guard, &navi, &queue, &alice, &req)
            .await
            .unwrap();
        assert_eq!(res.action, CurationAction::DroppedDiscovery);

        let stored_mbid: Option<String> = sqlx::query_scalar(
            "SELECT recording_mbid FROM discovery_rejections WHERE user_id = 'alice' AND track = 'Foglight'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(stored_mbid.as_deref(), Some(mbid));
    }
}
