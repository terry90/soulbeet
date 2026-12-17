//! Unified per-user Navidrome library catalog cache and recently-deleted scan-lag guard.
//!
//! Shared across Contextual Mixes, Endless, Start Radio, and Sonic neighbor exports so concurrent
//! requests coalesce onto a single Navidrome `/api/song` scan and observe consistent invalidation.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDateTime, Utc};
use shared::replaygain::ReplayGainInfo;
use shared::recommendation::{discovery_name, CandidateSet};
use soulbeet::engine::content_class::{
    score_catalog_domains_with_album_propagation, DomainScores, DomainTrackRef,
};
use soulbeet::engine::moment_mix::{LibraryShapeProfile, ShapeTrackInput};
use soulbeet::navidrome::models::{
    NativeBrowseSong, NativeSongLibrary, SubsonicNamedGenre, SubsonicSong,
};
use soulbeet::navidrome::NavidromeClient;
use soulbeet::NavidromeError;
use soulbeet::sonic::CamelotKey;
use sqlx::SqlitePool;
use tracing::warn;

use crate::models::deletion_review::DeletionReviewRow;

const CATALOG_CACHE_TTL: Duration = Duration::from_secs(45);
const RECENTLY_DELETED_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_CACHED_USERS: usize = 64;

type CacheKey = (String, String);
type UserSongTimestamps<T> = HashMap<String, HashMap<String, T>>;

#[derive(Default)]
struct CatalogCacheState {
    entries: HashMap<CacheKey, Arc<UserCatalog>>,
    user_epochs: HashMap<String, u64>,
    global_epoch: u64,
}

impl CatalogCacheState {
    fn token_for(&self, user_id: &str) -> (u64, u64) {
        (
            self.global_epoch,
            self.user_epochs.get(user_id).copied().unwrap_or(0),
        )
    }
}

static CATALOG_CACHE: LazyLock<Mutex<CatalogCacheState>> = LazyLock::new(Default::default);

static IN_FLIGHT_FETCHES: LazyLock<Mutex<HashMap<CacheKey, Weak<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);

static CATALOG_GENERATION: AtomicU64 = AtomicU64::new(1);

static RECENTLY_DELETED_SONG_IDS: LazyLock<RwLock<UserSongTimestamps<Instant>>> =
    LazyLock::new(Default::default);

static RECENTLY_CLEARED_SONG_IDS: LazyLock<RwLock<UserSongTimestamps<DateTime<Utc>>>> =
    LazyLock::new(Default::default);

/// Cached, immutable snapshot of a user's owned Navidrome library.
#[derive(Debug)]
pub(crate) struct UserCatalog {
    pub songs: Arc<Vec<CatalogSong>>,
    pub subsonic: Arc<Vec<SubsonicSong>>,
    pub domains: Arc<Vec<DomainScores>>,
    pub shape: Arc<LibraryShapeProfile>,
    pub by_id: HashMap<String, usize>,
    pub generation: u64,
    fetched_at: Instant,
}

impl UserCatalog {
    pub(crate) fn from_songs(songs: Vec<CatalogSong>, generation: u64, fetched_at: Instant) -> Self {
        let mut by_id = HashMap::with_capacity(songs.len());
        let mut subsonic = Vec::with_capacity(songs.len());
        let mut domain_refs = Vec::with_capacity(songs.len());
        for (idx, song) in songs.iter().enumerate() {
            by_id.insert(song.id.clone(), idx);
            subsonic.push(song.to_subsonic_song());
            domain_refs.push(DomainTrackRef {
                title: &song.title,
                artist: &song.artist,
                album: &song.album,
                album_id: song.album_id.as_deref(),
                genres: &song.genres,
                moods: &song.moods,
                groupings: &song.groupings,
                path: &song.path,
                pack_slug: None,
            });
        }
        let domains = score_catalog_domains_with_album_propagation(&domain_refs);
        let shape_inputs: Vec<ShapeTrackInput> = songs
            .iter()
            .zip(domains.iter())
            .filter(|(song, _)| !crate::core::recommend::is_discovery_path(&song.path))
            .map(|(song, &d)| ShapeTrackInput {
                rating: song.rating,
                starred: song.starred,
                play_count: song.play_count,
                play_date: song.play_date,
                created_at: song.created_at,
                has_genres: !song.genres.is_empty(),
                domains: d,
            })
            .collect();
        let shape = LibraryShapeProfile::from_tracks(&shape_inputs);

        Self {
            songs: Arc::new(songs),
            subsonic: Arc::new(subsonic),
            domains: Arc::new(domains),
            shape: Arc::new(shape),
            by_id,
            generation,
            fetched_at,
        }
    }

    pub(crate) fn get(&self, song_id: &str) -> Option<&CatalogSong> {
        self.by_id.get(song_id).and_then(|&idx| self.songs.get(idx))
    }
}

/// Normalized owned-library song carrying all native Navidrome metadata used across Endless,
/// Start Radio, Contextual Mixes, and reconciliation.
#[derive(Debug, Clone)]
pub(crate) struct CatalogSong {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_key: String,
    pub album: String,
    pub album_key: String,
    pub album_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub duration: i64,
    pub rating: u8,
    pub starred: bool,
    pub starred_at: Option<DateTime<Utc>>,
    pub play_count: u64,
    pub play_date: Option<DateTime<Utc>>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub path: String,
    pub native_library: Option<NativeSongLibrary>,
    pub mbz_recording_id: Option<String>,
    pub mbz_artist_id: Option<String>,
    pub replay_gain: Option<ReplayGainInfo>,
    pub rg_track_gain: Option<f32>,
    pub bpm: Option<f32>,
    pub camelot_key: Option<CamelotKey>,
    pub year: u32,
    pub effective_year: u32,
    pub bit_rate: u32,
    pub size: u64,
    pub track_number: u32,
    pub genres: Vec<String>,
    pub raw_genres: Vec<String>,
    pub moods: Vec<String>,
    pub languages: Vec<String>,
    pub groupings: Vec<String>,
    pub track_key: String,
    pub suffix: Option<String>,
    pub content_type: Option<String>,
}

impl CatalogSong {
    pub(crate) fn from_native_browse(browse: NativeBrowseSong) -> Self {
        let song = browse.song;
        let artist = song.artist.clone();
        let album = song.album.clone();
        let effective_year = song.effective_year();
        let replay_gain = song.replay_gain();
        let camelot_key = song.musical_key().and_then(CamelotKey::parse);
        let bpm = (song.bpm > 0)
            .then_some(song.bpm as f32)
            .and_then(shared::bpm::sanitize_bpm);

        let mut genres = Vec::new();
        let mut raw_genres = Vec::new();
        if !browse.genre.trim().is_empty() {
            push_unique_lower(&mut genres, &browse.genre);
            push_unique_raw(&mut raw_genres, &browse.genre);
        }
        for g in &browse.genres {
            push_unique_lower(&mut genres, &g.name);
            push_unique_raw(&mut raw_genres, &g.name);
        }

        let mut moods = Vec::new();
        for m in song.moods() {
            push_unique_lower(&mut moods, m);
        }

        let mut languages = Vec::new();
        for lang in song.languages() {
            push_unique_lower(&mut languages, lang);
        }

        let mut groupings = Vec::new();
        for grp in song.tag_values("grouping") {
            push_unique_lower(&mut groupings, grp);
        }

        // A compilation can supply only the album artist's ID. Radio needs the
        // track artist, so reuse that ID only when the credits agree.
        let mbz_artist_id = song
            .mbz_artist_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                song.mbz_album_artist_id.as_deref().filter(|id| {
                    !id.trim().is_empty()
                        && !artist.trim().is_empty()
                        && artist.trim().eq_ignore_ascii_case(song.album_artist.trim())
                })
            })
            .map(str::to_owned);

        let artist_key = discovery_name(&artist);
        let album_key = discovery_name(&album);
        let track_key = CandidateSet::key(&artist, &song.title);
        let cover_art_id = (!song.id.is_empty()).then(|| song.id.clone());
        let album_id = (!song.album_id.is_empty()).then_some(song.album_id);
        let suffix = {
            let trimmed = song.suffix.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_ascii_lowercase())
        };

        Self {
            id: song.id,
            title: song.title,
            artist,
            artist_key,
            album,
            album_key,
            album_id,
            cover_art_id,
            duration: song.duration.round().max(0.0) as i64,
            rating: song.rating,
            starred: song.starred,
            starred_at: song.starred_at,
            play_count: song.play_count,
            play_date: song.play_date,
            created_at: browse.created_at,
            updated_at: Some(song.updated_at),
            path: song.path,
            native_library: Some(NativeSongLibrary {
                id: song.library_id,
                path: song.library_path.into(),
            }),
            mbz_recording_id: song.mbz_recording_id.filter(|s| !s.trim().is_empty()),
            mbz_artist_id,
            replay_gain,
            rg_track_gain: song.rg_track_gain,
            bpm,
            camelot_key,
            year: song.year,
            effective_year,
            bit_rate: song.bit_rate,
            size: song.size,
            track_number: song.track_number,
            genres,
            raw_genres,
            moods,
            languages,
            groupings,
            track_key,
            suffix,
            content_type: None,
        }
    }

    pub(crate) fn to_subsonic_song(&self) -> SubsonicSong {
        let genre = self.raw_genres.first().cloned();
        let genres = self
            .raw_genres
            .iter()
            .map(|name| SubsonicNamedGenre { name: name.clone() })
            .collect();
        let created = self
            .created_at
            .or(self.updated_at)
            .map(|d| d.to_rfc3339());
        SubsonicSong {
            id: self.id.clone(),
            title: self.title.clone(),
            artist: (!self.artist.is_empty()).then(|| self.artist.clone()),
            album: (!self.album.is_empty()).then(|| self.album.clone()),
            album_id: self.album_id.clone(),
            genre,
            genres,
            duration: (self.duration > 0)
                .then(|| u32::try_from(self.duration).unwrap_or(u32::MAX)),
            user_rating: (self.rating > 0).then_some(self.rating),
            play_count: (self.play_count > 0)
                .then(|| u32::try_from(self.play_count).unwrap_or(u32::MAX)),
            created,
            played: self.play_date.map(|d| d.to_rfc3339()),
            starred: self.starred.then(|| {
                self.starred_at
                    .map(|d| d.to_rfc3339())
                    .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string())
            }),
            music_brainz_id: self.mbz_recording_id.clone(),
            suffix: self.suffix.clone(),
            content_type: self.content_type.clone(),
            bit_rate: (self.bit_rate > 0).then_some(self.bit_rate),
            size: (self.size > 0).then_some(self.size),
            year: (self.year > 0).then_some(self.year),
            track: (self.track_number > 0).then_some(self.track_number),
            path: (!self.path.is_empty()).then(|| self.path.clone()),
            native_library: self.native_library.clone(),
            replay_gain: self.replay_gain,
        }
    }

    #[cfg(test)]
    pub(crate) fn from_subsonic(song: SubsonicSong) -> Self {
        let artist = song.artist.unwrap_or_default();
        let album = song.album.unwrap_or_default();
        let mut genres = Vec::new();
        let mut raw_genres = Vec::new();
        if let Some(g) = song.genre.as_deref() {
            push_unique_lower(&mut genres, g);
            push_unique_raw(&mut raw_genres, g);
        }
        for g in &song.genres {
            push_unique_lower(&mut genres, &g.name);
            push_unique_raw(&mut raw_genres, &g.name);
        }
        let play_date = song
            .played
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc));
        let created_at = song
            .created
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc));
        let starred_at = song
            .starred
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc));
        let rg_track_gain = song.replay_gain.as_ref().and_then(|rg| rg.track_gain);
        let artist_key = discovery_name(&artist);
        let album_key = discovery_name(&album);
        let track_key = CandidateSet::key(&artist, &song.title);
        let cover_art_id = (!song.id.is_empty()).then(|| song.id.clone());
        let suffix = song
            .suffix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        let content_type = song
            .content_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let year = song.year.unwrap_or(0);

        Self {
            id: song.id,
            title: song.title,
            artist,
            artist_key,
            album,
            album_key,
            album_id: song.album_id.filter(|s| !s.trim().is_empty()),
            cover_art_id,
            duration: i64::from(song.duration.unwrap_or(0)),
            rating: song.user_rating.unwrap_or(0),
            starred: song.starred.is_some(),
            starred_at,
            play_count: u64::from(song.play_count.unwrap_or(0)),
            play_date,
            created_at,
            updated_at: None,
            path: song.path.unwrap_or_default(),
            native_library: song.native_library,
            mbz_recording_id: song.music_brainz_id.filter(|s| !s.trim().is_empty()),
            mbz_artist_id: None,
            replay_gain: song.replay_gain,
            rg_track_gain,
            bpm: None,
            camelot_key: None,
            year,
            effective_year: year,
            bit_rate: song.bit_rate.unwrap_or(0),
            size: song.size.unwrap_or(0),
            track_number: song.track.unwrap_or(0),
            genres,
            raw_genres,
            moods: Vec::new(),
            languages: Vec::new(),
            groupings: Vec::new(),
            track_key,
            suffix,
            content_type,
        }
    }
}

fn push_unique_lower(dest: &mut Vec<String>, raw: &str) {
    let clean = raw.trim().to_ascii_lowercase();
    if !clean.is_empty() && !dest.iter().any(|existing| existing == &clean) {
        dest.push(clean);
    }
}

fn push_unique_raw(dest: &mut Vec<String>, raw: &str) {
    let clean = raw.trim();
    if !clean.is_empty() && !dest.iter().any(|existing| existing.eq_ignore_ascii_case(clean)) {
        dest.push(clean.to_string());
    }
}

async fn fetch_catalog_songs_native(
    navi: &NavidromeClient,
) -> Result<Vec<CatalogSong>, NavidromeError> {
    match navi.all_browse_songs(false).await {
        Ok(page) => Ok(page
            .songs
            .into_iter()
            .filter(|s| !s.song.missing)
            .map(CatalogSong::from_native_browse)
            .collect()),
        #[cfg(test)]
        Err(NavidromeError::Parse(message)) if !message.starts_with("Inconsistent song pages:") => {
            navi.get_all_songs_with_ratings()
                .await
                .map(|songs| songs.into_iter().map(CatalogSong::from_subsonic).collect())
        }
        Err(e) => Err(e),
    }
}

/// Fetches all present library songs via Navidrome's native API (`GET /api/song`), which always
/// returns real library-relative paths regardless of `ReportRealPath`, carries `genre`/`genres`
/// and `createdAt`, and reports DB errors via HTTP 5xx instead of silent empty Subsonic `search3`
/// responses.
pub(crate) async fn fetch_all_songs_native(
    navi: &NavidromeClient,
) -> Result<Vec<SubsonicSong>, NavidromeError> {
    fetch_catalog_songs_native(navi)
        .await
        .map(|songs| songs.iter().map(CatalogSong::to_subsonic_song).collect())
}

fn fresh_cached_catalog(key: &CacheKey, now: Instant) -> Option<Arc<UserCatalog>> {
    let mut state = CATALOG_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = state.entries.get(key) {
        if now.saturating_duration_since(entry.fetched_at) < CATALOG_CACHE_TTL {
            return Some(Arc::clone(entry));
        }
    }
    state
        .entries
        .retain(|_, v| now.saturating_duration_since(v.fetched_at) < CATALOG_CACHE_TTL);
    None
}

fn in_flight_lock_for(key: &CacheKey) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = IN_FLIGHT_FETCHES
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    locks.retain(|_, weak| weak.strong_count() > 0);
    if let Some(existing) = locks.get(key).and_then(Weak::upgrade) {
        return existing;
    }
    let fresh = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(key.clone(), Arc::downgrade(&fresh));
    fresh
}

/// Fetches `user_id`'s native Navidrome library catalog using a 45-second per-user TTL cache
/// with cancel-safe single-flight coalescing across concurrent requests.
pub(crate) async fn fetch_user_catalog_cached(
    user_id: &str,
    navi: &NavidromeClient,
) -> Result<Arc<UserCatalog>, NavidromeError> {
    let key = (user_id.to_string(), navi.base_url().as_str().to_string());
    if let Some(hit) = fresh_cached_catalog(&key, Instant::now()) {
        return Ok(hit);
    }

    let flight_lock = in_flight_lock_for(&key);
    let _guard = flight_lock.lock().await;

    // Re-check after acquiring the single-flight lock and capture the invalidation token
    // atomically under the same state lock.
    let token_before = {
        let mut state = CATALOG_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if let Some(entry) = state.entries.get(&key) {
            if now.saturating_duration_since(entry.fetched_at) < CATALOG_CACHE_TTL {
                return Ok(Arc::clone(entry));
            }
        }
        state
            .entries
            .retain(|_, v| now.saturating_duration_since(v.fetched_at) < CATALOG_CACHE_TTL);
        state.token_for(user_id)
    };

    let songs = fetch_catalog_songs_native(navi).await?;
    let generation = CATALOG_GENERATION.fetch_add(1, Ordering::Relaxed);
    let catalog = Arc::new(UserCatalog::from_songs(songs, generation, Instant::now()));

    // Atomically verify no invalidation raced with our in-flight fetch before inserting.
    let mut state = CATALOG_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if state.token_for(user_id) == token_before {
        if state.entries.len() >= MAX_CACHED_USERS && !state.entries.contains_key(&key) {
            if let Some(oldest_key) = state
                .entries
                .iter()
                .min_by_key(|(_, v)| v.fetched_at)
                .map(|(k, _)| k.clone())
            {
                state.entries.remove(&oldest_key);
            }
        }
        state.entries.insert(key, Arc::clone(&catalog));
    }

    Ok(catalog)
}

/// Drops any cached catalog snapshot and cached mix plans for `user_id`.
pub(crate) fn invalidate_user_catalog_cache(user_id: &str) {
    {
        let mut state = CATALOG_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = state.user_epochs.entry(user_id.to_string()).or_insert(0);
        *entry = entry.wrapping_add(1);
        state.entries.retain(|(uid, _), _| uid != user_id);
    }
    crate::core::contextual::invalidate_mix_plan_cache(user_id);
    crate::core::vibe::invalidate_your_sound_cache(user_id);
}

/// Drops all cached catalog snapshots and mix plans across all users.
pub(crate) fn invalidate_all_user_catalog_caches() {
    {
        let mut state = CATALOG_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.global_epoch = state.global_epoch.wrapping_add(1);
        state.entries.clear();
    }
    crate::core::contextual::invalidate_all_mix_plan_caches();
    crate::core::vibe::invalidate_all_your_sound_caches();
}

/// Records `song_ids` as recently deleted from disk for `user_id` so Contextual Mixes, Endless,
/// Start Radio, and offline sonic-neighbor exports immediately exclude them during scan lag.
pub(crate) fn record_recently_deleted_songs(user_id: &str, song_ids: &[String]) {
    let uid = user_id.trim();
    if uid.is_empty() || song_ids.is_empty() {
        return;
    }
    let now = Instant::now();
    {
        let mut deleted = RECENTLY_DELETED_SONG_IDS
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let entries = deleted.entry(uid.to_string()).or_default();
        entries.retain(|_, ts| now.saturating_duration_since(*ts) < RECENTLY_DELETED_TTL);
        for sid in song_ids {
            let clean = sid.trim();
            if !clean.is_empty() {
                entries.insert(clean.to_string(), now);
            }
        }
        if entries.is_empty() {
            deleted.remove(uid);
        }
    }
    {
        let mut cleared = RECENTLY_CLEARED_SONG_IDS
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(entries) = cleared.get_mut(uid) {
            for sid in song_ids {
                entries.remove(sid.trim());
            }
            if entries.is_empty() {
                cleared.remove(uid);
            }
        }
    }
    invalidate_user_catalog_cache(uid);
}

/// Clears `song_ids` (or all entries for `user_id` when `song_ids` is empty) from the
/// recently-deleted exclusion cache (e.g. when a track is re-imported or in tests).
pub(crate) fn clear_recently_deleted_songs(user_id: &str, song_ids: &[String]) {
    let uid = user_id.trim();
    if uid.is_empty() {
        return;
    }
    if song_ids.is_empty() {
        {
            let mut deleted = RECENTLY_DELETED_SONG_IDS
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            deleted.remove(uid);
        }
        {
            let mut cleared = RECENTLY_CLEARED_SONG_IDS
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            cleared.remove(uid);
        }
        invalidate_user_catalog_cache(uid);
        return;
    }

    let now_utc = Utc::now();
    let ttl_chrono = chrono::Duration::seconds(RECENTLY_DELETED_TTL.as_secs() as i64);
    {
        let mut deleted = RECENTLY_DELETED_SONG_IDS
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(entries) = deleted.get_mut(uid) {
            for sid in song_ids {
                entries.remove(sid.trim());
            }
            if entries.is_empty() {
                deleted.remove(uid);
            }
        }
    }
    {
        let mut cleared = RECENTLY_CLEARED_SONG_IDS
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let entries = cleared.entry(uid.to_string()).or_default();
        entries.retain(|_, ts| now_utc.signed_duration_since(*ts) < ttl_chrono);
        for sid in song_ids {
            let clean = sid.trim();
            if !clean.is_empty() {
                entries.insert(clean.to_string(), now_utc);
            }
        }
        if entries.is_empty() {
            cleared.remove(uid);
        }
    }
    invalidate_user_catalog_cache(uid);
}

fn parse_sqlite_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    DateTime::parse_from_rfc3339(trimmed)
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f")
                .map(|naive| naive.and_utc())
        })
        .ok()
}

/// Returns the set of song IDs recently deleted for `user_id`, combining the in-memory scan-lag
/// guard with recent non-replaced `deletion_reviews` rows.
pub(crate) async fn load_recently_deleted_song_ids(
    db: Option<&SqlitePool>,
    user_id: &str,
) -> HashSet<String> {
    let now = Instant::now();
    let mut excluded: HashSet<String> = {
        let map = RECENTLY_DELETED_SONG_IDS
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        map.get(user_id)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|(_, ts)| now.saturating_duration_since(**ts) < RECENTLY_DELETED_TTL)
                    .map(|(sid, _)| sid.clone())
                    .collect()
            })
            .unwrap_or_default()
    };

    if let Some(db) = db {
        let now_utc = Utc::now();
        let ttl_chrono = chrono::Duration::seconds(RECENTLY_DELETED_TTL.as_secs() as i64);
        let cleared: HashMap<String, DateTime<Utc>> = {
            let map = RECENTLY_CLEARED_SONG_IDS
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            map.get(user_id)
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|(_, ts)| now_utc.signed_duration_since(**ts) < ttl_chrono)
                        .map(|(sid, ts)| (sid.clone(), *ts))
                        .collect()
                })
                .unwrap_or_default()
        };

        match DeletionReviewRow::recent_non_replaced_song_ids_in(
            db,
            user_id,
            RECENTLY_DELETED_TTL.as_secs() as i64,
        )
        .await
        {
            Ok(rows) => {
                for (sid, created_at) in rows {
                    let clean = sid.trim();
                    if clean.is_empty() {
                        continue;
                    }
                    if let Some(&cleared_at) = cleared.get(clean) {
                        if parse_sqlite_utc(&created_at).is_some_and(|dt| dt <= cleared_at) {
                            continue;
                        }
                    }
                    excluded.insert(clean.to_string());
                }
            }
            Err(e) => {
                warn!("Catalog could not load recent deletion_reviews for {user_id}: {e}");
            }
        }
    }

    excluded
}

#[cfg(test)]
pub(crate) fn clear_in_memory_recently_deleted_for_test(user_id: &str, song_id: &str) {
    let mut map = RECENTLY_DELETED_SONG_IDS
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(entries) = map.get_mut(user_id) {
        entries.remove(song_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_navidrome::NavidromeStub;

    #[test]
    fn radio_never_uses_another_artists_id_from_a_compilation() {
        let mut browse: NativeBrowseSong = serde_json::from_value(serde_json::json!({
            "id": "song", "path": "Hits/01.flac", "title": "First", "size": 1000,
            "libraryId": 1, "libraryPath": "/music", "missing": false,
            "updatedAt": "2026-07-01T10:00:00Z", "artist": "Solo", "album": "Hits",
            "albumArtist": "Various Artists", "mbzAlbumArtistId": "compilation"
        }))
        .unwrap();
        let artist_id = |song| CatalogSong::from_native_browse(song).mbz_artist_id;
        assert_eq!(artist_id(browse.clone()), None);
        browse.song.mbz_artist_id = Some("solo".into());
        assert_eq!(artist_id(browse.clone()).as_deref(), Some("solo"));
        browse.song.mbz_artist_id = None;
        browse.song.album_artist = "SOLO".into();
        browse.song.mbz_album_artist_id = Some("solo".into());
        assert_eq!(artist_id(browse).as_deref(), Some("solo"));
    }

    #[tokio::test]
    async fn concurrent_fetches_coalesce_onto_single_navidrome_request() {
        let uid = format!("sf-user-{}", uuid::Uuid::new_v4());
        let stub = NavidromeStub::start();
        let body = serde_json::json!([
            {
                "id": "sf-1",
                "path": "sf/Artist/Album/01.flac",
                "title": "Single Flight",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-07-01T10:00:00Z",
                "artist": "Artist",
                "album": "Album",
                "albumArtist": "Artist",
                "rating": 5,
                "duration": 180.0,
                "starred": false,
                "playCount": 1
            }
        ])
        .to_string();
        stub.answer("/api/song", &[&body]);
        stub.header("/api/song", "X-Total-Count", "1");

        let client = stub.client();
        let futs = (0..6).map(|_| fetch_user_catalog_cached(&uid, &client));
        let results = futures::future::join_all(futs).await;

        let first_gen = results[0].as_ref().unwrap().generation;
        for res in &results {
            let cat = res.as_ref().unwrap();
            assert_eq!(cat.songs.len(), 1);
            assert_eq!(cat.generation, first_gen);
            assert!(cat.get("sf-1").is_some());
        }
        assert_eq!(
            stub.asked().iter().filter(|p| p.as_str() == "/api/song").count(),
            1,
            "concurrent callers must coalesce onto a single /api/song request"
        );

        invalidate_user_catalog_cache(&uid);
    }

    #[test]
    fn user_catalog_fg_d_min_at_is_independent_of_wall_clock_construction_time() {
        let custom_now: DateTime<Utc> = "2020-03-01T12:00:00Z".parse().unwrap();
        let songs: Vec<CatalogSong> = [10i64, 30, 50, 70, 90]
            .into_iter()
            .enumerate()
            .map(|(i, days)| {
                let played = (custom_now - chrono::Duration::days(days)).to_rfc3339();
                let sub: SubsonicSong = serde_json::from_value(serde_json::json!({
                    "id": format!("s-{i}"),
                    "title": format!("Track {i}"),
                    "artist": format!("Artist {i}"),
                    "album": "Album",
                    "albumId": format!("alb-{i}"),
                    "playCount": 4,
                    "played": played,
                }))
                .unwrap();
                CatalogSong::from_subsonic(sub)
            })
            .collect();
        // Built at wall-clock Utc::now() years after custom_now, yet fg_d_min_at(custom_now)
        // must compute the exact 75th percentile (70 days) against custom_now.
        let catalog = UserCatalog::from_songs(songs, 1, Instant::now());
        assert_eq!(catalog.shape.fg_d_min_at(custom_now), 70);
    }
}
