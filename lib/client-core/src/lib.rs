mod accounts;
mod audio_storage;
pub mod auto_browse;
pub mod cache;
pub mod catalog;
mod catalog_covers;
mod clips;
mod collections;
pub mod connect;
pub mod db;
mod deletions;
mod diagnosis;
mod discovery_play;
pub mod endless;
pub mod error;
pub mod ffi;
mod ffi_moves;
mod hearts;
mod history;
mod insights;
mod library_imports;
pub mod locale;
mod member_remote;
mod mixes;
mod ratings;
mod refusals;
pub mod resume;
pub mod models;
pub mod notifications;
mod one_star;
pub mod outbox;
pub mod playlist_import;
mod playlist_imports;
pub mod search;
pub mod share;
pub mod source_pick;
pub mod sources;
pub mod subsonic;
pub mod sync;
pub mod transfers;

pub use crate::endless::{EndlessEngine, EndlessSettings, EndlessState, EndlessSync};
pub use crate::ffi::FfiDiscoveryHistory as DiscoveryHistory;
pub use crate::ffi::FfiDiscoveryPlay as DiscoveryPlay;
pub use crate::ffi::FfiLibraryPreferences as LibraryPreferences;
pub use crate::accounts::OpenedLibrary;
pub use crate::catalog_covers::CatalogCover;
pub use crate::deletions::{DeletionRefusal, RefusedDeletion};
pub use crate::hearts::{HeartRefusal, RefusedHeart};
pub use crate::library_imports::{LibraryImportsClient, Refused as ImportRequestRefused};
pub use crate::mixes::{
    FfiDiscoveryMix as DiscoveryMix, FfiDiscoveryMixSettings as DiscoveryMixSettings,
};
pub use crate::models::ActiveDiscoveryPlay;
pub use crate::notifications::NotificationsClient;
pub use crate::playlist_import::PlaylistImportClient;
pub use crate::playlist_imports::PlaylistImportsClient;
pub use crate::ratings::{RatingRefusal, RefusedRating};
pub use crate::share::{
    ShareClient, ShareDirection, ShareHistoryEntry, ShareHistoryPage, ShareRecipient,
    ShareTargetCheck, ShareTrackEntry, ShareTracksRequest, ShareTracksResponse,
};
pub use crate::transfers::{
    error_details, FollowedRequest, TransferEvent, TransferItem, TransferSnapshot, TransferState,
    TransfersClient,
};
pub use shared::endless::{EndlessFeel, EndlessRequest, EndlessResponse, EndlessTrack};
pub use shared::transfers::ListedSongs;

uniffi::setup_scaffolding!();

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use shared::handoff::{CreatePairingResponse, PairingStatusResponse};
use shared::metadata::CatalogProvider;
use shared::waiting::FoundSources;
use sqlx::SqlitePool;
use tokio::sync::RwLock;

use crate::auto_browse::AutoBrowseEngine;
use crate::cache::CacheManager;
use crate::connect::{ConnectClient, ConnectState};
use crate::error::{CoreError, CoreResult};
use crate::locale::{
    normalize_preference_input, LocaleState, CURSOR_UI_LOCALE, CURSOR_UI_LOCALE_DIRTY,
};
use crate::models::{
    AudioQualityProfile, AutoBrowseNode, CachePolicy, CacheStats, ClientBootstrapDto, ClientConfig,
    ConnectCommandDto, DrainReport, LibraryStats, LocalAlbum, LocalArtist, LocalDiscoveryTrack,
    LocalPlaylist, LocalTrack, NavidromeCredentials, OfflineTrackEntry, OutboxMutation, OutboxRow,
    OutboxSummary, PersistedPlaybackSession, PinRecord, PinTarget, PlaybackSnapshotDto,
    PlaybackSource, RefusedDecision, RemoteAlbumDetail, RemoteArtistDetail, RemoteCatalogAlbum,
    RemoteCatalogResults, SearchResults, SoulbeetAuth, SyncReport, TrackListQuery, TrackPage,
    VoiceMatchResult,
};
use crate::outbox::MutationOutbox;
use crate::search::SearchEngine;
use crate::sources::SourcesClient;
use crate::sync::SyncEngine;

/// Unified offline-first Soulbeet client engine shared across Desktop and Android (via UniFFI).
pub struct SoulbeetCore {
    pool: SqlitePool,
    subsonic_http: Client,
    runtime: tokio::runtime::Handle,
    config: ClientConfig,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    navidrome: Arc<RwLock<Option<NavidromeCredentials>>>,
    offline_only: Arc<AtomicBool>,
    locale: Arc<LocaleState>,
    sync: SyncEngine,
    cache: CacheManager,
    outbox: MutationOutbox,
    discovery_play_lock: tokio::sync::Mutex<()>,
    resume_lock: tokio::sync::Mutex<()>,
    resume_sync: tokio::sync::Mutex<()>,
    mix_settings: tokio::sync::Mutex<Option<mixes::ConfirmedSettings>>,
    search: SearchEngine,
    share: ShareClient,
    sources: SourcesClient,
    playlist_import: PlaylistImportClient,
    notifications: NotificationsClient,
    endless: EndlessEngine,
    auto_browse: AutoBrowseEngine,
    connect: Arc<ConnectClient>,
    transfers: Arc<TransfersClient>,
    library_imports: LibraryImportsClient,
    playlist_imports: PlaylistImportsClient,
}

pub(crate) fn normalize_base_url(url: Option<String>) -> Option<String> {
    url.as_deref()
        .map(str::trim)
        .map(|s| s.trim_end_matches('/'))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

// Desktop also links ring via Dioxus. Select one provider for reqwest and WebSockets.
fn ensure_tls_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}

/// Shared native API client. Never replay a session or request body through a redirect.
pub fn api_http_client_builder() -> reqwest::ClientBuilder {
    ensure_tls_provider();
    Client::builder()
        .use_rustls_tls()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .referer(false)
        .redirect(reqwest::redirect::Policy::none())
}

#[cfg(test)]
fn test_http_client() -> Client {
    api_http_client_builder().build().unwrap()
}

impl SoulbeetCore {
    pub async fn init(config: ClientConfig) -> CoreResult<Self> {
        let pool = db::open_pool(&config.db_path).await?;
        Self::with_pool(config, pool).await
    }

    async fn with_pool(mut config: ClientConfig, pool: SqlitePool) -> CoreResult<Self> {
        outbox::end_earlier_deletions(&pool, &config.db_path).await?;
        config.soulbeet_base_url = normalize_base_url(config.soulbeet_base_url);
        let runtime = tokio::runtime::Handle::current();
        sync::settle_playlists(&pool).await?;
        let locale = Arc::new(LocaleState::load_from_db(&pool).await?);
        let http = api_http_client_builder().build()?;
        let subsonic_http =
            crate::subsonic::build_http_client(config.soulbeet_base_url.as_deref())?;

        let soulbeet_auth = Arc::new(RwLock::new(config.soulbeet_auth.clone()));
        let mut initial_navidrome = config.navidrome.clone();
        if let Some(ref mut creds) = initial_navidrome {
            creds.resolve_against_server(config.soulbeet_base_url.as_deref());
        }
        let navidrome = Arc::new(RwLock::new(initial_navidrome));
        let offline_only = Arc::new(AtomicBool::new(config.offline_only));
        let cache = CacheManager::new(
            pool.clone(),
            subsonic_http.clone(),
            config.cache_dir.clone(),
            config.cover_art_dir.clone(),
            config.cache_policy.clone(),
            navidrome.clone(),
        )
        .with_offline_only(offline_only.clone())
        .with_soulbeet_session(soulbeet_auth.clone(), config.soulbeet_base_url.clone());
        cache.reconcile_legacy_pin_origins(config.platform).await?;
        cache.sweep_orphaned_parts().await;
        let sync = SyncEngine::new(
            pool.clone(),
            http.clone(),
            subsonic_http.clone(),
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
            navidrome.clone(),
            cache.clone(),
        )
        .with_locale_state(locale.clone());
        sync.history
            .restore(
                &pool,
                config.soulbeet_base_url.as_deref(),
                config.soulbeet_auth.as_ref(),
            )
            .await?;
        let outbox = MutationOutbox::new(
            pool.clone(),
            http.clone(),
            subsonic_http.clone(),
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
            navidrome.clone(),
        )
        .with_cache(cache.clone())
        .with_session(sync.clone(), offline_only.clone());
        let search = SearchEngine::new(
            pool.clone(),
            http.clone(),
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
        )
        .with_audio_storage(cache.audio_storage.clone());
        let share = ShareClient::new(
            http.clone(),
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
        )?;
        let playlist_import =
            PlaylistImportClient::new(config.soulbeet_base_url.clone(), soulbeet_auth.clone())?;
        let notifications = NotificationsClient::new(
            http.clone(),
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
        );
        let endless = EndlessEngine::new(
            pool.clone(),
            http.clone(),
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
        )
        .with_offline_only(offline_only.clone())
        .with_audio_storage(cache.audio_storage.clone())
        .with_locale_state(locale.clone());
        let transfers = Arc::new(
            TransfersClient::new(
                http.clone(),
                config.soulbeet_base_url.clone(),
                soulbeet_auth.clone(),
            )
            .with_one_star(sync.one_star.clone())
            .with_history(pool.clone(), sync.history.clone()),
        );
        let sources = transfers.sources();
        let playlist_imports = PlaylistImportsClient::new(
            http.clone(),
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
        );
        let library_imports = LibraryImportsClient::new(
            http,
            config.soulbeet_base_url.clone(),
            soulbeet_auth.clone(),
            runtime.clone(),
        );
        library_imports.follow(&transfers);
        let auto_browse = AutoBrowseEngine::new(pool.clone())
            .with_audio_storage(cache.audio_storage.clone())
            .with_locale_state(locale.clone());
        let connect = Arc::new(ConnectClient::new(
            config.device_id.clone(),
            config.device_name.clone(),
            config.platform,
            soulbeet_auth.clone(),
        ));
        runtime.spawn(outbox.clone().send_when_connected(connect.subscribe_state()));

        Ok(Self {
            pool,
            subsonic_http,
            runtime,
            config,
            soulbeet_auth,
            navidrome,
            offline_only,
            locale,
            sync,
            cache,
            outbox,
            discovery_play_lock: tokio::sync::Mutex::new(()),
            resume_lock: tokio::sync::Mutex::new(()),
            resume_sync: tokio::sync::Mutex::new(()),
            mix_settings: tokio::sync::Mutex::new(None),
            search,
            share,
            sources,
            playlist_import,
            notifications,
            endless,
            auto_browse,
            connect,
            transfers,
            library_imports,
            playlist_imports,
        })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Subsonic reads and media ranges only. Account requests use a separate client.
    pub fn http_client(&self) -> Client {
        self.subsonic_http.clone()
    }

    pub fn sync_engine(&self) -> &SyncEngine {
        &self.sync
    }

    pub fn cache(&self) -> &CacheManager {
        &self.cache
    }

    pub fn outbox(&self) -> &MutationOutbox {
        &self.outbox
    }

    pub fn search_engine(&self) -> &SearchEngine {
        &self.search
    }

    pub fn share_client(&self) -> &ShareClient {
        &self.share
    }

    pub fn playlist_import_client(&self) -> &PlaylistImportClient {
        &self.playlist_import
    }

    pub fn notifications_client(&self) -> &NotificationsClient {
        &self.notifications
    }

    pub fn endless_engine(&self) -> &EndlessEngine {
        &self.endless
    }

    pub fn auto_browse(&self) -> &AutoBrowseEngine {
        &self.auto_browse
    }

    pub fn connect_client(&self) -> &ConnectClient {
        &self.connect
    }

    pub fn transfers_client(&self) -> &TransfersClient {
        &self.transfers
    }

    pub fn library_imports(&self) -> &LibraryImportsClient {
        &self.library_imports
    }

    /// The songs of playlist imports.
    pub fn playlist_imports(&self) -> &PlaylistImportsClient {
        &self.playlist_imports
    }

    pub fn is_offline_only(&self) -> bool {
        self.offline_only.load(Ordering::SeqCst)
    }

    pub fn set_offline_only(&self, offline_only: bool) {
        self.offline_only.store(offline_only, Ordering::SeqCst);
        if offline_only {
            let connect_gen = self.connect.abort_sync();
            let transfers_gen = self.transfers.abort_sync();
            let connect = self.connect.clone();
            let transfers = self.transfers.clone();
            self.runtime.spawn(async move {
                connect.finish_offline_disconnect(connect_gen).await;
                transfers.finish_offline_disconnect(transfers_gen).await;
            });
        }
    }

    pub async fn set_soulbeet_auth(&self, auth: Option<SoulbeetAuth>) {
        if let Err(err) = self.replace_auth(auth).await {
            tracing::warn!("Could not clear Discovery history on session change: {err}");
        }
        self.library_imports.sign_in().await;
    }

    pub async fn set_navidrome_credentials(&self, mut creds: NavidromeCredentials) {
        creds.resolve_against_server(self.config.soulbeet_base_url.as_deref());
        *self.navidrome.write().await = Some(creds);
    }

    /// The account has a music server, so there are songs to ask for.
    pub async fn has_music_server(&self) -> bool {
        self.navidrome.read().await.is_some()
    }

    pub async fn clear_navidrome_credentials(&self) {
        *self.navidrome.write().await = None;
    }

    pub async fn fetch_bootstrap(&self) -> CoreResult<Option<ClientBootstrapDto>> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "bootstrap disabled in offline_only mode".into(),
            ));
        }
        self.sync.fetch_bootstrap().await
    }

    /// Sets or clears coarse weather coordinates (rounded to 0.1 degree) attached to
    /// contextual mix requests.
    pub fn set_weather_coordinates(&self, lat: Option<f64>, lon: Option<f64>) {
        self.sync.set_weather_coordinates(lat, lon);
    }

    // --- Locale Preference & Active Runtime Locale ---

    /// Updates the user's explicit UI locale preference (`None` or `"auto"` reverts to OS/browser
    /// default), persists it to local SQLite, marks `ui_locale_dirty = true`, and attempts a
    /// best-effort `POST /api/settings` when online. Only a matching reply clears the dirty flag.
    pub async fn set_locale_preference(&self, locale: Option<String>) -> CoreResult<()> {
        let normalized = normalize_preference_input(locale.as_deref())?;
        let mut sync = self.locale.sync.lock().await;
        sync.edit += 1;
        sync.unsupported = false;
        self.locale.save_preference(&self.pool, normalized).await?;
        db::set_cursor(&self.pool, CURSOR_UI_LOCALE_DIRTY, "1").await?;
        drop(sync);

        if !self.is_offline_only() {
            let _ = self.sync.flush_dirty_locale().await;
        }
        Ok(())
    }

    /// Clears persisted locale cursors (`CURSOR_UI_LOCALE`, `CURSOR_UI_LOCALE_DIRTY`,
    /// `CURSOR_RESOLVED_LOCALE`) and resets in-memory `LocaleState` back to `(None, Locale::En)`.
    /// Called on sign-out / account disconnect so a prior user's preference never leaks into
    /// a subsequent account signing in on the same device.
    pub async fn clear_locale_state(&self) -> CoreResult<()> {
        let mut sync = self.locale.sync.lock().await;
        sync.edit += 1;
        sync.unsupported = false;
        sync.bootstrap_missing = false;
        self.locale.set_preference_in_memory(None);
        let active_gen = self.locale.set_active_in_memory(soulbeet_i18n::Locale::En);
        db::delete_cursor(&self.pool, CURSOR_UI_LOCALE).await?;
        db::delete_cursor(&self.pool, CURSOR_UI_LOCALE_DIRTY).await?;
        self.locale
            .clear_resolved_if_current(&self.pool, active_gen)
            .await?;
        Ok(())
    }

    /// Adopts an authoritative server-provided locale preference (`None` = System/Auto) into
    /// local SQLite and in-memory `LocaleState`, clearing `CURSOR_UI_LOCALE_DIRTY` without sending
    /// a redundant `POST /api/settings`.
    pub async fn adopt_server_locale(&self, locale: Option<&str>) -> CoreResult<()> {
        let adopted = locale.and_then(|raw| normalize_preference_input(Some(raw)).ok().flatten());
        let mut sync = self.locale.sync.lock().await;
        sync.edit += 1;
        sync.unsupported = false;
        self.locale.save_preference(&self.pool, adopted).await?;
        db::set_cursor(&self.pool, CURSOR_UI_LOCALE_DIRTY, "0").await?;
        Ok(())
    }

    /// Returns the persisted explicit UI locale preference (`None` = System/Auto).
    pub fn get_locale_preference(&self) -> Option<String> {
        self.locale.preference()
    }

    /// Sets the effective runtime locale (e.g. from OS/Android configuration or resolved preference)
    /// used by `auto_browse` and `endless`, persisting it to `CURSOR_RESOLVED_LOCALE`.
    pub fn set_active_locale(&self, bcp47: String) {
        let resolved =
            soulbeet_i18n::Locale::from_bcp47(&bcp47).unwrap_or(soulbeet_i18n::Locale::En);
        let gen = self.locale.set_active_in_memory(resolved);
        let pool = self.pool.clone();
        let locale_state = self.locale.clone();
        self.runtime.spawn(async move {
            let _ = locale_state
                .persist_resolved_if_current(&pool, resolved, gen)
                .await;
        });
    }

    /// Returns the effective runtime locale BCP-47 tag (e.g. `"en"`, `"fr"`, `"de"`, `"es"`, `"ru"`).
    pub fn get_active_locale(&self) -> String {
        self.locale.active_bcp47()
    }

    /// Returns the typed effective runtime [`soulbeet_i18n::Locale`].
    pub fn active_locale(&self) -> soulbeet_i18n::Locale {
        self.locale.active()
    }

    /// Fetches live contextual mix summaries (including any active preparation status) from
    /// Soulbeet (`GET /api/discovery/contextual-mixes`). Refused if `offline_only == true`.
    pub async fn fetch_contextual_mixes(
        &self,
    ) -> CoreResult<Vec<shared::recommendation::ContextualMixSummary>> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "contextual mixes fetch disabled in offline_only mode".into(),
            ));
        }
        self.sync.fetch_contextual_mixes().await
    }

    /// Refreshes contextual mixes when stale (based on `CURSOR_MIXES_VALID_UNTIL_MS`) or when
    /// `force` is `true`. Returns `Ok(false)` immediately in `offline_only` mode or when fresh.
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
        if self.is_offline_only() {
            return Ok(false);
        }
        self.sync
            .sync_contextual_mixes_if_stale_cancellable(force, cancelled)
            .await
    }

    /// Runs sync against Soulbeet + Navidrome (refused if `offline_only == true`).
    pub async fn sync_now(&self, force_full: bool) -> CoreResult<SyncReport> {
        if self.is_offline_only() {
            return Err(CoreError::Offline("sync disabled in offline_only mode".into()));
        }
        let never = AtomicBool::new(false);
        self.sync_now_cancellable(force_full, &never).await
    }

    pub async fn sync_now_cancellable(
        &self,
        force_full: bool,
        cancelled: &AtomicBool,
    ) -> CoreResult<SyncReport> {
        if self.is_offline_only() {
            return Err(CoreError::Offline("sync disabled in offline_only mode".into()));
        }
        let report = self.sync.sync_cancellable(force_full, cancelled).await?;
        self.outbox.server_is_back(cancelled).await?;
        Ok(report)
    }

    /// Fetches a single song (and its parent album when available) from Navidrome and persists
    /// it into local SQLite without waiting for a full or delta library sync.
    pub async fn sync_song_by_id(&self, song_id: &str) -> CoreResult<Option<LocalTrack>> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "sync_song_by_id disabled in offline_only mode".into(),
            ));
        }
        self.sync.sync_song_by_id(song_id).await
    }

    // --- Local Library Queries (Zero Network) ---

    pub async fn get_track(&self, track_id: &str) -> CoreResult<Option<LocalTrack>> {
        db::get_track(&self.pool, track_id).await
    }

    pub async fn get_tracks_by_ids(&self, ids: &[String]) -> CoreResult<Vec<LocalTrack>> {
        db::get_tracks_by_ids(&self.pool, ids).await
    }

    pub async fn get_album(&self, album_id: &str) -> CoreResult<Option<LocalAlbum>> {
        db::get_album(&self.pool, album_id).await
    }

    pub async fn get_artist(&self, artist_id: &str) -> CoreResult<Option<LocalArtist>> {
        db::get_artist(&self.pool, artist_id).await
    }

    pub async fn list_artists(&self) -> CoreResult<Vec<LocalArtist>> {
        db::list_artists(&self.pool).await
    }

    pub async fn list_albums(&self, artist_id: Option<&str>) -> CoreResult<Vec<LocalAlbum>> {
        db::list_albums(&self.pool, artist_id).await
    }

    pub async fn list_tracks_by_album(&self, album_id: &str) -> CoreResult<Vec<LocalTrack>> {
        db::list_tracks_by_album(&self.pool, album_id).await
    }

    pub async fn list_tracks(&self, query: &TrackListQuery) -> CoreResult<TrackPage> {
        db::list_tracks_with_storage(&self.pool, query, &self.cache.audio_storage).await
    }

    pub async fn list_tracks_by_playlist(&self, playlist_id: &str) -> CoreResult<Vec<LocalTrack>> {
        db::list_tracks_for_playlist(&self.pool, playlist_id).await
    }

    /// The Navidrome name of the listener whose playlists are stored, also while offline.
    pub async fn listener(&self) -> CoreResult<Option<String>> {
        sync::last_listener(&self.pool).await
    }

    pub async fn list_playlists(&self) -> CoreResult<Vec<LocalPlaylist>> {
        db::list_playlists(&self.pool).await
    }

    /// Returns the earliest Unix timestamp (ms) at which locally mirrored SQLite `mix:*`
    /// contextual mixes become stale (persisted during `SyncEngine::sync_contextual_mixes`).
    pub async fn mixes_valid_until_unix_ms(&self) -> CoreResult<Option<i64>> {
        let raw = db::get_cursor(&self.pool, sync::CURSOR_MIXES_VALID_UNTIL_MS).await?;
        Ok(raw.and_then(|s| s.trim().parse::<i64>().ok()))
    }

    /// Removes a user playlist from the local SQLite mirror, including its track memberships
    /// and any playlist offline pin. Rejects empty IDs and synthetic `mix:*` playlists.
    pub async fn delete_playlist_local(&self, playlist_id: &str) -> CoreResult<bool> {
        let (deleted, _) = self.delete_playlist_local_with_pin_status(playlist_id).await?;
        Ok(deleted)
    }

    pub(crate) async fn delete_playlist_local_with_pin_status(
        &self,
        playlist_id: &str,
    ) -> CoreResult<(bool, bool)> {
        let trimmed = playlist_id.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "playlist_id must not be empty".into(),
            ));
        }
        if trimmed
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mix:"))
        {
            return Err(CoreError::InvalidInput(format!(
                "cannot delete synthetic contextual mix playlist '{trimmed}'"
            )));
        }

        let (deleted, pin_removed) = db::delete_playlist_local(&self.pool, trimmed).await?;
        if pin_removed {
            self.cache.reconcile_after_pin_removal().await?;
        }
        Ok((deleted, pin_removed))
    }

    /// Removes a deleted album and its cached tracks/offline pin from the local SQLite mirror.
    pub async fn delete_album_local(&self, album_id: &str) -> CoreResult<bool> {
        let (deleted, _) = self.delete_album_local_with_pin_status(album_id).await?;
        Ok(deleted)
    }

    pub(crate) async fn delete_album_local_with_pin_status(
        &self,
        album_id: &str,
    ) -> CoreResult<(bool, bool)> {
        let trimmed = album_id.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "album_id must not be empty".into(),
            ));
        }
        self.cache.delete_album_local(trimmed).await
    }

    /// Removes specific deleted track IDs from the local SQLite mirror and offline cache.
    pub async fn delete_tracks_local(&self, song_ids: &[String]) -> CoreResult<u64> {
        let (removed, _) = self.delete_tracks_local_with_cache_status(song_ids).await?;
        Ok(removed)
    }

    pub(crate) async fn delete_tracks_local_with_cache_status(
        &self,
        song_ids: &[String],
    ) -> CoreResult<(u64, bool)> {
        self.cache.delete_tracks_local(song_ids).await
    }

    pub async fn list_starred_tracks(&self) -> CoreResult<Vec<LocalTrack>> {
        db::list_starred_tracks(&self.pool).await
    }

    pub async fn list_starred_tracks_filtered(
        &self,
        offline_only: bool,
        limit: Option<i64>,
    ) -> CoreResult<Vec<LocalTrack>> {
        db::list_starred_tracks_filtered(&self.pool, offline_only, limit).await
    }

    pub async fn list_discovery_triage(
        &self,
        pending_only: bool,
    ) -> CoreResult<Vec<LocalDiscoveryTrack>> {
        db::list_discovery_triage(&self.pool, pending_only).await
    }

    /// Lists `discovery_tracks` belonging to the core Discovery Triage queue, excluding seasonal
    /// pack tracks.
    pub async fn list_triage_queue_only(
        &self,
        pending_only: bool,
    ) -> CoreResult<Vec<LocalDiscoveryTrack>> {
        db::list_triage_queue_only(&self.pool, pending_only).await
    }

    pub async fn library_stats(&self) -> CoreResult<LibraryStats> {
        db::library_stats(&self.pool).await
    }

    /// The whole library was fetched at least once, so a list without songs is really empty.
    pub async fn has_synced(&self) -> CoreResult<bool> {
        Ok(db::get_cursor(&self.pool, sync::CURSOR_LAST_FULL_SYNC).await?.is_some())
    }

    /// What the Stats section of Library shows, counted in the local copy.
    pub async fn library_insights(&self) -> CoreResult<shared::navidrome::LibraryStats> {
        insights::library_insights(&self.pool).await
    }

    // --- Playback, Cache & Cover Art ---

    /// Refreshes the credentials on a pinned stream without changing its encoding or byte layout.
    pub async fn playback_session_headers(&self, url: &str) -> Vec<(String, String)> {
        if self.is_offline_only() {
            return Vec::new();
        }
        let Some(creds) = self.navidrome.read().await.clone() else {
            return Vec::new();
        };
        crate::subsonic::SubsonicClient::with_session_auth(
            self.http_client(),
            creds,
            self.soulbeet_auth.clone(),
            self.config.soulbeet_base_url.as_deref(),
        )
        .playback_session_headers(url)
        .await
    }

    pub async fn resolve_playback_source(
        &self,
        track_id: &str,
        profile: &AudioQualityProfile,
    ) -> CoreResult<PlaybackSource> {
        self.resolve_playback_source_with_offline(track_id, profile, false)
            .await
    }

    pub async fn resolve_playback_source_with_offline(
        &self,
        track_id: &str,
        profile: &AudioQualityProfile,
        offline_only: bool,
    ) -> CoreResult<PlaybackSource> {
        self.cache
            .resolve_playback_source(track_id, profile, offline_only || self.is_offline_only())
            .await
    }

    /// The song from the server, for a device that cannot play its saved copy.
    pub async fn resolve_stream_source(
        &self,
        track_id: &str,
        profile: &AudioQualityProfile,
    ) -> CoreResult<PlaybackSource> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(format!("track {track_id} needs the server")));
        }
        self.cache.stream_source(track_id, profile).await
    }

    pub async fn download_track(
        &self,
        track_id: &str,
        profile: &AudioQualityProfile,
        pinned: bool,
        pin_source: Option<&str>,
    ) -> CoreResult<OfflineTrackEntry> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "downloads disabled in offline_only mode".into(),
            ));
        }
        self.cache
            .download_track(track_id, profile, pinned, pin_source)
            .await
    }

    pub async fn download_track_cancellable(
        &self,
        track_id: &str,
        profile: &AudioQualityProfile,
        pinned: bool,
        pin_source: Option<&str>,
        cancelled: &AtomicBool,
    ) -> CoreResult<OfflineTrackEntry> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "downloads disabled in offline_only mode".into(),
            ));
        }
        self.cache
            .download_track_cancellable(track_id, profile, pinned, pin_source, cancelled)
            .await
    }

    pub async fn prefetch_queue(
        &self,
        queue_track_ids: &[String],
        current_index: usize,
        profile: &AudioQualityProfile,
        is_wifi: bool,
    ) -> CoreResult<Vec<String>> {
        if self.is_offline_only() {
            return Ok(Vec::new());
        }
        self.cache
            .prefetch_queue(queue_track_ids, current_index, profile, is_wifi)
            .await
    }

    pub async fn prefetch_queue_cancellable(
        &self,
        queue_track_ids: &[String],
        current_index: usize,
        profile: &AudioQualityProfile,
        is_wifi: bool,
        cancelled: &AtomicBool,
    ) -> CoreResult<Vec<String>> {
        if self.is_offline_only() {
            return Ok(Vec::new());
        }
        self.cache
            .prefetch_queue_cancellable(queue_track_ids, current_index, profile, is_wifi, cancelled)
            .await
    }

    pub async fn run_auto_cache_rules(
        &self,
        profile: &AudioQualityProfile,
        is_wifi: bool,
    ) -> CoreResult<Vec<String>> {
        if self.is_offline_only() {
            return Ok(Vec::new());
        }
        self.cache.run_auto_cache_rules(profile, is_wifi).await
    }

    pub async fn run_auto_cache_rules_cancellable(
        &self,
        profile: &AudioQualityProfile,
        is_wifi: bool,
        cancelled: &AtomicBool,
    ) -> CoreResult<Vec<String>> {
        if self.is_offline_only() {
            return Ok(Vec::new());
        }
        self.cache
            .run_auto_cache_rules_cancellable(profile, is_wifi, cancelled)
            .await
    }

    pub async fn pin(&self, target: &PinTarget) -> CoreResult<Vec<String>> {
        self.cache.pin(target).await
    }

    pub async fn unpin(&self, target: &PinTarget) -> CoreResult<usize> {
        self.cache.unpin(target).await
    }

    pub async fn list_pinned_targets(&self) -> CoreResult<Vec<PinRecord>> {
        self.cache.list_pinned_targets().await
    }

    pub async fn list_offline_tracks(&self) -> CoreResult<Vec<OfflineTrackEntry>> {
        self.cache.list_offline_tracks().await
    }

    pub async fn cache_policy(&self) -> CachePolicy {
        self.cache.policy().await
    }

    pub async fn set_cache_policy(&self, policy: CachePolicy) -> CoreResult<()> {
        self.cache.set_policy(policy).await
    }

    pub async fn enforce_cache_budget(&self) -> CoreResult<usize> {
        self.cache.enforce_budget().await
    }

    pub async fn cache_stats(&self) -> CoreResult<CacheStats> {
        self.cache.stats().await
    }

    /// Pure local cover-art path lookup with zero network I/O (safe for Android Auto `ContentProvider`).
    pub async fn cover_art_local_path(&self, cover_art_id: &str) -> CoreResult<Option<PathBuf>> {
        self.cache.cover_art_local_path(cover_art_id).await
    }

    pub async fn get_or_fetch_cover_art(
        &self,
        cover_art_id: &str,
        size: Option<u32>,
    ) -> CoreResult<PathBuf> {
        self.cache
            .get_or_fetch_cover_art(cover_art_id, size, self.is_offline_only())
            .await
    }

    pub async fn get_or_fetch_cover_art_with_status(
        &self,
        cover_art_id: &str,
        size: Option<u32>,
    ) -> CoreResult<(PathBuf, bool)> {
        self.cache
            .get_or_fetch_cover_art_with_status(cover_art_id, size, self.is_offline_only())
            .await
    }

    pub async fn warm_cover_art_cache(
        &self,
        max_items: usize,
        size: Option<u32>,
    ) -> CoreResult<usize> {
        let never = AtomicBool::new(false);
        self.warm_cover_art_cache_cancellable(max_items, size, &never)
            .await
    }

    pub async fn warm_cover_art_cache_cancellable(
        &self,
        max_items: usize,
        size: Option<u32>,
        cancelled: &AtomicBool,
    ) -> CoreResult<usize> {
        self.cache
            .warm_cover_art_cache_cancellable(max_items, size, self.is_offline_only(), cancelled)
            .await
    }

    // --- Mutation Outbox ---

    pub async fn enqueue_mutation(&self, mutation: OutboxMutation) -> CoreResult<i64> {
        self.outbox.enqueue(mutation).await
    }

    /// A rating that waited for Undo. The listener gave it to a song that showed `saw`, and the song
    /// may have another one by now.
    pub async fn enqueue_rating(&self, rating: OutboxMutation, saw: u8) -> CoreResult<i64> {
        self.outbox.enqueue_rating(rating, saw).await
    }

    pub async fn enqueue_mutation_with_key(
        &self,
        mutation: OutboxMutation,
        idempotency_key: String,
    ) -> CoreResult<i64> {
        self.outbox.enqueue_with_key(mutation, idempotency_key).await
    }

    /// Sends a mutation past the outbox. If it fails nothing is kept and nothing changed here.
    pub async fn send_mutation_now(&self, mutation: &OutboxMutation) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline("offline only".into()));
        }
        self.outbox.send_now(mutation).await
    }

    /// Gives up the Drops and deletions that wait when the session ends. Returns their songs.
    pub async fn discard_removals(&self) -> CoreResult<Vec<String>> {
        self.outbox.discard_removals().await
    }

    pub async fn outbox_summary(&self) -> CoreResult<OutboxSummary> {
        self.outbox.summary().await
    }

    pub async fn pending_outbox(&self) -> CoreResult<Vec<OutboxRow>> {
        self.outbox.pending().await
    }

    pub async fn dead_letter_outbox(&self) -> CoreResult<Vec<OutboxRow>> {
        self.outbox.dead_lettered().await
    }

    pub async fn retry_dead_letters(&self) -> CoreResult<usize> {
        self.outbox.retry_dead_letters().await
    }

    pub async fn take_refused_decisions(&self) -> CoreResult<Vec<RefusedDecision>> {
        self.outbox.take_refused_decisions().await
    }

    /// The hearts that went back since the last call, each told once.
    pub async fn take_refused_hearts(&self) -> CoreResult<Vec<RefusedHeart>> {
        hearts::take_refused(&self.pool).await
    }

    /// The songs the server did not delete, each told once. They are in the library again.
    pub async fn take_refused_deletions(&self) -> CoreResult<Vec<RefusedDeletion>> {
        deletions::take_refused(&self.pool).await
    }

    /// The ratings that waited and were not sent, each told once. The songs keep what they have.
    pub async fn take_refused_ratings(&self) -> CoreResult<Vec<RefusedRating>> {
        ratings::take_refused(&self.pool).await
    }

    /// Takes a song out of the favorites here and tells the server once Undo is over, see
    /// [`Self::send_heart`]. Undo is a press that puts the heart on again.
    pub async fn take_heart_off_with_undo(&self, song_id: &str) -> CoreResult<()> {
        self.outbox.enqueue_with_undo(song_id).await
    }

    /// Undo is over: the heart goes out with the next [`Self::drain_outbox`].
    pub async fn send_heart(&self, song_id: &str) -> CoreResult<()> {
        hearts::release(&self.pool, song_id).await
    }

    /// Whether the heart of a song is newer here than what a message of the server says about it.
    pub async fn is_heart_ahead(&self, song_id: &str) -> CoreResult<bool> {
        hearts::is_ahead(&self.pool, song_id).await
    }

    /// Sends what waited for the server without its pause.
    pub async fn send_waiting(&self) -> CoreResult<DrainReport> {
        self.outbox.server_is_back(&AtomicBool::new(false)).await?;
        self.outbox.drain().await
    }

    pub async fn drain_outbox(&self) -> CoreResult<DrainReport> {
        self.outbox.drain().await
    }

    /// Tries everything once more before the session ends, whenever its next turn would have been.
    pub async fn drain_outbox_last(&self, cancelled: &AtomicBool) -> CoreResult<DrainReport> {
        self.outbox.drain_last(cancelled).await
    }

    pub async fn drain_outbox_cancellable(
        &self,
        cancelled: &AtomicBool,
    ) -> CoreResult<DrainReport> {
        self.outbox.drain_cancellable(cancelled).await
    }

    // --- Unified Search & Android Auto ---

    pub async fn search(&self, query: &str, limit: usize) -> CoreResult<SearchResults> {
        self.search
            .search(query, limit, self.is_offline_only())
            .await
    }

    pub async fn search_local(&self, query: &str, limit: usize) -> CoreResult<SearchResults> {
        self.search
            .search_local(query, limit, self.is_offline_only())
            .await
    }

    pub async fn search_remote(
        &self,
        query: &str,
        provider: Option<&str>,
        limit: usize,
        seen: Option<u32>,
    ) -> CoreResult<RemoteCatalogResults> {
        let parsed_provider = parse_catalog_provider(provider)?;
        let offline_only = self.is_offline_only();
        self.search
            .search_remote(query, parsed_provider, limit, offline_only, seen)
            .await
    }

    pub async fn get_remote_album(&self, album_id: &str) -> CoreResult<RemoteAlbumDetail> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "remote album detail disabled in offline_only mode".into(),
            ));
        }
        self.search.get_remote_album(album_id).await
    }

    pub async fn get_remote_artist(
        &self,
        artist_id: &str,
        name: Option<&str>,
        seen: u32,
    ) -> CoreResult<Option<RemoteArtistDetail>> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "remote artist detail disabled in offline_only mode".into(),
            ));
        }
        self.search.get_remote_artist(artist_id, name, seen).await
    }

    pub async fn download_remote_album(&self, album: &RemoteCatalogAlbum) -> CoreResult<String> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "remote album download disabled in offline_only mode".into(),
            ));
        }
        let batch = self.search.download_remote_album(album).await?;
        self.transfers.refresh_waiting();
        Ok(batch)
    }

    pub fn sources(&self) -> CoreResult<&SourcesClient> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "sources are not searched in offline_only mode".into(),
            ));
        }
        Ok(&self.sources)
    }

    pub fn auto_root_tabs(&self) -> Vec<AutoBrowseNode> {
        self.auto_browse.root_tabs()
    }

    pub async fn auto_children(&self, parent_id: &str) -> CoreResult<Vec<AutoBrowseNode>> {
        self.auto_browse
            .children(parent_id, self.is_offline_only())
            .await
    }

    pub async fn auto_children_with_offline(
        &self,
        parent_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        self.auto_browse
            .children(parent_id, offline_only || self.is_offline_only())
            .await
    }

    pub async fn voice_search(&self, query: &str) -> CoreResult<Option<VoiceMatchResult>> {
        self.voice_search_with_offline(query, false).await
    }

    /// The head unit may request downloaded music without changing the app-wide preference.
    pub async fn voice_search_with_offline(
        &self,
        query: &str,
        offline_only: bool,
    ) -> CoreResult<Option<VoiceMatchResult>> {
        self.auto_browse
            .voice_search(query, offline_only || self.is_offline_only())
            .await
    }

    pub async fn save_playback_session(
        &self,
        session: &PersistedPlaybackSession,
    ) -> CoreResult<()> {
        let Some(play) = session.active_play.as_ref().filter(|p| p.generation.is_some()) else {
            return self.auto_browse.save_resumption_session(session).await;
        };
        // A delayed checkpoint must not restore permission after sign-out or revocation.
        let _auth = self.soulbeet_auth.read().await;
        if self.discovery_history_sync().is_some_and(|policy| {
            policy.enabled
                && Some(policy.generation) == play.generation
                && policy.server == play.expected_server
                && policy.user_id == play.expected_user_id
        }) {
            return self.auto_browse.save_resumption_session(session).await;
        }
        let mut revoked = session.clone();
        if let Some(play) = &mut revoked.active_play {
            play.generation = None;
        }
        self.auto_browse.save_resumption_session(&revoked).await
    }

    pub async fn load_playback_session(&self) -> CoreResult<Option<PersistedPlaybackSession>> {
        self.auto_browse.load_resumption_session().await
    }

    // --- Multi-Device Connect WS ---

    pub async fn connect_ws(&self, heartbeat_interval: Duration) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "connect websocket disabled in offline_only mode".into(),
            ));
        }
        let base = self
            .config
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        self.connect.connect(base, heartbeat_interval).await
    }

    pub async fn disconnect_ws(&self) {
        self.connect.disconnect().await;
    }

    pub async fn connect_state(&self) -> ConnectState {
        self.connect.state().await
    }

    pub async fn connect_update_state(&self, snapshot: PlaybackSnapshotDto) -> CoreResult<()> {
        self.connect.update_state(snapshot).await
    }

    /// Only confirmed local playback offers member controls. Some(false) omits volume.
    pub async fn connect_update_state_for_member(
        &self,
        snapshot: PlaybackSnapshotDto,
        volume: Option<bool>,
    ) -> CoreResult<()> {
        self.connect.update_state_for_member(snapshot, volume).await
    }

    pub async fn connect_send_command(
        &self,
        target_device_id: String,
        command: ConnectCommandDto,
    ) -> CoreResult<()> {
        self.connect.send_command(target_device_id, command).await
    }

    pub async fn connect_claim_active(&self) -> CoreResult<()> {
        self.connect.claim_active().await
    }

    pub async fn connect_rename_device(&self, name: String) -> CoreResult<()> {
        self.connect.rename_device(name).await
    }

    pub async fn connect_transfer_playback_to(
        &self,
        target_device_id: String,
        snapshot: PlaybackSnapshotDto,
        move_id: Option<String>,
    ) -> CoreResult<()> {
        self.connect
            .transfer_playback_to(target_device_id, snapshot, move_id)
            .await
    }

    // --- Track & Album Sharing ---

    pub async fn list_share_recipients(
        &self,
        song_id: Option<&str>,
        album_id: Option<&str>,
    ) -> CoreResult<Vec<ShareRecipient>> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "share recipients disabled in offline_only mode".into(),
            ));
        }
        self.share.list_share_recipients(song_id, album_id).await
    }

    pub async fn check_share_target(
        &self,
        song_id: Option<&str>,
        album_id: Option<&str>,
    ) -> CoreResult<ShareTargetCheck> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "share target check disabled in offline_only mode".into(),
            ));
        }
        self.share.check_share_target(song_id, album_id).await
    }

    pub async fn share_tracks(
        &self,
        request: &ShareTracksRequest,
    ) -> CoreResult<ShareTracksResponse> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "track sharing disabled in offline_only mode".into(),
            ));
        }
        self.share.share_tracks(request).await
    }

    pub async fn get_share_history(
        &self,
        direction: ShareDirection,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> CoreResult<ShareHistoryPage> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "share history disabled in offline_only mode".into(),
            ));
        }
        self.share.get_share_history(direction, limit, offset).await
    }

    pub async fn get_accept_shares(&self) -> CoreResult<bool> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "share settings disabled in offline_only mode".into(),
            ));
        }
        self.share.get_accept_shares().await
    }

    pub async fn set_accept_shares(&self, accept_shares: bool) -> CoreResult<bool> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "share settings disabled in offline_only mode".into(),
            ));
        }
        self.share.set_accept_shares(accept_shares).await
    }

    // --- User Notifications & Shared Batch Previews ---

    pub async fn list_notifications(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
        unread_only: Option<bool>,
    ) -> CoreResult<shared::notifications::NotificationListPage> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "notifications disabled in offline_only mode".into(),
            ));
        }
        self.notifications
            .list_notifications(limit, offset, unread_only)
            .await
    }

    pub async fn get_unread_notification_count(&self) -> CoreResult<u64> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "notifications disabled in offline_only mode".into(),
            ));
        }
        self.notifications.get_unread_notification_count().await
    }

    pub async fn mark_notifications_read(&self, ids: &[String], all: bool) -> CoreResult<u64> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "notifications disabled in offline_only mode".into(),
            ));
        }
        self.notifications.mark_notifications_read(ids, all).await
    }

    pub async fn mark_all_notifications_read(&self, up_to: Option<&str>) -> CoreResult<u64> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "notifications disabled in offline_only mode".into(),
            ));
        }
        self.notifications.mark_all_notifications_read(up_to).await
    }

    pub async fn dismiss_notifications(&self, ids: &[String], all: bool) -> CoreResult<u64> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "notifications disabled in offline_only mode".into(),
            ));
        }
        self.notifications.dismiss_notifications(ids, all).await
    }

    pub async fn get_share_batch(
        &self,
        batch_id: &str,
        recipient_user_id: Option<&str>,
    ) -> CoreResult<shared::notifications::ShareBatchDetailDto> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "share batch preview disabled in offline_only mode".into(),
            ));
        }
        self.notifications
            .get_share_batch(batch_id, recipient_user_id)
            .await
    }

    // --- Live Server Transfers, Match Picker & Account Password ---

    pub async fn connect_transfers_ws(&self) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "transfers websocket disabled in offline_only mode".into(),
            ));
        }
        self.transfers.connect().await
    }

    /// Asks for the list of transfers now instead of at the end of the pause before the next
    /// attempt. Resolves once that attempt is over, to whether the list is up to date.
    pub async fn retry_transfers_now(&self) -> bool {
        self.transfers.retry_now().await
    }

    /// See [`TransfersClient::follow`].
    pub async fn follow_request(&self, request: FollowedRequest) {
        self.transfers.follow(request).await;
        // Its new try takes the place of one that waits.
        self.transfers.refresh_waiting();
    }

    /// What was found for the song or album of `job_id`, or none when it waits no more.
    pub async fn waiting_sources(&self, job_id: &str) -> CoreResult<Option<FoundSources>> {
        self.sources()?.waiting_sources(job_id).await
    }

    /// Takes it off the list without a download.
    pub async fn dismiss_waiting(&self, job_id: &str) -> CoreResult<()> {
        self.transfers
            .dismiss_waiting(self.sources()?, job_id)
            .await
    }

    pub async fn disconnect_transfers_ws(&self) {
        self.transfers.disconnect().await;
    }

    pub async fn transfer_snapshot(&self) -> TransferSnapshot {
        self.transfers.snapshot().await
    }

    /// The songs on the list, to find those a catalog names.
    pub async fn listed_songs(&self) -> ListedSongs {
        self.transfers.listed_songs().await
    }

    pub async fn stop_downloads(&self, items: &[String]) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "cancel download disabled in offline_only mode".into(),
            ));
        }
        self.transfers.stop_downloads(items).await
    }

    pub async fn check_library(&self, items: &[String]) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "library check disabled in offline_only mode".into(),
            ));
        }
        self.transfers.check_library(items).await
    }

    pub async fn forget_looks(&self) {
        self.transfers.forget_looks().await;
    }

    pub async fn fetch_import_choices(
        &self,
        item: &str,
    ) -> CoreResult<shared::download::MatchChoices> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "match picker disabled in offline_only mode".into(),
            ));
        }
        self.transfers.fetch_import_choices(item).await
    }

    pub async fn job_diagnostics(
        &self,
        job_id: &str,
    ) -> CoreResult<shared::download::JobDiagnostics> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "diagnostics disabled in offline_only mode".into(),
            ));
        }
        self.transfers.job_diagnostics(job_id).await
    }

    pub async fn resolve_import_choice(
        &self,
        item: &str,
        choice: shared::download::ImportChoice,
        job: Option<String>,
    ) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "match picker disabled in offline_only mode".into(),
            ));
        }
        self.transfers
            .resolve_import_choice(item, choice, job)
            .await
    }

    pub async fn clear_transfer_history(&self, items: &[String]) -> u32 {
        self.transfers.clear_history(items).await
    }

    pub async fn dismiss_transfers(&self, items: &[String]) -> u32 {
        self.transfers.dismiss(items).await
    }

    pub async fn preview_discard(&self, item: &str) -> CoreResult<shared::download::DiscardReply> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "discarding downloads disabled in offline_only mode".into(),
            ));
        }
        self.transfers.preview_discard(item).await
    }

    pub async fn discard_downloads(
        &self,
        item: &str,
        scope: &str,
    ) -> CoreResult<shared::download::DiscardReply> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "discarding downloads disabled in offline_only mode".into(),
            ));
        }
        self.transfers.discard_downloads(item, scope).await
    }

    pub async fn change_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> CoreResult<Option<String>> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "password change disabled in offline_only mode".into(),
            ));
        }
        self.transfers
            .change_password(current_password, new_password)
            .await
    }

    fn online_for_pairing(&self) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "linking a device disabled in offline_only mode".into(),
            ));
        }
        Ok(())
    }

    /// Makes a one-time code that signs this listener in on another device.
    pub async fn create_pairing_code(&self) -> CoreResult<CreatePairingResponse> {
        self.online_for_pairing()?;
        self.transfers.create_pairing_code().await
    }

    pub async fn pairing_status(&self, id: &str) -> CoreResult<PairingStatusResponse> {
        self.online_for_pairing()?;
        self.transfers.pairing_status(id).await
    }

    pub async fn revoke_pairing_code(&self, id: &str) -> CoreResult<()> {
        self.online_for_pairing()?;
        self.transfers.revoke_pairing_code(id).await
    }

    // --- Endless Continuation, Radio & Sonic Availability ---

    pub async fn endless_next(&self, req: EndlessRequest) -> CoreResult<EndlessResponse> {
        self.endless_next_with_offline(req, false).await
    }

    /// A downloads-only car queue may share the same core as an online phone.
    /// A request can narrow the playback scope, but never override app-wide offline mode.
    pub async fn endless_next_with_offline(
        &self,
        req: EndlessRequest,
        offline_only: bool,
    ) -> CoreResult<EndlessResponse> {
        self.endless
            .endless_next(req, offline_only || self.is_offline_only())
            .await
    }

    pub async fn start_radio(
        &self,
        seed_song_id: Option<String>,
        seed_artist: Option<String>,
        limit: usize,
    ) -> CoreResult<Vec<EndlessTrack>> {
        self.endless
            .start_radio(seed_song_id, seed_artist, limit, self.is_offline_only())
            .await
    }

    pub async fn sync_endless_settings(
        &self,
        previous: EndlessSettings,
        edit: Option<EndlessSettings>,
        replay: bool,
        use_local: Option<bool>,
    ) -> CoreResult<EndlessState> {
        self.endless
            .sync_endless_settings(previous, edit, replay, use_local, self.is_offline_only())
            .await
    }

    pub async fn is_sonic_available(&self) -> CoreResult<bool> {
        self.endless.is_sonic_available().await
    }
}

fn parse_catalog_provider(provider: Option<&str>) -> CoreResult<Option<CatalogProvider>> {
    let Some(raw) = provider.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if raw.eq_ignore_ascii_case("deezer") {
        Ok(Some(CatalogProvider::Deezer))
    } else if raw.eq_ignore_ascii_case("musicbrainz") {
        Ok(Some(CatalogProvider::Musicbrainz))
    } else {
        Err(CoreError::InvalidInput(format!(
            "unsupported catalog provider: {raw}"
        )))
    }
}
