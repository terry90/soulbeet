//! Listening history read from a ListenBrainz account. Statistics, listens and loved tracks of a
//! public profile need no token.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use shared::recommendation::{
    ArtistRef, CandidateSet, KnownMusic, Listen, PlayedArtist, PlayedTrack, TimePeriod, TrackRef,
};

use super::HistoryError;
use crate::listenbrainz::client::ListenBrainzClient;
use crate::listenbrainz::models::LbRecording;
use crate::traits::ListeningHistory;

pub struct ListenBrainzHistory {
    client: Arc<ListenBrainzClient>,
    user: String,
    /// Normalized `CandidateSet::key(artist, title)` keys excluded from core taste queries
    /// (`listens`, `top_tracks`, `favourites`), while `known()` still includes them.
    excluded_track_keys: HashSet<String>,
}

impl ListenBrainzHistory {
    pub fn new(client: Arc<ListenBrainzClient>, user: impl Into<String>) -> Self {
        Self {
            client,
            user: user.into(),
            excluded_track_keys: HashSet::new(),
        }
    }

    /// Excludes pre-normalized `CandidateSet::key(artist, title)` keys from core taste queries
    /// (`listens`, `top_tracks`, `favourites`), while leaving `known()` untouched.
    pub fn with_excluded_track_keys(mut self, keys: HashSet<String>) -> Self {
        self.excluded_track_keys = keys;
        self
    }

    /// Excludes `(artist, title)` pairs from core taste queries using accent-folded
    /// `CandidateSet::key` normalization, while leaving `known()` untouched.
    pub fn exclude_tracks<I, A, T>(mut self, tracks: I) -> Self
    where
        I: IntoIterator<Item = (A, T)>,
        A: AsRef<str>,
        T: AsRef<str>,
    {
        for (artist, title) in tracks {
            self.excluded_track_keys
                .insert(CandidateSet::key(artist.as_ref(), title.as_ref()));
        }
        self
    }

    fn is_track_excluded(&self, artist: &str, title: &str) -> bool {
        !self.excluded_track_keys.is_empty()
            && self
                .excluded_track_keys
                .contains(&CandidateSet::key(artist, title))
    }

    async fn artists(
        &self,
        period: TimePeriod,
        count: usize,
    ) -> Result<Vec<PlayedArtist>, HistoryError> {
        Ok(self
            .client
            .user_top_artists(&self.user, period, count)
            .await?
            .into_iter()
            .map(|a| PlayedArtist {
                artist: ArtistRef {
                    name: a.artist_name,
                    mbid: a.artist_mbid,
                },
                plays: a.listen_count,
            })
            .collect())
    }

    async fn tracks(
        &self,
        period: TimePeriod,
        count: usize,
    ) -> Result<Vec<PlayedTrack>, HistoryError> {
        Ok(self
            .client
            .user_top_recordings(&self.user, period, count)
            .await?
            .into_iter()
            .map(played_track)
            .collect())
    }
}

fn played_track(r: LbRecording) -> PlayedTrack {
    PlayedTrack {
        track: TrackRef {
            is_live: false,
            artist: ArtistRef {
                name: r.artist_name,
                mbid: r.artist_mbids.first().cloned(),
            },
            title: r.track_name,
            album: r.release_name,
            mbid: r.recording_mbid,
        },
        plays: r.listen_count,
    }
}

#[async_trait]
impl ListeningHistory for ListenBrainzHistory {
    fn name(&self) -> &'static str {
        "ListenBrainz"
    }

    async fn top_artists(
        &self,
        period: TimePeriod,
        count: usize,
    ) -> Result<Vec<PlayedArtist>, HistoryError> {
        self.artists(period, count).await
    }

    async fn top_tracks(
        &self,
        period: TimePeriod,
        count: usize,
    ) -> Result<Vec<PlayedTrack>, HistoryError> {
        let tracks = self.tracks(period, count).await?;
        Ok(tracks
            .into_iter()
            .filter(|t| !self.is_track_excluded(&t.track.artist.name, &t.track.title))
            .collect())
    }

    async fn listens(&self, count: usize) -> Result<Vec<Listen>, HistoryError> {
        Ok(self
            .client
            .user_listens(&self.user, count)
            .await?
            .into_iter()
            .filter(|l| {
                !self.is_track_excluded(
                    &l.track_metadata.artist_name,
                    &l.track_metadata.track_name,
                )
            })
            .map(|l| Listen {
                artist: l.track_metadata.artist_name,
                track: l.track_metadata.track_name,
                album: l.track_metadata.release_name,
                timestamp: l.listened_at,
            })
            .collect())
    }

    async fn favourites(&self) -> Result<Vec<TrackRef>, HistoryError> {
        Ok(self
            .client
            .user_loved(&self.user)
            .await?
            .into_iter()
            .filter_map(|f| {
                let meta = f.track_metadata?;
                if self.is_track_excluded(&meta.artist_name, &meta.track_name) {
                    return None;
                }
                let mapping = meta.mbid_mapping;
                Some(TrackRef {
                    is_live: false,
                    artist: ArtistRef {
                        name: meta.artist_name,
                        mbid: mapping
                            .as_ref()
                            .and_then(|m| m.artist_mbids.first().cloned()),
                    },
                    title: meta.track_name,
                    album: meta.release_name,
                    mbid: mapping.and_then(|m| m.recording_mbid).or(f.recording_mbid),
                })
            })
            .collect())
    }

    async fn hated(&self) -> Result<Vec<TrackRef>, HistoryError> {
        Ok(self
            .client
            .user_hated(&self.user)
            .await?
            .into_iter()
            .filter_map(|f| {
                let top_mbid = f
                    .recording_mbid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                match f.track_metadata {
                    Some(meta) => {
                        let mapping = meta.mbid_mapping;
                        let mbid = top_mbid.or_else(|| {
                            mapping
                                .as_ref()
                                .and_then(|m| m.recording_mbid.as_deref())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                        });
                        if mbid.is_none()
                            && (meta.artist_name.trim().is_empty()
                                || meta.track_name.trim().is_empty())
                        {
                            return None;
                        }
                        Some(TrackRef {
                            is_live: false,
                            artist: ArtistRef {
                                name: meta.artist_name,
                                mbid: mapping
                                    .as_ref()
                                    .and_then(|m| m.artist_mbids.first().cloned()),
                            },
                            title: meta.track_name,
                            album: meta.release_name,
                            mbid,
                        })
                    }
                    None => top_mbid.map(|mbid| TrackRef {
                        is_live: false,
                        artist: ArtistRef {
                            name: String::new(),
                            mbid: None,
                        },
                        title: String::new(),
                        album: None,
                        mbid: Some(mbid),
                    }),
                }
            })
            .collect())
    }

    async fn known(&self) -> Result<KnownMusic, HistoryError> {
        let mut known = KnownMusic::default();
        for played in self.artists(TimePeriod::AllTime, 200).await? {
            known.add_artist(&played.artist);
        }
        for played in self.tracks(TimePeriod::AllTime, 200).await? {
            known.add_track(&played.track);
        }
        Ok(known)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polite::{Pace, RemoteError};
    use crate::test_http::{serve, Reply};

    fn ok(body: &str) -> Reply {
        Reply {
            status: 200,
            body: body.into(),
        }
    }

    #[tokio::test]
    async fn top_artists_and_tracks_carry_their_mbids() {
        let (base, _) = serve(vec![
            ok(include_str!(
                "../listenbrainz/fixtures/user_top_artists_rob.json"
            )),
            ok(include_str!(
                "../listenbrainz/fixtures/user_top_recordings_rob.json"
            )),
        ]);
        let client = ListenBrainzClient::new(&base, None, Pace::immediate()).unwrap();
        let h = ListenBrainzHistory::new(Arc::new(client), "rob");
        let artists = h.top_artists(TimePeriod::AllTime, 5).await.unwrap();
        assert_eq!(
            artists[0],
            PlayedArtist {
                artist: ArtistRef {
                    name: "Wax Tailor".into(),
                    mbid: Some("c24b47a1-2f52-44f3-a3c6-374dca844731".into()),
                },
                plays: 4298,
            }
        );
        let tracks = h.top_tracks(TimePeriod::AllTime, 5).await.unwrap();
        assert_eq!(tracks[0].track.title, "Just for a Day (Sunday)");
        assert_eq!(
            tracks[0].track.album.as_deref(),
            Some("Maps From the Wilderness")
        );
        assert_eq!(
            tracks[0].track.artist.mbid.as_deref(),
            Some("3fa17b15-b8d1-46c4-a0e3-6e0f2a064a1d")
        );
        assert_eq!(
            tracks[0].track.mbid.as_deref(),
            Some("586a6fc2-804e-4e60-a115-217d8ae9e90d")
        );
    }

    #[tokio::test]
    async fn loved_tracks_are_favourites() {
        let (base, _) = serve(vec![ok(include_str!(
            "../listenbrainz/fixtures/loved_rob.json"
        ))]);
        let client = ListenBrainzClient::new(&base, None, Pace::immediate()).unwrap();
        let h = ListenBrainzHistory::new(Arc::new(client), "rob");
        let loved = h.favourites().await.unwrap();
        assert_eq!(loved.len(), 2);
        assert_eq!(loved[0].title, "Heaven Knows (DNMO remix)");
        assert_eq!(loved[0].album.as_deref(), Some("Heaven Knows (DNMO remix)"));
        assert_eq!(
            loved[0].mbid.as_deref(),
            Some("40313583-d07e-4ed3-a2db-1a6d3f63906e")
        );
        assert_eq!(
            loved[0].artist.mbid.as_deref(),
            Some("29ed4a49-fb99-4a5c-8713-609cabe6f34a")
        );
    }

    #[tokio::test]
    async fn known_music_is_the_all_time_top_lists() {
        let (base, seen) = serve(vec![
            ok(include_str!(
                "../listenbrainz/fixtures/user_top_artists_rob.json"
            )),
            ok(include_str!(
                "../listenbrainz/fixtures/user_top_recordings_rob.json"
            )),
        ]);
        let client = ListenBrainzClient::new(&base, None, Pace::immediate()).unwrap();
        let h = ListenBrainzHistory::new(Arc::new(client), "rob");
        let known = h.known().await.unwrap();
        let targets: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.target.clone())
            .collect();
        assert_eq!(
            targets,
            [
                "/1/stats/user/rob/artists?range=all_time&count=200",
                "/1/stats/user/rob/recordings?range=all_time&count=200",
            ]
        );
        assert!(known
            .artist_mbids
            .contains("c24b47a1-2f52-44f3-a3c6-374dca844731"));
        assert!(known
            .recording_mbids
            .contains("586a6fc2-804e-4e60-a115-217d8ae9e90d"));
    }

    #[tokio::test]
    async fn a_listenbrainz_outage_is_a_history_error() {
        let bad = || Reply {
            status: 502,
            body: String::new(),
        };
        let (base, _) = serve(vec![bad(), bad(), bad(), bad()]);
        let client = ListenBrainzClient::new(&base, None, Pace::immediate()).unwrap();
        let h = ListenBrainzHistory::new(Arc::new(client), "rob");
        let err = h.favourites().await.unwrap_err();
        assert!(matches!(
            err,
            HistoryError::Remote(RemoteError::Unavailable {
                service: "ListenBrainz",
                ..
            })
        ));
        assert_eq!(err.service(), "ListenBrainz");
    }

    #[tokio::test]
    async fn excluded_tracks_are_filtered_from_listens_top_tracks_and_favourites_with_accent_folding(
    ) {
        let listens_body = serde_json::json!({
            "payload": {
                "listens": [
                    {
                        "listened_at": 1700000100,
                        "track_metadata": {
                            "artist_name": "Sigur Rós",
                            "track_name": "Hoppípolla",
                            "release_name": "Takk..."
                        }
                    },
                    {
                        "listened_at": 1700000200,
                        "track_metadata": {
                            "artist_name": "Static Harbor",
                            "track_name": "Northern Line",
                            "release_name": "Winter Songs"
                        }
                    }
                ]
            }
        })
        .to_string();

        let top_recordings_body = serde_json::json!({
            "payload": {
                "recordings": [
                    {
                        "artist_name": "Sigur Rós",
                        "artist_mbids": ["aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"],
                        "track_name": "Hoppípolla",
                        "recording_mbid": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                        "listen_count": 42
                    },
                    {
                        "artist_name": "Static Harbor",
                        "artist_mbids": [],
                        "track_name": "Northern Line",
                        "recording_mbid": "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
                        "listen_count": 10
                    }
                ]
            }
        })
        .to_string();

        let loved_body = serde_json::json!({
            "feedback": [
                {
                    "track_metadata": {
                        "artist_name": "Sigur Rós",
                        "track_name": "Hoppípolla"
                    }
                },
                {
                    "track_metadata": {
                        "artist_name": "Static Harbor",
                        "track_name": "Northern Line"
                    }
                }
            ]
        })
        .to_string();

        let artists_body = r#"{"payload":{"artists":[]}}"#;

        let (base, _) = serve(vec![
            ok(&listens_body),
            ok(&top_recordings_body),
            ok(&loved_body),
            ok(artists_body),
            ok(&top_recordings_body),
        ]);
        let client = ListenBrainzClient::new(&base, None, Pace::immediate()).unwrap();
        // Accent-stripped and differently-cased exclusion key must still match "Sigur Rós" / "Hoppípolla".
        let h = ListenBrainzHistory::new(Arc::new(client), "rob")
            .exclude_tracks([("sigur ros", "Hoppipolla!")]);

        let listens = h.listens(10).await.unwrap();
        assert_eq!(listens.len(), 1);
        assert_eq!(listens[0].artist, "Static Harbor");
        assert_eq!(listens[0].track, "Northern Line");

        let top = h.top_tracks(TimePeriod::AllTime, 10).await.unwrap();
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].track.title, "Northern Line");

        let favs = h.favourites().await.unwrap();
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].title, "Northern Line");

        // `known()` still retains excluded tracks so staged discovery tracks are not re-recommended.
        let known = h.known().await.unwrap();
        assert!(known
            .recording_mbids
            .contains("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"));
    }

    #[tokio::test]
    async fn hated_reads_mbid_only_and_metadata_entries() {
        let hated_body = serde_json::json!({
            "feedback": [
                {
                    "recording_mbid": "11111111-1111-4111-8111-111111111111",
                    "track_metadata": {
                        "artist_name": "Vela Norte",
                        "track_name": "Skip Me",
                        "mbid_mapping": {
                            "artist_mbids": ["aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"],
                            "recording_mbid": "11111111-1111-4111-8111-111111111111"
                        }
                    }
                },
                {
                    "recording_mbid": "22222222-2222-4222-8222-222222222222",
                    "track_metadata": null
                }
            ]
        })
        .to_string();

        let (base, _) = serve(vec![ok(&hated_body)]);
        let client = ListenBrainzClient::new(&base, None, Pace::immediate()).unwrap();
        let h = ListenBrainzHistory::new(Arc::new(client), "rob");
        let hated = h.hated().await.unwrap();
        assert_eq!(hated.len(), 2);
        assert_eq!(hated[0].artist.name, "Vela Norte");
        assert_eq!(hated[0].title, "Skip Me");
        assert_eq!(
            hated[0].mbid.as_deref(),
            Some("11111111-1111-4111-8111-111111111111")
        );
        assert_eq!(hated[1].artist.name, "");
        assert_eq!(
            hated[1].mbid.as_deref(),
            Some("22222222-2222-4222-8222-222222222222")
        );
    }
}
