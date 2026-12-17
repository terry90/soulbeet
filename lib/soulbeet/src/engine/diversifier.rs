use std::collections::HashMap;

use rand::seq::SliceRandom;
use tracing::info;

use shared::recommendation::{
    canonical_album_name, discovery_name, Candidate, CandidateSet, CandidateSnapshot,
    DiversifierSummary, ProfileConfig, UserMusicProfile,
};

/// Select a diverse final track list from the scored candidate pool.
///
/// Steps:
/// 1. Sort by score descending.
/// 2. Greedy selection with artist cap and soft genre quotas.
/// 3. Backfill exploration candidates if underrepresented.
/// 4. Tier shuffle (groups of 10, shuffled within each tier).
pub fn diversify(
    candidates: CandidateSet,
    profile: &UserMusicProfile,
    config: &ProfileConfig,
    target_count: usize,
) -> (Vec<Candidate>, DiversifierSummary) {
    if candidates.is_empty() {
        return (vec![], DiversifierSummary::default());
    }

    let mut pool: Vec<Candidate> = candidates.into_vec();

    // Step 1: sort by score descending
    pool.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let obscurity = if profile.obscurity_score.is_finite() {
        profile.obscurity_score.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let penalty_strength = if config.popularity_penalty_strength.is_finite() {
        config.popularity_penalty_strength
    } else {
        0.0
    };
    let obscurity_scale = (0.5 + obscurity).clamp(0.5, 1.5);
    let effective_penalty = (penalty_strength * obscurity_scale).clamp(0.0, 1.0);
    let popularity_penalized = penalise_popular(&mut pool, effective_penalty);

    // Re-sort after popularity penalty
    pool.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    // Modulate exploration budget by repeat ratio.
    // High uniqueness (close to 1.0) = user likes variety = boost exploration by up to 10%
    // Low uniqueness (close to 0) = user likes familiar = reduce by up to 10%
    let uniqueness_nudge = (profile.repeat_ratio - 0.5) * 0.2;
    let effective_exploration_budget =
        (config.exploration_budget + uniqueness_nudge).clamp(0.05, 0.50);

    // Compute genre target weights, adjusted by exploration budget
    let genre_targets = build_genre_targets(profile, config, effective_exploration_budget);

    // Step 2: greedy selection
    let mut selected: Vec<Candidate> = Vec::with_capacity(target_count);
    let artists = ArtistKeys::from_pool(&pool);
    let mut artist_counts: HashMap<String, u32> = HashMap::new();
    let mut album_counts: HashMap<String, u32> = HashMap::new();
    let mut genre_counts: HashMap<String, u32> = HashMap::new();

    // Pre-compute the top 10% score threshold for genre quota override
    let top_10_pct_idx = pool.len() / 10;
    let top_10_pct_score = if top_10_pct_idx < pool.len() {
        pool[top_10_pct_idx].score
    } else {
        0.0
    };

    // Split pool into exploration and non-exploration for backfill tracking
    let mut exploration_pool: Vec<Candidate> = Vec::new();
    let mut regular_pool: Vec<Candidate> = Vec::new();

    for c in pool {
        let is_exploration = c
            .signals
            .iter()
            .any(|s| s.contains("tag_explore") || s.contains("hop2") || s.contains("momentum"));
        if is_exploration {
            exploration_pool.push(c);
        } else {
            regular_pool.push(c);
        }
    }

    // Interleave: try regular first, then exploration
    let mut all_sorted: Vec<(Candidate, bool)> = Vec::new();
    for c in regular_pool {
        all_sorted.push((c, false));
    }
    for c in exploration_pool.iter().cloned() {
        all_sorted.push((c, true));
    }
    all_sorted.sort_by(|a, b| {
        b.0.score
            .partial_cmp(&a.0.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let target_exploration = (target_count as f64 * effective_exploration_budget).ceil() as usize;
    let reserved_exploration = target_exploration.min(exploration_pool.len());
    let max_regular = target_count.saturating_sub(reserved_exploration);

    let mut regular_count = 0usize;
    let mut exploration_count = 0usize;
    let mut artist_cap_skipped = 0usize;
    let mut album_cap_skipped = 0usize;
    let mut genre_quota_skipped = 0usize;
    let mut held_back_regular: Vec<Candidate> = Vec::new();

    for (candidate, is_exploration) in &all_sorted {
        if selected.len() >= target_count {
            break;
        }

        // Reserve slots for exploration candidates so regular candidates with
        // higher scores cannot crowd out the effective exploration budget.
        if !*is_exploration && regular_count >= max_regular {
            held_back_regular.push(candidate.clone());
            continue;
        }

        let act = artists.key(candidate);

        // Artist cap
        let count = artist_counts.get(&act).copied().unwrap_or(0);
        if count >= config.max_per_artist {
            artist_cap_skipped += 1;
            continue;
        }

        // Per-album cap (only when meaningful album metadata is present)
        let alb = album_key(candidate, &act);
        if config.max_per_album > 0 {
            if let Some(ref alb_key) = alb {
                let alb_count = album_counts.get(alb_key).copied().unwrap_or(0);
                if alb_count >= config.max_per_album {
                    album_cap_skipped += 1;
                    continue;
                }
            }
        }

        // Soft genre quota: check if any of the candidate's genres exceed target by 1.5x
        if candidate.score < top_10_pct_score
            && exceeds_genre_quota(
                &genre_targets,
                &genre_counts,
                candidate,
                selected.len(),
                target_count,
            )
        {
            genre_quota_skipped += 1;
            continue;
        }

        // Accept
        *artist_counts.entry(act).or_default() += 1;
        if let Some(alb_key) = alb {
            *album_counts.entry(alb_key).or_default() += 1;
        }
        update_genre_counts(&mut genre_counts, candidate, profile);
        if *is_exploration {
            exploration_count += 1;
        } else {
            regular_count += 1;
        }
        selected.push(candidate.clone());
    }

    // Step 3: Exploration backfill
    let mut backfill_count = 0usize;
    if exploration_count < target_exploration && selected.len() < target_count {
        let deficit = target_exploration.saturating_sub(exploration_count);
        for c in &exploration_pool {
            if backfill_count >= deficit || selected.len() >= target_count {
                break;
            }
            let key = CandidateSet::key(&c.artist, &c.track);
            if selected
                .iter()
                .any(|s| CandidateSet::key(&s.artist, &s.track) == key)
            {
                continue;
            }
            let act = artists.key(c);
            let count = artist_counts.get(&act).copied().unwrap_or(0);
            if count >= config.max_per_artist {
                continue;
            }
            let alb = album_key(c, &act);
            if config.max_per_album > 0 {
                if let Some(ref alb_key) = alb {
                    let alb_count = album_counts.get(alb_key).copied().unwrap_or(0);
                    if alb_count >= config.max_per_album {
                        continue;
                    }
                }
            }
            *artist_counts.entry(act).or_default() += 1;
            if let Some(alb_key) = alb {
                *album_counts.entry(alb_key).or_default() += 1;
            }
            update_genre_counts(&mut genre_counts, c, profile);
            selected.push(c.clone());
            backfill_count += 1;
        }
        if backfill_count > 0 {
            info!("Backfilled {} exploration candidates", backfill_count);
        }
    }

    // If exploration candidates could not fill all reserved slots (e.g. artist/album caps),
    // top up remaining slots from held-back regular candidates.
    if selected.len() < target_count && !held_back_regular.is_empty() {
        for candidate in &held_back_regular {
            if selected.len() >= target_count {
                break;
            }
            let act = artists.key(candidate);
            let count = artist_counts.get(&act).copied().unwrap_or(0);
            if count >= config.max_per_artist {
                artist_cap_skipped += 1;
                continue;
            }
            let alb = album_key(candidate, &act);
            if config.max_per_album > 0 {
                if let Some(ref alb_key) = alb {
                    let alb_count = album_counts.get(alb_key).copied().unwrap_or(0);
                    if alb_count >= config.max_per_album {
                        album_cap_skipped += 1;
                        continue;
                    }
                }
            }
            if candidate.score < top_10_pct_score
                && exceeds_genre_quota(
                    &genre_targets,
                    &genre_counts,
                    candidate,
                    selected.len(),
                    target_count,
                )
            {
                genre_quota_skipped += 1;
                continue;
            }
            *artist_counts.entry(act).or_default() += 1;
            if let Some(alb_key) = alb {
                *album_counts.entry(alb_key).or_default() += 1;
            }
            update_genre_counts(&mut genre_counts, candidate, profile);
            selected.push(candidate.clone());
        }
    }

    // Step 4: Tier shuffle -- group into tiers of 10, shuffle within each
    let mut rng = rand::rng();
    for chunk in selected.chunks_mut(10) {
        chunk.shuffle(&mut rng);
    }

    info!(
        "Diversified to {} tracks ({} exploration, {} artists)",
        selected.len(),
        exploration_count + backfill_count,
        artist_counts.len(),
    );

    let unique_genres = genre_counts.len();
    let unique_artists = artist_counts.len();

    let mut top_by_score = selected.clone();
    top_by_score.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let top_selected = top_by_score
        .iter()
        .take(5)
        .map(CandidateSnapshot::from_candidate)
        .collect();

    let summary = DiversifierSummary {
        popularity_penalized,
        artist_cap_skipped,
        album_cap_skipped,
        selected_without_album: selected
            .iter()
            .filter(|c| c.album.as_deref().and_then(canonical_album_name).is_none())
            .count(),
        genre_quota_skipped,
        exploration_backfilled: backfill_count,
        effective_exploration_budget,
        unique_artists,
        unique_genres,
        top_selected,
    };

    (selected, summary)
}

/// A name-only source may share an artist with a source that supplies MBIDs.
/// Use the same key for both caps when that name has a single ID in the pool.
/// A conflicting ID makes the name ambiguous, regardless of iteration order.
struct ArtistKeys {
    by_name: HashMap<String, Option<String>>,
}

impl ArtistKeys {
    fn from_pool(pool: &[Candidate]) -> Self {
        let mut by_name = HashMap::new();
        for c in pool {
            let Some(id) = Self::mbid(c) else { continue };
            let name = discovery_name(&c.artist);
            if name.is_empty() {
                continue;
            }
            let known = by_name
                .entry(name)
                .or_insert_with(|| Some(id.to_ascii_lowercase()));
            if known
                .as_deref()
                .is_some_and(|other| !other.eq_ignore_ascii_case(id))
            {
                *known = None;
            }
        }
        Self { by_name }
    }

    fn mbid(c: &Candidate) -> Option<&str> {
        c.artist_mbid
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
    }

    fn key(&self, c: &Candidate) -> String {
        if let Some(id) = Self::mbid(c) {
            return format!("mbid:{}", id.to_ascii_lowercase());
        }
        let name = discovery_name(&c.artist);
        match self.by_name.get(&name) {
            Some(Some(id)) => format!("mbid:{id}"),
            _ => format!("name:{name}"),
        }
    }
}

/// Canonical album key scoped to the candidate's artist, returning `None` when album
/// metadata is missing, blank, or a generic unknown placeholder so untagged tracks
/// are never falsely grouped together.
fn album_key(c: &Candidate, artist: &str) -> Option<String> {
    let album = canonical_album_name(c.album.as_deref()?)?;
    Some(format!("{artist}:{album}"))
}

/// Penalises the most listened tenth of the candidates with a listener count,
/// the most listened the most: rank r of the top n keeps
/// `1 - strength * (1 - r / n)` of its score, never less than a tenth. Ranking
/// instead of a fixed listener count works whatever scale the counts come in.
/// Returns how many were penalised.
fn penalise_popular(pool: &mut [Candidate], strength: f64) -> usize {
    let mut counted: Vec<usize> = (0..pool.len())
        .filter(|&i| pool[i].artist_listener_count.is_some())
        .collect();
    counted.sort_by_key(|&i| std::cmp::Reverse(pool[i].artist_listener_count));
    let top_n = counted.len() / 10;
    for (rank, &i) in counted.iter().take(top_n).enumerate() {
        let kept = 1.0 - strength * (1.0 - rank as f64 / top_n as f64);
        pool[i].score *= kept.max(0.1);
    }
    top_n
}

/// Build target genre proportions from the profile, adjusted by exploration budget.
fn build_genre_targets(
    profile: &UserMusicProfile,
    _config: &ProfileConfig,
    effective_exploration_budget: f64,
) -> HashMap<String, f64> {
    let mut targets = HashMap::new();
    if profile.genre_distribution.is_empty() {
        return targets;
    }

    // Comfort genres get (1 - exploration_budget) of the space,
    // proportional to their profile weight.
    let comfort_budget = 1.0 - effective_exploration_budget;

    for tag in &profile.genre_distribution {
        let key = tag.name.to_lowercase();
        let is_comfort = profile.tag_comfort_zone.contains(&key);
        let target = if is_comfort {
            tag.weight * comfort_budget
        } else {
            // Exploration tags share the exploration budget evenly
            effective_exploration_budget / profile.tag_exploration_zone.len().max(1) as f64
        };
        targets.insert(key, target);
    }

    targets
}

/// Check if accepting this candidate would push any of its genres past 1.5x the target.
fn exceeds_genre_quota(
    targets: &HashMap<String, f64>,
    counts: &HashMap<String, u32>,
    candidate: &Candidate,
    selected_so_far: usize,
    _target_count: usize,
) -> bool {
    if targets.is_empty() || selected_so_far == 0 {
        return false;
    }
    if let Some(ref genre) = candidate.primary_genre {
        let genre_key = genre.to_lowercase();
        let target_pct = targets.get(&genre_key).copied().unwrap_or(0.05);
        let current_count = counts.get(&genre_key).copied().unwrap_or(0);
        let current_pct = current_count as f64 / selected_so_far as f64;
        // Exceeds if current representation is 1.5x the target
        if current_pct > target_pct * 1.5 {
            return true;
        }
    }
    false
}

/// Update genre counts after accepting a candidate.
fn update_genre_counts(
    counts: &mut HashMap<String, u32>,
    candidate: &Candidate,
    _profile: &UserMusicProfile,
) {
    if let Some(ref genre) = candidate.primary_genre {
        *counts.entry(genre.to_lowercase()).or_default() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_support::candidate;
    use shared::recommendation::DiscoveryProfile;

    fn counted(n: u64) -> Vec<Candidate> {
        (1..=n)
            .rev()
            .map(|count| {
                let mut c = candidate("catalog", &format!("artist {count}"), "t", 1.0);
                c.artist_listener_count = Some(count);
                c
            })
            .collect()
    }

    fn score_of(pool: &[Candidate], count: u64) -> f64 {
        pool.iter()
            .find(|c| c.artist_listener_count == Some(count))
            .unwrap()
            .score
    }

    #[test]
    fn the_most_listened_tenth_is_penalised_by_rank() {
        let mut pool = counted(20);
        assert_eq!(penalise_popular(&mut pool, 0.6), 2);
        assert!((score_of(&pool, 20) - 0.4).abs() < 1e-9);
        assert!((score_of(&pool, 19) - 0.7).abs() < 1e-9);
        assert!((1..=18).all(|n| score_of(&pool, n) == 1.0));

        let mut few = counted(9);
        assert_eq!(penalise_popular(&mut few, 0.6), 0);
        assert!(few.iter().all(|c| c.score == 1.0));
    }

    #[test]
    fn the_artist_cap_counts_one_act_under_its_credits_as_one_artist() {
        let config = ProfileConfig::from_profile(DiscoveryProfile::Adventurous);
        assert_eq!(config.max_per_artist, 1);
        let mut solo = candidate("catalog", "Daft Punk", "One More Time", 1.0);
        solo.artist_mbid = Some("056E4F3E-D505-4DAD-8EC1-D04F521CBB56".into());
        let mut credited = candidate(
            "catalog",
            "Daft Punk feat. Pharrell Williams",
            "Get Lucky",
            0.9,
        );
        credited.artist_mbid = Some("056e4f3e-d505-4dad-8ec1-d04f521cbb56".into());
        let named = candidate("deezer_radio", "AC/DC", "Thunderstruck", 0.8);
        let respelled = candidate("deezer_radio", "ACDC", "Back in Black", 0.7);
        let mut set = CandidateSet::new();
        for c in [solo, credited, named, respelled] {
            set.insert(c);
        }
        let (got, summary) = diversify(set, &UserMusicProfile::default(), &config, 10);
        let mut tracks: Vec<_> = got.iter().map(|c| c.track.as_str()).collect();
        tracks.sort();
        assert_eq!(tracks, ["One More Time", "Thunderstruck"]);
        assert_eq!((summary.artist_cap_skipped, summary.unique_artists), (2, 2));
    }

    #[test]
    fn ambiguous_artist_names_never_merge_distinct_ids_for_the_caps() {
        let config = ProfileConfig::from_profile(DiscoveryProfile::Adventurous);
        let mut set = CandidateSet::new();
        for (title, id) in [
            ("First", Some("first-act")),
            ("Second", Some("second-act")),
            ("Third", None),
        ] {
            let mut c = candidate("catalog", "Atlas", title, 1.0);
            c.artist_mbid = id.map(str::to_owned);
            c.album = Some("Debut".into());
            set.insert(c);
        }
        let (got, summary) = diversify(set, &UserMusicProfile::default(), &config, 10);
        assert_eq!(got.len(), 3);
        assert_eq!(summary.unique_artists, 3);
    }

    #[test]
    fn a_penalty_never_takes_a_score_below_a_tenth() {
        let mut pool = counted(10);
        penalise_popular(&mut pool, 1.0);
        assert!((score_of(&pool, 10) - 0.1).abs() < 1e-9);
    }

    #[test]
    fn the_album_cap_limits_to_one_track_per_album_while_allowing_other_albums_and_untagged_tracks()
    {
        // Conservative allows up to 3 tracks per artist, but defaults to 1 per album.
        let config = ProfileConfig::from_profile(DiscoveryProfile::Conservative);
        assert_eq!((config.max_per_artist, config.max_per_album), (3, 1));

        let mut a1 = candidate("catalog", "Daft Punk", "One More Time", 1.0);
        a1.album = Some("Discovery".into());
        let mut a2 = candidate("catalog", "Daft Punk", "Aerodynamic", 0.95);
        a2.album = Some("Discovery (Deluxe Edition)".into());
        let mut a3 = candidate("catalog", "Daft Punk", "Around the World", 0.9);
        a3.album = Some("Homework".into());
        let mut a4 = candidate("catalog", "Daft Punk", "Giorgio by Moroder", 0.85);
        a4.album = Some("Random Access Memories".into());

        // Untagged / empty / unknown album tracks by another artist must NOT collide.
        let mut u1 = candidate("catalog", "Burial", "Untrue", 0.8);
        u1.album = None;
        let mut u2 = candidate("catalog", "Burial", "Archangel", 0.75);
        u2.album = Some("   ".into());
        let mut u3 = candidate("catalog", "Burial", "Ghost Hardware", 0.7);
        u3.album = Some("Unknown Album".into());

        // Different artist sharing the exact same album title must NOT collide.
        let mut other_artist_same_album = candidate("catalog", "Mike Oldfield", "To France", 0.65);
        other_artist_same_album.album = Some("Discovery".into());

        let mut set = CandidateSet::new();
        for c in [a1, a2, a3, a4, u1, u2, u3, other_artist_same_album] {
            set.insert(c);
        }

        let (got, summary) = diversify(set, &UserMusicProfile::default(), &config, 10);
        let mut tracks: Vec<_> = got.iter().map(|c| c.track.as_str()).collect();
        tracks.sort();
        assert_eq!(
            tracks,
            [
                "Archangel",
                "Around the World",
                "Ghost Hardware",
                "Giorgio by Moroder",
                "One More Time",
                "To France",
                "Untrue",
            ]
        );
        assert_eq!(summary.album_cap_skipped, 1);
    }

    #[test]
    fn configurable_album_cap_and_exploration_backfill_respect_max_per_album() {
        let mut config = ProfileConfig::from_profile(DiscoveryProfile::Conservative);
        config.max_per_album = 2;

        let mut set = CandidateSet::new();
        for (i, title) in ["Track 1", "Track 2", "Track 3"].iter().enumerate() {
            let mut c = candidate("catalog", "Massive Attack", title, 1.0 - i as f64 * 0.1);
            c.album = Some("Mezzanine".into());
            set.insert(c);
        }
        let (got, summary) = diversify(set, &UserMusicProfile::default(), &config, 10);
        let mut tracks: Vec<_> = got.iter().map(|c| c.track.as_str()).collect();
        tracks.sort();
        assert_eq!(tracks, ["Track 1", "Track 2"]);
        assert_eq!(summary.album_cap_skipped, 1);

        // Exploration backfill must also respect max_per_album = 1.
        let strict = ProfileConfig::from_profile(DiscoveryProfile::Conservative);
        let mut set2 = CandidateSet::new();
        let mut regular = candidate("catalog", "Portishead", "Mysterons", 1.0);
        regular.album = Some("Dummy".into());
        let mut explore_same_album = candidate("catalog", "Portishead", "Sour Times", 0.5);
        explore_same_album.album = Some("Dummy".into());
        explore_same_album.signals = vec!["tag_explore".into()];
        let mut explore_other_album = candidate("catalog", "Portishead", "All Mine", 0.4);
        explore_other_album.album = Some("Portishead".into());
        explore_other_album.signals = vec!["tag_explore".into()];
        for c in [regular, explore_same_album, explore_other_album] {
            set2.insert(c);
        }
        let (got2, _) = diversify(set2, &UserMusicProfile::default(), &strict, 10);
        let mut tracks2: Vec<_> = got2.iter().map(|c| c.track.as_str()).collect();
        tracks2.sort();
        assert_eq!(tracks2, ["All Mine", "Mysterons"]);
    }

    #[test]
    fn exploration_budget_is_enforced_even_when_regular_candidates_outscore_exploration() {
        let mut config = ProfileConfig::from_profile(DiscoveryProfile::Balanced);
        config.exploration_budget = 0.30;
        let profile = UserMusicProfile {
            repeat_ratio: 0.5, // uniqueness_nudge = 0.0 -> effective_exploration_budget = 0.30
            ..Default::default()
        };

        let mut set = CandidateSet::new();
        for i in 0..12 {
            let c = candidate(
                "catalog",
                &format!("Regular Artist {i}"),
                &format!("Regular Track {i}"),
                0.95 - i as f64 * 0.01,
            );
            set.insert(c);
        }
        for i in 0..5 {
            let mut c = candidate(
                "catalog",
                &format!("Explore Artist {i}"),
                &format!("Explore Track {i}"),
                0.40 - i as f64 * 0.01,
            );
            c.signals = vec!["tag_explore".into()];
            set.insert(c);
        }

        let target_count = 10;
        let (got, summary) = diversify(set, &profile, &config, target_count);
        assert_eq!(got.len(), target_count);
        let exploration_selected = got
            .iter()
            .filter(|c| c.signals.iter().any(|s| s.contains("tag_explore")))
            .count();
        let expected_target =
            (target_count as f64 * summary.effective_exploration_budget).ceil() as usize;
        assert_eq!(expected_target, 3);
        assert_eq!(exploration_selected, expected_target);

        // When exploration candidates collapse under max_per_artist, held-back regular
        // candidates still fill the remaining slots up to target_count.
        let mut set_capped = CandidateSet::new();
        for i in 0..12 {
            set_capped.insert(candidate(
                "catalog",
                &format!("Regular Artist {i}"),
                &format!("Regular Track {i}"),
                0.95 - i as f64 * 0.01,
            ));
        }
        for i in 0..5 {
            let mut c = candidate(
                "catalog",
                "Single Explore Artist",
                &format!("Explore Track {i}"),
                0.40 - i as f64 * 0.01,
            );
            c.signals = vec!["tag_explore".into()];
            set_capped.insert(c);
        }
        let mut strict = config.clone();
        strict.max_per_artist = 1;
        let (got_capped, _) = diversify(set_capped, &profile, &strict, target_count);
        assert_eq!(got_capped.len(), target_count);
        let explore_capped = got_capped
            .iter()
            .filter(|c| c.signals.iter().any(|s| s.contains("tag_explore")))
            .count();
        assert_eq!(explore_capped, 1);
    }

    #[test]
    fn obscurity_score_scales_popularity_penalty_monotonically() {
        let config = ProfileConfig::from_profile(DiscoveryProfile::Balanced);
        // Balanced popularity_penalty_strength = 0.6:
        // obscurity = 0.0 -> scale 0.5 -> effective 0.30 -> top track keeps 0.70
        // obscurity = 0.5 -> scale 1.0 -> effective 0.60 -> top track keeps 0.40
        // obscurity = 1.0 -> scale 1.5 -> effective 0.90 -> top track keeps 0.10
        let run_for_obscurity = |obscurity_score: f64| -> f64 {
            let mut set = CandidateSet::new();
            for c in counted(10) {
                set.insert(c);
            }
            let profile = UserMusicProfile {
                obscurity_score,
                ..Default::default()
            };
            let (got, summary) = diversify(set, &profile, &config, 10);
            assert_eq!(summary.popularity_penalized, 1);
            score_of(&got, 10)
        };

        let s_default = run_for_obscurity(UserMusicProfile::default().obscurity_score);
        let s_mid = run_for_obscurity(0.5);
        let s_deep = run_for_obscurity(1.0);

        assert!((s_default - 0.70).abs() < 1e-9, "got {s_default}");
        assert!((s_mid - 0.40).abs() < 1e-9, "got {s_mid}");
        assert!((s_deep - 0.10).abs() < 1e-9, "got {s_deep}");
        assert!(s_default > s_mid && s_mid > s_deep);
    }

    #[test]
    fn non_finite_obscurity_or_penalty_strength_never_slashes_scores() {
        let config = ProfileConfig::from_profile(DiscoveryProfile::Balanced);
        let run = |obscurity_score: f64, penalty_strength: f64| -> f64 {
            let mut set = CandidateSet::new();
            for c in counted(10) {
                set.insert(c);
            }
            let profile = UserMusicProfile {
                obscurity_score,
                ..Default::default()
            };
            let mut cfg = config.clone();
            cfg.popularity_penalty_strength = penalty_strength;
            let (got, _) = diversify(set, &profile, &cfg, 10);
            score_of(&got, 10)
        };

        let s_neutral = run(0.5, config.popularity_penalty_strength);
        let s_nan_obscurity = run(f64::NAN, config.popularity_penalty_strength);
        assert!(
            (s_nan_obscurity - s_neutral).abs() < 1e-9,
            "NaN obscurity_score must match neutral 0.5 ({s_neutral}), got {s_nan_obscurity}"
        );

        let s_nan_strength = run(0.5, f64::NAN);
        assert!(
            (s_nan_strength - 1.0).abs() < 1e-9,
            "NaN popularity_penalty_strength must fall back to 0.0 (score 1.0), got {s_nan_strength}"
        );
    }
}
