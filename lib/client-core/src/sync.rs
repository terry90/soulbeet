use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, Timelike};
use futures::StreamExt;
use reqwest::Client;
use serde::Deserialize;
use sqlx::{Sqlite, SqlitePool, Transaction};
use tokio::sync::{Mutex as TokioMutex, RwLock};

use crate::cache::CacheManager;
use crate::db::{
    clear_dropped_song_tombstones, clear_dropped_song_tombstones_tx, delete_cursor,
    delete_tracks_local_tx, get_cursor, get_track, has_any_sonic_meta, has_any_sonic_neighbors,
    is_song_locally_dropped_exec, now_unix, parse_subsonic_timestamp_ms,
    replace_playlist_tracks_tx, replace_sonic_neighbors_tx, set_cursor, upsert_album_exec,
    upsert_artist_exec, upsert_discovery_track_tx, upsert_playlist_authoritative_exec,
    upsert_playlist_exec, upsert_track_exec,
};
use crate::error::{CoreError, CoreResult};
use crate::locale::{normalize_preference_input, LocaleState, CURSOR_UI_LOCALE_DIRTY};
use crate::models::{
    ClientBootstrapDto, LocalAlbum, LocalArtist, LocalDiscoveryTrack, LocalPlaylist, LocalTrack,
    NavidromeCredentials, SoulbeetAuth, SyncReport,
};
use crate::subsonic::{SubsonicAlbumDetail, SubsonicClient, SubsonicSong};

pub(crate) const CURSOR_LAST_FULL_SYNC: &str = "last_full_sync_unix";
/// How often a full sync was asked for that has not finished yet.
const CURSOR_FULL_SYNC_ASKED: &str = "full_sync_asked";
pub const CURSOR_LAST_FULL_RECONCILE: &str = "last_full_reconcile_unix";
pub const FULL_RECONCILE_INTERVAL_SECS: i64 = 86_400;
const CURSOR_LAST_ALBUM_CREATED: &str = "last_album_created_at";
const CURSOR_GENRES_JSON: &str = "genres_json";
const CURSOR_ALBUM_SUMMARIES_JSON: &str = "album_summaries_json";
const CURSOR_PLAYLIST_SUMMARIES_JSON: &str = "playlist_summaries_json";
/// One entry per album whose songs are saved but whose own row is not up to date yet.
const CURSOR_REFRESH_ALBUM: &str = "refresh_album:";
pub const CURSOR_PROMOTE_THRESHOLD: &str = "promote_threshold";
pub const CURSOR_MIXES_VALID_UNTIL_MS: &str = "mixes_valid_until_unix_ms";
pub const CURSOR_SONIC_NEIGHBORS_VERSION: &str = "sonic_neighbors_version";
pub const CURSOR_SONIC_AVAILABLE: &str = "sonic_available";
const ALBUM_PAGE_SIZE: usize = 250;
const ALBUM_DETAIL_CONCURRENCY: usize = 4;
/// Timeouts in a row, without an answer between them, that mean the server is gone.
const MAX_ALBUM_TIMEOUTS: usize = 4;
const DELTA_PAGE_SIZE: usize = 50;
const RATING_SYNC_PAGE_SIZE: usize = 500;
const REMOVAL_STEP_SIZE: usize = 2000;
/// Changed pages of songs saved in a row before other writes get a pause.
const PAGES_PER_PAUSE: usize = 10;
/// A write that waits looks again every 100 ms, and would miss a shorter gap between two steps.
const WRITE_PAUSE: Duration = Duration::from_millis(150);
const TRIAGE_DISAPPEARED_PROBE_LIMIT: usize = 64;
const TRIAGE_PROBE_CONCURRENCY: usize = 4;
const DISCOVERY_STATUS_BATCH_SIZE: usize = 500;
pub const DROPPED_TOMBSTONE_TTL_SECS: i64 = 7 * 86_400;

enum DiscoveryStatusesResult {
    Authoritative(HashMap<String, String>),
    Unsupported,
    TransientError(String),
}

#[derive(Default)]
struct SingleSongSyncProtection {
    /// Track IDs currently mid-persist inside `sync_song_by_id` (refcounted).
    in_flight_tracks: HashMap<String, usize>,
    /// Album IDs currently mid-persist inside `sync_song_by_id` (refcounted).
    in_flight_albums: HashMap<String, usize>,
    /// Track IDs persisted by `sync_song_by_id` since the current `sync_locked` started.
    recent_tracks: HashSet<String>,
    /// Album IDs persisted by `sync_song_by_id` since the current `sync_locked` started.
    recent_albums: HashSet<String>,
}

struct SingleSongSyncGuard {
    state: Arc<StdMutex<SingleSongSyncProtection>>,
    track_ids: Vec<String>,
    album_id: Option<String>,
    committed: bool,
}

impl SingleSongSyncGuard {
    fn begin(
        state: Arc<StdMutex<SingleSongSyncProtection>>,
        track_ids: Vec<String>,
        album_id: Option<String>,
    ) -> Self {
        {
            let mut guard = state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for tid in &track_ids {
                *guard.in_flight_tracks.entry(tid.clone()).or_insert(0) += 1;
                guard.recent_tracks.insert(tid.clone());
            }
            if let Some(ref aid) = album_id {
                *guard.in_flight_albums.entry(aid.clone()).or_insert(0) += 1;
                guard.recent_albums.insert(aid.clone());
            }
        }
        Self {
            state,
            track_ids,
            album_id,
            committed: false,
        }
    }

    fn mark_committed(&mut self) {
        self.committed = true;
    }
}

impl Drop for SingleSongSyncGuard {
    fn drop(&mut self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for tid in &self.track_ids {
            if self.committed {
                guard.recent_tracks.insert(tid.clone());
            }
            if let Some(cnt) = guard.in_flight_tracks.get_mut(tid) {
                if *cnt <= 1 {
                    guard.in_flight_tracks.remove(tid);
                } else {
                    *cnt -= 1;
                }
            }
        }
        if let Some(ref aid) = self.album_id {
            if self.committed {
                guard.recent_albums.insert(aid.clone());
            }
            if let Some(cnt) = guard.in_flight_albums.get_mut(aid) {
                if *cnt <= 1 {
                    guard.in_flight_albums.remove(aid);
                } else {
                    *cnt -= 1;
                }
            }
        }
    }
}

/// Synchronizes local SQLite mirror from Soulbeet (`/api/client/bootstrap`, Discovery)
/// and Navidrome OpenSubsonic (`getArtists`, `getAlbumList2`, `getPlaylists`, `getStarred2`, `getGenres`).
/// Lets the next sync read the whole library again.
pub(crate) async fn ask_for_full_sync(tx: &mut sqlx::SqliteConnection) -> CoreResult<()> {
    sqlx::query(
        "INSERT INTO sync_cursor (key, value, updated_at) VALUES (?, '1', ?)
         ON CONFLICT(key) DO UPDATE SET value = value + 1, updated_at = excluded.updated_at",
    )
    .bind(CURSOR_FULL_SYNC_ASKED)
    .bind(now_unix())
    .execute(tx)
    .await?;
    Ok(())
}

#[derive(Clone)]
pub struct SyncEngine {
    pool: SqlitePool,
    pub(crate) http: Client,
    pub(crate) history: Arc<crate::history::HistoryState>,
    subsonic_http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    navidrome: Arc<RwLock<Option<NavidromeCredentials>>>,
    weather_coords: Arc<std::sync::RwLock<Option<(f64, f64)>>>,
    cache: CacheManager,
    locale: Arc<LocaleState>,
    sync_lock: Arc<TokioMutex<()>>,
    single_song_protection: Arc<StdMutex<SingleSongSyncProtection>>,
    reads: crate::hearts::Reads,
}

impl SyncEngine {
    pub fn new(
        pool: SqlitePool,
        http: Client,
        subsonic_http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
        navidrome: Arc<RwLock<Option<NavidromeCredentials>>>,
        cache: CacheManager,
    ) -> Self {
        Self {
            pool,
            http,
            history: Arc::default(),
            subsonic_http,
            soulbeet_base_url: crate::normalize_base_url(soulbeet_base_url),
            soulbeet_auth,
            navidrome,
            weather_coords: Arc::new(std::sync::RwLock::new(None)),
            cache,
            locale: Arc::new(LocaleState::default()),
            sync_lock: Arc::new(TokioMutex::new(())),
            single_song_protection: Arc::new(StdMutex::new(SingleSongSyncProtection::default())),
            reads: Default::default(),
        }
    }

    pub(crate) fn with_locale_state(mut self, locale: Arc<LocaleState>) -> Self {
        self.locale = locale;
        self
    }

    /// Serialize POSTs without delaying newer local edits while the server replies.
    pub(crate) async fn flush_dirty_locale(&self) -> CoreResult<()> {
        let Some(base) = self.soulbeet_base_url.as_deref() else {
            return Ok(());
        };
        let _push = self.locale.push.lock().await;
        let auth = self.soulbeet_auth.read().await.clone();
        let (edit, local) = {
            let sync = self.locale.sync.lock().await;
            if sync.unsupported
                || get_cursor(&self.pool, CURSOR_UI_LOCALE_DIRTY)
                    .await?
                    .as_deref()
                    != Some("1")
            {
                return Ok(());
            }
            (sync.edit, self.locale.preference())
        };
        let mut req = self
            .http
            .post(format!("{base}/api/settings"))
            .timeout(std::time::Duration::from_secs(5))
            .json(&serde_json::json!({
                "update": { "locale": local.as_deref().unwrap_or("auto") }
            }));
        if let Some(auth) = &auth {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let response = req.send().await?;
        if !response.status().is_success() {
            return Ok(());
        }
        let reply = response.json::<serde_json::Value>().await?;
        let current = self.soulbeet_auth.read().await;
        let mut sync = self.locale.sync.lock().await;
        if *current == auth && sync.edit == edit {
            // Older servers accept unknown settings and omit them from their reply.
            sync.unsupported = reply.get("locale") != Some(&serde_json::json!(local));
            if !sync.unsupported {
                set_cursor(&self.pool, CURSOR_UI_LOCALE_DIRTY, "0").await?;
            }
        }
        Ok(())
    }

    fn reset_recent_single_song_protection(&self) {
        let mut guard = self
            .single_song_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.recent_tracks.clear();
        guard.recent_albums.clear();
    }

    fn snapshot_protected_single_song_ids(&self) -> (HashSet<String>, HashSet<String>) {
        let guard = self
            .single_song_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut tracks = guard.recent_tracks.clone();
        tracks.extend(guard.in_flight_tracks.keys().cloned());
        let mut albums = guard.recent_albums.clone();
        albums.extend(guard.in_flight_albums.keys().cloned());
        (tracks, albums)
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
        let locale_request = {
            let mut sync = self.locale.sync.lock().await;
            sync.bootstrap += 1;
            (sync.edit, sync.bootstrap)
        };
        let _ = self.flush_dirty_locale().await;
        let url = format!("{}/api/client/bootstrap", base.trim_end_matches('/'));
        let mut req = self.http.get(&url);
        let (auth, epoch) = {
            let current = self.soulbeet_auth.read().await;
            (current.clone(), self.history.epoch())
        };
        if let Some(auth) = &auth {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let status_code = status.as_u16();
            if matches!(status_code, 401 | 403) {
                let current = self.soulbeet_auth.write().await;
                if *current == auth && self.history.epoch() == epoch {
                    self.history.invalidate(&self.pool).await?;
                    *self.navidrome.write().await = None;
                }
            }
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status_code,
                body,
            });
        }
        let response = resp
            .json::<serde_json::Value>()
            .await
            .map_err(CoreError::from)
            .and_then(|body| {
                // An omitted field carries no preference. An explicit null means Auto.
                let has_locale = body.get("locale").is_some();
                Ok((
                    serde_json::from_value::<ClientBootstrapDto>(body)?,
                    has_locale,
                ))
            });
        let current = self.soulbeet_auth.write().await;
        if *current != auth || self.history.epoch() != epoch {
            return Err(CoreError::InvalidInput("Bootstrap session changed".into()));
        }
        let (mut dto, has_locale) = match response {
            Ok(reply) => reply,
            Err(error) => {
                self.history.invalidate(&self.pool).await?;
                return Err(error);
            }
        };
        let policy = if let Some(auth) = &auth {
            let reply = crate::history::HistoryReply {
                user_id: dto.user_id.clone(),
                scrobble_discovery_previews: dto.scrobble_discovery_previews,
                scrobble_discovery_generation: dto.scrobble_discovery_generation,
            };
            self.history.confirm(&self.pool, auth, base, reply).await?
        } else {
            None
        };
        dto.scrobble_discovery_previews = policy.as_ref().map(|p| p.enabled);
        dto.scrobble_discovery_generation = policy.map(|p| p.generation);
        if let Some(ref mut creds) = dto.navidrome {
            creds.resolve_against_server(Some(base));
            *self.navidrome.write().await = Some(creds.clone());
        } else if self.navidrome.read().await.is_some() {
            tracing::warn!(
                "bootstrap returned navidrome=None; preserving existing cached Navidrome credentials"
            );
        }
        if let Some(on_server) = &dto.account_key {
            crate::accounts::learn(&self.pool, on_server).await?;
        }
        drop(current);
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

        let current = self.soulbeet_auth.read().await;
        let mut sync = self.locale.sync.lock().await;
        if *current != auth || (sync.edit, sync.bootstrap) != locale_request {
            return Ok(Some(dto));
        }
        let was_missing = std::mem::replace(&mut sync.bootstrap_missing, !has_locale);
        if !has_locale {
            return Ok(Some(dto));
        }
        if sync.unsupported && was_missing {
            // The account server has been upgraded since the previous refresh.
            sync.unsupported = false;
            drop(sync);
            drop(current);
            let _ = self.flush_dirty_locale().await;
        } else if get_cursor(&self.pool, CURSOR_UI_LOCALE_DIRTY)
            .await?
            .as_deref()
            != Some("1")
        {
            let Ok(adopted) = normalize_preference_input(dto.locale.as_deref()) else {
                return Ok(Some(dto));
            };
            if self.locale.preference().as_deref() != adopted.map(soulbeet_i18n::Locale::bcp47) {
                self.locale.save_preference(&self.pool, adopted).await?;
            }
        }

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
        let _read = self.reads.begin(&self.pool).await?;
        let result = self.sync_locked(force_full, cancelled).await;
        if let Err(CoreError::Subsonic { code: 40, .. }) = &result {
            *self.navidrome.write().await = None;
        }
        result
    }

    /// Fetches a single song (and its parent album when available) from Navidrome and persists
    /// it into local SQLite without waiting for a full or delta library sync.
    pub async fn sync_song_by_id(&self, song_id: &str) -> CoreResult<Option<LocalTrack>> {
        let song_id = song_id.trim();
        if song_id.is_empty() {
            return Ok(None);
        }
        if is_song_locally_dropped_exec(&self.pool, song_id).await? {
            return Ok(None);
        }

        let creds = self
            .navidrome
            .read()
            .await
            .clone()
            .ok_or(CoreError::NotConfigured("navidrome credentials"))?;
        let _read = self.reads.begin(&self.pool).await?;
        let subsonic = SubsonicClient::with_session_auth(
            self.subsonic_http.clone(),
            creds,
            self.soulbeet_auth.clone(),
            self.soulbeet_base_url.as_deref(),
        );

        let song = match subsonic.get_song(song_id).await {
            Ok(song) => song,
            Err(CoreError::Subsonic { code: 40, message }) => {
                *self.navidrome.write().await = None;
                return Err(CoreError::Subsonic { code: 40, message });
            }
            Err(err) if is_missing_item_error(&err) => return Ok(None),
            Err(err) => return Err(err),
        };

        let now = now_unix();
        let album_id = song
            .album_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let mut pruned_track_ids = Vec::new();
        if let Some(aid) = album_id {
            match subsonic.get_album(&aid).await {
                Ok(detail) => {
                    let mut protected_tracks: Vec<String> =
                        detail.song.iter().map(|s| s.id.clone()).collect();
                    if !protected_tracks.iter().any(|id| id == &song.id) {
                        protected_tracks.push(song.id.clone());
                    }
                    let mut guard = SingleSongSyncGuard::begin(
                        self.single_song_protection.clone(),
                        protected_tracks,
                        Some(aid.clone()),
                    );
                    let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                    let empty_protected = HashSet::new();
                    let outcome =
                        store_album_detail_tx(&mut tx, &detail, now, &empty_protected).await?;
                    pruned_track_ids.extend(outcome.pruned_track_ids);
                    if !detail.song.iter().any(|s| s.id == song.id) {
                        upsert_track_exec(&mut *tx, &song_to_local(song.clone(), now), false)
                            .await?;
                    }
                    tx.commit().await?;
                    guard.mark_committed();
                    drop(guard);
                }
                Err(_) => {
                    let mut guard = SingleSongSyncGuard::begin(
                        self.single_song_protection.clone(),
                        vec![song.id.clone()],
                        Some(aid),
                    );
                    upsert_track_exec(&self.pool, &song_to_local(song.clone(), now), false).await?;
                    guard.mark_committed();
                    drop(guard);
                }
            }
        } else {
            let mut guard = SingleSongSyncGuard::begin(
                self.single_song_protection.clone(),
                vec![song.id.clone()],
                None,
            );
            upsert_track_exec(&self.pool, &song_to_local(song.clone(), now), false).await?;
            guard.mark_committed();
            drop(guard);
        }

        if !pruned_track_ids.is_empty() {
            self.cleanup_pruned_track_cache_and_pins(&pruned_track_ids)
                .await?;
        }

        get_track(&self.pool, song_id).await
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

        // Clear any previously completed single-song sync marks before starting network calls;
        // any `sync_song_by_id` call that commits while this sync is in flight will register its
        // track/album IDs so pruning below cannot wipe newly acquired tracks.
        self.reset_recent_single_song_protection();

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
        let subsonic = SubsonicClient::with_session_auth(
            self.subsonic_http.clone(),
            creds,
            self.soulbeet_auth.clone(),
            self.soulbeet_base_url.as_deref(),
        );

        let now = now_unix();
        let last_full = get_cursor(&self.pool, CURSOR_LAST_FULL_SYNC).await?;
        let last_reconcile = get_cursor(&self.pool, CURSOR_LAST_FULL_RECONCILE)
            .await?
            .and_then(|raw| raw.trim().parse::<i64>().ok());
        let reconcile_due = match last_reconcile {
            None => true,
            Some(ts) => now.saturating_sub(ts) >= FULL_RECONCILE_INTERVAL_SECS,
        };
        let asked = get_cursor(&self.pool, CURSOR_FULL_SYNC_ASKED).await?;
        let full_sync = force_full || last_full.is_none() || asked.is_some() || reconcile_due;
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
        let mut newest_visited_ids: HashSet<String> = HashSet::new();
        let mut refreshed_album_ids: HashSet<String> = HashSet::new();
        let mut album_summaries: HashMap<String, (i64, i64, Option<String>)> =
            get_cursor(&self.pool, CURSOR_ALBUM_SUMMARIES_JSON)
                .await?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
        let mut next_full_album_summaries: HashMap<String, (i64, i64, Option<String>)> =
            HashMap::new();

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
                    let mut pruned_ids = Vec::new();
                    let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                    let (protected_tracks, _) = self.snapshot_protected_single_song_ids();
                    for detail in &page_details {
                        synced_album_ids.insert(detail.id.clone());
                        for song in &detail.song {
                            synced_track_ids.insert(song.id.clone());
                        }
                        let outcome =
                            store_album_detail_tx(&mut tx, detail, now, &protected_tracks).await?;
                        report.tracks_synced += outcome.tracks_synced;
                        pruned_ids.extend(outcome.pruned_track_ids);
                        report.albums_synced += 1;
                        next_full_album_summaries.insert(
                            detail.id.clone(),
                            (detail.song_count, detail.duration, detail.cover_art.clone()),
                        );
                    }
                    tx.commit().await?;
                    if !pruned_ids.is_empty() {
                        self.cleanup_pruned_track_cache_and_pins(&pruned_ids).await?;
                    }
                }
                if count < ALBUM_PAGE_SIZE {
                    break;
                }
                offset += count;
            }
            album_summaries = next_full_album_summaries;
        } else {
            // Paginate `newest` until a page is shorter than DELTA_PAGE_SIZE or yields no new/changed albums.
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
                    if !newest_visited_ids.insert(summary.id.clone()) {
                        continue;
                    }
                    let created_newer = summary
                        .created
                        .as_deref()
                        .is_some_and(|c| is_timestamp_newer(c, &previous_created));
                    let local_album: Option<(i64, i64, Option<String>)> = sqlx::query_as(
                        "SELECT song_count, duration_secs, cover_art_id FROM albums WHERE id = ?",
                    )
                    .bind(&summary.id)
                    .fetch_optional(&self.pool)
                    .await?;

                    let needs_refresh = match local_album {
                        None => true,
                        Some((local_count, local_dur, local_cover_art)) => {
                            let summary_changed = match album_summaries.get(&summary.id) {
                                Some((prev_count, prev_dur, prev_cover_art)) => {
                                    summary.song_count != *prev_count
                                        || summary.duration != *prev_dur
                                        || summary.cover_art != *prev_cover_art
                                }
                                None => {
                                    summary.song_count != local_count
                                        || summary.duration != local_dur
                                        || summary.cover_art != local_cover_art
                                }
                            };
                            created_newer || summary_changed
                        }
                    };

                    if !needs_refresh {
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
                    let mut pruned_ids = Vec::new();
                    let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                    let (protected_tracks, _) = self.snapshot_protected_single_song_ids();
                    for detail in &page_details {
                        refreshed_album_ids.insert(detail.id.clone());
                        let outcome =
                            store_album_detail_tx(&mut tx, detail, now, &protected_tracks).await?;
                        report.tracks_synced += outcome.tracks_synced;
                        pruned_ids.extend(outcome.pruned_track_ids);
                        report.albums_synced += 1;
                        album_summaries.insert(
                            detail.id.clone(),
                            (detail.song_count, detail.duration, detail.cover_art.clone()),
                        );
                    }
                    tx.commit().await?;
                    if !pruned_ids.is_empty() {
                        self.cleanup_pruned_track_cache_and_pins(&pruned_ids).await?;
                    }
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
                let mut recent_visited_ids: HashSet<String> = HashSet::new();
                for summary in recent_page {
                    if cancelled.load(Ordering::Relaxed) {
                        return Ok(report);
                    }
                    if refreshed_album_ids.contains(&summary.id)
                        || !recent_visited_ids.insert(summary.id.clone())
                    {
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
                    let mut pruned_ids = Vec::new();
                    let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                    let (protected_tracks, _) = self.snapshot_protected_single_song_ids();
                    for detail in &recent_details {
                        refreshed_album_ids.insert(detail.id.clone());
                        let outcome =
                            store_album_detail_tx(&mut tx, detail, now, &protected_tracks).await?;
                        report.tracks_synced += outcome.tracks_synced;
                        pruned_ids.extend(outcome.pruned_track_ids);
                        report.albums_synced += 1;
                        album_summaries.insert(
                            detail.id.clone(),
                            (detail.song_count, detail.duration, detail.cover_art.clone()),
                        );
                    }
                    tx.commit().await?;
                    if !pruned_ids.is_empty() {
                        self.cleanup_pruned_track_cache_and_pins(&pruned_ids).await?;
                    }
                }
            }
        }

        if !cancelled.load(Ordering::Relaxed) {
            if let Ok(json) = serde_json::to_string(&album_summaries) {
                let _ = set_cursor(&self.pool, CURSOR_ALBUM_SUMMARIES_JSON, &json).await;
            }
        }

        if !newest_created.is_empty() {
            set_cursor(&self.pool, CURSOR_LAST_ALBUM_CREATED, &newest_created).await?;
        }

        // 3. Playlists (delta via changed_at + remote summary count/duration for static playlists; always refresh smart or 0-count playlists) + prune deleted playlists
        if cancelled.load(Ordering::Relaxed) {
            return Ok(report);
        }
        let prev_playlist_summaries: HashMap<String, (i64, i64)> =
            get_cursor(&self.pool, CURSOR_PLAYLIST_SUMMARIES_JSON)
                .await?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
        let mut next_playlist_summaries: HashMap<String, (i64, i64)> = HashMap::new();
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

            let summary_changed = match prev_playlist_summaries.get(&pl.id) {
                Some(&(prev_remote_count, prev_remote_dur)) => {
                    prev_remote_count != pl.song_count || prev_remote_dur != pl.duration
                }
                None => match &existing {
                    Some((_, prev_count, prev_dur)) => {
                        *prev_count != pl.song_count || *prev_dur != pl.duration
                    }
                    None => true,
                },
            };

            let needs_tracks = match &existing {
                Some((prev_changed, _, _)) => {
                    full_sync
                        || is_smart
                        || pl.song_count == 0
                        || *prev_changed != pl.changed
                        || summary_changed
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
            next_playlist_summaries.insert(pl.id.clone(), (pl.song_count, pl.duration));
            report.playlists_synced += 1;
        }
        if !cancelled.load(Ordering::Relaxed) {
            if let Ok(json) = serde_json::to_string(&next_playlist_summaries) {
                let _ = set_cursor(&self.pool, CURSOR_PLAYLIST_SUMMARIES_JSON, &json).await;
            }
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
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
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
                        SET starred = 0, starred_at = NULL, updated_at = ?
                        WHERE id = ?
                          AND NOT EXISTS (
                              SELECT 1 FROM mutation_outbox
                              WHERE song_id = tracks.id AND dead_letter = 0
                          )
                          AND NOT EXISTS (
                              SELECT 1 FROM sync_cursor WHERE key = 'heart:' || tracks.id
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
        // full-sync and delta pruning so contextual-only tracks are protected and their
        // offline cached audio is never deleted during sync.
        let mut ctx_track_ids: HashSet<String> = HashSet::new();
        if !cancelled.load(Ordering::Relaxed) {
            if let Some(base) = self.soulbeet_base_url.as_deref() {
                if let Err(err) = self.sync_contextual_mixes(base, now, cancelled).await {
                    report
                        .warnings
                        .push(format!("contextual mixes sync failed: {err}"));
                }
                // Protect every mix still stored, including the last successful listing
                // when the server could not refresh it this time.
                let preserved_tracks: Vec<String> = sqlx::query_scalar(
                    "SELECT DISTINCT track_id FROM playlist_tracks WHERE playlist_id LIKE 'mix:%'",
                )
                .fetch_all(&self.pool)
                .await?;
                if full_sync {
                    synced_track_ids.extend(preserved_tracks);
                } else {
                    ctx_track_ids.extend(preserved_tracks);
                }
            }
        }

        // 4b. Prune deleted tracks, albums, and artists after a complete full sync.
        if full_sync && !cancelled.load(Ordering::Relaxed) {
            self.prune_absent_library_rows(
                &synced_artist_ids,
                &synced_album_ids,
                &synced_track_ids,
                now,
            )
            .await?;
            let now_str = now.to_string();
            set_cursor(&self.pool, CURSOR_LAST_FULL_SYNC, &now_str).await?;
            set_cursor(&self.pool, CURSOR_LAST_FULL_RECONCILE, &now_str).await?;
            // What was asked for meanwhile needs another one.
            sqlx::query("DELETE FROM sync_cursor WHERE key = ? AND value = ?")
                .bind(CURSOR_FULL_SYNC_ASKED)
                .bind(asked)
                .execute(&self.pool)
                .await?;
        }

        // 4c. Incremental song reconciliation via paginated search3 (empty query):
        // discovers new tracks on existing albums, refreshes edited metadata + ratings/stars,
        // and prunes deleted library tracks/empty albums/removed artists on delta sync.
        if !full_sync && !cancelled.load(Ordering::Relaxed) {
            match self
                .reconcile_delta_songs(
                    &subsonic,
                    now,
                    cancelled,
                    &synced_artist_ids,
                    &ctx_track_ids,
                    &refreshed_album_ids,
                    &mut album_summaries,
                )
                .await
            {
                Ok(outcome) => {
                    report.tracks_synced += outcome.tracks_synced;
                    report.albums_synced += outcome.albums_synced;
                    if let Ok(json) = serde_json::to_string(&album_summaries) {
                        let _ = set_cursor(&self.pool, CURSOR_ALBUM_SUMMARIES_JSON, &json).await;
                    }
                    if let Some((album_id, err)) = outcome.album_error {
                        tracing::warn!(
                            %album_id,
                            "an album could not be refreshed, the next sync asks again: {}",
                            error_kind(&err)
                        );
                        report.warnings.push(format!("album refresh failed: {err}"));
                    }
                }
                Err(err) => report
                    .warnings
                    .push(format!("delta song reconciliation failed: {err}")),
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
        now: i64,
    ) -> CoreResult<()> {
        let local_tracks: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id, album_id FROM tracks")
                .fetch_all(&self.pool)
                .await?;
        let gone = local_tracks
            .into_iter()
            .filter(|(id, _)| !synced_track_ids.contains(id))
            .collect();
        // Everything is loaded by now, and stopping here would mean loading it all again.
        let never = AtomicBool::new(false);
        self.remove_songs(gone, &[synced_album_ids], false, now, &never)
            .await?;

        let _cache_guard = self.cache.lock_cache().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut orphan_audio_paths: Vec<String> = Vec::new();
        let mut pins_removed = false;

        let local_album_ids: Vec<String> = sqlx::query_scalar("SELECT id FROM albums")
            .fetch_all(&mut *tx)
            .await?;
        let (_, protected_albums) = self.snapshot_protected_single_song_ids();
        for aid in local_album_ids {
            if !synced_album_ids.contains(&aid) && !protected_albums.contains(&aid) {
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

        // A full sync has loaded every album.
        sqlx::query("DELETE FROM sync_cursor WHERE key GLOB ? || '*'")
            .bind(CURSOR_REFRESH_ALBUM)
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
            self.cache.audio_storage.remove(&path).await;
        }
        if pins_removed {
            self.cache.reconcile_after_pin_removal_locked().await?;
        }
        Ok(())
    }

    /// Removes songs the server no longer has and returns the albums that went with them.
    /// Each step takes whole albums, so other writes get a turn and none is left half removed.
    async fn remove_songs(
        &self,
        mut gone: Vec<(String, Option<String>)>,
        kept_albums: &[&HashSet<String>],
        spare_pending: bool,
        now: i64,
        cancelled: &AtomicBool,
    ) -> CoreResult<Vec<String>> {
        gone.sort_unstable_by(|a, b| a.1.cmp(&b.1));
        let mut removed_albums = Vec::new();
        let mut rest = gone.as_slice();
        while !rest.is_empty() && !cancelled.load(Ordering::Relaxed) {
            if rest.len() < gone.len() {
                tokio::time::sleep(WRITE_PAUSE).await;
            }
            let mut end = rest.len().min(REMOVAL_STEP_SIZE);
            while end < rest.len() && rest[end].1.is_some() && rest[end].1 == rest[end - 1].1 {
                end += 1;
            }
            let (page, later) = rest.split_at(end);
            rest = later;

            let _cache_guard = self.cache.lock_cache().await;
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let (protected_tracks, protected_albums) = self.snapshot_protected_single_song_ids();
            let mut orphan_audio_paths: Vec<String> = Vec::new();
            let mut pins_removed = false;
            let mut affected_album_ids: HashSet<&str> = HashSet::new();
            for (tid, album_id) in page {
                if protected_tracks.contains(tid) {
                    continue;
                }
                if spare_pending {
                    let has_live_outbox: i64 = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0)",
                    )
                    .bind(tid)
                    .fetch_one(&mut *tx)
                    .await?;
                    if has_live_outbox != 0 {
                        continue;
                    }
                }
                if spare_pending && self.soulbeet_base_url.is_some() {
                    let is_pending_discovery: i64 = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM discovery_tracks WHERE song_id = ? AND LOWER(status) = 'pending')",
                    )
                    .bind(tid)
                    .fetch_one(&mut *tx)
                    .await?;
                    if is_pending_discovery != 0 {
                        continue;
                    }
                }

                sqlx::query("DELETE FROM playlist_tracks WHERE track_id = ?")
                    .bind(tid)
                    .execute(&mut *tx)
                    .await?;
                let pin_res = sqlx::query(
                    "DELETE FROM offline_pins WHERE target_kind = 'track' AND target_id = ?",
                )
                .bind(tid)
                .execute(&mut *tx)
                .await?;
                if pin_res.rows_affected() > 0 {
                    pins_removed = true;
                }
                if let Some(local_path) = sqlx::query_scalar::<_, String>(
                    "SELECT local_path FROM offline_downloads WHERE track_id = ?",
                )
                .bind(tid)
                .fetch_optional(&mut *tx)
                .await?
                {
                    orphan_audio_paths.push(local_path);
                    sqlx::query("DELETE FROM offline_downloads WHERE track_id = ?")
                        .bind(tid)
                        .execute(&mut *tx)
                        .await?;
                }
                sqlx::query(
                    "DELETE FROM track_sonic_neighbors WHERE song_id = ? OR neighbor_song_id = ?",
                )
                .bind(tid)
                .bind(tid)
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM track_sonic_meta WHERE song_id = ?")
                    .bind(tid)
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
                .bind(tid)
                .execute(&mut *tx)
                .await?;
                sqlx::query("DELETE FROM tracks WHERE id = ?")
                    .bind(tid)
                    .execute(&mut *tx)
                    .await?;

                if let Some(aid) = album_id.as_deref().filter(|s| !s.trim().is_empty()) {
                    affected_album_ids.insert(aid);
                }
            }

            for aid in affected_album_ids {
                let (remaining_count, remaining_dur): (i64, i64) = sqlx::query_as(
                    "SELECT COUNT(1), COALESCE(SUM(MAX(duration_secs, 0)), 0) FROM tracks WHERE album_id = ?",
                )
                .bind(aid)
                .fetch_one(&mut *tx)
                .await?;
                if remaining_count > 0 {
                    sqlx::query(
                        "UPDATE albums SET song_count = ?, duration_secs = ?, updated_at = ? WHERE id = ?",
                    )
                    .bind(remaining_count)
                    .bind(remaining_dur)
                    .bind(now)
                    .bind(aid)
                    .execute(&mut *tx)
                    .await?;
                } else if !protected_albums.contains(aid)
                    && !kept_albums.iter().any(|kept| kept.contains(aid))
                {
                    let pin_res = sqlx::query(
                        "DELETE FROM offline_pins WHERE target_kind = 'album' AND target_id = ?",
                    )
                    .bind(aid)
                    .execute(&mut *tx)
                    .await?;
                    if pin_res.rows_affected() > 0 {
                        pins_removed = true;
                    }
                    sqlx::query("DELETE FROM albums WHERE id = ?")
                        .bind(aid)
                        .execute(&mut *tx)
                        .await?;
                    removed_albums.push(aid.to_owned());
                }
            }
            tx.commit().await?;

            for path in orphan_audio_paths {
                self.cache.audio_storage.remove(&path).await;
            }
            if pins_removed {
                self.cache.reconcile_after_pin_removal_locked().await?;
            }
        }
        Ok(removed_albums)
    }

    async fn cleanup_pruned_track_cache_and_pins(&self, track_ids: &[String]) -> CoreResult<()> {
        if track_ids.is_empty() {
            return Ok(());
        }
        let _cache_guard = self.cache.lock_cache().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut orphan_audio_paths: Vec<String> = Vec::new();
        let mut pins_removed = false;

        for tid in track_ids {
            let still_exists: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM tracks WHERE id = ?")
                .bind(tid)
                .fetch_one(&mut *tx)
                .await?;
            if still_exists > 0 {
                continue;
            }
            let pin_res = sqlx::query(
                "DELETE FROM offline_pins WHERE target_kind = 'track' AND target_id = ?",
            )
            .bind(tid)
            .execute(&mut *tx)
            .await?;
            if pin_res.rows_affected() > 0 {
                pins_removed = true;
            }
            if let Some(local_path) = sqlx::query_scalar::<_, String>(
                "SELECT local_path FROM offline_downloads WHERE track_id = ?",
            )
            .bind(tid)
            .fetch_optional(&mut *tx)
            .await?
            {
                orphan_audio_paths.push(local_path);
                sqlx::query("DELETE FROM offline_downloads WHERE track_id = ?")
                    .bind(tid)
                    .execute(&mut *tx)
                    .await?;
            }
        }

        tx.commit().await?;

        for path in orphan_audio_paths {
            self.cache.audio_storage.remove(&path).await;
        }
        if pins_removed {
            self.cache.reconcile_after_pin_removal_locked().await?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn reconcile_delta_songs(
        &self,
        subsonic: &SubsonicClient,
        now: i64,
        cancelled: &AtomicBool,
        synced_artist_ids: &HashSet<String>,
        ctx_track_ids: &HashSet<String>,
        refreshed_album_ids: &HashSet<String>,
        album_summaries: &mut HashMap<String, (i64, i64, Option<String>)>,
    ) -> CoreResult<DeltaReconcileOutcome> {
        let mut offset = 0usize;
        let mut pages_fetched = 0usize;
        let mut remote_songs: Vec<SubsonicSong> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut seen_remote_album_ids: HashSet<String> = HashSet::new();

        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(DeltaReconcileOutcome::default());
            }
            let page = subsonic
                .search3_songs("", RATING_SYNC_PAGE_SIZE, offset)
                .await?;
            pages_fetched += 1;
            let count = page.len();
            if count == 0 {
                break;
            }
            for song in page {
                if seen_ids.insert(song.id.clone()) {
                    if let Some(ref aid) = song.album_id {
                        if !aid.trim().is_empty() {
                            seen_remote_album_ids.insert(aid.clone());
                        }
                    }
                    remote_songs.push(song);
                }
            }
            if count < RATING_SYNC_PAGE_SIZE {
                break;
            }
            offset += count;
        }
        let multi_page_scan = pages_fetched > 1 || remote_songs.len() >= RATING_SYNC_PAGE_SIZE;

        if cancelled.load(Ordering::Relaxed) {
            return Ok(DeltaReconcileOutcome::default());
        }

        #[derive(sqlx::FromRow)]
        struct LocalTrackMeta {
            id: String,
            title: String,
            artist_id: Option<String>,
            artist_name: String,
            album_id: Option<String>,
            album_name: String,
            track_number: Option<i64>,
            disc_number: Option<i64>,
            duration_secs: i64,
            year: Option<i64>,
            genre: Option<String>,
            bit_rate: Option<i64>,
            suffix: Option<String>,
            content_type: Option<String>,
            size_bytes: Option<i64>,
            cover_art_id: Option<String>,
            path: Option<String>,
            is_discovery: bool,
            user_rating: i64,
            starred: bool,
            starred_at: Option<i64>,
            play_count: i64,
            rg_track_gain: Option<f32>,
            rg_album_gain: Option<f32>,
            rg_track_peak: Option<f32>,
            rg_album_peak: Option<f32>,
        }

        let mut outcome = DeltaReconcileOutcome::default();

        // Saved in pages, and read before the lock, so other writes get a turn in a large library.
        let mut changed_pages = 0;
        for songs in remote_songs.chunks(RATING_SYNC_PAGE_SIZE) {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(outcome);
            }
            let mut albums_to_refresh: HashSet<String> = HashSet::new();
            let mut changed = false;
            let ids: Vec<&str> = songs.iter().map(|song| song.id.as_str()).collect();
            let local_rows: Vec<LocalTrackMeta> = sqlx::query_as(
                r#"
                SELECT
                    id, title, artist_id, artist_name, album_id, album_name,
                    track_number, disc_number, duration_secs, year, genre,
                    bit_rate, suffix, content_type, size_bytes, cover_art_id, path,
                    is_discovery, user_rating, starred, starred_at, play_count,
                    rg_track_gain, rg_album_gain, rg_track_peak, rg_album_peak
                FROM tracks
                WHERE id IN (SELECT value FROM json_each(?))
                "#,
            )
            .bind(serde_json::to_string(&ids)?)
            .fetch_all(&self.pool)
            .await?;
            let local_map: HashMap<String, LocalTrackMeta> = local_rows
                .into_iter()
                .map(|row| (row.id.clone(), row))
                .collect();

            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            for song in songs {
                match local_map.get(&song.id) {
                    None => {
                        if is_song_locally_dropped_exec(&mut *tx, &song.id).await? {
                            continue;
                        }
                        let local = song_to_local(song.clone(), now);
                        upsert_track_exec(&mut *tx, &local, false).await?;
                        changed = true;
                        outcome.tracks_synced += 1;
                        if let Some(ref aid) = song.album_id {
                            if !aid.trim().is_empty() && !refreshed_album_ids.contains(aid) {
                                albums_to_refresh.insert(aid.clone());
                            }
                        }
                    }
                    Some(existing) => {
                        let mut local = song_to_local(song.clone(), now);
                        // Some Subsonic search3 responses omit `path`; preserve existing
                        // `is_discovery` unless a concrete path was supplied.
                        if song.path.is_none() {
                            local.is_discovery = existing.is_discovery;
                        }
                        let album_changed =
                            local.album_id.is_some() && local.album_id != existing.album_id;
                        let metadata_changed = local.title != existing.title
                            || (local.artist_id.is_some() && local.artist_id != existing.artist_id)
                            || local.artist_name != existing.artist_name
                            || album_changed
                            || local.album_name != existing.album_name
                            || (local.track_number.is_some()
                                && local.track_number != existing.track_number)
                            || (local.disc_number.is_some()
                                && local.disc_number != existing.disc_number)
                            || local.duration_secs != existing.duration_secs
                            || (local.year.is_some() && local.year != existing.year)
                            || (local.genre.is_some() && local.genre != existing.genre)
                            || (local.bit_rate.is_some() && local.bit_rate != existing.bit_rate)
                            || (local.suffix.is_some() && local.suffix != existing.suffix)
                            || (local.content_type.is_some()
                                && local.content_type != existing.content_type)
                            || (local.size_bytes.is_some()
                                && local.size_bytes != existing.size_bytes)
                            || (local.cover_art_id.is_some()
                                && local.cover_art_id != existing.cover_art_id)
                            || (local.path.is_some() && local.path != existing.path)
                            || local.is_discovery != existing.is_discovery
                            || local.user_rating != existing.user_rating
                            || local.starred != existing.starred
                            || (local.starred_at.is_some()
                                && local.starred_at != existing.starred_at)
                            || local.play_count > existing.play_count
                            || opt_f32_changed(local.rg_track_gain, existing.rg_track_gain)
                            || opt_f32_changed(local.rg_album_gain, existing.rg_album_gain)
                            || opt_f32_changed(local.rg_track_peak, existing.rg_track_peak)
                            || opt_f32_changed(local.rg_album_peak, existing.rg_album_peak);

                        if metadata_changed {
                            upsert_track_exec(&mut *tx, &local, false).await?;
                            changed = true;
                            if album_changed {
                                if let Some(ref old_aid) = existing.album_id {
                                    if !old_aid.trim().is_empty()
                                        && !refreshed_album_ids.contains(old_aid)
                                    {
                                        albums_to_refresh.insert(old_aid.clone());
                                    }
                                }
                                if let Some(ref new_aid) = local.album_id {
                                    if !new_aid.trim().is_empty()
                                        && !refreshed_album_ids.contains(new_aid)
                                    {
                                        albums_to_refresh.insert(new_aid.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Saved with the songs: the next sync sees no change in them and would skip the album.
            for album_id in albums_to_refresh {
                refresh_album_later_tx(&mut tx, &album_id, now).await?;
            }
            tx.commit().await?;

            changed_pages += usize::from(changed);
            if changed_pages == PAGES_PER_PAUSE {
                changed_pages = 0;
                tokio::time::sleep(WRITE_PAUSE).await;
            }
        }

        let album_keys: Vec<String> =
            sqlx::query_scalar("SELECT key FROM sync_cursor WHERE key GLOB ? || '*'")
                .bind(CURSOR_REFRESH_ALBUM)
                .fetch_all(&self.pool)
                .await?;
        let mut timeouts = 0;
        for keys in album_keys.chunks(ALBUM_PAGE_SIZE) {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(outcome);
            }
            let mut details = Vec::new();
            let mut done_keys = Vec::new();
            let mut unreachable = false;
            let mut loading = futures::stream::iter(keys.to_vec())
                .map(|key| async move {
                    let album_id = &key[CURSOR_REFRESH_ALBUM.len()..];
                    let loaded = fetch_album_detail(subsonic, album_id).await;
                    (key, loaded)
                })
                .buffer_unordered(ALBUM_DETAIL_CONCURRENCY);
            while let Some((key, loaded)) = loading.next().await {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(outcome);
                }
                match loaded {
                    // Also one the server does not know, or every sync would ask for it again.
                    Ok(detail) => {
                        timeouts = 0;
                        details.extend(detail);
                        done_keys.push(key);
                    }
                    // Stays listed for the next sync and holds up no other album.
                    Err(err) => {
                        let (refused, timed_out) = match &err {
                            CoreError::Http(err) => (err.is_connect(), err.is_timeout()),
                            _ => (false, false),
                        };
                        timeouts = if timed_out { timeouts + 1 } else { 0 };
                        unreachable = refused || timeouts == MAX_ALBUM_TIMEOUTS;
                        let album_id = key[CURSOR_REFRESH_ALBUM.len()..].to_owned();
                        outcome.album_error = Some((album_id, err));
                        if unreachable {
                            break;
                        }
                    }
                }
            }

            let mut pruned_ids = Vec::new();
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let (protected_tracks, _) = self.snapshot_protected_single_song_ids();
            for detail in &details {
                let album_out =
                    store_album_detail_tx(&mut tx, detail, now, &protected_tracks).await?;
                pruned_ids.extend(album_out.pruned_track_ids);
                album_summaries.insert(
                    detail.id.clone(),
                    (detail.song_count, detail.duration, detail.cover_art.clone()),
                );
                outcome.albums_synced += 1;
            }
            for key in done_keys {
                sqlx::query("DELETE FROM sync_cursor WHERE key = ?")
                    .bind(key)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            if !pruned_ids.is_empty() {
                self.cleanup_pruned_track_cache_and_pins(&pruned_ids).await?;
            }
            if unreachable {
                return Ok(outcome);
            }
        }

        // Prune local tracks absent from a non-empty `search3` snapshot (or when the remote
        // library has zero artists), preserving contextual mix tracks, concurrently synced tracks,
        // live outbox rows, and pending discovery tracks (which Step 6 `sync_discovery_triage`
        // reconciles authoritatively). When `search3` spanned multiple pages, confirm each
        // candidate deletion with `getSong` so an intervening deletion that shifted SQL `OFFSET`
        // can never prune a live track.
        if (!remote_songs.is_empty() || synced_artist_ids.is_empty())
            && !cancelled.load(Ordering::Relaxed)
        {
            let local_tracks: Vec<(String, Option<String>)> =
                sqlx::query_as("SELECT id, album_id FROM tracks")
                    .fetch_all(&self.pool)
                    .await?;
            let (initial_protected_tracks, _) = self.snapshot_protected_single_song_ids();

            let mut candidate_deletions: Vec<(String, Option<String>)> = Vec::new();
            for (tid, album_id) in local_tracks {
                if seen_ids.contains(&tid)
                    || ctx_track_ids.contains(&tid)
                    || initial_protected_tracks.contains(&tid)
                {
                    continue;
                }
                let has_live_outbox: i64 = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE song_id = ? AND dead_letter = 0)",
                )
                .bind(&tid)
                .fetch_one(&self.pool)
                .await?;
                if has_live_outbox != 0 {
                    continue;
                }
                if self.soulbeet_base_url.is_some() {
                    let is_pending_discovery: i64 = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM discovery_tracks WHERE song_id = ? AND LOWER(status) = 'pending')",
                    )
                    .bind(&tid)
                    .fetch_one(&self.pool)
                    .await?;
                    if is_pending_discovery != 0 {
                        continue;
                    }
                }
                candidate_deletions.push((tid, album_id));
            }

            let mut verified_deletions: Vec<(String, Option<String>)> = Vec::new();
            let mut revived_songs: Vec<(SubsonicSong, Option<String>)> = Vec::new();
            if multi_page_scan && !candidate_deletions.is_empty() {
                let probed: Vec<(String, Option<String>, CoreResult<SubsonicSong>)> =
                    futures::stream::iter(candidate_deletions)
                        .map(|(tid, aid)| async move {
                            if cancelled.load(Ordering::Relaxed) {
                                return None;
                            }
                            let res = subsonic.get_song(&tid).await;
                            Some((tid, aid, res))
                        })
                        .buffer_unordered(TRIAGE_PROBE_CONCURRENCY)
                        .filter_map(|opt| async move { opt })
                        .collect()
                        .await;

                if cancelled.load(Ordering::Relaxed) {
                    return Ok(outcome);
                }

                for (tid, aid, probe_res) in probed {
                    match probe_res {
                        Err(ref err) if is_confirmed_deleted_error(err) => {
                            verified_deletions.push((tid, aid));
                        }
                        Ok(song) => {
                            seen_ids.insert(song.id.clone());
                            if let Some(ref remote_aid) = song.album_id {
                                if !remote_aid.trim().is_empty() {
                                    seen_remote_album_ids.insert(remote_aid.clone());
                                }
                            }
                            revived_songs.push((song, aid));
                        }
                        Err(err) => {
                            tracing::debug!(
                                song_id = %tid,
                                "skipping multi-page delta prune due to ambiguous getSong error: {err}"
                            );
                            seen_ids.insert(tid);
                            if let Some(local_aid) = aid.filter(|s| !s.trim().is_empty()) {
                                seen_remote_album_ids.insert(local_aid);
                            }
                        }
                    }
                }
            } else {
                verified_deletions = candidate_deletions;
            }

            // Before the removal, which counts the songs each album has left.
            if !revived_songs.is_empty() {
                let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                for (song, old_album) in revived_songs {
                    if is_song_locally_dropped_exec(&mut *tx, &song.id).await? {
                        continue;
                    }
                    let mut local = song_to_local(song, now);
                    if local.path.is_none() {
                        if let Some(existing_disc) = sqlx::query_scalar::<_, bool>(
                            "SELECT is_discovery FROM tracks WHERE id = ? LIMIT 1",
                        )
                        .bind(&local.id)
                        .fetch_optional(&mut *tx)
                        .await?
                        {
                            local.is_discovery = existing_disc;
                        }
                    }
                    upsert_track_exec(&mut *tx, &local, false).await?;
                    if local.album_id.is_some() && local.album_id != old_album {
                        for album_id in [old_album, local.album_id].into_iter().flatten() {
                            if !album_id.trim().is_empty() {
                                refresh_album_later_tx(&mut tx, &album_id, now).await?;
                            }
                        }
                    }
                }
                tx.commit().await?;
            }

            let kept_albums = [refreshed_album_ids, &seen_remote_album_ids];
            for aid in self
                .remove_songs(verified_deletions, &kept_albums, true, now, cancelled)
                .await?
            {
                album_summaries.remove(&aid);
            }
            if cancelled.load(Ordering::Relaxed) {
                return Ok(outcome);
            }

            let _cache_guard = self.cache.lock_cache().await;
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let mut pins_removed = false;

            // Clean up albums that now have 0 remaining tracks and were not seen in this delta sync.
            let empty_album_ids: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM albums WHERE NOT EXISTS (SELECT 1 FROM tracks WHERE tracks.album_id = albums.id)",
            )
            .fetch_all(&mut *tx)
            .await?;
            let (_, protected_albums) = self.snapshot_protected_single_song_ids();
            for aid in empty_album_ids {
                if refreshed_album_ids.contains(&aid)
                    || seen_remote_album_ids.contains(&aid)
                    || protected_albums.contains(&aid)
                {
                    continue;
                }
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
                album_summaries.remove(&aid);
            }

            // Prune artists absent from `getArtists`.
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

            tx.commit().await?;

            if pins_removed {
                self.cache.reconcile_after_pin_removal_locked().await?;
            }
        }

        Ok(outcome)
    }

    async fn sync_discovery_triage(
        &self,
        base: &str,
        subsonic: &SubsonicClient,
        now: i64,
        cancelled: &AtomicBool,
    ) -> CoreResult<usize> {
        let base_trimmed = base.trim_end_matches('/');
        let (auth, epoch) = {
            let current = self.soulbeet_auth.read().await;
            (current.clone(), self.history.epoch())
        };
        let auth_header = auth.as_ref().map(SoulbeetAuth::header_name_and_value);
        // Songs inserted while this request is in flight need the next map.
        sqlx::query("INSERT OR IGNORE INTO sync_cursor (key, value, updated_at) VALUES ('discovery_map', '', ?)")
            .bind(now)
            .execute(&self.pool)
            .await?;
        let through: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) FROM unchecked_discovery_tracks")
            .fetch_one(&self.pool)
            .await?;

        // Prefer `/api/discovery/pending` so local SQLite mirrors ALL pending discovery tracks
        // (both rolling and seasonal) for `is_discovery` flags, Keep/Drop curation, and scrobble
        // suppression even though `/api/discovery/triage` excludes seasonal tracks.
        let pending_url = format!("{base_trimmed}/api/discovery/pending");
        let mut req = self.http.get(&pending_url);
        if let Some((name, ref val)) = auth_header {
            req = req.header(name, val);
        }
        let mut resp = req.send().await?;
        let includes_seasonal = resp.status().is_success();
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
        let complete = includes_seasonal && items.iter().all(|item| {
            !item.status.trim().eq_ignore_ascii_case("pending")
                || item.song_id.as_deref().is_some_and(|id| !id.trim().is_empty())
        });
        let count = items.len();
        let mut synced_ids = HashSet::with_capacity(count);
        let mut synced_pending_song_ids: HashSet<String> = HashSet::new();
        let mut pending_disappeared: Vec<(String, String)> = Vec::new();
        let mut removed_disappeared: Vec<(String, String)> = Vec::new();

        {
            let current = self.soulbeet_auth.read().await;
            if *current != auth || self.history.epoch() != epoch {
                return Err(CoreError::InvalidInput("Discovery session changed".into()));
            }
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;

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

            if let Some(auth) = auth.as_ref().filter(|_| complete) {
                sqlx::query("DELETE FROM unchecked_discovery_tracks WHERE seq <= ?")
                    .bind(through)
                    .execute(&mut *tx)
                    .await?;
                let owner = crate::discovery_play::map_owner(&mut tx, base, auth).await?;
                sqlx::query("UPDATE sync_cursor SET value = ?1, updated_at = ?2 WHERE key = 'discovery_map' AND value != ?1")
                    .bind(owner)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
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
                let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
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
                            self.cache.audio_storage.remove(&path).await;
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
        let _read = self.reads.begin(&self.pool).await?;
        self.sync_contextual_mixes(base, now_unix(), cancelled).await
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
        let utc_offset_minutes = local_now.offset().local_minus_utc() / 60;
        let coords = *self
            .weather_coords
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let mut url = format!(
            "{}/api/discovery/contextual-mixes?local_hour={local_hour}&local_weekday={local_weekday}&utc_offset_minutes={utc_offset_minutes}",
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
    /// Returns whether local playlists, tracklists, or tracks changed.
    async fn sync_contextual_mixes(
        &self,
        base: &str,
        now: i64,
        cancelled: &AtomicBool,
    ) -> CoreResult<bool> {
        let Some(mixes) = self.fetch_contextual_mixes_from(base).await? else {
            return Ok(false);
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

            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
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
                            starred_at: None,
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

        let after_fingerprint = contextual_playlists_fingerprint(&self.pool).await?;
        Ok(tracks_changed || before_fingerprint != after_fingerprint)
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

#[derive(Default)]
struct DeltaReconcileOutcome {
    tracks_synced: usize,
    albums_synced: usize,
    /// The last album that could not be refreshed, and why; everything else is saved.
    album_error: Option<(String, CoreError)>,
}

struct StoreAlbumOutcome {
    tracks_synced: usize,
    pruned_track_ids: Vec<String>,
}

/// Lists an album for the album step of this or the next sync.
async fn refresh_album_later_tx(
    tx: &mut Transaction<'_, Sqlite>,
    album_id: &str,
    now: i64,
) -> CoreResult<()> {
    sqlx::query("INSERT OR IGNORE INTO sync_cursor (key, value, updated_at) VALUES (?, '', ?)")
        .bind(format!("{CURSOR_REFRESH_ALBUM}{album_id}"))
        .bind(now)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn store_album_detail_tx(
    tx: &mut Transaction<'_, Sqlite>,
    detail: &SubsonicAlbumDetail,
    now: i64,
    protected_track_ids: &HashSet<String>,
) -> CoreResult<StoreAlbumOutcome> {
    let mut live_songs = Vec::with_capacity(detail.song.len());
    for song in &detail.song {
        if !is_song_locally_dropped_exec(&mut **tx, &song.id).await? {
            live_songs.push(song);
        }
    }
    if !detail.song.is_empty() && live_songs.is_empty() {
        return Ok(StoreAlbumOutcome {
            tracks_synced: 0,
            pruned_track_ids: Vec::new(),
        });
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

    // Prune stale local tracks for this album that are no longer in `detail.song`
    // (preserving tracks protected by a live `mutation_outbox` row).
    let remote_song_ids: HashSet<&str> = detail.song.iter().map(|s| s.id.as_str()).collect();
    let local_album_track_ids: Vec<String> = sqlx::query_scalar(
        r#"
        SELECT id FROM tracks
        WHERE album_id = ?
          AND NOT EXISTS (
              SELECT 1 FROM mutation_outbox
              WHERE song_id = tracks.id AND dead_letter = 0
          )
        "#,
    )
    .bind(&detail.id)
    .fetch_all(&mut **tx)
    .await?;
    let mut pruned_track_ids = Vec::new();
    for stale_tid in local_album_track_ids {
        if remote_song_ids.contains(stale_tid.as_str()) || protected_track_ids.contains(&stale_tid) {
            continue;
        }
        sqlx::query("DELETE FROM playlist_tracks WHERE track_id = ?")
            .bind(&stale_tid)
            .execute(&mut **tx)
            .await?;
        sqlx::query(
            "DELETE FROM track_sonic_neighbors WHERE song_id = ? OR neighbor_song_id = ?",
        )
        .bind(&stale_tid)
        .bind(&stale_tid)
        .execute(&mut **tx)
        .await?;
        sqlx::query("DELETE FROM track_sonic_meta WHERE song_id = ?")
            .bind(&stale_tid)
            .execute(&mut **tx)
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
        .bind(&stale_tid)
        .execute(&mut **tx)
        .await?;
        sqlx::query("DELETE FROM tracks WHERE id = ?")
            .bind(&stale_tid)
            .execute(&mut **tx)
            .await?;
        pruned_track_ids.push(stale_tid);
    }

    Ok(StoreAlbumOutcome {
        tracks_synced: synced,
        pruned_track_ids,
    })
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
        starred_at: parse_subsonic_timestamp_ms(song.starred.as_deref()),
        user_rating: song.user_rating.unwrap_or(0),
        play_count: song.play_count.unwrap_or(0),
        last_played_at: song.played.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp()),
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
        || lower_name.trim() == "late night"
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

/// For the log: the full text of an error may carry an address or the name of a song.
fn error_kind(err: &CoreError) -> String {
    match err {
        CoreError::ServerHttp { status, .. } => format!("HTTP {status}"),
        CoreError::Subsonic { code, .. } => format!("Subsonic code {code}"),
        CoreError::Http(err) if err.is_connect() => "no connection".into(),
        CoreError::Http(err) if err.is_timeout() => "timeout".into(),
        _ => "no usable answer".into(),
    }
}

fn is_confirmed_deleted_error(err: &CoreError) -> bool {
    matches!(
        err,
        CoreError::Subsonic { code: 70, .. } | CoreError::ServerHttp { status: 404, .. }
    )
}

fn opt_f32_changed(incoming: Option<f32>, existing: Option<f32>) -> bool {
    match (incoming, existing) {
        (Some(a), Some(b)) => (a - b).abs() > 1e-5,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// `None` when the server does not know the album.
async fn fetch_album_detail(
    subsonic: &SubsonicClient,
    album_id: &str,
) -> CoreResult<Option<SubsonicAlbumDetail>> {
    match subsonic.get_album(album_id).await {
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
            fetch_album_detail(subsonic, &album_id).await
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
        let http = crate::test_http_client();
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
        let engine = SyncEngine::new(
            pool.clone(),
            http.clone(),
            http,
            Some(base.clone()),
            auth,
            navi,
            cache,
        );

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
    fn personal_playlist_with_two_mix_keywords_keeps_its_identity() {
        assert_eq!(super::classify_playlist("Late Night Drive", None).0, "user");
        assert_eq!(super::classify_playlist("Late Night", None).0, "moment");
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

    #[tokio::test]
    async fn store_album_detail_tx_prunes_removed_tracks_and_respects_live_outbox() {
        use std::path::Path;

        use crate::db;
        use crate::models::{LocalAlbum, LocalTrack};
        use crate::subsonic::{SubsonicAlbumDetail, SubsonicSong};
        use crate::sync::store_album_detail_tx;

        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let now = db::now_unix();

        db::upsert_album(
            &pool,
            &LocalAlbum {
                id: "al-1".into(),
                name: "Album One".into(),
                artist_id: Some("ar-1".into()),
                artist_name: "Artist".into(),
                year: Some(2024),
                genre: None,
                song_count: 3,
                duration_secs: 600,
                cover_art_id: None,
                starred: false,
                created_at: Some("2026-01-01T00:00:00Z".into()),
                updated_at: now,
            },
        )
        .await
        .unwrap();

        for (id, title) in [("t1", "Keep"), ("t2", "Removed"), ("t3", "OutboxProtected")] {
            db::upsert_track(
                &pool,
                &LocalTrack {
                    id: id.into(),
                    title: title.into(),
                    artist_id: Some("ar-1".into()),
                    artist_name: "Artist".into(),
                    album_id: Some("al-1".into()),
                    album_name: "Album One".into(),
                    track_number: Some(1),
                    disc_number: Some(1),
                    duration_secs: 200,
                    year: Some(2024),
                    genre: None,
                    bit_rate: None,
                    suffix: Some("flac".into()),
                    content_type: None,
                    size_bytes: None,
                    cover_art_id: None,
                    path: None,
                    starred: false,
                    starred_at: None,
                    user_rating: 0,
                    play_count: 0,
                    last_played_at: None,
                    musicbrainz_id: None,
                    is_discovery: false,
                    created_at: None,
                    rg_track_gain: None,
                    rg_album_gain: None,
                    rg_track_peak: None,
                    rg_album_peak: None,
                    updated_at: now,
                },
                false,
            )
            .await
            .unwrap();
        }

        // Attach playlist_tracks and sonic rows to t2, and a live outbox mutation to t3.
        sqlx::query("INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES ('pl-x', 0, 't2')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO track_sonic_meta (song_id, bpm, camelot_key, energy) VALUES ('t2', 120.0, '8A', 0.7)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO track_sonic_neighbors (song_id, neighbor_song_id, similarity) VALUES ('t2', 't1', 0.9)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            r#"
            INSERT INTO mutation_outbox (
                idempotency_key, kind, song_id, payload_json, created_at, attempts, next_retry_at, dead_letter
            ) VALUES ('idem-t3', 'rate', 't3', '{}', ?, 0, 0, 0)
            "#,
        )
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();

        let detail = SubsonicAlbumDetail {
            id: "al-1".into(),
            name: "Album One".into(),
            artist: "Artist".into(),
            artist_id: Some("ar-1".into()),
            year: Some(2024),
            genre: None,
            song_count: 1,
            duration: 200,
            cover_art: None,
            starred: None,
            created: Some("2026-01-01T00:00:00Z".into()),
            song: vec![SubsonicSong {
                played: None,
                id: "t1".into(),
                title: "Keep".into(),
                artist: "Artist".into(),
                artist_id: Some("ar-1".into()),
                album: "Album One".into(),
                album_id: Some("al-1".into()),
                track: Some(1),
                disc_number: Some(1),
                duration: 200,
                year: Some(2024),
                genre: None,
                bit_rate: None,
                suffix: Some("flac".into()),
                content_type: None,
                size: None,
                cover_art: None,
                path: None,
                starred: None,
                user_rating: None,
                play_count: None,
                music_brainz_id: None,
                created: None,
                replay_gain: None,
            }],
        };

        let mut tx = pool.begin().await.unwrap();
        let outcome = store_album_detail_tx(&mut tx, &detail, now + 10, &std::collections::HashSet::new())
            .await
            .unwrap();
        tx.commit().await.unwrap();

        assert_eq!(outcome.tracks_synced, 1);
        assert_eq!(outcome.pruned_track_ids, vec!["t2".to_string()]);
        assert!(db::get_track(&pool, "t1").await.unwrap().is_some());
        assert!(db::get_track(&pool, "t2").await.unwrap().is_none());
        assert!(
            db::get_track(&pool, "t3").await.unwrap().is_some(),
            "live outbox track must be protected from pruning"
        );
        let pt_count: i64 =
            sqlx::query_scalar("SELECT COUNT(1) FROM playlist_tracks WHERE track_id = 't2'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(pt_count, 0);
        let sonic_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM track_sonic_neighbors WHERE song_id = 't2' OR neighbor_song_id = 't2'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(sonic_count, 0);
        let meta_count: i64 =
            sqlx::query_scalar("SELECT COUNT(1) FROM track_sonic_meta WHERE song_id = 't2'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(meta_count, 0);
    }

    #[tokio::test]
    async fn sync_song_by_id_persists_album_and_song_falls_back_on_album_error_and_respects_tombstone()
    {
        use std::collections::HashMap;
        use std::path::Path;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        use axum::extract::{Query, State};
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;
        use tempfile::TempDir;
        use tokio::net::TcpListener;
        use tokio::sync::RwLock;

        use crate::cache::CacheManager;
        use crate::db;
        use crate::models::{CachePolicy, NavidromeCredentials};
        use crate::sync::SyncEngine;

        #[derive(Default)]
        struct SongStub {
            fail_album: AtomicBool,
        }

        let st = Arc::new(SongStub::default());
        let app = Router::new()
            .route(
                "/rest/getSong",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let id = q.get("id").cloned().unwrap_or_default();
                    if id == "missing" {
                        return Json(json!({
                            "subsonic-response": {
                                "status": "failed",
                                "version": "1.16.1",
                                "error": { "code": 70, "message": "not found" }
                            }
                        }));
                    }
                    let (album_id, title) = if id == "s-fallback" {
                        ("al-broken", "Fallback Track")
                    } else {
                        ("al-10", "Freshly Acquired")
                    };
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "version": "1.16.1",
                            "song": {
                                "id": id,
                                "title": title,
                                "artist": "Justice",
                                "artistId": "ar-j",
                                "album": "Cross",
                                "albumId": album_id,
                                "track": 1,
                                "duration": 240,
                                "suffix": "flac"
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbum",
                get(
                    |State(st): State<Arc<SongStub>>, Query(q): Query<HashMap<String, String>>| async move {
                        if st.fail_album.load(Ordering::SeqCst)
                            || q.get("id").map(String::as_str) == Some("al-broken")
                        {
                            return (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response();
                        }
                        Json(json!({
                            "subsonic-response": {
                                "status": "ok",
                                "version": "1.16.1",
                                "album": {
                                    "id": "al-10",
                                    "name": "Cross",
                                    "artist": "Justice",
                                    "artistId": "ar-j",
                                    "year": 2007,
                                    "songCount": 2,
                                    "duration": 460,
                                    "created": "2026-12-01T00:00:00Z",
                                    "song": [
                                        {
                                            "id": "s-new",
                                            "title": "Freshly Acquired",
                                            "artist": "Justice",
                                            "artistId": "ar-j",
                                            "album": "Cross",
                                            "albumId": "al-10",
                                            "track": 1,
                                            "duration": 240,
                                            "suffix": "flac"
                                        },
                                        {
                                            "id": "s-sibling",
                                            "title": "Genesis",
                                            "artist": "Justice",
                                            "artistId": "ar-j",
                                            "album": "Cross",
                                            "albumId": "al-10",
                                            "track": 2,
                                            "duration": 220,
                                            "suffix": "flac"
                                        }
                                    ]
                                }
                            }
                        }))
                        .into_response()
                    },
                ),
            )
            .with_state(st.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = TempDir::new().unwrap();
        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let http = crate::test_http_client();
        let auth = Arc::new(RwLock::new(None));
        let navi = Arc::new(RwLock::new(Some(NavidromeCredentials {
            base_url: format!("http://{addr}"),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "tok".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })));
        let cache = CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let engine = SyncEngine::new(pool.clone(), http.clone(), http, None, auth, navi, cache);

        // 1. Happy path: persists song + album + sibling track atomically.
        let fetched = engine.sync_song_by_id("s-new").await.unwrap().unwrap();
        assert_eq!(fetched.id, "s-new");
        assert_eq!(fetched.title, "Freshly Acquired");
        let album = db::get_album(&pool, "al-10").await.unwrap().unwrap();
        assert_eq!(album.song_count, 2);
        assert!(db::get_track(&pool, "s-sibling").await.unwrap().is_some());

        // 2. Fallback when getAlbum fails: still persists the single song.
        st.fail_album.store(true, Ordering::SeqCst);
        let fb = engine.sync_song_by_id("s-fallback").await.unwrap().unwrap();
        assert_eq!(fb.id, "s-fallback");
        assert_eq!(fb.title, "Fallback Track");

        // 3. Missing song (Subsonic code 70) returns Ok(None).
        assert!(engine.sync_song_by_id("missing").await.unwrap().is_none());

        // 4. Locally dropped tombstone suppresses re-fetching / returning the song.
        sqlx::query("INSERT INTO dropped_song_tombstones (song_id, dropped_at) VALUES ('s-dropped', ?)")
            .bind(db::now_unix())
            .execute(&pool)
            .await
            .unwrap();
        assert!(engine.sync_song_by_id("s-dropped").await.unwrap().is_none());
        assert!(db::get_track(&pool, "s-dropped").await.unwrap().is_none());

        server.abort();
    }

    #[tokio::test]
    async fn delta_sync_discovers_new_tracks_prunes_deleted_tracks_and_refreshes_static_playlist_on_count_change()
    {
        use std::collections::HashMap;
        use std::path::Path;
        use std::sync::atomic::{AtomicU8, Ordering};
        use std::sync::Arc;

        use axum::extract::{Query, State};
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;
        use tempfile::TempDir;
        use tokio::net::TcpListener;
        use tokio::sync::RwLock;

        use crate::cache::CacheManager;
        use crate::db;
        use crate::models::{CachePolicy, NavidromeCredentials};
        use crate::sync::SyncEngine;

        // Phase 0: initial full sync:
        //   artists: ar1, ar2
        //   al1 (created 2026-10-01): [s1]
        //   al2 (created 2026-09-01, older): [s2]
        //   pl-static (changed 2026-10-01, songCount=1, duration=200): [s1]
        // Phase 1: delta sync:
        //   - ar2 removed from getArtists, al2/s2 deleted completely
        //   - s3 added to existing album al1 (al1.created UNCHANGED, songCount 1 -> 2, duration 200 -> 440)
        //   - s4 added to older album al3 (al3 NOT in `newest`, discovered via `search3` -> refreshes al3!)
        //   - s1 title edited ("Track 1" -> "Track 1 (Remastered)")
        //   - pl-static `changed` UNCHANGED (2026-10-01), but songCount 1 -> 2, duration 200 -> 440 -> [s1, s3]
        let phase = Arc::new(AtomicU8::new(0));

        let app = Router::new()
            .route(
                "/rest/getArtists",
                get(|State(phase): State<Arc<AtomicU8>>| async move {
                    let artists = if phase.load(Ordering::SeqCst) == 0 {
                        vec![
                            json!({ "id": "ar1", "name": "Artist One", "albumCount": 2 }),
                            json!({ "id": "ar2", "name": "Artist Two", "albumCount": 1 }),
                        ]
                    } else {
                        vec![json!({ "id": "ar1", "name": "Artist One", "albumCount": 2 })]
                    };
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "version": "1.16.1",
                            "artists": { "index": [{ "name": "A", "artist": artists }] }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbumList2",
                get(
                    |State(phase): State<Arc<AtomicU8>>, Query(q): Query<HashMap<String, String>>| async move {
                        let list_type = q.get("type").map(String::as_str).unwrap_or("");
                        let offset: usize =
                            q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
                        if offset > 0 || list_type == "recent" {
                            return Json(json!({
                                "subsonic-response": { "status": "ok", "albumList2": { "album": [] } }
                            }));
                        }
                        let albums = if phase.load(Ordering::SeqCst) == 0 {
                            vec![
                                json!({
                                    "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                    "songCount": 1, "duration": 200, "coverArt": "ca1", "created": "2026-10-01T00:00:00Z"
                                }),
                                json!({
                                    "id": "al2", "name": "Album Deleted", "artist": "Artist Two", "artistId": "ar2",
                                    "songCount": 1, "duration": 180, "coverArt": "ca2", "created": "2026-09-01T00:00:00Z"
                                }),
                            ]
                        } else {
                            // `newest` only returns al1 (unchanged `created`, updated `songCount`/`duration`).
                            // `al3` is intentionally NOT in `newest` so `search3` discovers it!
                            vec![json!({
                                "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                "songCount": 2, "duration": 440, "coverArt": "ca1", "created": "2026-10-01T00:00:00Z"
                            })]
                        };
                        Json(json!({
                            "subsonic-response": { "status": "ok", "albumList2": { "album": albums } }
                        }))
                    },
                ),
            )
            .route(
                "/rest/getAlbum",
                get(
                    |State(phase): State<Arc<AtomicU8>>, Query(q): Query<HashMap<String, String>>| async move {
                        let id = q.get("id").map(String::as_str).unwrap_or("");
                        let p = phase.load(Ordering::SeqCst);
                        let album = match id {
                            "al1" if p == 0 => json!({
                                "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                "songCount": 1, "duration": 200, "coverArt": "ca1", "created": "2026-10-01T00:00:00Z",
                                "song": [{
                                    "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 1, "duration": 200
                                }]
                            }),
                            "al1" => json!({
                                "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                "songCount": 2, "duration": 440, "coverArt": "ca1", "created": "2026-10-01T00:00:00Z",
                                "song": [
                                    {
                                        "id": "s1", "title": "Track 1 (Remastered)", "artist": "Artist One", "artistId": "ar1",
                                        "album": "Album One", "albumId": "al1", "track": 1, "duration": 200
                                    },
                                    {
                                        "id": "s3", "title": "Track 3 (Added)", "artist": "Artist One", "artistId": "ar1",
                                        "album": "Album One", "albumId": "al1", "track": 2, "duration": 240
                                    }
                                ]
                            }),
                            "al2" => json!({
                                "id": "al2", "name": "Album Deleted", "artist": "Artist Two", "artistId": "ar2",
                                "songCount": 1, "duration": 180, "coverArt": "ca2", "created": "2026-09-01T00:00:00Z",
                                "song": [{
                                    "id": "s2", "title": "Track 2 (Deleted)", "artist": "Artist Two", "artistId": "ar2",
                                    "album": "Album Deleted", "albumId": "al2", "track": 1, "duration": 180
                                }]
                            }),
                            _ => json!({
                                "id": "al3", "name": "Backfill Album", "artist": "Artist One", "artistId": "ar1",
                                "songCount": 1, "duration": 210, "coverArt": "ca3", "created": "2020-01-01T00:00:00Z",
                                "song": [{
                                    "id": "s4", "title": "Via Search3", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Backfill Album", "albumId": "al3", "track": 1, "duration": 210
                                }]
                            }),
                        };
                        Json(json!({ "subsonic-response": { "status": "ok", "album": album } }))
                    },
                ),
            )
            .route(
                "/rest/getPlaylists",
                get(|State(phase): State<Arc<AtomicU8>>| async move {
                    let (count, dur) = if phase.load(Ordering::SeqCst) == 0 {
                        (1, 200)
                    } else {
                        (2, 440)
                    };
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "playlists": {
                                "playlist": [{
                                    "id": "pl-static",
                                    "name": "Static Mix",
                                    "owner": "alice",
                                    "songCount": count,
                                    "duration": dur,
                                    "changed": "2026-10-01T00:00:00Z"
                                }]
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getPlaylist",
                get(|State(phase): State<Arc<AtomicU8>>| async move {
                    let entries = if phase.load(Ordering::SeqCst) == 0 {
                        vec![json!({
                            "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                            "album": "Album One", "albumId": "al1", "duration": 200
                        })]
                    } else {
                        vec![
                            json!({
                                "id": "s1", "title": "Track 1 (Remastered)", "artist": "Artist One", "artistId": "ar1",
                                "album": "Album One", "albumId": "al1", "duration": 200
                            }),
                            json!({
                                "id": "s3", "title": "Track 3 (Added)", "artist": "Artist One", "artistId": "ar1",
                                "album": "Album One", "albumId": "al1", "duration": 240
                            }),
                        ]
                    };
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "playlist": {
                                "id": "pl-static",
                                "name": "Static Mix",
                                "owner": "alice",
                                "songCount": entries.len(),
                                "duration": if entries.len() == 1 { 200 } else { 440 },
                                "changed": "2026-10-01T00:00:00Z",
                                "entry": entries
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getStarred2",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "starred2": {} } }))
                }),
            )
            .route(
                "/rest/getGenres",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "genres": { "genre": [] } } }))
                }),
            )
            .route(
                "/rest/search3",
                get(
                    |State(phase): State<Arc<AtomicU8>>, Query(q): Query<HashMap<String, String>>| async move {
                        let offset: usize = q
                            .get("songOffset")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);
                        if offset > 0 {
                            return Json(json!({
                                "subsonic-response": { "status": "ok", "searchResult3": { "song": [] } }
                            }));
                        }
                        let songs = if phase.load(Ordering::SeqCst) == 0 {
                            vec![
                                json!({
                                    "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 1, "duration": 200
                                }),
                                json!({
                                    "id": "s2", "title": "Track 2 (Deleted)", "artist": "Artist Two", "artistId": "ar2",
                                    "album": "Album Deleted", "albumId": "al2", "track": 1, "duration": 180
                                }),
                            ]
                        } else {
                            vec![
                                json!({
                                    "id": "s1", "title": "Track 1 (Remastered)", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 1, "duration": 200, "userRating": 5
                                }),
                                json!({
                                    "id": "s3", "title": "Track 3 (Added)", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 2, "duration": 240
                                }),
                                json!({
                                    "id": "s4", "title": "Via Search3", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Backfill Album", "albumId": "al3", "track": 1, "duration": 210
                                }),
                            ]
                        };
                        Json(json!({
                            "subsonic-response": { "status": "ok", "searchResult3": { "song": songs } }
                        }))
                    },
                ),
            )
            .with_state(phase.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = TempDir::new().unwrap();
        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let http = crate::test_http_client();
        let auth = Arc::new(RwLock::new(None));
        let navi = Arc::new(RwLock::new(Some(NavidromeCredentials {
            base_url: format!("http://{addr}"),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "tok".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })));
        let cache = CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let engine = SyncEngine::new(pool.clone(), http.clone(), http, None, auth, navi, cache);

        // Initial full sync
        let full = engine.sync(false).await.unwrap();
        assert!(full.full_sync);
        assert!(db::get_track(&pool, "s1").await.unwrap().is_some());
        assert!(db::get_track(&pool, "s2").await.unwrap().is_some());
        assert_eq!(db::list_tracks_for_playlist(&pool, "pl-static").await.unwrap().len(), 1);

        // Switch to phase 1 and run DELTA sync (force_full = false)
        phase.store(1, Ordering::SeqCst);
        let delta = engine.sync(false).await.unwrap();
        assert!(!delta.full_sync);
        assert!(delta.warnings.is_empty(), "warnings: {:?}", delta.warnings);

        // 1. Existing album `al1` gained `s3` despite unchanged `created` timestamp.
        let s3 = db::get_track(&pool, "s3").await.unwrap().expect("s3 synced");
        assert_eq!(s3.title, "Track 3 (Added)");
        assert_eq!(db::get_album(&pool, "al1").await.unwrap().unwrap().song_count, 2);

        // 2. Older album `al3` not in `newest` was discovered via `search3` and hydrated.
        let s4 = db::get_track(&pool, "s4").await.unwrap().expect("s4 discovered via search3");
        assert_eq!(s4.title, "Via Search3");
        assert!(db::get_album(&pool, "al3").await.unwrap().is_some());

        // 3. Existing track `s1` metadata + rating updated via delta sync.
        let s1 = db::get_track(&pool, "s1").await.unwrap().unwrap();
        assert_eq!(s1.title, "Track 1 (Remastered)");
        assert_eq!(s1.user_rating, 5);

        // 4. Deleted track `s2`, now-empty album `al2`, and removed artist `ar2` were pruned on delta sync.
        assert!(db::get_track(&pool, "s2").await.unwrap().is_none());
        assert!(db::get_album(&pool, "al2").await.unwrap().is_none());
        assert!(db::get_artist(&pool, "ar2").await.unwrap().is_none());

        // 5. Static playlist re-fetched when song_count/duration changed with identical `changed` timestamp.
        let pl_tracks = db::list_tracks_for_playlist(&pool, "pl-static").await.unwrap();
        assert_eq!(pl_tracks.len(), 2);
        let pl = db::list_playlists(&pool)
            .await
            .unwrap()
            .into_iter()
            .find(|p| p.id == "pl-static")
            .unwrap();
        assert_eq!(pl.song_count, 2);
        assert_eq!(pl.duration_secs, 440);

        server.abort();
    }

    #[tokio::test]
    async fn concurrent_sync_song_by_id_during_delta_sync_is_protected_from_pruning() {
        use std::collections::HashMap;
        use std::path::Path;
        use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
        use std::sync::Arc;

        use axum::extract::{Query, State};
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;
        use tempfile::TempDir;
        use tokio::net::TcpListener;
        use tokio::sync::{Notify, RwLock};

        use crate::cache::CacheManager;
        use crate::db;
        use crate::models::{CachePolicy, NavidromeCredentials};
        use crate::sync::SyncEngine;

        struct RaceStub {
            phase: AtomicU8,
            hold_search3: AtomicBool,
            search3_entered: Notify,
            release_search3: Notify,
        }

        let st = Arc::new(RaceStub {
            phase: AtomicU8::new(0),
            hold_search3: AtomicBool::new(false),
            search3_entered: Notify::new(),
            release_search3: Notify::new(),
        });

        let app = Router::new()
            .route(
                "/rest/getArtists",
                get(|| async {
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "artists": { "index": [{ "name": "A", "artist": [{ "id": "ar1", "name": "Artist One", "albumCount": 1 }] }] }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbumList2",
                get(|State(st): State<Arc<RaceStub>>, Query(q): Query<HashMap<String, String>>| async move {
                    let list_type = q.get("type").map(String::as_str).unwrap_or("");
                    let offset: usize = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
                    if offset > 0 || list_type == "recent" || st.phase.load(Ordering::SeqCst) > 0 {
                        return Json(json!({
                            "subsonic-response": { "status": "ok", "albumList2": { "album": [] } }
                        }));
                    }
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "albumList2": {
                                "album": [{
                                    "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                    "songCount": 1, "duration": 200, "created": "2026-10-01T00:00:00Z"
                                }]
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbum",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let id = q.get("id").map(String::as_str).unwrap_or("");
                    let album = if id == "al-acq" {
                        json!({
                            "id": "al-acq", "name": "Acquired Album", "artist": "Artist One", "artistId": "ar1",
                            "songCount": 1, "duration": 245, "created": "2026-12-10T00:00:00Z",
                            "song": [{
                                "id": "s-acq", "title": "Just Acquired", "artist": "Artist One", "artistId": "ar1",
                                "album": "Acquired Album", "albumId": "al-acq", "track": 1, "duration": 245
                            }]
                        })
                    } else {
                        json!({
                            "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                            "songCount": 1, "duration": 200, "created": "2026-10-01T00:00:00Z",
                            "song": [{
                                "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                                "album": "Album One", "albumId": "al1", "track": 1, "duration": 200
                            }]
                        })
                    };
                    Json(json!({ "subsonic-response": { "status": "ok", "album": album } }))
                }),
            )
            .route(
                "/rest/getSong",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let id = q.get("id").cloned().unwrap_or_default();
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "song": {
                                "id": id, "title": "Just Acquired", "artist": "Artist One", "artistId": "ar1",
                                "album": "Acquired Album", "albumId": "al-acq", "track": 1, "duration": 245
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getPlaylists",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "playlists": { "playlist": [] } } }))
                }),
            )
            .route(
                "/rest/getStarred2",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "starred2": {} } }))
                }),
            )
            .route(
                "/rest/getGenres",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "genres": { "genre": [] } } }))
                }),
            )
            .route(
                "/rest/search3",
                get(|State(st): State<Arc<RaceStub>>, Query(q): Query<HashMap<String, String>>| async move {
                    let offset: usize = q.get("songOffset").and_then(|s| s.parse().ok()).unwrap_or(0);
                    if offset > 0 {
                        return Json(json!({
                            "subsonic-response": { "status": "ok", "searchResult3": { "song": [] } }
                        }));
                    }
                    if st.hold_search3.swap(false, Ordering::SeqCst) {
                        st.search3_entered.notify_one();
                        st.release_search3.notified().await;
                    }
                    // Stale search3 snapshot: returns only s1 (does NOT include s-acq yet).
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "searchResult3": {
                                "song": [{
                                    "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 1, "duration": 200
                                }]
                            }
                        }
                    }))
                }),
            )
            .with_state(st.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = TempDir::new().unwrap();
        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let http = crate::test_http_client();
        let auth = Arc::new(RwLock::new(None));
        let navi = Arc::new(RwLock::new(Some(NavidromeCredentials {
            base_url: format!("http://{addr}"),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "tok".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })));
        let cache = CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let engine = SyncEngine::new(pool.clone(), http.clone(), http, None, auth, navi, cache);

        // Initial full sync
        assert!(engine.sync(false).await.unwrap().full_sync);

        // Start delta sync and pause it inside `search3`, then run `sync_song_by_id("s-acq")` concurrently.
        st.phase.store(1, Ordering::SeqCst);
        st.hold_search3.store(true, Ordering::SeqCst);
        let engine_bg = engine.clone();
        let delta_task = tokio::spawn(async move { engine_bg.sync(false).await.unwrap() });

        st.search3_entered.notified().await;
        let synced = engine
            .sync_song_by_id("s-acq")
            .await
            .unwrap()
            .expect("sync_song_by_id should persist s-acq");
        assert_eq!(synced.id, "s-acq");
        st.release_search3.notify_one();

        let delta = delta_task.await.unwrap();
        assert!(!delta.full_sync);
        assert!(delta.warnings.is_empty(), "warnings: {:?}", delta.warnings);

        // Concurrently synced track and album MUST NOT be wiped by the in-flight delta sync!
        assert!(
            db::get_track(&pool, "s-acq").await.unwrap().is_some(),
            "s-acq persisted concurrently during delta sync must survive pruning"
        );
        assert!(
            db::get_album(&pool, "al-acq").await.unwrap().is_some(),
            "al-acq persisted concurrently during delta sync must survive pruning"
        );

        // On a subsequent delta sync with no concurrent `sync_song_by_id`, a truly absent track prunes normally.
        let delta2 = engine.sync(false).await.unwrap();
        assert!(!delta2.full_sync);
        assert!(db::get_track(&pool, "s-acq").await.unwrap().is_none());
        assert!(db::get_album(&pool, "al-acq").await.unwrap().is_none());

        server.abort();
    }

    #[tokio::test]
    async fn delta_sync_refreshes_recent_album_even_when_unchanged_in_newest() {
        use std::collections::HashMap;
        use std::path::Path;
        use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
        use std::sync::Arc;

        use axum::extract::{Query, State};
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;
        use tempfile::TempDir;
        use tokio::net::TcpListener;
        use tokio::sync::RwLock;

        use crate::cache::CacheManager;
        use crate::db;
        use crate::models::{CachePolicy, NavidromeCredentials};
        use crate::sync::SyncEngine;

        #[derive(Default)]
        struct RecentStub {
            phase: AtomicU8,
            delta_get_album_hits: AtomicUsize,
        }

        let st = Arc::new(RecentStub::default());
        let app = Router::new()
            .route(
                "/rest/getArtists",
                get(|| async {
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "artists": { "index": [{ "name": "A", "artist": [{ "id": "ar1", "name": "Artist One", "albumCount": 1 }] }] }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbumList2",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let offset: usize = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
                    if offset > 0 {
                        return Json(json!({
                            "subsonic-response": { "status": "ok", "albumList2": { "album": [] } }
                        }));
                    }
                    // Returned identically in alphabeticalByName, newest, AND recent.
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "albumList2": {
                                "album": [{
                                    "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                    "songCount": 1, "duration": 200, "coverArt": "ca1", "created": "2026-10-01T00:00:00Z"
                                }]
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbum",
                get(|State(st): State<Arc<RecentStub>>| async move {
                    let p = st.phase.load(Ordering::SeqCst);
                    if p > 0 {
                        st.delta_get_album_hits.fetch_add(1, Ordering::SeqCst);
                    }
                    let play_count = if p == 0 { 1 } else { 9 };
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "album": {
                                "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                "songCount": 1, "duration": 200, "coverArt": "ca1", "created": "2026-10-01T00:00:00Z",
                                "song": [{
                                    "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 1, "duration": 200,
                                    "playCount": play_count
                                }]
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getPlaylists",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "playlists": { "playlist": [] } } }))
                }),
            )
            .route(
                "/rest/getStarred2",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "starred2": {} } }))
                }),
            )
            .route(
                "/rest/getGenres",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "genres": { "genre": [] } } }))
                }),
            )
            .route(
                "/rest/search3",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let offset: usize = q.get("songOffset").and_then(|s| s.parse().ok()).unwrap_or(0);
                    if offset > 0 {
                        return Json(json!({
                            "subsonic-response": { "status": "ok", "searchResult3": { "song": [] } }
                        }));
                    }
                    // Intentionally omit playCount so only `recent` -> `getAlbum` updates play_count.
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "searchResult3": {
                                "song": [{
                                    "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 1, "duration": 200
                                }]
                            }
                        }
                    }))
                }),
            )
            .with_state(st.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = TempDir::new().unwrap();
        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let http = crate::test_http_client();
        let auth = Arc::new(RwLock::new(None));
        let navi = Arc::new(RwLock::new(Some(NavidromeCredentials {
            base_url: format!("http://{addr}"),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "tok".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })));
        let cache = CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let engine = SyncEngine::new(pool.clone(), http.clone(), http, None, auth, navi, cache);

        assert!(engine.sync(false).await.unwrap().full_sync);
        assert_eq!(db::get_track(&pool, "s1").await.unwrap().unwrap().play_count, 1);

        // Delta sync: al1 is unchanged in `newest` (so `newest` skips getAlbum),
        // but it IS in `recent`, so `recent` MUST still fetch getAlbum and update play_count.
        st.phase.store(1, Ordering::SeqCst);
        let delta = engine.sync(false).await.unwrap();
        assert!(!delta.full_sync);
        assert_eq!(
            st.delta_get_album_hits.load(Ordering::SeqCst),
            1,
            "recent loop must refresh al1 skipped by newest"
        );
        assert_eq!(db::get_track(&pool, "s1").await.unwrap().unwrap().play_count, 9);

        server.abort();
    }

    #[tokio::test]
    async fn delta_sync_detects_codec_bitrate_duration_playcount_and_replaygain_upgrades() {
        use std::collections::HashMap;
        use std::path::Path;
        use std::sync::atomic::{AtomicU8, Ordering};
        use std::sync::Arc;

        use axum::extract::{Query, State};
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;
        use tempfile::TempDir;
        use tokio::net::TcpListener;
        use tokio::sync::RwLock;

        use crate::cache::CacheManager;
        use crate::db;
        use crate::models::{
            AudioQualityProfile, CachePolicy, NavidromeCredentials, PinTarget, PlaybackSource,
        };
        use crate::sync::SyncEngine;

        const MP3: &[u8] = include_bytes!("../../soulbeet/src/gdstudio/fixtures/silence-40.mp3");
        const FLAC: &[u8] = include_bytes!("../../soulbeet/src/gdstudio/fixtures/silence-40.flac");
        const NEW_FLAC: &[u8] = include_bytes!("../../soulbeet/src/gdstudio/fixtures/silence-3.flac");
        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let phase = Arc::new(AtomicU8::new(0));
        let app = Router::new()
            .route(
                "/rest/download",
                get(
                    |State(phase): State<Arc<AtomicU8>>,
                     axum::Extension(pool): axum::Extension<sqlx::SqlitePool>,
                     Query(q): Query<HashMap<String, String>>| async move {
                        assert_eq!(q.get("format").map(String::as_str), Some("raw"));
                        match phase.load(Ordering::SeqCst) {
                            0 => MP3,
                            1 => FLAC,
                            2 => {
                                sqlx::query("UPDATE tracks SET size_bytes = size_bytes + 1 WHERE id = 's1'")
                                    .execute(&pool)
                                    .await
                                    .unwrap();
                                NEW_FLAC
                            }
                            _ => NEW_FLAC,
                        }
                    },
                )
                .layer(axum::Extension(pool.clone())),
            )
            .route(
                "/rest/getArtists",
                get(|| async {
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "artists": { "index": [{ "name": "A", "artist": [{ "id": "ar1", "name": "Artist One", "albumCount": 1 }] }] }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbumList2",
                get(|State(phase): State<Arc<AtomicU8>>, Query(q): Query<HashMap<String, String>>| async move {
                    let list_type = q.get("type").map(String::as_str).unwrap_or("");
                    let offset: usize = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
                    if offset > 0 || list_type == "recent" || phase.load(Ordering::SeqCst) > 0 {
                        return Json(json!({
                            "subsonic-response": { "status": "ok", "albumList2": { "album": [] } }
                        }));
                    }
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "albumList2": {
                                "album": [{
                                    "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                    "songCount": 1, "duration": 200, "created": "2026-10-01T00:00:00Z"
                                }]
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbum",
                get(|| async {
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "album": {
                                "id": "al1", "name": "Album One", "artist": "Artist One", "artistId": "ar1",
                                "songCount": 1, "duration": 200, "created": "2026-10-01T00:00:00Z",
                                "song": [{
                                    "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                                    "album": "Album One", "albumId": "al1", "track": 1,
                                    "duration": 200, "bitRate": 320, "suffix": "mp3",
                                    "contentType": "audio/mpeg", "size": 8000000, "playCount": 2,
                                    "replayGain": {
                                        "trackGain": -5.0, "albumGain": -4.5,
                                        "trackPeak": 0.95, "albumPeak": 0.98
                                    }
                                }]
                            }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getPlaylists",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "playlists": { "playlist": [] } } }))
                }),
            )
            .route(
                "/rest/getStarred2",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "starred2": {} } }))
                }),
            )
            .route(
                "/rest/getGenres",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "genres": { "genre": [] } } }))
                }),
            )
            .route(
                "/rest/search3",
                get(|State(phase): State<Arc<AtomicU8>>, Query(q): Query<HashMap<String, String>>| async move {
                    let offset: usize = q.get("songOffset").and_then(|s| s.parse().ok()).unwrap_or(0);
                    if offset > 0 {
                        return Json(json!({
                            "subsonic-response": { "status": "ok", "searchResult3": { "song": [] } }
                        }));
                    }
                    let song = if phase.load(Ordering::SeqCst) == 0 {
                        json!({
                            "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                            "album": "Album One", "albumId": "al1", "track": 1,
                            "duration": 200, "bitRate": 320, "suffix": "mp3",
                            "contentType": "audio/mpeg", "size": 8000000, "playCount": 2,
                            "replayGain": {
                                "trackGain": -5.0, "albumGain": -4.5,
                                "trackPeak": 0.95, "albumPeak": 0.98
                            }
                        })
                    } else {
                        // Upgraded from MP3 -> FLAC with new ReplayGain/size/duration/playCount,
                        // while title/artist/album/rating/starred are unchanged.
                        json!({
                            "id": "s1", "title": "Track 1", "artist": "Artist One", "artistId": "ar1",
                            "album": "Album One", "albumId": "al1", "track": 1,
                            "duration": 202, "bitRate": 1050, "suffix": "flac",
                            "contentType": "audio/flac", "size": 32000000, "playCount": 7,
                            "replayGain": {
                                "trackGain": -7.2, "albumGain": -6.8,
                                "trackPeak": 0.99, "albumPeak": 1.0
                            }
                        })
                    };
                    Json(json!({
                        "subsonic-response": { "status": "ok", "searchResult3": { "song": [song] } }
                    }))
                }),
            )
            .with_state(phase.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = TempDir::new().unwrap();
        let http = crate::test_http_client();
        let auth = Arc::new(RwLock::new(None));
        let navi = Arc::new(RwLock::new(Some(NavidromeCredentials {
            base_url: format!("http://{addr}"),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "tok".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })));
        let cache = CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let engine = SyncEngine::new(
            pool.clone(),
            http.clone(),
            http,
            None,
            auth,
            navi,
            cache.clone(),
        );

        assert!(engine.sync(false).await.unwrap().full_sync);
        let before = db::get_track(&pool, "s1").await.unwrap().unwrap();
        assert_eq!(before.suffix.as_deref(), Some("mp3"));
        assert_eq!(before.bit_rate, Some(320));

        let raw = AudioQualityProfile::LosslessFlac;
        let pin = PinTarget::Track("s1".into());
        assert!(matches!(
            cache.resolve_playback_source("s1", &raw, false).await.unwrap(),
            PlaybackSource::RemoteStream { format, bit_rate: Some(320), .. } if format == "mp3"
        ));
        let old = cache.download_track("s1", &raw, true, Some("manual")).await.unwrap();
        assert!(old.local_path.ends_with(".mp3"));
        assert_eq!(tokio::fs::read(&old.local_path).await.unwrap(), MP3);
        sqlx::query("UPDATE tracks SET play_count = 3, updated_at = updated_at + 1 WHERE id = 's1'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(cache.pin(&pin).await.unwrap().is_empty());
        assert!(matches!(
            cache.resolve_playback_source("s1", &raw, false).await.unwrap(),
            PlaybackSource::LocalFile { format, .. } if format == "mp3"
        ));

        phase.store(1, Ordering::SeqCst);
        let delta = engine.sync(false).await.unwrap();
        assert!(!delta.full_sync);

        let after = db::get_track(&pool, "s1").await.unwrap().unwrap();
        assert_eq!(after.suffix.as_deref(), Some("flac"));
        assert_eq!(after.content_type.as_deref(), Some("audio/flac"));
        assert_eq!(after.bit_rate, Some(1050));
        assert_eq!(after.size_bytes, Some(32_000_000));
        assert_eq!(after.duration_secs, 202);
        assert_eq!(after.play_count, 7);
        assert!((after.rg_track_gain.unwrap() - (-7.2)).abs() < 1e-4);
        assert!((after.rg_album_gain.unwrap() - (-6.8)).abs() < 1e-4);
        assert!((after.rg_track_peak.unwrap() - 0.99).abs() < 1e-4);
        assert!((after.rg_album_peak.unwrap() - 1.0).abs() < 1e-4);

        assert_eq!(cache.pin(&pin).await.unwrap(), ["s1"]);
        assert!(matches!(
            cache.resolve_playback_source("s1", &raw, false).await.unwrap(),
            PlaybackSource::RemoteStream { format, bit_rate: Some(1050), .. } if format == "flac"
        ));
        assert!(matches!(
            cache.resolve_playback_source("s1", &raw, true).await.unwrap(),
            PlaybackSource::LocalFile { path, format, .. } if path == old.local_path && format == "mp3"
        ));
        let queue = ["current".to_string(), "s1".to_string()];
        assert_eq!(cache.prefetch_queue(&queue, 0, &raw, true).await.unwrap(), ["s1"]);
        assert!(!Path::new(&old.local_path).exists());
        let refreshed = cache.list_offline_tracks().await.unwrap().pop().unwrap();
        assert!(refreshed.pinned);
        assert_eq!(refreshed.pin_source.as_deref(), Some("manual"));
        assert!(refreshed.local_path.ends_with(".flac"));
        assert_eq!(tokio::fs::read(&refreshed.local_path).await.unwrap(), FLAC);
        assert!(matches!(
            cache.resolve_playback_source("s1", &raw, true).await.unwrap(),
            PlaybackSource::LocalFile { format, bit_rate: Some(1050), .. } if format == "flac"
        ));
        assert!(cache.pin(&pin).await.unwrap().is_empty());

        // A second upgrade during the transfer must invalidate the response.
        phase.store(2, Ordering::SeqCst);
        let err = cache.download_track("s1", &raw, false, None).await.unwrap_err();
        assert!(err.to_string().contains("audio changed during download"));
        assert_eq!(tokio::fs::read(&refreshed.local_path).await.unwrap(), FLAC);
        assert_eq!(cache.pin(&pin).await.unwrap(), ["s1"]);

        // A failed same-codec replacement must keep the previous path usable.
        phase.store(3, Ordering::SeqCst);
        sqlx::query("CREATE TRIGGER reject_refresh BEFORE UPDATE OF local_path ON offline_downloads
                     BEGIN SELECT RAISE(ABORT, 'write failed'); END")
            .execute(&pool)
            .await
            .unwrap();
        assert!(cache.download_track("s1", &raw, false, None).await.is_err());
        assert_eq!(tokio::fs::read(&refreshed.local_path).await.unwrap(), FLAC);
        assert_eq!(std::fs::read_dir(tmp.path().join("cache")).unwrap().count(), 1);

        server.abort();
    }

    #[tokio::test]
    async fn multi_page_search3_confirms_candidate_deletions_via_get_song() {
        use std::collections::HashMap;
        use std::path::Path;
        use std::sync::Arc;

        use axum::extract::Query;
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        use axum::routing::get;
        use axum::{Json, Router};
        use serde_json::json;
        use tempfile::TempDir;
        use tokio::net::TcpListener;
        use tokio::sync::RwLock;

        use crate::cache::CacheManager;
        use crate::db;
        use crate::models::{CachePolicy, LocalAlbum, LocalArtist, LocalTrack, NavidromeCredentials};
        use crate::sync::{
            SyncEngine, CURSOR_LAST_FULL_RECONCILE, CURSOR_LAST_FULL_SYNC, RATING_SYNC_PAGE_SIZE,
        };

        let app = Router::new()
            .route(
                "/rest/getArtists",
                get(|| async {
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "artists": { "index": [{ "name": "A", "artist": [{ "id": "ar1", "name": "Artist One", "albumCount": 1 }] }] }
                        }
                    }))
                }),
            )
            .route(
                "/rest/getAlbumList2",
                get(|| async {
                    Json(json!({
                        "subsonic-response": { "status": "ok", "albumList2": { "album": [] } }
                    }))
                }),
            )
            .route(
                "/rest/getPlaylists",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "playlists": { "playlist": [] } } }))
                }),
            )
            .route(
                "/rest/getStarred2",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "starred2": {} } }))
                }),
            )
            .route(
                "/rest/getGenres",
                get(|| async {
                    Json(json!({ "subsonic-response": { "status": "ok", "genres": { "genre": [] } } }))
                }),
            )
            .route(
                "/rest/search3",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let offset: usize = q.get("songOffset").and_then(|s| s.parse().ok()).unwrap_or(0);
                    if offset > 0 {
                        return Json(json!({
                            "subsonic-response": { "status": "ok", "searchResult3": { "song": [] } }
                        }));
                    }
                    // Return a full page (`RATING_SYNC_PAGE_SIZE`) to trigger multi-page verification.
                    let songs: Vec<serde_json::Value> = (0..RATING_SYNC_PAGE_SIZE)
                        .map(|i| {
                            json!({
                                "id": format!("s-{i:04}"),
                                "title": format!("Track {i}"),
                                "artist": "Artist One",
                                "artistId": "ar1",
                                "album": "Album One",
                                "albumId": "al1",
                                "track": (i + 1) as i64,
                                "duration": 200
                            })
                        })
                        .collect();
                    Json(json!({
                        "subsonic-response": { "status": "ok", "searchResult3": { "song": songs } }
                    }))
                }),
            )
            .route(
                "/rest/getSong",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    match q.get("id").map(String::as_str).unwrap_or("") {
                        "s-shifted" => Json(json!({
                            "subsonic-response": {
                                "status": "ok",
                                "song": {
                                    "id": "s-shifted",
                                    "title": "Shifted But Alive",
                                    "artist": "Artist One",
                                    "artistId": "ar1",
                                    "album": "Album One",
                                    "albumId": "al1",
                                    "track": 501,
                                    "duration": 215
                                }
                            }
                        }))
                        .into_response(),
                        "s-deleted-70" => Json(json!({
                            "subsonic-response": {
                                "status": "failed",
                                "error": { "code": 70, "message": "song not found" }
                            }
                        }))
                        .into_response(),
                        "s-deleted-404" => (StatusCode::NOT_FOUND, "missing").into_response(),
                        _ => (StatusCode::INTERNAL_SERVER_ERROR, "transient boom").into_response(),
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = TempDir::new().unwrap();
        let pool = db::open_pool(Path::new(":memory:")).await.unwrap();
        let now = db::now_unix();
        db::set_cursor(&pool, CURSOR_LAST_FULL_SYNC, &now.to_string())
            .await
            .unwrap();
        db::set_cursor(&pool, CURSOR_LAST_FULL_RECONCILE, &now.to_string())
            .await
            .unwrap();
        db::upsert_artist(
            &pool,
            &LocalArtist {
                id: "ar1".into(),
                name: "Artist One".into(),
                album_count: 1,
                cover_art_id: None,
                starred: false,
                musicbrainz_id: None,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        db::upsert_album(
            &pool,
            &LocalAlbum {
                id: "al1".into(),
                name: "Album One".into(),
                artist_id: Some("ar1".into()),
                artist_name: "Artist One".into(),
                year: Some(2025),
                genre: None,
                song_count: (RATING_SYNC_PAGE_SIZE + 4) as i64,
                duration_secs: 100_000,
                cover_art_id: None,
                starred: false,
                created_at: Some("2026-01-01T00:00:00Z".into()),
                updated_at: now,
            },
        )
        .await
        .unwrap();

        for (id, title) in [
            ("s-shifted", "Shifted Old Title"),
            ("s-deleted-70", "Deleted Code 70"),
            ("s-deleted-404", "Deleted HTTP 404"),
            ("s-transient-500", "Transient Error"),
        ] {
            db::upsert_track(
                &pool,
                &LocalTrack {
                    id: id.into(),
                    title: title.into(),
                    artist_id: Some("ar1".into()),
                    artist_name: "Artist One".into(),
                    album_id: Some("al1".into()),
                    album_name: "Album One".into(),
                    track_number: Some(501),
                    disc_number: Some(1),
                    duration_secs: 200,
                    year: Some(2025),
                    genre: None,
                    bit_rate: None,
                    suffix: Some("flac".into()),
                    content_type: None,
                    size_bytes: None,
                    cover_art_id: None,
                    path: None,
                    starred: false,
                    starred_at: None,
                    user_rating: 0,
                    play_count: 0,
                    last_played_at: None,
                    musicbrainz_id: None,
                    is_discovery: false,
                    created_at: None,
                    rg_track_gain: None,
                    rg_album_gain: None,
                    rg_track_peak: None,
                    rg_album_peak: None,
                    updated_at: now,
                },
                false,
            )
            .await
            .unwrap();
        }

        let http = crate::test_http_client();
        let auth = Arc::new(RwLock::new(None));
        let navi = Arc::new(RwLock::new(Some(NavidromeCredentials {
            base_url: format!("http://{addr}"),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "tok".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })));
        let cache = CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let engine = SyncEngine::new(pool.clone(), http.clone(), http, None, auth, navi, cache);

        let delta = engine.sync(false).await.unwrap();
        assert!(!delta.full_sync);
        assert!(delta.warnings.is_empty(), "warnings: {:?}", delta.warnings);

        // Live shifted track survived AND was refreshed from `getSong`.
        let shifted = db::get_track(&pool, "s-shifted")
            .await
            .unwrap()
            .expect("live shifted track must not be pruned");
        assert_eq!(shifted.title, "Shifted But Alive");
        assert_eq!(shifted.duration_secs, 215);

        // Confirmed deleted tracks (Subsonic code 70 & HTTP 404) WERE pruned.
        assert!(db::get_track(&pool, "s-deleted-70").await.unwrap().is_none());
        assert!(db::get_track(&pool, "s-deleted-404").await.unwrap().is_none());

        // Ambiguous transient error (HTTP 500) kept track safely without destructive deletion.
        assert!(
            db::get_track(&pool, "s-transient-500")
                .await
                .unwrap()
                .is_some(),
            "transient getSong error must not destructively prune track"
        );

        server.abort();
    }

    /// What an album request gets once the server has answered `answers` of them.
    #[derive(Clone, Copy, PartialEq)]
    enum Then {
        Silence,
        NoConnection,
    }

    struct AlbumServer {
        silent_album: &'static str,
        answers: usize,
        then: Then,
        asked: std::sync::atomic::AtomicUsize,
        gone: tokio::sync::Notify,
    }

    const LISTED_ALBUMS: usize = 300;

    async fn answer(
        axum::extract::State(server): axum::extract::State<std::sync::Arc<AlbumServer>>,
        uri: axum::http::Uri,
        axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
    ) -> impl axum::response::IntoResponse {
        use serde_json::json;
        let song = |album: &str| {
            json!({ "id": format!("song-{album}"), "title": "Song", "artist": "Artist",
                "album": album, "albumId": album, "duration": 10 })
        };
        let (key, body) = if uri.path().ends_with("getAlbum") {
            let id = q["id"].as_str();
            let asked = server.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if asked >= server.answers && server.then == Then::NoConnection {
                server.gone.notify_one();
            } else if asked >= server.answers || id == server.silent_album {
                std::future::pending::<()>().await;
            }
            let album = json!({ "id": id, "name": id, "artist": "Artist", "songCount": 1,
                "duration": 10, "song": [song(id)] });
            ("album", album)
        } else {
            let songs: Vec<_> = (0..LISTED_ALBUMS).map(|n| song(&format!("al{n}"))).collect();
            ("searchResult3", json!({ "song": songs }))
        };
        // A kept connection would outlive the server.
        (
            [(axum::http::header::CONNECTION, "close")],
            axum::Json(json!({ "subsonic-response": { "status": "ok", key: body } })),
        )
    }

    /// A start sync that finds 300 new albums and one deleted song. Returns the number of album
    /// requests, saved albums and albums still listed, and whether the deleted song is still there.
    async fn sync_new_albums(server: AlbumServer) -> (usize, i64, i64, bool) {
        use std::collections::{HashMap, HashSet};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        use tokio::sync::RwLock;

        use crate::models::{CachePolicy, NavidromeCredentials};

        let server = Arc::new(server);
        let app = axum::Router::new()
            .fallback(answer)
            .with_state(server.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let serving = server.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = axum::serve(listener, app) => {}
                _ = serving.gone.notified() => {}
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let pool = crate::db::open_pool(std::path::Path::new(":memory:")).await.unwrap();
        let http = crate::api_http_client_builder()
            .read_timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        let creds = NavidromeCredentials {
            base_url: format!("http://{addr}"),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "tok".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        };
        let subsonic = crate::subsonic::SubsonicClient::new(http.clone(), creds.clone());
        let navi = Arc::new(RwLock::new(Some(creds)));
        let cache = crate::cache::CacheManager::new(
            pool.clone(),
            http.clone(),
            tmp.path().join("cache"),
            tmp.path().join("art"),
            CachePolicy::default(),
            navi.clone(),
        );
        let auth = Arc::new(RwLock::new(None));
        let engine =
            super::SyncEngine::new(pool.clone(), http.clone(), http, None, auth, navi, cache);
        sqlx::raw_sql(
            "INSERT INTO tracks (id, title, artist_name, album_name, updated_at)
             VALUES ('deleted', 'Song', 'Artist', 'Album', 0)",
        )
        .execute(&pool)
        .await
        .unwrap();

        let none = HashSet::new();
        let never = AtomicBool::new(false);
        let outcome = engine
            .reconcile_delta_songs(&subsonic, 1, &never, &none, &none, &none, &mut HashMap::new())
            .await
            .unwrap();
        assert!(outcome.album_error.is_some(), "the failure is not reported");

        let (saved, listed, deleted): (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM albums), (SELECT COUNT(*) FROM sync_cursor),
                    (SELECT COUNT(*) FROM tracks WHERE id = 'deleted')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        (server.asked.load(Ordering::SeqCst), saved, listed, deleted == 1)
    }

    #[test]
    fn a_logged_error_names_no_address_and_no_song() {
        use super::error_kind;
        use crate::error::CoreError;

        let body = "Song at http://192.0.2.1".to_string();
        let http = CoreError::ServerHttp { status: 502, body: body.clone() };
        assert_eq!(error_kind(&http), "HTTP 502");
        let subsonic = CoreError::Subsonic { code: 40, message: body.clone() };
        assert_eq!(error_kind(&subsonic), "Subsonic code 40");
        assert_eq!(error_kind(&CoreError::Offline(body)), "no usable answer");
    }

    #[tokio::test]
    async fn an_album_that_never_answers_holds_up_no_other_album() {
        let result = sync_new_albums(AlbumServer {
            silent_album: "al0",
            answers: usize::MAX,
            then: Then::Silence,
            asked: Default::default(),
            gone: Default::default(),
        })
        .await;
        assert_eq!(result, (LISTED_ALBUMS, LISTED_ALBUMS as i64 - 1, 1, false));
    }

    #[tokio::test]
    async fn a_server_that_disappears_is_not_asked_for_every_album() {
        for then in [Then::Silence, Then::NoConnection] {
            let (asked, saved, listed, deleted_song_stays) = sync_new_albums(AlbumServer {
                silent_album: "",
                answers: 50,
                then,
                asked: Default::default(),
                gone: Default::default(),
            })
            .await;
            assert!((50..60).contains(&asked), "asked {asked} times");
            assert!((50..60).contains(&saved), "saved {saved}");
            assert_eq!(saved + listed, LISTED_ALBUMS as i64);
            assert!(deleted_song_stays, "the sync went on without a server");
        }
    }
}
