use std::sync::Arc;
use std::time::Duration;

use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use serde_json::Value;
use shared::recommendation::fold_name;

use super::models::{
    AlbumPage, ArtistHit, DeezerPlaylist, DeezerPlaylistTrack, DeezerRelatedArtist, DeezerTrack,
    Envelope, PlaylistResponse, PlaylistTrackItem, RadioTrack,
};
use crate::knowledge::{
    bound_cache_fragment, cached, KnowledgeError, TTL_DEEZER_ARTIST, TTL_DEEZER_RADIO,
    TTL_SIMILAR_ARTISTS,
};
use crate::playlist_import::{
    pinned_https_redirect, read_bounded_bytes, MAX_RESPONSE_BYTES,
};
use crate::polite::{HostGate, Pace, PoliteClient, RemoteError, USER_AGENT};
use crate::traits::KnowledgeCache;

/// Deezer's "no data" error code, an empty answer and not a failure.
const NO_DATA: u32 = 800;

/// Upper bound on the names sent to Deezer.
const MAX_QUERY_CHARS: usize = 256;

/// Page size requested when paginating `/album/{id}/tracks` for deluxe albums & box sets.
const ALBUM_TRACKS_PAGE_SIZE: usize = 50;

/// Maximum extra `/album/{id}/tracks` pages fetched per album detail request.
const MAX_ALBUM_TRACK_PAGES: usize = 20;

pub(crate) struct ResolvedAlbum {
    pub metadata: Value,
    pub tracks: Vec<Value>,
}

fn incomplete_album(received: usize, total: Option<u32>) -> KnowledgeError {
    KnowledgeError::IncompleteDeezerAlbum { received, total }
}

fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn bound_query(query: &str) -> &str {
    truncate_chars(query.trim(), MAX_QUERY_CHARS).trim()
}

/// Deezer's keyless public API, reduced to the calls discovery and pasted links need.
#[derive(Clone)]
pub struct DeezerClient {
    http: Arc<PoliteClient>,
    base_url: String,
    pace: Pace,
    cache: Arc<dyn KnowledgeCache>,
}

impl DeezerClient {
    pub fn new(
        base_url: &str,
        pace: Pace,
        cache: Arc<dyn KnowledgeCache>,
    ) -> Result<Self, RemoteError> {
        let http = PoliteClient::new(base_url, "Deezer", pace)?.with_quota_check(is_quota_error);
        Ok(Self {
            http: Arc::new(http),
            base_url: base_url.trim_end_matches('/').to_string(),
            pace,
            cache,
        })
    }

    pub fn without_redirects(
        base_url: &str,
        pace: Pace,
        cache: Arc<dyn KnowledgeCache>,
    ) -> Result<Self, RemoteError> {
        let http = PoliteClient::without_redirects(base_url, "Deezer", pace)?
            .with_quota_check(is_quota_error);
        Ok(Self {
            http: Arc::new(http),
            base_url: base_url.trim_end_matches('/').to_string(),
            pace,
            cache,
        })
    }

    /// The artist whose name equals `name` once folded; a near match is not one.
    pub async fn artist_id(&self, name: &str) -> Result<Option<u64>, KnowledgeError> {
        let bounded = bound_query(name);
        if bounded.is_empty() {
            return Ok(None);
        }
        let wanted = fold_name(bounded);
        let key = format!("kc1:deezer:artist:{}", bound_cache_fragment(&wanted));
        cached(self.cache.as_ref(), &key, TTL_DEEZER_ARTIST, async {
            let q: String = url::form_urlencoded::byte_serialize(bounded.as_bytes()).collect();
            let hits: Vec<ArtistHit> = self.list(&format!("/search/artist?q={q}&limit=10")).await?;
            Ok(hits
                .into_iter()
                .find(|h| fold_name(&h.name) == wanted)
                .map(|h| h.id))
        })
        .await
    }

    pub async fn artist_radio(&self, id: u64) -> Result<Vec<DeezerTrack>, KnowledgeError> {
        let key = format!("kc2:deezer:radio:{id}");
        cached(self.cache.as_ref(), &key, TTL_DEEZER_RADIO, async {
            let tracks: Vec<RadioTrack> =
                self.list(&format!("/artist/{id}/radio?limit=100")).await?;
            Ok(tracks
                .into_iter()
                .map(|t| DeezerTrack {
                    artist: t.artist.name,
                    title: t.title,
                    album: t.album.map(|a| a.title),
                })
                .collect())
        })
        .await
    }

    /// The album with every track, using the same page limits, response bounds and host policy as
    /// playlist imports.
    pub(crate) async fn album_bounded(
        &self,
        id: u64,
        max_tracks: usize,
        enforce_deezer_host: bool,
    ) -> Result<Option<ResolvedAlbum>, KnowledgeError> {
        let (http, gate) = self.bounded_http(enforce_deezer_host)?;
        let Some(album) = self
            .get_bounded::<AlbumPage>(&http, &gate, &format!("/album/{id}"))
            .await?
        else {
            return Ok(None);
        };
        if let Some(e) = album.error {
            if e.code == NO_DATA {
                return Ok(None);
            }
            return Err(KnowledgeError::Deezer {
                code: e.code,
                message: e.message,
            });
        }

        let mut total = album.nb_tracks;
        let mut tracks = Vec::new();
        let mut page = album.tracks;
        let mut pages_fetched = 0;
        loop {
            let mut has_next = false;
            if let Some(current) = page {
                if let Some(e) = current.error {
                    if e.code == NO_DATA {
                        return Err(incomplete_album(tracks.len(), total));
                    }
                    return Err(KnowledgeError::Deezer {
                        code: e.code,
                        message: e.message,
                    });
                }
                total = total.max(current.total);
                let items = current.data.unwrap_or_default();
                if pages_fetched > 0 && items.is_empty() {
                    return Err(incomplete_album(tracks.len(), total));
                }
                has_next = current.next.is_some();
                tracks.extend(items);
            } else if pages_fetched > 0 {
                return Err(incomplete_album(tracks.len(), total));
            }

            let count = (total.unwrap_or_default() as usize)
                .max(tracks.len() + usize::from(has_next));
            if count > max_tracks {
                return Err(KnowledgeError::DeezerAlbumTooLarge {
                    count,
                    limit: max_tracks,
                });
            }
            if count == tracks.len() {
                break;
            }
            if pages_fetched >= MAX_ALBUM_TRACK_PAGES {
                return Err(incomplete_album(tracks.len(), total));
            }

            // Advance from the actual count. A stale or foreign next link must
            // never skip tracks, repeat a page or change the request host.
            let index = tracks.len();
            let path = format!("/album/{id}/tracks?index={index}&limit={ALBUM_TRACKS_PAGE_SIZE}");
            page = match self.get_bounded::<Envelope<Value>>(&http, &gate, &path).await {
                Err(KnowledgeError::Remote(RemoteError::Status {
                    status: 404 | 403, ..
                })) => return Err(incomplete_album(tracks.len(), total)),
                result => result?,
            };
            pages_fetched += 1;
        }
        if tracks.is_empty() {
            return Err(incomplete_album(0, total));
        }
        Ok(Some(ResolvedAlbum {
            metadata: album.metadata,
            tracks,
        }))
    }

    pub async fn artist_related(
        &self,
        id: u64,
    ) -> Result<Vec<DeezerRelatedArtist>, KnowledgeError> {
        let key = format!("kc1:deezer:related:{id}");
        cached(self.cache.as_ref(), &key, TTL_SIMILAR_ARTISTS, async {
            self.list(&format!("/artist/{id}/related?limit=40")).await
        })
        .await
    }

    /// Reads a public Deezer playlist and paginates `/playlist/{id}/tracks` up to `max_tracks`.
    pub async fn playlist(
        &self,
        id: &str,
        max_tracks: usize,
    ) -> Result<Option<DeezerPlaylist>, KnowledgeError> {
        self.playlist_bounded(id, max_tracks, false).await
    }

    /// Reads a public Deezer playlist with strict response size bounds and redirect pinning
    /// (restricted to `https://api.deezer.com` on the default port when `enforce_deezer_host` is
    /// true, or blocking all redirects otherwise).
    pub(crate) async fn playlist_bounded(
        &self,
        id: &str,
        max_tracks: usize,
        enforce_deezer_host: bool,
    ) -> Result<Option<DeezerPlaylist>, KnowledgeError> {
        const PAGE_SIZE: usize = 100;
        const MAX_EXTRA_PAGES: usize = 10;

        let (http, gate) = self.bounded_http(enforce_deezer_host)?;
        let Some(resp) = self
            .get_bounded::<PlaylistResponse>(&http, &gate, &format!("/playlist/{id}"))
            .await?
        else {
            return Ok(None);
        };
        if let Some(e) = resp.error {
            if e.code == NO_DATA {
                return Ok(None);
            }
            return Err(KnowledgeError::Deezer {
                code: e.code,
                message: e.message,
            });
        }
        let Some(playlist_id) = resp.id else {
            return Err(RemoteError::Unreadable {
                service: "Deezer",
                detail: "playlist missing id".into(),
            }
            .into());
        };
        let title = resp.title.unwrap_or_default().trim().to_string();
        let description = resp
            .description
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());

        let mut raw_tracks = Vec::new();
        let mut has_more = false;
        if let Some(page) = resp.tracks {
            has_more = page.next.is_some();
            raw_tracks.extend(page.data);
        }

        let mut pages_fetched = 0usize;
        while raw_tracks.len() < max_tracks
            && (has_more || raw_tracks.len() < resp.nb_tracks as usize)
            && pages_fetched < MAX_EXTRA_PAGES
        {
            let index = raw_tracks.len();
            let path = format!("/playlist/{id}/tracks?index={index}&limit={PAGE_SIZE}");
            let Some(envelope) = self
                .get_bounded::<Envelope<PlaylistTrackItem>>(&http, &gate, &path)
                .await?
            else {
                break;
            };
            if let Some(e) = envelope.error {
                if e.code == NO_DATA {
                    break;
                }
                return Err(KnowledgeError::Deezer {
                    code: e.code,
                    message: e.message,
                });
            }
            let page_items = envelope.data.unwrap_or_default();
            if page_items.is_empty() {
                break;
            }
            has_more = envelope.next.is_some();
            raw_tracks.extend(page_items);
            pages_fetched += 1;
        }

        let raw_total_hint = (raw_tracks.len() + usize::from(has_more)) as u32;
        let nb_tracks = resp.nb_tracks.max(raw_total_hint);

        let tracks = raw_tracks
            .into_iter()
            .filter_map(|t| {
                let title = t.title.trim().to_string();
                let artist = t.artist.map(|a| a.name.trim().to_string()).unwrap_or_default();
                if title.is_empty() || artist.is_empty() {
                    return None;
                }
                let album = t
                    .album
                    .map(|a| a.title.trim().to_string())
                    .filter(|a| !a.is_empty());
                let duration_s = t.duration.filter(|&d| d > 0);
                Some(DeezerPlaylistTrack {
                    artist,
                    title,
                    album,
                    duration_s,
                })
            })
            .take(max_tracks)
            .collect();

        Ok(Some(DeezerPlaylist {
            id: playlist_id,
            title,
            description,
            nb_tracks,
            tracks,
        }))
    }

    fn bounded_http(
        &self,
        enforce_deezer_host: bool,
    ) -> Result<(reqwest::Client, Arc<HostGate>), KnowledgeError> {
        let redirect = if enforce_deezer_host {
            pinned_https_redirect("api.deezer.com")
        } else {
            Policy::none()
        };
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(self.pace.timeout)
            .connect_timeout(Duration::from_secs(5))
            .redirect(redirect)
            .build()
            .map_err(|e| RemoteError::Unavailable {
                service: "Deezer",
                detail: e.without_url().to_string(),
            })?;
        let gate = HostGate::of(&self.base_url).map_err(|detail| RemoteError::Unavailable {
            service: "Deezer",
            detail,
        })?;
        Ok((http, gate))
    }

    async fn get_bounded<T: DeserializeOwned>(
        &self,
        http: &reqwest::Client,
        gate: &HostGate,
        path: &str,
    ) -> Result<Option<T>, KnowledgeError> {
        let url = format!("{}{path}", self.base_url);
        let mut last = RemoteError::Unavailable {
            service: "Deezer",
            detail: String::new(),
        };
        for attempt in 0..=self.pace.retries {
            let wait = self.pace.backoff * 2u32.pow(attempt);
            gate.wait_for_turn(self.pace.min_interval).await;
            let resp = match http.get(&url).send().await {
                Ok(resp) => resp,
                Err(e) => {
                    last = RemoteError::Unavailable {
                        service: "Deezer",
                        detail: e.without_url().to_string(),
                    };
                    if attempt < self.pace.retries {
                        tokio::time::sleep(wait).await;
                    }
                    continue;
                }
            };
            let status = resp.status();
            let bytes = match read_bounded_bytes(resp, MAX_RESPONSE_BYTES).await {
                Ok(bytes) => bytes,
                Err(e) => {
                    return Err(RemoteError::Unreadable {
                        service: "Deezer",
                        detail: e.to_string(),
                    }
                    .into());
                }
            };
            let quota = status.is_success() && is_quota_error(&bytes);
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS || quota {
                gate.hold(wait);
                last = RemoteError::RateLimited { service: "Deezer" };
                if attempt < self.pace.retries {
                    tokio::time::sleep(wait).await;
                }
                continue;
            }
            if status == reqwest::StatusCode::SERVICE_UNAVAILABLE {
                gate.hold(wait);
            }
            if status.is_server_error() {
                last = RemoteError::Unavailable {
                    service: "Deezer",
                    detail: format!("HTTP {}", status.as_u16()),
                };
                if attempt < self.pace.retries {
                    tokio::time::sleep(wait).await;
                }
                continue;
            }
            if status == reqwest::StatusCode::NO_CONTENT {
                return Ok(None);
            }
            if !status.is_success() {
                return Err(RemoteError::Status {
                    service: "Deezer",
                    status: status.as_u16(),
                    body: String::from_utf8_lossy(&bytes)
                        .chars()
                        .take(200)
                        .collect(),
                }
                .into());
            }
            return serde_json::from_slice(&bytes).map(Some).map_err(|e| {
                RemoteError::Unreadable {
                    service: "Deezer",
                    detail: e.to_string(),
                }
                .into()
            });
        }
        Err(last.into())
    }

    async fn list<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>, KnowledgeError> {
        let Some(envelope) = self.http.get::<Envelope<T>>(path).await? else {
            return Ok(Vec::new());
        };
        match envelope.error {
            Some(e) if e.code == NO_DATA => Ok(Vec::new()),
            Some(e) => Err(KnowledgeError::Deezer {
                code: e.code,
                message: e.message,
            }),
            // An answer with neither data nor error must not be cached as "nothing there".
            None => envelope.data.ok_or_else(|| {
                RemoteError::Unreadable {
                    service: "Deezer",
                    detail: "no data and no error".into(),
                }
                .into()
            }),
        }
    }
}

/// Code 4 is Deezer's quota answer, sent with HTTP 200.
pub(crate) fn is_quota_error(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["error"]["code"].as_u64())
        == Some(4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{MemoryCache, DAY};
    use crate::test_http::{serve, Reply};

    fn ok(body: &str) -> Reply {
        Reply {
            status: 200,
            body: body.into(),
        }
    }

    const NUNO: &str = include_str!("fixtures/radio_nuno_canavarro.json");

    fn client(base: &str) -> DeezerClient {
        DeezerClient::new(base, Pace::immediate(), Arc::new(MemoryCache::default())).unwrap()
    }

    #[tokio::test]
    async fn an_artist_is_found_only_by_its_exact_name() {
        let fixture = include_str!("fixtures/search_artist_fishmans.json");
        let (base, seen) = serve(vec![ok(fixture), ok(fixture)]);
        let dz = client(&base);
        assert_eq!(dz.artist_id("Fishmans").await.unwrap(), Some(13628349));
        assert_eq!(
            seen.lock().unwrap()[0].target,
            "/search/artist?q=Fishmans&limit=10"
        );
        assert_eq!(dz.artist_id("Fishman").await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_radio_is_read_in_order() {
        let (base, seen) = serve(vec![ok(NUNO)]);
        let tracks = client(&base).artist_radio(4193009).await.unwrap();
        assert_eq!(tracks.len(), 5);
        assert_eq!(
            tracks[0],
            DeezerTrack {
                artist: "Carlos Maria Trindade".into(),
                title: "Segresos M".into(),
                album: None,
            }
        );
        assert_eq!(
            seen.lock().unwrap()[0].target,
            "/artist/4193009/radio?limit=100"
        );
    }

    #[tokio::test]
    async fn a_radio_without_data_is_empty() {
        let (base, _) = serve(vec![ok(include_str!("fixtures/radio_no_data.json"))]);
        assert_eq!(client(&base).artist_radio(1).await.unwrap(), vec![]);
    }

    #[tokio::test]
    async fn an_answer_without_data_or_error_is_not_cached() {
        let (base, seen) = serve(vec![ok("{}"), ok(NUNO)]);
        let dz = client(&base);
        assert!(matches!(
            dz.artist_radio(4193009).await,
            Err(KnowledgeError::Remote(RemoteError::Unreadable { .. }))
        ));
        assert_eq!(dz.artist_radio(4193009).await.unwrap().len(), 5);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_quota_answer_is_retried() {
        let (base, seen) = serve(vec![
            ok(include_str!("fixtures/quota_exceeded.json")),
            ok(NUNO),
        ]);
        let tracks = client(&base).artist_radio(4193009).await.unwrap();
        assert_eq!(tracks.len(), 5);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn another_error_code_is_a_failure() {
        let (base, _) = serve(vec![ok(
            r#"{"error":{"type":"OAuthException","message":"Invalid OAuth access token","code":300}}"#,
        )]);
        match client(&base).artist_radio(1).await {
            Err(KnowledgeError::Deezer { code, message }) => {
                assert_eq!(
                    (code, message.as_str()),
                    (300, "Invalid OAuth access token")
                )
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn ids_are_kept_30_days_and_radios_7() {
        let (base, _) = serve(vec![
            ok(include_str!("fixtures/search_artist_fishmans.json")),
            ok(NUNO),
        ]);
        let cache = Arc::new(MemoryCache::default());
        let dz = DeezerClient::new(&base, Pace::immediate(), cache.clone()).unwrap();
        dz.artist_id("Fishmans").await.unwrap();
        dz.artist_radio(4193009).await.unwrap();
        assert_eq!(
            cache.ttls(),
            vec![
                ("kc1:deezer:artist:fishmans".to_string(), 30 * DAY),
                ("kc2:deezer:radio:4193009".to_string(), 7 * DAY),
            ]
        );
    }

    #[tokio::test]
    async fn names_and_cache_keys_are_bounded_at_utf8_char_boundaries() {
        let (base, seen) = serve(vec![ok(r#"{"data": []}"#)]);
        let cache = Arc::new(MemoryCache::default());
        let dz = DeezerClient::new(&base, Pace::immediate(), cache.clone()).unwrap();

        let huge_name = "é".repeat(4_000);
        assert_eq!(dz.artist_id(&huge_name).await.unwrap(), None);

        let target = &seen.lock().unwrap()[0].target;
        let expected_q = "%C3%A9".repeat(MAX_QUERY_CHARS);
        assert_eq!(target, &format!("/search/artist?q={expected_q}&limit=10"));

        let ttls = cache.ttls();
        assert_eq!(ttls.len(), 1);
        assert!(
            ttls[0].0.contains(":sha256:"),
            "long cache key should be hashed: {}",
            ttls[0].0
        );
        assert!(ttls[0].0.chars().count() <= 220, "{}", ttls[0].0);
    }

    #[tokio::test]
    async fn an_album_is_read_across_multiple_pages() {
        use crate::playlist_import::deezer::fetch_album_from;
        use crate::test_http::serve_fn;

        let make_track = |n: u64| {
            serde_json::json!({
                "id": 1000 + n,
                "title": format!("Box Set Track {n}"),
                "duration": 200 + n,
                "artist": {"id": 55, "name": "The Beatles"}
            })
        };

        let page1: Vec<_> = (1..=25).map(&make_track).collect();
        let page2: Vec<_> = (26..=50).map(&make_track).collect();
        let page3: Vec<_> = (51..=60).map(&make_track).collect();

        let album_body = serde_json::json!({
            "id": 777,
            "title": "Abbey Road (Super Deluxe Edition)",
            "release_date": "2019-09-27",
            "record_type": "album",
            "nb_tracks": 60,
            "artist": {"id": 55, "name": "The Beatles"},
            "tracks": {
                "data": page1
            }
        })
        .to_string();

        let tracks_p2 = serde_json::json!({
            "data": page2,
            "total": 60,
            "next": "https://api.deezer.com/album/777/tracks?index=50&limit=50"
        })
        .to_string();

        let tracks_p3 = serde_json::json!({
            "data": page3,
            "total": 60
        })
        .to_string();

        let (base, seen) = serve_fn(move |req| match req.target.as_str() {
            "/album/777" => ok(&album_body),
            "/album/777/tracks?index=25&limit=50" => ok(&tracks_p2),
            "/album/777/tracks?index=50&limit=50" => ok(&tracks_p3),
            other => panic!("unexpected Deezer pagination target: {other}"),
        });

        let dz = client(&base);
        let album = dz.album_bounded(777, 1000, false).await.unwrap();
        let album = album.unwrap();
        assert_eq!(album.tracks.len(), 60);
        for (at, title) in [
            (0, "Box Set Track 1"),
            (24, "Box Set Track 25"),
            (25, "Box Set Track 26"),
            (59, "Box Set Track 60"),
        ] {
            assert_eq!(album.tracks[at]["title"], title);
        }

        let targets: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.target.clone())
            .collect();
        assert_eq!(
            targets,
            vec![
                "/album/777",
                "/album/777/tracks?index=25&limit=50",
                "/album/777/tracks?index=50&limit=50",
            ]
        );

        let shared = fetch_album_from(&base, "777", "https://www.deezer.com/album/777", false)
            .await
            .unwrap();
        assert_eq!(album.metadata["title"], shared.title);
        assert_eq!(shared.truncated_note, None);
        assert!((shared.tracks.iter().map(|t| t.title.as_str()))
            .eq(album.tracks.iter().filter_map(|t| t["title"].as_str())));
    }

    #[tokio::test]
    async fn an_empty_second_album_page_is_no_whole_album() {
        use crate::playlist_import::deezer::fetch_album_from;
        use crate::test_http::serve_fn;

        let (base, seen) = serve_fn(|req| match req.target.as_str() {
            "/album/777" => ok(r#"{
                "id": 777, "title": "Box Set", "nb_tracks": 60,
                "artist": {"id": 55, "name": "The Beatles"},
                "tracks": {"data": [{"id": 1, "title": "Opening Song"}]}
            }"#),
            "/album/777/tracks?index=1&limit=50" => ok(r#"{"data": [], "total": 1}"#),
            other => panic!("unexpected Deezer pagination target: {other}"),
        });
        let err = fetch_album_from(&base, "777", "https://www.deezer.com/album/777", false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("1 of 60"), "{err}");
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn shared_album_over_import_limit_is_never_silently_truncated() {
        use crate::playlist_import::deezer::fetch_album_from;

        let (base, seen) = serve(vec![ok(r#"{"tracks": {"total": 501, "data": []}}"#)]);
        let err = fetch_album_from(&base, "777", "https://www.deezer.com/album/777", false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("501"), "{err}");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn missing_followup_page_is_incomplete_even_without_a_total() {
        let album = r#"{
            "id": 777, "title": "Box Set", "artist": {"id": 55, "name": "Artist"},
            "tracks": {"data": [{"id": 1, "title": "Opener"}], "next": "/album/777/tracks?index=1"}
        }"#;
        let (base, _) = serve(vec![ok(album), Reply { status: 404, body: String::new() }]);
        let err = (client(&base).album_bounded(777, 1000, false).await)
            .err()
            .unwrap();
        assert!(matches!(
            err,
            KnowledgeError::IncompleteDeezerAlbum { received: 1, total: None }
        ));
    }

    #[tokio::test]
    async fn album_pages_are_capped_and_a_foreign_next_path_is_not_followed() {
        use crate::test_http::serve_fn;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_c = calls.clone();
        let (base, _seen) = serve_fn(move |req| {
            if req.target == "/album/888" {
                ok(r#"{
                    "id": 888,
                    "title": "Endless Box Set",
                    "nb_tracks": 200,
                    "artist": {"id": 1, "name": "Artist"},
                    "tracks": {"data": [{"id": 1, "title": "T1", "duration": 180}]}
                }"#)
            } else {
                let n = calls_c.fetch_add(1, Ordering::SeqCst) + 1;
                assert_eq!(req.target, format!("/album/888/tracks?index={n}&limit=50"));
                let next_idx = n * 2 + 1;
                let body = serde_json::json!({
                    "data": [{"id": next_idx, "title": format!("T{next_idx}"), "duration": 180}],
                    "next": format!("https://example.org/album/999/tracks?index={next_idx}")
                })
                .to_string();
                ok(&body)
            }
        });

        let dz = client(&base);
        let err = dz.album_bounded(888, 1000, false).await.err().unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), MAX_ALBUM_TRACK_PAGES);
        assert!(err.to_string().contains("21 of 200"), "{err}");
    }

    #[tokio::test]
    async fn artist_related_fetches_and_caches_for_30_days() {
        let body = r#"{
            "data": [
                {"id": 6404, "name": "Justice", "nb_fan": 820584, "nb_album": 49},
                {"id": 2049, "name": "Cassius", "nb_fan": 120000, "nb_album": 14}
            ]
        }"#;
        let (base, seen) = serve(vec![ok(body)]);
        let cache = Arc::new(MemoryCache::default());
        let dz = DeezerClient::new(&base, Pace::immediate(), cache.clone()).unwrap();

        let related = dz.artist_related(27).await.unwrap();
        assert_eq!(related.len(), 2);
        assert_eq!(related[0].id, 6404);
        assert_eq!(related[0].name, "Justice");
        assert_eq!(related[1].name, "Cassius");

        // Second call serves from cache without hitting Deezer again.
        let cached_related = dz.artist_related(27).await.unwrap();
        assert_eq!(cached_related, related);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(
            seen.lock().unwrap()[0].target,
            "/artist/27/related?limit=40"
        );
        assert_eq!(
            cache.ttls(),
            vec![("kc1:deezer:related:27".to_string(), TTL_SIMILAR_ARTISTS)]
        );
    }
}
