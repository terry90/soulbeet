//! Replacing existing covers and lyrics, only from a review of the exact files.
//!
//! A review stays on the server with each file's path and identity. It belongs to one listener and
//! one kind of caller, names its scope by its files, expires, and works once. Every rule is
//! checked again per file right before the swap, for every caller alike.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_care::{
    CareAsset, ReplacementFile, ReplacementReview, ReplacementReviewRequest, MAX_REPLACEMENT_REVIEW,
};
use soulbeet::navidrome::models::NativeSong;
use tracing::{info, warn};

use super::audit::resolve_song_path;
use super::extras::{look_up_cover, look_up_lyrics, ExtrasFetcher, FetchedArt};
use super::{find_sidecars, is_under_discovery_root};
use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::quota::deleting_app_in;
use crate::core::delete_guard::unlink::{replace_if_same, FileId, ReplaceError};
use crate::core::delete_guard::{paths, rules, Guard, Origin};
use crate::core::folders::owned_in;
use crate::core::index::NavidromeOf;
use crate::core::library::navidrome_for;
use crate::folder_policy::{canonical_folder_path, PolicyFolder, PolicyRows};
use crate::import_queue::ImportQueue;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::navidrome_library::NavidromeLibraryRow;

/// How long a review can be confirmed.
pub(crate) const REVIEW_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// Reviews held at once, one per listener and caller.
const MAX_PENDING_REVIEWS: usize = 64;

/// An existing file as its review saw it.
#[derive(Debug, Clone)]
pub(crate) struct ReviewedFile {
    pub shown: ReplacementFile,
    /// The song's canonical file and the listener's folder that held it.
    audio: PathBuf,
    folder: PathBuf,
    path: PathBuf,
    identity: FileId,
}

struct Review {
    id: String,
    user: UserId,
    origin: Origin,
    files: Vec<ReviewedFile>,
    expires: Instant,
}

static REVIEWS: LazyLock<Mutex<VecDeque<Review>>> = LazyLock::new(Default::default);

/// A newer review of the same listener and caller takes the place of the older one.
fn store(user: UserId, origin: Origin, files: Vec<ReviewedFile>, now: Instant) -> Option<String> {
    let mut reviews = REVIEWS.lock().unwrap_or_else(|e| e.into_inner());
    reviews.retain(|r| r.expires > now && !(r.user == user && r.origin == origin));
    if files.is_empty() {
        return None;
    }
    if reviews.len() >= MAX_PENDING_REVIEWS {
        reviews.pop_front();
    }
    let id = uuid::Uuid::new_v4().to_string();
    reviews.push_back(Review {
        id: id.clone(),
        user,
        origin,
        files,
        expires: now + REVIEW_LIFETIME,
    });
    Some(id)
}

/// Hands out the files `picked` names (None: every file of the review) and drops the review, so
/// it works once. Anything that does not match leaves the review as it was.
pub(crate) fn take(
    user: &UserId,
    origin: &Origin,
    review_id: &str,
    picked: Option<&[String]>,
    now: Instant,
) -> Result<Vec<ReviewedFile>, Failure> {
    let mut reviews = REVIEWS.lock().unwrap_or_else(|e| e.into_inner());
    let index = reviews
        .iter()
        .position(|r| {
            r.id == review_id && &r.user == user && &r.origin == origin && r.expires > now
        })
        .ok_or_else(review_gone)?;
    let Some(picked) = picked else {
        return Ok(reviews.remove(index).map(|r| r.files).unwrap_or_default());
    };
    let ids: HashSet<&str> = picked.iter().map(String::as_str).collect();
    let is_picked = |f: &ReviewedFile| ids.contains(f.shown.file_id.as_str());
    let known = reviews[index].files.iter().filter(|f| is_picked(f)).count();
    if ids.is_empty() || ids.len() != picked.len() || known != ids.len() {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Choose files from the review to replace",
        ));
    }
    let files = reviews.remove(index).map(|r| r.files).unwrap_or_default();
    Ok(files.into_iter().filter(is_picked).collect())
}

pub(crate) fn review_gone() -> Failure {
    Failure::new(
        FailureCode::DeleteChangedSincePreview,
        Stage::Retag,
        RetryAdvice::NotRetryable,
        "This review is no longer valid. Review the files again before replacing them.",
    )
}

/// Lists the existing covers and lyrics in the listener's folders, or in one of them. Reads only.
pub(crate) async fn review_library_in(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    req: &ReplacementReviewRequest,
) -> Result<ReplacementReview, Failure> {
    let folder_id = (req.folder_id.as_deref())
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let only = match folder_id {
        Some(id) => {
            let folder = owned_in(guard.db, ctx, id).await?;
            Some(canonical_folder_path(Path::new(&folder.path)).map_err(|_| {
                Failure::new(
                    FailureCode::DeletePathUnresolved,
                    Stage::LibraryCheck,
                    RetryAdvice::SameSourceLater,
                    "This folder cannot be read right now",
                )
            })?)
        }
        None => None,
    };
    let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck).await?;
    let songs = navi
        .all_songs()
        .await
        .map_err(|e| e.failure(Stage::LibraryCheck, e.to_string()))?
        .songs;
    let hidden =
        crate::core::catalog::load_recently_deleted_song_ids(Some(guard.db), &ctx.user_id).await;
    let learned = NavidromeLibraryRow::all_in(guard.db)
        .await
        .map_err(|e| database_failure(Stage::LibraryCheck, e))?;
    let scope = Scope::load(guard, ctx).await?;
    let music_path = guard.music_path.map(Path::to_path_buf);
    let (artwork, lyrics) = (req.artwork, req.lyrics);
    let files = tokio::task::spawn_blocking(move || {
        let mut roots = HashMap::new();
        let located = songs
            .into_iter()
            .filter(|song| !song.missing && !hidden.contains(&song.id))
            .filter_map(|song| {
                let path = resolve_song_path(&song, music_path.as_deref(), &learned, &mut roots)?;
                let audio = std::fs::canonicalize(&path).ok()?;
                // As paths::local_file_in asks before the swap: no link, and Navidrome's size.
                if audio != path || std::fs::metadata(&audio).ok()?.len() != song.size {
                    return None;
                }
                let folder = scope.folder_of(&song, &audio).ok()?;
                (only.as_ref().is_none_or(|only| *only == folder)).then_some((song, audio, folder))
            });
        existing_files(located, artwork, lyrics)
    })
    .await
    .map_err(|e| interrupted(&e))?;
    issue(ctx, Origin::Ui, files, artwork || lyrics)
}

/// As review_library_in for `song_ids` alone. Songs the listener may not change are left out.
pub(crate) async fn review_songs_in(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    origin: Origin,
    song_ids: &[String],
    artwork: bool,
    lyrics: bool,
) -> Result<ReplacementReview, Failure> {
    let scope = Scope::load(guard, ctx).await?;
    let mut located = Vec::new();
    for id in song_ids {
        if let Ok(found) = scope.locate(guard, ctx, id).await {
            located.push(found);
        }
    }
    let files =
        tokio::task::spawn_blocking(move || existing_files(located.into_iter(), artwork, lyrics))
            .await
            .map_err(|e| interrupted(&e))?;
    issue(ctx, origin, files, artwork || lyrics)
}

fn issue(
    ctx: &UserCtx,
    origin: Origin,
    mut files: Vec<ReviewedFile>,
    asked: bool,
) -> Result<ReplacementReview, Failure> {
    if !asked {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Choose covers or lyrics to review",
        ));
    }
    let total = files.len();
    files.truncate(MAX_REPLACEMENT_REVIEW);
    let shown = files.iter().map(|f| f.shown.clone()).collect();
    Ok(ReplacementReview {
        review_id: store(ctx.id(), origin, files, Instant::now()),
        expires_in_secs: REVIEW_LIFETIME.as_secs(),
        files: shown,
        total,
    })
}

fn interrupted(e: &tokio::task::JoinError) -> Failure {
    Failure::new(
        FailureCode::SettingsUnreadable,
        Stage::LibraryCheck,
        RetryAdvice::SameSourceLater,
        format!("Reading the library folders was interrupted: {e}"),
    )
}

/// What decides whether a listener may change the files beside a song, read once.
struct Scope {
    user: UserId,
    folders: Vec<PolicyFolder>,
    pending_songs: HashSet<String>,
    pending_files: HashSet<PathBuf>,
}

impl Scope {
    async fn load(guard: &Guard<'_>, ctx: &UserCtx) -> Result<Scope, Failure> {
        let (folders, _) = PolicyRows::load_in(guard.db)
            .await
            .map_err(|e| database_failure(Stage::Retag, e))?
            .inputs();
        let pending = DiscoveryTrackRow::pending_for_user_in(guard.db, &ctx.user_id)
            .await
            .map_err(|e| database_failure(Stage::Retag, e))?;
        let mut pending_files = HashSet::new();
        for track in &pending {
            if let Ok(path) = tokio::fs::canonicalize(&track.path).await {
                pending_files.insert(path);
            }
        }
        Ok(Scope {
            user: ctx.id(),
            folders,
            pending_songs: pending.into_iter().filter_map(|t| t.song_id).collect(),
            pending_files,
        })
    }

    /// The listener's own folder holding the canonical file `audio` of `song`.
    fn folder_of(&self, song: &NativeSong, audio: &Path) -> Result<PathBuf, Failure> {
        rules::audio_file(audio)?;
        let folder = rules::owning_folders(audio, &self.folders, &self.user)?;
        if self.pending_songs.contains(&song.id)
            || self.pending_files.contains(audio)
            || is_under_discovery_root(audio, folder)
        {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Retag,
                RetryAdvice::NotRetryable,
                "A discovery track's files are not replaced",
            ));
        }
        Ok(folder.to_path_buf())
    }

    /// The song as this listener reads it now, its file and their folder holding it.
    async fn locate(
        &self,
        guard: &Guard<'_>,
        ctx: &UserCtx,
        song_id: &str,
    ) -> Result<(NativeSong, PathBuf, PathBuf), Replaced> {
        let song = guard
            .read_song(&ctx.id(), song_id)
            .await
            .map_err(|e| Replaced::Failed(e.message))?
            .ok_or(Replaced::Changed)?;
        let (audio, _) = paths::local_file_in(guard.db, &song, guard.music_path)
            .await
            .map_err(|_| Replaced::Changed)?;
        let folder = self
            .folder_of(&song, &audio)
            .map_err(|_| Replaced::Changed)?;
        Ok((song, audio, folder))
    }
}

/// The covers, one per album folder, then the lyrics, each sorted as the listener reads them.
/// A symbolic link is never offered.
fn existing_files(
    songs: impl Iterator<Item = (NativeSong, PathBuf, PathBuf)>,
    artwork: bool,
    lyrics: bool,
) -> Vec<ReviewedFile> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut covers = Vec::new();
    let mut texts = Vec::new();
    for (song, audio, folder) in songs {
        let Some(dir) = audio.parent() else { continue };
        let sidecars = find_sidecars(&audio);
        // One cover beside loose songs in the folder root would stand for all of them.
        if artwork && dir != folder && seen.insert(dir.to_path_buf()) {
            let cover = (sidecars.album_art.iter())
                .filter_map(|path| Some((path, regular_file(path)?)))
                .min_by_key(|(path, _)| cover_rank(path));
            if let Some((path, identity)) = cover {
                let artist = if song.album_artist.trim().is_empty() {
                    &song.artist
                } else {
                    &song.album_artist
                };
                covers.push(ReviewedFile {
                    shown: shown(CareAsset::Artwork, &song, &song.album, artist, path),
                    audio: audio.clone(),
                    folder: folder.clone(),
                    path: path.clone(),
                    identity,
                });
            }
        }
        if lyrics {
            let text = (sidecars.track_files.iter())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lrc"))
                })
                .find_map(|path| Some((path, regular_file(path)?)));
            if let Some((path, identity)) = text.filter(|(path, _)| seen.insert(path.to_path_buf()))
            {
                texts.push(ReviewedFile {
                    shown: shown(CareAsset::Lyrics, &song, &song.title, &song.artist, path),
                    audio: audio.clone(),
                    folder,
                    path: path.clone(),
                    identity,
                });
            }
        }
    }
    let by_name = |f: &ReviewedFile| {
        (
            f.shown.artist.to_lowercase(),
            f.shown.album.to_lowercase(),
            f.shown.title.to_lowercase(),
            f.path.clone(),
        )
    };
    covers.sort_by_cached_key(by_name);
    texts.sort_by_cached_key(by_name);
    covers.append(&mut texts);
    for (i, file) in covers.iter_mut().enumerate() {
        file.shown.file_id = i.to_string();
    }
    covers
}

fn shown(
    asset: CareAsset,
    song: &NativeSong,
    title: &str,
    artist: &str,
    path: &Path,
) -> ReplacementFile {
    ReplacementFile {
        file_id: String::new(),
        asset,
        song_id: song.id.clone(),
        title: title.to_string(),
        artist: artist.to_string(),
        album: song.album.clone(),
        file_name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    }
}

fn regular_file(path: &Path) -> Option<FileId> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.is_file().then(|| FileId::of(&meta))
}

/// The cover Navidrome shows when an album folder holds several (its default CoverArtPriority).
fn cover_rank(path: &Path) -> (usize, PathBuf) {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let rank = ["cover", "folder", "front", "album", "artwork"]
        .iter()
        .position(|name| *name == stem)
        .unwrap_or(usize::MAX);
    (rank, path.to_path_buf())
}

/// What happened to one reviewed file. Only Written changed anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Replaced {
    Written,
    /// Nothing was found online.
    NotFound,
    /// The file, its song or the right to change it is no longer what was reviewed.
    Changed,
    Failed(String),
}

/// The rules for `file` as they stand now: the song still reads for this listener from the same
/// file in the same folder of theirs, a connected app still may manage files, and the reviewed
/// file is still the one at its path.
async fn still_allowed(
    guard: &Guard<'_>,
    ctx: &UserCtx,
    origin: &Origin,
    file: &ReviewedFile,
) -> Result<NativeSong, Replaced> {
    if let Origin::Mcp { grant_id } = origin {
        let mut conn = (guard.db.acquire().await).map_err(|e| Replaced::Failed(e.to_string()))?;
        deleting_app_in(&mut conn, &ctx.id(), grant_id)
            .await
            .map_err(|e| match e.code {
                FailureCode::PermissionNotGranted => Replaced::Changed,
                _ => Replaced::Failed(e.message),
            })?;
    }
    let scope = Scope::load(guard, ctx)
        .await
        .map_err(|e| Replaced::Failed(e.message))?;
    let (song, audio, folder) = scope.locate(guard, ctx, &file.shown.song_id).await?;
    if audio != file.audio
        || folder != file.folder
        || regular_file(&file.path) != Some(file.identity)
    {
        return Err(Replaced::Changed);
    }
    Ok(song)
}

/// Looks for a new cover or lyrics and puts it in the place of the reviewed file. The rules are
/// checked before the lookup and again after it, right before the swap that checks the identity.
pub(crate) async fn replace_one(
    guard: &Guard<'_>,
    queue: &ImportQueue,
    fetcher: &dyn ExtrasFetcher,
    ctx: &UserCtx,
    origin: &Origin,
    file: &ReviewedFile,
) -> Replaced {
    let song = match still_allowed(guard, ctx, origin, file).await {
        Ok(song) => song,
        Err(kept) => return kept,
    };
    let found = match file.shown.asset {
        CareAsset::Artwork => look_up_cover(queue, fetcher, &file.folder, &file.audio, &song)
            .await
            .map(|art| art.map(|FetchedArt { bytes, .. }| bytes)),
        CareAsset::Lyrics => look_up_lyrics(fetcher, &song)
            .await
            .map(|text| text.map(|t| t.content.into_bytes())),
    };
    let bytes = match found {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Replaced::NotFound,
        Err(e) => return Replaced::Failed(e),
    };
    if let Err(kept) = still_allowed(guard, ctx, origin, file).await {
        return kept;
    }
    let (path, identity) = (file.path.clone(), file.identity);
    match tokio::task::spawn_blocking(move || replace_if_same(&path, identity, &bytes)).await {
        Ok(Ok(())) => {
            info!("Replaced {} after a review", file.path.display());
            Replaced::Written
        }
        Ok(Err(ReplaceError::Changed)) => Replaced::Changed,
        Ok(Err(ReplaceError::Unsupported)) => {
            warn!(
                "Kept {}: this storage cannot swap files",
                file.path.display()
            );
            Replaced::Failed("This storage cannot replace a file in one step".into())
        }
        Ok(Err(ReplaceError::Io(e))) => {
            warn!("Could not replace {}: {e}", file.path.display());
            Replaced::Failed(e.to_string())
        }
        Err(e) => Replaced::Failed(e.to_string()),
    }
}
