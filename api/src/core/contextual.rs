//! Discovery 2.0 core logic:
//! - `UserCultureProfile` persistence
//! - Extensible data-driven `ContextualMixDefinition` CRUD (built-in global catalog + custom user/admin mixes)
//! - Pure client-side i18n `ContextualMixSummary` payloads (zero hardcoded prose on the wire)
//! - Live cultural steering & per-user enable/disable overrides
//! - Real playlist materialization:
//!   - Seasonal packs reconciled as Navidrome smart playlists (`Discovery/Seasonal/<slug>/`) with post-expiry cleanup
//!   - Moment/custom mixes materialized into playable blended tracklists (owned Navidrome + fresh staged tracks) with optional static Navidrome playlist sync
//! - Discovery Triage queue & On-Demand Seed Radio with structured `CandidateReason`

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::{Datelike, Timelike, Utc};
use shared::client::SeasonalPackSummary;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::navidrome::{DiscoveryStatus, DiscoveryTrack};
use shared::recommendation::{
    canonical_album_name, canonical_mix_title, discovery_name, is_taste_island_slug,
    CandidateReason, CandidateSet, ContextualMixDefinition, ContextualMixKind,
    ContextualMixPlaylist, ContextualMixSummary, ContextualMixTrack, CultureBucket,
    CultureSteering, DiscoveryProfile, MixSelectionRules, MixSortOrder, SetMixEnabledRequest,
    TasteIslandMeta, UpdateCultureProfileRequest, UpsertContextualMixRequest, UserCultureProfile,
    WeatherCondition, WeatherSnapshot,
};
#[cfg(test)]
use shared::recommendation::{SeedRadioRequest, SeedRadioResponse};
use soulbeet::engine::content_class::{
    score_track_domains, whole_word_tag_match, DomainScores, DomainTrackRef,
};
use soulbeet::engine::contextual::MAX_TRACKS_PER_ARTIST;
use soulbeet::engine::moment_mix::{
    build_moment_mix, LibraryShapeProfile, MomentMixRequest, MomentTrack, PendingFreshInput,
    SelectedMomentEntry,
};
#[cfg(test)]
use soulbeet::navidrome::models::SubsonicNamedGenre;
use soulbeet::navidrome::models::SubsonicSong;
use soulbeet::navidrome::{
    filepath_rules_with_songs, NavidromeClient, PlaylistMeta, SmartPlaylistChange,
};
use soulbeet::sonic::{
    build_taste_islands, build_user_taste_centroid, rerank_candidates_by_sonic, IslandTrackInput,
    RerankCandidate, SonicSnapshot,
};
#[cfg(test)]
use soulbeet::MusicKnowledge;
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::auth::{UserCtx, UserId};
use crate::core::catalog::{
    fetch_user_catalog_cached, load_recently_deleted_song_ids, CatalogSong, UserCatalog,
};
use crate::core::database_failure;
use crate::core::delete_guard::paths;
use crate::core::discovery::{
    expires_at_with_seasonal, kept_file_exists, kept_this_season_in, parse_profiles,
    SeasonalExpiryLookup,
};
use crate::core::index::NavidromeOf;
use crate::core::library::{navidrome_failure, NavidromePlace};
use crate::models::contextual::{
    ContextualMixDefinitionRow, ContextualMixStateRow, UserCultureProfileRow,
};
use crate::models::discovery_candidate;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::navidrome_library::NavidromeLibraryRow;
use crate::models::user_settings::UserSettings;
use crate::services::NavidromeLookupError;

const MIX_PLAN_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_CACHED_MIX_PLANS: usize = 512;
const TASTE_ISLAND_TARGET_TRACKS: usize = 25;
const MAX_CACHED_TASTE_ISLANDS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MixPlanCacheKey {
    user_id: String,
    slug: String,
    date_key: String,
    catalog_generation: u64,
    pending_fp: u64,
    def_fp: u64,
    deleted_fp: u64,
    sonic_mix_plan_epoch: u64,
}

struct CachedMixPlan {
    tracks: Arc<Vec<ContextualMixTrack>>,
    cached_at: Instant,
}

#[derive(Default)]
struct MixPlanCacheState {
    entries: HashMap<MixPlanCacheKey, CachedMixPlan>,
    user_epochs: HashMap<String, u64>,
    global_epoch: u64,
}

impl MixPlanCacheState {
    fn token_for(&self, user_id: &str) -> (u64, u64) {
        (
            self.global_epoch,
            self.user_epochs.get(user_id).copied().unwrap_or(0),
        )
    }
}

static MIX_PLAN_CACHE: LazyLock<Mutex<MixPlanCacheState>> = LazyLock::new(Default::default);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TasteIslandsCacheKey {
    user_id: String,
    date_key: String,
    catalog_generation: u64,
    deleted_fp: u64,
    sonic_mix_plan_epoch: u64,
}

#[derive(Debug, Clone)]
struct MaterializedTasteIsland {
    slug: String,
    i18n_key: String,
    meta: TasteIslandMeta,
    tracks: Arc<Vec<ContextualMixTrack>>,
}

struct CachedTasteIslands {
    islands: Arc<Vec<MaterializedTasteIsland>>,
    cached_at: Instant,
}

#[derive(Default)]
struct TasteIslandsCacheState {
    entries: HashMap<TasteIslandsCacheKey, CachedTasteIslands>,
    user_epochs: HashMap<String, u64>,
    global_epoch: u64,
}

impl TasteIslandsCacheState {
    fn token_for(&self, user_id: &str) -> (u64, u64) {
        (
            self.global_epoch,
            self.user_epochs.get(user_id).copied().unwrap_or(0),
        )
    }
}

static TASTE_ISLANDS_CACHE: LazyLock<Mutex<TasteIslandsCacheState>> =
    LazyLock::new(Default::default);

/// Drops cached contextual, rolling, and daily mix tracklists for `user_id`.
pub(crate) fn invalidate_mix_plan_cache(user_id: &str) {
    {
        let mut state = MIX_PLAN_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = state.user_epochs.entry(user_id.to_string()).or_insert(0);
        *entry = entry.wrapping_add(1);
        state.entries.retain(|k, _| k.user_id != user_id);
    }
    {
        let mut islands = TASTE_ISLANDS_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = islands.user_epochs.entry(user_id.to_string()).or_insert(0);
        *entry = entry.wrapping_add(1);
        islands.entries.retain(|k, _| k.user_id != user_id);
    }
}

/// Drops all cached contextual, rolling, and daily mix tracklists across all users.
pub(crate) fn invalidate_all_mix_plan_caches() {
    {
        let mut state = MIX_PLAN_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.global_epoch = state.global_epoch.wrapping_add(1);
        state.entries.clear();
    }
    {
        let mut islands = TASTE_ISLANDS_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        islands.global_epoch = islands.global_epoch.wrapping_add(1);
        islands.entries.clear();
    }
}

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

fn fnv_write_bytes(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
    *hash ^= 0xff;
    *hash = hash.wrapping_mul(FNV_PRIME);
}

fn fnv_write_u64(hash: &mut u64, value: u64) {
    fnv_write_bytes(hash, &value.to_le_bytes());
}

pub(crate) fn fingerprint_pending(pending: &[DiscoveryTrack]) -> u64 {
    let mut h = FNV_OFFSET_BASIS;
    fnv_write_u64(&mut h, pending.len() as u64);
    for dt in pending {
        fnv_write_bytes(&mut h, dt.id.as_bytes());
        fnv_write_bytes(&mut h, dt.status.to_string().as_bytes());
        fnv_write_bytes(&mut h, dt.song_id.as_deref().unwrap_or("").as_bytes());
        fnv_write_bytes(&mut h, dt.artist.as_bytes());
        fnv_write_bytes(&mut h, dt.title.as_bytes());
        fnv_write_bytes(&mut h, dt.album.as_bytes());
        fnv_write_bytes(&mut h, dt.path.as_bytes());
        fnv_write_bytes(&mut h, dt.profile.as_bytes());
        fnv_write_bytes(&mut h, dt.pack_slug.as_deref().unwrap_or("").as_bytes());
        fnv_write_u64(&mut h, u64::from(dt.rating.unwrap_or(0)));
        fnv_write_u64(&mut h, u64::from(dt.exclude_from_core_taste));
        fnv_write_bytes(&mut h, dt.culture_bucket.as_deref().unwrap_or("").as_bytes());
        if let Some(ref reason) = dt.reason {
            fnv_write_u64(&mut h, 1);
            if let Ok(json) = serde_json::to_vec(reason.as_ref()) {
                fnv_write_bytes(&mut h, &json);
            }
        } else {
            fnv_write_u64(&mut h, 0);
        }
    }
    h
}

fn fingerprint_definition(def: &ContextualMixDefinition) -> u64 {
    let mut h = FNV_OFFSET_BASIS;
    fnv_write_bytes(&mut h, def.slug.as_bytes());
    fnv_write_bytes(&mut h, def.kind.as_str().as_bytes());
    fnv_write_u64(&mut h, u64::from(def.built_in));
    fnv_write_u64(&mut h, u64::from(def.target_tracks));
    fnv_write_u64(&mut h, u64::from(def.owned_ratio.to_bits()));
    fnv_write_u64(&mut h, def.theme_tags.len() as u64);
    for tag in &def.theme_tags {
        fnv_write_bytes(&mut h, tag.as_bytes());
    }
    fnv_write_u64(&mut h, def.international_queries.len() as u64);
    for query in &def.international_queries {
        fnv_write_bytes(&mut h, query.as_bytes());
    }
    if let Some(ref rules) = def.selection_rules {
        fnv_write_u64(&mut h, 1);
        if let Ok(json) = serde_json::to_vec(rules) {
            fnv_write_bytes(&mut h, &json);
        }
    } else {
        fnv_write_u64(&mut h, 0);
    }
    h
}

pub(crate) fn fingerprint_deleted(deleted: &HashSet<String>) -> u64 {
    let mut ids: Vec<&str> = deleted.iter().map(String::as_str).collect();
    ids.sort_unstable();
    let mut h = FNV_OFFSET_BASIS;
    fnv_write_u64(&mut h, ids.len() as u64);
    for id in ids {
        fnv_write_bytes(&mut h, id.as_bytes());
    }
    h
}

enum MixPlanLookup {
    Hit(Arc<Vec<ContextualMixTrack>>),
    Miss((u64, u64)),
}

fn lookup_cached_mix_plan(key: &MixPlanCacheKey, now: Instant) -> MixPlanLookup {
    let mut state = MIX_PLAN_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = state.entries.get(key) {
        if now.saturating_duration_since(entry.cached_at) < MIX_PLAN_CACHE_TTL {
            return MixPlanLookup::Hit(Arc::clone(&entry.tracks));
        }
    }
    state
        .entries
        .retain(|_, v| now.saturating_duration_since(v.cached_at) < MIX_PLAN_CACHE_TTL);
    MixPlanLookup::Miss(state.token_for(&key.user_id))
}

fn store_cached_mix_plan(
    key: MixPlanCacheKey,
    token_before: (u64, u64),
    tracks: Arc<Vec<ContextualMixTrack>>,
    now: Instant,
) {
    let mut state = MIX_PLAN_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if state.token_for(&key.user_id) != token_before {
        return;
    }
    if state.entries.len() >= MAX_CACHED_MIX_PLANS && !state.entries.contains_key(&key) {
        if let Some(oldest_key) = state
            .entries
            .iter()
            .min_by_key(|(_, v)| v.cached_at)
            .map(|(k, _)| k.clone())
        {
            state.entries.remove(&oldest_key);
        }
    }
    state.entries.insert(
        key,
        CachedMixPlan {
            tracks,
            cached_at: now,
        },
    );
}

enum TasteIslandsLookup {
    Hit(Arc<Vec<MaterializedTasteIsland>>),
    Miss((u64, u64)),
}

fn lookup_cached_taste_islands(
    key: &TasteIslandsCacheKey,
    now: Instant,
) -> TasteIslandsLookup {
    let mut state = TASTE_ISLANDS_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = state.entries.get(key) {
        if now.saturating_duration_since(entry.cached_at) < MIX_PLAN_CACHE_TTL {
            return TasteIslandsLookup::Hit(Arc::clone(&entry.islands));
        }
    }
    state
        .entries
        .retain(|_, v| now.saturating_duration_since(v.cached_at) < MIX_PLAN_CACHE_TTL);
    TasteIslandsLookup::Miss(state.token_for(&key.user_id))
}

fn store_cached_taste_islands(
    key: TasteIslandsCacheKey,
    token_before: (u64, u64),
    islands: Arc<Vec<MaterializedTasteIsland>>,
    now: Instant,
) {
    let mut state = TASTE_ISLANDS_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if state.token_for(&key.user_id) != token_before {
        return;
    }
    if state.entries.len() >= MAX_CACHED_TASTE_ISLANDS && !state.entries.contains_key(&key) {
        if let Some(oldest_key) = state
            .entries
            .iter()
            .min_by_key(|(_, v)| v.cached_at)
            .map(|(k, _)| k.clone())
        {
            state.entries.remove(&oldest_key);
        }
    }
    state.entries.insert(
        key,
        CachedTasteIslands {
            islands,
            cached_at: now,
        },
    );
}

fn normalize_suffix(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
}

fn normalize_content_type(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn suffix_from_path(path: &str) -> Option<String> {
    std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::trim)
        .filter(|ext| !ext.is_empty())
        .map(|ext| ext.to_ascii_lowercase())
}

/// Clears stale `song_id` values on pending discovery tracks when the stored `song_id` no longer
/// exists in the live `library` snapshot (e.g. deleted or rescanned under a new ID), so subsequent
/// reconciliation can re-match them and mixes never emit unplayable rows.
pub(crate) async fn clear_stale_discovery_song_ids_in(
    db: &SqlitePool,
    library: &[SubsonicSong],
    tracks: &mut [DiscoveryTrack],
) -> usize {
    if tracks.is_empty() {
        return 0;
    }
    let live_ids: HashSet<&str> = library.iter().map(|s| s.id.as_str()).collect();
    let mut cleared = 0usize;
    for track in tracks.iter_mut() {
        if track.status != DiscoveryStatus::Pending {
            continue;
        }
        let Some(song_id) = track.song_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        if !live_ids.contains(song_id) {
            if let Err(e) = DiscoveryTrackRow::clear_song_id_in(db, &track.id).await {
                warn!(
                    "Failed to clear stale song_id '{}' for discovery track '{}': {}",
                    song_id, track.id, e
                );
            }
            track.song_id = None;
            cleared += 1;
        }
    }
    cleared
}

/// Reads `user_id`'s stored `UserCultureProfile`, or returns sensible defaults if unset.
pub(crate) async fn get_culture_profile_in(
    db: &SqlitePool,
    user_id: &str,
) -> Result<UserCultureProfile, Failure> {
    UserCultureProfileRow::get_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))
        .map(|opt| opt.unwrap_or_default())
}

/// Updates explicit fields of `user_id`'s `UserCultureProfile` while preserving inferred fields.
pub(crate) async fn update_culture_profile_in(
    db: &SqlitePool,
    user_id: &str,
    req: UpdateCultureProfileRequest,
) -> Result<UserCultureProfile, Failure> {
    update_culture_profile_with_geocoder_in(db, user_id, req, |query, preferred| async move {
        crate::core::weather::geocode_city(&query, preferred.as_deref()).await
    })
    .await
}

/// Inner implementation of [`update_culture_profile_in`] with an injectable geocoder for offline tests.
pub(crate) async fn update_culture_profile_with_geocoder_in<F, Fut>(
    db: &SqlitePool,
    user_id: &str,
    req: UpdateCultureProfileRequest,
    geocode: F,
) -> Result<UserCultureProfile, Failure>
where
    F: FnOnce(String, Option<String>) -> Fut,
    Fut: std::future::Future<Output = Result<crate::core::weather::WeatherLocation, Failure>>,
{
    let mut current = get_culture_profile_in(db, user_id).await?;
    if let Some(country) = req.home_country {
        let trimmed = country.trim();
        current.home_country = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_ascii_uppercase())
        };
    }
    if let Some(langs) = req.preferred_languages {
        current.preferred_languages = langs
            .into_iter()
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| !l.is_empty())
            .collect();
    }
    if let Some(ratio) = req.local_culture_ratio {
        if !(0.0..=1.0).contains(&ratio) {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "local_culture_ratio must be between 0.0 and 1.0",
            ));
        }
        current.local_culture_ratio = ratio;
    }
    if let Some(city_raw) = req.weather_city {
        let trimmed = city_raw.trim();
        if trimmed.is_empty() {
            current.weather_city = None;
            current.weather_lat = None;
            current.weather_lon = None;
        } else {
            if trimmed.chars().count() > crate::core::weather::MAX_WEATHER_CITY_CHARS {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!(
                        "weather_city must be at most {} characters",
                        crate::core::weather::MAX_WEATHER_CITY_CHARS
                    ),
                ));
            }
            let already_resolved = current
                .weather_city
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(trimmed))
                && current.weather_lat.is_some_and(|lat| {
                    lat.is_finite() && (-90.0..=90.0).contains(&lat)
                })
                && current.weather_lon.is_some_and(|lon| {
                    lon.is_finite() && (-180.0..=180.0).contains(&lon)
                });
            if !already_resolved {
                let preferred_country = current.effective_country().map(str::to_string);
                let loc = geocode(trimmed.to_string(), preferred_country).await?;
                if !loc.lat.is_finite()
                    || !loc.lon.is_finite()
                    || !(-90.0..=90.0).contains(&loc.lat)
                    || !(-180.0..=180.0).contains(&loc.lon)
                {
                    return Err(Failure::new(
                        FailureCode::InvalidInput,
                        Stage::Input,
                        RetryAdvice::NotRetryable,
                        "Geocoded coordinates are out of valid range",
                    ));
                }
                current.weather_city = Some(loc.label.unwrap_or_else(|| trimmed.to_string()));
                current.weather_lat = Some(loc.lat);
                current.weather_lon = Some(loc.lon);
            }
        }
    }

    let saved = UserCultureProfileRow::upsert_in(db, user_id, &current)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    crate::events::notify_user(
        &crate::auth::UserId::new(user_id),
        &[shared::events::StateDomain::Mixes],
        None,
        None,
    );
    Ok(saved)
}

/// Validates and normalizes a contextual mix slug (`[a-z0-9_-]`, 2..=48 chars).
fn normalize_slug(raw: &str) -> Result<String, Failure> {
    let slug = raw.trim().to_ascii_lowercase();
    let valid = (2..=48).contains(&slug.len())
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !valid {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Mix slug must be 2–48 lowercase ASCII letters, digits, hyphens, or underscores",
        ));
    }
    Ok(slug)
}

/// Normalizes a mix slug while mapping legacy seasonal aliases consistently across all endpoints.
fn canonical_slug(raw: &str) -> Result<String, Failure> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "noel" | "holiday" => Ok("winter_holiday".to_string()),
        "nye" => Ok("new_years_eve".to_string()),
        other => normalize_slug(other),
    }
}

// These routes are already in use even without a row in contextual_mix_definitions.
pub(super) fn reserved_mix_slug(slug: &str) -> bool {
    is_taste_island_slug(slug)
        || rolling_profile_for_slug(slug).is_some()
        || canonical_slug(slug).is_ok_and(|canonical| canonical != slug)
}

/// Normalizes a Subsonic/DB rating into `1..=5` (`0` means unrated -> `None`).
pub(crate) fn normalized_rating(raw: Option<u8>) -> Option<u8> {
    raw.filter(|&r| (1..=5).contains(&r))
}

/// True when `path` sits inside a staged `Discovery/` directory (delegates to the shared
/// path classifier so owned albums titled `Discovery`, such as
/// `Daft Punk/Discovery/01 One More Time.flac`, are never misclassified as staged).
pub(crate) fn is_staged_discovery_path(path: &str) -> bool {
    shared::recommendation::is_discovery_path(path)
}

/// Hydrates `DiscoveryTrack.rating` from Navidrome songs when `song_id` matches,
/// falling back to the stored DB rating (with `0` normalized to `None`).
pub(crate) fn hydrate_discovery_ratings(library: &[SubsonicSong], tracks: &mut [DiscoveryTrack]) {
    if tracks.is_empty() {
        return;
    }
    let rating_by_song_id: HashMap<&str, u8> = library
        .iter()
        .filter_map(|s| normalized_rating(s.user_rating).map(|r| (s.id.as_str(), r)))
        .collect();
    for track in tracks.iter_mut() {
        let nav_rating = track
            .song_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(|id| rating_by_song_id.get(id).copied());
        track.rating = nav_rating.or_else(|| normalized_rating(track.rating));
    }
}

/// True when `track` is a pending discovery track missing its Navidrome `song_id`.
pub(crate) fn needs_song_id_reconciliation(track: &DiscoveryTrack) -> bool {
    track.status == DiscoveryStatus::Pending
        && track.song_id.as_deref().is_none_or(str::is_empty)
}

/// Normalizes path separators to `/`, collapses duplicate slashes, and strips trailing `/`.
fn normalize_slash_path(raw: &str) -> String {
    let replaced = raw.replace('\\', "/");
    let mut out = String::with_capacity(replaced.len());
    let mut prev_slash = false;
    for ch in replaced.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    if out.len() > 1 {
        while out.ends_with('/') && out.len() > 1 {
            out.pop();
        }
    }
    out
}

enum SongLocation<'a> {
    Local(PathBuf),
    Unplaced(&'a Path),
}

/// Only resolve songs with a filename present in the candidate set.
fn local_song_path<'a>(
    song: &'a SubsonicSong,
    names: &HashSet<OsString>,
    learned: &[NavidromeLibraryRow],
    music_path: Option<&Path>,
) -> Option<SongLocation<'a>> {
    let native = song.native_library.as_ref()?;
    let relative = song.path.as_deref().and_then(paths::inside)?;
    relative.file_name().filter(|name| names.contains(*name))?;
    Some(
        match paths::library_root(native.id, &native.path, learned, music_path) {
            Some(root) => SongLocation::Local(root.join(relative)),
            None => SongLocation::Unplaced(relative),
        },
    )
}

fn is_disc_subfolder(seg: &str) -> bool {
    let lower = seg.trim().to_ascii_lowercase();
    for prefix in ["disc", "disk", "cd"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let trimmed = rest.trim_start_matches([' ', '-', '_', '.']);
            if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

/// Extracts the subpath starting at the matching `Discovery` staging segment (case-insensitive),
/// e.g. `"/music/alice/Discovery/Balanced/01.flac"` -> `Some("Discovery/Balanced/01.flac")`.
/// Returns `None` for owned albums named `Discovery` (such as
/// `"Daft Punk/Discovery/01 One More Time.flac"`).
fn discovery_suffix(norm_path: &str) -> Option<&str> {
    if !shared::recommendation::is_discovery_path(norm_path) {
        return None;
    }
    let mut non_empty: Vec<(usize, &str)> = Vec::new();
    let mut offset = 0usize;
    for seg in norm_path.split('/') {
        let trimmed = seg.trim();
        if !trimmed.is_empty() && trimmed != "." {
            non_empty.push((offset, trimmed));
        }
        offset += seg.len() + 1;
    }
    if non_empty.len() < 2 {
        return None;
    }
    if non_empty[0].1.eq_ignore_ascii_case("discovery") {
        return Some(&norm_path[non_empty[0].0..]);
    }
    for (idx, &(byte_offset, seg)) in non_empty.iter().enumerate().skip(1) {
        if seg.eq_ignore_ascii_case("discovery")
            && idx + 2 < non_empty.len()
            && !is_disc_subfolder(non_empty[idx + 1].1)
        {
            return Some(&norm_path[byte_offset..]);
        }
    }
    None
}

/// Returns true when a normalized Navidrome song path looks like Navidrome's synthetic
/// `ReportRealPath=false` metadata path (`{Artist}/{Album}/{Title}.{ext}` or
/// `{Artist}/{Album}/{Track} - {Title}.{ext}`), rather than a real filesystem path.
fn is_likely_fake_navidrome_path(
    song: &SubsonicSong,
    song_norm: &str,
    known_prefixes: &[String],
) -> bool {
    if song_norm.starts_with('/') || song_norm.as_bytes().get(1) == Some(&b':') {
        return false;
    }
    if is_staged_discovery_path(song_norm) {
        return false;
    }
    let norm_lower = song_norm.to_ascii_lowercase();
    for prefix in known_prefixes {
        let bare = prefix.trim_end_matches('/');
        if !prefix.is_empty()
            && norm_lower.starts_with(prefix.as_str())
            && song
                .artist
                .as_deref()
                .is_none_or(|a| !a.eq_ignore_ascii_case(bare))
        {
            return false;
        }
    }
    let segs: Vec<&str> = song_norm.split('/').filter(|s| !s.is_empty()).collect();
    // Navidrome's fakePath is `{AlbumArtist}/{Album}/{Track} - {Title}.{ext}` (2-3 segments).
    if !(2..=3).contains(&segs.len()) {
        return false;
    }
    let filename = segs[segs.len() - 1];
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);
    let title_key = discovery_name(&song.title);
    if !title_key.is_empty() && !discovery_name(stem).contains(&title_key) {
        return false;
    }
    true
}

/// Joins a normalized root directory with a normalized relative subpath.
fn join_norm(root: &str, rel: &str) -> String {
    let r = root.trim_end_matches('/');
    let p = rel.trim_start_matches('/');
    if r.is_empty() {
        format!("/{p}")
    } else if p.is_empty() {
        r.to_string()
    } else {
        format!("{r}/{p}")
    }
}

#[derive(Default)]
pub(crate) struct DiscoveryMatches {
    pub assigned: usize,
    pub ambiguous: bool,
    pub untold: HashSet<String>,
}

/// Revalidate even live IDs against their library's current local root. Never use a suffix,
/// title or artist to move a native song between libraries. A path shared by multiple tracks
/// or songs is ambiguous, including when two library mappings point at the same local root.
pub(crate) async fn reconcile_native_discovery_song_ids_in(
    db: &SqlitePool,
    library: &[SubsonicSong],
    music_path: Option<&Path>,
    tracks: &mut [DiscoveryTrack],
) -> Result<DiscoveryMatches, Failure> {
    let mut candidates = HashMap::new();
    let mut ambiguous = HashSet::new();
    for track in tracks
        .iter()
        .filter(|t| t.status == DiscoveryStatus::Pending)
    {
        let path = Path::new(&track.path);
        if candidates.insert(path.to_owned(), None).is_some() {
            ambiguous.insert(path.to_owned());
        }
    }
    if candidates.is_empty() {
        return Ok(DiscoveryMatches::default());
    }
    let filenames: HashSet<_> = candidates
        .keys()
        .filter_map(|path| path.file_name().map(ToOwned::to_owned))
        .collect();
    let learned = NavidromeLibraryRow::all_in(db)
        .await
        .map_err(|e| database_failure(Stage::LibraryCheck, e))?;
    let mut hidden = HashSet::new();
    for song in library {
        let local = match local_song_path(song, &filenames, &learned, music_path) {
            Some(SongLocation::Local(path)) => path,
            None => continue,
            Some(SongLocation::Unplaced(relative)) => {
                hidden.insert(relative);
                continue;
            }
        };
        let Some(slot) = candidates.get_mut(&local) else {
            continue;
        };
        if slot.replace(song.id.as_str()).is_some() {
            ambiguous.insert(local);
        }
    }

    let mut untold = HashSet::new();
    let mut reconciled = 0;
    for track in tracks
        .iter_mut()
        .filter(|t| t.status == DiscoveryStatus::Pending)
    {
        let path = Path::new(&track.path);
        if paths::could_be_unplaced(path, &hidden) {
            // Keep the stored association until it can be checked, but do not act on it.
            untold.insert(track.id.clone());
            track.song_id = None;
            continue;
        }
        let matched = candidates[path].filter(|_| !ambiguous.contains(path));
        if track.song_id.as_deref() == matched {
            continue;
        }
        let _rating = crate::core::ratings::lock_rating(&track.id).await;
        // A marker belongs to the rated song, not whichever ID a scan
        // assigns to the same path next. Restore it even after a gap or
        // when two live IDs trade places in the same scan.
        let (rating,) = sqlx::query_as::<_, (Option<i64>,)>(
            "UPDATE discovery_tracks SET song_id = ?1, \
                 rating = (SELECT o.rating FROM discovery_rating_origins o \
                           WHERE o.folder_id = discovery_tracks.folder_id AND o.song_id = ?1), \
                 rating_unconfirmed = COALESCE((SELECT o.unconfirmed FROM discovery_rating_origins o \
                           WHERE o.folder_id = discovery_tracks.folder_id AND o.song_id = ?1), 0) \
             WHERE id = ?2 AND folder_id = ?3 AND status = 'Pending' AND path = ?4 \
             AND (song_id IS ?5 OR song_id IS ?1) RETURNING rating",
        )
        .bind(matched)
        .bind(&track.id)
        .bind(&track.folder_id)
        .bind(&track.path)
        .bind(track.song_id.as_deref())
        .fetch_optional(db)
        .await
        .map_err(|e| database_failure(Stage::LibraryCheck, e))?
        .ok_or_else(crate::core::discovery::track_not_pending)?;
        track.song_id = matched.map(str::to_owned);
        track.rating = rating.map(|r| r as u8);
        if matched.is_some() {
            reconciled += 1;
        }
    }
    Ok(DiscoveryMatches {
        assigned: reconciled,
        ambiguous: !ambiguous.is_empty(),
        untold,
    })
}

/// The songs `user_id` keeps in the seasonal mixes of now, each with the id `catalog` lists its file
/// under, or the staged song's id until Navidrome scans the move. The others left the library.
async fn kept_for_mixes_in(
    db: &SqlitePool,
    user_id: &str,
    catalog: Option<&UserCatalog>,
    music_path: Option<&Path>,
    now: chrono::DateTime<Utc>,
) -> Result<Arc<Vec<DiscoveryTrack>>, Failure> {
    let failed = |e| database_failure(Stage::LibraryCheck, e);
    let mut kept = kept_this_season_in(db, user_id, now).await.map_err(failed)?;
    if let Some(catalog) = catalog.filter(|_| !kept.is_empty()) {
        let names: HashSet<_> = (kept.iter())
            .filter_map(|t| Path::new(&t.path).file_name().map(ToOwned::to_owned))
            .collect();
        let learned = NavidromeLibraryRow::all_in(db).await.map_err(failed)?;
        let listed: HashMap<PathBuf, &str> = (catalog.subsonic.iter())
            .filter_map(
                |s| match local_song_path(s, &names, &learned, music_path)? {
                    SongLocation::Local(path) => Some((path, s.id.as_str())),
                    SongLocation::Unplaced(_) => None,
                },
            )
            .collect();
        kept.retain_mut(|track| {
            if let Some(id) = listed.get(Path::new(&track.path)) {
                track.song_id = Some(id.to_string());
            }
            track.song_id.as_deref().is_some_and(|id| catalog.get(id).is_some())
        });
    }
    Ok(Arc::new(kept))
}

/// Refresh all native IDs before looking up ratings, even when every pending track has an ID.
/// Subsonic-only catalogs lack library identities and may contain generated metadata paths.
pub(crate) async fn reconcile_discovery_song_ids_in(
    db: &SqlitePool,
    library: &[SubsonicSong],
    music_path: Option<&Path>,
    tracks: &mut [DiscoveryTrack],
) -> usize {
    if library.is_empty() || library.iter().any(|song| song.native_library.is_some()) {
        return match reconcile_native_discovery_song_ids_in(db, library, music_path, tracks).await {
            Ok(matches) => matches.assigned,
            Err(e) => {
                warn!("Could not verify discovery tracks: {}", crate::core::logged(&e));
                for track in tracks.iter_mut().filter(|t| t.status == DiscoveryStatus::Pending) {
                    track.song_id = None;
                }
                0
            }
        };
    }

    clear_stale_discovery_song_ids_in(db, library, tracks).await;
    if !tracks.iter().any(needs_song_id_reconciliation) {
        return 0;
    }

    let learned_rows = NavidromeLibraryRow::all_in(db).await.unwrap_or_default();
    let music_root_norm = music_path.map(|p| normalize_slash_path(&p.to_string_lossy()));
    let learned_roots: Vec<(String, String)> = learned_rows
        .iter()
        .map(|row| {
            (
                normalize_slash_path(&row.navidrome_path),
                normalize_slash_path(&row.local_path),
            )
        })
        .collect();

    // Known directory prefixes (e.g. "music/", "alice/") that identify real relative paths.
    let mut known_prefixes: Vec<String> = Vec::new();
    let mut push_prefix = |seg: &str| {
        let s = seg.trim_matches('/').to_ascii_lowercase();
        if !s.is_empty() {
            let p = format!("{s}/");
            if !known_prefixes.contains(&p) {
                known_prefixes.push(p);
            }
        }
    };
    if let Some(ref mp) = music_root_norm {
        if let Some(last) = mp.rsplit('/').find(|s| !s.is_empty()) {
            push_prefix(last);
        }
    }
    for (nav_root, local_root) in &learned_roots {
        if let Some(last) = nav_root.rsplit('/').find(|s| !s.is_empty()) {
            push_prefix(last);
        }
        if let Some(last) = local_root.rsplit('/').find(|s| !s.is_empty()) {
            push_prefix(last);
        }
    }
    for track in tracks.iter() {
        let tnorm = normalize_slash_path(&track.path);
        for seg in tnorm.split('/') {
            if seg.eq_ignore_ascii_case("discovery") {
                break;
            }
            if !seg.is_empty() {
                push_prefix(seg);
            }
        }
    }

    let mut exact_local: HashMap<String, Option<&str>> = HashMap::new();
    let mut relative_discovery: Vec<(String, &str)> = Vec::new();
    let mut disc_suffix_exact: HashMap<String, Vec<(&str, String)>> = HashMap::new();
    let mut disc_suffix_lower: HashMap<String, Vec<(&str, String)>> = HashMap::new();
    let mut disc_by_key: HashMap<String, Vec<(&str, String)>> = HashMap::new();
    let mut all_by_key: HashMap<String, Vec<&str>> = HashMap::new();
    let mut any_discovery_path = false;
    let mut library_has_real_paths = false;

    for song in library {
        let key = CandidateSet::key(song.artist.as_deref().unwrap_or(""), &song.title);
        all_by_key.entry(key.clone()).or_default().push(song.id.as_str());

        let Some(raw_path) = song.path.as_deref().filter(|p| !p.trim().is_empty()) else {
            continue;
        };
        let song_norm = normalize_slash_path(raw_path);
        if !is_likely_fake_navidrome_path(song, &song_norm, &known_prefixes) {
            library_has_real_paths = true;
        }
        let id = Some(song.id.as_str());
        let mut index = |path: String| {
            let hit = exact_local.entry(path).or_insert(id);
            if *hit != id {
                *hit = None;
            }
        };
        index(song_norm.clone());
        if !song_norm.starts_with('/') {
            // A relative Subsonic path cannot be assigned to arbitrary learned libraries.
            if let Some(ref mp) = music_root_norm {
                index(join_norm(mp, &song_norm));
            }
        } else {
            for (nav_root, local_root) in &learned_roots {
                let prefix = if nav_root == "/" {
                    "/".to_string()
                } else {
                    format!("{nav_root}/")
                };
                if let Some(rel) = song_norm.strip_prefix(&prefix) {
                    index(join_norm(local_root, rel));
                }
            }
        }

        if let Some(suffix) = discovery_suffix(&song_norm) {
            any_discovery_path = true;
            if !song_norm.starts_with('/') {
                relative_discovery.push((song_norm.clone(), song.id.as_str()));
            }
            disc_suffix_exact
                .entry(suffix.to_string())
                .or_default()
                .push((song.id.as_str(), song_norm.clone()));
            disc_suffix_lower
                .entry(suffix.to_lowercase())
                .or_default()
                .push((song.id.as_str(), song_norm.clone()));
            disc_by_key
                .entry(key)
                .or_default()
                .push((song.id.as_str(), song_norm));
        }
    }

    let mut used_song_ids: HashSet<String> = tracks
        .iter()
        .filter_map(|t| t.song_id.as_deref().filter(|s| !s.is_empty()))
        .map(str::to_string)
        .collect();

    let pick_discovery_candidate =
        |candidates: &[(&str, String)], track: &DiscoveryTrack, used: &HashSet<String>| -> Option<String> {
            let available: Vec<&(&str, String)> = candidates
                .iter()
                .filter(|(id, _)| !used.contains(*id))
                .collect();
            if available.len() == 1 {
                return Some(available[0].0.to_string());
            }
            if available.is_empty() {
                return None;
            }
            // Prefer a candidate whose path contains the track's pack_slug or profile folder.
            let bucket = track
                .pack_slug
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(track.profile.as_str());
            let bucket_seg = format!("/{}/", bucket.to_lowercase());
            let narrowed: Vec<&(&str, String)> = available
                .iter()
                .copied()
                .filter(|(_, p)| format!("/{}/", p.to_lowercase()).contains(&bucket_seg))
                .collect();
            if narrowed.len() == 1 {
                return Some(narrowed[0].0.to_string());
            }
            None
        };

    let mut reconciled = 0usize;
    for track in tracks.iter_mut() {
        if !needs_song_id_reconciliation(track) {
            continue;
        }
        let track_norm = normalize_slash_path(&track.path);
        let track_disc_suffix = discovery_suffix(&track_norm);

        // 1. Primary: path match (filtered against already-used song_ids)
        let mut matched_id = match exact_local.get(&track_norm) {
            Some(None) => continue,
            Some(Some(id)) if !used_song_ids.contains(*id) => Some((*id).to_string()),
            _ => None,
        };

        if matched_id.is_none() {
            // Relative Navidrome path suffix (e.g. `alice/Discovery/Balanced/01.flac` inside `/music/alice/...`)
            let rel_hits: Vec<&str> = relative_discovery
                .iter()
                .filter(|(rel, id)| {
                    !used_song_ids.contains(*id)
                        && (track_norm == *rel
                            || track_norm
                                .strip_suffix(rel.as_str())
                                .is_some_and(|prefix| prefix.ends_with('/')))
                })
                .map(|(_, id)| *id)
                .collect();
            if rel_hits.len() == 1 {
                matched_id = Some(rel_hits[0].to_string());
            }
        }

        if matched_id.is_none() {
            if let Some(suffix) = track_disc_suffix {
                if let Some(cands) = disc_suffix_exact.get(suffix) {
                    matched_id = pick_discovery_candidate(cands, track, &used_song_ids);
                }
                if matched_id.is_none() {
                    if let Some(cands) = disc_suffix_lower.get(&suffix.to_lowercase()) {
                        matched_id = pick_discovery_candidate(cands, track, &used_song_ids);
                    }
                }
            }
        }

        // 2. Secondary: Discovery-scoped (artist, title) match
        if matched_id.is_none() {
            let key = CandidateSet::key(&track.artist, &track.title);
            if let Some(cands) = disc_by_key.get(&key) {
                matched_id = pick_discovery_candidate(cands, track, &used_song_ids);
            }
        }

        // 3. Fallback: unique (artist, title) across library ONLY when ReportRealPath is disabled
        // (i.e. library carries no Discovery/ paths AND no real filesystem paths).
        if matched_id.is_none() && !any_discovery_path && !library_has_real_paths {
            let key = CandidateSet::key(&track.artist, &track.title);
            if let Some(ids) = all_by_key.get(&key) {
                if ids.len() == 1 && !used_song_ids.contains(ids[0]) {
                    matched_id = Some(ids[0].to_string());
                }
            }
        }

        if let Some(song_id) = matched_id {
            if let Err(e) = DiscoveryTrackRow::update_song_id_in(db, &track.id, &song_id).await {
                warn!(
                    "Failed to persist reconciled song_id '{}' for discovery track '{}': {}",
                    song_id, track.id, e
                );
            }
            used_song_ids.insert(song_id.clone());
            track.song_id = Some(song_id);
            reconciled += 1;
        }
    }

    reconciled
}

/// Lazily fetches the caller's Navidrome library ONLY when at least one pending track in `tracks`
/// is missing its `song_id`, then runs `reconcile_discovery_song_ids_in`. Gracefully skips when
/// Navidrome is unlinked or unreachable so listing endpoints never fail.
#[cfg(test)]
pub(crate) async fn maybe_reconcile_discovery_song_ids_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    user_id: &str,
    tracks: &mut [DiscoveryTrack],
) -> usize {
    if !tracks.iter().any(needs_song_id_reconciliation) {
        return 0;
    }
    let navi = match navidrome.navidrome_of(&UserId::new(user_id)).await {
        Ok(client) => client,
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => return 0,
        Err(e) => {
            warn!(
                "Could not resolve Navidrome client to reconcile discovery song_ids for user {}: {}",
                user_id, e
            );
            return 0;
        }
    };
    let catalog = match fetch_user_catalog_cached(user_id, &navi).await {
        Ok(catalog) => catalog,
        Err(e) => {
            warn!(
                "Could not fetch Navidrome songs to reconcile discovery song_ids for user {}: {}",
                user_id, e
            );
            return 0;
        }
    };
    reconcile_discovery_song_ids_in(db, &catalog.subsonic, music_path, tracks).await
}

/// Reconciles missing `song_id` values on pending `tracks` AND hydrates live `rating` values from
/// Navidrome (falling back to DB `row.rating`). Gracefully skips when Navidrome is unlinked or
/// unreachable so listing endpoints never fail. Returns the fetched [`UserCatalog`] when available
/// so callers can reuse it without duplicate Navidrome fetches.
pub(crate) async fn reconcile_and_hydrate_discovery_tracks_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    user_id: &str,
    tracks: &mut [DiscoveryTrack],
) -> Option<Arc<UserCatalog>> {
    if tracks.is_empty() {
        return None;
    }
    for track in tracks.iter_mut() {
        track.rating = normalized_rating(track.rating);
    }
    let navi = match navidrome.navidrome_of(&UserId::new(user_id)).await {
        Ok(client) => client,
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => return None,
        Err(e) => {
            warn!(
                "Could not resolve Navidrome client to hydrate discovery tracks for user {}: {}",
                user_id, e
            );
            return None;
        }
    };
    let catalog = match fetch_user_catalog_cached(user_id, &navi).await {
        Ok(catalog) => catalog,
        Err(e) => {
            warn!(
                "Could not fetch Navidrome songs to hydrate discovery tracks for user {}: {}",
                user_id, e
            );
            return None;
        }
    };
    reconcile_discovery_song_ids_in(db, &catalog.subsonic, music_path, tracks).await;
    hydrate_discovery_ratings(&catalog.subsonic, tracks);
    Some(catalog)
}

/// Lists all contextual mix definitions visible to `ctx` (built-ins + global + caller's custom mixes),
/// with the caller's `enabled_override` applied to `enabled`.
pub(crate) async fn list_mix_definitions_in(
    db: &SqlitePool,
    ctx: &UserCtx,
) -> Result<Vec<ContextualMixDefinition>, Failure> {
    let mut defs = ContextualMixDefinitionRow::list_visible_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let states = ContextualMixStateRow::list_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let overrides: HashMap<&str, bool> = states
        .iter()
        .filter_map(|s| s.enabled_override.map(|v| (s.slug.as_str(), v != 0)))
        .collect();
    for def in &mut defs {
        if let Some(&ov) = overrides.get(def.slug.as_str()) {
            def.enabled = ov;
        }
    }
    Ok(defs)
}

/// Serialize definition edits with the final import of a song into this mix.
async fn lock_mix(slug: &str) -> tokio::sync::OwnedMutexGuard<()> {
    crate::core::playlists::lock(&format!("contextual-mix:{slug}")).await
}

/// A playlist request can outlive the definition that supplied its name and rules.
pub(crate) async fn lock_current_mix(
    db: &SqlitePool,
    mix: &ContextualMixDefinition,
) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>, String> {
    let guard = lock_mix(&mix.slug).await;
    let current = ContextualMixDefinitionRow::current_in(db, &mix.slug).await?;
    Ok((current.as_ref() == Some(mix)).then_some(guard))
}

/// Recheck the listener's switches and the selection that started this download.
/// Presentation edits do not change which songs belong in the mix.
pub(crate) async fn lock_seasonal_import(
    db: &SqlitePool,
    user_id: &str,
    mix: &ContextualMixDefinition,
) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>, String> {
    let guard = lock_mix(&mix.slug).await;
    let Some(mut current) = ContextualMixDefinitionRow::current_in(db, &mix.slug).await? else {
        return Ok(None);
    };
    current.custom_name.clone_from(&mix.custom_name);
    current
        .custom_description
        .clone_from(&mix.custom_description);
    if &current != mix {
        return Ok(None);
    }

    let settings = UserSettings::get_in(db, user_id).await?;
    if !settings.discovery_enabled || !settings.discovery_seasonal_enabled {
        return Ok(None);
    }
    let state = ContextualMixStateRow::get_in(db, user_id, &mix.slug).await?;
    Ok((state.and_then(|s| s.enabled_override) != Some(0)).then_some(guard))
}

/// Creates or updates a contextual mix definition.
/// - Non-admins create/update private mixes (`owner_user_id = Some(ctx.user_id)`).
/// - Admins may also create/update global mixes (`req.global == true`) or edit built-in parameters.
pub(crate) async fn upsert_mix_definition_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: UpsertContextualMixRequest,
) -> Result<ContextualMixDefinition, Failure> {
    save_mix_definition_in(db, ctx, req, MixEditor::Definition).await
}

pub(super) enum MixEditor {
    Definition,
    PersonalMood,
}

pub(super) async fn save_mix_definition_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: UpsertContextualMixRequest,
    editor: MixEditor,
) -> Result<ContextualMixDefinition, Failure> {
    if req.kind == ContextualMixKind::Rolling {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Custom contextual mixes must have kind 'seasonal' or 'moment'",
        ));
    }
    if req.global && !ctx.role.is_admin() {
        return Err(Failure::new(
            FailureCode::PermissionNotGranted,
            Stage::Input,
            RetryAdvice::NotRetryable,
            crate::server_fns::guard::ADMIN_ONLY,
        ));
    }

    if let Some(ref cal) = req.calendar_window {
        if !cal.is_valid() {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Invalid calendar_window: months must be 1..=12 and days valid for their month",
            ));
        }
    }
    if let Some(ref hw) = req.hour_window {
        if !hw.is_valid() {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "Invalid hour_window: hours must be in 0..=23",
            ));
        }
    }
    if req.days_of_week.iter().any(|&d| !(1..=7).contains(&d)) {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Invalid days_of_week: values must be ISO weekdays in 1..=7",
        ));
    }
    let mut days_of_week = req.days_of_week;
    days_of_week.sort_unstable();
    days_of_week.dedup();

    let mut selection_rules = req.selection_rules;
    if let Some(ref mut rules) = selection_rules {
        if let Some((start, end)) = rules.year_range {
            if start > end {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "Invalid selection_rules.year_range: start year must be <= end year",
                ));
            }
        }
        if let Some(min_rating) = rules.min_rating {
            if !(1..=5).contains(&min_rating) {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "Invalid selection_rules.min_rating: must be in 1..=5",
                ));
            }
        }
        const MAX_RULE_DAYS: u32 = 36_500;
        if let Some(days) = rules.not_played_days {
            if days > MAX_RULE_DAYS {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!(
                        "Invalid selection_rules.not_played_days: must be <= {MAX_RULE_DAYS}"
                    ),
                ));
            }
        }
        if let Some(days) = rules.added_within_days {
            if days > MAX_RULE_DAYS {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!(
                        "Invalid selection_rules.added_within_days: must be <= {MAX_RULE_DAYS}"
                    ),
                ));
            }
        }
        if let Some(ref accent) = rules.accent {
            let trimmed = accent.trim();
            if trimmed.len() > 24 {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "Invalid selection_rules.accent: must be at most 24 characters",
                ));
            }
            rules.accent = (!trimmed.is_empty()).then(|| trimmed.to_ascii_lowercase());
        }
        if let Some(ref vibe) = rules.vibe {
            rules.vibe = Some(crate::core::vibe::validate_and_normalize_vibe_filter(vibe)?);
        }
    }

    let new_mix = req.slug.trim().is_empty();
    let slug = if new_mix {
        let base_title = req
            .custom_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("custom_mix");
        crate::core::vibe::derive_unique_custom_slug(db, base_title).await?
    } else {
        match editor {
            MixEditor::Definition => canonical_slug(&req.slug)?,
            MixEditor::PersonalMood => normalize_slug(&req.slug)?,
        }
    };
    if is_taste_island_slug(&slug) {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Slug prefix 'taste_island_' is reserved for automatic daily mixes",
        ));
    }
    let _mix = lock_mix(&slug).await;
    let existing = ContextualMixDefinitionRow::get_by_slug_in(db, &slug)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;

    let is_owner = existing.as_ref().is_some_and(|mix| {
        mix.owner_user_id.as_deref() == Some(ctx.user_id.as_str())
    });
    let allowed = match editor {
        MixEditor::Definition => existing.is_none() || is_owner || ctx.role.is_admin(),
        MixEditor::PersonalMood if new_mix => existing.is_none(),
        MixEditor::PersonalMood => is_owner,
    };
    if !allowed {
        return Err(Failure::new(
            FailureCode::PermissionNotGranted,
            Stage::Input,
            RetryAdvice::NotRetryable,
            format!("Mix '{slug}' is unavailable or cannot be modified"),
        ));
    }
    if existing.is_none()
        && DiscoveryTrackRow::has_staged_pack_in(db, &slug, None)
            .await
            .map_err(|e| database_failure(Stage::Input, e))?
    {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            format!("Mix '{slug}' is unavailable or cannot be modified"),
        ));
    }

    let built_in = existing.as_ref().is_some_and(|e| e.built_in);
    let i18n_key = existing
        .as_ref()
        .map(|e| e.i18n_key.clone())
        .unwrap_or_else(|| format!("mix.custom.{slug}"));
    let owner_user_id = if built_in || req.global {
        None
    } else if let Some(ref ex) = existing {
        ex.owner_user_id
            .clone()
            .or_else(|| Some(ctx.user_id.clone()))
    } else {
        Some(ctx.user_id.clone())
    };
    let enabled = req
        .enabled
        .unwrap_or_else(|| existing.as_ref().is_none_or(|e| e.enabled));

    let mut weather_conditions: Vec<WeatherCondition> = Vec::new();
    for cond in req.weather_conditions {
        if !weather_conditions.contains(&cond) {
            weather_conditions.push(cond);
        }
    }

    let def = ContextualMixDefinition {
        slug,
        owner_user_id,
        kind: req.kind,
        i18n_key,
        custom_name: req
            .custom_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        custom_description: req
            .custom_description
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        built_in,
        enabled,
        theme_tags: req
            .theme_tags
            .into_iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect(),
        international_queries: req
            .international_queries
            .into_iter()
            .map(|q| q.trim().to_string())
            .filter(|q| !q.is_empty())
            .collect(),
        calendar_window: req.calendar_window,
        hour_window: req.hour_window,
        days_of_week,
        weather_conditions,
        always_surfaced: req.always_surfaced,
        countries: req
            .countries
            .into_iter()
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty())
            .collect(),
        owned_ratio: if req.owned_ratio.is_finite() {
            req.owned_ratio.clamp(0.0, 1.0)
        } else {
            match req.kind {
                ContextualMixKind::Moment => 0.75,
                ContextualMixKind::Seasonal | ContextualMixKind::Rolling => 0.0,
            }
        },
        default_local_ratio: req
            .default_local_ratio
            .filter(|r| r.is_finite())
            .map(|r| r.clamp(0.0, 1.0)),
        exclude_from_core_taste: req.exclude_from_core_taste,
        offline_priority: req.offline_priority,
        target_tracks: req.target_tracks.clamp(5, 200),
        sync_to_navidrome: req.sync_to_navidrome,
        selection_rules,
    };

    let saved = ContextualMixDefinitionRow::upsert_in(db, &def, existing.is_none())
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    match saved.owner_user_id.as_deref() {
        None => crate::events::notify_all_users(
            &[shared::events::StateDomain::Mixes],
            Some(saved.slug.clone()),
        ),
        Some(owner) => crate::events::notify_user(
            &crate::auth::UserId::new(owner),
            &[shared::events::StateDomain::Mixes],
            None,
            Some(saved.slug.clone()),
        ),
    }
    Ok(saved)
}

/// Deletes a non-built-in custom contextual mix definition owned by `ctx` (or global if admin).
pub(crate) async fn delete_mix_definition_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    slug: &str,
) -> Result<(), Failure> {
    let slug = canonical_slug(slug)?;
    let _mix = lock_mix(&slug).await;
    let existing = ContextualMixDefinitionRow::get_by_slug_in(db, &slug)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?
        .ok_or_else(|| {
            Failure::new(
                FailureCode::UnknownHandle,
                Stage::Input,
                RetryAdvice::NotRetryable,
                format!("Contextual mix '{slug}' not found"),
            )
        })?;

    if existing.built_in {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Built-in mixes cannot be deleted; disable them for your account instead",
        ));
    }

    let is_owner = existing.owner_user_id.as_deref() == Some(ctx.user_id.as_str());
    if !is_owner && !ctx.role.is_admin() {
        return Err(Failure::new(
            FailureCode::PermissionNotGranted,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Only the mix owner or an admin can delete this mix",
        ));
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| database_failure(Stage::Input, e.to_string()))?;
    let ends = crate::core::discovery::save_mix_deadlines_in(&mut tx, &existing)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    ContextualMixDefinitionRow::delete_by_slug_in(
        &mut tx,
        &slug,
        existing.owner_user_id.as_deref(),
        &ends,
    )
    .await
    .map_err(|e| database_failure(Stage::Input, e))?;
    tx.commit()
        .await
        .map_err(|e| database_failure(Stage::Input, e.to_string()))?;
    match existing.owner_user_id.as_deref() {
        None => crate::events::notify_all_users(
            &[shared::events::StateDomain::Mixes],
            Some(slug),
        ),
        Some(owner) => crate::events::notify_user(
            &crate::auth::UserId::new(owner),
            &[shared::events::StateDomain::Mixes],
            None,
            Some(slug),
        ),
    }
    Ok(())
}

/// Enables or disables any visible contextual mix for the caller without affecting other users.
pub(crate) async fn set_mix_enabled_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: SetMixEnabledRequest,
) -> Result<ContextualMixDefinition, Failure> {
    let slug = canonical_slug(&req.slug)?;
    let mut def = ContextualMixDefinitionRow::get_visible_by_slug_in(db, &ctx.user_id, &slug)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?
        .ok_or_else(|| {
            Failure::new(
                FailureCode::UnknownHandle,
                Stage::Input,
                RetryAdvice::NotRetryable,
                format!("Contextual mix '{slug}' not found"),
            )
        })?;
    ContextualMixStateRow::upsert_enabled_override_in(db, &ctx.user_id, &slug, req.enabled)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    def.enabled = req.enabled;
    crate::events::notify_user(
        &ctx.id(),
        &[shared::events::StateDomain::Mixes],
        None,
        Some(def.slug.clone()),
    );
    Ok(def)
}

/// Tokenizes text with diacritic folding and word-boundary splitting (keeping apostrophes joined),
/// so `"Chants de Noël"` -> `["chants", "de", "noel"]` and `"X-Mas"` -> `["x", "mas"]`.
fn fold_tokens(s: &str) -> Vec<String> {
    let folded = shared::recommendation::without_marks(s).to_lowercase();
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            cur.push(ch);
        } else if matches!(ch, '\'' | '\u{2018}' | '\u{2019}') {
            // Keep contractions/possessives joined.
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn token_matches_word(token: &str, keyword: &str) -> bool {
    if token == keyword {
        return true;
    }
    match keyword {
        "weihnachten" | "weihnacht" => token.starts_with("weihnacht"),
        "kerst" => token.starts_with("kerst"),
        "jul" => {
            let base = token.strip_suffix('s').unwrap_or(token);
            token.starts_with("jul")
                && !matches!(
                    base,
                    "july" | "julia" | "julian" | "juliet" | "julius" | "jule" | "julie"
                )
        }
        _ => false,
    }
}

fn tokens_contain_phrase(haystack: &[String], needle: &[String]) -> bool {
    if haystack.is_empty() || needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    if needle.len() == 1 {
        let kw = &needle[0];
        return haystack.iter().any(|tok| token_matches_word(tok, kw));
    }
    haystack.windows(needle.len()).any(|win| win == needle)
}

/// Generic genre/playlist filler words that must not trigger title/album/artist matching on their own.
fn is_generic_text_token(word: &str) -> bool {
    matches!(
        word,
        "hits"
            | "classics"
            | "classic"
            | "songs"
            | "song"
            | "music"
            | "mix"
            | "playlist"
            | "party"
            | "celebration"
            | "fresh"
            | "anthems"
            | "chill"
            | "cozy"
            | "night"
            | "floor"
            | "pop"
            | "rock"
            | "indie"
            | "acoustic"
            | "dance"
            | "electronic"
            | "disco"
            | "funk"
            | "jazz"
            | "folk"
            | "soul"
            | "reggae"
            | "tropical"
            | "dream"
            | "post"
            | "punk"
            | "synthwave"
            | "darkwave"
            | "samba"
            | "salsa"
            | "cumbia"
            | "afrobeats"
            | "mandopop"
            | "cantopop"
            | "kpop"
            | "cpop"
            | "asian"
            | "indian"
            | "bollywood"
            | "bhangra"
            | "festive"
            | "sun"
            | "soaked"
            | "bossa"
            | "nova"
            | "ambient"
            | "chanson"
            | "electro"
            | "shoegaze"
            | "synthpop"
            | "alternative"
            | "trad"
            | "late"
            | "love"
            | "french"
            | "touch"
            | "patrick"
            | "festival"
            | "r"
            | "b"
            | "and"
            | "the"
            | "of"
            | "de"
            | "la"
            | "le"
            | "du"
            | "des"
            | "in"
            | "for"
    )
}

struct SeasonalMatchers {
    genre_phrases: Vec<(String, Vec<String>)>,
    text_phrases: Vec<(String, Vec<String>)>,
    artist_phrases: Vec<(String, Vec<String>)>,
}

impl SeasonalMatchers {
    fn for_definition(def: &ContextualMixDefinition) -> Self {
        let mut genre_phrases: Vec<(String, Vec<String>)> = Vec::new();
        let mut text_phrases: Vec<(String, Vec<String>)> = Vec::new();
        let mut artist_phrases: Vec<(String, Vec<String>)> = Vec::new();

        let push_unique = |list: &mut Vec<(String, Vec<String>)>, raw: &str| {
            let tokens = fold_tokens(raw);
            if tokens.is_empty() {
                return;
            }
            if !list.iter().any(|(_, existing)| existing == &tokens) {
                list.push((raw.to_string(), tokens));
            }
        };

        for tag in &def.theme_tags {
            let tokens = fold_tokens(tag);
            if tokens.is_empty() {
                continue;
            }
            push_unique(&mut genre_phrases, tag);
            let is_genre_only = tokens.iter().all(|t| is_generic_text_token(t))
                || matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "winter"
                        | "spring"
                        | "summer"
                        | "autumn"
                        | "holiday"
                        | "holidays"
                        | "r&b"
                        | "romance"
                );
            if !is_genre_only {
                push_unique(&mut text_phrases, tag);
                push_unique(&mut artist_phrases, tag);
            }
        }

        // Extract meaningful non-generic keywords from international_queries (e.g. "Christmas", "Halloween").
        for query in &def.international_queries {
            for tok in fold_tokens(query) {
                if tok.chars().count() >= 4
                    && !is_generic_text_token(&tok)
                    && !matches!(tok.as_str(), "winter" | "spring" | "summer" | "autumn")
                {
                    push_unique(&mut genre_phrases, &tok);
                    if !matches!(tok.as_str(), "holiday" | "holidays") {
                        push_unique(&mut text_phrases, &tok);
                    }
                }
            }
        }

        let is_winter_holiday = def.slug == "winter_holiday"
            || def
                .theme_tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case("christmas"));
        if is_winter_holiday {
            // Bare "holiday"/"holidays" match genre tags only, never artist/title/album
            // (prevents false positives like Billie Holiday, The Holidays, Green Day "Holiday",
            // Madonna "Holiday").
            const GENRE_ONLY_HOLIDAY: &[&str] = &["holiday", "holidays"];
            const ARTIST_SAFE_HOLIDAY: &[&str] = &[
                "christmas",
                "xmas",
                "santa",
                "santa claus",
                "jingle",
                "jingle bell",
                "jingle bells",
                "silent night",
                "winter wonderland",
                "advent",
                "feliz navidad",
                "navidad",
                "weihnachten",
                "weihnacht",
                "natale",
                "kerst",
                "yuletide",
                "sleigh ride",
                "mistletoe",
                "rudolph",
                "reindeer",
                "stille nacht",
                "white christmas",
                "frosty the snowman",
                "papa noel",
                "chants de noel",
            ];
            // Title/album/genre keywords (excluded from bare artist matching to avoid false
            // positives like "Noel Gallagher", and using specific phrases instead of bare
            // "carol" / "holiday" to avoid Chuck Berry "Carol" or Green Day "Holiday").
            const TITLE_ALBUM_HOLIDAY: &[&str] = &[
                "noel",
                "christmas carol",
                "christmas carols",
                "carol of the bells",
                "holiday carols",
                "christmas holiday",
                "winter holiday",
                "holiday classics",
                "holiday music",
                "holiday favorites",
                "sleigh",
                "yule",
                "nutcracker",
                "holy night",
                "deck the halls",
                "joy to the world",
                "little drummer boy",
                "vive le vent",
                "mon beau sapin",
                "douce nuit",
                "auld lang syne",
            ];
            for kw in GENRE_ONLY_HOLIDAY {
                push_unique(&mut genre_phrases, kw);
            }
            for kw in ARTIST_SAFE_HOLIDAY {
                push_unique(&mut genre_phrases, kw);
                push_unique(&mut text_phrases, kw);
                push_unique(&mut artist_phrases, kw);
            }
            for kw in TITLE_ALBUM_HOLIDAY {
                push_unique(&mut genre_phrases, kw);
                push_unique(&mut text_phrases, kw);
            }
        } else if def.slug == "valentines" {
            // Match Valentine/romance phrases on genre, title, and album only (never bare artist
            // names, preventing false positives like My Bloody Valentine, Bullet for My Valentine,
            // and My Chemical Romance).
            const TITLE_ALBUM_VALENTINES: &[&str] = &[
                "valentine",
                "valentines",
                "my valentine",
                "saint valentin",
                "love song",
                "love songs",
                "romance",
                "romantic",
                "chanson damour",
            ];
            for kw in TITLE_ALBUM_VALENTINES {
                push_unique(&mut genre_phrases, kw);
                push_unique(&mut text_phrases, kw);
            }
        } else {
            let extra: &[&str] = match def.slug.as_str() {
                "cozy_winter" => &[
                    "wintertime",
                    "midwinter",
                    "snowfall",
                    "fireside",
                    "fireplace",
                    "winter acoustic",
                    "cozy winter",
                    "winter song",
                    "winter songs",
                ],
                "celtic_spring" => &[
                    "celtic",
                    "irish",
                    "st patrick",
                    "saint patrick",
                    "shamrock",
                    "gaelic",
                    "celtic folk",
                    "irish folk",
                    "emerald isle",
                ],
                "summer_solstice" => &[
                    "solstice",
                    "summer solstice",
                    "midsummer",
                    "midsommar",
                    "fete de la musique",
                    "saint jean",
                ],
                "late_summer_reset" => &[
                    "late summer",
                    "end of summer",
                    "indian summer",
                    "september",
                    "back to school",
                    "rentree",
                ],
                "halloween" => &[
                    "halloween",
                    "spooky",
                    "trick or treat",
                    "monster mash",
                    "ghostbusters",
                    "haunted",
                ],
                "new_years_eve" => &[
                    "new year",
                    "new years",
                    "auld lang syne",
                    "bonne annee",
                ],
                "lunar_new_year" => &["lunar new year", "chinese new year", "spring festival"],
                "carnival" => &["carnival", "carnaval", "mardi gras"],
                _ => &[],
            };
            for kw in extra {
                push_unique(&mut genre_phrases, kw);
                push_unique(&mut text_phrases, kw);
                push_unique(&mut artist_phrases, kw);
            }
        }

        Self {
            genre_phrases,
            text_phrases,
            artist_phrases,
        }
    }

    /// Returns the matched seasonal keyword/tag if `song` genuinely belongs to this seasonal theme,
    /// using strict word-boundary matching across all genres, title, album, and artist.
    fn matches(&self, song: &CatalogSong) -> Option<String> {
        for genre in &song.genres {
            let tokens = fold_tokens(genre);
            for (label, needle) in &self.genre_phrases {
                if tokens_contain_phrase(&tokens, needle) {
                    return Some(label.clone());
                }
            }
        }
        let title_tokens = fold_tokens(&song.title);
        for (label, needle) in &self.text_phrases {
            if tokens_contain_phrase(&title_tokens, needle) {
                return Some(label.clone());
            }
        }
        if !song.album.is_empty() {
            let album_tokens = fold_tokens(&song.album);
            for (label, needle) in &self.text_phrases {
                if tokens_contain_phrase(&album_tokens, needle) {
                    return Some(label.clone());
                }
            }
        }
        if !song.artist.is_empty() {
            let artist_tokens = fold_tokens(&song.artist);
            for (label, needle) in &self.artist_phrases {
                if tokens_contain_phrase(&artist_tokens, needle) {
                    return Some(label.clone());
                }
            }
        }
        None
    }
}

/// Pure-Rust deterministic 64-bit FNV-1a hash with SplitMix64 finalizer so daily track ordering
/// rotates cleanly across calendar dates while remaining stable within the same day and user.
pub(crate) fn daily_track_hash(user_id: &str, mix_slug: &str, date_key: &str, song_id: &str) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    for part in [user_id, mix_slug, date_key, song_id] {
        fnv_write_bytes(&mut hash, part.as_bytes());
    }
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(0x94d0_49bb_1331_11eb);
    hash ^= hash >> 31;
    hash
}

/// Evaluates optional structured `MixSelectionRules` against an owned `CatalogSong`.
fn matches_selection_rules(
    song: &CatalogSong,
    rules: &MixSelectionRules,
    now: chrono::DateTime<Utc>,
) -> bool {
    if let Some((min_y, max_y)) = rules.year_range {
        if song.effective_year == 0
            || song.effective_year < u32::from(min_y)
            || song.effective_year > u32::from(max_y)
        {
            return false;
        }
    }
    if let Some(days) = rules.not_played_days {
        let Some(cutoff) = now.checked_sub_signed(chrono::Duration::days(i64::from(days))) else {
            return false;
        };
        if song.play_date.is_none_or(|dt| dt > cutoff) {
            return false;
        }
    }
    match (rules.min_rating, rules.min_play_count) {
        (Some(min_r), Some(min_p)) => {
            let rating_ok = normalized_rating(Some(song.rating)).is_some_and(|r| r >= min_r);
            let plays_ok = song.play_count >= u64::from(min_p);
            if !(song.starred || rating_ok || plays_ok) {
                return false;
            }
        }
        (Some(min_r), None) => {
            let rating_ok = normalized_rating(Some(song.rating)).is_some_and(|r| r >= min_r);
            if !(song.starred || rating_ok) {
                return false;
            }
        }
        (None, Some(min_p)) => {
            let plays_ok = song.play_count >= u64::from(min_p);
            if !(song.starred || plays_ok) {
                return false;
            }
        }
        (None, None) => {}
    }
    if let Some(days) = rules.added_within_days {
        let Some(cutoff) = now.checked_sub_signed(chrono::Duration::days(i64::from(days))) else {
            return false;
        };
        // Strictly use `created_at`, never falling back to `updated_at`.
        if song.created_at.is_none_or(|dt| dt < cutoff) {
            return false;
        }
    }
    if let Some(max_p) = rules.max_play_count {
        if song.play_count > u64::from(max_p) {
            return false;
        }
    }
    true
}

/// Sorts owned candidate songs according to `sort_order` with daily deterministic rotation jitter
/// inside coarse tiers/windows so favorites stay near the top while order refreshes each day.
fn sort_owned_candidates<T>(
    items: &mut [(&CatalogSong, T)],
    sort_order: MixSortOrder,
    user_id: &str,
    mix_slug: &str,
    date_key: &str,
) {
    match sort_order {
        MixSortOrder::RatingThenPlays => {
            items.sort_by_key(|(s, _)| {
                let tier: u8 = match normalized_rating(Some(s.rating)) {
                    Some(5) => 0,
                    Some(4) => 1,
                    None if s.starred => 1,
                    _ if s.play_count >= 5 => 2,
                    _ if s.play_count >= 1 => 3,
                    _ => 4,
                };
                (tier, daily_track_hash(user_id, mix_slug, date_key, &s.id))
            });
        }
        MixSortOrder::OldestPlayedFirst => {
            items.sort_by_key(|(s, _)| {
                let window = s
                    .play_date
                    .map(|dt| dt.timestamp().div_euclid(30 * 86_400))
                    .unwrap_or(i64::MAX);
                (window, daily_track_hash(user_id, mix_slug, date_key, &s.id))
            });
        }
        MixSortOrder::NewestAddedFirst => {
            items.sort_by_key(|(s, _)| {
                let window = s
                    .created_at
                    .map(|dt| dt.timestamp().div_euclid(7 * 86_400))
                    .unwrap_or(i64::MIN);
                (
                    std::cmp::Reverse(window),
                    daily_track_hash(user_id, mix_slug, date_key, &s.id),
                )
            });
        }
    }
}

fn parse_culture_bucket(raw: Option<&str>) -> Option<CultureBucket> {
    raw.and_then(|b| match b {
        "local" => Some(CultureBucket::Local),
        "international" => Some(CultureBucket::International),
        "taste_wildcard" => Some(CultureBucket::TasteWildcard),
        _ => None,
    })
}

fn catalog_song_duration_s(song: &CatalogSong) -> Option<u32> {
    (song.duration > 0).then(|| u32::try_from(song.duration).unwrap_or(u32::MAX))
}

pub(crate) fn catalog_song_to_mix_track(
    song: &CatalogSong,
    mix_slug: &str,
    matched_genre: Option<String>,
    culture_bucket: Option<CultureBucket>,
) -> ContextualMixTrack {
    ContextualMixTrack {
        song_id: song.id.clone(),
        discovery_track_id: None,
        seasonal: false,
        artist: song.artist.clone(),
        title: song.title.clone(),
        album: (!song.album.is_empty()).then(|| song.album.clone()),
        duration_s: catalog_song_duration_s(song),
        owned: true,
        rating: normalized_rating(Some(song.rating)),
        starred: song.starred,
        reason: Some(CandidateReason::LibraryMatch {
            mix_slug: mix_slug.to_string(),
            matched_genre,
        }),
        culture_bucket,
        suffix: normalize_suffix(song.suffix.as_deref()).or_else(|| suffix_from_path(&song.path)),
        content_type: normalize_content_type(song.content_type.as_deref()),
    }
}

fn pending_to_mix_track(
    dt: &DiscoveryTrack,
    song_id: &str,
    cat_song: Option<&CatalogSong>,
    effective_rating: Option<u8>,
    fallback_reason: Option<CandidateReason>,
) -> ContextualMixTrack {
    ContextualMixTrack {
        song_id: song_id.to_string(),
        discovery_track_id: Some(dt.id.clone()),
        seasonal: dt.is_seasonal(),
        artist: dt.artist.clone(),
        title: dt.title.clone(),
        album: (!dt.album.is_empty()).then(|| dt.album.clone()),
        duration_s: cat_song.and_then(catalog_song_duration_s),
        owned: false,
        rating: effective_rating,
        starred: cat_song.is_some_and(|s| s.starred),
        reason: dt.reason.as_deref().cloned().or(fallback_reason),
        culture_bucket: parse_culture_bucket(dt.culture_bucket.as_deref()),
        suffix: normalize_suffix(cat_song.and_then(|s| s.suffix.as_deref()))
            .or_else(|| suffix_from_path(&dt.path)),
        content_type: normalize_content_type(cat_song.and_then(|s| s.content_type.as_deref())),
    }
}

fn interleave_owned_and_fresh(
    owned_tracks: Vec<ContextualMixTrack>,
    fresh_tracks: Vec<ContextualMixTrack>,
) -> Vec<ContextualMixTrack> {
    let mut tracks = Vec::with_capacity(owned_tracks.len() + fresh_tracks.len());
    let mut owned_it = owned_tracks.into_iter();
    let mut fresh_it = fresh_tracks.into_iter();
    loop {
        let mut added = false;
        for _ in 0..3 {
            if let Some(t) = owned_it.next() {
                tracks.push(t);
                added = true;
            }
        }
        if let Some(t) = fresh_it.next() {
            tracks.push(t);
            added = true;
        }
        if !added {
            break;
        }
    }
    tracks
}

/// Builds a vibe Moment mix (`kind == Moment && selection_rules.is_none()`) via the adaptive
/// 7-stage `soulbeet::engine::moment_mix::build_moment_mix` pipeline.
fn build_vibe_moment_mix_tracks(
    user_id: &str,
    def: &ContextualMixDefinition,
    catalog: Option<&UserCatalog>,
    pending: &[DiscoveryTrack],
    recently_deleted: &HashSet<String>,
    sonic: Option<&SonicSnapshot>,
    now: chrono::DateTime<Utc>,
) -> Vec<ContextualMixTrack> {
    let target = def.target_tracks as usize;
    let date_key = now.format("%Y-%m-%d").to_string();

    let pending_song_ids: HashSet<&str> = pending
        .iter()
        .filter_map(|t| t.song_id.as_deref().filter(|s| !s.is_empty()))
        .collect();
    let pending_keys: HashSet<String> = pending
        .iter()
        .map(|t| CandidateSet::key(&t.artist, &t.title))
        .collect();

    let mut owned_catalog_indices: Vec<usize> = Vec::new();
    let mut owned_tracks: Vec<MomentTrack<'_>> = Vec::new();
    if let Some(cat) = catalog {
        owned_catalog_indices.reserve(cat.songs.len());
        owned_tracks.reserve(cat.songs.len());
        for (idx, song) in cat.songs.iter().enumerate() {
            if is_staged_discovery_path(&song.path)
                || recently_deleted.contains(&song.id)
                || matches!(song.rating, 1 | 2)
                || pending_song_ids.contains(song.id.as_str())
                || pending_keys.contains(song.track_key.as_str())
            {
                continue;
            }
            owned_catalog_indices.push(idx);
            owned_tracks.push(MomentTrack {
                song_id: &song.id,
                artist: &song.artist,
                artist_key: &song.artist_key,
                title: &song.title,
                album: &song.album,
                rating: song.rating,
                starred: song.starred,
                play_count: song.play_count,
                play_date: song.play_date,
                genres: &song.genres,
                moods: &song.moods,
                groupings: &song.groupings,
                rg_track_gain: song.rg_track_gain,
                bpm: song.bpm,
                camelot_key: song.camelot_key,
                domains: cat.domains[idx],
            });
        }
    }

    struct EligiblePending<'a> {
        dt: &'a DiscoveryTrack,
        song_id: &'a str,
        cat_song: Option<&'a CatalogSong>,
        artist_key: String,
        effective_rating: Option<u8>,
        domains: DomainScores,
    }

    let mut seen_pending_ids: HashSet<&str> = HashSet::new();
    let mut eligible_pending: Vec<EligiblePending<'_>> = Vec::new();
    let staged_iter = pending
        .iter()
        .filter(|t| t.pack_slug.as_deref() == Some(def.slug.as_str()))
        .chain(
            pending
                .iter()
                .filter(|t| t.pack_slug.is_none() && !t.exclude_from_core_taste),
        );

    for dt in staged_iter {
        let Some(song_id) = dt.song_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        if recently_deleted.contains(song_id) {
            continue;
        }
        let cat_idx = catalog.and_then(|c| c.by_id.get(song_id).copied());
        if catalog.is_some() && cat_idx.is_none() {
            continue;
        }
        let cat_song = catalog.zip(cat_idx).map(|(c, idx)| &c.songs[idx]);
        let effective_rating = cat_song
            .and_then(|s| normalized_rating(Some(s.rating)))
            .or_else(|| normalized_rating(dt.rating));
        if matches!(effective_rating, Some(1..=2)) {
            continue;
        }
        if !seen_pending_ids.insert(song_id) {
            continue;
        }
        let mut domains = match (catalog, cat_idx) {
            (Some(c), Some(idx)) => c.domains[idx],
            _ => score_track_domains(&DomainTrackRef {
                title: &dt.title,
                artist: &dt.artist,
                album: &dt.album,
                album_id: None,
                genres: &[],
                moods: &[],
                groupings: &[],
                path: &dt.path,
                pack_slug: dt.pack_slug.as_deref(),
            }),
        };
        if dt.pack_slug.as_deref() == Some("winter_holiday") {
            domains.holiday = 1.0;
        }
        let artist_key = cat_song
            .map(|s| s.artist_key.clone())
            .unwrap_or_else(|| discovery_name(&dt.artist));
        eligible_pending.push(EligiblePending {
            dt,
            song_id,
            cat_song,
            artist_key,
            effective_rating,
            domains,
        });
    }

    let empty_tags: &[String] = &[];
    let pending_inputs: Vec<PendingFreshInput<'_>> = eligible_pending
        .iter()
        .enumerate()
        .map(|(idx, ep)| PendingFreshInput {
            index: idx,
            song_id: Some(ep.song_id),
            artist: &ep.dt.artist,
            artist_key: &ep.artist_key,
            title: &ep.dt.title,
            genres: ep.cat_song.map_or(empty_tags, |s| s.genres.as_slice()),
            moods: ep.cat_song.map_or(empty_tags, |s| s.moods.as_slice()),
            groupings: ep.cat_song.map_or(empty_tags, |s| s.groupings.as_slice()),
            rg_track_gain: ep.cat_song.and_then(|s| s.rg_track_gain),
            bpm: ep.cat_song.and_then(|s| s.bpm),
            camelot_key: ep.cat_song.and_then(|s| s.camelot_key),
            domains: ep.domains,
        })
        .collect();

    let empty_shape;
    let shape = match catalog {
        Some(cat) => cat.shape.as_ref(),
        None => {
            empty_shape = LibraryShapeProfile::from_tracks(&[]);
            &empty_shape
        }
    };

    let req = MomentMixRequest {
        user_id,
        slug: &def.slug,
        date_key: &date_key,
        theme_tags: &def.theme_tags,
        target_tracks: target,
        owned_ratio: def.owned_ratio,
        now,
    };
    let output = build_moment_mix(&req, &owned_tracks, &pending_inputs, shape, sonic);

    if tracing::enabled!(tracing::Level::DEBUG) {
        let top_breakdowns: Vec<String> = output
            .entries
            .iter()
            .take(3)
            .map(|entry| match entry {
                SelectedMomentEntry::Owned {
                    track_index,
                    breakdown,
                    ..
                } => {
                    let song_id = owned_tracks[*track_index].song_id;
                    format!(
                        "{song_id}(score={:.3},aff={:.2},rec={:.2},ctx={:.2},dm={:.2},proto={:?},q={})",
                        breakdown.final_score,
                        breakdown.affinity,
                        breakdown.recency,
                        breakdown.context_fit,
                        breakdown.domain_mult,
                        breakdown.sonic_proto,
                        breakdown.quantile_calibrated,
                    )
                }
                SelectedMomentEntry::Fresh {
                    pending_index,
                    fit_score,
                } => {
                    let song_id = eligible_pending[*pending_index].song_id;
                    format!("{song_id}(fresh,fit={fit_score:.3})")
                }
            })
            .collect();
        tracing::debug!(
            user_id,
            slug = def.slug.as_str(),
            selected = output.entries.len(),
            pool_size = output.pool_size,
            tau = output.tau,
            half_life_h = output.half_life_h,
            artist_cap = output.artist_cap,
            energy_spread_weight = output.energy_spread_weight,
            quantile_mapped_count = output.quantile_mapped_count,
            top3 = ?top_breakdowns,
            "Built adaptive Moment mix"
        );
    }

    let mut tracks = Vec::with_capacity(output.entries.len());
    for entry in output.entries {
        match entry {
            SelectedMomentEntry::Owned {
                track_index,
                matched_genre,
                ..
            } => {
                if let Some(cat) = catalog {
                    let song = &cat.songs[owned_catalog_indices[track_index]];
                    tracks.push(catalog_song_to_mix_track(
                        song,
                        &def.slug,
                        matched_genre,
                        None,
                    ));
                }
            }
            SelectedMomentEntry::Fresh { pending_index, .. } => {
                let ep = &eligible_pending[pending_index];
                tracks.push(pending_to_mix_track(
                    ep.dt,
                    ep.song_id,
                    ep.cat_song,
                    ep.effective_rating,
                    Some(CandidateReason::MomentMatch {
                        mix_slug: def.slug.clone(),
                        mood_tag: def.primary_tag().map(str::to_string),
                        genre: None,
                    }),
                ));
            }
        }
    }
    tracks
}

/// Builds a Seasonal contextual mix from staged `pack_slug` tracks, those the listener `kept` in
/// their place among them, and strictly matched owned seasonal library tracks.
#[allow(clippy::too_many_arguments)]
fn build_seasonal_mix_tracks(
    user_id: &str,
    def: &ContextualMixDefinition,
    catalog: Option<&UserCatalog>,
    pending: &[DiscoveryTrack],
    kept: &[DiscoveryTrack],
    recently_deleted: &HashSet<String>,
    now: chrono::DateTime<Utc>,
) -> Vec<ContextualMixTrack> {
    let target = def.target_tracks as usize;
    let date_key = now.format("%Y-%m-%d").to_string();

    let mut owned_tracks: Vec<ContextualMixTrack> = Vec::new();
    let mut fresh_tracks: Vec<ContextualMixTrack> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut artist_counts: HashMap<String, usize> = HashMap::new();

    let mut pack: Vec<&DiscoveryTrack> = (pending.iter().chain(kept))
        .filter(|t| t.pack_slug.as_deref() == Some(def.slug.as_str()))
        .collect();
    pack.sort_by_key(|t| (t.created_at.as_str(), t.id.as_str()));
    let mut staged = 0;
    for dt in pack {
        let is_staged = dt.status == DiscoveryStatus::Pending;
        if is_staged && staged >= target {
            continue;
        }
        let Some(song_id) = dt.song_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        if recently_deleted.contains(song_id) {
            continue;
        }
        let cat_song = catalog.and_then(|c| c.get(song_id));
        if catalog.is_some() && cat_song.is_none() {
            continue;
        }
        let effective_rating = cat_song
            .and_then(|s| normalized_rating(Some(s.rating)))
            .or_else(|| normalized_rating(dt.rating));
        if matches!(effective_rating, Some(1..=2)) {
            continue;
        }
        let key = CandidateSet::key(&dt.artist, &dt.title);
        if !seen_keys.insert(key) {
            continue;
        }
        let artist_key = discovery_name(&dt.artist);
        let count = artist_counts.entry(artist_key).or_insert(0);
        if *count >= MAX_TRACKS_PER_ARTIST {
            continue;
        }
        *count += 1;
        staged += usize::from(is_staged);
        let mut track = pending_to_mix_track(
            dt,
            song_id,
            cat_song,
            effective_rating,
            Some(CandidateReason::InternationalContextual {
                mix_slug: def.slug.clone(),
            }),
        );
        if dt.status == DiscoveryStatus::Promoted {
            // A library song like any other now, in the place it had.
            track.owned = true;
            track.seasonal = false;
            track.discovery_track_id = None;
        }
        fresh_tracks.push(track);
    }

    let owned_cap = if def.owned_ratio > 0.0 {
        ((target as f32) * def.owned_ratio).round() as usize
    } else {
        target.saturating_sub(fresh_tracks.len())
    };

    if owned_cap > 0 {
        if let Some(cat) = catalog {
            let pending_song_ids: HashSet<&str> = pending
                .iter()
                .chain(kept)
                .filter_map(|t| t.song_id.as_deref().filter(|s| !s.is_empty()))
                .collect();
            let pending_keys: HashSet<String> = pending
                .iter()
                .map(|t| CandidateSet::key(&t.artist, &t.title))
                .collect();

            let matchers = SeasonalMatchers::for_definition(def);
            let mut matched = Vec::new();
            for song in cat.songs.iter() {
                if recently_deleted.contains(&song.id)
                    || matches!(song.rating, 1 | 2)
                    || pending_song_ids.contains(song.id.as_str())
                    || pending_keys.contains(song.track_key.as_str())
                    || is_staged_discovery_path(&song.path)
                {
                    continue;
                }
                if let Some(matched_tag) = matchers.matches(song) {
                    matched.push((song, matched_tag));
                }
            }

            let sort_order = def
                .selection_rules
                .as_ref()
                .map(|r| r.sort_order)
                .unwrap_or_default();
            sort_owned_candidates(&mut matched, sort_order, user_id, &def.slug, &date_key);

            for (song, matched_tag) in matched {
                if owned_tracks.len() >= owned_cap {
                    break;
                }
                let artist_count = artist_counts
                    .get(song.artist_key.as_str())
                    .copied()
                    .unwrap_or(0);
                if artist_count >= MAX_TRACKS_PER_ARTIST {
                    continue;
                }
                if !seen_keys.insert(song.track_key.clone()) {
                    continue;
                }
                *artist_counts.entry(song.artist_key.clone()).or_insert(0) += 1;
                owned_tracks.push(catalog_song_to_mix_track(
                    song,
                    &def.slug,
                    Some(matched_tag),
                    Some(CultureBucket::OwnedLibrary),
                ));
            }
        }
    }

    interleave_owned_and_fresh(owned_tracks, fresh_tracks)
}

/// Builds a Smart Rule mix (`kind == Moment && selection_rules.is_some()`) directly over
/// `CatalogSong` with adaptive `forgotten_gems` thresholds, adaptive `fresh_arrivals`
/// bulk-import exclusion + per-album capping for unmodified built-in definitions, and live
/// `VibeFilter` evaluation when `selection_rules.vibe` is present.
fn build_smart_rule_mix_tracks(
    user_id: &str,
    def: &ContextualMixDefinition,
    catalog: Option<&UserCatalog>,
    pending: &[DiscoveryTrack],
    recently_deleted: &HashSet<String>,
    sonic: Option<&SonicSnapshot>,
    now: chrono::DateTime<Utc>,
) -> Vec<ContextualMixTrack> {
    let target = def.target_tracks as usize;
    let date_key = now.format("%Y-%m-%d").to_string();
    let owned_target = ((target as f32) * def.owned_ratio).round() as usize;
    let fresh_target = target.saturating_sub(owned_target);
    let rules = def
        .selection_rules
        .as_ref()
        .expect("smart rule mix requires selection_rules");
    let strict_match = rules.strict_match;
    let is_builtin_fresh_arrivals = def.built_in && def.slug == "fresh_arrivals";

    let mut owned_tracks: Vec<ContextualMixTrack> = Vec::new();
    let mut fresh_tracks: Vec<ContextualMixTrack> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut artist_counts: HashMap<String, usize> = HashMap::new();
    let mut album_counts: HashMap<(&str, String), usize> = HashMap::new();

    if owned_target > 0 {
        if let Some(cat) = catalog {
            let mut effective_rules = rules.clone();
            if def.built_in
                && def.slug == "forgotten_gems"
                && effective_rules.min_play_count == Some(5)
                && effective_rules.not_played_days == Some(180)
            {
                effective_rules.min_play_count = Some(cat.shape.fg_p_min);
                effective_rules.not_played_days = Some(cat.shape.fg_d_min_at(now));
            }

            let pending_song_ids: HashSet<&str> = pending
                .iter()
                .filter_map(|t| t.song_id.as_deref().filter(|s| !s.is_empty()))
                .collect();
            let pending_keys: HashSet<String> = pending
                .iter()
                .map(|t| CandidateSet::key(&t.artist, &t.title))
                .collect();

            let mut matched = Vec::new();
            let mut fallback = Vec::new();
            let mut catalog_analyzed_count = 0u64;
            let mut catalog_full_count = 0u64;
            for song in cat.songs.iter() {
                if recently_deleted.contains(&song.id)
                    || matches!(song.rating, 1 | 2)
                    || pending_song_ids.contains(song.id.as_str())
                    || pending_keys.contains(song.track_key.as_str())
                    || is_staged_discovery_path(&song.path)
                {
                    continue;
                }
                if let Some(meta) = sonic.and_then(|snap| snap.get_meta(&song.id)) {
                    catalog_analyzed_count += 1;
                    if meta.semantic.is_some() {
                        catalog_full_count += 1;
                    }
                }
                if !matches_selection_rules(song, &effective_rules, now) {
                    continue;
                }

                if def.theme_tags.is_empty() {
                    matched.push((song, None));
                } else {
                    let hit = song
                        .genres
                        .iter()
                        .chain(song.moods.iter())
                        .chain(song.groupings.iter())
                        .find_map(|tag| {
                            def.theme_tags
                                .iter()
                                .find(|theme| !theme.is_empty() && whole_word_tag_match(tag, theme))
                                .cloned()
                        });
                    if let Some(matched_genre) = hit {
                        matched.push((song, Some(matched_genre)));
                    } else if !strict_match {
                        fallback.push((song, None));
                    }
                }
            }

            if is_builtin_fresh_arrivals {
                if let Some(bulk_day) = cat.shape.bulk_import_day {
                    let non_bulk: Vec<(&CatalogSong, Option<String>)> = matched
                        .iter()
                        .filter(|(song, _)| {
                            song.created_at
                                .map(|dt| dt.timestamp().div_euclid(86_400))
                                != Some(bulk_day)
                        })
                        .cloned()
                        .collect();
                    if non_bulk.len() >= 10 {
                        matched = non_bulk;
                    } else {
                        let unplayed: Vec<(&CatalogSong, Option<String>)> = matched
                            .iter()
                            .filter(|(song, _)| song.play_count == 0)
                            .cloned()
                            .collect();
                        if !unplayed.is_empty() {
                            matched = unplayed;
                        }
                    }
                }
            }

            if let Some(ref vibe_filter) = effective_rules.vibe {
                let candidate_pool: Vec<(&CatalogSong, Option<String>)> = if strict_match {
                    matched
                } else {
                    matched.into_iter().chain(fallback).collect()
                };
                let inputs: Vec<soulbeet::engine::vibe_filter::VibeTrackInput<'_>> =
                    candidate_pool
                        .iter()
                        .map(|(song, _)| crate::core::vibe::catalog_song_to_vibe_input(song))
                        .collect();
                let tier = soulbeet::engine::vibe_filter::determine_audio_tier(
                    catalog_analyzed_count,
                    catalog_full_count,
                );
                let vibe_matches = soulbeet::engine::vibe_filter::evaluate_vibe_candidates(
                    &inputs,
                    vibe_filter,
                    tier,
                    now,
                    |id| sonic.and_then(|s| s.get_meta(id)),
                );
                let matched_styles: HashMap<usize, Option<String>> = vibe_matches
                    .iter()
                    .map(|m| (m.index, m.matched_style.clone()))
                    .collect();
                let seed = daily_track_hash(user_id, &def.slug, &date_key, "vibe_living_mix");
                let ordered_indices =
                    soulbeet::engine::vibe_filter::select_and_order_vibe_tracks(
                        &inputs,
                        vibe_matches,
                        owned_target,
                        seed,
                        sonic,
                    );
                for idx in ordered_indices {
                    let (song, theme_hit) = &candidate_pool[idx];
                    if !seen_keys.insert(song.track_key.clone()) {
                        continue;
                    }
                    *artist_counts.entry(song.artist_key.clone()).or_insert(0) += 1;
                    let style = matched_styles
                        .get(&idx)
                        .cloned()
                        .flatten()
                        .or_else(|| theme_hit.clone());
                    owned_tracks.push(catalog_song_to_mix_track(song, &def.slug, style, None));
                }
            } else {
                sort_owned_candidates(
                    &mut matched,
                    effective_rules.sort_order,
                    user_id,
                    &def.slug,
                    &date_key,
                );
                sort_owned_candidates(
                    &mut fallback,
                    effective_rules.sort_order,
                    user_id,
                    &def.slug,
                    &date_key,
                );

                let ordered = if strict_match {
                    matched
                } else {
                    matched.into_iter().chain(fallback).collect()
                };

                for (song, matched_genre) in ordered {
                    if owned_tracks.len() >= owned_target {
                        break;
                    }
                    let artist_count = artist_counts
                        .get(song.artist_key.as_str())
                        .copied()
                        .unwrap_or(0);
                    if artist_count >= MAX_TRACKS_PER_ARTIST {
                        continue;
                    }
                    let album_key = if is_builtin_fresh_arrivals {
                        canonical_album_name(&song.album)
                            .map(|alb| (song.artist_key.as_str(), alb))
                    } else {
                        None
                    };
                    if let Some(ref ak) = album_key {
                        if album_counts.get(ak).copied().unwrap_or(0) >= 2 {
                            continue;
                        }
                    }
                    if !seen_keys.insert(song.track_key.clone()) {
                        continue;
                    }
                    *artist_counts.entry(song.artist_key.clone()).or_insert(0) += 1;
                    if let Some(ak) = album_key {
                        *album_counts.entry(ak).or_insert(0) += 1;
                    }
                    owned_tracks.push(catalog_song_to_mix_track(
                        song,
                        &def.slug,
                        matched_genre,
                        None,
                    ));
                }
            }
        }
    }

    if fresh_target > 0 {
        let staged_iter = pending
            .iter()
            .filter(|t| t.pack_slug.as_deref() == Some(def.slug.as_str()))
            .chain(pending.iter().filter(|t| {
                !strict_match
                    && def.kind == ContextualMixKind::Moment
                    && t.pack_slug.is_none()
                    && !t.exclude_from_core_taste
            }));

        for dt in staged_iter {
            if fresh_tracks.len() >= fresh_target {
                break;
            }
            let Some(song_id) = dt.song_id.as_deref().filter(|s| !s.is_empty()) else {
                continue;
            };
            if recently_deleted.contains(song_id) {
                continue;
            }
            let cat_song = catalog.and_then(|c| c.get(song_id));
            if catalog.is_some() && cat_song.is_none() {
                continue;
            }
            let effective_rating = cat_song
                .and_then(|s| normalized_rating(Some(s.rating)))
                .or_else(|| normalized_rating(dt.rating));
            if matches!(effective_rating, Some(1..=2)) {
                continue;
            }
            let artist_key = discovery_name(&dt.artist);
            let artist_count = artist_counts
                .get(artist_key.as_str())
                .copied()
                .unwrap_or(0);
            if artist_count >= MAX_TRACKS_PER_ARTIST {
                continue;
            }
            let key = CandidateSet::key(&dt.artist, &dt.title);
            if !seen_keys.insert(key) {
                continue;
            }
            *artist_counts.entry(artist_key).or_insert(0) += 1;
            fresh_tracks.push(pending_to_mix_track(
                dt,
                song_id,
                cat_song,
                effective_rating,
                Some(CandidateReason::MomentMatch {
                    mix_slug: def.slug.clone(),
                    mood_tag: def.primary_tag().map(str::to_string),
                    genre: None,
                }),
            ));
        }
    }

    interleave_owned_and_fresh(owned_tracks, fresh_tracks)
}

/// Builds the exact playable tracklist for `def` from owned `catalog` songs and staged `pending`
/// discovery tracks. Shared by `list_active_contextual_mixes_with_weather_expiry_in` (for exact
/// playable `track_count`) and `resolve_contextual_mix_playlist_in` so card counts always match the
/// resolved playlist.
#[allow(clippy::too_many_arguments)]
fn build_contextual_mix_tracks(
    user_id: &str,
    def: &ContextualMixDefinition,
    catalog: Option<&UserCatalog>,
    pending: &[DiscoveryTrack],
    kept: &[DiscoveryTrack],
    recently_deleted: &HashSet<String>,
    sonic: Option<&SonicSnapshot>,
    now: chrono::DateTime<Utc>,
) -> Vec<ContextualMixTrack> {
    if def.kind == ContextualMixKind::Seasonal {
        build_seasonal_mix_tracks(user_id, def, catalog, pending, kept, recently_deleted, now)
    } else if def
        .selection_rules
        .as_ref()
        .is_some_and(MixSelectionRules::has_selection_filters)
    {
        build_smart_rule_mix_tracks(
            user_id,
            def,
            catalog,
            pending,
            recently_deleted,
            sonic,
            now,
        )
    } else {
        build_vibe_moment_mix_tracks(user_id, def, catalog, pending, recently_deleted, sonic, now)
    }
}

/// Takes a single short read lock on `SONIC.index()` to snapshot only this user's non-deleted
/// catalog song IDs, then drops the lock immediately before any math or blocking work runs.
fn acquire_sonic_snapshot(
    catalog: &UserCatalog,
    recently_deleted: &HashSet<String>,
) -> Option<Arc<SonicSnapshot>> {
    if !crate::core::sonic::SONIC.has_embeddings() || catalog.songs.is_empty() {
        return None;
    }
    let allowed_ids: HashSet<String> = catalog
        .songs
        .iter()
        .filter(|s| !recently_deleted.contains(&s.id))
        .map(|s| s.id.clone())
        .collect();
    if allowed_ids.is_empty() {
        return None;
    }
    let snapshot = {
        let index = crate::core::sonic::SONIC
            .index()
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        index.snapshot_for_songs(&allowed_ids)
    };
    (!snapshot.is_empty()).then(|| Arc::new(snapshot))
}

#[allow(clippy::too_many_arguments)]
async fn cached_contextual_mix_tracks(
    user_id: &str,
    def: &ContextualMixDefinition,
    catalog: Option<&Arc<UserCatalog>>,
    pending: &Arc<Vec<DiscoveryTrack>>,
    pending_fp: u64,
    kept: &Arc<Vec<DiscoveryTrack>>,
    recently_deleted: &Arc<HashSet<String>>,
    deleted_fp: u64,
    sonic_snapshot: &mut Option<(u64, Option<Arc<SonicSnapshot>>)>,
    now: chrono::DateTime<Utc>,
) -> Arc<Vec<ContextualMixTrack>> {
    let is_vibe_moment = def.kind == ContextualMixKind::Moment
        && !def
            .selection_rules
            .as_ref()
            .is_some_and(MixSelectionRules::has_selection_filters);
    let has_vibe_rules = def
        .selection_rules
        .as_ref()
        .is_some_and(|r| r.vibe.is_some());
    let uses_sonic = is_vibe_moment || has_vibe_rules;

    let Some(catalog) = catalog else {
        return Arc::new(build_contextual_mix_tracks(
            user_id,
            def,
            None,
            pending,
            kept,
            recently_deleted,
            None,
            now,
        ));
    };

    let sonic_mix_plan_epoch = if uses_sonic {
        crate::core::sonic::SONIC.mix_plan_epoch()
    } else {
        0
    };

    let key = MixPlanCacheKey {
        user_id: user_id.to_string(),
        slug: def.slug.clone(),
        date_key: now.format("%Y-%m-%d").to_string(),
        catalog_generation: catalog.generation,
        pending_fp: match def.kind {
            ContextualMixKind::Seasonal => pending_fp ^ fingerprint_pending(kept).rotate_left(1),
            _ => pending_fp,
        },
        def_fp: fingerprint_definition(def),
        deleted_fp,
        sonic_mix_plan_epoch,
    };
    let instant = Instant::now();
    let token_before = match lookup_cached_mix_plan(&key, instant) {
        MixPlanLookup::Hit(hit) => return hit,
        MixPlanLookup::Miss(token) => token,
    };

    let tracks = if uses_sonic {
        let cached_snap = match sonic_snapshot {
            Some((epoch, snap)) if *epoch == sonic_mix_plan_epoch => Some(snap.clone()),
            _ => None,
        };
        let user_id_owned = user_id.to_string();
        let def_owned = def.clone();
        let catalog_owned = Arc::clone(catalog);
        let pending_owned = Arc::clone(pending);
        let kept_owned = Arc::clone(kept);
        let deleted_owned = Arc::clone(recently_deleted);
        let built = tokio::task::spawn_blocking(move || {
            let snap = cached_snap
                .unwrap_or_else(|| acquire_sonic_snapshot(catalog_owned.as_ref(), &deleted_owned));
            let tracks = build_contextual_mix_tracks(
                &user_id_owned,
                &def_owned,
                Some(catalog_owned.as_ref()),
                &pending_owned,
                &kept_owned,
                &deleted_owned,
                snap.as_deref(),
                now,
            );
            (snap, tracks)
        })
        .await;
        match built {
            Ok((snap, tracks)) => {
                if !matches!(sonic_snapshot, Some((epoch, _)) if *epoch == sonic_mix_plan_epoch) {
                    *sonic_snapshot = Some((sonic_mix_plan_epoch, snap));
                }
                Arc::new(tracks)
            }
            Err(e) => {
                warn!(
                    "Blocking Moment mix task failed for user '{}' slug '{}': {e}",
                    user_id, def.slug
                );
                Arc::new(Vec::new())
            }
        }
    } else {
        Arc::new(build_contextual_mix_tracks(
            user_id,
            def,
            Some(catalog.as_ref()),
            pending,
            kept,
            recently_deleted,
            None,
            now,
        ))
    };

    store_cached_mix_plan(key, token_before, Arc::clone(&tracks), instant);
    tracks
}

/// Collects non-deleted, non-discovery owned tracks from `catalog` as [`IslandTrackInput`] values.
/// Keeps `rating in 1..=2` tracks so [`build_user_taste_centroid`] can apply negative repulsion
/// while [`build_taste_islands`] excludes them from positive daily mix pools.
fn collect_owned_island_inputs<'a>(
    catalog: &'a UserCatalog,
    recently_deleted: &HashSet<String>,
) -> (Vec<usize>, Vec<IslandTrackInput<'a>>) {
    let mut owned_catalog_indices = Vec::with_capacity(catalog.songs.len());
    let mut inputs = Vec::with_capacity(catalog.songs.len());
    for (idx, song) in catalog.songs.iter().enumerate() {
        if is_staged_discovery_path(&song.path) || recently_deleted.contains(&song.id) {
            continue;
        }
        owned_catalog_indices.push(idx);
        inputs.push(IslandTrackInput {
            song_id: &song.id,
            artist: &song.artist,
            artist_key: &song.artist_key,
            title: &song.title,
            album: &song.album,
            rating: song.rating,
            starred: song.starred,
            play_count: song.play_count,
            play_date: song.play_date,
            genres: &song.genres,
            bpm: song.bpm,
            camelot_key: song.camelot_key,
            domains: catalog.domains[idx],
        });
    }
    (owned_catalog_indices, inputs)
}

fn reorder_by_indices<T>(items: Vec<T>, order: &[usize]) -> Vec<T> {
    if order.len() != items.len() {
        return items;
    }
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(order.len());
    for &idx in order {
        if let Some(item) = slots.get_mut(idx).and_then(Option::take) {
            out.push(item);
        }
    }
    if out.len() == slots.len() {
        out
    } else {
        slots.into_iter().flatten().collect()
    }
}

async fn cached_taste_islands(
    user_id: &str,
    catalog: Option<&Arc<UserCatalog>>,
    recently_deleted: &Arc<HashSet<String>>,
    deleted_fp: u64,
    sonic_snapshot: &mut Option<(u64, Option<Arc<SonicSnapshot>>)>,
    now: chrono::DateTime<Utc>,
) -> Arc<Vec<MaterializedTasteIsland>> {
    let Some(catalog) = catalog else {
        return Arc::new(Vec::new());
    };

    let sonic_mix_plan_epoch = crate::core::sonic::SONIC.mix_plan_epoch();
    let date_key = now.format("%Y-%m-%d").to_string();
    let key = TasteIslandsCacheKey {
        user_id: user_id.to_string(),
        date_key: date_key.clone(),
        catalog_generation: catalog.generation,
        deleted_fp,
        sonic_mix_plan_epoch,
    };
    let instant = Instant::now();
    let token_before = match lookup_cached_taste_islands(&key, instant) {
        TasteIslandsLookup::Hit(hit) => return hit,
        TasteIslandsLookup::Miss(token) => token,
    };

    let cached_snap = match sonic_snapshot {
        Some((epoch, snap)) if *epoch == sonic_mix_plan_epoch => Some(snap.clone()),
        _ => None,
    };

    let has_embeddings =
        crate::core::sonic::SONIC.has_embeddings() || matches!(cached_snap, Some(Some(_)));
    let islands = if has_embeddings {
        let user_id_owned = user_id.to_string();
        let catalog_owned = Arc::clone(catalog);
        let deleted_owned = Arc::clone(recently_deleted);
        let built = tokio::task::spawn_blocking(move || {
            let snap = cached_snap
                .unwrap_or_else(|| acquire_sonic_snapshot(catalog_owned.as_ref(), &deleted_owned));
            let Some(ref snap_ref) = snap else {
                return (snap, Vec::new());
            };
            let (owned_indices, inputs) =
                collect_owned_island_inputs(catalog_owned.as_ref(), &deleted_owned);
            let result = build_taste_islands(
                &user_id_owned,
                &date_key,
                now,
                &inputs,
                catalog_owned.shape.as_ref(),
                snap_ref,
                TASTE_ISLAND_TARGET_TRACKS,
            );
            tracing::debug!(
                user_id = user_id_owned.as_str(),
                r_bar = result.r_bar,
                chosen_k = result.chosen_k,
                island_count = result.islands.len(),
                "Built adaptive daily taste mixes"
            );
            let materialized: Vec<MaterializedTasteIsland> = result
                .islands
                .into_iter()
                .filter_map(|island| {
                    let tracks: Vec<ContextualMixTrack> = island
                        .daily_track_indices
                        .iter()
                        .filter_map(|&idx| owned_indices.get(idx).copied())
                        .map(|cat_idx| {
                            let song = &catalog_owned.songs[cat_idx];
                            let matched_genre = song
                                .genres
                                .first()
                                .cloned()
                                .or_else(|| island.meta.top_tags.first().cloned());
                            catalog_song_to_mix_track(song, &island.slug, matched_genre, None)
                        })
                        .collect();
                    (!tracks.is_empty()).then(|| MaterializedTasteIsland {
                        slug: island.slug,
                        i18n_key: island.i18n_key,
                        meta: island.meta,
                        tracks: Arc::new(tracks),
                    })
                })
                .collect();
            (snap, materialized)
        })
        .await;

        match built {
            Ok((snap, materialized)) => {
                if !matches!(sonic_snapshot, Some((epoch, _)) if *epoch == sonic_mix_plan_epoch) {
                    *sonic_snapshot = Some((sonic_mix_plan_epoch, snap));
                }
                Arc::new(materialized)
            }
            Err(e) => {
                warn!("Blocking daily taste mix task failed for user '{user_id}': {e}");
                Arc::new(Vec::new())
            }
        }
    } else {
        Arc::new(Vec::new())
    };

    store_cached_taste_islands(key, token_before, Arc::clone(&islands), instant);
    islands
}

fn summarize_taste_island(
    island: &MaterializedTasteIsland,
    state: Option<&ContextualMixStateRow>,
) -> ContextualMixSummary {
    ContextualMixSummary {
        slug: island.slug.clone(),
        kind: ContextualMixKind::Moment,
        i18n_key: island.i18n_key.clone(),
        custom_name: None,
        custom_description: None,
        built_in: true,
        country_code: None,
        local_pct: None,
        owned_pct: 100,
        offline_priority: false,
        exclude_from_core_taste: island.meta.specialty.is_some(),
        steering: None,
        active_from: None,
        active_until: None,
        expires_at: None,
        navidrome_playlist_id: state.and_then(|s| s.navidrome_playlist_id.clone()),
        weather_badge: None,
        track_count: island.tracks.len() as u32,
        target_tracks: TASTE_ISLAND_TARGET_TRACKS as u32,
        valid_until_unix_ms: None,
        preparation_state: None,
        preparation_phase: None,
        preparation_current: None,
        preparation_total: None,
        taste_island: Some(island.meta.clone()),
    }
}

#[allow(clippy::too_many_arguments)]
fn summarize_definition(
    def: &ContextualMixDefinition,
    culture: &UserCultureProfile,
    state: Option<&ContextualMixStateRow>,
    now: chrono::DateTime<Utc>,
    track_count: u32,
    weather: Option<&WeatherSnapshot>,
) -> ContextualMixSummary {
    let steering = state
        .map(|s| CultureSteering::parse(&s.steering))
        .unwrap_or(CultureSteering::Balanced);
    let effective_local = def
        .effective_base_local_ratio(culture)
        .map(|base_ratio| steering.effective_ratio(base_ratio));
    let local_pct = effective_local.map(|r| (r * 100.0).round().clamp(0.0, 100.0) as u8);
    let owned_pct = (def.owned_ratio * 100.0).round().clamp(0.0, 100.0) as u8;
    let cycle = def
        .calendar_window
        .as_ref()
        .and_then(|w| w.cycle_dates(now.year(), now.month(), now.day()));
    let (active_from, active_until, expires_at) = match cycle {
        Some((from, until, exp)) => (Some(from), Some(until), Some(exp)),
        None => (None, None, state.and_then(|s| s.expires_at.clone())),
    };
    let weather_badge = if !def.weather_conditions.is_empty() {
        weather
            .filter(|w| def.weather_conditions.contains(&w.condition))
            .cloned()
    } else {
        None
    };

    ContextualMixSummary {
        slug: def.slug.clone(),
        kind: def.kind,
        i18n_key: def.i18n_key.clone(),
        custom_name: def.custom_name.clone(),
        custom_description: def.custom_description.clone(),
        built_in: def.built_in,
        country_code: effective_local
            .and_then(|_| culture.effective_country().map(str::to_string)),
        local_pct,
        owned_pct,
        offline_priority: def.offline_priority,
        exclude_from_core_taste: def.exclude_from_core_taste,
        steering: effective_local.map(|_| steering),
        active_from,
        active_until,
        expires_at,
        navidrome_playlist_id: state.and_then(|s| s.navidrome_playlist_id.clone()),
        weather_badge,
        track_count,
        target_tracks: def.target_tracks,
        valid_until_unix_ms: None,
        preparation_state: None,
        preparation_phase: None,
        preparation_current: None,
        preparation_total: None,
        taste_island: None,
    }
}

/// Canonical progress label used in `DISCOVERY_PROGRESS` for a seasonal contextual mix.
pub(crate) fn seasonal_progress_label(def: &ContextualMixDefinition) -> String {
    format!(
        "Seasonal: {}",
        canonical_mix_title(&def.slug, Some(&def.i18n_key), def.custom_name.as_deref())
    )
}

async fn live_discovery_progress_for(user_id: &str) -> Option<shared::navidrome::DiscoveryProgress> {
    crate::globals::DISCOVERY_PROGRESS
        .read()
        .await
        .get(user_id)
        .cloned()
}

fn apply_rolling_preparation(
    summary: &mut ContextualMixSummary,
    profile: DiscoveryProfile,
    progress: Option<&shared::navidrome::DiscoveryProgress>,
    queued_profiles: &[DiscoveryProfile],
) {
    use shared::navidrome::{GenerationStatus, ProfilePhase};
    use shared::recommendation::MixPreparationState;

    let profile_name = profile.name();
    let active_profile = progress
        .filter(|p| p.status == GenerationStatus::Running)
        .and_then(|p| {
            p.profiles
                .iter()
                .find(|pp| pp.profile.eq_ignore_ascii_case(profile_name) && pp.phase.is_active())
        });

    if let Some(pp) = active_profile {
        if pp.phase == ProfilePhase::Waiting {
            summary.preparation_state = Some(MixPreparationState::Pending);
            summary.preparation_phase = Some(ProfilePhase::Waiting);
            summary.preparation_current = None;
            summary.preparation_total = None;
        } else {
            summary.preparation_state = Some(MixPreparationState::Preparing);
            summary.preparation_phase = Some(pp.phase);
            summary.preparation_current = Some(pp.current);
            summary.preparation_total = Some(pp.total);
        }
    } else if queued_profiles.contains(&profile) {
        summary.preparation_state = Some(MixPreparationState::Pending);
        summary.preparation_phase = Some(ProfilePhase::Waiting);
        summary.preparation_current = None;
        summary.preparation_total = None;
    } else if summary.track_count == 0 {
        summary.preparation_state = Some(MixPreparationState::Pending);
        summary.preparation_phase = None;
        summary.preparation_current = None;
        summary.preparation_total = None;
    } else {
        summary.preparation_state = None;
        summary.preparation_phase = None;
        summary.preparation_current = None;
        summary.preparation_total = None;
    }
}

fn apply_seasonal_preparation(
    summary: &mut ContextualMixSummary,
    def: &ContextualMixDefinition,
    progress: Option<&shared::navidrome::DiscoveryProgress>,
) {
    use shared::navidrome::{GenerationStatus, ProfilePhase};
    use shared::recommendation::MixPreparationState;

    let label = seasonal_progress_label(def);
    let active = progress
        .filter(|p| p.status == GenerationStatus::Running)
        .and_then(|p| {
            p.profiles
                .iter()
                .find(|pp| pp.profile == label && pp.phase.is_active())
        });

    if let Some(pp) = active {
        if pp.phase == ProfilePhase::Waiting {
            summary.preparation_state = Some(MixPreparationState::Pending);
            summary.preparation_phase = Some(ProfilePhase::Waiting);
            summary.preparation_current = None;
            summary.preparation_total = None;
        } else {
            summary.preparation_state = Some(MixPreparationState::Preparing);
            summary.preparation_phase = Some(pp.phase);
            summary.preparation_current = Some(pp.current);
            summary.preparation_total = Some(pp.total);
        }
    } else {
        summary.preparation_state = None;
        summary.preparation_phase = None;
        summary.preparation_current = None;
        summary.preparation_total = None;
    }
}

fn rolling_profile_for_slug(slug: &str) -> Option<DiscoveryProfile> {
    match slug {
        "conservative" => Some(DiscoveryProfile::Conservative),
        "balanced" => Some(DiscoveryProfile::Balanced),
        "adventurous" => Some(DiscoveryProfile::Adventurous),
        _ => None,
    }
}

fn build_rolling_mix_tracks(
    profile: DiscoveryProfile,
    catalog: Option<&UserCatalog>,
    pending: &[DiscoveryTrack],
    recently_deleted: &HashSet<String>,
    candidate_scores: &HashMap<(String, String, String), f64>,
) -> Vec<(ContextualMixTrack, Option<f64>)> {
    let profile_name = profile.name();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut tracks: Vec<(ContextualMixTrack, Option<f64>)> = Vec::new();
    for dt in pending
        .iter()
        .filter(|t| t.profile.eq_ignore_ascii_case(profile_name) && t.pack_slug.is_none())
    {
        let Some(song_id) = dt.song_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        if recently_deleted.contains(song_id) {
            continue;
        }
        let cat_song = catalog.and_then(|c| c.get(song_id));
        if catalog.is_some() && cat_song.is_none() {
            continue;
        }
        let effective_rating = cat_song
            .and_then(|s| normalized_rating(Some(s.rating)))
            .or_else(|| normalized_rating(dt.rating));
        if matches!(effective_rating, Some(1..=2)) {
            continue;
        }
        let key = CandidateSet::key(&dt.artist, &dt.title);
        if !seen_keys.insert(key) {
            continue;
        }
        let score_key = discovery_candidate::score_lookup_key(&dt.artist, &dt.title, &dt.profile);
        let engine_score = candidate_scores.get(&score_key).copied();
        tracks.push((
            pending_to_mix_track(dt, song_id, cat_song, effective_rating, None),
            engine_score,
        ));
    }
    tracks
}

#[allow(clippy::too_many_arguments)]
async fn cached_rolling_mix_tracks(
    user_id: &str,
    profile: DiscoveryProfile,
    catalog: Option<&Arc<UserCatalog>>,
    pending: &Arc<Vec<DiscoveryTrack>>,
    pending_fp: u64,
    recently_deleted: &Arc<HashSet<String>>,
    deleted_fp: u64,
    candidate_scores: &Arc<HashMap<(String, String, String), f64>>,
    sonic_snapshot: &mut Option<(u64, Option<Arc<SonicSnapshot>>)>,
    now: chrono::DateTime<Utc>,
) -> Arc<Vec<ContextualMixTrack>> {
    let Some(catalog) = catalog else {
        return Arc::new(
            build_rolling_mix_tracks(profile, None, pending, recently_deleted, candidate_scores)
                .into_iter()
                .map(|(t, _)| t)
                .collect(),
        );
    };

    let sonic_mix_plan_epoch = crate::core::sonic::SONIC.mix_plan_epoch();
    let mut def_fp = FNV_OFFSET_BASIS;
    fnv_write_bytes(&mut def_fp, profile.name().as_bytes());
    for dt in pending
        .iter()
        .filter(|t| t.profile.eq_ignore_ascii_case(profile.name()) && t.pack_slug.is_none())
    {
        let score_key = discovery_candidate::score_lookup_key(&dt.artist, &dt.title, &dt.profile);
        if let Some(&score) = candidate_scores.get(&score_key) {
            fnv_write_bytes(&mut def_fp, dt.id.as_bytes());
            fnv_write_u64(&mut def_fp, score.to_bits());
        }
    }
    let key = MixPlanCacheKey {
        user_id: user_id.to_string(),
        slug: format!("rolling:{}", profile.name().to_ascii_lowercase()),
        date_key: now.format("%Y-%m-%d").to_string(),
        catalog_generation: catalog.generation,
        pending_fp,
        def_fp,
        deleted_fp,
        sonic_mix_plan_epoch,
    };
    let instant = Instant::now();
    let token_before = match lookup_cached_mix_plan(&key, instant) {
        MixPlanLookup::Hit(hit) => return hit,
        MixPlanLookup::Miss(token) => token,
    };

    let entries = build_rolling_mix_tracks(
        profile,
        Some(catalog.as_ref()),
        pending,
        recently_deleted,
        candidate_scores,
    );
    let cached_snap = match sonic_snapshot {
        Some((epoch, snap)) if *epoch == sonic_mix_plan_epoch => Some(snap.clone()),
        _ => None,
    };
    let has_embeddings =
        crate::core::sonic::SONIC.has_embeddings() || matches!(cached_snap, Some(Some(_)));

    let tracks = if entries.len() >= 2 && has_embeddings {
        let catalog_owned = Arc::clone(catalog);
        let deleted_owned = Arc::clone(recently_deleted);
        let built = tokio::task::spawn_blocking(move || {
            let snap = cached_snap
                .unwrap_or_else(|| acquire_sonic_snapshot(catalog_owned.as_ref(), &deleted_owned));
            let Some(ref snap_ref) = snap else {
                let plain: Vec<ContextualMixTrack> = entries.into_iter().map(|(t, _)| t).collect();
                return (snap, plain);
            };
            let (_, owned_inputs) =
                collect_owned_island_inputs(catalog_owned.as_ref(), &deleted_owned);
            let centroid =
                build_user_taste_centroid(&owned_inputs, catalog_owned.shape.as_ref(), snap_ref);
            let rerank_inputs: Vec<RerankCandidate<'_>> = entries
                .iter()
                .map(|(t, score)| RerankCandidate {
                    song_id: Some(t.song_id.as_str()),
                    engine_score: *score,
                    expires_at: None,
                })
                .collect();
            let order = rerank_candidates_by_sonic(
                &rerank_inputs,
                centroid.as_deref(),
                snap_ref,
                now,
                None,
            );
            let plain: Vec<ContextualMixTrack> = entries.into_iter().map(|(t, _)| t).collect();
            (snap, reorder_by_indices(plain, &order))
        })
        .await;
        match built {
            Ok((snap, reordered)) => {
                if !matches!(sonic_snapshot, Some((epoch, _)) if *epoch == sonic_mix_plan_epoch) {
                    *sonic_snapshot = Some((sonic_mix_plan_epoch, snap));
                }
                Arc::new(reordered)
            }
            Err(e) => {
                warn!(
                    "Blocking rolling mix rerank failed for user '{}' profile '{}': {e}",
                    user_id,
                    profile.name()
                );
                Arc::new(
                    build_rolling_mix_tracks(
                        profile,
                        Some(catalog.as_ref()),
                        pending,
                        recently_deleted,
                        candidate_scores,
                    )
                    .into_iter()
                    .map(|(t, _)| t)
                    .collect(),
                )
            }
        }
    } else {
        Arc::new(entries.into_iter().map(|(t, _)| t).collect())
    };
    store_cached_mix_plan(key, token_before, Arc::clone(&tracks), instant);
    tracks
}

fn summarize_rolling_profile(
    profile: DiscoveryProfile,
    settings: &UserSettings,
    track_count: u32,
) -> ContextualMixSummary {
    let profile_name = profile.name();
    let slug = profile_name.to_ascii_lowercase();
    let i18n_key = match profile {
        DiscoveryProfile::Conservative => "mix.rolling.conservative",
        DiscoveryProfile::Balanced => "mix.rolling.balanced",
        DiscoveryProfile::Adventurous => "mix.rolling.adventurous",
    };
    let counts = settings.parse_track_counts();
    let target = counts.get(profile_name).copied().unwrap_or(10);
    let name = UserSettings::get_playlist_name_for_profile(
        &settings.discovery_playlist_name,
        profile_name,
    );
    let custom_name = (!name.trim().is_empty()
        && name != canonical_mix_title(&slug, Some(i18n_key), None))
    .then_some(name);
    let navidrome_playlist_id = UserSettings::get_playlist_id_for_profile(
        &settings.discovery_navidrome_playlist_id,
        profile_name,
    );
    ContextualMixSummary {
        slug,
        kind: ContextualMixKind::Rolling,
        i18n_key: i18n_key.to_string(),
        custom_name,
        custom_description: None,
        built_in: true,
        country_code: None,
        local_pct: None,
        owned_pct: 0,
        offline_priority: false,
        exclude_from_core_taste: false,
        steering: None,
        active_from: None,
        active_until: None,
        expires_at: None,
        navidrome_playlist_id,
        weather_badge: None,
        track_count,
        target_tracks: target,
        valid_until_unix_ms: None,
        preparation_state: None,
        preparation_phase: None,
        preparation_current: None,
        preparation_total: None,
        taste_island: None,
    }
}

/// Returns all calendar-active, enabled `ContextualMixKind::Seasonal` definitions for `user_id`
/// at `now`, regardless of whether they currently have tracks staged or matched.
/// Used by seasonal pack generation and the ASAP startup check.
pub(crate) async fn list_calendar_active_seasonal_defs_in(
    db: &SqlitePool,
    user_id: &str,
    now: chrono::DateTime<Utc>,
) -> Result<(UserCultureProfile, Vec<(ContextualMixDefinition, Option<ContextualMixStateRow>)>), String>
{
    let settings = UserSettings::get_in(db, user_id).await?;
    let culture = UserCultureProfileRow::get_in(db, user_id)
        .await?
        .unwrap_or_default();
    if !settings.discovery_seasonal_enabled {
        return Ok((culture, Vec::new()));
    }
    let defs = ContextualMixDefinitionRow::list_visible_for_user_in(db, user_id).await?;
    let states = ContextualMixStateRow::list_for_user_in(db, user_id).await?;
    let state_by_slug: HashMap<String, ContextualMixStateRow> =
        states.into_iter().map(|s| (s.slug.clone(), s)).collect();

    let effective_country = culture.effective_country().map(str::to_string);
    let mut active = Vec::new();
    for def in defs {
        if def.kind != ContextualMixKind::Seasonal {
            continue;
        }
        let state = state_by_slug.get(&def.slug).cloned();
        let enabled_override = state
            .as_ref()
            .and_then(|s| s.enabled_override)
            .map(|v| v != 0);
        if enabled_override == Some(false) {
            continue;
        }
        let explicitly_enabled = enabled_override == Some(true) || !def.built_in;
        if def.is_active_at(
            now.month(),
            now.day(),
            now.hour(),
            Some(now.weekday().number_from_monday()),
            None,
            effective_country.as_deref(),
            explicitly_enabled,
        ) {
            active.push((def, state));
        }
    }
    Ok((culture, active))
}

const MIN_MIX_VALIDITY_MS: i64 = 60 * 1_000;
const WEATHER_NEGATIVE_RETRY_MS: i64 = 5 * 60 * 1_000;
const MAX_MIX_VALIDITY_MS: i64 = 6 * 3_600 * 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MixClock {
    hour: u32,
    minute: u32,
    weekday: u32,
}

fn mix_clock(
    now: chrono::DateTime<Utc>,
    local_hour: Option<u8>,
    local_weekday: Option<u8>,
    utc_offset_minutes: Option<i16>,
) -> Result<MixClock, Failure> {
    let invalid = |message| {
        Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            message,
        )
    };
    if local_hour.is_some_and(|h| h > 23) {
        return Err(invalid("local_hour must be in 0..=23"));
    }
    if local_weekday.is_some_and(|d| !(1..=7).contains(&d)) {
        return Err(invalid("local_weekday must be in 1..=7"));
    }
    if let Some(minutes) = utc_offset_minutes {
        if !(-720..=840).contains(&minutes) {
            return Err(invalid("utc_offset_minutes must be in -720..=840"));
        }
        // Derive every field at the same instant, even if a weather lookup crossed midnight.
        let local = now + chrono::Duration::minutes(i64::from(minutes));
        return Ok(MixClock {
            hour: local.hour(),
            minute: local.minute(),
            weekday: local.weekday().number_from_monday(),
        });
    }
    // Older clients supplied only the hour and weekday.
    Ok(MixClock {
        hour: local_hour.map_or_else(|| now.hour(), u32::from),
        minute: now.minute(),
        weekday: local_weekday.map_or_else(|| now.weekday().number_from_monday(), u32::from),
    })
}

fn time_schedule_matches(def: &ContextualMixDefinition, hour: u32, weekday: u32) -> bool {
    let hour_ok = def
        .hour_window
        .as_ref()
        .is_none_or(|w| w.is_active(hour));
    let weekday_ok = def.days_of_week.is_empty()
        || def.days_of_week.iter().any(|&d| u32::from(d) == weekday);
    hour_ok && weekday_ok
}

/// Computes the earliest Unix timestamp (ms) when the active contextual mixes for `now` may change:
/// 1. Next client-local `HourWindow` or `days_of_week` transition across enabled definitions.
/// 2. Next UTC midnight (`daily_track_hash` and `CalendarWindow` rollover).
/// 3. Live weather cache expiry (`WEATHER_CACHE` 30-minute TTL) when weather was resolved or
///    weather-reactive mixes are enabled with a known expiry timestamp.
///
/// Clamps the result to `[now + 60s, now + 6h]` so clients never tight-loop or wait forever.
fn compute_mixes_valid_until_unix_ms(
    defs: &[ContextualMixDefinition],
    state_by_slug: &HashMap<&str, &ContextualMixStateRow>,
    settings: &UserSettings,
    effective_country: Option<&str>,
    now: chrono::DateTime<Utc>,
    clock: MixClock,
    weather_expiry_ms: Option<i64>,
) -> i64 {
    let now_ms = now.timestamp_millis();
    let min_ms = now_ms.saturating_add(MIN_MIX_VALIDITY_MS);
    let max_ms = now_ms.saturating_add(MAX_MIX_VALIDITY_MS);

    // 1. Next UTC midnight (daily_track_hash + CalendarWindow rollover).
    let next_utc_midnight_ms = now
        .date_naive()
        .succ_opt()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|dt| dt.and_utc().timestamp_millis())
        .unwrap_or(max_ms);
    let mut earliest = next_utc_midnight_ms;

    // 2. Earliest client-local hour or weekday transition across enabled definitions.
    let ms_into_hour = ((i64::from(clock.minute) * 60 + i64::from(now.second())) * 1_000)
        + i64::from(now.timestamp_subsec_millis().min(999));
    let ms_to_next_hour = (3_600_000_i64 - ms_into_hour).max(0);

    let mut has_enabled_weather_def = false;
    let mut scheduled_defs: Vec<&ContextualMixDefinition> = Vec::new();
    for def in defs {
        if def.kind == ContextualMixKind::Seasonal && !settings.discovery_seasonal_enabled {
            continue;
        }
        let state = state_by_slug.get(def.slug.as_str()).copied();
        let enabled_override = state.and_then(|s| s.enabled_override).map(|v| v != 0);
        if enabled_override == Some(false) {
            continue;
        }
        let explicitly_enabled = enabled_override == Some(true) || !def.built_in;
        if !def.enabled && !explicitly_enabled {
            continue;
        }
        if !def.countries.is_empty() {
            let country_ok = effective_country.is_some_and(|c| {
                def.countries
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(c))
            });
            if !country_ok {
                continue;
            }
        }
        // Skip definitions whose calendar window is not currently active today (UTC midnight
        // already covers calendar window transitions).
        if let Some(ref cal) = def.calendar_window {
            if !cal.is_active(now.month(), now.day()) {
                continue;
            }
        }
        if !def.weather_conditions.is_empty() {
            has_enabled_weather_def = true;
        }
        if def.hour_window.is_some() || !def.days_of_week.is_empty() {
            scheduled_defs.push(def);
        }
    }

    if !scheduled_defs.is_empty() {
        for step in 1..=24_u32 {
            let total_hours = clock.hour + step;
            let future_hour = total_hours % 24;
            let future_weekday = if total_hours >= 24 {
                (clock.weekday % 7) + 1
            } else {
                clock.weekday
            };
            let any_changed = scheduled_defs.iter().any(|def| {
                time_schedule_matches(def, clock.hour, clock.weekday)
                    != time_schedule_matches(def, future_hour, future_weekday)
            });
            if any_changed {
                let transition_ms = now_ms
                    .saturating_add(ms_to_next_hour)
                    .saturating_add((i64::from(step) - 1) * 3_600_000);
                earliest = earliest.min(transition_ms);
                break;
            }
        }
    }

    // 3. Weather cache expiry when weather-reactive mixes are enabled. When weather lookup
    //    temporarily failed (`weather_expiry_ms == None`), cap to the 5-minute negative TTL so
    //    weather mixes recover promptly instead of waiting up to 6 hours.
    if has_enabled_weather_def {
        let weather_cap = weather_expiry_ms
            .unwrap_or_else(|| now_ms.saturating_add(WEATHER_NEGATIVE_RETRY_MS));
        earliest = earliest.min(weather_cap);
    }

    earliest.clamp(min_ms, max_ms)
}

/// Lists active contextual mixes for `ctx` as pure structured client-i18n summaries:
/// 1. Active calendar Seasonal Packs that currently have at least one playable track (staged or owned),
///    sorted by narrowest calendar window first so event packs lead broad seasons
/// 2. Active Moment Mixes (always-surfaced + live weather + matching current hour/weekday window,
///    hiding empty strict-rule mixes)
/// 3. Enabled Rolling Discovery profiles (`mix.rolling.conservative` / `balanced` / `adventurous`)
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn list_active_contextual_mixes_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    now: chrono::DateTime<Utc>,
    local_hour: Option<u8>,
    local_weekday: Option<u8>,
    weather: Option<WeatherSnapshot>,
) -> Result<Vec<ContextualMixSummary>, Failure> {
    let weather_expiry_ms = weather.as_ref().map(|_| {
        now.timestamp_millis()
            .saturating_add(crate::core::weather::WEATHER_HIT_TTL.as_millis() as i64)
    });
    list_active_contextual_mixes_with_weather_expiry_in(
        db,
        navidrome,
        music_path,
        ctx,
        now,
        local_hour,
        local_weekday,
        None,
        weather,
        weather_expiry_ms,
    )
    .await
}

// Clients prune missing mixes and their pins on success. A linked library that failed
// to load must never look like an empty one.
async fn linked_mix_catalog(
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
) -> Result<Option<Arc<UserCatalog>>, Failure> {
    match navidrome.navidrome_of(&ctx.id()).await {
        Ok(navi) => fetch_user_catalog_cached(&ctx.user_id, &navi)
            .await
            .map(Some)
            .map_err(|e| navidrome_failure(Stage::Playlist, &e)),
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => Ok(None),
        Err(e) => Err(e.failure(Stage::Playlist, e.to_string())),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn list_active_contextual_mixes_with_weather_expiry_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    now: chrono::DateTime<Utc>,
    local_hour: Option<u8>,
    local_weekday: Option<u8>,
    utc_offset_minutes: Option<i16>,
    weather: Option<WeatherSnapshot>,
    weather_expiry_ms: Option<i64>,
) -> Result<Vec<ContextualMixSummary>, Failure> {
    let clock = mix_clock(now, local_hour, local_weekday, utc_offset_minutes)?;
    let settings = UserSettings::get_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let culture = get_culture_profile_in(db, &ctx.user_id).await?;
    let mut pending = DiscoveryTrackRow::pending_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let defs = ContextualMixDefinitionRow::list_visible_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let states = ContextualMixStateRow::list_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let state_by_slug: HashMap<&str, &ContextualMixStateRow> =
        states.iter().map(|s| (s.slug.as_str(), s)).collect();

    let effective_country = culture.effective_country();
    let weather_condition = weather.as_ref().map(|w| w.condition);
    let mut active_defs: Vec<(&ContextualMixDefinition, Option<&ContextualMixStateRow>)> =
        Vec::new();

    for def in &defs {
        if def.kind == ContextualMixKind::Seasonal && !settings.discovery_seasonal_enabled {
            continue;
        }
        let state = state_by_slug.get(def.slug.as_str()).copied();
        let enabled_override = state.and_then(|s| s.enabled_override).map(|v| v != 0);
        if enabled_override == Some(false) {
            continue;
        }
        let explicitly_enabled = enabled_override == Some(true) || !def.built_in;
        if !def.is_active_at(
            now.month(),
            now.day(),
            clock.hour,
            Some(clock.weekday),
            weather_condition,
            effective_country,
            explicitly_enabled,
        ) {
            continue;
        }
        active_defs.push((def, state));
    }

    let has_active_contextual = !active_defs.is_empty();
    let needs_reconcile = pending.iter().any(needs_song_id_reconciliation);
    let sonic_ready = crate::core::sonic::SONIC.has_embeddings();

    let catalog = if has_active_contextual || needs_reconcile || sonic_ready {
        linked_mix_catalog(navidrome, ctx).await?
    } else {
        None
    };

    if let Some(ref cat) = catalog {
        reconcile_discovery_song_ids_in(db, &cat.subsonic, music_path, &mut pending).await;
    }

    let has_seasonal = (active_defs.iter()).any(|(def, _)| def.kind == ContextualMixKind::Seasonal);
    let kept = if has_seasonal {
        kept_for_mixes_in(db, &ctx.user_id, catalog.as_deref(), music_path, now).await?
    } else {
        Arc::default()
    };
    let recently_deleted = Arc::new(load_recently_deleted_song_ids(Some(db), &ctx.user_id).await);
    let pending = Arc::new(pending);
    let pending_fp = fingerprint_pending(&pending);
    let deleted_fp = fingerprint_deleted(&recently_deleted);
    let mut sonic_snapshot = None;

    let live_progress = live_discovery_progress_for(&ctx.user_id).await;
    let queued_profiles = crate::server_fns::discovery::pending_generation_profiles_for(&ctx.user_id);

    let mut seasonal: Vec<(u32, ContextualMixSummary)> = Vec::new();
    let mut moments: Vec<((u8, u16), ContextualMixSummary)> = Vec::new();

    for (def, state) in active_defs {
        let tracks = cached_contextual_mix_tracks(
            &ctx.user_id,
            def,
            catalog.as_ref(),
            &pending,
            pending_fp,
            &kept,
            &recently_deleted,
            deleted_fp,
            &mut sonic_snapshot,
            now,
        )
        .await;
        let mut summary = summarize_definition(
            def,
            &culture,
            state,
            now,
            tracks.len() as u32,
            weather.as_ref(),
        );
        match def.kind {
            ContextualMixKind::Seasonal => {
                apply_seasonal_preparation(&mut summary, def, live_progress.as_ref());
                // Surface seasonal mixes that have playable tracks or are actively preparing.
                if summary.track_count > 0 || summary.preparation_state.is_some() {
                    let span_days = def
                        .calendar_window
                        .as_ref()
                        .map(|w| w.span_days())
                        .unwrap_or(u32::MAX);
                    seasonal.push((span_days, summary));
                }
            }
            ContextualMixKind::Moment => {
                // Never surface empty strict-rule mixes (e.g. 80s Wave with 0 80s tracks).
                let is_strict = def.selection_rules.as_ref().is_some_and(|r| r.strict_match);
                if is_strict && summary.track_count == 0 {
                    continue;
                }
                let sort_key: (u8, u16) = if def.offline_priority {
                    (0, 0)
                } else if !def.weather_conditions.is_empty() {
                    (1, 0)
                } else if def.hour_window.is_some() || !def.days_of_week.is_empty() {
                    (2, 0)
                } else if !def
                    .selection_rules
                    .as_ref()
                    .is_some_and(MixSelectionRules::has_selection_filters)
                {
                    (3, 0)
                } else if let Some((start_year, _)) =
                    def.selection_rules.as_ref().and_then(|r| r.year_range)
                {
                    // Keep decade mixes in chronological order (80s Wave < 90s Mix < 2000s Mix).
                    (5, start_year)
                } else {
                    (4, 0)
                };
                moments.push((sort_key, summary));
            }
            ContextualMixKind::Rolling => {}
        }
    }

    // Prioritize narrow holiday/event packs ahead of broad multi-month seasons.
    seasonal.sort_by(|(span_a, sum_a), (span_b, sum_b)| {
        span_a.cmp(span_b).then_with(|| sum_a.slug.cmp(&sum_b.slug))
    });

    // Put Drive / offline_priority moments first, then live weather mixes, then scheduled time/day
    // moments, then mood moments, then library-rule smart mixes, then chronological decade capsules.
    moments.sort_by(|(key_a, sum_a), (key_b, sum_b)| {
        key_a.cmp(key_b).then_with(|| sum_a.slug.cmp(&sum_b.slug))
    });

    // Adaptive daily taste mixes share the per-request SonicSnapshot with Moment mixes.
    let taste_islands = cached_taste_islands(
        &ctx.user_id,
        catalog.as_ref(),
        &recently_deleted,
        deleted_fp,
        &mut sonic_snapshot,
        now,
    )
    .await;

    // Preserve legacy ordering: seasonal -> moments -> taste_islands -> rolling so older clients'
    // `.take(12)` caps still receive Drive Mix, Weather, and Time-of-Day ahead of Daily Mixes.
    let mut mixes = Vec::new();
    mixes.extend(seasonal.into_iter().map(|(_, s)| s));
    mixes.extend(moments.into_iter().map(|(_, s)| s));
    for island in taste_islands.iter() {
        if island.tracks.is_empty() {
            continue;
        }
        let state = state_by_slug.get(island.slug.as_str()).copied();
        mixes.push(summarize_taste_island(island, state));
    }

    // Rolling Personal Mixes (count ONLY reconciled playable pending tracks matching resolve)
    if settings.discovery_enabled {
        let candidate_scores = if !pending.is_empty() {
            Arc::new(
                discovery_candidate::scores_for_user_in(db, &ctx.user_id)
                    .await
                    .map_err(|e| database_failure(Stage::Input, e))?,
            )
        } else {
            Arc::new(HashMap::new())
        };
        for profile in parse_profiles(&settings.discovery_profiles) {
            let playable_count = cached_rolling_mix_tracks(
                &ctx.user_id,
                profile,
                catalog.as_ref(),
                &pending,
                pending_fp,
                &recently_deleted,
                deleted_fp,
                &candidate_scores,
                &mut sonic_snapshot,
                now,
            )
            .await
            .len() as u32;
            let mut summary = summarize_rolling_profile(profile, &settings, playable_count);
            apply_rolling_preparation(
                &mut summary,
                profile,
                live_progress.as_ref(),
                &queued_profiles,
            );
            mixes.push(summary);
        }
    }

    let valid_until = compute_mixes_valid_until_unix_ms(
        &defs,
        &state_by_slug,
        &settings,
        effective_country,
        now,
        clock,
        weather_expiry_ms,
    );
    for mix in &mut mixes {
        mix.valid_until_unix_ms = Some(valid_until);
    }

    Ok(mixes)
}

/// Fast seasonal-only path for `GET /api/client/bootstrap`: evaluates ONLY active seasonal packs
/// (skipping Moment, Smart Collection, Decade, and Rolling mixes and avoiding any Navidrome fetch
/// outside active seasonal windows).
pub(crate) async fn list_active_seasonal_packs_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    now: chrono::DateTime<Utc>,
) -> Result<Vec<SeasonalPackSummary>, Failure> {
    let settings = UserSettings::get_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    if !settings.discovery_seasonal_enabled {
        return Ok(Vec::new());
    }
    let culture = get_culture_profile_in(db, &ctx.user_id).await?;
    let defs = ContextualMixDefinitionRow::list_visible_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let states = ContextualMixStateRow::list_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let state_by_slug: HashMap<&str, &ContextualMixStateRow> =
        states.iter().map(|s| (s.slug.as_str(), s)).collect();

    let effective_country = culture.effective_country();
    let hour = now.hour();
    let weekday = now.weekday().number_from_monday();

    let active_seasonal: Vec<(&ContextualMixDefinition, Option<&ContextualMixStateRow>)> = defs
        .iter()
        .filter(|def| def.kind == ContextualMixKind::Seasonal)
        .filter_map(|def| {
            let state = state_by_slug.get(def.slug.as_str()).copied();
            let enabled_override = state.and_then(|s| s.enabled_override).map(|v| v != 0);
            if enabled_override == Some(false) {
                return None;
            }
            let explicitly_enabled = enabled_override == Some(true) || !def.built_in;
            if !def.is_active_at(
                now.month(),
                now.day(),
                hour,
                Some(weekday),
                None,
                effective_country,
                explicitly_enabled,
            ) {
                return None;
            }
            Some((def, state))
        })
        .collect();

    if active_seasonal.is_empty() {
        return Ok(Vec::new());
    }

    let mut pending = DiscoveryTrackRow::pending_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;

    let catalog: Option<Arc<UserCatalog>> = match navidrome.navidrome_of(&ctx.id()).await {
        Ok(navi) => match fetch_user_catalog_cached(&ctx.user_id, &navi).await {
            Ok(catalog) => Some(catalog),
            Err(e) => {
                warn!(
                    "Could not fetch Navidrome songs for bootstrap seasonal packs (user {}): {}",
                    ctx.user_id, e
                );
                None
            }
        },
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => None,
        Err(e) => {
            warn!(
                "Could not resolve Navidrome client for bootstrap seasonal packs (user {}): {}",
                ctx.user_id, e
            );
            None
        }
    };

    if let Some(ref cat) = catalog {
        reconcile_discovery_song_ids_in(db, &cat.subsonic, music_path, &mut pending).await;
    }

    let kept =
        kept_for_mixes_in(db, &ctx.user_id, catalog.as_deref(), music_path, now).await?;
    let recently_deleted = Arc::new(load_recently_deleted_song_ids(Some(db), &ctx.user_id).await);
    let pending = Arc::new(pending);
    let pending_fp = fingerprint_pending(&pending);
    let deleted_fp = fingerprint_deleted(&recently_deleted);
    let mut sonic_snapshot = None;

    let mut seasonal: Vec<(u32, ContextualMixSummary)> = Vec::new();
    for (def, state) in active_seasonal {
        let tracks = cached_contextual_mix_tracks(
            &ctx.user_id,
            def,
            catalog.as_ref(),
            &pending,
            pending_fp,
            &kept,
            &recently_deleted,
            deleted_fp,
            &mut sonic_snapshot,
            now,
        )
        .await;
        if tracks.is_empty() {
            continue;
        }
        let summary = summarize_definition(def, &culture, state, now, tracks.len() as u32, None);
        let span_days = def
            .calendar_window
            .as_ref()
            .map(|w| w.span_days())
            .unwrap_or(u32::MAX);
        seasonal.push((span_days, summary));
    }

    seasonal.sort_by(|(span_a, sum_a), (span_b, sum_b)| {
        span_a.cmp(span_b).then_with(|| sum_a.slug.cmp(&sum_b.slug))
    });

    Ok(seasonal
        .into_iter()
        .map(|(_, m)| SeasonalPackSummary {
            title: canonical_mix_title(&m.slug, Some(&m.i18n_key), m.custom_name.as_deref()),
            slug: m.slug,
            subtitle: m.custom_description.unwrap_or_default(),
            track_count: m.track_count,
            local_ratio: m.local_pct.map(|p| f32::from(p) / 100.0).unwrap_or(0.0),
        })
        .collect())
}

/// Updates the user's live culture steering (`MoreLocal`, `Balanced`, `MoreInternational`) for
/// any seasonal contextual mix slug (supporting legacy `"noel"` / `"holiday"` / `"nye"` aliases).
pub(crate) async fn steer_seasonal_pack_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    slug: &str,
    steering: CultureSteering,
    now: chrono::DateTime<Utc>,
) -> Result<ContextualMixSummary, Failure> {
    let canonical = canonical_slug(slug)?;
    let def = ContextualMixDefinitionRow::get_visible_by_slug_in(db, &ctx.user_id, &canonical)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?
        .ok_or_else(|| {
            Failure::new(
                FailureCode::UnknownHandle,
                Stage::Input,
                RetryAdvice::NotRetryable,
                format!("Unknown contextual mix '{slug}'"),
            )
        })?;
    if def.kind != ContextualMixKind::Seasonal {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            format!(
                "Mix '{}' is a {} mix; cultural steering is only supported for seasonal packs",
                def.slug,
                def.kind.as_str()
            ),
        ));
    }
    let settings = UserSettings::get_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    if !settings.discovery_seasonal_enabled {
        return Err(crate::core::discovery::seasonal_disabled());
    }
    let culture = get_culture_profile_in(db, &ctx.user_id).await?;
    let base_local = def.effective_base_local_ratio(&culture).unwrap_or(0.0);
    let effective_ratio = steering.effective_ratio(base_local);
    let state = ContextualMixStateRow::upsert_steering_in(
        db,
        &ctx.user_id,
        &def.slug,
        steering,
        effective_ratio,
    )
    .await
    .map_err(|e| database_failure(Stage::Input, e))?;
    let mut pending = DiscoveryTrackRow::pending_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let catalog: Option<Arc<UserCatalog>> = match navidrome.navidrome_of(&ctx.id()).await {
        Ok(navi) => match fetch_user_catalog_cached(&ctx.user_id, &navi).await {
            Ok(catalog) => Some(catalog),
            Err(e) => {
                warn!(
                    "Could not fetch Navidrome songs while steering seasonal pack '{}' for user {}: {}",
                    def.slug, ctx.user_id, e
                );
                None
            }
        },
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => None,
        Err(e) => {
            warn!(
                "Could not resolve Navidrome client while steering seasonal pack '{}' for user {}: {}",
                def.slug, ctx.user_id, e
            );
            None
        }
    };
    if let Some(ref cat) = catalog {
        reconcile_discovery_song_ids_in(db, &cat.subsonic, music_path, &mut pending).await;
    }
    let kept =
        kept_for_mixes_in(db, &ctx.user_id, catalog.as_deref(), music_path, now).await?;
    let recently_deleted = Arc::new(load_recently_deleted_song_ids(Some(db), &ctx.user_id).await);
    let pending = Arc::new(pending);
    let pending_fp = fingerprint_pending(&pending);
    let deleted_fp = fingerprint_deleted(&recently_deleted);
    let mut sonic_snapshot = None;
    let tracks = cached_contextual_mix_tracks(
        &ctx.user_id,
        &def,
        catalog.as_ref(),
        &pending,
        pending_fp,
        &kept,
        &recently_deleted,
        deleted_fp,
        &mut sonic_snapshot,
        now,
    )
    .await;
    let summary = summarize_definition(&def, &culture, Some(&state), now, tracks.len() as u32, None);
    crate::events::notify_user(
        &ctx.id(),
        &[shared::events::StateDomain::Mixes],
        None,
        Some(def.slug.clone()),
    );
    Ok(summary)
}

/// Where Navidrome lists each song `user_id` keeps in a seasonal mix of now, or will after its next
/// scan, by pack. `discovery` is the place of the Discovery folder in the listener's folder.
async fn kept_places_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    user_id: &str,
    discovery: &NavidromePlace,
    now: chrono::DateTime<Utc>,
) -> Result<HashMap<String, Vec<(i64, String)>>, String> {
    let mut places: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    let kept = kept_this_season_in(db, user_id, now).await?;
    if kept.is_empty() {
        return Ok(places);
    }
    let folder = Folder::get_for_user_in(db, user_id).await?;
    let above = discovery.path.strip_suffix("Discovery");
    let mut catalog = None;
    for track in kept {
        let Some(slug) = track.pack_slug.as_deref() else {
            continue;
        };
        if track.status == DiscoveryStatus::Promoting {
            places.entry(slug.to_string()).or_default();
            continue;
        }
        let below = (folder.as_ref())
            .and_then(|f| Path::new(&track.path).strip_prefix(&f.path).ok())
            .and_then(Path::to_str);
        let place = match (above, below) {
            (Some(above), Some(below)) if kept_file_exists(&track).await => {
                Some((discovery.library_id, format!("{above}{below}")))
            }
            // Moved since, or kept by a version that did not store the path: its id tells.
            _ => {
                if catalog.is_none() {
                    let read = fetch_user_catalog_cached(user_id, navi).await;
                    catalog = Some(read.map_err(|e| e.to_string())?);
                }
                (catalog.as_ref().zip(track.song_id.as_deref()))
                    .and_then(|(catalog, id)| catalog.get(id))
                    .filter(|song| !is_staged_discovery_path(&song.path))
                    .and_then(|song| {
                        let path = paths::inside(&song.path)?.to_str()?;
                        Some((song.native_library.as_ref()?.id, path.to_string()))
                    })
            }
        };
        if let Some(place) = place {
            places.entry(slug.to_string()).or_default().push(place);
        }
    }
    Ok(places)
}

/// Gives each seasonal mix a Navidrome smart playlist of its staged and kept songs. Outside its
/// window a mix gets no new one, and the one it has follows its songs until the last is gone.
pub(crate) async fn reconcile_seasonal_playlists_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    user_id: &str,
    discovery_place: &NavidromePlace,
    now: chrono::DateTime<Utc>,
) -> Result<Vec<String>, String> {
    let settings = UserSettings::get_in(db, user_id).await?;
    let culture = UserCultureProfileRow::get_in(db, user_id)
        .await?
        .unwrap_or_default();
    let defs = ContextualMixDefinitionRow::list_visible_for_user_in(db, user_id).await?;
    let states = ContextualMixStateRow::list_for_user_in(db, user_id).await?;
    let pending = DiscoveryTrackRow::pending_for_user_in(db, user_id).await?;
    let kept = kept_places_in(db, navi, user_id, discovery_place, now).await?;
    let state_by_slug: HashMap<&str, &ContextualMixStateRow> =
        states.iter().map(|s| (s.slug.as_str(), s)).collect();

    let seasonal_root = discovery_place.child("Seasonal");
    let mut reconciled_slugs = Vec::new();
    let mut failed = false;

    for def in &defs {
        if def.kind != ContextualMixKind::Seasonal || !def.sync_to_navidrome {
            continue;
        }
        let state = state_by_slug.get(def.slug.as_str()).copied();
        let enabled_override = state.and_then(|s| s.enabled_override).map(|v| v != 0);
        let explicitly_enabled = enabled_override == Some(true) || !def.built_in;
        let active = settings.discovery_seasonal_enabled
            && enabled_override != Some(false)
            && def.is_active_at(
                now.month(),
                now.day(),
                now.hour(),
                Some(now.weekday().number_from_monday()),
                None,
                culture.effective_country(),
                explicitly_enabled,
            );

        let kept_songs = kept.get(&def.slug);
        let has_songs = kept_songs.is_some()
            || pending
                .iter()
                .any(|t| t.pack_slug.as_deref() == Some(def.slug.as_str()));

        let stored_id = state.and_then(|s| s.navidrome_playlist_id.as_deref());

        if settings.discovery_seasonal_enabled && has_songs && (active || stored_id.is_some()) {
            let place = seasonal_root.child(&def.slug);
            let rules = filepath_rules_with_songs(
                place.library_id,
                &place.song_prefix(),
                kept_songs.map_or(&[], Vec::as_slice),
            );
            // Navidrome smart playlist name uses custom_name when set, else the canonical mix title
            // so Navidrome, Web, Desktop, Android, and Android Auto always match.
            let playlist_name = canonical_mix_title(
                &def.slug,
                Some(&def.i18n_key),
                def.custom_name.as_deref(),
            );
            let comment = format!("soulbeet:contextual:{}", def.slug);
            // None keeps the stored end: outside the window these dates may be next season's.
            let expires_at = def
                .calendar_window
                .as_ref()
                .filter(|_| active)
                .and_then(|w| w.cycle_dates(now.year(), now.month(), now.day()))
                .map(|(_, _, exp)| exp);

            let existing = match stored_id {
                Some(id) => match navi.get_native_playlist(id).await {
                    Ok(pl) => pl,
                    Err(e) => {
                        failed = true;
                        warn!(
                            "Could not check seasonal Navidrome playlist '{}' ({}) for user {}: {}",
                            def.slug, id, user_id, e
                        );
                        continue;
                    }
                },
                None => None,
            };

            let (playlist_id, created_new) = match existing {
                Some(pl) => {
                    if !pl.is_smart() || !pl.owner_name.eq_ignore_ascii_case(navi.username()) {
                        failed = true;
                        continue;
                    }
                    let change = SmartPlaylistChange {
                        name: (pl.name != playlist_name).then_some(playlist_name.as_str()),
                        rules: (pl.rules.as_ref() != Some(&rules)).then_some(&rules),
                    };
                    if change.name.is_some() || change.rules.is_some() {
                        if let Err(e) = navi.update_smart_playlist(&pl.id, &change).await {
                            failed = true;
                            warn!(
                                "Could not update seasonal Navidrome playlist '{}' ({}) for user {}: {}",
                                def.slug, pl.id, user_id, e
                            );
                            continue;
                        }
                    }
                    (pl.id, false)
                }
                None if !active => continue,
                None => {
                    let created_id = match navi
                        .create_smart_playlist(&playlist_name, &comment, &rules)
                        .await
                    {
                        Ok(id) => id,
                        Err(e) => {
                            failed = true;
                            warn!(
                                "Could not create seasonal Navidrome smart playlist '{}' for user {}: {}",
                                playlist_name, user_id, e
                            );
                            continue;
                        }
                    };
                    info!(
                        "Created seasonal Navidrome smart playlist '{}' ({}) for user {}",
                        playlist_name, created_id, user_id
                    );
                    (created_id, true)
                }
            };

            // The request may have outlived its mix. Roll back a newly created playlist
            // in that case, just as when persisting its id fails.
            let saved = match lock_current_mix(db, def).await {
                Ok(Some(_guard)) => {
                    ContextualMixStateRow::upsert_playlist_id_in(
                        db,
                        user_id,
                        &def.slug,
                        Some(&playlist_id),
                        expires_at.as_deref(),
                    )
                    .await
                }
                Ok(None) => Err("seasonal mix changed".to_string()),
                Err(e) => Err(e),
            };
            if let Err(e) = saved {
                failed = true;
                if created_new {
                    let undone = match navi.delete_smart_playlist(&playlist_id).await {
                        Ok(()) => "rolled back".to_string(),
                        Err(del_err) => format!("left in Navidrome: {del_err}"),
                    };
                    warn!(
                        "Failed to persist seasonal playlist '{}' ({}) for user {} ({e}); {undone}",
                        def.slug, playlist_id, user_id
                    );
                } else {
                    warn!(
                        "Failed to persist seasonal playlist '{}' ({}) for user {}: {}",
                        def.slug, playlist_id, user_id, e
                    );
                }
                continue;
            }
            reconciled_slugs.push(def.slug.clone());
        } else if let Some(st) = state {
            // Never keep an empty seasonal smart playlist in Navidrome, and always remove
            // seasonal smart playlists when the user has turned Seasonal Mixes off.
            if !has_songs || !settings.discovery_seasonal_enabled {
                if let Some(ref pl_id) = st.navidrome_playlist_id {
                    if !delete_seasonal_smart_playlist(navi, &def.slug, pl_id, user_id).await {
                        failed = true;
                        continue;
                    }
                    if let Err(e) = ContextualMixStateRow::upsert_playlist_id_in(
                        db,
                        user_id,
                        &def.slug,
                        None,
                        None,
                    )
                    .await
                    {
                        failed = true;
                        warn!(
                            "Failed to clear seasonal playlist id for '{}' (user {}): {}",
                            def.slug, user_id, e
                        );
                    }
                }
            }
        }
    }

    // Clean up orphaned states from retired/deleted seasonal mixes (e.g. retired built-ins like
    // `diwali`): delete their Navidrome smart playlist whenever Seasonal Mixes are off or no
    // pending tracks remain, and drop the state row itself once no pending tracks remain.
    cleanup_orphaned_seasonal_states_in(
        db,
        navi,
        user_id,
        &defs,
        &states,
        &pending,
        settings.discovery_seasonal_enabled,
    )
    .await?;

    if failed {
        return Err("Could not update all seasonal playlists".into());
    }
    Ok(reconciled_slugs)
}

async fn delete_seasonal_smart_playlist(
    navi: &NavidromeClient,
    slug: &str,
    pl_id: &str,
    user_id: &str,
) -> bool {
    match navi.delete_smart_playlist(pl_id).await {
        Ok(()) => true,
        Err(soulbeet::NavidromeError::Http { status: 404, .. }) => true,
        Err(e) => match navi.get_native_playlist(pl_id).await {
            Ok(None) => true,
            _ => {
                warn!(
                    "Could not clean up seasonal Navidrome playlist '{}' ({}) for user {}: {}",
                    slug, pl_id, user_id, e
                );
                false
            }
        },
    }
}

async fn cleanup_orphaned_seasonal_states_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    user_id: &str,
    defs: &[ContextualMixDefinition],
    states: &[ContextualMixStateRow],
    pending: &[DiscoveryTrack],
    seasonal_enabled: bool,
) -> Result<(), String> {
    let mut failed = false;
    let known_slugs: HashSet<&str> = defs.iter().map(|d| d.slug.as_str()).collect();
    for st in states {
        if known_slugs.contains(st.slug.as_str()) || is_taste_island_slug(&st.slug) {
            continue;
        }
        let has_pending = pending
            .iter()
            .any(|t| t.pack_slug.as_deref() == Some(st.slug.as_str()))
            || DiscoveryTrackRow::has_staged_pack_in(db, &st.slug, Some(user_id)).await?;
        if !has_pending {
            let cleaned = match st.navidrome_playlist_id.as_deref() {
                Some(pl_id) => delete_seasonal_smart_playlist(navi, &st.slug, pl_id, user_id).await,
                None => true,
            };
            if cleaned {
                if let Err(e) = ContextualMixStateRow::delete_in(db, user_id, &st.slug).await {
                    failed = true;
                    warn!(
                        "Failed to delete retired contextual_mix_states row '{}' for user {}: {}",
                        st.slug, user_id, e
                    );
                }
            } else {
                failed = true;
            }
        } else if !seasonal_enabled {
            // Seasonal Mixes are off: remove any lingering Navidrome smart playlist immediately,
            // while keeping the row (and expires_at) until pending tracks expire or are reviewed.
            if let Some(pl_id) = st.navidrome_playlist_id.as_deref() {
                if delete_seasonal_smart_playlist(navi, &st.slug, pl_id, user_id).await {
                    if let Err(e) = ContextualMixStateRow::upsert_playlist_id_in(
                        db,
                        user_id,
                        &st.slug,
                        None,
                        None,
                    )
                    .await
                    {
                        failed = true;
                        warn!(
                            "Failed to clear retired seasonal playlist id for '{}' (user {}): {}",
                            st.slug, user_id, e
                        );
                    }
                } else {
                    failed = true;
                }
            }
        }
    }
    if failed {
        return Err("Could not remove all retired seasonal playlists".into());
    }
    Ok(())
}

/// Returns `true` if `user_id` currently has any stored Navidrome smart playlist IDs for a
/// seasonal (known or orphaned) contextual mix. Used to avoid unnecessary Navidrome logins when
/// nothing needs cleanup.
pub(crate) async fn has_stored_seasonal_playlist_ids_in(
    db: &SqlitePool,
    user_id: &str,
) -> Result<bool, String> {
    let defs = ContextualMixDefinitionRow::list_visible_for_user_in(db, user_id).await?;
    let states = ContextualMixStateRow::list_for_user_in(db, user_id).await?;
    let moment_slugs: HashSet<&str> = defs
        .iter()
        .filter(|d| d.kind == ContextualMixKind::Moment)
        .map(|d| d.slug.as_str())
        .collect();
    Ok(states.iter().any(|st| {
        st.navidrome_playlist_id.is_some()
            && !moment_slugs.contains(st.slug.as_str())
            && !is_taste_island_slug(&st.slug)
    }))
}

/// Cleans up stale seasonal Navidrome smart playlists without needing a `NavidromePlace`:
/// - Deletes every seasonal smart playlist (known or orphaned) when `discovery_seasonal_enabled`
///   is `false`, even if pending tracks still exist on disk.
/// - Deletes empty seasonal smart playlists (`!has_songs`) even when `discovery_enabled` is
///   `false` so expired/emptied seasonal packs never linger in Navidrome.
/// - Never touches `ContextualMixKind::Moment` playlists.
pub(crate) async fn cleanup_stale_seasonal_playlists_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    user_id: &str,
    now: chrono::DateTime<Utc>,
) -> Result<(), String> {
    let settings = UserSettings::get_in(db, user_id).await?;
    let defs = ContextualMixDefinitionRow::list_visible_for_user_in(db, user_id).await?;
    let states = ContextualMixStateRow::list_for_user_in(db, user_id).await?;
    let pending = DiscoveryTrackRow::pending_for_user_in(db, user_id).await?;
    let mut kept = Vec::new();
    for track in kept_this_season_in(db, user_id, now).await? {
        if kept_file_exists(&track).await {
            kept.push(track);
        }
    }
    let state_by_slug: HashMap<&str, &ContextualMixStateRow> =
        states.iter().map(|s| (s.slug.as_str(), s)).collect();

    let mut failed = false;
    for def in &defs {
        if def.kind != ContextualMixKind::Seasonal {
            continue;
        }
        let Some(st) = state_by_slug.get(def.slug.as_str()).copied() else {
            continue;
        };
        let Some(pl_id) = st.navidrome_playlist_id.as_deref() else {
            continue;
        };
        let has_songs = pending
            .iter()
            .chain(&kept)
            .any(|t| t.pack_slug.as_deref() == Some(def.slug.as_str()));
        if !settings.discovery_seasonal_enabled || !has_songs {
            if !delete_seasonal_smart_playlist(navi, &def.slug, pl_id, user_id).await {
                failed = true;
                continue;
            }
            info!(
                "Cleaned up seasonal Navidrome playlist '{}' ({}) for user {}",
                def.slug, pl_id, user_id
            );
            if let Err(e) = ContextualMixStateRow::upsert_playlist_id_in(
                db,
                user_id,
                &def.slug,
                None,
                None,
            )
            .await
            {
                failed = true;
                warn!(
                    "Failed to clear seasonal playlist id for '{}' (user {}): {}",
                    def.slug, user_id, e
                );
            }
        }
    }

    cleanup_orphaned_seasonal_states_in(
        db,
        navi,
        user_id,
        &defs,
        &states,
        &pending,
        settings.discovery_seasonal_enabled,
    )
    .await?;

    if failed {
        return Err("Could not remove all seasonal playlists".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn sync_moment_navidrome_playlist_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    user_id: &str,
    slug: &str,
    playlist_name: &str,
    tracks: &[ContextualMixTrack],
    state: &mut Option<ContextualMixStateRow>,
) {
    if tracks.is_empty() {
        return;
    }
    let song_ids: Vec<String> = tracks.iter().map(|t| t.song_id.clone()).collect();
    let stored_id = state
        .as_ref()
        .and_then(|s| s.navidrome_playlist_id.clone());

    let updated_id = match stored_id {
        Some(id) => match navi.replace_playlist_tracks(&id, &song_ids).await {
            Ok(true) => Some(id),
            Ok(false) => navi
                .create_playlist(playlist_name, &song_ids)
                .await
                .ok()
                .map(|p| p.id),
            Err(e) => {
                warn!("Could not update Navidrome playlist '{id}' for mix '{slug}': {e}");
                None
            }
        },
        None => navi
            .create_playlist(playlist_name, &song_ids)
            .await
            .ok()
            .map(|p| p.id),
    };

    if let Some(pl_id) = updated_id {
        let comment = format!("soulbeet:contextual:{slug}");
        let meta = PlaylistMeta {
            name: Some(playlist_name),
            comment: Some(comment.as_str()),
            public: None,
        };
        if let Err(e) = navi.update_playlist_meta(&pl_id, &meta).await {
            warn!("Could not update metadata on Navidrome playlist '{pl_id}' for mix '{slug}': {e}");
        }
        if let Ok(updated_state) =
            ContextualMixStateRow::upsert_playlist_id_in(db, user_id, slug, Some(&pl_id), None)
                .await
        {
            *state = Some(updated_state);
        }
    }
}

/// Resolves a playable blended playlist for any contextual mix slug:
/// - For Moment/hybrid mixes (`owned_ratio > 0`): selects owned Navidrome songs matching the mix's
///   `theme_tags` (excluding disliked songs and staged `Discovery/` / pending discovery rows,
///   capped per artist for diversity) blended with staged fresh Discovery tracks.
/// - For adaptive daily mixes (`taste_island_*`): resolves the deterministic sequenced owned tracks
///   for that mix and supports optional static Navidrome playlist sync consistent with Moment mixes.
/// - For Seasonal mixes (`owned_ratio == 0`): returns staged Discovery tracks for `pack_slug`
///   and NEVER creates/updates static playlists (seasonal mixes use Navidrome smart playlists).
/// - Strictly read-only when `sync_navidrome` is `false`. Only creates/updates a static Navidrome
///   playlist when `sync_navidrome` is `true` on a `Moment` mix with at least one track.
pub(crate) async fn resolve_contextual_mix_playlist_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    slug: &str,
    sync_navidrome: bool,
    now: chrono::DateTime<Utc>,
) -> Result<ContextualMixPlaylist, Failure> {
    let canonical = canonical_slug(slug)?;
    if is_taste_island_slug(&canonical) {
        let navi_opt = match navidrome.navidrome_of(&ctx.id()).await {
            Ok(client) => Some(client),
            Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => None,
            Err(e) => return Err(e.failure(Stage::Playlist, e.to_string())),
        };
        let Some(ref navi) = navi_opt else {
            return Err(Failure::new(
                FailureCode::UnknownHandle,
                Stage::Playlist,
                RetryAdvice::NotRetryable,
                format!("Contextual mix '{slug}' not found"),
            ));
        };
        let catalog = fetch_user_catalog_cached(&ctx.user_id, navi)
            .await
            .map_err(|e| navidrome_failure(Stage::Playlist, &e))?;
        let recently_deleted = Arc::new(load_recently_deleted_song_ids(Some(db), &ctx.user_id).await);
        let deleted_fp = fingerprint_deleted(&recently_deleted);
        let mut sonic_snapshot = None;
        let islands = cached_taste_islands(
            &ctx.user_id,
            Some(&catalog),
            &recently_deleted,
            deleted_fp,
            &mut sonic_snapshot,
            now,
        )
        .await;
        let Some(island) = islands.iter().find(|i| i.slug == canonical) else {
            return Err(Failure::new(
                FailureCode::UnknownHandle,
                Stage::Playlist,
                RetryAdvice::NotRetryable,
                format!("Contextual mix '{slug}' not found"),
            ));
        };
        let mut state = ContextualMixStateRow::get_in(db, &ctx.user_id, &island.slug)
            .await
            .map_err(|e| database_failure(Stage::Playlist, e))?;
        let tracks = (*island.tracks).clone();
        if sync_navidrome && !tracks.is_empty() {
            let playlist_name =
                canonical_mix_title(&island.slug, Some(&island.i18n_key), None);
            sync_moment_navidrome_playlist_in(
                db,
                navi,
                &ctx.user_id,
                &island.slug,
                &playlist_name,
                &tracks,
                &mut state,
            )
            .await;
        }
        let summary = summarize_taste_island(island, state.as_ref());
        return Ok(ContextualMixPlaylist {
            summary,
            tracks,
            prefetch_candidates: Vec::new(),
        });
    }

    let def_opt = ContextualMixDefinitionRow::get_visible_by_slug_in(db, &ctx.user_id, &canonical)
        .await
        .map_err(|e| database_failure(Stage::Playlist, e))?;

    let def = match def_opt {
        Some(def) => def,
        None => {
            if let Some(profile) = rolling_profile_for_slug(&canonical) {
                let settings = UserSettings::get_in(db, &ctx.user_id)
                    .await
                    .map_err(|e| database_failure(Stage::Playlist, e))?;
                let mut pending = DiscoveryTrackRow::pending_for_user_in(db, &ctx.user_id)
                    .await
                    .map_err(|e| database_failure(Stage::Playlist, e))?;
                let needs_reconcile = pending.iter().any(needs_song_id_reconciliation);
                let has_rolling = pending.iter().any(|t| {
                    t.profile.eq_ignore_ascii_case(profile.name()) && t.pack_slug.is_none()
                });
                let catalog = if needs_reconcile || has_rolling {
                    linked_mix_catalog(navidrome, ctx).await?
                } else {
                    None
                };
                if let Some(ref cat) = catalog {
                    reconcile_discovery_song_ids_in(db, &cat.subsonic, music_path, &mut pending)
                        .await;
                }
                let recently_deleted =
                    Arc::new(load_recently_deleted_song_ids(Some(db), &ctx.user_id).await);
                let pending = Arc::new(pending);
                let pending_fp = fingerprint_pending(&pending);
                let deleted_fp = fingerprint_deleted(&recently_deleted);
                let candidate_scores = if !pending.is_empty() {
                    Arc::new(
                        discovery_candidate::scores_for_user_in(db, &ctx.user_id)
                            .await
                            .map_err(|e| database_failure(Stage::Playlist, e))?,
                    )
                } else {
                    Arc::new(HashMap::new())
                };
                let mut sonic_snapshot = None;
                let tracks = (*cached_rolling_mix_tracks(
                    &ctx.user_id,
                    profile,
                    catalog.as_ref(),
                    &pending,
                    pending_fp,
                    &recently_deleted,
                    deleted_fp,
                    &candidate_scores,
                    &mut sonic_snapshot,
                    now,
                )
                .await)
                .clone();
                let mut summary =
                    summarize_rolling_profile(profile, &settings, tracks.len() as u32);
                if settings.discovery_enabled
                    && parse_profiles(&settings.discovery_profiles).contains(&profile)
                {
                    let live_progress = live_discovery_progress_for(&ctx.user_id).await;
                    let queued_profiles =
                        crate::server_fns::discovery::pending_generation_profiles_for(&ctx.user_id);
                    apply_rolling_preparation(
                        &mut summary,
                        profile,
                        live_progress.as_ref(),
                        &queued_profiles,
                    );
                }
                return Ok(ContextualMixPlaylist {
                    summary,
                    tracks,
                    prefetch_candidates: Vec::new(),
                });
            }
            return Err(Failure::new(
                FailureCode::UnknownHandle,
                Stage::Playlist,
                RetryAdvice::NotRetryable,
                format!("Contextual mix '{slug}' not found"),
            ));
        }
    };

    if def.kind == ContextualMixKind::Seasonal {
        let settings = UserSettings::get_in(db, &ctx.user_id)
            .await
            .map_err(|e| database_failure(Stage::Playlist, e))?;
        if !settings.discovery_seasonal_enabled {
            return Err(crate::core::discovery::seasonal_disabled());
        }
    }

    let culture = get_culture_profile_in(db, &ctx.user_id).await?;
    let mut state = ContextualMixStateRow::get_in(db, &ctx.user_id, &def.slug)
        .await
        .map_err(|e| database_failure(Stage::Playlist, e))?;
    let mut pending = DiscoveryTrackRow::pending_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Playlist, e))?;

    let target = def.target_tracks as usize;
    let owned_target = ((target as f32) * def.owned_ratio).round() as usize;
    let needs_reconcile = pending.iter().any(needs_song_id_reconciliation);

    let navi_opt = match navidrome.navidrome_of(&ctx.id()).await {
        Ok(client) => Some(client),
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => None,
        Err(e) => return Err(e.failure(Stage::Playlist, e.to_string())),
    };

    let catalog: Option<Arc<UserCatalog>> = if owned_target > 0
        || def.kind == ContextualMixKind::Seasonal
        || needs_reconcile
        || !pending.is_empty()
    {
        if let Some(ref navi) = navi_opt {
            Some(
                fetch_user_catalog_cached(&ctx.user_id, navi)
                    .await
                    .map_err(|e| navidrome_failure(Stage::Playlist, &e))?,
            )
        } else {
            None
        }
    } else {
        None
    };

    if let Some(ref cat) = catalog {
        reconcile_discovery_song_ids_in(db, &cat.subsonic, music_path, &mut pending).await;
    }

    let kept = if def.kind == ContextualMixKind::Seasonal {
        kept_for_mixes_in(db, &ctx.user_id, catalog.as_deref(), music_path, now).await?
    } else {
        Arc::default()
    };
    let recently_deleted = Arc::new(load_recently_deleted_song_ids(Some(db), &ctx.user_id).await);
    let pending = Arc::new(pending);
    let pending_fp = fingerprint_pending(&pending);
    let deleted_fp = fingerprint_deleted(&recently_deleted);
    let mut sonic_snapshot = None;
    let tracks = (*cached_contextual_mix_tracks(
        &ctx.user_id,
        &def,
        catalog.as_ref(),
        &pending,
        pending_fp,
        &kept,
        &recently_deleted,
        deleted_fp,
        &mut sonic_snapshot,
        now,
    )
    .await)
    .clone();

    // Optionally materialize as a real static Navidrome playlist (ONLY for Moment mixes and ONLY
    // when the caller explicitly requested `sync_navidrome = true`; Seasonal mixes use smart
    // playlists reconciled by `reconcile_seasonal_playlists_in`).
    if sync_navidrome && def.kind == ContextualMixKind::Moment && !tracks.is_empty() {
        if let Some(ref navi) = navi_opt {
            let playlist_name = canonical_mix_title(
                &def.slug,
                Some(&def.i18n_key),
                def.custom_name.as_deref(),
            );
            sync_moment_navidrome_playlist_in(
                db,
                navi,
                &ctx.user_id,
                &def.slug,
                &playlist_name,
                &tracks,
                &mut state,
            )
            .await;
        }
    }

    let mut summary = summarize_definition(
        &def,
        &culture,
        state.as_ref(),
        now,
        tracks.len() as u32,
        None,
    );
    if def.kind == ContextualMixKind::Seasonal {
        let live_progress = live_discovery_progress_for(&ctx.user_id).await;
        apply_seasonal_preparation(&mut summary, &def, live_progress.as_ref());
    }

    Ok(ContextualMixPlaylist {
        summary,
        tracks,
        prefetch_candidates: Vec::new(),
    })
}

/// Lists all pending Discovery tracks for `user_id` (both rolling profiles and seasonal packs),
/// reconciled against Navidrome and hydrated with live ratings. When audio features are indexed,
/// pins tracks expiring within 24 hours first and reranks remaining tracks by audio taste affinity
/// blended with recommendation engine score (giving unindexed tracks median fairness). Rolling and
/// seasonal cohorts are reranked independently so a large seasonal pack never skews `median_sonic`
/// for rolling tracks.
pub(crate) async fn list_pending_discovery_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    user_id: &str,
) -> Result<Vec<DiscoveryTrack>, Failure> {
    list_pending_discovery_filtered_in(db, navidrome, music_path, user_id, true).await
}

async fn list_pending_discovery_filtered_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    user_id: &str,
    include_seasonal: bool,
) -> Result<Vec<DiscoveryTrack>, Failure> {
    let settings = UserSettings::get_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let mut pending = DiscoveryTrackRow::pending_for_user_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    if !include_seasonal {
        pending.retain(|t| !t.is_seasonal());
    }
    let catalog = reconcile_and_hydrate_discovery_tracks_in(
        db,
        navidrome,
        music_path,
        user_id,
        &mut pending,
    )
    .await;
    let lifetimes = settings.parse_lifetime_days();
    let seasonal = SeasonalExpiryLookup::load_for_tracks_in(db, user_id, &pending).await;
    pending.sort_by_key(|t| {
        let exp = expires_at_with_seasonal(t, &lifetimes, &seasonal);
        (exp.is_none(), exp)
    });

    let rolling_count = pending.iter().filter(|t| !t.is_seasonal()).count();
    let seasonal_count = pending.len().saturating_sub(rolling_count);
    let needs_rerank = rolling_count >= 2 || (include_seasonal && seasonal_count >= 2);

    if needs_rerank && crate::core::sonic::SONIC.has_embeddings() {
        if let Some(catalog) = catalog {
            let candidate_scores = discovery_candidate::scores_for_user_in(db, user_id)
                .await
                .map_err(|e| database_failure(Stage::Input, e))?;
            let recently_deleted = load_recently_deleted_song_ids(Some(db), user_id).await;
            let now = Utc::now();
            struct PendingRerankEntry {
                song_id: Option<String>,
                engine_score: Option<f64>,
                expires_at: Option<chrono::DateTime<Utc>>,
                is_seasonal: bool,
            }
            let candidate_meta: Vec<PendingRerankEntry> = pending
                .iter()
                .map(|dt| {
                    let song_id = dt
                        .song_id
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    let score_key = discovery_candidate::score_lookup_key(
                        &dt.artist,
                        &dt.title,
                        &dt.profile,
                    );
                    let engine_score = candidate_scores.get(&score_key).copied();
                    let expires_at = expires_at_with_seasonal(dt, &lifetimes, &seasonal);
                    PendingRerankEntry {
                        song_id,
                        engine_score,
                        expires_at,
                        is_seasonal: dt.is_seasonal(),
                    }
                })
                .collect();

            let order = tokio::task::spawn_blocking(move || {
                let snap = acquire_sonic_snapshot(catalog.as_ref(), &recently_deleted)?;
                let (_, owned_inputs) =
                    collect_owned_island_inputs(catalog.as_ref(), &recently_deleted);
                let centroid =
                    build_user_taste_centroid(&owned_inputs, catalog.shape.as_ref(), &snap);

                let mut rolling_slots = Vec::new();
                let mut seasonal_slots = Vec::new();
                for (idx, entry) in candidate_meta.iter().enumerate() {
                    if entry.is_seasonal {
                        seasonal_slots.push(idx);
                    } else {
                        rolling_slots.push(idx);
                    }
                }

                let mut combined_order: Vec<usize> = (0..candidate_meta.len()).collect();
                for slots in [&rolling_slots, &seasonal_slots] {
                    if slots.len() < 2 {
                        continue;
                    }
                    let rerank_inputs: Vec<RerankCandidate<'_>> = slots
                        .iter()
                        .map(|&idx| {
                            let entry = &candidate_meta[idx];
                            RerankCandidate {
                                song_id: entry.song_id.as_deref(),
                                engine_score: entry.engine_score,
                                expires_at: entry.expires_at,
                            }
                        })
                        .collect();
                    let cohort_order = rerank_candidates_by_sonic(
                        &rerank_inputs,
                        centroid.as_deref(),
                        &snap,
                        now,
                        Some(24),
                    );
                    for (slot_pos, local_idx) in cohort_order.into_iter().enumerate() {
                        combined_order[slots[slot_pos]] = slots[local_idx];
                    }
                }
                Some(combined_order)
            })
            .await;

            match order {
                Ok(Some(indices)) => {
                    pending = reorder_by_indices(pending, &indices);
                }
                Ok(None) => {}
                Err(e) => {
                    warn!("Blocking discovery triage rerank failed for user '{user_id}': {e}");
                }
            }
        }
    }

    Ok(pending)
}

/// Lists pending rolling Discovery tracks awaiting verdict in Triage mode, soonest-to-expire
/// first. Seasonal pack tracks are excluded before sonic reranking so active seasonal packs
/// never skew median taste-fit scores for unindexed rolling tracks.
pub(crate) async fn list_triage_queue_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    user_id: &str,
) -> Result<Vec<DiscoveryTrack>, Failure> {
    list_pending_discovery_filtered_in(db, navidrome, music_path, user_id, false).await
}

/// Starts an on-demand Seed Radio from a song ID, artist name, or artist MBID:
/// 1. Returns matching owned tracks from Navidrome immediately for zero-wait playback.
/// 2. Queries `MusicKnowledge::similar_artists` + `artist_top_tracks` to produce unowned
///    `prefetch_candidates` ready for fast background acquisition.
#[cfg(test)]
pub(crate) async fn start_seed_radio_in(
    navidrome: &dyn NavidromeOf,
    knowledge: &dyn MusicKnowledge,
    ctx: &UserCtx,
    req: &SeedRadioRequest,
) -> Result<SeedRadioResponse, Failure> {
    let empty_sonic = std::sync::RwLock::new(soulbeet::sonic::SonicIndex::default());
    let settings = UserSettings::defaults(&ctx.user_id);
    crate::core::endless::start_radio_in(
        crate::core::endless::playback_deadline(),
        navidrome,
        knowledge,
        None,
        None,
        &empty_sonic,
        ctx,
        &settings,
        req,
    )
    .await
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::auth::{Role, UserId};
    use crate::core::{folder_of, test_ctx};
    use crate::db::test_db;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::{subsonic_ok, NavidromeStub};
    use async_trait::async_trait;
    use shared::recommendation::{CalendarWindow, HourWindow};
    use std::sync::Arc;

    struct StubNavidrome(Arc<NavidromeClient>);

    #[async_trait]
    impl NavidromeOf for StubNavidrome {
        async fn navidrome_of(
            &self,
            _user: &UserId,
        ) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
            Ok(self.0.clone())
        }
    }

    struct NoNavidrome;

    #[async_trait]
    impl NavidromeOf for NoNavidrome {
        async fn navidrome_of(
            &self,
            _user: &UserId,
        ) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
            Err(NavidromeLookupError::NotLinked)
        }
    }

    #[tokio::test]
    async fn culture_profile_steering_and_client_i18n_summaries_persist_per_user() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        let default = get_culture_profile_in(&db, "alice").await.unwrap();
        assert_eq!(default.home_country, None);
        assert!((default.local_culture_ratio - 0.45).abs() < 0.001);

        let updated = update_culture_profile_in(
            &db,
            "alice",
            UpdateCultureProfileRequest {
                home_country: Some("jp".into()),
                preferred_languages: Some(vec!["JA".into(), "EN".into()]),
                local_culture_ratio: Some(0.50),
                weather_city: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.home_country.as_deref(), Some("JP"));
        assert_eq!(updated.preferred_languages, vec!["ja", "en"]);

        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 14, 0, 0).unwrap();

        // Steer winter_holiday to MoreLocal -> 0.50 + 0.25 = 0.75 (75%)
        let steered = steer_seasonal_pack_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "winter_holiday",
            CultureSteering::MoreLocal,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(steered.slug, "winter_holiday");
        assert_eq!(steered.i18n_key, "mix.seasonal.winter_holiday");
        assert_eq!(steered.custom_name, None);
        assert_eq!(steered.country_code.as_deref(), Some("JP"));
        assert_eq!(steered.local_pct, Some(75));
        assert_eq!(steered.steering, Some(CultureSteering::MoreLocal));
        assert_eq!(steered.expires_at.as_deref(), Some("2027-01-05"));
        assert!(steered.exclude_from_core_taste);

        // Empty seasonal mixes (0 staged + 0 owned tracks) are hidden from list_active_contextual_mixes_in,
        // while list_calendar_active_seasonal_defs_in still surfaces them for the generator.
        let empty_mixes =
            list_active_contextual_mixes_in(&db, &NoNavidrome, None, &ctx, dec, None, None, None)
                .await
                .unwrap();
        assert!(!empty_mixes.iter().any(|m| m.slug == "winter_holiday"));
        let (_, cal_defs) = list_calendar_active_seasonal_defs_in(&db, "alice", dec)
            .await
            .unwrap();
        assert!(cal_defs.iter().any(|(d, _)| d.slug == "winter_holiday"));

        // Once a seasonal track is staged and reconciled, winter_holiday surfaces with pure i18n keys
        let folder_id = crate::models::folder::Folder::get_all_by_user_in(&db, "alice")
            .await
            .unwrap()[0]
            .id
            .clone();
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-dec-1', 'nd-dec-1', 'Snow Song', 'Winter Act', 'Holiday', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/01.flac', ?, \
                     'Seasonal:winter_holiday', 'Pending', 1, 'local', 'winter_holiday')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let mixes =
            list_active_contextual_mixes_in(&db, &NoNavidrome, None, &ctx, dec, None, None, None)
                .await
                .unwrap();
        assert_eq!(mixes[0].kind, ContextualMixKind::Seasonal);
        assert_eq!(mixes[0].slug, "winter_holiday");
        assert_eq!(mixes[0].i18n_key, "mix.seasonal.winter_holiday");
        assert_eq!(mixes[0].custom_name, None);
        assert_eq!(mixes[0].local_pct, Some(75));
        assert_eq!(mixes[0].track_count, 1);
        assert!(mixes.iter().any(|m| m.slug == "drive" && m.offline_priority));
        assert!(mixes.iter().any(|m| m.slug == "focus"));

        // local_hour overrides UTC hour for Moment windows (morning = 5..=10, late_night = 22..=4)
        let morning_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(8),
            None,
            None,
        )
        .await
        .unwrap();
        assert!(morning_mixes.iter().any(|m| m.slug == "morning"));
        assert!(!morning_mixes.iter().any(|m| m.slug == "focus"));

        // Steering a Moment mix is rejected
        let steer_moment = steer_seasonal_pack_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "drive",
            CultureSteering::MoreLocal,
            dec,
        )
        .await
        .unwrap_err();
        assert_eq!(steer_moment.code, FailureCode::InvalidInput);
    }

    #[tokio::test]
    async fn custom_mix_crud_and_per_user_toggle_extend_catalog_without_recompiling() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let alice = test_ctx("alice");
        let admin = UserCtx {
            user_id: "alice".into(),
            username: "alice".into(),
            role: Role::Admin,
        };

        // Regular user creates a private custom seasonal event (e.g. Midsummer)
        let created = upsert_mix_definition_in(
            &db,
            &alice,
            UpsertContextualMixRequest {
                slug: "midsummer".into(),
                kind: ContextualMixKind::Seasonal,
                custom_name: Some("Midsommar".into()),
                custom_description: Some("Nordic folk and sunlit indie".into()),
                global: false,
                enabled: None,
                theme_tags: vec!["folk".into(), "indie".into(), "scandinavian".into()],
                international_queries: vec!["Midsummer Folk".into()],
                calendar_window: Some(CalendarWindow::new(6, 18, 6, 26, 5)),
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.0,
                default_local_ratio: Some(0.50),
                exclude_from_core_taste: true,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: true,
                selection_rules: None,
            },
        )
        .await
        .unwrap();
        assert!(!created.built_in);
        assert_eq!(created.owner_user_id.as_deref(), Some("alice"));
        assert_eq!(created.custom_name.as_deref(), Some("Midsommar"));

        // Invalid calendar_window and hour_window are rejected
        let bad_cal = upsert_mix_definition_in(
            &db,
            &alice,
            UpsertContextualMixRequest {
                slug: "bad_cal".into(),
                kind: ContextualMixKind::Seasonal,
                custom_name: None,
                custom_description: None,
                global: false,
                enabled: None,
                theme_tags: vec!["folk".into()],
                international_queries: vec![],
                calendar_window: Some(CalendarWindow::new(2, 31, 3, 1, 5)),
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.0,
                default_local_ratio: None,
                exclude_from_core_taste: true,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: true,
                selection_rules: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(bad_cal.code, FailureCode::InvalidInput);

        let bad_hour = upsert_mix_definition_in(
            &db,
            &alice,
            UpsertContextualMixRequest {
                slug: "bad_hour".into(),
                kind: ContextualMixKind::Moment,
                custom_name: None,
                custom_description: None,
                global: false,
                enabled: None,
                theme_tags: vec!["jazz".into()],
                international_queries: vec![],
                calendar_window: None,
                hour_window: Some(HourWindow::new(25, 4)),
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.5,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: false,
                selection_rules: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(bad_hour.code, FailureCode::InvalidInput);

        // Non-admin cannot create global mixes
        let denied = upsert_mix_definition_in(
            &db,
            &alice,
            UpsertContextualMixRequest {
                slug: "global_fest".into(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Fest".into()),
                custom_description: None,
                global: true,
                enabled: None,
                theme_tags: vec!["jazz".into()],
                international_queries: vec![],
                calendar_window: None,
                hour_window: Some(HourWindow::new(18, 21)),
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.75,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 25,
                sync_to_navidrome: false,
                selection_rules: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(denied.code, FailureCode::PermissionNotGranted);

        // Admin promoting a private mix to global updates owner_user_id to NULL and preserves enabled=false
        let disabled_midsummer = upsert_mix_definition_in(
            &db,
            &admin,
            UpsertContextualMixRequest {
                slug: "midsummer".into(),
                kind: ContextualMixKind::Seasonal,
                custom_name: Some("Midsommar".into()),
                custom_description: None,
                global: true,
                enabled: Some(false),
                theme_tags: vec!["folk".into()],
                international_queries: vec![],
                calendar_window: Some(CalendarWindow::new(6, 18, 6, 26, 5)),
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.0,
                default_local_ratio: Some(0.50),
                exclude_from_core_taste: true,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: true,
                selection_rules: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(disabled_midsummer.owner_user_id, None);
        assert!(!disabled_midsummer.enabled);

        // Editing without `enabled` preserves existing `enabled = false`
        let preserved = upsert_mix_definition_in(
            &db,
            &admin,
            UpsertContextualMixRequest {
                slug: "midsummer".into(),
                kind: ContextualMixKind::Seasonal,
                custom_name: Some("Midsommar Updated".into()),
                custom_description: None,
                global: true,
                enabled: None,
                theme_tags: vec!["folk".into()],
                international_queries: vec![],
                calendar_window: Some(CalendarWindow::new(6, 18, 6, 26, 5)),
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.0,
                default_local_ratio: Some(0.50),
                exclude_from_core_taste: true,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: true,
                selection_rules: None,
            },
        )
        .await
        .unwrap();
        assert!(!preserved.enabled);
        // Re-enable for user alice via per-user override so it surfaces in June
        set_mix_enabled_in(
            &db,
            &alice,
            SetMixEnabledRequest {
                slug: "midsummer".into(),
                enabled: true,
            },
        )
        .await
        .unwrap();

        // Built-ins cannot be deleted (even via legacy alias "noel"), only disabled per-user
        let cant_del = delete_mix_definition_in(&db, &admin, "noel")
            .await
            .unwrap_err();
        assert_eq!(cant_del.code, FailureCode::InvalidInput);

        // Legacy alias "holiday" works consistently in set_mix_enabled_in
        set_mix_enabled_in(
            &db,
            &alice,
            SetMixEnabledRequest {
                slug: "holiday".into(),
                enabled: false,
            },
        )
        .await
        .unwrap();
        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 14, 0, 0).unwrap();
        let mixes =
            list_active_contextual_mixes_in(&db, &NoNavidrome, None, &alice, dec, None, None, None)
                .await
                .unwrap();
        assert!(!mixes.iter().any(|m| m.slug == "winter_holiday"));

        // Custom seasonal mix is active on calendar in June (found by generator helper), hidden while empty,
        // and surfaces in list_active_contextual_mixes_in once a track exists.
        let june = Utc.with_ymd_and_hms(2026, 6, 21, 14, 0, 0).unwrap();
        let (_, june_cal) = list_calendar_active_seasonal_defs_in(&db, "alice", june)
            .await
            .unwrap();
        assert!(june_cal.iter().any(|(d, _)| d.slug == "midsummer"));
        let june_empty = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &alice,
            june,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        assert!(!june_empty.iter().any(|m| m.slug == "midsummer"));

        let folder_id = crate::models::folder::Folder::get_all_by_user_in(&db, "alice")
            .await
            .unwrap()[0]
            .id
            .clone();
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-mid-1', 'nd-mid-1', 'Sunlit Folk', 'Nordic Trio', 'Solstice', \
                     '/music/alice/Discovery/Seasonal/midsummer/01.flac', ?, \
                     'Seasonal:midsummer', 'Pending', 1, 'local', 'midsummer')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let june_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &alice,
            june,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        assert!(june_mixes.iter().any(|m| m.slug == "midsummer" && m.track_count == 1));

        delete_mix_definition_in(&db, &admin, "midsummer")
            .await
            .unwrap();
        let left = ContextualMixStateRow::get_in(&db, "alice", "midsummer").await.unwrap().unwrap();
        assert!(left.expires_at.is_some(), "her song stays until the end the mix had");
        assert_eq!((left.enabled_override, left.local_ratio), (None, None));
    }

    #[tokio::test]
    async fn moment_mix_resolves_blended_owned_and_fresh_playlist_and_syncs_to_navidrome() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        // Stage one fresh non-seasonal Discovery track with structured JSON reason
        let reason_json = serde_json::to_string(&CandidateReason::MomentMatch {
            mix_slug: "drive".into(),
            mood_tag: Some("electronic".into()),
            genre: Some("indie rock".into()),
        })
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, reason_json, culture_bucket, pack_slug) \
             VALUES ('dt-fresh-1', 'nd-fresh-1', 'Night Drive', 'Fresh Band', 'EP', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending', \
                     0, ?, 'taste_wildcard', NULL)",
        )
        .bind(&folder_id)
        .bind(&reason_json)
        .execute(&db)
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[
                &subsonic_ok(
                    r#""searchResult3":{"song":[
                        {"id":"nd-own-1","title":"Roadsong","artist":"Synth Act","album":"LP","genre":"Electronic","duration":210,"userRating":5,"playCount":12},
                        {"id":"nd-own-2","title":"Highway","artist":"Indie Act","album":"LP2","genre":"Indie Rock","duration":195,"userRating":4,"playCount":8},
                        {"id":"nd-disliked","title":"Bad Tune","artist":"Skip Band","album":"LP","genre":"Electronic","duration":180,"userRating":1,"playCount":1},
                        {"id":"nd-staged-path","title":"Staged Track","artist":"Staged Band","album":"EP","genre":"Electronic","duration":180,"path":"alice/Discovery/Balanced/Staged.flac"},
                        {"id":"nd-fresh-1","title":"Night Drive","artist":"Fresh Band","album":"EP","genre":"Electronic","duration":200},
                        {"id":"nd-xmas-1","title":"Snowfall","artist":"Winter Act","album":"Xmas","genre":"Holiday","duration":210,"path":"alice/Discovery/Seasonal/winter_holiday/01.flac"}
                    ]}"#,
                ),
                &subsonic_ok(
                    r#""searchResult3":{"song":[
                        {"id":"nd-own-1","title":"Roadsong","artist":"Synth Act","album":"LP","genre":"Electronic","duration":210,"userRating":5,"playCount":12},
                        {"id":"nd-own-2","title":"Highway","artist":"Indie Act","album":"LP2","genre":"Indie Rock","duration":195,"userRating":4,"playCount":8},
                        {"id":"nd-disliked","title":"Bad Tune","artist":"Skip Band","album":"LP","genre":"Electronic","duration":180,"userRating":1,"playCount":1},
                        {"id":"nd-staged-path","title":"Staged Track","artist":"Staged Band","album":"EP","genre":"Electronic","duration":180,"path":"alice/Discovery/Balanced/Staged.flac"},
                        {"id":"nd-fresh-1","title":"Night Drive","artist":"Fresh Band","album":"EP","genre":"Electronic","duration":200},
                        {"id":"nd-xmas-1","title":"Snowfall","artist":"Winter Act","album":"Xmas","genre":"Holiday","duration":210,"path":"alice/Discovery/Seasonal/winter_holiday/01.flac"}
                    ]}"#,
                ),
                &subsonic_ok(
                    r#""searchResult3":{"song":[
                        {"id":"nd-own-1","title":"Roadsong","artist":"Synth Act","album":"LP","genre":"Electronic","duration":210,"userRating":5,"playCount":12},
                        {"id":"nd-own-2","title":"Highway","artist":"Indie Act","album":"LP2","genre":"Indie Rock","duration":195,"userRating":4,"playCount":8},
                        {"id":"nd-disliked","title":"Bad Tune","artist":"Skip Band","album":"LP","genre":"Electronic","duration":180,"userRating":1,"playCount":1},
                        {"id":"nd-staged-path","title":"Staged Track","artist":"Staged Band","album":"EP","genre":"Electronic","duration":180,"path":"alice/Discovery/Balanced/Staged.flac"},
                        {"id":"nd-fresh-1","title":"Night Drive","artist":"Fresh Band","album":"EP","genre":"Electronic","duration":200},
                        {"id":"nd-xmas-1","title":"Snowfall","artist":"Winter Act","album":"Xmas","genre":"Holiday","duration":210,"path":"alice/Discovery/Seasonal/winter_holiday/01.flac"}
                    ]}"#,
                ),
            ],
        );
        stub.answer(
            "/rest/createPlaylist",
            &[&subsonic_ok(
                r#""playlist":{"id":"pl-drive-1","name":"Drive Mix","songCount":3,"duration":600,"owner":"alice","created":"2026-06-15T19:00:00Z","changed":"2026-06-15T19:00:00Z"}"#,
            )],
        );
        stub.answer("/rest/updatePlaylist", &[&subsonic_ok("")]);

        let now = Utc.with_ymd_and_hms(2026, 6, 15, 19, 0, 0).unwrap();
        // sync=false must stay strictly read-only (no createPlaylist call)
        let readonly = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "drive",
            false,
            now,
        )
        .await
        .unwrap();
        assert_eq!(readonly.summary.navidrome_playlist_id, None);
        assert!(
            !stub.asked().iter().any(|p| p.contains("createPlaylist")),
            "sync=false must not create a static playlist"
        );
        assert_eq!(readonly.tracks.len(), 3);
        assert!(!readonly.tracks.iter().any(|t| t.song_id == "nd-disliked"));
        assert!(!readonly.tracks.iter().any(|t| t.song_id == "nd-staged-path"));

        // sync=true on a Moment mix syncs static playlist
        let playlist = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "drive",
            true,
            now,
        )
        .await
        .unwrap();

        assert_eq!(playlist.summary.slug, "drive");
        assert_eq!(playlist.summary.i18n_key, "mix.moment.drive");
        assert_eq!(
            playlist.summary.navidrome_playlist_id.as_deref(),
            Some("pl-drive-1")
        );
        let meta_posts = stub.posted("/rest/updatePlaylist");
        assert!(
            meta_posts.iter().any(|body| {
                body.contains("playlistId=pl-drive-1")
                    && (body.contains("name=Drive+Mix") || body.contains("name=Drive%20Mix"))
                    && body.contains("comment=soulbeet%3Acontextual%3Adrive")
            }),
            "sync=true on Moment mix must sync canonical name and contextual comment via updatePlaylist; posted={meta_posts:?}"
        );
        assert_eq!(playlist.tracks.len(), 3);
        assert_eq!(playlist.tracks.iter().filter(|t| t.owned).count(), 2);
        assert_eq!(playlist.tracks.iter().filter(|t| !t.owned).count(), 1);
        assert!(playlist.tracks.iter().all(|t| t.reason.is_some()));

        // Seasonal mixes NEVER call static createPlaylist even when sync=true
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-xmas-1', 'nd-xmas-1', 'Snowfall', 'Winter Act', 'Xmas', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/01.flac', ?, 'Balanced', \
                     'Pending', 1, 'local', 'winter_holiday')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();
        let before_calls = stub.asked().len();
        let seasonal_pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "winter_holiday",
            true,
            now,
        )
        .await
        .unwrap();
        assert_eq!(seasonal_pl.tracks.len(), 1);
        assert!(
            !stub.asked()[before_calls..]
                .iter()
                .any(|p| p.contains("createPlaylist")),
            "seasonal mix must never call static Navidrome playlist sync"
        );
    }

    #[tokio::test]
    async fn seasonal_reconciliation_reports_failed_actions_and_retains_ids_for_retry() {
        let db = test_db::migrated().await;
        let folder = folder_of(&db, "alice").await;
        let stub = NavidromeStub::start();
        let place = NavidromePlace {
            library_id: 1,
            path: "alice/Discovery".into(),
        };
        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks
             (id, title, artist, album, path, folder_id, profile, status, pack_slug)
             VALUES ('pick', 'Song', 'Artist', 'Album', '/music/seasonal.flac', ?,
                     'Seasonal:winter_holiday', 'Pending', 'winter_holiday')",
        )
        .bind(folder)
        .execute(&db)
        .await
        .unwrap();
        stub.answer_with_status("/api/playlist", &[(503, "{}")]);
        assert!(reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
            .await
            .is_err());

        ContextualMixStateRow::upsert_playlist_id_in(
            &db, "alice", "winter_holiday", Some("winter"), None,
        )
        .await
        .unwrap();
        sqlx::query("DELETE FROM discovery_tracks WHERE id = 'pick'")
            .execute(&db)
            .await
            .unwrap();
        stub.answer_with_status("/api/playlist/winter", &[(503, "{}")]);
        assert!(cleanup_stale_seasonal_playlists_in(&db, &stub.client(), "alice", dec)
            .await
            .is_err());
        assert!(has_stored_seasonal_playlist_ids_in(&db, "alice").await.unwrap());
        stub.answer("/api/playlist/winter", &["{}"]);
        cleanup_stale_seasonal_playlists_in(&db, &stub.client(), "alice", dec)
            .await
            .unwrap();
        assert!(!has_stored_seasonal_playlist_ids_in(&db, "alice").await.unwrap());
    }

    #[tokio::test]
    async fn a_seasonal_playlist_navidrome_no_longer_has_is_made_again() {
        let db = test_db::migrated().await;
        let folder = folder_of(&db, "alice").await;
        sqlx::query(
            "INSERT INTO discovery_tracks
             (id, title, artist, album, path, folder_id, profile, status, pack_slug)
             VALUES ('pick', 'Song', 'Artist', 'Album', '/music/seasonal.flac', ?,
                     'Seasonal:winter_holiday', 'Pending', 'winter_holiday')",
        )
        .bind(folder)
        .execute(&db)
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "winter_holiday",
            Some("deleted"),
            None,
        )
        .await
        .unwrap();
        let stub = NavidromeStub::start();
        // What Navidrome before 0.64 answers for a playlist it no longer has.
        stub.answer_with_status(
            "/api/playlist/deleted",
            &[(500, r#"{"error":"data not found"}"#)],
        );
        stub.answer("/api/playlist", &[r#"{"id":"again"}"#]);
        let place = NavidromePlace {
            library_id: 1,
            path: "alice/Discovery".into(),
        };
        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
        reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
            .await
            .unwrap();
        let state = ContextualMixStateRow::get_in(&db, "alice", "winter_holiday")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(state.navidrome_playlist_id.as_deref(), Some("again"));
        assert_eq!(stub.posted("/api/playlist").len(), 1);
    }

    /// A Christmas pick of `folder` ("alice-folder" lives at `music`/alice), staged on 1 December
    /// 2026 plus its number of hours. Other tests delete an "s1" of alice for the whole process.
    async fn winter_pick(db: &SqlitePool, folder: &str, music: &Path, n: u32) {
        let user = folder.trim_end_matches("-folder");
        let staged = format!("{user}/Discovery/Seasonal/winter_holiday/{n}.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks
             (id, song_id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug)
             VALUES (?1 || '-' || ?2, 'winter-' || ?2, 'Tune ' || ?2, 'Act ' || ?2, 'Album', ?3, ?4,
                     'Seasonal:winter_holiday', 'Pending', '2026-12-01 0' || ?2 || ':00:00',
                     'winter_holiday')",
        )
        .bind(user)
        .bind(n)
        .bind(music.join(staged).to_str().unwrap())
        .bind(folder)
        .execute(db)
        .await
        .unwrap();
    }

    /// Navidrome with `songs`: id, path below `music`, and the number of the pick. No genre tells
    /// of Christmas.
    fn plain_navidrome(music: &Path, songs: &[(&str, &str, u32)]) -> NavidromeStub {
        let rows: Vec<_> = songs
            .iter()
            .map(|(id, path, n)| {
                serde_json::json!({
                    "id": id, "path": path, "title": format!("Tune {n}"), "artist": format!("Act {n}"),
                    "albumArtist": format!("Act {n}"), "album": "Album", "genre": "Polka",
                    "libraryId": 1, "libraryPath": music, "missing": false, "size": 1000,
                    "updatedAt": "2026-12-10T00:00:00Z", "duration": 200.0, "rating": 0,
                    "starred": false, "playCount": 0
                })
            })
            .collect();
        let stub = NavidromeStub::start();
        stub.answer("/api/song", &[&serde_json::Value::from(rows).to_string()]);
        stub.header("/api/song", "X-Total-Count", &songs.len().to_string());
        stub
    }

    async fn keep_pick(db: &SqlitePool, id: &str, status: &str, path: Option<&Path>) {
        sqlx::query("UPDATE discovery_tracks SET status = ?, promoted_path = ? WHERE id = ?")
            .bind(status)
            .bind(path.and_then(Path::to_str))
            .bind(id)
            .execute(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_song_kept_from_a_seasonal_mix_stays_in_it_until_the_season_ends() {
        let db = test_db::migrated().await;
        let music = Path::new("/music");
        for user in ["alice", "bob"] {
            let folder = folder_of(&db, user).await;
            for n in 1..=3 {
                winter_pick(&db, &folder, music, n).await;
            }
        }
        let staged = |n: u32| format!("alice/Discovery/Seasonal/winter_holiday/{n}.flac");
        let (one, two, three) = (staged(1), staged(2), staged(3));
        let before = [("winter-1", one.as_str(), 1), ("winter-2", two.as_str(), 2), ("winter-3", three.as_str(), 3)];
        // (song id, owned, seasonal, has a discovery id) of every song, in the mix's order.
        let mix = |stub: NavidromeStub, user: &'static str, now: &'static str| {
            let db = db.clone();
            async move {
                let tracks = resolve_contextual_mix_playlist_in(
                    &db,
                    &StubNavidrome(stub.client()),
                    None,
                    &test_ctx(user),
                    "winter_holiday",
                    false,
                    now.parse().unwrap(),
                )
                .await
                .unwrap()
                .tracks;
                let facts = tracks.into_iter().map(|t| {
                    (t.song_id, t.owned, t.seasonal, t.discovery_track_id.is_some())
                });
                facts.collect::<Vec<_>>()
            }
        };
        let pick = |id: &str| (id.to_string(), false, true, true);
        let kept = |id: &str| (id.to_string(), true, false, false);
        let dec = "2026-12-24T12:00:00Z";
        let all = vec![pick("winter-1"), pick("winter-2"), pick("winter-3")];
        assert_eq!(mix(plain_navidrome(music, &before), "alice", dec).await, all);

        // The import still runs, and may fail.
        keep_pick(&db, "alice-2", "Promoting", None).await;
        assert_eq!(mix(plain_navidrome(music, &before), "alice", dec).await, all);

        // The file moved, Navidrome has not scanned: it lists the old path under the old id.
        let moved = Path::new("/music/alice/Act 2/Tune 2.flac");
        keep_pick(&db, "alice-2", "Promoted", Some(moved)).await;
        let with_two = |id| vec![pick("winter-1"), kept(id), pick("winter-3")];
        assert_eq!(mix(plain_navidrome(music, &before), "alice", dec).await, with_two("winter-2"));

        // Scanned: Navidrome moved the record, or made another one for the new path.
        let after = |id| [before[0], (id, "alice/Act 2/Tune 2.flac", 2), before[2]];
        for id in ["winter-2", "winter-n2"] {
            let stub = plain_navidrome(music, &after(id));
            assert_eq!(mix(stub, "alice", dec).await, with_two(id));
        }

        // Deleted from the library. The copy of another listener does not stand in for it.
        let bobs = [before[0], ("winter-b2", "bob/Act 2/Tune 2.flac", 2), before[2]];
        let without = vec![pick("winter-1"), pick("winter-3")];
        assert_eq!(mix(plain_navidrome(music, &bobs), "alice", dec).await, without);

        // Another listener keeps the same song: only the copy of their own folder is in their mix.
        keep_pick(&db, "bob-2", "Promoted", Some(Path::new("/music/bob/Act 2/Tune 2.flac"))).await;
        let both = [("winter-n2", "alice/Act 2/Tune 2.flac", 2), bobs[1]];
        assert_eq!(mix(plain_navidrome(music, &both), "bob", dec).await, vec![kept("winter-b2")]);

        // Next year only the songs that match the season come back.
        sqlx::query("DELETE FROM discovery_tracks WHERE status = 'Pending'")
            .execute(&db)
            .await
            .unwrap();
        let next = mix(plain_navidrome(music, &after("winter-n2")), "alice", "2027-12-10T12:00:00Z").await;
        assert_eq!(next, vec![]);
    }

    /// alice with the folder `music`/alice on this disk, holding the Christmas `picks`.
    async fn alice_in_winter(music: &Path, picks: &[u32]) -> SqlitePool {
        let db = test_db::migrated().await;
        let folder = folder_of(&db, "alice").await;
        sqlx::query("UPDATE folders SET path = ? WHERE id = ?")
            .bind(music.join("alice").to_str().unwrap())
            .bind(&folder)
            .execute(&db)
            .await
            .unwrap();
        for &n in picks {
            winter_pick(&db, &folder, music, n).await;
        }
        db
    }

    fn audio_at(file: &Path) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"audio").unwrap();
    }

    fn winter_folder_rules() -> serde_json::Value {
        soulbeet::navidrome::filepath_rules(1, "alice/Discovery/Seasonal/winter_holiday/")
    }

    /// The Christmas folder of alice, and the song Navidrome lists at `path`.
    fn winter_rules_with(path: &str) -> serde_json::Value {
        serde_json::json!({
            "any": [
                { "all": winter_folder_rules()["all"] },
                { "all": [{ "is": { "library_id": 1 } }, { "is": { "filepath": path } }] },
            ],
            "sort": "dateAdded",
            "order": "desc",
        })
    }

    async fn reconcile_winter(
        db: &SqlitePool,
        stub: &NavidromeStub,
        now: &str,
    ) -> Result<Vec<String>, String> {
        let place = NavidromePlace { library_id: 1, path: "alice/Discovery".into() };
        let now = now.parse().unwrap();
        reconcile_seasonal_playlists_in(db, &stub.client(), "alice", &place, now).await
    }

    #[track_caller]
    fn last_sent(stub: &NavidromeStub, endpoint: &str) -> serde_json::Value {
        serde_json::from_str(stub.posted(endpoint).last().unwrap()).unwrap()
    }

    fn winter_playlist(rules: &serde_json::Value) -> String {
        let rules = rules.to_string();
        crate::test_navidrome::native_playlist("winter", "Christmas Mix", 1, false, Some(&rules))
    }

    async fn winter_state(db: &SqlitePool) -> ContextualMixStateRow {
        ContextualMixStateRow::get_in(db, "alice", "winter_holiday").await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn the_navidrome_playlist_of_a_season_keeps_a_song_added_to_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path();
        let db = alice_in_winter(music, &[1, 2]).await;
        let file = music.join("alice/Act 2/Tune 2.flac");
        audio_at(&file);
        keep_pick(&db, "alice-2", "Promoted", Some(&file)).await;

        let staged = |n: u32| format!("alice/Discovery/Seasonal/winter_holiday/{n}.flac");
        let (one, two) = (staged(1), staged(2));
        let dec = "2026-12-24T12:00:00Z";

        // Before the scan the folder still holds the song, and the new path is already asked for.
        let stub = plain_navidrome(music, &[("winter-1", &one, 1), ("winter-2", &two, 2)]);
        stub.answer("/api/playlist", &[r#"{"id":"winter"}"#]);
        reconcile_winter(&db, &stub, dec).await.unwrap();
        assert_eq!(
            last_sent(&stub, "/api/playlist")["rules"],
            winter_rules_with("alice/Act 2/Tune 2.flac")
        );

        // No pick is left: the playlist stays for the kept song. The listener moved its file, and
        // Navidrome followed.
        sqlx::query("DELETE FROM discovery_tracks WHERE id = 'alice-1'")
            .execute(&db)
            .await
            .unwrap();
        cleanup_stale_seasonal_playlists_in(&db, &stub.client(), "alice", dec.parse().unwrap())
            .await
            .unwrap();
        let moved = music.join("alice/Polka");
        std::fs::create_dir(&moved).unwrap();
        std::fs::rename(&file, moved.join("Tune 2.flac")).unwrap();
        let stub = plain_navidrome(music, &[("winter-2", "alice/Polka/Tune 2.flac", 2)]);
        let old = winter_rules_with("alice/Act 2/Tune 2.flac");
        stub.answer("/api/playlist/winter", &[&winter_playlist(&old)]);
        reconcile_winter(&db, &stub, dec).await.unwrap();
        assert_eq!(
            last_sent(&stub, "/api/playlist/winter"),
            serde_json::json!({ "rules": winter_rules_with("alice/Polka/Tune 2.flac") })
        );
        let stored = || async { winter_state(&db).await.navidrome_playlist_id };
        assert_eq!(stored().await.as_deref(), Some("winter"));

        // A library that cannot be read changes nothing.
        let down = NavidromeStub::start();
        down.answer_with_status("/api/song", &[(503, "busy")]);
        assert!(reconcile_winter(&db, &down, dec).await.is_err());
        assert_eq!(stored().await.as_deref(), Some("winter"));

        // The season is over: the playlist goes, the song stays in the library.
        let stub = plain_navidrome(music, &[("winter-2", "alice/Polka/Tune 2.flac", 2)]);
        stub.answer("/api/playlist/winter", &["{}"]);
        reconcile_winter(&db, &stub, "2027-01-10T12:00:00Z").await.unwrap();
        assert_eq!(stored().await, None);
        assert!(moved.join("Tune 2.flac").exists());
    }

    #[tokio::test]
    async fn a_song_added_to_the_library_in_the_grace_days_stays_in_the_navidrome_playlist() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path();
        let db = alice_in_winter(music, &[7, 8]).await;
        let staged = "alice/Discovery/Seasonal/winter_holiday/7.flac";
        let stub = plain_navidrome(music, &[("winter-7", staged, 7)]);
        stub.answer("/api/playlist", &[r#"{"id":"winter"}"#]);
        reconcile_winter(&db, &stub, "2026-12-24T12:00:00Z").await.unwrap();
        assert_eq!(last_sent(&stub, "/api/playlist")["rules"], winter_folder_rules());

        // The window ended on 27 December. The songs and the playlist stay until 5 January.
        let file = music.join("alice/Act 8/Tune 8.flac");
        audio_at(&file);
        keep_pick(&db, "alice-8", "Promoted", Some(&file)).await;
        let stub = plain_navidrome(music, &[("winter-7", staged, 7)]);
        stub.answer("/api/playlist/winter", &[&winter_playlist(&winter_folder_rules())]);
        reconcile_winter(&db, &stub, "2026-12-28T12:00:00Z").await.unwrap();
        let kept = winter_rules_with("alice/Act 8/Tune 8.flac");
        assert_eq!(
            last_sent(&stub, "/api/playlist/winter"),
            serde_json::json!({ "rules": &kept })
        );

        // Soulbeet moves the file, which Navidrome knows by another id than the staged one.
        let moved = music.join("alice/Polka/Tune 8.flac");
        audio_at(&moved);
        std::fs::remove_file(&file).unwrap();
        let season =
            DiscoveryTrackRow::move_kept_in(&db, "alice", "winter-n8", Some(&file), &moved).await;
        assert_eq!(season.unwrap().as_deref(), Some("winter_holiday"));
        let stub = plain_navidrome(music, &[("winter-7", staged, 7)]);
        stub.answer("/api/playlist/winter", &[&winter_playlist(&kept)]);
        let jan = "2027-01-03T12:00:00Z";
        reconcile_winter(&db, &stub, jan).await.unwrap();
        assert_eq!(
            last_sent(&stub, "/api/playlist/winter"),
            serde_json::json!({ "rules": winter_rules_with("alice/Polka/Tune 8.flac") })
        );
        let state = winter_state(&db).await;
        assert_eq!(state.navidrome_playlist_id.as_deref(), Some("winter"));
        assert_eq!(state.expires_at.as_deref(), Some("2027-01-05"), "not the next season's end");

        // Deleted in Navidrome: no new one is made after the window.
        let stub = plain_navidrome(music, &[("winter-7", staged, 7)]);
        let gone = r#"{"error":"playlist(id:winter) not found"}"#;
        stub.answer_with_status("/api/playlist/winter", &[(404, gone)]);
        reconcile_winter(&db, &stub, jan).await.unwrap();
        assert!(stub.posted("/api/playlist").is_empty());
    }

    #[tokio::test]
    async fn the_playlist_goes_with_the_last_kept_song() {
        let db = test_db::migrated().await;
        let folder = folder_of(&db, "alice").await;
        winter_pick(&db, &folder, Path::new("/music"), 1).await;
        keep_pick(&db, "alice-1", "Promoted", Some(Path::new("/music/alice/gone.flac"))).await;
        ContextualMixStateRow::upsert_playlist_id_in(
            &db, "alice", "winter_holiday", Some("winter"), None,
        )
        .await
        .unwrap();
        let stub = plain_navidrome(Path::new("/music"), &[]);
        stub.answer("/api/playlist/winter", &["{}"]);
        let place = NavidromePlace { library_id: 1, path: "alice/Discovery".into() };
        let dec = "2026-12-24T12:00:00Z".parse().unwrap();
        reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec).await.unwrap();
        assert!(!has_stored_seasonal_playlist_ids_in(&db, "alice").await.unwrap());
    }

    #[tokio::test]
    async fn seasonal_reconciliation_skips_empty_packs_creates_when_populated_and_cleans_up() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;

        let stub = NavidromeStub::start();
        stub.answer(
            "/api/playlist",
            &[r#"{"id":"sp-winter-1","name":"Christmas Mix","comment":"soulbeet:contextual:winter_holiday","public":false}"#],
        );

        let place = NavidromePlace {
            library_id: 1,
            path: "alice/Discovery".to_string(),
        };

        // In December with 0 pending tracks, NO empty Navidrome smart playlist may be created!
        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
        let skipped =
            reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
                .await
                .unwrap();
        assert!(skipped.is_empty());
        assert!(
            stub.asked().is_empty(),
            "empty seasonal pack must not create a Navidrome smart playlist"
        );

        // Once a pending seasonal track exists, smart playlist IS created and persisted
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-sp-1', 'nd-sp-1', 'Winter Lights', 'Nordic Act', 'Xmas', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/01.flac', ?, \
                     'Seasonal:winter_holiday', 'Pending', 1, 'local', 'winter_holiday')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let created =
            reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
                .await
                .unwrap();
        assert!(created.contains(&"winter_holiday".to_string()));

        let state = ContextualMixStateRow::get_in(&db, "alice", "winter_holiday")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(state.navidrome_playlist_id.as_deref(), Some("sp-winter-1"));
        assert_eq!(state.expires_at.as_deref(), Some("2027-01-05"));

        // A pre-existing seasonal playlist gets the same literal bounds on its original
        // winter_holiday folder as a new one, without moving tracks or recreating the playlist.
        let body: serde_json::Value =
            serde_json::from_str(&stub.posted("/api/playlist")[0]).unwrap();
        let rules = &body["rules"];
        assert_eq!(
            rules["all"][1]["gt"]["filepath"],
            "alice/Discovery/Seasonal/winter_holiday/"
        );
        assert_eq!(
            rules["all"][2]["lt"]["filepath"],
            "alice/Discovery/Seasonal/winter_holiday0"
        );
        let legacy = crate::test_navidrome::native_playlist(
            "sp-winter-1",
            body["name"].as_str().unwrap(),
            1,
            false,
            Some(r#"{"all":[{"is":{"library_id":1}},{"startsWith":{"filepath":"alice/Discovery/Seasonal/winter_holiday/"}}],"sort":"-dateAdded","order":"desc"}"#),
        );
        let endpoint = "/api/playlist/sp-winter-1";
        stub.answer(endpoint, &[&legacy]);
        reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
            .await
            .unwrap();
        assert_eq!(stub.posted("/api/playlist").len(), 1);
        let update: serde_json::Value = serde_json::from_str(&stub.posted(endpoint)[1]).unwrap();
        assert_eq!(update, serde_json::json!({ "rules": rules }));

        // Remove the pending track -> after expiry (Jan 10, 2027) with no pending tracks,
        // even a 404 (already deleted) clears the stored ID
        sqlx::query("DELETE FROM discovery_tracks WHERE id = 'dt-sp-1'")
            .execute(&db)
            .await
            .unwrap();
        stub.answer_when("/api/playlist/sp-winter-1", "", 404, r#"{"error":"not found"}"#);
        let jan = Utc.with_ymd_and_hms(2027, 1, 10, 12, 0, 0).unwrap();
        reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, jan)
            .await
            .unwrap();

        let after = ContextualMixStateRow::get_in(&db, "alice", "winter_holiday")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.navidrome_playlist_id, None);

        // Disabling a seasonal mix before expires_at with 0 pending tracks also cleans up its
        // empty Navidrome smart playlist.
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "winter_holiday",
            Some("sp-winter-2"),
            Some("2027-01-05"),
        )
        .await
        .unwrap();
        ContextualMixStateRow::upsert_enabled_override_in(&db, "alice", "winter_holiday", false)
            .await
            .unwrap();
        stub.answer_when("/api/playlist/sp-winter-2", "", 200, r#"{}"#);
        reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
            .await
            .unwrap();
        let after_disable = ContextualMixStateRow::get_in(&db, "alice", "winter_holiday")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after_disable.navidrome_playlist_id, None);
    }

    #[tokio::test]
    async fn start_seed_radio_passes_correct_arg_order_and_excludes_all_owned_tracks_from_prefetch()
    {
        use shared::recommendation::{ArtistRef, Neighbour, RecordingFacts, TrackRef, WeightedTag};
        use soulbeet::knowledge::KnowledgeError;
        use soulbeet::traits::TagOp;
        use std::sync::Mutex;

        struct StubKnowledge {
            calls: Mutex<Vec<(String, String, usize)>>,
        }

        #[async_trait]
        impl MusicKnowledge for StubKnowledge {
            fn name(&self) -> &'static str {
                "stub"
            }

            async fn resolve_artist(&self, name: &str) -> Result<Option<String>, KnowledgeError> {
                Ok((name == "Seed Artist").then(|| "mb-seed".into()))
            }

            async fn similar_artists(
                &self,
                seed_name: &str,
                seed_mbid: &str,
                limit: usize,
            ) -> Result<Vec<Neighbour>, KnowledgeError> {
                self.calls
                    .lock()
                    .unwrap()
                    .push((seed_name.into(), seed_mbid.into(), limit));
                assert_eq!(seed_name, "Seed Artist", "seed_name must be arg 1");
                assert_eq!(seed_mbid, "mb-seed", "seed_mbid must be arg 2");
                Ok(vec![Neighbour {
                    artist: ArtistRef {
                        name: "Neighbour Band".into(),
                        mbid: Some("mb-neighbour".into()),
                    },
                    score: 0.9,
                }])
            }

            async fn artist_top_tracks(
                &self,
                artist_mbid: &str,
                _limit: usize,
            ) -> Result<Vec<TrackRef>, KnowledgeError> {
                assert_eq!(artist_mbid, "mb-neighbour");
                Ok(vec![
                    // Already owned in library (even though NOT selected into owned_tracks!)
                    TrackRef {
                        is_live: false,
                        artist: ArtistRef {
                            name: "Neighbour Band".into(),
                            mbid: Some("mb-neighbour".into()),
                        },
                        title: "Second Owned Track".into(),
                        album: None,
                        mbid: Some("rec-owned-2".into()),
                    },
                    // Truly unowned -> must be chosen for prefetch_candidates
                    TrackRef {
                        is_live: false,
                        artist: ArtistRef {
                            name: "Neighbour Band".into(),
                            mbid: Some("mb-neighbour".into()),
                        },
                        title: "Brand New Track".into(),
                        album: None,
                        mbid: Some("rec-new".into()),
                    },
                ])
            }

            async fn artist_tags(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, Vec<WeightedTag>>, KnowledgeError> {
                Ok(HashMap::new())
            }

            async fn artist_areas(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, Option<String>>, KnowledgeError> {
                Ok(HashMap::new())
            }

            async fn artist_popularity(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, u64>, KnowledgeError> {
                Ok(HashMap::new())
            }

            async fn popularity_reference(&self) -> Result<u64, KnowledgeError> {
                Ok(1)
            }

            async fn related_tags(&self, _: &str) -> Result<Vec<String>, KnowledgeError> {
                Ok(vec![])
            }

            async fn tag_tracks(
                &self,
                _: &str,
                _: usize,
            ) -> Result<Vec<TrackRef>, KnowledgeError> {
                Ok(vec![])
            }

            async fn multi_tag_tracks(
                &self,
                _: &[&str],
                _: TagOp,
                _: Option<(u8, u8)>,
                _: usize,
            ) -> Result<Vec<TrackRef>, KnowledgeError> {
                Ok(vec![])
            }

            async fn recordings(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, RecordingFacts>, KnowledgeError> {
                Ok(HashMap::new())
            }
        }

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/getSong",
            &[&subsonic_ok(
                r#""song":{"id":"s-seed","title":"Anchor","artist":"Seed Artist","album":"LP","duration":200}"#,
            )],
        );
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"s-seed","title":"Anchor","artist":"Seed Artist","album":"LP","duration":200},
                    {"id":"s-seed-2","title":"Anchor B","artist":"Seed Artist","album":"LP","duration":180},
                    {"id":"s-n1","title":"First Owned Track","artist":"Neighbour Band","album":"N1","duration":210},
                    {"id":"s-n2","title":"Second Owned Track","artist":"Neighbour Band","album":"N2","duration":220}
                ]}"#,
            )],
        );

        let kb = StubKnowledge {
            calls: Mutex::new(Vec::new()),
        };
        let ctx = test_ctx("alice");
        let resp = start_seed_radio_in(
            &StubNavidrome(stub.client()),
            &kb,
            &ctx,
            &SeedRadioRequest {
                seed_song_id: Some("s-seed".into()),
                seed_artist: None,
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();

        assert_eq!(
            kb.calls.lock().unwrap().as_slice(),
            &[("Seed Artist".to_string(), "mb-seed".to_string(), 12)]
        );
        assert_eq!(resp.owned_tracks[0].song_id, "s-seed");
        let owned_ids: HashSet<&str> = resp
            .owned_tracks
            .iter()
            .map(|t| t.song_id.as_str())
            .collect();
        assert!(owned_ids.contains("s-seed-2"));
        assert!(owned_ids.contains("s-n1"));
        assert!(resp.owned_tracks[0].reason_label.is_some());
        assert_eq!(resp.prefetch_candidates.len(), 1);
        assert_eq!(resp.prefetch_candidates[0].track, "Brand New Track");
    }

    #[tokio::test]
    async fn triage_queue_excludes_seasonals_while_pending_discovery_preserves_them() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let seasonal_reason = serde_json::to_string(&CandidateReason::RegionalContextual {
            mix_slug: "winter_holiday".into(),
            country_code: Some("JP".into()),
        })
        .unwrap();
        let rolling_reason = serde_json::to_string(&CandidateReason::SimilarArtist {
            seed_artist: "Broadcast".into(),
            artist: "Indie Act".into(),
        })
        .unwrap();
        // 1. Seasonal track via pack_slug
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, reason_json, culture_bucket, pack_slug) \
             VALUES ('dt-holiday', 's-holiday', 'Winter Song', 'Regional Artist', 'Holiday', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/01.flac', ?, 'Balanced', \
                     'Pending', 1, ?, 'local', 'winter_holiday')",
        )
        .bind(&folder_id)
        .bind(&seasonal_reason)
        .execute(&db)
        .await
        .unwrap();
        // 2. Seasonal track via profile prefix ("Seasonal:...") with NULL pack_slug
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, pack_slug) \
             VALUES ('dt-seas-prefix', 's-seas-prefix', 'Legacy Carol', 'Legacy Act', 'Holiday', \
                     '/music/alice/Discovery/Seasonal/legacy/01.flac', ?, 'Seasonal:winter_holiday', \
                     'Pending', 1, NULL)",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();
        // 3. Rolling track (must appear in BOTH pending discovery and triage queue)
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, reason_json, culture_bucket, pack_slug) \
             VALUES ('dt-rolling', 's-rolling', 'Rolling Gem', 'Indie Act', 'LP', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', \
                     'Pending', 0, ?, 'taste_wildcard', NULL)",
        )
        .bind(&folder_id)
        .bind(&rolling_reason)
        .execute(&db)
        .await
        .unwrap();

        // Full pending endpoint preserves both rolling and seasonal tracks with metadata intact.
        let pending = list_pending_discovery_in(&db, &NoNavidrome, None, "alice")
            .await
            .unwrap();
        assert_eq!(pending.len(), 3);
        let seasonal = pending.iter().find(|t| t.id == "dt-holiday").unwrap();
        assert!(seasonal.is_seasonal());
        assert!(seasonal.exclude_from_core_taste);
        assert_eq!(
            seasonal.reason.as_deref(),
            Some(&CandidateReason::RegionalContextual {
                mix_slug: "winter_holiday".into(),
                country_code: Some("JP".into()),
            })
        );
        assert_eq!(seasonal.culture_bucket.as_deref(), Some("local"));
        assert_eq!(seasonal.pack_slug.as_deref(), Some("winter_holiday"));

        // Triage queue returns rolling-only tracks, excluding both pack_slug and Seasonal: prefix.
        let triage = list_triage_queue_in(&db, &NoNavidrome, None, "alice")
            .await
            .unwrap();
        assert_eq!(triage.len(), 1);
        assert_eq!(triage[0].id, "dt-rolling");
        assert!(!triage[0].is_seasonal());
        assert_eq!(
            triage[0].reason.as_deref(),
            Some(&CandidateReason::SimilarArtist {
                seed_artist: "Broadcast".into(),
                artist: "Indie Act".into(),
            })
        );
    }

    #[tokio::test]
    async fn discovery_song_id_reconciliation_matches_paths_persists_and_short_circuits_fast_path()
    {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;

        // 1. Exact NAVIDROME_MUSIC_PATH mapped match
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-path', NULL, 'Midnight Sun', 'Path Artist', 'EP', \
                     '/local/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        // 2. Discovery-scoped (artist, title) match that MUST NOT bind to the owned library copy
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-scoped', '', 'Echoes', 'Twin Act', 'Single', \
                     '/local/music/alice/Discovery/Balanced/unmatched-name.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"nd-owned-echoes","title":"Echoes","artist":"Twin Act","album":"LP","path":"alice/Twin Act/LP/Echoes.flac"},
                    {"id":"nd-staged-echoes","title":"Echoes","artist":"Twin Act","album":"Single","path":"alice/Discovery/Balanced/different-file.flac"},
                    {"id":"nd-path-match","title":"Different Tag","artist":"Path Artist","album":"EP","path":"alice/Discovery/Balanced/01.flac"}
                ]}"#,
            )],
        );

        let queue = list_triage_queue_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/local/music")),
            "alice",
        )
        .await
        .unwrap();
        assert_eq!(queue.len(), 2);
        let by_id: HashMap<&str, Option<&str>> = queue
            .iter()
            .map(|t| (t.id.as_str(), t.song_id.as_deref()))
            .collect();
        assert_eq!(by_id.get("dt-path"), Some(&Some("nd-path-match")));
        assert_eq!(by_id.get("dt-scoped"), Some(&Some("nd-staged-echoes")));
        assert_eq!(
            stub.asked()
                .iter()
                .filter(|p| p.as_str() == "/rest/search3")
                .count(),
            1
        );

        // Persisted in SQLite: `maybe_reconcile_discovery_song_ids_in` hits SQLite ONLY with zero
        // Navidrome requests on already-reconciled rows!
        let persisted = DiscoveryTrackRow::get_by_id_in(&db, "dt-path")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(persisted.song_id.as_deref(), Some("nd-path-match"));

        let mut already_reconciled = DiscoveryTrackRow::pending_for_user_in(&db, "alice")
            .await
            .unwrap();
        let asked_before = stub.asked().len();
        let second_reconciled = maybe_reconcile_discovery_song_ids_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/local/music")),
            "alice",
            &mut already_reconciled,
        )
        .await;
        assert_eq!(second_reconciled, 0);
        assert_eq!(
            stub.asked().len(),
            asked_before,
            "once reconciled, maybe_reconcile_discovery_song_ids_in must not call Navidrome again"
        );
    }

    #[tokio::test]
    async fn reconciliation_falls_back_to_unique_artist_title_only_when_report_real_path_is_disabled()
    {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-uniq', NULL, 'Unique Song', 'Solo Artist', 'LP', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending'), \
                    ('dt-dup', NULL, 'Ambiguous', 'Dup Artist', 'LP', \
                     '/music/alice/Discovery/Balanced/02.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(&folder_id)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        // No song has a Discovery/ path (simulates ReportRealPath=false in Navidrome)
        let library = vec![
            SubsonicSong {
                id: "nd-uniq".into(),
                title: "Unique Song".into(),
                artist: Some("Solo Artist".into()),
                album: Some("LP".into()),
                album_id: None,
                genre: None,
                genres: vec![],
                duration: Some(200),
                user_rating: None,
                play_count: None,
                created: None,
                played: None,
                starred: None,
                music_brainz_id: None,
                suffix: None,
                content_type: None,
                bit_rate: None,
                size: None,
                year: None,
                track: None,
                path: Some("Solo Artist/LP/Unique Song.flac".into()),
                native_library: None,
                replay_gain: None,
            },
            SubsonicSong {
                id: "nd-dup-1".into(),
                title: "Ambiguous".into(),
                artist: Some("Dup Artist".into()),
                album: Some("LP".into()),
                album_id: None,
                genre: None,
                genres: vec![],
                duration: Some(180),
                user_rating: None,
                play_count: None,
                created: None,
                played: None,
                starred: None,
                music_brainz_id: None,
                suffix: None,
                content_type: None,
                bit_rate: None,
                size: None,
                year: None,
                track: None,
                path: Some("Dup Artist/LP/Ambiguous.flac".into()),
                native_library: None,
                replay_gain: None,
            },
            SubsonicSong {
                id: "nd-dup-2".into(),
                title: "Ambiguous".into(),
                artist: Some("Dup Artist".into()),
                album: Some("Single".into()),
                album_id: None,
                genre: None,
                genres: vec![],
                duration: Some(180),
                user_rating: None,
                play_count: None,
                created: None,
                played: None,
                starred: None,
                music_brainz_id: None,
                suffix: None,
                content_type: None,
                bit_rate: None,
                size: None,
                year: None,
                track: None,
                path: Some("Dup Artist/Single/Ambiguous.flac".into()),
                native_library: None,
                replay_gain: None,
            },
        ];

        let mut tracks = DiscoveryTrackRow::pending_for_user_in(&db, "alice")
            .await
            .unwrap();
        let count = reconcile_discovery_song_ids_in(&db, &library, None, &mut tracks).await;
        assert_eq!(count, 1);
        let uniq = tracks.iter().find(|t| t.id == "dt-uniq").unwrap();
        let dup = tracks.iter().find(|t| t.id == "dt-dup").unwrap();
        assert_eq!(uniq.song_id.as_deref(), Some("nd-uniq"));
        assert_eq!(dup.song_id, None, "ambiguous fallback must not bind");
    }

    #[tokio::test]
    async fn moment_mix_summary_track_count_matches_resolved_playlist_and_reconciles_fresh_tracks()
    {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        // Fresh pending discovery track with song_id = NULL (pre-reconciliation!)
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-fresh-unrec', NULL, 'Sunset Cruise', 'New Wave Act', 'Single', \
                     '/music/alice/Discovery/Balanced/Sunset Cruise.flac', ?, 'Balanced', 'Pending', \
                     0, 'taste_wildcard', NULL)",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let library_resp = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"nd-own-1","title":"Song 1","artist":"Repeated Artist","album":"LP","genre":"Electronic","duration":210,"userRating":5,"playCount":12},
                {"id":"nd-own-2","title":"Song 2","artist":"Repeated Artist","album":"LP","genre":"Electronic","duration":200,"userRating":5,"playCount":11},
                {"id":"nd-own-3","title":"Song 3","artist":"Repeated Artist","album":"LP","genre":"Electronic","duration":190,"userRating":5,"playCount":10},
                {"id":"nd-own-4","title":"Song 4","artist":"Other Artist","album":"LP","genre":"Indie Rock","duration":195,"userRating":4,"playCount":8},
                {"id":"nd-disliked","title":"Skip Me","artist":"Bad Act","album":"LP","genre":"Electronic","duration":180,"userRating":1,"playCount":1},
                {"id":"nd-fresh-reconciled","title":"Sunset Cruise","artist":"New Wave Act","album":"Single","genre":"Electronic","duration":205,"path":"alice/Discovery/Balanced/Sunset Cruise.flac"}
            ]}"#,
        );

        let stub = NavidromeStub::start();
        stub.answer("/rest/search3", &[&library_resp, &library_resp]);

        let now = Utc.with_ymd_and_hms(2026, 6, 15, 19, 0, 0).unwrap();
        let mixes = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            now,
            Some(19),
            None,
            None,
        )
        .await
        .unwrap();

        // Only ONE Navidrome library fetch for the whole list call
        assert_eq!(
            stub.asked()
                .iter()
                .filter(|p| p.as_str() == "/rest/search3")
                .count(),
            1
        );

        let drive_summary = mixes.iter().find(|m| m.slug == "drive").unwrap();
        // Owned: max 2 from "Repeated Artist" (MAX_TRACKS_PER_ARTIST=2) + 1 from "Other Artist" = 3 owned
        // Fresh: 1 freshly reconciled pending track = 1 fresh -> total 4 playable tracks!
        assert_eq!(drive_summary.track_count, 4);

        let resolved = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "drive",
            false,
            now,
        )
        .await
        .unwrap();

        assert_eq!(
            drive_summary.track_count,
            resolved.tracks.len() as u32,
            "summary track_count must match resolved playlist length"
        );
        assert_eq!(resolved.tracks.iter().filter(|t| t.owned).count(), 3);
        assert_eq!(resolved.tracks.iter().filter(|t| !t.owned).count(), 1);
        assert!(resolved
            .tracks
            .iter()
            .any(|t| !t.owned && t.song_id == "nd-fresh-reconciled" && t.duration_s == Some(205)));
        assert!(resolved.tracks.iter().all(|t| !t.seasonal));
    }

    #[tokio::test]
    async fn reconciliation_rejects_bare_filename_real_owned_paths_and_duplicate_song_ids() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;

        let make_song = |id: &str, title: &str, artist: &str, path: &str| SubsonicSong {
            id: id.into(),
            title: title.into(),
            artist: Some(artist.into()),
            album: Some("LP".into()),
            album_id: None,
            genre: None,
            genres: vec![],
            duration: Some(200),
            user_rating: None,
            play_count: None,
            created: None,
            played: None,
            starred: None,
            music_brainz_id: None,
            suffix: None,
            content_type: None,
            bit_rate: None,
            size: None,
            year: None,
            track: None,
            path: Some(path.into()),
            native_library: None,
            replay_gain: None,
        };

        // (a) Bare filename `01.flac` in a different Discovery folder must NEVER bind to wrong song
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-bare', NULL, 'Actual Track', 'Actual Artist', 'EP', \
                     '/music/alice/Discovery/Adventurous/01.flac', ?, 'Adventurous', 'Pending')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let library_other_disc = vec![make_song(
            "nd-wrong-01",
            "Totally Different Song",
            "Other Artist",
            "alice/Discovery/Balanced/01.flac",
        )];
        let mut tracks = DiscoveryTrackRow::pending_for_user_in(&db, "alice")
            .await
            .unwrap();
        let count = reconcile_discovery_song_ids_in(
            &db,
            &library_other_disc,
            Some(Path::new("/music")),
            &mut tracks,
        )
        .await;
        assert_eq!(count, 0, "bare filename 01.flac mismatch must not bind");
        assert_eq!(tracks[0].song_id, None);

        // (b) Owned library song with real non-Discovery path must NOT bind when Discovery/ hasn't scanned yet
        let library_real_abs = vec![make_song(
            "nd-owned-abs",
            "Actual Track",
            "Actual Artist",
            "/music/alice/Actual Artist/EP/Actual Track.flac",
        )];
        let count_abs = reconcile_discovery_song_ids_in(
            &db,
            &library_real_abs,
            Some(Path::new("/music")),
            &mut tracks,
        )
        .await;
        assert_eq!(
            count_abs, 0,
            "absolute non-Discovery real path must block owned-song fallback"
        );
        assert_eq!(tracks[0].song_id, None);

        let library_real_rel = vec![make_song(
            "nd-owned-rel",
            "Actual Track",
            "Actual Artist",
            "music/Actual Artist/EP/01.flac",
        )];
        let count_rel =
            reconcile_discovery_song_ids_in(&db, &library_real_rel, None, &mut tracks).await;
        assert_eq!(
            count_rel, 0,
            "relative non-Discovery real path must block owned-song fallback"
        );
        assert_eq!(tracks[0].song_id, None);

        // (c) Duplicate song_id must NEVER be assigned to two pending rows
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-dup-a', NULL, 'Same File', 'Artist A', 'EP', \
                     '/music/alice/Discovery/Balanced/dup.flac', ?, 'Balanced', 'Pending'), \
                    ('dt-dup-b', NULL, 'Same File', 'Artist A', 'EP', \
                     '/music/alice/Discovery/Balanced/dup.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(&folder_id)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let library_single_disc = vec![make_song(
            "nd-dup-target",
            "Same File",
            "Artist A",
            "alice/Discovery/Balanced/dup.flac",
        )];
        let mut all_tracks = DiscoveryTrackRow::pending_for_user_in(&db, "alice")
            .await
            .unwrap();
        let matched = reconcile_discovery_song_ids_in(
            &db,
            &library_single_disc,
            Some(Path::new("/music")),
            &mut all_tracks,
        )
        .await;
        assert_eq!(matched, 1, "only one pending row may claim a given song_id");
        let assigned_count = all_tracks
            .iter()
            .filter(|t| t.song_id.as_deref() == Some("nd-dup-target"))
            .count();
        assert_eq!(assigned_count, 1, "song_id must never be reused across rows");
    }

    #[tokio::test]
    async fn seasonal_track_count_matches_resolved_playlist_and_rolling_slug_resolves() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        UserSettings::upsert_in(
            &db,
            "alice",
            crate::models::user_settings::UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // Seasonal: 1 playable (song_id set) + 1 unreconciled (song_id NULL)
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-seas-ok', 'nd-seas-1', 'Winter Lights', 'Nordic Act', 'Xmas', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/01.flac', ?, 'Balanced', \
                     'Pending', 1, 'local', 'winter_holiday'), \
                    ('dt-seas-null', NULL, 'Unscanned Carol', 'Missing Act', 'Xmas', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/02.flac', ?, 'Balanced', \
                     'Pending', 1, 'local', 'winter_holiday')",
        )
        .bind(&folder_id)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        // Rolling (Balanced): 1 playable + 1 unreconciled
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-roll-ok', 'nd-roll-1', 'Balanced Gem', 'Indie Act', 'LP', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', \
                     'Pending', 0, 'taste_wildcard', NULL), \
                    ('dt-roll-null', NULL, 'Unscanned Gem', 'Ghost Act', 'LP', \
                     '/music/alice/Discovery/Balanced/02.flac', ?, 'Balanced', \
                     'Pending', 0, 'taste_wildcard', NULL)",
        )
        .bind(&folder_id)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 14, 0, 0).unwrap();
        let mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(14),
            None,
            None,
        )
        .await
        .unwrap();

        let winter_summary = mixes.iter().find(|m| m.slug == "winter_holiday").unwrap();
        assert_eq!(
            winter_summary.track_count, 1,
            "seasonal summary must count only playable tracks with song_id"
        );
        let winter_pl = resolve_contextual_mix_playlist_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "winter_holiday",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(winter_summary.track_count, winter_pl.tracks.len() as u32);
        assert_eq!(winter_pl.tracks[0].song_id, "nd-seas-1");

        let balanced_summary = mixes.iter().find(|m| m.slug == "balanced").unwrap();
        assert_eq!(balanced_summary.kind, ContextualMixKind::Rolling);
        assert_eq!(
            balanced_summary.track_count, 1,
            "rolling summary must count only playable tracks with song_id"
        );
        let balanced_pl = resolve_contextual_mix_playlist_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "balanced",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(balanced_pl.summary.slug, "balanced");
        assert_eq!(balanced_pl.summary.kind, ContextualMixKind::Rolling);
        assert_eq!(
            balanced_summary.track_count,
            balanced_pl.tracks.len() as u32
        );
        assert_eq!(balanced_pl.tracks.len(), 1);
        assert_eq!(balanced_pl.tracks[0].song_id, "nd-roll-1");
    }

    #[tokio::test]
    async fn owned_holiday_library_tracks_match_winter_holiday_without_false_positives() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        let library_resp = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"nd-xmas-1","title":"All I Want for Christmas Is You","artist":"Mariah Carey","album":"Merry Christmas","genre":"Pop","duration":241,"userRating":5,"starred":"2026-12-01T00:00:00Z","playCount":20},
                {"id":"nd-xmas-2","title":"Petit Papa Noël","artist":"Tino Rossi","album":"Chants de Noël","genre":"Chanson","duration":188,"userRating":4,"playCount":10},
                {"id":"nd-xmas-3","title":"Jingle Bell Rock","artist":"Bobby Helms","album":"Holiday Favorites","genre":"Rock","duration":130,"userRating":0,"playCount":5},
                {"id":"nd-xmas-4","title":"Silent Night","artist":"Nat King Cole","album":"The Magic of Christmas","genre":"Jazz","duration":165,"playCount":7},
                {"id":"nd-xmas-5","title":"Winter Wonderland","artist":"Bing Crosby","album":"Classic Winter","genre":"Holiday","duration":150,"playCount":4},
                {"id":"nd-xmas-6","title":"Carol of the Bells","artist":"Trans-Siberian Orchestra","album":"Christmas Eve","genre":"Rock","duration":205,"playCount":6},
                {"id":"nd-xmas-7","title":"Snowy Evening","artist":"Cozy Trio","album":"December Nights","genre":"Holiday","duration":180,"playCount":3},
                {"id":"nd-non-1","title":"Bohemian Rhapsody","artist":"Queen","album":"A Night at the Opera","genre":"Rock","duration":354,"userRating":5,"playCount":50},
                {"id":"nd-non-2","title":"Wonderwall","artist":"Noel Gallagher","album":"Morning Glory","genre":"Britpop","duration":258,"userRating":5,"playCount":30},
                {"id":"nd-non-3","title":"Roadsong","artist":"Synth Act","album":"LP","genre":"Electronic","duration":210,"userRating":5,"playCount":25},
                {"id":"nd-non-4","title":"Strange Fruit","artist":"Billie Holiday","album":"Lady Sings the Blues","genre":"Jazz","duration":185,"userRating":5,"playCount":40},
                {"id":"nd-non-5","title":"Holiday","artist":"Green Day","album":"American Idiot","genre":"Punk Rock","duration":232,"userRating":5,"playCount":35},
                {"id":"nd-non-6","title":"Holiday","artist":"Madonna","album":"Madonna","genre":"Pop","duration":368,"userRating":4,"playCount":20},
                {"id":"nd-non-7","title":"Carol","artist":"Chuck Berry","album":"Berry Is on Top","genre":"Rock","duration":168,"userRating":5,"playCount":18},
                {"id":"nd-non-8","title":"Oh! Carol","artist":"Neil Sedaka","album":"Rock with Sedaka","genre":"Pop","duration":137,"userRating":4,"playCount":15},
                {"id":"nd-non-9","title":"Golden Sky","artist":"The Holidays","album":"Post Paradise","genre":"Indie","duration":215,"userRating":4,"playCount":12}
            ]}"#,
        );

        let stub = NavidromeStub::start();
        stub.answer("/rest/search3", &[&library_resp, &library_resp]);

        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 14, 0, 0).unwrap();
        let mixes = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            dec,
            Some(14),
            None,
            None,
        )
        .await
        .unwrap();

        let winter = mixes
            .iter()
            .find(|m| m.slug == "winter_holiday")
            .expect("owned holiday tracks must immediately surface winter_holiday");
        assert_eq!(winter.track_count, 7);

        let pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "winter_holiday",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(pl.tracks.len(), 7);
        assert!(pl.tracks.iter().all(|t| t.owned));
        assert!(!pl.tracks.iter().any(|t| t.song_id.starts_with("nd-non-")));
        assert!(pl.tracks.iter().any(|t| t.song_id == "nd-xmas-6"));
        assert!(pl.tracks.iter().any(|t| t.song_id == "nd-xmas-7"));

        let mariah = pl.tracks.iter().find(|t| t.song_id == "nd-xmas-1").unwrap();
        assert_eq!(mariah.rating, Some(5));
        assert!(mariah.starred);

        let jingle = pl.tracks.iter().find(|t| t.song_id == "nd-xmas-3").unwrap();
        assert_eq!(jingle.rating, None, "rating 0 must normalize to None");
        assert!(!jingle.starred);
    }

    #[tokio::test]
    async fn contextual_mix_triage_and_seed_radio_hydrate_rating_and_starred() {
        use shared::recommendation::{Neighbour, RecordingFacts, TrackRef, WeightedTag};
        use soulbeet::knowledge::KnowledgeError;
        use soulbeet::traits::TagOp;

        struct EmptyKnowledge;

        #[async_trait]
        impl MusicKnowledge for EmptyKnowledge {
            fn name(&self) -> &'static str {
                "empty"
            }
            async fn resolve_artist(&self, _: &str) -> Result<Option<String>, KnowledgeError> {
                Ok(None)
            }
            async fn similar_artists(
                &self,
                _: &str,
                _: &str,
                _: usize,
            ) -> Result<Vec<Neighbour>, KnowledgeError> {
                Ok(vec![])
            }
            async fn artist_top_tracks(
                &self,
                _: &str,
                _: usize,
            ) -> Result<Vec<TrackRef>, KnowledgeError> {
                Ok(vec![])
            }
            async fn artist_tags(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, Vec<WeightedTag>>, KnowledgeError> {
                Ok(HashMap::new())
            }
            async fn artist_areas(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, Option<String>>, KnowledgeError> {
                Ok(HashMap::new())
            }
            async fn artist_popularity(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, u64>, KnowledgeError> {
                Ok(HashMap::new())
            }
            async fn popularity_reference(&self) -> Result<u64, KnowledgeError> {
                Ok(1)
            }
            async fn related_tags(&self, _: &str) -> Result<Vec<String>, KnowledgeError> {
                Ok(vec![])
            }
            async fn tag_tracks(&self, _: &str, _: usize) -> Result<Vec<TrackRef>, KnowledgeError> {
                Ok(vec![])
            }
            async fn multi_tag_tracks(
                &self,
                _: &[&str],
                _: TagOp,
                _: Option<(u8, u8)>,
                _: usize,
            ) -> Result<Vec<TrackRef>, KnowledgeError> {
                Ok(vec![])
            }
            async fn recordings(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, RecordingFacts>, KnowledgeError> {
                Ok(HashMap::new())
            }
        }

        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        // Staged track 1: rated in Navidrome (4) + starred; DB rating NULL
        // Staged track 2: unrated in Navidrome (0); DB rating 3 (fallback must apply)
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, rating, status) \
             VALUES ('dt-r1', 'nd-r1', 'Staged Live Rated', 'Artist A', 'EP', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', NULL, 'Pending'), \
                    ('dt-r2', 'nd-r2', 'Staged DB Fallback', 'Artist B', 'EP', \
                     '/music/alice/Discovery/Balanced/02.flac', ?, 'Balanced', 3, 'Pending')",
        )
        .bind(&folder_id)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let library_resp = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"nd-r1","title":"Staged Live Rated","artist":"Artist A","album":"EP","duration":200,"userRating":4,"starred":"2026-12-01T00:00:00Z","path":"alice/Discovery/Balanced/01.flac"},
                {"id":"nd-r2","title":"Staged DB Fallback","artist":"Artist B","album":"EP","duration":180,"userRating":0,"path":"alice/Discovery/Balanced/02.flac"},
                {"id":"nd-seed","title":"Anchor Song","artist":"Seed Act","album":"LP","duration":210,"userRating":5,"starred":"2026-11-20T00:00:00Z"},
                {"id":"nd-seed-2","title":"Anchor B","artist":"Seed Act","album":"LP","duration":190,"userRating":0}
            ]}"#,
        );

        let stub = NavidromeStub::start();
        stub.answer("/rest/search3", &[&library_resp, &library_resp, &library_resp]);
        stub.answer(
            "/rest/getSong",
            &[&subsonic_ok(
                r#""song":{"id":"nd-seed","title":"Anchor Song","artist":"Seed Act","album":"LP","duration":210,"userRating":5,"starred":"2026-11-20T00:00:00Z"}"#,
            )],
        );

        // 1. Rolling ContextualMixPlaylist hydrates rating + starred + fallback
        let now = Utc.with_ymd_and_hms(2026, 12, 10, 14, 0, 0).unwrap();
        let rolling = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "balanced",
            false,
            now,
        )
        .await
        .unwrap();
        let t1 = rolling.tracks.iter().find(|t| t.song_id == "nd-r1").unwrap();
        let t2 = rolling.tracks.iter().find(|t| t.song_id == "nd-r2").unwrap();
        assert_eq!(t1.rating, Some(4));
        assert!(t1.starred);
        assert_eq!(t2.rating, Some(3), "must fall back to DB rating when Navidrome has 0");
        assert!(!t2.starred);

        // 2. Triage queue hydrates live Navidrome rating with DB fallback
        let triage = list_triage_queue_in(&db, &StubNavidrome(stub.client()), None, "alice")
            .await
            .unwrap();
        let tr1 = triage.iter().find(|t| t.id == "dt-r1").unwrap();
        let tr2 = triage.iter().find(|t| t.id == "dt-r2").unwrap();
        assert_eq!(tr1.rating, Some(4));
        assert_eq!(tr2.rating, Some(3));

        // 3. SeedRadioTrack hydrates rating + starred
        let radio = start_seed_radio_in(
            &StubNavidrome(stub.client()),
            &EmptyKnowledge,
            &ctx,
            &SeedRadioRequest {
                seed_song_id: Some("nd-seed".into()),
                seed_artist: None,
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert_eq!(radio.owned_tracks[0].song_id, "nd-seed");
        assert_eq!(radio.owned_tracks[0].rating, Some(5));
        assert!(radio.owned_tracks[0].starred);
        assert_eq!(radio.owned_tracks[1].song_id, "nd-seed-2");
        assert_eq!(radio.owned_tracks[1].rating, None);
        assert!(!radio.owned_tracks[1].starred);
    }

    #[tokio::test]
    async fn discovery_track_create_with_context_persists_seasonal_fields() {
        use crate::models::discovery_playlist::DiscoveryTrackContext;

        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let reason = CandidateReason::RegionalContextual {
            mix_slug: "winter_holiday".into(),
            country_code: Some("FR".into()),
        };
        let reason_json = serde_json::to_string(&reason).unwrap();

        let created = DiscoveryTrackRow::create_with_context_in(
            &db,
            Some("nd-ctx-1"),
            "Petit Papa Noel",
            "Tino Rossi",
            "Chants de Noel",
            "/music/alice/Discovery/Seasonal/winter_holiday/01.flac",
            &folder_id,
            "Seasonal:winter_holiday",
            DiscoveryTrackContext {
                exclude_from_core_taste: true,
                reason_json: Some(&reason_json),
                culture_bucket: Some("local"),
                pack_slug: Some("winter_holiday"),
            },
        )
        .await
        .unwrap();

        assert!(created.exclude_from_core_taste);
        assert_eq!(created.pack_slug.as_deref(), Some("winter_holiday"));
        assert_eq!(created.culture_bucket.as_deref(), Some("local"));
        assert_eq!(created.reason.as_deref(), Some(&reason));

        // Seasonal pack query finds it; rolling profile query excludes it
        let pack_tracks = DiscoveryTrackRow::get_pending_by_folder_and_pack_in(
            &db,
            &folder_id,
            "winter_holiday",
        )
        .await
        .unwrap();
        assert_eq!(pack_tracks.len(), 1);
        assert_eq!(pack_tracks[0].id, created.id);

        let balanced_tracks = DiscoveryTrackRow::get_pending_by_folder_and_profile_in(
            &db,
            &folder_id,
            "Balanced",
        )
        .await
        .unwrap();
        assert!(balanced_tracks.is_empty());
    }

    #[test]
    fn canonical_mix_title_returns_human_readable_names() {
        assert_eq!(
            canonical_mix_title("winter_holiday", Some("mix.seasonal.winter_holiday"), None),
            "Christmas Mix"
        );
        assert_eq!(
            canonical_mix_title("new_years_eve", Some("mix.seasonal.new_years_eve"), None),
            "New Year's Eve"
        );
        assert_eq!(
            canonical_mix_title("halloween", Some("mix.seasonal.halloween"), None),
            "Darkwave Halloween"
        );
        assert_eq!(
            canonical_mix_title("summer", Some("mix.seasonal.summer"), None),
            "Summer Anthems"
        );
        assert_eq!(
            canonical_mix_title("winter_holiday", None, Some("Custom Xmas")),
            "Custom Xmas"
        );
        assert_eq!(
            canonical_mix_title("midsummer_night", None, None),
            "Midsummer Night"
        );
    }

    #[tokio::test]
    async fn expansion_catalog_retires_diwali_opens_global_packs_and_seeds_missing_slugs() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        let defs = list_mix_definitions_in(&db, &ctx).await.unwrap();
        assert!(
            !defs.iter().any(|d| d.slug == "diwali"),
            "diwali must be retired from built-ins"
        );
        for slug in ["lunar_new_year", "carnival"] {
            let def = defs
                .iter()
                .find(|d| d.slug == slug)
                .unwrap_or_else(|| panic!("missing {slug}"));
            assert!(
                def.countries.is_empty(),
                "{slug} must be open globally (countries empty)"
            );
        }
        let morning = defs.iter().find(|d| d.slug == "morning").unwrap();
        assert_eq!(morning.hour_window, Some(HourWindow::new(5, 10)));

        // Lunar New Year & Carnival are calendar-active globally even without a home_country set.
        let feb = Utc.with_ymd_and_hms(2026, 2, 10, 12, 0, 0).unwrap();
        let (_, feb_seasonal) = list_calendar_active_seasonal_defs_in(&db, "alice", feb)
            .await
            .unwrap();
        let feb_slugs: HashSet<&str> = feb_seasonal.iter().map(|(d, _)| d.slug.as_str()).collect();
        assert!(feb_slugs.contains("lunar_new_year"));
        assert!(feb_slugs.contains("carnival"));
        assert!(feb_slugs.contains("valentines"));

        // Verify seed_builtins_in slug-set check: delete one built-in and insert a stray built_in=1
        // row so COUNT(1) equals builtins.len(), yet seeding MUST still restore the missing slug.
        sqlx::query("DELETE FROM contextual_mix_definitions WHERE slug = 'friday_night'")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO contextual_mix_definitions \
                (slug, kind, i18n_key, built_in, enabled, theme_tags, international_queries, \
                 days_of_week, always_surfaced, countries, owned_ratio, exclude_from_core_taste, \
                 offline_priority, target_tracks, sync_to_navidrome) \
             VALUES ('legacy_extra', 'moment', 'mix.moment.legacy_extra', 1, 1, '[]', '[]', \
                     '[]', 0, '[]', 0.5, 0, 0, 20, 0)",
        )
        .execute(&db)
        .await
        .unwrap();

        let reseeded = list_mix_definitions_in(&db, &ctx).await.unwrap();
        assert!(
            reseeded.iter().any(|d| d.slug == "friday_night"),
            "slug-set fast path must re-seed missing built-ins even when COUNT matches"
        );
    }

    #[tokio::test]
    async fn seasonal_narrowest_window_hero_sorting_leads_broad_seasons() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        // Stage one track in halloween (18d) and autumn (59d), plus summer_solstice (10d) and summer (92d)
        for (id, song_id, slug) in [
            ("dt-oct-1", "nd-oct-1", "autumn"),
            ("dt-oct-2", "nd-oct-2", "halloween"),
            ("dt-jun-1", "nd-jun-1", "summer"),
            ("dt-jun-2", "nd-jun-2", "summer_solstice"),
        ] {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                    (id, song_id, title, artist, album, path, folder_id, profile, status, \
                     exclude_from_core_taste, culture_bucket, pack_slug) \
                 VALUES (?, ?, ?, 'Seasonal Act', 'Pack', ?, ?, ?, 'Pending', 1, 'local', ?)",
            )
            .bind(id)
            .bind(song_id)
            .bind(format!("Track {slug}"))
            .bind(format!("/music/alice/Discovery/Seasonal/{slug}/01.flac"))
            .bind(&folder_id)
            .bind(format!("Seasonal:{slug}"))
            .bind(slug)
            .execute(&db)
            .await
            .unwrap();
        }

        // In October (Oct 20): halloween (18d) must come before autumn (59d)
        let oct = Utc.with_ymd_and_hms(2026, 10, 20, 14, 0, 0).unwrap();
        let oct_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            oct,
            Some(14),
            None,
            None,
        )
        .await
        .unwrap();
        let oct_seasonal: Vec<&str> = oct_mixes
            .iter()
            .filter(|m| m.kind == ContextualMixKind::Seasonal)
            .map(|m| m.slug.as_str())
            .collect();
        assert_eq!(oct_seasonal, vec!["halloween", "autumn"]);

        // In June (Jun 20): summer_solstice (10d) must come before summer (92d)
        let jun = Utc.with_ymd_and_hms(2026, 6, 20, 14, 0, 0).unwrap();
        let jun_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            jun,
            Some(14),
            None,
            None,
        )
        .await
        .unwrap();
        let jun_seasonal: Vec<&str> = jun_mixes
            .iter()
            .filter(|m| m.kind == ContextualMixKind::Seasonal)
            .map(|m| m.slug.as_str())
            .collect();
        assert_eq!(jun_seasonal, vec!["summer_solstice", "summer"]);
    }

    #[tokio::test]
    async fn day_of_week_moments_activate_on_matching_weekdays_and_validate_on_upsert() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        let now = Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap();

        // Friday 20:00 (weekday 5): friday_night ("Weekend Warmup") active
        let fri_eve = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(20),
            Some(5),
            None,
        )
        .await
        .unwrap();
        let fri_weekend = fri_eve
            .iter()
            .find(|m| m.slug == "friday_night")
            .expect("friday_night must be active on Friday 20:00");
        assert_eq!(
            shared::recommendation::canonical_mix_title(
                &fri_weekend.slug,
                Some(&fri_weekend.i18n_key),
                fri_weekend.custom_name.as_deref()
            ),
            "Weekend Warmup"
        );
        assert!(fri_eve.iter().any(|m| m.slug == "evening_unwind"));
        assert!(fri_eve.iter().any(|m| m.slug == "dinner_groove"));

        // Saturday 20:00 (weekday 6): friday_night ("Weekend Warmup") also active at 18:00-23:59
        let sat_eve = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(20),
            Some(6),
            None,
        )
        .await
        .unwrap();
        let sat_weekend = sat_eve
            .iter()
            .find(|m| m.slug == "friday_night")
            .expect("friday_night must be active on Saturday 20:00");
        assert_eq!(
            shared::recommendation::canonical_mix_title(
                &sat_weekend.slug,
                Some(&sat_weekend.i18n_key),
                sat_weekend.custom_name.as_deref()
            ),
            "Weekend Warmup"
        );

        // Saturday 14:00 (weekday 6, outside 18:00-23:59): friday_night hidden
        let sat_afternoon = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(14),
            Some(6),
            None,
        )
        .await
        .unwrap();
        assert!(!sat_afternoon.iter().any(|m| m.slug == "friday_night"));

        // Tuesday 20:00 (weekday 2): friday_night hidden
        let tue_eve = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(20),
            Some(2),
            None,
        )
        .await
        .unwrap();
        assert!(!tue_eve.iter().any(|m| m.slug == "friday_night"));
        assert!(tue_eve.iter().any(|m| m.slug == "evening_unwind"));

        // Sunday 09:00 (weekday 7): sunday_morning active
        let sun_am = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(9),
            Some(7),
            None,
        )
        .await
        .unwrap();
        assert!(sun_am.iter().any(|m| m.slug == "sunday_morning"));
        assert!(sun_am.iter().any(|m| m.slug == "morning"));

        // Monday 09:00 (weekday 1): sunday_morning hidden
        let mon_am = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(9),
            Some(1),
            None,
        )
        .await
        .unwrap();
        assert!(!mon_am.iter().any(|m| m.slug == "sunday_morning"));

        // Upsert validates days_of_week and selection_rules
        let bad_day = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "bad_day".into(),
                kind: ContextualMixKind::Moment,
                custom_name: None,
                custom_description: None,
                global: false,
                enabled: None,
                theme_tags: vec!["jazz".into()],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![0, 5],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.8,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: false,
                selection_rules: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(bad_day.code, FailureCode::InvalidInput);

        let bad_year = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "bad_year".into(),
                kind: ContextualMixKind::Moment,
                custom_name: None,
                custom_description: None,
                global: false,
                enabled: None,
                theme_tags: vec![],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![6, 5, 6],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: false,
                selection_rules: Some(MixSelectionRules {
                    year_range: Some((1999, 1990)),
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(bad_year.code, FailureCode::InvalidInput);

        let bad_rating = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "bad_rating".into(),
                kind: ContextualMixKind::Moment,
                custom_name: None,
                custom_description: None,
                global: false,
                enabled: None,
                theme_tags: vec![],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![5],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: false,
                selection_rules: Some(MixSelectionRules {
                    min_rating: Some(6),
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(bad_rating.code, FailureCode::InvalidInput);

        // Valid custom mix deduplicates and sorts days_of_week and persists selection_rules
        let saved = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "weekend_70s".into(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Weekend 70s".into()),
                custom_description: None,
                global: false,
                enabled: None,
                theme_tags: vec![],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![7, 6, 7],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: false,
                selection_rules: Some(MixSelectionRules {
                    year_range: Some((1970, 1979)),
                    min_rating: Some(4),
                    strict_match: true,
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap();
        assert_eq!(saved.days_of_week, vec![6, 7]);
        assert_eq!(
            saved.selection_rules.as_ref().and_then(|r| r.year_range),
            Some((1970, 1979))
        );
    }

    #[tokio::test]
    async fn mix_sync_rejects_an_incomplete_listing_but_supports_unlinked_users() {
        let db = test_db::migrated().await;
        let ctx = test_ctx("mix-catalog-failure");
        let folder = folder_of(&db, &ctx.user_id).await;
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt', 'song', 'Track', 'Artist', 'LP', 'Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(folder)
        .execute(&db)
        .await
        .unwrap();
        let now = Utc.with_ymd_and_hms(2026, 6, 15, 14, 0, 0).unwrap();
        let stub = NavidromeStub::start();
        stub.answer_with_status("/api/song", &[(503, "busy")]);
        let linked = StubNavidrome(stub.client());
        let failed = list_active_contextual_mixes_in(
            &db, &linked, None, &ctx, now, None, None, None,
        )
        .await
        .unwrap_err();
        assert_eq!(failed.code, FailureCode::NavidromeUnreachable);
        assert_eq!(failed.retry, RetryAdvice::SameSourceLater);

        for slug in ["winter_holiday", "balanced"] {
            let detail = resolve_contextual_mix_playlist_in(
                &db, &linked, None, &ctx, slug, false, now,
            )
            .await
            .unwrap_err();
            assert_eq!(detail.code, FailureCode::NavidromeUnreachable);
        }

        let lookup_failed = crate::test_navidrome::NavidromeFor(Err(|| {
            NavidromeLookupError::Database("busy".into())
        }));
        let failed = list_active_contextual_mixes_in(
            &db, &lookup_failed, None, &ctx, now, None, None, None,
        )
        .await
        .unwrap_err();
        assert_eq!(failed.code, FailureCode::SettingsUnreadable);
        let unlinked = list_active_contextual_mixes_in(
            &db, &NoNavidrome, None, &ctx, now, None, None, None,
        )
        .await
        .unwrap();
        assert!(unlinked.iter().any(|mix| mix.slug == "drive"));
    }

    #[tokio::test]
    async fn smart_library_rule_mixes_filter_sort_and_hide_when_empty() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        let now = Utc.with_ymd_and_hms(2026, 6, 15, 14, 0, 0).unwrap();

        // With no library linked, all strict_match smart mixes are hidden.
        let empty_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(14),
            Some(1),
            None,
        )
        .await
        .unwrap();
        for slug in [
            "forgotten_gems",
            "fresh_arrivals",
            "decade_80s",
            "decade_90s",
            "decade_2000s",
        ] {
            assert!(
                !empty_mixes.iter().any(|m| m.slug == slug),
                "{slug} must stay hidden when 0 matching tracks exist"
            );
        }

        // Library with:
        // - 80s track (1985), played 400 days ago, rated 5 -> decade_80s + forgotten_gems (oldest)
        // - 80s track (1982), played 220 days ago, starred unrated -> decade_80s + forgotten_gems
        // - 90s track (1994), played 200 days ago, 12 plays unrated -> decade_90s + forgotten_gems
        // - 90s track (1998), played 10 days ago, rated 5 -> decade_90s only (NOT forgotten)
        // - 2024 track created 5 days ago, 0 plays -> fresh_arrivals (newest)
        // - 2024 track created 35 days ago, 1 play -> fresh_arrivals
        // - 2024 track created 10 days ago, 4 plays -> NOT fresh_arrivals (play_count > 1)
        // - 2024 track created 120 days ago, 0 plays -> NOT fresh_arrivals (too old)
        // - ZERO 2000s tracks -> decade_2000s must remain hidden!
        let library_resp = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"s-80s-old","title":"Neon Pulse","artist":"Synth 85","album":"LP","genre":"Synthpop","year":1985,"userRating":5,"playCount":3,"created":"2022-01-10T00:00:00Z","played":"2025-05-01T00:00:00Z"},
                {"id":"s-80s-star","title":"Midnight Tape","artist":"Wave 82","album":"LP","genre":"New Wave","year":1982,"playCount":2,"starred":"2023-01-01T00:00:00Z","created":"2022-03-10T00:00:00Z","played":"2025-11-01T00:00:00Z"},
                {"id":"s-90s-plays","title":"Grunge Hymn","artist":"Seattle 94","album":"LP","genre":"Rock","year":1994,"playCount":12,"created":"2023-02-01T00:00:00Z","played":"2025-11-20T00:00:00Z"},
                {"id":"s-90s-recent","title":"Freshly Played 90s","artist":"Britpop 98","album":"LP","genre":"Rock","year":1998,"userRating":5,"playCount":20,"created":"2023-02-01T00:00:00Z","played":"2026-06-05T00:00:00Z"},
                {"id":"s-fresh-new","title":"Brand New LP","artist":"New Act A","album":"LP","genre":"Indie","year":2024,"playCount":0,"created":"2026-06-10T00:00:00Z"},
                {"id":"s-fresh-mid","title":"Recent Import","artist":"New Act B","album":"LP","genre":"Indie","year":2024,"playCount":1,"created":"2026-05-10T00:00:00Z"},
                {"id":"s-fresh-played","title":"Overplayed New","artist":"New Act C","album":"LP","genre":"Indie","year":2024,"playCount":4,"created":"2026-06-05T00:00:00Z"},
                {"id":"s-old-unplayed","title":"Dusty Unplayed","artist":"Old Act","album":"LP","genre":"Indie","year":2024,"playCount":0,"created":"2026-02-01T00:00:00Z"}
            ]}"#,
        );

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[
                &library_resp,
                &library_resp,
                &library_resp,
                &library_resp,
                &library_resp,
            ],
        );

        let mixes = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            now,
            Some(14),
            Some(1),
            None,
        )
        .await
        .unwrap();

        let by_slug: HashMap<&str, &ContextualMixSummary> =
            mixes.iter().map(|m| (m.slug.as_str(), m)).collect();
        assert_eq!(by_slug.get("forgotten_gems").map(|m| m.track_count), Some(3));
        assert_eq!(by_slug.get("fresh_arrivals").map(|m| m.track_count), Some(2));
        assert_eq!(by_slug.get("decade_80s").map(|m| m.track_count), Some(2));
        assert_eq!(by_slug.get("decade_90s").map(|m| m.track_count), Some(2));
        assert!(
            !by_slug.contains_key("decade_2000s"),
            "decade_2000s must stay hidden when library has zero 2000s tracks"
        );

        let forgotten = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "forgotten_gems",
            false,
            now,
        )
        .await
        .unwrap();
        let forgotten_ids: Vec<&str> = forgotten.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(forgotten_ids.len(), 3);
        assert_eq!(
            forgotten_ids[0], "s-80s-old",
            "OldestPlayedFirst must place the oldest-played 30d bucket first"
        );
        assert!(forgotten_ids.contains(&"s-80s-star"));
        assert!(forgotten_ids.contains(&"s-90s-plays"));
        assert!(!forgotten_ids.contains(&"s-90s-recent"));

        let fresh = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "fresh_arrivals",
            false,
            now,
        )
        .await
        .unwrap();
        let fresh_ids: Vec<&str> = fresh.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(
            fresh_ids,
            vec!["s-fresh-new", "s-fresh-mid"],
            "NewestAddedFirst must order newest 7d bucket first and exclude played/old tracks"
        );

        let eighties = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "decade_80s",
            false,
            now,
        )
        .await
        .unwrap();
        let eighties_ids: HashSet<&str> =
            eighties.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(eighties_ids, HashSet::from(["s-80s-old", "s-80s-star"]));

        let nineties = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "decade_90s",
            false,
            now,
        )
        .await
        .unwrap();
        let nineties_ids: HashSet<&str> =
            nineties.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(nineties_ids, HashSet::from(["s-90s-plays", "s-90s-recent"]));
    }

    #[test]
    fn multi_genre_matching_and_daily_deterministic_rotation_jitter() {
        use soulbeet::navidrome::models::SubsonicNamedGenre;

        let make = |id: &str, artist: &str, primary_genre: &str, extra_genres: &[&str], rating: Option<u8>| {
            SubsonicSong {
                id: id.into(),
                title: format!("Title {id}"),
                artist: Some(artist.into()),
                album: Some("LP".into()),
                album_id: None,
                genre: Some(primary_genre.into()),
                genres: extra_genres
                    .iter()
                    .map(|g| SubsonicNamedGenre {
                        name: (*g).to_string(),
                    })
                    .collect(),
                duration: Some(200),
                user_rating: rating,
                play_count: Some(5),
                created: None,
                played: None,
                starred: None,
                music_brainz_id: None,
                suffix: None,
                content_type: None,
                bit_rate: None,
                size: None,
                year: Some(2020),
                track: None,
                path: None,
                native_library: None,
                replay_gain: None,
            }
        };

        let catalog_from = |songs: Vec<SubsonicSong>| {
            UserCatalog::from_songs(
                songs.into_iter().map(CatalogSong::from_subsonic).collect(),
                1,
                Instant::now(),
            )
        };

        let drive = shared::recommendation::builtin_contextual_mixes()
            .into_iter()
            .find(|d| d.slug == "drive")
            .unwrap();

        // 6 songs with primary genre "Pop" but secondary OpenSubsonic genre "Synthpop" (matches drive)
        let library: Vec<SubsonicSong> = (0..6)
            .map(|i| {
                make(
                    &format!("song-{i}"),
                    &format!("Artist {i}"),
                    "Pop",
                    &["Synthpop"],
                    Some(if i < 4 { 5 } else { 4 }),
                )
            })
            .collect();
        let drive_catalog = catalog_from(library);

        let day1 = Utc.with_ymd_and_hms(2026, 6, 15, 10, 0, 0).unwrap();
        let day1_later = Utc.with_ymd_and_hms(2026, 6, 15, 22, 30, 0).unwrap();

        let no_deleted = HashSet::new();
        let tracks_a = build_contextual_mix_tracks(
            "alice",
            &drive,
            Some(&drive_catalog),
            &[],
            &[],
            &no_deleted,
            None,
            day1,
        );
        let order_a: Vec<String> = tracks_a.iter().map(|t| t.song_id.clone()).collect();
        let order_b: Vec<String> = build_contextual_mix_tracks(
            "alice",
            &drive,
            Some(&drive_catalog),
            &[],
            &[],
            &no_deleted,
            None,
            day1_later,
        )
        .into_iter()
        .map(|t| t.song_id)
        .collect();

        // All 6 matched specifically via OpenSubsonic secondary `genres` tag ("synthpop"),
        // NOT via the untagged library fallback!
        assert_eq!(order_a.len(), 6);
        assert!(
            tracks_a.iter().all(|t| matches!(
                t.reason,
                Some(CandidateReason::LibraryMatch {
                    matched_genre: Some(ref g),
                    ..
                }) if g.eq_ignore_ascii_case("synthpop")
            )),
            "expected every drive track to match secondary genre 'synthpop'; got {:?}",
            tracks_a.iter().map(|t| &t.reason).collect::<Vec<_>>()
        );
        // Same day produces identical deterministic order
        assert_eq!(order_a, order_b);

        // Across consecutive dates, Gumbel daily rotation changes the track order while keeping
        // 5-star tracks higher-ranked on average than 4-star tracks.
        let mut saw_different_day_order = false;
        let mut five_star_pos_sum = 0usize;
        let mut five_star_count = 0usize;
        let mut four_star_pos_sum = 0usize;
        let mut four_star_count = 0usize;
        for day_offset in 0..90 {
            let day = day1 + chrono::Duration::days(day_offset);
            let order: Vec<String> = build_contextual_mix_tracks(
                "alice",
                &drive,
                Some(&drive_catalog),
                &[],
                &[],
                &no_deleted,
                None,
                day,
            )
            .into_iter()
            .map(|t| t.song_id)
            .collect();
            if day_offset > 0 && order != order_a {
                saw_different_day_order = true;
            }
            for (pos, id) in order.iter().enumerate() {
                if matches!(id.as_str(), "song-4" | "song-5") {
                    four_star_pos_sum += pos;
                    four_star_count += 1;
                } else {
                    five_star_pos_sum += pos;
                    five_star_count += 1;
                }
            }
        }
        assert!(
            saw_different_day_order,
            "daily rotation jitter must rotate track order across calendar dates"
        );
        let avg_five_pos = (five_star_pos_sum as f64) / (five_star_count as f64);
        let avg_four_pos = (four_star_pos_sum as f64) / (four_star_count as f64);
        assert!(
            avg_five_pos < avg_four_pos,
            "5-star tracks must average earlier positions than 4-star tracks (avg 5-star={avg_five_pos:.3}, 4-star={avg_four_pos:.3})"
        );

        // Seasonal multi-genre matcher: primary "Rock" + secondary "Celtic" proves secondary
        // `genres[]` matching; generic "Folk" (Bob Dylan) and "Patrick Watson" must NOT match!
        let celtic = shared::recommendation::builtin_contextual_mixes()
            .into_iter()
            .find(|d| d.slug == "celtic_spring")
            .unwrap();
        let celtic_catalog = catalog_from(vec![
            make("c-1", "Dubliners Band", "Rock", &["Celtic"], Some(5)),
            make("c-folk", "Bob Dylan", "Folk", &[], Some(5)),
            make("c-fp", "Patrick Watson", "Indie", &["Chamber Pop"], Some(5)),
        ]);
        let celtic_tracks = build_contextual_mix_tracks(
            "alice",
            &celtic,
            Some(&celtic_catalog),
            &[],
            &[],
            &no_deleted,
            None,
            day1,
        );
        let celtic_ids: Vec<&str> = celtic_tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(celtic_ids, vec!["c-1"]);

        // Valentine's artist false-positive guard: My Bloody Valentine / My Chemical Romance
        // must NOT match by artist name.
        let valentines = shared::recommendation::builtin_contextual_mixes()
            .into_iter()
            .find(|d| d.slug == "valentines")
            .unwrap();
        let val_catalog = catalog_from(vec![
            make("v-mbv", "My Bloody Valentine", "Shoegaze", &[], Some(5)),
            make("v-mcr", "My Chemical Romance", "Emo", &[], Some(5)),
            make("v-ok", "Chet Baker", "Jazz", &["Romance"], Some(5)),
        ]);
        let val_tracks = build_contextual_mix_tracks(
            "alice",
            &valentines,
            Some(&val_catalog),
            &[],
            &[],
            &no_deleted,
            None,
            day1,
        );
        let val_ids: Vec<&str> = val_tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(val_ids, vec!["v-ok"]);

        // Overflowing not_played_days in matches_selection_rules must return false, never panic.
        let extreme_rules = MixSelectionRules {
            not_played_days: Some(u32::MAX),
            added_within_days: Some(u32::MAX),
            ..Default::default()
        };
        assert!(!matches_selection_rules(&val_catalog.songs[2], &extreme_rules, day1));
    }

    #[tokio::test]
    async fn invalid_local_weekday_and_unbounded_rule_days_return_invalid_input_and_retired_states_clean_up() {
        let db = test_db::migrated().await;
        let _ = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let dec = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();

        let bad_weekday = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(12),
            Some(0),
            None,
        )
        .await;
        assert!(bad_weekday.is_err());

        let bad_days = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "bad_days_mix".into(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Bad Days".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec![],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: false,
                selection_rules: Some(MixSelectionRules {
                    not_played_days: Some(100_000_000),
                    ..Default::default()
                }),
            },
        )
        .await;
        assert!(bad_days.is_err());

        // Orphaned state from a retired seasonal pack (e.g. legacy `diwali` with a Navidrome smart
        // playlist id) is deleted from Navidrome and removed from `contextual_mix_states`.
        let stub = NavidromeStub::start();
        stub.answer("/api/playlist/sp-diwali-old", &[""]);
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "diwali",
            Some("sp-diwali-old"),
            Some("2026-11-22"),
        )
        .await
        .unwrap();
        let place = NavidromePlace {
            library_id: 1,
            path: "alice/Discovery".into(),
        };
        reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
            .await
            .unwrap();
        assert!(
            stub.asked().iter().any(|p| p == "/api/playlist/sp-diwali-old"),
            "retired seasonal playlist should be deleted in Navidrome; asked={:?}",
            stub.asked()
        );
        assert!(
            ContextualMixStateRow::get_in(&db, "alice", "diwali")
                .await
                .unwrap()
                .is_none(),
            "retired contextual_mix_states row should be removed after Navidrome cleanup"
        );
    }

    #[tokio::test]
    async fn weather_gated_mixes_activate_only_on_matching_live_weather_and_attach_badge() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let now = Utc.with_ymd_and_hms(2026, 6, 15, 14, 0, 0).unwrap();
        let all_weather_slugs = ["rainy_day", "snow_day", "storm_night", "sunny_day"];

        // When weather is None, all 4 weather mixes are hidden.
        let none_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            now,
            Some(14),
            Some(1),
            None,
        )
        .await
        .unwrap();
        for slug in all_weather_slugs {
            assert!(
                !none_mixes.iter().any(|m| m.slug == slug),
                "{slug} must stay hidden when weather is None"
            );
        }
        assert!(none_mixes.iter().all(|m| m.weather_badge.is_none()));

        // Each WeatherCondition activates ONLY its matching mix with weather_badge attached,
        // keeps non-weather mixes badge-free, and sorts the weather mix in bucket 1
        // (right after drive/offline_priority, ahead of scheduled time moments like focus).
        for (cond, expected_slug, temp_c, code, is_day) in [
            (WeatherCondition::Rainy, "rainy_day", 13.5, 61, true),
            (WeatherCondition::Snowy, "snow_day", -2.0, 73, true),
            (WeatherCondition::Stormy, "storm_night", 18.0, 95, false),
            (WeatherCondition::Sunny, "sunny_day", 26.0, 0, true),
        ] {
            let snap = WeatherSnapshot {
                condition: cond,
                temperature_c: temp_c,
                weather_code: code,
                is_day,
                location_label: Some("Lyon, FR".into()),
            };
            let mixes = list_active_contextual_mixes_in(
                &db,
                &NoNavidrome,
                None,
                &ctx,
                now,
                Some(14),
                Some(1),
                Some(snap.clone()),
            )
            .await
            .unwrap();

            for slug in all_weather_slugs {
                let found = mixes.iter().find(|m| m.slug == slug);
                if slug == expected_slug {
                    let m = found.expect("matching weather mix must surface");
                    assert_eq!(m.weather_badge.as_ref(), Some(&snap));
                } else {
                    assert!(
                        found.is_none(),
                        "{slug} must stay hidden when weather is {cond:?}"
                    );
                }
            }

            // Non-weather mixes must NOT carry weather_badge
            let drive = mixes.iter().find(|m| m.slug == "drive").unwrap();
            assert_eq!(drive.weather_badge, None);
            let focus = mixes.iter().find(|m| m.slug == "focus").unwrap();
            assert_eq!(focus.weather_badge, None);

            // Ordering: drive (bucket 0) < weather mix (bucket 1) < focus (bucket 2)
            let pos = |slug: &str| mixes.iter().position(|m| m.slug == slug).unwrap();
            assert!(pos("drive") < pos(expected_slug));
            assert!(pos(expected_slug) < pos("focus"));
        }
    }

    #[tokio::test]
    async fn culture_profile_weather_city_geocodes_preserves_and_clears() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;

        // Setting home_country + weather_city passes effective_country to geocoder and persists coords.
        let saved = update_culture_profile_with_geocoder_in(
            &db,
            "alice",
            UpdateCultureProfileRequest {
                home_country: Some("fr".into()),
                preferred_languages: None,
                local_culture_ratio: None,
                weather_city: Some("Lyon".into()),
            },
            |query, preferred| async move {
                assert_eq!(query, "Lyon");
                assert_eq!(preferred.as_deref(), Some("FR"));
                Ok(crate::core::weather::WeatherLocation {
                    lat: 45.7485,
                    lon: 4.8467,
                    label: Some("Lyon, FR".into()),
                })
            },
        )
        .await
        .unwrap();
        assert_eq!(saved.weather_city.as_deref(), Some("Lyon, FR"));
        assert_eq!(saved.weather_lat, Some(45.7485));
        assert_eq!(saved.weather_lon, Some(4.8467));

        // Passing weather_city: None preserves existing city and coordinates without calling geocoder.
        let preserved = update_culture_profile_with_geocoder_in(
            &db,
            "alice",
            UpdateCultureProfileRequest {
                home_country: None,
                preferred_languages: Some(vec!["fr".into()]),
                local_culture_ratio: None,
                weather_city: None,
            },
            |_, _| async { panic!("geocoder must not be called when weather_city is None") },
        )
        .await
        .unwrap();
        assert_eq!(preserved.weather_city.as_deref(), Some("Lyon, FR"));
        assert_eq!(preserved.weather_lat, Some(45.7485));
        assert_eq!(preserved.weather_lon, Some(4.8467));

        // Passing overly long weather_city fails with InvalidInput before geocoding.
        let too_long = update_culture_profile_with_geocoder_in(
            &db,
            "alice",
            UpdateCultureProfileRequest {
                home_country: None,
                preferred_languages: None,
                local_culture_ratio: None,
                weather_city: Some("a".repeat(101)),
            },
            |_, _| async { panic!("geocoder must not be called for >100 char city") },
        )
        .await
        .unwrap_err();
        assert_eq!(too_long.code, FailureCode::InvalidInput);

        // Passing empty / whitespace-only weather_city clears city and coordinates back to auto IP geo.
        let cleared = update_culture_profile_with_geocoder_in(
            &db,
            "alice",
            UpdateCultureProfileRequest {
                home_country: None,
                preferred_languages: None,
                local_culture_ratio: None,
                weather_city: Some("   ".into()),
            },
            |_, _| async { panic!("geocoder must not be called when clearing weather_city") },
        )
        .await
        .unwrap();
        assert_eq!(cleared.weather_city, None);
        assert_eq!(cleared.weather_lat, None);
        assert_eq!(cleared.weather_lon, None);
    }

    #[tokio::test]
    async fn native_library_snapshot_caches_and_filters_stale_song_ids() {
        let db = test_db::migrated().await;
        let uid = format!("alice-cache-{}", uuid::Uuid::new_v4());
        let folder_id = folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);

        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, pack_slug) \
             VALUES \
                ('dt-live', 'nd-live-1', 'Live Song', 'Good Act', 'EP', ?, ?, 'Balanced', 'Pending', 'winter_holiday'), \
                ('dt-stale', 'nd-deleted-99', 'Gone Song', 'Old Act', 'EP', ?, ?, 'Balanced', 'Pending', 'winter_holiday')",
        )
        .bind(format!("/music/{uid}/Discovery/Seasonal/winter_holiday/live.flac"))
        .bind(&folder_id)
        .bind(format!("/music/{uid}/Discovery/Seasonal/winter_holiday/gone.flac"))
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        let native_body = format!(
            "[{}]",
            serde_json::json!({
                "id": "nd-live-1",
                "path": format!("{uid}/Discovery/Seasonal/winter_holiday/live.flac"),
                "title": "Live Song",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-12-10T00:00:00Z",
                "artist": "Good Act",
                "album": "EP",
                "albumArtist": "Good Act",
                "rating": 0,
                "duration": 200.0,
                "starred": false,
                "playCount": 0
            })
        );
        stub.answer("/api/song", &[&native_body]);
        stub.header("/api/song", "X-Total-Count", "1");

        let now = Utc.with_ymd_and_hms(2026, 12, 15, 19, 0, 0).unwrap();
        let first = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "winter_holiday",
            false,
            now,
        )
        .await
        .unwrap();
        assert_eq!(first.tracks.len(), 1);
        assert_eq!(first.tracks[0].song_id, "nd-live-1");

        // Stale song_id was cleared in SQLite so deleted rows cannot inflate counts.
        let stale_row = DiscoveryTrackRow::get_by_id_in(&db, "dt-stale")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stale_row.song_id, None);

        // Second call within 45s hits the per-user TTL cache (still 1 `/api/song` request).
        let second = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "winter_holiday",
            false,
            now,
        )
        .await
        .unwrap();
        assert_eq!(second.tracks.len(), 1);
        assert_eq!(
            stub.asked().iter().filter(|p| p.as_str() == "/api/song").count(),
            1
        );

        // Invalidation forces a fresh `/api/song` fetch.
        crate::core::catalog::invalidate_user_catalog_cache(&ctx.user_id);
        let _third = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "winter_holiday",
            false,
            now,
        )
        .await
        .unwrap();
        assert_eq!(
            stub.asked().iter().filter(|p| p.as_str() == "/api/song").count(),
            2
        );
    }

    #[tokio::test]
    async fn native_api_song_preserves_genres_and_created_at_without_search3_fallback() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        let stub = NavidromeStub::start();
        let native_body = serde_json::json!([
            {
                "id": "nd-recent-jazz",
                "path": "alice/Bill Evans/Waltz/01.flac",
                "title": "Waltz for Debby",
                "size": 2000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2026-12-12T10:00:00Z",
                "updatedAt": "2020-01-01T00:00:00Z",
                "artist": "Bill Evans",
                "album": "Waltz for Debby",
                "albumArtist": "Bill Evans",
                "genre": "Jazz",
                "genres": [
                    {"id": "g1", "name": "Jazz"},
                    {"id": "g2", "name": "Late Night Piano"}
                ],
                "rating": 5,
                "duration": 240.0,
                "starred": true,
                "playCount": 1
            },
            {
                "id": "nd-old-jazz",
                "path": "alice/Miles Davis/Blue/01.flac",
                "title": "So What",
                "size": 2000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2024-01-10T10:00:00Z",
                "updatedAt": "2026-12-14T10:00:00Z",
                "artist": "Miles Davis",
                "album": "Kind of Blue",
                "albumArtist": "Miles Davis",
                "genre": "Jazz",
                "genres": [{"id": "g1", "name": "Jazz"}],
                "rating": 5,
                "duration": 300.0,
                "starred": true,
                "playCount": 10
            },
            {
                "id": "nd-recent-metal",
                "path": "alice/Metal Act/Noise/01.flac",
                "title": "Heavy Riff",
                "size": 2000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2026-12-14T12:00:00Z",
                "updatedAt": "2026-12-14T12:00:00Z",
                "artist": "Metal Act",
                "album": "Noise",
                "albumArtist": "Metal Act",
                "genre": "Death Metal",
                "genres": [{"id": "g3", "name": "Death Metal"}],
                "rating": 5,
                "duration": 210.0,
                "starred": true,
                "playCount": 0
            }
        ])
        .to_string();
        stub.answer("/api/song", &[&native_body]);
        stub.header("/api/song", "X-Total-Count", "3");

        // Create a custom mix that requires BOTH multi-genre tag matching AND added_within_days
        // with NewestAddedFirst sorting.
        let mix_req = UpsertContextualMixRequest {
            slug: "recent_piano_jazz".into(),
            kind: ContextualMixKind::Moment,
            custom_name: Some("Recent Piano Jazz".into()),
            custom_description: None,
            global: false,
            enabled: Some(true),
            theme_tags: vec!["late night piano".into(), "jazz".into()],
            international_queries: vec![],
            calendar_window: None,
            hour_window: None,
            days_of_week: vec![],
            weather_conditions: vec![],
            always_surfaced: true,
            countries: vec![],
            owned_ratio: 1.0,
            default_local_ratio: None,
            exclude_from_core_taste: false,
            offline_priority: false,
            target_tracks: 10,
            sync_to_navidrome: false,
            selection_rules: Some(MixSelectionRules {
                added_within_days: Some(30),
                sort_order: MixSortOrder::NewestAddedFirst,
                strict_match: true,
                ..MixSelectionRules::default()
            }),
        };
        upsert_mix_definition_in(&db, &ctx, mix_req).await.unwrap();

        let now = Utc.with_ymd_and_hms(2026, 12, 15, 19, 0, 0).unwrap();
        let playlist = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "recent_piano_jazz",
            true,
            now,
        )
        .await
        .unwrap();

        // Only nd-recent-jazz matches BOTH genre ("Jazz" / "Late Night Piano") AND createdAt within 30 days.
        // nd-old-jazz has recent updatedAt (2026-12-14) but old createdAt (2024-01-10) -> must be excluded.
        // nd-recent-metal has recent createdAt but wrong genre -> must be excluded.
        assert_eq!(playlist.tracks.len(), 1);
        assert_eq!(playlist.tracks[0].song_id, "nd-recent-jazz");

        // Verify /api/song was used directly with zero fallback to Subsonic search3.
        let asked = stub.asked();
        assert!(asked.iter().any(|p| p == "/api/song"), "asked={asked:?}");
        assert!(
            !asked.iter().any(|p| p.contains("search3")),
            "unexpected search3 fallback: {asked:?}"
        );

        // Also verify fetch_all_songs_native directly preserves genre, genres, and createdAt.
        let fetched = crate::core::catalog::fetch_all_songs_native(&stub.client())
            .await
            .unwrap();
        let waltz = fetched.iter().find(|s| s.id == "nd-recent-jazz").unwrap();
        assert_eq!(waltz.genre.as_deref(), Some("Jazz"));
        let all_genres: Vec<&str> = waltz.all_genres().collect();
        assert!(all_genres.contains(&"Jazz"));
        assert!(all_genres.contains(&"Late Night Piano"));
        assert_eq!(waltz.created.as_deref(), Some("2026-12-12T10:00:00+00:00"));
    }

    #[tokio::test]
    async fn owned_album_named_discovery_is_not_staged_and_does_not_break_report_real_path_false() {
        let owned_path = "Daft Punk/Discovery/01 One More Time.flac";
        assert!(!is_staged_discovery_path(owned_path));
        assert_eq!(discovery_suffix(owned_path), None);
        assert_eq!(
            discovery_suffix("Daft Punk/Discovery/Disc 1/01 One More Time.flac"),
            None
        );
        assert_eq!(
            discovery_suffix("/music/alice/Discovery/Balanced/01.flac"),
            Some("Discovery/Balanced/01.flac")
        );
        assert_eq!(
            discovery_suffix("/music/Discovery/Disc 1/Discovery/Balanced/01.flac"),
            Some("Discovery/Balanced/01.flac")
        );

        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");

        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-pending-1', NULL, 'Midnight Echo', 'Solar Flare', 'Echoes', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        // Simulate Navidrome with ReportRealPath=false: synthetic `{Artist}/{Album}/{Title}` paths,
        // including an owned album literally named `Discovery`.
        let library = vec![
            SubsonicSong {
                id: "nd-daft-1".into(),
                title: "One More Time".into(),
                artist: Some("Daft Punk".into()),
                album: Some("Discovery".into()),
                album_id: None,
                genre: Some("French House".into()),
                genres: vec![SubsonicNamedGenre {
                    name: "French House".into(),
                }],
                duration: Some(320),
                user_rating: Some(5),
                play_count: Some(14),
                created: Some("2026-12-10T10:00:00Z".into()),
                played: None,
                starred: None,
                music_brainz_id: None,
                suffix: Some("flac".into()),
                content_type: None,
                bit_rate: None,
                size: None,
                year: Some(2001),
                track: Some(1),
                path: Some(owned_path.into()),
                native_library: None,
                replay_gain: None,
            },
            SubsonicSong {
                id: "nd-pending-1".into(),
                title: "Midnight Echo".into(),
                artist: Some("Solar Flare".into()),
                album: Some("Echoes".into()),
                album_id: None,
                genre: Some("Electronic".into()),
                genres: vec![],
                duration: Some(210),
                user_rating: None,
                play_count: None,
                created: Some("2026-12-10T10:00:00Z".into()),
                played: None,
                starred: None,
                music_brainz_id: None,
                suffix: Some("flac".into()),
                content_type: None,
                bit_rate: None,
                size: None,
                year: Some(2025),
                track: Some(1),
                path: Some("Solar Flare/Echoes/Midnight Echo.flac".into()),
                native_library: None,
                replay_gain: None,
            },
        ];

        // 1. ReportRealPath=false fallback reconciliation must still reconcile dt-pending-1.
        let mut tracks = DiscoveryTrackRow::pending_for_user_in(&db, "alice")
            .await
            .unwrap();
        let reconciled = reconcile_discovery_song_ids_in(&db, &library, None, &mut tracks).await;
        assert_eq!(
            reconciled, 1,
            "owned Daft Punk/Discovery album must not disable ReportRealPath=false fallback"
        );
        assert_eq!(tracks[0].song_id.as_deref(), Some("nd-pending-1"));

        // 2. Contextual mix must treat Daft Punk/Discovery/01 One More Time.flac as an owned song.
        let mix_req = UpsertContextualMixRequest {
            slug: "french_house_owned".into(),
            kind: ContextualMixKind::Moment,
            custom_name: Some("French House Owned".into()),
            custom_description: None,
            global: false,
            enabled: Some(true),
            theme_tags: vec!["french house".into()],
            international_queries: vec![],
            calendar_window: None,
            hour_window: None,
            days_of_week: vec![],
            weather_conditions: vec![],
            always_surfaced: true,
            countries: vec![],
            owned_ratio: 1.0,
            default_local_ratio: None,
            exclude_from_core_taste: false,
            offline_priority: false,
            target_tracks: 10,
            sync_to_navidrome: false,
            selection_rules: Some(MixSelectionRules {
                strict_match: true,
                ..MixSelectionRules::default()
            }),
        };
        upsert_mix_definition_in(&db, &ctx, mix_req).await.unwrap();

        let stub = NavidromeStub::start();
        let native_songs = serde_json::json!([
            {
                "id": "nd-daft-1",
                "path": owned_path,
                "title": "One More Time",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-12-10T10:00:00Z",
                "createdAt": "2026-12-10T10:00:00Z",
                "artist": "Daft Punk",
                "album": "Discovery",
                "albumArtist": "Daft Punk",
                "genre": "French House",
                "genres": [{"id": "g-fh", "name": "French House"}],
                "playCount": 14,
                "rating": 5,
                "starred": false,
                "duration": 320.0,
                "suffix": "flac"
            }
        ]);
        stub.answer("/api/song", &[&native_songs.to_string()]);
        stub.header("/api/song", "X-Total-Count", "1");

        let now = Utc.with_ymd_and_hms(2026, 12, 15, 19, 0, 0).unwrap();
        let playlist = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "french_house_owned",
            true,
            now,
        )
        .await
        .unwrap();

        assert_eq!(playlist.tracks.len(), 1);
        assert_eq!(playlist.tracks[0].song_id, "nd-daft-1");
        assert!(playlist.tracks[0].owned);
    }

    #[tokio::test]
    async fn disabling_seasonal_mixes_hides_and_skips_seasonal_packs_while_keeping_moments_and_rolling()
    {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        UserSettings::upsert_in(
            &db,
            "alice",
            crate::models::user_settings::UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let dec = Utc.with_ymd_and_hms(2026, 12, 15, 19, 0, 0).unwrap();

        // Seed a pending seasonal track and an existing Navidrome smart playlist id.
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, culture_bucket, pack_slug) \
             VALUES ('dt-seas-off-1', 'nd-seas-off-1', 'Snowfall', 'Nordic Act', 'Winter', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/01.flac', ?, \
                     'Seasonal:winter_holiday', 'Pending', 1, 'local', 'winter_holiday')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "winter_holiday",
            Some("sp-winter-off"),
            Some("2027-01-05"),
        )
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        let native_songs = serde_json::json!([
            {
                "id": "nd-seas-off-1",
                "path": "alice/Discovery/Seasonal/winter_holiday/01.flac",
                "title": "Snowfall",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-12-10T10:00:00Z",
                "createdAt": "2026-12-10T10:00:00Z",
                "artist": "Nordic Act",
                "album": "Winter",
                "albumArtist": "Nordic Act",
                "genre": "Holiday",
                "genres": [{"id": "g-hol", "name": "Holiday"}],
                "playCount": 1,
                "rating": 0,
                "starred": false,
                "duration": 210.0,
                "suffix": "flac"
            }
        ]);
        stub.answer("/api/song", &[&native_songs.to_string()]);
        stub.header("/api/song", "X-Total-Count", "1");

        // While enabled (default), winter_holiday is active and surfaced.
        let (_, active_before) = list_calendar_active_seasonal_defs_in(&db, "alice", dec)
            .await
            .unwrap();
        assert!(active_before.iter().any(|(d, _)| d.slug == "winter_holiday"));

        let mixes_before = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            dec,
            Some(19),
            Some(2),
            None,
        )
        .await
        .unwrap();
        assert!(mixes_before
            .iter()
            .any(|m| m.kind == ContextualMixKind::Seasonal && m.slug == "winter_holiday"));

        // Disable Seasonal Mixes via user_settings.
        UserSettings::upsert_in(
            &db,
            "alice",
            crate::models::user_settings::UpdateUserSettings {
                discovery_seasonal_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // 1. Calendar-active seasonal defs list is empty (blocks generation and ASAP check).
        let (_, active_after) = list_calendar_active_seasonal_defs_in(&db, "alice", dec)
            .await
            .unwrap();
        assert!(active_after.is_empty());

        // 2. Active contextual mixes omit seasonal packs, while still serving Moment and Rolling mixes.
        let mixes_after = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            dec,
            Some(19),
            Some(2),
            None,
        )
        .await
        .unwrap();
        assert!(!mixes_after
            .iter()
            .any(|m| m.kind == ContextualMixKind::Seasonal));
        assert!(mixes_after
            .iter()
            .any(|m| m.kind == ContextualMixKind::Moment));
        assert!(mixes_after
            .iter()
            .any(|m| m.kind == ContextualMixKind::Rolling));

        // 3. Direct playlist resolve and steering for seasonal slugs return seasonal_disabled.
        let resolve_err = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "winter_holiday",
            false,
            dec,
        )
        .await
        .unwrap_err();
        assert_eq!(resolve_err.message, "Seasonal mixes are disabled");

        let steer_err = steer_seasonal_pack_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "winter_holiday",
            CultureSteering::MoreLocal,
            dec,
        )
        .await
        .unwrap_err();
        assert_eq!(steer_err.message, "Seasonal mixes are disabled");

        // 4. Reconcile cleans up lingering seasonal smart playlists even when pending tracks remain.
        let place = NavidromePlace {
            library_id: 1,
            path: "alice/Discovery".to_string(),
        };
        stub.answer_when("/api/playlist/sp-winter-off", "", 200, r#"{}"#);
        let reconciled = reconcile_seasonal_playlists_in(&db, &stub.client(), "alice", &place, dec)
            .await
            .unwrap();
        assert!(reconciled.is_empty());
        let state = ContextualMixStateRow::get_in(&db, "alice", "winter_holiday")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(state.navidrome_playlist_id, None);

        // 5. Re-enabling brings the seasonal mix right back in active contextual mixes.
        UserSettings::upsert_in(
            &db,
            "alice",
            crate::models::user_settings::UpdateUserSettings {
                discovery_seasonal_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let mixes_reenabled = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            dec,
            Some(19),
            Some(2),
            None,
        )
        .await
        .unwrap();
        assert!(mixes_reenabled
            .iter()
            .any(|m| m.kind == ContextualMixKind::Seasonal && m.slug == "winter_holiday"));
    }

    #[test]
    fn mix_clock_preserves_legacy_local_time_and_validates_offset() {
        let now = Utc.with_ymd_and_hms(2026, 12, 7, 5, 20, 0).unwrap();
        let legacy = mix_clock(now, Some(23), Some(7), None).unwrap();
        assert_eq!((legacy.hour, legacy.minute, legacy.weekday), (23, 20, 7));
        let local = mix_clock(now, Some(23), Some(7), Some(330)).unwrap();
        assert_eq!((local.hour, local.minute, local.weekday), (10, 50, 1));
        assert!(mix_clock(now, None, None, Some(-721)).is_err());
        assert!(mix_clock(now, None, None, Some(841)).is_err());
    }

    #[test]
    fn compute_mixes_valid_until_hits_exact_hour_midnight_weather_and_clamps() {
        use chrono::TimeZone;

        let settings = UserSettings::defaults("alice");
        let empty_states = HashMap::new();
        let utc = |now| mix_clock(now, None, None, None).unwrap();
        let make_moment = |slug: &str, hour_window: Option<HourWindow>, days: Vec<u8>, weather: Vec<WeatherCondition>| {
            ContextualMixDefinition {
                slug: slug.into(),
                owner_user_id: None,
                kind: ContextualMixKind::Moment,
                i18n_key: format!("mix.moment.{slug}"),
                custom_name: None,
                custom_description: None,
                built_in: true,
                enabled: true,
                theme_tags: vec![],
                international_queries: vec![],
                calendar_window: None,
                hour_window,
                days_of_week: days,
                weather_conditions: weather,
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 20,
                sync_to_navidrome: false,
                selection_rules: None,
            }
        };

        // 1. Exact hour boundary: at 17:42:00 with an 18..=21 window, valid_until is 18:00:00.
        let now = Utc.with_ymd_and_hms(2026, 12, 7, 17, 42, 0).unwrap();
        let defs = vec![make_moment(
            "evening",
            Some(HourWindow::new(18, 21)),
            vec![],
            vec![],
        )];
        let expected_18 = Utc.with_ymd_and_hms(2026, 12, 7, 18, 0, 0).unwrap().timestamp_millis();
        assert_eq!(
            compute_mixes_valid_until_unix_ms(&defs, &empty_states, &settings, None, now, utc(now), None),
            expected_18
        );

        // 2. Inclusive end_hour exit: at 21:15:00 with 18..=21, expires at 22:00:00.
        let now_2115 = Utc.with_ymd_and_hms(2026, 12, 7, 21, 15, 0).unwrap();
        let expected_22 = Utc.with_ymd_and_hms(2026, 12, 7, 22, 0, 0).unwrap().timestamp_millis();
        assert_eq!(
            compute_mixes_valid_until_unix_ms(&defs, &empty_states, &settings, None, now_2115, utc(now_2115), None),
            expected_22
        );

        // 3. UTC midnight wins when closer than any hour window (23:30 with no scheduled mixes).
        let now_2330 = Utc.with_ymd_and_hms(2026, 12, 7, 23, 30, 0).unwrap();
        let expected_midnight = Utc.with_ymd_and_hms(2026, 12, 8, 0, 0, 0).unwrap().timestamp_millis();
        assert_eq!(
            compute_mixes_valid_until_unix_ms(&[], &empty_states, &settings, None, now_2330, utc(now_2330), None),
            expected_midnight
        );

        // 4. Weather TTL wins when earlier than hour window & midnight.
        let weather_defs = vec![
            make_moment("evening", Some(HourWindow::new(18, 21)), vec![], vec![]),
            make_moment("rainy", None, vec![], vec![WeatherCondition::Rainy]),
        ];
        let now_1400 = Utc.with_ymd_and_hms(2026, 12, 7, 14, 0, 0).unwrap();
        let weather_exp = now_1400.timestamp_millis() + 18 * 60 * 1_000;
        assert_eq!(
            compute_mixes_valid_until_unix_ms(
                &weather_defs,
                &empty_states,
                &settings,
                None,
                now_1400,
                utc(now_1400),
                Some(weather_exp),
            ),
            weather_exp
        );

        // 5. Lower clamp to 60s when boundary is 15s away.
        let now_175945 = Utc.with_ymd_and_hms(2026, 12, 7, 17, 59, 45).unwrap();
        assert_eq!(
            compute_mixes_valid_until_unix_ms(&defs, &empty_states, &settings, None, now_175945, utc(now_175945), None),
            now_175945.timestamp_millis() + MIN_MIX_VALIDITY_MS
        );

        // 6. Upper clamp to 6h when next boundary (midnight) is > 6h away.
        let now_0800 = Utc.with_ymd_and_hms(2026, 12, 7, 8, 0, 0).unwrap();
        assert_eq!(
            compute_mixes_valid_until_unix_ms(&[], &empty_states, &settings, None, now_0800, utc(now_0800), None),
            now_0800.timestamp_millis() + MAX_MIX_VALIDITY_MS
        );

        // 7. Out-of-season calendar definition with an hour window does not pull boundary early.
        let mut summer_only = make_moment("summer_eve", Some(HourWindow::new(18, 21)), vec![], vec![]);
        summer_only.calendar_window = Some(CalendarWindow {
            start_month: 6,
            start_day: 1,
            end_month: 8,
            end_day: 31,
            cleanup_grace_days: 7,
        });
        assert_eq!(
            compute_mixes_valid_until_unix_ms(
                &[summer_only],
                &empty_states,
                &settings,
                None,
                now,
                utc(now),
                None,
            ),
            now.timestamp_millis() + MAX_MIX_VALIDITY_MS
        );

        // 8. Transient weather lookup failure (`None`) caps to 5-min negative TTL retry.
        assert_eq!(
            compute_mixes_valid_until_unix_ms(
                &weather_defs,
                &empty_states,
                &settings,
                None,
                now_1400,
                utc(now_1400),
                None,
            ),
            now_1400.timestamp_millis() + WEATHER_NEGATIVE_RETRY_MS
        );

        // 9. Both Indian and Nepalese local time are 10:50 here. No weather TTL intervenes.
        let lunch = make_moment("lunch", Some(HourWindow::new(11, 14)), vec![], vec![]);
        for (offset, minute) in [(330, 20), (345, 5)] {
            let now = Utc.with_ymd_and_hms(2026, 12, 7, 5, minute, 0).unwrap();
            let clock = mix_clock(now, None, None, Some(offset)).unwrap();
            assert_eq!(
                compute_mixes_valid_until_unix_ms(
                    std::slice::from_ref(&lunch),
                    &empty_states,
                    &settings,
                    None,
                    now,
                    clock,
                    None,
                ),
                now.timestamp_millis() + 10 * 60_000
            );
        }

        // 10. UTC-03:30 is still Sunday at 03:20 UTC on Monday.
        let now = Utc.with_ymd_and_hms(2026, 12, 7, 3, 20, 0).unwrap();
        let clock = mix_clock(now, None, None, Some(-210)).unwrap();
        assert_eq!((clock.hour, clock.minute, clock.weekday), (23, 50, 7));
        assert_eq!(
            compute_mixes_valid_until_unix_ms(
                &[make_moment("monday", None, vec![1], vec![])],
                &empty_states,
                &settings,
                None,
                now,
                clock,
                None,
            ),
            now.timestamp_millis() + 10 * 60_000
        );
    }

    #[tokio::test]
    async fn rolling_and_seasonal_preparation_state_and_discovery_enabled_gating() {
        use shared::navidrome::{
            DiscoveryProgress, GenerationStatus, ProfilePhase, ProfileProgress,
        };
        use shared::recommendation::MixPreparationState;

        let db = test_db::migrated().await;
        let user = "prep-state-user";
        let folder_id = folder_of(&db, user).await;
        let ctx = test_ctx(user);
        let dec = Utc.with_ymd_and_hms(2026, 12, 15, 14, 0, 0).unwrap();

        let fresh = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(14),
            Some(2),
            None,
        )
        .await
        .unwrap();
        let rolling: Vec<_> = fresh
            .iter()
            .filter(|m| m.kind == ContextualMixKind::Rolling)
            .collect();
        assert_eq!(rolling.len(), 3);
        for mix in rolling {
            assert_eq!(mix.custom_name, None);
            assert_eq!(mix.preparation_state, Some(MixPreparationState::Pending));
            assert_eq!(mix.preparation_phase, None);
            assert_eq!((mix.track_count, mix.target_tracks), (0, 10));
        }

        UserSettings::upsert_in(
            &db,
            user,
            crate::models::user_settings::UpdateUserSettings {
                discovery_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let disabled_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(14),
            Some(2),
            None,
        )
        .await
        .unwrap();
        assert!(
            !disabled_mixes
                .iter()
                .any(|m| m.kind == ContextualMixKind::Rolling),
            "rolling mixes must be omitted when discovery_enabled is false"
        );

        // 2. Enable discovery on Conservative + Balanced; seed 1 playable track in Balanced only.
        UserSettings::upsert_in(
            &db,
            user,
            crate::models::user_settings::UpdateUserSettings {
                discovery_enabled: Some(true),
                discovery_profiles: Some("Conservative,Balanced".into()),
                discovery_playlist_name: Some(
                    r#"{"Conservative":"Sunday Morning","Balanced":"Fresh Picks","Adventurous":"Deep Cuts"}"#.into(),
                ),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, pack_slug) \
             VALUES ('dt-prep-bal', 'nd-prep-bal', 'Ready Gem', 'Indie Act', 'LP', \
                     '/music/prep-state-user/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending', NULL)",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        // Idle: 0-track Conservative -> Pending (phase None); 1-track Balanced -> ready (None).
        let idle_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(14),
            Some(2),
            None,
        )
        .await
        .unwrap();
        let cons_idle = idle_mixes.iter().find(|m| m.slug == "conservative").unwrap();
        assert_eq!(cons_idle.custom_name.as_deref(), Some("Sunday Morning"));
        assert_eq!(cons_idle.track_count, 0);
        assert_eq!(cons_idle.preparation_state, Some(MixPreparationState::Pending));
        assert_eq!(cons_idle.preparation_phase, None);
        let bal_idle = idle_mixes.iter().find(|m| m.slug == "balanced").unwrap();
        assert_eq!(bal_idle.custom_name, None);
        assert_eq!(bal_idle.track_count, 1);
        assert_eq!(bal_idle.preparation_state, None);
        assert_eq!(bal_idle.preparation_phase, None);

        // Resolve also reports Pending on empty enabled rolling profile.
        let cons_pl = resolve_contextual_mix_playlist_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "conservative",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(
            cons_pl.summary.preparation_state,
            Some(MixPreparationState::Pending)
        );
        assert_eq!(cons_pl.summary.preparation_phase, None);
        assert_eq!(cons_pl.summary.custom_name, cons_idle.custom_name);

        // 3. Active DISCOVERY_PROGRESS: Conservative Downloading 3/10, Balanced Done,
        //    Winter Holiday seasonal pack SearchingSoulseek (even with 0 staged tracks).
        let winter_def = ContextualMixDefinitionRow::get_visible_by_slug_in(
            &db,
            user,
            "winter_holiday",
        )
        .await
        .unwrap()
        .unwrap();
        let winter_label = seasonal_progress_label(&winter_def);

        {
            let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
            map.insert(
                user.to_string(),
                DiscoveryProgress {
                    status: GenerationStatus::Running,
                    profiles: vec![
                        ProfileProgress {
                            profile: "Conservative".into(),
                            phase: ProfilePhase::Downloading,
                            current: 3,
                            total: 10,
                        },
                        ProfileProgress {
                            profile: "Balanced".into(),
                            phase: ProfilePhase::Done,
                            current: 1,
                            total: 1,
                        },
                        ProfileProgress {
                            profile: winter_label.clone(),
                            phase: ProfilePhase::SearchingSoulseek,
                            current: 0,
                            total: 25,
                        },
                    ],
                    started_at: Some(dec.to_rfc3339()),
                    ..Default::default()
                },
            );
        }

        let active_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(14),
            Some(2),
            None,
        )
        .await
        .unwrap();

        let cons_active = active_mixes
            .iter()
            .find(|m| m.slug == "conservative")
            .unwrap();
        assert_eq!(
            cons_active.preparation_state,
            Some(MixPreparationState::Preparing)
        );
        assert_eq!(
            cons_active.preparation_phase,
            Some(ProfilePhase::Downloading)
        );
        assert_eq!(cons_active.preparation_current, Some(3));
        assert_eq!(cons_active.preparation_total, Some(10));

        // Balanced is Done and has tracks -> preparation_state cleared immediately.
        let bal_active = active_mixes.iter().find(|m| m.slug == "balanced").unwrap();
        assert_eq!(bal_active.preparation_state, None);
        assert_eq!(bal_active.preparation_phase, None);

        // Winter Holiday has 0 tracks yet, but is surfaced because it is actively Preparing.
        let winter_active = active_mixes
            .iter()
            .find(|m| m.slug == "winter_holiday")
            .expect("actively preparing seasonal mix must be surfaced even at 0 tracks");
        assert_eq!(
            winter_active.preparation_state,
            Some(MixPreparationState::Preparing)
        );
        assert_eq!(
            winter_active.preparation_phase,
            Some(ProfilePhase::SearchingSoulseek)
        );
        assert_eq!(winter_active.preparation_current, Some(0));
        assert_eq!(winter_active.preparation_total, Some(25));

        let winter_pl = resolve_contextual_mix_playlist_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "winter_holiday",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(
            winter_pl.summary.preparation_state,
            Some(MixPreparationState::Preparing)
        );
        assert_eq!(
            winter_pl.summary.preparation_phase,
            Some(ProfilePhase::SearchingSoulseek)
        );

        // 4. Waiting phase in Running progress maps to Pending / Waiting.
        {
            let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
            if let Some(p) = map.get_mut(user) {
                p.profiles[0].phase = ProfilePhase::Waiting;
            }
        }
        let waiting_mixes = list_active_contextual_mixes_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            dec,
            Some(14),
            Some(2),
            None,
        )
        .await
        .unwrap();
        let cons_waiting = waiting_mixes
            .iter()
            .find(|m| m.slug == "conservative")
            .unwrap();
        assert_eq!(
            cons_waiting.preparation_state,
            Some(MixPreparationState::Pending)
        );
        assert_eq!(cons_waiting.preparation_phase, Some(ProfilePhase::Waiting));

        // Clean up global progress entry for this test user.
        crate::globals::DISCOVERY_PROGRESS
            .write()
            .await
            .remove(user);
    }

    #[tokio::test]
    async fn disabled_rolling_profile_playlist_never_reports_pending_preparation() {
        use crate::models::user_settings::UpdateUserSettings;
        use shared::navidrome::{DiscoveryProgress, GenerationStatus, ProfilePhase, ProfileProgress};
        use shared::recommendation::MixPreparationState;

        let db = test_db::migrated().await;
        let uid = format!("test-disabled-rolling-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);

        UserSettings::upsert_in(
            &db,
            &uid,
            UpdateUserSettings {
                discovery_enabled: Some(true),
                discovery_profiles: Some("Balanced".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let dec = Utc.with_ymd_and_hms(2026, 12, 15, 14, 0, 0).unwrap();

        // Conservative is disabled and has 0 tracks -> must NOT report Pending.
        let disabled_pl = resolve_contextual_mix_playlist_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "conservative",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(disabled_pl.summary.track_count, 0);
        assert_eq!(disabled_pl.summary.preparation_state, None);
        assert_eq!(disabled_pl.summary.preparation_phase, None);

        // Balanced is enabled and has 0 tracks -> still reports Pending.
        let enabled_pl = resolve_contextual_mix_playlist_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "balanced",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(enabled_pl.summary.track_count, 0);
        assert_eq!(
            enabled_pl.summary.preparation_state,
            Some(MixPreparationState::Pending)
        );

        // Even if stale DISCOVERY_PROGRESS mentions Conservative, a disabled profile stays None.
        {
            let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
            map.insert(
                uid.clone(),
                DiscoveryProgress {
                    status: GenerationStatus::Running,
                    profiles: vec![ProfileProgress {
                        profile: "Conservative".into(),
                        phase: ProfilePhase::Downloading,
                        current: 2,
                        total: 10,
                    }],
                    started_at: Some(dec.to_rfc3339()),
                    ..Default::default()
                },
            );
        }
        let still_disabled_pl = resolve_contextual_mix_playlist_in(
            &db,
            &NoNavidrome,
            None,
            &ctx,
            "conservative",
            false,
            dec,
        )
        .await
        .unwrap();
        assert_eq!(still_disabled_pl.summary.preparation_state, None);
        assert_eq!(still_disabled_pl.summary.preparation_phase, None);

        crate::globals::DISCOVERY_PROGRESS
            .write()
            .await
            .remove(&uid);
    }

    #[tokio::test]
    async fn mix_plan_cache_low_rated_pending_and_recently_deleted_stay_consistent() {
        let db = test_db::migrated().await;
        let uid = format!("mix-cache-{}", uuid::Uuid::new_v4());
        let folder_id = folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);
        UserSettings::upsert_in(
            &db,
            &uid,
            crate::UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        let songs = serde_json::json!([
            {
                "id": "own-1",
                "path": "user/Artist One/Album/01.flac",
                "title": "Good Owned",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-07-01T10:00:00Z",
                "artist": "Artist One",
                "album": "Album",
                "albumArtist": "Artist One",
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 5,
                "duration": 200.0,
                "starred": true,
                "playCount": 10
            },
            {
                "id": "own-del",
                "path": "user/Artist Two/Album/02.flac",
                "title": "Soon Deleted",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-07-01T10:00:00Z",
                "artist": "Artist Two",
                "album": "Album",
                "albumArtist": "Artist Two",
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 5,
                "duration": 210.0,
                "starred": true,
                "playCount": 9
            },
            {
                "id": "pend-good",
                "path": format!("{uid}/Discovery/Balanced/Fresh Good/01.flac"),
                "title": "Fresh Good",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-07-01T10:00:00Z",
                "artist": "Fresh Good",
                "album": "EP",
                "albumArtist": "Fresh Good",
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 0,
                "duration": 180.0,
                "starred": false,
                "playCount": 0
            },
            {
                "id": "pend-2star",
                "path": format!("{uid}/Discovery/Balanced/Fresh Disliked/01.flac"),
                "title": "Fresh Two Star",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-07-01T10:00:00Z",
                "artist": "Fresh Disliked",
                "album": "EP",
                "albumArtist": "Fresh Disliked",
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 2,
                "duration": 180.0,
                "starred": false,
                "playCount": 0
            },
            {
                "id": "pend-1star-db",
                "path": format!("{uid}/Discovery/Balanced/Fresh One Star/01.flac"),
                "title": "Fresh One Star",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-07-01T10:00:00Z",
                "artist": "Fresh One Star",
                "album": "EP",
                "albumArtist": "Fresh One Star",
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 0,
                "duration": 180.0,
                "starred": false,
                "playCount": 0
            }
        ]);
        stub.answer("/api/song", &[&songs.to_string()]);
        stub.header("/api/song", "X-Total-Count", "5");

        for (id, sid, artist, title, rating) in [
            ("dt-good", "pend-good", "Fresh Good", "Fresh Good", None::<i32>),
            ("dt-2s", "pend-2star", "Fresh Disliked", "Fresh Two Star", None),
            ("dt-1s", "pend-1star-db", "Fresh One Star", "Fresh One Star", Some(1)),
        ] {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                 (id, folder_id, profile, artist, title, album, path, song_id, status, rating) \
                 VALUES (?, ?, 'Balanced', ?, ?, 'EP', ?, ?, 'Pending', ?)",
            )
            .bind(id)
            .bind(&folder_id)
            .bind(artist)
            .bind(title)
            .bind(format!("/music/{uid}/Discovery/Balanced/{artist}/01.flac"))
            .bind(sid)
            .bind(rating)
            .execute(&db)
            .await
            .unwrap();
        }

        // March 7 lies between Carnival (ends Mar 5) and Celtic Spring (starts Mar 10), so zero
        // seasonal packs are active and bootstrap must skip Navidrome `/api/song` completely.
        let quiet_day = Utc.with_ymd_and_hms(2026, 3, 7, 10, 0, 0).unwrap();

        let seasonal_packs = list_active_seasonal_packs_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            quiet_day,
        )
        .await
        .unwrap();
        assert!(seasonal_packs.is_empty());
        assert_eq!(
            stub.asked().iter().filter(|p| p.as_str() == "/api/song").count(),
            0,
            "bootstrap seasonal check outside seasonal windows should skip /api/song"
        );

        // Listing active mixes fetches /api/song once and populates MixPlanCache.
        let summaries = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            quiet_day,
            Some(10),
            Some(6),
            None,
        )
        .await
        .unwrap();
        // Verify all three entries resolved before checking the rating filter.
        let pending = DiscoveryTrackRow::pending_for_user_in(&db, &uid)
            .await
            .unwrap();
        assert_eq!(pending.len(), 3);
        assert!(pending.iter().all(|track| track.song_id.is_some()));
        let drive_summary = summaries.iter().find(|m| m.slug == "drive").unwrap();
        let balanced_summary = summaries.iter().find(|m| m.slug == "balanced").unwrap();
        assert_eq!(
            balanced_summary.track_count, 1,
            "1-star DB and 2-star Navidrome pending tracks must be excluded from Rolling mix"
        );

        // Resolving both mixes immediately hits the cache with exact parity and zero extra fetches.
        let drive_pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "drive",
            false,
            quiet_day,
        )
        .await
        .unwrap();
        assert_eq!(drive_pl.tracks.len() as u32, drive_summary.track_count);
        assert!(drive_pl.tracks.iter().any(|t| t.song_id == "pend-good"));
        assert!(!drive_pl.tracks.iter().any(|t| t.song_id == "pend-2star"));
        assert!(!drive_pl.tracks.iter().any(|t| t.song_id == "pend-1star-db"));

        let balanced_pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "balanced",
            false,
            quiet_day,
        )
        .await
        .unwrap();
        assert_eq!(balanced_pl.tracks.len(), 1);
        assert_eq!(balanced_pl.tracks[0].song_id, "pend-good");
        assert_eq!(
            stub.asked().iter().filter(|p| p.as_str() == "/api/song").count(),
            1
        );

        // Recording a recently deleted song immediately invalidates caches and excludes it from
        // Drive Mix even while Navidrome's `/api/song` still serves the stale row during scan lag.
        crate::core::catalog::record_recently_deleted_songs(&uid, &["own-del".into()]);
        let drive_after_del = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            Some(Path::new("/music")),
            &ctx,
            "drive",
            false,
            quiet_day,
        )
        .await
        .unwrap();
        assert!(!drive_after_del.tracks.iter().any(|t| t.song_id == "own-del"));
        assert!(drive_after_del.tracks.iter().any(|t| t.song_id == "own-1"));
        crate::core::catalog::clear_recently_deleted_songs(&uid, &[]);
    }

    #[tokio::test]
    async fn adaptive_forgotten_gems_adapts_for_builtin_and_preserves_custom_rules() {
        let db = test_db::migrated().await;
        let uid = format!("fg-user-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);
        let now = Utc::now();

        // Build a Nana-like library: unrated/unstarred, median positive plays = 3, dp_p75 ~ 102d,
        // with 5 tracks played 3-4 times 110 days ago and 1 classic track played 6 times 220d ago.
        let mut songs_json = Vec::new();
        for i in 0..15 {
            let age_days = if i < 5 {
                20
            } else if i < 10 {
                55
            } else {
                98
            };
            let play_date = (now - chrono::Duration::days(age_days)).to_rfc3339();
            songs_json.push(serde_json::json!({
                "id": format!("fg-recent-{i}"),
                "path": format!("{uid}/Recent {i}/Album/01.flac"),
                "title": format!("Recent Track {i}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": (now - chrono::Duration::days(300)).to_rfc3339(),
                "updatedAt": (now - chrono::Duration::days(300)).to_rfc3339(),
                "artist": format!("Recent Artist {i}"),
                "album": format!("Recent LP {i}"),
                "albumArtist": format!("Recent Artist {i}"),
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 0,
                "duration": 200.0,
                "starred": false,
                "playCount": 3,
                "playDate": play_date
            }));
        }
        for i in 0..5 {
            let play_date = (now - chrono::Duration::days(110)).to_rfc3339();
            songs_json.push(serde_json::json!({
                "id": format!("fg-nana-{i}"),
                "path": format!("{uid}/Nana {i}/Album/01.flac"),
                "title": format!("Nana Gem {i}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": (now - chrono::Duration::days(300)).to_rfc3339(),
                "updatedAt": (now - chrono::Duration::days(300)).to_rfc3339(),
                "artist": format!("Nana Artist {i}"),
                "album": format!("Nana LP {i}"),
                "albumArtist": format!("Nana Artist {i}"),
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 0,
                "duration": 210.0,
                "starred": false,
                "playCount": if i % 2 == 0 { 3 } else { 4 },
                "playDate": play_date
            }));
        }
        songs_json.push(serde_json::json!({
            "id": "fg-classic",
            "path": format!("{uid}/Classic/Album/01.flac"),
            "title": "Deep Classic",
            "size": 1000,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "createdAt": (now - chrono::Duration::days(400)).to_rfc3339(),
            "updatedAt": (now - chrono::Duration::days(400)).to_rfc3339(),
            "artist": "Classic Artist",
            "album": "Classic LP",
            "albumArtist": "Classic Artist",
            "genre": "Indie",
            "genres": [{"id": "g1", "name": "Indie"}],
            "rating": 0,
            "duration": 220.0,
            "starred": false,
            "playCount": 6,
            "playDate": (now - chrono::Duration::days(220)).to_rfc3339()
        }));

        let stub = NavidromeStub::start();
        let total = songs_json.len().to_string();
        stub.answer("/api/song", &[&serde_json::Value::Array(songs_json).to_string()]);
        stub.header("/api/song", "X-Total-Count", &total);

        // Built-in forgotten_gems adapts (fg_p_min ~ 2, fg_d_min ~ 102-110d) and includes the
        // 110d/3-4 play tracks alongside the 220d classic while excluding <= 98d tracks.
        let builtin_pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "forgotten_gems",
            false,
            now,
        )
        .await
        .unwrap();
        let builtin_ids: HashSet<&str> = builtin_pl.tracks.iter().map(|t| t.song_id.as_str()).collect();
        for i in 0..5 {
            assert!(
                builtin_ids.contains(format!("fg-nana-{i}").as_str()),
                "adaptive built-in forgotten_gems must include fg-nana-{i}; got {builtin_ids:?}"
            );
        }
        assert!(builtin_ids.contains("fg-classic"));
        assert!(!builtin_ids.iter().any(|id| id.starts_with("fg-recent-")));

        // Custom mix with explicit min_play_count=5, not_played_days=180 must NOT adapt.
        upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "strict_old_faves".into(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Strict Old Faves".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec![],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 25,
                sync_to_navidrome: false,
                selection_rules: Some(MixSelectionRules {
                    min_rating: Some(4),
                    min_play_count: Some(5),
                    not_played_days: Some(180),
                    strict_match: true,
                    sort_order: MixSortOrder::OldestPlayedFirst,
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap();

        let custom_pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "strict_old_faves",
            false,
            now,
        )
        .await
        .unwrap();
        let custom_ids: Vec<&str> = custom_pl.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(
            custom_ids,
            vec!["fg-classic"],
            "custom mix must strictly honor explicit min_play_count=5 and not_played_days=180"
        );

        crate::core::catalog::invalidate_user_catalog_cache(&uid);
    }

    #[tokio::test]
    async fn adaptive_fresh_arrivals_excludes_bulk_spike_ignores_updated_at_and_caps_per_album() {
        let db = test_db::migrated().await;
        let uid = format!("fa-user-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);
        let now = Utc::now();

        let spike_day = (now - chrono::Duration::days(15)).to_rfc3339();
        let mut songs_json = Vec::new();

        // 50-track single-day bulk_import_day spike (all within both 30d and 60d windows).
        for i in 0..50 {
            songs_json.push(serde_json::json!({
                "id": format!("bulk-{i}"),
                "path": format!("{uid}/Bulk {i}/LP/01.flac"),
                "title": format!("Bulk Track {i}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": spike_day,
                "updatedAt": spike_day,
                "artist": format!("Bulk Artist {i}"),
                "album": format!("Bulk Album {i}"),
                "albumArtist": format!("Bulk Artist {i}"),
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 0,
                "duration": 200.0,
                "starred": false,
                "playCount": 0
            }));
        }

        // 12 organic recent tracks across different recent days: 4 on the same album by one artist
        // (must be capped at <= 2 per album) + 8 by distinct artists.
        for i in 0..4 {
            let created = (now - chrono::Duration::days(2 + i64::from(i))).to_rfc3339();
            songs_json.push(serde_json::json!({
                "id": format!("org-same-alb-{i}"),
                "path": format!("{uid}/Organic Band/Organic LP/0{i}.flac"),
                "title": format!("Organic Album Track {i}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": created,
                "updatedAt": created,
                "artist": "Organic Band",
                "album": "Organic LP",
                "albumArtist": "Organic Band",
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 0,
                "duration": 200.0,
                "starred": false,
                "playCount": 0
            }));
        }
        for i in 0..8 {
            let created = (now - chrono::Duration::days(3 + i64::from(i))).to_rfc3339();
            songs_json.push(serde_json::json!({
                "id": format!("org-solo-{i}"),
                "path": format!("{uid}/Organic Solo {i}/LP/01.flac"),
                "title": format!("Organic Solo {i}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": created,
                "updatedAt": created,
                "artist": format!("Organic Solo {i}"),
                "album": format!("Solo Album {i}"),
                "albumArtist": format!("Organic Solo {i}"),
                "genre": "Indie",
                "genres": [{"id": "g1", "name": "Indie"}],
                "rating": 0,
                "duration": 200.0,
                "starred": false,
                "playCount": 0
            }));
        }

        // 1 track with createdAt omitted (created_at: None) and updatedAt = now.
        songs_json.push(serde_json::json!({
            "id": "no-created-at",
            "path": format!("{uid}/Tag Edited/LP/01.flac"),
            "title": "Re-tagged Old Song",
            "size": 1000,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "updatedAt": now.to_rfc3339(),
            "artist": "Tag Edited Artist",
            "album": "Old Album",
            "albumArtist": "Tag Edited Artist",
            "genre": "Indie",
            "genres": [{"id": "g1", "name": "Indie"}],
            "rating": 0,
            "duration": 200.0,
            "starred": false,
            "playCount": 0
        }));

        let stub = NavidromeStub::start();
        let total = songs_json.len().to_string();
        stub.answer("/api/song", &[&serde_json::Value::Array(songs_json).to_string()]);
        stub.header("/api/song", "X-Total-Count", &total);

        let fresh_pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "fresh_arrivals",
            false,
            now,
        )
        .await
        .unwrap();
        let fresh_ids: Vec<&str> = fresh_pl.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert!(
            !fresh_ids.iter().any(|id| id.starts_with("bulk-")),
            "built-in fresh_arrivals must exclude the bulk_import_day spike"
        );
        assert!(
            !fresh_ids.contains(&"no-created-at"),
            "fresh_arrivals must never fall back to updated_at when created_at is None"
        );
        let same_album_count = fresh_ids
            .iter()
            .filter(|id| id.starts_with("org-same-alb-"))
            .count();
        assert_eq!(
            same_album_count, 2,
            "fresh_arrivals must cap tracks per (artist, album) at 2"
        );
        assert_eq!(
            fresh_ids.len(),
            10,
            "expected 2 capped same-album tracks + 8 solo organic tracks"
        );

        // Custom mix with explicit added_within_days: Some(30) must NOT apply bulk-import
        // exclusion, while still strictly ignoring updated_at when created_at is None.
        upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "custom_recent_30d".into(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Custom Recent 30d".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec![],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 25,
                sync_to_navidrome: false,
                selection_rules: Some(MixSelectionRules {
                    added_within_days: Some(30),
                    max_play_count: Some(1),
                    strict_match: true,
                    sort_order: MixSortOrder::NewestAddedFirst,
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap();

        let custom_pl = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "custom_recent_30d",
            false,
            now,
        )
        .await
        .unwrap();
        let custom_ids: Vec<&str> = custom_pl.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert!(
            custom_ids.iter().any(|id| id.starts_with("bulk-")),
            "custom mix with explicit added_within_days must not exclude bulk_import_day tracks"
        );
        assert!(
            !custom_ids.contains(&"no-created-at"),
            "custom mix must still ignore updated_at when created_at is None"
        );

        crate::core::catalog::invalidate_user_catalog_cache(&uid);
    }

    #[tokio::test]
    async fn sonic_export_epoch_invalidates_moment_mix_plan_cache() {
        use crate::core::sonic::{ANALYZER_VERSION, SONIC};
        use crate::models::track_audio_features::TrackAudioFeatureRow;
        use soulbeet::sonic::{encode_f16_le, file_key};

        let db = test_db::migrated().await;
        let uid = format!("se-user-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);
        let now = Utc.with_ymd_and_hms(2026, 6, 15, 19, 0, 0).unwrap();

        // 40 identical-metadata songs so without Sonic all tracks share identical base_score B,
        // and once Sonic embeddings + contrasting energies are hydrated (|I| >= 20), Drive Mix
        // (target high energy 0.50..0.95) shifts cleanly toward the high-energy half.
        let mut songs_json = Vec::new();
        let mut song_ids = Vec::new();
        for i in 0..40 {
            let sid = format!("se-{uid}-{i:02}");
            song_ids.push(sid.clone());
            songs_json.push(serde_json::json!({
                "id": sid,
                "path": format!("{uid}/Band {i:02}/LP/01.flac"),
                "title": format!("Track {i:02}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2025-01-01T00:00:00Z",
                "updatedAt": "2025-01-01T00:00:00Z",
                "artist": format!("Band {i:02}"),
                "album": format!("LP {i:02}"),
                "albumArtist": format!("Band {i:02}"),
                "genre": "Electronic",
                "genres": [{"id": "g1", "name": "Electronic"}],
                "rating": 0,
                "duration": 200.0,
                "starred": false,
                "playCount": 0
            }));
        }

        let stub = NavidromeStub::start();
        let total = songs_json.len().to_string();
        stub.answer("/api/song", &[&serde_json::Value::Array(songs_json).to_string()]);
        stub.header("/api/song", "X-Total-Count", &total);

        let before = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "drive",
            false,
            now,
        )
        .await
        .unwrap();
        let before_ids: Vec<String> = before.tracks.iter().map(|t| t.song_id.clone()).collect();
        assert_eq!(before_ids.len(), 25);

        // Second call before Sonic update hits the warm mix-plan cache with zero extra /api/song calls.
        let cached = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "drive",
            false,
            now,
        )
        .await
        .unwrap();
        assert_eq!(
            cached.tracks.iter().map(|t| t.song_id.as_str()).collect::<Vec<_>>(),
            before_ids.iter().map(String::as_str).collect::<Vec<_>>()
        );
        assert_eq!(
            stub.asked().iter().filter(|p| p.as_str() == "/api/song").count(),
            1
        );

        let epoch_before = SONIC.export_epoch();

        // Hydrate Sonic embeddings where tracks 20..40 are high-energy (0.90) and 0..20 are
        // low-energy (0.10), bumping SONIC.export_epoch() through the real hydrate path.
        for (i, sid) in song_ids.iter().enumerate() {
            let is_high = i >= 20;
            let vec = if is_high {
                vec![1.0f32, 0.0, 0.0]
            } else {
                vec![0.0f32, 1.0, 0.0]
            };
            let row = TrackAudioFeatureRow {
                file_key: file_key(1, &format!("{uid}/Band {i:02}/LP/01.flac")),
                song_id: sid.clone(),
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(if is_high { 128.0 } else { 64.0 }),
                camelot_key: Some("8A".into()),
                energy: Some(if is_high { 0.90 } else { 0.10 }),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&vec),
                ..Default::default()
            };
            TrackAudioFeatureRow::upsert(&db, &row).await.unwrap();
        }
        SONIC.hydrate_from_db(&db).await;
        assert!(
            SONIC.export_epoch() > epoch_before,
            "hydrating embeddings must advance SONIC.export_epoch()"
        );

        // Resolving Drive Mix again WITHOUT invalidating catalog cache must miss MixPlanCache via
        // sonic_export_epoch and recompute using the live SonicSnapshot.
        let after = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "drive",
            false,
            now,
        )
        .await
        .unwrap();
        let after_ids: Vec<String> = after.tracks.iter().map(|t| t.song_id.clone()).collect();
        let high_count_after = after_ids
            .iter()
            .filter(|id| {
                id.rsplit('-')
                    .next()
                    .and_then(|n| n.parse::<usize>().ok())
                    .is_some_and(|idx| idx >= 20)
            })
            .count();
        assert_ne!(
            after_ids, before_ids,
            "sonic_export_epoch change must invalidate cached Moment mix plan"
        );
        assert!(
            high_count_after >= 16,
            "Sonic-backed Drive Mix must strongly prefer high-energy tracks (got {high_count_after}/25)"
        );
        assert_eq!(
            stub.asked().iter().filter(|p| p.as_str() == "/api/song").count(),
            1,
            "catalog cache should stay warm while MixPlanCache invalidates on sonic_export_epoch"
        );

        // Clean up global SONIC and catalog state so parallel tests remain isolated.
        SONIC.remove_song_ids_in(&db, &song_ids).await;
        crate::core::catalog::invalidate_user_catalog_cache(&uid);
    }

    #[tokio::test]
    async fn taste_islands_list_resolve_parity_ordering_slug_reservation_and_cache_invalidation() {
        use crate::core::sonic::{ANALYZER_VERSION, SONIC};
        use crate::models::track_audio_features::TrackAudioFeatureRow;
        use shared::recommendation::TasteIslandSpecialty;
        use soulbeet::sonic::{encode_f16_le, file_key};

        let db = test_db::migrated().await;
        let uid = format!("ti-user-{}", uuid::Uuid::new_v4());
        let folder_id = folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);
        let now = Utc.with_ymd_and_hms(2026, 6, 15, 19, 0, 0).unwrap();

        // Reserve taste_island_ prefix against custom mix definitions.
        let reserved_err = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: "taste_island_custom".into(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Blocked".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec!["indie".into()],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 25,
                sync_to_navidrome: false,
                selection_rules: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(reserved_err.code, FailureCode::InvalidInput);

        // 75 owned tracks: 30 Indie Rock near [1,0,0], 30 Ambient near [0,1,0], 15 Musical near [0,0,1].
        let mut songs_json = Vec::new();
        let mut song_ids = Vec::new();
        let mut feature_rows = Vec::new();

        for i in 0..30 {
            let sid = format!("ti-{uid}-rock-{i:02}");
            let path = format!("{uid}/RockAct {i:02}/LP/01.flac");
            song_ids.push(sid.clone());
            songs_json.push(serde_json::json!({
                "id": sid,
                "path": path,
                "title": format!("Rock Song {i:02}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2025-01-01T00:00:00Z",
                "updatedAt": "2025-01-01T00:00:00Z",
                "artist": format!("RockAct {i:02}"),
                "album": format!("Rock LP {i:02}"),
                "albumArtist": format!("RockAct {i:02}"),
                "genre": "Indie Rock",
                "genres": [{"id": "g-rock", "name": "Indie Rock"}],
                "rating": 5,
                "duration": 210.0,
                "starred": i < 5,
                "playCount": 10 + i as u64
            }));
            feature_rows.push(TrackAudioFeatureRow {
                file_key: file_key(1, &path),
                song_id: sid,
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(122.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.75),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&[0.99, 0.05 + (i as f32) * 0.002, 0.02]),
                ..Default::default()
            });
        }

        for i in 0..30 {
            let sid = format!("ti-{uid}-amb-{i:02}");
            let path = format!("{uid}/AmbientAct {i:02}/LP/01.flac");
            song_ids.push(sid.clone());
            songs_json.push(serde_json::json!({
                "id": sid,
                "path": path,
                "title": format!("Ambient Piece {i:02}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2025-01-01T00:00:00Z",
                "updatedAt": "2025-01-01T00:00:00Z",
                "artist": format!("AmbientAct {i:02}"),
                "album": format!("Ambient LP {i:02}"),
                "albumArtist": format!("AmbientAct {i:02}"),
                "genre": "Ambient",
                "genres": [{"id": "g-amb", "name": "Ambient"}],
                "rating": 4,
                "duration": 260.0,
                "starred": false,
                "playCount": 6 + i as u64
            }));
            feature_rows.push(TrackAudioFeatureRow {
                file_key: file_key(1, &path),
                song_id: sid,
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(74.0),
                camelot_key: Some("4A".into()),
                energy: Some(0.25),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&[0.04 + (i as f32) * 0.002, 0.99, 0.03]),
                ..Default::default()
            });
        }

        for i in 0..15 {
            let sid = format!("ti-{uid}-mus-{i:02}");
            let path = format!("{uid}/Broadway Cast {i:02}/Show/01.flac");
            song_ids.push(sid.clone());
            songs_json.push(serde_json::json!({
                "id": sid,
                "path": path,
                "title": format!("Overture {i:02}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2025-01-01T00:00:00Z",
                "updatedAt": "2025-01-01T00:00:00Z",
                "artist": format!("Broadway Cast {i:02}"),
                "album": format!("Original Broadway Cast Recording {i:02}"),
                "albumArtist": format!("Broadway Cast {i:02}"),
                "genre": "Musical",
                "genres": [{"id": "g-mus", "name": "Musical"}, {"id": "g-show", "name": "Showtunes"}],
                "rating": 4,
                "duration": 195.0,
                "starred": false,
                "playCount": 4
            }));
            feature_rows.push(TrackAudioFeatureRow {
                file_key: file_key(1, &path),
                song_id: sid,
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(108.0),
                camelot_key: Some("6B".into()),
                energy: Some(0.60),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&[0.02, 0.03 + (i as f32) * 0.002, 0.99]),
                ..Default::default()
            });
        }

        // Add one rolling discovery track so Rolling mixes appear in the listing too.
        let rolling_sid = format!("ti-{uid}-rolling-01");
        songs_json.push(serde_json::json!({
            "id": rolling_sid,
            "path": format!("{uid}/Discovery/Balanced/Fresh Act - Spark.flac"),
            "title": "Spark",
            "size": 1000,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "createdAt": "2026-06-14T00:00:00Z",
            "updatedAt": "2026-06-14T00:00:00Z",
            "artist": "Fresh Act",
            "album": "Single",
            "albumArtist": "Fresh Act",
            "genre": "Indie Rock",
            "genres": [{"id": "g-rock", "name": "Indie Rock"}],
            "rating": 0,
            "duration": 190.0,
            "starred": false,
            "playCount": 0
        }));
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES (?, ?, 'Spark', 'Fresh Act', 'Single', ?, ?, 'Balanced', 'Pending')",
        )
        .bind(format!("dt-{uid}-1"))
        .bind(&rolling_sid)
        .bind(format!("/music/{uid}/Discovery/Balanced/Fresh Act - Spark.flac"))
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("UPDATE user_settings SET discovery_enabled = 1 WHERE user_id = ?")
            .bind(&uid)
            .execute(&db)
            .await
            .unwrap();

        for row in &feature_rows {
            TrackAudioFeatureRow::upsert(&db, row).await.unwrap();
        }
        SONIC.hydrate_from_db(&db).await;

        let stub = NavidromeStub::start();
        let total = songs_json.len().to_string();
        stub.answer("/api/song", &[&serde_json::Value::Array(songs_json).to_string()]);
        stub.header("/api/song", "X-Total-Count", &total);

        let mixes = list_active_contextual_mixes_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            now,
            Some(19),
            Some(1),
            None,
        )
        .await
        .unwrap();

        // Check strict ordering: seasonal -> non-island moments -> taste_islands -> rolling.
        let mut last_bucket = 0u8;
        let mut island_summaries = Vec::new();
        for mix in &mixes {
            let bucket = match mix.kind {
                ContextualMixKind::Seasonal => 0,
                ContextualMixKind::Moment if !mix.is_taste_island() => 1,
                ContextualMixKind::Moment => 2,
                ContextualMixKind::Rolling => 3,
            };
            assert!(
                bucket >= last_bucket,
                "mix '{}' (bucket {bucket}) broke ordering after bucket {last_bucket}",
                mix.slug
            );
            last_bucket = bucket;
            if mix.is_taste_island() {
                island_summaries.push(mix.clone());
            }
        }

        assert!(
            island_summaries.iter().any(|m| m.slug == "taste_island_core_1"),
            "expected core daily mix 1 in {:?}",
            island_summaries.iter().map(|m| &m.slug).collect::<Vec<_>>()
        );
        assert!(
            island_summaries.iter().any(|m| m.slug == "taste_island_core_2"),
            "expected core daily mix 2"
        );
        let musical = island_summaries
            .iter()
            .find(|m| m.slug == "taste_island_specialty_musical")
            .expect("expected isolated musical specialty mix");
        assert_eq!(
            musical.taste_island.as_ref().and_then(|m| m.specialty),
            Some(TasteIslandSpecialty::Musical)
        );
        assert!(musical.exclude_from_core_taste);

        // Verify list/resolve parity and clean human titles for every surfaced Taste Island.
        for summary in &island_summaries {
            assert_eq!(summary.kind, ContextualMixKind::Moment);
            assert_eq!(summary.owned_pct, 100);
            let meta = summary.taste_island.as_ref().unwrap();
            assert!(!meta.anchor_artists.is_empty());
            assert!(!meta.top_tags.is_empty());

            let title = canonical_mix_title(&summary.slug, Some(&summary.i18n_key), None);
            let lower_title = title.to_ascii_lowercase();
            assert!(
                !lower_title.contains("sonic") && !lower_title.contains("island"),
                "title must never contain technical jargon: {title}"
            );

            let resolved = resolve_contextual_mix_playlist_in(
                &db,
                &StubNavidrome(stub.client()),
                None,
                &ctx,
                &summary.slug,
                false,
                now,
            )
            .await
            .unwrap();
            assert_eq!(resolved.summary.slug, summary.slug);
            assert_eq!(resolved.summary.track_count, summary.track_count);
            assert_eq!(resolved.tracks.len() as u32, summary.track_count);
            assert_eq!(resolved.summary.taste_island, summary.taste_island);
        }

        // Verify TASTE_ISLANDS_CACHE is populated and evicted by invalidate_mix_plan_cache.
        let cached_before = TASTE_ISLANDS_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .keys()
            .filter(|k| k.user_id == uid)
            .count();
        assert!(cached_before >= 1, "TASTE_ISLANDS_CACHE must hold entry for user");

        invalidate_mix_plan_cache(&uid);
        let cached_after = TASTE_ISLANDS_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .keys()
            .filter(|k| k.user_id == uid)
            .count();
        assert_eq!(
            cached_after, 0,
            "invalidate_mix_plan_cache must evict TASTE_ISLANDS_CACHE"
        );

        // Verify synced Taste Island state rows are NOT mistaken for orphaned seasonal playlists.
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            &uid,
            "taste_island_core_1",
            Some("pl-daily-1"),
            None,
        )
        .await
        .unwrap();
        assert!(
            !has_stored_seasonal_playlist_ids_in(&db, &uid).await.unwrap(),
            "taste_island_ state rows must not trigger seasonal playlist cleanup"
        );

        SONIC.remove_song_ids_in(&db, &song_ids).await;
        crate::core::catalog::invalidate_user_catalog_cache(&uid);
        invalidate_mix_plan_cache(&uid);
    }

    #[test]
    fn taste_island_wire_summary_deserializes_cleanly_in_legacy_clients() {
        #[derive(Debug, serde::Deserialize)]
        struct LegacyContextualMixSummary {
            slug: String,
            kind: String,
            i18n_key: String,
            owned_pct: u8,
            track_count: u32,
            target_tracks: u32,
        }

        let summary = ContextualMixSummary {
            slug: "taste_island_core_1".into(),
            kind: ContextualMixKind::Moment,
            i18n_key: "mix.taste_island.core".into(),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: None,
            local_pct: None,
            owned_pct: 100,
            offline_priority: false,
            exclude_from_core_taste: false,
            steering: None,
            active_from: None,
            active_until: None,
            expires_at: None,
            navidrome_playlist_id: None,
            weather_badge: None,
            track_count: 25,
            target_tracks: 25,
            valid_until_unix_ms: Some(1_800_000_000_000),
            preparation_state: None,
            preparation_phase: None,
            preparation_current: None,
            preparation_total: None,
            taste_island: Some(TasteIslandMeta {
                island_index: 1,
                specialty: None,
                anchor_artists: vec!["Radiohead".into(), "Blur".into(), "Oasis".into()],
                top_tags: vec!["Indie Rock".into(), "Britpop".into()],
                pool_size: 48,
                avg_bpm: Some(118),
                avg_energy_pct: Some(68),
            }),
        };

        let wire = serde_json::to_string(&summary).unwrap();
        assert!(wire.contains("\"kind\":\"moment\""));
        assert!(wire.contains("\"taste_island\""));

        let legacy: LegacyContextualMixSummary = serde_json::from_str(&wire).unwrap();
        assert_eq!(legacy.slug, "taste_island_core_1");
        assert_eq!(legacy.kind, "moment");
        assert_eq!(legacy.i18n_key, "mix.taste_island.core");
        assert_eq!(legacy.owned_pct, 100);
        assert_eq!(legacy.track_count, 25);
        assert_eq!(legacy.target_tracks, 25);
    }

    #[tokio::test]
    async fn sonic_rerank_triage_and_rolling_respects_expiring_pin_affinity_and_unindexed_fairness()
    {
        use crate::core::sonic::{ANALYZER_VERSION, SONIC};
        use crate::models::discovery_candidate::DiscoveryCandidateRow;
        use crate::models::track_audio_features::TrackAudioFeatureRow;
        use shared::recommendation::Candidate;
        use soulbeet::sonic::{encode_f16_le, file_key};

        let db = test_db::migrated().await;
        let uid = format!("rr-user-{}", uuid::Uuid::new_v4());
        let folder_id = folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);
        let now = Utc::now();

        let mut songs_json = Vec::new();
        let mut song_ids = Vec::new();
        let mut feature_rows = Vec::new();

        // 10 loved owned tracks aligned with [1, 0, 0] define a crisp user taste centroid.
        for i in 0..10 {
            let sid = format!("rr-{uid}-own-{i:02}");
            let path = format!("{uid}/FavBand {i:02}/LP/01.flac");
            song_ids.push(sid.clone());
            songs_json.push(serde_json::json!({
                "id": sid,
                "path": path,
                "title": format!("Fav Track {i:02}"),
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2025-01-01T00:00:00Z",
                "updatedAt": "2025-01-01T00:00:00Z",
                "artist": format!("FavBand {i:02}"),
                "album": "Fav LP",
                "albumArtist": format!("FavBand {i:02}"),
                "genre": "Indie Rock",
                "genres": [{"id": "g1", "name": "Indie Rock"}],
                "rating": 5,
                "duration": 200.0,
                "starred": true,
                "playCount": 25
            }));
            feature_rows.push(TrackAudioFeatureRow {
                file_key: file_key(1, &path),
                song_id: sid,
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.75),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
                ..Default::default()
            });
        }

        // 4 pending Balanced tracks:
        // - expiring: 6h left (<= 24h), low sonic affinity & low score -> MUST pin first in triage
        // - high: 6d left, high sonic affinity & high score -> first after expiring pin, #1 in rolling
        // - unindexed: 6d left, NO sonic embedding, mid score -> median fairness beats low
        // - low: 6d left, low sonic affinity & low score -> last
        let expiring_created = (now - chrono::Duration::days(6) - chrono::Duration::hours(18))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let fresh_created = (now - chrono::Duration::days(1))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();

        let pending_specs = [
            ("dt-expiring", format!("rr-{uid}-exp"), "Exp Artist", "Expiring Cut", &expiring_created, Some([-1.0f32, 0.0, 0.0]), 0.10f64),
            ("dt-low", format!("rr-{uid}-low"), "Low Artist", "Far Cut", &fresh_created, Some([-1.0f32, 0.0, 0.0]), 0.10f64),
            ("dt-unindexed", format!("rr-{uid}-unidx"), "Fresh Artist", "Unindexed Cut", &fresh_created, None, 0.50f64),
            ("dt-high", format!("rr-{uid}-high"), "Match Artist", "Perfect Cut", &fresh_created, Some([1.0f32, 0.0, 0.0]), 0.90f64),
        ];

        let mut candidates = Vec::new();
        for (dt_id, sid, artist, title, created_at, emb, score) in &pending_specs {
            let rel_path = format!("{uid}/Discovery/Balanced/{artist} - {title}.flac");
            songs_json.push(serde_json::json!({
                "id": sid,
                "path": rel_path,
                "title": title,
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "createdAt": "2026-06-14T00:00:00Z",
                "updatedAt": "2026-06-14T00:00:00Z",
                "artist": artist,
                "album": "Single",
                "albumArtist": artist,
                "genre": "Indie Rock",
                "genres": [{"id": "g1", "name": "Indie Rock"}],
                "rating": 0,
                "duration": 200.0,
                "starred": false,
                "playCount": 0
            }));
            sqlx::query(
                "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status, created_at) \
                 VALUES (?, ?, ?, ?, 'Single', ?, ?, 'Balanced', 'Pending', ?)",
            )
            .bind(dt_id)
            .bind(sid)
            .bind(title)
            .bind(artist)
            .bind(format!("/music/{rel_path}"))
            .bind(&folder_id)
            .bind(created_at)
            .execute(&db)
            .await
            .unwrap();

            candidates.push(Candidate {
                artist: (*artist).to_string(),
                track: (*title).to_string(),
                album: Some("Single".into()),
                mbid: None,
                score: *score,
                signals: vec!["similar_artist".into()],
                source: "lastfm".into(),
                artist_listener_count: None,
                primary_genre: None,
                release_year: None,
                artist_mbid: None,
                reason: None,
                culture_bucket: None,
            });

            if let Some(vec) = emb {
                song_ids.push(sid.clone());
                feature_rows.push(TrackAudioFeatureRow {
                    file_key: file_key(1, &rel_path),
                    song_id: sid.clone(),
                    file_size: 1000,
                    file_mtime: 1_700_000_000,
                    analyzer_version: ANALYZER_VERSION,
                    bpm: Some(120.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.75),
                    embedding_dim: 3,
                    embedding_f16: encode_f16_le(vec),
                    ..Default::default()
                });
            }
        }

        {
            let mut conn = db.acquire().await.unwrap();
            DiscoveryCandidateRow::upsert_batch_in(
                &mut conn,
                &uid,
                "Balanced",
                &candidates,
                false,
                &Default::default(),
            )
            .await
            .unwrap();
        }

        // Verify scores_for_user_in returns all 4 normalized scores.
        let loaded_scores = discovery_candidate::scores_for_user_in(&db, &uid)
            .await
            .unwrap();
        assert_eq!(loaded_scores.len(), 4);
        assert_eq!(
            loaded_scores.get(&discovery_candidate::score_lookup_key(
                "Match Artist",
                "Perfect Cut",
                "Balanced"
            )),
            Some(&0.90)
        );

        for row in &feature_rows {
            TrackAudioFeatureRow::upsert(&db, row).await.unwrap();
        }
        SONIC.hydrate_from_db(&db).await;

        let stub = NavidromeStub::start();
        let total = songs_json.len().to_string();
        stub.answer("/api/song", &[&serde_json::Value::Array(songs_json).to_string()]);
        stub.header("/api/song", "X-Total-Count", &total);

        // 1. Triage / pending list: expiring (<= 24h) pinned #1, then high, then unindexed (median fairness), then low.
        let pending = list_pending_discovery_in(&db, &StubNavidrome(stub.client()), None, &uid)
            .await
            .unwrap();
        let pending_ids: Vec<&str> = pending.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            pending_ids,
            vec!["dt-expiring", "dt-high", "dt-unindexed", "dt-low"],
            "expected expiring pin first, high affinity second, unindexed above low via median fairness"
        );

        // 2. Rolling mix (pin_expiring_hours = None): high affinity #1, unindexed above low/expiring.
        let rolling = resolve_contextual_mix_playlist_in(
            &db,
            &StubNavidrome(stub.client()),
            None,
            &ctx,
            "balanced",
            false,
            now,
        )
        .await
        .unwrap();
        let rolling_ids: Vec<&str> = rolling
            .tracks
            .iter()
            .filter_map(|t| t.discovery_track_id.as_deref())
            .collect();
        assert_eq!(rolling_ids.len(), 4);
        assert_eq!(rolling_ids[0], "dt-high", "highest taste-fit track must lead rolling mix");
        let unidx_pos = rolling_ids.iter().position(|id| *id == "dt-unindexed").unwrap();
        let low_pos = rolling_ids.iter().position(|id| *id == "dt-low").unwrap();
        assert!(
            unidx_pos < low_pos,
            "unindexed rolling track must receive median fairness above low-affinity track: {rolling_ids:?}"
        );

        SONIC.remove_song_ids_in(&db, &song_ids).await;
        crate::core::catalog::invalidate_user_catalog_cache(&uid);
        invalidate_mix_plan_cache(&uid);
    }

    #[tokio::test]
    async fn upsert_mix_definition_sanitizes_non_finite_owned_and_local_ratios() {
        let db = test_db::migrated().await;
        let uid = format!("nan-ratio-{}", uuid::Uuid::new_v4());
        crate::core::folder_of(&db, &uid).await;
        let ctx = UserCtx {
            user_id: uid.clone(),
            username: uid.clone(),
            role: Role::User,
        };

        let moment = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: String::new(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Finite Moment".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec!["chill".into()],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: f32::NAN,
                default_local_ratio: Some(f32::INFINITY),
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 25,
                sync_to_navidrome: false,
                selection_rules: None,
            },
        )
        .await
        .unwrap();
        assert!(moment.owned_ratio.is_finite());
        assert!((moment.owned_ratio - 0.75).abs() < 1e-6);
        assert!(moment.default_local_ratio.is_none());

        let seasonal = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: String::new(),
                kind: ContextualMixKind::Seasonal,
                custom_name: Some("Finite Seasonal".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec!["winter".into()],
                international_queries: vec![],
                calendar_window: None,
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: true,
                countries: vec![],
                owned_ratio: f32::NEG_INFINITY,
                default_local_ratio: Some(f32::NAN),
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 25,
                sync_to_navidrome: false,
                selection_rules: None,
            },
        )
        .await
        .unwrap();
        assert!(seasonal.owned_ratio.is_finite());
        assert_eq!(seasonal.owned_ratio, 0.0);
        assert!(seasonal.default_local_ratio.is_none());
    }
}
