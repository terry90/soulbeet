//! Core services for Play a Mood (Vibe Mixer), Track Sound Profiles, and Your Sound portrait.
//!
//! All evaluation runs single-pass in memory over the cached `Arc<UserCatalog>` and read-only
//! `&SonicIndex` metadata lookups (zero SQLite hits and zero 1280-dim embedding matrix copies).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use shared::bpm::resolve_effective_bpm;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::recommendation::{
    CandidateSet, ContextualMixDefinition, ContextualMixKind, ContextualMixTrack,
    MixSelectionRules, UpsertContextualMixRequest,
};
use shared::vibe::{
    quick_moods, AudioAnalysisTier, SaveVibeMixRequest, SimilarLibraryTrack, TrackSoundProfile,
    VibeCapabilities, VibeFilter, VibePreviewRequest, VibePreviewResponse, YourSoundPortrait,
};
use soulbeet::engine::vibe_filter::{
    build_vibe_facets, compute_your_sound_portrait, determine_audio_tier,
    evaluate_vibe_candidates, fallback_library_neighbors, human_similarity_reason,
    select_and_order_vibe_tracks, translate_track_sound_profile, VibeTrackInput,
    MIN_FULL_AUDIO_TRACKS,
};
use soulbeet::sonic::{discogs_display_label, SonicTrackMeta};
use sqlx::SqlitePool;
use tracing::warn;

use crate::auth::UserCtx;
use crate::core::catalog::{
    fetch_user_catalog_cached, load_recently_deleted_song_ids, CatalogSong, UserCatalog,
};
use crate::core::contextual::{
    catalog_song_to_mix_track, daily_track_hash, fingerprint_deleted, fingerprint_pending,
    is_staged_discovery_path, normalized_rating, reserved_mix_slug, save_mix_definition_in, MixEditor,
};
use crate::core::index::NavidromeOf;
use crate::core::sonic::SONIC;
use crate::models::contextual::ContextualMixDefinitionRow;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::services::NavidromeLookupError;

const YOUR_SOUND_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_CACHED_PORTRAIT_USERS: usize = 64;
const DEFAULT_PREVIEW_LIMIT: usize = 6;
const MAX_PREVIEW_LIMIT: usize = 50;
const DEFAULT_SIMILAR_LIMIT: usize = 8;
const MAX_SIMILAR_LIMIT: usize = 20;
const LIBRARY_UNREADABLE: &str = "Your library could not be read. Try again in a moment.";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct YourSoundCacheKey {
    user_id: String,
    catalog_generation: u64,
    pending_fp: u64,
    deleted_fp: u64,
    sonic_mix_plan_epoch: u64,
}

struct CachedYourSound {
    portrait: YourSoundPortrait,
    cached_at: Instant,
}

#[derive(Default)]
struct YourSoundCacheState {
    entries: HashMap<YourSoundCacheKey, CachedYourSound>,
    user_epochs: HashMap<String, u64>,
    global_epoch: u64,
}

impl YourSoundCacheState {
    fn token_for(&self, user_id: &str) -> (u64, u64) {
        (
            self.global_epoch,
            self.user_epochs.get(user_id).copied().unwrap_or(0),
        )
    }
}

static YOUR_SOUND_CACHE: LazyLock<Mutex<YourSoundCacheState>> = LazyLock::new(Default::default);

/// Drops cached Your Sound portraits for `user_id`.
pub(crate) fn invalidate_your_sound_cache(user_id: &str) {
    let mut state = YOUR_SOUND_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let entry = state.user_epochs.entry(user_id.to_string()).or_insert(0);
    *entry = entry.wrapping_add(1);
    state.entries.retain(|k, _| k.user_id != user_id);
}

/// Drops cached Your Sound portraits across all users.
pub(crate) fn invalidate_all_your_sound_caches() {
    let mut state = YOUR_SOUND_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    state.global_epoch = state.global_epoch.wrapping_add(1);
    state.entries.clear();
}

/// Validates and normalizes a [`VibeFilter`] for both live preview and saved Living Mixes.
pub(crate) fn validate_and_normalize_vibe_filter(
    filter: &VibeFilter,
) -> Result<VibeFilter, Failure> {
    if let Some(lo) = filter.energy_min {
        if lo > 100 {
            return Err(invalid_input("Energy minimum must be between 0 and 100"));
        }
    }
    if let Some(hi) = filter.energy_max {
        if hi > 100 {
            return Err(invalid_input("Energy maximum must be between 0 and 100"));
        }
    }
    if let (Some(lo), Some(hi)) = (filter.energy_min, filter.energy_max) {
        if lo > hi {
            return Err(invalid_input(
                "Energy minimum must be less than or equal to energy maximum",
            ));
        }
    }

    if let Some(lo) = filter.bpm_min {
        if !(30..=260).contains(&lo) {
            return Err(invalid_input("Pace minimum must be between 30 and 260 BPM"));
        }
    }
    if let Some(hi) = filter.bpm_max {
        if !(30..=260).contains(&hi) {
            return Err(invalid_input("Pace maximum must be between 30 and 260 BPM"));
        }
    }
    if let (Some(lo), Some(hi)) = (filter.bpm_min, filter.bpm_max) {
        if lo > hi {
            return Err(invalid_input(
                "Pace minimum must be less than or equal to pace maximum",
            ));
        }
    }

    if let Some((start, end)) = filter.year_range {
        if !(1900..=2100).contains(&start) || !(1900..=2100).contains(&end) || start > end {
            return Err(invalid_input(
                "Year range must be within 1900..=2100 with start <= end",
            ));
        }
    }

    let mut feels = Vec::with_capacity(filter.feels.len());
    for &feel in &filter.feels {
        if !feels.contains(&feel) {
            feels.push(feel);
        }
    }
    if feels.len() > 8 {
        return Err(invalid_input("Select at most 8 feel tags"));
    }

    let mut styles = Vec::with_capacity(filter.styles.len());
    let mut seen_styles = HashSet::new();
    for raw in &filter.styles {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.len() > 64 {
            return Err(invalid_input("Style tag must be at most 64 characters"));
        }
        if seen_styles.insert(trimmed.to_ascii_lowercase()) {
            styles.push(trimmed.to_string());
        }
    }
    if styles.len() > 12 {
        return Err(invalid_input("Select at most 12 style tags"));
    }

    Ok(VibeFilter {
        energy_min: filter.energy_min,
        energy_max: filter.energy_max,
        bpm_min: filter.bpm_min,
        bpm_max: filter.bpm_max,
        feels,
        styles,
        year_range: filter.year_range,
        rotation: filter.rotation,
    })
}

pub(crate) fn catalog_song_to_vibe_input(song: &CatalogSong) -> VibeTrackInput<'_> {
    VibeTrackInput {
        song_id: song.id.as_str(),
        title: song.title.as_str(),
        artist: song.artist.as_str(),
        artist_key: song.artist_key.as_str(),
        album: song.album.as_str(),
        album_key: song.album_key.as_str(),
        cover_art_id: song.cover_art_id.as_deref(),
        duration_s: (song.duration > 0).then(|| u32::try_from(song.duration).unwrap_or(u32::MAX)),
        year: u16::try_from(song.effective_year).unwrap_or(0),
        rating: song.rating,
        starred: song.starred,
        play_count: song.play_count,
        play_date: song.play_date,
        created_at: song.created_at,
        id3_bpm: song.bpm,
        id3_camelot: song.camelot_key,
        genres: &song.genres,
        raw_genres: &song.raw_genres,
        moods: &song.moods,
        groupings: &song.groupings,
    }
}

/// Returns Play a Mood capabilities, library style/decade facets, and curated 1-tap presets.
pub(crate) async fn vibe_capabilities_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
) -> Result<VibeCapabilities, Failure> {
    let catalog = load_catalog(navidrome, ctx).await?;
    let sonic_status = SONIC.status();
    let indexing_active = matches!(
        sonic_status.state,
        shared::endless::SonicIndexerState::Indexing
    );

    let Some(cat) = catalog else {
        return Ok(VibeCapabilities {
            tier: AudioAnalysisTier::LibraryOnly,
            analyzed_tracks: 0,
            full_profile_tracks: 0,
            total_tracks: 0,
            indexing_active,
            status_note: Some(
                "Link your music library in Settings to start mixing moods.".to_string(),
            ),
            available_styles: Vec::new(),
            available_decades: Vec::new(),
            presets: quick_moods(),
        });
    };

    let (recently_deleted, pending_ids, pending_keys, _) = load_exclusions(db, &ctx.user_id).await;
    let eligible: Vec<&CatalogSong> = eligible_owned_songs(
        cat.songs.as_slice(),
        &recently_deleted,
        &pending_ids,
        &pending_keys,
    );
    let inputs: Vec<VibeTrackInput<'_>> = eligible
        .iter()
        .map(|s| catalog_song_to_vibe_input(s))
        .collect();

    let (analyzed_tracks, full_profile_tracks, available_styles, available_decades) = {
        let index = SONIC
            .index()
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let (analyzed, full) = index.count_analyzed_in(inputs.iter().map(|t| t.song_id));
        let (styles, decades) = build_vibe_facets(&inputs, |id| index.get_meta(id));
        (analyzed, full, styles, decades)
    };

    let total_tracks = inputs.len() as u64;
    let tier = determine_audio_tier(analyzed_tracks, full_profile_tracks);
    let status_note = match tier {
        AudioAnalysisTier::FullAudio => None,
        AudioAnalysisTier::BasicAudio => Some(format!(
            "Mood tuning unlocks as your library scan completes ({full_profile_tracks} / {MIN_FULL_AUDIO_TRACKS} tracks)."
        )),
        AudioAnalysisTier::LibraryOnly if total_tracks == 0 => {
            Some("Add tracks to your library to start mixing moods.".to_string())
        }
        AudioAnalysisTier::LibraryOnly if indexing_active => {
            Some("Scanning your library in the background; filtering by genres, moods, and eras for now.".to_string())
        }
        AudioAnalysisTier::LibraryOnly => None,
    };

    Ok(VibeCapabilities {
        tier,
        analyzed_tracks,
        full_profile_tracks,
        total_tracks,
        indexing_active,
        status_note,
        available_styles,
        available_decades,
        presets: quick_moods(),
    })
}

/// Evaluates a Play a Mood filter in a single in-memory pass over `UserCatalog` + `SONIC.index()`,
/// returning the exact match count, active human summary, and up to `limit` ordered playable tracks.
pub(crate) async fn preview_vibe_mix_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    req: VibePreviewRequest,
    now: DateTime<Utc>,
) -> Result<VibePreviewResponse, Failure> {
    let filter = validate_and_normalize_vibe_filter(&req.filter)?;
    let limit = usize::from(req.limit.unwrap_or(DEFAULT_PREVIEW_LIMIT as u16))
        .clamp(1, MAX_PREVIEW_LIMIT);
    let summary_tags = filter.summary_tags();
    let generated_title = filter.suggested_title();

    let Some(cat) = load_catalog(navidrome, ctx).await? else {
        return Ok(VibePreviewResponse {
            matching_count: 0,
            eligible_total: 0,
            tier: AudioAnalysisTier::LibraryOnly,
            summary: "0 tracks match".to_string(),
            summary_tags,
            generated_title,
            tracks: Vec::new(),
        });
    };

    let (recently_deleted, pending_ids, pending_keys, _) = load_exclusions(db, &ctx.user_id).await;
    let eligible: Vec<&CatalogSong> = eligible_owned_songs(
        cat.songs.as_slice(),
        &recently_deleted,
        &pending_ids,
        &pending_keys,
    );
    let eligible_total = u32::try_from(eligible.len()).unwrap_or(u32::MAX);
    let inputs: Vec<VibeTrackInput<'_>> = eligible
        .iter()
        .map(|s| catalog_song_to_vibe_input(s))
        .collect();

    // Acquire read lock briefly only for metadata evaluation (zero vector cloning, never held across await).
    let (tier, matches) = {
        let index = SONIC
            .index()
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let (analyzed, full) = index.count_analyzed_in(inputs.iter().map(|t| t.song_id));
        let tier = determine_audio_tier(analyzed, full);
        let matches = evaluate_vibe_candidates(&inputs, &filter, tier, now, |id| {
            index.get_meta(id)
        });
        (tier, matches)
    };

    let matching_count = u32::try_from(matches.len()).unwrap_or(u32::MAX);
    let matched_styles: HashMap<usize, Option<String>> = matches
        .iter()
        .map(|m| (m.index, m.matched_style.clone()))
        .collect();

    let date_key = now.format("%Y-%m-%d").to_string();
    let base_seed = daily_track_hash(&ctx.user_id, "vibe_preview", &date_key, "seed");
    let seed = base_seed ^ req.shuffle_seed.unwrap_or(0).wrapping_mul(0x9e37_79b9_7f4a_7c15);

    let ordered_indices = select_and_order_vibe_tracks(&inputs, matches, limit, seed, None);
    let tracks: Vec<ContextualMixTrack> = ordered_indices
        .into_iter()
        .map(|idx| {
            let song = eligible[idx];
            let matched_style = matched_styles.get(&idx).cloned().flatten();
            catalog_song_to_mix_track(song, "vibe_preview", matched_style, None)
        })
        .collect();

    let summary = build_preview_summary(matching_count, &summary_tags);

    Ok(VibePreviewResponse {
        matching_count,
        eligible_total,
        tier,
        summary,
        summary_tags,
        generated_title,
        tracks,
    })
}

/// A supplied slug edits the listener's own mix, even for an administrator.
pub(crate) async fn save_vibe_as_living_mix_in(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: SaveVibeMixRequest,
) -> Result<ContextualMixDefinition, Failure> {
    let title = req.title.trim().to_string();
    if title.is_empty() || title.chars().count() > 80 {
        return Err(invalid_input("Mix title must be between 1 and 80 characters"));
    }
    let subtitle = req
        .subtitle
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref sub) = subtitle {
        if sub.chars().count() > 160 {
            return Err(invalid_input("Mix subtitle must be at most 160 characters"));
        }
    }
    let filter = validate_and_normalize_vibe_filter(&req.filter)?;
    let accent = req
        .accent
        .map(|a| a.trim().to_ascii_lowercase())
        .filter(|a| !a.is_empty());
    if let Some(ref acc) = accent {
        if acc.len() > 24 {
            return Err(invalid_input("Accent token must be at most 24 characters"));
        }
    }

    let has_trigger = req.hour_window.is_some()
        || !req.days_of_week.is_empty()
        || !req.weather_conditions.is_empty();
    let always_surfaced = req.always_surfaced.unwrap_or(!has_trigger);

    let rules = MixSelectionRules {
        year_range: filter.year_range,
        strict_match: true,
        accent,
        vibe: Some(filter),
        ..Default::default()
    };

    let upsert_req = UpsertContextualMixRequest {
        slug: req.slug.unwrap_or_default(),
        kind: ContextualMixKind::Moment,
        custom_name: Some(title),
        custom_description: subtitle,
        global: false,
        enabled: Some(true),
        theme_tags: Vec::new(),
        international_queries: Vec::new(),
        calendar_window: None,
        hour_window: req.hour_window,
        days_of_week: req.days_of_week,
        weather_conditions: req.weather_conditions,
        always_surfaced,
        countries: Vec::new(),
        owned_ratio: 1.0,
        default_local_ratio: None,
        exclude_from_core_taste: false,
        offline_priority: false,
        target_tracks: req.target_tracks.unwrap_or(25).clamp(5, 100),
        sync_to_navidrome: false,
        selection_rules: Some(rules),
    };

    save_mix_definition_in(db, ctx, upsert_req, MixEditor::PersonalMood).await
}

/// Returns a warm, human-translated sound profile and playable similar library tracks for `song_id`.
/// Strictly tenant-scoped to `ctx`'s library and excludes recently deleted and pending discovery tracks.
pub(crate) async fn track_sound_profile_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    song_id: &str,
    limit: Option<usize>,
) -> Result<TrackSoundProfile, Failure> {
    let clean_id = song_id.trim();
    if clean_id.is_empty() {
        return Err(invalid_input("song_id must not be empty"));
    }
    let limit = limit
        .unwrap_or(DEFAULT_SIMILAR_LIMIT)
        .clamp(1, MAX_SIMILAR_LIMIT);

    let Some(cat) = load_optional_catalog(navidrome, ctx).await else {
        return Err(not_found("Track not found in your library"));
    };

    let (recently_deleted, pending_ids, pending_keys, _) = load_exclusions(db, &ctx.user_id).await;
    if recently_deleted.contains(clean_id) {
        return Err(not_found("Track not found in your library"));
    }
    let Some(seed_song) = cat.get(clean_id) else {
        return Err(not_found("Track not found in your library"));
    };

    let eligible: Vec<&CatalogSong> = eligible_owned_songs(
        cat.songs.as_slice(),
        &recently_deleted,
        &pending_ids,
        &pending_keys,
    );
    let eligible_inputs: Vec<VibeTrackInput<'_>> = eligible
        .iter()
        .map(|s| catalog_song_to_vibe_input(s))
        .collect();
    let seed_input = catalog_song_to_vibe_input(seed_song);

    // Build user-scoped allow-set including seed_id (for neighbor query) + eligible owned songs.
    let mut allowed_ids: HashSet<&str> = HashSet::with_capacity(eligible.len() + 1);
    allowed_ids.insert(seed_song.id.as_str());
    for s in &eligible {
        allowed_ids.insert(s.id.as_str());
    }

    // Single brief read lock on SONIC.index() (zero full-matrix clone).
    let (tier, seed_meta, raw_neighbors, neighbor_metas) = {
        let index = SONIC
            .index()
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let (analyzed, full) = index.count_analyzed_in(eligible_inputs.iter().map(|t| t.song_id));
        let tier = determine_audio_tier(analyzed, full);
        let seed_meta = index.get_meta(clean_id).cloned();
        let neighbors = index.top_neighbors_for_song(clean_id, &allowed_ids, limit * 3);
        let mut n_metas: HashMap<String, SonicTrackMeta> = HashMap::with_capacity(neighbors.len());
        for (nid, _) in &neighbors {
            if let Some(m) = index.get_meta(nid) {
                n_metas.insert(nid.clone(), m.clone());
            }
        }
        (tier, seed_meta, neighbors, n_metas)
    };

    let seed_bpm = resolve_effective_bpm(seed_meta.as_ref().and_then(|m| m.bpm), seed_song.bpm);
    let seed_styles = collect_lower_styles(seed_song, seed_meta.as_ref());

    let mut similar_tracks: Vec<SimilarLibraryTrack> = Vec::with_capacity(limit);
    let mut artist_counts: HashMap<&str, usize> = HashMap::new();

    if !raw_neighbors.is_empty() {
        for (nid, cosine) in raw_neighbors {
            if similar_tracks.len() >= limit {
                break;
            }
            if recently_deleted.contains(&nid) || pending_ids.contains(nid.as_str()) {
                continue;
            }
            let Some(cand) = cat.get(&nid) else {
                continue;
            };
            if matches!(cand.rating, 1 | 2)
                || is_staged_discovery_path(&cand.path)
                || pending_keys.contains(cand.track_key.as_str())
            {
                continue;
            }
            let ac = artist_counts
                .get(cand.artist_key.as_str())
                .copied()
                .unwrap_or(0);
            if ac >= 2 {
                continue;
            }
            *artist_counts.entry(cand.artist_key.as_str()).or_insert(0) += 1;

            let cand_meta = neighbor_metas.get(&nid);
            let cand_bpm = resolve_effective_bpm(cand_meta.and_then(|m| m.bpm), cand.bpm);
            let cand_styles = collect_lower_styles(cand, cand_meta);
            let shared_style = seed_styles.iter().any(|st| cand_styles.contains(st));
            let close_era = seed_song.effective_year > 0
                && cand.effective_year > 0
                && seed_song.effective_year.abs_diff(cand.effective_year) <= 8;

            let match_reason =
                human_similarity_reason(cosine, seed_bpm, cand_bpm, shared_style, close_era);
            similar_tracks.push(catalog_song_to_similar_track(cand, match_reason));
        }
    }

    // Graceful fallback to metadata matching when seed track is not yet analyzed or in LibraryOnly.
    if similar_tracks.is_empty() {
        let fallback = fallback_library_neighbors(&seed_input, seed_bpm, &eligible_inputs, limit);
        for (idx, reason) in fallback {
            similar_tracks.push(catalog_song_to_similar_track(eligible[idx], reason));
        }
    }

    Ok(translate_track_sound_profile(
        &seed_input,
        seed_meta.as_ref(),
        tier,
        similar_tracks,
    ))
}

/// Computes (or serves from the 10-minute per-user cache) the fast library-first Your Sound portrait.
/// Makes ZERO blocking external HTTP calls (no MusicBrainz / ListenBrainz network fetches).
pub(crate) async fn your_sound_portrait_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
    now: DateTime<Utc>,
) -> Result<YourSoundPortrait, Failure> {
    let Some(cat) = load_optional_catalog(navidrome, ctx).await else {
        return Ok(compute_your_sound_portrait(
            &[],
            AudioAnalysisTier::LibraryOnly,
            now,
            |_| None,
        ));
    };

    let (recently_deleted, pending_ids, pending_keys, pending_fp) =
        load_exclusions(db, &ctx.user_id).await;
    let deleted_fp = fingerprint_deleted(&recently_deleted);
    let sonic_epoch = SONIC.mix_plan_epoch();

    let key = YourSoundCacheKey {
        user_id: ctx.user_id.clone(),
        catalog_generation: cat.generation,
        pending_fp,
        deleted_fp,
        sonic_mix_plan_epoch: sonic_epoch,
    };
    let instant = Instant::now();

    let token_before = {
        let mut state = YOUR_SOUND_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = state.entries.get(&key) {
            if instant.saturating_duration_since(entry.cached_at) < YOUR_SOUND_CACHE_TTL {
                return Ok(entry.portrait.clone());
            }
        }
        state
            .entries
            .retain(|_, v| instant.saturating_duration_since(v.cached_at) < YOUR_SOUND_CACHE_TTL);
        state.token_for(&ctx.user_id)
    };

    let eligible: Vec<&CatalogSong> = eligible_owned_songs(
        cat.songs.as_slice(),
        &recently_deleted,
        &pending_ids,
        &pending_keys,
    );
    let inputs: Vec<VibeTrackInput<'_>> = eligible
        .iter()
        .map(|s| catalog_song_to_vibe_input(s))
        .collect();

    let portrait = {
        let index = SONIC
            .index()
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let (analyzed, full) = index.count_analyzed_in(inputs.iter().map(|t| t.song_id));
        let tier = determine_audio_tier(analyzed, full);
        compute_your_sound_portrait(&inputs, tier, now, |id| index.get_meta(id))
    };

    {
        let mut state = YOUR_SOUND_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if state.token_for(&ctx.user_id) == token_before {
            if state.entries.len() >= MAX_CACHED_PORTRAIT_USERS && !state.entries.contains_key(&key)
            {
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
                CachedYourSound {
                    portrait: portrait.clone(),
                    cached_at: instant,
                },
            );
        }
    }

    Ok(portrait)
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn invalid_input(msg: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        msg,
    )
}

fn not_found(msg: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::UnknownHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        msg,
    )
}

/// The songs of the user, or `None` when they have linked no library. One that cannot be read is
/// a failure, as an empty answer would say that nothing matches.
async fn load_catalog(
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
) -> Result<Option<Arc<UserCatalog>>, Failure> {
    let navi = match navidrome.navidrome_of(&ctx.id()).await {
        Ok(navi) => navi,
        Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => return Ok(None),
        Err(e) => {
            warn!(
                "Could not resolve Navidrome client for user '{}' in vibe service: {}",
                ctx.user_id, e
            );
            return Err(e.failure(Stage::LibraryCheck, LIBRARY_UNREADABLE));
        }
    };
    match fetch_user_catalog_cached(&ctx.user_id, &navi).await {
        Ok(cat) => Ok(Some(cat)),
        Err(e) => {
            warn!(
                "Could not fetch Navidrome catalog for user '{}' in vibe service: {}",
                ctx.user_id, e
            );
            Err(e.failure(Stage::LibraryCheck, LIBRARY_UNREADABLE))
        }
    }
}

async fn load_optional_catalog(
    navidrome: &dyn NavidromeOf,
    ctx: &UserCtx,
) -> Option<Arc<UserCatalog>> {
    load_catalog(navidrome, ctx).await.ok().flatten()
}

async fn load_exclusions(
    db: &SqlitePool,
    user_id: &str,
) -> (HashSet<String>, HashSet<String>, HashSet<String>, u64) {
    let recently_deleted = load_recently_deleted_song_ids(Some(db), user_id).await;
    let pending = DiscoveryTrackRow::pending_for_user_in(db, user_id)
        .await
        .unwrap_or_default();
    let pending_fp = fingerprint_pending(&pending);
    let pending_ids: HashSet<String> = pending
        .iter()
        .filter_map(|t| t.song_id.as_deref().filter(|s| !s.is_empty()))
        .map(str::to_string)
        .collect();
    let pending_keys: HashSet<String> = pending
        .iter()
        .map(|t| CandidateSet::key(&t.artist, &t.title))
        .collect();
    (recently_deleted, pending_ids, pending_keys, pending_fp)
}

fn eligible_owned_songs<'a>(
    songs: &'a [CatalogSong],
    recently_deleted: &HashSet<String>,
    pending_ids: &HashSet<String>,
    pending_keys: &HashSet<String>,
) -> Vec<&'a CatalogSong> {
    songs
        .iter()
        .filter(|song| {
            !recently_deleted.contains(&song.id)
                && !matches!(song.rating, 1 | 2)
                && !pending_ids.contains(song.id.as_str())
                && !pending_keys.contains(song.track_key.as_str())
                && !is_staged_discovery_path(&song.path)
        })
        .collect()
}

fn build_preview_summary(matching_count: u32, summary_tags: &[String]) -> String {
    let noun = if matching_count == 1 {
        "track matches"
    } else {
        "tracks match"
    };
    if summary_tags.is_empty() {
        format!("{matching_count} {noun}")
    } else {
        let preview_tags: Vec<&str> = summary_tags.iter().take(3).map(String::as_str).collect();
        format!("{matching_count} {noun} · {}", preview_tags.join(" · "))
    }
}

fn collect_lower_styles(song: &CatalogSong, meta: Option<&SonicTrackMeta>) -> HashSet<String> {
    let mut set = HashSet::new();
    for g in &song.genres {
        set.insert(g.clone());
    }
    if let Some(sem) = meta.and_then(|m| m.semantic.as_deref()) {
        for (idx, prob) in sem.discogs_top().take(4) {
            if prob < 0.15 {
                break;
            }
            if let Some(lbl) = discogs_display_label(idx) {
                set.insert(lbl.to_ascii_lowercase());
            }
        }
    }
    set
}

fn catalog_song_to_similar_track(song: &CatalogSong, match_reason: String) -> SimilarLibraryTrack {
    SimilarLibraryTrack {
        song_id: song.id.clone(),
        title: song.title.clone(),
        artist: song.artist.clone(),
        album: (!song.album.is_empty()).then(|| song.album.clone()),
        cover_art_id: song.cover_art_id.clone(),
        duration_s: (song.duration > 0).then(|| u32::try_from(song.duration).unwrap_or(u32::MAX)),
        rating: normalized_rating(Some(song.rating)),
        starred: song.starred,
        suffix: song.suffix.clone(),
        content_type: song.content_type.clone(),
        match_reason,
    }
}

fn slugify_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len().min(40));
    let mut prev_sep = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "custom_mix".to_string()
    } else if out.len() < 2 || reserved_mix_slug(&out) {
        format!("mood_{out}")
    } else {
        out
    }
}

pub(crate) async fn derive_unique_custom_slug(
    db: &SqlitePool,
    title: &str,
) -> Result<String, Failure> {
    let base = slugify_title(title);
    for suffix in 0u32..50 {
        let candidate = if suffix == 0 {
            base.clone()
        } else {
            format!("{base}_{}", suffix + 1)
        };
        let existing = ContextualMixDefinitionRow::get_by_slug_in(db, &candidate)
            .await
            .map_err(|e| crate::core::database_failure(Stage::Input, e))?;
        // A deleted mix still owns its folder until the last staged song has left.
        if existing.is_none()
            && !crate::models::discovery_playlist::DiscoveryTrackRow::has_staged_pack_in(
                db, &candidate, None,
            )
            .await
            .map_err(|e| crate::core::database_failure(Stage::Input, e))?
        {
            return Ok(candidate);
        }
    }
    Ok(format!(
        "{base}_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Role, UserCtx};
    use crate::core::catalog::{invalidate_user_catalog_cache, record_recently_deleted_songs};
    use crate::core::contextual::{
        delete_mix_definition_in, invalidate_mix_plan_cache, resolve_contextual_mix_playlist_in,
        set_mix_enabled_in, upsert_mix_definition_in,
    };
    use crate::core::folder_of;
    use crate::core::sonic::ANALYZER_VERSION;
    use crate::models::track_audio_features::TrackAudioFeatureRow;
    use crate::db::test_db;
    use crate::server_fns::{failure_error, REFUSAL_CODE};
    use crate::test_navidrome::{NavidromeFor, NavidromeStub};
    use async_trait::async_trait;
    use chrono::TimeZone;
    use dioxus::prelude::ServerFnError;
    use shared::recommendation::SetMixEnabledRequest;
    use shared::vibe::{VibeFeel, VibeRotation};
    use soulbeet::navidrome::NavidromeClient;
    use soulbeet::sonic::{encode_f16_le, file_key};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct StubNavidrome(Arc<NavidromeClient>);

    #[async_trait]
    impl NavidromeOf for StubNavidrome {
        async fn navidrome_of(
            &self,
            _user: &crate::auth::UserId,
        ) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
            Ok(Arc::clone(&self.0))
        }
    }

    struct MiniNavidrome {
        addr: String,
        hits: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl MiniNavidrome {
        fn start(songs_json: serde_json::Value) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = format!("http://{}", listener.local_addr().unwrap());
            let body = songs_json.to_string();
            let total = songs_json
                .as_array()
                .map(|a| a.len().to_string())
                .unwrap_or_else(|| "0".to_string());
            let hits = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let hits_bg = Arc::clone(&hits);
            let stop_bg = Arc::clone(&stop);

            let handle = std::thread::spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let mut buf = [0u8; 4096];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let first_line = req.lines().next().unwrap_or("");
                            let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                            let clean_path = path.split('?').next().unwrap_or(path).to_string();
                            hits_bg.lock().unwrap().push(clean_path.clone());

                            let (resp_body, extra_header) = if clean_path == "/auth/login" {
                                (
                                    r#"{"token":"tok","id":"u1","username":"u1","isAdmin":true}"#
                                        .to_string(),
                                    String::new(),
                                )
                            } else if clean_path == "/api/song" {
                                (body.clone(), format!("X-Total-Count: {total}\r\n"))
                            } else {
                                ("{}".to_string(), String::new())
                            };
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{extra_header}Content-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                                resp_body.len()
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                addr,
                hits,
                stop,
                handle: Some(handle),
            }
        }

        fn client(&self) -> Arc<NavidromeClient> {
            Arc::new(NavidromeClient::with_proxy_user(&self.addr, "Remote-User", "u1").unwrap())
        }

        fn song_fetches(&self) -> usize {
            self.hits
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.as_str() == "/api/song")
                .count()
        }
    }

    impl Drop for MiniNavidrome {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_song(
        id: &str,
        title: &str,
        artist: &str,
        genre: &str,
        year: u32,
        bpm: u32,
        play_count: u64,
        play_date: Option<&str>,
        starred: bool,
    ) -> serde_json::Value {
        let mut obj = serde_json::json!({
            "id": id,
            "path": format!("{artist}/Album/{title}.flac"),
            "title": title,
            "size": 1000,
            "libraryId": 1,
            "libraryPath": "/music",
            "missing": false,
            "createdAt": "2025-01-01T00:00:00Z",
            "updatedAt": "2025-01-01T00:00:00Z",
            "artist": artist,
            "album": "Album",
            "albumArtist": artist,
            "genre": genre,
            "genres": [{"id": "g1", "name": genre}],
            "year": year,
            "bpm": bpm,
            "rating": if starred { 5 } else { 0 },
            "duration": 220.0,
            "starred": starred,
            "playCount": play_count
        });
        if let Some(pd) = play_date {
            obj["playDate"] = serde_json::Value::String(pd.to_string());
        }
        obj
    }

    fn listener() -> UserCtx {
        let uid = format!("vibe-{}", uuid::Uuid::new_v4());
        UserCtx { user_id: uid.clone(), username: uid, role: Role::User }
    }

    fn any_mood() -> VibePreviewRequest {
        VibePreviewRequest { filter: VibeFilter::default(), limit: Some(6), shuffle_seed: None }
    }

    #[tokio::test]
    async fn a_library_that_cannot_be_read_is_a_failure_and_not_a_mood_without_songs() {
        let db = test_db::migrated().await;
        let (ctx, now) = (listener(), Utc::now());
        let broken = NavidromeStub::start();
        broken.answer_with_status("/api/song", &[(500, "Internal Server Error")]);
        let locked = || NavidromeLookupError::Database("database is locked".to_string());
        for navidrome in [NavidromeFor(Ok(broken.client())), NavidromeFor(Err(locked))] {
            let lists = vibe_capabilities_in(&db, &navidrome, &ctx).await.unwrap_err();
            let preview = preview_vibe_mix_in(&db, &navidrome, &ctx, any_mood(), now).await;
            for failure in [lists, preview.unwrap_err()] {
                assert_eq!(failure.retry, RetryAdvice::SameSourceLater);
                // Apps from before this answer offer Retry for whatever is not a success.
                let ServerFnError::ServerError { code, message, .. } = failure_error(failure) else {
                    panic!("a failure is an answer of the server");
                };
                assert_eq!((code, message.as_str()), (REFUSAL_CODE, LIBRARY_UNREADABLE));
            }
        }
    }

    #[tokio::test]
    async fn an_empty_library_and_one_that_is_not_linked_answer_with_no_songs() {
        let db = test_db::migrated().await;
        let (ctx, now) = (listener(), Utc::now());
        let empty = NavidromeStub::start();
        empty.answer("/api/song", &["[]"]);
        let not_linked = || NavidromeLookupError::NotLinked;
        for navidrome in [NavidromeFor(Ok(empty.client())), NavidromeFor(Err(not_linked))] {
            let lists = vibe_capabilities_in(&db, &navidrome, &ctx).await.unwrap();
            assert_eq!((lists.total_tracks, lists.presets), (0, quick_moods()));
            let preview = preview_vibe_mix_in(&db, &navidrome, &ctx, any_mood(), now).await;
            let preview = preview.unwrap();
            assert_eq!((preview.matching_count, preview.eligible_total), (0, 0));
        }
    }

    #[tokio::test]
    async fn new_mix_names_leave_seasonal_presets_and_their_aliases_intact() {
        let db = test_db::migrated().await;
        for (role, title, preset) in [
            (Role::Admin, "Holiday", "winter_holiday"),
            (Role::User, "Noel", "winter_holiday"),
            (Role::Admin, "NYE", "new_years_eve"),
        ] {
            let ctx = UserCtx { role, ..listener() };
            folder_of(&db, &ctx.user_id).await;
            let original = ContextualMixDefinitionRow::get_by_slug_in(&db, preset)
                .await
                .unwrap()
                .unwrap();
            let req = serde_json::from_value(serde_json::json!({
                "title": title, "filter": {}
            })).unwrap();
            let saved = save_vibe_as_living_mix_in(&db, &ctx, req).await.unwrap();
            let legacy = SetMixEnabledRequest { slug: title.into(), enabled: original.enabled };
            assert_eq!(set_mix_enabled_in(&db, &ctx, legacy).await.unwrap(), original);
            assert_eq!(saved.owner_user_id.as_deref(), Some(ctx.user_id.as_str()));
            assert_eq!(saved.custom_name.as_deref(), Some(title));
            delete_mix_definition_in(&db, &ctx, &saved.slug).await.unwrap();
        }
    }

    #[tokio::test]
    async fn new_mix_names_leave_rolling_and_seasonal_slugs_available() {
        let db = test_db::migrated().await;
        let ctx = listener();
        folder_of(&db, &ctx.user_id).await;
        for title in ["Balanced", "Conservative", "Adventurous", "Holiday"] {
            let req = serde_json::from_value(serde_json::json!({
                "slug": "", "kind": "moment", "custom_name": title
            })).unwrap();
            let saved = upsert_mix_definition_in(&db, &ctx, req).await.unwrap();
            assert_ne!(saved.slug, title.to_ascii_lowercase());
            delete_mix_definition_in(&db, &ctx, &saved.slug).await.unwrap();
        }
    }

    #[tokio::test]
    async fn mood_edits_cannot_replace_seasonal_presets_even_for_an_admin() {
        let db = test_db::migrated().await;
        let ctx = UserCtx { role: Role::Admin, ..listener() };
        folder_of(&db, &ctx.user_id).await;
        let before = ContextualMixDefinitionRow::get_by_slug_in(&db, "winter_holiday")
            .await
            .unwrap();
        for slug in ["holiday", "winter_holiday"] {
            let req = serde_json::from_value(serde_json::json!({
                "slug": slug, "title": "Chill", "filter": {}
            })).unwrap();
            let error = save_vibe_as_living_mix_in(&db, &ctx, req).await.unwrap_err();
            assert_eq!(error.code, FailureCode::PermissionNotGranted);
        }
        assert_eq!(
            ContextualMixDefinitionRow::current_in(&db, "winter_holiday").await.unwrap(),
            before
        );
    }

    #[tokio::test]
    async fn mood_edits_require_an_existing_personal_mix() {
        let db = test_db::migrated().await;
        let ctx = listener();
        folder_of(&db, &ctx.user_id).await;
        let edit = || serde_json::from_value(serde_json::json!({
            "slug": " Balanced ", "title": "Chill", "filter": {}
        })).unwrap();
        let error = save_vibe_as_living_mix_in(&db, &ctx, edit()).await.unwrap_err();
        assert_eq!(error.code, FailureCode::PermissionNotGranted);
        assert!(ContextualMixDefinitionRow::current_in(&db, "balanced").await.unwrap().is_none());

        // A personal mix created before rolling names were reserved can still be edited.
        let old = serde_json::from_value(serde_json::json!({
            "slug": "balanced", "kind": "moment", "custom_name": "Balanced"
        })).unwrap();
        upsert_mix_definition_in(&db, &ctx, old).await.unwrap();
        let saved = save_vibe_as_living_mix_in(&db, &ctx, edit()).await.unwrap();
        assert_eq!(saved.slug, "balanced");
        assert_eq!(saved.custom_name.as_deref(), Some("Chill"));
        assert_eq!(saved.owner_user_id.as_deref(), Some(ctx.user_id.as_str()));
    }

    #[tokio::test]
    async fn the_name_and_the_note_of_a_mix_are_counted_in_letters() {
        let db = test_db::migrated().await;
        let ctx = listener();
        folder_of(&db, &ctx.user_id).await;
        let save = |title: &str, note: &str| SaveVibeMixRequest {
            title: title.to_string(),
            subtitle: Some(note.to_string()),
            ..serde_json::from_value(serde_json::json!({ "title": "", "filter": {} })).unwrap()
        };
        let (name, note) = ("я".repeat(80), "ю".repeat(160));
        let saved = save_vibe_as_living_mix_in(&db, &ctx, save(&name, &note)).await.unwrap();
        assert_eq!(saved.custom_name.as_deref(), Some(name.as_str()));
        assert_eq!(saved.custom_description.as_deref(), Some(note.as_str()));
        for (name, note) in [("я".repeat(81), note), (name, "ю".repeat(161))] {
            let refused = save_vibe_as_living_mix_in(&db, &ctx, save(&name, &note)).await;
            assert_eq!(refused.unwrap_err().code, FailureCode::InvalidInput);
        }
    }

    #[tokio::test]
    async fn save_vibe_living_mix_resolves_live_and_invalidates_on_sonic_epoch() {
        let db = test_db::migrated().await;
        let uid = format!("vibe-live-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = UserCtx {
            user_id: uid.clone(),
            username: uid.clone(),
            role: Role::User,
        };
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();

        let mut songs = Vec::new();
        let mut song_ids = Vec::new();
        for i in 0..10 {
            let sid = format!("vl-{uid}-{i:02}");
            song_ids.push(sid.clone());
            // Keep metadata uniform (Electronic, 0 ID3 BPM) so energy comes purely from SONIC!
            songs.push(make_song(
                &sid,
                &format!("Cut {i:02}"),
                &format!("Artist {i:02}"),
                "Electronic",
                2020,
                0,
                3,
                Some("2026-12-01T00:00:00Z"),
                false,
            ));
        }

        let stub = MiniNavidrome::start(serde_json::Value::Array(songs));
        let factory = StubNavidrome(stub.client());

        // Save a personal Living Mix requiring calm energy (<= 35%).
        let saved = save_vibe_as_living_mix_in(
            &db,
            &ctx,
            SaveVibeMixRequest {
                title: "Midnight Drift".into(),
                subtitle: Some("Quiet electronic cuts".into()),
                slug: None,
                filter: VibeFilter {
                    energy_max: Some(35),
                    ..Default::default()
                },
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: None,
                target_tracks: Some(15),
                accent: Some("accent".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(saved.owner_user_id.as_deref(), Some(uid.as_str()));
        assert!(saved.always_surfaced);
        assert!(saved.selection_rules.as_ref().unwrap().vibe.is_some());

        // Before SONIC features exist, Electronic infers ~0.72 energy -> 0 matches for <= 35%.
        let before = resolve_contextual_mix_playlist_in(
            &db,
            &factory,
            None,
            &ctx,
            &saved.slug,
            false,
            now,
        )
        .await
        .unwrap();
        assert_eq!(before.tracks.len(), 0);

        // Now hydrate SONIC features where tracks 0..5 are calm (energy 0.20) and 5..10 are electric (0.90).
        let epoch_before = SONIC.mix_plan_epoch();
        for (i, sid) in song_ids.iter().enumerate() {
            let is_calm = i < 5;
            let row = TrackAudioFeatureRow {
                file_key: file_key(1, &format!("Artist {i:02}/Album/Cut {i:02}.flac")),
                song_id: sid.clone(),
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(if is_calm { 78.0 } else { 132.0 }),
                camelot_key: Some("8A".into()),
                energy: Some(if is_calm { 0.20 } else { 0.90 }),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&if is_calm {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                }),
                ..Default::default()
            };
            TrackAudioFeatureRow::upsert(&db, &row).await.unwrap();
        }
        SONIC.hydrate_from_db(&db).await;
        assert_ne!(
            SONIC.mix_plan_epoch(),
            epoch_before,
            "SONIC hydration must bump mix_plan_epoch"
        );

        // Resolving WITHOUT invalidating catalog cache must miss MIX_PLAN_CACHE via mix_plan_epoch
        // and immediately materialize the 5 calm tracks!
        let after = resolve_contextual_mix_playlist_in(
            &db,
            &factory,
            None,
            &ctx,
            &saved.slug,
            false,
            now,
        )
        .await
        .unwrap();
        assert_eq!(after.tracks.len(), 5);
        for tr in &after.tracks {
            let idx: usize = tr.song_id.rsplit('-').next().unwrap().parse().unwrap();
            assert!(idx < 5, "expected only calm tracks 0..5, got {}", tr.song_id);
        }

        // Cleanup global singletons.
        SONIC.remove_song_ids_in(&db, &song_ids).await;
        invalidate_user_catalog_cache(&uid);
        invalidate_mix_plan_cache(&uid);
    }

    #[tokio::test]
    async fn non_admin_permissions_enforce_own_edit_delete_builtin_toggle_and_reject_overwrite() {
        let db = test_db::migrated().await;
        let user_a_id = format!("perm-a-{}", uuid::Uuid::new_v4());
        let user_b_id = format!("perm-b-{}", uuid::Uuid::new_v4());
        folder_of(&db, &user_a_id).await;
        folder_of(&db, &user_b_id).await;

        let ctx_a = UserCtx {
            user_id: user_a_id.clone(),
            username: user_a_id.clone(),
            role: Role::User,
        };
        let ctx_b = UserCtx {
            user_id: user_b_id.clone(),
            username: user_b_id.clone(),
            role: Role::User,
        };

        // 1. Non-admin can create, update, and delete their own Living Mix.
        let own = save_vibe_as_living_mix_in(
            &db,
            &ctx_a,
            SaveVibeMixRequest {
                title: "Sunday Vinyl".into(),
                subtitle: None,
                slug: None,
                filter: VibeFilter {
                    rotation: VibeRotation::FavoritesOnly,
                    ..Default::default()
                },
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: Some(true),
                target_tracks: Some(20),
                accent: None,
            },
        )
        .await
        .unwrap();

        // 2. User B CANNOT overwrite or delete User A's private mix.
        let hijack = save_vibe_as_living_mix_in(
            &db,
            &ctx_b,
            SaveVibeMixRequest {
                title: "Hijacked".into(),
                subtitle: None,
                slug: Some(own.slug.clone()),
                filter: VibeFilter::default(),
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: Some(true),
                target_tracks: Some(20),
                accent: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(hijack.code, FailureCode::PermissionNotGranted);

        let hijack_del = delete_mix_definition_in(&db, &ctx_b, &own.slug)
            .await
            .unwrap_err();
        assert_eq!(hijack_del.code, FailureCode::PermissionNotGranted);

        // 3. Non-admin CANNOT overwrite built-in "drive" mix or create global mix.
        let overwrite_builtin = upsert_mix_definition_in(
            &db,
            &ctx_a,
            UpsertContextualMixRequest {
                slug: "drive".into(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Hacked Drive".into()),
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
                selection_rules: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(overwrite_builtin.code, FailureCode::PermissionNotGranted);

        // 4. Non-admin CAN toggle built-in "drive" per-user without affecting User B.
        let muted = set_mix_enabled_in(
            &db,
            &ctx_a,
            SetMixEnabledRequest {
                slug: "drive".into(),
                enabled: false,
            },
        )
        .await
        .unwrap();
        assert!(!muted.enabled);

        let defs_b = crate::core::contextual::list_mix_definitions_in(&db, &ctx_b)
            .await
            .unwrap();
        let drive_b = defs_b.iter().find(|d| d.slug == "drive").unwrap();
        assert!(drive_b.enabled, "muting built-in for user A must not affect user B");

        // 5. User A CAN delete their own mix cleanly.
        delete_mix_definition_in(&db, &ctx_a, &own.slug)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn track_sound_profile_handles_analyzed_fallback_tenant_isolation_and_recently_deleted() {
        let db = test_db::migrated().await;
        let uid_a = format!("tsp-a-{}", uuid::Uuid::new_v4());
        let uid_b = format!("tsp-b-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid_a).await;
        folder_of(&db, &uid_b).await;

        let ctx_a = UserCtx {
            user_id: uid_a.clone(),
            username: uid_a.clone(),
            role: Role::User,
        };

        let s_a1 = format!("tsp-{uid_a}-1");
        let s_a2 = format!("tsp-{uid_a}-2");
        let s_a3 = format!("tsp-{uid_a}-3");
        let s_b1 = format!("tsp-{uid_b}-1");

        let songs_a = serde_json::Value::Array(vec![
            make_song(&s_a1, "Space Song", "Beach House", "Dream Pop", 2015, 76, 20, None, true),
            make_song(&s_a2, "When the Sun Hits", "Slowdive", "Dream Pop", 1993, 78, 12, None, false),
            make_song(&s_a3, "Blue in Green", "Miles Davis", "Cool Jazz", 1959, 68, 5, None, false),
        ]);
        let stub_a = MiniNavidrome::start(songs_a);
        let factory_a = StubNavidrome(stub_a.client());

        // 1. Unanalyzed fallback (LibraryOnly): returns ID3 pace + library neighbor.
        let unanalyzed = track_sound_profile_in(&db, &factory_a, &ctx_a, &s_a1, Some(5))
            .await
            .unwrap();
        assert!(!unanalyzed.has_audio_profile);
        assert_eq!(unanalyzed.pace_bpm, Some(76));
        assert_eq!(unanalyzed.similar_tracks.len(), 1);
        assert_eq!(unanalyzed.similar_tracks[0].song_id, s_a2);

        // 2. Hydrate SONIC features for User A's tracks AND User B's foreign track (identical vector!).
        let rows = vec![
            (s_a1.clone(), "Beach House/Album/Space Song.flac", [1.0f32, 0.0, 0.0], 76.0, 0.32),
            (s_a2.clone(), "Slowdive/Album/When the Sun Hits.flac", [0.96, 0.28, 0.0], 78.0, 0.36),
            (s_a3.clone(), "Miles Davis/Album/Blue in Green.flac", [0.0, 0.0, 1.0], 68.0, 0.18),
            (s_b1.clone(), "Secret/Album/Private.flac", [1.0, 0.0, 0.0], 76.0, 0.32),
        ];
        for (sid, path, vec, bpm, energy) in &rows {
            let row = TrackAudioFeatureRow {
                file_key: file_key(1, path),
                song_id: sid.clone(),
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(*bpm),
                camelot_key: Some("5A".into()),
                energy: Some(*energy),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(vec),
                ..Default::default()
            };
            TrackAudioFeatureRow::upsert(&db, &row).await.unwrap();
        }
        SONIC.hydrate_from_db(&db).await;

        let analyzed = track_sound_profile_in(&db, &factory_a, &ctx_a, &s_a1, Some(5))
            .await
            .unwrap();
        assert!(analyzed.has_audio_profile);
        assert_eq!(analyzed.musical_key.as_deref(), Some("C minor"));
        assert_eq!(analyzed.energy_level, Some(2));
        // Foreign user's track s_b1 MUST NEVER appear in User A's similar tracks!
        assert!(
            !analyzed.similar_tracks.iter().any(|t| t.song_id == s_b1),
            "foreign user track leaked into similar_tracks"
        );
        assert_eq!(analyzed.similar_tracks[0].song_id, s_a2);
        assert_eq!(analyzed.similar_tracks[0].match_reason, "Very close match");

        // 3. User A probing User B's song_id directly MUST return UnknownHandle!
        let probe_err = track_sound_profile_in(&db, &factory_a, &ctx_a, &s_b1, Some(5))
            .await
            .unwrap_err();
        assert_eq!(probe_err.code, FailureCode::UnknownHandle);

        // 4. Marking s_a2 as recently deleted immediately excludes it from s_a1's similar tracks
        //    and blocks direct lookup of s_a2!
        record_recently_deleted_songs(&uid_a, std::slice::from_ref(&s_a2));
        let after_delete = track_sound_profile_in(&db, &factory_a, &ctx_a, &s_a1, Some(5))
            .await
            .unwrap();
        assert!(!after_delete.similar_tracks.iter().any(|t| t.song_id == s_a2));
        let deleted_err = track_sound_profile_in(&db, &factory_a, &ctx_a, &s_a2, Some(5))
            .await
            .unwrap_err();
        assert_eq!(deleted_err.code, FailureCode::UnknownHandle);

        // Cleanup global state.
        crate::core::catalog::clear_recently_deleted_songs(&uid_a, &[]);
        SONIC
            .remove_song_ids_in(&db, &[s_a1, s_a2, s_a3, s_b1])
            .await;
        invalidate_user_catalog_cache(&uid_a);
    }

    #[tokio::test]
    async fn your_sound_portrait_caches_and_invalidates_on_catalog_invalidation() {
        let db = test_db::migrated().await;
        let uid = format!("ys-cache-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = UserCtx {
            user_id: uid.clone(),
            username: uid.clone(),
            role: Role::User,
        };
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();

        let s1 = format!("ys-{uid}-1");
        let s2 = format!("ys-{uid}-2");
        let songs = serde_json::Value::Array(vec![
            make_song(&s1, "Veridis Quo", "Daft Punk", "French Touch", 2001, 108, 30, Some("2026-08-01T00:00:00Z"), true),
            make_song(&s2, "Teardrop", "Massive Attack", "Trip Hop", 1998, 77, 10, Some("2026-12-08T00:00:00Z"), false),
        ]);
        let stub = MiniNavidrome::start(songs);
        let factory = StubNavidrome(stub.client());

        // First call fetches catalog and caches portrait.
        let p1 = your_sound_portrait_in(&db, &factory, &ctx, now).await.unwrap();
        assert_eq!(p1.total_tracks, 2);
        assert_eq!(p1.total_plays, 40);
        assert_eq!(p1.rising_artists[0].name, "Massive Attack");
        assert_eq!(stub.song_fetches(), 1);

        // Second call hits both catalog cache & Your Sound portrait cache.
        let p2 = your_sound_portrait_in(&db, &factory, &ctx, now).await.unwrap();
        assert_eq!(p2, p1);
        assert_eq!(stub.song_fetches(), 1);

        // Recording a deletion invalidates both catalog cache & Your Sound cache immediately!
        record_recently_deleted_songs(&uid, std::slice::from_ref(&s2));
        let p3 = your_sound_portrait_in(&db, &factory, &ctx, now).await.unwrap();
        assert_eq!(p3.total_tracks, 1);
        assert_eq!(p3.total_plays, 30);
        assert_eq!(stub.song_fetches(), 2);

        // Cleanup.
        crate::core::catalog::clear_recently_deleted_songs(&uid, &[]);
        invalidate_user_catalog_cache(&uid);
    }

    #[tokio::test]
    async fn preview_vibe_mix_excludes_pending_discovery_and_recently_deleted_tracks() {
        let db = test_db::migrated().await;
        let uid = format!("vp-excl-{}", uuid::Uuid::new_v4());
        let folder_id = folder_of(&db, &uid).await;
        let ctx = UserCtx {
            user_id: uid.clone(),
            username: uid.clone(),
            role: Role::User,
        };
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();

        let s_owned = format!("vp-{uid}-owned");
        let s_pending = format!("vp-{uid}-pending");
        let s_deleted = format!("vp-{uid}-deleted");

        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile, status, created_at) \
             VALUES ('dt-pending', ?, 'Pending Track', 'Pending Artist', 'Single', '/music/Discovery/Balanced/p.flac', ?, 'Balanced', 'Pending', '2026-12-10T00:00:00Z')",
        )
        .bind(&s_pending)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let songs = serde_json::Value::Array(vec![
            make_song(&s_owned, "Owned Track", "Owned Artist", "Ambient", 2020, 82, 5, None, true),
            make_song(&s_pending, "Pending Track", "Pending Artist", "Ambient", 2020, 82, 0, None, false),
            make_song(&s_deleted, "Deleted Track", "Deleted Artist", "Ambient", 2020, 82, 5, None, false),
        ]);
        let stub = MiniNavidrome::start(songs);
        let factory = StubNavidrome(stub.client());

        record_recently_deleted_songs(&uid, std::slice::from_ref(&s_deleted));

        let resp = preview_vibe_mix_in(
            &db,
            &factory,
            &ctx,
            VibePreviewRequest {
                filter: VibeFilter {
                    feels: vec![VibeFeel::Chill],
                    ..Default::default()
                },
                limit: Some(10),
                shuffle_seed: None,
            },
            now,
        )
        .await
        .unwrap();

        assert_eq!(resp.eligible_total, 1);
        assert_eq!(resp.matching_count, 1);
        assert_eq!(resp.tracks.len(), 1);
        assert_eq!(resp.tracks[0].song_id, s_owned);

        // Also check capabilities returns curated presets cleanly.
        let caps = vibe_capabilities_in(&db, &factory, &ctx).await.unwrap();
        assert_eq!(caps.total_tracks, 1);
        assert_eq!(caps.presets.len(), 4);
        assert_eq!(caps.presets[0].title, "Late Night Calm");
        assert_eq!(caps.presets[1].title, "Upbeat & Sunny");
        assert_eq!(caps.presets[2].title, "Focus Instrumental");
        assert_eq!(caps.presets[3].title, "Deep Cuts");

        // Cleanup.
        crate::core::catalog::clear_recently_deleted_songs(&uid, &[]);
        invalidate_user_catalog_cache(&uid);
    }

    #[test]
    fn vibe_filter_validation_rejects_out_of_range_and_inverted_bounds() {
        assert!(validate_and_normalize_vibe_filter(&VibeFilter {
            energy_min: Some(101),
            ..Default::default()
        })
        .is_err());
        assert!(validate_and_normalize_vibe_filter(&VibeFilter {
            energy_min: Some(70),
            energy_max: Some(30),
            ..Default::default()
        })
        .is_err());
        assert!(validate_and_normalize_vibe_filter(&VibeFilter {
            bpm_min: Some(20),
            ..Default::default()
        })
        .is_err());
        assert!(validate_and_normalize_vibe_filter(&VibeFilter {
            bpm_min: Some(140),
            bpm_max: Some(100),
            ..Default::default()
        })
        .is_err());
        assert!(validate_and_normalize_vibe_filter(&VibeFilter {
            year_range: Some((2010, 2000)),
            ..Default::default()
        })
        .is_err());

        // Deduplicates styles & feels cleanly.
        let ok = validate_and_normalize_vibe_filter(&VibeFilter {
            feels: vec![VibeFeel::Chill, VibeFeel::Chill],
            styles: vec![" Dream Pop ".into(), "dream pop".into()],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(ok.feels, vec![VibeFeel::Chill]);
        assert_eq!(ok.styles, vec!["Dream Pop".to_string()]);
    }

    #[tokio::test]
    async fn duplicated_moment_mix_with_visual_accent_routes_through_vibe_moment_with_sonic() {
        let db = test_db::migrated().await;
        let uid = format!("accent-mom-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = UserCtx {
            user_id: uid.clone(),
            username: uid.clone(),
            role: Role::User,
        };
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();

        let mut songs = Vec::new();
        let mut song_ids = Vec::new();
        for i in 0..8 {
            let sid = format!("am-{uid}-{i:02}");
            song_ids.push(sid.clone());
            // Uniform metadata (Electronic, 0 BPM) so Moment scoring depends on SONIC features.
            songs.push(make_song(
                &sid,
                &format!("Night Track {i:02}"),
                &format!("Artist {i:02}"),
                "Electronic",
                2021,
                0,
                5,
                Some("2026-12-01T00:00:00Z"),
                false,
            ));
        }

        let stub = MiniNavidrome::start(serde_json::Value::Array(songs));
        let factory = StubNavidrome(stub.client());

        for (i, sid) in song_ids.iter().enumerate() {
            let is_chill = i < 4;
            let row = TrackAudioFeatureRow {
                file_key: file_key(1, &format!("Artist {i:02}/Album/Night Track {i:02}.flac")),
                song_id: sid.clone(),
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(if is_chill { 80.0 } else { 150.0 }),
                camelot_key: Some("8A".into()),
                energy: Some(if is_chill { 0.25 } else { 0.92 }),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&if is_chill {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                }),
                p_relaxed: Some(if is_chill { 0.85 } else { 0.10 }),
                ..Default::default()
            };
            TrackAudioFeatureRow::upsert(&db, &row).await.unwrap();
        }
        SONIC.hydrate_from_db(&db).await;

        let plain_copy = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: String::new(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Late Night Plain".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec!["chill".into(), "late night".into()],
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
                target_tracks: 15,
                sync_to_navidrome: false,
                selection_rules: None,
            },
        )
        .await
        .unwrap();

        let accented_copy = upsert_mix_definition_in(
            &db,
            &ctx,
            UpsertContextualMixRequest {
                slug: String::new(),
                kind: ContextualMixKind::Moment,
                custom_name: Some("Late Night Leaf".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec!["chill".into(), "late night".into()],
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
                target_tracks: 15,
                sync_to_navidrome: false,
                selection_rules: Some(MixSelectionRules {
                    accent: Some("leaf".into()),
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap();

        assert!(
            !accented_copy
                .selection_rules
                .as_ref()
                .unwrap()
                .has_selection_filters()
        );

        let plain_pl = resolve_contextual_mix_playlist_in(
            &db,
            &factory,
            None,
            &ctx,
            &plain_copy.slug,
            false,
            now,
        )
        .await
        .unwrap();
        let accented_pl = resolve_contextual_mix_playlist_in(
            &db,
            &factory,
            None,
            &ctx,
            &accented_copy.slug,
            false,
            now,
        )
        .await
        .unwrap();

        assert!(!plain_pl.tracks.is_empty());
        assert_eq!(accented_pl.tracks.len(), plain_pl.tracks.len());
        let plain_ids: HashSet<&str> = plain_pl.tracks.iter().map(|t| t.song_id.as_str()).collect();
        let accented_ids: HashSet<&str> =
            accented_pl.tracks.iter().map(|t| t.song_id.as_str()).collect();
        assert_eq!(accented_ids, plain_ids);

        SONIC.remove_song_ids_in(&db, &song_ids).await;
        invalidate_user_catalog_cache(&uid);
        invalidate_mix_plan_cache(&uid);
    }

    #[tokio::test]
    async fn smart_rule_vibe_mix_computes_full_audio_tier_over_full_catalog_before_decade_filter() {
        let db = test_db::migrated().await;
        let uid = format!("tier-cat-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = UserCtx {
            user_id: uid.clone(),
            username: uid.clone(),
            role: Role::User,
        };
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();

        // Build 45 FullAudio songs across the library:
        // - 10 songs in the 1990s (5 instrumental + 5 vocal, all tagged "Rock" so only FullAudio
        //   semantic `p_instrumental` distinguishes them; under BasicAudio, Feel::Instrumental
        //   would not apply semantic filtering).
        // - 35 songs in the 2020s so the FULL library crosses MIN_FULL_AUDIO_TRACKS (40) even
        //   though the filtered 1990s pool has only 10 tracks!
        let mut songs = Vec::new();
        let mut song_ids = Vec::new();
        for i in 0..45 {
            let sid = format!("tc-{uid}-{i:02}");
            song_ids.push(sid.clone());
            let year = if i < 10 { 1995 } else { 2022 };
            songs.push(make_song(
                &sid,
                &format!("Track {i:02}"),
                &format!("Artist {i:02}"),
                "Rock",
                year,
                110,
                4,
                Some("2026-12-01T00:00:00Z"),
                false,
            ));
        }

        let stub = MiniNavidrome::start(serde_json::Value::Array(songs));
        let factory = StubNavidrome(stub.client());

        for (i, sid) in song_ids.iter().enumerate() {
            let is_inst = i < 5;
            let row = TrackAudioFeatureRow {
                file_key: file_key(1, &format!("Artist {i:02}/Album/Track {i:02}.flac")),
                song_id: sid.clone(),
                file_size: 1000,
                file_mtime: 1_700_000_000,
                analyzer_version: ANALYZER_VERSION,
                bpm: Some(110.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.55),
                embedding_dim: 3,
                embedding_f16: encode_f16_le(&[1.0, 0.0, 0.0]),
                p_instrumental: Some(if is_inst { 0.92 } else { 0.05 }),
                p_relaxed: Some(0.40),
                ..Default::default()
            };
            TrackAudioFeatureRow::upsert(&db, &row).await.unwrap();
        }
        SONIC.hydrate_from_db(&db).await;

        let saved = save_vibe_as_living_mix_in(
            &db,
            &ctx,
            SaveVibeMixRequest {
                title: "90s Instrumental".into(),
                subtitle: None,
                slug: None,
                filter: VibeFilter {
                    feels: vec![VibeFeel::Instrumental],
                    year_range: Some((1990, 1999)),
                    ..Default::default()
                },
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: Some(true),
                target_tracks: Some(25),
                accent: Some("leaf".into()),
            },
        )
        .await
        .unwrap();

        let pl = resolve_contextual_mix_playlist_in(
            &db,
            &factory,
            None,
            &ctx,
            &saved.slug,
            false,
            now,
        )
        .await
        .unwrap();
        // If tier downgraded to BasicAudio on the 10-track decade pool, Feel::Instrumental would
        // be ignored and all 10 tracks would return; with full-catalog FullAudio tier, only the
        // 5 truly instrumental tracks (0..5) match!
        assert_eq!(pl.tracks.len(), 5);
        for tr in &pl.tracks {
            let idx: usize = tr.song_id.rsplit('-').next().unwrap().parse().unwrap();
            assert!(idx < 5, "expected only instrumental tracks 0..5, got {}", tr.song_id);
        }

        SONIC.remove_song_ids_in(&db, &song_ids).await;
        invalidate_user_catalog_cache(&uid);
        invalidate_mix_plan_cache(&uid);
    }

    #[tokio::test]
    async fn multi_user_duplicate_with_empty_slug_generates_unique_personal_slugs() {
        let db = test_db::migrated().await;
        let uid_a = format!("dup-a-{}", uuid::Uuid::new_v4());
        let uid_b = format!("dup-b-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid_a).await;
        folder_of(&db, &uid_b).await;

        let ctx_a = UserCtx {
            user_id: uid_a.clone(),
            username: uid_a.clone(),
            role: Role::User,
        };
        let ctx_b = UserCtx {
            user_id: uid_b.clone(),
            username: uid_b.clone(),
            role: Role::User,
        };

        let make_dup = || UpsertContextualMixRequest {
            slug: String::new(),
            kind: ContextualMixKind::Moment,
            custom_name: Some("Drive (Custom)".into()),
            custom_description: None,
            global: false,
            enabled: Some(true),
            theme_tags: vec!["driving".into()],
            international_queries: vec![],
            calendar_window: None,
            hour_window: None,
            days_of_week: vec![],
            weather_conditions: vec![],
            always_surfaced: true,
            countries: vec![],
            owned_ratio: 0.8,
            default_local_ratio: None,
            exclude_from_core_taste: false,
            offline_priority: true,
            target_tracks: 25,
            sync_to_navidrome: false,
            selection_rules: Some(MixSelectionRules {
                accent: Some("leaf".into()),
                ..Default::default()
            }),
        };

        let dup_a = upsert_mix_definition_in(&db, &ctx_a, make_dup())
            .await
            .unwrap();
        let dup_b = upsert_mix_definition_in(&db, &ctx_b, make_dup())
            .await
            .unwrap();

        assert_ne!(dup_a.slug, dup_b.slug);
        assert_eq!(dup_a.owner_user_id.as_deref(), Some(uid_a.as_str()));
        assert_eq!(dup_b.owner_user_id.as_deref(), Some(uid_b.as_str()));
    }
}
