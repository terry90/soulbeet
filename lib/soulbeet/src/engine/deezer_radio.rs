//! Candidates from Deezer artist radios, for users who turned Deezer on.

use std::sync::Arc;

use async_trait::async_trait;
use tracing::info;

use super::{merge_signals, track_candidate};
use crate::deezer::DeezerClient;
use crate::knowledge::KnowledgeError;
use crate::traits::{CandidateGenerator, GeneratorOutput};
use shared::recommendation::{
    fold_name, ArtistRef, CandidateSet, KnownMusic, ProfileConfig, SourceErrors, TrackRef,
    UserMusicProfile,
};

const NAME: &str = "deezer";
const LABEL: &str = "Deezer";
const WEIGHT: f64 = 0.4;
const FAVOURITE_SEEDS: usize = 10;

pub struct DeezerGenerator {
    client: Arc<DeezerClient>,
}

impl DeezerGenerator {
    pub fn new(client: Arc<DeezerClient>) -> Self {
        Self { client }
    }

    /// Scores each radio track by its place in the radio: a radio lists its
    /// closest tracks first, so the score falls from the seed weight to half of it.
    async fn radios(
        &self,
        seeds: Vec<(String, f64)>,
        signal: &str,
        known: &KnownMusic,
        config: &ProfileConfig,
        errors: &mut SourceErrors,
    ) -> CandidateSet {
        let mut set = CandidateSet::new();
        for (name, weight) in seeds {
            let tracks = match self.radio_of(&name).await {
                Ok(tracks) => tracks,
                Err(e) => {
                    errors.record(e.service(), &e);
                    continue;
                }
            };
            let n = tracks.len() as f64;
            let seed = fold_name(&name);
            for (i, t) in tracks.into_iter().enumerate() {
                let track = TrackRef {
                    is_live: false,
                    artist: ArtistRef {
                        name: t.artist,
                        mbid: None,
                    },
                    title: t.title,
                    album: t.album,
                    mbid: None,
                };
                if !config.allows_track(&track)
                    || fold_name(&track.artist.name) == seed
                    || known.knows_artist(&track.artist)
                    || known.knows_track(&track)
                {
                    continue;
                }
                let score = weight * (1.0 - i as f64 / (2.0 * n));
                set.insert(track_candidate(track, score, signal, NAME));
            }
        }
        set
    }

    async fn radio_of(
        &self,
        name: &str,
    ) -> Result<Vec<crate::deezer::DeezerTrack>, KnowledgeError> {
        match self.client.artist_id(name).await? {
            Some(id) => self.client.artist_radio(id).await,
            None => Ok(Vec::new()),
        }
    }
}

#[async_trait]
impl CandidateGenerator for DeezerGenerator {
    fn name(&self) -> &'static str {
        NAME
    }

    fn label(&self) -> &'static str {
        LABEL
    }

    fn weight(&self) -> f64 {
        WEIGHT
    }

    async fn generate(
        &self,
        profile: &UserMusicProfile,
        config: &ProfileConfig,
    ) -> GeneratorOutput {
        let mut errors = SourceErrors::default();
        let radio = self
            .radios(
                radio_seeds(profile),
                "dz_radio",
                &profile.known,
                config,
                &mut errors,
            )
            .await;
        let momentum_seeds = profile
            .momentum_artists
            .iter()
            .map(|m| (m.name.clone(), m.momentum_score * config.momentum_weight))
            .collect();
        let momentum = self
            .radios(
                momentum_seeds,
                "dz_momentum",
                &profile.known,
                config,
                &mut errors,
            )
            .await;
        let (candidates, signals) =
            merge_signals(vec![("dz_radio", radio), ("dz_momentum", momentum)]);
        info!("Deezer generator: {} candidates", candidates.len());
        GeneratorOutput {
            candidates,
            signals,
            errors,
        }
    }
}

/// The top artists by share of the most played, then the first favourites at
/// full weight, once per folded name with the higher weight kept.
fn radio_seeds(profile: &UserMusicProfile) -> Vec<(String, f64)> {
    let max = profile
        .seed_artists
        .iter()
        .map(|p| p.plays)
        .max()
        .unwrap_or(0)
        .max(1) as f64;
    let mut seeds: Vec<(String, String, f64)> = Vec::new();
    let candidates = profile
        .seed_artists
        .iter()
        .map(|p| (p.artist.name.as_str(), p.plays as f64 / max))
        .chain(
            profile
                .favourite_artists
                .iter()
                .take(FAVOURITE_SEEDS)
                .map(|a| (a.name.as_str(), 1.0)),
        );
    for (name, weight) in candidates {
        let folded = fold_name(name);
        match seeds.iter_mut().find(|s| s.0 == folded) {
            Some(s) => s.2 = s.2.max(weight),
            None => seeds.push((folded, name.to_string(), weight)),
        }
    }
    seeds.into_iter().map(|(_, name, w)| (name, w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::catalog::CatalogGenerator;
    use crate::engine::test_support::{artist, known_of, played, track, FakeKnowledge};
    use crate::engine::{recommend, ProfileBuild};
    use crate::knowledge::MemoryCache;
    use crate::polite::Pace;
    use crate::test_http::{serve, Reply};
    use shared::recommendation::{DiscoveryProfile, Neighbour, RecordingFacts};

    fn ok(body: &str) -> Reply {
        Reply {
            status: 200,
            body: body.into(),
        }
    }

    #[tokio::test]
    async fn recommendations_cap_a_shared_album_after_blending_and_keep_untagged_tracks() {
        let (base, _) = serve(vec![ok(r#"{"data":[
            {"artist":{"name":"Air"},"title":"La femme d'argent","album":{"title":"Moon Safari"}},
            {"artist":{"name":"Air"},"title":"All I Need"},
            {"artist":{"name":"Air"},"title":"Kelly Watch the Stars","album":{"title":"Moon Safari"}},
            {"artist":{"name":"Bicep"},"title":"Lido","album":{"title":"Unknown Album"}},
            {"artist":{"name":"Bicep"},"title":"Apricots"}
        ]}"#)]);
        let cache = Arc::new(MemoryCache::default());
        cache.put_now("kc1:deezer:artist:fishmans", "13628349");
        let deezer = DeezerGenerator::new(Arc::new(
            DeezerClient::new(&base, Pace::immediate(), cache).unwrap(),
        ));
        let build = ProfileBuild {
            profile: UserMusicProfile {
                seed_artists: vec![played("Fishmans", Some("seed"), 10)],
                ..Default::default()
            },
            ..Default::default()
        };
        let air = artist("Air", Some("air"));
        let facts = |title: &str, album: &str| RecordingFacts {
            title: title.into(),
            artist: air.clone(),
            album: Some(album.into()),
            is_live: false,
            first_release_year: None,
        };
        let knowledge = Arc::new(FakeKnowledge {
            neighbours: [(
                "seed",
                vec![Neighbour {
                    artist: air.clone(),
                    score: 1.0,
                }],
            )]
            .into(),
            top_tracks: [(
                "air",
                vec![
                    track("Air", Some("air"), "La femme d'argent", Some("r1")),
                    track("Air", Some("air"), "All I Need", Some("r2")),
                ],
            )]
            .into(),
            // The first track has a specific release from Deezer. Only the
            // second needs its album filled from the catalog recording.
            recordings: [
                ("r1", facts("La femme d'argent", "Compilation")),
                ("r2", facts("All I Need", "Moon Safari (Deluxe Edition)")),
            ]
            .into(),
            ..Default::default()
        });
        let catalog = CatalogGenerator::new(knowledge.clone());
        let (got, report) = recommend(
            &build,
            &[Arc::new(deezer), Arc::new(catalog)],
            knowledge.as_ref(),
            &ProfileConfig::from_profile(DiscoveryProfile::Balanced),
            4,
        )
        .await;
        assert!(report.source_errors.is_empty());
        assert_eq!(report.blend_summary.cross_source_matches, 2);
        // The Deezer-only track has no artist MBID, but the other two agree on one.
        assert_eq!(report.diversifier_summary.album_cap_skipped, 2);
        assert_eq!(report.diversifier_summary.selected_without_album, 2);
        assert_eq!(got.len(), 3);
        let first = got.iter().find(|c| c.artist == "Air").unwrap();
        assert_eq!(first.mbid.as_deref(), Some("r1"));
        assert_eq!(first.album.as_deref(), Some("Moon Safari"));
        assert_eq!(got.iter().filter(|c| c.artist == "Bicep").count(), 2);
    }

    #[tokio::test]
    async fn radio_tracks_score_by_position_without_the_seed_or_known_artists() {
        let (base, seen) = serve(vec![ok(include_str!(
            "../deezer/fixtures/radio_fishmans.json"
        ))]);
        let cache = Arc::new(MemoryCache::default());
        cache.put_now("kc1:deezer:artist:fishmans", "13628349");
        let g = DeezerGenerator::new(Arc::new(
            DeezerClient::new(&base, Pace::immediate(), cache).unwrap(),
        ));
        let profile = UserMusicProfile {
            seed_artists: vec![played("Fishmans", None, 10)],
            known: known_of(&["Stereolab"]),
            ..Default::default()
        };
        let out = g
            .generate(
                &profile,
                &ProfileConfig::from_profile(DiscoveryProfile::Balanced),
            )
            .await;
        let mut got: Vec<_> = out
            .candidates
            .into_vec()
            .into_iter()
            .map(|c| (c.artist, (c.score * 1e4).round() / 1e4))
            .collect();
        got.sort_by(|a, b| b.1.total_cmp(&a.1));
        assert_eq!(
            got,
            [
                ("Userband".to_string(), 0.9167),
                ("Black Moth Super Rainbow".to_string(), 0.75)
            ]
        );
        assert_eq!(
            seen.lock().unwrap()[0].target,
            "/artist/13628349/radio?limit=100"
        );
    }
}
