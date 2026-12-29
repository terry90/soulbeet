//! Ratings and stars of the caller's own songs and albums, each checked to exist for the
//! caller first, and the rating sync: what it does with each rated song, and its report.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};
use shared::navidrome::{DiscoveryTrack, SyncResult};
use soulbeet::listenbrainz::models::FeedbackScore;
use soulbeet::navidrome::models::SubsonicSong;
use soulbeet::navidrome::{NavidromeClient, StarTarget};
use soulbeet::NavidromeError;
use sqlx::SqlitePool;
use tracing::{debug, info, warn};

use crate::auth::{UserCtx, UserId};
use crate::core::curation::{record_discovery_rating, RatingWrite};
use crate::core::delete_guard::paths::NO_LIBRARY_ROOT;
use crate::core::delete_guard::staging::{remove_staged_with_mbid_in, StagedOutcome};
use crate::core::delete_guard::{paths, pending_track_of, song_not_found};
use crate::core::delete_guard::{ForgetVia, Guard, OneStarKept, Origin, Verdict};
use crate::core::discovery::{
    is_not_pending, promote, promote_file_gone, DiscoveryEffects, NotDone, Replace,
};
use crate::core::folders::folder_not_found;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::library::{album_not_found, navidrome_failure, navidrome_for};
use crate::core::listenbrainz_feedback;
use crate::core::{database_failure, logged};
use crate::import_queue::{ImportQueue, IMPORT_QUEUE};
use crate::models::deletion_block::{DeletionBlockRow, KeptTrack};
use crate::models::deletion_review::DeletionReviewRow;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::user_settings::UserSettings;
use crate::server_fns::discovery::LiveDiscovery;

/// A song or album, by its Navidrome id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    Song(String),
    Album(String),
}

impl Target {
    async fn annotation_lock(&self, user: &UserId) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        match self {
            Target::Song(id) => Some(crate::core::curation::lock_song_annotations(user, id).await),
            Target::Album(_) => None,
        }
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Target::Song(id) | Target::Album(id) => id,
        }
    }

    /// `id` is unknown, or in a library this account cannot see.
    fn not_found(&self) -> Failure {
        match self {
            Target::Song(_) => song_not_found(),
            Target::Album(id) => album_not_found(id),
        }
    }
}

/// A rated or starred song or album as Navidrome listed it for the caller before the change.
/// `title`, `artist` and `album` are its tags, Navidrome's text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Annotated {
    pub target: Target,
    pub title: String,
    pub artist: Option<String>,
    /// The song's album; None for an album.
    pub album: Option<String>,
    pub previous_rating: Option<u8>,
    pub previously_starred: bool,
    /// MusicBrainz recording ID when the target is a song and Navidrome reported one.
    pub recording_mbid: Option<String>,
}

/// Why a rating or star was not made.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NotSet {
    /// Refused or failed before the write request was sent: nothing changed.
    Refused(Failure),
    /// Refused before the write request was sent for what a rating sync could do with the song at
    /// that rating (rating_refusal); `discovery_track_id` is the pending discovery track the song
    /// is. Nothing changed.
    WouldDelete {
        discovery_track_id: Option<String>,
        failure: Failure,
    },
    /// The write request was sent and failed, so the change may have been made.
    WriteFailed(Failure),
}

impl NotSet {
    pub(crate) fn failure(&self) -> &Failure {
        match self {
            NotSet::Refused(f) | NotSet::WriteFailed(f) => f,
            NotSet::WouldDelete { failure, .. } => failure,
        }
    }

    pub(crate) fn after_write(&self) -> bool {
        matches!(self, NotSet::WriteFailed(_))
    }
}

/// A 1-star song rating from a connected app: once auto-delete is on, whenever the user turns it
/// on, a rating sync deletes the file of each song rated 1 star as Soulful's own deletion, past the
/// app's switch, its daily room and its name in the history, and without a preview.
fn one_star_refused() -> Failure {
    Failure::new(
        FailureCode::PermissionNotGranted,
        Stage::Input,
        RetryAdvice::NeedsUser,
        "A connected app may not rate a song 1 star: while auto-delete is on, now or once it is turned on, the rating sync deletes the files of songs rated 1 star without a preview. Rate it 1 star yourself in Navidrome, or delete it with preview_delete_tracks and delete_tracks.",
    )
    .with_user_action(UserAction::new(
        UserActionCode::RateInNavidrome,
        "Rate the song 1 star yourself in Navidrome",
        "Navidrome",
    ))
}

/// A rating from a connected app of a pending discovery track: a rating sync promotes it at the
/// promote threshold, through the guard, which can replace an earlier library copy of the song, or
/// removes it at 1 star, whatever threshold the user sets before the sync runs. Either is Soulful's
/// own deletion, past the app's switch, its daily room and its name in the history.
/// promote_discovery_track replaces as the app.
fn pending_rating_refused() -> Failure {
    Failure::new(
        FailureCode::PermissionNotGranted,
        Stage::Input,
        RetryAdvice::NeedsUser,
        "A connected app may not rate a pending discovery track: the rating sync moves it into your library at the promote threshold, replacing and deleting any earlier copy of the song there, or deletes it at 1 star. Promote it with promote_discovery_track, which replaces an earlier copy only while this app may delete music, within its daily limit, remove it with remove_discovery_track, or rate the song yourself in Navidrome.",
    )
    .with_user_action(UserAction::new(
        UserActionCode::RateInNavidrome,
        "Rate the song yourself in Navidrome",
        "Navidrome",
    ))
}

/// Sets `user`'s rating of `target` to `rating` (0 clears it) for a connected app, after
/// reading the target as Navidrome lists it for `navi`'s account (a song or album it lists for
/// no one, or in a library this account cannot see, is not found). A song rating rating_refusal
/// refuses is WouldDelete or Refused, before anything is written.
pub(crate) async fn rate(
    guard: &Guard<'_>,
    navi: &NavidromeClient,
    user: &UserId,
    target: &Target,
    rating: u8,
) -> Result<Annotated, NotSet> {
    let initial_pending = match target {
        Target::Song(song_id) if rating == 0 => {
            pending_track_for_song(guard, user, song_id).await?
        }
        _ => None,
    };
    // Lock hierarchy: discovery-rating:{track_id} before song-annotations:{user}:{song_id}.
    let _rating_guard = match &initial_pending {
        Some(track) => Some(lock_rating(&track.id).await),
        None => None,
    };
    let _annotation_guard = target.annotation_lock(user).await;
    let pending_track = match (target, initial_pending) {
        (Target::Song(song_id), Some(initial)) if rating == 0 => {
            match pending_track_for_song(guard, user, song_id).await? {
                Some(current)
                    if current.id == initial.id
                        && current.song_id == initial.song_id
                        && current.path == initial.path =>
                {
                    Some(current)
                }
                Some(_) => {
                    return Err(NotSet::Refused(crate::core::discovery::track_not_pending()))
                }
                None => None,
            }
        }
        _ => None,
    };

    let (annotated, song) = read(navi, target).await.map_err(NotSet::Refused)?;
    if let Some(ref song) = song {
        if rating > 0 {
            rating_refusal(guard, user, song, rating).await?;
        }
    }
    if let Some(ref track) = pending_track {
        let song_id = target.id();
        record_discovery_rating(
            guard.db,
            user.as_str(),
            &track.id,
            song_id,
            None,
            RatingWrite::Attempt,
        )
        .await
        .map_err(NotSet::Refused)?;
        let write = match navi.set_rating(song_id, 0).await {
            Ok(()) => RatingWrite::Confirmed,
            Err(err) => {
                let failure = write_failure(target, &err);
                match navi.get_song(song_id).await {
                    Ok(Some(observed)) if observed.user_rating.unwrap_or(0) == 0 => {
                        if annotated.previous_rating.is_none() {
                            RatingWrite::Reconciled
                        } else {
                            RatingWrite::Confirmed
                        }
                    }
                    _ => return Err(NotSet::WriteFailed(failure)),
                }
            }
        };
        record_discovery_rating(
            guard.db,
            user.as_str(),
            &track.id,
            song_id,
            None,
            write,
        )
        .await
        .map_err(NotSet::WriteFailed)?;
    } else {
        navi.set_rating(target.id(), rating)
            .await
            .map_err(|e| NotSet::WriteFailed(write_failure(target, &e)))?;
    }
    if let Some(ref song) = song {
        listenbrainz_feedback::spawn_publish_transition(
            guard.db.clone(),
            user.as_str(),
            song.music_brainz_id.as_deref(),
            song.starred.is_some(),
            song.user_rating,
            song.starred.is_some(),
            (rating > 0).then_some(rating),
        );
    }
    let patch = matches!(target, Target::Song(_)).then(|| shared::events::CurationPatch {
        song_id: target.id().to_string(),
        starred: None,
        rating: Some(rating),
        dropped: None,
        kept: None,
    });
    crate::events::notify_user(
        user,
        &[
            shared::events::StateDomain::Curation,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
        ],
        patch,
        Some(target.id().to_string()),
    );
    Ok(annotated)
}

/// Stars or unstars `target` after reading it as `rate` does.
pub(crate) async fn star(
    navi: &NavidromeClient,
    user: &UserId,
    target: &Target,
    starred: bool,
) -> Result<Annotated, NotSet> {
    let _guard = target.annotation_lock(user).await;
    let (annotated, _) = read(navi, target).await.map_err(NotSet::Refused)?;
    let star_target = match target {
        Target::Song(id) => StarTarget::Song(id),
        Target::Album(id) => StarTarget::Album(id),
    };
    navi.set_star(star_target, starred)
        .await
        .map_err(|e| NotSet::WriteFailed(write_failure(target, &e)))?;
    Ok(annotated)
}

/// `target` as Navidrome lists it for `navi`'s account, and the song when it is one.
async fn read(
    navi: &NavidromeClient,
    target: &Target,
) -> Result<(Annotated, Option<SubsonicSong>), Failure> {
    let failed = |e: NavidromeError| navidrome_failure(Stage::LibraryCheck, &e);
    match target {
        Target::Song(id) => {
            let song = (navi.get_song(id).await.map_err(failed)?).ok_or_else(song_not_found)?;
            let annotated = Annotated {
                target: target.clone(),
                title: song.title.clone(),
                artist: song.artist.clone(),
                album: song.album.clone(),
                previous_rating: rated(song.user_rating),
                previously_starred: song.starred.is_some(),
                recording_mbid: song.music_brainz_id.clone(),
            };
            Ok((annotated, Some(song)))
        }
        Target::Album(id) => {
            let album =
                (navi.get_album(id).await.map_err(failed)?).ok_or_else(|| album_not_found(id))?;
            let annotated = Annotated {
                target: target.clone(),
                title: album.name.or(album.title).unwrap_or_default(),
                artist: album.artist,
                album: None,
                previous_rating: rated(album.user_rating),
                previously_starred: album.starred.is_some(),
                recording_mbid: None,
            };
            Ok((annotated, None))
        }
    }
}

/// A rating as Navidrome sends it, None when unrated: getAlbum sends 0 then.
fn rated(rating: Option<u8>) -> Option<u8> {
    rating.filter(|r| *r > 0)
}

/// Resolves whether `song_id` belongs to a pending discovery track of `user`.
async fn pending_track_for_song(
    guard: &Guard<'_>,
    user: &UserId,
    song_id: &str,
) -> Result<Option<DiscoveryTrack>, NotSet> {
    let unreadable = |e: String| NotSet::Refused(database_failure(Stage::Input, e));
    let pending = DiscoveryTrackRow::pending_for_user_in(guard.db, user.as_str())
        .await
        .map_err(unreadable)?;
    if let Some(track) = pending
        .iter()
        .find(|t| t.song_id.as_deref() == Some(song_id))
    {
        return Ok(Some(track.clone()));
    }
    if pending.is_empty() {
        return Ok(None);
    }
    let unplaced = |f| NotSet::Refused(unplaced(f));
    let native = (guard.read_song(user, song_id).await)
        .map_err(unplaced)?
        .ok_or_else(|| NotSet::Refused(song_not_found()))?;
    Ok(
        pending_track_of(guard.db, guard.music_path, user, &native, &pending)
            .await
            .map_err(unplaced)?
            .cloned(),
    )
}

/// Why a connected app may not rate `song` `rating` (1 to 5), as WouldDelete: what a rating sync
/// could do with it later, since the settings can change before the sync runs. A pending discovery
/// track of any folder of the user is promoted at the promote threshold or removed at 1 star (the
/// sync reads only the discovery folder's tracks, but the folder can change), and a library song
/// rated 1 star is deleted while auto-delete is on. The track is told as the guard tells it
/// (pending_track_of), the discovery folder's tracks first so the one named is the one the next
/// sync acts on. Refused too, as Refused: when the settings or tracks cannot be read, and while
/// the user has pending tracks, when the song's file cannot be told apart from theirs (unplaced).
async fn rating_refusal(
    guard: &Guard<'_>,
    user: &UserId,
    song: &SubsonicSong,
    rating: u8,
) -> Result<(), NotSet> {
    let track = pending_track_for_song(guard, user, &song.id).await?;
    match (track, rating) {
        (Some(track), _) => Err(NotSet::WouldDelete {
            discovery_track_id: Some(track.id),
            failure: pending_rating_refused(),
        }),
        (None, 1) => Err(NotSet::WouldDelete {
            discovery_track_id: None,
            failure: one_star_refused(),
        }),
        (None, _) => Ok(()),
    }
}

/// `f`, the guard's failure to read or place the rated song's file while the user has pending
/// discovery tracks, as a rating's failure: at the stage of set_rating's library reads. A file
/// Soulful cannot place (delete_path_unresolved) keeps the guard's reason and says what the user
/// can do: when Soulful sees no folder at the song's library root, make the music folder match
/// Navidrome's library path; for any other reason (the file missing, moved behind a link, of
/// another size), rate the song in Navidrome.
fn unplaced(f: Failure) -> Failure {
    let f = Failure {
        stage: Stage::LibraryCheck,
        ..f
    };
    if f.code != FailureCode::DeletePathUnresolved {
        return f;
    }
    let (fix, action) = match f.message.as_str() {
        NO_LIBRARY_ROOT => (
            "Make Navidrome's music folder readable by Soulbeet at Navidrome's library path or set NAVIDROME_MUSIC_PATH to where Soulbeet sees Navidrome's default library, or rate the song yourself in Navidrome.",
            UserAction::new(
                UserActionCode::ConfigureNavidrome,
                "Make Navidrome's music folder readable by Soulbeet at Navidrome's library path, or set NAVIDROME_MUSIC_PATH to where Soulbeet sees Navidrome's default library",
                "Soulbeet's environment",
            ),
        ),
        _ => (
            "Rate the song yourself in Navidrome.",
            UserAction::new(
                UserActionCode::RateInNavidrome,
                "Rate the song yourself in Navidrome",
                "Navidrome",
            ),
        ),
    };
    let message = format!(
        "Soulbeet cannot tell this song from your pending discovery tracks, so it does not rate it: it cannot place the song's file. {}. {fix}",
        f.message
    );
    Failure {
        retry: RetryAdvice::NeedsUser,
        ..f
    }
    .with_message(message)
    .with_user_action(action)
}

/// A failed write of `target`: Navidrome's "data not found" (Subsonic 70) is the target gone.
fn write_failure(target: &Target, e: &NavidromeError) -> Failure {
    if e.is_not_found() {
        target.not_found()
    } else {
        navidrome_failure(Stage::LibraryCheck, e)
    }
}

/// What pending_songs told of the songs the sync acts on.
pub(crate) struct PendingSongs<'p> {
    /// The pending track each song is, keyed by song id.
    pub found: HashMap<String, &'p DiscoveryTrack>,
    /// Pending tracks that may match a song whose library or file could not be verified.
    /// Keep these tracks until a later sync can identify them.
    pub untold: HashSet<String>,
}

/// Native catalog IDs are usable only after checking every pending file against the
/// complete snapshot. A stale but still live ID can belong to a different library.
/// Subsonic-only results lack library identity and require individual file lookups.
pub(crate) async fn pending_songs<'p>(
    guard: &Guard<'_>,
    actor: &UserId,
    songs: &[SubsonicSong],
    pending: &'p mut [DiscoveryTrack],
    promote_threshold: u8,
) -> Result<PendingSongs<'p>, Failure> {
    if songs.is_empty() || songs.iter().any(|song| song.native_library.is_some()) {
        let matches = crate::core::contextual::reconcile_native_discovery_song_ids_in(
            guard.db,
            songs,
            guard.music_path,
            pending,
        )
        .await?;
        if matches.ambiguous {
            return Err(crate::core::delete_guard::path_unresolved(
                "A discovery file matches more than one song or track",
            ));
        }
        let found = pending
            .iter()
            .filter_map(|t| t.song_id.as_ref().map(|sid| (sid.clone(), t)))
            .collect();
        return Ok(PendingSongs {
            found,
            untold: matches.untold,
        });
    }

    let pending = &*pending;
    let mut staged_sizes = HashMap::new();
    for track in pending {
        if let Ok(meta) = tokio::fs::metadata(&track.path).await {
            staged_sizes.insert(track.id.as_str(), meta.len());
        }
    }
    let mut told = PendingSongs {
        found: HashMap::new(),
        untold: HashSet::new(),
    };
    for song in songs {
        let acted_on = song
            .user_rating
            .is_some_and(|r| r >= promote_threshold || r == 1);
        if !acted_on {
            continue;
        }
        if let Some(track) = pending
            .iter()
            .find(|t| t.song_id.as_ref() == Some(&song.id))
        {
            told.found.insert(song.id.clone(), track);
            continue;
        }
        if song
            .size
            .is_some_and(|size| !staged_sizes.values().any(|s| *s == size))
        {
            continue;
        }
        let read = match guard.read_song(actor, &song.id).await {
            Ok(Some(native)) => {
                pending_track_of(guard.db, guard.music_path, actor, &native, pending).await
            }
            Ok(None) => continue,
            Err(f) => Err(f),
        };
        match read {
            Ok(Some(track)) => {
                told.found.insert(song.id.clone(), track);
            }
            Ok(None) => {}
            Err(f) => {
                info!(
                    "Could not tell whether {} is a pending discovery track: {}",
                    song.title,
                    logged(&f)
                );
                // The owner may have rated one of these to keep it: expiry must not take it.
                if song.user_rating.is_some_and(|r| r >= promote_threshold) {
                    let may_be = (pending.iter()).filter(|t| match song.size {
                        Some(size) => staged_sizes.get(t.id.as_str()) == Some(&size),
                        None => true,
                    });
                    told.untold.extend(may_be.map(|t| t.id.clone()));
                }
            }
        }
    }
    Ok(told)
}

/// What the rating sync does with a pending discovery track the user rated.
pub(crate) enum PendingAction<'a> {
    Promote(&'a DiscoveryTrack),
    Remove(&'a DiscoveryTrack),
}

/// Promote the pending track of `song` (pending_songs) at `promote_threshold` or above, else
/// remove it at rating 1. Skips tracks whose current Navidrome rating matches
/// `discovery_tracks.rating`, meaning Soulbeet itself wrote it as a pure quality rating.
pub(crate) fn pending_action<'a>(
    song: &SubsonicSong,
    pending: &HashMap<String, &'a DiscoveryTrack>,
    promote_threshold: u8,
) -> Option<PendingAction<'a>> {
    let rating = song.user_rating?;
    let track = *pending.get(&song.id)?;
    if track.rating == Some(rating) {
        return None;
    }
    if rating >= promote_threshold {
        Some(PendingAction::Promote(track))
    } else if rating == 1 {
        Some(PendingAction::Remove(track))
    } else {
        None
    }
}

/// pending_action by the settings `actor` has now, as a sync can run for minutes. None too once
/// ratings from other apps are not used any more.
async fn pending_action_now<'a>(
    db: &SqlitePool,
    actor: &UserId,
    song: &SubsonicSong,
    pending: &HashMap<String, &'a DiscoveryTrack>,
) -> Result<Option<PendingAction<'a>>, Failure> {
    let now = UserSettings::get_in(db, actor.as_str())
        .await
        .map_err(|e| database_failure(Stage::Delete, e))?;
    Ok(now
        .external_rating_sync_enabled
        .then(|| pending_action(song, pending, now.discovery_promote_threshold))
        .flatten())
}

/// Serialize a pending track's rating writes with sync and expiry. The keyed
/// mutex registry prunes idle entries, and unrelated tracks stay independent.
pub(crate) async fn lock_rating(track_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
    crate::core::playlists::lock(&format!("discovery-rating:{track_id}")).await
}

/// Called under lock_rating before acting on a snapshot. A changed marker,
/// moved song or unconfirmed write defers action until a later sync. This
/// reads the native record directly, never the listing used to plan the sync.
pub(crate) async fn confirmed_rating(
    guard: &Guard<'_>,
    actor: &UserId,
    track: &DiscoveryTrack,
    song_id: &str,
) -> Result<Option<u8>, Failure> {
    let identity = sqlx::query_as::<_, (Option<i64>, bool, Option<String>, String, Option<i64>)>(
        "SELECT t.rating, t.rating_unconfirmed, t.song_id, t.path, o.alternate_rating \
         FROM discovery_tracks t LEFT JOIN discovery_rating_origins o \
         ON o.folder_id = t.folder_id AND o.song_id = t.song_id \
         WHERE t.id = ? AND t.folder_id = ? AND t.status = 'Pending' \
         AND t.folder_id IN (SELECT id FROM folders WHERE user_id = ?)",
    )
    .bind(&track.id)
    .bind(&track.folder_id)
    .bind(actor.as_str())
    .fetch_optional(guard.db)
    .await
    .map_err(|e| database_failure(Stage::LibraryCheck, e))?;
    let (marker, unconfirmed, stored_id, path, alternate) =
        identity.ok_or_else(crate::core::discovery::track_not_pending)?;
    if marker != track.rating.map(i64::from)
        || path != track.path
        || stored_id != track.song_id
        || stored_id.as_deref().is_some_and(|id| id != song_id)
    {
        return Ok(None);
    }
    let Some(native) = guard.read_song(actor, song_id).await? else {
        return Ok(None);
    };
    if native.id != song_id || native.missing || native.rating > 5 {
        return Ok(None);
    }
    if pending_track_of(
        guard.db,
        guard.music_path,
        actor,
        &native,
        std::slice::from_ref(track),
    )
    .await?
    .is_none()
    {
        return Ok(None);
    }
    let live = (native.rating != 0).then_some(native.rating);
    // Reading the same acknowledged value again is not evidence that a
    // second outstanding request for that value has also landed.
    let unchanged = if unconfirmed {
        alternate == Some(i64::from(native.rating))
    } else {
        live == track.rating
    };
    let matches_attempt = !unchanged
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM pending_discovery_ratings \
             WHERE folder_id = ? AND song_id = ? AND rating = ?)",
        )
        .bind(&track.folder_id)
        .bind(song_id)
        .bind(i64::from(native.rating))
        .fetch_one(guard.db)
        .await
        .map_err(|e| database_failure(Stage::LibraryCheck, e))?;
    if unconfirmed || matches_attempt {
        // A timeout can leave the last acknowledged value visible. Never
        // adopt an unrelated high rating as a local marker: that would let
        // expiry delete an external favorite.
        let (protected, write) = if matches_attempt {
            (live, RatingWrite::Confirmed)
        } else if unchanged || native.rating == 1 {
            (live, RatingWrite::Reconciled)
        } else {
            (track.rating, RatingWrite::Reconciled)
        };
        record_discovery_rating(
            guard.db,
            actor.as_str(),
            &track.id,
            song_id,
            protected,
            write,
        )
        .await?;
        return Ok(None);
    }
    Ok(Some(native.rating))
}

/// What the rating sync did, or tried to do, with a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncAction {
    /// Deleted the library file of a 1-star song (auto-delete).
    Delete,
    /// Moved a pending discovery track into the library.
    Promote,
    /// Deleted a pending discovery track's staged file.
    RemoveFromDiscovery,
}

/// A track the rating sync acted on: its song as search3 listed it, the pending discovery track
/// when it is one, and the failure that stopped the action, None when it was done.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SyncedTrack {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub discovery_track_id: Option<String>,
    pub action: SyncAction,
    pub failure: Option<Failure>,
}

impl SyncedTrack {
    fn of(song: &SubsonicSong, action: SyncAction, track: Option<&DiscoveryTrack>) -> Self {
        SyncedTrack {
            song_id: song.id.clone(),
            title: song.title.clone(),
            artist: song.artist.clone().unwrap_or_default(),
            discovery_track_id: track.map(|t| t.id.clone()),
            action,
            failure: None,
        }
    }

    fn with_failure(self, failure: Option<Failure>) -> Self {
        SyncedTrack { failure, ..self }
    }

    /// Another promote or removal took the track first: the sync skips it.
    fn not_pending(&self) -> bool {
        self.failure.as_ref().is_some_and(is_not_pending)
    }
}

/// Whether this sync may run auto-delete, and as whom (D15, step 11 D16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AutoDeletePermit {
    /// The web UI or the automation: Soulful deletes on its own (Origin::Auto).
    Allowed,
    /// A connected app whose switch is on: its deletions are Origin::Mcp { grant_id }, each
    /// checked against the switch and the day's room, and named in the audit.
    ForApp {
        grant_id: String,
    },
    NotForThisApp,
}

/// What auto-delete did in a sync: off in the settings, on, or on but not allowed for the app
/// that asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoDeleteRan {
    Off,
    On,
    NotAllowed,
}

/// What auto_delete_songs did, and why it ended before the last song, if it did.
struct AutoDeleteRun {
    entries: Vec<SyncedTrack>,
    stopped: Option<Stopped>,
}

#[derive(Debug, Clone, PartialEq)]
enum Stopped {
    SwitchedOff,
    /// Nobody could say whether it was still on.
    Unread(Failure),
}

/// One rating sync: the songs it read, whether auto-delete ran, and every track it acted on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SyncReport {
    pub scanned: u32,
    pub has_discovery_seed: bool,
    pub auto_delete: AutoDeleteRan,
    pub tracks: Vec<SyncedTrack>,
    /// Pending discovery tracks skipped because another promote or removal took them first.
    pub not_pending: u32,
    /// The entries of auto_delete_songs that carry a failure (D12).
    pub kept: u32,
    /// Why Settings does not list the kept tracks: replace_in failed, or auto-delete stopped as
    /// its setting could not be read, so it still lists the previous sync's. None when they were
    /// stored, auto-delete did not run, or it was turned off meanwhile.
    pub kept_not_stored: Option<Failure>,
    /// The ids of the discovery folder's pending tracks this sync read and found not rated at
    /// the promote threshold or above, and not `untold` by pending_songs: the only ones expiry may
    /// delete after it. A track it found so rated is not one, whatever its promote did, unless the
    /// promote found its file gone.
    pub expirable: HashSet<String>,
}

impl SyncReport {
    /// The counts the web UI and the automation log show: the actions done, and the kept tracks.
    pub(crate) fn counts(&self) -> SyncResult {
        let done = |action: SyncAction| {
            (self.tracks.iter())
                .filter(|t| t.action == action && t.failure.is_none())
                .count() as u32
        };
        SyncResult {
            deleted_tracks: done(SyncAction::Delete),
            promoted_tracks: done(SyncAction::Promote),
            removed_tracks: done(SyncAction::RemoveFromDiscovery),
            total_songs_scanned: self.scanned,
            kept_tracks: self.kept,
        }
    }
}

/// One rating sync per user at a time (D11).
#[derive(Default)]
pub(crate) struct SyncRuns(Mutex<HashSet<String>>);

/// A user's running sync; dropping it lets the next one start.
pub(crate) struct SyncClaim<'a> {
    runs: &'a SyncRuns,
    user: String,
}

impl SyncRuns {
    /// Claims `user`'s sync, None while another one runs.
    pub(crate) fn claim(&self, user: &UserId) -> Option<SyncClaim<'_>> {
        let user = user.to_string();
        let claimed = (self.0.lock().unwrap_or_else(PoisonError::into_inner)).insert(user.clone());
        // Built only once claimed: a claim dropped here would remove the running sync's user.
        claimed.then(|| SyncClaim { runs: self, user })
    }
}

impl Drop for SyncClaim<'_> {
    fn drop(&mut self) {
        let mut running = self.runs.0.lock().unwrap_or_else(PoisonError::into_inner);
        running.remove(&self.user);
    }
}

/// The server's running syncs.
pub(crate) static SYNC_RUNS: LazyLock<SyncRuns> = LazyLock::new(SyncRuns::default);

pub(crate) fn sync_running() -> Failure {
    Failure::new(
        FailureCode::AlreadyRunning,
        Stage::Input,
        RetryAdvice::SameSourceLater,
        "A rating sync is already running for this account",
    )
}

/// What a rating sync reads and acts through.
pub(crate) struct SyncDeps<'a> {
    pub db: &'a SqlitePool,
    pub navidrome: &'a dyn NavidromeOf,
    pub guard: &'a Guard<'a>,
    pub queue: &'a ImportQueue,
    pub discovery: &'a Arc<dyn DiscoveryEffects>,
    pub runs: &'a SyncRuns,
}

/// `ctx`'s rating sync, once `deps.runs` gave it the user's claim: lists the songs with the
/// caller's ratings, tells which of them are pending tracks of the discovery folder
/// (pending_songs), removes those rated 1 (remove_disliked_pending_in), promotes those rated at
/// the threshold or above, then runs auto-delete on the other songs rated 1 when the settings have
/// it on and `permit` allows it, storing the tracks it kept. Promotes replace and auto-delete
/// deletes as `permit` says: Origin::Auto for Allowed, the app's Origin::Mcp for ForApp (each
/// file checked against its switch and the day's room); an app that may not delete promotes with
/// `Replace::Never`, so no library copy is replaced either. Every failure comes before any
/// action; a failure of an action is its track's entry, and a failure to store the kept tracks
/// is `kept_not_stored`. Entries in that order. A pending track another promote or removal took
/// first is no entry: it is counted in `not_pending`. The report names the tracks expiry may
/// delete after it (`expirable`).
pub(crate) async fn sync_in(
    deps: &SyncDeps<'_>,
    ctx: &UserCtx,
    permit: AutoDeletePermit,
) -> Result<SyncReport, Failure> {
    let user = ctx.id();
    let _claim = deps.runs.claim(&user).ok_or_else(sync_running)?;
    let client = navidrome_for(deps.navidrome, ctx, Stage::LibraryCheck).await?;
    let songs = (crate::core::catalog::fetch_all_songs_native(&client).await)
        .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))?;
    crate::core::catalog::invalidate_user_catalog_cache(&ctx.user_id);
    let unreadable = |e: String| database_failure(Stage::Input, e);
    let settings = (UserSettings::get_in(deps.db, &ctx.user_id).await).map_err(unreadable)?;
    let threshold = settings.discovery_promote_threshold;
    let external_rating_sync = settings.external_rating_sync_enabled;
    let discovery_folder = Folder::get_for_user_in(deps.db, &ctx.user_id)
        .await
        .map_err(unreadable)?;
    let mut tracks_of_folder = match &discovery_folder {
        Some(folder) => (DiscoveryTrackRow::get_pending_by_folder_in(deps.db, &folder.id).await)
            .map_err(unreadable)?,
        None => vec![],
    };
    let has_discovery_seed = settings.discovery_enabled
        && discovery_folder.is_some()
        && crate::core::recommend::local_discovery_seed_in(deps.db, &ctx.user_id, &songs, false)
            .await
            .unwrap_or_else(|e| {
                warn!("Could not check listening history for Discovery: {e}");
                false
            });

    let origin = match &permit {
        AutoDeletePermit::Allowed => Some(Origin::Auto),
        AutoDeletePermit::ForApp { grant_id } => Some(Origin::Mcp {
            grant_id: grant_id.clone(),
        }),
        AutoDeletePermit::NotForThisApp => None,
    };

    let mut expirable: HashSet<String> = tracks_of_folder.iter().map(|t| t.id.clone()).collect();
    let PendingSongs {
        found: pending,
        untold,
    } = pending_songs(deps.guard, &user, &songs, &mut tracks_of_folder, threshold).await?;
    expirable.retain(|id| !untold.contains(id));
    let (mut tracks, mut not_pending) = if external_rating_sync {
        // A crash can leave an unconfirmed marker equal to the remote rating.
        // A late neutral score or clear also bypasses pending_action. Settle
        // these now so a later external change is recognized. NULL matches
        // any listing for an unconfirmed marker, 0 matches a cleared rating.
        let interrupted: HashSet<(String, Option<i64>)> = sqlx::query_as(
            "SELECT t.id, CASE WHEN t.rating_unconfirmed THEN NULL ELSE p.rating END \
             FROM discovery_tracks t LEFT JOIN pending_discovery_ratings p \
             ON p.folder_id = t.folder_id AND p.song_id = t.song_id \
             AND p.rating != COALESCE(t.rating, 0) \
             WHERE t.status = 'Pending' AND (t.rating_unconfirmed OR p.rating IS NOT NULL) \
             AND t.folder_id IN (SELECT id FROM folders WHERE user_id = ?)",
        )
        .bind(&ctx.user_id)
        .fetch_all(deps.db)
        .await
        .map_err(|e| database_failure(Stage::LibraryCheck, e))?
        .into_iter()
        .collect();
        if !interrupted.is_empty() {
            for song in &songs {
                let Some(track) = pending.get(&song.id) else {
                    continue;
                };
                let listed = i64::from(song.user_rating.unwrap_or(0));
                if !interrupted.contains(&(track.id.clone(), None))
                    && !interrupted.contains(&(track.id.clone(), Some(listed)))
                {
                    continue;
                }
                expirable.remove(&track.id);
                // Promotion and removal already call confirmed_rating under
                // lock and defer the action. Never confirm twice in one pass.
                if pending_action(song, &pending, threshold).is_none() {
                    let _rating = lock_rating(&track.id).await;
                    let _ = confirmed_rating(deps.guard, &user, track, &song.id).await?;
                }
            }
        }

        let mut tracks = remove_disliked_pending_in(
            deps.guard,
            &user,
            deps.queue,
            &songs,
            &pending,
            threshold,
            &mut expirable,
        )
        .await;
        let replace = origin.clone().map_or(Replace::Never, Replace::Guarded);
        for song in &songs {
            if let Some(PendingAction::Promote(track)) = pending_action(song, &pending, threshold) {
                let _rating = lock_rating(&track.id).await;
                let result = if matches!(tokio::fs::try_exists(&track.path).await, Ok(false)) {
                    Err(promote_file_gone())
                } else {
                    let wanted = match confirmed_rating(deps.guard, &user, track, &song.id).await {
                        Ok(Some(live)) if Some(live) == song.user_rating => {
                            pending_action_now(deps.db, &user, song, &pending).await
                        }
                        Ok(_) => Ok(None),
                        Err(f) => Err(f),
                    };
                    match wanted {
                        Ok(Some(PendingAction::Promote(_))) => promote(
                            deps.db,
                            deps.discovery,
                            deps.queue,
                            &user,
                            &track.id,
                            replace.clone(),
                        )
                        .await
                        .map_err(NotDone::into_failure),
                        Ok(_) => {
                            expirable.remove(&track.id);
                            continue;
                        }
                        Err(f) => Err(f),
                    }
                };
                match &result {
                    Err(e) if is_not_pending(e) => {
                        info!("Skipped promoting track {}: {}", track.title, e.message)
                    }
                    Err(e) => warn!("Failed to promote track {}: {}", track.title, e.message),
                    Ok(_) => {
                        if listenbrainz_feedback::effective_feedback_state(
                            song.starred.is_some(),
                            song.user_rating,
                        ) == Some(FeedbackScore::Love)
                        {
                            listenbrainz_feedback::spawn_publish_if_enabled(
                                deps.db.clone(),
                                &ctx.user_id,
                                song.music_brainz_id.as_deref(),
                                FeedbackScore::Love,
                            );
                        }
                    }
                }
                // The owner rated it to keep, so a promote that failed leaves it for the next sync.
                // A file already gone holds nothing to keep, and expiry ends its track.
                if result.as_ref().err() != Some(&promote_file_gone()) {
                    expirable.remove(&track.id);
                }
                let entry = SyncedTrack::of(song, SyncAction::Promote, Some(track));
                tracks.push(entry.with_failure(result.err()));
            }
        }
        let listed = tracks.len();
        tracks.retain(|t| !t.not_pending());
        let not_pending = (listed - tracks.len()) as u32;
        (tracks, not_pending)
    } else {
        info!("External rating sync for discovery is disabled for this user");
        (Vec::new(), 0)
    };

    let (mut kept, mut kept_not_stored) = (0, None);
    // Only whether a run may start. Each deletion reads the setting again.
    let auto_delete = match (settings.auto_delete_enabled, &origin) {
        (false, _) => {
            info!("Auto-delete is disabled for this user");
            AutoDeleteRan::Off
        }
        (true, None) => {
            info!("Auto-delete is skipped: this app may not delete");
            AutoDeleteRan::NotAllowed
        }
        (true, Some(origin)) => {
            let AutoDeleteRun {
                entries: mut run,
                stopped,
            } = auto_delete_songs(deps.guard, &user, &songs, &pending, deps.queue, origin).await;
            let listed = run.len();
            run.retain(|t| !t.not_pending());
            not_pending += (listed - run.len()) as u32;
            let mut for_kept: Vec<SyncedTrack> = tracks
                .iter()
                .filter(|t| t.action == SyncAction::RemoveFromDiscovery && t.failure.is_some())
                .cloned()
                .collect();
            for_kept.extend(run.iter().cloned());
            let kept_tracks = kept_of(&for_kept);
            // A run that stopped does not know every track that is kept: the list stays.
            match stopped {
                Some(Stopped::SwitchedOff) => {}
                Some(Stopped::Unread(f)) => kept_not_stored = Some(f),
                None => {
                    let stored =
                        DeletionBlockRow::replace_in(deps.db, &ctx.user_id, &kept_tracks).await;
                    if let Err(e) = stored {
                        let name = &ctx.username;
                        warn!("Could not store the tracks auto-delete kept for {name}: {e}");
                        kept_not_stored = Some(database_failure(Stage::Delete, e));
                    }
                }
            }
            kept = kept_tracks.len() as u32;
            tracks.extend(run);
            AutoDeleteRan::On
        }
    };
    if untold.is_empty() {
        if let Some(ref folder) = discovery_folder {
            if let Err(e) =
                DiscoveryTrackRow::sweep_orphan_discovery_rating_origins_in(deps.db, &folder.id)
                    .await
            {
                warn!(
                    "Could not sweep orphaned discovery rating origins for folder {}: {e}",
                    folder.id
                );
            }
        }
    }
    let report = SyncReport {
        scanned: songs.len() as u32,
        has_discovery_seed,
        auto_delete,
        tracks,
        not_pending,
        kept,
        kept_not_stored,
        expirable,
    };
    let c = report.counts();
    if c.deleted_tracks > 0 || c.removed_tracks > 0 {
        match crate::core::scan::start_scan_for(
            deps.db,
            deps.navidrome,
            &crate::core::scan::SCAN_ROLES,
            &user,
            &client,
        )
        .await
        {
            Ok(crate::core::scan::ScanStart::Started) => {
                info!(
                    "Triggered Navidrome scan after rating sync removed {} track(s)",
                    c.deleted_tracks + c.removed_tracks
                );
            }
            Ok(crate::core::scan::ScanStart::NoAccount) => {
                debug!(
                    "No linked Navidrome admin account available to scan after rating sync deletions"
                );
            }
            Err(e) => {
                warn!("Could not trigger Navidrome scan after rating sync deletions: {e}");
            }
        }
    }
    let mut dropped_song_ids: Vec<String> = Vec::new();
    let mut seen_dropped: HashSet<&str> = HashSet::new();
    for track in &report.tracks {
        if track.failure.is_none()
            && matches!(
                track.action,
                SyncAction::Delete | SyncAction::RemoveFromDiscovery
            )
        {
            let sid = track.song_id.trim();
            if !sid.is_empty() && seen_dropped.insert(sid) {
                dropped_song_ids.push(sid.to_string());
            }
        }
    }
    for sid in &dropped_song_ids {
        crate::events::notify_user(
            &user,
            &[shared::events::StateDomain::Curation],
            Some(shared::events::CurationPatch {
                song_id: sid.clone(),
                starred: None,
                rating: None,
                dropped: Some(true),
                kept: None,
            }),
            Some(sid.clone()),
        );
    }
    if c.deleted_tracks > 0 || c.removed_tracks > 0 || c.promoted_tracks > 0 || c.kept_tracks > 0 {
        let mut domains = vec![
            shared::events::StateDomain::Library,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
        ];
        if dropped_song_ids.is_empty() {
            domains.push(shared::events::StateDomain::Curation);
        }
        crate::events::notify_user(&user, &domains, None, None);
    }
    info!(
        "Ratings sync complete: {} songs scanned, {} deleted, {} promoted, {} removed, {} kept",
        c.total_songs_scanned, c.deleted_tracks, c.promoted_tracks, c.removed_tracks, c.kept_tracks
    );
    Ok(report)
}

/// The entries of an auto-delete run that carry a failure, each logged, and a count per code.
fn kept_of(run: &[SyncedTrack]) -> Vec<KeptTrack> {
    let kept: Vec<KeptTrack> = (run.iter())
        .filter_map(|t| {
            Some(KeptTrack {
                song_id: t.song_id.clone(),
                title: t.title.clone(),
                artist: t.artist.clone(),
                failure: t.failure.clone()?,
            })
        })
        .collect();
    let mut by_code = BTreeMap::<&str, u32>::new();
    for k in &kept {
        let code = k.failure.code.as_str();
        *by_code.entry(code).or_default() += 1;
        let (artist, title, text) = (&k.artist, &k.title, logged(&k.failure));
        if k.failure.cause.is_some() {
            warn!("Auto-delete kept {artist} - {title}: {code}: {text}");
        } else {
            info!("Auto-delete kept {artist} - {title}: {code}: {text}");
        }
    }
    for (code, n) in by_code {
        info!("Auto-delete kept {n}: {code}");
    }
    kept
}

/// sync_in on the server's database, Navidrome, guard, import queue, discovery and syncs.
pub(crate) async fn sync(ctx: &UserCtx, permit: AutoDeletePermit) -> Result<SyncReport, Failure> {
    let (guard, discovery): (_, Arc<dyn DiscoveryEffects>) =
        (Guard::live(), Arc::new(LiveDiscovery));
    let deps = SyncDeps {
        db: &crate::db::DB,
        navidrome: &ServerNavidrome,
        guard: &guard,
        queue: &IMPORT_QUEUE,
        discovery: &discovery,
        runs: &SYNC_RUNS,
    };
    sync_in(&deps, ctx, permit).await
}

/// Discovery's own cleanup (D12): removes the pending track of each song of `songs` that
/// pending_action removes, after confirming the rating and staged file under the track lock.
/// An entry for each removal, done or failed; one of a track no longer pending carries
/// track_not_pending, which sync_in counts as skipped.
async fn remove_disliked_pending_in(
    guard: &Guard<'_>,
    actor: &UserId,
    queue: &ImportQueue,
    songs: &[SubsonicSong],
    pending: &HashMap<String, &DiscoveryTrack>,
    promote_threshold: u8,
    expirable: &mut HashSet<String>,
) -> Vec<SyncedTrack> {
    let db = guard.db;
    let mut removed = Vec::new();
    for song in songs {
        let Some(PendingAction::Remove(track)) = pending_action(song, pending, promote_threshold)
        else {
            continue;
        };
        // A deferred or failed removal must not be retried as expiry.
        expirable.remove(&track.id);
        let _rating = lock_rating(&track.id).await;
        let wanted = match confirmed_rating(guard, actor, track, &song.id).await {
            Ok(Some(1)) => pending_action_now(db, actor, song, pending).await,
            Ok(_) => continue,
            Err(failure) => Err(failure),
        };
        match wanted {
            Ok(Some(PendingAction::Remove(_))) => {}
            Ok(_) => continue,
            Err(failure) => {
                let entry = SyncedTrack::of(song, SyncAction::RemoveFromDiscovery, Some(track));
                removed.push(entry.with_failure(Some(failure)));
                continue;
            }
        }
        let mbid = listenbrainz_feedback::normalize_recording_mbid(song.music_brainz_id.as_deref());
        let (folder_user_id, result) = match Folder::get_by_id_in(db, &track.folder_id).await {
            Ok(Some(folder)) => {
                let uid = folder.user_id.clone();
                let res = remove_staged_with_mbid_in(
                    db,
                    queue,
                    track,
                    &folder,
                    StagedOutcome::Removed,
                    mbid.as_deref(),
                )
                .await;
                (Some(uid), res)
            }
            Ok(None) => (None, Err(folder_not_found())),
            Err(e) => (None, Err(database_failure(Stage::Delete, e))),
        };
        match &result {
            Err(f) if is_not_pending(f) => {
                info!("Skipped removing track {}: {}", track.title, f.message)
            }
            Err(f) => warn!("Failed to remove track {}: {}", track.title, logged(f)),
            Ok(()) => {
                if let Some(uid) = folder_user_id.as_deref() {
                    listenbrainz_feedback::spawn_publish_if_enabled(
                        db.clone(),
                        uid,
                        mbid.as_deref(),
                        FeedbackScore::Hate,
                    );
                }
                if !song.id.is_empty() && track.song_id.as_deref() != Some(song.id.as_str()) {
                    if let Err(e) = DiscoveryTrackRow::prune_discovery_rating_origin_in(
                        db,
                        &track.folder_id,
                        &song.id,
                    )
                    .await
                    {
                        warn!(
                            "Could not prune discovery rating origin for '{}': {e}",
                            track.title
                        );
                    }
                    crate::core::sonic::SONIC
                        .remove_song_ids_in(db, std::slice::from_ref(&song.id))
                        .await;
                    crate::navidrome_proxy::invalidate_transcode_song(&song.id);
                    if let Some(uid) = folder_user_id.as_deref() {
                        crate::core::catalog::record_recently_deleted_songs(
                            uid,
                            std::slice::from_ref(&song.id),
                        );
                    }
                }
            }
        }
        let entry = SyncedTrack::of(song, SyncAction::RemoveFromDiscovery, Some(track));
        removed.push(entry.with_failure(result.err()));
    }
    removed
}

/// Deletes through the guard every song of `songs` that `actor` rated 1 and that is not in
/// `pending` (pending_songs): a library file is carried out as `origin`, a pending discovery track
/// the guard finds is removed as a staged track. Only a song the fresh record still shows at 1
/// star is removed; one rated otherwise since `songs` was listed is skipped, also when the
/// guard refuses it. A song whose file an earlier deletion of `actor` removed, which Navidrome
/// lists until it notices, is skipped. Every other song is an entry, with the failure that kept
/// it when one did; a discovery track no longer pending carries track_not_pending, which
/// sync_in counts as skipped. Once the day's room of an app (Origin::Mcp) is used up, each
/// further song is kept with that refusal and Navidrome is not read for it. The run ends at the
/// first file for which `actor` has the setting off by now (carry_out_one_star), or for which
/// nobody can say: that song is then an entry with the failure.
async fn auto_delete_songs(
    guard: &Guard<'_>,
    actor: &UserId,
    songs: &[SubsonicSong],
    pending: &HashMap<String, &DiscoveryTrack>,
    queue: &ImportQueue,
    origin: &Origin,
) -> AutoDeleteRun {
    let mut run = Vec::new();
    let mut stopped = None;
    let deleted = match DeletionReviewRow::deleted_files_in(guard.db, &actor.to_string()).await {
        Ok(deleted) => deleted,
        Err(e) => {
            warn!("Auto-delete could not read which files it deleted before: {e}");
            vec![]
        }
    };
    let mut room_used_up: Option<Failure> = None;
    for song in songs {
        if song.user_rating != Some(1) || pending.contains_key(&song.id) {
            continue;
        }
        let artist = song.artist.as_deref().unwrap_or_default();
        let skipped = |why: &str| info!("Auto-delete skipped {artist} - {}: {why}", song.title);
        if deleted_before(guard, actor, &deleted, &song.id).await {
            skipped("deleted earlier, and Navidrome has not noticed yet");
            continue;
        }
        let delete = SyncedTrack::of(song, SyncAction::Delete, None);
        if let Some(limit) = &room_used_up {
            run.push(delete.with_failure(Some(limit.clone())));
            continue;
        }
        let entry = match guard.check_song(actor, &song.id).await {
            Ok(Verdict::Library(checked)) if checked.song.rating == 1 => {
                let mbid = checked
                    .song
                    .mbz_recording_id
                    .clone()
                    .or_else(|| song.music_brainz_id.clone());
                let forget = ForgetVia::Queue(queue.clone());
                // Its only warning, an unrecorded deletion, is logged where it happens.
                let done = guard
                    .carry_out_one_star(actor, checked, origin, forget)
                    .await;
                let failure = match done {
                    Ok(_) => None,
                    Err(OneStarKept::NotRemoved(e)) => Some(e.into_failure()),
                    Err(OneStarKept::RatedOtherwise) => {
                        skipped("no longer rated 1");
                        continue;
                    }
                    Err(OneStarKept::SwitchedOff) => {
                        info!("Auto-delete was turned off, so it stops");
                        stopped = Some(Stopped::SwitchedOff);
                        break;
                    }
                    Err(OneStarKept::Unread(f)) => {
                        warn!("Auto-delete stops, its setting cannot be read: {}", logged(&f));
                        run.push(delete.with_failure(Some(f.clone())));
                        stopped = Some(Stopped::Unread(f));
                        break;
                    }
                };
                if failure.is_none() {
                    listenbrainz_feedback::spawn_publish_if_enabled(
                        guard.db.clone(),
                        actor.as_str(),
                        mbid.as_deref(),
                        FeedbackScore::Hate,
                    );
                }
                if failure.as_ref().map(|f| f.code) == Some(FailureCode::DeleteDailyLimit) {
                    room_used_up = failure.clone();
                }
                Some(delete.with_failure(failure))
            }
            Ok(Verdict::Library(_)) => {
                skipped("no longer rated 1");
                None
            }
            Ok(Verdict::Discovery { track, rating: 1 }) => {
                if track.rating == Some(1) {
                    skipped("rated 1 star directly in Soulbeet");
                    None
                } else {
                    let remove =
                        SyncedTrack::of(song, SyncAction::RemoveFromDiscovery, Some(&track));
                    let _rating = lock_rating(&track.id).await;
                    let wanted = match confirmed_rating(guard, actor, &track, &song.id).await {
                        Ok(Some(1)) => UserSettings::get_in(guard.db, actor.as_str())
                            .await
                            .map_err(|e| database_failure(Stage::Delete, e)),
                        Ok(_) => continue,
                        Err(failure) => Err(failure),
                    };
                    match wanted {
                        Ok(now)
                            if now.auto_delete_enabled
                                && now.external_rating_sync_enabled
                                && now.discovery_promote_threshold > 1 => {}
                        Ok(_) => {
                            skipped("one star does not remove a discovery track");
                            continue;
                        }
                        Err(failure) => {
                            run.push(remove.with_failure(Some(failure)));
                            continue;
                        }
                    }
                    let mbid = listenbrainz_feedback::normalize_recording_mbid(
                        song.music_brainz_id.as_deref(),
                    );
                    let result = match Folder::get_by_id_in(guard.db, &track.folder_id).await {
                        Ok(Some(folder)) => {
                            remove_staged_with_mbid_in(
                                guard.db,
                                queue,
                                &track,
                                &folder,
                                StagedOutcome::Removed,
                                mbid.as_deref(),
                            )
                            .await
                        }
                        Ok(None) => Err(folder_not_found()),
                        Err(e) => Err(database_failure(Stage::Delete, e)),
                    };
                    if result.is_ok() {
                        listenbrainz_feedback::spawn_publish_if_enabled(
                            guard.db.clone(),
                            actor.as_str(),
                            mbid.as_deref(),
                            FeedbackScore::Hate,
                        );
                    }
                    if result.is_ok()
                        && !song.id.is_empty()
                        && track.song_id.as_deref() != Some(song.id.as_str())
                    {
                        crate::core::sonic::SONIC
                            .remove_song_ids_in(guard.db, std::slice::from_ref(&song.id))
                            .await;
                        crate::navidrome_proxy::invalidate_transcode_song(&song.id);
                        crate::core::catalog::record_recently_deleted_songs(
                            actor.as_str(),
                            std::slice::from_ref(&song.id),
                        );
                    }
                    if result.as_ref().is_err_and(is_not_pending) {
                        skipped("no longer pending in discovery");
                    }
                    Some(remove.with_failure(result.err()))
                }
            }
            Ok(Verdict::Discovery { .. }) => {
                skipped("no longer rated 1");
                None
            }
            Err(f) => match still_rated_one(guard, actor, &song.id).await {
                true => Some(delete.with_failure(Some(f))),
                false => {
                    skipped("no longer rated 1");
                    None
                }
            },
        };
        run.extend(entry);
    }
    AutoDeleteRun {
        entries: run,
        stopped,
    }
}

/// Whether a deletion in `deleted` (song id, canonical path) removed the file song `song_id`
/// has now: `actor`'s native record of it names that path on this machine, found as
/// local_file_in finds it (paths::names_file), and nothing is there. Navidrome keeps a song's id
/// and ratings when its scanner matches a missing file to a new one
/// (scanner/phase_2_missing_tracks.go:275-308, moveMatched), so a song whose file is now
/// elsewhere is checked as any other. A record that cannot be read is not skipped either: the
/// guard reads it again and says why it keeps the file.
async fn deleted_before(
    guard: &Guard<'_>,
    actor: &UserId,
    deleted: &[(String, String)],
    song_id: &str,
) -> bool {
    let recorded: Vec<&Path> = deleted
        .iter()
        .filter(|(id, _)| id == song_id)
        .map(|(_, path)| Path::new(path))
        .collect();
    if recorded.is_empty() {
        return false;
    }
    let Ok(Some(song)) = guard.listeners.native_song(actor, song_id).await else {
        return false;
    };
    for path in recorded {
        let named = paths::names_file(guard.db, &song, guard.music_path, path)
            .await
            .unwrap_or(false);
        if named
            && tokio::fs::symlink_metadata(path)
                .await
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return true;
        }
    }
    false
}

/// Whether `actor`'s record of `song_id` still shows a rating of 1; true when it cannot be
/// read, so the refusal stands.
async fn still_rated_one(guard: &Guard<'_>, actor: &UserId, song_id: &str) -> bool {
    match guard.listeners.native_song(actor, song_id).await {
        Ok(Some(song)) => song.rating == 1,
        Ok(None) | Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::delete_guard::blocked_by_other_user;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::discovery::test_support::TestDiscovery;
    use crate::core::test_ctx;
    use crate::import_queue::test_support::stub_queue;
    use crate::models::user_settings::UpdateUserSettings;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::{
        album_body, search3_body, song_body, subsonic_failed, subsonic_song, NavidromeFor,
        NavidromeStub, HOLY,
    };
    use shared::navidrome::SyncResult;
    use soulbeet::navidrome::models::NativeSong;

    const WINTER: &str = "7hQ2nLr5VxZ0cYbM8wTkAf";

    async fn set(db: &SqlitePool, update: UpdateUserSettings) {
        UserSettings::upsert_in(db, "alice", update).await.unwrap();
    }

    fn auto_delete(on: bool) -> UpdateUserSettings {
        UpdateUserSettings {
            auto_delete_enabled: Some(on),
            ..Default::default()
        }
    }

    /// One star deletes library songs and removes picks.
    fn one_star_deletes_all() -> UpdateUserSettings {
        UpdateUserSettings {
            external_rating_sync_enabled: Some(true),
            ..auto_delete(true)
        }
    }

    #[tokio::test]
    async fn a_one_star_song_rating_is_refused_whatever_auto_delete_says_now() {
        // Auto-delete off: the user may turn it on before the next sync, which would then delete
        // the file as Soulful's own deletion.
        let lib = Library::new().await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getSong",
            &[&song_body(HOLY.0, HOLY.1, Some(4), false)],
        );
        let (guard, alice, holy) = (lib.guard(), lib.alice(), Target::Song(HOLY.0.into()));
        let refused = Err(NotSet::WouldDelete {
            discovery_track_id: None,
            failure: one_star_refused(),
        });
        for on in [false, true] {
            set(&lib.db, auto_delete(on)).await;
            assert_eq!(
                rate(&guard, &navi.client(), &alice, &holy, 1).await,
                refused,
                "auto-delete {on}"
            );
        }
        assert!(navi.posted("/rest/setRating").is_empty());
        let a = rate(&guard, &navi.client(), &alice, &holy, 2)
            .await
            .unwrap();
        assert_eq!(
            a,
            Annotated {
                target: holy.clone(),
                title: HOLY.1.into(),
                artist: Some("Marrow Choir".into()),
                album: Some("Winter Songs".into()),
                previous_rating: Some(4),
                previously_starred: false,
                recording_mbid: Some("0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c".into()),
            }
        );
        rate(&guard, &navi.client(), &alice, &holy, 0)
            .await
            .unwrap();
        // A database that cannot be read refuses song ratings (including clears, which must
        // keep discovery rating markers synchronized).
        lib.db.close().await;
        for rating in [3, 0] {
            let e = rate(&guard, &navi.client(), &alice, &holy, rating)
                .await
                .unwrap_err();
            assert_eq!(
                (e.after_write(), e.failure().code),
                (false, FailureCode::SettingsUnreadable),
                "rating {rating}"
            );
        }
        assert_eq!(
            navi.posted("/rest/setRating"),
            [
                format!("id={}&rating=2", HOLY.0),
                format!("id={}&rating=0", HOLY.0)
            ]
        );
        let f = one_star_refused();
        assert_eq!(
            (f.code, f.stage, f.retry, f.user_action.map(|a| a.code)),
            (
                FailureCode::PermissionNotGranted,
                Stage::Input,
                RetryAdvice::NeedsUser,
                Some(UserActionCode::RateInNavidrome)
            )
        );
    }

    #[tokio::test]
    async fn any_rating_of_a_pending_track_told_by_its_file_is_refused() {
        // No song id yet: the guard tells the track by the file the song's native record names.
        // Every rating is refused, whatever the threshold now: the user may lower it before the
        // sync, which would then promote the track as Soulful's own deletion.
        let lib = Library::new().await;
        lib.song(HOLY.0, "alice/Discovery/Balanced/03.flac", b"audio");
        let staged = lib.root.join("music/alice/Discovery/Balanced/03.flac");
        lib.pending_track("t1", "alice-music", "Balanced", &staged, None)
            .await;
        // A library song whose file has the same name is not that track.
        lib.song("s6", "alice/A/03.flac", b"audio");
        set(
            &lib.db,
            UpdateUserSettings {
                discovery_promote_threshold: Some(4),
                ..Default::default()
            },
        )
        .await;
        let navi = NavidromeStub::start();
        navi.answer_when(
            "/rest/getSong",
            &format!("id={}", HOLY.0),
            200,
            &song_body(HOLY.0, HOLY.1, None, true),
        );
        navi.answer(
            "/rest/getSong",
            &[&song_body("s6", "Silent Night", None, false)],
        );
        let (guard, holy) = (lib.guard(), Target::Song(HOLY.0.into()));
        for rating in [1, 3, 5] {
            assert_eq!(
                rate(&guard, &navi.client(), &lib.alice(), &holy, rating).await,
                Err(NotSet::WouldDelete {
                    discovery_track_id: Some("t1".into()),
                    failure: pending_rating_refused()
                }),
                "rating {rating}"
            );
        }
        assert!(navi.posted("/rest/setRating").is_empty());
        let a = rate(&guard, &navi.client(), &lib.alice(), &holy, 0)
            .await
            .unwrap();
        assert_eq!((a.previous_rating, a.previously_starred), (None, true));
        let silent = Target::Song("s6".into());
        rate(&guard, &navi.client(), &lib.alice(), &silent, 3)
            .await
            .unwrap();
        assert_eq!(
            navi.posted("/rest/setRating"),
            [
                format!("id={}&rating=0", HOLY.0),
                "id=s6&rating=3".to_string()
            ]
        );
        // A song whose file cannot be found here cannot be told apart from the track: refused at
        // the stage of a rating's library reads, saying what the user can fix, with no path.
        std::fs::remove_file(lib.root.join("music/alice/A/03.flac")).unwrap();
        let e = rate(&guard, &navi.client(), &lib.alice(), &silent, 3)
            .await
            .unwrap_err();
        let f = e.failure();
        assert_eq!(
            (e.after_write(), f.code, f.stage, f.retry),
            (
                false,
                FailureCode::DeletePathUnresolved,
                Stage::LibraryCheck,
                RetryAdvice::NeedsUser
            )
        );
        // The library is here and the file is gone: the guard's reason, and the rating is the
        // user's to make in Navidrome; no setting of Soulful's would find the file.
        assert_eq!(
            f.message,
            "Soulbeet cannot tell this song from your pending discovery tracks, so it does not rate it: it cannot place the song's file. No file at this song's path. Rate the song yourself in Navidrome."
        );
        assert_eq!(
            f.user_action,
            Some(UserAction::new(
                UserActionCode::RateInNavidrome,
                "Rate the song yourself in Navidrome",
                "Navidrome",
            ))
        );
        let shown = serde_json::to_string(f).unwrap();
        assert!(!shown.contains(lib.root.to_str().unwrap()), "{shown}");
        assert!(!shown.contains("03.flac"), "{shown}");
        // No folder where the library's root should be: the music folder or
        // NAVIDROME_MUSIC_PATH is wrong, which the user can fix.
        let root_gone = unplaced(crate::core::delete_guard::path_unresolved(NO_LIBRARY_ROOT));
        assert_eq!(
            root_gone.message,
            "Soulbeet cannot tell this song from your pending discovery tracks, so it does not rate it: it cannot place the song's file. No folder at this song's library root. Make Navidrome's music folder readable by Soulbeet at Navidrome's library path or set NAVIDROME_MUSIC_PATH to where Soulbeet sees Navidrome's default library, or rate the song yourself in Navidrome."
        );
        assert_eq!(
            root_gone.user_action.map(|a| a.code),
            Some(UserActionCode::ConfigureNavidrome)
        );
        // So is a record of the song that cannot be read, at the same stage.
        lib.fake
            .unreadable("alice", || NavidromeLookupError::NotLinked);
        let e = rate(&guard, &navi.client(), &lib.alice(), &silent, 3)
            .await
            .unwrap_err();
        assert_eq!(
            (e.failure().code, e.failure().stage),
            (FailureCode::NavidromeNotLinked, Stage::LibraryCheck)
        );
        assert_eq!(navi.posted("/rest/setRating").len(), 2);
        assert_eq!(lib.fake.ratings_set(), vec![], "the guard wrote no rating");
    }

    #[tokio::test]
    async fn a_rating_is_refused_for_a_pending_track_of_the_user() {
        let lib = Library::new().await;
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        lib.pending_track("t1", "alice-music", "Explore", &staged, Some(HOLY.0))
            .await;
        // Another user's pending track of the same song is not alice's.
        let bobs = lib.root.join("music/bob/Discovery/Explore/03.flac");
        lib.pending_track("t2", "bob-music", "Explore", &bobs, Some(HOLY.0))
            .await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getSong", &[&song_body(HOLY.0, HOLY.1, None, false)]);
        let (guard, holy) = (lib.guard(), Target::Song(HOLY.0.into()));
        let refused = |track: &str| {
            Err(NotSet::WouldDelete {
                discovery_track_id: Some(track.into()),
                failure: pending_rating_refused(),
            })
        };
        assert_eq!(
            rate(&guard, &navi.client(), &lib.alice(), &holy, 5).await,
            refused("t1")
        );
        assert_eq!(navi.posted("/rest/setRating").len(), 0);
        // Once no longer pending, bob's track is no reason to refuse.
        sqlx::query("UPDATE discovery_tracks SET status = 'Removed' WHERE id = 't1'")
            .execute(&lib.db)
            .await
            .unwrap();
        rate(&guard, &navi.client(), &lib.alice(), &holy, 5)
            .await
            .unwrap();
        assert_eq!(navi.posted("/rest/setRating").len(), 1);
    }

    #[tokio::test]
    async fn an_album_rated_one_star_is_written_while_auto_delete_is_on() {
        // Auto-delete reads song ratings only.
        let lib = Library::new().await;
        set(&lib.db, auto_delete(true)).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getAlbum", &[&album_body(WINTER, "Winter Songs", 0)]);
        let winter = Target::Album(WINTER.into());
        let a = rate(&lib.guard(), &navi.client(), &lib.alice(), &winter, 1)
            .await
            .unwrap();
        assert_eq!(
            a,
            Annotated {
                target: winter,
                title: "Winter Songs".into(),
                artist: Some("Marrow Choir".into()),
                album: None,
                previous_rating: None,
                previously_starred: true,
                recording_mbid: None,
            }
        );
        assert_eq!(
            navi.posted("/rest/setRating"),
            [format!("id={WINTER}&rating=1")]
        );
    }

    #[tokio::test]
    async fn a_star_reports_what_was_starred_before() {
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getSong",
            &[&song_body(HOLY.0, HOLY.1, Some(2), true)],
        );
        navi.answer("/rest/getAlbum", &[&album_body(WINTER, "Winter Songs", 5)]);
        let alice = UserId::new("alice");
        let client = navi.client();
        let song = Target::Song(HOLY.0.into());
        let restore = crate::core::curation::lock_song_annotations(&alice, HOLY.0).await;
        let mut write = Box::pin(star(&client, &alice, &song, true));
        tokio::select! {
            biased;
            _ = &mut write => panic!("a star raced the pending restore"),
            _ = tokio::task::yield_now() => {}
        }
        assert!(navi.asked().is_empty());
        drop(restore);
        let a = write.await.unwrap();
        assert_eq!((a.previous_rating, a.previously_starred), (Some(2), true));
        let a = star(&client, &alice, &Target::Album(WINTER.into()), false)
            .await
            .unwrap();
        assert_eq!(
            (a.title.as_str(), a.previous_rating),
            ("Winter Songs", Some(5))
        );
        assert_eq!(navi.posted("/rest/star"), [format!("id={}", HOLY.0)]);
        assert_eq!(navi.posted("/rest/unstar"), [format!("albumId={WINTER}")]);
    }

    #[tokio::test]
    async fn an_unknown_song_or_album_is_never_rated_or_starred() {
        let navi = NavidromeStub::start();
        // server/subsonic/browsing.go:251-253 and :194-197 (0.64.2); also what a song in a library
        // this account cannot see answers.
        navi.answer("/rest/getSong", &[&subsonic_failed(70, "Song not found")]);
        navi.answer("/rest/getAlbum", &[&subsonic_failed(70, "Album not found")]);
        let lib = Library::new().await;
        let alice = UserId::new("alice");
        assert_eq!(
            rate(
                &lib.guard(),
                &navi.client(),
                &alice,
                &Target::Song("gone".into()),
                5
            )
            .await,
            Err(NotSet::Refused(song_not_found()))
        );
        assert_eq!(
            star(&navi.client(), &alice, &Target::Album("gone".into()), true).await,
            Err(NotSet::Refused(album_not_found("gone")))
        );
        assert!(!navi
            .asked()
            .iter()
            .any(|p| p == "/rest/setRating" || p == "/rest/star"));
    }

    #[tokio::test]
    async fn a_song_that_goes_before_the_rating_is_not_found() {
        let navi = NavidromeStub::start();
        navi.answer("/rest/getSong", &[&song_body(HOLY.0, HOLY.1, None, false)]);
        // server/subsonic/media_annotation.go:42-46 (model.GetEntityByID), api.go:304-305
        navi.answer("/rest/setRating", &[&subsonic_failed(70, "data not found")]);
        let lib = Library::new().await;
        let holy = Target::Song(HOLY.0.into());
        assert_eq!(
            rate(
                &lib.guard(),
                &navi.client(),
                &UserId::new("alice"),
                &holy,
                2
            )
            .await,
            Err(NotSet::WriteFailed(song_not_found()))
        );
    }

    #[tokio::test]
    async fn a_hidden_library_root_defers_discovery_ratings_without_erasing_the_stored_id() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/01.flac";
        let local = lib.root.join("music").join(rel);
        let mut tracks = [lib
            .pending_track("staged", "alice-music", "Explore", &local, Some("listed"))
            .await];
        let songs = [SubsonicSong {
            path: Some(rel.into()),
            native_library: Some(soulbeet::navidrome::models::NativeSongLibrary {
                id: 2,
                path: "".into(),
            }),
            ..subsonic_song("listed", "Staged", Some(1))
        }];
        let pending = pending_songs(&lib.guard(), &lib.alice(), &songs, &mut tracks, 4)
            .await
            .unwrap();
        assert!(pending.found.is_empty());
        assert!(pending.untold.contains("staged"));
        let stored = DiscoveryTrackRow::pending_for_user_in(&lib.db, "alice")
            .await
            .unwrap();
        assert_eq!(stored[0].song_id.as_deref(), Some("listed"));
    }

    #[tokio::test]
    async fn native_discovery_ratings_follow_the_library_and_file_in_either_listing_order() {
        use crate::core::catalog::CatalogSong;
        use crate::core::contextual::{hydrate_discovery_ratings, reconcile_discovery_song_ids_in};
        use crate::models::navidrome_library::NavidromeLibraryRow;
        use soulbeet::navidrome::models::NativeBrowseSong;

        for reversed in [false, true] {
            let lib = Library::new().await;
            let rel = "Discovery/Balanced/01.flac";
            let mut songs = Vec::new();
            let mut tracks = Vec::new();
            for (library_id, id, stale, rating) in [(1, "a", "b", 1), (2, "b", "a", 5)] {
                let root = lib.root.join("music/alice").join(id);
                let native = NativeSong {
                    id: id.into(),
                    library_id,
                    library_path: format!("/nav/{id}"),
                    path: rel.into(),
                    rating,
                    ..lib.record("s1")
                };
                NavidromeLibraryRow::upsert_in(
                    &lib.db,
                    &NavidromeLibraryRow {
                        library_id,
                        navidrome_path: native.library_path.clone(),
                        local_path: root.to_string_lossy().into_owned(),
                    },
                )
                .await
                .unwrap();
                lib.write(&format!("alice/{id}/{rel}"), b"audio");
                lib.fake.file(native.clone(), "al1");
                lib.fake.sees("alice", id);
                lib.fake.rates("alice", id, rating);
                songs.push(
                    CatalogSong::from_native_browse(NativeBrowseSong {
                        song: native,
                        genre: String::new(),
                        genres: vec![],
                        created_at: None,
                    })
                    .to_subsonic_song(),
                );
                tracks.push(
                    lib.pending_track(
                        &format!("staged-{id}"),
                        "alice-music",
                        "Balanced",
                        &root.join(rel),
                        Some(stale),
                    )
                    .await,
                );
            }
            if reversed {
                songs.reverse();
            }
            let matched = pending_songs(&lib.guard(), &lib.alice(), &songs, &mut tracks, 4)
                .await
                .unwrap();
            for song in &songs {
                let id = &song.id;
                let found = matched.found[id];
                assert_eq!(found.id, format!("staged-{id}"));
                assert_eq!(
                    confirmed_rating(&lib.guard(), &lib.alice(), found, id)
                        .await
                        .unwrap(),
                    song.user_rating,
                );
                match pending_action(song, &matched.found, 4) {
                    Some(PendingAction::Remove(track)) => assert_eq!(track.id, "staged-a"),
                    Some(PendingAction::Promote(track)) => assert_eq!(track.id, "staged-b"),
                    None => panic!("missing pending action for {id}"),
                }
            }
            hydrate_discovery_ratings(&songs, &mut tracks);
            assert_eq!((tracks[0].rating, tracks[1].rating), (Some(1), Some(5)));

            // A live ID for the other library is not a match, even with identical tags.
            let a = songs.iter().find(|s| s.id == "a").unwrap().clone();
            let only_a = std::slice::from_ref(&a);
            reconcile_discovery_song_ids_in(&lib.db, only_a, None, &mut tracks).await;
            assert_eq!(tracks[0].song_id.as_deref(), Some("a"));
            assert_eq!(tracks[1].song_id, None);

            // Two records for one local file must clear the old ID and stop sync.
            let duplicate = SubsonicSong {
                id: "c".into(),
                ..a.clone()
            };
            let result =
                pending_songs(&lib.guard(), &lib.alice(), &[a, duplicate], &mut tracks, 4).await;
            assert!(matches!(result, Err(e) if e.code == FailureCode::DeletePathUnresolved));
            let persisted = DiscoveryTrackRow::pending_for_user_in(&lib.db, "alice")
                .await
                .unwrap();
            assert!(persisted.iter().all(|track| track.song_id.is_none()));
        }
    }

    #[tokio::test]
    async fn a_repaired_song_id_cannot_inherit_a_quality_marker_or_expire_a_favorite() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/repaired.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("favorite", rel, b"audio");
        lib.fake.rates("alice", "favorite", 5);
        let mut tracks = vec![lib
            .pending_track("repaired", "alice-music", "Explore", &staged, Some("old"))
            .await];
        record_discovery_rating(
            &lib.db,
            "alice",
            "repaired",
            "old",
            Some(5),
            RatingWrite::Confirmed,
        )
        .await
        .unwrap();
        tracks[0].rating = Some(5);
        let song = |id| SubsonicSong {
            path: Some(rel.to_string()),
            native_library: Some(soulbeet::navidrome::models::NativeSongLibrary {
                id: 1,
                path: lib.record("favorite").library_path.into(),
            }),
            ..subsonic_song(id, "Repaired", Some(5))
        };
        let guard = lib.guard();
        let songs = [song("favorite")];
        let pending = pending_songs(&guard, &lib.alice(), &songs, &mut tracks, 4)
            .await
            .unwrap();
        assert_eq!(pending.found["favorite"].rating, None);
        assert!(matches!(
            pending_action(&songs[0], &pending.found, 4),
            Some(PendingAction::Promote(_))
        ));
        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        let expired = crate::core::discovery::expire_checked_in(
            &lib.db,
            &queue(),
            &folder,
            &HashMap::new(),
            chrono::Utc::now() + chrono::Duration::days(8),
            &HashSet::from(["repaired".to_owned()]),
            Some((&guard, 4)),
        )
        .await;
        assert_eq!(expired, Ok(0));
        assert!(staged.exists());

        // A temporary gap followed by the same ID restores the original marker.
        pending_songs(&guard, &lib.alice(), &[], &mut tracks, 4)
            .await
            .unwrap();
        let original = [song("old")];
        let pending = pending_songs(&guard, &lib.alice(), &original, &mut tracks, 4)
            .await
            .unwrap();
        assert_eq!(pending.found["old"].rating, Some(5));
        assert!(pending_action(&original[0], &pending.found, 4).is_none());
    }

    #[tokio::test]
    async fn pending_songs_tells_tracks_by_their_file_as_the_guard_does() {
        let lib = Library::new().await;
        lib.song("s5", "alice/Discovery/Explore/03.flac", b"audio");
        lib.song("s6", "alice/A/03.flac", b"audio");
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        let mut track = lib
            .pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let rated = |id: &str, rating: u8, size: u64| SubsonicSong {
            // The Subsonic path names no file of this machine.
            size: Some(size),
            ..subsonic_song(id, "O Holy Night", Some(rating))
        };
        let songs = [
            rated("s5", 5, 5),
            rated("s6", 5, 5),
            // No staged file has its size: its record is not read.
            rated("s7", 5, 9),
            // Below the threshold and above 1: the sync does nothing with it.
            rated("s8", 3, 5),
        ];
        let pending = std::slice::from_mut(&mut track);
        let found = pending_songs(&lib.guard(), &lib.alice(), &songs, pending, 4)
            .await
            .unwrap()
            .found;
        assert_eq!(
            found
                .iter()
                .map(|(s, t)| (s.as_str(), t.id.as_str()))
                .collect::<Vec<_>>(),
            vec![("s5", "t1")]
        );
        assert_eq!(lib.fake.reads_by("alice"), 2);
        // A Subsonic-only suggestion still needs a native file check before any action.
        DiscoveryTrackRow::update_song_id_in(&lib.db, &track.id, "s6").await.unwrap();
        let by_id = DiscoveryTrack {
            song_id: Some("s6".into()),
            ..track.clone()
        };
        let mut tracks = [by_id];
        let found = pending_songs(&lib.guard(), &lib.alice(), &songs[1..2], &mut tracks, 4)
            .await
            .unwrap()
            .found;
        assert_eq!(found.keys().collect::<Vec<_>>(), ["s6"]);
        let error = confirmed_rating(&lib.guard(), &lib.alice(), found["s6"], "s6")
            .await
            .unwrap_err();
        assert_eq!(error.code, FailureCode::DeletePathUnresolved);
        assert!(staged.exists());
    }

    /// Each entry's song, action and failure code.
    fn acts(run: &[SyncedTrack]) -> Vec<(&str, SyncAction, Option<FailureCode>)> {
        (run.iter())
            .map(|t| {
                (
                    t.song_id.as_str(),
                    t.action,
                    t.failure.as_ref().map(|f| f.code),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn one_star_songs_are_deleted_through_the_guard_and_the_kept_ones_say_why() {
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        lib.song("s2", "alice/A/y.flac", b"audio");
        lib.fake.rates("alice", "s2", 1);
        lib.fake.rates("bob", "s2", 4);
        let songs = vec![
            subsonic_song("s1", "O Holy Night", Some(1)),
            subsonic_song("s2", "Silent Night", Some(1)),
            subsonic_song("s3", "Away in a Manger", Some(5)),
        ];
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue(),
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(
            acts(&run),
            vec![
                ("s1", SyncAction::Delete, None),
                (
                    "s2",
                    SyncAction::Delete,
                    Some(FailureCode::DeleteBlockedByOtherUser)
                )
            ]
        );
        assert!(
            !lib.root.join("music/alice/A/x.flac").exists()
                && lib.root.join("music/alice/A/y.flac").exists()
        );
        set(&lib.db, auto_delete(true)).await;
        DeletionBlockRow::replace_in(&lib.db, "alice", &kept_of(&run))
            .await
            .unwrap();
        let listed = DeletionBlockRow::for_user_in(&lib.db, "alice")
            .await
            .unwrap();
        assert_eq!(
            (listed[0].title.as_str(), listed[0].message.as_str()),
            (
                "Silent Night",
                "Another listener rated this track or has it in their favorites or a playlist"
            )
        );
        DeletionBlockRow::replace_in(&lib.db, "alice", &[])
            .await
            .unwrap();
        assert!(DeletionBlockRow::for_user_in(&lib.db, "alice")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_song_no_longer_rated_one_star_is_neither_deleted_nor_kept() {
        // search3 listed s1 at 1 star; alice has rated it 4 since.
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        lib.fake.rates("alice", "s1", 4);
        let songs = [subsonic_song("s1", "O Holy Night", Some(1))];
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue(),
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(run, vec![]);
        assert!(lib.root.join("music/alice/A/x.flac").exists());
    }

    #[tokio::test]
    async fn a_song_rated_again_since_the_listing_is_not_kept_when_the_guard_refuses_it() {
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        lib.fake.stars("bob", "s1");
        lib.fake.rates("alice", "s1", 4);
        let (songs, queue) = ([subsonic_song("s1", "O Holy Night", Some(1))], queue());
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(run, vec![]);
        // Still at 1 star, the same refusal keeps it.
        lib.fake.rates("alice", "s1", 1);
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(
            acts(&run),
            vec![(
                "s1",
                SyncAction::Delete,
                Some(FailureCode::DeleteBlockedByOtherUser)
            )]
        );
        assert!(lib.root.join("music/alice/A/x.flac").exists());
    }

    #[tokio::test]
    async fn a_song_deleted_earlier_that_navidrome_still_lists_is_neither_checked_nor_kept() {
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        let (songs, queue) = ([subsonic_song("s1", "O Holy Night", Some(1))], queue());
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(acts(&run), vec![("s1", SyncAction::Delete, None)]);
        // The next sync lists it again: Navidrome has not scanned since. Only its record is
        // read: the guard never checks it, so no rating is sent.
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(run, vec![]);
        assert_eq!(lib.fake.ratings_set().len(), 1);
        // Wait for the detached `forget_queued` + `prune` task from the first deletion to finish
        // removing the empty `alice/A` directory before re-creating `alice/A/x.flac`, so `rmdir`
        // cannot race between `create_dir_all` and `fs::write`.
        let album_dir = lib.root.join("music/alice/A");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while album_dir.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("detached forget_queued prune should remove empty alice/A dir");
        // A file at that path again (re-imported) is checked as usual.
        lib.write("alice/A/x.flac", b"audio");
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(acts(&run), vec![("s1", SyncAction::Delete, None)]);
    }

    #[tokio::test]
    async fn a_song_navidrome_moved_to_another_file_since_its_deletion_is_checked_again() {
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        let (songs, queue) = ([subsonic_song("s1", "O Holy Night", Some(1))], queue());
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(acts(&run), vec![("s1", SyncAction::Delete, None)]);
        // Re-imported at another path: Navidrome's scanner matched the missing file to the new
        // one and gave it the song's id and alice's rating of 1 (moveMatched).
        lib.write("alice/B/x.flac", b"audio");
        lib.fake.file(
            NativeSong {
                path: "alice/B/x.flac".into(),
                ..lib.record("s1")
            },
            "al1",
        );
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(acts(&run), vec![("s1", SyncAction::Delete, None)]);
        assert!(!lib.root.join("music/alice/B/x.flac").exists());
    }

    #[tokio::test]
    async fn a_pending_track_the_guard_finds_on_its_own_is_removed_as_a_staged_track() {
        // Not among the discovery folder's tracks the sync loaded (`pending` is empty), as for a
        // track left in an earlier discovery folder of the user.
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        lib.song("s5", "alice/Discovery/Explore/03.flac", b"audio");
        lib.fake.rates("alice", "s5", 1);
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let songs = [subsonic_song("s5", "03", Some(1))];
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            &songs,
            &HashMap::new(),
            &queue(),
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(
            (acts(&run), run[0].discovery_track_id.as_deref()),
            (
                vec![("s5", SyncAction::RemoveFromDiscovery, None)],
                Some("t1")
            )
        );
        assert_eq!(
            (
                lib.track_status("t1").await,
                lib.history_outcome("t1").await
            ),
            ("Removed".into(), "removed".into())
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deletion_reviews")
                .fetch_one(&lib.db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn a_queued_removal_rechecks_the_marker_and_the_live_rating() {
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        let rel = "alice/Discovery/Explore/held.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("held-song", rel, b"audio");
        lib.fake.rates("alice", "held-song", 1);
        let mut track = lib
            .pending_track(
                "held-track",
                "alice-music",
                "Explore",
                &staged,
                Some("held-song"),
            )
            .await;
        let songs = [subsonic_song("held-song", "Held", Some(1))];
        let (guard, user, queue) = (lib.guard(), lib.alice(), queue());
        let mut expirable = HashSet::from([track.id.clone()]);
        {
            let pending = HashMap::from([("held-song".to_string(), &track)]);
            let write = lock_rating(&track.id).await;
            let removal = remove_disliked_pending_in(
                &guard,
                &user,
                &queue,
                &songs,
                &pending,
                4,
                &mut expirable,
            );
            tokio::pin!(removal);
            tokio::select! {
                biased;
                _ = &mut removal => panic!("sync must wait for the in-flight write"),
                _ = tokio::task::yield_now() => {}
            }
            record_discovery_rating(
                &lib.db,
                "alice",
                &track.id,
                "held-song",
                Some(5),
                RatingWrite::Confirmed,
            )
            .await
            .unwrap();
            lib.fake.rates("alice", "held-song", 5);
            drop(write);
            assert!(removal.await.is_empty());
        }
        assert!(!expirable.contains(&track.id));

        // Sync can also have read the new marker *after* reading the old one-star catalog.
        track.rating = Some(5);
        let pending = HashMap::from([("held-song".to_string(), &track)]);
        assert!(remove_disliked_pending_in(
            &guard,
            &user,
            &queue,
            &songs,
            &pending,
            4,
            &mut expirable,
        )
        .await
        .is_empty());

        // A crash before receiving the rating response leaves the baseline
        // uncertain. Reconcile it once without deleting the pending file.
        lib.fake.rates("alice", "held-song", 1);
        record_discovery_rating(
            &lib.db,
            "alice",
            &track.id,
            "held-song",
            Some(5),
            RatingWrite::Attempt,
        )
        .await
        .unwrap();
        assert!(remove_disliked_pending_in(
            &guard,
            &user,
            &queue,
            &songs,
            &pending,
            4,
            &mut expirable,
        )
        .await
        .is_empty());
        let state: (i64, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 'held-track'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(state, (1, false));
        assert!(staged.exists());
        assert_eq!(lib.track_status(&track.id).await, "Pending");
    }

    #[tokio::test]
    async fn a_one_star_discovery_track_told_by_its_file_is_removed_as_a_staged_track() {
        // The track has no song id yet: the song's native record names its staged file.
        let lib = Library::new().await;
        set(&lib.db, one_star_deletes_all()).await;
        let rel = "alice/Discovery/Explore/Marrow Choir/03 - O Holy Night.flac";
        lib.song("s9", rel, b"audio");
        lib.fake.rates("alice", "s9", 1);
        let staged = lib.root.join("music").join(rel);
        let track = lib
            .pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let song = SubsonicSong {
            size: Some(5),
            ..subsonic_song("s9", "O Holy Night", Some(1))
        };
        let songs = std::slice::from_ref(&song);
        let mut tracks = vec![track];
        let pending = pending_songs(&lib.guard(), &lib.alice(), songs, &mut tracks, 3)
            .await
            .unwrap()
            .found;
        assert!(
            matches!(pending_action(&song, &pending, 1), Some(PendingAction::Promote(t)) if t.id == "t1")
        );
        let (queue, stub) = stub_queue();
        assert_eq!(
            remove_disliked_pending_in(
                &lib.guard(),
                &lib.alice(),
                &queue,
                songs,
                &pending,
                1,
                &mut HashSet::new()
            )
            .await,
            vec![]
        );
        assert!(staged.exists());
        let run = auto_delete_songs(
            &lib.guard(),
            &lib.alice(),
            songs,
            &pending,
            &queue,
            &Origin::Auto,
        )
        .await
        .entries;
        assert_eq!(run, vec![]);
        let profile =
            std::fs::canonicalize(lib.root.join("music/alice/Discovery/Explore")).unwrap();
        let canonical = std::fs::canonicalize(&staged).unwrap();
        let removed = remove_disliked_pending_in(
            &lib.guard(),
            &lib.alice(),
            &queue,
            songs,
            &pending,
            3,
            &mut HashSet::new(),
        )
        .await;
        assert_eq!(
            (acts(&removed), removed[0].discovery_track_id.as_deref()),
            (
                vec![("s9", SyncAction::RemoveFromDiscovery, None)],
                Some("t1")
            )
        );
        assert!(!staged.exists());
        assert_eq!(
            (
                lib.track_status("t1").await,
                lib.history_outcome("t1").await
            ),
            ("Removed".into(), "removed".into())
        );
        assert_eq!(
            lib.fake.ratings_set(),
            vec![],
            "verification must not write a rating"
        );
        assert_eq!(stub.forgets_once(1).await, vec![(profile, canonical)]);
    }

    fn deps<'a>(
        lib: &'a Library,
        navi: &'a dyn NavidromeOf,
        guard: &'a Guard<'a>,
        queue: &'a ImportQueue,
        discovery: &'a Arc<dyn DiscoveryEffects>,
        runs: &'a SyncRuns,
    ) -> SyncDeps<'a> {
        SyncDeps {
            db: &lib.db,
            navidrome: navi,
            guard,
            queue,
            discovery,
            runs,
        }
    }

    fn effects() -> Arc<dyn DiscoveryEffects> {
        Arc::new(TestDiscovery::default())
    }

    fn queue() -> ImportQueue {
        stub_queue().0
    }

    #[tokio::test]
    async fn the_report_names_each_track_and_the_failure_the_run_gave_it() {
        let lib = Library::new().await;
        lib.song("s2", "alice/A/y.flac", b"audio");
        lib.fake.rates("alice", "s2", 1);
        lib.fake.rates("bob", "s2", 4);
        set(&lib.db, auto_delete(true)).await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[
                ("s1", "O Holy Night", 1),
                ("s2", "Silent Night", 1),
                ("s3", "Away in a Manger", 5),
            ])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!((report.scanned, report.auto_delete), (3, AutoDeleteRan::On));
        assert!(report.has_discovery_seed, "a five-star library song qualifies");
        assert_eq!(
            report
                .tracks
                .iter()
                .map(|t| (
                    t.song_id.as_str(),
                    t.action,
                    t.failure.as_ref().map(|f| f.code)
                ))
                .collect::<Vec<_>>(),
            vec![
                ("s1", SyncAction::Delete, None),
                (
                    "s2",
                    SyncAction::Delete,
                    Some(FailureCode::DeleteBlockedByOtherUser)
                )
            ]
        );
        assert_eq!(
            report.counts(),
            SyncResult {
                deleted_tracks: 1,
                promoted_tracks: 0,
                removed_tracks: 0,
                total_songs_scanned: 3,
                kept_tracks: 1
            }
        );
        let listed = DeletionBlockRow::for_user_in(&lib.db, "alice")
            .await
            .unwrap();
        assert_eq!(
            (listed[0].title.as_str(), listed[0].message.as_str()),
            (
                "Silent Night",
                "Another listener rated this track or has it in their favorites or a playlist"
            )
        );
        assert_eq!(report.kept_not_stored, None);
    }

    /// alice's songs s1, s2 and s3 at one star, s3 protected by bob, and the list of an earlier
    /// sync. `after_first` is the SQL that runs with the deletion of the first song.
    async fn sync_with(after_first: &str) -> (Library, SyncReport) {
        let lib = Library::new().await;
        for (id, file) in [("s2", "y.flac"), ("s3", "z.flac")] {
            lib.song(id, &format!("alice/A/{file}"), b"audio");
            lib.fake.rates("alice", id, 1);
        }
        lib.fake.rates("bob", "s3", 4);
        set(&lib.db, auto_delete(true)).await;
        let earlier = ["s3", "s9"].map(|id| KeptTrack {
            song_id: id.into(),
            title: id.into(),
            artist: "Marrow Choir".into(),
            failure: blocked_by_other_user(),
        });
        DeletionBlockRow::replace_in(&lib.db, "alice", &earlier)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TRIGGER meanwhile AFTER INSERT ON deletion_reviews BEGIN {after_first}; END"
        ))
        .execute(&lib.db)
        .await
        .unwrap();
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[
                ("s1", "O Holy Night", 1),
                ("s2", "Silent Night", 1),
                ("s3", "Away in a Manger", 1),
            ])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        (lib, report)
    }

    async fn listed(lib: &Library) -> Vec<String> {
        let rows = DeletionBlockRow::for_user_in(&lib.db, "alice").await;
        rows.unwrap().into_iter().map(|b| b.title).collect()
    }

    #[tokio::test]
    async fn turning_the_deletion_off_during_a_run_keeps_every_file_after_it() {
        let (lib, report) = sync_with(
            "UPDATE user_settings SET auto_delete_enabled = 0 WHERE user_id = 'alice'",
        )
        .await;
        assert_eq!(
            acts(&report.tracks),
            vec![("s1", SyncAction::Delete, None)]
        );
        assert!(!lib.root.join("music/alice/A/x.flac").exists());
        assert!(lib.root.join("music/alice/A/y.flac").exists());
        assert_eq!((report.counts().deleted_tracks, report.kept), (1, 0));
        assert_eq!(report.kept_not_stored, None);
        // Turning it off empties the list where it is saved. The run itself leaves it alone.
        assert_eq!(listed(&lib).await, ["s3", "s9"]);
    }

    #[tokio::test]
    async fn a_setting_that_cannot_be_read_during_a_run_keeps_the_files_and_the_list() {
        let (lib, report) = sync_with(
            "UPDATE user_settings SET auto_delete_enabled = 'gone' WHERE user_id = 'alice'",
        )
        .await;
        assert_eq!(
            acts(&report.tracks),
            vec![
                ("s1", SyncAction::Delete, None),
                (
                    "s2",
                    SyncAction::Delete,
                    Some(FailureCode::SettingsUnreadable)
                )
            ]
        );
        assert!(lib.root.join("music/alice/A/y.flac").exists());
        assert_eq!((report.counts().deleted_tracks, report.kept), (1, 1));
        assert_eq!(
            report.kept_not_stored.map(|f| f.code),
            Some(FailureCode::SettingsUnreadable)
        );
        assert_eq!(listed(&lib).await, ["s3", "s9"]);
    }

    #[tokio::test]
    async fn a_run_asks_only_the_listener_whose_sync_it_is() {
        let songs = [subsonic_song("s1", "O Holy Night", Some(1))];
        for (alice, bob, stays) in [(true, false, false), (false, true, true)] {
            let lib = Library::new().await;
            for (user, on) in [("alice", alice), ("bob", bob)] {
                UserSettings::upsert_in(&lib.db, user, auto_delete(on))
                    .await
                    .unwrap();
            }
            let run = auto_delete_songs(
                &lib.guard(),
                &lib.alice(),
                &songs,
                &HashMap::new(),
                &queue(),
                &Origin::Auto,
            )
            .await;
            assert_eq!(lib.root.join("music/alice/A/x.flac").exists(), stays);
            assert_eq!(run.stopped, stays.then_some(Stopped::SwitchedOff));
            assert_eq!(run.entries.len(), usize::from(!stays));
        }
    }

    #[tokio::test]
    async fn a_run_leaves_picks_alone_once_ratings_from_other_apps_do_not_count() {
        for (rating, action, status) in [
            (1, SyncAction::RemoveFromDiscovery, "Removed"),
            (5, SyncAction::Promote, "Promoted"),
        ] {
            let lib = Library::new().await;
            set(&lib.db, one_star_deletes_all()).await;
            let mut listed = Vec::new();
            for (track, song, file) in [("t1", "s5", "03.flac"), ("t2", "s6", "04.flac")] {
                let rel = format!("alice/Discovery/Explore/{file}");
                lib.song(song, &rel, b"audio");
                lib.fake.rates("alice", song, rating);
                let staged = lib.root.join("music").join(&rel);
                lib.pending_track(track, "alice-music", "Explore", &staged, Some(song))
                    .await;
                listed.push((song, "O Holy Night", rating));
            }
            sqlx::query(&format!(
                "CREATE TRIGGER meanwhile AFTER UPDATE OF status ON discovery_tracks \
                 WHEN NEW.status = '{status}' BEGIN \
                 UPDATE user_settings SET external_rating_sync_enabled = 0; END"
            ))
            .execute(&lib.db)
            .await
            .unwrap();
            let navi = NavidromeStub::start();
            navi.answer("/rest/search3", &[&search3_body(&listed)]);
            let (of, guard, runs, discovery, queue) = (
                NavidromeFor(Ok(navi.client())),
                lib.guard(),
                SyncRuns::default(),
                effects(),
                queue(),
            );
            let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
            let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
                .await
                .unwrap();
            assert_eq!(acts(&report.tracks), vec![("s5", action, None)]);
            assert_eq!(lib.track_status("t2").await, "Pending");
            assert!(!report.expirable.contains("t2"));
        }
    }

    #[tokio::test]
    async fn kept_tracks_that_cannot_be_stored_are_in_the_report() {
        let lib = Library::new().await;
        lib.song("s2", "alice/A/y.flac", b"audio");
        lib.fake.rates("alice", "s2", 1);
        lib.fake.rates("bob", "s2", 4);
        set(&lib.db, auto_delete(true)).await;
        // Settings lists an earlier sync's kept track, and the database refuses to replace it.
        let earlier = KeptTrack {
            song_id: "s9".into(),
            title: "Away in a Manger".into(),
            artist: "Marrow Choir".into(),
            failure: blocked_by_other_user(),
        };
        DeletionBlockRow::replace_in(&lib.db, "alice", &[earlier])
            .await
            .unwrap();
        sqlx::query(
            "CREATE TRIGGER refuse_kept BEFORE DELETE ON deletion_blocks \
             BEGIN SELECT RAISE(FAIL, 'disk I/O error'); END",
        )
        .execute(&lib.db)
        .await
        .unwrap();
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[
                ("s1", "O Holy Night", 1),
                ("s2", "Silent Night", 1),
            ])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(
            (report.counts().deleted_tracks, report.kept),
            (1, 1),
            "what the sync did is still reported"
        );
        let f = report
            .kept_not_stored
            .expect("the store failure is reported");
        assert_eq!(
            (f.code, f.stage, f.message.as_str()),
            (
                FailureCode::SettingsUnreadable,
                Stage::Delete,
                "Soulbeet's database is unavailable"
            )
        );
        assert!(f.cause.unwrap().raw.contains("disk I/O error"));
        let listed = DeletionBlockRow::for_user_in(&lib.db, "alice")
            .await
            .unwrap();
        assert_eq!(
            listed.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(),
            vec!["Away in a Manger"]
        );
    }

    #[tokio::test]
    async fn a_discovery_removal_auto_delete_could_not_make_is_kept_too() {
        // The guard finds a pending track of alice by its song id whose stored path is outside
        // its profile folder, so the staging remover refuses it.
        let lib = Library::new().await;
        lib.song("s7", "alice/A/q.flac", b"audio");
        lib.fake.rates("alice", "s7", 1);
        let stored = lib.root.join("music/alice/A/q.flac");
        lib.pending_track("t7", "alice-music", "Explore", &stored, Some("s7"))
            .await;
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..auto_delete(true)
            },
        )
        .await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[("s7", "Silent Night", 1)])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        let t = &report.tracks[0];
        assert_eq!(
            (
                t.action,
                t.discovery_track_id.as_deref(),
                t.failure.as_ref().map(|f| f.code)
            ),
            (
                SyncAction::RemoveFromDiscovery,
                Some("t7"),
                Some(FailureCode::DeleteOutsideLibrary)
            )
        );
        assert_eq!(
            (
                report.kept,
                DeletionBlockRow::for_user_in(&lib.db, "alice")
                    .await
                    .unwrap()
                    .len()
            ),
            (1, 1)
        );
        assert!(stored.exists());
    }

    #[tokio::test]
    async fn an_app_that_may_not_delete_syncs_without_auto_delete() {
        let lib = Library::new().await;
        set(&lib.db, auto_delete(true)).await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[("s1", "O Holy Night", 1)])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::NotForThisApp)
            .await
            .unwrap();
        assert_eq!(
            (report.auto_delete, report.tracks.len()),
            (AutoDeleteRan::NotAllowed, 0)
        );
        assert!(lib.root.join("music/alice/A/x.flac").exists());
        assert_eq!(lib.fake.reads_by("alice"), 0, "the guard never ran");
    }

    #[tokio::test]
    async fn a_sync_an_app_started_deletes_as_that_app_within_its_daily_limit() {
        let lib = Library::new().await;
        lib.song("s2", "alice/B/y.flac", b"audio");
        lib.fake.rates("alice", "s2", 1);
        lib.song("s3", "alice/C/z.flac", b"audio");
        lib.fake.rates("alice", "s3", 1);
        lib.app("g1", "alice", true).await;
        lib.app_deletions(99, 3_600).await;
        set(&lib.db, auto_delete(true)).await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[
                &search3_body(&[
                    ("s1", "O Holy Night", 1),
                    ("s2", "Silent Night", 1),
                    ("s3", "Away in a Manger", 1),
                ]),
                &search3_body(&[("s2", "Silent Night", 1), ("s3", "Away in a Manger", 1)]),
            ],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let app = AutoDeletePermit::ForApp {
            grant_id: "g1".into(),
        };
        let report = sync_in(&deps, &test_ctx("alice"), app).await.unwrap();
        assert_eq!(
            report
                .tracks
                .iter()
                .map(|t| (t.song_id.as_str(), t.failure.as_ref().map(|f| f.code)))
                .collect::<Vec<_>>(),
            vec![
                ("s1", None),
                ("s2", Some(FailureCode::DeleteDailyLimit)),
                ("s3", Some(FailureCode::DeleteDailyLimit))
            ]
        );
        assert_eq!(report.auto_delete, AutoDeleteRan::On);
        // Once the room is used up, s3 is kept without Navidrome being read for it: rule 4 wrote
        // the ratings of s1 and s2 only.
        assert_eq!(
            (lib.fake.ratings_set().iter())
                .map(|(_, song, _)| song.as_str())
                .collect::<Vec<_>>(),
            ["s1", "s2"]
        );
        assert!(
            !lib.root.join("music/alice/A/x.flac").exists()
                && lib.root.join("music/alice/B/y.flac").exists()
        );
        let row: (String, Option<String>) =
            sqlx::query_as("SELECT origin, client FROM deletion_reviews WHERE song_id = 's1'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        assert_eq!(row, ("mcp".into(), Some("claude.ai".into())));
        // Settings lists the tracks the limit kept, by artist and title.
        let listed = DeletionBlockRow::for_user_in(&lib.db, "alice")
            .await
            .unwrap();
        assert_eq!(
            listed.iter().map(|k| k.title.as_str()).collect::<Vec<_>>(),
            ["Away in a Manger", "Silent Night"]
        );
        // The web UI's sync and the automation stay origin auto and are not counted.
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(
            report
                .tracks
                .iter()
                .map(|t| (t.song_id.as_str(), t.failure.is_none()))
                .collect::<Vec<_>>(),
            vec![("s2", true), ("s3", true)]
        );
        let row: (String, Option<String>) =
            sqlx::query_as("SELECT origin, client FROM deletion_reviews WHERE song_id = 's2'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        assert_eq!(row, ("auto".into(), None));
    }

    #[tokio::test]
    async fn a_promote_replaces_a_library_copy_only_as_the_permit_allows() {
        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;
        let staged = |name: &str| {
            let staged = lib.root.join("music/alice/Discovery/Explore").join(name);
            std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
            std::fs::write(&staged, b"audio").unwrap();
            staged
        };
        let (first, second, third) = (staged("03.flac"), staged("04.flac"), staged("05.flac"));
        for (id, name) in [("s5", "03.flac"), ("s6", "04.flac"), ("s7", "05.flac")] {
            lib.song(id, &format!("alice/Discovery/Explore/{name}"), b"audio");
            lib.fake.rates("alice", id, 5);
        }
        lib.pending_track("t1", "alice-music", "Explore", &first, Some("s5"))
            .await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[
                ("s5", "O Holy Night", 5),
                ("s6", "Silent Night", 5),
                ("s7", "Away in a Manger", 5),
            ])],
        );
        let test = Arc::new(TestDiscovery::default());
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            test.clone() as Arc<dyn DiscoveryEffects>,
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::NotForThisApp)
            .await
            .unwrap();
        assert_eq!(
            (report.tracks[0].action, report.tracks[0].failure.as_ref()),
            (SyncAction::Promote, None)
        );
        lib.pending_track("t2", "alice-music", "Explore", &second, Some("s6"))
            .await;
        sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        // A sync an app with the switch started replaces as that app.
        lib.pending_track("t3", "alice-music", "Explore", &third, Some("s7"))
            .await;
        let app = AutoDeletePermit::ForApp {
            grant_id: "g1".into(),
        };
        sync_in(&deps, &test_ctx("alice"), app).await.unwrap();
        let music = lib.root.join("music/alice");
        let as_app = Origin::Mcp {
            grant_id: "g1".into(),
        };
        assert_eq!(
            test.imports(),
            vec![
                (first, music.clone(), Replace::Never),
                (second, music.clone(), Replace::Guarded(Origin::Auto)),
                (third, music, Replace::Guarded(as_app))
            ]
        );
    }

    #[tokio::test]
    async fn a_track_another_action_took_first_is_skipped_and_counted() {
        // Two songs whose native records name each pending track's staged file: the first promote
        // and the first removal take the track, the second finds it no longer pending.
        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;
        for (track, songs, name) in [
            ("t1", ["s5", "s6"], "03.flac"),
            ("t2", ["s7", "s8"], "04.flac"),
        ] {
            let rel = format!("alice/Discovery/Explore/{name}");
            for song in songs {
                lib.song(song, &rel, b"audio");
                lib.fake.rates("alice", song, if track == "t1" { 5 } else { 1 });
            }
            let staged = lib.root.join("music").join(&rel);
            lib.pending_track(track, "alice-music", "Explore", &staged, None)
                .await;
        }
        let mut body: serde_json::Value = serde_json::from_str(&search3_body(&[
            ("s5", "O Holy Night", 5),
            ("s6", "O Holy Night", 5),
            ("s7", "Silent Night", 1),
            ("s8", "Silent Night", 1),
        ]))
        .unwrap();
        let songs = body["subsonic-response"]["searchResult3"]["song"]
            .as_array_mut()
            .unwrap();
        for song in songs.iter_mut() {
            song["size"] = serde_json::json!(5);
        }
        let navi = NavidromeStub::start();
        navi.answer("/rest/search3", &[&body.to_string()]);
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(
            acts(&report.tracks),
            vec![
                ("s7", SyncAction::RemoveFromDiscovery, None),
                ("s5", SyncAction::Promote, None)
            ]
        );
        assert_eq!(report.not_pending, 2);
        assert_eq!(
            report.counts(),
            SyncResult {
                deleted_tracks: 0,
                promoted_tracks: 1,
                removed_tracks: 1,
                total_songs_scanned: 4,
                kept_tracks: 0
            }
        );
    }

    #[tokio::test]
    async fn a_promote_that_fails_is_an_entry_with_its_failure() {
        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;
        // The staged file was never written, so the promote finds it gone.
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        lib.pending_track("t1", "alice-music", "Explore", &staged, Some("s5"))
            .await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[("s5", "O Holy Night", 5)])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(
            (
                report.tracks[0].action,
                report.tracks[0].discovery_track_id.as_deref()
            ),
            (SyncAction::Promote, Some("t1"))
        );
        assert_eq!(report.tracks[0].failure, Some(promote_file_gone()));
        assert_eq!(lib.track_status("t1").await, "Pending");
    }

    #[tokio::test]
    async fn sync_confirms_a_lost_ack_even_when_the_local_rating_matches() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/interrupted.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("interrupted", rel, b"audio");
        lib.fake.rates("alice", "interrupted", 1);
        lib.pending_track(
            "interrupted",
            "alice-music",
            "Explore",
            &staged,
            Some("interrupted"),
        )
        .await;
        record_discovery_rating(
            &lib.db,
            "alice",
            "interrupted",
            "interrupted",
            Some(1),
            RatingWrite::Attempt,
        )
        .await
        .unwrap();
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;
        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[&search3_body(&[("interrupted", "Song", 1)])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(stub.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert!(report.tracks.is_empty());
        assert!(!report.expirable.contains("interrupted"));
        let state: (i64, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 'interrupted'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(state, (1, false));
        assert!(staged.exists());
    }

    #[tokio::test]
    async fn an_uncommitted_edit_cannot_turn_an_earlier_quality_rating_into_a_keep() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/quality.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("quality", rel, b"audio");
        lib.fake.rates("alice", "quality", 5);
        lib.pending_track("quality", "alice-music", "Explore", &staged, Some("quality"))
            .await;
        for (rating, write) in [(5, RatingWrite::Confirmed), (2, RatingWrite::Attempt)] {
            record_discovery_rating(&lib.db, "alice", "quality", "quality", Some(rating), write)
                .await
                .unwrap();
        }
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                discovery_promote_threshold: Some(4),
                ..Default::default()
            },
        )
        .await;
        let stub = NavidromeStub::start();
        stub.answer("/rest/search3", &[&search3_body(&[("quality", "Song", 5)])]);
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(stub.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        for pass in 0..2 {
            let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
                .await
                .unwrap();
            assert!(report.tracks.is_empty());
            assert_eq!(report.expirable.contains("quality"), pass == 1);
            assert_eq!(lib.track_status("quality").await, "Pending");
            assert!(staged.exists());
        }
    }

    #[tokio::test]
    async fn a_favorite_after_a_lost_one_star_write_survives_two_syncs_and_expiry() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/favorite.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("favorite", rel, b"audio");
        lib.pending_track(
            "favorite",
            "alice-music",
            "Explore",
            &staged,
            Some("favorite"),
        )
        .await;
        record_discovery_rating(
            &lib.db,
            "alice",
            "favorite",
            "favorite",
            Some(1),
            RatingWrite::Attempt,
        )
        .await
        .unwrap();
        lib.fake.rates("alice", "favorite", 5);
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                discovery_promote_threshold: Some(4),
                ..Default::default()
            },
        )
        .await;
        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[&search3_body(&[("favorite", "Favorite", 5)])],
        );
        let test = Arc::new(TestDiscovery::default());
        test.fail_imports(Failure::new(
            FailureCode::ImportBeetsFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "import unavailable",
        ));
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(stub.client())),
            lib.guard(),
            SyncRuns::default(),
            test.clone() as Arc<dyn DiscoveryEffects>,
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        let later = chrono::Utc::now() + chrono::Duration::days(8);
        for pass in 0..2 {
            let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
                .await
                .unwrap();
            assert!(!report.expirable.contains("favorite"));
            assert_eq!(
                test.imports().len(),
                pass,
                "only a fresh catalog may promote"
            );
            let state: (i64, bool) = sqlx::query_as(
                "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 'favorite'",
            )
            .fetch_one(&lib.db)
            .await
            .unwrap();
            assert_eq!(state, (1, false));
            // Even a stale expiry list from before the external change is harmless.
            let expired = crate::core::discovery::expire_checked_in(
                &lib.db,
                &queue,
                &folder,
                &HashMap::new(),
                later,
                &HashSet::from(["favorite".to_owned()]),
                Some((&guard, 4)),
            )
            .await
            .unwrap();
            assert_eq!(expired, 0);
            assert!(staged.exists());
            assert_eq!(lib.track_status("favorite").await, "Pending");
        }
    }

    #[tokio::test]
    async fn a_shifted_native_page_aborts_sync_before_expiry_can_be_authorized() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/omitted.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("omitted", rel, b"audio");
        lib.fake.rates("alice", "omitted", 5);
        lib.pending_track(
            "omitted",
            "alice-music",
            "Explore",
            &staged,
            Some("omitted"),
        )
        .await;
        let rows: Vec<_> = (0..1000)
            .map(|id| {
                crate::test_navidrome::native_song(
                    &format!("row-{id}"),
                    "Artist",
                    "Song",
                    180.,
                    None,
                )
            })
            .collect();
        let stub = NavidromeStub::start();
        stub.header("/api/song", "X-Total-Count", "1001");
        stub.answer(
            "/api/song",
            &[
                &format!("[{}]", rows.join(",")),
                &format!("[{}]", rows[999]),
            ],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(stub.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        assert!(
            sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
                .await
                .is_err()
        );
        assert_eq!(crate::test_navidrome::song_requests(&stub).len(), 2);
        assert!(staged.exists());
        assert_eq!(lib.track_status("omitted").await, "Pending");
    }

    #[tokio::test]
    async fn expiry_waits_for_unresolved_songs_and_rechecks_late_favorites() {
        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                discovery_promote_threshold: Some(3),
                ..Default::default()
            },
        )
        .await;
        let (guard, queue) = (lib.guard(), queue());
        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        let mut expirable = HashSet::new();
        for (id, song, rating) in [
            ("new-favorite", Some("new-favorite"), 5),
            ("new-threshold", Some("new-threshold"), 3),
            ("local-score", Some("local-score"), 3),
            ("unindexed", None, 0),
            ("not-found", Some("not-found"), 0),
            ("unrated", Some("unrated"), 0),
        ] {
            let rel = format!("alice/Discovery/Explore/{id}.flac");
            let path = lib.root.join("music").join(&rel);
            lib.song(id, &rel, b"audio");
            lib.fake.rates("alice", id, rating);
            lib.pending_track(id, "alice-music", "Explore", &path, song)
                .await;
            expirable.insert(id.to_string());
        }
        sqlx::query("UPDATE discovery_tracks SET rating = 3 WHERE id = 'local-score'")
            .execute(&lib.db)
            .await
            .unwrap();
        lib.fake.unsee("alice", "not-found");
        let later = chrono::Utc::now() + chrono::Duration::days(8);
        let expired = crate::core::discovery::expire_checked_in(
            &lib.db,
            &queue,
            &folder,
            &HashMap::new(),
            later,
            &expirable,
            Some((&guard, 4)),
        )
        .await;
        assert_eq!(expired, Ok(2));
        for id in ["new-favorite", "new-threshold", "unindexed", "not-found"] {
            assert_eq!(lib.track_status(id).await, "Pending");
        }
        assert_eq!(lib.track_status("local-score").await, "Removed");
        assert_eq!(lib.track_status("unrated").await, "Removed");
    }

    #[tokio::test]
    async fn expiry_defers_when_the_listener_has_just_enabled_external_ratings() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Balanced/late-sync.flac";
        let path = lib.root.join("music").join(rel);
        lib.song("late-sync", rel, b"audio");
        lib.fake.rates("alice", "late-sync", 5);
        lib.pending_track(
            "late-sync",
            "alice-music",
            "Balanced",
            &path,
            Some("late-sync"),
        )
        .await;
        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;
        let expired = crate::core::discovery::expire_checked_in(
            &lib.db,
            &queue(),
            &folder,
            &HashMap::new(),
            chrono::Utc::now() + chrono::Duration::days(8),
            &HashSet::from(["late-sync".to_owned()]),
            None,
        )
        .await;
        assert_eq!(expired, Ok(0));
        assert!(path.exists());
        assert_eq!(lib.track_status("late-sync").await, "Pending");
    }

    #[tokio::test]
    async fn expiry_after_a_sync_takes_no_track_the_owner_rated_to_keep() {
        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;
        let explore = lib.root.join("music/alice/Discovery/Explore");
        std::fs::create_dir_all(&explore).unwrap();
        let (kept, gone, low, untold) = (
            explore.join("03.flac"),
            explore.join("04.flac"),
            explore.join("05.flac"),
            explore.join("06.flac"),
        );
        // Sizes other than the unreadable song's, so only t4 may be that song.
        std::fs::write(&kept, b"kept audio").unwrap();
        lib.song("s7", "alice/Discovery/Explore/05.flac", b"other audio");
        lib.fake.rates("alice", "s7", 2);
        std::fs::write(&untold, b"audio").unwrap();
        // t1 rated 5, its rating recheck fails; t2 rated 5, its file is gone; t3 rated 2; t4 has no
        // song id, and the 5-star song of its size cannot be read.
        for (id, path, song) in [
            ("t1", &kept, Some("s5")),
            ("t2", &gone, Some("s6")),
            ("t3", &low, Some("s7")),
            ("t4", &untold, None),
        ] {
            lib.pending_track(id, "alice-music", "Explore", path, song)
                .await;
        }
        let mut body: serde_json::Value = serde_json::from_str(&search3_body(&[
            ("s5", "O Holy Night", 5),
            ("s6", "Silent Night", 5),
            ("s7", "Away in a Manger", 2),
            ("s8", "The Holly and the Ivy", 5),
        ]))
        .unwrap();
        body["subsonic-response"]["searchResult3"]["song"][3]["size"] = serde_json::json!(5);
        let navi = NavidromeStub::start();
        navi.answer("/rest/search3", &[&body.to_string()]);
        lib.fake.unreadable("alice", || {
            NavidromeLookupError::Client(NavidromeError::CircuitOpen)
        });
        let test = Arc::new(TestDiscovery::default());
        test.fail_imports(Failure::new(
            FailureCode::ImportBeetsFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "beets stopped",
        ));
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            test.clone() as Arc<dyn DiscoveryEffects>,
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(
            report.expirable,
            HashSet::from(["t2".to_string(), "t3".to_string()])
        );

        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        let later = chrono::Utc::now() + chrono::Duration::days(8);
        lib.fake.readable("alice");
        let expired = crate::core::discovery::expire_checked_in(
            &lib.db,
            &queue,
            &folder,
            &HashMap::new(),
            later,
            &report.expirable,
            Some((&guard, 4)),
        )
        .await;
        assert_eq!(expired, Ok(2));
        for (id, status) in [
            ("t1", "Pending"),
            ("t2", "Removed"),
            ("t3", "Removed"),
            ("t4", "Pending"),
        ] {
            assert_eq!(lib.track_status(id).await, status, "{id}");
        }
        assert!(kept.exists() && untold.exists() && !low.exists());
    }

    #[tokio::test]
    async fn a_second_sync_for_the_same_user_is_refused_while_one_runs() {
        let lib = Library::new().await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/search3", &[&search3_body(&[])]);
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let held = runs.claim(&lib.alice()).unwrap();
        assert_eq!(
            sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
                .await
                .unwrap_err(),
            sync_running()
        );
        assert!(
            navi.asked().is_empty(),
            "nothing is read while another sync runs"
        );
        drop(held);
        assert!(
            sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
                .await
                .is_ok()
        );
        let f = sync_running();
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::AlreadyRunning,
                Stage::Input,
                RetryAdvice::SameSourceLater,
                "A rating sync is already running for this account"
            )
        );
    }

    #[tokio::test]
    async fn a_user_without_navidrome_cannot_sync() {
        let lib = Library::new().await;
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Err(|| NavidromeLookupError::NotLinked)),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let f = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.stage, f.message.as_str()),
            (
                FailureCode::NavidromeNotLinked,
                Stage::LibraryCheck,
                "Navidrome not configured for user"
            )
        );
    }

    #[tokio::test]
    async fn rating_sync_skips_soulbeet_originated_ratings_but_acts_on_external_ratings() {
        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                auto_delete_enabled: Some(true),
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;
        let explore = lib.root.join("music/alice/Discovery/Explore");
        std::fs::create_dir_all(&explore).unwrap();
        let make = |name: &str| {
            let p = explore.join(name);
            std::fs::write(&p, b"audio").unwrap();
            p
        };
        let (p1, p2, p3, p4, p5) = (
            make("01.flac"),
            make("02.flac"),
            make("03.flac"),
            make("04.flac"),
            make("05.flac"),
        );
        for (id, name, rating) in [
            ("s7", "03.flac", 5),
            ("s8", "04.flac", 1),
            ("s9", "05.flac", 5),
        ] {
            lib.song(id, &format!("alice/Discovery/Explore/{name}"), b"audio");
            lib.fake.rates("alice", id, rating);
        }
        // t1: rated 5 in Soulbeet -> skip promote.
        // t2: rated 1 in Soulbeet -> skip drop AND skip auto-delete.
        // t3: rating NULL (rated 5 externally) -> promote.
        // t4: rated 3 in Soulbeet, changed externally to 1 -> remove from discovery.
        // t5: rated 2 in Soulbeet, changed externally to 5 -> promote.
        for (id, path, song, stored_rating) in [
            ("t1", &p1, "s5", Some(5i64)),
            ("t2", &p2, "s6", Some(1i64)),
            ("t3", &p3, "s7", None),
            ("t4", &p4, "s8", Some(3i64)),
            ("t5", &p5, "s9", Some(2i64)),
        ] {
            lib.pending_track(id, "alice-music", "Explore", path, Some(song))
                .await;
            if let Some(r) = stored_rating {
                sqlx::query("UPDATE discovery_tracks SET rating = ? WHERE id = ?")
                    .bind(r)
                    .bind(id)
                    .execute(&lib.db)
                    .await
                    .unwrap();
            }
        }
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[
                ("s5", "Soulbeet Five", 5),
                ("s6", "Soulbeet One", 1),
                ("s7", "External Five", 5),
                ("s8", "External One After Three", 1),
                ("s9", "External Five After Two", 5),
            ])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(
            acts(&report.tracks),
            vec![
                ("s8", SyncAction::RemoveFromDiscovery, None),
                ("s7", SyncAction::Promote, None),
                ("s9", SyncAction::Promote, None),
            ]
        );
        assert_eq!(lib.track_status("t1").await, "Pending");
        assert_eq!(lib.track_status("t2").await, "Pending");
        assert_eq!(lib.track_status("t3").await, "Promoted");
        assert_eq!(lib.track_status("t4").await, "Removed");
        assert_eq!(lib.track_status("t5").await, "Promoted");
        assert!(p1.exists() && p2.exists() && !p4.exists());
    }

    #[tokio::test]
    async fn rating_sync_skips_discovery_when_external_sync_disabled_but_keeps_library_auto_delete()
    {
        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                auto_delete_enabled: Some(true),
                external_rating_sync_enabled: Some(false),
                ..Default::default()
            },
        )
        .await;
        let explore = lib.root.join("music/alice/Discovery/Explore");
        std::fs::create_dir_all(&explore).unwrap();
        let p_promote = explore.join("01.flac");
        let p_drop_by_id = explore.join("02.flac");
        std::fs::write(&p_promote, b"audio").unwrap();
        std::fs::write(&p_drop_by_id, b"audio").unwrap();
        lib.pending_track("t1", "alice-music", "Explore", &p_promote, Some("s5"))
            .await;
        lib.pending_track("t2", "alice-music", "Explore", &p_drop_by_id, Some("s6"))
            .await;
        // t3 has no song_id stored, so auto_delete_songs can only spot it via guard.check_song.
        let rel_unlinked = "alice/Discovery/Explore/03.flac";
        lib.song("s7", rel_unlinked, b"audio");
        lib.fake.rates("alice", "s7", 1);
        let p_unlinked = lib.root.join("music").join(rel_unlinked);
        lib.pending_track("t3", "alice-music", "Explore", &p_unlinked, None)
            .await;

        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[
                ("s1", "Library Disliked", 1),
                ("s5", "External Five", 5),
                ("s6", "External One", 1),
                ("s7", "Unlinked External One", 1),
            ])],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        // Only the permanent library track s1 is auto-deleted; all pending discovery tracks stay untouched.
        assert!(!report.has_discovery_seed, "a five-star preview cannot start Discovery");
        assert_eq!(acts(&report.tracks), vec![("s1", SyncAction::Delete, None)]);
        assert!(!lib.root.join("music/alice/A/x.flac").exists());
        assert_eq!(lib.track_status("t1").await, "Pending");
        assert_eq!(lib.track_status("t2").await, "Pending");
        assert_eq!(lib.track_status("t3").await, "Pending");
        assert!(p_promote.exists() && p_drop_by_id.exists() && p_unlinked.exists());
    }

    #[tokio::test]
    async fn auto_delete_triggers_navidrome_scan_and_cleans_up_orphaned_sidecars_and_album_folder()
    {
        use crate::test_navidrome::user_body;

        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                auto_delete_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;

        // Place orphaned sidecars (.lrc + cover.jpg) alongside alice/A/x.flac (rated 1 by default).
        let album_dir = lib.root.join("music/alice/A");
        std::fs::write(album_dir.join("x.lrc"), b"[00:01] goodbye").unwrap();
        std::fs::write(album_dir.join("cover.jpg"), b"album-art").unwrap();

        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[("s1", "O Holy Night", 1)])],
        );

        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();

        assert_eq!(report.counts().deleted_tracks, 1);
        assert!(!album_dir.join("x.flac").exists());
        assert!(
            navi.asked().iter().any(|p| p == "/rest/startScan"),
            "1-star auto-delete must trigger a Navidrome scan, asked: {:?}",
            navi.asked()
        );

        // Wait for the spawned forget_queued + prune task to clean up sidecars and empty album dir.
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while album_dir.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("empty album directory with orphaned sidecars should be pruned");

        assert!(!album_dir.join("x.lrc").exists());
        assert!(!album_dir.join("cover.jpg").exists());
        assert!(!album_dir.exists());
    }

    #[tokio::test]
    async fn sync_in_emits_curation_patch_dropped_for_removed_discovery_and_auto_deleted_library() {
        use shared::download::DownloadEvent;
        use shared::events::{CurationPatch, StateDomain};

        let lib = Library::new().await;
        set(
            &lib.db,
            UpdateUserSettings {
                auto_delete_enabled: Some(true),
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await;

        let lib_song_id = format!("s-sync-lib-{}", uuid::Uuid::new_v4());
        let disc_song_id = format!("s-sync-disc-{}", uuid::Uuid::new_v4());
        lib.song(&lib_song_id, "alice/B/sync-del.flac", b"audio-lib");
        lib.fake.rates("alice", &lib_song_id, 1);

        let staged = lib
            .root
            .join("music/alice/Discovery/Explore/sync-drop.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        lib.song(
            &disc_song_id,
            "alice/Discovery/Explore/sync-drop.flac",
            b"audio-disc",
        );
        lib.fake.rates("alice", &disc_song_id, 1);
        lib.pending_track(
            "t-sync-drop",
            "alice-music",
            "Explore",
            &staged,
            Some(&disc_song_id),
        )
        .await;

        let user = UserId::new("alice");
        let sender = crate::globals::get_or_create_user_channel(&user).await;
        let mut rx = sender.subscribe();

        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[
                (&lib_song_id, "Auto Delete Song", 1),
                (&disc_song_id, "Disliked Pending Song", 1),
            ])],
        );

        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(report.counts().deleted_tracks, 1);
        assert_eq!(report.counts().removed_tracks, 1);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(
            events.iter().any(|ev| matches!(
                ev,
                DownloadEvent::DomainChanged {
                    domain: StateDomain::Curation,
                    curation_patch: Some(CurationPatch {
                        song_id,
                        dropped: Some(true),
                        ..
                    }),
                    ..
                } if song_id == &lib_song_id
            )),
            "sync_in must emit CurationPatch(dropped=true) for auto-deleted library track"
        );
        assert!(
            events.iter().any(|ev| matches!(
                ev,
                DownloadEvent::DomainChanged {
                    domain: StateDomain::Curation,
                    curation_patch: Some(CurationPatch {
                        song_id,
                        dropped: Some(true),
                        ..
                    }),
                    ..
                } if song_id == &disc_song_id
            )),
            "sync_in must emit CurationPatch(dropped=true) for removed pending discovery track"
        );
        assert!(events.iter().any(|ev| matches!(
            ev,
            DownloadEvent::DomainChanged {
                domain: StateDomain::Library,
                ..
            }
        )));
    }

    #[tokio::test]
    async fn timed_out_five_star_on_unrated_track_reconciles_to_unrated_and_promotes_external_rating(
    ) {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/unrated_timeout.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("s-unrated", rel, b"audio");
        // Navidrome stays unrated (0) after the timed-out 5-star attempt.
        lib.fake.rates("alice", "s-unrated", 0);
        lib.pending_track(
            "t-unrated",
            "alice-music",
            "Explore",
            &staged,
            Some("s-unrated"),
        )
        .await;
        record_discovery_rating(
            &lib.db,
            "alice",
            "t-unrated",
            "s-unrated",
            Some(5),
            RatingWrite::Attempt,
        )
        .await
        .unwrap();

        let alt: Option<i64> = sqlx::query_scalar(
            "SELECT alternate_rating FROM discovery_rating_origins \
             WHERE folder_id = 'alice-music' AND song_id = 's-unrated'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(alt, Some(0));

        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                discovery_promote_threshold: Some(4),
                ..Default::default()
            },
        )
        .await;

        let stub = NavidromeStub::start();
        stub.header("/api/song", "X-Total-Count", "1");
        let answer_native = |rating: u8| {
            lib.fake.rates("alice", "s-unrated", rating);
            let mut song: serde_json::Value = serde_json::from_str(
                &crate::test_navidrome::native_song("s-unrated", "Band", "Unrated", 180., None),
            )
            .unwrap();
            song["libraryPath"] = serde_json::json!(lib.root.join("music"));
            song["path"] = serde_json::json!(rel);
            song["size"] = serde_json::json!(5);
            song["rating"] = serde_json::json!(rating);
            stub.answer("/api/song", &[&format!("[{song}]")]);
        };
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(stub.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);

        // Sync 1: Navidrome is still 0, so the marker reconciles back to unrated (NULL).
        answer_native(0);
        let report1 = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert!(report1.tracks.is_empty());
        assert!(!report1.expirable.contains("t-unrated"));
        let state: (Option<i64>, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 't-unrated'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(state, (None, false));

        // External 4-star rating (at threshold 4) now promotes immediately instead of staying
        // shadowed by a stale 5-star marker.
        answer_native(4);
        let report2 = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(report2.tracks.len(), 1);
        assert_eq!(report2.tracks[0].action, SyncAction::Promote);
        assert!(report2.tracks[0].failure.is_none());
        assert_eq!(lib.track_status("t-unrated").await, "Promoted");
    }

    #[tokio::test]
    async fn timed_out_clear_on_already_unrated_track_keeps_pending_discovery_rating() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/clear_unrated.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("s-clear", rel, b"audio");
        lib.fake.rates("alice", "s-clear", 0);
        lib.pending_track(
            "t-clear",
            "alice-music",
            "Explore",
            &staged,
            Some("s-clear"),
        )
        .await;
        record_discovery_rating(
            &lib.db,
            "alice",
            "t-clear",
            "s-clear",
            None,
            RatingWrite::Attempt,
        )
        .await
        .unwrap();

        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                discovery_promote_threshold: Some(4),
                ..Default::default()
            },
        )
        .await;

        let stub = NavidromeStub::start();
        stub.header("/api/song", "X-Total-Count", "1");
        let mut song: serde_json::Value = serde_json::from_str(
            &crate::test_navidrome::native_song("s-clear", "Band", "Clear", 180., None),
        )
        .unwrap();
        song["libraryPath"] = serde_json::json!(lib.root.join("music"));
        song["path"] = serde_json::json!(rel);
        song["size"] = serde_json::json!(5);
        song["rating"] = serde_json::json!(0);
        stub.answer("/api/song", &[&format!("[{song}]")]);
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(stub.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);

        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert!(report.tracks.is_empty());
        let state: (Option<i64>, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 't-clear'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(state, (None, false));

        // Unchanged 0 does not prove the timed-out clear request landed; the outstanding
        // pending_discovery_ratings entry must remain intact.
        let outstanding: Option<i64> = sqlx::query_scalar(
            "SELECT outstanding FROM pending_discovery_ratings \
             WHERE folder_id = 'alice-music' AND song_id = 's-clear' AND rating = 0",
        )
        .fetch_optional(&lib.db)
        .await
        .unwrap();
        assert_eq!(outstanding, Some(1));
    }

    #[tokio::test]
    async fn terminal_transitions_prune_rating_origins_without_disturbing_scan_gaps() {
        use crate::core::delete_guard::staging::remove_staged_in;

        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/reused.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("reused-id", rel, b"audio");
        let old = lib
            .pending_track("t-old", "alice-music", "Explore", &staged, Some("reused-id"))
            .await;
        record_discovery_rating(
            &lib.db,
            "alice",
            "t-old",
            "reused-id",
            Some(5),
            RatingWrite::Attempt,
        )
        .await
        .unwrap();

        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        remove_staged_in(&lib.db, &queue(), &old, &folder, StagedOutcome::Expired)
            .await
            .unwrap();

        let origins: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM discovery_rating_origins \
             WHERE folder_id = 'alice-music' AND song_id = 'reused-id'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        let pending_attempts: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pending_discovery_ratings \
             WHERE folder_id = 'alice-music' AND song_id = 'reused-id'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!((origins, pending_attempts), (0, 0));

        // Re-staging a fresh track that reconciles to the same song_id must not inherit stale
        // rating or rating_unconfirmed state.
        lib.song("reused-id", rel, b"audio");
        lib.fake.rates("alice", "reused-id", 5);
        let mut tracks = vec![lib
            .pending_track("t-new", "alice-music", "Explore", &staged, None)
            .await];
        let songs = [SubsonicSong {
            path: Some(rel.to_string()),
            native_library: Some(soulbeet::navidrome::models::NativeSongLibrary {
                id: 1,
                path: lib.record("reused-id").library_path.into(),
            }),
            ..subsonic_song("reused-id", "Reused", Some(5))
        }];
        let guard = lib.guard();
        let found = pending_songs(&guard, &lib.alice(), &songs, &mut tracks, 4)
            .await
            .unwrap();
        assert_eq!(found.found["reused-id"].rating, None);
        let persisted: (Option<i64>, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 't-new'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(persisted, (None, false));
        assert!(matches!(
            pending_action(&songs[0], &found.found, 4),
            Some(PendingAction::Promote(_))
        ));

        // Promoting also prunes the origin row.
        record_discovery_rating(
            &lib.db,
            "alice",
            "t-new",
            "reused-id",
            Some(4),
            RatingWrite::Confirmed,
        )
        .await
        .unwrap();
        DiscoveryTrackRow::update_status_in(
            &lib.db,
            "t-new",
            &shared::navidrome::DiscoveryStatus::Promoted,
        )
        .await
        .unwrap();
        let origins_after_promote: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM discovery_rating_origins \
             WHERE folder_id = 'alice-music' AND song_id = 'reused-id'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(origins_after_promote, 0);

        // An active scan-gap track (song_id IS NULL) in the same folder prevents pruning or
        // sweeping until its song_id is restored.
        let gap_rel = "alice/Discovery/Explore/gap.flac";
        let gap_staged = lib.root.join("music").join(gap_rel);
        lib.song("gap-id", gap_rel, b"audio");
        lib.pending_track("t-gap", "alice-music", "Explore", &gap_staged, None)
            .await;
        sqlx::query(
            "INSERT INTO discovery_rating_origins \
                (folder_id, song_id, rating, unconfirmed, alternate_rating) \
             VALUES ('alice-music', 'gap-id', 5, 0, NULL), \
                    ('alice-music', 'orphan-id', 3, 0, NULL)",
        )
        .execute(&lib.db)
        .await
        .unwrap();
        assert_eq!(
            DiscoveryTrackRow::prune_discovery_rating_origin_in(
                &lib.db,
                "alice-music",
                "orphan-id"
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            DiscoveryTrackRow::sweep_orphan_discovery_rating_origins_in(&lib.db, "alice-music")
                .await
                .unwrap(),
            0
        );

        // Once the scan-gap track gets its song_id back, sweeping cleans only the orphan.
        DiscoveryTrackRow::update_song_id_in(&lib.db, "t-gap", "gap-id")
            .await
            .unwrap();
        assert_eq!(
            DiscoveryTrackRow::sweep_orphan_discovery_rating_origins_in(&lib.db, "alice-music")
                .await
                .unwrap(),
            1
        );
        let remaining: Vec<String> = sqlx::query_scalar(
            "SELECT song_id FROM discovery_rating_origins WHERE folder_id = 'alice-music'",
        )
        .fetch_all(&lib.db)
        .await
        .unwrap();
        assert_eq!(remaining, vec!["gap-id".to_string()]);
    }

    #[tokio::test]
    async fn mcp_clear_rating_on_pending_discovery_track_clears_marker_so_external_five_star_promotes(
    ) {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/mcp_clear.flac";
        let staged = lib.root.join("music").join(rel);
        lib.song("s-mcp", rel, b"audio");
        lib.fake.rates("alice", "s-mcp", 5);
        lib.pending_track("t-mcp", "alice-music", "Explore", &staged, Some("s-mcp"))
            .await;
        record_discovery_rating(
            &lib.db,
            "alice",
            "t-mcp",
            "s-mcp",
            Some(5),
            RatingWrite::Confirmed,
        )
        .await
        .unwrap();

        set(
            &lib.db,
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                discovery_promote_threshold: Some(4),
                ..Default::default()
            },
        )
        .await;

        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getSong",
            &[&song_body("s-mcp", "MCP Clear", Some(5), false)],
        );
        let (of, guard, runs, discovery, queue) = (
            NavidromeFor(Ok(navi.client())),
            lib.guard(),
            SyncRuns::default(),
            effects(),
            queue(),
        );

        // Clearing via MCP ratings::rate(..., 0) must clear discovery_tracks.rating and
        // discovery_rating_origins.rating so the track is no longer shadowed by the old 5-star.
        let cleared = rate(
            &guard,
            &navi.client(),
            &lib.alice(),
            &Target::Song("s-mcp".into()),
            0,
        )
        .await
        .unwrap();
        assert_eq!(cleared.previous_rating, Some(5));
        assert_eq!(navi.posted("/rest/setRating"), vec!["id=s-mcp&rating=0"]);

        let track_state: (Option<i64>, bool) = sqlx::query_as(
            "SELECT rating, rating_unconfirmed FROM discovery_tracks WHERE id = 't-mcp'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(track_state, (None, false));
        let origin_state: (Option<i64>, bool) = sqlx::query_as(
            "SELECT rating, unconfirmed FROM discovery_rating_origins \
             WHERE folder_id = 'alice-music' AND song_id = 's-mcp'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(origin_state, (None, false));
        let pending_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pending_discovery_ratings \
             WHERE folder_id = 'alice-music' AND song_id = 's-mcp'",
        )
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(pending_count, 0);

        // Subsequent external 5-star rating in Navidrome now promotes the pending track.
        lib.fake.rates("alice", "s-mcp", 5);
        navi.answer(
            "/rest/search3",
            &[&search3_body(&[("s-mcp", "MCP Clear", 5)])],
        );
        let deps = deps(&lib, &of, &guard, &queue, &discovery, &runs);
        let report = sync_in(&deps, &test_ctx("alice"), AutoDeletePermit::Allowed)
            .await
            .unwrap();
        assert_eq!(report.tracks.len(), 1);
        assert_eq!(report.tracks[0].action, SyncAction::Promote);
        assert!(report.tracks[0].failure.is_none());
        assert_eq!(lib.track_status("t-mcp").await, "Promoted");
    }
}
