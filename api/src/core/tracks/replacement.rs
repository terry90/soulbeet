//! Replacing existing covers and lyrics, only from a review of the exact files.
//!
//! A review stays on the server with each file's path and identity. It belongs to one listener and
//! one kind of caller, names its scope by its files, expires, and works once. Every rule is
//! checked again per file right before the swap, for every caller alike.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_care::{
    CareAsset, ReplacementFile, ReplacementReview, ReplacementReviewRequest, MAX_REPLACEMENT_REVIEW,
};
use soulbeet::navidrome::models::NativeSong;
use tokio::sync::Semaphore;
use tracing::{info, warn};

use super::audit::resolve_song_path;
use super::extras::{look_up_cover, look_up_lyrics, text_of, timed, ExtrasFetcher, FetchedArt};
use super::{find_sidecars, is_under_discovery_root};
use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::quota::deleting_app_in;
use crate::core::delete_guard::unlink::{
    can_swap, read_if_same, remove_leftovers, replace_if_same, FileId, ReplaceError,
};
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
/// Folders tried for each storage before it counts as one that can swap files.
const SWAP_TRIES: usize = 5;
/// Side of the picture a review shows, in pixels.
const SMALL_PICTURE: u32 = 160;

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

/// The picture of a cover in the listener's own open review on the web or desktop, small and read
/// from the reviewed file itself. None once the file or the review is no longer the same.
pub(crate) async fn reviewed_picture(
    user: UserId,
    review_id: String,
    file_id: String,
    now: Instant,
) -> Option<(&'static str, Vec<u8>)> {
    let (path, identity) = {
        let reviews = REVIEWS.lock().unwrap_or_else(|e| e.into_inner());
        let review = reviews.iter().find(|r| {
            r.id == review_id && r.user == user && r.origin == Origin::Ui && r.expires > now
        })?;
        let file = (review.files.iter())
            .find(|f| f.shown.file_id == file_id && f.shown.asset == CareAsset::Artwork)?;
        (file.path.clone(), file.identity)
    };
    let read = move || read_if_same(&path, identity);
    in_turn(&PICTURE_PLACES, read, small_picture).await
}

/// A picture takes many times the memory of its file while it is made small.
static PICTURE_PLACES: Semaphore = Semaphore::const_new(3);

/// Reads and shrinks one picture once there is a place. A request that is given up stops at the
/// next wait, and its place is free when the work that runs has ended.
async fn in_turn<T: Send + 'static>(
    places: &'static Semaphore,
    read: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
    shrink: impl FnOnce(Vec<u8>) -> Option<T> + Send + 'static,
) -> Option<T> {
    let place = places.acquire().await.ok()?;
    let (place, bytes) = tokio::task::spawn_blocking(move || (place, read()))
        .await
        .ok()?;
    let bytes = bytes?;
    let shrink = move || {
        let _place = place;
        shrink(bytes)
    };
    tokio::task::spawn_blocking(shrink).await.ok()?
}

/// A small copy of a picture, or the picture itself when it cannot be read here.
fn small_picture(bytes: Vec<u8>) -> Option<(&'static str, Vec<u8>)> {
    use image::ImageFormat::{Avif, Gif, Jpeg, Png, WebP};
    let format = image::guess_format(&bytes).ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
    reader.limits(limits);
    if let Ok(picture) = reader.decode() {
        let small = picture.thumbnail(SMALL_PICTURE, SMALL_PICTURE);
        let (small, kind) = match small.color().has_alpha() {
            true => (small, Png),
            false => (small.to_rgb8().into(), Jpeg),
        };
        let mut out = Cursor::new(Vec::new());
        if small.write_to(&mut out, kind).is_ok() {
            return Some((kind.to_mime_type(), out.into_inner()));
        }
    }
    matches!(format, Avif | Gif | Jpeg | Png | WebP).then(|| (format.to_mime_type(), bytes))
}

type Located = (NativeSong, PathBuf, PathBuf);

/// Every song this listener's Navidrome account reads, with what finds its file.
struct Songs {
    songs: Vec<NativeSong>,
    learned: Vec<NavidromeLibraryRow>,
    music_path: Option<PathBuf>,
}

impl Songs {
    async fn load(
        guard: &Guard<'_>,
        navidrome: &dyn NavidromeOf,
        ctx: &UserCtx,
    ) -> Result<Songs, Failure> {
        let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck).await?;
        let mut songs = navi
            .all_songs()
            .await
            .map_err(|e| e.failure(Stage::LibraryCheck, e.to_string()))?
            .songs;
        let hidden =
            crate::core::catalog::load_recently_deleted_song_ids(Some(guard.db), &ctx.user_id)
                .await;
        songs.retain(|song| !song.missing && !hidden.contains(&song.id));
        let learned = NavidromeLibraryRow::all_in(guard.db)
            .await
            .map_err(|e| database_failure(Stage::LibraryCheck, e))?;
        Ok(Songs {
            songs,
            learned,
            music_path: guard.music_path.map(Path::to_path_buf),
        })
    }

    /// The songs whose file is there, with its path as Navidrome names it and its real one.
    fn on_disk(self) -> Vec<Located> {
        let mut roots = HashMap::new();
        (self.songs.into_iter())
            .filter_map(|song| {
                let music_path = self.music_path.as_deref();
                let path = resolve_song_path(&song, music_path, &self.learned, &mut roots)?;
                let real = std::fs::canonicalize(&path).ok()?;
                Some((song, path, real))
            })
            .collect()
    }
}

/// The folders whose songs all belong to one album. A cover in another one stands for several.
fn single_albums(on_disk: &[Located]) -> HashSet<PathBuf> {
    let mut albums: HashMap<&Path, Option<&str>> = HashMap::new();
    for (song, _, audio) in on_disk {
        let Some(dir) = audio.parent() else { continue };
        let album = match song.album_id.as_str() {
            "" => song.album.as_str(),
            id => id,
        };
        albums
            .entry(dir)
            .and_modify(|known| *known = known.filter(|known| *known == album))
            .or_insert(Some(album));
    }
    (albums.into_iter())
        .filter_map(|(dir, album)| album.map(|_| dir.to_path_buf()))
        .collect()
}

/// Lists the existing covers and lyrics in the listener's folders, or in one of them. Changes none
/// of them, and clears what a crash left beside them.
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
    let songs = Songs::load(guard, navidrome, ctx).await?;
    let scope = Scope::load(guard, ctx).await?;
    let (artwork, lyrics) = (req.artwork, req.lyrics);
    let found = tokio::task::spawn_blocking(move || {
        let on_disk = songs.on_disk();
        let albums = single_albums(&on_disk);
        let located: Vec<Located> = on_disk
            .into_iter()
            .filter_map(|(song, path, audio)| {
                // As paths::local_file_in asks before the swap: no link, and Navidrome's size.
                if audio != path || std::fs::metadata(&audio).ok()?.len() != song.size {
                    return None;
                }
                let folder = scope.folder_of(&song, &audio).ok()?;
                (only.as_ref().is_none_or(|only| *only == folder)).then_some((song, audio, folder))
            })
            .collect();
        Found::among(located, &albums, artwork, lyrics)
    })
    .await
    .map_err(|e| interrupted(&e))?;
    issue(ctx, Origin::Ui, found, req.offset, artwork || lyrics)
}

/// As review_library_in for `song_ids` alone. Songs the listener may not change are left out.
pub(crate) async fn review_songs_in(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    origin: Origin,
    song_ids: &[String],
    artwork: bool,
    lyrics: bool,
) -> Result<ReplacementReview, Failure> {
    let songs = match artwork {
        true => Some(Songs::load(guard, navidrome, ctx).await?),
        false => None,
    };
    let scope = Scope::load(guard, ctx).await?;
    let mut located = Vec::new();
    for id in song_ids {
        if let Ok(found) = scope.locate(guard, ctx, id).await {
            located.push(found);
        }
    }
    let found = tokio::task::spawn_blocking(move || {
        let albums = songs.map(|songs| single_albums(&songs.on_disk()));
        Found::among(located, &albums.unwrap_or_default(), artwork, lyrics)
    })
    .await
    .map_err(|e| interrupted(&e))?;
    issue(ctx, origin, found, 0, artwork || lyrics)
}

/// What a review found, before it is handed out.
struct Found {
    files: Vec<ReviewedFile>,
    unsupported: usize,
}

impl Found {
    fn among(
        located: Vec<Located>,
        albums: &HashSet<PathBuf>,
        artwork: bool,
        lyrics: bool,
    ) -> Found {
        let mut seen = HashSet::new();
        for (_, audio, folder) in &located {
            if let Some(dir) = audio.parent().filter(|dir| seen.insert(dir.to_path_buf())) {
                remove_leftovers(folder, dir, SystemTime::now());
            }
        }
        let files = existing_files(located, albums, artwork, lyrics);
        Found::on_storage_that_swaps(files, can_swap)
    }

    /// Leaves out the files on storage that cannot swap two files in one step. A storage where that
    /// cannot be found out is tried again by each replacement.
    fn on_storage_that_swaps(
        mut files: Vec<ReviewedFile>,
        can_swap: impl Fn(&Path) -> Option<bool>,
    ) -> Found {
        let mut folders: HashMap<u64, Vec<&Path>> = HashMap::new();
        for file in &files {
            let tries = folders.entry(file.identity.device()).or_default();
            if let Some(dir) = file.path.parent() {
                if tries.len() < SWAP_TRIES && !tries.contains(&dir) {
                    tries.push(dir);
                }
            }
        }
        let refusing: HashSet<u64> = (folders.into_iter())
            .filter(|(_, dirs)| dirs.iter().find_map(|dir| can_swap(dir)) == Some(false))
            .map(|(device, _)| device)
            .collect();
        let all = files.len();
        files.retain(|file| !refusing.contains(&file.identity.device()));
        Found {
            unsupported: all - files.len(),
            files,
        }
    }
}

fn issue(
    ctx: &UserCtx,
    origin: Origin,
    found: Found,
    offset: usize,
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
    let Found {
        mut files,
        unsupported,
    } = found;
    let total = files.len();
    let offset = if offset < total { offset } else { 0 };
    files.drain(..offset);
    files.truncate(MAX_REPLACEMENT_REVIEW);
    let shown = files.iter().map(|f| f.shown.clone()).collect();
    Ok(ReplacementReview {
        review_id: store(ctx.id(), origin, files, Instant::now()),
        expires_in_secs: REVIEW_LIFETIME.as_secs(),
        files: shown,
        total,
        offset,
        unsupported,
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
    ) -> Result<Located, Replaced> {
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

/// The covers, one per folder of `albums`, then the lyrics, each sorted as the listener reads them.
/// A symbolic link is never offered.
fn existing_files(
    songs: Vec<Located>,
    albums: &HashSet<PathBuf>,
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
        let one_album = dir != folder && albums.contains(dir);
        if artwork && one_album && seen.insert(dir.to_path_buf()) {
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
    tell_apart(&mut covers);
    for (i, file) in covers.iter_mut().enumerate() {
        file.shown.file_id = i.to_string();
    }
    covers
}

/// Gives files that read the same a place: the album of lyrics if that is enough, else the end of
/// their path, as long as it takes. A cover is told by its folder.
fn tell_apart(files: &mut [ReviewedFile]) {
    let mut alike: HashMap<(bool, String, String), Vec<usize>> = HashMap::new();
    for (i, file) in files.iter().enumerate() {
        let ReplacementFile {
            asset,
            title,
            artist,
            ..
        } = &file.shown;
        let reads = (
            *asset == CareAsset::Artwork,
            title.trim().to_lowercase(),
            artist.trim().to_lowercase(),
        );
        alike.entry(reads).or_default().push(i);
    }
    for ((is_cover, ..), group) in alike.into_iter().filter(|(_, group)| group.len() > 1) {
        let paths = || {
            group.iter().map(|i| {
                let file = &files[*i];
                let path = match is_cover {
                    true => file.path.parent().unwrap_or(&file.path),
                    false => &file.path,
                };
                let above = file.folder.parent().unwrap_or(&file.folder);
                path.strip_prefix(above).unwrap_or(path)
            })
        };
        let differ = |places: &[String]| {
            let known: HashSet<String> = places.iter().map(|p| p.to_lowercase()).collect();
            known.len() == places.len() && !known.contains("")
        };
        let longest = paths().map(|p| p.iter().count()).max().unwrap_or(1);
        let ends = (1..=longest).map(|n| paths().map(|path| end_of(path, n)).collect());
        let mut tries: Vec<Vec<String>> = ends.collect();
        if !is_cover {
            let albums = group.iter().map(|i| files[*i].shown.album.clone());
            tries.insert(0, albums.collect());
        }
        let chosen = tries.iter().position(|places| differ(places));
        let places = tries.swap_remove(chosen.unwrap_or(tries.len() - 1));
        for (i, place) in group.into_iter().zip(places) {
            files[i].shown.place = Some(place);
        }
    }
}

/// The last `parts` parts of `path`.
fn end_of(path: &Path, parts: usize) -> String {
    let skip = path.iter().count().saturating_sub(parts);
    let end: PathBuf = path.iter().skip(skip).collect();
    end.to_string_lossy().into_owned()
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
        place: None,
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
    /// What was found is no better than the file.
    NoBetter,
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
        CareAsset::Artwork => look_up_cover(queue, fetcher, &file.folder, &file.audio, &song, true)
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
    let (path, identity, asset) = (file.path.clone(), file.identity, file.shown.asset);
    let swapped = tokio::task::spawn_blocking(move || {
        let old = read_if_same(&path, identity).ok_or(ReplaceError::Changed)?;
        match is_better(asset, &bytes, &old) {
            true => replace_if_same(&path, identity, &bytes).map(|()| true),
            false => Ok(false),
        }
    });
    match swapped.await {
        Ok(Ok(true)) => {
            info!("Replaced {} after a review", file.path.display());
            Replaced::Written
        }
        Ok(Ok(false)) => Replaced::NoBetter,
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

/// Whether `new` may take the place of `old`: a picture with at least as many pixels, or lyrics
/// with times for at least four fifths of the lines and words, and not the same again.
fn is_better(asset: CareAsset, new: &[u8], old: &[u8]) -> bool {
    match asset {
        CareAsset::Artwork => {
            new != old
                && match (pixels(new), pixels(old)) {
                    (Some(new), Some(old)) => new > 0 && new >= old,
                    _ => false,
                }
        }
        CareAsset::Lyrics => {
            let (Some(new), Some(old)) = (text_of(new), text_of(old)) else {
                return false;
            };
            let (new, old) = (new.trim(), old.trim());
            !new.is_empty()
                && new != old
                && (timed(new).iter().zip(timed(old))).all(|(new, old)| 5 * new >= 4 * old)
        }
    }
}

/// The pixels of a picture, 0 for text such as a saved error page in any encoding and for a file
/// that is empty or only zeros. None: anything else, which may be a picture whose size cannot be
/// read here.
fn pixels(bytes: &[u8]) -> Option<u64> {
    let text = |b: &u8| !b.is_ascii_control() || b"\t\r\n".contains(b);
    let size = match image::guess_format(bytes) {
        Err(_) if bytes.iter().all(text) || bytes.iter().all(|b| *b == 0) => (0, 0),
        Err(_) => text_of(bytes).map(|_| (0, 0))?,
        Ok(image::ImageFormat::Gif) => {
            let side = |at| {
                bytes
                    .get(at..at + 2)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
            };
            (side(6)?.into(), side(8)?.into())
        }
        Ok(format) => image::ImageReader::with_format(Cursor::new(bytes), format)
            .into_dimensions()
            .ok()?,
    };
    Some(u64::from(size.0) * u64::from(size.1))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use super::*;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::test_ctx;

    fn picture(width: u32, height: u32, kind: image::ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(width, height)
            .write_to(&mut out, kind)
            .unwrap();
        out.into_inner()
    }

    /// A file of a review at `folder`/`path`, on the storage `device`.
    fn file(asset: CareAsset, title: &str, album: &str, path: &str, device: u64) -> ReviewedFile {
        let folder = PathBuf::from("/data/music");
        ReviewedFile {
            shown: ReplacementFile {
                file_id: String::new(),
                asset,
                song_id: "s1".into(),
                title: title.into(),
                artist: "The Lanterns".into(),
                album: album.into(),
                file_name: String::new(),
                place: None,
            },
            audio: folder.join(path).with_file_name("x.flac"),
            path: folder.join(path),
            folder,
            identity: serde_json::from_value(serde_json::json!({
                "dev": device, "ino": 1, "size": 1, "mtime": 1, "mtime_nsec": 1
            }))
            .unwrap(),
        }
    }

    fn cover(path: &str, device: u64) -> ReviewedFile {
        file(CareAsset::Artwork, "Harbor", "Harbor", path, device)
    }

    #[test]
    fn a_replacement_is_never_poorer() {
        use image::ImageFormat::{Jpeg, Png};
        let (small, large) = (picture(20, 20, Jpeg), picture(40, 30, Png));
        let wide = picture(60, 20, Png);
        let mut gif = b"GIF89a".to_vec();
        gif.extend([30, 0, 30, 0, 0, 0, 0]);
        let (plain, timed) = (&b"Hello"[..], &b"[00:01.00] Hello"[..]);
        let by_word = &b"[00:01.00] <00:01.00> Hello"[..];
        let utf16 = |mark: u16, unit: fn(u16) -> [u8; 2], text: &str| {
            let units = std::iter::once(mark).chain(text.encode_utf16());
            units.flat_map(unit).collect::<Vec<u8>>()
        };
        let timed_le = utf16(0xFEFF, u16::to_le_bytes, "[00:01.00] Grüße");
        let timed_be = utf16(0xFEFF, u16::to_be_bytes, "[00:01.00] Grüße");
        let plain_le = utf16(0xFEFF, u16::to_le_bytes, "Grüße");
        let lines = |n: usize| -> Vec<u8> {
            let line = |i| format!("[00:{i:02}.00] Line {i}\n").into_bytes();
            (0..n).flat_map(line).collect()
        };
        let translated = [lines(10), lines(10)].concat();
        let words = |n: usize| format!("[00:01.00]{}", " <00:01.00> word".repeat(n)).into_bytes();
        for (asset, new, old, better) in [
            (CareAsset::Artwork, &large[..], &small[..], true),
            (CareAsset::Artwork, &small, &large, false),
            (CareAsset::Artwork, &wide, &large, true),
            (CareAsset::Artwork, &large, &large, false),
            (CareAsset::Artwork, &large, &gif, true),
            (CareAsset::Artwork, &small, &gif, false),
            (CareAsset::Artwork, &small, b"no picture", true),
            (CareAsset::Artwork, b"no picture", &small, false),
            (CareAsset::Artwork, &small, b"", true),
            (CareAsset::Artwork, &large, b"BM of unknown size", false),
            (CareAsset::Artwork, &large, b"\0\0\0\x18ftypheic", false),
            (
                CareAsset::Artwork,
                &large,
                b"\xff\x0a\xfa\x1f\x01\x90",
                false,
            ),
            (
                CareAsset::Artwork,
                &small,
                b"<p>\n\tNicht verf\xfcgbar",
                true,
            ),
            (
                CareAsset::Artwork,
                b"<p>\n\tNicht verf\xfcgbar",
                &small,
                false,
            ),
            (CareAsset::Artwork, &small, &[0; 32], true),
            (CareAsset::Artwork, &[0; 32], &small, false),
            (CareAsset::Artwork, b"\0\0\0\x18ftypheic", &small, false),
            (CareAsset::Lyrics, timed, plain, true),
            (CareAsset::Lyrics, plain, timed, false),
            (CareAsset::Lyrics, timed, by_word, false),
            (CareAsset::Lyrics, b"Other words", plain, true),
            (CareAsset::Lyrics, b"[00:02.00] Hello", timed, true),
            (CareAsset::Lyrics, b"Hello\n", plain, false),
            (CareAsset::Lyrics, b"", plain, false),
            (CareAsset::Lyrics, plain, &timed_le, false),
            (CareAsset::Lyrics, plain, &timed_be, false),
            (CareAsset::Lyrics, plain, b"[01:00:01.00] Hello", false),
            (CareAsset::Lyrics, plain, b"[00:01,00] Hello", false),
            (CareAsset::Lyrics, plain, b"[00:01.00]\nHello", false),
            (CareAsset::Lyrics, b"[00:02.00] Hello", &timed_le, true),
            (CareAsset::Lyrics, timed, &plain_le, true),
            (CareAsset::Lyrics, timed, b"Gr\xfc\xdfe", false),
            (CareAsset::Lyrics, timed, &lines(3), false),
            (CareAsset::Lyrics, &lines(10), &translated, false),
            (CareAsset::Lyrics, &lines(8), &lines(10), true),
            (CareAsset::Lyrics, &lines(7), &lines(10), false),
            (CareAsset::Lyrics, &words(8), &words(10), true),
            (CareAsset::Lyrics, &words(7), &words(10), false),
        ] {
            let (n, o) = (new.len(), old.len());
            assert_eq!(is_better(asset, new, old), better, "{asset:?} {n} {o}");
        }
    }

    #[tokio::test]
    async fn only_a_few_pictures_are_worked_on_at_one_time() {
        static PLACES: Semaphore = Semaphore::const_new(2);
        static WORKING: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        let read = || {
            MOST.fetch_max(1 + WORKING.fetch_add(1, SeqCst), SeqCst);
            std::thread::sleep(Duration::from_millis(5));
            Some(Vec::new())
        };
        let shrink = |_| {
            std::thread::sleep(Duration::from_millis(5));
            WORKING.fetch_sub(1, SeqCst);
            Some(())
        };
        let all = (0..8).map(|_| in_turn(&PLACES, read, shrink));
        let done = futures::future::join_all(all).await;
        assert_eq!(done, [Some(()); 8]);
        let most = MOST.load(SeqCst);
        assert!(most <= 2, "{most} at one time");
        assert!(in_turn(&PLACES, || None, shrink).await.is_none());
        assert_eq!(PLACES.available_permits(), 2);
    }

    #[tokio::test]
    async fn a_picture_nobody_waits_for_is_not_decoded() {
        static PLACES: Semaphore = Semaphore::const_new(1);
        static WORK: AtomicUsize = AtomicUsize::new(0);
        let work = || Some(vec![WORK.fetch_add(1, SeqCst) as u8]);
        let soon = Duration::from_millis(20);
        let (finish, finished) = std::sync::mpsc::channel::<()>();
        // One leaves while its file is read, the next while it waits for the place.
        let reading = in_turn(
            &PLACES,
            move || finished.recv().ok().map(|()| Vec::new()),
            move |_| work(),
        );
        assert!(tokio::time::timeout(soon, reading).await.is_err());
        let waiting = in_turn(&PLACES, work, move |_| work());
        assert!(tokio::time::timeout(soon, waiting).await.is_err());
        assert_eq!(PLACES.available_permits(), 0, "the file is still read");

        finish.send(()).unwrap();
        assert!(in_turn(&PLACES, || None, |_| Some(())).await.is_none());
        assert_eq!(WORK.load(SeqCst), 0);
        assert_eq!(PLACES.available_permits(), 1);
    }

    #[test]
    fn files_that_read_the_same_say_where_they_are() {
        let lyrics = |album, path| file(CareAsset::Lyrics, "Tide", album, path, 1);
        let mut files = vec![
            cover("Lanterns/Harbor/Disc 1/cover.jpg", 1),
            cover("Lanterns/Harbor/Disc 2/cover.jpg", 1),
            lyrics("Harbor", "Lanterns/Harbor/Tide.lrc"),
            lyrics("Live", "Lanterns/Live/Tide.lrc"),
            file(CareAsset::Lyrics, "Dune", "Harbor", "A/1 Dune.lrc", 1),
            file(CareAsset::Lyrics, "Dune", "harbor", "A/9 Dune.lrc", 1),
            file(CareAsset::Artwork, "Live", "Live", "A/2019/CD/a.jpg", 1),
            file(CareAsset::Artwork, "live", "Live", "A/2021/CD/a.jpg", 1),
            file(CareAsset::Artwork, "Tide", "Tide", "Tide/cover.jpg", 1),
        ];
        tell_apart(&mut files);
        let places: Vec<_> = files.iter().map(|f| f.shown.place.as_deref()).collect();
        assert_eq!(
            places,
            [
                Some("Disc 1"),
                Some("Disc 2"),
                Some("Harbor"),
                Some("Live"),
                Some("1 Dune.lrc"),
                Some("9 Dune.lrc"),
                Some("2019/CD"),
                Some("2021/CD"),
                None
            ]
        );
    }

    #[test]
    fn storage_that_cannot_swap_is_left_out_before_anything_is_looked_up() {
        let mut files: Vec<_> = (0..8).map(|i| cover(&format!("a{i}/c.jpg"), 1)).collect();
        files.extend((0..3).map(|i| cover(&format!("b{i}/c.jpg"), 2)));
        files.extend((0..9).map(|i| cover(&format!("c{i}/c.jpg"), 3)));
        let asked = Mutex::new(Vec::new());
        let found = Found::on_storage_that_swaps(files, |dir| {
            let name = dir.file_name()?.to_string_lossy().into_owned();
            asked.lock().unwrap().push(name.clone());
            match name.as_str() {
                "a1" => Some(false),
                "b0" => Some(true),
                _ => None,
            }
        });
        assert_eq!((found.files.len(), found.unsupported), (12, 8));
        let mut asked = asked.into_inner().unwrap();
        asked.sort();
        assert_eq!(asked, ["a0", "a1", "b0", "c0", "c1", "c2", "c3", "c4"]);
    }

    #[tokio::test]
    async fn every_file_of_a_large_library_can_be_reviewed() {
        let ctx = test_ctx(&format!("rv-{}", uuid::Uuid::new_v4()));
        let part = |offset, all: usize| {
            let files = (0..all).map(|i| ReviewedFile {
                shown: ReplacementFile {
                    file_id: i.to_string(),
                    ..cover("a/c.jpg", 1).shown
                },
                ..cover("a/c.jpg", 1)
            });
            let found = Found {
                files: files.collect(),
                unsupported: 0,
            };
            let review = issue(&ctx, Origin::Ui, found, offset, true).unwrap();
            let ends = [review.files.first(), review.files.last()];
            let ends = ends.map(|f| f.map(|f| f.file_id.parse::<usize>().unwrap()));
            (review, ends)
        };
        let (first, ends) = part(0, 4_005);
        assert_eq!((first.total, first.offset), (4_005, 0));
        assert_eq!(ends, [Some(0), Some(1_999)]);
        let (last, ends) = part(4_000, 4_005);
        assert_eq!((last.total, last.offset), (4_005, 4_000));
        assert_eq!(ends, [Some(4_000), Some(4_004)]);

        let one = |id: &str| [id.to_string()];
        let id = last.review_id.unwrap();
        let taken =
            |picked: &[String]| take(&ctx.id(), &Origin::Ui, &id, Some(picked), Instant::now());
        assert!(taken(&one("0")).is_err(), "a file of another part");
        assert_eq!(taken(&one("4004")).unwrap().len(), 1);

        let (gone, ends) = part(4_000, 3);
        assert_eq!((gone.offset, ends), (0, [Some(0), Some(2)]));
    }

    #[test]
    fn a_picture_in_the_list_is_a_small_copy() {
        use image::ImageFormat::{Jpeg, Png};
        let (kind, small) = small_picture(picture(900, 600, Png)).unwrap();
        assert_eq!((kind, pixels(&small)), ("image/jpeg", Some(160 * 107)));
        let broken = picture(40, 40, Jpeg)[..60].to_vec();
        assert_eq!(small_picture(broken.clone()), Some(("image/jpeg", broken)));
        assert_eq!(small_picture(b"<svg onload=...>".to_vec()), None);
    }

    #[tokio::test]
    async fn a_foreign_folder_stays_closed_to_the_cleaning() {
        let lib = Library::new().await;
        let uid = lib.listener("rv-own", &["A/x.flac"]).await;
        let scope = Scope::load(&lib.guard(), &test_ctx(&uid)).await.unwrap();
        let theirs = lib.root.join("music/alice/A");
        let song = lib.record("s1");
        assert!(scope.folder_of(&song, &theirs.join("01.flac")).is_err());
    }
}
