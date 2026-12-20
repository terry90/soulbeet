//! Unified Endless continuation and Start Radio engine.
//!
//! Scores owned library tracks by blending sonic audio embeddings (`SonicIndex`), music knowledge
//! graph affinity (ListenBrainz Labs similar recordings/artists + optional Deezer related artists),
//! rich Navidrome metadata (genres, moods, languages, groupings, BPM, Camelot key, ReplayGain,
//! release era), and personal taste/freshness, then samples with feel-calibrated softmax and
//! artist/album cooldowns.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rand::Rng;
use shared::bpm::{resolve_effective_bpm, sanitize_bpm};
use shared::endless::{EndlessFeel, EndlessRequest, EndlessResponse, EndlessTrack};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::recommendation::{
    discovery_name, is_discovery_path, Candidate, CandidateReason, CandidateSet, CultureBucket,
    SeedRadioRequest, SeedRadioResponse, SeedRadioTrack,
};
use soulbeet::deezer::DeezerClient;
use soulbeet::engine::content_class::{
    count_domains, fuse_sonic_domains, DomainCounts, DomainScores,
};
use soulbeet::listenbrainz::client::ListenBrainzClient;
#[cfg(test)]
use soulbeet::navidrome::NavidromeClient;
use soulbeet::sonic::{bpm_compatibility, CamelotKey, SonicIndex, SonicSemanticMeta};
use soulbeet::traits::MusicKnowledge;
use sqlx::SqlitePool;
use tokio::time::{timeout_at, Instant};
use tracing::warn;
use uuid::Uuid;

use crate::auth::UserCtx;
use crate::core::catalog::{
    fetch_user_catalog_cached, invalidate_user_catalog_cache, load_recently_deleted_song_ids,
    CatalogSong,
};
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::library::{navidrome_failure, navidrome_for};
use crate::core::recommend::{plan_for, DiscoveryServices};
use crate::core::sonic::SONIC;
use crate::db::DB;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::user_settings::UserSettings;

const GRAPH_TIMEOUT: Duration = Duration::from_millis(800);
const RADIO_RESOLVE_TIMEOUT: Duration = Duration::from_millis(400);
const RADIO_GRAPH_TIMEOUT: Duration = Duration::from_millis(450);
const RADIO_PREFETCH_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_RECENT_SEEDS: usize = 5;
const MAX_GRAPH_SEEDS: usize = 3;
const MAX_DEEZER_SEEDS: usize = 2;
const MAX_TAG_SEEDS: usize = 3;
const ARTIST_COOLDOWN_WINDOW: usize = 4;
const ALBUM_COOLDOWN_WINDOW: usize = 6;
const MAX_PREFETCH_CANDIDATES: usize = 5;

/// Reserve the last 500 ms of the native client's 1.5 s timeout for local scoring,
/// serialization and transport. Time spent loading settings and the catalog counts too.
pub(crate) fn playback_deadline() -> Instant {
    Instant::now() + Duration::from_secs(1)
}

async fn optional_lookup<T, E>(
    deadline: Instant,
    lookup: impl Future<Output = Result<T, E>>,
) -> Option<T> {
    // timeout_at can poll its future once even if the deadline has already passed.
    if Instant::now() >= deadline {
        return None;
    }
    timeout_at(deadline, lookup).await.ok()?.ok()
}

/// Returns the set of Navidrome song IDs eligible for `ctx`'s Endless and offline sonic
/// neighbor graph, using the 45-second per-user catalog cache and live SQLite discovery state.
#[cfg(test)]
pub(crate) async fn allowed_song_ids_for_user_in(
    navidrome: &dyn NavidromeOf,
    db: &SqlitePool,
    ctx: &UserCtx,
) -> Result<HashSet<String>, Failure> {
    allowed_songs_and_bpms_for_user_in(navidrome, db, ctx)
        .await
        .map(|(ids, _)| ids)
}

/// Returns both the eligible Navidrome song IDs and their sanitized ID3 BPM tags for `ctx`,
/// used to keep offline sonic neighbor exports 1:1 with server-side octave BPM reconciliation.
pub(crate) async fn allowed_songs_and_bpms_for_user(
    ctx: &UserCtx,
) -> Result<(HashSet<String>, HashMap<String, f32>), Failure> {
    allowed_songs_and_bpms_for_user_in(&ServerNavidrome, &DB, ctx).await
}

pub(crate) async fn allowed_songs_and_bpms_for_user_in(
    navidrome: &dyn NavidromeOf,
    db: &SqlitePool,
    ctx: &UserCtx,
) -> Result<(HashSet<String>, HashMap<String, f32>), Failure> {
    let settings = UserSettings::get_in(db, &ctx.user_id)
        .await
        .map_err(|e| crate::core::database_failure(Stage::Input, e))?;
    let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck).await?;
    let catalog = fetch_user_catalog_cached(&ctx.user_id, &navi)
        .await
        .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))?;
    let filters = load_discovery_filter_sets(Some(db), &ctx.user_id).await;
    let include_discovery = settings.endless_include_discovery;

    let mut allowed_ids = HashSet::new();
    let mut id3_bpms = HashMap::new();
    for song in catalog.songs.iter() {
        if !filters.allows_catalog_song(song, include_discovery) {
            continue;
        }
        allowed_ids.insert(song.id.clone());
        if let Some(bpm) = song.bpm.and_then(sanitize_bpm) {
            id3_bpms.insert(song.id.clone(), bpm);
        }
    }

    Ok((allowed_ids, id3_bpms))
}

/// Live server entry point for `POST /api/endless/next`.
pub async fn next_tracks(ctx: &UserCtx, req: EndlessRequest) -> Result<EndlessResponse, Failure> {
    let deadline = playback_deadline();
    let settings = UserSettings::get_in(&DB, &ctx.user_id)
        .await
        .map_err(|e| crate::core::database_failure(Stage::Input, e))?;
    let (knowledge, deezer) = build_live_knowledge(&settings, DiscoveryServices::live())?;
    next_tracks_in(
        deadline,
        &ServerNavidrome,
        &knowledge,
        deezer.as_ref(),
        &DB,
        SONIC.index(),
        ctx,
        &settings,
        &req,
    )
    .await
}

/// Live server entry point for `POST /api/radio/start`.
pub async fn start_radio(
    ctx: &UserCtx,
    req: &SeedRadioRequest,
) -> Result<SeedRadioResponse, Failure> {
    let deadline = playback_deadline();
    let settings = UserSettings::get_in(&DB, &ctx.user_id)
        .await
        .map_err(|e| crate::core::database_failure(Stage::Input, e))?;
    let (knowledge, deezer) = build_live_knowledge(&settings, DiscoveryServices::live())?;
    start_radio_in(
        deadline,
        &ServerNavidrome,
        &knowledge,
        deezer.as_ref(),
        Some(&DB),
        SONIC.index(),
        ctx,
        &settings,
        req,
    )
    .await
}

fn build_live_knowledge(
    settings: &UserSettings,
    services: DiscoveryServices,
) -> Result<
    (
        soulbeet::knowledge::metabrainz::MetaBrainzKnowledge,
        Option<DeezerClient>,
    ),
    Failure,
> {
    let plan = plan_for(settings);
    // Background discovery validates saved tokens. Playback only needs one for optional
    // top tracks, so never block a refill on a separate validation request.
    let lb = ListenBrainzClient::new(
        &services.hosts.listenbrainz,
        plan.listenbrainz_token,
        services.metabrainz_pace,
    )
    .map_err(|e| {
        Failure::new(
            FailureCode::SettingsUnreadable,
            Stage::Input,
            RetryAdvice::SameSourceLater,
            e.to_string(),
        )
    })?;
    let labs = soulbeet::listenbrainz::labs::LabsClient::new(
        &services.hosts.labs,
        services.metabrainz_pace,
    )
    .map_err(|e| {
        Failure::new(
            FailureCode::SettingsUnreadable,
            Stage::Input,
            RetryAdvice::SameSourceLater,
            e.to_string(),
        )
    })?;
    let knowledge = soulbeet::knowledge::metabrainz::MetaBrainzKnowledge::new(
        Arc::new(lb),
        labs,
        services.musicbrainz,
        services.cache.clone(),
    );
    let deezer = if settings.deezer_recommendations {
        DeezerClient::new(&services.hosts.deezer, services.deezer_pace, services.cache).ok()
    } else {
        None
    };
    Ok((knowledge, deezer))
}

#[derive(Default)]
struct GraphSignals {
    similar_recording_mbids: HashMap<String, f32>,
    similar_recording_keys: HashMap<String, f32>,
    similar_artists: HashMap<String, f32>,
    related_tags: HashSet<String>,
}

impl GraphSignals {
    fn has_graph_edges(&self) -> bool {
        !self.similar_recording_mbids.is_empty()
            || !self.similar_recording_keys.is_empty()
            || !self.similar_artists.is_empty()
    }
}

async fn gather_graph_signals(
    knowledge: &dyn MusicKnowledge,
    deezer: Option<&DeezerClient>,
    seed_songs: &[&CatalogSong],
    skip_similar_artist_key: Option<&str>,
    deadline: Instant,
) -> GraphSignals {
    let mut signals = GraphSignals::default();

    // 1. Similar recordings for recent seeds that have a MusicBrainz recording ID.
    let rec_futs = seed_songs
        .iter()
        .take(MAX_GRAPH_SEEDS)
        .filter_map(|s| s.mbz_recording_id.as_deref())
        .map(|mbid| async move {
            optional_lookup(deadline, knowledge.similar_recordings(mbid, 30))
                .await
                .unwrap_or_default()
        });

    // 2. Similar artists for recent seed artists.
    let mut artist_queries: Vec<(String, Option<String>)> = Vec::new();
    let mut seen_artist_keys: HashSet<String> = HashSet::new();
    if let Some(skip_key) = skip_similar_artist_key {
        if !skip_key.is_empty() {
            seen_artist_keys.insert(skip_key.to_string());
        }
    }
    for s in seed_songs.iter().take(MAX_GRAPH_SEEDS) {
        if !s.artist_key.is_empty() && seen_artist_keys.insert(s.artist_key.clone()) {
            artist_queries.push((s.artist.clone(), s.mbz_artist_id.clone()));
        }
    }

    let artist_futs = artist_queries.iter().map(|(name, known_mbid)| async move {
        let mbid = match known_mbid.clone() {
            Some(m) => Some(m),
            None => optional_lookup(deadline, knowledge.resolve_artist(name))
                .await
                .flatten(),
        };
        let Some(mbid) = mbid else {
            return Vec::new();
        };
        optional_lookup(deadline, knowledge.similar_artists(name, &mbid, 12))
            .await
            .unwrap_or_default()
    });

    // 3. Optional Deezer related artists.
    let mut deezer_artists: Vec<String> = artist_queries
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    if deezer_artists.is_empty() {
        for s in seed_songs.iter().take(MAX_DEEZER_SEEDS) {
            if !s.artist.trim().is_empty() && !deezer_artists.iter().any(|a| a == &s.artist) {
                deezer_artists.push(s.artist.clone());
            }
        }
    }
    let deezer_futs = deezer_artists
        .iter()
        .take(MAX_DEEZER_SEEDS)
        .map(|name| async move {
            let Some(dz) = deezer else {
                return Vec::new();
            };
            let artist_id = optional_lookup(deadline, dz.artist_id(name))
                .await
                .flatten();
            let Some(id) = artist_id else {
                return Vec::new();
            };
            optional_lookup(deadline, dz.artist_related(id))
                .await
                .unwrap_or_default()
        });

    // 4. Related tags for seed genres/moods.
    let mut seed_tags: Vec<String> = Vec::new();
    for s in seed_songs.iter().take(MAX_GRAPH_SEEDS) {
        for g in s.genres.iter().chain(s.moods.iter()) {
            if seed_tags.len() >= MAX_TAG_SEEDS {
                break;
            }
            if !seed_tags.iter().any(|t| t == g) {
                seed_tags.push(g.clone());
            }
        }
    }
    let tag_futs = seed_tags.iter().map(|tag| async move {
        optional_lookup(deadline, knowledge.related_tags(tag))
            .await
            .unwrap_or_default()
    });

    let (rec_results, artist_results, deezer_results, tag_results) = tokio::join!(
        futures::future::join_all(rec_futs),
        futures::future::join_all(artist_futs),
        futures::future::join_all(deezer_futs),
        futures::future::join_all(tag_futs),
    );

    for list in rec_results {
        let max_score = list.iter().map(|r| r.score).max().unwrap_or(1).max(1) as f32;
        for item in list {
            let norm = (0.65 + 0.35 * (item.score as f32 / max_score)).clamp(0.65, 1.0);
            let mbid = item.recording_mbid.trim().to_ascii_lowercase();
            if !mbid.is_empty() {
                signals
                    .similar_recording_mbids
                    .entry(mbid)
                    .and_modify(|s| *s = s.max(norm))
                    .or_insert(norm);
            }
            if let (Some(artist), Some(title)) = (
                item.artist_credit_name.as_deref(),
                item.recording_name.as_deref(),
            ) {
                let key = CandidateSet::key(artist, title);
                signals
                    .similar_recording_keys
                    .entry(key)
                    .and_modify(|s| *s = s.max(norm))
                    .or_insert(norm);
            }
        }
    }

    for neighbours in artist_results {
        for n in neighbours {
            let key = discovery_name(&n.artist.name);
            if key.is_empty() {
                continue;
            }
            let score = (n.score as f32).clamp(0.0, 1.0);
            signals
                .similar_artists
                .entry(key)
                .and_modify(|s| *s = s.max(score))
                .or_insert(score);
        }
    }

    for related in deezer_results {
        let total = related.len().max(1) as f32;
        for (rank, artist) in related.into_iter().enumerate() {
            let key = discovery_name(&artist.name);
            if key.is_empty() {
                continue;
            }
            let rank_score = (0.85 - 0.40 * (rank as f32 / total)).clamp(0.45, 0.85);
            signals
                .similar_artists
                .entry(key)
                .and_modify(|s| *s = s.max(rank_score))
                .or_insert(rank_score);
        }
    }

    for related in tag_results {
        for tag in related {
            let clean = tag.trim().to_ascii_lowercase();
            if !clean.is_empty() {
                signals.related_tags.insert(clean);
            }
        }
    }

    signals
}

/// Hard-banned discovery tracks (Removed, Removing, or Expired) that must never be recommended
/// by Endless, Start Radio, or exported in sonic-neighbors even while Navidrome's catalog still
/// contains them before a rescan finishes.
#[derive(Debug, Default)]
pub(crate) struct ExcludedDiscoverySets {
    /// Exact Navidrome `song_id`s from Removed / Removing / Expired rows, excluding any `song_id`
    /// that also has a newer-or-equal Pending / Promoting / Promoted row.
    pub song_ids: HashSet<String>,
    /// Normalized `artist:title` keys from Removed / Removing / Expired rows with no recorded
    /// `song_id`, excluding any key that has an active Pending / Promoting / Promoted row.
    pub unlinked_track_keys: HashSet<String>,
    /// Normalized `artist:title` keys from Removed / Removing / Expired rows that must still be
    /// banned when the Navidrome path is a `Discovery/` path (excluding active Pending / Promoting
    /// keys), without falsely banning a later permanent-library re-download with a new `song_id`.
    pub discovery_path_track_keys: HashSet<String>,
}

impl ExcludedDiscoverySets {
    pub(crate) fn matches_song(&self, song_id: &str, track_key: &str, path: &str) -> bool {
        if !song_id.is_empty() && self.song_ids.contains(song_id) {
            return true;
        }
        if !track_key.is_empty() && self.unlinked_track_keys.contains(track_key) {
            return true;
        }
        if !track_key.is_empty()
            && is_discovery_path(path)
            && self.discovery_path_track_keys.contains(track_key)
        {
            return true;
        }
        false
    }
}

#[derive(Debug, Default)]
struct DiscoveryFilterSets {
    pending_ids: HashSet<String>,
    pending_keys: HashSet<String>,
    excluded: ExcludedDiscoverySets,
}

impl DiscoveryFilterSets {
    fn pending(&self, id: &str, key: &str, path: &str) -> bool {
        self.pending_ids.contains(id) || self.pending_keys.contains(key) || is_discovery_path(path)
    }

    fn allows(&self, id: &str, key: &str, path: &str, rating: u8, include_discovery: bool) -> bool {
        rating != 1
            && !self.excluded.matches_song(id, key, path)
            && (include_discovery || !self.pending(id, key, path))
    }

    fn allows_catalog_song(&self, song: &CatalogSong, include_discovery: bool) -> bool {
        self.allows(
            &song.id,
            &song.track_key,
            &song.path,
            song.rating,
            include_discovery,
        )
    }
}

fn classify_discovery_rows(rows: Vec<DiscoveryTrackRow>) -> DiscoveryFilterSets {
    let mut filters = DiscoveryFilterSets::default();
    let mut active_staging_keys: HashSet<String> = HashSet::new();
    let mut any_active_keys: HashSet<String> = HashSet::new();
    let mut latest_active_by_song_id: HashMap<String, String> = HashMap::new();

    for row in &rows {
        let status = row.status.trim().to_ascii_lowercase();
        let key = CandidateSet::key(&row.artist, &row.title);
        let song_id = row
            .song_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match status.as_str() {
            "pending" => {
                if let Some(sid) = song_id {
                    filters.pending_ids.insert(sid.to_string());
                    latest_active_by_song_id
                        .entry(sid.to_string())
                        .and_modify(|ts| {
                            if row.created_at > *ts {
                                *ts = row.created_at.clone();
                            }
                        })
                        .or_insert_with(|| row.created_at.clone());
                }
                if !key.is_empty() {
                    filters.pending_keys.insert(key.clone());
                    active_staging_keys.insert(key.clone());
                    any_active_keys.insert(key);
                }
            }
            "promoting" => {
                if let Some(sid) = song_id {
                    latest_active_by_song_id
                        .entry(sid.to_string())
                        .and_modify(|ts| {
                            if row.created_at > *ts {
                                *ts = row.created_at.clone();
                            }
                        })
                        .or_insert_with(|| row.created_at.clone());
                }
                if !key.is_empty() {
                    active_staging_keys.insert(key.clone());
                    any_active_keys.insert(key);
                }
            }
            "promoted" => {
                if let Some(sid) = song_id {
                    latest_active_by_song_id
                        .entry(sid.to_string())
                        .and_modify(|ts| {
                            if row.created_at > *ts {
                                *ts = row.created_at.clone();
                            }
                        })
                        .or_insert_with(|| row.created_at.clone());
                }
                if !key.is_empty() {
                    any_active_keys.insert(key);
                }
            }
            _ => {}
        }
    }

    for row in &rows {
        let status = row.status.trim().to_ascii_lowercase();
        if !matches!(status.as_str(), "removed" | "removing" | "expired") {
            continue;
        }
        let key = CandidateSet::key(&row.artist, &row.title);
        let song_id = row
            .song_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(sid) = song_id {
            let superseded_by_active = latest_active_by_song_id
                .get(sid)
                .is_some_and(|active_ts| active_ts.as_str() >= row.created_at.as_str());
            if !superseded_by_active {
                filters.excluded.song_ids.insert(sid.to_string());
            }
            if !key.is_empty() && !active_staging_keys.contains(&key) {
                filters.excluded.discovery_path_track_keys.insert(key);
            }
        } else if !key.is_empty() {
            if !any_active_keys.contains(&key) {
                filters.excluded.unlinked_track_keys.insert(key);
            } else if !active_staging_keys.contains(&key) {
                filters.excluded.discovery_path_track_keys.insert(key);
            }
        }
    }

    filters
}

async fn load_discovery_filter_sets(
    db: Option<&SqlitePool>,
    user_id: &str,
) -> DiscoveryFilterSets {
    let mut filters = match db {
        Some(db) => match DiscoveryTrackRow::all_rows_for_user_in(db, user_id).await {
            Ok(rows) => classify_discovery_rows(rows),
            Err(e) => {
                warn!("Endless could not load discovery tracks for {user_id}: {e}");
                DiscoveryFilterSets::default()
            }
        },
        None => DiscoveryFilterSets::default(),
    };
    let recently_deleted = load_recently_deleted_song_ids(db, user_id).await;
    filters.excluded.song_ids.extend(recently_deleted);
    filters
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GraphKind {
    Recording,
    SimilarArtist,
    SameArtist,
    None,
}

#[derive(Debug, Clone)]
struct ScoredCandidate<'a> {
    song: &'a CatalogSong,
    is_discovery: bool,
    score: f32,
    reason_label: &'static str,
    graph_kind: GraphKind,
    is_recent_played: bool,
    is_skipped_artist: bool,
}

struct SeedProfile {
    v_session: Option<Vec<f32>>,
    seed_artist_keys: HashSet<String>,
    seed_bpm: Option<f32>,
    seed_key: Option<CamelotKey>,
    seed_energy: Option<f32>,
    seed_rg_gain: Option<f32>,
    seed_year: Option<u32>,
    seed_genres: HashSet<String>,
    seed_moods: HashSet<String>,
    seed_languages: HashSet<String>,
    seed_groupings: HashSet<String>,
}

fn build_seed_profile(
    seed_songs: &[&CatalogSong],
    recent_played_ids: &[String],
    recent_skipped_ids: &[String],
    extra_seed_artist: Option<&str>,
    sonic: &SonicIndex,
) -> SeedProfile {
    let v_session = sonic.session_centroid(recent_played_ids, recent_skipped_ids);

    let mut seed_artist_keys = HashSet::new();
    if let Some(name) = extra_seed_artist {
        let key = discovery_name(name);
        if !key.is_empty() {
            seed_artist_keys.insert(key);
        }
    }
    for s in seed_songs {
        if !s.artist_key.is_empty() {
            seed_artist_keys.insert(s.artist_key.clone());
        }
    }

    let seed_bpm = seed_songs
        .iter()
        .find_map(|s| resolve_effective_bpm(sonic.get_meta(&s.id).and_then(|m| m.bpm), s.bpm));
    let seed_key = seed_songs.iter().find_map(|s| {
        sonic
            .get_meta(&s.id)
            .and_then(|m| m.camelot_key.as_deref())
            .and_then(CamelotKey::parse)
            .or(s.camelot_key)
    });
    let seed_energy = seed_songs
        .iter()
        .find_map(|s| sonic.get_meta(&s.id).and_then(|m| m.energy));
    let seed_rg_gain = seed_songs.iter().find_map(|s| s.rg_track_gain);
    let seed_year = seed_songs
        .iter()
        .map(|s| s.effective_year)
        .find(|&y| y > 0);

    let mut seed_genres = HashSet::new();
    let mut seed_moods = HashSet::new();
    let mut seed_languages = HashSet::new();
    let mut seed_groupings = HashSet::new();
    for s in seed_songs.iter().take(MAX_GRAPH_SEEDS) {
        for g in &s.genres {
            seed_genres.insert(g.clone());
        }
        for m in &s.moods {
            seed_moods.insert(m.clone());
        }
        for l in &s.languages {
            seed_languages.insert(l.clone());
        }
        for grp in &s.groupings {
            seed_groupings.insert(grp.clone());
        }
    }

    SeedProfile {
        v_session,
        seed_artist_keys,
        seed_bpm,
        seed_key,
        seed_energy,
        seed_rg_gain,
        seed_year,
        seed_genres,
        seed_moods,
        seed_languages,
        seed_groupings,
    }
}

#[allow(clippy::too_many_arguments)]
fn score_and_select<'a, R: Rng>(
    catalog: &'a [CatalogSong],
    catalog_domains: &[DomainScores],
    filters: &DiscoveryFilterSets,
    recent_played_ids: &[String],
    recent_skipped_ids: &[String],
    exclude_song_ids: &HashSet<&str>,
    seed_songs: &[&CatalogSong],
    extra_seed_artist: Option<&str>,
    graph: &GraphSignals,
    sonic: &SonicIndex,
    feel: EndlessFeel,
    count: usize,
    include_discovery: bool,
    now: DateTime<Utc>,
    rng: &mut R,
) -> (Vec<ScoredCandidate<'a>>, bool) {
    let idx_by_id: HashMap<&str, usize> = catalog
        .iter()
        .enumerate()
        .map(|(idx, s)| (s.id.as_str(), idx))
        .collect();

    // Fuse metadata domain scores with acoustically inferred Sonic v2 domain scores once per
    // catalog track so specialty boundaries and specialist-library escapes are consistent.
    let fused_domains: Vec<DomainScores> = catalog
        .iter()
        .enumerate()
        .map(|(idx, song)| {
            let meta = catalog_domains.get(idx).copied().unwrap_or_default();
            let semantic = sonic.get_meta(&song.id).and_then(|m| m.semantic.as_deref());
            fuse_sonic_domains(meta, semantic)
        })
        .collect();
    let domain_counts = count_domains(&fused_domains);
    let catalog_len = catalog.len();

    const SEED_RECENCY_WEIGHTS: [f32; 5] = [1.0, 0.55, 0.30, 0.15, 0.08];
    let mut seed_domains = DomainScores::default();
    let mut domain_w_sum = 0.0f32;
    let mut inst_num = 0.0f32;
    let mut inst_den = 0.0f32;
    for (pos, (idx, s)) in seed_songs
        .iter()
        .filter_map(|s| idx_by_id.get(s.id.as_str()).map(|&idx| (idx, *s)))
        .take(SEED_RECENCY_WEIGHTS.len())
        .enumerate()
    {
        let w = SEED_RECENCY_WEIGHTS[pos];
        let d = fused_domains[idx];
        seed_domains.kids += w * d.kids;
        seed_domains.musical += w * d.musical;
        seed_domains.ost += w * d.ost;
        seed_domains.holiday += w * d.holiday;
        seed_domains.spoken += w * d.spoken;
        domain_w_sum += w;
        if let Some(pi) = sonic
            .get_meta(&s.id)
            .and_then(|m| m.semantic.as_deref())
            .and_then(SonicSemanticMeta::p_instrumental)
        {
            inst_num += w * pi;
            inst_den += w;
        }
    }
    if domain_w_sum > 0.0 {
        seed_domains.kids /= domain_w_sum;
        seed_domains.musical /= domain_w_sum;
        seed_domains.ost /= domain_w_sum;
        seed_domains.holiday /= domain_w_sum;
        seed_domains.spoken /= domain_w_sum;
    }
    let seed_p_instrumental = (inst_den > 0.0).then(|| inst_num / inst_den);

    // Defense in depth: only IDs present in this caller's catalog may influence the session
    // centroid or skip repulsion in the process-wide SonicIndex.
    let owned_played_ids: Vec<String> = recent_played_ids
        .iter()
        .filter(|id| idx_by_id.contains_key(id.as_str()))
        .cloned()
        .collect();
    let owned_skipped_ids: Vec<String> = recent_skipped_ids
        .iter()
        .filter(|id| idx_by_id.contains_key(id.as_str()))
        .cloned()
        .collect();

    let recent_played_set: HashSet<&str> = owned_played_ids.iter().map(String::as_str).collect();
    let recent_skipped_set: HashSet<&str> = owned_skipped_ids.iter().map(String::as_str).collect();

    let skipped_artists: HashSet<String> = owned_skipped_ids
        .iter()
        .filter_map(|id| idx_by_id.get(id.as_str()).map(|&idx| &catalog[idx]))
        .map(|s| s.artist_key.clone())
        .filter(|k| !k.is_empty())
        .collect();

    let profile = build_seed_profile(
        seed_songs,
        &owned_played_ids,
        &owned_skipped_ids,
        extra_seed_artist,
        sonic,
    );

    let mut used_sonic = false;
    let mut scored: Vec<ScoredCandidate<'a>> = Vec::with_capacity(catalog.len());

    for (song_idx, song) in catalog.iter().enumerate() {
        // Hard bans (never relaxed).
        if !filters.allows_catalog_song(song, include_discovery) {
            continue;
        }
        if exclude_song_ids.contains(song.id.as_str()) {
            continue;
        }
        if recent_skipped_set.contains(song.id.as_str()) {
            continue;
        }

        let is_discovery =
            include_discovery && filters.pending(&song.id, &song.track_key, &song.path);

        let is_recent_played = recent_played_set.contains(song.id.as_str());
        let is_skipped_artist =
            !song.artist_key.is_empty() && skipped_artists.contains(&song.artist_key);

        // 1. Sonic cosine similarity.
        let sonic_score = profile
            .v_session
            .as_deref()
            .and_then(|q| sonic.cosine_to(q, &song.id))
            .map(|cos| cos.clamp(0.0, 1.0));
        if sonic_score.is_some() {
            used_sonic = true;
        }

        // 2. Graph affinity.
        let (graph_score, graph_kind) = score_graph(song, &profile.seed_artist_keys, graph);

        // 3. Genre / mood / language / grouping / related-tag affinity.
        let (tag_score, mood_matched) = score_tags(song, &profile, graph);

        // 4. Musical flow (BPM, Camelot key, energy/ReplayGain, era).
        let (flow_score, key_flow_score, bpm_flow_score) = score_flow(song, &profile, sonic);

        // 5. Personal taste & freshness.
        let (taste_score, is_forgotten_gem, is_favorite) = score_taste(song, now);

        // Auto-renormalized weighted combination.
        let (w_sonic, w_graph, w_tags, w_flow, w_taste) = if sonic_score.is_some() {
            (0.42f32, 0.26f32, 0.12f32, 0.10f32, 0.10f32)
        } else {
            (0.0f32, 0.48f32, 0.26f32, 0.12f32, 0.14f32)
        };

        let mut num = 0.0f32;
        let mut den = 0.0f32;
        let mut c_sonic = 0.0f32;
        let mut c_graph = 0.0f32;
        let mut c_tags = 0.0f32;
        let mut c_flow = 0.0f32;

        if let Some(v) = sonic_score {
            c_sonic = w_sonic * v;
            num += c_sonic;
            den += w_sonic;
        }
        if let Some(v) = graph_score {
            c_graph = w_graph * v;
            num += c_graph;
            den += w_graph;
        }
        if let Some(v) = tag_score {
            c_tags = w_tags * v;
            num += c_tags;
            den += w_tags;
        }
        if let Some(v) = flow_score {
            c_flow = w_flow * v;
            num += c_flow;
            den += w_flow;
        }
        let c_taste = w_taste * taste_score;
        num += c_taste;
        den += w_taste;

        let mut total = if den > 0.0 {
            (num / den).clamp(0.0, 1.0)
        } else {
            taste_score
        };

        if is_skipped_artist {
            total *= 0.15;
        }

        let cand_p_instrumental = sonic
            .get_meta(&song.id)
            .and_then(|m| m.semantic.as_deref())
            .and_then(SonicSemanticMeta::p_instrumental);
        total = apply_domain_boundary(
            total,
            seed_domains,
            fused_domains[song_idx],
            seed_p_instrumental,
            cand_p_instrumental,
            &domain_counts,
            catalog_len,
        );

        let reason_label = pick_reason_label(
            sonic_score,
            c_sonic,
            graph_kind,
            c_graph,
            mood_matched,
            c_tags,
            key_flow_score,
            bpm_flow_score,
            c_flow,
            is_forgotten_gem,
            is_favorite,
            c_taste,
        );

        scored.push(ScoredCandidate {
            song,
            is_discovery,
            score: total,
            reason_label,
            graph_kind,
            is_recent_played,
            is_skipped_artist,
        });
    }

    scored.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.song.id.cmp(&b.song.id))
    });

    // Initialize rolling artist & album cooldown windows from recent played seeds.
    let mut artist_window: VecDeque<String> = VecDeque::new();
    let mut album_window: VecDeque<String> = VecDeque::new();
    for s in seed_songs.iter().rev() {
        if !s.artist_key.is_empty() {
            push_window(&mut artist_window, s.artist_key.clone(), ARTIST_COOLDOWN_WINDOW);
        }
        if !s.album_key.is_empty() {
            push_window(&mut album_window, s.album_key.clone(), ALBUM_COOLDOWN_WINDOW);
        }
    }
    if let Some(extra) = extra_seed_artist {
        let key = discovery_name(extra);
        if !key.is_empty() && !artist_window.iter().any(|a| a == &key) {
            push_window(&mut artist_window, key, ARTIST_COOLDOWN_WINDOW);
        }
    }

    let (top_n, temp) = match feel {
        EndlessFeel::Tight => (12usize, 0.08f32),
        EndlessFeel::Balanced => (30usize, 0.20f32),
        EndlessFeel::Adventurous => (60usize, 0.42f32),
    };

    let mut chosen: Vec<ScoredCandidate<'a>> = Vec::with_capacity(count);
    let mut used_indices = vec![false; scored.len()];

    while chosen.len() < count {
        // Progressive relaxation:
        // Tier 0: artist cooldown + album cooldown + skip-artist ban + exclude recent played
        // Tier 1: relax album cooldown
        // Tier 2: relax artist cooldown (still honor skip-artist ban + exclude recent played)
        // Tier 3: relax recent played + skip-artist ban (tiny library last resort)
        let mut picked_idx: Option<usize> = None;
        for tier in 0..=3u8 {
            let mut pool: Vec<usize> = Vec::new();
            for (idx, cand) in scored.iter().enumerate() {
                if used_indices[idx] {
                    continue;
                }
                if tier < 3 && (cand.is_recent_played || cand.is_skipped_artist) {
                    continue;
                }
                if tier < 2
                    && !cand.song.artist_key.is_empty()
                    && artist_window.iter().any(|a| a == &cand.song.artist_key)
                {
                    continue;
                }
                if tier < 1
                    && !cand.song.album_key.is_empty()
                    && album_window.iter().any(|a| a == &cand.song.album_key)
                {
                    continue;
                }
                pool.push(idx);
                if pool.len() >= top_n {
                    break;
                }
            }

            if !pool.is_empty() {
                picked_idx = Some(softmax_sample(&scored, &pool, temp, rng));
                break;
            }
        }

        let Some(idx) = picked_idx else {
            break;
        };
        used_indices[idx] = true;
        let pick = scored[idx].clone();
        if !pick.song.artist_key.is_empty() {
            push_window(
                &mut artist_window,
                pick.song.artist_key.clone(),
                ARTIST_COOLDOWN_WINDOW,
            );
        }
        if !pick.song.album_key.is_empty() {
            push_window(
                &mut album_window,
                pick.song.album_key.clone(),
                ALBUM_COOLDOWN_WINDOW,
            );
        }
        chosen.push(pick);
    }

    (chosen, used_sonic)
}

fn apply_domain_boundary(
    score: f32,
    seed: DomainScores,
    cand: DomainScores,
    seed_p_instrumental: Option<f32>,
    cand_p_instrumental: Option<f32>,
    counts: &DomainCounts,
    catalog_len: usize,
) -> f32 {
    let seed_kids = seed.kids >= 0.55;
    let seed_musical = seed.musical >= 0.55;
    let seed_holiday = seed.holiday >= 0.55;
    let seed_spoken = seed.spoken >= 0.45;
    let is_specialty_seed = seed_kids || seed_musical || seed_holiday || seed_spoken;

    let mut mult = 1.0f32;
    let mut matches_seed_specialty = false;

    if is_specialty_seed {
        // Kids and musical are friendly siblings so Disney / kids sessions stay cohesive.
        let matches_kids_musical =
            (seed_kids || seed_musical) && (cand.kids >= 0.55 || cand.musical >= 0.55);
        let matches_holiday = seed_holiday && cand.holiday >= 0.55;
        let matches_spoken = seed_spoken && cand.spoken >= 0.45;
        matches_seed_specialty = matches_kids_musical || matches_holiday || matches_spoken;

        if !matches_seed_specialty {
            mult = mult.min(0.30);
        }

        // Still guard against unrelated foreign specialty domains.
        if !seed_kids && !seed_musical {
            if seed.kids < 0.45 && cand.kids >= 0.55 {
                let escape = counts.has_specialist_escape(catalog_len, counts.kids);
                mult = mult.min(if escape { 0.50 } else { 0.08 });
            }
            if seed.musical < 0.45 && cand.musical >= 0.55 {
                let escape = counts.has_specialist_escape(catalog_len, counts.musical);
                mult = mult.min(if escape { 0.50 } else { 0.12 });
            }
        }
        if seed.holiday < 0.45 && cand.holiday >= 0.55 {
            let escape = counts.has_specialist_escape(catalog_len, counts.holiday);
            mult = mult.min(if escape { 0.50 } else { 0.08 });
        }
        if seed.spoken < 0.45 && cand.spoken >= 0.45 {
            let escape = counts.has_specialist_escape(catalog_len, counts.spoken);
            mult = mult.min(if escape { 0.50 } else { 0.08 });
        }
    } else {
        // Mainstream seed vs specialty candidates.
        if seed.kids < 0.45 && cand.kids >= 0.55 {
            let escape = counts.has_specialist_escape(catalog_len, counts.kids);
            mult = mult.min(if escape { 0.50 } else { 0.08 });
        }
        if seed.holiday < 0.45 && cand.holiday >= 0.55 {
            let escape = counts.has_specialist_escape(catalog_len, counts.holiday);
            mult = mult.min(if escape { 0.50 } else { 0.08 });
        }
        if seed.spoken < 0.45 && cand.spoken >= 0.45 {
            let escape = counts.has_specialist_escape(catalog_len, counts.spoken);
            mult = mult.min(if escape { 0.50 } else { 0.08 });
        }
        if seed.musical < 0.45 && cand.musical >= 0.55 {
            let escape = counts.has_specialist_escape(catalog_len, counts.musical);
            mult = mult.min(if escape { 0.50 } else { 0.12 });
        }
    }

    // OST boundary: allow freely for OST seeds and matching specialty siblings (e.g. Disney OSTs
    // during a Disney musical session); otherwise relax when both seed and candidate are
    // instrumental or on specialist OST libraries.
    if !matches_seed_specialty && seed.ost < 0.45 && cand.ost >= 0.55 {
        let both_instrumental = seed_p_instrumental.is_some_and(|p| p >= 0.60)
            && cand_p_instrumental.is_some_and(|p| p >= 0.60);
        let ost_mult = if both_instrumental {
            0.85
        } else if counts.has_specialist_escape(catalog_len, counts.ost) {
            0.65
        } else {
            0.45
        };
        mult = mult.min(ost_mult);
    }

    let boost = if matches_seed_specialty && mult >= 1.0 {
        0.08
    } else {
        0.0
    };
    (score * mult + boost).clamp(0.0, 1.0)
}

fn push_window(window: &mut VecDeque<String>, value: String, max_len: usize) {
    if window.len() >= max_len {
        window.pop_front();
    }
    window.push_back(value);
}

fn softmax_sample<R: Rng>(
    scored: &[ScoredCandidate<'_>],
    pool: &[usize],
    temp: f32,
    rng: &mut R,
) -> usize {
    if pool.len() == 1 {
        return pool[0];
    }
    let max_score = pool
        .iter()
        .map(|&idx| scored[idx].score)
        .fold(f32::NEG_INFINITY, f32::max);
    let inv_t = 1.0 / temp.max(1e-4);
    let mut weights: Vec<f64> = Vec::with_capacity(pool.len());
    let mut total = 0.0f64;
    for &idx in pool {
        let w = f64::from(((scored[idx].score - max_score) * inv_t).exp());
        total += w;
        weights.push(w);
    }
    if !total.is_finite() || total <= 0.0 {
        return pool[0];
    }
    let mut target = rng.random::<f64>() * total;
    for (&idx, &w) in pool.iter().zip(weights.iter()) {
        if target <= w {
            return idx;
        }
        target -= w;
    }
    *pool.last().unwrap_or(&pool[0])
}

fn score_graph(
    song: &CatalogSong,
    seed_artist_keys: &HashSet<String>,
    graph: &GraphSignals,
) -> (Option<f32>, GraphKind) {
    if let Some(mbid) = song.mbz_recording_id.as_deref() {
        if let Some(&s) = graph
            .similar_recording_mbids
            .get(&mbid.trim().to_ascii_lowercase())
        {
            return (Some(s.clamp(0.0, 1.0)), GraphKind::Recording);
        }
    }
    if let Some(&s) = graph.similar_recording_keys.get(&song.track_key) {
        return (Some(s.clamp(0.0, 1.0)), GraphKind::Recording);
    }
    if let Some(&s) = graph.similar_artists.get(&song.artist_key) {
        return (Some(s.clamp(0.0, 1.0)), GraphKind::SimilarArtist);
    }
    if !song.artist_key.is_empty() && seed_artist_keys.contains(&song.artist_key) {
        return (Some(0.35), GraphKind::SameArtist);
    }
    if graph.has_graph_edges() {
        (Some(0.0), GraphKind::None)
    } else {
        (None, GraphKind::None)
    }
}

fn score_tags(
    song: &CatalogSong,
    profile: &SeedProfile,
    graph: &GraphSignals,
) -> (Option<f32>, bool) {
    let mut num = 0.0f32;
    let mut den = 0.0f32;
    let mut mood_matched = false;

    if !profile.seed_genres.is_empty() && !song.genres.is_empty() {
        let exact = set_overlap(&song.genres, &profile.seed_genres);
        let genre_val = if exact > 0.0 {
            exact
        } else if song
            .genres
            .iter()
            .any(|g| graph.related_tags.contains(g))
        {
            0.55
        } else {
            0.0
        };
        num += 0.50 * genre_val;
        den += 0.50;
    }

    if !profile.seed_moods.is_empty() && !song.moods.is_empty() {
        let overlap = set_overlap(&song.moods, &profile.seed_moods);
        let mood_val = if overlap > 0.0 {
            mood_matched = true;
            overlap
        } else if song.moods.iter().any(|m| graph.related_tags.contains(m)) {
            0.45
        } else {
            0.0
        };
        num += 0.30 * mood_val;
        den += 0.30;
    }

    if !profile.seed_languages.is_empty() && !song.languages.is_empty() {
        let overlap = set_overlap(&song.languages, &profile.seed_languages);
        num += 0.10 * overlap;
        den += 0.10;
    }

    if !profile.seed_groupings.is_empty() && !song.groupings.is_empty() {
        let overlap = set_overlap(&song.groupings, &profile.seed_groupings);
        num += 0.10 * overlap;
        den += 0.10;
    }

    if den > 0.0 {
        (Some((num / den).clamp(0.0, 1.0)), mood_matched)
    } else {
        (None, false)
    }
}

fn set_overlap(candidate_items: &[String], seed_set: &HashSet<String>) -> f32 {
    if candidate_items.is_empty() || seed_set.is_empty() {
        return 0.0;
    }
    let matches = candidate_items
        .iter()
        .filter(|item| seed_set.contains(*item))
        .count();
    if matches == 0 {
        return 0.0;
    }
    let denom = candidate_items.len().min(seed_set.len()).max(1) as f32;
    (matches as f32 / denom).clamp(0.0, 1.0)
}

fn score_flow(
    song: &CatalogSong,
    profile: &SeedProfile,
    sonic: &SonicIndex,
) -> (Option<f32>, f32, f32) {
    let mut sum = 0.0f32;
    let mut count = 0u32;
    let mut key_score = 0.0f32;
    let mut bpm_score = 0.0f32;

    let cand_meta = sonic.get_meta(&song.id);
    let cand_bpm = resolve_effective_bpm(cand_meta.and_then(|m| m.bpm), song.bpm);
    if let (Some(sb), Some(cb)) = (profile.seed_bpm, cand_bpm) {
        bpm_score = bpm_compatibility(sb, cb);
        sum += bpm_score;
        count += 1;
    }

    let cand_key = cand_meta
        .and_then(|m| m.camelot_key.as_deref())
        .and_then(CamelotKey::parse)
        .or(song.camelot_key);
    if let (Some(sk), Some(ck)) = (profile.seed_key, cand_key) {
        key_score = sk.compatibility(ck);
        sum += key_score;
        count += 1;
    }

    let cand_energy = cand_meta.and_then(|m| m.energy);
    if let (Some(se), Some(ce)) = (profile.seed_energy, cand_energy) {
        let energy_compat = (1.0 - (se - ce).abs()).clamp(0.0, 1.0);
        sum += energy_compat;
        count += 1;
    } else if let (Some(srg), Some(crg)) = (profile.seed_rg_gain, song.rg_track_gain) {
        let diff_db = (srg - crg).abs();
        let rg_compat = (1.0 - diff_db / 8.0).clamp(0.0, 1.0);
        sum += rg_compat;
        count += 1;
    }

    if let Some(sy) = profile.seed_year {
        if song.effective_year > 0 {
            let diff = (sy as i32 - song.effective_year as i32).abs() as f32;
            let era_compat = (1.0 - diff / 25.0).clamp(0.0, 1.0);
            sum += era_compat;
            count += 1;
        }
    }

    if count > 0 {
        (Some((sum / count as f32).clamp(0.0, 1.0)), key_score, bpm_score)
    } else {
        (None, 0.0, 0.0)
    }
}

fn score_taste(song: &CatalogSong, now: DateTime<Utc>) -> (f32, bool, bool) {
    let mut score = 0.50f32;
    let is_favorite = song.starred || song.rating >= 4;

    if song.starred {
        score += 0.25;
    }
    match song.rating {
        5 => score += 0.30,
        4 => score += 0.20,
        2 => score -= 0.30,
        _ => {}
    }

    let mut is_forgotten_gem = false;
    if let Some(played_at) = song.play_date {
        let age = now.signed_duration_since(played_at);
        if age < chrono::Duration::hours(24) {
            score -= 0.50;
        } else if age < chrono::Duration::days(7) {
            score -= 0.20;
        } else if is_favorite && age > chrono::Duration::days(60) {
            score += 0.20;
            is_forgotten_gem = true;
        }
    }

    (score.clamp(0.0, 1.0), is_forgotten_gem, is_favorite)
}

#[allow(clippy::too_many_arguments)]
fn pick_reason_label(
    sonic_score: Option<f32>,
    c_sonic: f32,
    graph_kind: GraphKind,
    c_graph: f32,
    mood_matched: bool,
    c_tags: f32,
    key_flow_score: f32,
    bpm_flow_score: f32,
    c_flow: f32,
    is_forgotten_gem: bool,
    is_favorite: bool,
    c_taste: f32,
) -> &'static str {
    let mut best_label = "Similar vibe";
    let mut best_contrib = -1.0f32;

    if let Some(sv) = sonic_score {
        if c_sonic > best_contrib && sv >= 0.45 {
            best_contrib = c_sonic;
            best_label = if sv >= 0.72 {
                "Similar sound"
            } else {
                "Similar vibe"
            };
        }
    }

    if graph_kind != GraphKind::None && c_graph > best_contrib {
        best_contrib = c_graph;
        best_label = match graph_kind {
            GraphKind::Recording => "Similar vibe",
            GraphKind::SimilarArtist => "Related artist",
            GraphKind::SameArtist => "Similar vibe",
            GraphKind::None => "Similar vibe",
        };
    }

    if c_tags > best_contrib {
        best_contrib = c_tags;
        best_label = if mood_matched {
            "Same mood"
        } else {
            "Similar vibe"
        };
    }

    if c_flow > best_contrib && (key_flow_score >= 0.5 || bpm_flow_score >= 0.5) {
        best_contrib = c_flow;
        best_label = if key_flow_score >= bpm_flow_score && key_flow_score >= 0.7 {
            "Harmonic flow"
        } else {
            "Smooth tempo flow"
        };
    }

    if c_taste > best_contrib {
        best_label = if is_forgotten_gem {
            "Forgotten gem"
        } else if is_favorite {
            "From your favorites"
        } else {
            "Similar vibe"
        };
    }

    best_label
}

/// Generates the next batch of Endless continuation tracks for `ctx`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn next_tracks_in(
    deadline: Instant,
    navidrome: &dyn NavidromeOf,
    knowledge: &dyn MusicKnowledge,
    deezer: Option<&DeezerClient>,
    db: &SqlitePool,
    sonic_index: &RwLock<SonicIndex>,
    ctx: &UserCtx,
    settings: &UserSettings,
    req: &EndlessRequest,
) -> Result<EndlessResponse, Failure> {
    let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck).await?;
    let user_catalog = fetch_user_catalog_cached(&ctx.user_id, &navi)
        .await
        .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))?;

    let filters = load_discovery_filter_sets(Some(db), &ctx.user_id).await;

    let feel = req
        .feel
        .unwrap_or_else(|| EndlessFeel::from_str_lossy(&settings.endless_feel));
    let count = req
        .count
        .unwrap_or_else(|| settings.endless_batch_size.clamp(1, 20) as usize)
        .clamp(1, 50);
    let include_discovery = req
        .include_discovery
        .unwrap_or(settings.endless_include_discovery);

    // Scope client-supplied seed IDs strictly to this user's own catalog so foreign song IDs
    // can never probe vectors belonging to another household user in the shared SonicIndex.
    let recent_played: Vec<String> = req
        .recent_played_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| {
            !s.is_empty()
                && user_catalog
                    .get(s)
                    .is_some_and(|song| filters.allows_catalog_song(song, include_discovery))
        })
        .take(MAX_RECENT_SEEDS)
        .map(ToOwned::to_owned)
        .collect();
    let recent_skipped: Vec<String> = req
        .recent_skipped_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && user_catalog.by_id.contains_key(*s))
        .take(MAX_RECENT_SEEDS)
        .map(ToOwned::to_owned)
        .collect();

    let seed_songs: Vec<&CatalogSong> = recent_played
        .iter()
        .filter_map(|id| user_catalog.get(id))
        .collect();

    let graph = gather_graph_signals(
        knowledge,
        deezer,
        &seed_songs,
        None,
        deadline.min(Instant::now() + GRAPH_TIMEOUT),
    )
    .await;

    let exclude_set: HashSet<&str> = req
        .exclude_song_ids
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();

    let (selected, used_sonic) = {
        let sonic_guard = sonic_index.read().unwrap_or_else(|e| e.into_inner());
        let mut rng = rand::rng();
        score_and_select(
            &user_catalog.songs,
            &user_catalog.domains,
            &filters,
            &recent_played,
            &recent_skipped,
            &exclude_set,
            &seed_songs,
            None,
            &graph,
            &sonic_guard,
            feel,
            count,
            include_discovery,
            Utc::now(),
            &mut rng,
        )
    };

    let tracks = selected
        .into_iter()
        .map(|cand| EndlessTrack {
            song_id: cand.song.id.clone(),
            title: cand.song.title.clone(),
            artist: cand.song.artist.clone(),
            album: (!cand.song.album.is_empty()).then(|| cand.song.album.clone()),
            album_id: cand.song.album_id.clone(),
            cover_art_id: cand.song.cover_art_id.clone(),
            duration: cand.song.duration,
            rating: cand.song.rating,
            starred: cand.song.starred,
            is_discovery: cand.is_discovery,
            reason_label: cand.reason_label.to_string(),
            replay_gain: cand.song.replay_gain,
            score: cand.score,
            suffix: cand.song.suffix.clone(),
            content_type: cand.song.content_type.clone(),
        })
        .collect();

    Ok(EndlessResponse {
        tracks,
        feel,
        used_sonic,
    })
}

/// Unified Start Radio backed by the same Sonic + Graph + rich metadata scorer as Endless.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_radio_in(
    deadline: Instant,
    navidrome: &dyn NavidromeOf,
    knowledge: &dyn MusicKnowledge,
    deezer: Option<&DeezerClient>,
    db: Option<&SqlitePool>,
    sonic_index: &RwLock<SonicIndex>,
    ctx: &UserCtx,
    settings: &UserSettings,
    req: &SeedRadioRequest,
) -> Result<SeedRadioResponse, Failure> {
    let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck).await?;
    let limit = req.limit.unwrap_or(20).clamp(5, 50);

    let (mut seed_artist, mut seed_track, mut seed_mbid) = (
        req.seed_artist.clone().filter(|s| !s.trim().is_empty()),
        req.seed_track.clone().filter(|s| !s.trim().is_empty()),
        req.seed_artist_mbid.clone().filter(|s| !s.trim().is_empty()),
    );

    let mut owned_tracks: Vec<SeedRadioTrack> = Vec::new();
    let mut seed_song_ids: Vec<String> = Vec::new();
    let mut owned_keys: HashSet<String> = HashSet::new();
    let mut fetched_seed_song = None;
    let explicit_id = req
        .seed_song_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(song_id) = explicit_id {
        if let Some(song) = navi
            .get_song(song_id)
            .await
            .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))?
        {
            if seed_artist.is_none() {
                seed_artist = song.artist.clone();
            }
            if seed_track.is_none() {
                seed_track = Some(song.title.clone());
            }
            fetched_seed_song = Some(song);
        }
    }

    let seed_artist = seed_artist.ok_or_else(|| {
        Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "Provide seed_song_id or seed_artist to start Radio",
        )
    })?;

    let user_catalog = fetch_user_catalog_cached(&ctx.user_id, &navi)
        .await
        .map_err(|e| navidrome_failure(Stage::LibraryCheck, &e))?;
    let catalog = &user_catalog.songs;
    let mut filters = load_discovery_filter_sets(db, &ctx.user_id).await;

    let seed_artist_key = discovery_name(&seed_artist);
    let include_discovery = settings.endless_include_discovery;

    // Both the live song and the owned catalog entry must qualify. Record a live rejection
    // in the request's exclusions so a stale catalog cannot reintroduce it on any other path.
    if let Some(song) = fetched_seed_song {
        let artist_name = song.artist.clone().unwrap_or_default();
        let song_track_key = CandidateSet::key(&artist_name, &song.title);
        let song_path = song.path.as_deref().unwrap_or("");
        let catalog_entry = user_catalog.get(&song.id);
        if song.user_rating == Some(1) && catalog_entry.is_some_and(|s| s.rating != 1) {
            // This request still owns its snapshot. Future refills and artist-only stations
            // must read the new rating without waiting for the catalog's normal expiry.
            invalidate_user_catalog_cache(&ctx.user_id);
        }
        if !filters.allows(
            &song.id,
            &song_track_key,
            song_path,
            song.user_rating.unwrap_or_default(),
            include_discovery,
        ) || !catalog_entry.is_some_and(|s| filters.allows_catalog_song(s, include_discovery))
        {
            filters.excluded.song_ids.insert(song.id);
        } else {
            seed_song_ids.push(song.id.clone());
            owned_keys.insert(song_track_key);
            owned_tracks.push(SeedRadioTrack {
                song_id: song.id.clone(),
                title: song.title,
                artist: artist_name.clone(),
                album: song.album,
                album_id: song.album_id.filter(|s| !s.trim().is_empty()),
                cover_art_id: Some(song.id),
                duration: song.duration,
                rating: song.user_rating.filter(|&r| r > 0),
                starred: song.starred.is_some(),
                replay_gain: song.replay_gain,
                reason_label: Some("Radio seed".to_string()),
                reason: CandidateReason::RadioSeed {
                    seed_artist: artist_name,
                },
                suffix: song
                    .suffix
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_ascii_lowercase())
                    .or_else(|| catalog_entry.and_then(|c| c.suffix.clone())),
                content_type: song
                    .content_type
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| catalog_entry.and_then(|c| c.content_type.clone())),
            });
        }
    } else if let Some(id) = explicit_id {
        filters.excluded.song_ids.insert(id.to_string());
    }

    // Locate eligible tracks by title or artist when no explicit seed was accepted.
    if seed_song_ids.is_empty() {
        let is_allowed_seed =
            |song: &CatalogSong| filters.allows_catalog_song(song, include_discovery);
        if let Some(ref track_name) = seed_track {
            let target_key = CandidateSet::key(&seed_artist, track_name);
            if let Some(found) = catalog
                .iter()
                .find(|s| s.track_key == target_key && is_allowed_seed(s))
            {
                seed_song_ids.push(found.id.clone());
                owned_keys.insert(found.track_key.clone());
                owned_tracks.push(catalog_song_to_radio_track(
                    found,
                    "Radio seed".to_string(),
                    CandidateReason::RadioSeed {
                        seed_artist: seed_artist.clone(),
                    },
                ));
            }
        }
        if seed_song_ids.is_empty() {
            let mut artist_tracks: Vec<&CatalogSong> = catalog
                .iter()
                .filter(|s| s.artist_key == seed_artist_key && is_allowed_seed(s))
                .collect();
            artist_tracks.sort_by(|a, b| {
                b.starred
                    .cmp(&a.starred)
                    .then_with(|| b.rating.cmp(&a.rating))
                    .then_with(|| b.play_count.cmp(&a.play_count))
                    .then_with(|| a.id.cmp(&b.id))
            });
            for s in artist_tracks.into_iter().take(3) {
                seed_song_ids.push(s.id.clone());
            }
        }
    }

    let seed_songs: Vec<&CatalogSong> = seed_song_ids
        .iter()
        .filter_map(|id| user_catalog.get(id))
        .collect();

    // Resolve the main artist once, alongside the other lookups. Prefer an ID from the
    // selected songs so an unavailable search service cannot hide a known artist.
    if seed_mbid.is_none() {
        seed_mbid = seed_songs
            .iter()
            .filter(|s| s.artist_key == seed_artist_key)
            .find_map(|s| s.mbz_artist_id.clone());
    }
    let (mut graph, primary_neighbours) = tokio::join!(
        gather_graph_signals(
            knowledge,
            deezer,
            &seed_songs,
            Some(&seed_artist_key),
            deadline.min(Instant::now() + RADIO_GRAPH_TIMEOUT),
        ),
        async {
            let mbid = match seed_mbid {
                Some(id) => Some(id),
                None => optional_lookup(
                    deadline.min(Instant::now() + RADIO_RESOLVE_TIMEOUT),
                    knowledge.resolve_artist(&seed_artist),
                )
                .await
                .flatten(),
            };
            let Some(mbid) = mbid else {
                return Vec::new();
            };
            optional_lookup(
                deadline.min(Instant::now() + RADIO_GRAPH_TIMEOUT),
                knowledge.similar_artists(&seed_artist, &mbid, 12),
            )
            .await
            .unwrap_or_default()
        }
    );

    for neighbour in &primary_neighbours {
        let n_key = discovery_name(&neighbour.artist.name);
        if !n_key.is_empty() {
            let score = (neighbour.score as f32).clamp(0.0, 1.0);
            graph
                .similar_artists
                .entry(n_key)
                .and_modify(|s| *s = s.max(score))
                .or_insert(score);
        }
    }

    let remaining = limit.saturating_sub(owned_tracks.len());
    if remaining > 0 {
        let already_in_radio: HashSet<&str> =
            owned_tracks.iter().map(|t| t.song_id.as_str()).collect();
        let feel = EndlessFeel::from_str_lossy(&settings.endless_feel);

        let (selected, _used_sonic) = {
            let sonic_guard = sonic_index.read().unwrap_or_else(|e| e.into_inner());
            let mut rng = rand::rng();
            score_and_select(
                catalog,
                &user_catalog.domains,
                &filters,
                &seed_song_ids,
                &[],
                &already_in_radio,
                &seed_songs,
                Some(&seed_artist),
                &graph,
                &sonic_guard,
                feel,
                remaining,
                include_discovery,
                Utc::now(),
                &mut rng,
            )
        };

        for cand in selected {
            if !owned_keys.insert(cand.song.track_key.clone()) {
                continue;
            }
            let reason = if cand.song.artist_key == seed_artist_key {
                CandidateReason::MoreFromArtist {
                    artist: seed_artist.clone(),
                }
            } else if cand.graph_kind == GraphKind::SimilarArtist {
                CandidateReason::SimilarArtist {
                    seed_artist: seed_artist.clone(),
                    artist: cand.song.artist.clone(),
                }
            } else {
                CandidateReason::RadioSeed {
                    seed_artist: seed_artist.clone(),
                }
            };
            owned_tracks.push(catalog_song_to_radio_track(
                cand.song,
                cand.reason_label.to_string(),
                reason,
            ));
        }
    }

    // Only fetch remote prefetch candidates when the owned library did not already fill `limit`,
    // and run them in parallel under a strict 500ms total timeout.
    let mut prefetch_candidates: Vec<Candidate> = Vec::new();
    if owned_tracks.len() < limit && !primary_neighbours.is_empty() && Instant::now() < deadline {
        let targets: Vec<_> = primary_neighbours
            .iter()
            .filter_map(|n| n.artist.mbid.as_deref().map(|mbid| (n, mbid)))
            .take(MAX_PREFETCH_CANDIDATES)
            .collect();

        let cutoff = deadline.min(Instant::now() + RADIO_PREFETCH_TIMEOUT);
        let top_futs = targets.iter().map(|&(neighbour, n_mbid)| async move {
            let tracks = optional_lookup(cutoff, knowledge.artist_top_tracks(n_mbid, 3))
                .await
                .unwrap_or_default();
            (neighbour, tracks)
        });

        let results = futures::future::join_all(top_futs).await;
        let library_keys: HashSet<&str> = catalog.iter().map(|s| s.track_key.as_str()).collect();
        let mut seen_prefetch: HashSet<String> = HashSet::new();
        for (neighbour, top) in results {
            if prefetch_candidates.len() >= MAX_PREFETCH_CANDIDATES {
                break;
            }
            for tr in top {
                let key = CandidateSet::key(&tr.artist.name, &tr.title);
                if !library_keys.contains(key.as_str())
                    && !owned_keys.contains(&key)
                    && seen_prefetch.insert(key)
                {
                    prefetch_candidates.push(Candidate {
                        artist: tr.artist.name.clone(),
                        track: tr.title,
                        album: tr.album,
                        mbid: tr.mbid,
                        score: neighbour.score,
                        signals: vec!["seed_radio_similar".into()],
                        source: "seed_radio".into(),
                        artist_listener_count: None,
                        primary_genre: None,
                        release_year: None,
                        artist_mbid: tr.artist.mbid,
                        reason: Some(CandidateReason::SimilarArtist {
                            seed_artist: seed_artist.clone(),
                            artist: tr.artist.name,
                        }),
                        culture_bucket: Some(CultureBucket::TasteWildcard),
                    });
                    break;
                }
            }
        }
    }

    let seed_label = match seed_track {
        Some(track) => format!("{seed_artist} - {track}"),
        None => seed_artist,
    };

    Ok(SeedRadioResponse {
        radio_id: Uuid::new_v4().to_string(),
        seed_label,
        owned_tracks,
        prefetch_candidates,
    })
}

fn catalog_song_to_radio_track(
    song: &CatalogSong,
    reason_label: String,
    reason: CandidateReason,
) -> SeedRadioTrack {
    SeedRadioTrack {
        song_id: song.id.clone(),
        title: song.title.clone(),
        artist: song.artist.clone(),
        album: (!song.album.is_empty()).then(|| song.album.clone()),
        album_id: song.album_id.clone(),
        cover_art_id: song.cover_art_id.clone(),
        duration: (song.duration > 0).then_some(song.duration as u32),
        rating: (song.rating > 0).then_some(song.rating),
        starred: song.starred,
        replay_gain: song.replay_gain,
        reason_label: Some(reason_label),
        reason,
        suffix: song.suffix.clone(),
        content_type: song.content_type.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::UserId;
    use crate::core::{folder_of, test_ctx};
    use crate::db::test_db;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::{subsonic_ok, NavidromeStub};
    use async_trait::async_trait;
    use rand::{rngs::StdRng, SeedableRng};
    use shared::recommendation::{ArtistRef, Neighbour, RecordingFacts, TrackRef, WeightedTag};
    use soulbeet::engine::content_class::{
        score_catalog_domains_with_album_propagation, DomainTrackRef,
    };
    use soulbeet::knowledge::KnowledgeError;
    use soulbeet::sonic::SonicTrackEntry;
    use soulbeet::traits::TagOp;

    fn catalog_domains_for(catalog: &[CatalogSong]) -> Vec<DomainScores> {
        let refs: Vec<DomainTrackRef<'_>> = catalog
            .iter()
            .map(|song| DomainTrackRef {
                title: &song.title,
                artist: &song.artist,
                album: &song.album,
                album_id: song.album_id.as_deref(),
                genres: &song.genres,
                moods: &song.moods,
                groupings: &song.groupings,
                path: &song.path,
                pack_slug: None,
            })
            .collect();
        score_catalog_domains_with_album_propagation(&refs)
    }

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

    #[derive(Default)]
    struct StubKnowledge {
        similar_artists: HashMap<String, Vec<Neighbour>>,
        resolve_delay: Duration,
        similar_delay: Duration,
    }

    impl StubKnowledge {
        fn empty() -> Self {
            Self::default()
        }
    }

    #[async_trait]
    impl MusicKnowledge for StubKnowledge {
        fn name(&self) -> &'static str {
            "stub"
        }

        async fn resolve_artist(&self, name: &str) -> Result<Option<String>, KnowledgeError> {
            if !self.resolve_delay.is_zero() {
                tokio::time::sleep(self.resolve_delay).await;
            }
            Ok(self
                .similar_artists
                .contains_key(name)
                .then(|| format!("mb-{}", discovery_name(name))))
        }

        async fn similar_artists(
            &self,
            seed_name: &str,
            _seed_mbid: &str,
            limit: usize,
        ) -> Result<Vec<Neighbour>, KnowledgeError> {
            if !self.similar_delay.is_zero() {
                tokio::time::sleep(self.similar_delay).await;
            }
            Ok(self
                .similar_artists
                .get(seed_name)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .take(limit)
                .collect())
        }

        async fn artist_top_tracks(
            &self,
            _artist_mbid: &str,
            _limit: usize,
        ) -> Result<Vec<TrackRef>, KnowledgeError> {
            Ok(Vec::new())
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
            Ok(Vec::new())
        }

        async fn tag_tracks(&self, _: &str, _: usize) -> Result<Vec<TrackRef>, KnowledgeError> {
            Ok(Vec::new())
        }

        async fn multi_tag_tracks(
            &self,
            _: &[&str],
            _: TagOp,
            _: Option<(u8, u8)>,
            _: usize,
        ) -> Result<Vec<TrackRef>, KnowledgeError> {
            Ok(Vec::new())
        }

        async fn recordings(
            &self,
            _: &[String],
        ) -> Result<HashMap<String, RecordingFacts>, KnowledgeError> {
            Ok(HashMap::new())
        }
    }

    fn make_song(id: &str, artist: &str, album: &str, title: &str) -> CatalogSong {
        CatalogSong {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            artist_key: discovery_name(artist),
            album: album.into(),
            album_key: discovery_name(album),
            album_id: Some(format!("alb-{album}")),
            cover_art_id: Some(id.into()),
            duration: 210,
            rating: 0,
            starred: false,
            starred_at: None,
            play_count: 0,
            play_date: None,
            created_at: None,
            updated_at: None,
            path: format!("{artist}/{album}/{title}.flac"),
            mbz_recording_id: None,
            mbz_artist_id: None,
            native_library: None,
            replay_gain: None,
            rg_track_gain: None,
            bpm: None,
            camelot_key: None,
            year: 2020,
            effective_year: 2020,
            bit_rate: 0,
            size: 0,
            track_number: 0,
            genres: vec!["electronic".into()],
            raw_genres: vec!["Electronic".into()],
            moods: vec![],
            languages: vec![],
            groupings: vec![],
            track_key: CandidateSet::key(artist, title),
            suffix: Some("flac".into()),
            content_type: None,
        }
    }

    #[test]
    fn one_star_rating_is_hard_banned_even_in_tiny_library() {
        let seed = make_song("s-seed", "Artist A", "Alb A", "Seed");
        let mut hated = make_song("s-hate", "Artist B", "Alb B", "Bad Track");
        hated.rating = 1;
        let ok = make_song("s-ok", "Artist C", "Alb C", "Good Track");
        let catalog = vec![seed, hated, ok];

        let mut rng = StdRng::seed_from_u64(0xE1D1_0001);
        let seed_refs = vec![&catalog[0]];
        let domains = catalog_domains_for(&catalog);
        let (picked, _) = score_and_select(
            &catalog,
            &domains,
            &DiscoveryFilterSets::default(),
            &["s-seed".into()],
            &[],
            &HashSet::from(["s-seed"]),
            &seed_refs,
            None,
            &GraphSignals::default(),
            &SonicIndex::default(),
            EndlessFeel::Balanced,
            5,
            false,
            Utc::now(),
            &mut rng,
        );

        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].song.id, "s-ok");
        assert!(!picked.iter().any(|p| p.song.id == "s-hate"));
    }

    #[test]
    fn pending_discovery_excluded_by_default_and_included_when_opted_in() {
        let seed = make_song("s-seed", "Artist A", "Alb A", "Seed");
        let regular = make_song("s-lib", "Artist B", "Alb B", "Library Track");
        let mut disc = make_song("s-disc", "Artist C", "Alb C", "Pending Track");
        disc.path = "Discovery/Balanced/Pending Track.flac".into();
        let catalog = vec![seed, regular, disc];

        let filters = DiscoveryFilterSets {
            pending_ids: HashSet::from(["s-disc".to_string()]),
            ..Default::default()
        };
        let seed_refs = vec![&catalog[0]];
        let mut rng = StdRng::seed_from_u64(0xE1D1_0002);

        let domains = catalog_domains_for(&catalog);
        let (excluded, _) = score_and_select(
            &catalog,
            &domains,
            &filters,
            &["s-seed".into()],
            &[],
            &HashSet::from(["s-seed"]),
            &seed_refs,
            None,
            &GraphSignals::default(),
            &SonicIndex::default(),
            EndlessFeel::Tight,
            5,
            false,
            Utc::now(),
            &mut rng,
        );
        assert_eq!(excluded.len(), 1);
        assert_eq!(excluded[0].song.id, "s-lib");
        assert!(!excluded[0].is_discovery);

        let (included, _) = score_and_select(
            &catalog,
            &domains,
            &filters,
            &["s-seed".into()],
            &[],
            &HashSet::from(["s-seed"]),
            &seed_refs,
            None,
            &GraphSignals::default(),
            &SonicIndex::default(),
            EndlessFeel::Tight,
            5,
            true,
            Utc::now(),
            &mut rng,
        );
        assert_eq!(included.len(), 2);
        let disc_pick = included.iter().find(|p| p.song.id == "s-disc").unwrap();
        assert!(disc_pick.is_discovery);
    }

    #[test]
    fn sonic_similarity_ranks_close_vectors_first_and_skip_repels_skipped_vibe() {
        let catalog = vec![
            make_song("s-seed", "Artist A", "Alb A", "Seed"),
            make_song("s-close", "Artist B", "Alb B", "Close Vibe"),
            make_song("s-far", "Artist C", "Alb C", "Far Vibe"),
            make_song("s-skip", "Artist D", "Alb D", "Skipped Track"),
            make_song("s-skip-other", "Artist D", "Alb D2", "Skipped Artist Track"),
        ];

        let mut idx = SonicIndex::new(3);
        idx.upsert(SonicTrackEntry {
            song_id: "s-seed".into(),
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.75),
            embedding: vec![1.0, 0.0, 0.0],
            semantic: None,
        });
        idx.upsert(SonicTrackEntry {
            song_id: "s-close".into(),
            bpm: Some(123.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.76),
            embedding: vec![0.98, 0.2, 0.0],
            semantic: None,
        });
        idx.upsert(SonicTrackEntry {
            song_id: "s-far".into(),
            bpm: Some(80.0),
            camelot_key: Some("2B".into()),
            energy: Some(0.15),
            embedding: vec![0.0, 0.0, 1.0],
            semantic: None,
        });
        idx.upsert(SonicTrackEntry {
            song_id: "s-skip".into(),
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.75),
            embedding: vec![0.0, 1.0, 0.0],
            semantic: None,
        });
        idx.upsert(SonicTrackEntry {
            song_id: "s-skip-other".into(),
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.75),
            embedding: vec![0.95, 0.3, 0.0],
            semantic: None,
        });

        let seed_refs = vec![&catalog[0]];
        let domains = catalog_domains_for(&catalog);
        let mut rng = StdRng::seed_from_u64(0xE1D1_0003);
        let (picked, used_sonic) = score_and_select(
            &catalog,
            &domains,
            &DiscoveryFilterSets::default(),
            &["s-seed".into()],
            &["s-skip".into()],
            &HashSet::from(["s-seed"]),
            &seed_refs,
            None,
            &GraphSignals::default(),
            &idx,
            EndlessFeel::Tight,
            2,
            false,
            Utc::now(),
            &mut rng,
        );

        assert!(used_sonic);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].song.id, "s-close");
        assert_eq!(picked[0].reason_label, "Similar sound");
        // Skipped artist ("Artist D") must be avoided in favor of non-skipped artists.
        assert!(!picked.iter().any(|p| p.song.id == "s-skip"));
        assert!(!picked.iter().any(|p| p.song.id == "s-skip-other"));
    }

    #[test]
    fn artist_and_album_cooldowns_enforce_variety_and_relax_for_tiny_libraries() {
        // 6 distinct artists on 6 distinct albums plus extra tracks from Artist A.
        let mut catalog = vec![
            make_song("s-0", "Artist A", "Alb A", "Seed"),
            make_song("s-a2", "Artist A", "Alb A", "Same Artist Same Album"),
            make_song("s-b1", "Artist B", "Alb B", "Track B1"),
            make_song("s-b2", "Artist B", "Alb B", "Track B2"),
            make_song("s-c1", "Artist C", "Alb C", "Track C1"),
            make_song("s-d1", "Artist D", "Alb D", "Track D1"),
            make_song("s-e1", "Artist E", "Alb E", "Track E1"),
        ];
        // Give Artist B huge rating boost so without cooldowns B1 and B2 would both appear back-to-back.
        catalog[2].rating = 5;
        catalog[2].starred = true;
        catalog[3].rating = 5;
        catalog[3].starred = true;

        let seed_refs = vec![&catalog[0]];
        let domains = catalog_domains_for(&catalog);
        let mut rng = StdRng::seed_from_u64(0xE1D1_0004);
        let (picked, _) = score_and_select(
            &catalog,
            &domains,
            &DiscoveryFilterSets::default(),
            &["s-0".into()],
            &[],
            &HashSet::from(["s-0"]),
            &seed_refs,
            None,
            &GraphSignals::default(),
            &SonicIndex::default(),
            EndlessFeel::Tight,
            4,
            false,
            Utc::now(),
            &mut rng,
        );

        assert_eq!(picked.len(), 4);
        let unique_artists: HashSet<&str> =
            picked.iter().map(|p| p.song.artist.as_str()).collect();
        assert_eq!(
            unique_artists.len(),
            4,
            "first 4 tracks should all be distinct artists due to 4-track cooldown"
        );
        assert!(
            !unique_artists.contains("Artist A"),
            "seed artist must sit out the 4-track cooldown"
        );

        // Tiny library relaxation: only 2 tracks from the same artist -> still fills batch cleanly.
        let tiny = vec![
            make_song("t-1", "Solo Act", "EP", "One"),
            make_song("t-2", "Solo Act", "EP", "Two"),
            make_song("t-3", "Solo Act", "EP", "Three"),
        ];
        let tiny_seeds = vec![&tiny[0]];
        let tiny_domains = catalog_domains_for(&tiny);
        let (relaxed, _) = score_and_select(
            &tiny,
            &tiny_domains,
            &DiscoveryFilterSets::default(),
            &["t-1".into()],
            &[],
            &HashSet::from(["t-1"]),
            &tiny_seeds,
            None,
            &GraphSignals::default(),
            &SonicIndex::default(),
            EndlessFeel::Balanced,
            2,
            false,
            Utc::now(),
            &mut rng,
        );
        assert_eq!(relaxed.len(), 2);
        assert!(!relaxed.iter().any(|p| p.song.id == "t-1"));
    }

    #[test]
    fn adventurous_feel_explores_wider_than_tight_feel() {
        let mut catalog = vec![make_song("s-seed", "Seed Act", "Seed Alb", "Anchor")];
        let mut idx = SonicIndex::new(2);
        idx.upsert(SonicTrackEntry {
            song_id: "s-seed".into(),
            bpm: None,
            camelot_key: None,
            energy: None,
            embedding: vec![1.0, 0.0],
            semantic: None,
        });

        for i in 1..=50 {
            let id = format!("s-{i:02}");
            catalog.push(make_song(
                &id,
                &format!("Artist {i}"),
                &format!("Album {i}"),
                &format!("Song {i}"),
            ));
            // Smoothly decrease cosine from ~0.99 down to ~0.30.
            let angle = (i as f32) * 0.025;
            idx.upsert(SonicTrackEntry {
                song_id: id,
                bpm: None,
                camelot_key: None,
                energy: None,
                embedding: vec![angle.cos(), angle.sin()],
                semantic: None,
            });
        }

        let seed_refs = vec![&catalog[0]];
        let domains = catalog_domains_for(&catalog);
        let exclude = HashSet::from(["s-seed"]);
        let mut rng = StdRng::seed_from_u64(0xE1D1_0005);

        let mut tight_seen = HashSet::new();
        let mut adv_seen = HashSet::new();
        for _ in 0..40 {
            let (t, _) = score_and_select(
                &catalog,
                &domains,
                &DiscoveryFilterSets::default(),
                &["s-seed".into()],
                &[],
                &exclude,
                &seed_refs,
                None,
                &GraphSignals::default(),
                &idx,
                EndlessFeel::Tight,
                1,
                false,
                Utc::now(),
                &mut rng,
            );
            tight_seen.insert(t[0].song.id.clone());

            let (a, _) = score_and_select(
                &catalog,
                &domains,
                &DiscoveryFilterSets::default(),
                &["s-seed".into()],
                &[],
                &exclude,
                &seed_refs,
                None,
                &GraphSignals::default(),
                &idx,
                EndlessFeel::Adventurous,
                1,
                false,
                Utc::now(),
                &mut rng,
            );
            adv_seen.insert(a[0].song.id.clone());
        }

        assert!(
            adv_seen.len() > tight_seen.len(),
            "Adventurous ({}) should sample a wider pool than Tight ({})",
            adv_seen.len(),
            tight_seen.len()
        );
    }

    #[tokio::test]
    async fn unified_start_radio_uses_sonic_and_graph_and_hydrates_rich_track_fields() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let settings = UserSettings::defaults("alice");

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"s-a1","title":"Pulse","artist":"Seed Band","album":"LP","albumId":"alb-1","duration":200,"userRating":5,"starred":"2026-12-01T00:00:00Z"},
                    {"id":"s-close","title":"Sonic Twin","artist":"Indie Friend","album":"Twin LP","albumId":"alb-2","duration":215,"userRating":4},
                    {"id":"s-hate","title":"Skip Me","artist":"Bad Band","album":"Bad LP","albumId":"alb-3","duration":180,"userRating":1},
                    {"id":"s-disc","title":"Staged Track","artist":"New Act","album":"EP","albumId":"alb-4","duration":190,"path":"Discovery/Balanced/Staged.flac"}
                ]}"#,
            )],
        );

        let mut sonic = SonicIndex::new(2);
        sonic.upsert(SonicTrackEntry {
            song_id: "s-a1".into(),
            bpm: Some(124.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.8),
            embedding: vec![1.0, 0.0],
            semantic: None,
        });
        sonic.upsert(SonicTrackEntry {
            song_id: "s-close".into(),
            bpm: Some(125.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.82),
            embedding: vec![0.99, 0.1],
            semantic: None,
        });

        let mut sim = HashMap::new();
        sim.insert(
            "Seed Band".to_string(),
            vec![Neighbour {
                artist: ArtistRef {
                    name: "Indie Friend".into(),
                    mbid: Some("mb-indie".into()),
                },
                score: 0.92,
            }],
        );
        let kb = StubKnowledge {
            similar_artists: sim,
            ..Default::default()
        };

        let resp = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&db),
            &RwLock::new(sonic),
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Seed Band".into()),
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();

        assert_eq!(resp.seed_label, "Seed Band");
        // Must exclude 1-star track and pending Discovery/ track by default.
        assert!(!resp.owned_tracks.iter().any(|t| t.song_id == "s-hate"));
        assert!(!resp.owned_tracks.iter().any(|t| t.song_id == "s-disc"));
        let twin = resp
            .owned_tracks
            .iter()
            .find(|t| t.song_id == "s-close")
            .expect("sonic + graph twin should be selected");
        assert_eq!(twin.album_id.as_deref(), Some("alb-2"));
        assert_eq!(twin.cover_art_id.as_deref(), Some("s-close"));
        assert!(twin.reason_label.is_some());
    }

    #[tokio::test]
    async fn next_tracks_in_returns_endless_response_with_pending_discovery_respecting_settings() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let settings = UserSettings::defaults("alice");

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-1', 's-pending', 'Pending Song', 'Disc Act', 'EP', '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        let library_json = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"s-seed","title":"Anchor","artist":"Act A","album":"LP A","albumId":"a1","duration":200},
                {"id":"s-next","title":"Flow","artist":"Act B","album":"LP B","albumId":"a2","duration":210},
                {"id":"s-pending","title":"Pending Song","artist":"Disc Act","album":"EP","albumId":"a3","duration":195}
            ]}"#,
        );
        stub.answer("/rest/search3", &[&library_json]);

        let sonic = RwLock::new(SonicIndex::default());
        let resp = next_tracks_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &StubKnowledge::empty(),
            None,
            &db,
            &sonic,
            &ctx,
            &settings,
            &EndlessRequest {
                recent_played_ids: vec!["s-seed".into()],
                recent_skipped_ids: vec![],
                exclude_song_ids: vec!["s-seed".into()],
                feel: Some(EndlessFeel::Balanced),
                count: Some(5),
                include_discovery: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(resp.feel, EndlessFeel::Balanced);
        assert!(!resp.used_sonic);
        assert_eq!(resp.tracks.len(), 1);
        assert_eq!(resp.tracks[0].song_id, "s-next");
        assert!(!resp.tracks[0].is_discovery);
    }

    #[tokio::test]
    async fn start_radio_never_returns_one_star_or_excluded_discovery_on_any_seed_path() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let settings = UserSettings::defaults("alice");

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-seed', 's-disc', 'Staged Track', 'Seed Band', 'EP', '/music/alice/Discovery/Balanced/Staged.flac', ?, 'Balanced', 'Pending')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/getSong",
            &[&subsonic_ok(
                r#""song":{"id":"s-hate","title":"Terrible Song","artist":"Seed Band","album":"Bad LP","albumId":"alb-1","duration":180,"userRating":1}"#,
            )],
        );
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"s-hate","title":"Terrible Song","artist":"Seed Band","album":"Bad LP","albumId":"alb-1","duration":180,"userRating":1},
                    {"id":"s-disc","title":"Staged Track","artist":"Seed Band","album":"EP","albumId":"alb-2","duration":190,"path":"Discovery/Balanced/Staged.flac"},
                    {"id":"s-good","title":"Great Song","artist":"Seed Band","album":"Good LP","albumId":"alb-3","duration":210,"userRating":5},
                    {"id":"s-other","title":"Other Good","artist":"Friend Act","album":"Friend LP","albumId":"alb-4","duration":200,"userRating":4}
                ]}"#,
            )],
        );

        let sonic = RwLock::new(SonicIndex::default());
        let kb = StubKnowledge::empty();

        // 1. Explicit seed_song_id pointing at a 1-star track must NEVER return that track.
        let by_id = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: Some("s-hate".into()),
                seed_artist: None,
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(
            !by_id.owned_tracks.iter().any(|t| t.song_id == "s-hate"),
            "1-star seed_song_id must never be pushed into owned_tracks"
        );
        assert!(
            !by_id.owned_tracks.iter().any(|t| t.song_id == "s-disc"),
            "pending discovery track must be excluded by default"
        );
        assert!(by_id.owned_tracks.iter().any(|t| t.song_id == "s-good"));

        // 2. Explicit seed_artist + seed_track pointing at a 1-star track must NEVER return it.
        let by_artist_track_hated = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Seed Band".into()),
                seed_track: Some("Terrible Song".into()),
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(
            !by_artist_track_hated
                .owned_tracks
                .iter()
                .any(|t| t.song_id == "s-hate"),
            "1-star seed_artist + seed_track must never be pushed into owned_tracks"
        );

        // 3. Explicit seed_artist + seed_track pointing at a pending discovery track must exclude it
        //    when include_discovery is false.
        let by_artist_track_disc = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Seed Band".into()),
                seed_track: Some("Staged Track".into()),
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(
            !by_artist_track_disc
                .owned_tracks
                .iter()
                .any(|t| t.song_id == "s-disc"),
            "pending discovery seed_artist + seed_track must be excluded when include_discovery is false"
        );
    }

    fn radio_songs(seed_rating: u8) -> String {
        serde_json::json!([
            {"id":"seed","artist":"Band","title":"First","mbzArtistId":"mb-band","rating":seed_rating,"album":"LP",
             "albumArtist":"Band","path":"Band/01.flac","size":1000,"libraryId":1,
             "libraryPath":"/music","missing":false,"updatedAt":"2026-07-01T10:00:00Z"},
            {"id":"next","artist":"Band","title":"Second","album":"LP2",
             "albumArtist":"Band","path":"Band/02.flac","size":1000,"libraryId":1,
             "libraryPath":"/music","missing":false,"updatedAt":"2026-07-01T10:00:00Z"}
        ])
        .to_string()
    }

    fn radio_library() -> NavidromeStub {
        let stub = NavidromeStub::start();
        stub.answer("/api/song", &[&radio_songs(5)]);
        stub.header("/api/song", "X-Total-Count", "2");
        stub
    }

    #[tokio::test]
    async fn live_one_star_rejection_survives_an_immediate_refill_and_artist_radio() {
        let db = test_db::migrated().await;
        let ctx = test_ctx("rating-change");
        folder_of(&db, &ctx.user_id).await;
        let settings = UserSettings::defaults(&ctx.user_id);
        let stub = radio_library();
        let navi = StubNavidrome(stub.client());
        let kb = StubKnowledge::empty();
        let sonic = RwLock::new(SonicIndex::default());
        let cached = fetch_user_catalog_cached(&ctx.user_id, &navi.0)
            .await
            .unwrap();
        assert_eq!(cached.get("seed").unwrap().rating, 5);
        stub.answer("/api/song", &[&radio_songs(1)]);
        stub.answer(
            "/rest/getSong",
            &[&subsonic_ok(
                r#""song":{"id":"seed","artist":"Band","title":"First","userRating":1}"#,
            )],
        );

        for by_id in [true, false] {
            let radio = start_radio_in(
                playback_deadline(),
                &navi,
                &kb,
                None,
                Some(&db),
                &sonic,
                &ctx,
                &settings,
                &SeedRadioRequest {
                    seed_song_id: by_id.then(|| "seed".into()),
                    seed_artist: (!by_id).then(|| "Band".into()),
                    seed_track: None,
                    seed_artist_mbid: None,
                    limit: Some(5),
                },
            )
            .await
            .unwrap();
            assert_eq!(radio.owned_tracks.len(), 1);
            assert_eq!(radio.owned_tracks[0].song_id, "next");

            if by_id {
                let refill = next_tracks_in(
                    playback_deadline(),
                    &navi,
                    &kb,
                    None,
                    &db,
                    &sonic,
                    &ctx,
                    &settings,
                    &EndlessRequest {
                        count: Some(5),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                assert_eq!(refill.tracks.len(), 1);
                assert_eq!(refill.tracks[0].song_id, "next");
            }
        }
    }

    #[tokio::test]
    async fn pending_radio_rejections_survive_title_and_artist_selection_from_a_stale_catalog() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let mut settings = UserSettings::defaults("alice");
        let stub = radio_library();
        let navi = StubNavidrome(stub.client());
        let kb = StubKnowledge::empty();
        let sonic = RwLock::new(SonicIndex::default());
        let request = SeedRadioRequest {
            seed_song_id: Some("seed".into()),
            seed_artist: None,
            seed_track: None,
            seed_artist_mbid: None,
            limit: Some(5),
        };
        let cached = fetch_user_catalog_cached(&ctx.user_id, &navi.0)
            .await
            .unwrap();
        assert_eq!(cached.get("seed").unwrap().rating, 5);
        stub.answer(
            "/rest/getSong",
            &[
                &subsonic_ok(r#""song":{"id":"seed","artist":"Band","title":"First","path":"Discovery/Balanced/01.flac"}"#),
                &subsonic_ok(r#""song":{"id":"seed","artist":"Band","title":"First","userRating":5}"#),
            ],
        );

        for (case, mark_pending, include_discovery) in [
            ("staged path", false, false),
            ("pending ID", true, false),
            ("opted in", false, true),
        ] {
            if mark_pending {
                sqlx::query(
                    "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
                     VALUES ('dt', 'seed', 'Original title', 'Band', 'LP', '/music/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending')",
                )
                .bind(&folder_id)
                .execute(&db)
                .await
                .unwrap();
            }
            settings.endless_include_discovery = include_discovery;
            let radio = start_radio_in(
                playback_deadline(),
                &navi,
                &kb,
                None,
                Some(&db),
                &sonic,
                &ctx,
                &settings,
                &request,
            )
            .await
            .unwrap();
            assert!(
                radio.owned_tracks.iter().any(|t| t.song_id == "next"),
                "{case}"
            );
            assert_eq!(
                radio.owned_tracks.iter().any(|t| t.song_id == "seed"),
                settings.endless_include_discovery,
                "{case}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn resolving_an_artist_and_loading_neighbours_share_the_same_cutoff() {
        let seed = make_song("s", "Band", "LP", "First");
        let knowledge = StubKnowledge {
            similar_artists: HashMap::from([("Band".into(), Vec::new())]),
            resolve_delay: Duration::from_millis(700),
            similar_delay: Duration::from_secs(2),
        };
        let deadline = Instant::now() + GRAPH_TIMEOUT;
        gather_graph_signals(&knowledge, None, &[&seed], None, deadline).await;
        assert!(Instant::now() >= deadline);
        assert!(Instant::now() <= deadline + Duration::from_millis(5));

        let mut polled = false;
        let expired = optional_lookup(deadline, async {
            polled = true;
            Ok::<_, ()>(())
        })
        .await;
        assert!(expired.is_none() && !polled);
    }

    #[tokio::test]
    async fn live_playback_with_a_saved_token_does_not_wait_for_a_slow_upstream() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let mut settings = UserSettings::defaults("alice");
        settings.listenbrainz_token = Some("saved".into());
        settings.deezer_recommendations = false;
        let stub = radio_library();
        let navi = StubNavidrome(stub.client());
        let sonic = RwLock::new(SonicIndex::default());
        let catalog = fetch_user_catalog_cached(&ctx.user_id, &navi.0)
            .await
            .unwrap();
        assert_eq!(
            catalog.get("seed").unwrap().mbz_artist_id.as_deref(),
            Some("mb-band")
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (seen, mut paths) = tokio::sync::mpsc::unbounded_channel();
        let upstream = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let seen = seen.clone();
            async move {
                seen.send(uri.path().to_string()).unwrap();
                tokio::time::sleep(Duration::from_secs(2)).await;
                "[]"
            }
        });
        let server = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
        let providers = || {
            let mut services = DiscoveryServices::for_db(db.clone());
            services.hosts.listenbrainz = url.clone();
            services.hosts.labs = url.clone();
            services.metabrainz_pace.min_interval = Duration::ZERO;
            build_live_knowledge(&settings, services).unwrap()
        };
        let native_timeout = Duration::from_millis(1500);
        let started = Instant::now();
        let deadline = playback_deadline();
        let (knowledge, deezer) = providers();
        let refill = next_tracks_in(
            deadline,
            &navi,
            &knowledge,
            deezer.as_ref(),
            &db,
            &sonic,
            &ctx,
            &settings,
            &EndlessRequest {
                recent_played_ids: vec!["seed".into()],
                recent_skipped_ids: vec![],
                exclude_song_ids: vec!["seed".into()],
                feel: None,
                count: Some(1),
                include_discovery: None,
            },
        )
        .await
        .unwrap();
        assert!(started.elapsed() < native_timeout);
        assert_eq!(refill.tracks[0].song_id, "next");
        assert_eq!(paths.try_recv().unwrap(), "/similar-artists/json");

        let started = Instant::now();
        let deadline = playback_deadline();
        let (knowledge, deezer) = providers();
        let radio = start_radio_in(
            deadline,
            &navi,
            &knowledge,
            deezer.as_ref(),
            Some(&db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Band".into()),
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(5),
            },
        )
        .await
        .unwrap();
        server.abort();
        assert!(started.elapsed() < native_timeout);
        assert!(radio.owned_tracks.iter().any(|song| song.song_id == "next"));
        assert_eq!(paths.try_recv().unwrap(), "/similar-artists/json");
        assert!(
            paths.try_recv().is_err(),
            "unexpected validation or duplicate lookup"
        );
    }

    #[tokio::test]
    async fn start_radio_bounds_slow_knowledge_and_skips_prefetch_when_owned_fills_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SlowKnowledge {
            top_track_calls: AtomicUsize,
        }

        #[async_trait]
        impl MusicKnowledge for SlowKnowledge {
            fn name(&self) -> &'static str {
                "slow"
            }
            async fn resolve_artist(&self, _: &str) -> Result<Option<String>, KnowledgeError> {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(Some("mb-slow".into()))
            }
            async fn similar_artists(
                &self,
                _: &str,
                _: &str,
                _: usize,
            ) -> Result<Vec<Neighbour>, KnowledgeError> {
                Ok(vec![Neighbour {
                    artist: ArtistRef {
                        name: "Unowned Friend".into(),
                        mbid: Some("mb-friend".into()),
                    },
                    score: 0.9,
                }])
            }
            async fn artist_top_tracks(
                &self,
                _: &str,
                _: usize,
            ) -> Result<Vec<TrackRef>, KnowledgeError> {
                self.top_track_calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(Vec::new())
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
                Ok(Vec::new())
            }
            async fn tag_tracks(&self, _: &str, _: usize) -> Result<Vec<TrackRef>, KnowledgeError> {
                Ok(Vec::new())
            }
            async fn multi_tag_tracks(
                &self,
                _: &[&str],
                _: TagOp,
                _: Option<(u8, u8)>,
                _: usize,
            ) -> Result<Vec<TrackRef>, KnowledgeError> {
                Ok(Vec::new())
            }
            async fn recordings(
                &self,
                _: &[String],
            ) -> Result<HashMap<String, RecordingFacts>, KnowledgeError> {
                Ok(HashMap::new())
            }
        }

        let db = test_db::migrated().await;
        folder_of(&db, "bob").await;
        let ctx = test_ctx("bob");
        let settings = UserSettings::defaults("bob");

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"s1","title":"T1","artist":"Band 1","album":"A1","duration":200},
                    {"id":"s2","title":"T2","artist":"Band 2","album":"A2","duration":200},
                    {"id":"s3","title":"T3","artist":"Band 3","album":"A3","duration":200},
                    {"id":"s4","title":"T4","artist":"Band 4","album":"A4","duration":200},
                    {"id":"s5","title":"T5","artist":"Band 5","album":"A5","duration":200},
                    {"id":"s6","title":"T6","artist":"Band 6","album":"A6","duration":200}
                ]}"#,
            )],
        );

        let kb = SlowKnowledge {
            top_track_calls: AtomicUsize::new(0),
        };
        let sonic = RwLock::new(SonicIndex::default());
        let start = Instant::now();
        let resp = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Band 1".into()),
                seed_track: None,
                seed_artist_mbid: Some("mb-band1".into()),
                limit: Some(5),
            },
        )
        .await
        .unwrap();

        assert_eq!(resp.owned_tracks.len(), 5);
        assert!(resp.prefetch_candidates.is_empty());
        assert_eq!(
            kb.top_track_calls.load(Ordering::SeqCst),
            0,
            "prefetch_candidates must be skipped when owned_tracks already fills limit"
        );
        assert!(
            start.elapsed() < Duration::from_millis(1200),
            "start_radio_in took {:?}, exceeding fast bound",
            start.elapsed()
        );
    }

    #[tokio::test]
    async fn real_discovery_drop_excludes_track_from_endless_for_real_and_fake_paths() {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::discovery::remove_in;
        use crate::import_queue::test_support::stub_queue;

        let lib = Library::new().await;
        let (queue, _stub_imp) = stub_queue();
        let ctx = test_ctx("alice");
        let mut settings = UserSettings::defaults("alice");
        settings.endless_include_discovery = true;

        // Stage two pending discovery tracks: one with hydrated song_id and one without song_id.
        let staged_with_id = lib
            .root
            .join("music/alice/Discovery/Balanced/Drop Band/Dropped Real.flac");
        let staged_unlinked = lib
            .root
            .join("music/alice/Discovery/Balanced/Ghost Band/Dropped Fake.flac");
        std::fs::create_dir_all(staged_with_id.parent().unwrap()).unwrap();
        std::fs::create_dir_all(staged_unlinked.parent().unwrap()).unwrap();
        std::fs::write(&staged_with_id, b"audio-1").unwrap();
        std::fs::write(&staged_unlinked, b"audio-2").unwrap();

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-drop-1', 's-drop-real', 'Dropped Real', 'Drop Band', 'EP', ?, 'alice-music', 'Balanced', 'Pending')",
        )
        .bind(staged_with_id.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-drop-2', NULL, 'Dropped Fake', 'Ghost Band', 'EP', ?, 'alice-music', 'Balanced', 'Pending')",
        )
        .bind(staged_unlinked.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        // Execute the real discovery removal pipeline (marks Removed, unlinks staged files).
        remove_in(&lib.db, &queue, &lib.alice(), "dt-drop-1")
            .await
            .unwrap();
        remove_in(&lib.db, &queue, &lib.alice(), "dt-drop-2")
            .await
            .unwrap();
        assert!(!staged_with_id.exists());
        assert!(!staged_unlinked.exists());

        // Simulate Navidrome BEFORE its quick scan finishes: both dropped tracks still linger,
        // one with a real Discovery/ path and one with a fake ReportRealPath-off path.
        let stub = NavidromeStub::start();
        let catalog_json = subsonic_ok(
            r#""searchResult3":{"song":[
                {"id":"s-seed","title":"Seed","artist":"Anchor","album":"LP","duration":200},
                {"id":"s-keep","title":"Owned Track","artist":"Keeper","album":"LP 2","duration":210},
                {"id":"s-drop-real","title":"Dropped Real","artist":"Drop Band","album":"EP","duration":190,"path":"Discovery/Balanced/Drop Band/Dropped Real.flac"},
                {"id":"s-drop-fake","title":"Dropped Fake","artist":"Ghost Band","album":"EP","duration":190,"path":"Ghost Band/EP/Dropped Fake.flac"}
            ]}"#,
        );
        stub.answer("/rest/search3", &[&catalog_json]);

        let sonic = RwLock::new(SonicIndex::default());
        for include_discovery in [false, true] {
            let resp = next_tracks_in(
                playback_deadline(),
                &StubNavidrome(stub.client()),
                &StubKnowledge::empty(),
                None,
                &lib.db,
                &sonic,
                &ctx,
                &settings,
                &EndlessRequest {
                    recent_played_ids: vec!["s-seed".into()],
                    recent_skipped_ids: vec![],
                    exclude_song_ids: vec!["s-seed".into()],
                    feel: Some(EndlessFeel::Balanced),
                    count: Some(10),
                    include_discovery: Some(include_discovery),
                },
            )
            .await
            .unwrap();
            assert_eq!(
                resp.tracks.len(),
                1,
                "include_discovery={include_discovery} must exclude both dropped tracks"
            );
            assert_eq!(resp.tracks[0].song_id, "s-keep");
        }
    }

    #[tokio::test]
    async fn real_discovery_expire_excludes_track_from_endless_and_all_start_radio_paths() {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::discovery::expire_in;
        use crate::import_queue::test_support::stub_queue;
        use crate::models::folder::Folder;

        let lib = Library::new().await;
        let (queue, _stub_imp) = stub_queue();
        let ctx = test_ctx("alice");
        let mut settings = UserSettings::defaults("alice");
        settings.endless_include_discovery = true;

        let folder = Folder {
            id: "alice-music".into(),
            user_id: "alice".into(),
            name: "Music".into(),
            path: lib.root.join("music/alice").to_string_lossy().into_owned(),
        };
        let staged = lib
            .root
            .join("music/alice/Discovery/Balanced/Old Band/Expired Song.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio-expired").unwrap();

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status, created_at) \
             VALUES ('dt-exp-1', 's-expired', 'Expired Song', 'Old Band', 'EP', ?, 'alice-music', 'Balanced', 'Pending', '2026-01-01 00:00:00')",
        )
        .bind(staged.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        let scans_before = crate::core::scan::quick_scan_count_for("alice");
        let expirable = HashSet::from(["dt-exp-1".to_string()]);
        let lifetimes = HashMap::from([("Balanced".to_string(), 7u32)]);
        let expired_count = expire_in(
            &lib.db,
            &queue,
            &folder,
            &lifetimes,
            Utc::now(),
            &expirable,
        )
        .await
        .unwrap();
        assert_eq!(expired_count, 1);
        assert!(!staged.exists());
        assert!(
            crate::core::scan::quick_scan_count_for("alice") > scans_before,
            "expire_in must trigger spawn_quick_scan when tracks expire"
        );

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/getSong",
            &[&subsonic_ok(
                r#""song":{"id":"s-expired","title":"Expired Song","artist":"Old Band","album":"EP","albumId":"alb-exp","duration":180,"path":"Old Band/EP/Expired Song.flac"}"#,
            )],
        );
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"s-expired","title":"Expired Song","artist":"Old Band","album":"EP","albumId":"alb-exp","duration":180,"path":"Old Band/EP/Expired Song.flac"},
                    {"id":"s-good-1","title":"Fresh Song","artist":"Old Band","album":"LP","albumId":"alb-1","duration":200},
                    {"id":"s-good-2","title":"Another Song","artist":"Other Band","album":"LP 2","albumId":"alb-2","duration":210}
                ]}"#,
            )],
        );

        let sonic = RwLock::new(SonicIndex::default());
        let kb = StubKnowledge::empty();

        // 1. Endless must never return the expired track even when include_discovery = true.
        let endless = next_tracks_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            &lib.db,
            &sonic,
            &ctx,
            &settings,
            &EndlessRequest {
                recent_played_ids: vec!["s-good-1".into()],
                recent_skipped_ids: vec![],
                exclude_song_ids: vec!["s-good-1".into()],
                feel: Some(EndlessFeel::Balanced),
                count: Some(10),
                include_discovery: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(!endless.tracks.iter().any(|t| t.song_id == "s-expired"));
        assert!(endless.tracks.iter().any(|t| t.song_id == "s-good-2"));

        // 2. Start Radio by seed_song_id pointing to the expired track.
        let radio_by_id = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&lib.db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: Some("s-expired".into()),
                seed_artist: None,
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(!radio_by_id
            .owned_tracks
            .iter()
            .any(|t| t.song_id == "s-expired"));

        // 3. Start Radio by seed_artist + seed_track pointing to the expired track.
        let radio_by_track = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&lib.db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Old Band".into()),
                seed_track: Some("Expired Song".into()),
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(!radio_by_track
            .owned_tracks
            .iter()
            .any(|t| t.song_id == "s-expired"));

        // 4. Start Radio by pure seed_artist.
        let radio_by_artist = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &kb,
            None,
            Some(&lib.db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Old Band".into()),
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(!radio_by_artist
            .owned_tracks
            .iter()
            .any(|t| t.song_id == "s-expired"));
        assert!(radio_by_artist
            .owned_tracks
            .iter()
            .any(|t| t.song_id == "s-good-1"));
    }

    #[tokio::test]
    async fn allowed_song_ids_and_sonic_neighbors_filter_discovery_removed_and_one_star_tracks() {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::discovery::remove_in;
        use crate::core::sonic::SonicManager;
        use crate::import_queue::test_support::stub_queue;
        use soulbeet::sonic::SonicRuntimeInfo;
        use std::path::PathBuf;

        let lib = Library::new().await;
        let (queue, _stub_imp) = stub_queue();
        let ctx = test_ctx("alice");

        let staged_pending = lib
            .root
            .join("music/alice/Discovery/Balanced/Pend Act/Pend Song.flac");
        let staged_removing = lib
            .root
            .join("music/alice/Discovery/Balanced/Rem Act/Rem Song.flac");
        let staged_expired = lib
            .root
            .join("music/alice/Discovery/Balanced/Exp Act/Exp Song.flac");
        for p in [&staged_pending, &staged_removing, &staged_expired] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"audio").unwrap();
        }

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES \
             ('dt-pend', 's-pend', 'Pend Song', 'Pend Act', 'EP', ?, 'alice-music', 'Balanced', 'Pending'), \
             ('dt-rem', 's-rem', 'Rem Song', 'Rem Act', 'EP', ?, 'alice-music', 'Balanced', 'Removing'), \
             ('dt-exp', 's-exp', 'Exp Song', 'Exp Act', 'EP', ?, 'alice-music', 'Balanced', 'Expired')",
        )
        .bind(staged_pending.to_string_lossy().as_ref())
        .bind(staged_removing.to_string_lossy().as_ref())
        .bind(staged_expired.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"s-ok-1","title":"Lib One","artist":"Act 1","album":"A1","duration":200},
                    {"id":"s-ok-2","title":"Lib Two","artist":"Act 2","album":"A2","duration":200},
                    {"id":"s-hate","title":"Hated","artist":"Act 3","album":"A3","duration":200,"userRating":1},
                    {"id":"s-pend","title":"Pend Song","artist":"Pend Act","album":"EP","duration":200,"path":"Discovery/Balanced/Pend Act/Pend Song.flac"},
                    {"id":"s-rem","title":"Rem Song","artist":"Rem Act","album":"EP","duration":200,"path":"Rem Act/EP/Rem Song.flac"},
                    {"id":"s-exp","title":"Exp Song","artist":"Exp Act","album":"EP","duration":200,"path":"Exp Act/EP/Exp Song.flac"}
                ]}"#,
            )],
        );

        let mgr = SonicManager::with_runtime(
            SonicRuntimeInfo {
                available: false,
                sonic_dir: PathBuf::from("/opt/sonic"),
                worker_script: PathBuf::from("/opt/sonic/worker.py"),
                model_path: PathBuf::from("/opt/sonic/model.onnx"),
                site_packages: PathBuf::from("/opt/sonic/site"),
                python_bin: None,
                ffmpeg_bin: None,
                model_name: "discogs-effnet".into(),
                missing_reason: Some("test".into()),
            },
            1,
        );
        {
            let mut idx = mgr.index().write().unwrap();
            for (sid, vec) in [
                ("s-ok-1", vec![1.0, 0.0, 0.0]),
                ("s-ok-2", vec![0.9, 0.4359, 0.0]),
                ("s-hate", vec![0.999, 0.044, 0.0]),
                ("s-pend", vec![0.998, 0.063, 0.0]),
                ("s-rem", vec![0.997, 0.077, 0.0]),
                ("s-exp", vec![0.996, 0.089, 0.0]),
            ] {
                idx.upsert(SonicTrackEntry {
                    song_id: sid.into(),
                    bpm: Some(120.0),
                    camelot_key: Some("8A".into()),
                    energy: Some(0.8),
                    embedding: vec,
                    semantic: None,
                });
            }
        }

        // Default endless_include_discovery = false: only s-ok-1 and s-ok-2 are allowed.
        let allowed_default =
            allowed_song_ids_for_user_in(&StubNavidrome(stub.client()), &lib.db, &ctx)
                .await
                .unwrap();
        assert_eq!(
            allowed_default,
            HashSet::from(["s-ok-1".to_string(), "s-ok-2".to_string()])
        );

        let empty_bpms = HashMap::new();
        let exp_default = mgr
            .export_neighbors_for_user(&ctx.user_id, &allowed_default, &empty_bpms, None)
            .await;
        assert!(exp_default.available);
        assert_eq!(exp_default.entries.len(), 2);
        let ok1_default = exp_default
            .entries
            .iter()
            .find(|e| e.song_id == "s-ok-1")
            .unwrap();
        assert_eq!(ok1_default.neighbors.len(), 1);
        assert_eq!(ok1_default.neighbors[0].neighbor_song_id, "s-ok-2");

        // Enable endless_include_discovery: s-pend is now included, while s-hate, s-rem, s-exp
        // remain strictly excluded and the export version changes immediately.
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            crate::models::user_settings::UpdateUserSettings {
                endless_include_discovery: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let allowed_with_disc =
            allowed_song_ids_for_user_in(&StubNavidrome(stub.client()), &lib.db, &ctx)
                .await
                .unwrap();
        assert_eq!(
            allowed_with_disc,
            HashSet::from([
                "s-ok-1".to_string(),
                "s-ok-2".to_string(),
                "s-pend".to_string()
            ])
        );
        let exp_with_disc = mgr
            .export_neighbors_for_user(
                &ctx.user_id,
                &allowed_with_disc,
                &empty_bpms,
                Some(exp_default.version),
            )
            .await;
        assert_ne!(exp_with_disc.version, exp_default.version);
        assert_eq!(exp_with_disc.entries.len(), 3);

        // Drop dt-pend via the real removal pipeline: even while Navidrome still lists s-pend,
        // allowed_song_ids immediately excludes s-pend and export_neighbors recomputes cleanly.
        remove_in(&lib.db, &queue, &lib.alice(), "dt-pend")
            .await
            .unwrap();
        let allowed_after_drop =
            allowed_song_ids_for_user_in(&StubNavidrome(stub.client()), &lib.db, &ctx)
                .await
                .unwrap();
        assert_eq!(
            allowed_after_drop,
            HashSet::from(["s-ok-1".to_string(), "s-ok-2".to_string()])
        );
        let exp_after_drop = mgr
            .export_neighbors_for_user(
                &ctx.user_id,
                &allowed_after_drop,
                &empty_bpms,
                Some(exp_with_disc.version),
            )
            .await;
        assert_ne!(exp_after_drop.version, exp_with_disc.version);
        assert_eq!(exp_after_drop.entries.len(), 2);
        assert!(!exp_after_drop
            .entries
            .iter()
            .any(|e| e.song_id == "s-pend"));
    }

    #[tokio::test]
    async fn redownloaded_or_repromoted_track_after_prior_removal_is_not_falsely_banned() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let ctx = test_ctx("alice");
        let settings = UserSettings::defaults("alice");

        // Case A: Track X was removed with song_id = 's-old-x', later manually re-downloaded
        // into permanent library with a NEW song_id = 's-new-x' (no Promoted row).
        // Case B: Track Y was expired with song_id = NULL, later suggested again and Promoted.
        // Case C: Track Z was Promoted into permanent library, later a duplicate discovery row
        // for Track Z was removed with song_id = NULL.
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status, created_at) \
             VALUES \
             ('dt-x-old', 's-old-x', 'Track X', 'Act X', 'LP', '/music/alice/Discovery/Balanced/x.flac', ?, 'Balanced', 'Removed', '2026-01-01 00:00:00'), \
             ('dt-y-old', NULL, 'Track Y', 'Act Y', 'LP', '/music/alice/Discovery/Balanced/y1.flac', ?, 'Balanced', 'Expired', '2026-01-01 00:00:00'), \
             ('dt-y-new', 's-y-kept', 'Track Y', 'Act Y', 'LP', '/music/alice/Discovery/Balanced/y2.flac', ?, 'Balanced', 'Promoted', '2026-02-01 00:00:00'), \
             ('dt-z-kept', 's-z-kept', 'Track Z', 'Act Z', 'LP', '/music/alice/Discovery/Balanced/z1.flac', ?, 'Balanced', 'Promoted', '2026-01-01 00:00:00'), \
             ('dt-z-dup', NULL, 'Track Z', 'Act Z', 'LP', '/music/alice/Discovery/Balanced/z2.flac', ?, 'Balanced', 'Removed', '2026-02-01 00:00:00')",
        )
        .bind(&folder_id)
        .bind(&folder_id)
        .bind(&folder_id)
        .bind(&folder_id)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let stub = NavidromeStub::start();
        stub.answer(
            "/rest/search3",
            &[&subsonic_ok(
                r#""searchResult3":{"song":[
                    {"id":"s-seed","title":"Seed","artist":"Anchor","album":"A","duration":200},
                    {"id":"s-old-x","title":"Track X","artist":"Act X","album":"LP","duration":200,"path":"Act X/LP/Track X.flac"},
                    {"id":"s-new-x","title":"Track X","artist":"Act X","album":"LP","duration":200,"path":"Act X/LP/Track X.flac"},
                    {"id":"s-y-kept","title":"Track Y","artist":"Act Y","album":"LP","duration":200,"path":"Act Y/LP/Track Y.flac"},
                    {"id":"s-z-kept","title":"Track Z","artist":"Act Z","album":"LP","duration":200,"path":"Act Z/LP/Track Z.flac"},
                    {"id":"s-z-stale-disc","title":"Track Z","artist":"Act Z","album":"LP","duration":200,"path":"Discovery/Balanced/Act Z/Track Z.flac"}
                ]}"#,
            )],
        );

        let allowed = allowed_song_ids_for_user_in(&StubNavidrome(stub.client()), &db, &ctx)
            .await
            .unwrap();
        assert!(
            !allowed.contains("s-old-x"),
            "old removed discovery song_id must stay banned"
        );
        assert!(
            !allowed.contains("s-z-stale-disc"),
            "lingering Discovery/ path copy of removed duplicate must stay banned"
        );
        assert!(
            allowed.contains("s-new-x"),
            "re-downloaded permanent library track with new song_id must NOT be falsely banned"
        );
        assert!(
            allowed.contains("s-y-kept"),
            "re-promoted track after prior unlinked expiry must NOT be falsely banned"
        );
        assert!(
            allowed.contains("s-z-kept"),
            "previously promoted track must NOT be falsely banned by later duplicate discovery removal"
        );

        let sonic = RwLock::new(SonicIndex::default());
        let endless = next_tracks_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &StubKnowledge::empty(),
            None,
            &db,
            &sonic,
            &ctx,
            &settings,
            &EndlessRequest {
                recent_played_ids: vec!["s-seed".into()],
                recent_skipped_ids: vec![],
                exclude_song_ids: vec!["s-seed".into()],
                feel: Some(EndlessFeel::Balanced),
                count: Some(10),
                include_discovery: Some(true),
            },
        )
        .await
        .unwrap();
        let picked_ids: HashSet<&str> = endless.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert!(!picked_ids.contains("s-old-x"));
        assert!(!picked_ids.contains("s-z-stale-disc"));
        assert!(picked_ids.contains("s-new-x"));
        assert!(picked_ids.contains("s-y-kept"));
        assert!(picked_ids.contains("s-z-kept"));
    }

    #[tokio::test]
    async fn guard_carry_out_immediately_excludes_deleted_permanent_song_during_navidrome_scan_lag()
    {
        use crate::core::delete_guard::test_support::Library;
        use crate::core::delete_guard::{ForgetVia, Origin, Verdict};
        use crate::import_queue::test_support::stub_queue;
        use shared::navidrome::DeletionReason;

        let lib = Library::new().await;
        let (queue, _stub_imp) = stub_queue();

        let del_id = format!("s-perm-del-{}", Uuid::new_v4());
        let repl_id = format!("s-perm-repl-{}", Uuid::new_v4());
        let keep_id = format!("s-perm-keep-{}", Uuid::new_v4());
        let seed_id = format!("s-perm-seed-{}", Uuid::new_v4());

        lib.song(&del_id, "alice/Del/deleted.flac", b"audio-del");
        lib.song(&repl_id, "alice/Repl/replaced.flac", b"audio-repl");

        let guard = lib.guard();
        // 1. Delete `del_id` via real Guard::carry_out with Cleanup (non-Replaced).
        let Verdict::Library(checked_del) = guard.check_song(&lib.alice(), &del_id).await.unwrap()
        else {
            panic!("expected library verdict for del_id");
        };
        guard
            .carry_out(
                &lib.alice(),
                checked_del,
                DeletionReason::Cleanup,
                &Origin::Ui,
                ForgetVia::Queue(queue.clone()),
            )
            .await
            .unwrap();

        // 2. Delete `repl_id` via real Guard::carry_out with Replaced (must NOT be excluded).
        let Verdict::Library(checked_repl) =
            guard.check_song(&lib.alice(), &repl_id).await.unwrap()
        else {
            panic!("expected library verdict for repl_id");
        };
        guard
            .carry_out(
                &lib.alice(),
                checked_repl,
                DeletionReason::Replaced,
                &Origin::Ui,
                ForgetVia::Queue(queue.clone()),
            )
            .await
            .unwrap();

        let ctx = test_ctx("alice");
        let settings = UserSettings::defaults("alice");

        // Navidrome still lists all songs during scan lag before rescan completes.
        let stub = NavidromeStub::start();
        let search_body = subsonic_ok(&format!(
            r#""searchResult3":{{"song":[
                {{"id":"{seed_id}","title":"Anchor","artist":"Lag Band","album":"LP","duration":200}},
                {{"id":"{del_id}","title":"Deleted Track","artist":"Lag Band","album":"LP","duration":200}},
                {{"id":"{repl_id}","title":"Replaced Track","artist":"Lag Band","album":"LP","duration":200}},
                {{"id":"{keep_id}","title":"Kept Track","artist":"Lag Band","album":"LP","duration":200}}
            ]}}"#
        ));
        let get_song_del = subsonic_ok(&format!(
            r#""song":{{"id":"{del_id}","title":"Deleted Track","artist":"Lag Band","album":"LP","duration":200}}"#
        ));
        stub.answer("/rest/search3", &[&search_body]);
        stub.answer("/rest/getSong", &[&get_song_del]);

        // allowed_song_ids_for_user_in immediately excludes del_id and keeps repl_id + keep_id.
        let allowed = allowed_song_ids_for_user_in(&StubNavidrome(stub.client()), &lib.db, &ctx)
            .await
            .unwrap();
        assert!(!allowed.contains(&del_id));
        assert!(allowed.contains(&repl_id));
        assert!(allowed.contains(&keep_id));

        // next_tracks_in immediately excludes del_id.
        let sonic = RwLock::new(SonicIndex::default());
        let endless = next_tracks_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &StubKnowledge::empty(),
            None,
            &lib.db,
            &sonic,
            &ctx,
            &settings,
            &EndlessRequest {
                recent_played_ids: vec![seed_id.clone()],
                recent_skipped_ids: vec![],
                exclude_song_ids: vec![seed_id.clone()],
                feel: Some(EndlessFeel::Balanced),
                count: Some(10),
                include_discovery: Some(true),
            },
        )
        .await
        .unwrap();
        assert!(!endless.tracks.iter().any(|t| t.song_id == del_id));
        assert!(endless.tracks.iter().any(|t| t.song_id == keep_id));
        assert!(endless.tracks.iter().any(|t| t.song_id == repl_id));

        // start_radio_in (explicit seed_song_id AND artist seed) immediately excludes del_id.
        let radio_by_id = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &StubKnowledge::empty(),
            None,
            Some(&lib.db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: Some(del_id.clone()),
                seed_artist: None,
                seed_track: None,
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(!radio_by_id.owned_tracks.iter().any(|t| t.song_id == del_id));
        assert!(radio_by_id
            .owned_tracks
            .iter()
            .any(|t| t.song_id == keep_id));

        let radio_by_artist = start_radio_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &StubKnowledge::empty(),
            None,
            Some(&lib.db),
            &sonic,
            &ctx,
            &settings,
            &SeedRadioRequest {
                seed_song_id: None,
                seed_artist: Some("Lag Band".into()),
                seed_track: Some("Deleted Track".into()),
                seed_artist_mbid: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        assert!(!radio_by_artist
            .owned_tracks
            .iter()
            .any(|t| t.song_id == del_id));

        // Even if the in-memory cache is wiped (simulated server restart during scan lag),
        // recent deletion_reviews still excludes del_id.
        crate::core::catalog::clear_in_memory_recently_deleted_for_test("alice", &del_id);
        let allowed_after_restart =
            allowed_song_ids_for_user_in(&StubNavidrome(stub.client()), &lib.db, &ctx)
                .await
                .unwrap();
        assert!(!allowed_after_restart.contains(&del_id));
        assert!(allowed_after_restart.contains(&repl_id));

        // Simulating re-import via clear_recently_deleted_songs un-excludes del_id.
        crate::core::catalog::clear_recently_deleted_songs("alice", std::slice::from_ref(&del_id));
        let allowed_after_reimport =
            allowed_song_ids_for_user_in(&StubNavidrome(stub.client()), &lib.db, &ctx)
                .await
                .unwrap();
        assert!(allowed_after_reimport.contains(&del_id));
    }

    #[tokio::test]
    async fn foreign_user_song_ids_cannot_probe_shared_sonic_index_in_endless() {
        let db = crate::db::test_db::migrated().await;
        crate::core::folder_of(&db, "bob").await;

        let stub = NavidromeStub::start();
        let bob_songs = serde_json::json!([
            {
                "id": "bob-1",
                "path": "bob/Artist B/Album/01.flac",
                "title": "Bob Track 1",
                "size": 1000,
                "libraryId": 2,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-11-10T10:00:00Z",
                "artist": "Artist B",
                "album": "Album",
                "albumArtist": "Artist B",
                "rating": 5,
                "duration": 200.0,
                "starred": false,
                "playCount": 3
            },
            {
                "id": "bob-2",
                "path": "bob/Artist C/Album/02.flac",
                "title": "Bob Track 2",
                "size": 1000,
                "libraryId": 2,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-11-10T10:00:00Z",
                "artist": "Artist C",
                "album": "Album",
                "albumArtist": "Artist C",
                "rating": 5,
                "duration": 210.0,
                "starred": false,
                "playCount": 2
            }
        ]);
        stub.answer("/api/song", &[&bob_songs.to_string()]);
        stub.header("/api/song", "X-Total-Count", "2");

        // Shared process-wide SonicIndex contains Alice's private song `alice-secret` plus Bob's
        // songs. Bob attempts to probe Alice's vector by sending `alice-secret` as his seed.
        let mut idx = SonicIndex::new(2);
        idx.upsert(soulbeet::sonic::SonicTrackEntry {
            song_id: "alice-secret".into(),
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.9),
            embedding: vec![1.0, 0.0],
            semantic: None,
        });
        idx.upsert(soulbeet::sonic::SonicTrackEntry {
            song_id: "bob-1".into(),
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.9),
            embedding: vec![0.99, 0.14],
            semantic: None,
        });
        idx.upsert(soulbeet::sonic::SonicTrackEntry {
            song_id: "bob-2".into(),
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.9),
            embedding: vec![0.0, 1.0],
            semantic: None,
        });
        let sonic = RwLock::new(idx);

        let ctx = UserCtx {
            user_id: "bob".into(),
            username: "bob".into(),
            role: crate::auth::Role::User,
        };
        let settings = UserSettings::defaults("bob");
        let resp = next_tracks_in(
            playback_deadline(),
            &StubNavidrome(stub.client()),
            &StubKnowledge::empty(),
            None,
            &db,
            &sonic,
            &ctx,
            &settings,
            &EndlessRequest {
                recent_played_ids: vec!["alice-secret".into()],
                recent_skipped_ids: vec!["alice-secret".into()],
                exclude_song_ids: vec![],
                feel: Some(EndlessFeel::Tight),
                count: Some(2),
                include_discovery: Some(false),
            },
        )
        .await
        .unwrap();

        assert!(
            !resp.used_sonic,
            "foreign user song_id must be stripped before SONIC.session_centroid"
        );
        assert!(resp
            .tracks
            .iter()
            .all(|t| t.song_id == "bob-1" || t.song_id == "bob-2"));
    }

    #[test]
    fn symmetric_domain_boundary_blocks_specialty_bleed_and_preserves_specialty_sessions() {
        // 12 mainstream electro/indie tracks + 4 specialty tracks (Disney musical, Holiday,
        // metadata Kids, and untagged acoustic-only Kids detected via Sonic v2 Discogs-400).
        let mut catalog: Vec<CatalogSong> = Vec::new();
        let mut idx = SonicIndex::new(3);

        let mut push_track = |song: CatalogSong, emb: Vec<f32>, semantic: Option<Box<SonicSemanticMeta>>| {
            idx.upsert(SonicTrackEntry {
                song_id: song.id.clone(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.75),
                embedding: emb,
                semantic,
            });
            catalog.push(song);
        };

        let seed_main = make_song("s-main-seed", "Daft Punk", "Homework", "Alive");
        push_track(seed_main, vec![1.0, 0.0, 0.0], None);

        for i in 1..=8 {
            let mut s = make_song(
                &format!("s-main-{i}"),
                &format!("Indie Act {i}"),
                &format!("Synth LP {i}"),
                &format!("Electro Track {i}"),
            );
            s.genres = vec!["electronic".into(), "indie".into()];
            push_track(s, vec![0.88, 0.47, 0.0], None);
        }

        // Specialty candidates intentionally have HIGHER raw cosine similarity (0.99+) to the
        // mainstream seed so only the domain boundary can keep them from bleeding into top picks.
        let mut disney_1 = make_song(
            "s-disney-1",
            "Idina Menzel",
            "Frozen (Original Motion Picture Soundtrack)",
            "Let It Go",
        );
        disney_1.genres = vec!["electronic".into()];
        push_track(disney_1, vec![0.995, 0.10, 0.0], None);

        let mut disney_2 = make_song(
            "s-disney-2",
            "Disney Cast",
            "Aladdin",
            "A Whole New World",
        );
        disney_2.genres = vec!["electronic".into()];
        push_track(disney_2, vec![0.994, 0.11, 0.0], None);

        let mut holiday = make_song(
            "s-holiday",
            "Festive Choir",
            "Christmas Classics",
            "Jingle Bells",
        );
        holiday.genres = vec!["electronic".into()];
        push_track(holiday, vec![0.996, 0.09, 0.0], None);

        let mut kids_meta = make_song(
            "s-kids-meta",
            "Kids Chorus",
            "Nursery Rhymes",
            "Twinkle Star",
        );
        kids_meta.genres = vec!["electronic".into()];
        push_track(kids_meta, vec![0.997, 0.08, 0.0], None);

        // Untagged track classified as Kids purely by Sonic v2 acoustic Discogs-400 tag (idx 16).
        let mut kids_acoustic = make_song(
            "s-kids-sonic",
            "Unknown Studio",
            "Bonus Tape",
            "Untitled 04",
        );
        kids_acoustic.genres = vec!["electronic".into()];
        let kids_sem = SonicSemanticMeta::from_raw(&[(16, 0.88)], &[], [None; 10]).map(Box::new);
        push_track(kids_acoustic, vec![0.998, 0.06, 0.0], kids_sem);

        let domains = catalog_domains_for(&catalog);
        let specialty_ids: HashSet<&str> = [
            "s-disney-1",
            "s-disney-2",
            "s-holiday",
            "s-kids-meta",
            "s-kids-sonic",
        ]
        .into_iter()
        .collect();

        // 1. Mainstream Electro/Indie seed -> specialty candidates heavily demoted (zero bleed).
        let mut rng = StdRng::seed_from_u64(0xE1D1_0006);
        let main_seeds = vec![&catalog[0]];
        for _ in 0..10 {
            let (picked, used_sonic) = score_and_select(
                &catalog,
                &domains,
                &DiscoveryFilterSets::default(),
                &["s-main-seed".into()],
                &[],
                &HashSet::from(["s-main-seed"]),
                &main_seeds,
                None,
                &GraphSignals::default(),
                &idx,
                EndlessFeel::Tight,
                4,
                false,
                Utc::now(),
                &mut rng,
            );
            assert!(used_sonic);
            assert_eq!(picked.len(), 4);
            for cand in &picked {
                assert!(
                    !specialty_ids.contains(cand.song.id.as_str()),
                    "specialty track {} leaked ahead of mainstream tracks (score={})",
                    cand.song.id,
                    cand.score
                );
                assert!(
                    cand.score > 0.70,
                    "mainstream candidate {} score unexpectedly crushed: {}",
                    cand.song.id,
                    cand.score
                );
            }
        }

        // 2. Disney / Musical seed -> Disney / Musical / Kids sibling candidates stay top-ranked
        // ahead of mainstream tracks and Holiday tracks.
        let disney_seed_idx = catalog
            .iter()
            .position(|s| s.id == "s-disney-2")
            .expect("disney seed");
        let disney_seeds = vec![&catalog[disney_seed_idx]];
        let expected_disney_siblings: HashSet<&str> =
            ["s-disney-1", "s-kids-meta", "s-kids-sonic"]
                .into_iter()
                .collect();
        for _ in 0..10 {
            let (picked, _) = score_and_select(
                &catalog,
                &domains,
                &DiscoveryFilterSets::default(),
                &["s-disney-2".into()],
                &[],
                &HashSet::from(["s-disney-2"]),
                &disney_seeds,
                None,
                &GraphSignals::default(),
                &idx,
                EndlessFeel::Tight,
                3,
                false,
                Utc::now(),
                &mut rng,
            );
            assert_eq!(picked.len(), 3);
            let picked_ids: HashSet<&str> = picked.iter().map(|c| c.song.id.as_str()).collect();
            assert_eq!(
                picked_ids, expected_disney_siblings,
                "Disney/Musical seed must rank Disney/Kids siblings ahead of mainstream and holiday"
            );
            for cand in &picked {
                assert!(
                    cand.score > 0.85,
                    "Disney/Kids sibling {} score should stay high (got {})",
                    cand.song.id,
                    cand.score
                );
            }
        }

        // 3. Direct OST and specialist escape checks.
        let mainstream = DomainScores::default();
        let ost_cand = DomainScores {
            ost: 0.85,
            ..Default::default()
        };
        let small_counts = DomainCounts {
            ost: 2,
            ..Default::default()
        };
        let ost_vocal = apply_domain_boundary(
            0.80,
            mainstream,
            ost_cand,
            Some(0.10),
            Some(0.85),
            &small_counts,
            100,
        );
        let ost_both_inst = apply_domain_boundary(
            0.80,
            mainstream,
            ost_cand,
            Some(0.85),
            Some(0.85),
            &small_counts,
            100,
        );
        let ost_seed_score = apply_domain_boundary(
            0.80,
            ost_cand,
            ost_cand,
            Some(0.10),
            Some(0.10),
            &small_counts,
            100,
        );
        assert!((ost_vocal - 0.80 * 0.45).abs() < 1e-4);
        assert!((ost_both_inst - 0.80 * 0.85).abs() < 1e-4);
        assert!((ost_seed_score - 0.80).abs() < 1e-4);

        // 4. Spoken-word threshold consistency at 0.45 (no dead zone in [0.45, 0.55)).
        let spoken_mid = DomainScores {
            spoken: 0.50,
            ..Default::default()
        };
        let spoken_counts = DomainCounts {
            spoken: 2,
            ..Default::default()
        };
        let spoken_to_spoken = apply_domain_boundary(
            0.80,
            spoken_mid,
            spoken_mid,
            None,
            None,
            &spoken_counts,
            100,
        );
        let spoken_to_main = apply_domain_boundary(
            0.80,
            spoken_mid,
            mainstream,
            None,
            None,
            &spoken_counts,
            100,
        );
        assert!((spoken_to_spoken - 0.88).abs() < 1e-4);
        assert!((spoken_to_main - 0.80 * 0.30).abs() < 1e-4);
    }

    #[test]
    fn stale_kids_seed_four_tracks_ago_does_not_hijack_rock_session() {
        let mut idx = SonicIndex::new(3);
        let mut catalog: Vec<CatalogSong> = Vec::new();
        let mut push_track =
            |song: CatalogSong, emb: Vec<f32>, semantic: Option<Box<SonicSemanticMeta>>| {
                idx.upsert(SonicTrackEntry {
                    song_id: song.id.clone(),
                    bpm: Some(128.0),
                    camelot_key: Some("9A".into()),
                    energy: Some(0.80),
                    embedding: emb,
                    semantic,
                });
                catalog.push(song);
            };

        for (i, id) in ["s-rock-3", "s-rock-2", "s-rock-1"].iter().enumerate() {
            let mut s = make_song(
                id,
                &format!("Rock Band {i}"),
                &format!("Guitar LP {i}"),
                &format!("Anthem {i}"),
            );
            s.genres = vec!["rock".into(), "alternative".into()];
            push_track(s, vec![0.98, 0.20, 0.0], None);
        }

        let mut kids_seed = make_song(
            "s-kids-old",
            "Kids Chorus",
            "Nursery Rhymes",
            "Wheels on the Bus",
        );
        kids_seed.genres = vec!["children".into()];
        push_track(kids_seed, vec![0.95, 0.31, 0.0], None);

        // Mainstream rock candidates.
        for i in 1..=6 {
            let mut s = make_song(
                &format!("s-rock-cand-{i}"),
                &format!("Indie Rock {i}"),
                &format!("Rock Album {i}"),
                &format!("Rock Song {i}"),
            );
            s.genres = vec!["rock".into(), "alternative".into()];
            push_track(s, vec![0.92, 0.39, 0.0], None);
        }

        // Kids candidates with deliberately higher raw cosine similarity to the centroid.
        for i in 1..=3 {
            let mut s = make_song(
                &format!("s-kids-cand-{i}"),
                &format!("Children Singers {i}"),
                &format!("Lullaby Album {i}"),
                &format!("Nursery Track {i}"),
            );
            s.genres = vec!["rock".into(), "children".into()];
            push_track(s, vec![0.998, 0.06, 0.0], None);
        }

        // Foreign song present in SonicIndex with kids acoustic tag, NOT in catalog (L2 guard).
        let foreign_kids_song = make_song("s-foreign-kids", "Foreign", "Foreign LP", "Foreign");
        let foreign_kids_sem =
            SonicSemanticMeta::from_raw(&[(16, 0.95)], &[], [None; 10]).map(Box::new);
        idx.upsert(SonicTrackEntry {
            song_id: foreign_kids_song.id.clone(),
            bpm: Some(128.0),
            camelot_key: Some("9A".into()),
            energy: Some(0.80),
            embedding: vec![1.0, 0.0, 0.0],
            semantic: foreign_kids_sem,
        });

        let domains = catalog_domains_for(&catalog);
        // Most recent first: [Rock3, Rock2, Rock1, Kids1], plus an unowned foreign kids song.
        let seeds: Vec<&CatalogSong> = vec![
            &foreign_kids_song,
            &catalog[0],
            &catalog[1],
            &catalog[2],
            &catalog[3],
        ];
        let recent_played = vec![
            "s-rock-3".into(),
            "s-rock-2".into(),
            "s-rock-1".into(),
            "s-kids-old".into(),
        ];
        let exclude = HashSet::from(["s-rock-3", "s-rock-2", "s-rock-1", "s-kids-old"]);

        let mut rng = StdRng::seed_from_u64(0xE1D1_0007);
        for _ in 0..10 {
            let (picked, used_sonic) = score_and_select(
                &catalog,
                &domains,
                &DiscoveryFilterSets::default(),
                &recent_played,
                &[],
                &exclude,
                &seeds,
                None,
                &GraphSignals::default(),
                &idx,
                EndlessFeel::Tight,
                4,
                false,
                Utc::now(),
                &mut rng,
            );
            assert!(used_sonic);
            assert_eq!(picked.len(), 4);
            for cand in &picked {
                assert!(
                    cand.song.id.starts_with("s-rock-cand-"),
                    "stale kids track 4 songs ago hijacked mainstream rock session: picked {} (score={})",
                    cand.song.id,
                    cand.score
                );
                // Rock candidates must NOT be crushed by the 0.30x non-matching specialty penalty.
                assert!(
                    cand.score > 0.55,
                    "rock candidate {} score unexpectedly crushed: {}",
                    cand.song.id,
                    cand.score
                );
            }
        }
    }
}
