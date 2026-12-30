use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use shared::catalog_search::{CatalogAnswer, CATALOG_WAIT_SECS};
use shared::failure::Failure;
use shared::metadata::{
    Album as WireAlbum, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogArtist,
    CatalogProvider, CatalogTrack, UnifiedCatalogSearch,
};
use shared::search_norm::{
    album_dedup_key, base_song_title_key, canonical_artist_key, classify_track_variant,
    fold_search_text, track_dedup_key, TrackVariantKind,
};
use shared::standing::has_whole_album;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::RwLock;

const MAX_SEARCH_TOKENS: usize = 16;

use crate::audio_storage::AudioStorage;
use crate::error::{CoreError, CoreResult};
use crate::models::{
    LocalAlbum, LocalArtist, LocalTrack, RemoteAlbumDetail, RemoteArtistDetail, RemoteCatalogAlbum,
    RemoteCatalogArtist, RemoteCatalogResults, RemoteCatalogTrack, SearchResults, SoulbeetAuth,
};

/// Sub-millisecond local FTS5 search engine paired with online Soulbeet unified catalog search,
/// album detail, artist discography, and 1-tap remote album download.
/// Completely suppresses remote queries when `offline_only == true`.
#[derive(Clone)]
pub struct SearchEngine {
    pool: SqlitePool,
    audio_storage: AudioStorage,
    http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
}

impl SearchEngine {
    pub fn new(
        pool: SqlitePool,
        http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> Self {
        Self {
            pool,
            audio_storage: AudioStorage::default(),
            http,
            soulbeet_base_url: crate::normalize_base_url(soulbeet_base_url),
            soulbeet_auth,
        }
    }

    pub(crate) fn with_audio_storage(mut self, audio_storage: AudioStorage) -> Self {
        self.audio_storage = audio_storage;
        self
    }

    /// Runs an instant local-only search (SQLite FTS5 tracks + local albums + local artists)
    /// with zero network calls.
    pub async fn search_local(
        &self,
        raw_query: &str,
        limit: usize,
        offline_only: bool,
    ) -> CoreResult<SearchResults> {
        let start = Instant::now();
        let trimmed = raw_query.trim();
        let cap = limit.clamp(1, 100);

        if trimmed.is_empty() {
            return Ok(SearchResults {
                query: String::new(),
                offline_only,
                elapsed_ms: 0,
                local_tracks: Vec::new(),
                local_albums: Vec::new(),
                local_artists: Vec::new(),
                remote_tracks: Vec::new(),
                remote_albums: Vec::new(),
                remote_artists: Vec::new(),
                remote_provider: None,
                remote_fallback_used: false,
            });
        }

        let excluded = self
            .audio_storage
            .offline_exclusions(&self.pool, offline_only)
            .await?;
        let local_tracks = self
            .search_tracks_filtered(trimmed, cap as i64, excluded.as_deref())
            .await?;
        let local_albums = self
            .search_local_albums(trimmed, cap, excluded.as_deref())
            .await?;
        let local_artists = self
            .search_local_artists(trimmed, cap, excluded.as_deref())
            .await?;

        Ok(SearchResults {
            query: trimmed.to_string(),
            offline_only,
            elapsed_ms: start.elapsed().as_millis() as u64,
            local_tracks,
            local_albums,
            local_artists,
            remote_tracks: Vec::new(),
            remote_albums: Vec::new(),
            remote_artists: Vec::new(),
            remote_provider: None,
            remote_fallback_used: false,
        })
    }

    /// Runs a remote unified catalog search (`POST /api/metadata/search/unified`) and filters out
    /// tracks and albums already owned in the local SQLite mirror using canonical normalization.
    ///
    /// Empty only for a blank query and when the catalog has nothing: without a server or in
    /// Offline Only it is an error.
    ///
    /// With `seen`, the `stage` already shown, the server may answer before everything is looked
    /// up.
    pub async fn search_remote(
        &self,
        raw_query: &str,
        provider: Option<CatalogProvider>,
        limit: usize,
        offline_only: bool,
        seen: Option<u32>,
    ) -> CoreResult<RemoteCatalogResults> {
        let trimmed = raw_query.trim();
        if offline_only {
            return Err(CoreError::Offline("the catalog needs the server".into()));
        }
        if trimmed.is_empty() {
            return Ok(RemoteCatalogResults {
                query: String::new(),
                provider: provider.map(|p| p.as_str().to_string()).unwrap_or_default(),
                fallback_used: false,
                tracks: Vec::new(),
                albums: Vec::new(),
                artists: Vec::new(),
                owned_tracks: 0,
                owned_albums: 0,
                unanswered: Vec::new(),
                stage: 0,
                pending: Vec::new(),
            });
        }
        let base = self
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let auth_header = {
            let guard = self.soulbeet_auth.read().await;
            guard.as_ref().map(SoulbeetAuth::header_name_and_value)
        };
        let (header_name, header_val) =
            auth_header.ok_or(CoreError::NotConfigured("soulbeet_auth"))?;

        let cap = limit.clamp(1, 100);
        let url = format!("{}/api/metadata/search/unified", base.trim_end_matches('/'));
        let resp = self
            .http
            .post(&url)
            .header(header_name, header_val)
            .timeout(Duration::from_secs(CATALOG_WAIT_SECS))
            .json(&json!({
                "input": {
                    "query": trimmed,
                    "provider": provider,
                    "limit": cap,
                    "seen": seen,
                }
            }))
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }

        let payload: UnifiedCatalogSearch = resp.json().await?;
        let raw_tracks: Vec<RemoteCatalogTrack> =
            payload.tracks.into_iter().map(Into::into).collect();
        let raw_albums: Vec<RemoteCatalogAlbum> =
            payload.albums.into_iter().map(Into::into).collect();
        let artists: Vec<RemoteCatalogArtist> = payload
            .artists
            .into_iter()
            .map(Into::into)
            .take(cap)
            .collect();

        let (all_tracks, all_albums) = (raw_tracks.len(), raw_albums.len());
        let mut tracks = self.deduplicate_remote_tracks(raw_tracks).await?;
        let mut albums = self.deduplicate_remote_albums(raw_albums).await?;
        let owned_tracks = all_tracks - tracks.len();
        let owned_albums = all_albums - albums.len();
        tracks.truncate(cap);
        albums.truncate(cap);

        Ok(RemoteCatalogResults {
            query: if payload.query.is_empty() {
                trimmed.to_string()
            } else {
                payload.query
            },
            provider: payload.provider.as_str().to_string(),
            fallback_used: payload.fallback_used,
            tracks,
            albums,
            artists,
            owned_tracks,
            owned_albums,
            unanswered: payload.unanswered,
            stage: payload.stage,
            pending: payload.pending,
        })
    }

    /// Runs a unified search: instant local FTS5 tracks + albums + artists, optionally merged
    /// with Soulbeet remote catalog results when `offline_only` is false.
    pub async fn search(
        &self,
        raw_query: &str,
        limit: usize,
        offline_only: bool,
    ) -> CoreResult<SearchResults> {
        let start = Instant::now();
        let mut results = self.search_local(raw_query, limit, offline_only).await?;
        if results.query.is_empty() {
            return Ok(results);
        }

        if !offline_only {
            let remote = self.search_remote(&results.query, None, limit, false, None);
            match remote.await {
                Ok(remote) => {
                    results.remote_tracks = remote.tracks;
                    results.remote_albums = remote.albums;
                    results.remote_artists = remote.artists;
                    results.remote_provider =
                        (!remote.provider.is_empty()).then_some(remote.provider);
                    results.remote_fallback_used = remote.fallback_used;
                }
                Err(err) => {
                    tracing::warn!(
                        query = %results.query,
                        "remote unified catalog search failed: {err}"
                    );
                }
            }
        }

        results.elapsed_ms = start.elapsed().as_millis() as u64;
        Ok(results)
    }

    /// Fetches full remote album detail (album metadata + ordered tracklist) via
    /// `POST /api/metadata/album/detail`.
    pub async fn get_remote_album(&self, album_id: &str) -> CoreResult<RemoteAlbumDetail> {
        let trimmed = album_id.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "album_id must not be empty".to_string(),
            ));
        }
        let base = self
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let url = format!("{}/api/metadata/album/detail", base.trim_end_matches('/'));
        let mut req = self.http.post(&url).json(&json!({
            "input": {
                "id": trimmed,
            }
        }));
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        let detail: CatalogAlbumDetail = resp.json().await?;
        Ok(RemoteAlbumDetail {
            album: detail.album.into(),
            tracks: detail.tracks.into_iter().map(Into::into).collect(),
        })
    }

    /// Fetches full remote artist detail (artist info + disambiguation list + top tracks +
    /// discography) via `POST /api/metadata/artist`. `seen` is the `stage` already shown.
    pub async fn get_remote_artist(
        &self,
        artist_id: &str,
        name: Option<&str>,
        seen: u32,
    ) -> CoreResult<Option<RemoteArtistDetail>> {
        let trimmed = artist_id.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "artist_id must not be empty".to_string(),
            ));
        }
        let base = self
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let url = format!("{}/api/metadata/artist", base.trim_end_matches('/'));
        let mut req = self.http.post(&url).json(&json!({
            "input": {
                "id": trimmed,
                "name": name.map(str::trim).filter(|s| !s.is_empty()),
                "seen": seen,
            }
        }));
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        let catalog: Option<ArtistCatalog> = resp.json().await?;
        Ok(catalog.map(|c| RemoteArtistDetail {
            artist: c.artist.into(),
            provider: c.provider.as_str().to_string(),
            others: c.others.into_iter().map(Into::into).collect(),
            top_tracks: c.top_tracks.into_iter().map(Into::into).collect(),
            albums: c.albums.into_iter().map(Into::into).collect(),
            albums_complete: c.albums_complete,
            singles_complete: c.singles_complete,
            stage: c.stage,
            pending: c.pending,
        }))
    }

    /// Triggers a 1-tap server-side album download via `POST /api/download/album` and returns
    /// the spawned `batch_id`.
    pub async fn download_remote_album(&self, album: &RemoteCatalogAlbum) -> CoreResult<String> {
        if album.id.trim().is_empty() || album.title.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "album id and title must not be empty".to_string(),
            ));
        }
        let base = self
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let url = format!("{}/api/download/album", base.trim_end_matches('/'));
        let mut req = self.http.post(&url).json(&json!({
            "req": {
                "album": WireAlbum::from(album),
                "folder_id": Value::Null,
            }
        }));
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }

        let val: Value = resp.json().await?;
        if let Some(batch_id) = val
            .get("Accepted")
            .and_then(|v| v.get("batch_id"))
            .and_then(Value::as_str)
        {
            return Ok(batch_id.to_string());
        }
        if let Some(why) = val.get("Error") {
            return Err(match Failure::deserialize(why) {
                Ok(why) => CoreError::DownloadRefused(Box::new(why)),
                // A newer server has reasons this app does not know.
                Err(_) => CoreError::ServerHttp {
                    status: status.as_u16(),
                    body: (why.get("message").and_then(Value::as_str))
                        .map_or_else(|| why.to_string(), str::to_string),
                },
            });
        }
        Err(CoreError::ServerHttp {
            status: status.as_u16(),
            body: format!("unexpected /api/download/album response: {val}"),
        })
    }

    pub async fn search_local_tracks(
        &self,
        raw_query: &str,
        limit: i64,
        offline_only: bool,
    ) -> CoreResult<Vec<LocalTrack>> {
        let excluded = self
            .audio_storage
            .offline_exclusions(&self.pool, offline_only)
            .await?;
        self.search_tracks_filtered(raw_query, limit, excluded.as_deref())
            .await
    }

    async fn search_tracks_filtered(
        &self,
        raw_query: &str,
        limit: i64,
        offline_exclusions: Option<&str>,
    ) -> CoreResult<Vec<LocalTrack>> {
        let Some(fts_query) = build_fts5_query(raw_query) else {
            return Ok(Vec::new());
        };

        let mut rows = if let Some(excluded) = offline_exclusions {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM tracks_fts
                INNER JOIN tracks t ON t.rowid = tracks_fts.rowid
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE tracks_fts MATCH ?
                  AND od.track_id NOT IN (SELECT value FROM json_each(?))
                ORDER BY bm25(tracks_fts, 10.0, 6.0, 3.0, 1.0) ASC, t.play_count DESC
                LIMIT ?
                "#,
            )
            .bind(&fts_query)
            .bind(excluded)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM tracks_fts
                INNER JOIN tracks t ON t.rowid = tracks_fts.rowid
                WHERE tracks_fts MATCH ?
                ORDER BY bm25(tracks_fts, 10.0, 6.0, 3.0, 1.0) ASC, t.play_count DESC
                LIMIT ?
                "#,
            )
            .bind(&fts_query)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };
        crate::db::hydrate_tracks_discovery_flags(&self.pool, &mut rows).await?;
        Ok(rows)
    }

    async fn search_local_albums(
        &self,
        trimmed: &str,
        cap: usize,
        offline_exclusions: Option<&str>,
    ) -> CoreResult<Vec<LocalAlbum>> {
        let folded_query = fold_search_text(trimmed);
        let tokens: Vec<&str> = folded_query
            .split_whitespace()
            .take(MAX_SEARCH_TOKENS)
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }

        // Scan only lightweight (id, name, artist_name) columns for diacritic-folded matching,
        // then hydrate at most `cap` full `LocalAlbum` rows.
        let candidates: Vec<(String, String, String)> = if let Some(excluded) = offline_exclusions {
            sqlx::query_as(
                r#"
                SELECT DISTINCT a.id, a.name, a.artist_name
                FROM albums a
                INNER JOIN tracks t ON t.album_id = a.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE od.track_id NOT IN (SELECT value FROM json_each(?))
                ORDER BY a.name COLLATE NOCASE ASC
                "#,
            )
            .bind(excluded)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as("SELECT id, name, artist_name FROM albums ORDER BY name COLLATE NOCASE ASC")
                .fetch_all(&self.pool)
                .await?
        };

        let matched_ids: Vec<String> = candidates
            .into_iter()
            .filter(|(_, name, artist_name)| {
                let haystack = format!(
                    "{} {}",
                    fold_search_text(name),
                    fold_search_text(artist_name)
                );
                tokens.iter().all(|tok| haystack.contains(tok))
            })
            .take(cap)
            .map(|(id, _, _)| id)
            .collect();

        if matched_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut qb = QueryBuilder::<Sqlite>::new("SELECT * FROM albums WHERE id IN (");
        let mut sep = qb.separated(", ");
        for id in &matched_ids {
            sep.push_bind(id);
        }
        sep.push_unseparated(")");
        let rows = qb.build_query_as::<LocalAlbum>().fetch_all(&self.pool).await?;
        let mut by_id: HashMap<String, LocalAlbum> =
            rows.into_iter().map(|a| (a.id.clone(), a)).collect();
        Ok(matched_ids
            .into_iter()
            .filter_map(|id| by_id.remove(&id))
            .collect())
    }

    async fn search_local_artists(
        &self,
        trimmed: &str,
        cap: usize,
        offline_exclusions: Option<&str>,
    ) -> CoreResult<Vec<LocalArtist>> {
        let folded_query = fold_search_text(trimmed);
        let tokens: Vec<&str> = folded_query
            .split_whitespace()
            .take(MAX_SEARCH_TOKENS)
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }

        // Scan only lightweight (id, name) columns for diacritic-folded matching,
        // then hydrate at most `cap` full `LocalArtist` rows.
        let candidates: Vec<(String, String)> = if let Some(excluded) = offline_exclusions {
            sqlx::query_as(
                r#"
                SELECT DISTINCT ar.id, ar.name
                FROM artists ar
                INNER JOIN tracks t ON t.artist_id = ar.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE od.track_id NOT IN (SELECT value FROM json_each(?))
                ORDER BY ar.name COLLATE NOCASE ASC
                "#,
            )
            .bind(excluded)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as("SELECT id, name FROM artists ORDER BY name COLLATE NOCASE ASC")
                .fetch_all(&self.pool)
                .await?
        };

        let matched_ids: Vec<String> = candidates
            .into_iter()
            .filter(|(_, name)| {
                let haystack = fold_search_text(name);
                tokens.iter().all(|tok| haystack.contains(tok))
            })
            .take(cap)
            .map(|(id, _)| id)
            .collect();

        if matched_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut qb = QueryBuilder::<Sqlite>::new("SELECT * FROM artists WHERE id IN (");
        let mut sep = qb.separated(", ");
        for id in &matched_ids {
            sep.push_bind(id);
        }
        sep.push_unseparated(")");
        let rows = qb.build_query_as::<LocalArtist>().fetch_all(&self.pool).await?;
        let mut by_id: HashMap<String, LocalArtist> =
            rows.into_iter().map(|a| (a.id.clone(), a)).collect();
        Ok(matched_ids
            .into_iter()
            .filter_map(|id| by_id.remove(&id))
            .collect())
    }

    async fn deduplicate_remote_tracks(
        &self,
        remote: Vec<RemoteCatalogTrack>,
    ) -> CoreResult<Vec<RemoteCatalogTrack>> {
        if remote.is_empty() {
            return Ok(remote);
        }

        let owned_rows: Vec<(String, String)> =
            sqlx::query_as("SELECT artist_name, title FROM tracks")
                .fetch_all(&self.pool)
                .await?;

        Ok(deduplicate_tracks_against_owned(&owned_rows, remote))
    }

    async fn deduplicate_remote_albums(
        &self,
        remote: Vec<RemoteCatalogAlbum>,
    ) -> CoreResult<Vec<RemoteCatalogAlbum>> {
        if remote.is_empty() {
            return Ok(remote);
        }

        let owned_rows: Vec<(String, String, i64)> =
            sqlx::query_as("SELECT artist_name, name, song_count FROM albums")
                .fetch_all(&self.pool)
                .await?;

        Ok(deduplicate_albums_against_owned(&owned_rows, remote))
    }
}

impl From<CatalogTrack> for RemoteCatalogTrack {
    fn from(t: CatalogTrack) -> Self {
        let duration_secs = t
            .duration_secs
            .or_else(|| t.to_track().duration_secs())
            .unwrap_or(0);
        let year = parse_release_year(t.release_date.as_deref());
        Self {
            id: t.id,
            mbid: t.mbid.unwrap_or_default(),
            release_mbid: t.release_mbid,
            title: t.title,
            artist: t.artist,
            artist_id: t.artist_id,
            album: t.album_title.unwrap_or_default(),
            album_id: t.album_id,
            duration_secs,
            year,
            cover_url: t.cover_url,
            variant_label: t.variant_label,
            provider: t.provider.as_str().to_string(),
            key: t.key,
            disc: t.disc,
            position: t.position,
            release_group_mbid: t.release_group_mbid,
        }
    }
}

impl From<CatalogAlbum> for RemoteCatalogAlbum {
    fn from(a: CatalogAlbum) -> Self {
        Self {
            id: a.id,
            title: a.title,
            artist: a.artist,
            artist_id: a.artist_id,
            release_date: a.release_date.or(a.first_release_date),
            cover_url: a.cover_url,
            mbid: a.mbid,
            release_types: a.release_types.unwrap_or_default(),
            track_count: a.track_count,
            provider: a.provider.as_str().to_string(),
            release_group_mbid: a.release_group_mbid,
            country: a.country,
            format: a.format,
            edition: a.edition,
        }
    }
}

impl From<&RemoteCatalogAlbum> for WireAlbum {
    fn from(album: &RemoteCatalogAlbum) -> Self {
        Self {
            id: album.id.clone(),
            title: album.title.clone(),
            artist: album.artist.clone(),
            release_date: album.release_date.clone(),
            mbid: album.mbid.clone(),
            cover_url: album.cover_url.clone(),
            release_types: (!album.release_types.is_empty()).then(|| album.release_types.clone()),
            first_release_date: None,
        }
    }
}

impl From<CatalogArtist> for RemoteCatalogArtist {
    fn from(a: CatalogArtist) -> Self {
        Self {
            id: a.id,
            name: a.name,
            disambiguation: a.disambiguation,
            picture_url: a.picture_url,
            fan_count: a.fan_count,
            mbid: a.mbid,
            provider: a.provider.as_str().to_string(),
        }
    }
}

fn provider_of(name: &str) -> CatalogProvider {
    if name == CatalogProvider::Musicbrainz.as_str() {
        CatalogProvider::Musicbrainz
    } else {
        CatalogProvider::Deezer
    }
}

impl From<RemoteCatalogTrack> for CatalogTrack {
    fn from(t: RemoteCatalogTrack) -> Self {
        let said = |text: String| Some(text).filter(|text| !text.trim().is_empty());
        Self {
            id: t.id,
            title: t.title,
            artist: t.artist,
            artist_id: t.artist_id,
            album_id: t.album_id,
            album_title: said(t.album),
            release_date: t.year.map(|year| year.to_string()),
            duration: None,
            duration_secs: Some(t.duration_secs).filter(|&secs| secs > 0),
            mbid: said(t.mbid),
            release_mbid: t.release_mbid,
            cover_url: t.cover_url,
            variant_label: t.variant_label,
            provider: provider_of(&t.provider),
            key: t.key,
            disc: t.disc,
            position: t.position,
            release_group_mbid: t.release_group_mbid,
        }
    }
}

impl From<RemoteCatalogAlbum> for CatalogAlbum {
    fn from(a: RemoteCatalogAlbum) -> Self {
        Self {
            id: a.id,
            title: a.title,
            artist: a.artist,
            artist_id: a.artist_id,
            release_date: a.release_date,
            first_release_date: None,
            cover_url: a.cover_url,
            mbid: a.mbid,
            release_types: Some(a.release_types).filter(|kinds| !kinds.is_empty()),
            track_count: a.track_count,
            provider: provider_of(&a.provider),
            release_group_mbid: a.release_group_mbid,
            country: a.country,
            format: a.format,
            edition: a.edition,
        }
    }
}

impl From<RemoteCatalogArtist> for CatalogArtist {
    fn from(a: RemoteCatalogArtist) -> Self {
        Self {
            id: a.id,
            name: a.name,
            disambiguation: a.disambiguation,
            picture_url: a.picture_url,
            fan_count: a.fan_count,
            mbid: a.mbid,
            provider: provider_of(&a.provider),
        }
    }
}

impl From<RemoteCatalogResults> for CatalogAnswer {
    fn from(answer: RemoteCatalogResults) -> Self {
        Self {
            owned_tracks: answer.owned_tracks,
            owned_albums: answer.owned_albums,
            found: UnifiedCatalogSearch {
                query: answer.query,
                provider: provider_of(&answer.provider),
                fallback_used: answer.fallback_used,
                tracks: answer.tracks.into_iter().map(Into::into).collect(),
                albums: answer.albums.into_iter().map(Into::into).collect(),
                artists: answer.artists.into_iter().map(Into::into).collect(),
                unanswered: answer.unanswered,
                stage: answer.stage,
                pending: answer.pending,
            },
        }
    }
}

impl From<RemoteAlbumDetail> for CatalogAlbumDetail {
    fn from(detail: RemoteAlbumDetail) -> Self {
        let album: CatalogAlbum = detail.album.into();
        let tracks = detail.tracks.into_iter().map(CatalogTrack::from).map(|track| CatalogTrack {
            // Its songs do not always say what they are from.
            album_title: track.album_title.or_else(|| Some(album.title.clone())),
            cover_url: track.cover_url.or_else(|| album.cover_url.clone()),
            ..track
        });
        Self {
            tracks: tracks.collect(),
            album,
        }
    }
}

impl From<RemoteArtistDetail> for ArtistCatalog {
    fn from(detail: RemoteArtistDetail) -> Self {
        Self {
            artist: detail.artist.into(),
            provider: provider_of(&detail.provider),
            others: detail.others.into_iter().map(Into::into).collect(),
            top_tracks: detail.top_tracks.into_iter().map(Into::into).collect(),
            albums: detail.albums.into_iter().map(Into::into).collect(),
            albums_complete: detail.albums_complete,
            singles_complete: detail.singles_complete,
            stage: detail.stage,
            pending: detail.pending,
        }
    }
}

fn parse_release_year(release_date: Option<&str>) -> Option<u32> {
    release_date?.get(..4)?.parse::<u32>().ok()
}

/// Converts arbitrary user input into a safe FTS5 prefix-matching query string.
/// Strips Unicode combining diacritical marks first (so NFD `"Noe\u{0308}l"` stays one token
/// instead of splitting at the combining mark), strips punctuation and FTS operators, and caps
/// the token count to prevent FTS5 query DoS.
pub fn build_fts5_query(raw: &str) -> Option<String> {
    let normalized = shared::recommendation::without_marks(raw);
    let tokens: Vec<String> = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .take(MAX_SEARCH_TOKENS)
        .map(|tok| format!("\"{}\"*", tok.replace('"', "")))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" "))
    }
}

fn deduplicate_tracks_against_owned(
    owned_rows: &[(String, String)],
    remote: Vec<RemoteCatalogTrack>,
) -> Vec<RemoteCatalogTrack> {
    let mut owned_exact: HashSet<(String, String)> = HashSet::with_capacity(owned_rows.len());
    let mut owned_studio_base: HashSet<(String, String)> =
        HashSet::with_capacity(owned_rows.len());

    for (artist, title) in owned_rows {
        owned_exact.insert(track_dedup_key(artist, title));
        if classify_track_variant(artist, title, None, None, false) == TrackVariantKind::Studio {
            owned_studio_base.insert((canonical_artist_key(artist), base_song_title_key(title)));
        }
    }

    remote
        .into_iter()
        .filter(|r| {
            if owned_exact.contains(&track_dedup_key(&r.artist, &r.title)) {
                return false;
            }
            let is_remote_studio = r.variant_label.is_none()
                && classify_track_variant(
                    &r.artist,
                    &r.title,
                    (!r.album.is_empty()).then_some(r.album.as_str()),
                    None,
                    false,
                ) == TrackVariantKind::Studio;
            if is_remote_studio
                && owned_studio_base
                    .contains(&(canonical_artist_key(&r.artist), base_song_title_key(&r.title)))
            {
                return false;
            }
            true
        })
        .collect()
}

/// Takes out the albums the library has whole. `owned_rows` are artist, album and number of songs.
fn deduplicate_albums_against_owned(
    owned_rows: &[(String, String, i64)],
    remote: Vec<RemoteCatalogAlbum>,
) -> Vec<RemoteCatalogAlbum> {
    let mut owned: HashMap<(String, String), u32> = HashMap::new();
    for (artist, album, songs) in owned_rows {
        let known = owned.entry(album_dedup_key(artist, album)).or_default();
        *known = u32::try_from(*songs).unwrap_or(0).max(*known);
    }
    remote
        .into_iter()
        .filter(|album| {
            let songs = owned.get(&album_dedup_key(&album.artist, &album.title));
            !has_whole_album(songs.copied().unwrap_or(0), album.track_count)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::catalog_search::CatalogSection;

    fn sample_remote_track(
        artist: &str,
        title: &str,
        variant_label: Option<&str>,
    ) -> RemoteCatalogTrack {
        RemoteCatalogTrack {
            id: "r1".to_string(),
            mbid: String::new(),
            release_mbid: None,
            title: title.to_string(),
            artist: artist.to_string(),
            artist_id: None,
            album: "Album".to_string(),
            album_id: None,
            duration_secs: 240,
            year: Some(1976),
            cover_url: None,
            variant_label: variant_label.map(str::to_string),
            provider: "deezer".to_string(),
            key: None,
            disc: None,
            position: None,
            release_group_mbid: None,
        }
    }

    #[test]
    fn what_the_catalog_said_survives_the_way_to_the_shared_rows() {
        let song = RemoteCatalogTrack {
            release_mbid: Some("release".into()),
            album_id: Some("7".into()),
            cover_url: Some("https://covers.example/7.jpg".into()),
            provider: "musicbrainz".into(),
            key: Some("mb:track:release:track".into()),
            disc: Some(2),
            position: Some(7),
            release_group_mbid: Some("group".into()),
            ..sample_remote_track("Low Tide Choir", "Tidal Memory", Some("Live"))
        };
        let shown = CatalogTrack::from(song.clone());
        assert_eq!(shown.provider, CatalogProvider::Musicbrainz);
        assert_eq!(shown.mbid, None, "no empty id");
        assert_eq!(RemoteCatalogTrack::from(shown), song);

        let album = RemoteCatalogAlbum {
            id: "7".into(),
            title: "Salt Lines".into(),
            artist: "Low Tide Choir".into(),
            artist_id: None,
            release_date: Some("2019-05-10".into()),
            cover_url: song.cover_url.clone(),
            mbid: None,
            release_types: vec!["Album".into()],
            track_count: Some(1),
            provider: "deezer".into(),
            release_group_mbid: Some("group".into()),
            country: Some("FR".into()),
            format: Some("2xCD".into()),
            edition: Some("2009 remaster".into()),
        };
        assert_eq!(RemoteCatalogAlbum::from(CatalogAlbum::from(album.clone())), album);
        let bare = RemoteCatalogTrack {
            album: String::new(),
            cover_url: None,
            ..song.clone()
        };
        let page = CatalogAlbumDetail::from(RemoteAlbumDetail {
            tracks: vec![bare],
            album,
        });
        assert_eq!(page.tracks[0].album_title.as_deref(), Some("Salt Lines"));
        assert_eq!(page.tracks[0].cover_url, song.cover_url);
    }

    /// A client of a server that says `answer`, and what the server is asked.
    async fn told(answer: Value) -> (SearchEngine, Arc<std::sync::Mutex<Value>>) {
        use axum::{routing::post, Json, Router};
        let asked = Arc::new(std::sync::Mutex::new(Value::Null));
        let kept = asked.clone();
        let say = post(move |Json(body): Json<Value>| async move {
            *kept.lock().unwrap() = body;
            Json(answer)
        });
        let app = Router::new()
            .route("/api/metadata/search/unified", say.clone())
            .route("/api/metadata/artist", say);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        let search = SearchEngine::new(
            crate::db::open_pool(std::path::Path::new(":memory:"))
                .await
                .unwrap(),
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("t".into())))),
        );
        (search, asked)
    }

    async fn searched(answer: Value, seen: Option<u32>) -> (RemoteCatalogResults, Value) {
        let (search, asked) = told(answer).await;
        let found = search.search_remote("salt", None, 20, false, seen).await;
        let asked = asked.lock().unwrap().clone();
        (found.unwrap(), asked)
    }

    #[tokio::test]
    async fn an_artist_page_says_whether_more_albums_are_looked_up() {
        let old = json!({
            "artist": {"id": "a", "name": "Nora Vance", "provider": "musicbrainz"},
            "provider": "musicbrainz", "top_tracks": [], "albums": []
        });
        let mut new = old.clone();
        new["stage"] = json!(1);
        new["pending"] = json!(["albums", "tours"]);
        for (answer, seen, stage, pending) in
            [(old, 0, 0, vec![]), (new, 1, 1, vec![CatalogSection::Albums])]
        {
            let (search, asked) = told(answer).await;
            let page = search.get_remote_artist("a", None, seen).await.unwrap().unwrap();
            assert_eq!((page.stage, page.pending), (stage, pending));
            assert_eq!(asked.lock().unwrap()["input"]["seen"], seen);
        }
    }

    #[tokio::test]
    async fn an_older_server_answers_once_and_in_full() {
        let row = json!({
            "id": "1", "title": "Salt Choir", "artist": "Nora Vance", "provider": "musicbrainz"
        });
        let old = json!({
            "query": "salt", "provider": "musicbrainz", "tracks": [row], "albums": [row]
        });
        let (found, asked) = searched(old, Some(0)).await;
        assert_eq!(asked["input"]["seen"], 0);
        assert_eq!((found.stage, found.pending), (0, vec![]));
        let track = &found.tracks[0];
        assert_eq!((&track.key, track.disc, track.position), (&None, None, None));
        assert_eq!(found.albums[0].country, None);
    }

    #[tokio::test]
    async fn an_answer_in_stages_says_what_is_still_looked_up() {
        let row = json!({
            "id": "1", "title": "Salt Choir", "artist": "Nora Vance", "provider": "musicbrainz",
            "key": "mb:track:r:t", "disc": 2, "position": 7, "mood": "calm"
        });
        let new = json!({
            "query": "salt", "provider": "musicbrainz", "tracks": [row], "stage": 1,
            "pending": ["videos", "albums"], "unanswered": ["lyrics"], "took_ms": 3
        });
        let (found, asked) = searched(new, None).await;
        assert!(asked["input"]["seen"].is_null());
        assert_eq!(
            (found.stage, found.pending.as_slice()),
            (1, [CatalogSection::Albums].as_slice())
        );
        assert!(found.unanswered.is_empty());
        let track = &found.tracks[0];
        assert_eq!(track.key.as_deref(), Some("mb:track:r:t"));
        assert_eq!((track.disc, track.position), (Some(2), Some(7)));
        let shared = CatalogAnswer::from(found).found;
        assert_eq!((shared.stage, shared.pending), (1, vec![CatalogSection::Albums]));
    }

    #[tokio::test]
    async fn an_album_that_is_refused_keeps_its_reason() {
        use axum::{routing::post, Json, Router};
        use shared::failure::{FailureCode, RetryAdvice, Stage};
        let why = Failure::new(
            FailureCode::FolderRequired,
            Stage::Input,
            RetryAdvice::NeedsUser,
            "raw words",
        );
        let answer = json!({ "Error": why });
        let app = Router::new().route(
            "/api/download/album",
            post(move || async move { Json(answer) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let search = SearchEngine::new(
            SqlitePool::connect_lazy("sqlite::memory:").unwrap(),
            crate::test_http_client(),
            Some(format!("http://{addr}")),
            Default::default(),
        );
        let album = RemoteCatalogAlbum {
            id: "7".into(),
            title: "Salt Lines".into(),
            artist: "Low Tide Choir".into(),
            artist_id: None,
            release_date: None,
            cover_url: None,
            mbid: None,
            release_types: Vec::new(),
            track_count: None,
            provider: "deezer".into(),
            release_group_mbid: None,
            country: None,
            format: None,
            edition: None,
        };
        let refused = search.download_remote_album(&album).await;
        server.abort();
        let Err(CoreError::DownloadRefused(kept)) = refused else {
            panic!("{refused:?}")
        };
        assert_eq!(kept.code, FailureCode::FolderRequired);
    }

    #[test]
    fn dedup_matches_diacritics_parentheses_and_smart_quotes() {
        let owned = vec![
            (
                "Blue Oyster Cult".to_string(),
                "Don't Fear the Reaper".to_string(),
            ),
            ("4 Non Blondes".to_string(), "What’s Up".to_string()),
        ];
        let remote = vec![
            sample_remote_track("Blue Öyster Cult", "(Don't Fear) The Reaper", None),
            sample_remote_track("4 Non Blondes", "What's Up?", None),
            sample_remote_track(
                "Blue Öyster Cult",
                "(Don't Fear) The Reaper (Live)",
                Some("Live"),
            ),
            sample_remote_track("Blue Öyster Cult", "Burnin' for You", None),
        ];

        let kept = deduplicate_tracks_against_owned(&owned, remote);
        let titles: Vec<&str> = kept.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["(Don't Fear) The Reaper (Live)", "Burnin' for You"]
        );
    }

    #[test]
    fn dedup_hides_owned_albums_across_editions_and_accents() {
        let owned = vec![
            (
                "Blue Oyster Cult".to_string(),
                "Agents of Fortune".to_string(),
                10,
            ),
            // One song of it, so the rest can still be had.
            (
                "Blue Oyster Cult".to_string(),
                "Fire of Unknown Origin".to_string(),
                1,
            ),
        ];
        let remote = vec![
            RemoteCatalogAlbum {
                id: "a1".to_string(),
                title: "Agents of Fortune (Remastered 2001)".to_string(),
                artist: "Blue Öyster Cult".to_string(),
                artist_id: None,
                release_date: Some("1976-05-21".to_string()),
                cover_url: None,
                mbid: None,
                release_types: vec!["Album".to_string()],
                track_count: Some(10),
                provider: "deezer".to_string(),
                release_group_mbid: None,
                country: None,
                format: None,
                edition: None,
            },
            RemoteCatalogAlbum {
                id: "a2".to_string(),
                title: "Fire of Unknown Origin".to_string(),
                artist: "Blue Öyster Cult".to_string(),
                artist_id: None,
                release_date: Some("1981-06-01".to_string()),
                cover_url: None,
                mbid: None,
                release_types: vec!["Album".to_string()],
                track_count: Some(9),
                provider: "deezer".to_string(),
                release_group_mbid: None,
                country: None,
                format: None,
                edition: None,
            },
        ];

        let kept = deduplicate_albums_against_owned(&owned, remote);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, "a2");
    }

    #[test]
    fn build_fts5_query_handles_nfd_diacritics_and_caps_tokens() {
        // NFD combining diaeresis must NOT split "Noe\u{0308}l" or "O\u{0308}yster".
        assert_eq!(
            build_fts5_query("Noe\u{0308}l O\u{0308}yster"),
            Some("\"Noel\"* \"Oyster\"*".to_string())
        );
        assert_eq!(
            build_fts5_query("Noël Öyster"),
            Some("\"Noel\"* \"Oyster\"*".to_string())
        );

        // Huge pasted input is capped at MAX_SEARCH_TOKENS (16).
        let huge = (0..100)
            .map(|i| format!("tok{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let q = build_fts5_query(&huge).unwrap();
        assert_eq!(q.split_whitespace().count(), MAX_SEARCH_TOKENS);
    }
}
