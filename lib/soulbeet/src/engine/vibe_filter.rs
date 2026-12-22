//! Pure, zero-I/O evaluator for Play a Mood, Vibe-filtered Living Mixes, Track Sound Profiles,
//! and Your Sound portraits.
//!
//! Operates directly over borrowed library track slices and optional `&SonicTrackMeta` lookups
//! without cloning 1280-dim embedding vectors, keeping live previews well under 5 ms even on
//! large libraries.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use shared::bpm::{bpm_to_pace_u16, resolve_effective_bpm, sanitize_bpm, tempo_label};
use shared::recommendation::{ArtistRef, PlayedArtist, PlayedTrack, TrackRef};
use shared::vibe::{
    AudioAnalysisTier, DecadeFacet, FavoriteEraPortrait, ListeningStylePortrait, RhythmStat,
    RisingArtistPortrait, SignatureSoundPortrait, SimilarLibraryTrack, StyleFacet,
    TrackSoundProfile, VibeFeel, VibeFilter, VibePreset, VibeRotation, YourSoundPortrait,
};

use crate::engine::moment_mix::{sequence_owned_two_opt, SeqNode};
use crate::engine::taste::{compute_momentum_artists, compute_repeat_ratio};
use crate::sonic::{
    bpm_compatibility, discogs_display_label, discogs_parent_genre, moodtheme_display_label,
    CamelotKey, SonicSemanticMeta, SonicSnapshot, SonicTrackMeta,
};

/// Minimum number of tracks with full audio character analysis to unlock `FullAudio` tier.
pub const MIN_FULL_AUDIO_TRACKS: u64 = 40;

const MT_CALM: u8 = 5;
const MT_COOL: u8 = 9;
const MT_DARK: u8 = 11;
const MT_DEEP: u8 = 12;
const MT_DREAM: u8 = 16;
const MT_ENERGETIC: u8 = 18;
const MT_GROOVY: u8 = 25;
const MT_HAPPY: u8 = 26;
const MT_LOVE: u8 = 31;
const MT_MEDITATIVE: u8 = 32;
const MT_MELANCHOLIC: u8 = 33;
const MT_PARTY: u8 = 38;
const MT_POSITIVE: u8 = 39;
const MT_RELAXING: u8 = 41;
const MT_ROMANTIC: u8 = 43;
const MT_SAD: u8 = 44;
const MT_SLOW: u8 = 46;
const MT_SOFT: u8 = 47;
const MT_SOUNDSCAPE: u8 = 48;
const MT_SUMMER: u8 = 51;
const MT_UPBEAT: u8 = 54;
const MT_UPLIFTING: u8 = 55;

/// Borrowed metadata for one eligible owned library track.
#[derive(Debug, Clone, Copy)]
pub struct VibeTrackInput<'a> {
    pub song_id: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub artist_key: &'a str,
    pub album: &'a str,
    pub album_key: &'a str,
    pub cover_art_id: Option<&'a str>,
    pub duration_s: Option<u32>,
    pub year: u16,
    pub rating: u8,
    pub starred: bool,
    pub play_count: u64,
    pub play_date: Option<DateTime<Utc>>,
    pub created_at: Option<DateTime<Utc>>,
    pub id3_bpm: Option<f32>,
    pub id3_camelot: Option<CamelotKey>,
    pub genres: &'a [String],
    pub raw_genres: &'a [String],
    pub moods: &'a [String],
    pub groupings: &'a [String],
}

/// One candidate track matching a [`VibeFilter`].
#[derive(Debug, Clone)]
pub struct VibeMatch {
    pub index: usize,
    pub fit_score: f32,
    pub energy: Option<f32>,
    pub bpm: Option<f32>,
    pub camelot: Option<CamelotKey>,
    pub matched_style: Option<String>,
}

/// Determines the honest listener-facing capability tier from analyzed counts.
pub const fn determine_audio_tier(
    analyzed_tracks: u64,
    full_profile_tracks: u64,
) -> AudioAnalysisTier {
    if full_profile_tracks >= MIN_FULL_AUDIO_TRACKS {
        AudioAnalysisTier::FullAudio
    } else if analyzed_tracks > 0 {
        AudioAnalysisTier::BasicAudio
    } else {
        AudioAnalysisTier::LibraryOnly
    }
}

/// Curated 1-tap default mood presets so new users can tap once and play immediately
/// without touching a single slider.
pub fn curated_vibe_presets() -> Vec<VibePreset> {
    vec![
        VibePreset {
            id: "late_night_calm".to_string(),
            title: "Late Night Calm".to_string(),
            subtitle: "Unhurried, low-key tracks for quiet hours".to_string(),
            filter: VibeFilter {
                energy_max: Some(45),
                bpm_max: Some(105),
                feels: vec![VibeFeel::Chill, VibeFeel::LateNight],
                ..Default::default()
            },
        },
        VibePreset {
            id: "upbeat_sunny".to_string(),
            title: "Upbeat & Sunny".to_string(),
            subtitle: "Bright, lively tracks to lift the room".to_string(),
            filter: VibeFilter {
                energy_min: Some(60),
                bpm_min: Some(100),
                feels: vec![VibeFeel::Upbeat],
                ..Default::default()
            },
        },
        VibePreset {
            id: "focus_instrumental".to_string(),
            title: "Focus Instrumental".to_string(),
            subtitle: "Steady, wordless grooves for deep work".to_string(),
            filter: VibeFilter {
                energy_min: Some(15),
                energy_max: Some(65),
                feels: vec![VibeFeel::Instrumental],
                ..Default::default()
            },
        },
        VibePreset {
            id: "deep_cuts".to_string(),
            title: "Deep Cuts".to_string(),
            subtitle: "Beloved tracks you have not played in a while".to_string(),
            filter: VibeFilter {
                rotation: VibeRotation::Rediscover,
                ..Default::default()
            },
        },
    ]
}

/// Evaluates `filter` in a single O(N) pass over `tracks` while looking up optional audio
/// metadata via `meta_lookup`. Never clones embedding vectors.
pub fn evaluate_vibe_candidates<'a, 'm, F>(
    tracks: &[VibeTrackInput<'a>],
    filter: &VibeFilter,
    tier: AudioAnalysisTier,
    now: DateTime<Utc>,
    meta_lookup: F,
) -> Vec<VibeMatch>
where
    F: Fn(&str) -> Option<&'m SonicTrackMeta>,
{
    let style_chips: Vec<(&str, String)> = filter
        .styles
        .iter()
        .filter_map(|raw| {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| (trimmed, trimmed.to_ascii_lowercase()))
        })
        .collect();

    let mut matches = Vec::with_capacity(tracks.len().min(512));

    for (index, track) in tracks.iter().enumerate() {
        // 1. Rotation filter (applies identically across all 3 tiers).
        if !matches_rotation(track, filter.rotation, now) {
            continue;
        }

        // 2. Era / year filter.
        if let Some((start, end)) = filter.year_range {
            if track.year == 0 || track.year < start || track.year > end {
                continue;
            }
        }

        let meta = meta_lookup(track.song_id);
        let eff_bpm = resolve_effective_bpm(meta.and_then(|m| m.bpm), track.id3_bpm);
        let eff_energy = meta.and_then(|m| m.energy.filter(|e| e.is_finite()));
        let eff_camelot = meta
            .and_then(|m| m.camelot_key.as_deref())
            .and_then(CamelotKey::parse)
            .or(track.id3_camelot);

        // 3. Tempo / BPM bounds.
        let mut fit_sum = 0.0f32;
        let mut fit_parts = 0u32;

        if filter.bpm_min.is_some() || filter.bpm_max.is_some() {
            match eff_bpm.and_then(|b| bpm_to_pace_u16(b).map(|pace| (b, pace))) {
                Some((bpm, pace)) => {
                    if let Some(lo) = filter.bpm_min {
                        if pace < lo {
                            continue;
                        }
                    }
                    if let Some(hi) = filter.bpm_max {
                        if pace > hi {
                            continue;
                        }
                    }
                    fit_sum += band_center_fit(
                        bpm,
                        filter.bpm_min.map(f32::from),
                        filter.bpm_max.map(f32::from),
                        55.0,
                        185.0,
                    );
                    fit_parts += 1;
                }
                None => {
                    // When this candidate lacks audio or ID3 BPM and a preset/filter combines BPM
                    // with feels or styles, allow it to qualify via feel/style matching rather
                    // than collapsing partially analyzed libraries to near-zero matches.
                    if filter.feels.is_empty() && style_chips.is_empty() {
                        continue;
                    }
                }
            }
        }

        // 4. Energy bounds.
        if filter.energy_min.is_some() || filter.energy_max.is_some() {
            // Gate metadata energy fallback per-track whenever this candidate lacks audio-derived
            // energy analysis, rather than disabling fallback globally once 1 track is analyzed.
            let energy_opt = eff_energy.or_else(|| infer_library_energy(track, eff_bpm));
            match energy_opt {
                Some(e) => {
                    let pct = (e.clamp(0.0, 1.0)) * 100.0;
                    if let Some(lo) = filter.energy_min {
                        if pct + 2.0 < f32::from(lo) {
                            continue;
                        }
                    }
                    if let Some(hi) = filter.energy_max {
                        if pct - 2.0 > f32::from(hi) {
                            continue;
                        }
                    }
                    fit_sum += band_center_fit(
                        pct,
                        filter.energy_min.map(f32::from),
                        filter.energy_max.map(f32::from),
                        0.0,
                        100.0,
                    );
                    fit_parts += 1;
                }
                None => {
                    // If this track has neither measured audio energy nor a metadata energy hint,
                    // skip when energy is the sole audio constraint; when feel/style chips are
                    // active, defer to feel/style matching.
                    if filter.feels.is_empty() && style_chips.is_empty() {
                        continue;
                    }
                }
            }
        }

        // 5. Feel chips.
        if !filter.feels.is_empty() {
            let tolerance = if filter.feels.len() >= 2 { 0.06 } else { 0.0 };
            let mut feels_ok = true;
            let mut feel_score_acc = 0.0f32;
            for &feel in &filter.feels {
                match score_feel(track, meta, eff_energy, eff_bpm, feel, tier, tolerance) {
                    Some(score) => feel_score_acc += score,
                    None => {
                        feels_ok = false;
                        break;
                    }
                }
            }
            if !feels_ok {
                continue;
            }
            fit_sum += feel_score_acc / (filter.feels.len() as f32);
            fit_parts += 1;
        }

        // 6. Style / genre chips (OR-matched).
        let mut matched_style = None;
        if !style_chips.is_empty() {
            let Some((style_label, style_fit)) = match_style_chips(track, meta, &style_chips)
            else {
                continue;
            };
            matched_style = Some(style_label);
            fit_sum += style_fit;
            fit_parts += 1;
        }

        let base_fit = if fit_parts > 0 {
            (fit_sum / (fit_parts as f32)).clamp(0.0, 1.0)
        } else {
            0.70
        };

        matches.push(VibeMatch {
            index,
            fit_score: base_fit,
            energy: eff_energy,
            bpm: eff_bpm,
            camelot: eff_camelot,
            matched_style,
        });
    }

    matches
}

/// Orders matching tracks into a musical, artist-spread sequence of up to `limit` indices.
/// Deterministic for a given `seed` (e.g. daily user+slug hash or explicit `shuffle_seed`).
pub fn select_and_order_vibe_tracks(
    tracks: &[VibeTrackInput<'_>],
    mut matches: Vec<VibeMatch>,
    limit: usize,
    seed: u64,
    sonic: Option<&SonicSnapshot>,
) -> Vec<usize> {
    if limit == 0 || matches.is_empty() {
        return Vec::new();
    }

    // Score each match by fit + gentle preference for liked/played tracks + deterministic jitter.
    matches.sort_by(|a, b| {
        let sa = rank_score(&tracks[a.index], a.fit_score, seed);
        let sb = rank_score(&tracks[b.index], b.fit_score, seed);
        sb.total_cmp(&sa)
            .then_with(|| tracks[a.index].song_id.cmp(tracks[b.index].song_id))
    });

    // Enforce artist spread and album cap (relaxing only if needed to fill `limit`).
    let mut selected: Vec<&VibeMatch> = Vec::with_capacity(limit.min(matches.len()));
    let mut deferred: Vec<&VibeMatch> = Vec::new();
    let mut artist_counts: HashMap<&str, usize> = HashMap::new();
    let mut album_counts: HashMap<(&str, &str), usize> = HashMap::new();
    let artist_cap = if matches.len() >= limit * 2 { 2 } else { 3 };

    for m in &matches {
        if selected.len() >= limit {
            break;
        }
        let t = &tracks[m.index];
        let ac = artist_counts.get(t.artist_key).copied().unwrap_or(0);
        let alb_key = (t.artist_key, t.album_key);
        let albc = if !t.album_key.is_empty() {
            album_counts.get(&alb_key).copied().unwrap_or(0)
        } else {
            0
        };
        if ac >= artist_cap || albc >= 2 {
            deferred.push(m);
            continue;
        }
        *artist_counts.entry(t.artist_key).or_insert(0) += 1;
        if !t.album_key.is_empty() {
            *album_counts.entry(alb_key).or_insert(0) += 1;
        }
        selected.push(m);
    }

    if selected.len() < limit {
        for m in deferred {
            if selected.len() >= limit {
                break;
            }
            selected.push(m);
        }
    }

    if selected.len() <= 2 {
        return selected.into_iter().map(|m| m.index).collect();
    }

    // For longer queues (> 8 tracks) or when a snapshot is available, smooth transitions with 2-opt.
    if selected.len() > 8 || sonic.is_some() {
        let nodes: Vec<SeqNode<'_>> = selected
            .iter()
            .map(|m| {
                let t = &tracks[m.index];
                let ep = f64::from(m.energy.unwrap_or(0.5)).clamp(0.0, 1.0);
                let sonic_idx = sonic.and_then(|s| s.index_of(t.song_id));
                SeqNode {
                    artist_key: t.artist_key,
                    ep,
                    bpm: m.bpm,
                    camelot: m.camelot,
                    sonic_idx,
                }
            })
            .collect();
        let mean_ep = nodes.iter().map(|n| n.ep).sum::<f64>() / (nodes.len() as f64);
        let target_ep = vec![mean_ep; nodes.len()];
        let order = sequence_owned_two_opt(&nodes, &target_ep, sonic);
        return order.into_iter().map(|pos| selected[pos].index).collect();
    }

    // For short live previews (<= 8 tracks), simply prevent adjacent duplicate artists.
    let mut indices: Vec<usize> = selected.into_iter().map(|m| m.index).collect();
    separate_adjacent_artists(tracks, &mut indices);
    indices
}

/// Computes available library style/genre chips and decade facets for `VibeCapabilities`.
pub fn build_vibe_facets<'a, 'm, F>(
    tracks: &[VibeTrackInput<'a>],
    meta_lookup: F,
) -> (Vec<StyleFacet>, Vec<DecadeFacet>)
where
    F: Fn(&str) -> Option<&'m SonicTrackMeta>,
{
    let mut style_counts: HashMap<String, (String, u32)> = HashMap::new();
    let mut decade_counts: HashMap<u16, u32> = HashMap::new();

    for track in tracks {
        if (1920..=2099).contains(&track.year) {
            let decade = (track.year / 10) * 10;
            *decade_counts.entry(decade).or_insert(0) += 1;
        }

        let mut track_styles: HashSet<String> = HashSet::new();
        if let Some(sem) = meta_lookup(track.song_id).and_then(|m| m.semantic.as_deref()) {
            for (class_idx, prob) in sem.discogs_top() {
                if prob < 0.20 {
                    break;
                }
                if let Some(label) = discogs_display_label(class_idx) {
                    let key = label.to_ascii_lowercase();
                    if track_styles.insert(key.clone()) {
                        style_counts
                            .entry(key)
                            .and_modify(|(_, c)| *c += 1)
                            .or_insert_with(|| (label.to_string(), 1));
                    }
                }
            }
        }
        for raw in track.raw_genres {
            let clean = raw.trim();
            if clean.is_empty() {
                continue;
            }
            let key = clean.to_ascii_lowercase();
            if track_styles.insert(key.clone()) {
                style_counts
                    .entry(key)
                    .and_modify(|(_, c)| *c += 1)
                    .or_insert_with(|| (clean.to_string(), 1));
            }
        }
    }

    let mut styles: Vec<StyleFacet> = style_counts
        .into_values()
        .map(|(label, track_count)| StyleFacet { label, track_count })
        .collect();
    styles.sort_by(|a, b| {
        b.track_count
            .cmp(&a.track_count)
            .then_with(|| a.label.cmp(&b.label))
    });
    styles.truncate(16);

    let mut decades: Vec<DecadeFacet> = decade_counts
        .into_iter()
        .map(|(decade, track_count)| DecadeFacet {
            decade,
            label: format!("{decade}s"),
            start_year: decade,
            end_year: decade.saturating_add(9),
            track_count,
        })
        .collect();
    decades.sort_by_key(|b| std::cmp::Reverse(b.decade));

    (styles, decades)
}

/// Translates one track's audio features and metadata into a warm, jargon-free
/// [`TrackSoundProfile`].
pub fn translate_track_sound_profile(
    track: &VibeTrackInput<'_>,
    meta: Option<&SonicTrackMeta>,
    tier: AudioAnalysisTier,
    similar_tracks: Vec<SimilarLibraryTrack>,
) -> TrackSoundProfile {
    let has_audio_profile = meta.is_some();

    let energy_pair = meta
        .and_then(|m| m.energy.filter(|e| e.is_finite()))
        .map(energy_level_and_label);
    let energy_level = energy_pair.map(|(lvl, _)| lvl);
    let energy_label = energy_pair.map(|(_, lbl)| lbl.to_string());

    let eff_bpm = resolve_effective_bpm(meta.and_then(|m| m.bpm), track.id3_bpm);
    let pace_bpm = eff_bpm.and_then(bpm_to_pace_u16);
    let pace_label = pace_bpm.map(|b| tempo_label(b).to_string());

    let musical_key = meta
        .and_then(|m| m.camelot_key.as_deref())
        .and_then(CamelotKey::parse)
        .or(track.id3_camelot)
        .map(|k| k.to_musical_key_name().to_string());

    let character_tags = build_character_tags(track, meta);
    let styles = build_track_styles(track, meta);

    TrackSoundProfile {
        song_id: track.song_id.to_string(),
        tier,
        has_audio_profile,
        energy_level,
        energy_label,
        pace_bpm,
        pace_label,
        musical_key,
        character_tags,
        styles,
        similar_tracks,
    }
}

/// Converts internal cosine similarity and metadata affinity into a warm human match reason
/// without ever exposing raw float scores.
pub fn human_similarity_reason(
    cosine: f32,
    seed_bpm: Option<f32>,
    cand_bpm: Option<f32>,
    shared_style: bool,
    close_era: bool,
) -> String {
    let close_pace = match (seed_bpm, cand_bpm) {
        (Some(a), Some(b)) => bpm_compatibility(a, b) >= 0.75,
        _ => false,
    };

    if cosine >= 0.88 {
        "Very close match".to_string()
    } else if cosine >= 0.78 && close_pace {
        "Close match & similar pace".to_string()
    } else if cosine >= 0.78 {
        "Close match".to_string()
    } else if cosine >= 0.68 && shared_style {
        "Same style & feel".to_string()
    } else if cosine >= 0.68 {
        "Similar feel".to_string()
    } else if shared_style && close_pace {
        "Same style & pace".to_string()
    } else if shared_style && close_era {
        "Same style & era".to_string()
    } else {
        "Smooth transition".to_string()
    }
}

/// Library-only similarity fallback when a seed track has no audio analysis vector.
/// Scores shared genres/moods, compatible ID3 BPM, close release era, and artist affinity.
pub fn fallback_library_neighbors(
    seed: &VibeTrackInput<'_>,
    seed_bpm: Option<f32>,
    catalog: &[VibeTrackInput<'_>],
    limit: usize,
) -> Vec<(usize, String)> {
    if limit == 0 || catalog.is_empty() {
        return Vec::new();
    }

    let seed_genres: HashSet<&str> = seed.genres.iter().map(String::as_str).collect();
    let seed_moods: HashSet<&str> = seed.moods.iter().map(String::as_str).collect();

    let mut scored: Vec<(usize, f32, String)> = Vec::new();
    for (idx, cand) in catalog.iter().enumerate() {
        if cand.song_id == seed.song_id {
            continue;
        }
        let shared_genres = cand
            .genres
            .iter()
            .filter(|g| seed_genres.contains(g.as_str()))
            .count();
        let shared_moods = cand
            .moods
            .iter()
            .filter(|m| seed_moods.contains(m.as_str()))
            .count();
        let same_artist = cand.artist_key == seed.artist_key;
        let close_era = seed.year > 0
            && cand.year > 0
            && seed.year.abs_diff(cand.year) <= 8;
        let pace_sim = match (
            resolve_effective_bpm(seed_bpm, seed.id3_bpm),
            cand.id3_bpm.and_then(sanitize_bpm),
        ) {
            (Some(a), Some(b)) => bpm_compatibility(a, b),
            _ => 0.0,
        };

        let mut score = 0.0f32;
        if shared_genres > 0 {
            score += 0.45 + 0.12 * (shared_genres.min(3) as f32 - 1.0);
        }
        if shared_moods > 0 {
            score += 0.30 + 0.08 * (shared_moods.min(2) as f32 - 1.0);
        }
        if pace_sim >= 0.70 {
            score += 0.25 * pace_sim;
        }
        if close_era {
            score += 0.14;
        }
        if same_artist {
            score += 0.22;
        }
        if score <= 0.0 {
            continue;
        }
        // Subtle quality tiebreaker.
        if cand.starred || cand.rating >= 4 {
            score += 0.04;
        }

        let reason = if shared_genres > 0 && pace_sim >= 0.75 {
            "Same style & pace"
        } else if shared_moods > 0 && shared_genres > 0 {
            "Shared mood & style"
        } else if shared_genres > 0 && close_era {
            "Shared genre & era"
        } else if same_artist {
            "Same artist"
        } else if shared_genres > 0 {
            "Similar style in your library"
        } else if shared_moods > 0 {
            "Shared mood"
        } else {
            "Similar in your library"
        };

        scored.push((idx, score, reason.to_string()));
    }

    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| catalog[a.0].song_id.cmp(catalog[b.0].song_id))
    });

    // Cap same artist at 2 tracks so recommendations stay varied.
    let mut out = Vec::with_capacity(limit);
    let mut artist_counts: HashMap<&str, usize> = HashMap::new();
    for (idx, _, reason) in scored {
        if out.len() >= limit {
            break;
        }
        let ak = catalog[idx].artist_key;
        let count = artist_counts.get(ak).copied().unwrap_or(0);
        if count >= 2 {
            continue;
        }
        *artist_counts.entry(ak).or_insert(0) += 1;
        out.push((idx, reason));
    }

    out
}

/// Computes a fast, library-first "Your Sound" listening portrait with zero external HTTP calls,
/// reusing `taste.rs`'s momentum and repeat-ratio formulas.
pub fn compute_your_sound_portrait<'a, 'm, F>(
    tracks: &[VibeTrackInput<'a>],
    tier: AudioAnalysisTier,
    now: DateTime<Utc>,
    meta_lookup: F,
) -> YourSoundPortrait
where
    F: Fn(&str) -> Option<&'m SonicTrackMeta>,
{
    let total_tracks = u32::try_from(tracks.len()).unwrap_or(u32::MAX);
    let mut total_plays = 0u64;
    let mut played_tracks = 0u32;
    let mut favorites_count = 0u32;

    let recent_cutoff = now - chrono::Duration::days(30);

    // Artist aggregation for momentum (reusing `taste::compute_momentum_artists`).
    struct ArtistAgg<'a> {
        display_name: &'a str,
        total_plays: u64,
        recent_plays: u64,
        best_cover: Option<&'a str>,
        best_cover_plays: u64,
    }
    let mut artists: HashMap<&str, ArtistAgg<'a>> = HashMap::new();
    let mut albums: HashSet<(&str, &str)> = HashSet::new();
    let mut played_track_list: Vec<PlayedTrack> = Vec::new();

    // Era & style accumulators (weighted by plays + baseline 1 so unplayed libraries still work).
    let mut era_weights: HashMap<u16, (u64, u32)> = HashMap::new();
    let mut style_weights: HashMap<String, (String, u64, u32)> = HashMap::new();

    // Audio character averages for warm sound_feel_summary.
    let mut bpm_sum = 0.0f64;
    let mut bpm_count = 0u64;
    let mut energy_sum = 0.0f64;
    let mut energy_count = 0u64;

    for track in tracks {
        total_plays = total_plays.saturating_add(track.play_count);
        if track.play_count > 0 {
            played_tracks = played_tracks.saturating_add(1);
            played_track_list.push(PlayedTrack {
                track: TrackRef {
                    is_live: false,
                    title: track.title.to_string(),
                    album: Some(track.album.to_string()),
                    artist: ArtistRef {
                        name: track.artist.to_string(),
                        mbid: None,
                    },
                    mbid: None,
                },
                plays: track.play_count,
            });
        }
        if track.starred || track.rating >= 4 {
            favorites_count = favorites_count.saturating_add(1);
        }
        if !track.album_key.is_empty() {
            albums.insert((track.artist_key, track.album_key));
        }

        let recent_contrib = if track.play_count > 0
            && track.play_date.is_some_and(|dt| dt >= recent_cutoff)
        {
            // Approximate recent activity cleanly from play_count + recency window.
            track.play_count.min(25)
        } else {
            0
        };

        let agg = artists.entry(track.artist_key).or_insert(ArtistAgg {
            display_name: track.artist,
            total_plays: 0,
            recent_plays: 0,
            best_cover: track.cover_art_id,
            best_cover_plays: 0,
        });
        agg.total_plays = agg.total_plays.saturating_add(track.play_count);
        agg.recent_plays = agg.recent_plays.saturating_add(recent_contrib);
        if track.cover_art_id.is_some()
            && (agg.best_cover.is_none() || track.play_count > agg.best_cover_plays)
        {
            agg.best_cover = track.cover_art_id;
            agg.best_cover_plays = track.play_count;
        }

        let weight = track.play_count.max(1);
        if (1920..=2099).contains(&track.year) {
            let decade = (track.year / 10) * 10;
            let entry = era_weights.entry(decade).or_insert((0, 0));
            entry.0 = entry.0.saturating_add(weight);
            entry.1 = entry.1.saturating_add(1);
        }

        let meta = meta_lookup(track.song_id);
        let eff_bpm = resolve_effective_bpm(meta.and_then(|m| m.bpm), track.id3_bpm);
        if let Some(b) = eff_bpm {
            bpm_sum += f64::from(b);
            bpm_count += 1;
        }
        if let Some(e) = meta.and_then(|m| m.energy.filter(|v| v.is_finite())) {
            energy_sum += f64::from(e.clamp(0.0, 1.0));
            energy_count += 1;
        }

        // Collect styles for Signature Sounds.
        let mut seen_track_styles: HashSet<String> = HashSet::new();
        if let Some(sem) = meta.and_then(|m| m.semantic.as_deref()) {
            for (idx, prob) in sem.discogs_top().take(2) {
                if prob < 0.22 {
                    break;
                }
                if let Some(label) = discogs_display_label(idx) {
                    let key = label.to_ascii_lowercase();
                    if seen_track_styles.insert(key.clone()) {
                        let slot = style_weights
                            .entry(key)
                            .or_insert_with(|| (label.to_string(), 0, 0));
                        slot.1 = slot.1.saturating_add(weight);
                        slot.2 = slot.2.saturating_add(1);
                    }
                }
            }
        }
        if seen_track_styles.is_empty() {
            for raw in track.raw_genres.iter().take(2) {
                let clean = raw.trim();
                if clean.is_empty() {
                    continue;
                }
                let key = clean.to_ascii_lowercase();
                if seen_track_styles.insert(key.clone()) {
                    let slot = style_weights
                        .entry(key)
                        .or_insert_with(|| (clean.to_string(), 0, 0));
                    slot.1 = slot.1.saturating_add(weight);
                    slot.2 = slot.2.saturating_add(1);
                }
            }
        }
    }

    let explored_pct = if total_tracks > 0 {
        ((u64::from(played_tracks) * 100) / u64::from(total_tracks)).min(100) as u8
    } else {
        0
    };

    // Listening style (comfort vs exploration) via `taste::compute_repeat_ratio`.
    let listening_style = build_listening_style(
        total_tracks,
        played_tracks,
        total_plays,
        &played_track_list,
    );

    // Rising artists via `taste::compute_momentum_artists`.
    let mut top_all_time: Vec<PlayedArtist> = artists
        .values()
        .filter(|a| a.total_plays > 0)
        .map(|a| PlayedArtist {
            artist: ArtistRef {
                name: a.display_name.to_string(),
                mbid: None,
            },
            plays: a.total_plays,
        })
        .collect();
    top_all_time.sort_by(|a, b| {
        b.plays
            .cmp(&a.plays)
            .then_with(|| a.artist.name.cmp(&b.artist.name))
    });

    let mut top_recent: Vec<PlayedArtist> = artists
        .values()
        .filter(|a| a.recent_plays > 0)
        .map(|a| PlayedArtist {
            artist: ArtistRef {
                name: a.display_name.to_string(),
                mbid: None,
            },
            plays: a.recent_plays,
        })
        .collect();
    top_recent.sort_by(|a, b| {
        b.plays
            .cmp(&a.plays)
            .then_with(|| a.artist.name.cmp(&b.artist.name))
    });

    let momentum = compute_momentum_artists(&top_all_time, &top_recent);
    let mut artist_by_lower: HashMap<String, &ArtistAgg<'a>> = HashMap::with_capacity(artists.len());
    for agg in artists.values() {
        artist_by_lower
            .entry(agg.display_name.to_ascii_lowercase())
            .or_insert(agg);
    }

    let mut rising_artists: Vec<RisingArtistPortrait> = momentum
        .into_iter()
        .take(5)
        .filter_map(|m| {
            let agg = artist_by_lower.get(&m.name.to_ascii_lowercase())?;
            let badge = if m.momentum_score >= 0.85 {
                "New favorite"
            } else if m.momentum_score >= 0.45 {
                "Climbing fast"
            } else {
                "Gaining steam"
            };
            Some(RisingArtistPortrait {
                name: m.name,
                recent_plays: agg.recent_plays,
                total_plays: agg.total_plays,
                badge: badge.to_string(),
                cover_art_id: agg.best_cover.map(str::to_string),
            })
        })
        .collect();

    // If all recent artists are already at the top (so momentum is empty), fall back gracefully
    // to the most active recent artists so the card stays helpful.
    if rising_artists.is_empty() && !top_recent.is_empty() {
        for pa in top_recent.iter().take(5) {
            if let Some(agg) = artist_by_lower.get(&pa.artist.name.to_ascii_lowercase()) {
                rising_artists.push(RisingArtistPortrait {
                    name: pa.artist.name.clone(),
                    recent_plays: agg.recent_plays,
                    total_plays: agg.total_plays,
                    badge: "On repeat".to_string(),
                    cover_art_id: agg.best_cover.map(str::to_string),
                });
            }
        }
    }

    // Favorite eras (top 5 by play-weighted share).
    let total_era_weight: u64 = era_weights.values().map(|(w, _)| *w).sum();
    let mut era_list: Vec<(u16, u64, u32)> = era_weights
        .into_iter()
        .map(|(d, (w, c))| (d, w, c))
        .collect();
    era_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    let favorite_eras: Vec<FavoriteEraPortrait> = era_list
        .into_iter()
        .take(5)
        .map(|(decade, weight, track_count)| {
            let share_pct = (weight.saturating_mul(100))
                .checked_div(total_era_weight)
                .map_or(0, |v| v.clamp(1, 100) as u8);
            FavoriteEraPortrait {
                decade,
                label: format!("{decade}s"),
                start_year: decade,
                end_year: decade.saturating_add(9),
                track_count,
                share_pct,
            }
        })
        .collect();

    // Signature sounds (top 6 by play-weighted share).
    let total_style_weight: u64 = style_weights.values().map(|(_, w, _)| *w).sum();
    let mut style_list: Vec<(String, u64, u32)> = style_weights.into_values().collect();
    style_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let signature_sounds: Vec<SignatureSoundPortrait> = style_list
        .into_iter()
        .take(6)
        .map(|(label, weight, track_count)| {
            let share_pct = (weight.saturating_mul(100))
                .checked_div(total_style_weight)
                .map_or(0, |v| v.clamp(1, 100) as u8);
            SignatureSoundPortrait {
                label,
                track_count,
                share_pct,
            }
        })
        .collect();

    // 4 compact rhythm stats.
    let avg_bpm = (bpm_count > 0).then(|| (bpm_sum / (bpm_count as f64)).round() as u16);
    let fourth_stat = if let Some(bpm) = avg_bpm {
        RhythmStat {
            label: "Average Pace".to_string(),
            value: format!("{bpm} BPM"),
            detail: Some(format!("{} leaning", tempo_label(bpm))),
        }
    } else if let Some(top_era) = favorite_eras.first() {
        RhythmStat {
            label: "Top Era".to_string(),
            value: top_era.label.clone(),
            detail: Some(format!(
                "{} tracks",
                format_with_commas(u64::from(top_era.track_count))
            )),
        }
    } else {
        RhythmStat {
            label: "Albums".to_string(),
            value: format_with_commas(albums.len() as u64),
            detail: Some("In your library".to_string()),
        }
    };

    let rhythm_stats = vec![
        RhythmStat {
            label: "Library Explored".to_string(),
            value: format!("{explored_pct}%"),
            detail: Some(format!(
                "{} of {} tracks",
                format_with_commas(u64::from(played_tracks)),
                format_with_commas(u64::from(total_tracks))
            )),
        },
        RhythmStat {
            label: "Total Plays".to_string(),
            value: format_with_commas(total_plays),
            detail: Some(format!("{} artists", format_with_commas(artists.len() as u64))),
        },
        RhythmStat {
            label: "Favorites".to_string(),
            value: format_with_commas(u64::from(favorites_count)),
            detail: Some("Hearts & top ratings".to_string()),
        },
        fourth_stat,
    ];

    let sound_feel_summary = if tier != AudioAnalysisTier::LibraryOnly
        && energy_count > 0
        && bpm_count > 0
    {
        let avg_e = (energy_sum / (energy_count as f64)) as f32;
        let avg_b = (bpm_sum / (bpm_count as f64)).round() as u16;
        let (_, e_label) = energy_level_and_label(avg_e);
        let p_label = tempo_label(avg_b);
        Some(format!(
            "Mostly {} and {} around {avg_b} BPM",
            e_label.to_ascii_lowercase(),
            p_label.to_ascii_lowercase()
        ))
    } else {
        None
    };

    YourSoundPortrait {
        tier,
        total_tracks,
        total_plays,
        played_tracks,
        favorites_count,
        explored_pct,
        listening_style,
        rhythm_stats,
        rising_artists,
        favorite_eras,
        signature_sounds,
        sound_feel_summary,
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn format_with_commas(n: u64) -> String {
    let digits = n.to_string();
    let len = digits.len();
    if len <= 3 {
        return digits;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn matches_rotation(track: &VibeTrackInput<'_>, rotation: VibeRotation, now: DateTime<Utc>) -> bool {
    match rotation {
        VibeRotation::AllLibrary => true,
        VibeRotation::FavoritesOnly => track.starred || track.rating >= 4,
        VibeRotation::Unheard => track.play_count == 0,
        VibeRotation::Rediscover => {
            if track.play_count < 2 {
                return false;
            }
            let cutoff = now - chrono::Duration::days(90);
            track.play_date.is_none_or(|dt| dt <= cutoff)
        }
    }
}

fn band_center_fit(val: f32, min: Option<f32>, max: Option<f32>, floor: f32, ceil: f32) -> f32 {
    let lo = min.unwrap_or(floor);
    let hi = max.unwrap_or(ceil);
    let center = (lo + hi) * 0.5;
    let half_span = ((hi - lo) * 0.5).max(12.0);
    let dist = (val - center).abs() / half_span;
    (1.0 - 0.35 * dist).clamp(0.45, 1.0)
}

fn score_feel(
    track: &VibeTrackInput<'_>,
    meta: Option<&SonicTrackMeta>,
    eff_energy: Option<f32>,
    eff_bpm: Option<f32>,
    feel: VibeFeel,
    tier: AudioAnalysisTier,
    tol: f32,
) -> Option<f32> {
    if tier == AudioAnalysisTier::FullAudio {
        if let Some(sem) = meta.and_then(|m| m.semantic.as_deref()) {
            return score_feel_semantic(sem, eff_energy, eff_bpm, feel, tol);
        }
    }
    score_feel_fallback(track, eff_energy, eff_bpm, feel, tier)
}

fn score_feel_semantic(
    sem: &SonicSemanticMeta,
    energy: Option<f32>,
    bpm: Option<f32>,
    feel: VibeFeel,
    tol: f32,
) -> Option<f32> {
    let p_inst = sem.p_instrumental().unwrap_or(0.0);
    let p_dance = sem.p_danceable().unwrap_or(0.0);
    let p_acou = sem.p_acoustic().unwrap_or(0.0);
    let p_aggr = sem.p_aggressive().unwrap_or(0.0);
    let p_relax = sem.p_relaxed().unwrap_or(0.0);
    let p_happy = sem.p_happy().unwrap_or(0.0);
    let p_sad = sem.p_sad().unwrap_or(0.0);
    let p_party = sem.p_party().unwrap_or(0.0);
    let p_eng = sem.p_engagement().unwrap_or(0.0);
    let e = energy.unwrap_or(0.5);

    let pass = |val: f32, thresh: f32| -> Option<f32> {
        let effective = (thresh - tol).max(0.05);
        (val >= effective).then(|| ((val - effective) / (1.0 - effective).max(0.1) * 0.4 + 0.6).clamp(0.5, 1.0))
    };

    match feel {
        VibeFeel::Acoustic => pass(p_acou, 0.55),
        VibeFeel::Instrumental => pass(p_inst, 0.60),
        VibeFeel::Vocals => {
            let vocal = 1.0 - p_inst;
            pass(vocal, 0.70)
        }
        VibeFeel::Danceable => pass(p_dance.max(sem.moodtheme_prob(MT_GROOVY)), 0.58),
        VibeFeel::Chill => {
            if p_aggr > 0.40 + tol {
                return None;
            }
            let calm = p_relax
                .max(sem.moodtheme_prob(MT_CALM))
                .max(sem.moodtheme_prob(MT_RELAXING))
                .max(sem.moodtheme_prob(MT_MEDITATIVE))
                .max(sem.moodtheme_prob(MT_SOFT));
            pass(calm, 0.52)
        }
        VibeFeel::Warm => {
            if p_aggr > 0.42 + tol {
                return None;
            }
            let warmth = (p_acou * 0.45 + p_relax * 0.35 + (1.0 - p_aggr) * 0.20)
                .max(sem.moodtheme_prob(MT_LOVE))
                .max(sem.moodtheme_prob(MT_ROMANTIC))
                .max(sem.moodtheme_prob(MT_SOFT));
            pass(warmth, 0.48)
        }
        VibeFeel::Upbeat => {
            let bright = p_happy
                .max(p_eng * 0.85)
                .max(sem.moodtheme_prob(MT_HAPPY))
                .max(sem.moodtheme_prob(MT_UPBEAT))
                .max(sem.moodtheme_prob(MT_UPLIFTING))
                .max(sem.moodtheme_prob(MT_POSITIVE))
                .max(sem.moodtheme_prob(MT_SUMMER));
            pass(bright, 0.50)
        }
        VibeFeel::Melancholic => {
            if p_party > 0.40 + tol {
                return None;
            }
            let mel = p_sad
                .max(sem.moodtheme_prob(MT_MELANCHOLIC))
                .max(sem.moodtheme_prob(MT_SAD));
            pass(mel, 0.45)
        }
        VibeFeel::Moody => {
            if p_party > 0.42 + tol {
                return None;
            }
            let moody = p_sad
                .max(sem.moodtheme_prob(MT_DARK))
                .max(sem.moodtheme_prob(MT_DEEP))
                .max(sem.moodtheme_prob(MT_DREAM))
                .max(sem.moodtheme_prob(MT_MELANCHOLIC));
            pass(moody, 0.42)
        }
        VibeFeel::LateNight => {
            if e > 0.65 + tol || p_aggr > 0.45 + tol {
                return None;
            }
            let nocturnal = (p_relax * 0.55 + (1.0 - e) * 0.45)
                .max(sem.moodtheme_prob(MT_DREAM))
                .max(sem.moodtheme_prob(MT_DEEP))
                .max(sem.moodtheme_prob(MT_COOL))
                .max(sem.moodtheme_prob(MT_SLOW))
                .max(sem.moodtheme_prob(MT_SOUNDSCAPE));
            let slow_bonus = bpm.is_some_and(|b| b <= 112.0);
            let thresh = if slow_bonus { 0.42 } else { 0.48 };
            pass(nocturnal, thresh)
        }
        VibeFeel::Party => {
            let club = p_party
                .max(sem.moodtheme_prob(MT_PARTY))
                .max(if p_dance >= 0.65 && e >= 0.60 {
                    (p_dance + e) * 0.5
                } else {
                    0.0
                });
            pass(club, 0.45)
        }
        VibeFeel::Intimate => {
            if e > 0.55 + tol {
                return None;
            }
            let score = (p_acou * 0.5 + p_relax * 0.5)
                .max(sem.moodtheme_prob(MT_SOFT))
                .max(sem.moodtheme_prob(MT_ROMANTIC));
            pass(score, 0.45)
        }
        VibeFeel::HighEnergy => {
            if e < 0.64 - tol {
                return None;
            }
            let drive = p_eng
                .max(p_aggr)
                .max(sem.moodtheme_prob(MT_ENERGETIC))
                .max(e);
            pass(drive, 0.55)
        }
    }
}

fn score_feel_fallback(
    track: &VibeTrackInput<'_>,
    eff_energy: Option<f32>,
    eff_bpm: Option<f32>,
    feel: VibeFeel,
    tier: AudioAnalysisTier,
) -> Option<f32> {
    let has_any_tag = |needles: &[&str]| -> bool {
        track
            .genres
            .iter()
            .chain(track.moods.iter())
            .chain(track.groupings.iter())
            .any(|tag| needles.iter().any(|n| tag.contains(n)))
    };

    // When measured audio energy is present on this track (BasicAudio or v1 track without
    // semantic heads), use it directly for energy-driven feels first.
    if let Some(e) = eff_energy {
        match feel {
            VibeFeel::Chill if e <= 0.48 => return Some((1.0 - e).clamp(0.55, 0.95)),
            VibeFeel::LateNight if e <= 0.55 => return Some((0.95 - e * 0.6).clamp(0.55, 0.92)),
            VibeFeel::HighEnergy if e >= 0.66 => return Some(e.clamp(0.65, 1.0)),
            VibeFeel::Upbeat if e >= 0.56 => return Some(e.clamp(0.60, 0.95)),
            VibeFeel::Party if e >= 0.62 && eff_bpm.is_none_or(|b| b >= 105.0) => {
                return Some(e.clamp(0.60, 0.95));
            }
            _ => {}
        }
    }
    let _ = tier;

    let matched = match feel {
        VibeFeel::Acoustic => has_any_tag(&[
            "acoustic",
            "folk",
            "unplugged",
            "singer-songwriter",
            "bluegrass",
            "chanson",
            "classical",
            "bossa nova",
        ]),
        VibeFeel::Instrumental => has_any_tag(&[
            "instrumental",
            "ambient",
            "classical",
            "post-rock",
            "soundtrack",
            "lo-fi",
            "lofi",
            "jazz",
            "drone",
            "piano",
        ]),
        VibeFeel::Vocals => {
            !has_any_tag(&["instrumental", "ambient", "soundtrack", "classical"])
                && has_any_tag(&[
                    "pop", "soul", "r&b", "rock", "indie", "folk", "hip hop", "vocal", "chanson",
                ])
        }
        VibeFeel::Danceable => has_any_tag(&[
            "dance",
            "disco",
            "house",
            "funk",
            "electronic",
            "nu-disco",
            "french touch",
            "techno",
            "synthpop",
            "groovy",
        ]),
        VibeFeel::Chill => has_any_tag(&[
            "chill",
            "ambient",
            "downtempo",
            "lo-fi",
            "lofi",
            "jazz",
            "acoustic",
            "folk",
            "dream pop",
            "calm",
            "relax",
        ]),
        VibeFeel::Warm => has_any_tag(&[
            "soul",
            "neo-soul",
            "jazz",
            "folk",
            "acoustic",
            "dream pop",
            "bossa nova",
            "warm",
            "r&b",
        ]),
        VibeFeel::Upbeat => has_any_tag(&[
            "pop",
            "indie pop",
            "funk",
            "disco",
            "reggae",
            "dance",
            "house",
            "upbeat",
            "sunny",
            "happy",
            "uplifting",
        ]),
        VibeFeel::Melancholic => has_any_tag(&[
            "melancholic",
            "sad",
            "shoegaze",
            "slowcore",
            "dream pop",
            "post-punk",
            "blues",
            "folk",
            "trip hop",
        ]),
        VibeFeel::Moody => has_any_tag(&[
            "moody",
            "dark",
            "trip hop",
            "post-punk",
            "darkwave",
            "shoegaze",
            "ambient",
            "post-rock",
            "atmospheric",
        ]),
        VibeFeel::LateNight => has_any_tag(&[
            "late night",
            "trip hop",
            "dream pop",
            "ambient",
            "downtempo",
            "cool jazz",
            "jazz",
            "chill",
            "lo-fi",
            "neo-soul",
            "synthwave",
        ]),
        VibeFeel::Party => has_any_tag(&[
            "party",
            "club",
            "dance",
            "disco",
            "house",
            "funk",
            "hip hop",
            "electronic",
        ]),
        VibeFeel::Intimate => has_any_tag(&[
            "intimate",
            "acoustic",
            "folk",
            "singer-songwriter",
            "piano",
            "jazz",
            "chanson",
            "soft",
        ]),
        VibeFeel::HighEnergy => {
            has_any_tag(&[
                "rock",
                "punk",
                "metal",
                "techno",
                "drum n bass",
                "house",
                "energetic",
                "driving",
                "electronic",
            ]) || eff_bpm.is_some_and(|b| b >= 126.0)
        }
    };

    matched.then_some(0.72)
}

fn infer_library_energy(track: &VibeTrackInput<'_>, bpm: Option<f32>) -> Option<f32> {
    let has = |needles: &[&str]| -> bool {
        track
            .genres
            .iter()
            .chain(track.moods.iter())
            .any(|t| needles.iter().any(|n| t.contains(n)))
    };

    let mut est: Option<f32> = if has(&["ambient", "drone", "lullaby", "meditative", "classical"]) {
        Some(0.22)
    } else if has(&[
        "acoustic",
        "folk",
        "cool jazz",
        "downtempo",
        "chill",
        "lo-fi",
        "trip hop",
        "dream pop",
    ]) {
        Some(0.36)
    } else if has(&["metal", "punk", "hardcore", "drum n bass", "techno", "gabber"]) {
        Some(0.86)
    } else if has(&["house", "dance", "disco", "funk", "electronic", "synthwave", "rock"]) {
        Some(0.72)
    } else if has(&["pop", "indie", "soul", "r&b", "hip hop", "jazz"]) {
        Some(0.54)
    } else {
        None
    };

    if let Some(b) = bpm {
        let bpm_est = ((b - 60.0) / 100.0).clamp(0.15, 0.92);
        est = Some(match est {
            Some(g) => g * 0.65 + bpm_est * 0.35,
            None => bpm_est,
        });
    }
    est
}

fn match_style_chips(
    track: &VibeTrackInput<'_>,
    meta: Option<&SonicTrackMeta>,
    style_chips: &[(&str, String)],
) -> Option<(String, f32)> {
    let mut best: Option<(String, f32)> = None;

    if let Some(sem) = meta.and_then(|m| m.semantic.as_deref()) {
        for (class_idx, prob) in sem.discogs_top() {
            if prob < 0.12 {
                break;
            }
            let display = discogs_display_label(class_idx);
            let parent = discogs_parent_genre(class_idx);
            for (raw, needle) in style_chips {
                let hit_exact = display.is_some_and(|d| d.eq_ignore_ascii_case(needle));
                let hit_parent = parent.is_some_and(|p| p.eq_ignore_ascii_case(needle));
                if hit_exact || hit_parent {
                    let score = if hit_exact {
                        (0.65 + prob * 0.35).min(1.0)
                    } else {
                        (0.55 + prob * 0.25).min(0.85)
                    };
                    if best.as_ref().is_none_or(|(_, s)| score > *s) {
                        best = Some(((*raw).to_string(), score));
                    }
                }
            }
        }
        for (mt_idx, prob) in sem.moodtheme_top() {
            if prob < 0.18 {
                break;
            }
            if let Some(label_str) = moodtheme_display_label(mt_idx) {
                for (raw, needle) in style_chips {
                    if label_str.eq_ignore_ascii_case(needle) {
                        let score = (0.60 + prob * 0.30).min(0.95);
                        if best.as_ref().is_none_or(|(_, s)| score > *s) {
                            best = Some(((*raw).to_string(), score));
                        }
                    }
                }
            }
        }
    }

    for tag in track
        .genres
        .iter()
        .chain(track.moods.iter())
        .chain(track.groupings.iter())
    {
        for (raw, needle) in style_chips {
            if tag == needle || tag.contains(needle.as_str()) {
                let score = if tag == needle { 0.85 } else { 0.68 };
                if best.as_ref().is_none_or(|(_, s)| score > *s) {
                    best = Some(((*raw).to_string(), score));
                }
            }
        }
    }

    best
}

fn rank_score(track: &VibeTrackInput<'_>, fit_score: f32, seed: u64) -> f64 {
    let affinity = if track.starred || track.rating >= 5 {
        0.14
    } else if track.rating == 4 {
        0.10
    } else if track.play_count >= 5 {
        0.06
    } else if track.play_count >= 1 {
        0.03
    } else {
        0.0
    };
    let jitter = deterministic_unit_jitter(seed, track.song_id) * 0.16;
    f64::from(fit_score) + affinity + jitter
}

fn deterministic_unit_jitter(seed: u64, song_id: &str) -> f64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ seed;
    for b in song_id.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // SplitMix64 finalizer for uniform bits.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    ((h >> 11) as f64) / ((1u64 << 53) as f64)
}

fn separate_adjacent_artists(tracks: &[VibeTrackInput<'_>], indices: &mut [usize]) {
    for i in 1..indices.len() {
        if tracks[indices[i]].artist_key == tracks[indices[i - 1]].artist_key {
            if let Some(swap_pos) = ((i + 1)..indices.len())
                .find(|&j| tracks[indices[j]].artist_key != tracks[indices[i - 1]].artist_key)
            {
                indices.swap(i, swap_pos);
            }
        }
    }
}

fn energy_level_and_label(energy: f32) -> (u8, &'static str) {
    let e = energy.clamp(0.0, 1.0);
    if e < 0.22 {
        (1, "Quiet")
    } else if e < 0.42 {
        (2, "Mellow")
    } else if e < 0.62 {
        (3, "Warm")
    } else if e < 0.80 {
        (4, "Lively")
    } else {
        (5, "Electric")
    }
}

fn build_character_tags(track: &VibeTrackInput<'_>, meta: Option<&SonicTrackMeta>) -> Vec<String> {
    let mut scored_tags: Vec<(&'static str, f32)> = Vec::new();

    if let Some(m) = meta {
        if let Some(sem) = m.semantic.as_deref() {
            let candidates: [(&'static str, Option<f32>, f32); 9] = [
                ("Acoustic", sem.p_acoustic(), 0.55),
                ("Instrumental", sem.p_instrumental(), 0.62),
                ("Danceable", sem.p_danceable(), 0.60),
                ("Relaxed", sem.p_relaxed(), 0.58),
                ("Bright", sem.p_happy(), 0.56),
                ("Melancholic", sem.p_sad(), 0.52),
                ("Upbeat", sem.p_party(), 0.52),
                ("Intense", sem.p_aggressive(), 0.56),
                ("Engaging", sem.p_engagement(), 0.68),
            ];
            for (label, prob_opt, thresh) in candidates {
                if let Some(p) = prob_opt {
                    if p >= thresh {
                        scored_tags.push((label, p));
                    }
                }
            }

            // Add curated warm MoodTheme tags when confident.
            for (mt_idx, prob) in sem.moodtheme_top() {
                if prob < 0.25 {
                    break;
                }
                if let Some(label) = moodtheme_display_label(mt_idx) {
                    scored_tags.push((label, prob + 0.15));
                }
            }

            // Late-night calm composite tag when energy is low and relaxed is high.
            if m.energy.is_some_and(|e| e <= 0.42)
                && sem.p_relaxed().is_some_and(|r| r >= 0.55)
                && sem.p_aggressive().is_none_or(|a| a <= 0.30)
            {
                scored_tags.push(("Late-night calm", 0.72));
            }
        } else if let Some(e) = m.energy {
            let (_, lbl) = energy_level_and_label(e);
            scored_tags.push((lbl, 0.70));
        }
    }

    scored_tags.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    let mut out: Vec<String> = Vec::with_capacity(4);
    let mut seen: HashSet<String> = HashSet::new();
    for (label, _) in scored_tags {
        if out.len() >= 4 {
            break;
        }
        let key = label.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(label.to_string());
        }
    }

    // Fall back to cleaned library moods when unanalyzed or sparse.
    if out.is_empty() {
        for mood in track.moods {
            if out.len() >= 4 {
                break;
            }
            let clean = title_case_phrase(mood);
            if !clean.is_empty() && seen.insert(clean.to_ascii_lowercase()) {
                out.push(clean);
            }
        }
    }

    out
}

fn build_track_styles(track: &VibeTrackInput<'_>, meta: Option<&SonicTrackMeta>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(3);
    let mut seen: HashSet<String> = HashSet::new();

    if let Some(sem) = meta.and_then(|m| m.semantic.as_deref()) {
        for (class_idx, prob) in sem.discogs_top() {
            if out.len() >= 3 || prob < 0.15 {
                break;
            }
            if let Some(label) = discogs_display_label(class_idx) {
                if seen.insert(label.to_ascii_lowercase()) {
                    out.push(label.to_string());
                }
            }
        }
    }

    if out.len() < 3 {
        for raw in track.raw_genres {
            if out.len() >= 3 {
                break;
            }
            let clean = raw.trim();
            if !clean.is_empty() && seen.insert(clean.to_ascii_lowercase()) {
                out.push(clean.to_string());
            }
        }
    }

    out
}

fn build_listening_style(
    total_tracks: u32,
    played_tracks: u32,
    total_plays: u64,
    played_track_list: &[PlayedTrack],
) -> ListeningStylePortrait {
    if total_tracks == 0 || total_plays == 0 {
        return ListeningStylePortrait {
            exploration_balance: 50,
            comfort_pct: 50,
            label: "Fresh Canvas".to_string(),
            editorial_summary:
                "Start playing or starring tracks and your listening portrait will take shape here."
                    .to_string(),
        };
    }

    // `taste::compute_repeat_ratio` returns distinct played tracks / total plays in (0.0, 1.0].
    let uniqueness = compute_repeat_ratio(played_track_list).clamp(0.0, 1.0);
    let coverage = (f64::from(played_tracks) / f64::from(total_tracks)).clamp(0.0, 1.0);
    let exploration = ((uniqueness * 0.72 + coverage * 0.28) * 100.0)
        .round()
        .clamp(5.0, 95.0) as u8;
    let comfort = 100u8.saturating_sub(exploration);

    let (label, summary) = if exploration <= 32 {
        (
            "Comfort Loyalist",
            "You return to the records you love most, building deep familiarity with a core rotation.",
        )
    } else if exploration <= 62 {
        (
            "Balanced Explorer",
            "You move naturally between trusted favorites and fresh corners of your library.",
        )
    } else {
        (
            "Restless Crate-Digger",
            "You rarely stay in one spot for long, spreading your plays wide across artists and albums.",
        )
    };

    ListeningStylePortrait {
        exploration_balance: exploration,
        comfort_pct: comfort,
        label: label.to_string(),
        editorial_summary: summary.to_string(),
    }
}

fn title_case_phrase(raw: &str) -> String {
    raw.split_whitespace()
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str().to_lowercase()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use chrono::TimeZone;

    fn sample_meta(
        bpm: f32,
        energy: f32,
        camelot: &str,
        heads: [Option<f32>; 10],
        discogs: &[(u16, f32)],
        moods: &[(u8, f32)],
    ) -> SonicTrackMeta {
        SonicTrackMeta {
            bpm: Some(bpm),
            camelot_key: Some(camelot.to_string()),
            energy: Some(energy),
            semantic: SonicSemanticMeta::from_raw(discogs, moods, heads).map(Box::new),
        }
    }

    #[test]
    fn evaluates_all_three_tiers_cleanly() {
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();
        let genres_calm = vec!["ambient".into(), "cool jazz".into()];
        let raw_calm = vec!["Ambient".into(), "Cool Jazz".into()];
        let moods_calm = vec!["late night".into(), "calm".into()];
        let genres_upbeat = vec!["disco".into(), "funk".into()];
        let raw_upbeat = vec!["Disco".into(), "Funk".into()];
        let moods_upbeat = vec!["upbeat".into(), "sunny".into()];
        let empty: Vec<String> = Vec::new();

        let tracks = vec![
            VibeTrackInput {
                song_id: "calm-1",
                title: "Blue in Green",
                artist: "Miles Davis",
                artist_key: "miles davis",
                album: "Kind of Blue",
                album_key: "kind of blue",
                cover_art_id: Some("calm-1"),
                duration_s: Some(337),
                year: 1959,
                rating: 5,
                starred: true,
                play_count: 14,
                play_date: Some(now - chrono::Duration::days(120)),
                created_at: Some(now - chrono::Duration::days(400)),
                id3_bpm: Some(72.0),
                id3_camelot: CamelotKey::parse("6A"),
                genres: &genres_calm,
                raw_genres: &raw_calm,
                moods: &moods_calm,
                groupings: &empty,
            },
            VibeTrackInput {
                song_id: "upbeat-1",
                title: "Le Freak",
                artist: "Chic",
                artist_key: "chic",
                album: "C'est Chic",
                album_key: "c est chic",
                cover_art_id: Some("upbeat-1"),
                duration_s: Some(328),
                year: 1978,
                rating: 4,
                starred: false,
                play_count: 20,
                play_date: Some(now - chrono::Duration::days(2)),
                created_at: Some(now - chrono::Duration::days(200)),
                id3_bpm: Some(120.0),
                id3_camelot: CamelotKey::parse("8A"),
                genres: &genres_upbeat,
                raw_genres: &raw_upbeat,
                moods: &moods_upbeat,
                groupings: &empty,
            },
        ];

        let mut metas = HashMap::new();
        // [inst, dance, acoustic, aggressive, relaxed, happy, sad, party, engagement, approachability]
        metas.insert(
            "calm-1",
            sample_meta(
                72.0,
                0.22,
                "6A",
                [
                    Some(0.85),
                    Some(0.20),
                    Some(0.90),
                    Some(0.05),
                    Some(0.88),
                    Some(0.25),
                    Some(0.35),
                    Some(0.05),
                    Some(0.35),
                    Some(0.55),
                ],
                &[(212, 0.78), (35, 0.45)], // Cool Jazz, Ambient
                &[(MT_CALM, 0.80), (MT_RELAXING, 0.72)],
            ),
        );
        metas.insert(
            "upbeat-1",
            sample_meta(
                120.0,
                0.86,
                "8A",
                [
                    Some(0.10),
                    Some(0.92),
                    Some(0.12),
                    Some(0.15),
                    Some(0.15),
                    Some(0.85),
                    Some(0.08),
                    Some(0.82),
                    Some(0.84),
                    Some(0.75),
                ],
                &[(52, 0.88)], // Disco
                &[(MT_UPBEAT, 0.82), (MT_PARTY, 0.78)],
            ),
        );

        let late_night_preset = &curated_vibe_presets()[0].filter;
        let upbeat_preset = &curated_vibe_presets()[1].filter;
        let deep_cuts_preset = &curated_vibe_presets()[3].filter;

        // Tier 1: FullAudio
        let full_calm = evaluate_vibe_candidates(
            &tracks,
            late_night_preset,
            AudioAnalysisTier::FullAudio,
            now,
            |id| metas.get(id),
        );
        assert_eq!(full_calm.len(), 1);
        assert_eq!(tracks[full_calm[0].index].song_id, "calm-1");

        let full_upbeat = evaluate_vibe_candidates(
            &tracks,
            upbeat_preset,
            AudioAnalysisTier::FullAudio,
            now,
            |id| metas.get(id),
        );
        assert_eq!(full_upbeat.len(), 1);
        assert_eq!(tracks[full_upbeat[0].index].song_id, "upbeat-1");

        // Tier 2: BasicAudio (BPM + energy only, no semantic heads)
        let mut basic_metas = HashMap::new();
        basic_metas.insert(
            "calm-1",
            SonicTrackMeta {
                bpm: Some(72.0),
                camelot_key: Some("6A".into()),
                energy: Some(0.22),
                semantic: None,
            },
        );
        basic_metas.insert(
            "upbeat-1",
            SonicTrackMeta {
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.86),
                semantic: None,
            },
        );
        let basic_calm = evaluate_vibe_candidates(
            &tracks,
            late_night_preset,
            AudioAnalysisTier::BasicAudio,
            now,
            |id| basic_metas.get(id),
        );
        assert_eq!(basic_calm.len(), 1);
        assert_eq!(tracks[basic_calm[0].index].song_id, "calm-1");

        // Tier 3: LibraryOnly (no audio metadata at all)
        let lib_calm = evaluate_vibe_candidates(
            &tracks,
            late_night_preset,
            AudioAnalysisTier::LibraryOnly,
            now,
            |_| None,
        );
        assert_eq!(lib_calm.len(), 1);
        assert_eq!(tracks[lib_calm[0].index].song_id, "calm-1");

        let lib_deep = evaluate_vibe_candidates(
            &tracks,
            deep_cuts_preset,
            AudioAnalysisTier::LibraryOnly,
            now,
            |_| None,
        );
        assert_eq!(lib_deep.len(), 1);
        assert_eq!(tracks[lib_deep[0].index].song_id, "calm-1");
    }

    #[test]
    fn track_sound_profile_uses_warm_human_language_and_no_jargon() {
        let genres = vec!["cool jazz".into()];
        let raw_genres = vec!["Cool Jazz".into()];
        let moods = vec!["calm".into()];
        let empty: Vec<String> = Vec::new();
        let track = VibeTrackInput {
            song_id: "s1",
            title: "Blue in Green",
            artist: "Miles Davis",
            artist_key: "miles davis",
            album: "Kind of Blue",
            album_key: "kind of blue",
            cover_art_id: Some("s1"),
            duration_s: Some(337),
            year: 1959,
            rating: 5,
            starred: true,
            play_count: 10,
            play_date: None,
            created_at: None,
            id3_bpm: Some(72.0),
            id3_camelot: None,
            genres: &genres,
            raw_genres: &raw_genres,
            moods: &moods,
            groupings: &empty,
        };
        let meta = sample_meta(
            72.4,
            0.25,
            "8A",
            [
                Some(0.88),
                Some(0.15),
                Some(0.92),
                Some(0.04),
                Some(0.86),
                Some(0.20),
                Some(0.30),
                Some(0.05),
                Some(0.40),
                Some(0.60),
            ],
            &[(212, 0.85), (35, 0.35)],
            &[(MT_CALM, 0.76), (10, 0.99)], // 10 = corporate (must be filtered!)
        );

        let profile = translate_track_sound_profile(
            &track,
            Some(&meta),
            AudioAnalysisTier::FullAudio,
            Vec::new(),
        );
        assert_eq!(profile.energy_level, Some(2));
        assert_eq!(profile.energy_label.as_deref(), Some("Mellow"));
        assert_eq!(profile.pace_bpm, Some(72));
        assert_eq!(profile.pace_label.as_deref(), Some("Slow"));
        assert_eq!(profile.musical_key.as_deref(), Some("A minor"));
        assert!(profile.styles.contains(&"Cool Jazz".to_string()));
        assert!(!profile
            .character_tags
            .iter()
            .any(|t| t.eq_ignore_ascii_case("corporate")));
        assert!(!profile.character_tags.is_empty());
        assert!(profile.character_tags.len() <= 4);

        let reason = human_similarity_reason(0.91, Some(72.0), Some(74.0), true, true);
        assert_eq!(reason, "Very close match");
        assert!(!reason.contains("0.91"));
    }

    #[test]
    fn your_sound_portrait_handles_empty_and_populated_libraries() {
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();

        // Empty library: zero panics, zero NaNs, clean default portrait.
        let empty = compute_your_sound_portrait(&[], AudioAnalysisTier::LibraryOnly, now, |_| None);
        assert_eq!(empty.total_tracks, 0);
        assert_eq!(empty.listening_style.label, "Fresh Canvas");
        assert_eq!(empty.rhythm_stats.len(), 4);

        // Populated library with rising artist.
        let g1 = vec!["dream pop".into()];
        let rg1 = vec!["Dream Pop".into()];
        let empty_v: Vec<String> = Vec::new();
        let tracks = vec![
            VibeTrackInput {
                song_id: "t1",
                title: "Space Song",
                artist: "Beach House",
                artist_key: "beach house",
                album: "Depression Cherry",
                album_key: "depression cherry",
                cover_art_id: Some("t1"),
                duration_s: Some(320),
                year: 2015,
                rating: 5,
                starred: true,
                play_count: 40,
                play_date: Some(now - chrono::Duration::days(60)),
                created_at: Some(now - chrono::Duration::days(300)),
                id3_bpm: Some(74.0),
                id3_camelot: None,
                genres: &g1,
                raw_genres: &rg1,
                moods: &empty_v,
                groupings: &empty_v,
            },
            VibeTrackInput {
                song_id: "t2",
                title: "Myth",
                artist: "Slowdive",
                artist_key: "slowdive",
                album: "Souvlaki",
                album_key: "souvlaki",
                cover_art_id: Some("t2"),
                duration_s: Some(290),
                year: 1993,
                rating: 4,
                starred: false,
                play_count: 15,
                play_date: Some(now - chrono::Duration::days(2)),
                created_at: Some(now - chrono::Duration::days(100)),
                id3_bpm: Some(118.0),
                id3_camelot: None,
                genres: &g1,
                raw_genres: &rg1,
                moods: &empty_v,
                groupings: &empty_v,
            },
        ];

        let portrait =
            compute_your_sound_portrait(&tracks, AudioAnalysisTier::LibraryOnly, now, |_| None);
        assert_eq!(portrait.total_tracks, 2);
        assert_eq!(portrait.total_plays, 55);
        assert_eq!(portrait.favorites_count, 2);
        assert_eq!(portrait.explored_pct, 100);
        assert_eq!(portrait.rhythm_stats.len(), 4);
        assert_eq!(portrait.rising_artists.len(), 1);
        assert_eq!(portrait.rising_artists[0].name, "Slowdive");
        assert!(!portrait.favorite_eras.is_empty());
        assert_eq!(portrait.favorite_eras[0].start_year, 2010);
        assert_eq!(portrait.favorite_eras[0].end_year, 2019);
        assert_eq!(portrait.signature_sounds[0].label, "Dream Pop");
    }

    #[test]
    fn single_pass_evaluation_handles_large_catalog_fast() {
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();
        let n = 20_000usize;
        let genres = vec!["electronic".into(), "dream pop".into()];
        let raw_genres = vec!["Electronic".into(), "Dream Pop".into()];
        let moods = vec!["chill".into()];
        let empty: Vec<String> = Vec::new();
        let ids: Vec<String> = (0..n).map(|i| format!("s-{i}")).collect();
        let artist_keys: Vec<String> = (0..n).map(|i| format!("artist-{}", i % 500)).collect();

        let tracks: Vec<VibeTrackInput<'_>> = (0..n)
            .map(|i| VibeTrackInput {
                song_id: ids[i].as_str(),
                title: "Track",
                artist: "Artist",
                artist_key: artist_keys[i].as_str(),
                album: "Album",
                album_key: "album",
                cover_art_id: None,
                duration_s: Some(210),
                year: 1980 + (i % 45) as u16,
                rating: if i % 5 == 0 { 5 } else { 0 },
                starred: i % 7 == 0,
                play_count: (i % 20) as u64,
                play_date: Some(now - chrono::Duration::days((i % 200) as i64)),
                created_at: None,
                id3_bpm: Some(75.0 + (i % 70) as f32),
                id3_camelot: None,
                genres: &genres,
                raw_genres: &raw_genres,
                moods: &moods,
                groupings: &empty,
            })
            .collect();

        let shared_meta = sample_meta(
            98.0,
            0.38,
            "8A",
            [
                Some(0.20),
                Some(0.45),
                Some(0.60),
                Some(0.10),
                Some(0.75),
                Some(0.40),
                Some(0.20),
                Some(0.15),
                Some(0.45),
                Some(0.65),
            ],
            &[(55, 0.70)],
            &[(MT_CALM, 0.72)],
        );

        let filter = VibeFilter {
            energy_min: Some(15),
            energy_max: Some(55),
            bpm_min: Some(80),
            bpm_max: Some(115),
            feels: vec![VibeFeel::Chill],
            year_range: Some((1990, 2015)),
            ..Default::default()
        };

        let start = Instant::now();
        let matches = evaluate_vibe_candidates(
            &tracks,
            &filter,
            AudioAnalysisTier::FullAudio,
            now,
            |_| Some(&shared_meta),
        );
        let elapsed = start.elapsed();

        assert!(!matches.is_empty());
        // Debug builds run ~10x slower than release; verify it stays fast even in unoptimized debug mode.
        assert!(
            elapsed.as_millis() < 250,
            "20k single-pass evaluation took {}ms in debug mode",
            elapsed.as_millis()
        );

        let picked = select_and_order_vibe_tracks(&tracks, matches, 25, 42, None);
        assert_eq!(picked.len(), 25);
    }

    #[test]
    fn rhythm_stat_counts_format_with_thousands_separators() {
        assert_eq!(format_with_commas(0), "0");
        assert_eq!(format_with_commas(999), "999");
        assert_eq!(format_with_commas(1_000), "1,000");
        assert_eq!(format_with_commas(18_420), "18,420");
        assert_eq!(format_with_commas(1_234_567), "1,234,567");
    }

    #[test]
    fn partial_indexing_in_basic_and_full_audio_preserves_unanalyzed_matches() {
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();
        let genres_calm = vec!["ambient".into(), "cool jazz".into()];
        let raw_calm = vec!["Ambient".into(), "Cool Jazz".into()];
        let moods_calm = vec!["late night".into(), "calm".into()];
        let genres_upbeat = vec!["disco".into(), "funk".into()];
        let raw_upbeat = vec!["Disco".into(), "Funk".into()];
        let moods_upbeat = vec!["upbeat".into(), "sunny".into()];
        let empty: Vec<String> = Vec::new();

        // 200 tracks total: 100 calm/ambient (no ID3 BPM) + 100 upbeat/disco (no ID3 BPM).
        let ids: Vec<String> = (0..200).map(|i| format!("t-{i}")).collect();
        let artist_keys: Vec<String> = (0..200).map(|i| format!("artist-{i}")).collect();
        let tracks: Vec<VibeTrackInput<'_>> = (0..200)
            .map(|i| {
                let is_calm = i < 100;
                VibeTrackInput {
                    song_id: ids[i].as_str(),
                    title: if is_calm { "Night Song" } else { "Disco Song" },
                    artist: "Artist",
                    artist_key: artist_keys[i].as_str(),
                    album: "Album",
                    album_key: "album",
                    cover_art_id: None,
                    duration_s: Some(240),
                    year: 2020,
                    rating: 4,
                    starred: false,
                    play_count: 5,
                    play_date: Some(now - chrono::Duration::days(10)),
                    created_at: Some(now - chrono::Duration::days(100)),
                    id3_bpm: None,
                    id3_camelot: None,
                    genres: if is_calm { &genres_calm } else { &genres_upbeat },
                    raw_genres: if is_calm { &raw_calm } else { &raw_upbeat },
                    moods: if is_calm { &moods_calm } else { &moods_upbeat },
                    groupings: &empty,
                }
            })
            .collect();

        let calm_meta = sample_meta(
            76.0,
            0.22,
            "6A",
            [
                Some(0.82),
                Some(0.20),
                Some(0.88),
                Some(0.05),
                Some(0.86),
                Some(0.25),
                Some(0.30),
                Some(0.05),
                Some(0.35),
                Some(0.60),
            ],
            &[(212, 0.80)],
            &[(MT_CALM, 0.82)],
        );
        let upbeat_meta = sample_meta(
            122.0,
            0.84,
            "8A",
            [
                Some(0.10),
                Some(0.90),
                Some(0.15),
                Some(0.12),
                Some(0.15),
                Some(0.88),
                Some(0.08),
                Some(0.80),
                Some(0.82),
                Some(0.75),
            ],
            &[(52, 0.85)],
            &[(MT_UPBEAT, 0.85)],
        );

        let presets = curated_vibe_presets();
        let late_night = &presets[0].filter;
        let upbeat_sunny = &presets[1].filter;
        let focus_inst = &presets[2].filter;

        // Case 1: Only 1 of 200 tracks analyzed (BasicAudio tier).
        let tier_basic = determine_audio_tier(1, 0);
        assert_eq!(tier_basic, AudioAnalysisTier::BasicAudio);
        let one_meta = SonicTrackMeta {
            bpm: Some(122.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.84),
            semantic: None,
        };
        let basic_calm = evaluate_vibe_candidates(&tracks, late_night, tier_basic, now, |id| {
            (id == "t-100").then_some(&one_meta)
        });
        assert_eq!(
            basic_calm.len(),
            100,
            "all 100 unanalyzed calm tracks must still match Late Night Calm in BasicAudio"
        );
        let basic_upbeat =
            evaluate_vibe_candidates(&tracks, upbeat_sunny, tier_basic, now, |id| {
                (id == "t-100").then_some(&one_meta)
            });
        assert_eq!(
            basic_upbeat.len(),
            100,
            "analyzed upbeat track plus 99 unanalyzed upbeat tracks must match Upbeat & Sunny"
        );
        let basic_focus = evaluate_vibe_candidates(&tracks, focus_inst, tier_basic, now, |id| {
            (id == "t-100").then_some(&one_meta)
        });
        assert_eq!(basic_focus.len(), 100);

        // Case 2: 50 of 200 tracks analyzed with full semantic profiles (FullAudio tier:
        // 25 calm + 25 upbeat analyzed, 75 calm + 75 upbeat still unanalyzed).
        let tier_full = determine_audio_tier(50, 50);
        assert_eq!(tier_full, AudioAnalysisTier::FullAudio);
        let full_lookup = |id: &str| {
            let idx: usize = id.strip_prefix("t-")?.parse().ok()?;
            if idx < 25 {
                Some(&calm_meta)
            } else if (100..125).contains(&idx) {
                Some(&upbeat_meta)
            } else {
                None
            }
        };
        let full_calm =
            evaluate_vibe_candidates(&tracks, late_night, tier_full, now, full_lookup);
        assert_eq!(
            full_calm.len(),
            100,
            "25 analyzed + 75 unanalyzed calm tracks must match Late Night Calm in FullAudio"
        );
        let full_upbeat =
            evaluate_vibe_candidates(&tracks, upbeat_sunny, tier_full, now, full_lookup);
        assert_eq!(
            full_upbeat.len(),
            100,
            "25 analyzed + 75 unanalyzed upbeat tracks must match Upbeat & Sunny in FullAudio"
        );

        // Energy-only filter still respects inferred metadata energy on unanalyzed tracks:
        // calm tracks infer energy ~0.22 (matches <= 45), upbeat tracks infer ~0.72 (excluded).
        let energy_only = VibeFilter {
            energy_max: Some(45),
            ..Default::default()
        };
        let low_energy =
            evaluate_vibe_candidates(&tracks, &energy_only, tier_full, now, full_lookup);
        assert_eq!(low_energy.len(), 100);
    }

    #[test]
    fn style_chip_matching_preserves_raw_label_when_blank_entries_precede_it() {
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 20, 0, 0).unwrap();
        let genres = vec!["cool jazz".into()];
        let raw_genres = vec!["Cool Jazz".into()];
        let empty: Vec<String> = Vec::new();
        let tracks = vec![VibeTrackInput {
            song_id: "s1",
            title: "Blue in Green",
            artist: "Miles Davis",
            artist_key: "miles davis",
            album: "Kind of Blue",
            album_key: "kind of blue",
            cover_art_id: None,
            duration_s: Some(337),
            year: 1959,
            rating: 5,
            starred: true,
            play_count: 10,
            play_date: None,
            created_at: None,
            id3_bpm: Some(72.0),
            id3_camelot: None,
            genres: &genres,
            raw_genres: &raw_genres,
            moods: &empty,
            groupings: &empty,
        }];
        let filter = VibeFilter {
            styles: vec!["".into(), "   ".into(), "  Cool Jazz  ".into()],
            ..Default::default()
        };
        let matches =
            evaluate_vibe_candidates(&tracks, &filter, AudioAnalysisTier::LibraryOnly, now, |_| {
                None
            });
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].matched_style.as_deref(), Some("Cool Jazz"));
    }

    #[test]
    fn bpm_filter_and_sound_profile_agree_on_rounding_and_octave_reconciliation() {
        let now = Utc::now();
        let empty: Vec<String> = Vec::new();
        let make_track = |id: &'static str, id3_bpm: Option<f32>| VibeTrackInput {
            song_id: id,
            title: id,
            artist: "Artist",
            artist_key: "artist",
            album: "Album",
            album_key: "album",
            cover_art_id: None,
            duration_s: Some(210),
            year: 2020,
            rating: 0,
            starred: false,
            play_count: 1,
            play_date: None,
            created_at: None,
            id3_bpm,
            id3_camelot: None,
            genres: &empty,
            raw_genres: &empty,
            moods: &empty,
            groupings: &empty,
        };

        let tracks = vec![
            // Displays as 105 BPM -> must pass bpm_max = 105.
            make_track("t-105-4", None),
            // Displays as 106 BPM -> must be rejected by bpm_max = 105.
            make_track("t-105-5", None),
            // Sonic doubled 146 vs ID3 73 -> reconciles to 73 BPM -> must pass bpm_max = 105.
            make_track("t-octave", Some(73.0)),
            // Corrupt out-of-range BPM -> sanitized to None -> excluded by pure BPM filter.
            make_track("t-corrupt", Some(12_000.0)),
        ];

        let meta_105_4 = SonicTrackMeta {
            bpm: Some(105.4),
            camelot_key: None,
            energy: Some(0.4),
            semantic: None,
        };
        let meta_105_5 = SonicTrackMeta {
            bpm: Some(105.5),
            camelot_key: None,
            energy: Some(0.4),
            semantic: None,
        };
        let meta_octave = SonicTrackMeta {
            bpm: Some(146.0),
            camelot_key: None,
            energy: Some(0.4),
            semantic: None,
        };

        let lookup = |id: &str| -> Option<&SonicTrackMeta> {
            match id {
                "t-105-4" => Some(&meta_105_4),
                "t-105-5" => Some(&meta_105_5),
                "t-octave" => Some(&meta_octave),
                _ => None,
            }
        };

        let filter = VibeFilter {
            bpm_max: Some(105),
            ..Default::default()
        };
        let matches =
            evaluate_vibe_candidates(&tracks, &filter, AudioAnalysisTier::BasicAudio, now, lookup);
        let matched_ids: Vec<&str> = matches.iter().map(|m| tracks[m.index].song_id).collect();
        assert_eq!(matched_ids, vec!["t-105-4", "t-octave"]);

        // Profile display values match filter decisions 1:1.
        let p_105_4 = translate_track_sound_profile(
            &tracks[0],
            lookup("t-105-4"),
            AudioAnalysisTier::BasicAudio,
            Vec::new(),
        );
        let p_105_5 = translate_track_sound_profile(
            &tracks[1],
            lookup("t-105-5"),
            AudioAnalysisTier::BasicAudio,
            Vec::new(),
        );
        let p_octave = translate_track_sound_profile(
            &tracks[2],
            lookup("t-octave"),
            AudioAnalysisTier::BasicAudio,
            Vec::new(),
        );
        let p_corrupt = translate_track_sound_profile(
            &tracks[3],
            lookup("t-corrupt"),
            AudioAnalysisTier::BasicAudio,
            Vec::new(),
        );
        assert_eq!(p_105_4.pace_bpm, Some(105));
        assert_eq!(p_105_5.pace_bpm, Some(106));
        assert_eq!(p_octave.pace_bpm, Some(73));
        assert_eq!(p_octave.pace_label.as_deref(), Some("Slow"));
        assert_eq!(p_corrupt.pace_bpm, None);
    }
}
