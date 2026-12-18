pub mod blender;
pub mod catalog;
pub mod content_class;
pub mod contextual;
pub mod deezer_radio;
pub mod diversifier;
pub mod freshness;
pub mod listenbrainz_account;
pub mod moment_mix;
pub mod taste;
pub mod vibe_filter;
#[cfg(test)]
pub(crate) mod test_support;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{info, warn};

use crate::traits::CandidateGenerator;
use crate::MusicKnowledge;
use shared::recommendation::{
    canonical_album_name, fold_name, Candidate, CandidateSet, CandidateSnapshot, EngineReport,
    EngineState, KnownMusic, PipelineReport, ProfileConfig, ProfileSummary, RecordingFacts,
    SignalReport, SourceErrors, TrackRef, UserMusicProfile,
};

pub use taste::{build_profile, weekly_rotation_seed, ProfileBuild};

/// Keeps one signal from crowding out the others in the blend.
pub const MAX_CANDIDATES_PER_SIGNAL: usize = 500;
/// 15 minutes: a generator still running then is given up on for this run.
const GENERATOR_TIMEOUT: Duration = Duration::from_secs(900);
/// Facts are read for this many candidates per one wanted, the best scored first.
const ENRICHED_PER_WANTED: usize = 3;
/// The score multiplier for an artist the user dropped `drops` discovery tracks of,
/// `None` when the artist is no longer recommended. One drop can be about the track;
/// two or more are about the artist.
fn artist_drop_factor(drops: u32) -> Option<f64> {
    match drops {
        0 | 1 => Some(1.0),
        2 => Some(0.5),
        3 => Some(0.25),
        _ => None,
    }
}

/// Lowers the candidates of artists the user keeps dropping and removes those of
/// artists dropped four times or more. Returns (lowered, removed).
pub(crate) fn apply_artist_drops(
    candidates: &mut CandidateSet,
    known: &KnownMusic,
) -> (usize, usize) {
    if known.dropped_artists.is_empty() {
        return (0, 0);
    }
    let mut lowered = 0usize;
    let before = candidates.len();
    candidates.candidates.retain(
        |_, c| match artist_drop_factor(known.artist_drops(&c.artist)) {
            None => false,
            Some(factor) => {
                if factor < 1.0 {
                    c.score *= factor;
                    lowered += 1;
                }
                true
            }
        },
    );
    (lowered, before - candidates.len())
}

/// Keeps the best-scored `MAX_CANDIDATES_PER_SIGNAL` candidates of a signal.
pub(crate) fn cap_signal(set: &mut CandidateSet) {
    if set.len() > MAX_CANDIDATES_PER_SIGNAL {
        let mut entries: Vec<_> = set.candidates.drain().collect();
        entries.sort_by(|a, b| {
            b.1.score
                .partial_cmp(&a.1.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        entries.truncate(MAX_CANDIDATES_PER_SIGNAL);
        for (k, v) in entries {
            set.candidates.insert(k, v);
        }
    }
}

/// A signal's count and its three best candidates, for the run report.
pub(crate) fn signal_report(name: &str, set: &CandidateSet) -> SignalReport {
    let mut sorted: Vec<&Candidate> = set.candidates.values().collect();
    sorted.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    SignalReport {
        name: name.to_string(),
        candidates_produced: set.len(),
        top_candidates: sorted
            .iter()
            .take(3)
            .map(|c| CandidateSnapshot::from_candidate(c))
            .collect(),
    }
}

/// Caps each signal, reports it and merges it into one set, signals in order.
pub(crate) fn merge_signals(
    signals: Vec<(&str, CandidateSet)>,
) -> (CandidateSet, Vec<SignalReport>) {
    let mut candidates = CandidateSet::new();
    let mut reports = Vec::new();
    for (name, mut set) in signals {
        cap_signal(&mut set);
        reports.push(signal_report(name, &set));
        for candidate in set.into_vec() {
            candidates.insert(candidate);
        }
    }
    (candidates, reports)
}

/// A candidate for a track one signal of a generator found.
pub(crate) fn track_candidate(
    track: TrackRef,
    score: f64,
    signal: &str,
    source: &str,
) -> Candidate {
    Candidate {
        artist: track.artist.name,
        track: track.title,
        album: track.album,
        mbid: track.mbid,
        score,
        signals: vec![signal.to_string()],
        source: source.to_string(),
        artist_listener_count: None,
        primary_genre: None,
        release_year: None,
        artist_mbid: track.artist.mbid,
        reason: None,
        culture_bucket: None,
    }
}

/// Recommends `target_count` tracks from a built profile.
///
/// 1. Each generator runs; one that fails or times out is reported and the others go on.
/// 2. The generators' candidates are blended by their weights.
/// 3. The best candidates get their album, release year, popularity and genre from the knowledge.
/// 4. New releases are boosted.
/// 5. The diversifier picks the final list.
///
/// A profile without seeds runs no generator. The report says there is no listening data only
/// when every history answered, since one that failed may hold it.
pub async fn recommend(
    build: &ProfileBuild,
    generators: &[Arc<dyn CandidateGenerator>],
    knowledge: &dyn MusicKnowledge,
    config: &ProfileConfig,
    target_count: usize,
) -> (Vec<Candidate>, EngineReport) {
    let start = Instant::now();
    let profile = &build.profile;
    let mut errors = build.errors.clone();
    let mut report = EngineReport {
        profile_summary: profile_summary(profile),
        skip_live_recordings: config.skip_live_recordings,
        sources: build.sources.clone(),
        ..Default::default()
    };

    if !profile.has_seeds() {
        info!("No listening data to recommend from");
        if errors.is_empty() {
            report.state = EngineState::NoListeningData;
        }
        report.source_errors = errors.into_vec();
        report.duration_secs = start.elapsed().as_secs_f64();
        return (Vec::new(), report);
    }

    info!(
        "Starting recommendation: {} generators, target {}",
        generators.len(),
        target_count
    );
    let outcomes = futures::future::join_all(generators.iter().map(|generator| async move {
        let outcome =
            tokio::time::timeout(GENERATOR_TIMEOUT, generator.generate(profile, config)).await;
        (generator, outcome)
    }))
    .await;

    let mut sets = Vec::new();
    for (generator, outcome) in outcomes {
        let name = generator.name();
        let Ok(output) = outcome else {
            warn!("Generator '{name}' timed out after 15 min");
            errors.record(generator.label(), "timed out after 15 min");
            continue;
        };
        info!(
            "Generator '{}' produced {} candidates",
            name,
            output.candidates.len()
        );
        errors.extend(output.errors);
        report.pipeline_reports.push(PipelineReport {
            name: name.to_string(),
            signals: output.signals,
            total_candidates: output.candidates.len(),
        });
        if !output.candidates.is_empty() {
            report.sources.push(generator.label().to_string());
            sets.push((name, generator.weight(), output.candidates));
        }
    }

    // Every recording can be selected during backfill, even outside the usual
    // enrichment window. Check in batches before combining different sources'
    // versions of a song and reuse the result for enrichment below.
    let checked = if config.skip_live_recordings {
        let ids = distinct(
            sets.iter()
                .flat_map(|(_, _, set)| set.candidates.values().filter_map(|c| c.mbid.clone())),
        );
        let facts = recording_facts(knowledge, &ids, &mut errors).await;
        for (_, _, set) in &mut sets {
            set.candidates.retain(|_, c| {
                !shared::live::is_live_recording(&c.track, c.album.as_deref(), None)
                    && !is_live_in_metadata(&facts, c.mbid.as_deref())
            });
        }
        Some(facts)
    } else {
        None
    };
    let (mut blended, mut blend_summary) = blender::blend(sets, config);
    let (lowered, removed) = apply_artist_drops(&mut blended, &profile.known);
    if lowered + removed > 0 {
        info!("Dropped-artist feedback: {lowered} candidates lowered, {removed} removed");
        blender::refresh_summary(&mut blend_summary, &blended);
    }
    report.blend_summary = blend_summary;

    enrich(
        &mut blended,
        knowledge,
        target_count * ENRICHED_PER_WANTED,
        checked,
        &mut errors,
    )
    .await;

    report.freshness_summary = freshness::apply_freshness(&mut blended, config);

    let (result, diversifier_summary) =
        diversifier::diversify(blended, profile, config, target_count);
    info!("Final recommendation: {} tracks", result.len());
    report.diversifier_summary = diversifier_summary;

    report.source_errors = errors.into_vec();
    for e in &report.source_errors {
        warn!("{} failed {} times: {}", e.source, e.failures, e.message);
    }
    report.final_count = result.len();
    report.duration_secs = start.elapsed().as_secs_f64();
    (result, report)
}

fn profile_summary(profile: &UserMusicProfile) -> ProfileSummary {
    ProfileSummary {
        genre_count: profile.genre_distribution.len(),
        top_genres: profile
            .genre_distribution
            .iter()
            .take(5)
            .map(|t| t.name.clone())
            .collect(),
        obscurity_score: profile.obscurity_score,
        repeat_ratio: profile.repeat_ratio,
        momentum_artists: profile
            .momentum_artists
            .iter()
            .map(|a| a.name.clone())
            .collect(),
        comfort_tags: profile.tag_comfort_zone.len(),
        exploration_tags: profile.tag_exploration_zone.len(),
    }
}

async fn recording_facts(
    knowledge: &dyn MusicKnowledge,
    ids: &[String],
    errors: &mut SourceErrors,
) -> HashMap<String, RecordingFacts> {
    if ids.is_empty() {
        return HashMap::new();
    }
    knowledge.recordings(ids).await.unwrap_or_else(|e| {
        errors.record(e.service(), &e);
        HashMap::new()
    })
}

fn is_live_in_metadata(facts: &HashMap<String, RecordingFacts>, id: Option<&str>) -> bool {
    id.and_then(|m| facts.get(m)).is_some_and(|f| {
        f.is_live || shared::live::is_live_recording(&f.title, f.album.as_deref(), None)
    })
}

/// Fills the album, release year, artist MBID, listener count and genre of the
/// `count` best candidates from the knowledge. A failed read is recorded and
/// leaves the candidates as they are. The release year needs a recording MBID,
/// so a candidate whose source names the artist only (Deezer) gets none.
async fn enrich(
    candidates: &mut CandidateSet,
    knowledge: &dyn MusicKnowledge,
    count: usize,
    checked: Option<HashMap<String, RecordingFacts>>,
    errors: &mut SourceErrors,
) {
    let mut keys: Vec<String> = candidates.candidates.keys().cloned().collect();
    keys.sort_by(|a, b| {
        candidates.candidates[b]
            .score
            .total_cmp(&candidates.candidates[a].score)
    });
    let keys: HashSet<String> = keys.into_iter().take(count).collect();
    let mut best: Vec<&mut Candidate> = candidates
        .candidates
        .iter_mut()
        .filter(|(key, _)| keys.contains(*key))
        .map(|(_, c)| c)
        .collect();

    let facts = match checked {
        Some(facts) => facts,
        None => {
            let ids = distinct(best.iter().filter_map(|c| c.mbid.clone()));
            recording_facts(knowledge, &ids, errors).await
        }
    };
    for c in best.iter_mut() {
        let Some(f) = c.mbid.as_ref().and_then(|m| facts.get(m)) else {
            continue;
        };
        // A recording may appear on several releases. Keep the specific one
        // chosen by the source whenever it has one.
        if c.album.is_none() {
            c.album = f
                .album
                .as_ref()
                .filter(|a| canonical_album_name(a).is_some())
                .cloned();
        }
        c.release_year = c.release_year.or(f.first_release_year);
        if c.artist_mbid.is_none() {
            c.artist_mbid.clone_from(&f.artist.mbid);
        }
    }

    // A source that names the artist only, like Deezer, needs the MBID looked up
    // to get a listener count and a genre.
    let mut resolver = Resolver::new(knowledge);
    for c in best.iter_mut() {
        resolver.fill(&mut c.artist_mbid, &c.artist, errors).await;
    }

    let artists = distinct(best.iter().filter_map(|c| c.artist_mbid.clone()));
    if artists.is_empty() {
        return;
    }
    match knowledge.artist_popularity(&artists).await {
        Ok(users) => {
            for c in best.iter_mut() {
                if let Some(&n) = c.artist_mbid.as_ref().and_then(|m| users.get(m)) {
                    c.artist_listener_count = Some(n);
                }
            }
        }
        Err(e) => errors.record(e.service(), &e),
    }
    match knowledge.artist_tags(&artists).await {
        Ok(tags) => {
            for c in best.iter_mut() {
                let first = c
                    .artist_mbid
                    .as_ref()
                    .and_then(|m| tags.get(m))
                    .and_then(|t| t.first());
                if let Some(tag) = first {
                    c.primary_genre = Some(tag.name.clone());
                }
            }
        }
        Err(e) => errors.record(e.service(), &e),
    }
}

/// Asks the knowledge once per name and run for the artist MBIDs histories
/// and generators leave out.
pub(crate) struct Resolver<'a> {
    knowledge: &'a dyn MusicKnowledge,
    answers: HashMap<String, Option<String>>,
    failed: HashSet<String>,
}

impl<'a> Resolver<'a> {
    pub(crate) fn new(knowledge: &'a dyn MusicKnowledge) -> Self {
        Self {
            knowledge,
            answers: HashMap::new(),
            failed: HashSet::new(),
        }
    }

    pub(crate) async fn fill(
        &mut self,
        mbid: &mut Option<String>,
        name: &str,
        errors: &mut SourceErrors,
    ) {
        if mbid.is_some() {
            return;
        }
        let key = fold_name(name);
        if self.failed.contains(&key) {
            return;
        }
        if let Some(answer) = self.answers.get(&key) {
            mbid.clone_from(answer);
            return;
        }
        match self.knowledge.resolve_artist(name).await {
            Ok(answer) => {
                mbid.clone_from(&answer);
                self.answers.insert(key, answer);
            }
            // A failed lookup is not "no such artist"; it is only skipped for this run.
            Err(e) => {
                errors.record(e.service(), &e);
                self.failed.insert(key);
            }
        }
    }
}

/// The values in their first-seen order, each once.
fn distinct(values: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values.filter(|v| seen.insert(v.clone())).collect()
}

#[cfg(test)]
mod artist_drop_tests {
    use super::*;
    use crate::engine::test_support::candidate;

    fn pool() -> CandidateSet {
        let mut set = CandidateSet::new();
        for artist in ["Once", "Twice", "Thrice", "Often", "Never"] {
            set.insert(candidate("catalog", artist, "t", 1.0));
        }
        set
    }

    fn score(set: &CandidateSet, artist: &str) -> Option<f64> {
        set.candidates
            .get(&CandidateSet::key(artist, "t"))
            .map(|c| c.score)
    }

    #[test]
    fn repeated_drops_lower_then_remove_an_artist() {
        let mut known = KnownMusic::default();
        known.add_artist_drops("Once", 1);
        known.add_artist_drops("Twice", 2);
        known.add_artist_drops("Thrice", 3);
        known.add_artist_drops("Often", 5);
        let mut set = pool();
        assert_eq!(apply_artist_drops(&mut set, &known), (2, 1));
        assert_eq!(score(&set, "Once"), Some(1.0));
        assert_eq!(score(&set, "Twice"), Some(0.5));
        assert_eq!(score(&set, "Thrice"), Some(0.25));
        assert_eq!(score(&set, "Often"), None);
        assert_eq!(score(&set, "Never"), Some(1.0));
    }

    #[test]
    fn drops_match_artist_names_loosely_and_merge_by_the_higher_count() {
        let mut known = KnownMusic::default();
        known.add_artist_drops("Beyoncé", 2);
        let mut other = KnownMusic::default();
        other.add_artist_drops("BEYONCE", 4);
        known.extend(&other);
        assert_eq!(known.artist_drops("beyonce"), 4);
        assert_eq!(known.artist_drops("Someone else"), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::GeneratorOutput;
    use shared::recommendation::{EngineState, RecordingFacts, SourceErrors};

    fn seeded() -> ProfileBuild {
        ProfileBuild {
            profile: UserMusicProfile {
                seed_artists: vec![played("A", None, 5)],
                ..Default::default()
            },
            sources: vec!["Navidrome".into()],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn an_empty_profile_runs_no_generator_and_says_so() {
        let (got, report) = recommend(
            &ProfileBuild {
                sources: vec!["Navidrome".into()],
                ..Default::default()
            },
            &[fixed(
                "catalog",
                "Similar artists",
                0.4,
                &[("B", "b1", 1.0)],
            )],
            &FakeKnowledge::default(),
            &balanced(),
            50,
        )
        .await;
        assert!(got.is_empty());
        assert_eq!(
            (report.state, report.sources.clone()),
            (EngineState::NoListeningData, vec!["Navidrome".to_string()])
        );
        assert!(report.pipeline_reports.is_empty());
    }

    #[tokio::test]
    async fn an_empty_profile_with_a_failed_history_reports_the_failure_not_missing_data() {
        let mut errors = SourceErrors::default();
        errors.record("ListenBrainz", "ListenBrainz answered with a browser check");
        let (got, report) = recommend(
            &ProfileBuild {
                errors,
                ..Default::default()
            },
            &[fixed(
                "catalog",
                "Similar artists",
                0.4,
                &[("B", "b1", 1.0)],
            )],
            &FakeKnowledge::default(),
            &balanced(),
            50,
        )
        .await;
        assert!(got.is_empty());
        assert_eq!(report.state, EngineState::Recommended);
        assert_eq!(
            (report.source_errors.iter())
                .map(|e| e.source.as_str())
                .collect::<Vec<_>>(),
            ["ListenBrainz"]
        );
        assert!(report.pipeline_reports.is_empty());
    }

    #[tokio::test]
    async fn one_failing_source_does_not_sink_the_run() {
        let mut errors = SourceErrors::default();
        errors.record("ListenBrainz", "ListenBrainz is unavailable: down");
        let account: Arc<dyn CandidateGenerator> = Arc::new(FixedGenerator {
            name: "listenbrainz_account",
            label: "Your recommendations",
            weight: 0.2,
            candidates: vec![],
            errors,
        });
        let catalog = fixed(
            "catalog",
            "Similar artists",
            0.4,
            &[("B", "b1", 1.0), ("C", "c1", 0.8), ("D", "d1", 0.6)],
        );
        let (got, report) = recommend(
            &seeded(),
            &[catalog, account],
            &FakeKnowledge::default(),
            &balanced(),
            50,
        )
        .await;
        assert_eq!(got.len(), 3);
        assert_eq!(report.sources, ["Navidrome", "Similar artists"]);
        assert_eq!(report.source_errors[0].source, "ListenBrainz");
        assert_eq!(report.state, EngineState::Recommended);
    }

    /// A generator that never answers.
    struct Stuck;

    #[async_trait::async_trait]
    impl CandidateGenerator for Stuck {
        fn name(&self) -> &'static str {
            "stuck"
        }

        fn label(&self) -> &'static str {
            "Stuck radio"
        }

        fn weight(&self) -> f64 {
            0.4
        }

        async fn generate(&self, _: &UserMusicProfile, _: &ProfileConfig) -> GeneratorOutput {
            std::future::pending().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_generator_that_times_out_is_reported_under_its_label() {
        let (_, report) = recommend(
            &seeded(),
            &[Arc::new(Stuck)],
            &FakeKnowledge::default(),
            &balanced(),
            50,
        )
        .await;
        let e = &report.source_errors[0];
        assert_eq!(
            (e.source.as_str(), e.message.as_str()),
            ("Stuck radio", "timed out after 15 min")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn generators_run_concurrently_and_preserve_input_order() {
        struct DelayedGenerator {
            name: &'static str,
            label: &'static str,
            delay: Duration,
            track: &'static str,
        }

        #[async_trait::async_trait]
        impl CandidateGenerator for DelayedGenerator {
            fn name(&self) -> &'static str {
                self.name
            }
            fn label(&self) -> &'static str {
                self.label
            }
            fn weight(&self) -> f64 {
                0.5
            }
            async fn generate(&self, _: &UserMusicProfile, _: &ProfileConfig) -> GeneratorOutput {
                tokio::time::sleep(self.delay).await;
                let mut set = CandidateSet::new();
                set.insert(candidate(self.name, self.label, self.track, 1.0));
                GeneratorOutput {
                    candidates: set,
                    signals: vec![],
                    errors: SourceErrors::default(),
                }
            }
        }

        let slow: Arc<dyn CandidateGenerator> = Arc::new(DelayedGenerator {
            name: "first",
            label: "First Gen",
            delay: Duration::from_secs(20),
            track: "t1",
        });
        let fast: Arc<dyn CandidateGenerator> = Arc::new(DelayedGenerator {
            name: "second",
            label: "Second Gen",
            delay: Duration::from_secs(5),
            track: "t2",
        });

        let started = tokio::time::Instant::now();
        let (got, report) = recommend(
            &seeded(),
            &[slow, fast],
            &FakeKnowledge::default(),
            &balanced(),
            10,
        )
        .await;
        let elapsed = started.elapsed();

        assert_eq!(got.len(), 2);
        // Concurrent execution takes ~20s (max), not ~25s (sum).
        assert!(
            elapsed < Duration::from_secs(24),
            "generators ran sequentially: {elapsed:?}"
        );
        let pipeline_names: Vec<&str> = report
            .pipeline_reports
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(pipeline_names, vec!["first", "second"]);
        assert!(report.sources.ends_with(&["First Gen".to_string(), "Second Gen".to_string()]));
    }

    #[tokio::test]
    async fn skip_live_checks_release_types_and_text_before_diversifying() {
        let mut concert = candidate("catalog", "B", "First", 1.0);
        concert.mbid = Some("concert".into());
        let mut album = candidate("catalog", "C", "Second", 0.9);
        album.album = Some("Live at the Apollo".into());
        let catalog: Arc<dyn CandidateGenerator> = Arc::new(FixedGenerator {
            name: "catalog",
            label: "Similar artists",
            weight: 0.4,
            candidates: vec![
                concert,
                album,
                candidate("catalog", "D", "Third (Live)", 0.8),
                candidate("catalog", "Live", "Alive", 0.7),
            ],
            errors: SourceErrors::default(),
        });
        let knowledge = FakeKnowledge {
            recordings: [(
                "concert",
                RecordingFacts {
                    title: "First".into(),
                    artist: artist("B", Some("b")),
                    album: Some("A Night Out".into()),
                    is_live: true,
                    first_release_year: None,
                },
            )]
            .into(),
            ..Default::default()
        };
        let generators = [catalog];
        let (normal, report) = recommend(&seeded(), &generators, &knowledge, &balanced(), 10).await;
        assert_eq!(normal.len(), 4);
        assert!(!report.skip_live_recordings);

        let config = ProfileConfig {
            skip_live_recordings: true,
            ..balanced()
        };
        let (filtered, report) = recommend(&seeded(), &generators, &knowledge, &config, 10).await;
        assert!(report.skip_live_recordings);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].track, "Alive");
    }

    #[tokio::test]
    async fn release_years_and_popularity_come_from_the_knowledge() {
        let mut found = candidate("catalog", "B", "b1", 1.0);
        found.mbid = Some("r1".into());
        let catalog: Arc<dyn CandidateGenerator> = Arc::new(FixedGenerator {
            name: "catalog",
            label: "Similar artists",
            weight: 0.4,
            candidates: vec![found],
            errors: SourceErrors::default(),
        });
        let knowledge = FakeKnowledge {
            recordings: [(
                "r1",
                RecordingFacts {
                    title: "b1".into(),
                    artist: artist("B", Some("b")),
                    album: Some("First album".into()),
                    is_live: false,
                    first_release_year: Some(2026),
                },
            )]
            .into(),
            users: [("b", 900)].into(),
            tags: [("b", vec![tag("shoegaze", 1.0)])].into(),
            ..Default::default()
        };
        let (got, report) = recommend(&seeded(), &[catalog], &knowledge, &balanced(), 50).await;
        let c = &got[0];
        assert_eq!(c.album.as_deref(), Some("First album"));
        assert_eq!(
            (
                c.release_year,
                c.artist_mbid.as_deref(),
                c.artist_listener_count,
                c.primary_genre.as_deref()
            ),
            (Some(2026), Some("b"), Some(900), Some("shoegaze"))
        );
        assert!(report.source_errors.is_empty());
    }

    #[tokio::test]
    async fn a_candidate_without_mbids_is_resolved_by_name_and_penalised_like_the_others() {
        let quiet = ["q1", "q2", "q3", "q4", "q5", "q6", "q7", "q8", "q9"];
        let mut candidates: Vec<Candidate> = quiet
            .iter()
            .map(|m| {
                let mut c = candidate("deezer", m, "t", 1.0);
                c.artist_mbid = Some(m.to_string());
                c
            })
            .collect();
        // Deezer names the artist only.
        candidates.push(candidate("deezer", "Famous", "Hit", 1.0));
        let deezer: Arc<dyn CandidateGenerator> = Arc::new(FixedGenerator {
            name: "deezer",
            label: "Deezer",
            weight: 0.4,
            candidates,
            errors: SourceErrors::default(),
        });
        let knowledge = FakeKnowledge {
            mbids: [("famous", "f")].into(),
            users: quiet
                .iter()
                .zip(1..)
                .map(|(m, n)| (*m, n))
                .chain([("f", 1_000_000)])
                .collect(),
            tags: [("f", vec![tag("pop", 1.0)])].into(),
            ..Default::default()
        };
        let (got, report) = recommend(&seeded(), &[deezer], &knowledge, &balanced(), 50).await;
        let famous = got.iter().find(|c| c.artist == "Famous").unwrap();
        let quiet_score = got.iter().find(|c| c.artist == "q1").unwrap().score;
        assert_eq!(
            (
                famous.artist_mbid.as_deref(),
                famous.artist_listener_count,
                famous.primary_genre.as_deref()
            ),
            (Some("f"), Some(1_000_000), Some("pop"))
        );
        assert_eq!(report.diversifier_summary.popularity_penalized, 1);
        assert!(famous.score < quiet_score);
    }

    #[tokio::test]
    async fn a_failed_enrichment_is_reported_and_the_candidates_stay() {
        let knowledge = FakeKnowledge {
            failing: ["artist_popularity".to_string()].into(),
            users: [("b", 900)].into(),
            ..Default::default()
        };
        let mut found = candidate("catalog", "B", "b1", 1.0);
        found.artist_mbid = Some("b".into());
        let catalog: Arc<dyn CandidateGenerator> = Arc::new(FixedGenerator {
            name: "catalog",
            label: "Similar artists",
            weight: 0.4,
            candidates: vec![found],
            errors: SourceErrors::default(),
        });
        let (got, report) = recommend(&seeded(), &[catalog], &knowledge, &balanced(), 50).await;
        assert_eq!((got.len(), got[0].artist_listener_count), (1, None));
        assert_eq!(report.source_errors[0].source, "ListenBrainz Labs");
    }

    #[tokio::test]
    async fn blend_summary_reflects_dropped_artist_penalties_and_removals() {
        let mut build = seeded();
        build.profile.known.add_artist_drops("Suppressed", 4);
        build.profile.known.add_artist_drops("Lowered", 2);

        let catalog = fixed(
            "catalog",
            "Similar artists",
            0.4,
            &[
                ("Suppressed", "s1", 1.0),
                ("Lowered", "l1", 0.9),
                ("Fresh", "f1", 0.8),
            ],
        );
        let (got, report) = recommend(
            &build,
            &[catalog],
            &FakeKnowledge::default(),
            &balanced(),
            10,
        )
        .await;

        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|c| c.artist != "Suppressed"));
        assert_eq!(report.blend_summary.total_after_blend, 2);
        let top_artists: Vec<&str> = report
            .blend_summary
            .top_blended
            .iter()
            .map(|c| c.artist.as_str())
            .collect();
        assert_eq!(top_artists, ["Fresh", "Lowered"]);
    }
}
