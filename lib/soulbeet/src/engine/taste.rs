//! The listening profile: what the user plays and stars, read from every
//! listening history and described with the music knowledge.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use tracing::info;

use super::moment_mix::{fnv_mix, splitmix64, FNV_OFFSET_BASIS};
use super::Resolver;
use crate::history::HistoryError;
use crate::{ListeningHistory, MusicKnowledge};
use shared::recommendation::{
    fold_name, ArtistRef, KnownMusic, Listen, MomentumArtist, PlayedArtist, PlayedTrack,
    SourceErrors, TimePeriod, UserMusicProfile, WeightedTag,
};

const TOP_ARTISTS: usize = 200;
const TOP_TRACKS: usize = 200;
const MONTH_ARTISTS: usize = 50;
const RECENT_LISTENS: usize = 200;
const RECENT_DAYS: i64 = 30;
const RESOLVED_TOP_ARTISTS: usize = 50;
const POPULARITY_ARTISTS: usize = 30;
const SEED_ARTISTS: usize = 10;
const FAVOURITE_ARTISTS: usize = 20;
const MOMENTUM_ARTISTS: usize = 10;
const MERGED_MOMENTUM_ARTISTS: usize = 15;
/// Played artists below the seeds kept for rotation (the resolved top ones only).
const ROTATION_ARTISTS: usize = RESOLVED_TOP_ARTISTS - SEED_ARTISTS;
const RELATED_TAG_SEEDS: usize = 5;
const COMFORT_TAGS: usize = 15;
const EXPLORATION_TAGS: usize = 10;
const COMFORT_SHARE: f64 = 0.60;
const MIN_EXPLORATION_WEIGHT: f64 = 0.001;
/// Obscurity and repeat ratio when there is nothing to measure them with.
const NEUTRAL: f64 = 0.5;
/// A later history's genres count half, so the base source keeps its shape.
const MERGED_GENRE_WEIGHT: f64 = 0.5;

#[derive(Debug, Clone, Default)]
pub struct ProfileBuild {
    pub profile: UserMusicProfile,
    /// The histories whose plays or stars made it into the profile.
    pub sources: Vec<String>,
    pub errors: SourceErrors,
}

/// Builds one profile per history, in the order given, and merges those with
/// seeds into the first. Every library counts as known, seeds or not, so no
/// generator recommends what the user already has.
pub async fn build_profile(
    histories: &[Arc<dyn ListeningHistory>],
    knowledge: &dyn MusicKnowledge,
) -> ProfileBuild {
    let mut build = ProfileBuild::default();
    let mut resolver = Resolver::new(knowledge);
    let mut known = KnownMusic::default();
    for history in histories {
        let Some(profile) = profile_of(
            history.as_ref(),
            knowledge,
            &mut resolver,
            &mut build.errors,
        )
        .await
        else {
            continue;
        };
        known.extend(&profile.known);
        info!(
            "{} profile: {} seeds, {} favourite artists, {} genres, {} momentum artists",
            history.name(),
            profile.seed_artists.len(),
            profile.favourite_artists.len(),
            profile.genre_distribution.len(),
            profile.momentum_artists.len()
        );
        if !profile.has_seeds() {
            continue;
        }
        if build.sources.is_empty() {
            build.profile = profile;
        } else {
            merge(&mut build.profile, profile);
        }
        build.sources.push(history.name().to_string());
    }
    build.profile.known = known;
    build
}

/// The rotation seed of `user_id` for the ISO week holding `day`: the rotation artists a
/// run follows change weekly, and the runs of one week reuse them and their cached lookups.
pub fn weekly_rotation_seed(user_id: &str, day: NaiveDate) -> u64 {
    let week = day.iso_week();
    let mut hash = FNV_OFFSET_BASIS;
    fnv_mix(&mut hash, user_id.as_bytes());
    fnv_mix(
        &mut hash,
        format!("{}-W{:02}", week.year(), week.week()).as_bytes(),
    );
    splitmix64(hash)
}

/// None when the history cannot give its top artists or its library.
async fn profile_of(
    history: &dyn ListeningHistory,
    knowledge: &dyn MusicKnowledge,
    resolver: &mut Resolver<'_>,
    errors: &mut SourceErrors,
) -> Option<UserMusicProfile> {
    let mut top = required(
        history.top_artists(TimePeriod::AllTime, TOP_ARTISTS).await,
        errors,
    )?;
    let mut known = required(history.known().await, errors)?;
    let top_tracks = or_empty(
        history.top_tracks(TimePeriod::AllTime, TOP_TRACKS).await,
        errors,
    );
    let month = or_empty(
        history.top_artists(TimePeriod::Month, MONTH_ARTISTS).await,
        errors,
    );
    let favourites = or_empty(history.favourites().await, errors);
    let hated = or_empty(history.hated().await, errors);

    let recent = if month.is_empty() {
        recent_artists(&or_empty(history.listens(RECENT_LISTENS).await, errors))
    } else {
        month
    };
    let mut momentum_artists = momentum_artists(&top, &recent);

    for played in top.iter_mut().take(RESOLVED_TOP_ARTISTS) {
        resolver
            .fill(&mut played.artist.mbid, &played.artist.name, errors)
            .await;
    }
    let mut favourite_artists = Vec::new();
    union(
        &mut favourite_artists,
        favourites.iter().map(|t| t.artist.clone()).collect(),
        FAVOURITE_ARTISTS,
        |a| (&a.name, a.mbid.as_deref()),
    );
    for artist in &mut favourite_artists {
        resolver.fill(&mut artist.mbid, &artist.name, errors).await;
    }
    for momentum in &mut momentum_artists {
        resolver
            .fill(&mut momentum.mbid, &momentum.name, errors)
            .await;
    }

    let genre_distribution =
        genre_distribution(knowledge, &top, &favourite_artists, errors).await;
    let (tag_comfort_zone, tag_exploration_zone) =
        tag_zones(knowledge, &genre_distribution, errors).await;

    for played in &top {
        known.add_artist(&played.artist);
    }
    for played in &top_tracks {
        known.add_track(&played.track);
    }
    for track in &favourites {
        known.add_track(track);
    }
    for track in &hated {
        known.add_excluded_track(track);
    }
    for artist in &favourite_artists {
        known.add_artist(artist);
    }

    let rotation_artists = top
        .iter()
        .skip(SEED_ARTISTS)
        .take(ROTATION_ARTISTS)
        .filter(|p| {
            p.artist
                .mbid
                .as_deref()
                .is_some_and(|m| !m.trim().is_empty())
        })
        .map(|p| p.artist.clone())
        .collect();

    Some(UserMusicProfile {
        obscurity_score: obscurity_score(knowledge, &top, errors).await,
        repeat_ratio: repeat_ratio(&top_tracks),
        genre_distribution,
        tag_comfort_zone,
        tag_exploration_zone,
        momentum_artists,
        seed_artists: top.into_iter().take(SEED_ARTISTS).collect(),
        favourite_artists,
        rotation_artists,
        rotation_seed: 0,
        known,
    })
}

fn required<T>(answer: Result<T, HistoryError>, errors: &mut SourceErrors) -> Option<T> {
    answer.map_err(|e| errors.record(e.service(), &e)).ok()
}

fn or_empty<T: Default>(answer: Result<T, HistoryError>, errors: &mut SourceErrors) -> T {
    required(answer, errors).unwrap_or_default()
}

/// Artists played in the last 30 days, most played first.
fn recent_artists(listens: &[Listen]) -> Vec<PlayedArtist> {
    let since = chrono::Utc::now().timestamp() - RECENT_DAYS * 86_400;
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut artists: Vec<PlayedArtist> = Vec::new();
    for listen in listens.iter().filter(|l| l.timestamp >= since) {
        let i = *at.entry(fold_name(&listen.artist)).or_insert_with(|| {
            artists.push(PlayedArtist {
                artist: ArtistRef {
                    name: listen.artist.clone(),
                    mbid: None,
                },
                plays: 0,
            });
            artists.len() - 1
        });
        artists[i].plays += 1;
    }
    artists.sort_by_key(|a| std::cmp::Reverse(a.plays));
    artists.truncate(MONTH_ARTISTS);
    artists
}

/// Artists climbing from their all-time rank to a higher recent rank; one new
/// to the all-time list scores 1.
pub(crate) fn compute_momentum_artists(
    top: &[PlayedArtist],
    recent: &[PlayedArtist],
) -> Vec<MomentumArtist> {
    momentum_artists(top, recent)
}

/// Distinct top tracks per play: 1 when every play is a different track.
pub(crate) fn compute_repeat_ratio(top_tracks: &[PlayedTrack]) -> f64 {
    repeat_ratio(top_tracks)
}

/// Artists climbing from their all-time rank to a higher recent rank; one new
/// to the all-time list scores 1.
fn momentum_artists(top: &[PlayedArtist], recent: &[PlayedArtist]) -> Vec<MomentumArtist> {
    let all_time_rank: HashMap<String, usize> = top
        .iter()
        .enumerate()
        .map(|(rank, a)| (fold_name(&a.artist.name), rank))
        .rev()
        .collect();
    let mut momentum: Vec<MomentumArtist> = recent
        .iter()
        .enumerate()
        .filter_map(|(recent_rank, a)| {
            let score = match all_time_rank.get(&fold_name(&a.artist.name)) {
                Some(0) => 0.0,
                Some(&rank) => (rank as f64 - recent_rank as f64) / rank as f64,
                None => 1.0,
            };
            (score > 0.0).then(|| MomentumArtist {
                name: a.artist.name.clone(),
                momentum_score: score,
                mbid: a.artist.mbid.clone(),
            })
        })
        .collect();
    momentum.sort_by(|a, b| b.momentum_score.total_cmp(&a.momentum_score));
    momentum.truncate(MOMENTUM_ARTISTS);
    momentum
}

/// Tags of the resolved top artists (or favourite artists when `top` is empty),
/// each weighted by the artist's plays.
async fn genre_distribution(
    knowledge: &dyn MusicKnowledge,
    top: &[PlayedArtist],
    favourites: &[ArtistRef],
    errors: &mut SourceErrors,
) -> Vec<WeightedTag> {
    let resolved: Vec<(&str, u64)> = if !top.is_empty() {
        top.iter()
            .take(RESOLVED_TOP_ARTISTS)
            .filter_map(|a| Some((a.artist.mbid.as_deref()?, a.plays)))
            .collect()
    } else {
        favourites
            .iter()
            .take(RESOLVED_TOP_ARTISTS)
            .filter_map(|a| Some((a.mbid.as_deref()?, 1)))
            .collect()
    };
    if resolved.is_empty() {
        return Vec::new();
    }
    let mbids: Vec<String> = resolved.iter().map(|(m, _)| m.to_string()).collect();
    let tags = match knowledge.artist_tags(&mbids).await {
        Ok(tags) => tags,
        Err(e) => {
            errors.record(e.service(), &e);
            return Vec::new();
        }
    };
    let mut weights: HashMap<String, f64> = HashMap::new();
    for (mbid, plays) in resolved {
        for tag in tags.get(mbid).into_iter().flatten() {
            *weights.entry(tag.name.to_lowercase()).or_default() += tag.weight * plays as f64;
        }
    }
    normalised(weights)
}

/// Weights scaled to sum 1, heaviest first.
fn normalised(weights: HashMap<String, f64>) -> Vec<WeightedTag> {
    let total: f64 = weights.values().sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let mut tags: Vec<WeightedTag> = weights
        .into_iter()
        .map(|(name, weight)| WeightedTag {
            name,
            weight: weight / total,
        })
        .collect();
    tags.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.name.cmp(&b.name))
    });
    tags
}

/// 1 for listeners of little-known artists, 0 for those of the most known:
/// the median user count of the resolved top artists against the reference.
async fn obscurity_score(
    knowledge: &dyn MusicKnowledge,
    top: &[PlayedArtist],
    errors: &mut SourceErrors,
) -> f64 {
    let mbids: Vec<String> = top
        .iter()
        .take(POPULARITY_ARTISTS)
        .filter_map(|a| a.artist.mbid.clone())
        .collect();
    if mbids.is_empty() {
        return NEUTRAL;
    }
    let mut users: Vec<u64> = match knowledge.artist_popularity(&mbids).await {
        Ok(users) => users.into_values().collect(),
        Err(e) => {
            errors.record(e.service(), &e);
            return NEUTRAL;
        }
    };
    if users.is_empty() {
        return NEUTRAL;
    }
    users.sort_unstable();
    let median = users[users.len() / 2];
    match knowledge.popularity_reference().await {
        Ok(0) => NEUTRAL,
        Ok(reference) => 1.0 - (median as f64 / reference as f64).clamp(0.0, 1.0),
        Err(e) => {
            errors.record(e.service(), &e);
            NEUTRAL
        }
    }
}

/// Distinct top tracks per play: 1 when every play is a different track.
fn repeat_ratio(top_tracks: &[PlayedTrack]) -> f64 {
    let plays: u64 = top_tracks.iter().map(|t| t.plays).sum();
    if plays == 0 {
        return NEUTRAL;
    }
    top_tracks.len() as f64 / plays as f64
}

/// Comfort tags cover the first 60% of the genre weight; the rest, with the
/// tags related to the first comfort tags, are there to explore.
async fn tag_zones(
    knowledge: &dyn MusicKnowledge,
    genres: &[WeightedTag],
    errors: &mut SourceErrors,
) -> (Vec<String>, Vec<String>) {
    let mut comfort = Vec::new();
    let mut exploration = Vec::new();
    let mut cumulative = 0.0;
    for tag in genres {
        if cumulative < COMFORT_SHARE {
            comfort.push(tag.name.to_lowercase());
        } else if tag.weight > MIN_EXPLORATION_WEIGHT {
            exploration.push(tag.name.to_lowercase());
        }
        cumulative += tag.weight;
    }
    for seed in comfort.iter().take(RELATED_TAG_SEEDS) {
        match knowledge.related_tags(seed).await {
            Ok(related) => {
                for tag in related {
                    let tag = tag.to_lowercase();
                    if !comfort.contains(&tag) && !exploration.contains(&tag) {
                        exploration.push(tag);
                    }
                }
            }
            Err(e) => errors.record(e.service(), &e),
        }
    }
    comfort.truncate(COMFORT_TAGS);
    exploration.truncate(EXPLORATION_TAGS);
    (comfort, exploration)
}

/// Adds a later history's profile to the base; scalar fields stay the base's.
fn merge(base: &mut UserMusicProfile, other: UserMusicProfile) {
    let mut weights: HashMap<String, f64> = std::mem::take(&mut base.genre_distribution)
        .into_iter()
        .map(|t| (t.name, t.weight))
        .collect();
    for tag in other.genre_distribution {
        *weights.entry(tag.name).or_default() += tag.weight * MERGED_GENRE_WEIGHT;
    }
    base.genre_distribution = normalised(weights);

    // Recompute comfort and exploration zones from the merged genre distribution,
    // then merge in related exploration tags (and fallback comfort tags if genres are empty)
    // from both histories so secondary history tag zones are never dropped.
    let mut comfort = Vec::new();
    let mut exploration = Vec::new();
    let mut cumulative = 0.0;
    for tag in &base.genre_distribution {
        let name = tag.name.to_lowercase();
        if cumulative < COMFORT_SHARE {
            if !comfort.contains(&name) {
                comfort.push(name);
            }
        } else if tag.weight > MIN_EXPLORATION_WEIGHT
            && !comfort.contains(&name)
            && !exploration.contains(&name)
        {
            exploration.push(name);
        }
        cumulative += tag.weight;
    }
    let old_base_comfort = std::mem::take(&mut base.tag_comfort_zone);
    if comfort.is_empty() {
        let mut a_iter = old_base_comfort.into_iter();
        let mut b_iter = other.tag_comfort_zone.into_iter();
        loop {
            let (a, b) = (a_iter.next(), b_iter.next());
            if a.is_none() && b.is_none() {
                break;
            }
            for tag in a.into_iter().chain(b) {
                let tag = tag.to_lowercase();
                if !comfort.contains(&tag) {
                    comfort.push(tag);
                }
            }
        }
    }
    let mut a_exp = std::mem::take(&mut base.tag_exploration_zone).into_iter();
    let mut b_exp = other.tag_exploration_zone.into_iter();
    loop {
        let (a, b) = (a_exp.next(), b_exp.next());
        if a.is_none() && b.is_none() {
            break;
        }
        for tag in a.into_iter().chain(b) {
            let tag = tag.to_lowercase();
            if !comfort.contains(&tag) && !exploration.contains(&tag) {
                exploration.push(tag);
            }
        }
    }
    comfort.truncate(COMFORT_TAGS);
    exploration.truncate(EXPLORATION_TAGS);
    base.tag_comfort_zone = comfort;
    base.tag_exploration_zone = exploration;

    union(
        &mut base.momentum_artists,
        other.momentum_artists,
        MERGED_MOMENTUM_ARTISTS,
        |m| (&m.name, m.mbid.as_deref()),
    );
    // Seeds and favourites take turns, so each history holds about half of the
    // first places the generators read.
    interleave(
        &mut base.seed_artists,
        other.seed_artists,
        SEED_ARTISTS,
        |p| (&p.artist.name, p.artist.mbid.as_deref()),
    );
    interleave(
        &mut base.favourite_artists,
        other.favourite_artists,
        FAVOURITE_ARTISTS,
        |a| (&a.name, a.mbid.as_deref()),
    );
    interleave(
        &mut base.rotation_artists,
        other.rotation_artists,
        ROTATION_ARTISTS,
        |a| (&a.name, a.mbid.as_deref()),
    );
}

/// Appends the artists of `from` that `into` does not name, by folded name or
/// MBID, then keeps the first `cap`.
fn union<T>(
    into: &mut Vec<T>,
    from: Vec<T>,
    cap: usize,
    artist: impl Fn(&T) -> (&str, Option<&str>),
) {
    for item in from {
        if into.len() >= cap {
            break;
        }
        if !names(into, &item, &artist) {
            into.push(item);
        }
    }
    into.truncate(cap);
}

/// Takes from `into` and `from` in turn, skipping artists already taken by
/// folded name or MBID, up to `cap`: a full first list cannot crowd out the
/// second one's first artists.
fn interleave<T>(
    into: &mut Vec<T>,
    from: Vec<T>,
    cap: usize,
    artist: impl Fn(&T) -> (&str, Option<&str>),
) {
    let mut base = std::mem::take(into).into_iter();
    let mut from = from.into_iter();
    while into.len() < cap {
        let (a, b) = (base.next(), from.next());
        if a.is_none() && b.is_none() {
            break;
        }
        for item in a.into_iter().chain(b) {
            if into.len() < cap && !names(into, &item, &artist) {
                into.push(item);
            }
        }
    }
}

/// Whether `list` holds the artist of `item`, by folded name or MBID.
fn names<T>(list: &[T], item: &T, artist: &impl Fn(&T) -> (&str, Option<&str>)) -> bool {
    let (name, mbid) = artist(item);
    let name = fold_name(name);
    list.iter().any(|x| {
        let (n, m) = artist(x);
        fold_name(n) == name || matches!((m, mbid), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::engine::test_support::*;
    use crate::ListeningHistory;
    use shared::recommendation::{Listen, PlayedTrack, TrackRef};

    const SH: &str = "1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f";
    const VN: &str = "2e3f4a5b-6c7d-4e8f-9a0b-1c2d3e4f5a6b";

    fn names(seeds: &[shared::recommendation::PlayedArtist]) -> Vec<&str> {
        seeds.iter().map(|s| s.artist.name.as_str()).collect()
    }

    #[tokio::test]
    async fn a_navidrome_only_profile_has_seeds_genres_and_the_library_as_known() {
        let navidrome = FakeHistory {
            name: "Navidrome",
            top_artists: vec![played("Static Harbor", None, 12)],
            top_tracks: vec![PlayedTrack {
                track: track("Static Harbor", None, "Northern Line", None),
                plays: 12,
            }],
            favourites: vec![track("Vela Norte", None, "Foglight", None)],
            known: known_of(&["Marrow Choir"]),
            ..Default::default()
        };
        let k = FakeKnowledge {
            mbids: [("static harbor", SH), ("vela norte", VN)].into(),
            tags: [(SH, vec![tag("dream pop", 1.0)])].into(),
            users: [(SH, 1200)].into(),
            reference: 2400,
            ..Default::default()
        };
        let b = build_profile(&[Arc::new(navidrome) as Arc<dyn ListeningHistory>], &k).await;
        assert_eq!(b.sources, ["Navidrome"]);
        assert_eq!(
            b.profile.seed_artists[0].artist,
            artist("Static Harbor", Some(SH))
        );
        assert_eq!(
            b.profile.favourite_artists,
            [artist("Vela Norte", Some(VN))]
        );
        assert_eq!(b.profile.genre_distribution[0].name, "dream pop");
        assert!((b.profile.obscurity_score - 0.5).abs() < 1e-9);
        assert!((b.profile.repeat_ratio - 1.0 / 12.0).abs() < 1e-9);
        assert!(b.profile.known.knows_artist(&artist("Marrow Choir", None)));
        assert!(b
            .profile
            .known
            .knows_track(&track("Vela Norte", None, "Foglight", None)));
    }

    #[tokio::test]
    async fn hated_tracks_exclude_recording_without_marking_artist_known() {
        let hated_mbid = "33333333-3333-4333-8333-333333333333";
        let hated_artist_mbid = "44444444-4444-4444-8444-444444444444";
        let history = FakeHistory {
            name: "ListenBrainz",
            top_artists: vec![played("Static Harbor", Some(SH), 12)],
            hated: vec![track(
                "Unknown Artist",
                Some(hated_artist_mbid),
                "Bad Track",
                Some(hated_mbid),
            )],
            ..Default::default()
        };
        let k = FakeKnowledge {
            mbids: [("static harbor", SH)].into(),
            tags: [(SH, vec![tag("dream pop", 1.0)])].into(),
            ..Default::default()
        };
        let b = build_profile(&[Arc::new(history) as Arc<dyn ListeningHistory>], &k).await;
        assert!(b.profile.known.knows_track(&track(
            "Unknown Artist",
            None,
            "Bad Track",
            None
        )));
        assert!(b.profile.known.knows_track(&track(
            "Different Name",
            None,
            "Different Title",
            Some(hated_mbid)
        )));
        assert!(!b
            .profile
            .known
            .knows_artist(&artist("Unknown Artist", Some(hated_artist_mbid))));
    }

    #[tokio::test]
    async fn listenbrainz_is_the_base_and_navidrome_adds_its_seeds_and_library() {
        // More of each than the caps hold, so Navidrome only gets in by taking turns.
        let tops = |prefix: &str| -> Vec<PlayedArtist> {
            (0..SEED_ARTISTS + 2)
                .map(|i| played(&format!("{prefix}{i}"), None, 100 - i as u64))
                .collect()
        };
        let loved = |prefix: &str| -> Vec<TrackRef> {
            (0..FAVOURITE_ARTISTS + 2)
                .map(|i| track(&format!("{prefix}{i}"), None, "t", None))
                .collect()
        };
        let listenbrainz = FakeHistory {
            name: "ListenBrainz",
            top_artists: tops("LB"),
            favourites: loved("LB loved "),
            ..Default::default()
        };
        let navidrome = FakeHistory {
            name: "Navidrome",
            top_artists: tops("ND"),
            favourites: loved("ND starred "),
            known: known_of(&["C"]),
            ..Default::default()
        };
        let histories: [Arc<dyn ListeningHistory>; 2] =
            [Arc::new(listenbrainz), Arc::new(navidrome)];
        let b = build_profile(&histories, &FakeKnowledge::default()).await;
        assert_eq!(b.sources, ["ListenBrainz", "Navidrome"]);
        assert_eq!(
            names(&b.profile.seed_artists),
            ["LB0", "ND0", "LB1", "ND1", "LB2", "ND2", "LB3", "ND3", "LB4", "ND4"]
        );
        let first_favourites: Vec<&str> = b
            .profile
            .favourite_artists
            .iter()
            .take(10)
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(
            first_favourites,
            [
                "LB loved 0",
                "ND starred 0",
                "LB loved 1",
                "ND starred 1",
                "LB loved 2",
                "ND starred 2",
                "LB loved 3",
                "ND starred 3",
                "LB loved 4",
                "ND starred 4"
            ]
        );
        assert_eq!(b.profile.favourite_artists.len(), FAVOURITE_ARTISTS);
        for name in ["LB11", "ND11", "C"] {
            assert!(b.profile.known.knows_artist(&artist(name, None)), "{name}");
        }
    }

    #[test]
    fn interleaving_skips_an_artist_the_other_list_already_holds() {
        let mut base = vec![artist("A", None), artist("B", Some(SH))];
        interleave(
            &mut base,
            vec![
                artist("a", None),
                artist("Other B", Some(SH)),
                artist("C", None),
            ],
            3,
            |a| (&a.name, a.mbid.as_deref()),
        );
        let got: Vec<&str> = base.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(got, ["A", "B", "C"]);
    }

    #[tokio::test]
    async fn a_library_without_plays_still_counts_as_known() {
        let listenbrainz = FakeHistory {
            name: "ListenBrainz",
            top_artists: vec![played("A", None, 5)],
            ..Default::default()
        };
        let navidrome = FakeHistory {
            name: "Navidrome",
            known: known_of(&["C"]),
            ..Default::default()
        };
        let histories: [Arc<dyn ListeningHistory>; 2] =
            [Arc::new(navidrome), Arc::new(listenbrainz)];
        let b = build_profile(&histories, &FakeKnowledge::default()).await;
        assert_eq!(b.sources, ["ListenBrainz"]);
        assert!(b.profile.known.knows_artist(&artist("C", None)));
    }

    #[tokio::test]
    async fn nothing_played_or_starred_has_no_seeds() {
        let navidrome = FakeHistory {
            name: "Navidrome",
            known: known_of(&["Marrow Choir"]),
            ..Default::default()
        };
        let b = build_profile(
            &[Arc::new(navidrome) as Arc<dyn ListeningHistory>],
            &FakeKnowledge::default(),
        )
        .await;
        assert!(!b.profile.has_seeds());
        assert!(b.sources.is_empty());
        assert!(b.errors.is_empty());
    }

    #[tokio::test]
    async fn a_failing_history_is_reported_and_the_others_still_count() {
        let listenbrainz = FakeHistory {
            name: "ListenBrainz",
            fails: true,
            ..Default::default()
        };
        let navidrome = FakeHistory {
            name: "Navidrome",
            top_artists: vec![played("B", None, 3)],
            ..Default::default()
        };
        let histories: [Arc<dyn ListeningHistory>; 2] =
            [Arc::new(listenbrainz), Arc::new(navidrome)];
        let b = build_profile(&histories, &FakeKnowledge::default()).await;
        assert_eq!(b.sources, ["Navidrome"]);
        assert_eq!(b.errors.into_vec()[0].source, "ListenBrainz");
    }

    #[tokio::test]
    async fn an_unresolvable_artist_is_reported_not_fatal() {
        let listenbrainz = FakeHistory {
            name: "ListenBrainz",
            top_artists: vec![played("Static Harbor", None, 4)],
            ..Default::default()
        };
        let k = FakeKnowledge {
            mbids: [("static harbor", SH)].into(),
            failing: ["resolve_artist".to_string()].into(),
            ..Default::default()
        };
        let b = build_profile(&[Arc::new(listenbrainz) as Arc<dyn ListeningHistory>], &k).await;
        assert_eq!(b.sources, ["ListenBrainz"]);
        assert_eq!(
            b.profile.seed_artists[0].artist,
            artist("Static Harbor", None)
        );
        let errors = b.errors.into_vec();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].source, "ListenBrainz Labs");
    }

    #[tokio::test]
    async fn momentum_comes_from_the_last_30_days_of_listens_when_the_month_is_empty() {
        let now = chrono::Utc::now().timestamp();
        let listen = |artist: &str, days_ago: i64| Listen {
            artist: artist.to_string(),
            track: "t".to_string(),
            album: None,
            timestamp: now - days_ago * 86_400,
        };
        let navidrome = FakeHistory {
            name: "Navidrome",
            top_artists: vec![played("Static Harbor", None, 12)],
            listens: vec![listen("Vela Norte", 2), listen("Marrow Choir", 40)],
            ..Default::default()
        };
        let k = FakeKnowledge {
            mbids: [("vela norte", VN)].into(),
            ..Default::default()
        };
        let b = build_profile(&[Arc::new(navidrome) as Arc<dyn ListeningHistory>], &k).await;
        let momentum: Vec<_> = b
            .profile
            .momentum_artists
            .iter()
            .map(|m| (m.name.as_str(), m.momentum_score, m.mbid.as_deref()))
            .collect();
        assert_eq!(momentum, [("Vela Norte", 1.0, Some(VN))]);
    }

    #[test]
    fn merge_recomputes_and_merges_tag_zones_from_both_histories() {
        let mut base = UserMusicProfile {
            genre_distribution: vec![tag("shoegaze", 1.0)],
            tag_comfort_zone: vec!["shoegaze".into()],
            tag_exploration_zone: vec!["dream pop".into()],
            ..Default::default()
        };
        let other = UserMusicProfile {
            genre_distribution: vec![tag("jazz", 0.8), tag("ambient", 0.2)],
            tag_comfort_zone: vec!["jazz".into()],
            tag_exploration_zone: vec!["bebop".into()],
            ..Default::default()
        };

        merge(&mut base, other);

        // Merged weights: shoegaze = 1.0 / 1.5 (0.667), jazz = 0.4 / 1.5 (0.267), ambient = 0.1 / 1.5 (0.067).
        assert_eq!(base.tag_comfort_zone, vec!["shoegaze"]);
        assert!(base.tag_exploration_zone.contains(&"jazz".to_string()));
        assert!(base.tag_exploration_zone.contains(&"ambient".to_string()));
        assert!(base.tag_exploration_zone.contains(&"dream pop".to_string()));
        assert!(base.tag_exploration_zone.contains(&"bebop".to_string()));
        assert!(
            base.tag_exploration_zone
                .iter()
                .all(|t| !base.tag_comfort_zone.contains(t)),
            "comfort tags must not duplicate into exploration zone"
        );

        // When base has no genres, secondary history's comfort and exploration zones are preserved.
        let mut empty_base = UserMusicProfile::default();
        let secondary = UserMusicProfile {
            genre_distribution: vec![tag("ambient", 0.7), tag("drone", 0.3)],
            tag_comfort_zone: vec!["ambient".into()],
            tag_exploration_zone: vec!["drone".into(), "dark ambient".into()],
            ..Default::default()
        };
        merge(&mut empty_base, secondary);
        assert_eq!(empty_base.tag_comfort_zone, vec!["ambient"]);
        assert_eq!(
            empty_base.tag_exploration_zone,
            vec!["drone", "dark ambient"]
        );
    }

    #[tokio::test]
    async fn genre_distribution_falls_back_to_favourite_artists_when_top_is_empty() {
        let history = FakeHistory {
            name: "Navidrome",
            top_artists: vec![],
            favourites: vec![track("Vela Norte", None, "Foglight", None)],
            ..Default::default()
        };
        let k = FakeKnowledge {
            mbids: [("vela norte", VN)].into(),
            tags: [(VN, vec![tag("ambient", 0.8), tag("shoegaze", 0.2)])].into(),
            ..Default::default()
        };
        let b = build_profile(&[Arc::new(history) as Arc<dyn ListeningHistory>], &k).await;
        assert_eq!(b.sources, ["Navidrome"]);
        assert_eq!(b.profile.favourite_artists, [artist("Vela Norte", Some(VN))]);
        assert_eq!(b.profile.genre_distribution.len(), 2);
        assert_eq!(b.profile.genre_distribution[0].name, "ambient");
        assert_eq!(b.profile.tag_comfort_zone, vec!["ambient"]);
    }

    #[tokio::test]
    async fn rotation_artists_slice_ranks_11_to_50_and_require_mbids() {
        let top_artists: Vec<PlayedArtist> = (0..60)
            .map(|i| {
                // Omit or leave blank MBIDs for even-indexed rotation artists to verify filtering.
                let mbid = if i < SEED_ARTISTS || i % 2 == 1 {
                    Some(format!("mbid-{i}"))
                } else if i % 4 == 0 {
                    Some("   ".to_string())
                } else {
                    None
                };
                played(&format!("Artist {i}"), mbid.as_deref(), 1000 - i as u64)
            })
            .collect();
        let history = FakeHistory {
            name: "Navidrome",
            top_artists,
            ..Default::default()
        };
        let b = build_profile(
            &[Arc::new(history) as Arc<dyn ListeningHistory>],
            &FakeKnowledge::default(),
        )
        .await;

        assert_eq!(b.profile.seed_artists.len(), SEED_ARTISTS);
        let expected: Vec<ArtistRef> = (SEED_ARTISTS..RESOLVED_TOP_ARTISTS)
            .filter(|i| i % 2 == 1)
            .map(|i| artist(&format!("Artist {i}"), Some(&format!("mbid-{i}"))))
            .collect();
        assert_eq!(b.profile.rotation_artists, expected);
    }

    #[test]
    fn merge_interleaves_and_deduplicates_rotation_artists_up_to_cap() {
        let mut base = UserMusicProfile {
            rotation_artists: (0..ROTATION_ARTISTS)
                .map(|i| artist(&format!("LB {i}"), Some(&format!("lb-{i}"))))
                .collect(),
            ..Default::default()
        };
        let other = UserMusicProfile {
            rotation_artists: vec![
                artist("lb 0", Some("lb-0")),
                artist("Duplicate MBID", Some("LB-1")),
                artist("ND 0", Some("nd-0")),
                artist("ND 1", Some("nd-1")),
            ],
            ..Default::default()
        };

        merge(&mut base, other);

        assert_eq!(base.rotation_artists.len(), ROTATION_ARTISTS);
        let first_six: Vec<&str> = base
            .rotation_artists
            .iter()
            .take(6)
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(first_six, ["LB 0", "LB 1", "LB 2", "ND 0", "LB 3", "ND 1"]);
        assert!(!base
            .rotation_artists
            .iter()
            .any(|a| a.name == "Duplicate MBID"));
    }

    #[test]
    fn the_rotation_seed_holds_for_an_iso_week_and_differs_per_user() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // Monday 2026-12-14 to Sunday 2026-12-20 is one ISO week.
        let week_51 = weekly_rotation_seed("alice", day(2026, 12, 14));
        assert_eq!(weekly_rotation_seed("alice", day(2026, 12, 20)), week_51);
        assert_ne!(weekly_rotation_seed("alice", day(2026, 12, 21)), week_51);
        assert_ne!(weekly_rotation_seed("bob", day(2026, 12, 14)), week_51);
        // Friday 2027-01-01 still belongs to 2026-W53.
        assert_eq!(
            weekly_rotation_seed("alice", day(2027, 1, 1)),
            weekly_rotation_seed("alice", day(2026, 12, 28))
        );
    }
}
