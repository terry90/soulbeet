use std::sync::Arc;

use reqwest::{Client, IntoUrl, RequestBuilder};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tokio::sync::RwLock;
use url::Url;

use crate::error::{CoreError, CoreResult};
use crate::models::{AudioQualityProfile, NavidromeCredentials, SoulbeetAuth};

/// Pure OpenSubsonic HTTP client for Navidrome sync, streaming URLs, cover art, and curation.
#[derive(Debug, Clone)]
pub struct SubsonicClient {
    http: Client,
    creds: NavidromeCredentials,
    session_auth: Option<Arc<RwLock<Option<SoulbeetAuth>>>>,
    soulbeet_base_url: Option<Url>,
}

impl SubsonicClient {
    pub fn new(http: Client, creds: NavidromeCredentials) -> Self {
        Self {
            http,
            creds,
            session_auth: None,
            soulbeet_base_url: None,
        }
    }

    /// Lets requests use the Soulbeet session when the Subsonic token is empty.
    ///
    /// Single sign-on users have no Navidrome password, so the bootstrap gives them an empty
    /// token and salt. The Soulbeet Navidrome proxy then authenticates them by their Soulbeet
    /// session. The session is attached only when the Navidrome base URL uses HTTP(S), has the
    /// same origin as the Soulbeet server, and lives under `<soulbeet_base_path>/api/navidrome-proxy`.
    pub fn with_session_auth(
        mut self,
        auth: Arc<RwLock<Option<SoulbeetAuth>>>,
        soulbeet_base_url: Option<&str>,
    ) -> Self {
        if let (Ok(creds_url), Some(Ok(base_url))) = (
            Url::parse(self.creds.base_url.trim()),
            soulbeet_base_url.map(|o| Url::parse(o.trim())),
        ) {
            if is_soulbeet_proxy_url(&creds_url, &base_url) {
                self.session_auth = Some(auth);
                self.soulbeet_base_url = Some(base_url);
            }
        }
        self
    }

    pub fn credentials(&self) -> &NavidromeCredentials {
        &self.creds
    }

    fn has_subsonic_token(&self) -> bool {
        !self.creds.subsonic_token.trim().is_empty() && !self.creds.subsonic_salt.trim().is_empty()
    }

    /// Returns the Soulbeet session header (name, value) for a specific target URL.
    /// Returns `None` when a Subsonic token authenticates the request or when `target` is not
    /// under `<soulbeet_base_path>/api/navidrome-proxy` on the Soulbeet HTTP(S) origin.
    pub async fn session_header_for_url(&self, target: &Url) -> Option<(&'static str, String)> {
        if self.has_subsonic_token() {
            return None;
        }
        let soulbeet_base = self.soulbeet_base_url.as_ref()?;
        if !is_soulbeet_proxy_url(target, soulbeet_base) {
            return None;
        }
        let auth = self.session_auth.as_ref()?;
        let guard = auth.read().await;
        guard.as_ref().map(SoulbeetAuth::header_name_and_value)
    }

    /// Returns the Soulbeet session header (name, value) to send with requests to the URLs this
    /// client builds. Returns `None` when the Subsonic token authenticates the request.
    pub async fn session_header(&self) -> Option<(&'static str, String)> {
        if self.has_subsonic_token() {
            return None;
        }
        let creds_url = Url::parse(self.creds.base_url.trim()).ok()?;
        self.session_header_for_url(&creds_url).await
    }

    /// Starts a GET request and adds the Soulbeet session header only when the target URL itself
    /// targets `<soulbeet_base_path>/api/navidrome-proxy` and no Subsonic token is present.
    pub(crate) async fn authorized_get(&self, url: impl IntoUrl) -> CoreResult<RequestBuilder> {
        let parsed = url.into_url()?;
        let req = self.http.get(parsed.clone());
        Ok(match self.session_header_for_url(&parsed).await {
            Some((name, value)) => req.header(name, value),
            None => req,
        })
    }

    fn endpoint_url(&self, endpoint: &str, extra: &[(&str, String)]) -> CoreResult<Url> {
        let base = format!(
            "{}/rest/{}",
            self.creds.normalized_base_url(),
            endpoint.trim_start_matches('/')
        );
        let mut url = Url::parse(&base)?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("u", &self.creds.username);
            q.append_pair("t", &self.creds.subsonic_token);
            q.append_pair("s", &self.creds.subsonic_salt);
            q.append_pair("v", &self.creds.api_version);
            q.append_pair("c", &self.creds.client_name);
            q.append_pair("f", "json");
            for (k, v) in extra {
                q.append_pair(k, v);
            }
        }
        Ok(url)
    }

    /// Profile-aware playback stream URL (`FLAC Direct` vs `Opus 160 kbps` transcode).
    pub fn stream_url(&self, song_id: &str, profile: &AudioQualityProfile) -> CoreResult<String> {
        let mut params = vec![("id", song_id.to_string())];
        match profile {
            AudioQualityProfile::LosslessFlac => {
                params.push(("format", "raw".to_string()));
            }
            AudioQualityProfile::CellularOpus160 => {
                params.push(("format", "opus".to_string()));
                params.push(("maxBitRate", "160".to_string()));
            }
            AudioQualityProfile::CustomTranscode {
                format,
                max_bit_rate,
            } => {
                params.push(("format", format.clone()));
                params.push(("maxBitRate", max_bit_rate.to_string()));
            }
        }
        Ok(self.endpoint_url("stream", &params)?.to_string())
    }

    /// Profile-aware download URL: raw file endpoint for lossless, transcoded stream for Opus.
    pub fn download_url(&self, song_id: &str, profile: &AudioQualityProfile) -> CoreResult<String> {
        match profile {
            // An omitted format lets Navidrome apply the player's download transcode.
            AudioQualityProfile::LosslessFlac => Ok(self
                .endpoint_url(
                    "download",
                    &[("id", song_id.to_string()), ("format", "raw".into())],
                )?
                .to_string()),
            AudioQualityProfile::CellularOpus160 | AudioQualityProfile::CustomTranscode { .. } => {
                self.stream_url(song_id, profile)
            }
        }
    }

    pub fn cover_art_url(&self, cover_art_id: &str, size: Option<u32>) -> CoreResult<String> {
        let mut params = vec![("id", cover_art_id.to_string())];
        if let Some(sz) = size {
            params.push(("size", sz.to_string()));
        }
        Ok(self.endpoint_url("getCoverArt", &params)?.to_string())
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        extra: &[(&str, String)],
    ) -> CoreResult<T> {
        let url = self.endpoint_url(endpoint, extra)?;
        let resp = self.authorized_get(url).await?.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        let envelope: SubsonicEnvelope<T> = resp.json().await?;
        let inner = envelope.subsonic_response;
        if inner.status != "ok" {
            let err = inner.error.unwrap_or(SubsonicErrorPayload {
                code: 0,
                message: "unknown subsonic error".to_string(),
            });
            return Err(CoreError::Subsonic {
                code: err.code,
                message: err.message,
            });
        }
        Ok(inner.body)
    }

    pub async fn get_artists(&self) -> CoreResult<Vec<SubsonicArtist>> {
        let payload: ArtistsPayload = self.get_json("getArtists", &[]).await?;
        let mut out = Vec::new();
        if let Some(artists) = payload.artists {
            for idx in artists.index {
                out.extend(idx.artist);
            }
        }
        Ok(out)
    }

    pub async fn get_album_list2(
        &self,
        list_type: &str,
        size: usize,
        offset: usize,
    ) -> CoreResult<Vec<SubsonicAlbumSummary>> {
        let payload: AlbumList2Payload = self
            .get_json(
                "getAlbumList2",
                &[
                    ("type", list_type.to_string()),
                    ("size", size.to_string()),
                    ("offset", offset.to_string()),
                ],
            )
            .await?;
        Ok(payload.album_list2.map(|l| l.album).unwrap_or_default())
    }

    pub async fn get_album(&self, album_id: &str) -> CoreResult<SubsonicAlbumDetail> {
        let payload: AlbumDetailPayload = self
            .get_json("getAlbum", &[("id", album_id.to_string())])
            .await?;
        payload.album.ok_or_else(|| CoreError::Subsonic {
            code: 70,
            message: format!("album {album_id} not found"),
        })
    }

    pub async fn get_song(&self, song_id: &str) -> CoreResult<SubsonicSong> {
        let payload: SongDetailPayload = self
            .get_json("getSong", &[("id", song_id.to_string())])
            .await?;
        payload.song.ok_or_else(|| CoreError::Subsonic {
            code: 70,
            message: format!("song {song_id} not found"),
        })
    }

    pub async fn get_playlists(&self) -> CoreResult<Vec<SubsonicPlaylistSummary>> {
        let payload: PlaylistsPayload = self.get_json("getPlaylists", &[]).await?;
        Ok(payload.playlists.map(|p| p.playlist).unwrap_or_default())
    }

    pub async fn get_playlist(&self, playlist_id: &str) -> CoreResult<SubsonicPlaylistDetail> {
        let payload: PlaylistDetailPayload = self
            .get_json("getPlaylist", &[("id", playlist_id.to_string())])
            .await?;
        payload.playlist.ok_or_else(|| CoreError::Subsonic {
            code: 70,
            message: format!("playlist {playlist_id} not found"),
        })
    }

    pub async fn get_starred2(&self) -> CoreResult<SubsonicStarred2> {
        let payload: Starred2Payload = self.get_json("getStarred2", &[]).await?;
        Ok(payload.starred2.unwrap_or_default())
    }

    pub async fn get_genres(&self) -> CoreResult<Vec<SubsonicGenre>> {
        let payload: GenresPayload = self.get_json("getGenres", &[]).await?;
        Ok(payload.genres.map(|g| g.genre).unwrap_or_default())
    }

    /// Lightweight paginated song-only `search3` lookup (used for incremental rating/annotation refresh).
    pub async fn search3_songs(
        &self,
        query: &str,
        song_count: usize,
        song_offset: usize,
    ) -> CoreResult<Vec<SubsonicSong>> {
        let payload: Search3Payload = self
            .get_json(
                "search3",
                &[
                    ("query", query.to_string()),
                    ("artistCount", "0".to_string()),
                    ("albumCount", "0".to_string()),
                    ("songCount", song_count.to_string()),
                    ("songOffset", song_offset.to_string()),
                ],
            )
            .await?;
        Ok(payload.search_result3.map(|r| r.song).unwrap_or_default())
    }

    pub async fn scrobble(
        &self,
        song_id: &str,
        submission: bool,
        time_ms: Option<i64>,
    ) -> CoreResult<()> {
        let mut params = vec![
            ("id", song_id.to_string()),
            ("submission", submission.to_string()),
        ];
        if let Some(ms) = time_ms {
            params.push(("time", ms.to_string()));
        }
        let _: EmptyPayload = self.get_json("scrobble", &params).await?;
        Ok(())
    }

    pub async fn star(&self, song_id: &str, starred: bool) -> CoreResult<()> {
        let endpoint = if starred { "star" } else { "unstar" };
        let _: EmptyPayload = self
            .get_json(endpoint, &[("id", song_id.to_string())])
            .await?;
        Ok(())
    }

    pub async fn set_rating(&self, song_id: &str, rating: u8) -> CoreResult<()> {
        let _: EmptyPayload = self
            .get_json(
                "setRating",
                &[
                    ("id", song_id.to_string()),
                    ("rating", rating.min(5).to_string()),
                ],
            )
            .await?;
        Ok(())
    }

    pub async fn fetch_bytes(&self, url: &str) -> CoreResult<(Vec<u8>, Option<String>)> {
        let resp = self.authorized_get(url).await?.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);
        let bytes = resp.bytes().await?.to_vec();
        Ok((bytes, content_type))
    }
}

fn is_http_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.origin().is_tuple()
}

/// True when both URLs use `http`/`https`, share the same origin (scheme, lowercased host, and
/// effective port), and `target` points to `<soulbeet_base_path>/api/navidrome-proxy` (exact or
/// followed by `/`). Prevents leaking Soulbeet session headers to co-hosted subpath services.
pub fn is_soulbeet_proxy_url(target: &Url, soulbeet_base: &Url) -> bool {
    if !is_http_url(target) || !is_http_url(soulbeet_base) {
        return false;
    }
    if target.origin() != soulbeet_base.origin() {
        return false;
    }
    let base_path = soulbeet_base.path().trim_end_matches('/');
    let expected_prefix = format!("{base_path}/api/navidrome-proxy");
    let target_path = target.path();
    let lower_path = target_path.to_ascii_lowercase();
    if lower_path.contains("%2e") || lower_path.contains("%2f") || lower_path.contains("%5c") {
        return false;
    }
    target_path == expected_prefix
        || target_path
            .strip_prefix(&expected_prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Returns true if an HTTP 200 media response `Content-Type` indicates a Subsonic JSON/XML/text
/// error envelope rather than binary audio or image bytes.
pub fn is_subsonic_error_content_type(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return false;
    };
    let mime = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        mime.as_str(),
        "application/json" | "text/xml" | "application/xml" | "text/plain" | "text/html"
    )
}

/// Parses a Subsonic HTTP 200 error payload (JSON envelope, XML `<error code="..." message="..."/>`,
/// or empty/plain-text body) into [`CoreError::Subsonic`].
pub fn parse_subsonic_error_bytes(bytes: &[u8], content_type: Option<&str>) -> CoreError {
    if bytes.is_empty() {
        return CoreError::Subsonic {
            code: 0,
            message: "empty media response from Subsonic server".to_string(),
        };
    }
    if let Ok(envelope) = serde_json::from_slice::<SubsonicEnvelope<EmptyPayload>>(bytes) {
        if let Some(err) = envelope.subsonic_response.error {
            return CoreError::Subsonic {
                code: err.code,
                message: err.message,
            };
        }
        return CoreError::Subsonic {
            code: 0,
            message: format!(
                "unexpected Subsonic JSON response (status={})",
                envelope.subsonic_response.status
            ),
        };
    }

    let text = String::from_utf8_lossy(bytes);
    if let Some(code) = extract_xml_attr(&text, "code").and_then(|c| c.parse::<i64>().ok()) {
        let message = extract_xml_attr(&text, "message")
            .unwrap_or_else(|| text.trim().to_string());
        return CoreError::Subsonic { code, message };
    }

    let snippet: String = text.trim().chars().take(200).collect();
    let ct = content_type.unwrap_or("unknown");
    CoreError::Subsonic {
        code: 0,
        message: if snippet.is_empty() {
            format!("unexpected {ct} response instead of media bytes")
        } else {
            format!("unexpected {ct} response: {snippet}")
        },
    }
}

fn extract_xml_attr(xml: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        if let Some(start) = xml.find(&needle) {
            let rest = &xml[start + needle.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
}

// --- OpenSubsonic Wire Deserialization ---

#[derive(Debug, Deserialize)]
struct SubsonicEnvelope<T> {
    #[serde(rename = "subsonic-response")]
    subsonic_response: SubsonicResponseInner<T>,
}

#[derive(Debug, Deserialize)]
struct SubsonicResponseInner<T> {
    status: String,
    #[serde(default)]
    error: Option<SubsonicErrorPayload>,
    #[serde(flatten)]
    body: T,
}

#[derive(Debug, Deserialize)]
struct SubsonicErrorPayload {
    code: i64,
    message: String,
}

#[derive(Debug, Deserialize)]
struct EmptyPayload {}

#[derive(Debug, Deserialize)]
struct ArtistsPayload {
    #[serde(default)]
    artists: Option<ArtistsIndexContainer>,
}

#[derive(Debug, Deserialize)]
struct ArtistsIndexContainer {
    #[serde(default)]
    index: Vec<ArtistIndexBucket>,
}

#[derive(Debug, Deserialize)]
struct ArtistIndexBucket {
    #[serde(default)]
    artist: Vec<SubsonicArtist>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicArtist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub album_count: i64,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub starred: Option<String>,
    #[serde(default)]
    pub music_brainz_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumList2Payload {
    #[serde(default)]
    album_list2: Option<AlbumList2Container>,
}

#[derive(Debug, Deserialize)]
struct AlbumList2Container {
    #[serde(default)]
    album: Vec<SubsonicAlbumSummary>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicAlbumSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub song_count: i64,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub starred: Option<String>,
    #[serde(default)]
    pub created: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AlbumDetailPayload {
    #[serde(default)]
    album: Option<SubsonicAlbumDetail>,
}

#[derive(Debug, Deserialize)]
struct SongDetailPayload {
    #[serde(default)]
    song: Option<SubsonicSong>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicAlbumDetail {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub song_count: i64,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub starred: Option<String>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub song: Vec<SubsonicSong>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicSong {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub track: Option<i64>,
    #[serde(default)]
    pub disc_number: Option<i64>,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub bit_rate: Option<i64>,
    #[serde(default)]
    pub suffix: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub size: Option<i64>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub starred: Option<String>,
    #[serde(default)]
    pub user_rating: Option<i64>,
    #[serde(default)]
    pub play_count: Option<i64>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub music_brainz_id: Option<String>,
    #[serde(default)]
    pub replay_gain: Option<shared::replaygain::ReplayGainInfo>,
}

#[derive(Debug, Deserialize)]
struct PlaylistsPayload {
    #[serde(default)]
    playlists: Option<PlaylistsContainer>,
}

#[derive(Debug, Deserialize)]
struct PlaylistsContainer {
    #[serde(default)]
    playlist: Vec<SubsonicPlaylistSummary>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicPlaylistSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub song_count: i64,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub changed: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PlaylistDetailPayload {
    #[serde(default)]
    playlist: Option<SubsonicPlaylistDetail>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicPlaylistDetail {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub song_count: i64,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub changed: Option<String>,
    #[serde(default)]
    pub entry: Vec<SubsonicSong>,
}

#[derive(Debug, Deserialize)]
struct Starred2Payload {
    #[serde(default)]
    starred2: Option<SubsonicStarred2>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SubsonicStarred2 {
    #[serde(default)]
    pub artist: Vec<SubsonicArtist>,
    #[serde(default)]
    pub album: Vec<SubsonicAlbumSummary>,
    #[serde(default)]
    pub song: Vec<SubsonicSong>,
}

#[derive(Debug, Deserialize)]
struct GenresPayload {
    #[serde(default)]
    genres: Option<GenresContainer>,
}

#[derive(Debug, Deserialize)]
struct GenresContainer {
    #[serde(default)]
    genre: Vec<SubsonicGenre>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsonicGenre {
    pub value: String,
    #[serde(default)]
    pub song_count: i64,
    #[serde(default)]
    pub album_count: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search3Payload {
    #[serde(default)]
    search_result3: Option<SearchResult3Container>,
}

#[derive(Debug, Deserialize)]
struct SearchResult3Container {
    #[serde(default)]
    song: Vec<SubsonicSong>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    type SeenHeaders = Arc<Mutex<Vec<(Option<String>, Option<String>)>>>;

    /// Starts a Subsonic stub that records the `authorization` and `cookie` headers of each request.
    async fn spawn_stub() -> (String, SeenHeaders) {
        let seen: SeenHeaders = Arc::new(Mutex::new(Vec::new()));
        let record = |seen: SeenHeaders| {
            move |headers: HeaderMap| {
                let seen = seen.clone();
                async move {
                    let value = |name: &str| {
                        headers
                            .get(name)
                            .and_then(|v| v.to_str().ok())
                            .map(ToString::to_string)
                    };
                    seen.lock()
                        .await
                        .push((value("authorization"), value("cookie")));
                }
            }
        };
        let artists = record(seen.clone());
        let cover = record(seen.clone());
        let scrobble = record(seen.clone());
        let other_subpath = record(seen.clone());
        let app = Router::new()
            .route(
                "/api/navidrome-proxy/rest/getArtists",
                get(move |headers: HeaderMap| async move {
                    artists(headers).await;
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "artists": { "index": [] }
                        }
                    }))
                }),
            )
            .route(
                "/api/navidrome-proxy/rest/getCoverArt",
                get(move |headers: HeaderMap| async move {
                    cover(headers).await;
                    ([("content-type", "image/png")], vec![1u8, 2, 3])
                }),
            )
            .route(
                "/api/navidrome-proxy/rest/scrobble",
                get(move |headers: HeaderMap| async move {
                    scrobble(headers).await;
                    Json(json!({
                        "subsonic-response": { "status": "ok" }
                    }))
                }),
            )
            .route(
                "/navidrome/rest/getCoverArt",
                get(move |headers: HeaderMap| async move {
                    other_subpath(headers).await;
                    ([("content-type", "image/png")], vec![9u8, 8, 7])
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), seen)
    }

    fn creds(server: &str, salt: &str, token: &str) -> NavidromeCredentials {
        NavidromeCredentials {
            base_url: format!("{server}/api/navidrome-proxy"),
            username: "alice".into(),
            subsonic_salt: salt.into(),
            subsonic_token: token.into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        }
    }

    #[test]
    fn proxy_url_validation_enforces_scheme_origin_and_subpath() {
        let check = |target: &str, base: &str| {
            let t = Url::parse(target).unwrap();
            let b = Url::parse(base).unwrap();
            is_soulbeet_proxy_url(&t, &b)
        };

        // Allowed root and subpath proxy URLs
        assert!(check(
            "https://music.example.com/api/navidrome-proxy",
            "https://music.example.com"
        ));
        assert!(check(
            "https://music.example.com/api/navidrome-proxy/rest/getArtists",
            "https://music.example.com/"
        ));
        assert!(check(
            "https://apps.example.com/soulbeet/api/navidrome-proxy/rest/stream?id=1",
            "https://apps.example.com/soulbeet"
        ));
        assert!(check(
            "https://apps.example.com/soulbeet/api/navidrome-proxy/rest/stream?id=1",
            "https://apps.example.com/soulbeet/"
        ));

        // Default ports, case-folding, and IPv6 canonicalization
        assert!(check(
            "http://example.com/api/navidrome-proxy/rest/getArtists",
            "http://example.com:80"
        ));
        assert!(check(
            "https://example.com:443/soulbeet/api/navidrome-proxy/rest/stream",
            "HTTPS://EXAMPLE.COM/soulbeet"
        ));
        assert!(check(
            "https://[0:0:0:0:0:0:0:1]/soulbeet/api/navidrome-proxy/rest/stream",
            "https://[::1]:443/soulbeet"
        ));
        assert!(check(
            "http://[::1]:3000/api/navidrome-proxy/rest/getArtists",
            "http://[::1]:3000"
        ));

        // Co-hosted different subpaths, prefix collisions, and path traversals are rejected
        assert!(!check(
            "https://apps.example.com/navidrome/rest/getArtists",
            "https://apps.example.com/soulbeet"
        ));
        assert!(!check(
            "https://apps.example.com/api/navidrome-proxy/rest/getArtists",
            "https://apps.example.com/soulbeet"
        ));
        assert!(!check(
            "https://apps.example.com/soulbeet/api/navidrome-proxy-evil/rest/getArtists",
            "https://apps.example.com/soulbeet"
        ));
        assert!(!check(
            "https://apps.example.com/soulbeet/api/navidrome-proxy/../navidrome/rest/getArtists",
            "https://apps.example.com/soulbeet"
        ));
        assert!(!check(
            "https://apps.example.com/soulbeet/api/navidrome-proxy/%2e%2e/navidrome",
            "https://apps.example.com/soulbeet"
        ));

        // Different port, host, or scheme are rejected
        assert!(!check(
            "http://example.com:8080/api/navidrome-proxy/rest/getArtists",
            "http://example.com:80"
        ));
        assert!(!check(
            "http://example.com/api/navidrome-proxy/rest/getArtists",
            "https://example.com"
        ));
        assert!(!check(
            "https://other.example.com/api/navidrome-proxy/rest/getArtists",
            "https://example.com"
        ));

        // Non-HTTP schemes are rejected even when paths match
        assert!(!check(
            "file:///tmp/soulbeet/api/navidrome-proxy/rest/getArtists",
            "file:///tmp/soulbeet"
        ));
        assert!(!check(
            "ftp://example.com/api/navidrome-proxy/rest/getArtists",
            "ftp://example.com"
        ));
        assert!(!check(
            "ws://example.com/api/navidrome-proxy/rest/getArtists",
            "ws://example.com"
        ));
    }

    #[tokio::test]
    async fn empty_subsonic_token_sends_the_soulbeet_session() {
        let (server, seen) = spawn_stub().await;
        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("jwt-1".into()))));
        let client = SubsonicClient::new(Client::new(), creds(&server, "", ""))
            .with_session_auth(auth.clone(), Some(&server));

        client.get_artists().await.unwrap();
        let url = client.cover_art_url("al-1", Some(64)).unwrap();
        let (bytes, _) = client.fetch_bytes(&url).await.unwrap();
        assert_eq!(bytes, vec![1, 2, 3]);
        client.scrobble("song-1", true, Some(1_700_000_000_000)).await.unwrap();

        // A renewed session is read at request time.
        *auth.write().await = Some(SoulbeetAuth::SessionCookie("cookie-2".into()));
        client.get_artists().await.unwrap();

        assert_eq!(
            *seen.lock().await,
            vec![
                (Some("Bearer jwt-1".into()), None),
                (Some("Bearer jwt-1".into()), None),
                (Some("Bearer jwt-1".into()), None),
                (None, Some("auth_token=cookie-2".into())),
            ]
        );
        assert_eq!(
            client.session_header().await,
            Some(("cookie", "auth_token=cookie-2".to_string()))
        );
    }

    #[tokio::test]
    async fn whitespace_only_subsonic_token_or_salt_uses_soulbeet_session() {
        let (server, seen) = spawn_stub().await;
        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::SessionCookie("tok".into()))));

        let whitespace_both = SubsonicClient::new(Client::new(), creds(&server, "  ", "\t"))
            .with_session_auth(auth.clone(), Some(&server));
        whitespace_both.get_artists().await.unwrap();

        let missing_salt = SubsonicClient::new(Client::new(), creds(&server, " ", "token"))
            .with_session_auth(auth, Some(&server));
        missing_salt.get_artists().await.unwrap();

        assert_eq!(
            *seen.lock().await,
            vec![
                (None, Some("auth_token=tok".into())),
                (None, Some("auth_token=tok".into())),
            ]
        );
    }

    #[tokio::test]
    async fn subsonic_token_sends_no_soulbeet_session() {
        let (server, seen) = spawn_stub().await;
        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("jwt-1".into()))));
        let client = SubsonicClient::new(Client::new(), creds(&server, "salt", "token"))
            .with_session_auth(auth, Some(&server));

        client.get_artists().await.unwrap();
        let url = client.cover_art_url("al-1", None).unwrap();
        client.fetch_bytes(&url).await.unwrap();

        assert_eq!(*seen.lock().await, vec![(None, None), (None, None)]);
        assert_eq!(client.session_header().await, None);
    }

    #[tokio::test]
    async fn soulbeet_session_never_goes_to_another_origin_or_non_proxy_subpath() {
        let (server, seen) = spawn_stub().await;
        let (other_server, other_seen) = spawn_stub().await;
        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("jwt-1".into()))));

        // Different origin for Navidrome base URL
        let cross_origin_client = SubsonicClient::new(Client::new(), creds(&server, "", ""))
            .with_session_auth(auth.clone(), Some("https://soulbeet.example.com"));
        cross_origin_client.get_artists().await.unwrap();
        assert_eq!(cross_origin_client.session_header().await, None);

        // Co-hosted different subpath (/navidrome vs /soulbeet)
        let mut cohosted_creds = creds(&server, "", "");
        cohosted_creds.base_url = format!("{server}/navidrome");
        let cohosted_client = SubsonicClient::new(Client::new(), cohosted_creds)
            .with_session_auth(auth.clone(), Some(&format!("{server}/soulbeet")));
        assert_eq!(cohosted_client.session_header().await, None);

        // Valid proxy client calling fetch_bytes on an arbitrary URL (other origin or non-proxy path)
        let proxy_client = SubsonicClient::new(Client::new(), creds(&server, "", ""))
            .with_session_auth(auth, Some(&server));
        let (bytes_subpath, _) = proxy_client
            .fetch_bytes(&format!("{server}/navidrome/rest/getCoverArt"))
            .await
            .unwrap();
        assert_eq!(bytes_subpath, vec![9, 8, 7]);

        let (bytes_other, _) = proxy_client
            .fetch_bytes(&format!("{other_server}/api/navidrome-proxy/rest/getCoverArt"))
            .await
            .unwrap();
        assert_eq!(bytes_other, vec![1, 2, 3]);

        assert_eq!(*seen.lock().await, vec![(None, None), (None, None)]);
        assert_eq!(*other_seen.lock().await, vec![(None, None)]);
    }
}
