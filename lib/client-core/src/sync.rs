use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Datelike, Local, Timelike};
use futures::StreamExt;
use reqwest::Client;
use serde::Deserialize;
use sqlx::{Sqlite, SqlitePool, Transaction};
use tokio::sync::{Mutex as TokioMutex, RwLock};

use crate::cache::CacheManager;
use crate::db::{
    clear_dropped_song_tombstones, clear_dropped_song_tombstones_tx, delete_cursor,
    delete_tracks_local_tx, get_cursor, has_any_sonic_meta, has_any_sonic_neighbors,
    is_song_locally_dropped_exec, now_unix, replace_playlist_tracks_tx, replace_sonic_neighbors_tx,
    set_cursor, upsert_album_exec, upsert_artist_exec, upsert_discovery_track_tx,
    upsert_playlist_authoritative_exec, upsert_playlist_exec, upsert_track_exec,
};
use crate::error::{CoreError, CoreResult};
use crate::models::{
    ClientBootstrapDto, LocalAlbum, LocalArtist, LocalDiscoveryTrack, LocalPlaylist, LocalTrack,
    NavidromeCredentials, SoulbeetAuth, SyncReport,
};
use crate::subsonic::{SubsonicAlbumDetail, SubsonicClient, SubsonicSong};

const CURSOR_LAST_FULL_SYNC: &str = "last_full_sync_unix";
pub const CURSOR_LAST_FULL_RECONCILE: &str = "last_full_reconcile_unix";
pub const FULL_RECONCILE_INTERVAL_SECS: i64 = 86_400;
const CURSOR_LAST_ALBUM_CREATED: &str = "last_album_created_at";
const CURSOR_GENRES_JSON: &str = "genres_json";
pub const CURSOR_PROMOTE_THRESHOLD: &str = "promote_threshold";
pub const CURSOR_MIXES_VALID_UNTIL_MS: &str = "mixes_valid_until_unix_ms";
pub const CURSOR_SONIC_NEIGHBORS_VERSION: &str = "sonic_neighbors_version";
pub const CURSOR_SONIC_AVAILABLE: &str = "sonic_available";
const ALBUM_PAGE_SIZE: usize = 250;
const ALBUM_DETAIL_CONCURRENCY: usize = 4;
const DELTA_PAGE_SIZE: usize = 50;
const RATING_SYNC_PAGE_SIZE: usize = 500;
const TRIAGE_DISAPPEARED_PROBE_LIMIT: usize = 64;
const TRIAGE_PROBE_CONCURRENCY: usize = 4;
const DISCOVERY_STATUS_BATCH_SIZE: usize = 500;
pub const DROPPED_TOMBSTONE_TTL_SECS: i64 = 7 * 86_400;

enum DiscoveryStatusesResult {
    Authoritative(HashMap<String, String>),
    Unsupported,
    TransientError(String),
}

/// Synchronizes local SQLite mirror from Soulbeet (`/api/client/bootstrap`, Discovery)
/// and Navidrome OpenSubsonic (`getArtists`, `getAlbumList2`, `getPlaylists`, `getStarred2`, `getGenres`).
#[derive(Clone)]
pub struct SyncEngine {
    pool: SqlitePool,
    http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    navidrome: Arc<RwLock<Option<NavidromeCredentials>>>,
    weather_coords: Arc<std::sync::RwLock<Option<(f64, f64)>>>,
    cache: CacheManager,
    sync_lock: Arc<TokioMutex<()>>,
}

impl SyncEngine {
    pub fn new(
        pool: SqlitePool,
        http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
        navidrome: Arc<RwLock<Option<NavidromeCredentials>>>,
        cache: CacheManager,
    ) -> Self {
        Self {
            pool,
            http,
            soulbeet_base_url: crate::normalize_base_url(soulbeet_base_url),
            soulbeet_auth,
            navidrome,
            weather_coords: Arc::new(std::sync::RwLock::new(None)),
            cache,
            sync_lock: Arc::new(TokioMutex::new(())),
        }
    }

    /// Sets or clears coarse weather coordinates (rounded to 0.1 degree) attached to
    /// `GET /api/discovery/contextual-mixes`. Rejects non-finite values, out-of-range values,
    /// and `(0.0, 0.0)`.
    pub fn set_weather_coordinates(&self, lat: Option<f64>, lon: Option<f64>) {
        let validated = match (lat, lon) {
            (Some(la), Some(lo))
                if la.is_finite()
                    && lo.is_finite()
                    && (-90.0..=90.0).contains(&la)
                    && (-180.0..=180.0).contains(&lo)
                    && !(la == 0.0 && lo == 0.0) =>
            {
                let r_lat = ((la * 10.0).round() / 10.0) + 0.0;
                let r_lon = ((lo * 10.0).round() / 10.0) + 0.0;
                if r_lat == 0.0 && r_lon == 0.0 {
                    None
                } else {
                    Some((r_lat, r_lon))
                }
            }
            _ => None,
        };
        let mut guard = self
            .weather_coords
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = validated;
    }

    /// Calls `GET /api/client/bootstrap` on Soulbeet to refresh scoped OpenSubsonic credentials
    /// and persist server curation settings (e.g. `promote_threshold`).
    ///
    /// Preserves existing cached `navidrome` credentials if bootstrap transiently omits them
    /// (`navidrome: null`), clearing them only on explicit auth rejection (HTTP 401/403).
    pub async fn fetch_bootstrap(&self) -> CoreResult<Option<ClientBootstrapDto>> {
        let Some(base) = self.soulbeet_base_url.as_deref() else {
            return Ok(None);
        };
        let url = format!("{}/api/client/bootstrap", base.trim_end_matches('/'));
        let mut req = self.http.get(&url);
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let status_code = status.as_u16();
            if matches!(status_code, 401 | 403) {
                *self.navidrome.write().await = None;
            }
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status_code,
                body,
            });
        }
        let mut dto: ClientBootstrapDto = resp.json().await?;
        if let Some(ref mut creds) = dto.navidrome {
            creds.resolve_against_server(Some(base));
            *self.navidrome.write().await = Some(creds.clone());
        } else if self.navidrome.read().await.is_some() {
            tracing::warn!(
                "bootstrap returned navidrome=None; preserving existing cached Navidrome credentials"
            );
        }
        set_cursor(
            &self.pool,
            CURSOR_PROMOTE_THRESHOLD,
            &dto.promote_threshold.to_string(),
        )
        .await?;
        set_cursor(
            &self.pool,
            CURSOR_SONIC_AVAILABLE,
            if dto.capabilities.sonic_analysis {
                "1"
            } else {
                "0"
            },
        )
        .await?;
        Ok(Some(dto))
    }

    /// Performs an initial full sync or incremental delta sync against Navidrome + Soulbeet.
    pub async fn sync(&self, force_full: bool) -> CoreResult<SyncReport> {
        let never = AtomicBool::new(false);
        self.sync_cancellable(force_full, &never).await
    }

    /// Cooperatively cancellable variant of [`Self::sync`], serialized via `sync_lock`.
    /// Checks `cancelled` between network pages and database transactions so partial transactions
    /// or premature full-sync pruning never occur.
    pub async fn sync_cancellable(
        &self,
        force_full: bool,
        cancelled: &AtomicBool,
    ) -> CoreResult<SyncReport> {
        let _sync_guard = self.sync_lock.lock().await;
        let result = self.sync_locked(force_full, cancelled).await;
        if let Err(CoreError::Subsonic { code: 40, .. }) = &result {
            *self.navidrome.write().await = None;
        }
        result
    }

    async fn sync_locked(
        &self,
        force_full: bool,
        cancelled: &AtomicBool,
    ) -> CoreResult<SyncReport> {
        let mut report = SyncReport::default();

        if cancelled.load(Ordering::Relaxed) {
            return Ok(report);
        }

        if self.soulbeet_base_url.is_some() {
            if let Err(err) = self.fetch_bootstrap().await {
                if matches!(err, CoreError::ServerHttp { status: 401 | 403, .. }) {
                    return Err(err);
                }
                report.warnings.push(format!("bootstrap failed: {err}"));
            }
        }

        let creds = self
            .navidrome
            .read()
            .await
            .clone()
            .ok_or(CoreError::NotConfigured("navidrome credentials"))?;
        let subsonic = SubsonicClient::new(self.http.clone(), creds);

        let now = now_unix();
        let last_full = get_cursor(&self.pool, CURSOR_LAST_FULL_SYNC).await?;
        let last_reconcile = get_cursor(&self.pool, CURSOR_LAST_FULL_RECONCILE)
            .await?
            .and_then(|raw| raw.trim().parse::<i64>().ok());
        let reconcile_due = match last_reconcile {
            None => true,
            Some(ts) => now.saturating_sub(ts) >= FULL_RECONCILE_INTERVAL_SECS,
        };
        let full_sync = force_full || last_full.is_none() || reconcile_due;
        report.full_sync = full_sync;

        // 1. Artists (batched in one transaction)
        if cancelled.load(Ordering::Relaxed) {
            return Ok(report);
        }
        let artists = subsonic.get_artists().await?;
        let mut synced_artist_ids = HashSet::with_capacity(artists.len());
        {
            let mut tx = self.pool.begin().await?;
            for artist in artists {
                synced_artist_ids.insert(artist.id.clone());
                upsert_artist_exec(
                    &mut *tx,
                    &LocalArtist {
                        id: artist.id,
                        name: artist.name,
                        album_count: artist.album_count,
                        cover_art_id: artist.cover_art,
                        starred: artist.starred.is_some(),
                        musicbrainz_id: artist.music_brainz_id,
                        updated_at: now,
                    },
                )
                .await?;
                report.artists_synced += 1;
            }
            tx.commit().await?;
        }

        // 2. Albums + Tracks (full alphabetical pagination vs delta newest/recent)
        let mut newest_created = get_cursor(&self.pool, CURSOR_LAST_ALBUM_CREATED)
            .await?
            .unwrap_or_default();
        let previous_created = newest_created.clone();
        let mut synced_album_ids: HashSet<String> = HashSet::new();
        let mut synced_track_ids: HashSet<String> = HashSet::new();

        if full_sync {
            let mut offset = 0usize;
            loop {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(report);
                }
                let page = subsonic
                    .get_album_list2("alphabeticalByName", ALBUM_PAGE_SIZE, offset)
                    .await?;
                let count = page.len();
                let mut album_ids = Vec::with_capacity(count);
                for summary in page {
                    if let Some(c) = &summary.created {
                        if is_timestamp_newer(c, &newest_created) {
                            newest_created = c.clone();
                        }
                    }
                    album_ids.push(summary.id);
                }
                let page_details =
                    fetch_album_details_batch(&subsonic, album_ids, cancelled).await?;
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(report);
                }
                if !page_details.is_empty() {
                    let mut tx = self.pool.begin().await?;
                    for detail in &page_details {
                        synced_album_ids.insert(detail.id.clone());
                        for song in &detail.song {
                            synced_track_ids.insert(song.id.clone());
                        }
                        report.tracks_synced +=
                            store_album_detail_tx(&mut tx, detail, now).await?;
                        report.albums_synced += 1;
                    }
                    tx.commit().await?;
                }
                if count < ALBUM_PAGE_SIZE {
                    break;
                }
                offset += count;
            }
        } else {
            let mut seen_album_ids = HashSet::new();

            // Paginate `newest` until a page is shorter than DELTA_PAGE_SIZE or yields no new albums.
            let mut offset = 0usize;
            loop {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(report);
                }
                let page = subsonic
                    .get_album_list2("newest", DELTA_PAGE_SIZE, offset)
                    .await?;
                let count = page.len();
                let mut page_had_new = false;
                let mut album_ids = Vec::new();
                for summary in page {
                    if cancelled.load(Ordering::Relaxed) {
                        return Ok(report);
                    }
                    if !seen_album_ids.insert(summary.id.clone()) {
                        continue;
                    }
                    let created_newer = summary
                        .created
                        .as_deref()
                        .is_some_and(|c| is_timestamp_newer(c, &previous_created));
                    let exists = sqlx::query_scalar::<_, i64>(
                        "SELECT COUNT(1) FROM albums WHERE id = ?",
                    )
                    .bind(&summary.id)
                    .fetch_one(&self.pool)
                    .await?
                        > 0;

                    if !created_newer && exists {
                        continue;
                    }
                    page_had_new = true;
                    if let Some(c) = &summary.created {
                        if is_timestamp_newer(c, &newest_created) {
                            newest_created = c.clone();
                        }
                    }
                    album_ids.push(summary.id);
                }
                let page_details =
                    fetch_album_details_batch(&subsonic, album_ids, cancelled).await?;
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(report);
                }
                if !page_details.is_empty() {
                    let mut tx = self.pool.begin().await?;
                    for detail in &page_details {
                        report.tracks_synced +=
                            store_album_detail_tx(&mut tx, detail, now).await?;
                        report.albums_synced += 1;
                    }
                    tx.commit().await?;
                }
                if count < DELTA_PAGE_SIZE || !page_had_new {
                    break;
                }
                offset += count;
            }

            // Refresh recently played albums (single page) for updated play counts / metadata.
            if !cancelled.load(Ordering::Relaxed) {
                let recent_page = subsonic.get_album_list2("recent", DELTA_PAGE_SIZE, 0).await?;
                let mut recent_album_ids = Vec::new();
                for summary in recent_page {
                    if cancelled.load(Ordering::Relaxed) {
                        return Ok(report);
                    }
                    if !seen_album_ids.insert(summary.id.clone()) {
                        continue;
                    }
                    if let Some(c) = &summary.created {
                        if is_timestamp_newer(c, &newest_created) {
                            newest_created = c.clone();
                        }
                    }
                    recent_album_ids.push(summary.id);
                }
                let recent_details =
                    fetch_album_details_batch(&subsonic, recent_album_ids, cancelled).await?;
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(report);
                }
                if !recent_details.is_empty() {
                    let mut tx = self.pool.begin().await?;
                    for detail in &recent_details {
                        report.tracks_synced +=
                            store_album_detail_tx(&mut tx, detail, now).await?;
                        report.albums_synced += 1;
                    }
                    tx.commit().await?;
                }
            }
        }

        if !newest_created.is_empty() {
            set_cursor(&self.pool, CURSOR_LAST_ALBUM_CREATED, &newest_created).await?;
        }

        // 3. Playlists (delta via changed_at for static playlists; always refresh smart or 0-count playlists) + prune deleted playlists
        if cancelled.load(Ordering::Relaxed) {
            return Ok(report);
        }
        let playlists = subsonic.get_playlists().await?;
        let mut synced_playlist_ids = HashSet::with_capacity(playlists.len());
        for pl in playlists {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(report);
            }
            synced_playlist_ids.insert(pl.id.clone());
            let (kind, slug, is_smart) = classify_playlist(&pl.name, pl.comment.as_deref());
            let existing: Option<(Option<String>, i64, i64)> = sqlx::query_as(
                "SELECT changed_at, song_count, duration_secs FROM playlists WHERE id = ?",
            )
            .bind(&pl.id)
            .fetch_optional(&self.pool)
            .await?;

            let needs_tracks = match &existing {
                Some((prev_changed, _, _)) => {
                    full_sync
                        || is_smart
                        || pl.song_count == 0
                        || *prev_changed != pl.changed
                }
                None => true,
            };

            let (initial_song_count, initial_duration_secs) = match &existing {
                Some((_, prev_count, prev_dur)) => (*prev_count, *prev_dur),
                None => (pl.song_count, pl.duration),
            };

            let display_name = if (kind == "seasonal" || kind == "moment")
                && pl.name.starts_with("Soulbeet: ")
            {
                slug.as_deref()
                    .map(|s| shared::recommendation::canonical_mix_title(s, None, None))
                    .unwrap_or_else(|| pl.name.clone())
            } else {
                pl.name.clone()
            };

            let detail_opt = if needs_tracks {
                Some(subsonic.get_playlist(&pl.id).await?)
            } else {
                None
            };

            let mut tx = self.pool.begin().await?;
            let normalized_cover_art = pl
                .cover_art
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let inferred_offline_priority =
                infer_playlist_offline_priority(pl.comment.as_deref(), slug.as_deref());
            upsert_playlist_exec(
                &mut *tx,
                &LocalPlaylist {
                    id: pl.id.clone(),
                    name: display_name,
                    comment: pl.comment.clone(),
                    owner: pl.owner.clone(),
                    song_count: initial_song_count,
                    duration_secs: initial_duration_secs,
                    cover_art_id: normalized_cover_art.clone(),
                    is_smart,
                    kind,
                    slug,
                    changed_at: pl.changed.clone(),
                    offline_priority: inferred_offline_priority,
                    updated_at: now,
                },
            )
            .await?;

            if let Some(detail) = detail_opt {
                let mut track_ids = Vec::with_capacity(detail.entry.len());
                let mut total_duration_secs: i64 = 0;
                let mut first_track_cover_art: Option<String> = None;
                for song in detail.entry {
                    let track_id = song.id.clone();
                    if is_song_locally_dropped_exec(&mut *tx, &track_id).await? {
                        continue;
                    }
                    total_duration_secs += song.duration.max(0);
                    if full_sync {
                        synced_track_ids.insert(track_id.clone());
                    }
                    let local_song = song_to_local(song, now);
                    if first_track_cover_art.is_none() {
                        first_track_cover_art = local_song
                            .cover_art_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);
                    }
                    upsert_track_exec(&mut *tx, &local_song, false).await?;
                    track_ids.push(track_id);
                }
                replace_playlist_tracks_tx(&mut tx, &pl.id, &track_ids).await?;
                let live_song_count = track_ids.len() as i64;
                let live_duration_secs = if total_duration_secs > 0 || track_ids.is_empty() {
                    total_duration_secs
                } else {
                    detail.duration
                };
                let effective_cover_art = normalized_cover_art.or(first_track_cover_art);
                sqlx::query(
                    r#"
                    UPDATE playlists
                    SET song_count = ?,
                        duration_secs = ?,
                        cover_art_id = COALESCE(NULLIF(TRIM(cover_art_id), ''), ?),
                        updated_at = ?
                    WHERE id = ?
                    "#,
                )
                .bind(live_song_count)
                .bind(live_duration_secs)
                .bind(&effective_cover_art)
                .bind(now)
                .bind(&pl.id)
                .execute(&mut *tx)
                .await?;
            } else if normalized_cover_art.is_none() {
                let first_track_cover_art: Option<String> = sqlx::query_scalar(
                    r#"
                    SELECT t.cover_art_id
                    FROM playlist_tracks pt
                    INNER JOIN tracks t ON t.id = pt.track_id
                    WHERE pt.playlist_id = ?
                      AND t.cover_art_id IS NOT NULL
                      AND TRIM(t.cover_art_id) != ''
                    ORDER BY pt.position ASC
                    LIMIT 1
                    "#,
                )
                .bind(&pl.id)
                .fetch_optional(&mut *tx)
                .await?;
                if let Some(fallback_art) = first_track_cover_art {
                    sqlx::query(
                        r#"
                        UPDATE playlists
                        SET cover_art_id = COALESCE(NULLIF(TRIM(cover_art_id), ''), ?),
                            updated_at = ?
                        WHERE id = ?
                        "#,
                    )
                    .bind(&fallback_art)
                    .bind(now)
                    .bind(&pl.id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            tx.commit().await?;
            report.playlists_synced += 1;
        }

        // Prune playlists that were deleted on Navidrome (preserve synthetic contextual mixes `mix:*`).
        let local_playlist_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM playlists")
            .fetch_all(&self.pool)
            .await?;
        let deleted_playlist_ids: Vec<String> = local_playlist_ids
            .into_iter()
            .filter(|id| !id.starts_with("mix:") && !synced_playlist_ids.contains(id))
            .collect();
        if !deleted_playlist_ids.is_empty() {
            let mut pins_removed = false;
            let mut tx = self.pool.begin().await?;
            for pl_id in deleted_playlist_ids {
                sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
                    .bind(&pl_id)
                    .execute(&mut *tx)
                    .await?;
                let pin_res = sqlx::query(
                    "DELETE FROM offline_pins WHERE target_kind = 'playlist' AND target_id = ?",
                )
                .bind(&pl_id)
                .execute(&mut *tx)
                .await?;
                if pin_res.rows_affected() > 0 {
                    pins_removed = true;
                }
                sqlx::query("DELETE FROM playlists WHERE id = ?")
                    .bind(&pl_id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            if pins_removed {
                self.cache.reconcile_after_pin_removal().await?;
            }
        }

        // 4. Starred reconciliation for songs, albums, and artists (atomic SQL NOT EXISTS outbox protection)
        if cancelled.load(Ordering::Relaxed) {
            return Ok(report);
        }
        let starred = subsonic.get_starred2().await?;
        let starred_song_ids: HashSet<String> =
            starred.song.iter().map(|s| s.id.clone()).collect();
        let starred_album_ids: HashSet<String> =
            starred.album.iter().map(|a| a.id.clone()).collect();
        let starred_artist_ids: HashSet<String> =
            starred.artist.iter().map(|a| a.id.clone()).collect();
        {
            let mut tx = self.pool.begin().await?;
            for song in starred.song {
                if full_sync {
                    synced_track_ids.insert(song.id.clone());
                }
                let mut local = song_to_local(song, now);
                local.starred = true;
                upsert_track_exec(&mut *tx, &local, false).await?;
                report.starred_reconciled += 1;
            }
            let locally_starred_songs: Vec<String> =
                sqlx::query_scalar("SELECT id FROM tracks WHERE starred = 1")
                    .fetch_all(&mut *tx)
                    .await?;
            for id in locally_starred_songs {
                if !starred_song_ids.contains(&id) {
                    sqlx::query(
                        r#"
                        UPDATE tracks
                        SET starred = 0, updated_at = ?
                        WHERE id = ?
                          AND NOT EXISTS (
                              SELECT 1 FROM mutation_outbox
                              WHERE song_id = tracks.id AND dead_letter = 0
                          )
                        "#,
                    )
                    .bind(now)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                }
            }

            for album_id in &starred_album_ids {
                sqlx::query("UPDATE albums SET starred = 1, updated_at = ? WHERE id = ?")
                    .bind(now)
                    .bind(album_id)
                    .execute(&mut *tx)
                    .await?;
                report.starred_reconciled += 1;
            }
            let locally_starred_albums: Vec<String> =
                sqlx::query_scalar("SELECT id FROM albums WHERE starred = 1")
                    .fetch_all(&mut *tx)
                    .await?;
            for id in locally_starred_albums {
                if !starred_album_ids.contains(&id) {
                    sqlx::query("UPDATE albums SET starred = 0, updated_at = ? WHERE id = ?")
                        .bind(now)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
            }

            for artist_id in &starred_artist_ids {
                sqlx::query("UPDATE artists SET starred = 1, updated_at = ? WHERE id = ?")
                    .bind(now)
                    .bind(artist_id)
                    .execute(&mut *tx)
                    .await?;
                report.starred_reconciled += 1;
            }
            let locally_starred_artists: Vec<String> =
                sqlx::query_scalar("SELECT id FROM artists WHERE starred = 1")
                    .fetch_all(&mut *tx)
                    .await?;
            for id in locally_starred_artists {
                if !starred_artist_ids.contains(&id) {
                    sqlx::query("UPDATE artists SET starred = 0, updated_at = ? WHERE id = ?")
                        .bind(now)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            tx.commit().await?;
        }

        // 4a. Optional Soulbeet contextual mixes sync (Drive Mix, Seasonals, Moments) runs BEFORE
        // full-sync pruning so contextual-only tracks are added to `synced_track_ids` and their
        // offline cached audio is never deleted during a force-full sync.
        if !cancelled.load(Ordering::Relaxed) {
            if let Some(base) = self.soulbeet_base_url.as_deref() {
                match self.sync_contextual_mixes(base, now, cancelled).await {
                    Ok((ctx_track_ids, _)) => {
                        if full_sync {
                            synced_track_ids.extend(ctx_track_ids);
                        }
                    }
                    Err(err) => report
                        .warnings
                        .push(format!("contextual mixes sync failed: {err}")),
                }
            }
        }

        // 4b. Prune deleted tracks, albums, and artists after a complete full sync.
        if full_sync && !cancelled.load(Ordering::Relaxed) {
            self.prune_absent_library_rows(&synced_artist_ids, &synced_album_ids, &synced_track_ids)
                .await?;
            let now_str = now.to_string();
            set_cursor(&self.pool, CURSOR_LAST_FULL_SYNC, &now_str).await?;
            set_cursor(&self.pool, CURSOR_LAST_FULL_RECONCILE, &now_str).await?;
        }

        // 4c. Incremental rating/annotation refresh via paginated search3 (empty query)
        // Delta sync skips unchanged albums, so tracks rated in Navidrome would otherwise keep stale user_rating.
        if !full_sync && !cancelled.load(Ordering::Relaxed) {
            if let Err(err) = self.sync_song_ratings(&subsonic, now, cancelled).await {
                report
                    .warnings
                    .push(format!("rating sync failed: {err}"));
            }
        }

        // 5. Genres snapshot
        if !cancelled.load(Ordering::Relaxed) {
            match subsonic.get_genres().await {
                Ok(genres) => {
                    let json = serde_json::to_string(&genres)?;
                    set_cursor(&self.pool, CURSOR_GENRES_JSON, &json).await?;
                }
                Err(err) => report.warnings.push(format!("genres sync failed: {err}")),
            }
        }

        // 6. Optional Soulbeet Discovery triage queue sync
        if !cancelled.load(Ordering::Relaxed) {
            if let Some(base) = self.soulbeet_base_url.as_deref() {
                match self
                    .sync_discovery_triage(base, &subsonic, now, cancelled)
                    .await
                {
                    Ok(n) => report.discovery_tracks_synced = n,
                    Err(err) => report.warnings.push(format!("discovery sync failed: {err}")),
                }
            }
        }

        // 7. Optional Soulbeet offline sonic neighbors graph sync
        if !cancelled.load(Ordering::Relaxed) {
            if let Some(base) = self.soulbeet_base_url.as_deref() {
                if let Err(err) = self.sync_sonic_neighbors(base).await {
                    report
                        .warnings
                        .push(format!("sonic neighbors sync failed: {err}"));
                }
            }
        }

        Ok(report)
    }

    async fn prune_absent_library_rows(
        &self,
        synced_artist_ids: &HashSet<String>,
        synced_album_ids: &HashSet<String>,
        synced_track_ids: &HashSet<String>,
    ) -> CoreResult<()> {
        let _cache_guard = self.cache.lock_cache().await;
        let mut tx = self.pool.begin().await?;
        let mut orphan_audio_paths: Vec<String> = Vec::new();
        let mut pins_removed = false;

        let local_track_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM tracks")
            .fetch_all(&mut *tx)
            .await?;
        for tid in local_track_ids {
            if !synced_track_ids.contains(&tid) {
                sqlx::query("DELETE FROM playlist_tracks WHERE track_id = ?")
                    .bind(&tid)
                    .execute(&mut *tx)
                    .await?;
                let pin_res = sqlx::query(
                    "DELETE FROM offline_pins WHERE target_kind = 'track' AND target_id = ?",
                )
                .bind(&tid)
                .execute(&mut *tx)
                .await?;
                if pin_res.rows_affected() > 0 {
                    pins_removed = true;
                }
                if let Some(local_path) = sqlx::query_scalar::<_, String>(
                    "SELECT local_path FROM offline_downloads WHERE track_id = ?",
                )
                .bind(&tid)
                .fetch_optional(&mut *tx)
                .await?
                {
                    orphan_audio_paths.push(local_path);
                    sqlx::query("DELETE FROM offline_downloads WHERE track_id = ?")
                        .bind(&tid)
                        .execute(&mut *tx)
                        .await?;
                }
                sqlx::query(
                    "DELETE FROM track_sonic_neighbors WHERE song_id = ? OR neighbor_song_id = ?",
                )
                .bind(&tid)
                .bind(&tid)
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM track_sonic_meta WHERE song_id = ?")
                    .bind(&tid)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(
                    r#"
                    DELETE FROM discovery_tracks
                    WHERE song_id = ?
                      AND NOT EXISTS (
                          SELECT 1 FROM mutation_outbox
                          WHERE song_id = discovery_tracks.song_id AND dead_letter = 0
                      )
                    "#,
                )
                .bind(&tid)
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM tracks WHERE id = ?")
                    .bind(&tid)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        let local_album_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM albums")
            .fetch_all(&mut *tx)
            .await?;
        for aid in local_album_ids {
            if !synced_album_ids.contains(&aid) {
                let pin_res = sqlx::query(
                    "DELETE FROM offline_pins WHERE target_kind = 'album' AND target_id = ?",
                )
                .bind(&aid)
                .execute(&mut *tx)
                .await?;
                if pin_res.rows_affected() > 0 {
                    pins_removed = true;
                }
                sqlx::query("DELETE FROM albums WHERE id = ?")
                    .bind(&aid)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        let local_artist_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM artists")
            .fetch_all(&mut *tx)
            .await?;
        for arid in local_artist_ids {
            if !synced_artist_ids.contains(&arid) {
                let pin_res = sqlx::query(
                    "DELETE FROM offline_pins WHERE target_kind = 'artist' AND target_id = ?",
                )
                .bind(&arid)
                .execute(&mut *tx)
                .await?;
                if pin_res.rows_affected() > 0 {
                    pins_removed = true;
                }
                sqlx::query("DELETE FROM artists WHERE id = ?")
                    .bind(&arid)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        // Sweep any pre-existing orphaned offline_downloads or offline_pins whose target
        // rows no longer exist in the mirrored library.
        let dangling_paths: Vec<String> = sqlx::query_scalar(
            "SELECT local_path FROM offline_downloads WHERE track_id NOT IN (SELECT id FROM tracks)",
        )
        .fetch_all(&mut *tx)
        .await?;
        orphan_audio_paths.extend(dangling_paths);
        sqlx::query("DELETE FROM offline_downloads WHERE track_id NOT IN (SELECT id FROM tracks)")
            .execute(&mut *tx)
            .await?;
        let dangling_pin_res = sqlx::query(
            r#"
            DELETE FROM offline_pins
            WHERE (target_kind = 'track' AND target_id NOT IN (SELECT id FROM tracks))
               OR (target_kind = 'album' AND target_id NOT IN (SELECT id FROM albums))
               OR (target_kind = 'artist' AND target_id NOT IN (SELECT id FROM artists))
               OR (target_kind = 'playlist' AND target_id NOT IN (SELECT id FROM playlists))
            "#,
        )
        .execute(&mut *tx)
        .await?;
        if dangling_pin_res.rows_affected() > 0 {
            pins_removed = true;
        }
        sqlx::query(
            r#"
            DELETE FROM track_sonic_neighbors
            WHERE song_id NOT IN (SELECT id FROM tracks)
               OR neighbor_song_id NOT IN (SELECT id FROM tracks)
            "#,
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM track_sonic_meta WHERE song_id NOT IN (SELECT id FROM tracks)")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM playlist_tracks WHERE track_id NOT IN (SELECT id FROM tracks)")
            .execute(&mut *tx)
            .await?;

        // Garbage-collect dangling discovery_tracks rows whose song is no longer present in
        // either local tracks or Navidrome's full-sync snapshot (preserving live outbox rows
        // and tombstones for tracks still lingering in Navidrome before a scan completes).
        let dangling_discovery: Vec<(String, String)> = sqlx::query_as(
            r#"
            SELECT id, song_id
            FROM discovery_tracks
            WHERE song_id IS NOT NULL
              AND song_id NOT IN (SELECT id FROM tracks)
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox
                  WHERE song_id = discovery_tracks.song_id AND dead_letter = 0
              )
            "#,
        )
        .fetch_all(&mut *tx)
        .await?;
        for (disc_id, sid) in dangling_discovery {
            if !synced_track_ids.contains(&sid) {
                sqlx::query("DELETE FROM discovery_tracks WHERE id = ?")
                    .bind(&disc_id)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        // Garbage-collect dropped_song_tombstones once Navidrome's full-sync snapshot confirms
        // the track is gone OR the tombstone exceeds the 7-day safety TTL, unless a live
        // (`dead_letter = 0`) `drop` mutation is still queued in the outbox.
        let tombstone_cutoff = now_unix().saturating_sub(DROPPED_TOMBSTONE_TTL_SECS);
        let tombstones: Vec<(String, i64)> = sqlx::query_as(
            r#"
            SELECT song_id, dropped_at
            FROM dropped_song_tombstones
            WHERE NOT EXISTS (
                SELECT 1 FROM mutation_outbox
                WHERE song_id = dropped_song_tombstones.song_id
                  AND dead_letter = 0
                  AND kind = 'drop'
            )
            "#,
        )
        .fetch_all(&mut *tx)
        .await?;
        for (sid, dropped_at) in tombstones {
            if !synced_track_ids.contains(&sid) || dropped_at <= tombstone_cutoff {
                sqlx::query("DELETE FROM dropped_song_tombstones WHERE song_id = ?")
                    .bind(&sid)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        tx.commit().await?;

        for path in orphan_audio_paths {
            let _ = tokio::fs::remove_file(&path).await;
        }
        if pins_removed {
            self.cache.reconcile_after_pin_removal_locked().await?;
        }
        Ok(())
    }

    async fn sync_song_ratings(
        &self,
        subsonic: &SubsonicClient,
        now: i64,
        cancelled: &AtomicBool,
    ) -> CoreResult<usize> {
        let mut offset = 0usize;
        let mut remote_songs: Vec<(String, i64, bool)> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();

        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(0);
            }
            let page = subsonic
                .search3_songs("", RATING_SYNC_PAGE_SIZE, offset)
                .await?;
            let count = page.len();
            if count == 0 {
                break;
            }
            for song in page {
                if seen_ids.insert(song.id.clone()) {
                    remote_songs.push((
                        song.id,
                        song.user_rating.unwrap_or(0),
                        song.starred.is_some(),
                    ));
                }
            }
            if count < RATING_SYNC_PAGE_SIZE {
                break;
            }
            offset += count;
        }

        if cancelled.load(Ordering::Relaxed) {
            return Ok(0);
        }

        let mut tx = self.pool.begin().await?;
        let local_rows: Vec<(String, i64, bool)> =
            sqlx::query_as("SELECT id, user_rating, starred FROM tracks")
                .fetch_all(&mut *tx)
                .await?;
        let local_map: HashMap<String, (i64, bool)> = local_rows
            .into_iter()
            .map(|(id, rating, starred)| (id, (rating, starred)))
            .collect();

        let mut updated = 0usize;

        for (id, remote_rating, remote_starred) in &remote_songs {
            if let Some(&(local_rating, local_starred)) = local_map.get(id) {
                if local_rating != *remote_rating || local_starred != *remote_starred {
                    let res = sqlx::query(
                        r#"
                        UPDATE tracks
                        SET user_rating = ?, starred = ?, updated_at = ?
                        WHERE id = ?
                          AND NOT EXISTS (
                              SELECT 1 FROM mutation_outbox
                              WHERE song_id = tracks.id AND dead_letter = 0
                          )
                        "#,
                    )
                    .bind(*remote_rating)
                    .bind(*remote_starred)
                    .bind(now)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                    if res.rows_affected() > 0 {
                        updated += 1;
                    }
                }
            }
        }

        tx.commit().await?;
        Ok(updated)
    }

    async fn sync_discovery_triage(
        &self,
        base: &str,
        subsonic: &SubsonicClient,
        now: i64,
        cancelled: &AtomicBool,
    ) -> CoreResult<usize> {
        let base_trimmed = base.trim_end_matches('/');
        let auth_header = self
            .soulbeet_auth
            .read()
            .await
            .as_ref()
            .map(SoulbeetAuth::header_name_and_value);

        // Prefer `/api/discovery/pending` so local SQLite mirrors ALL pending discovery tracks
        // (both rolling and seasonal) for `is_discovery` flags, Keep/Drop curation, and scrobble
        // suppression even though `/api/discovery/triage` excludes seasonal tracks.
        let pending_url = format!("{base_trimmed}/api/discovery/pending");
        let mut req = self.http.get(&pending_url);
        if let Some((name, ref val)) = auth_header {
            req = req.header(name, val);
        }
        let mut resp = req.send().await?;
        if matches!(
            resp.status(),
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::METHOD_NOT_ALLOWED
        ) {
            let triage_url = format!("{base_trimmed}/api/discovery/triage");
            let mut fallback_req = self.http.get(&triage_url);
            if let Some((name, ref val)) = auth_header {
                fallback_req = fallback_req.header(name, val);
            }
            resp = fallback_req.send().await?;
        }
        if !resp.status().is_success() {
            return Err(CoreError::ServerHttp {
                status: resp.status().as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }

        /// Matches `GET /api/discovery/pending` and `GET /api/discovery/triage`
        /// (`Vec<shared::navidrome::DiscoveryTrack>`).
        #[derive(Deserialize)]
        struct TriageItem {
            id: String,
            #[serde(default)]
            song_id: Option<String>,
            artist: String,
            title: String,
            #[serde(default)]
            album: Option<String>,
            #[serde(default, alias = "folder_path")]
            path: Option<String>,
            #[serde(default, alias = "profile_slug")]
            profile: Option<String>,
            #[serde(default, alias = "mix_slug")]
            pack_slug: Option<String>,
            #[serde(default)]
            rating: Option<u8>,
            #[serde(default = "default_pending")]
            status: String,
            #[serde(default)]
            created_at: Option<String>,
            #[serde(default)]
            expires_at: Option<String>,
            #[serde(default)]
            reason: Option<serde_json::Value>,
            #[serde(default)]
            exclude_from_core_taste: bool,
        }

        fn default_pending() -> String {
            "pending".to_string()
        }

        let items: Vec<TriageItem> = resp.json().await?;
        let count = items.len();
        let mut synced_ids = HashSet::with_capacity(count);
        let mut synced_pending_song_ids: HashSet<String> = HashSet::new();
        let mut pending_disappeared: Vec<(String, String)> = Vec::new();
        let mut removed_disappeared: Vec<(String, String)> = Vec::new();

        {
            let mut tx = self.pool.begin().await?;

            for (idx, item) in items.into_iter().enumerate() {
                synced_ids.insert(item.id.clone());
                let reason_json = item
                    .reason
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?;
                let normalized_status = item.status.trim().to_ascii_lowercase();
                if normalized_status == "pending" {
                    if let Some(ref sid) = item.song_id {
                        if !sid.trim().is_empty() {
                            synced_pending_song_ids.insert(sid.clone());
                        }
                    }
                }
                let album = item.album.filter(|a| !a.is_empty());
                let folder_path = item.path.filter(|p| !p.is_empty());
                let profile_slug = item.profile.filter(|p| !p.is_empty());
                let mix_slug = item.pack_slug.filter(|s| !s.trim().is_empty());
                let song_id_for_rating = item.song_id.clone();
                let rating = item.rating;

                upsert_discovery_track_tx(
                    &mut tx,
                    &LocalDiscoveryTrack {
                        id: item.id,
                        song_id: item.song_id,
                        artist: item.artist,
                        title: item.title,
                        album,
                        folder_path,
                        profile_slug,
                        mix_slug,
                        status: normalized_status,
                        created_at: item.created_at,
                        expires_at: item.expires_at,
                        reason_json,
                        exclude_from_core_taste: item.exclude_from_core_taste,
                        updated_at: now.saturating_sub(idx as i64),
                    },
                    false,
                )
                .await?;

                if let (Some(sid), Some(r)) = (song_id_for_rating.as_deref(), rating) {
                    sqlx::query(
                        r#"
                        UPDATE tracks
                        SET user_rating = ?, updated_at = ?
                        WHERE id = ?
                          AND NOT EXISTS (
                              SELECT 1 FROM mutation_outbox
                              WHERE song_id = tracks.id AND dead_letter = 0
                          )
                        "#,
                    )
                    .bind(i64::from(r.min(5)))
                    .bind(now)
                    .bind(sid)
                    .execute(&mut *tx)
                    .await?;
                }
            }

            // Clear stale drop tombstones for tracks the server authoritatively still returns as
            // pending (e.g. a dead-lettered offline drop or re-imported discovery track), as long
            // as no live drop mutation is still queued locally.
            for sid in &synced_pending_song_ids {
                sqlx::query(
                    r#"
                    DELETE FROM dropped_song_tombstones
                    WHERE song_id = ?
                      AND NOT EXISTS (
                          SELECT 1 FROM mutation_outbox
                          WHERE song_id = ? AND dead_letter = 0 AND kind = 'drop'
                      )
                    "#,
                )
                .bind(sid)
                .bind(sid)
                .execute(&mut *tx)
                .await?;
            }

            // Classify local discovery rows no longer present in server triage without assuming
            // that disappearance means promotion (tracks may have been dropped or expired).
            let local_rows: Vec<(String, Option<String>, String)> =
                sqlx::query_as("SELECT id, song_id, LOWER(status) FROM discovery_tracks")
                    .fetch_all(&mut *tx)
                    .await?;
            for (id, song_id, status) in local_rows {
                if synced_ids.contains(&id) {
                    continue;
                }
                let Some(sid) = song_id.filter(|s| !s.trim().is_empty()) else {
                    sqlx::query("DELETE FROM discovery_tracks WHERE id = ?")
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                    continue;
                };
                let has_live_outbox: i64 = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0)",
                )
                .bind(&sid)
                .fetch_one(&mut *tx)
                .await?;
                if has_live_outbox != 0 {
                    continue;
                }
                if matches!(status.as_str(), "removed" | "removing" | "expired") {
                    removed_disappeared.push((id, sid));
                } else if status == "promoted" {
                    sqlx::query(
                        r#"
                        DELETE FROM discovery_tracks
                        WHERE id = ?
                          AND NOT EXISTS (
                              SELECT 1 FROM mutation_outbox
                              WHERE song_id = ? AND dead_letter = 0
                          )
                        "#,
                    )
                    .bind(&id)
                    .bind(&sid)
                    .execute(&mut *tx)
                    .await?;
                    let still_pending: i64 = sqlx::query_scalar(
                        "SELECT COUNT(1) FROM discovery_tracks WHERE song_id = ? AND LOWER(status) = 'pending'",
                    )
                    .bind(&sid)
                    .fetch_one(&mut *tx)
                    .await?;
                    if still_pending == 0 {
                        sqlx::query(
                            r#"
                            UPDATE tracks
                            SET is_discovery = 0, updated_at = ?
                            WHERE id = ?
                              AND NOT EXISTS (
                                  SELECT 1 FROM mutation_outbox
                                  WHERE song_id = tracks.id AND dead_letter = 0
                              )
                            "#,
                        )
                        .bind(now)
                        .bind(&sid)
                        .execute(&mut *tx)
                        .await?;
                    }
                } else if synced_pending_song_ids.contains(&sid) {
                    sqlx::query("DELETE FROM discovery_tracks WHERE id = ?")
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                } else {
                    pending_disappeared.push((id, sid));
                }
            }

            tx.commit().await?;
        }

        if (pending_disappeared.is_empty() && removed_disappeared.is_empty())
            || cancelled.load(Ordering::Relaxed)
        {
            return Ok(count);
        }

        // Group disappeared discovery rows by `song_id` while excluding any ID that now has a
        // live (`dead_letter = 0`) `drop` outbox mutation.
        struct DisappearedGroup {
            song_id: String,
            disc_ids: Vec<String>,
            is_removed_tombstone: bool,
        }

        let mut groups: Vec<DisappearedGroup> = Vec::new();
        let mut group_idx_by_song: HashMap<String, usize> = HashMap::new();
        for (disc_id, sid, is_removed) in pending_disappeared
            .into_iter()
            .map(|(id, sid)| (id, sid, false))
            .chain(
                removed_disappeared
                    .into_iter()
                    .map(|(id, sid)| (id, sid, true)),
            )
        {
            if let Some(&idx) = group_idx_by_song.get(&sid) {
                let g = &mut groups[idx];
                g.disc_ids.push(disc_id);
                if is_removed {
                    g.is_removed_tombstone = true;
                }
            } else {
                let has_live_drop: i64 = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0 AND kind = 'drop')",
                )
                .bind(&sid)
                .fetch_one(&self.pool)
                .await?;
                if has_live_drop != 0 {
                    continue;
                }
                let idx = groups.len();
                group_idx_by_song.insert(sid.clone(), idx);
                groups.push(DisappearedGroup {
                    song_id: sid,
                    disc_ids: vec![disc_id],
                    is_removed_tombstone: is_removed,
                });
            }
        }

        if groups.is_empty() || cancelled.load(Ordering::Relaxed) {
            return Ok(count);
        }

        let query_song_ids: Vec<String> = groups.iter().map(|g| g.song_id.clone()).collect();
        let status_map: Option<HashMap<String, String>> =
            match self
                .fetch_discovery_statuses(base, &query_song_ids, cancelled)
                .await
            {
                DiscoveryStatusesResult::Authoritative(map) => Some(map),
                DiscoveryStatusesResult::Unsupported => None,
                DiscoveryStatusesResult::TransientError(err) => {
                    tracing::debug!(
                        "transient /api/discovery/statuses failure; deferring disappeared triage reconciliation: {err}"
                    );
                    return Ok(count);
                }
            };

        let mut auth_removed: Vec<DisappearedGroup> = Vec::new();
        let mut auth_promoted: Vec<DisappearedGroup> = Vec::new();
        let mut fallback_pending: Vec<DisappearedGroup> = Vec::new();
        let mut fallback_removed: Vec<DisappearedGroup> = Vec::new();

        for group in groups {
            let status = status_map
                .as_ref()
                .and_then(|m| m.get(&group.song_id))
                .map(String::as_str);
            match status {
                Some("removed" | "removing" | "expired") => auth_removed.push(group),
                Some("promoted") => auth_promoted.push(group),
                Some("pending" | "promoting") => {
                    // Server still considers the track pending or mid-promotion; leave untouched.
                }
                _ => {
                    if group.is_removed_tombstone {
                        fallback_removed.push(group);
                    } else {
                        fallback_pending.push(group);
                    }
                }
            }
        }

        // 1. Authoritatively removed/removing/expired: purge locally and record a tombstone so
        // immediate delta sync before Navidrome finishes scanning cannot resurrect the track.
        for group in auth_removed {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            let has_non_drop_outbox: i64 = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0 AND kind != 'drop')",
            )
            .bind(&group.song_id)
            .fetch_one(&self.pool)
            .await?;
            if has_non_drop_outbox != 0 {
                continue;
            }
            self.cache
                .delete_tracks_local(std::slice::from_ref(&group.song_id))
                .await?;
            for disc_id in &group.disc_ids {
                sqlx::query(
                    r#"
                    DELETE FROM discovery_tracks
                    WHERE id = ?
                      AND NOT EXISTS (
                          SELECT 1 FROM mutation_outbox
                          WHERE song_id = ? AND dead_letter = 0
                      )
                    "#,
                )
                .bind(disc_id)
                .bind(&group.song_id)
                .execute(&self.pool)
                .await?;
            }
        }

        // 2. Authoritatively promoted: clear any dead-lettered 'removed' discovery tombstone and
        // dropped_song_tombstones row, delete stale discovery_tracks rows, and refresh `tracks`
        // with `is_discovery = 0`.
        if !auth_promoted.is_empty() && !cancelled.load(Ordering::Relaxed) {
            let probed: Vec<(DisappearedGroup, CoreResult<SubsonicSong>)> =
                futures::stream::iter(auth_promoted)
                    .map(|group| async move {
                        if cancelled.load(Ordering::Relaxed) {
                            return None;
                        }
                        let res = subsonic.get_song(&group.song_id).await;
                        Some((group, res))
                    })
                    .buffer_unordered(TRIAGE_PROBE_CONCURRENCY)
                    .filter_map(|opt| async move { opt })
                    .collect()
                    .await;

            for (group, probe_res) in probed {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let mut tx = self.pool.begin().await?;
                let has_live_outbox: i64 = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0)",
                )
                .bind(&group.song_id)
                .fetch_one(&mut *tx)
                .await?;
                if has_live_outbox != 0 {
                    tx.commit().await?;
                    continue;
                }

                clear_dropped_song_tombstones_tx(&mut tx, std::slice::from_ref(&group.song_id))
                    .await?;
                for disc_id in &group.disc_ids {
                    sqlx::query("DELETE FROM discovery_tracks WHERE id = ?")
                        .bind(disc_id)
                        .execute(&mut *tx)
                        .await?;
                }
                if synced_pending_song_ids.contains(&group.song_id) {
                    sqlx::query(
                        "DELETE FROM discovery_tracks WHERE song_id = ? AND LOWER(status) IN ('removed', 'removing', 'expired')",
                    )
                    .bind(&group.song_id)
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query("DELETE FROM discovery_tracks WHERE song_id = ?")
                        .bind(&group.song_id)
                        .execute(&mut *tx)
                        .await?;
                }

                let still_pending: i64 = sqlx::query_scalar(
                    "SELECT COUNT(1) FROM discovery_tracks WHERE song_id = ? AND LOWER(status) = 'pending'",
                )
                .bind(&group.song_id)
                .fetch_one(&mut *tx)
                .await?;
                if still_pending == 0 {
                    match probe_res {
                        Ok(song) => {
                            let mut local = song_to_local(song, now);
                            local.is_discovery = false;
                            if local.path.as_deref().is_some_and(is_discovery_path) {
                                local.path = None;
                            }
                            let clear_stale_path = local.path.is_none();
                            upsert_track_exec(&mut *tx, &local, false).await?;
                            if clear_stale_path {
                                clear_stale_discovery_path_tx(&mut tx, &group.song_id, now)
                                    .await?;
                            }
                        }
                        Err(err) => {
                            tracing::debug!(
                                song_id = %group.song_id,
                                "getSong failed while refreshing authoritatively promoted track; flipping local row if present: {err}"
                            );
                            sqlx::query(
                                r#"
                                UPDATE tracks
                                SET is_discovery = 0, updated_at = ?
                                WHERE id = ?
                                  AND NOT EXISTS (
                                      SELECT 1 FROM mutation_outbox
                                      WHERE song_id = tracks.id AND dead_letter = 0
                                  )
                                "#,
                            )
                            .bind(now)
                            .bind(&group.song_id)
                            .execute(&mut *tx)
                            .await?;
                            clear_stale_discovery_path_tx(&mut tx, &group.song_id, now).await?;
                        }
                    }
                }
                tx.commit().await?;
            }
        }

        // 3. Fallback for pending disappeared rows (older server returning 404/405/501 or song ID
        // absent from `/api/discovery/statuses`):
        // - 404 / 410 / Subsonic code 70 -> dropped/expired -> delete locally & clear tombstone
        // - Ok(song) -> ONLY promote when previously stored local `tracks.path` was a real
        //   `Discovery/` path AND `song.path` is now a different, non-empty, non-`Discovery/` path
        //   (never blindly promote when Navidrome `ReportRealPath` may be disabled!)
        // - Otherwise / transient error -> leave untouched for next sync / full reconcile
        if !fallback_pending.is_empty() && !cancelled.load(Ordering::Relaxed) {
            let probe_batch: Vec<DisappearedGroup> = fallback_pending
                .into_iter()
                .take(TRIAGE_DISAPPEARED_PROBE_LIMIT)
                .collect();
            let probed: Vec<(DisappearedGroup, CoreResult<SubsonicSong>)> =
                futures::stream::iter(probe_batch)
                    .map(|group| async move {
                        if cancelled.load(Ordering::Relaxed) {
                            return None;
                        }
                        let res = subsonic.get_song(&group.song_id).await;
                        Some((group, res))
                    })
                    .buffer_unordered(TRIAGE_PROBE_CONCURRENCY)
                    .filter_map(|opt| async move { opt })
                    .collect()
                    .await;

            for (group, probe_res) in probed {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let sid = &group.song_id;
                match probe_res {
                    Err(ref err) if is_missing_item_error(err) => {
                        let has_non_drop_outbox: i64 = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0 AND kind != 'drop')",
                        )
                        .bind(sid)
                        .fetch_one(&self.pool)
                        .await?;
                        if has_non_drop_outbox != 0 {
                            continue;
                        }
                        self.cache
                            .delete_tracks_local(std::slice::from_ref(sid))
                            .await?;
                        let has_live_drop: i64 = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0 AND kind = 'drop')",
                        )
                        .bind(sid)
                        .fetch_one(&self.pool)
                        .await?;
                        if has_live_drop == 0 {
                            clear_dropped_song_tombstones(&self.pool, std::slice::from_ref(sid))
                                .await?;
                        }
                        for disc_id in &group.disc_ids {
                            sqlx::query(
                                r#"
                                DELETE FROM discovery_tracks
                                WHERE id = ?
                                  AND NOT EXISTS (
                                      SELECT 1 FROM mutation_outbox
                                      WHERE song_id = ? AND dead_letter = 0
                                  )
                                "#,
                            )
                            .bind(disc_id)
                            .bind(sid)
                            .execute(&self.pool)
                            .await?;
                        }
                    }
                    Ok(song) => {
                        let old_path: Option<String> = sqlx::query_scalar(
                            "SELECT path FROM tracks WHERE id = ? LIMIT 1",
                        )
                        .bind(sid)
                        .fetch_optional(&self.pool)
                        .await?
                        .flatten();
                        let new_path = song
                            .path
                            .as_deref()
                            .map(str::trim)
                            .filter(|p| !p.is_empty());
                        let proven_promoted = match (old_path.as_deref().map(str::trim), new_path) {
                            (Some(old), Some(new)) => {
                                is_discovery_path(old) && !is_discovery_path(new) && old != new
                            }
                            _ => false,
                        };
                        if !proven_promoted {
                            tracing::debug!(
                                song_id = %sid,
                                "fallback getSong cannot prove promotion (ReportRealPath may be disabled or scan pending); keeping local pending state"
                            );
                            continue;
                        }
                        let mut tx = self.pool.begin().await?;
                        let mut deleted_any = false;
                        for disc_id in &group.disc_ids {
                            let del = sqlx::query(
                                r#"
                                DELETE FROM discovery_tracks
                                WHERE id = ?
                                  AND NOT EXISTS (
                                      SELECT 1 FROM mutation_outbox
                                      WHERE song_id = ? AND dead_letter = 0
                                  )
                                "#,
                            )
                            .bind(disc_id)
                            .bind(sid)
                            .execute(&mut *tx)
                            .await?;
                            if del.rows_affected() > 0 {
                                deleted_any = true;
                            }
                        }
                        if deleted_any {
                            let still_pending: i64 = sqlx::query_scalar(
                                "SELECT COUNT(1) FROM discovery_tracks WHERE song_id = ? AND LOWER(status) = 'pending'",
                            )
                            .bind(sid)
                            .fetch_one(&mut *tx)
                            .await?;
                            if still_pending == 0 {
                                clear_dropped_song_tombstones_tx(
                                    &mut tx,
                                    std::slice::from_ref(sid),
                                )
                                .await?;
                                let mut local = song_to_local(song, now);
                                local.is_discovery = false;
                                upsert_track_exec(&mut *tx, &local, false).await?;
                            }
                        }
                        tx.commit().await?;
                    }
                    Err(err) => {
                        tracing::debug!(
                            song_id = %sid,
                            "transient getSong error while resolving disappeared discovery track; keeping local pending state: {err}"
                        );
                    }
                }
            }
        }

        // 4. Fallback for local removed/removing/expired tombstones once outbox has drained:
        // remove any stray local track rows immediately, and drop both tombstones once
        // Navidrome confirms the song is gone (404/410/70).
        if !fallback_removed.is_empty() && !cancelled.load(Ordering::Relaxed) {
            let probe_batch: Vec<DisappearedGroup> = fallback_removed
                .into_iter()
                .take(TRIAGE_DISAPPEARED_PROBE_LIMIT)
                .collect();
            for group in probe_batch {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let sid = &group.song_id;
                let has_live_outbox: i64 = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0)",
                )
                .bind(sid)
                .fetch_one(&self.pool)
                .await?;
                if has_live_outbox != 0 {
                    continue;
                }
                match subsonic.get_song(sid).await {
                    Err(ref err) if is_missing_item_error(err) => {
                        self.cache
                            .delete_tracks_local(std::slice::from_ref(sid))
                            .await?;
                        clear_dropped_song_tombstones(&self.pool, std::slice::from_ref(sid))
                            .await?;
                        for disc_id in &group.disc_ids {
                            sqlx::query("DELETE FROM discovery_tracks WHERE id = ?")
                                .bind(disc_id)
                                .execute(&self.pool)
                                .await?;
                        }
                    }
                    _ => {
                        // Still present in Navidrome (scan lag) or transient error: keep the
                        // tombstone rows so sync/Endless stay blocked, while purging any stray
                        // track/sonic/offline rows if present.
                        let _cache_guard = self.cache.lock_cache().await;
                        let mut tx = self.pool.begin().await?;
                        let (_, pin_removed, offline_paths) =
                            delete_tracks_local_tx(&mut tx, &[sid.as_str()], false).await?;
                        tx.commit().await?;
                        for path in offline_paths {
                            let _ = tokio::fs::remove_file(path).await;
                        }
                        if pin_removed {
                            self.cache.reconcile_after_pin_removal_locked().await?;
                        }
                    }
                }
            }
        }

        Ok(count)
    }

    async fn fetch_discovery_statuses(
        &self,
        base: &str,
        song_ids: &[String],
        cancelled: &AtomicBool,
    ) -> DiscoveryStatusesResult {
        let mut unique: Vec<&str> = Vec::with_capacity(song_ids.len());
        let mut seen: HashSet<&str> = HashSet::with_capacity(song_ids.len());
        for raw in song_ids {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && seen.insert(trimmed) {
                unique.push(trimmed);
            }
        }
        if unique.is_empty() {
            return DiscoveryStatusesResult::Authoritative(HashMap::new());
        }

        let url = format!("{}/api/discovery/statuses", base.trim_end_matches('/'));
        let auth_header = self
            .soulbeet_auth
            .read()
            .await
            .as_ref()
            .map(SoulbeetAuth::header_name_and_value);

        let mut combined: HashMap<String, String> = HashMap::new();
        for chunk in unique.chunks(DISCOVERY_STATUS_BATCH_SIZE) {
            if cancelled.load(Ordering::Relaxed) {
                return DiscoveryStatusesResult::TransientError("sync cancelled".to_string());
            }
            let mut req = self
                .http
                .post(&url)
                .json(&serde_json::json!({ "song_ids": chunk }));
            if let Some((name, ref val)) = auth_header {
                req = req.header(name, val);
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(err) => return DiscoveryStatusesResult::TransientError(err.to_string()),
            };
            let status = resp.status();
            if matches!(
                status,
                reqwest::StatusCode::NOT_FOUND
                    | reqwest::StatusCode::METHOD_NOT_ALLOWED
                    | reqwest::StatusCode::NOT_IMPLEMENTED
            ) {
                return DiscoveryStatusesResult::Unsupported;
            }
            if !status.is_success() {
                return DiscoveryStatusesResult::TransientError(format!(
                    "HTTP {}",
                    status.as_u16()
                ));
            }
            match resp.json::<HashMap<String, String>>().await {
                Ok(page_map) => {
                    for (k, v) in page_map {
                        combined.insert(k, v.trim().to_ascii_lowercase());
                    }
                }
                Err(err) => return DiscoveryStatusesResult::TransientError(err.to_string()),
            }
        }

        DiscoveryStatusesResult::Authoritative(combined)
    }

    async fn sync_sonic_neighbors(&self, base: &str) -> CoreResult<()> {
        let cur_version = get_cursor(&self.pool, CURSOR_SONIC_NEIGHBORS_VERSION)
            .await?
            .and_then(|raw| raw.trim().parse::<u64>().ok());

        let url = format!("{}/api/client/sonic-neighbors", base.trim_end_matches('/'));
        let mut req = self.http.get(&url);
        if let Some(version) = cur_version {
            req = req.query(&[("since_version", version)]);
        }
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }

        let resp = req.send().await?;
        let status = resp.status();
        if matches!(
            status,
            reqwest::StatusCode::NOT_FOUND
                | reqwest::StatusCode::METHOD_NOT_ALLOWED
                | reqwest::StatusCode::NOT_IMPLEMENTED
        ) {
            tracing::debug!(
                status = status.as_u16(),
                "server does not support /api/client/sonic-neighbors; skipping offline sonic sync"
            );
            return Ok(());
        }
        if !status.is_success() {
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }

        let payload: shared::endless::SonicNeighborsResponse = resp.json().await?;
        if payload.available {
            set_cursor(&self.pool, CURSOR_SONIC_AVAILABLE, "1").await?;
            let changed = cur_version != Some(payload.version);
            if changed && !payload.entries.is_empty() {
                replace_sonic_neighbors_tx(&self.pool, &payload.entries).await?;
                set_cursor(
                    &self.pool,
                    CURSOR_SONIC_NEIGHBORS_VERSION,
                    &payload.version.to_string(),
                )
                .await?;
            } else if changed && payload.entries.is_empty() && payload.version == 0 {
                replace_sonic_neighbors_tx(&self.pool, &[]).await?;
                set_cursor(&self.pool, CURSOR_SONIC_NEIGHBORS_VERSION, "0").await?;
            }
        } else {
            set_cursor(&self.pool, CURSOR_SONIC_AVAILABLE, "0").await?;
            let has_local_sonic = has_any_sonic_neighbors(&self.pool).await?
                || has_any_sonic_meta(&self.pool).await?;
            if cur_version != Some(0) || has_local_sonic {
                replace_sonic_neighbors_tx(&self.pool, &[]).await?;
                set_cursor(&self.pool, CURSOR_SONIC_NEIGHBORS_VERSION, "0").await?;
            }
        }
        Ok(())
    }

    /// Fetches live contextual mix summaries (including any active preparation status) from
    /// `GET /api/discovery/contextual-mixes`.
    /// Returns an empty list if `soulbeet_base_url` is unset or the server returns HTTP 404.
    pub async fn fetch_contextual_mixes(
        &self,
    ) -> CoreResult<Vec<shared::recommendation::ContextualMixSummary>> {
        let Some(base) = self.soulbeet_base_url.as_deref() else {
            return Ok(Vec::new());
        };
        Ok(self
            .fetch_contextual_mixes_from(base)
            .await?
            .unwrap_or_default())
    }

    /// Lightweight contextual-mix refresh gated by `CURSOR_MIXES_VALID_UNTIL_MS`.
    /// Returns `Ok(false)` immediately when fresh (unless `force` is `true`), or acquires
    /// `sync_lock`, re-checks staleness, and runs `sync_contextual_mixes`.
    pub async fn sync_contextual_mixes_if_stale(&self, force: bool) -> CoreResult<bool> {
        let never = AtomicBool::new(false);
        self.sync_contextual_mixes_if_stale_cancellable(force, &never)
            .await
    }

    pub async fn sync_contextual_mixes_if_stale_cancellable(
        &self,
        force: bool,
        cancelled: &AtomicBool,
    ) -> CoreResult<bool> {
        let Some(base) = self.soulbeet_base_url.as_deref() else {
            return Ok(false);
        };
        if !force && self.contextual_mixes_are_fresh().await? {
            return Ok(false);
        }
        let _sync_guard = self.sync_lock.lock().await;
        if cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        // Re-check staleness after acquiring `sync_lock` to prevent thundering herd.
        if !force && self.contextual_mixes_are_fresh().await? {
            return Ok(false);
        }
        let (_, changed) = self
            .sync_contextual_mixes(base, now_unix(), cancelled)
            .await?;
        Ok(changed)
    }

    async fn contextual_mixes_are_fresh(&self) -> CoreResult<bool> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let raw = get_cursor(&self.pool, CURSOR_MIXES_VALID_UNTIL_MS).await?;
        let Some(valid_until_ms) = raw.and_then(|s| s.trim().parse::<i64>().ok()) else {
            return Ok(false);
        };
        Ok(now_ms < valid_until_ms)
    }

    async fn fetch_contextual_mixes_from(
        &self,
        base: &str,
    ) -> CoreResult<Option<Vec<shared::recommendation::ContextualMixSummary>>> {
        let local_now = Local::now();
        let local_hour = local_now.hour();
        let local_weekday = local_now.weekday().number_from_monday();
        let coords = *self
            .weather_coords
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let mut url = format!(
            "{}/api/discovery/contextual-mixes?local_hour={local_hour}&local_weekday={local_weekday}",
            base.trim_end_matches('/')
        );
        if let Some((lat, lon)) = coords {
            use std::fmt::Write;
            let _ = write!(&mut url, "&lat={lat:.1}&lon={lon:.1}");
        }
        let mut req = self.http.get(&url);
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let resp = req.send().await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(CoreError::ServerHttp {
                status: resp.status().as_u16(),
                body: resp.text().await.unwrap_or_default(),
            });
        }

        let mixes: Vec<shared::recommendation::ContextualMixSummary> = resp.json().await?;
        Ok(Some(mixes))
    }

    /// Syncs Soulbeet's active contextual mixes (including Drive Mix, seasonal packs, and moment
    /// mixes) into the local `playlists` mirror so Android Auto's "For You" tab has instant,
    /// zero-network access to Drive Mix and every active mix even when not materialized in Navidrome.
    /// Returns `(protected_track_ids, changed)` where `protected_track_ids` are referenced by active
    /// synthetic `mix:*` playlists so full-sync pruning preserves their cached rows and offline files,
    /// and `changed` is `true` only when local playlists, tracklists, or tracks actually changed.
    async fn sync_contextual_mixes(
        &self,
        base: &str,
        now: i64,
        cancelled: &AtomicBool,
    ) -> CoreResult<(HashSet<String>, bool)> {
        let Some(mixes) = self.fetch_contextual_mixes_from(base).await? else {
            return Ok((HashSet::new(), false));
        };
        if let Some(valid_until) = mixes.iter().filter_map(|m| m.valid_until_unix_ms).min() {
            let _ = set_cursor(&self.pool, CURSOR_MIXES_VALID_UNTIL_MS, &valid_until.to_string()).await;
        } else {
            let _ = delete_cursor(&self.pool, CURSOR_MIXES_VALID_UNTIL_MS).await;
        }
        let before_fingerprint = contextual_playlists_fingerprint(&self.pool).await?;
        let mut tracks_changed = false;

        // Record ALL active synthetic IDs and active priority Navidrome playlist IDs upfront
        // (before capping or fetching /playlist) so transient network failures or pagination caps
        // never delete cached offline `mix:*` rows or falsely reset active priority flags.
        let mut active_synthetic_ids: HashSet<String> = mixes
            .iter()
            .map(|m| format!("mix:{}", m.slug))
            .collect();
        let active_priority_nav_ids: HashSet<String> = mixes
            .iter()
            .filter(|m| m.offline_priority)
            .filter_map(|m| m.navidrome_playlist_id.clone())
            .collect();
        let mut protected_track_ids: HashSet<String> = HashSet::new();

        for mix in mixes.into_iter().take(48) {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            let kind_str = match mix.kind {
                shared::recommendation::ContextualMixKind::Seasonal => "seasonal",
                shared::recommendation::ContextualMixKind::Moment => "moment",
                shared::recommendation::ContextualMixKind::Rolling => "discovery",
            };
            let title = mix
                .custom_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    shared::recommendation::canonical_mix_title(
                        &mix.slug,
                        Some(&mix.i18n_key),
                        None,
                    )
                });

            let synthetic_id = format!("mix:{}", mix.slug);

            if let Some(ref nav_pl_id) = mix.navidrome_playlist_id {
                // Enrich existing Navidrome playlist row with canonical kind, slug, offline priority, and clean title.
                let res = sqlx::query(
                    "UPDATE playlists SET name = ?, kind = ?, slug = ?, offline_priority = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&title)
                .bind(kind_str)
                .bind(&mix.slug)
                .bind(mix.offline_priority)
                .bind(now)
                .bind(nav_pl_id)
                .execute(&self.pool)
                .await?;
                if res.rows_affected() > 0 {
                    // Real Navidrome playlist exists locally; any older synthetic shadow can be pruned.
                    active_synthetic_ids.remove(&synthetic_id);
                    continue;
                }
            }

            // Ephemeral contextual mix (e.g. Drive Mix, Focus, Morning, Late Night, Weather):
            // materialize its tracklist once into synthetic playlist `mix:<slug>` so Android Auto
            // can browse and play it offline-first with zero network calls on tap.
            let should_materialize = mix.slug == "drive"
                || mix.offline_priority
                || kind_str == "moment"
                || kind_str == "seasonal";
            if !should_materialize {
                active_synthetic_ids.remove(&synthetic_id);
                continue;
            }

            let pl_url = format!(
                "{}/api/discovery/contextual-mixes/playlist?slug={}",
                base.trim_end_matches('/'),
                url::form_urlencoded::byte_serialize(mix.slug.as_bytes()).collect::<String>()
            );
            let mut pl_req = self.http.get(&pl_url);
            if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
                let (name, val) = auth.header_name_and_value();
                pl_req = pl_req.header(name, val);
            }
            let pl_resp = match pl_req.send().await {
                Ok(r) if r.status().is_success() => r,
                Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => {
                    active_synthetic_ids.remove(&synthetic_id);
                    continue;
                }
                _ => {
                    // Transient error: preserve any previously cached tracklist for this active mix.
                    continue;
                }
            };
            let Ok(materialized) = pl_resp
                .json::<shared::recommendation::ContextualMixPlaylist>()
                .await
            else {
                continue;
            };
            if materialized.tracks.is_empty() {
                active_synthetic_ids.remove(&synthetic_id);
                continue;
            }

            let mut tx = self.pool.begin().await?;
            let mut track_ids = Vec::with_capacity(materialized.tracks.len());
            let mut total_duration_secs: i64 = 0;

            for mt in materialized.tracks {
                if is_song_locally_dropped_exec(&mut *tx, &mt.song_id).await? {
                    continue;
                }
                let dur = i64::from(mt.duration_s.unwrap_or(0));
                total_duration_secs += dur;
                let exists: i64 =
                    sqlx::query_scalar("SELECT COUNT(1) FROM tracks WHERE id = ?")
                        .bind(&mt.song_id)
                        .fetch_one(&mut *tx)
                        .await?;
                if exists == 0 {
                    upsert_track_exec(
                        &mut *tx,
                        &LocalTrack {
                            id: mt.song_id.clone(),
                            title: mt.title,
                            artist_id: None,
                            artist_name: mt.artist,
                            album_id: None,
                            album_name: mt.album.unwrap_or_default(),
                            track_number: None,
                            disc_number: None,
                            duration_secs: dur,
                            year: None,
                            genre: None,
                            bit_rate: None,
                            suffix: mt.suffix.clone(),
                            content_type: mt.content_type.clone(),
                            size_bytes: None,
                            cover_art_id: (!mt.song_id.trim().is_empty()).then(|| mt.song_id.clone()),
                            path: None,
                            starred: mt.starred,
                            user_rating: i64::from(mt.rating.unwrap_or(0)),
                            play_count: 0,
                            last_played_at: None,
                            musicbrainz_id: None,
                            is_discovery: !mt.owned,
                            created_at: None,
                            rg_track_gain: None,
                            rg_album_gain: None,
                            rg_track_peak: None,
                            rg_album_peak: None,
                            updated_at: now,
                        },
                        false,
                    )
                    .await?;
                    tracks_changed = true;
                } else {
                    if mt.suffix.is_some() || mt.content_type.is_some() {
                        let res = sqlx::query(
                            r#"
                            UPDATE tracks
                            SET suffix = COALESCE(NULLIF(TRIM(suffix), ''), ?),
                                content_type = COALESCE(NULLIF(TRIM(content_type), ''), ?),
                                updated_at = ?
                            WHERE id = ?
                              AND (
                                  (suffix IS NULL OR TRIM(suffix) = '')
                                  OR (content_type IS NULL OR TRIM(content_type) = '')
                              )
                            "#,
                        )
                        .bind(&mt.suffix)
                        .bind(&mt.content_type)
                        .bind(now)
                        .bind(&mt.song_id)
                        .execute(&mut *tx)
                        .await?;
                        if res.rows_affected() > 0 {
                            tracks_changed = true;
                        }
                    }
                    if !mt.owned {
                        let res = sqlx::query(
                            r#"
                            UPDATE tracks
                            SET is_discovery = 1, updated_at = ?
                            WHERE id = ?
                              AND is_discovery = 0
                              AND starred = 0
                              AND NOT EXISTS (
                                  SELECT 1 FROM mutation_outbox
                                  WHERE song_id = tracks.id AND dead_letter = 0
                              )
                              AND NOT EXISTS (
                                  SELECT 1 FROM discovery_tracks
                                  WHERE song_id = tracks.id AND LOWER(status) != 'pending'
                              )
                            "#,
                        )
                        .bind(now)
                        .bind(&mt.song_id)
                        .execute(&mut *tx)
                        .await?;
                        if res.rows_affected() > 0 {
                            tracks_changed = true;
                        }
                    }
                }
                protected_track_ids.insert(mt.song_id.clone());
                track_ids.push(mt.song_id);
            }

            let comment = if mix.offline_priority {
                Some(format!("soulbeet:contextual:{} offline_priority", mix.slug))
            } else {
                Some(format!("soulbeet:contextual:{}", mix.slug))
            };
            upsert_playlist_authoritative_exec(
                &mut *tx,
                &LocalPlaylist {
                    id: synthetic_id.clone(),
                    name: title,
                    comment,
                    owner: None,
                    song_count: track_ids.len() as i64,
                    duration_secs: total_duration_secs,
                    cover_art_id: None,
                    is_smart: true,
                    kind: kind_str.to_string(),
                    slug: Some(mix.slug),
                    changed_at: None,
                    offline_priority: mix.offline_priority,
                    updated_at: now,
                },
            )
            .await?;
            replace_playlist_tracks_tx(&mut tx, &synthetic_id, &track_ids).await?;
            tx.commit().await?;
        }

        // Prune stale synthetic `mix:*` rows no longer active (including offline_pins cleanup).
        let mut pins_removed = false;
        if !cancelled.load(Ordering::Relaxed) {
            let existing_mix_ids: Vec<String> =
                sqlx::query_scalar("SELECT id FROM playlists WHERE id LIKE 'mix:%'")
                    .fetch_all(&self.pool)
                    .await?;
            let stale: Vec<String> = existing_mix_ids
                .into_iter()
                .filter(|id| !active_synthetic_ids.contains(id))
                .collect();
            if !stale.is_empty() {
                let mut tx = self.pool.begin().await?;
                for id in stale {
                    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                    let pin_res = sqlx::query(
                        "DELETE FROM offline_pins WHERE target_kind = 'playlist' AND target_id = ?",
                    )
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                    if pin_res.rows_affected() > 0 {
                        pins_removed = true;
                    }
                    sqlx::query("DELETE FROM playlists WHERE id = ?")
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                }
                tx.commit().await?;
            }

            // Reset stale `offline_priority = 1` on deactivated Navidrome-backed playlists while
            // preserving explicit Drive Mix slugs and comment-tagged priority playlists.
            let candidate_stale_priority_ids: Vec<String> = sqlx::query_scalar(
                r#"
                SELECT id FROM playlists
                WHERE offline_priority = 1
                  AND id NOT LIKE 'mix:%'
                  AND TRIM(LOWER(COALESCE(slug, ''))) NOT IN ('drive', 'drive_mix', 'drive-mix')
                  AND LOWER(COALESCE(comment, '')) NOT LIKE '%offline_priority%'
                "#,
            )
            .fetch_all(&self.pool)
            .await?;
            let stale_priority_ids: Vec<String> = candidate_stale_priority_ids
                .into_iter()
                .filter(|id| !active_priority_nav_ids.contains(id))
                .collect();
            if !stale_priority_ids.is_empty() {
                let mut tx = self.pool.begin().await?;
                for id in stale_priority_ids {
                    sqlx::query(
                        "UPDATE playlists SET offline_priority = 0, updated_at = ? WHERE id = ?",
                    )
                    .bind(now)
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                }
                tx.commit().await?;
            }

            let has_contextual_pins: i64 = sqlx::query_scalar(
                "SELECT COUNT(1) FROM offline_pins WHERE target_kind IN ('drive_mix', 'weekly_radar', 'seasonal_pack', 'playlist')",
            )
            .fetch_one(&self.pool)
            .await?;
            if pins_removed || has_contextual_pins > 0 {
                self.cache.reconcile_after_pin_removal().await?;
            }
        }

        // Also protect tracks of any preserved (not-pruned) synthetic `mix:*` playlists.
        let preserved_tracks: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT track_id FROM playlist_tracks WHERE playlist_id LIKE 'mix:%'",
        )
        .fetch_all(&self.pool)
        .await?;
        protected_track_ids.extend(preserved_tracks);

        let after_fingerprint = contextual_playlists_fingerprint(&self.pool).await?;
        let changed = tracks_changed || before_fingerprint != after_fingerprint;

        Ok((protected_track_ids, changed))
    }
}

#[derive(Hash, sqlx::FromRow)]
struct PlaylistFingerprintRow {
    id: String,
    name: String,
    kind: String,
    slug: Option<String>,
    offline_priority: i64,
    song_count: i64,
    comment: Option<String>,
}

async fn contextual_playlists_fingerprint(pool: &SqlitePool) -> CoreResult<u64> {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let playlists = sqlx::query_as::<_, PlaylistFingerprintRow>(
        r#"
        SELECT id, name, kind, slug, offline_priority, song_count, comment
        FROM playlists
        ORDER BY id ASC
        "#,
    )
    .fetch_all(pool)
    .await?;
    playlists.hash(&mut hasher);

    let mix_tracks: Vec<(String, i64, String)> = sqlx::query_as(
        r#"
        SELECT playlist_id, position, track_id
        FROM playlist_tracks
        WHERE playlist_id LIKE 'mix:%'
        ORDER BY playlist_id ASC, position ASC
        "#,
    )
    .fetch_all(pool)
    .await?;
    mix_tracks.hash(&mut hasher);

    Ok(hasher.finish())
}

async fn clear_stale_discovery_path_tx(
    tx: &mut Transaction<'_, Sqlite>,
    song_id: &str,
    now: i64,
) -> CoreResult<()> {
    let existing_path: Option<String> =
        sqlx::query_scalar("SELECT path FROM tracks WHERE id = ? LIMIT 1")
            .bind(song_id)
            .fetch_optional(&mut **tx)
            .await?
            .flatten();
    if existing_path.as_deref().is_some_and(is_discovery_path) {
        sqlx::query(
            r#"
            UPDATE tracks
            SET path = NULL, updated_at = ?
            WHERE id = ?
              AND NOT EXISTS (
                  SELECT 1 FROM mutation_outbox
                  WHERE song_id = tracks.id AND dead_letter = 0
              )
            "#,
        )
        .bind(now)
        .bind(song_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn store_album_detail_tx(
    tx: &mut Transaction<'_, Sqlite>,
    detail: &SubsonicAlbumDetail,
    now: i64,
) -> CoreResult<usize> {
    let mut live_songs = Vec::with_capacity(detail.song.len());
    for song in &detail.song {
        if !is_song_locally_dropped_exec(&mut **tx, &song.id).await? {
            live_songs.push(song);
        }
    }
    if !detail.song.is_empty() && live_songs.is_empty() {
        return Ok(0);
    }
    let (song_count, duration_secs) = if live_songs.len() == detail.song.len() {
        (detail.song_count, detail.duration)
    } else {
        let dur: i64 = live_songs.iter().map(|s| s.duration.max(0)).sum();
        (live_songs.len() as i64, dur)
    };
    upsert_album_exec(
        &mut **tx,
        &LocalAlbum {
            id: detail.id.clone(),
            name: detail.name.clone(),
            artist_id: detail.artist_id.clone(),
            artist_name: detail.artist.clone(),
            year: detail.year,
            genre: detail.genre.clone(),
            song_count,
            duration_secs,
            cover_art_id: detail.cover_art.clone(),
            starred: detail.starred.is_some(),
            created_at: detail.created.clone(),
            updated_at: now,
        },
    )
    .await?;

    let mut synced = 0usize;
    for song in live_songs {
        upsert_track_exec(&mut **tx, &song_to_local(song.clone(), now), false).await?;
        synced += 1;
    }
    Ok(synced)
}

fn is_timestamp_newer(candidate: &str, baseline: &str) -> bool {
    if baseline.is_empty() {
        return !candidate.is_empty();
    }
    match (
        DateTime::parse_from_rfc3339(candidate),
        DateTime::parse_from_rfc3339(baseline),
    ) {
        (Ok(c), Ok(b)) => c > b,
        _ => candidate > baseline,
    }
}

/// Returns true when `path` points to a file inside a Soulbeet `Discovery/` staging folder.
pub fn is_discovery_path(path: &str) -> bool {
    shared::recommendation::is_discovery_path(path)
}

fn song_to_local(song: SubsonicSong, now: i64) -> LocalTrack {
    let is_discovery = song.path.as_deref().is_some_and(is_discovery_path);
    let rg = song
        .replay_gain
        .and_then(shared::replaygain::ReplayGainInfo::sanitized);
    LocalTrack {
        id: song.id,
        title: song.title,
        artist_id: song.artist_id,
        artist_name: song.artist,
        album_id: song.album_id,
        album_name: song.album,
        track_number: song.track,
        disc_number: song.disc_number,
        duration_secs: song.duration,
        year: song.year,
        genre: song.genre,
        bit_rate: song.bit_rate,
        suffix: song.suffix,
        content_type: song.content_type,
        size_bytes: song.size,
        cover_art_id: song.cover_art,
        path: song.path,
        starred: song.starred.is_some(),
        user_rating: song.user_rating.unwrap_or(0),
        play_count: song.play_count.unwrap_or(0),
        last_played_at: None,
        musicbrainz_id: song.music_brainz_id,
        is_discovery,
        created_at: song.created,
        rg_track_gain: rg.and_then(|r| r.track_gain),
        rg_album_gain: rg.and_then(|r| r.album_gain),
        rg_track_peak: rg.and_then(|r| r.track_peak),
        rg_album_peak: rg.and_then(|r| r.album_peak),
        updated_at: now,
    }
}

fn infer_playlist_offline_priority(comment: Option<&str>, slug: Option<&str>) -> bool {
    if comment
        .map(|c| c.to_ascii_lowercase().contains("offline_priority"))
        .unwrap_or(false)
    {
        return true;
    }
    slug.map(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "drive" | "drive_mix" | "drive-mix"
        )
    })
    .unwrap_or(false)
}

fn is_moment_slug(slug: &str) -> bool {
    slug.starts_with("taste_island_")
        || slug.starts_with("decade_")
        || matches!(
            slug,
            "drive"
                | "drive-mix"
                | "drive_mix"
                | "morning"
                | "morning-boost"
                | "morning_boost"
                | "focus"
                | "focus-flow"
                | "focus_flow"
                | "late_night"
                | "late-night"
                | "evening_unwind"
                | "evening-unwind"
                | "friday_night"
                | "friday-night"
                | "sunday_morning"
                | "sunday-morning"
                | "dinner_groove"
                | "dinner-groove"
                | "rainy_day"
                | "snow_day"
                | "storm_night"
                | "sunny_day"
                | "forgotten_gems"
                | "fresh_arrivals"
        )
}

fn infer_discovery_slug(lower_name: &str) -> Option<String> {
    if lower_name.contains("weekly radar")
        || lower_name.contains("fresh picks")
        || lower_name.contains("balanced")
    {
        Some("weekly_radar".to_string())
    } else if lower_name.contains("comfort") || lower_name.contains("conservative") {
        Some("comfort".to_string())
    } else if lower_name.contains("deep cuts") || lower_name.contains("adventurous") {
        Some("deep_cuts".to_string())
    } else if lower_name.contains("fresh arrivals") {
        Some("fresh_arrivals".to_string())
    } else {
        None
    }
}

fn is_canonical_winter_holiday_name(lower_name: &str) -> bool {
    let trimmed = lower_name.trim();
    let stripped = trimmed
        .strip_prefix("soulbeet:")
        .map(str::trim)
        .unwrap_or(trimmed);
    matches!(
        stripped,
        "christmas"
            | "christmas mix"
            | "winter holiday"
            | "winter holiday mix"
            | "holiday mix"
            | "noël"
            | "noel"
            | "noël mix"
            | "noel mix"
            | "noël à la française"
            | "noel a la francaise"
    )
}

pub fn classify_playlist(name: &str, comment: Option<&str>) -> (String, Option<String>, bool) {
    let lower_name = name.to_lowercase();
    let lower_comment = comment.unwrap_or_default().to_lowercase();

    if let Some(rest) = lower_comment.split("soulbeet:contextual:").nth(1) {
        let slug = rest
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| Some(slugify(&lower_name)));
        let kind = if slug.as_deref().is_some_and(is_moment_slug) {
            "moment"
        } else {
            "seasonal"
        };
        return (kind.to_string(), slug, true);
    }

    if lower_comment.contains("soulbeet discovery") {
        let slug = infer_discovery_slug(&lower_name).or_else(|| Some(slugify(&lower_name)));
        return ("discovery".to_string(), slug, true);
    }

    if lower_comment.contains("seasonal:") || lower_name.contains("seasonal") {
        let slug = lower_comment
            .split("seasonal:")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .map(ToString::to_string)
            .or_else(|| {
                if is_canonical_winter_holiday_name(&lower_name) {
                    Some("winter_holiday".to_string())
                } else {
                    Some(slugify(&lower_name))
                }
            });
        return ("seasonal".to_string(), slug, true);
    }
    if lower_name.contains("weekly radar")
        || lower_name.contains("comfort mix")
        || lower_name.contains("comfort zone")
        || lower_name.contains("deep cuts")
        || lower_name.contains("fresh picks")
        || lower_name.contains("fresh arrivals")
        || lower_name.contains("discovery")
    {
        let slug = infer_discovery_slug(&lower_name).or_else(|| Some(slugify(&lower_name)));
        return ("discovery".to_string(), slug, true);
    }
    if is_canonical_winter_holiday_name(&lower_name) {
        return (
            "seasonal".to_string(),
            Some("winter_holiday".to_string()),
            true,
        );
    }
    if lower_comment.contains("moment:")
        || lower_name.contains("drive mix")
        || lower_name.contains("focus flow")
        || lower_name.contains("deep focus")
        || lower_name.contains("late night")
        || lower_name.contains("morning boost")
        || lower_name.contains("morning lift")
        || lower_name.contains("weekend warmup")
        || lower_name.contains("friday night warmup")
    {
        let slug = lower_comment
            .split("moment:")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .map(ToString::to_string)
            .or_else(|| {
                if lower_name.contains("drive") {
                    Some("drive".to_string())
                } else if lower_name.contains("weekend warmup")
                    || lower_name.contains("friday night warmup")
                {
                    Some("friday_night".to_string())
                } else {
                    Some(slugify(&lower_name))
                }
            });
        return ("moment".to_string(), slug, false);
    }
    if lower_comment.contains("smart") {
        return ("smart".to_string(), None, true);
    }
    ("user".to_string(), None, false)
}

fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

fn is_missing_item_error(err: &CoreError) -> bool {
    matches!(
        err,
        CoreError::ServerHttp {
            status: 404 | 410,
            ..
        } | CoreError::Subsonic { code: 70, .. }
    )
}

async fn fetch_album_details_batch(
    subsonic: &SubsonicClient,
    album_ids: Vec<String>,
    cancelled: &AtomicBool,
) -> CoreResult<Vec<SubsonicAlbumDetail>> {
    if album_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut results = Vec::with_capacity(album_ids.len());
    let mut stream = futures::stream::iter(album_ids)
        .map(|album_id| async move {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(None);
            }
            match subsonic.get_album(&album_id).await {
                Ok(detail) => Ok(Some(detail)),
                Err(err) if is_missing_item_error(&err) => {
                    tracing::warn!(
                        album_id = %album_id,
                        "skipping missing album during sync: {err}"
                    );
                    Ok(None)
                }
                Err(err) => Err(err),
            }
        })
        .buffer_unordered(ALBUM_DETAIL_CONCURRENCY);

    while let Some(res) = stream.next().await {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        if let Some(detail) = res? {
            results.push(detail);
        }
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::is_discovery_path;

    #[test]
    fn is_discovery_path_matches_staged_layouts_and_ignores_owned_discovery_albums() {
        // Staged Discovery paths (root, leading slash, dot-relative, user-prefixed, full mount, Windows)
        assert!(is_discovery_path("Discovery/Balanced/Justice - DANCE.flac"));
        assert!(is_discovery_path("/Discovery/Balanced/Justice - DANCE.flac"));
        assert!(is_discovery_path("./Discovery/Balanced/Justice - DANCE.flac"));
        assert!(is_discovery_path("discovery/explore/track.mp3"));
        assert!(is_discovery_path("Discovery/track.flac"));
        assert!(is_discovery_path("alice/Discovery/Balanced/Artist/Album/01.flac"));
        assert!(is_discovery_path(
            "/music/alice/Discovery/Seasonal/winter_holiday/01.flac"
        ));
        assert!(is_discovery_path("alice\\Discovery\\Explore\\track.flac"));
        assert!(is_discovery_path("C:\\Music\\alice\\Discovery\\Balanced\\01.flac"));

        // Non-discovery paths (owned albums named "Discovery", multi-disc sets, filenames, empty)
        assert!(!is_discovery_path("Daft Punk/Discovery/01 One More Time.flac"));
        assert!(!is_discovery_path(
            "alice/Daft Punk/Discovery/01 One More Time.flac"
        ));
        assert!(!is_discovery_path(
            "/music/alice/Daft Punk/Discovery/01 One More Time.flac"
        ));
        assert!(!is_discovery_path(
            "Daft Punk/Discovery/Disc 1/01 One More Time.flac"
        ));
        assert!(!is_discovery_path("Daft Punk/Discovery/CD2/01.flac"));
        assert!(!is_discovery_path("Artist/My Discovery/Album/01.flac"));
        assert!(!is_discovery_path("Artist/Album/Discovery.flac"));
        assert!(!is_discovery_path("Discovery"));
        assert!(!is_discovery_path("Discovery/"));
        assert!(!is_discovery_path(""));
    }

    #[tokio::test]
    async fn bootstrap_and_sonic_neighbors_sync_handle_versions_and_404_compat() {
        use std::path::Path;
        use std::sync::atomic::{AtomicU8, Ordering};
        use std::sync::Arc;

        use axum::extract::Query;
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;
        use shared::endless::{SonicNeighborEdge, SonicNeighborsEntry, SonicNeighborsResponse};
        use tempfile::TempDir;
        use tokio::net::TcpListener;
        use tokio::sync::RwLock;

        use crate::cache::CacheManager;
        use crate::db;
        use crate::models::{CachePolicy, SoulbeetAuth};
        use crate::sync::{
            SyncEngine, CURSOR_SONIC_AVAILABLE, CURSOR_SONIC_NEIGHBORS_VERSION,
        };

        let mode = Arc::new(AtomicU8::new(0));
        let mode_clone = mode.clone();

        #[derive(serde::Deserialize)]
        struct SinceQuery {
            since_version: Option<u64>,
        }

        let app = Router::new()
            .route(
                "/api/client/bootstrap",
                get(|| async {
                    Json(json!({
                        "user_id": "u1",
                        "username": "alice",
                        "is_admin": false,
                        "navidrome": null,
                        "capabilities": {
                            "acquire_and_play": true,
                            "connect_ws": true,
                            "lyrics_fetch": true,
                            "discovery": true,
                            "multi_listener_guard": true,
                            "sonic_analysis": true
                        },
                        "promote_threshold": 3,
                        "auto_delete_enabled": false,
                        "discovery_enabled": true
                    }))
                }),
            )
            .route(
                "/api/client/sonic-neighbors",
                get(move |Query(q): Query<SinceQuery>| {
                    let mode = mode_clone.clone();
                    async move {
                        match mode.load(Ordering::SeqCst) {
                            // 0: older server returns 404
                            0 => StatusCode::NOT_FOUND.into_response(),
                            // 1: returns version 5 with entries (or empty when since_version == 5)
                            1 => {
                                let entries = if q.since_version == Some(5) {
                                    vec![]
                                } else {
                                    vec![SonicNeighborsEntry {
                                        song_id: "s1".into(),
                                        bpm: Some(120.0),
                                        camelot_key: Some("8A".into()),
                                        energy: Some(0.7),
                                        neighbors: vec![SonicNeighborEdge {
                                            neighbor_song_id: "s2".into(),
                                            similarity: 0.92,
                                        }],
                                    }]
                                };
                                Json(SonicNeighborsResponse {
                                    version: 5,
                                    available: true,
                                    entries,
                                })
                                .into_response()
                            }
                            // 2: real server payload when sonic index is empty (`available: false`, `version: 0`)
                            _ => Json(SonicNeighborsResponse {
                                version: 0,
                                available: false,
                                entries: vec![],
                            })
                            .into_response(),
                        }
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = TempDir::new().unwrap();
        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let http = reqwest::Client::new();
        let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("tok".into()))));
        let navi = Arc::new(RwLock::new(None));
        let cache = CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let engine = SyncEngine::new(pool.clone(), http, Some(base.clone()), auth, navi, cache);

        // Bootstrap persists capabilities.sonic_analysis into CURSOR_SONIC_AVAILABLE.
        let boot = engine.fetch_bootstrap().await.unwrap().unwrap();
        assert!(boot.capabilities.sonic_analysis);
        assert_eq!(
            db::get_cursor(&pool, CURSOR_SONIC_AVAILABLE).await.unwrap().as_deref(),
            Some("1")
        );

        // Mode 0 (404 on older server) is non-fatal.
        engine.sync_sonic_neighbors(&base).await.unwrap();
        assert!(!db::has_any_sonic_neighbors(&pool).await.unwrap());

        // Mode 1 (version 5) writes neighbors + updates cursor.
        mode.store(1, Ordering::SeqCst);
        engine.sync_sonic_neighbors(&base).await.unwrap();
        assert!(db::has_any_sonic_neighbors(&pool).await.unwrap());
        assert_eq!(
            db::get_cursor(&pool, CURSOR_SONIC_NEIGHBORS_VERSION)
                .await
                .unwrap()
                .as_deref(),
            Some("5")
        );

        // Repeat sync at version 5 gets empty entries and preserves local table.
        engine.sync_sonic_neighbors(&base).await.unwrap();
        assert!(db::has_any_sonic_neighbors(&pool).await.unwrap());

        // Mode 2 (real server wire payload: available=false, version=0, empty entries) wipes both
        // track_sonic_neighbors and track_sonic_meta and updates cursors to 0.
        mode.store(2, Ordering::SeqCst);
        engine.sync_sonic_neighbors(&base).await.unwrap();
        assert!(!db::has_any_sonic_neighbors(&pool).await.unwrap());
        assert!(!db::has_any_sonic_meta(&pool).await.unwrap());
        assert_eq!(
            db::get_cursor(&pool, CURSOR_SONIC_AVAILABLE)
                .await
                .unwrap()
                .as_deref(),
            Some("0")
        );
        assert_eq!(
            db::get_cursor(&pool, CURSOR_SONIC_NEIGHBORS_VERSION)
                .await
                .unwrap()
                .as_deref(),
            Some("0")
        );

        server.abort();
    }

    #[test]
    fn classify_playlist_classifies_daily_mixes_and_vault_mixes_as_moment() {
        use super::classify_playlist;

        assert_eq!(
            classify_playlist("Daily Mix 1", Some("soulbeet:contextual:taste_island_core_1")),
            ("moment".into(), Some("taste_island_core_1".into()), true)
        );
        assert_eq!(
            classify_playlist(
                "Musicals & Stage",
                Some("soulbeet:contextual:taste_island_specialty_musical")
            ),
            (
                "moment".into(),
                Some("taste_island_specialty_musical".into()),
                true
            )
        );
        assert_eq!(
            classify_playlist("Forgotten Gems", Some("soulbeet:contextual:forgotten_gems")),
            ("moment".into(), Some("forgotten_gems".into()), true)
        );
        assert_eq!(
            classify_playlist("Fresh Arrivals", Some("soulbeet:contextual:fresh_arrivals")),
            ("moment".into(), Some("fresh_arrivals".into()), true)
        );
        assert_eq!(
            classify_playlist("90s Time Capsule", Some("soulbeet:contextual:decade_1990s")),
            ("moment".into(), Some("decade_1990s".into()), true)
        );
        // Seasonal contextual playlists remain classified as seasonal.
        assert_eq!(
            classify_playlist("Cozy Winter", Some("soulbeet:contextual:cozy_winter")),
            ("seasonal".into(), Some("cozy_winter".into()), true)
        );
    }
}
