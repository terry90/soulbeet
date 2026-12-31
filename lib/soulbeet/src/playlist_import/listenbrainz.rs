//! ListenBrainz public JSPF playlist resolver.

use std::time::Duration;

use serde_json::Value;
use shared::playlist_import::{ExternalPlaylist, ExternalTrack, PlaylistPlatform};

use crate::http::{ask_musicbrainz, mb_limiter, mb_turns, MB_TRIES};
use crate::listenbrainz::client::ListenBrainzClient;
use crate::polite::{Pace, RemoteError, USER_AGENT};
use crate::release_rules::{is_audio_recording, is_non_audio_medium_format};

use super::{
    pinned_https_redirect, read_bounded_bytes, PlaylistImportError, MAX_PLAYLIST_TRACKS,
    MAX_RESPONSE_BYTES,
};

const LISTENBRAINZ_API_BASE: &str = "https://api.listenbrainz.org";
const MUSICBRAINZ_API_BASE: &str = "https://musicbrainz.org";
const TRUNCATED_500_NOTE: &str = "Showing the first 500 tracks of this playlist.";

/// Fetches a ListenBrainz JSPF playlist by MBID.
pub async fn fetch_playlist(
    mbid: &str,
    source_url: &str,
) -> Result<ExternalPlaylist, PlaylistImportError> {
    fetch_playlist_from_inner(LISTENBRAINZ_API_BASE, mbid, source_url, Pace::METABRAINZ, true).await
}

/// Fetches a single recording by MusicBrainz recording MBID (used by both
/// `listenbrainz.org/recording/{mbid}` and `musicbrainz.org/recording/{mbid}` links).
pub async fn fetch_recording(
    mbid: &str,
    platform: PlaylistPlatform,
    source_url: &str,
) -> Result<super::share_url::ResolvedExternalTrack, PlaylistImportError> {
    fetch_recording_from(MUSICBRAINZ_API_BASE, mbid, platform, source_url, true).await
}

/// Fetches a release (album) by MusicBrainz release MBID (used by both
/// `listenbrainz.org/release/{mbid}` and `musicbrainz.org/release/{mbid}` links).
pub async fn fetch_release(
    mbid: &str,
    platform: PlaylistPlatform,
    source_url: &str,
) -> Result<ExternalPlaylist, PlaylistImportError> {
    fetch_release_from(MUSICBRAINZ_API_BASE, mbid, platform, source_url, true).await
}

fn join_artist_credit(val: &Value) -> Option<String> {
    let credits = val.get("artist-credit")?.as_array()?;
    let mut out = String::new();
    for credit in credits {
        let name = credit
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| credit.pointer("/artist/name").and_then(Value::as_str))?;
        out.push_str(name);
        if let Some(joinphrase) = credit.get("joinphrase").and_then(Value::as_str) {
            out.push_str(joinphrase);
        }
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

async fn musicbrainz_get_json(
    base_url: &str,
    path: &str,
    enforce_mb_host: bool,
) -> Result<Value, PlaylistImportError> {
    let redirect = if enforce_mb_host {
        pinned_https_redirect("musicbrainz.org")
    } else {
        reqwest::redirect::Policy::none()
    };
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(redirect)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| PlaylistImportError::Upstream(format!("HTTP client error: {e}")))?;

    let url = format!("{}{path}", base_url.trim_end_matches('/'));
    let turns = mb_turns();
    let _asking = turns.ask();
    let limiter = mb_limiter();
    let turn = || limiter.until_ready();
    let send = || client.get(&url).header("Accept", "application/json").send();
    let resp = ask_musicbrainz(enforce_mb_host, MB_TRIES, turn, send)
        .await
        .map_err(|e| PlaylistImportError::Upstream(format!("Could not reach MusicBrainz: {e}")))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::FORBIDDEN {
        return Err(PlaylistImportError::NotFound(
            "This MusicBrainz link was not found.".into(),
        ));
    }
    if !status.is_success() {
        return Err(PlaylistImportError::Upstream(format!(
            "MusicBrainz returned HTTP {}",
            status.as_u16()
        )));
    }
    let bytes = read_bounded_bytes(resp, MAX_RESPONSE_BYTES).await?;
    serde_json::from_slice(&bytes)
        .map_err(|e| PlaylistImportError::Upstream(format!("Could not read MusicBrainz response: {e}")))
}

pub(crate) async fn fetch_recording_from(
    base_url: &str,
    mbid: &str,
    platform: PlaylistPlatform,
    source_url: &str,
    enforce_mb_host: bool,
) -> Result<super::share_url::ResolvedExternalTrack, PlaylistImportError> {
    let path = format!("/ws/2/recording/{mbid}?fmt=json&inc=artists+releases");
    let val = musicbrainz_get_json(base_url, &path, enforce_mb_host).await?;
    let title = val
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| PlaylistImportError::NotFound("Recording not found on MusicBrainz.".into()))?
        .to_string();
    let artist = join_artist_credit(&val).ok_or_else(|| {
        PlaylistImportError::NotFound("Recording artist was missing on MusicBrainz.".into())
    })?;
    let album = val
        .get("releases")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|rel| rel.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let duration_s = val
        .get("length")
        .and_then(Value::as_u64)
        .filter(|&ms| ms > 0)
        .and_then(|ms| u32::try_from(ms / 1000).ok())
        .filter(|&s| s > 0);

    Ok(super::share_url::ResolvedExternalTrack {
        platform,
        source_url: source_url.to_string(),
        artist,
        title,
        album,
        duration_s,
        cover_url: None,
        recording_mbid: Some(mbid.to_string()),
    })
}

pub(crate) async fn fetch_release_from(
    base_url: &str,
    mbid: &str,
    platform: PlaylistPlatform,
    source_url: &str,
    enforce_mb_host: bool,
) -> Result<ExternalPlaylist, PlaylistImportError> {
    let path = format!("/ws/2/release/{mbid}?fmt=json&inc=artists+recordings");
    let val = musicbrainz_get_json(base_url, &path, enforce_mb_host).await?;
    let album_title = val
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Album")
        .to_string();
    let release_artist = join_artist_credit(&val);

    let mut tracks = Vec::new();
    if let Some(media) = val.get("media").and_then(Value::as_array) {
        for disc in media {
            if is_non_audio_medium_format(disc.get("format").and_then(Value::as_str)) {
                continue;
            }
            let Some(disc_tracks) = disc.get("tracks").and_then(Value::as_array) else {
                continue;
            };
            for item in disc_tracks {
                let recording = item.get("recording");
                if !is_audio_recording(item.pointer("/recording/video").and_then(Value::as_bool)) {
                    continue;
                }
                let title = item
                    .get("title")
                    .and_then(Value::as_str)
                    .or_else(|| recording.and_then(|r| r.get("title")).and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(title) = title else {
                    continue;
                };
                let artist = join_artist_credit(item)
                    .or_else(|| recording.and_then(join_artist_credit))
                    .or_else(|| release_artist.clone());
                let Some(artist) = artist else {
                    continue;
                };
                if tracks.len() >= MAX_PLAYLIST_TRACKS {
                    return Err(PlaylistImportError::Upstream(format!(
                        "This album has more than {MAX_PLAYLIST_TRACKS} songs. Try a smaller release."
                    )));
                }
                let duration_s = item
                    .get("length")
                    .and_then(Value::as_u64)
                    .or_else(|| recording.and_then(|r| r.get("length")).and_then(Value::as_u64))
                    .filter(|&ms| ms > 0)
                    .and_then(|ms| u32::try_from(ms / 1000).ok())
                    .filter(|&s| s > 0);
                let recording_mbid = recording
                    .and_then(|r| r.get("id"))
                    .and_then(Value::as_str)
                    .and_then(|raw| uuid::Uuid::try_parse(raw).ok())
                    .map(|u| u.hyphenated().to_string());
                tracks.push(ExternalTrack {
                    artist,
                    title: title.to_string(),
                    album: Some(album_title.clone()),
                    duration_s,
                    recording_mbid,
                });
            }
        }
    }

    if tracks.is_empty() {
        return Err(PlaylistImportError::EmptyPlaylist);
    }

    Ok(ExternalPlaylist {
        platform,
        source_url: source_url.to_string(),
        title: album_title,
        description: release_artist,
        tracks,
        truncated_note: None,
    })
}

#[cfg(test)]
pub(crate) async fn fetch_playlist_from(
    base_url: &str,
    mbid: &str,
    source_url: &str,
    pace: Pace,
) -> Result<ExternalPlaylist, PlaylistImportError> {
    fetch_playlist_from_inner(base_url, mbid, source_url, pace, false).await
}

async fn fetch_playlist_from_inner(
    base_url: &str,
    mbid: &str,
    source_url: &str,
    pace: Pace,
    enforce_lb_host: bool,
) -> Result<ExternalPlaylist, PlaylistImportError> {
    let client = ListenBrainzClient::without_redirects(base_url, None, pace)
        .map_err(|e| PlaylistImportError::Upstream(e.to_string()))?;

    let playlist = match client.playlist_full_bounded(mbid, enforce_lb_host).await {
        Ok(Some(pl)) => pl,
        Ok(None) => {
            return Err(PlaylistImportError::NotFound(
                "ListenBrainz playlist was not found or is private.".into(),
            ));
        }
        Err(RemoteError::Status {
            status: 404 | 403, ..
        }) => {
            return Err(PlaylistImportError::NotFound(
                "ListenBrainz playlist was not found or is private.".into(),
            ));
        }
        Err(e) => return Err(PlaylistImportError::Upstream(e.to_string())),
    };

    let total = playlist.tracks.len();
    let tracks: Vec<ExternalTrack> = playlist
        .tracks
        .into_iter()
        .take(MAX_PLAYLIST_TRACKS)
        .map(|t| ExternalTrack {
            artist: t.creator,
            title: t.title,
            album: t.album,
            duration_s: t.duration_s,
            recording_mbid: t.recording_mbid,
        })
        .collect();

    if tracks.is_empty() {
        return Err(PlaylistImportError::EmptyPlaylist);
    }

    let truncated_note = (total > MAX_PLAYLIST_TRACKS).then(|| TRUNCATED_500_NOTE.to_string());

    Ok(ExternalPlaylist {
        platform: PlaylistPlatform::ListenBrainz,
        source_url: source_url.to_string(),
        title: playlist
            .title
            .unwrap_or_else(|| "ListenBrainz Playlist".to_string()),
        description: playlist.description,
        tracks,
        truncated_note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::{serve, Reply};

    #[tokio::test]
    async fn a_musicbrainz_link_is_looked_up_in_the_pace_of_the_whole_server() {
        let song = r#"{"title": "Night Ferry", "artist-credit": [{"name": "Marrow Choir"}]}"#;
        let answer = |status| Reply {
            status,
            body: song.into(),
        };
        // The second link is refused at first, which is a pause of its own.
        let (base, _) = serve(vec![answer(200), answer(503), answer(200)]);
        let started = std::time::Instant::now();
        for _ in 0..2 {
            let platform = PlaylistPlatform::MusicBrainz;
            fetch_recording_from(&base, "a", platform, "b", false).await.unwrap();
        }
        assert!(started.elapsed() >= Duration::from_secs(2));
    }

    #[tokio::test]
    async fn resolves_listenbrainz_playlist_preserving_mbids_album_and_duration() {
        let fixture = r#"{
            "playlist": {
                "title": "Ambient Journeys",
                "annotation": "Long-form space ambient",
                "track": [
                    {
                        "title": "Fauna",
                        "creator": "Carbon Based Lifeforms",
                        "album": "World of Sleepers",
                        "duration": 312000,
                        "identifier": ["https://musicbrainz.org/recording/22c7fa7f-2404-4103-8267-6a98b4b1f8ee"]
                    },
                    {
                        "title": "Untitled Without Creator",
                        "identifier": []
                    },
                    {
                        "title": "Photosynthesis",
                        "creator": "Carbon Based Lifeforms",
                        "duration": 350000,
                        "identifier": ["https://musicbrainz.org/recording/7f3593da-7abc-4ae1-943e-cda2e4a00771"]
                    }
                ]
            }
        }"#;
        let (base, seen) = serve(vec![Reply {
            status: 200,
            body: fixture.into(),
        }]);

        let mbid = "48f2eb97-33e7-496c-8da1-25ead7280a81";
        let pl = fetch_playlist_from(
            &base,
            mbid,
            &format!("https://listenbrainz.org/playlist/{mbid}"),
            Pace::immediate(),
        )
        .await
        .unwrap();

        assert_eq!(seen.lock().unwrap()[0].target, format!("/1/playlist/{mbid}"));
        assert_eq!(pl.platform, PlaylistPlatform::ListenBrainz);
        assert_eq!(pl.title, "Ambient Journeys");
        assert_eq!(pl.description.as_deref(), Some("Long-form space ambient"));
        assert_eq!(pl.tracks.len(), 2);
        assert_eq!(
            pl.tracks[0],
            ExternalTrack {
                artist: "Carbon Based Lifeforms".into(),
                title: "Fauna".into(),
                album: Some("World of Sleepers".into()),
                duration_s: Some(312),
                recording_mbid: Some("22c7fa7f-2404-4103-8267-6a98b4b1f8ee".into()),
            }
        );
        assert_eq!(pl.tracks[1].duration_s, Some(350));
        assert_eq!(pl.tracks[1].album, None);
    }

    #[tokio::test]
    async fn handles_404_as_not_found() {
        let (base, _) = serve(vec![Reply {
            status: 404,
            body: r#"{"code":404,"error":"Cannot find playlist"}"#.into(),
        }]);
        let err = fetch_playlist_from(
            &base,
            "48f2eb97-33e7-496c-8da1-25ead7280a81",
            "https://listenbrainz.org/playlist/48f2eb97-33e7-496c-8da1-25ead7280a81",
            Pace::immediate(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, PlaylistImportError::NotFound(_)));
    }

    #[tokio::test]
    async fn ignores_non_recording_or_non_musicbrainz_identifiers_and_blocks_redirects() {
        use crate::test_http::serve_with_headers;

        let fixture = r#"{
            "playlist": {
                "title": "Mixed Identifiers",
                "track": [
                    {
                        "title": "Spotify Track",
                        "creator": "Some Artist",
                        "identifier": ["https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT"]
                    },
                    {
                        "title": "Release URL Not Recording",
                        "creator": "Some Artist",
                        "identifier": ["https://musicbrainz.org/release/22c7fa7f-2404-4103-8267-6a98b4b1f8ee"]
                    },
                    {
                        "title": "Second Identifier Is Valid",
                        "creator": "Some Artist",
                        "identifier": [
                            "https://open.spotify.com/track/notambid",
                            "https://musicbrainz.org/recording/22c7fa7f-2404-4103-8267-6a98b4b1f8ee"
                        ]
                    }
                ]
            }
        }"#;
        let mbid = "48f2eb97-33e7-496c-8da1-25ead7280a81";
        let (base, _) = serve(vec![Reply {
            status: 200,
            body: fixture.into(),
        }]);
        let pl = fetch_playlist_from(
            &base,
            mbid,
            &format!("https://listenbrainz.org/playlist/{mbid}"),
            Pace::immediate(),
        )
        .await
        .unwrap();
        assert_eq!(pl.tracks.len(), 3);
        assert_eq!(pl.tracks[0].recording_mbid, None);
        assert_eq!(pl.tracks[1].recording_mbid, None);
        assert_eq!(
            pl.tracks[2].recording_mbid.as_deref(),
            Some("22c7fa7f-2404-4103-8267-6a98b4b1f8ee")
        );

        let (redir_base, _) = serve_with_headers(vec![(
            Reply {
                status: 302,
                body: String::new(),
            },
            vec![("Location", "http://127.0.0.1:9999/secret".into())],
        )]);
        let err = fetch_playlist_from(
            &redir_base,
            mbid,
            &format!("https://listenbrainz.org/playlist/{mbid}"),
            Pace::immediate(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, PlaylistImportError::Upstream(_)), "{err:?}");
    }
}
