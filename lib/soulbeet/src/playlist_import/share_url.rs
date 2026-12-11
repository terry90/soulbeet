//! OS Share-Sheet URL extraction, SSRF-safe short-link expansion, and
//! multi-platform resolution for single tracks, albums, and playlists.

use std::time::Duration;

use reqwest::redirect::Policy;
use shared::playlist_import::{ExternalPlaylist, PlaylistPlatform, ShareCollectionKind};
use url::Url;

use super::{deezer, listenbrainz, spotify, youtube_music, PlaylistImportError};

const SHARE_SUPPORTED_HINT: &str =
    "Try sharing a public track, album, or playlist from Spotify, YouTube Music, Deezer, or ListenBrainz.";

/// Exact mobile short-link hosts allowed for single-hop `Location` expansion.
const SHORT_LINK_HOSTS: [&str; 3] = ["spotify.link", "link.deezer.com", "deezer.page.link"];

/// Single track metadata resolved from a shared external URL (before library lookup).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedExternalTrack {
    pub platform: PlaylistPlatform,
    pub source_url: String,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration_s: Option<u32>,
    pub cover_url: Option<String>,
    pub recording_mbid: Option<String>,
}

/// External resolution outcome for a shared URL before checking the user's library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedExternalShare {
    Track(ResolvedExternalTrack),
    Collection {
        collection_kind: ShareCollectionKind,
        playlist: ExternalPlaylist,
    },
}

/// Validated canonical music link (after any single-hop short-link expansion).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanonicalShareUrl {
    SpotifyTrack {
        id: String,
        source_url: String,
    },
    SpotifyAlbum {
        id: String,
        source_url: String,
    },
    SpotifyPlaylist {
        id: String,
        source_url: String,
    },
    YouTubeTrack {
        video_id: String,
        source_url: String,
    },
    YouTubeAlbumPlaylist {
        list_id: String,
        source_url: String,
    },
    YouTubeAlbumBrowse {
        browse_id: String,
        source_url: String,
    },
    YouTubePlaylist {
        list_id: String,
        source_url: String,
    },
    DeezerTrack {
        id: String,
        source_url: String,
    },
    DeezerAlbum {
        id: String,
        source_url: String,
    },
    DeezerPlaylist {
        id: String,
        source_url: String,
    },
    ListenBrainzPlaylist {
        mbid: String,
        source_url: String,
    },
    MusicBrainzRecording {
        mbid: String,
        platform: PlaylistPlatform,
        source_url: String,
    },
    MusicBrainzRelease {
        mbid: String,
        platform: PlaylistPlatform,
        source_url: String,
    },
}

/// Either an already-canonical link or an allowlisted mobile short link awaiting
/// single-hop expansion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedShareTarget {
    Canonical(CanonicalShareUrl),
    ShortLink(String),
}

/// Extracts the first URL (`https://...` or `http://...`) or `spotify:` URI
/// from a free-form OS share message such as `"Check out this song https://open.spotify.com/track/..."`.
pub fn extract_share_target(raw_text: &str) -> Option<String> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return None;
    }

    for token in trimmed.split_whitespace() {
        let cleaned = token.trim_matches(['"', '\'', '<', '>', '(', ')', '[', ']', '{', '}']);
        let candidate = strip_trailing_punctuation(cleaned);
        let lower = candidate.to_ascii_lowercase();
        if lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("spotify:track:")
            || lower.starts_with("spotify:album:")
            || lower.starts_with("spotify:playlist:")
        {
            return Some(candidate.to_string());
        }
    }

    // Fallback: look for an embedded `https://` or `http://` without preceding whitespace.
    for prefix in ["https://", "http://"] {
        if let Some(pos) = trimmed.find(prefix) {
            let slice = &trimmed[pos..];
            let end = slice
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
                .unwrap_or(slice.len());
            let candidate = strip_trailing_punctuation(&slice[..end]);
            if candidate.len() > prefix.len() {
                return Some(candidate.to_string());
            }
        }
    }

    None
}

fn strip_trailing_punctuation(s: &str) -> &str {
    s.trim_end_matches(['.', ',', ';', '!', ')', ']', '>', '"', '\''])
}

fn is_valid_spotify_id(id: &str) -> bool {
    (10..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_valid_youtube_video_id(id: &str) -> bool {
    (8..=20).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_valid_youtube_list_id(id: &str) -> bool {
    (8..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_valid_youtube_browse_id(id: &str) -> bool {
    id.starts_with("MPREb_")
        && (10..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_valid_deezer_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

fn is_locale_segment(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    if bytes.len() == 2 {
        return bytes.iter().all(|b| b.is_ascii_alphabetic());
    }
    if bytes.len() == 5 && bytes[2] == b'-' {
        return bytes[0].is_ascii_alphabetic()
            && bytes[1].is_ascii_alphabetic()
            && bytes[3].is_ascii_alphabetic()
            && bytes[4].is_ascii_alphabetic();
    }
    false
}

/// Validates and parses an extracted URL or `spotify:` URI into a `ParsedShareTarget`.
/// Rejects non-HTTPS URLs, credentials, custom ports, private IPs, and unknown hosts.
pub fn parse_share_target(raw: &str) -> Result<ParsedShareTarget, PlaylistImportError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PlaylistImportError::InvalidUrl(format!(
            "No link found to look up. {SHARE_SUPPORTED_HINT}"
        )));
    }

    if let Some(rest) = trimmed.strip_prefix("spotify:") {
        return parse_spotify_uri(rest).map(ParsedShareTarget::Canonical);
    }

    let url = Url::parse(trimmed).map_err(|_| {
        PlaylistImportError::InvalidUrl(format!(
            "This link does not look valid. {SHARE_SUPPORTED_HINT}"
        ))
    })?;

    validate_https_host_basics(&url)?;

    let host = url
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .ok_or_else(|| PlaylistImportError::InvalidUrl(SHARE_SUPPORTED_HINT.into()))?;

    if SHORT_LINK_HOSTS.contains(&host.as_str()) {
        if url.path().trim_matches('/').is_empty() {
            return Err(PlaylistImportError::InvalidUrl(format!(
                "This short link is incomplete. {SHARE_SUPPORTED_HINT}"
            )));
        }
        return Ok(ParsedShareTarget::ShortLink(url.into()));
    }

    parse_canonical_url(&url, &host).map(ParsedShareTarget::Canonical)
}

/// Parses a URL strictly as a canonical music link (rejecting short links, used after
/// single-hop expansion so short links can never chain).
pub fn parse_canonical_share_url(raw: &str) -> Result<CanonicalShareUrl, PlaylistImportError> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("spotify:") {
        return parse_spotify_uri(rest);
    }
    let url = Url::parse(trimmed).map_err(|_| {
        PlaylistImportError::InvalidUrl(format!(
            "This link could not be recognized. {SHARE_SUPPORTED_HINT}"
        ))
    })?;
    validate_https_host_basics(&url)?;
    let host = url
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .ok_or_else(|| PlaylistImportError::InvalidUrl(SHARE_SUPPORTED_HINT.into()))?;
    parse_canonical_url(&url, &host)
}

fn validate_https_host_basics(url: &Url) -> Result<(), PlaylistImportError> {
    if url.scheme() != "https" {
        return Err(PlaylistImportError::InvalidUrl(format!(
            "Only secure https:// links are supported. {SHARE_SUPPORTED_HINT}"
        )));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(PlaylistImportError::InvalidUrl(
            "Links containing credentials are not supported.".into(),
        ));
    }
    if url.port().is_some() {
        return Err(PlaylistImportError::InvalidUrl(
            "Links with custom ports are not supported.".into(),
        ));
    }
    Ok(())
}

fn parse_spotify_uri(rest: &str) -> Result<CanonicalShareUrl, PlaylistImportError> {
    let mut parts = rest.split(':');
    let kind = parts.next().unwrap_or("");
    let id = parts.next().unwrap_or("").trim();
    if parts.next().is_some() || !is_valid_spotify_id(id) {
        return Err(PlaylistImportError::InvalidUrl(format!(
            "This Spotify link is not supported. {SHARE_SUPPORTED_HINT}"
        )));
    }
    match kind {
        "track" => Ok(CanonicalShareUrl::SpotifyTrack {
            id: id.to_string(),
            source_url: format!("https://open.spotify.com/track/{id}"),
        }),
        "album" => Ok(CanonicalShareUrl::SpotifyAlbum {
            id: id.to_string(),
            source_url: format!("https://open.spotify.com/album/{id}"),
        }),
        "playlist" => Ok(CanonicalShareUrl::SpotifyPlaylist {
            id: id.to_string(),
            source_url: format!("https://open.spotify.com/playlist/{id}"),
        }),
        _ => Err(PlaylistImportError::InvalidUrl(format!(
            "This Spotify link is not supported. {SHARE_SUPPORTED_HINT}"
        ))),
    }
}

fn parse_canonical_url(url: &Url, host: &str) -> Result<CanonicalShareUrl, PlaylistImportError> {
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();

    match host {
        "open.spotify.com" => parse_spotify_url(&segments),
        "music.youtube.com" | "youtube.com" | "www.youtube.com" | "m.youtube.com" => {
            parse_youtube_url(url, host, &segments)
        }
        "youtu.be" => parse_youtu_be_url(&segments),
        "deezer.com" | "www.deezer.com" => parse_deezer_url(&segments),
        "listenbrainz.org" => parse_listenbrainz_url(&segments),
        "musicbrainz.org" => parse_musicbrainz_url(&segments),
        _ => Err(PlaylistImportError::InvalidUrl(format!(
            "This link is from an unsupported site. {SHARE_SUPPORTED_HINT}"
        ))),
    }
}

fn parse_spotify_url(segments: &[&str]) -> Result<CanonicalShareUrl, PlaylistImportError> {
    let stripped = match segments {
        [locale, rest @ ..] if locale.starts_with("intl-") => rest,
        other => other,
    };
    let stripped = match stripped {
        ["embed", rest @ ..] => rest,
        other => other,
    };
    match stripped {
        ["track", id] if is_valid_spotify_id(id) => Ok(CanonicalShareUrl::SpotifyTrack {
            id: (*id).to_string(),
            source_url: format!("https://open.spotify.com/track/{id}"),
        }),
        ["album", id] if is_valid_spotify_id(id) => Ok(CanonicalShareUrl::SpotifyAlbum {
            id: (*id).to_string(),
            source_url: format!("https://open.spotify.com/album/{id}"),
        }),
        ["playlist", id] if is_valid_spotify_id(id) => Ok(CanonicalShareUrl::SpotifyPlaylist {
            id: (*id).to_string(),
            source_url: format!("https://open.spotify.com/playlist/{id}"),
        }),
        _ => Err(PlaylistImportError::InvalidUrl(format!(
            "This Spotify link is not a track, album, or playlist. {SHARE_SUPPORTED_HINT}"
        ))),
    }
}

fn parse_youtu_be_url(segments: &[&str]) -> Result<CanonicalShareUrl, PlaylistImportError> {
    match segments {
        [id] if is_valid_youtube_video_id(id) => Ok(CanonicalShareUrl::YouTubeTrack {
            video_id: (*id).to_string(),
            source_url: format!("https://music.youtube.com/watch?v={id}"),
        }),
        _ => Err(PlaylistImportError::InvalidUrl(format!(
            "This YouTube link could not be recognized. {SHARE_SUPPORTED_HINT}"
        ))),
    }
}

fn parse_youtube_url(
    url: &Url,
    host: &str,
    segments: &[&str],
) -> Result<CanonicalShareUrl, PlaylistImportError> {
    let canonical_host = if host == "music.youtube.com" {
        "music.youtube.com"
    } else {
        "www.youtube.com"
    };

    // `/browse/MPREb_...` is a YouTube Music album page.
    if let ["browse", browse_id] = segments {
        if is_valid_youtube_browse_id(browse_id) {
            return Ok(CanonicalShareUrl::YouTubeAlbumBrowse {
                browse_id: (*browse_id).to_string(),
                source_url: format!("https://music.youtube.com/browse/{browse_id}"),
            });
        }
    }

    let video_id = url
        .query_pairs()
        .find(|(k, _)| k == "v")
        .map(|(_, v)| v.into_owned());
    let list_id = url
        .query_pairs()
        .find(|(k, _)| k == "list")
        .map(|(_, v)| v.into_owned());

    // `/playlist?list=...` is an explicit playlist or album (`OLAK5uy_...`).
    if segments == ["playlist"] {
        if let Some(id) = list_id.as_deref().filter(|id| is_valid_youtube_list_id(id)) {
            if id.starts_with("OLAK5uy_") {
                return Ok(CanonicalShareUrl::YouTubeAlbumPlaylist {
                    source_url: format!("https://{canonical_host}/playlist?list={id}"),
                    list_id: id.to_string(),
                });
            }
            return Ok(CanonicalShareUrl::YouTubePlaylist {
                source_url: format!("https://{canonical_host}/playlist?list={id}"),
                list_id: id.to_string(),
            });
        }
    }

    // `/watch?v=...` resolves as a single track (YouTube Music shares single songs with `?v=...`).
    if let Some(id) = video_id.filter(|id| is_valid_youtube_video_id(id)) {
        return Ok(CanonicalShareUrl::YouTubeTrack {
            source_url: format!("https://{canonical_host}/watch?v={id}"),
            video_id: id,
        });
    }

    // Fallback when `?list=...` appears on another path without `v=`.
    if let Some(id) = list_id.filter(|id| is_valid_youtube_list_id(id)) {
        if id.starts_with("OLAK5uy_") {
            return Ok(CanonicalShareUrl::YouTubeAlbumPlaylist {
                source_url: format!("https://{canonical_host}/playlist?list={id}"),
                list_id: id,
            });
        }
        return Ok(CanonicalShareUrl::YouTubePlaylist {
            source_url: format!("https://{canonical_host}/playlist?list={id}"),
            list_id: id,
        });
    }

    Err(PlaylistImportError::InvalidUrl(format!(
        "This YouTube link is not a track, album, or playlist. {SHARE_SUPPORTED_HINT}"
    )))
}

fn parse_deezer_url(segments: &[&str]) -> Result<CanonicalShareUrl, PlaylistImportError> {
    let stripped = match segments {
        [locale, rest @ ..] if is_locale_segment(locale) => rest,
        other => other,
    };
    match stripped {
        ["track", id] if is_valid_deezer_id(id) => Ok(CanonicalShareUrl::DeezerTrack {
            id: (*id).to_string(),
            source_url: format!("https://www.deezer.com/track/{id}"),
        }),
        ["album", id] if is_valid_deezer_id(id) => Ok(CanonicalShareUrl::DeezerAlbum {
            id: (*id).to_string(),
            source_url: format!("https://www.deezer.com/album/{id}"),
        }),
        ["playlist", id] if is_valid_deezer_id(id) => Ok(CanonicalShareUrl::DeezerPlaylist {
            id: (*id).to_string(),
            source_url: format!("https://www.deezer.com/playlist/{id}"),
        }),
        _ => Err(PlaylistImportError::InvalidUrl(format!(
            "This Deezer link is not a track, album, or playlist. {SHARE_SUPPORTED_HINT}"
        ))),
    }
}

fn parse_listenbrainz_url(segments: &[&str]) -> Result<CanonicalShareUrl, PlaylistImportError> {
    match segments {
        ["playlist", raw] => {
            let uuid = uuid::Uuid::try_parse(raw).map_err(|_| {
                PlaylistImportError::InvalidUrl(format!(
                    "This ListenBrainz playlist link is not valid. {SHARE_SUPPORTED_HINT}"
                ))
            })?;
            let mbid = uuid.hyphenated().to_string();
            Ok(CanonicalShareUrl::ListenBrainzPlaylist {
                source_url: format!("https://listenbrainz.org/playlist/{mbid}"),
                mbid,
            })
        }
        ["recording", raw] => {
            let uuid = uuid::Uuid::try_parse(raw).map_err(|_| {
                PlaylistImportError::InvalidUrl(format!(
                    "This ListenBrainz recording link is not valid. {SHARE_SUPPORTED_HINT}"
                ))
            })?;
            let mbid = uuid.hyphenated().to_string();
            Ok(CanonicalShareUrl::MusicBrainzRecording {
                platform: PlaylistPlatform::ListenBrainz,
                source_url: format!("https://listenbrainz.org/recording/{mbid}"),
                mbid,
            })
        }
        ["release", raw] => {
            let uuid = uuid::Uuid::try_parse(raw).map_err(|_| {
                PlaylistImportError::InvalidUrl(format!(
                    "This ListenBrainz release link is not valid. {SHARE_SUPPORTED_HINT}"
                ))
            })?;
            let mbid = uuid.hyphenated().to_string();
            Ok(CanonicalShareUrl::MusicBrainzRelease {
                platform: PlaylistPlatform::ListenBrainz,
                source_url: format!("https://listenbrainz.org/release/{mbid}"),
                mbid,
            })
        }
        _ => Err(PlaylistImportError::InvalidUrl(format!(
            "This ListenBrainz link is not supported. {SHARE_SUPPORTED_HINT}"
        ))),
    }
}

fn parse_musicbrainz_url(segments: &[&str]) -> Result<CanonicalShareUrl, PlaylistImportError> {
    match segments {
        ["recording", raw] => {
            let uuid = uuid::Uuid::try_parse(raw).map_err(|_| {
                PlaylistImportError::InvalidUrl(format!(
                    "This MusicBrainz recording link is not valid. {SHARE_SUPPORTED_HINT}"
                ))
            })?;
            let mbid = uuid.hyphenated().to_string();
            Ok(CanonicalShareUrl::MusicBrainzRecording {
                platform: PlaylistPlatform::MusicBrainz,
                source_url: format!("https://musicbrainz.org/recording/{mbid}"),
                mbid,
            })
        }
        ["release", raw] => {
            let uuid = uuid::Uuid::try_parse(raw).map_err(|_| {
                PlaylistImportError::InvalidUrl(format!(
                    "This MusicBrainz release link is not valid. {SHARE_SUPPORTED_HINT}"
                ))
            })?;
            let mbid = uuid.hyphenated().to_string();
            Ok(CanonicalShareUrl::MusicBrainzRelease {
                platform: PlaylistPlatform::MusicBrainz,
                source_url: format!("https://musicbrainz.org/release/{mbid}"),
                mbid,
            })
        }
        _ => Err(PlaylistImportError::InvalidUrl(format!(
            "This MusicBrainz link is not supported. {SHARE_SUPPORTED_HINT}"
        ))),
    }
}

/// Expands a validated allowlisted short link with a single non-redirecting HTTP request,
/// requiring the `Location` header to be an exact canonical HTTPS music URL.
pub(crate) async fn expand_short_link(
    short_url: &str,
) -> Result<CanonicalShareUrl, PlaylistImportError> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .redirect(Policy::none())
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()
        .map_err(|e| PlaylistImportError::Upstream(format!("HTTP client error: {e}")))?;

    let resp = client.get(short_url).send().await.map_err(|e| {
        PlaylistImportError::Upstream(format!("Could not expand this short link: {e}"))
    })?;

    if !resp.status().is_redirection() {
        return Err(PlaylistImportError::InvalidUrl(format!(
            "Could not follow this short link. {SHARE_SUPPORTED_HINT}"
        )));
    }

    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PlaylistImportError::InvalidUrl(format!(
                "This short link did not point to a supported destination. {SHARE_SUPPORTED_HINT}"
            ))
        })?;

    parse_canonical_share_url(location)
}

/// Extracts, validates, optionally expands (single-hop), and resolves a shared text
/// or URL into either a single track or a playlist/album collection.
pub async fn resolve_share_text(
    raw_text: &str,
) -> Result<ResolvedExternalShare, PlaylistImportError> {
    let target_str = extract_share_target(raw_text).ok_or_else(|| {
        PlaylistImportError::InvalidUrl(format!(
            "Could not find a supported music link in that share. {SHARE_SUPPORTED_HINT}"
        ))
    })?;

    let canonical = match parse_share_target(&target_str)? {
        ParsedShareTarget::Canonical(c) => c,
        ParsedShareTarget::ShortLink(short_url) => expand_short_link(&short_url).await?,
    };

    resolve_canonical_share(canonical).await
}

async fn resolve_canonical_share(
    canonical: CanonicalShareUrl,
) -> Result<ResolvedExternalShare, PlaylistImportError> {
    match canonical {
        CanonicalShareUrl::SpotifyTrack { id, source_url } => {
            Ok(ResolvedExternalShare::Track(spotify::fetch_track(&id, &source_url).await?))
        }
        CanonicalShareUrl::SpotifyAlbum { id, source_url } => Ok(ResolvedExternalShare::Collection {
            collection_kind: ShareCollectionKind::Album,
            playlist: spotify::fetch_album(&id, &source_url).await?,
        }),
        CanonicalShareUrl::SpotifyPlaylist { id, source_url } => {
            Ok(ResolvedExternalShare::Collection {
                collection_kind: ShareCollectionKind::Playlist,
                playlist: spotify::fetch_playlist(&id, &source_url).await?,
            })
        }
        CanonicalShareUrl::YouTubeTrack {
            video_id,
            source_url,
        } => Ok(ResolvedExternalShare::Track(
            youtube_music::fetch_track(&video_id, &source_url).await?,
        )),
        CanonicalShareUrl::YouTubeAlbumPlaylist {
            list_id,
            source_url,
        } => Ok(ResolvedExternalShare::Collection {
            collection_kind: ShareCollectionKind::Album,
            playlist: youtube_music::fetch_playlist(&list_id, &source_url).await?,
        }),
        CanonicalShareUrl::YouTubeAlbumBrowse {
            browse_id,
            source_url,
        } => Ok(ResolvedExternalShare::Collection {
            collection_kind: ShareCollectionKind::Album,
            playlist: youtube_music::fetch_album(&browse_id, &source_url).await?,
        }),
        CanonicalShareUrl::YouTubePlaylist {
            list_id,
            source_url,
        } => Ok(ResolvedExternalShare::Collection {
            collection_kind: ShareCollectionKind::Playlist,
            playlist: youtube_music::fetch_playlist(&list_id, &source_url).await?,
        }),
        CanonicalShareUrl::DeezerTrack { id, source_url } => {
            Ok(ResolvedExternalShare::Track(deezer::fetch_track(&id, &source_url).await?))
        }
        CanonicalShareUrl::DeezerAlbum { id, source_url } => Ok(ResolvedExternalShare::Collection {
            collection_kind: ShareCollectionKind::Album,
            playlist: deezer::fetch_album(&id, &source_url).await?,
        }),
        CanonicalShareUrl::DeezerPlaylist { id, source_url } => {
            Ok(ResolvedExternalShare::Collection {
                collection_kind: ShareCollectionKind::Playlist,
                playlist: deezer::fetch_playlist(&id, &source_url).await?,
            })
        }
        CanonicalShareUrl::ListenBrainzPlaylist { mbid, source_url } => {
            Ok(ResolvedExternalShare::Collection {
                collection_kind: ShareCollectionKind::Playlist,
                playlist: listenbrainz::fetch_playlist(&mbid, &source_url).await?,
            })
        }
        CanonicalShareUrl::MusicBrainzRecording {
            mbid,
            platform,
            source_url,
        } => Ok(ResolvedExternalShare::Track(
            listenbrainz::fetch_recording(&mbid, platform, &source_url).await?,
        )),
        CanonicalShareUrl::MusicBrainzRelease {
            mbid,
            platform,
            source_url,
        } => Ok(ResolvedExternalShare::Collection {
            collection_kind: ShareCollectionKind::Album,
            playlist: listenbrainz::fetch_release(&mbid, platform, &source_url).await?,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::{serve, serve_with_headers, Reply};

    #[test]
    fn extracts_urls_and_uris_from_free_form_share_messages() {
        assert_eq!(
            extract_share_target(
                "Check out Digital Love by Daft Punk! https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc."
            )
            .as_deref(),
            Some("https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc")
        );
        assert_eq!(
            extract_share_target("spotify:track:4cOdK2wGLETKBW3PvgPWqT").as_deref(),
            Some("spotify:track:4cOdK2wGLETKBW3PvgPWqT")
        );
        assert_eq!(
            extract_share_target("Look (https://youtu.be/dQw4w9WgXcQ)!").as_deref(),
            Some("https://youtu.be/dQw4w9WgXcQ")
        );
        assert_eq!(extract_share_target("just plain text without a link"), None);
    }

    #[test]
    fn classifies_canonical_tracks_albums_playlists_and_short_links() {
        // Spotify
        assert_eq!(
            parse_share_target("https://open.spotify.com/intl-fr/track/4cOdK2wGLETKBW3PvgPWqT?si=1").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::SpotifyTrack {
                id: "4cOdK2wGLETKBW3PvgPWqT".into(),
                source_url: "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT".into(),
            })
        );
        assert_eq!(
            parse_share_target("https://open.spotify.com/album/2noRn2Aes5aoNVsU6iWThc").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::SpotifyAlbum {
                id: "2noRn2Aes5aoNVsU6iWThc".into(),
                source_url: "https://open.spotify.com/album/2noRn2Aes5aoNVsU6iWThc".into(),
            })
        );
        assert!(matches!(
            parse_share_target("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::SpotifyPlaylist { .. })
        ));

        // YouTube Music & youtu.be
        assert_eq!(
            parse_share_target("https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=xyz").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::YouTubeTrack {
                video_id: "dQw4w9WgXcQ".into(),
                source_url: "https://music.youtube.com/watch?v=dQw4w9WgXcQ".into(),
            })
        );
        assert_eq!(
            parse_share_target("https://youtu.be/dQw4w9WgXcQ").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::YouTubeTrack {
                video_id: "dQw4w9WgXcQ".into(),
                source_url: "https://music.youtube.com/watch?v=dQw4w9WgXcQ".into(),
            })
        );
        assert!(matches!(
            parse_share_target("https://music.youtube.com/playlist?list=OLAK5uy_n0123456789").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::YouTubeAlbumPlaylist { .. })
        ));
        assert!(matches!(
            parse_share_target("https://music.youtube.com/browse/MPREb_abc1234567").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::YouTubeAlbumBrowse { .. })
        ));
        assert!(matches!(
            parse_share_target("https://music.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOi").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::YouTubePlaylist { .. })
        ));

        // Deezer
        assert_eq!(
            parse_share_target("https://www.deezer.com/en/track/3135556").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::DeezerTrack {
                id: "3135556".into(),
                source_url: "https://www.deezer.com/track/3135556".into(),
            })
        );
        assert_eq!(
            parse_share_target("https://deezer.com/album/302127").unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::DeezerAlbum {
                id: "302127".into(),
                source_url: "https://www.deezer.com/album/302127".into(),
            })
        );

        // ListenBrainz & MusicBrainz
        let mbid = "22c7fa7f-2404-4103-8267-6a98b4b1f8ee";
        assert!(matches!(
            parse_share_target(&format!("https://listenbrainz.org/recording/{mbid}")).unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::MusicBrainzRecording {
                platform: PlaylistPlatform::ListenBrainz,
                ..
            })
        ));
        assert!(matches!(
            parse_share_target(&format!("https://musicbrainz.org/release/{mbid}")).unwrap(),
            ParsedShareTarget::Canonical(CanonicalShareUrl::MusicBrainzRelease {
                platform: PlaylistPlatform::MusicBrainz,
                ..
            })
        ));

        // Allowlisted mobile short links
        for short in [
            "https://spotify.link/abc123XYZ",
            "https://link.deezer.com/s/30xyz",
            "https://deezer.page.link/abc123",
        ] {
            assert!(
                matches!(parse_share_target(short).unwrap(), ParsedShareTarget::ShortLink(_)),
                "{short}"
            );
        }
    }

    #[test]
    fn rejects_ssrf_and_non_allowlisted_hosts() {
        for bad in [
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://127.0.0.1/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://localhost/track/4cOdK2wGLETKBW3PvgPWqT",
            "http://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://open.spotify.com:8443/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://user:pass@open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://evil.open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://open.spotify.com.evil.com/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://bit.ly/something",
            "https://t.co/something",
            "https://example.com/news/article",
            "https://spotify.link/",
        ] {
            assert!(
                matches!(parse_share_target(bad), Err(PlaylistImportError::InvalidUrl(_))),
                "expected InvalidUrl for {bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn short_link_expansion_validates_single_hop_location_and_blocks_evil_redirects() {
        let (base, _) = serve_with_headers(vec![
            (
                Reply {
                    status: 302,
                    body: String::new(),
                },
                vec![(
                    "Location",
                    "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=ok".into(),
                )],
            ),
            (
                Reply {
                    status: 302,
                    body: String::new(),
                },
                vec![("Location", "http://169.254.169.254/latest/meta-data/".into())],
            ),
            (
                Reply {
                    status: 302,
                    body: String::new(),
                },
                vec![("Location", "https://spotify.link/chained-hop".into())],
            ),
            (
                Reply {
                    status: 200,
                    body: "not a redirect".into(),
                },
                vec![],
            ),
        ]);

        // Valid single-hop redirect to canonical host succeeds.
        let resolved = expand_short_link(&format!("{base}/ok")).await.unwrap();
        assert_eq!(
            resolved,
            CanonicalShareUrl::SpotifyTrack {
                id: "4cOdK2wGLETKBW3PvgPWqT".into(),
                source_url: "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT".into(),
            }
        );

        // Redirect to AWS metadata IP is refused.
        assert!(matches!(
            expand_short_link(&format!("{base}/ssrf")).await,
            Err(PlaylistImportError::InvalidUrl(_))
        ));

        // Chained redirect to another short link is refused (single-hop only).
        assert!(matches!(
            expand_short_link(&format!("{base}/chain")).await,
            Err(PlaylistImportError::InvalidUrl(_))
        ));

        // Non-redirect response is refused.
        assert!(matches!(
            expand_short_link(&format!("{base}/not-redir")).await,
            Err(PlaylistImportError::InvalidUrl(_))
        ));
    }

    #[tokio::test]
    async fn resolves_single_track_and_album_fixtures_across_platforms() {
        // Spotify track + album
        let sp_track_payload = serde_json::json!({
            "props": { "pageProps": { "state": { "data": { "entity": {
                "name": "Digital Love",
                "artists": [{"name": "Daft Punk"}],
                "duration": 298000,
                "visualIdentity": { "image": [{ "url": "https://i.scdn.co/image/abc" }] }
            }}}}}
        });
        let sp_track_html = format!(
            "<html><script id=\"__NEXT_DATA__\">{sp_track_payload}</script></html>"
        );
        let sp_album_payload = serde_json::json!({
            "props": { "pageProps": { "state": { "data": { "entity": {
                "name": "Discovery",
                "subtitle": "Daft Punk",
                "trackList": [
                    { "title": "One More Time", "subtitle": "Daft Punk", "duration": 320000 },
                    { "title": "Aerodynamic", "subtitle": "Daft Punk", "duration": 207000 }
                ]
            }}}}}
        });
        let sp_album_html = format!(
            "<html><script id=\"__NEXT_DATA__\">{sp_album_payload}</script></html>"
        );
        let (sp_base, _) = serve(vec![
            Reply { status: 200, body: sp_track_html },
            Reply { status: 200, body: sp_album_html },
        ]);
        let sp_track = spotify::fetch_track_from(
            &sp_base,
            "4cOdK2wGLETKBW3PvgPWqT",
            "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT",
            false,
        )
        .await
        .unwrap();
        assert_eq!(sp_track.artist, "Daft Punk");
        assert_eq!(sp_track.title, "Digital Love");
        assert_eq!(sp_track.duration_s, Some(298));
        assert_eq!(sp_track.cover_url.as_deref(), Some("https://i.scdn.co/image/abc"));

        let sp_album = spotify::fetch_album_from(
            &sp_base,
            "2noRn2Aes5aoNVsU6iWThc",
            "https://open.spotify.com/album/2noRn2Aes5aoNVsU6iWThc",
            false,
        )
        .await
        .unwrap();
        assert_eq!(sp_album.title, "Discovery");
        assert_eq!(sp_album.tracks.len(), 2);
        assert_eq!(sp_album.tracks[0].album.as_deref(), Some("Discovery"));

        // Deezer track + album
        let dz_track_json = serde_json::json!({
            "title": "Harder, Better, Faster, Stronger",
            "duration": 224,
            "artist": { "name": "Daft Punk" },
            "album": { "title": "Discovery", "cover_big": "https://cdn-images.dzcdn.net/cover.jpg" }
        });
        let dz_album_json = serde_json::json!({
            "title": "Discovery",
            "artist": { "name": "Daft Punk" },
            "tracks": { "data": [
                { "title": "One More Time", "duration": 320, "artist": { "name": "Daft Punk" } }
            ]}
        });
        let (dz_base, _) = serve(vec![
            Reply { status: 200, body: dz_track_json.to_string() },
            Reply { status: 200, body: dz_album_json.to_string() },
        ]);
        let dz_track = deezer::fetch_track_from(
            &dz_base,
            "3135556",
            "https://www.deezer.com/track/3135556",
            false,
        )
        .await
        .unwrap();
        assert_eq!(dz_track.artist, "Daft Punk");
        assert_eq!(dz_track.album.as_deref(), Some("Discovery"));
        assert_eq!(dz_track.cover_url.as_deref(), Some("https://cdn-images.dzcdn.net/cover.jpg"));

        let dz_album = deezer::fetch_album_from(
            &dz_base,
            "302127",
            "https://www.deezer.com/album/302127",
            false,
        )
        .await
        .unwrap();
        assert_eq!(dz_album.tracks.len(), 1);

        // YouTube Music track (strips " - Topic")
        let ytm_player_json = serde_json::json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": {
                "title": "Time (You and I)",
                "author": "Khruangbin - Topic",
                "lengthSeconds": "342",
                "thumbnail": { "thumbnails": [{ "url": "https://lh3.googleusercontent.com/art" }] }
            }
        });
        let (ytm_base, _) = serve(vec![Reply {
            status: 200,
            body: ytm_player_json.to_string(),
        }]);
        let ytm_track = youtube_music::fetch_track_from(
            &ytm_base,
            "dQw4w9WgXcQ",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
            false,
        )
        .await
        .unwrap();
        assert_eq!(ytm_track.artist, "Khruangbin");
        assert_eq!(ytm_track.title, "Time (You and I)");
        assert_eq!(ytm_track.duration_s, Some(342));

        // MusicBrainz recording
        let mb_rec_json = serde_json::json!({
            "title": "Fauna",
            "length": 312000,
            "artist-credit": [{ "name": "Carbon Based Lifeforms" }],
            "releases": [{ "title": "World of Sleepers" }]
        });
        let (mb_base, _) = serve(vec![Reply {
            status: 200,
            body: mb_rec_json.to_string(),
        }]);
        let mbid = "22c7fa7f-2404-4103-8267-6a98b4b1f8ee";
        let mb_track = listenbrainz::fetch_recording_from(
            &mb_base,
            mbid,
            PlaylistPlatform::MusicBrainz,
            &format!("https://musicbrainz.org/recording/{mbid}"),
            false,
        )
        .await
        .unwrap();
        assert_eq!(mb_track.artist, "Carbon Based Lifeforms");
        assert_eq!(mb_track.album.as_deref(), Some("World of Sleepers"));
        assert_eq!(mb_track.recording_mbid.as_deref(), Some(mbid));
    }
}
