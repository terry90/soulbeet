use std::sync::Arc;
use std::time::Duration;

use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use shared::catalog_search::CatalogSection;
use shared::metadata::{
    AlbumWithTracks, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogArtist,
    CatalogProvider, CatalogTrack, UnifiedCatalogSearch,
};
use shared::recommendation::fold_name;
use shared::search_norm::{classify_track_variant, fold_search_text};

use super::models::{
    AlbumDetailResponse, AlbumPage, AlbumTrackItem, ArtistDetailResponse, ArtistHit, DeezerAlbumDetail,
    DeezerAlbumTrack, DeezerArtistAlbum, DeezerArtistDetail, DeezerPlaylist, DeezerPlaylistTrack,
    DeezerRelatedArtist, DeezerSearchAlbum, DeezerSearchArtist, DeezerSearchTrack, DeezerTrack,
    Envelope, PlaylistResponse, PlaylistTrackItem, RadioTrack,
};
use crate::catalog_rank::{
    clean_release_date, date_albums, dedup_and_order_artist_albums, dedup_artist_top_tracks,
    format_duration_secs, map_record_type, pick_url, rank_and_dedup_deezer_albums,
    rank_and_dedup_deezer_artists, rank_and_dedup_deezer_tracks,
};
use crate::knowledge::{
    cached, KnowledgeError, TTL_DEEZER_ARTIST, TTL_DEEZER_DETAIL, TTL_DEEZER_RADIO,
    TTL_DEEZER_SEARCH, TTL_SIMILAR_ARTISTS,
};
use crate::playlist_import::{
    pinned_https_redirect, read_bounded_bytes, MAX_RESPONSE_BYTES,
};
use crate::polite::{HostGate, Pace, PoliteClient, RemoteError, USER_AGENT};
use crate::traits::KnowledgeCache;

/// Deezer's "no data" error code, an empty answer and not a failure.
const NO_DATA: u32 = 800;

/// Upper bound on search/lookup query lengths sent to Deezer.
const MAX_QUERY_CHARS: usize = 256;

/// Page size requested when paginating `/album/{id}/tracks` for deluxe albums & box sets.
const ALBUM_TRACKS_PAGE_SIZE: usize = 50;

/// Maximum extra `/album/{id}/tracks` pages fetched per album detail request.
const MAX_ALBUM_TRACK_PAGES: usize = 20;

/// Albums read of an artist's discography.
const ALBUMS_LIMIT: usize = 100;

/// Maximum total tracks collected for a single Deezer album detail.
const MAX_ALBUM_TRACKS: usize = 1000;

pub(crate) struct ResolvedAlbum<M, T> {
    pub metadata: M,
    pub tracks: Vec<T>,
    pub total: Option<u32>,
}

fn incomplete_album(received: usize, total: Option<u32>) -> KnowledgeError {
    KnowledgeError::IncompleteDeezerAlbum { received, total }
}

/// Upper bound on unhashed folded cache key fragments before hashing with SHA-256.
const MAX_CACHE_FRAGMENT_CHARS: usize = 160;

fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn bound_query(query: &str) -> &str {
    truncate_chars(query.trim(), MAX_QUERY_CHARS).trim()
}

fn bound_cache_fragment(raw: &str) -> String {
    if raw.chars().count() <= MAX_CACHE_FRAGMENT_CHARS {
        return raw.to_string();
    }
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let prefix = truncate_chars(raw, 96);
    let digest = Sha256::digest(raw.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!("{prefix}:sha256:{hex}")
}

pub(crate) fn search_cache_fragment(query: &str) -> String {
    let folded = fold_search_text(query);
    let raw = if folded.is_empty() {
        query.trim().to_lowercase()
    } else {
        folded
    };
    bound_cache_fragment(&raw)
}

fn encode_query(query: &str) -> String {
    url::form_urlencoded::byte_serialize(query.as_bytes()).collect()
}

/// Caps a `Pace` at `Pace::DEEZER_INTERACTIVE` for interactive user-facing search
/// while preserving zero-delay test paces such as `Pace::immediate()`.
fn interactive_pace(pace: Pace) -> Pace {
    Pace {
        min_interval: pace.min_interval.min(Pace::DEEZER_INTERACTIVE.min_interval),
        backoff: pace.backoff.min(Pace::DEEZER_INTERACTIVE.backoff),
        retries: pace.retries.min(Pace::DEEZER_INTERACTIVE.retries),
        timeout: pace.timeout.min(Pace::DEEZER_INTERACTIVE.timeout),
    }
}

/// Deezer's keyless public API, reduced to the calls discovery and catalog search need.
#[derive(Clone)]
pub struct DeezerClient {
    http: Arc<PoliteClient>,
    interactive_http: Arc<PoliteClient>,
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
        let interactive_http =
            PoliteClient::new(base_url, "Deezer", interactive_pace(pace))?
                .with_quota_check(is_quota_error);
        Ok(Self {
            http: Arc::new(http),
            interactive_http: Arc::new(interactive_http),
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
        let interactive_http =
            PoliteClient::without_redirects(base_url, "Deezer", interactive_pace(pace))?
                .with_quota_check(is_quota_error);
        Ok(Self {
            http: Arc::new(http),
            interactive_http: Arc::new(interactive_http),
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

    pub async fn search_tracks(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<DeezerSearchTrack>, KnowledgeError> {
        self.search_tracks_with(&self.http, query, limit).await
    }

    async fn search_tracks_with(
        &self,
        http: &PoliteClient,
        query: &str,
        limit: usize,
    ) -> Result<Vec<DeezerSearchTrack>, KnowledgeError> {
        let trimmed = bound_query(query);
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let key = format!(
            "kc1:deezer:search:track:{}:{limit}",
            search_cache_fragment(trimmed)
        );
        cached(self.cache.as_ref(), &key, TTL_DEEZER_SEARCH, async {
            let q = encode_query(trimmed);
            self.list_with(http, &format!("/search/track?q={q}&limit={limit}"))
                .await
        })
        .await
    }

    pub async fn search_albums(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<DeezerSearchAlbum>, KnowledgeError> {
        self.search_albums_with(&self.http, query, limit).await
    }

    async fn search_albums_with(
        &self,
        http: &PoliteClient,
        query: &str,
        limit: usize,
    ) -> Result<Vec<DeezerSearchAlbum>, KnowledgeError> {
        let trimmed = bound_query(query);
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let key = format!(
            "kc1:deezer:search:album:{}:{limit}",
            search_cache_fragment(trimmed)
        );
        cached(self.cache.as_ref(), &key, TTL_DEEZER_SEARCH, async {
            let q = encode_query(trimmed);
            self.list_with(http, &format!("/search/album?q={q}&limit={limit}"))
                .await
        })
        .await
    }

    pub async fn search_artists(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<DeezerSearchArtist>, KnowledgeError> {
        self.search_artists_with(&self.http, query, limit).await
    }

    async fn search_artists_with(
        &self,
        http: &PoliteClient,
        query: &str,
        limit: usize,
    ) -> Result<Vec<DeezerSearchArtist>, KnowledgeError> {
        let trimmed = bound_query(query);
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let key = format!(
            "kc1:deezer:search:artist:{}:{limit}",
            search_cache_fragment(trimmed)
        );
        cached(self.cache.as_ref(), &key, TTL_DEEZER_SEARCH, async {
            let q = encode_query(trimmed);
            self.list_with(http, &format!("/search/artist?q={q}&limit={limit}"))
                .await
        })
        .await
    }

    /// Share links can omit catalog IDs. Both readers must still receive every track,
    /// using the same page limits, response bounds and host policy as playlist imports.
    pub(crate) async fn album_bounded<M: DeserializeOwned, T: DeserializeOwned>(
        &self,
        id: u64,
        max_tracks: usize,
        enforce_deezer_host: bool,
    ) -> Result<Option<ResolvedAlbum<M, T>>, KnowledgeError> {
        let (http, gate) = self.bounded_http(enforce_deezer_host)?;
        let Some(album) = self
            .get_bounded::<AlbumPage<M, T>>(&http, &gate, &format!("/album/{id}"))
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
            page = match self.get_bounded::<Envelope<T>>(&http, &gate, &path).await {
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
            total: total.map(|n| n.max(tracks.len() as u32)),
            tracks,
        }))
    }

    pub async fn album_detail(&self, id: u64) -> Result<Option<DeezerAlbumDetail>, KnowledgeError> {
        // Old cache entries could contain only the embedded page.
        let key = format!("kc2:deezer:album:{id}");
        cached(self.cache.as_ref(), &key, TTL_DEEZER_DETAIL, async {
            let Some(album) = self
                .album_bounded::<AlbumDetailResponse, AlbumTrackItem>(id, MAX_ALBUM_TRACKS, true)
                .await?
            else {
                return Ok(None);
            };
            let resp = album.metadata;
            let Some(album_id) = resp.id else {
                return Err(RemoteError::Unreadable {
                    service: "Deezer",
                    detail: "album missing id".into(),
                }
                .into());
            };
            let Some(title) = resp.title else {
                return Err(RemoteError::Unreadable {
                    service: "Deezer",
                    detail: "album missing title".into(),
                }
                .into());
            };
            let Some(artist) = resp.artist else {
                return Err(RemoteError::Unreadable {
                    service: "Deezer",
                    detail: "album missing artist".into(),
                }
                .into());
            };
            let tracks = album
                .tracks
                .into_iter()
                .map(|item| DeezerAlbumTrack {
                    id: item.id,
                    title: item.title,
                    duration: item.duration,
                    artist: item.artist.unwrap_or_else(|| artist.clone()),
                })
                .collect();

            Ok(Some(DeezerAlbumDetail {
                id: album_id,
                title,
                cover_medium: resp.cover_medium,
                cover_big: resp.cover_big,
                release_date: clean_release_date(resp.release_date),
                record_type: resp.record_type,
                nb_tracks: album.total,
                artist,
                tracks,
            }))
        })
        .await
    }

    pub async fn artist_detail(
        &self,
        id: u64,
    ) -> Result<Option<DeezerArtistDetail>, KnowledgeError> {
        let key = format!("kc1:deezer:artist_detail:{id}");
        cached(self.cache.as_ref(), &key, TTL_DEEZER_DETAIL, async {
            let Some(resp) = self
                .http
                .get::<ArtistDetailResponse>(&format!("/artist/{id}"))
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
            let Some(artist_id) = resp.id else {
                return Err(RemoteError::Unreadable {
                    service: "Deezer",
                    detail: "artist missing id".into(),
                }
                .into());
            };
            let Some(name) = resp.name else {
                return Err(RemoteError::Unreadable {
                    service: "Deezer",
                    detail: "artist missing name".into(),
                }
                .into());
            };

            Ok(Some(DeezerArtistDetail {
                id: artist_id,
                name,
                picture_medium: resp.picture_medium,
                picture_big: resp.picture_big,
                nb_fan: resp.nb_fan,
                nb_album: resp.nb_album,
            }))
        })
        .await
    }

    pub async fn artist_albums(
        &self,
        id: u64,
        limit: usize,
    ) -> Result<Vec<DeezerArtistAlbum>, KnowledgeError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.artist_albums_with(&self.http, id, limit).await
    }

    async fn artist_albums_with(
        &self,
        http: &PoliteClient,
        id: u64,
        limit: usize,
    ) -> Result<Vec<DeezerArtistAlbum>, KnowledgeError> {
        let key = format!("kc1:deezer:artist_albums:{id}:{limit}");
        cached(self.cache.as_ref(), &key, TTL_DEEZER_DETAIL, async {
            self.list_with(http, &format!("/artist/{id}/albums?limit={limit}"))
                .await
        })
        .await
    }

    /// Deezer finds albums without their dates, so those of the first artists come from their
    /// discographies. One that takes longer than a moment goes on for the next search, and until
    /// then its albums go without their year.
    async fn date_found_albums(&self, albums: &mut [CatalogAlbum]) {
        const ARTISTS: usize = 2;
        const WAIT: Duration = Duration::from_millis(300);
        let mut artists: Vec<String> = Vec::new();
        for id in albums.iter().filter_map(|album| album.artist_id.as_ref()) {
            if !artists.contains(id) {
                artists.push(id.clone());
            }
        }
        let asked = artists.into_iter().take(ARTISTS).filter_map(|artist| {
            let id = artist.strip_prefix("deezer:artist:")?.parse().ok()?;
            let client = self.clone();
            let albums = tokio::spawn(async move {
                let http = &client.interactive_http;
                client.artist_albums_with(http, id, ALBUMS_LIMIT).await
            });
            Some(async move {
                let found = tokio::time::timeout(WAIT, albums).await;
                let found = found.ok().and_then(Result::ok).and_then(Result::ok);
                (artist, found.unwrap_or_default())
            })
        });
        for (artist, discography) in futures::future::join_all(asked).await {
            date_albums(albums, &artist, &discography);
        }
    }

    pub async fn artist_top_tracks(
        &self,
        id: u64,
        limit: usize,
    ) -> Result<Vec<DeezerSearchTrack>, KnowledgeError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let key = format!("kc1:deezer:artist_top:{id}:{limit}");
        cached(self.cache.as_ref(), &key, TTL_DEEZER_DETAIL, async {
            self.list(&format!("/artist/{id}/top?limit={limit}")).await
        })
        .await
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

    /// Unified catalog search across tracks, albums, and artists, ranked and deduplicated
    /// through the canonical catalog ranking engine. Uses `tokio::join!` so partial results
    /// succeed if at least one of the three endpoints responds, returning an error only when
    /// all three fail.
    pub async fn search_unified(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<UnifiedCatalogSearch, KnowledgeError> {
        let trimmed = bound_query(query);
        if trimmed.is_empty() || limit == 0 {
            return Ok(UnifiedCatalogSearch {
                query: trimmed.to_string(),
                provider: CatalogProvider::Deezer,
                fallback_used: false,
                tracks: Vec::new(),
                albums: Vec::new(),
                artists: Vec::new(),
                unanswered: Vec::new(),
                stage: 0,
                pending: Vec::new(),
            });
        }

        let (tracks_res, albums_res, artists_res) = tokio::join!(
            self.search_tracks_with(&self.interactive_http, trimmed, 50),
            self.search_albums_with(&self.interactive_http, trimmed, 25),
            self.search_artists_with(&self.interactive_http, trimmed, 15),
        );

        let (raw_tracks, raw_albums, raw_artists, unanswered) =
            match (tracks_res, albums_res, artists_res) {
                (Err(e_tracks), Err(_), Err(_)) => return Err(e_tracks),
                (tracks, albums, artists) => {
                    let mut unanswered = Vec::new();
                    (
                        heard(CatalogSection::Tracks, tracks, &mut unanswered),
                        heard(CatalogSection::Albums, albums, &mut unanswered),
                        heard(CatalogSection::Artists, artists, &mut unanswered),
                        unanswered,
                    )
                }
            };

        let mut albums = rank_and_dedup_deezer_albums(trimmed, raw_albums, limit);
        self.date_found_albums(&mut albums).await;
        Ok(UnifiedCatalogSearch {
            query: trimmed.to_string(),
            provider: CatalogProvider::Deezer,
            fallback_used: false,
            tracks: rank_and_dedup_deezer_tracks(trimmed, raw_tracks, limit),
            albums,
            artists: rank_and_dedup_deezer_artists(trimmed, raw_artists, limit),
            unanswered,
            stage: 0,
            pending: Vec::new(),
        })
    }

    pub async fn get_catalog_album_detail(
        &self,
        id: u64,
    ) -> Result<Option<CatalogAlbumDetail>, KnowledgeError> {
        let Some(detail) = self.album_detail(id).await? else {
            return Ok(None);
        };

        let album_id = format!("deezer:album:{}", detail.id);
        let artist_id = format!("deezer:artist:{}", detail.artist.id);
        let release_date = clean_release_date(detail.release_date);
        let album_cover = pick_url(detail.cover_big.clone(), detail.cover_medium.clone());
        let track_cover = pick_url(detail.cover_medium, detail.cover_big);
        let track_count = detail
            .nb_tracks
            .or_else(|| (!detail.tracks.is_empty()).then_some(detail.tracks.len() as u32));

        let album = CatalogAlbum {
            id: album_id.clone(),
            title: detail.title.clone(),
            artist: detail.artist.name,
            artist_id: Some(artist_id),
            release_date: release_date.clone(),
            first_release_date: release_date.clone(),
            cover_url: album_cover,
            mbid: None,
            release_types: map_record_type(detail.record_type.as_deref()),
            track_count,
            provider: CatalogProvider::Deezer,
            release_group_mbid: None,
            country: None,
            format: None,
            edition: None,
        };

        let tracks = detail
            .tracks
            .into_iter()
            .map(|t| {
                let variant = classify_track_variant(
                    &t.artist.name,
                    &t.title,
                    Some(&detail.title),
                    None,
                    false,
                );
                CatalogTrack {
                    id: format!("deezer:track:{}", t.id),
                    title: t.title,
                    artist: t.artist.name,
                    artist_id: Some(format!("deezer:artist:{}", t.artist.id)),
                    album_id: Some(album_id.clone()),
                    album_title: Some(detail.title.clone()),
                    release_date: release_date.clone(),
                    duration: format_duration_secs(t.duration),
                    duration_secs: (t.duration > 0).then_some(t.duration),
                    mbid: None,
                    release_mbid: None,
                    cover_url: track_cover.clone(),
                    variant_label: variant.label().map(str::to_string),
                    provider: CatalogProvider::Deezer,
                    key: None,
                    disc: None,
                    position: None,
                    release_group_mbid: None,
                }
            })
            .collect();

        Ok(Some(CatalogAlbumDetail { album, tracks }))
    }

    pub async fn get_album_with_tracks(
        &self,
        id: u64,
    ) -> Result<Option<AlbumWithTracks>, KnowledgeError> {
        let Some(detail) = self.get_catalog_album_detail(id).await? else {
            return Ok(None);
        };
        Ok(Some(AlbumWithTracks {
            album: detail.album.to_album(),
            tracks: detail.tracks.iter().map(CatalogTrack::to_track).collect(),
        }))
    }

    pub async fn get_artist_catalog(
        &self,
        id: u64,
    ) -> Result<Option<ArtistCatalog>, KnowledgeError> {
        const TOP_TRACKS_LIMIT: usize = 25;

        let Some(detail) = self.artist_detail(id).await? else {
            return Ok(None);
        };
        let (raw_top, raw_albums) = tokio::try_join!(
            self.artist_top_tracks(id, TOP_TRACKS_LIMIT),
            self.artist_albums(id, ALBUMS_LIMIT),
        )?;

        let complete = raw_albums.len() < ALBUMS_LIMIT;
        let top_tracks = dedup_artist_top_tracks(raw_top, TOP_TRACKS_LIMIT);
        let albums = dedup_and_order_artist_albums(detail.id, &detail.name, raw_albums);

        let artist = CatalogArtist {
            id: format!("deezer:artist:{}", detail.id),
            name: detail.name,
            disambiguation: None,
            picture_url: pick_url(detail.picture_big, detail.picture_medium),
            fan_count: detail.nb_fan,
            mbid: None,
            provider: CatalogProvider::Deezer,
        };

        Ok(Some(ArtistCatalog {
            artist,
            provider: CatalogProvider::Deezer,
            others: Vec::new(),
            top_tracks,
            albums,
            albums_complete: complete,
            singles_complete: complete,
        }))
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
        self.list_with(&self.http, path).await
    }

    async fn list_with<T: DeserializeOwned>(
        &self,
        http: &PoliteClient,
        path: &str,
    ) -> Result<Vec<T>, KnowledgeError> {
        let Some(envelope) = http.get::<Envelope<T>>(path).await? else {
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

/// The rows of one kind, or a note that Deezer said nothing about it.
fn heard<T>(
    section: CatalogSection,
    answer: Result<Vec<T>, KnowledgeError>,
    unanswered: &mut Vec<CatalogSection>,
) -> Vec<T> {
    answer.unwrap_or_else(|e| {
        tracing::warn!("Deezer did not answer about {section:?}, going on without: {e}");
        unanswered.push(section);
        Vec::new()
    })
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
    async fn search_endpoints_deserialize_and_cache_with_search_ttl() {
        let tracks_json = r#"{
            "data": [{
                "id": 101,
                "title": "(Don't Fear) The Reaper",
                "title_short": "(Don't Fear) The Reaper",
                "duration": 308,
                "rank": 415000,
                "artist": {"id": 55, "name": "Blue Öyster Cult", "picture_medium": "https://img/a.jpg"},
                "album": {"id": 99, "title": "Agents Of Fortune", "cover_medium": "https://img/m.jpg", "cover_big": "https://img/b.jpg"}
            }]
        }"#;
        let albums_json = r#"{
            "data": [{
                "id": 99,
                "title": "Agents Of Fortune",
                "cover_medium": "https://img/m.jpg",
                "cover_big": "https://img/b.jpg",
                "nb_tracks": 10,
                "record_type": "album",
                "artist": {"id": 55, "name": "Blue Öyster Cult"}
            }]
        }"#;
        let artists_json = r#"{
            "data": [{
                "id": 55,
                "name": "Blue Öyster Cult",
                "picture_medium": "https://img/pm.jpg",
                "picture_big": "https://img/pb.jpg",
                "nb_fan": 550000,
                "nb_album": 28
            }]
        }"#;

        let (base, seen) = serve(vec![ok(tracks_json), ok(albums_json), ok(artists_json)]);
        let cache = Arc::new(MemoryCache::default());
        let dz = DeezerClient::new(&base, Pace::immediate(), cache.clone()).unwrap();

        let tracks = dz.search_tracks("Blue Oyster Cult", 50).await.unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 101);
        assert_eq!(tracks[0].duration, 308);
        assert_eq!(tracks[0].rank, 415_000);
        assert_eq!(tracks[0].album.title, "Agents Of Fortune");

        let albums = dz.search_albums("Blue Oyster Cult", 25).await.unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].nb_tracks, Some(10));
        assert_eq!(albums[0].record_type.as_deref(), Some("album"));

        let artists = dz.search_artists("Blue Oyster Cult", 15).await.unwrap();
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].nb_fan, Some(550_000));
        assert_eq!(artists[0].nb_album, Some(28));

        // Second call hits cache without another HTTP request.
        let cached_tracks = dz.search_tracks("blue öyster cult", 50).await.unwrap();
        assert_eq!(cached_tracks, tracks);

        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].target, "/search/track?q=Blue+Oyster+Cult&limit=50");
        assert_eq!(requests[1].target, "/search/album?q=Blue+Oyster+Cult&limit=25");
        assert_eq!(
            requests[2].target,
            "/search/artist?q=Blue+Oyster+Cult&limit=15"
        );
        assert_eq!(
            cache.ttls(),
            vec![
                (
                    "kc1:deezer:search:track:blue oyster cult:50".to_string(),
                    TTL_DEEZER_SEARCH
                ),
                (
                    "kc1:deezer:search:album:blue oyster cult:25".to_string(),
                    TTL_DEEZER_SEARCH
                ),
                (
                    "kc1:deezer:search:artist:blue oyster cult:15".to_string(),
                    TTL_DEEZER_SEARCH
                ),
            ]
        );
    }

    #[tokio::test]
    async fn album_detail_and_no_data_800_and_conversions() {
        let album_json = r#"{
            "id": 99,
            "title": "Agents Of Fortune",
            "cover_medium": "https://img/m.jpg",
            "cover_big": "https://img/b.jpg",
            "release_date": "1976-05-21",
            "record_type": "album",
            "nb_tracks": 2,
            "artist": {"id": 55, "name": "Blue Öyster Cult", "picture_medium": "https://img/a.jpg"},
            "tracks": {
                "data": [
                    {"id": 101, "title": "(Don't Fear) The Reaper", "duration": 308, "artist": {"id": 55, "name": "Blue Öyster Cult"}},
                    {"id": 102, "title": "E.T.I. (Extra Terrestrial Intelligence)", "duration": 223, "artist": {"id": 55, "name": "Blue Öyster Cult"}}
                ]
            }
        }"#;
        let no_data = include_str!("fixtures/radio_no_data.json");

        let (base, seen) = serve(vec![ok(album_json), ok(no_data)]);
        let cache = Arc::new(MemoryCache::default());
        let dz = DeezerClient::new(&base, Pace::immediate(), cache.clone()).unwrap();

        let catalog = dz.get_catalog_album_detail(99).await.unwrap().unwrap();
        assert_eq!(catalog.album.id, "deezer:album:99");
        assert_eq!(catalog.album.artist_id.as_deref(), Some("deezer:artist:55"));
        assert_eq!(catalog.album.release_date.as_deref(), Some("1976-05-21"));
        assert_eq!(catalog.album.release_types, Some(vec!["Album".into()]));
        assert_eq!(catalog.album.track_count, Some(2));
        assert_eq!(catalog.tracks.len(), 2);
        assert_eq!(catalog.tracks[0].id, "deezer:track:101");
        assert_eq!(catalog.tracks[0].album_id.as_deref(), Some("deezer:album:99"));
        assert_eq!(catalog.tracks[0].duration.as_deref(), Some("05:08"));
        assert_eq!(catalog.tracks[0].duration_secs, Some(308));
        assert_eq!(catalog.tracks[0].mbid, None);

        // Uses cached album detail for AlbumWithTracks conversion.
        let legacy = dz.get_album_with_tracks(99).await.unwrap().unwrap();
        assert_eq!(legacy.album.id, "deezer:album:99");
        assert_eq!(legacy.tracks.len(), 2);
        assert_eq!(legacy.tracks[0].duration.as_deref(), Some("05:08"));

        // Error 800 (NO_DATA) returns Ok(None).
        assert_eq!(dz.album_detail(40404).await.unwrap(), None);
        assert_eq!(seen.lock().unwrap().len(), 2);
        assert_eq!(seen.lock().unwrap()[0].target, "/album/99");
        assert_eq!(seen.lock().unwrap()[1].target, "/album/40404");
        assert_eq!(
            cache.ttls(),
            vec![
                ("kc2:deezer:album:99".to_string(), TTL_DEEZER_DETAIL),
                ("kc2:deezer:album:40404".to_string(), TTL_DEEZER_DETAIL),
            ]
        );
    }

    #[tokio::test]
    async fn artist_catalog_and_unified_search_use_mock_http_and_rank_results() {
        use crate::test_http::serve_fn;

        let (base, seen) = serve_fn(|req| match req.target.as_str() {
            "/artist/55" => ok(r#"{
                "id": 55,
                "name": "Blue Öyster Cult",
                "picture_medium": "https://img/pm.jpg",
                "picture_big": "https://img/pb.jpg",
                "nb_fan": 550000,
                "nb_album": 28
            }"#),
            "/artist/55/top?limit=25" => ok(r#"{
                "data": [
                    {
                        "id": 201,
                        "title": "(Don't Fear) The Reaper",
                        "duration": 308,
                        "rank": 737000,
                        "artist": {"id": 55, "name": "Blue Öyster Cult"},
                        "album": {"id": 900, "title": "The Essential Blue Öyster Cult"}
                    },
                    {
                        "id": 202,
                        "title": "(Don't Fear) The Reaper",
                        "duration": 308,
                        "rank": 415000,
                        "artist": {"id": 55, "name": "Blue Öyster Cult"},
                        "album": {"id": 99, "title": "Agents Of Fortune"}
                    }
                ]
            }"#),
            "/artist/55/albums?limit=100" => ok(r#"{
                "data": [
                    {"id": 900, "title": "The Essential Blue Öyster Cult", "release_date": "2003-01-01", "record_type": "compile"},
                    {"id": 99, "title": "Agents Of Fortune", "release_date": "1976-05-21", "record_type": "album"},
                    {"id": 100, "title": "Fire of Unknown Origin", "release_date": "1981-06-01", "record_type": "album"},
                    {"id": 101, "title": "Burnin' for You", "release_date": "1981-07-01", "record_type": "single"}
                ]
            }"#),
            "/artist/999" => ok(include_str!("fixtures/radio_no_data.json")),
            t if t.starts_with("/search/track?") => ok(r#"{
                "data": [
                    {
                        "id": 1,
                        "title": "(Don't Fear) The Reaper",
                        "duration": 308,
                        "rank": 737000,
                        "artist": {"id": 55, "name": "Blue Öyster Cult"},
                        "album": {"id": 900, "title": "The Essential Blue Öyster Cult"}
                    },
                    {
                        "id": 2,
                        "title": "(Don't Fear) The Reaper",
                        "duration": 308,
                        "rank": 415000,
                        "artist": {"id": 55, "name": "Blue Öyster Cult"},
                        "album": {"id": 99, "title": "Agents Of Fortune"}
                    },
                    {
                        "id": 3,
                        "title": "(Don't Fear) The Reaper (In the Style of Blue Oyster Cult)",
                        "duration": 305,
                        "rank": 800000,
                        "artist": {"id": 77, "name": "ProSource Karaoke"},
                        "album": {"id": 770, "title": "Karaoke Hits"}
                    }
                ]
            }"#),
            t if t.starts_with("/search/album?") => ok(r#"{
                "data": [
                    {
                        "id": 900,
                        "title": "The Essential Blue Öyster Cult",
                        "nb_tracks": 32,
                        "record_type": "compile",
                        "artist": {"id": 55, "name": "Blue Öyster Cult"}
                    },
                    {
                        "id": 99,
                        "title": "Agents Of Fortune",
                        "nb_tracks": 10,
                        "record_type": "album",
                        "artist": {"id": 55, "name": "Blue Öyster Cult"}
                    }
                ]
            }"#),
            t if t.starts_with("/search/artist?") => ok(r#"{
                "data": [
                    {"id": 10, "name": "Deep Purple", "nb_fan": 3500000, "nb_album": 45},
                    {"id": 55, "name": "Blue Öyster Cult", "nb_fan": 550000, "nb_album": 28}
                ]
            }"#),
            other => panic!("unexpected target: {other}"),
        });

        let dz = client(&base);

        // Artist catalog
        let cat = dz.get_artist_catalog(55).await.unwrap().unwrap();
        assert_eq!(cat.artist.id, "deezer:artist:55");
        assert_eq!(cat.artist.fan_count, Some(550_000));
        assert!(cat.albums_complete);
        assert!(cat.singles_complete);
        assert_eq!(cat.top_tracks.len(), 1);
        assert_eq!(
            cat.top_tracks[0].album_title.as_deref(),
            Some("Agents Of Fortune")
        );
        // Albums & EPs newest first, then singles, then compilations
        let titles: Vec<&str> = cat.albums.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Fire of Unknown Origin",
                "Agents Of Fortune",
                "Burnin' for You",
                "The Essential Blue Öyster Cult"
            ]
        );
        assert_eq!(dz.get_artist_catalog(999).await.unwrap(), None);

        // Unified search
        let unified = dz.search_unified("Blue Oyster Cult", 10).await.unwrap();
        assert_eq!(unified.provider, CatalogProvider::Deezer);
        assert!(!unified.fallback_used);
        assert_eq!(unified.tracks.len(), 1);
        assert_eq!(
            unified.tracks[0].album_title.as_deref(),
            Some("Agents Of Fortune")
        );
        assert_eq!(unified.albums[0].title, "Agents Of Fortune");
        // The search itself does not date its albums. The discography is known already here.
        assert_eq!(unified.albums[0].release_date.as_deref(), Some("1976-05-21"));
        assert_eq!(unified.artists[0].name, "Blue Öyster Cult");
        assert_eq!(seen.lock().unwrap().len(), 7);
    }

    #[tokio::test]
    async fn search_queries_and_cache_keys_are_bounded_at_utf8_char_boundaries() {
        let (base, seen) = serve(vec![ok(r#"{"data": []}"#)]);
        let cache = Arc::new(MemoryCache::default());
        let dz = DeezerClient::new(&base, Pace::immediate(), cache.clone()).unwrap();

        let huge_query = "é".repeat(4_000);
        let tracks = dz.search_tracks(&huge_query, 10).await.unwrap();
        assert!(tracks.is_empty());

        let target = &seen.lock().unwrap()[0].target;
        let expected_q = encode_query(&"é".repeat(MAX_QUERY_CHARS));
        assert_eq!(target, &format!("/search/track?q={expected_q}&limit=10"));

        let ttls = cache.ttls();
        assert_eq!(ttls.len(), 1);
        assert!(
            ttls[0].0.contains(":sha256:"),
            "long cache key should be hashed: {}",
            ttls[0].0
        );
        assert!(ttls[0].0.len() <= 220, "cache key too long: {}", ttls[0].0.len());
    }

    #[tokio::test]
    async fn found_albums_are_dated_from_their_artists_and_stay_without_a_discography() {
        use crate::test_http::serve_fn;

        let (base, seen) = serve_fn(|req| match req.target.as_str() {
            t if t.starts_with("/search/album?") => ok(r#"{
                "data": [
                    {"id": 1, "title": "Harbor", "artist": {"id": 7, "name": "Static Harbor"}},
                    {"id": 2, "title": "Harbor Lights (Deluxe)", "artist": {"id": 7, "name": "Static Harbor"}},
                    {"id": 3, "title": "Harbor", "artist": {"id": 8, "name": "Mira Vale"}},
                    {"id": 4, "title": "Quiet Harbor", "artist": {"id": 7, "name": "Static Harbor"}}
                ]
            }"#),
            t if t.starts_with("/search/") => ok(r#"{"data": []}"#),
            "/artist/7/albums?limit=100" => ok(r#"{
                "data": [
                    {"id": 1, "title": "Harbor", "release_date": "2019-05-10"},
                    {"id": 9, "title": "Harbor Lights", "release_date": "2021-02-01"},
                    {"id": 10, "title": "Quiet Harbor (Remastered)", "release_date": "2022-04-08"},
                    {"id": 11, "title": "Quiet Harbor", "release_date": "2009-04-08"}
                ]
            }"#),
            "/artist/8/albums?limit=100" => Reply { status: 404, body: String::new() },
            other => panic!("unexpected target: {other}"),
        });
        let dz = client(&base);
        let found = dz.search_unified("harbor", 10).await.unwrap();
        let mut dated: Vec<_> = (found.albums.iter())
            .map(|album| (album.id.as_str(), album.release_date.as_deref()))
            .collect();
        dated.sort_unstable();
        assert_eq!(
            dated,
            [
                ("deezer:album:1", Some("2019-05-10")),
                ("deezer:album:2", Some("2021-02-01")),
                ("deezer:album:3", None),
                ("deezer:album:4", None),
            ],
            "nobody knows which of the two years a third edition has"
        );
        assert_eq!(seen.lock().unwrap().len(), 5, "one discography for each artist");
    }

    #[tokio::test]
    async fn a_slow_discography_holds_nothing_back_and_dates_the_next_search() {
        use crate::test_http::serve_fn;
        use std::sync::mpsc;
        use std::sync::Mutex;

        let (answer, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let (base, seen) = serve_fn(move |req| match req.target.as_str() {
            t if t.starts_with("/search/album?") => ok(r#"{
                "data": [{"id": 1, "title": "Harbor", "artist": {"id": 7, "name": "Static Harbor"}}]
            }"#),
            t if t.starts_with("/search/") => ok(r#"{"data": []}"#),
            _ => {
                let _ = wait.lock().unwrap().recv();
                ok(r#"{"data": [{"id": 1, "title": "Harbor", "release_date": "2019-05-10"}]}"#)
            }
        });
        let dz = client(&base);
        let search = || async { dz.search_unified("harbor", 10).await.unwrap().albums };
        let found = tokio::time::timeout(Duration::from_millis(1000), search()).await;
        let found = found.expect("the search waits for the years");
        assert_eq!(found[0].release_date, None);

        answer.send(()).unwrap();
        for _ in 0..100 {
            if seen.lock().unwrap().iter().any(|req| req.target.starts_with("/artist/7")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut found = search().await;
        for _ in 0..10 {
            if found[0].release_date.is_some() {
                break;
            }
            found = search().await;
        }
        assert_eq!(found[0].release_date.as_deref(), Some("2019-05-10"));
    }

    #[tokio::test]
    async fn search_unified_returns_partial_results_when_one_endpoint_fails() {
        use crate::test_http::serve_fn;

        let (base, _seen) = serve_fn(|req| match req.target.as_str() {
            t if t.starts_with("/search/track?") => ok(r#"{
                "data": [{
                    "id": 101,
                    "title": "Digital Love",
                    "duration": 298,
                    "rank": 500000,
                    "artist": {"id": 27, "name": "Daft Punk"},
                    "album": {"id": 302127, "title": "Discovery"}
                }]
            }"#),
            t if t.starts_with("/search/album?") => Reply {
                status: 503,
                body: "Service Unavailable".into(),
            },
            t if t.starts_with("/search/artist?") => ok(r#"{
                "data": [{"id": 27, "name": "Daft Punk", "nb_fan": 4000000, "nb_album": 32}]
            }"#),
            other => panic!("unexpected target: {other}"),
        });

        let dz = client(&base);
        let res = dz.search_unified("Daft Punk", 10).await.unwrap();
        assert_eq!(res.tracks.len(), 1);
        assert_eq!(res.tracks[0].title, "Digital Love");
        assert!(res.albums.is_empty());
        assert_eq!(res.artists.len(), 1);
        assert_eq!(res.artists[0].name, "Daft Punk");
        assert_eq!(res.unanswered, [CatalogSection::Albums]);
    }

    #[tokio::test]
    async fn search_unified_returns_error_when_all_three_endpoints_fail() {
        use crate::test_http::serve_fn;

        let (base, _seen) = serve_fn(|_req| Reply {
            status: 503,
            body: "Service Unavailable".into(),
        });

        let dz = client(&base);
        let err = dz.search_unified("Daft Punk", 10).await.unwrap_err();
        assert!(
            matches!(
                err,
                KnowledgeError::Remote(RemoteError::Unavailable {
                    service: "Deezer",
                    ..
                })
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn album_detail_paginates_tracks_across_multiple_pages() {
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
        let detail = dz.album_detail(777).await.unwrap().unwrap();
        assert_eq!(detail.nb_tracks, Some(60));
        assert_eq!(detail.tracks.len(), 60);
        assert_eq!(detail.tracks[0].title, "Box Set Track 1");
        assert_eq!(detail.tracks[24].title, "Box Set Track 25");
        assert_eq!(detail.tracks[25].title, "Box Set Track 26");
        assert_eq!(detail.tracks[59].title, "Box Set Track 60");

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
        assert_eq!(shared.title, detail.title);
        assert_eq!(shared.truncated_note, None);
        assert!(shared
            .tracks
            .iter()
            .map(|t| &t.title)
            .eq(detail.tracks.iter().map(|t| &t.title)));
    }

    #[tokio::test]
    async fn empty_second_album_page_blocks_share_and_acquisition_without_caching_a_partial_list() {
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
        let dz = client(&base);
        let err = dz.get_catalog_album_detail(777).await.unwrap_err();
        assert!(matches!(
            err,
            KnowledgeError::IncompleteDeezerAlbum { received: 1, total: Some(60) }
        ));
        let err = dz.get_album_with_tracks(777).await.unwrap_err();
        assert!(err.to_string().contains("1 of 60"), "{err}");
        let err = fetch_album_from(&base, "777", "https://www.deezer.com/album/777", false)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("1 of 60"), "{err}");
        assert_eq!(seen.lock().unwrap().len(), 6);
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
        let err = client(&base).album_detail(777).await.unwrap_err();
        assert!(matches!(
            err,
            KnowledgeError::IncompleteDeezerAlbum { received: 1, total: None }
        ));
    }

    #[tokio::test]
    async fn album_detail_pagination_respects_page_cap_and_rejects_foreign_next_path() {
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
        let err = dz.album_detail(888).await.unwrap_err();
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
