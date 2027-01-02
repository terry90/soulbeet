//! In-process `SoulbeetCore` host, persistent desktop configuration (`0o600` on Unix),
//! monotonic OpenSubsonic scrobbler, local SQLite library queries, cover-art asset protocol
//! handler, and bridge between Dioxus `PlayerContext`, native `libmpv`, `souvlaki` MPRIS2/SMTC,
//! Connect WS, and the floating Mini-Player.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use client_core::cache::PendingPin;
use client_core::error::{CoreError, CoreResult};
use client_core::models::{
    AudioQualityProfile, CachePolicy, CacheStats, ClientConfig, ConnectCommandDto,
    ConnectDeviceDto, ConnectQueueItemDto, ConnectRepeatMode as CoreConnectRepeatMode,
    ConnectServerEventDto, DevicePlatform as CoreDevicePlatform, LocalAlbum, LocalArtist,
    LocalDiscoveryTrack, LocalPlaylist, LocalTrack, NavidromeCredentials, OutboxMutation, OutboxRow,
    PersistedPlaybackSession, PinTarget, PlaybackSnapshotDto, PlaybackSource,
    RemoteCatalogTrack, SoulbeetAuth, SyncReport, TrackListQuery,
};
use client_core::{
    EndlessSettings, EndlessSync, FollowedRequest, OpenedLibrary, ShareDirection, ShareHistoryPage,
    ShareRecipient, ShareTracksRequest, ShareTracksResponse, SoulbeetCore, TransferEvent,
    TransferSnapshot,
};
use directories::ProjectDirs;
use dioxus::prelude::*;
use dioxus_desktop::wry::http::{header, Response as HttpResponse, StatusCode};
use dioxus_desktop::{use_asset_handler, DesktopContext};
use futures::future::{FutureExt, LocalBoxFuture, Shared};
use serde::{Deserialize, Serialize};
use shared::client::{
    ClientBootstrap, ConnectDevice, ConnectQueueItem as SharedConnectQueueItem,
    ConnectRepeatMode as SharedConnectRepeatMode, DeleteGuardPreview,
    DevicePlatform as SharedDevicePlatform, PlaybackSnapshot,
};
use shared::download::{
    AcquireAndPlayEvent, AcquireAndPlayInitialStatus, AcquireAndPlayRequest,
    AcquireAndPlayResponse, AcquireAndPlayStage, AutoDownloadEvent, CurationPatch, DiscardReply,
    JobDiagnostics, MatchChoices, StateDomain,
};
use shared::endless::{EndlessFeel, EndlessRequest, EndlessTrack, QueueItemOrigin};
use shared::freshness::Freshness;
use shared::navidrome::{DiscoveryProgress, GenerationStatus, ProfilePhase};
use shared::playlist_mix::{is_of_another, listed_mix};
use shared::recommendation::{
    ContextualMixKind, ContextualMixSummary, ContextualMixTrack, CultureSteering, SteerSeasonalPackRequest,
};
use shared::waiting::{FoundSources, WaitingRequest};
use tokio::sync::{broadcast, mpsc, watch};
use ui::{
    acquire_refusal, answered_error, classify_guard_mode, classify_local_playlist_category,
    discovery_days_remaining, percent_encode_param, song_ids, withdraw_removals, AcquireRefusal,
    AcquireStage, AcquireStageBadge, AcquireTransferRow, Decisions, DrawerTab, GuardModalMode,
    ImportRequest, LibrarySection, MoveMusic, PendingDropItem, PendingDropQueue, PickHeld, PlaybackFailure,
    PlaybackStatus, PlayerCommand, PlayerContext, PlayerState, PlayerTrack, QueueCut, Removal,
    RepeatMode, ShareModalTarget, SidebarPlaylistItem, SignInFailure, SongDecision, SongRemovals,
    StudioNavSection, Untold,
};
use uuid::Uuid;

use crate::audio_mpv::{
    ensure_c_numeric_locale, AudioTelemetry, MpvCommand, MpvEngine, MpvEvent, MpvPlaybackSource,
    MpvPlaybackState, ReplayGainMode,
};
use crate::auth_handoff::{
    normalize_server_url, sign_in_client, turned_down, unanswered, unreadable,
};
use crate::local_album::no_server_reason;
use crate::media_controls::{
    extract_windows_hwnd, MediaControlsBridge, MediaKeyAction, MediaTrackMeta, OsMediaCommand,
};
use crate::mini_player::open_mini_player_window;
use crate::views::ActivityTab;
use crate::waiting_removals::{AccountNotes, RemovalFile};

mod account;
mod collections;
mod decisions;
mod device_moves;
mod hearts;
mod history;
pub(crate) mod lyrics;
mod member_remote;
mod offline_mode;
mod missed_request;
mod one_star;
mod other_device;
mod playlist_imports;
mod recovery;
mod share_inbox;
mod session_start;
mod silent_sync;
mod waiting;

pub use collections::{Collections, OfflineCopy, PlaylistAddition};
use collections::OfflineWork;
use history::ScrobbleTracker;
pub use offline_mode::{OfflineMode, OfflineStep};
use missed_request::SongEnd;
use other_device::ToldCuration;
pub use one_star::{OneStar, OneStarSave};
pub use playlist_imports::{use_import_service, ImportNotice};
pub use share_inbox::use_shared_songs_requests;
use session_start::start_with_transfers;
pub use silent_sync::SyncProblem;
use waiting::{song_query, track_key, waiting_rows};
pub use waiting::{NoSureSource, SongChoice};

/// Authentication scheme persisted for Soulbeet server calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopAuthKind {
    #[default]
    Bearer,
    SessionCookie,
}

/// Strips redundant `"Bearer "` / `"auth_token="` prefixes users frequently paste into token fields.
pub fn normalize_auth_token(raw: &str, kind: DesktopAuthKind) -> String {
    let trimmed = raw.trim();
    match kind {
        DesktopAuthKind::Bearer => trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
            .unwrap_or(trimmed)
            .trim()
            .to_string(),
        DesktopAuthKind::SessionCookie => trimmed
            .strip_prefix("auth_token=")
            .or_else(|| trimmed.strip_prefix("Cookie: auth_token="))
            .unwrap_or(trimmed)
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_string(),
    }
}

/// Extracts the `auth_token` cookie value from a `Set-Cookie` HTTP response header.
pub fn extract_auth_cookie_from_header(set_cookie: &str) -> Option<String> {
    let pair = set_cookie.split(';').next()?.trim();
    let val = pair.strip_prefix("auth_token=")?.trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// Builds a configured HTTP client with strict connect (10s) and request (20s) timeouts
/// so unreachable hosts never hang desktop interactions indefinitely.
pub fn try_build_desktop_http_client() -> Result<reqwest::Client, reqwest::Error> {
    client_core::api_http_client_builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
}

pub fn build_desktop_http_client() -> reqwest::Client {
    try_build_desktop_http_client().expect("Cannot initialize the desktop HTTP client")
}

/// Summary returned by Soulbeet playlist CRUD endpoints (`/api/playlists/*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopPlaylistMutationResult {
    pub id: String,
    pub name: String,
    pub comment: String,
    pub public: bool,
    pub song_count: u32,
    pub duration: u32,
}

/// Authenticates against a Soulbeet server with username + password and returns the session cookie.
pub async fn login_with_password(
    base_url: &str,
    username: &str,
    password: &str,
) -> Result<String, SignInFailure> {
    let base = normalize_server_url(base_url)?;
    let resp = sign_in_client()?
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({
            "username": username.trim(),
            "password": password,
        }))
        .send()
        .await
        .map_err(unanswered)?;
    if !resp.status().is_success() {
        return Err(turned_down(resp).await);
    }

    let cookie = resp
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(extract_auth_cookie_from_header)
        .ok_or_else(|| {
            tracing::warn!("The server at this address did not issue a session cookie");
            SignInFailure::Unavailable
        })?;

    #[derive(Default, Deserialize)]
    struct LoginBody {
        #[serde(default)]
        password_change_required: bool,
    }
    let body: LoginBody = resp.json().await.unwrap_or_default();
    if body.password_change_required {
        return Err(SignInFailure::DefaultPassword);
    }
    Ok(cookie)
}

/// Verifies a candidate [`DesktopConfig`] against Soulbeet (`/api/client/bootstrap`) and/or
/// Navidrome (`/rest/ping`) BEFORE persisting `config.json`.
pub async fn verify_desktop_config(
    cfg: &DesktopConfig,
) -> Result<Option<ClientBootstrap>, SignInFailure> {
    if let Some(base) = cfg
        .soulbeet_base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let url = format!("{}/api/client/bootstrap", normalize_server_url(base)?);
        let mut req = sign_in_client()?.get(&url);
        if let Some(auth) = cfg.soulbeet_auth() {
            let (k, v) = auth.header_name_and_value();
            req = req.header(k, v);
        }
        let resp = req.send().await.map_err(unanswered)?;
        if !resp.status().is_success() {
            return Err(match resp.status().as_u16() {
                401 | 403 => SignInFailure::Key,
                _ => turned_down(resp).await,
            });
        }
        let mut bootstrap: ClientBootstrap = resp.json().await.map_err(unreadable)?;
        if let Some(ref mut nav) = bootstrap.navidrome {
            nav.base_url =
                client_core::models::resolve_navidrome_base_url(&nav.base_url, Some(base));
        }
        return Ok(Some(bootstrap));
    }

    if let Some(ref nav) = cfg.navidrome {
        let mut url = url::Url::parse(&format!("{}/rest/ping", nav.normalized_base_url()))
            .map_err(|e| {
                tracing::warn!("Invalid music server URL: {e}");
                SignInFailure::MusicServerNoAnswer
            })?;
        url.query_pairs_mut()
            .append_pair("u", &nav.username)
            .append_pair("t", &nav.subsonic_token)
            .append_pair("s", &nav.subsonic_salt)
            .append_pair("v", &nav.api_version)
            .append_pair("c", &nav.client_name)
            .append_pair("f", "json");
        let client = client_core::subsonic::build_http_client(None).map_err(|e| {
            tracing::warn!("Cannot build the HTTP client: {e}");
            SignInFailure::Unavailable
        })?;
        let resp = client.get(url).send().await.map_err(|e| {
            tracing::warn!("Could not reach music server: {}", e.without_url());
            SignInFailure::MusicServerNoAnswer
        })?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            tracing::warn!("Music server returned HTTP {code}");
            return Err(SignInFailure::MusicServerNoAnswer);
        }
        let val: serde_json::Value = resp.json().await.map_err(|e| {
            tracing::warn!("Invalid music server ping JSON: {}", e.without_url());
            SignInFailure::MusicServerNoAnswer
        })?;
        let ok = val
            .pointer("/subsonic-response/status")
            .and_then(|v| v.as_str())
            == Some("ok");
        if !ok {
            let msg = val
                .pointer("/subsonic-response/error/message")
                .and_then(|v| v.as_str())
                .unwrap_or("no reason given");
            tracing::warn!("Music server rejected credentials: {msg}");
            return Err(SignInFailure::MusicServerRefused);
        }
        return Ok(None);
    }

    Err(SignInFailure::DetailsMissing)
}

/// Persistent desktop preferences & server credentials stored in platform config dir
/// (`~/.config/Soulbeet/config.json` on Linux with `0o600` permissions,
/// `%APPDATA%/soulbeet/Soulbeet/config.json` on Windows).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesktopConfig {
    #[serde(default)]
    pub soulbeet_base_url: Option<String>,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default)]
    pub auth_kind: DesktopAuthKind,
    #[serde(default)]
    pub navidrome: Option<NavidromeCredentials>,
    #[serde(default = "default_device_id")]
    pub device_id: String,
    #[serde(default = "default_device_name")]
    pub device_name: String,
    #[serde(default)]
    pub replaygain: ReplayGainMode,
    #[serde(default)]
    last_enabled_replaygain: ReplayGainMode,
    #[serde(default)]
    pub oled_mode: bool,
    #[serde(default)]
    pub offline_only: bool,
    #[serde(default = "default_cache_max_gb")]
    pub cache_max_gb: u64,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default)]
    pub db_path: Option<PathBuf>,
    #[serde(default)]
    pub cache_dir: Option<PathBuf>,
    #[serde(default)]
    pub cover_art_dir: Option<PathBuf>,
    #[serde(default = "default_endless_enabled")]
    pub endless_enabled: bool,
    #[serde(default)]
    pub endless_feel: EndlessFeel,
    #[serde(default = "default_endless_batch_size")]
    pub endless_batch_size: u32,
    #[serde(default = "default_endless_trigger_remaining")]
    pub endless_trigger_remaining: u32,
    #[serde(default)]
    pub endless_include_discovery: bool,
    #[serde(default)]
    pub locale: Option<String>,
    /// What the session above opened, see [`client_core::OpenedLibrary`].
    #[serde(default)]
    library: Option<OpenedLibrary>,
    /// What the server calls the account of the session above.
    #[serde(default)]
    account_key: Option<String>,
}

fn default_device_id() -> String {
    format!("desktop-{}", Uuid::new_v4())
}

fn default_device_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .map(|h| format!("Soulbeet Desktop ({h})"))
        .unwrap_or_else(|| "Soulbeet Desktop".to_string())
}

fn default_cache_max_gb() -> u64 {
    8
}

fn default_volume() -> f32 {
    0.85
}

fn default_endless_enabled() -> bool {
    true
}

fn default_endless_batch_size() -> u32 {
    5
}

fn default_endless_trigger_remaining() -> u32 {
    2
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            soulbeet_base_url: None,
            auth_token: None,
            auth_kind: DesktopAuthKind::Bearer,
            navidrome: None,
            device_id: default_device_id(),
            device_name: default_device_name(),
            replaygain: ReplayGainMode::Track,
            last_enabled_replaygain: ReplayGainMode::Track,
            oled_mode: false,
            offline_only: false,
            cache_max_gb: default_cache_max_gb(),
            volume: default_volume(),
            db_path: None,
            cache_dir: None,
            cover_art_dir: None,
            endless_enabled: default_endless_enabled(),
            endless_feel: EndlessFeel::Balanced,
            endless_batch_size: default_endless_batch_size(),
            endless_trigger_remaining: default_endless_trigger_remaining(),
            endless_include_discovery: false,
            locale: None,
            library: None,
            account_key: None,
        }
    }
}

impl DesktopConfig {
    pub fn enabled_replaygain(&self) -> ReplayGainMode {
        match (self.replaygain, self.last_enabled_replaygain) {
            (ReplayGainMode::Album, _) | (ReplayGainMode::Off, ReplayGainMode::Album) => {
                ReplayGainMode::Album
            }
            _ => ReplayGainMode::Track,
        }
    }

    fn apply_replaygain(&mut self, mode: ReplayGainMode) {
        self.last_enabled_replaygain = if mode == ReplayGainMode::Off {
            self.enabled_replaygain()
        } else {
            mode
        };
        self.replaygain = mode;
    }

    /// Returns the persisted explicit UI locale preference (`None` = Auto/System),
    /// rejecting any dev-only pseudo-locale tags.
    pub fn locale_preference(&self) -> Option<ui::Locale> {
        self.locale
            .as_deref()
            .and_then(ui::Locale::from_bcp47)
            .filter(|loc| !loc.is_pseudo())
    }
    /// Returns the sanitized cached Endless playback settings.
    pub fn endless_settings(&self) -> EndlessSettings {
        EndlessSettings {
            enabled: self.endless_enabled,
            feel: self.endless_feel,
            batch_size: self.endless_batch_size,
            trigger_remaining: self.endless_trigger_remaining,
            include_discovery: self.endless_include_discovery,
        }
        .sanitized()
    }

    /// Updates cached Endless playback preferences on this config.
    pub fn apply_endless_settings(&mut self, settings: &EndlessSettings) {
        let clean = settings.clone().sanitized();
        self.endless_enabled = clean.enabled;
        self.endless_feel = clean.feel;
        self.endless_batch_size = clean.batch_size;
        self.endless_trigger_remaining = clean.trigger_remaining;
        self.endless_include_discovery = clean.include_discovery;
    }
    /// Returns true once the user has configured either Navidrome directly or a Soulbeet server.
    pub fn is_configured(&self) -> bool {
        let has_navidrome = self
            .navidrome
            .as_ref()
            .is_some_and(|n| !n.base_url.trim().is_empty() && !n.username.trim().is_empty());
        let has_soulbeet = self
            .soulbeet_base_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
            && self
                .auth_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty());
        has_navidrome || has_soulbeet
    }

    pub fn soulbeet_auth(&self) -> Option<SoulbeetAuth> {
        let raw = self.auth_token.as_deref()?;
        let token = normalize_auth_token(raw, self.auth_kind);
        if token.is_empty() {
            return None;
        }
        Some(match self.auth_kind {
            DesktopAuthKind::Bearer => SoulbeetAuth::Bearer(token),
            DesktopAuthKind::SessionCookie => SoulbeetAuth::SessionCookie(token),
        })
    }

    pub fn resolved_paths(&self) -> (PathBuf, PathBuf, PathBuf) {
        let (default_data, default_cache) = default_app_dirs();
        let db_path = self
            .db_path
            .clone()
            .unwrap_or_else(|| default_data.join("soulbeet-client.db"));
        let cache_dir = self
            .cache_dir
            .clone()
            .unwrap_or_else(|| default_cache.join("audio"));
        let cover_art_dir = self
            .cover_art_dir
            .clone()
            .unwrap_or_else(|| default_cache.join("cover-art"));
        (db_path, cache_dir, cover_art_dir)
    }

    pub fn to_client_config(&self) -> ClientConfig {
        let (db_path, cache_dir, cover_art_dir) = self.resolved_paths();
        let max_bytes = self.cache_max_gb.clamp(1, 512) * 1024 * 1024 * 1024;
        ClientConfig {
            db_path,
            cache_dir,
            cover_art_dir,
            soulbeet_base_url: self
                .soulbeet_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_string()),
            soulbeet_auth: self.soulbeet_auth(),
            navidrome: self.navidrome.clone(),
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            platform: CoreDevicePlatform::Desktop,
            offline_only: self.offline_only,
            cache_policy: CachePolicy {
                max_bytes,
                wifi_only_auto_cache: false,
                prefetch_queue_count: 3,
                ..CachePolicy::default()
            },
        }
    }

    pub fn config_file_path() -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("org", "soulbeet", "Soulbeet") {
            dirs.config_dir().join("config.json")
        } else {
            PathBuf::from(".soulbeet-desktop-config.json")
        }
    }

    pub fn load_from_disk() -> Self {
        let path = Self::config_file_path();
        Self::load_from_path(&path).unwrap_or_default()
    }

    pub fn save_to_disk(&self) -> Result<(), String> {
        let path = Self::config_file_path();
        self.save_to_path(&path)
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read config: {e}"))?;
        let json: serde_json::Value =
            serde_json::from_str(&raw).map_err(|e| format!("parse config JSON: {e}"))?;
        // A new sign-in saves an explicit null before opening its library. Only older builds
        // omitted the field, and only their saved session can identify the old library.
        let legacy = json.get("library").is_none();
        let mut cfg: Self =
            serde_json::from_value(json).map_err(|e| format!("parse config JSON: {e}"))?;
        if legacy && cfg.is_configured() {
            cfg.library = Some(OpenedLibrary::from_legacy_session(&cfg.account()));
        }
        if cfg.device_id.trim().is_empty() {
            cfg.device_id = default_device_id();
        }
        if cfg.device_name.trim().is_empty() {
            cfg.device_name = default_device_name();
        }
        cfg.volume = if cfg.volume.is_finite() {
            cfg.volume.clamp(0.0, 1.0)
        } else {
            default_volume()
        };
        Ok(cfg)
    }

    /// Writes config atomically with strict owner-only permissions (`0o700` dir, `0o600` file)
    /// on Unix so persisted authentication tokens are never world-readable.
    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("serialize config JSON: {e}"))?;
        Self::write_private(path, &json)
    }

    pub(crate) fn write_private(path: &Path, json: &str) -> Result<(), String> {
        use std::io::Write;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create config dir: {e}"))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
                }
            }
        }
        let tmp = path.with_extension("json.tmp");

        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| format!("open temp config: {e}"))?;
            let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
            file.write_all(json.as_bytes())
                .map_err(|e| format!("write temp config: {e}"))?;
            file.flush()
                .map_err(|e| format!("flush temp config: {e}"))?;
        }

        #[cfg(not(unix))]
        {
            let mut file = std::fs::File::create(&tmp)
                .map_err(|e| format!("create temp config: {e}"))?;
            file.write_all(json.as_bytes())
                .map_err(|e| format!("write temp config: {e}"))?;
            file.flush()
                .map_err(|e| format!("flush temp config: {e}"))?;
        }

        std::fs::rename(&tmp, path).map_err(|e| format!("commit config: {e}"))?;
        Ok(())
    }
}

fn default_app_dirs() -> (PathBuf, PathBuf) {
    if let Some(dirs) = ProjectDirs::from("org", "soulbeet", "Soulbeet") {
        (
            dirs.data_local_dir().to_path_buf(),
            dirs.cache_dir().to_path_buf(),
        )
    } else {
        (
            PathBuf::from(".soulbeet-data"),
            PathBuf::from(".soulbeet-cache"),
        )
    }
}

/// Fail-closed DeleteGuardPreview used while auditing or when the guard endpoint is unreachable.
pub fn fail_closed_guard_preview(song_id: String, reason: String) -> DeleteGuardPreview {
    DeleteGuardPreview {
        song_id,
        is_pending_discovery: false,
        discovery_track_id: None,
        can_delete: false,
        sole_owner: false,
        other_listeners: Vec::new(),
        own_playlists: Vec::new(),
        block_reason: Some(reason),
    }
}

/// Filters a track list for playback when `offline_only == true` so album/playlist Play buttons
/// never attempt to stream uncached remote tracks.
pub fn filter_tracks_for_offline_play(
    tracks: Vec<PlayerTrack>,
    offline_only: bool,
) -> Vec<PlayerTrack> {
    if offline_only {
        tracks.into_iter().filter(|t| t.is_offline_cached).collect()
    } else {
        tracks
    }
}

fn collection_queue(
    tracks: Vec<PlayerTrack>,
    offline_only: bool,
    start_index: usize,
) -> (Vec<PlayerTrack>, usize) {
    let playable = |track: &&PlayerTrack| {
        has_song(track) && (!offline_only || track.is_offline_cached)
    };
    let index = tracks.iter().take(start_index).filter(playable).count();
    let queue: Vec<_> = tracks.iter().filter(playable).cloned().collect();
    let index = index.min(queue.len().saturating_sub(1));
    (queue, index)
}

/// A New pick without a song yet only carries the id of the pick itself.
fn has_song(track: &PlayerTrack) -> bool {
    !track.id.is_empty() && track.discovery_track_id.as_deref() != Some(track.id.as_str())
}

fn song_or_notice(notices: ui::Notices, track: &PlayerTrack) -> bool {
    let ready = has_song(track);
    if !ready {
        notices.show(ui::i18n::active_translator().discover_preview_pending().to_string());
    }
    ready
}

/// Play now in the details of `track`.
pub fn play_inspected(notices: ui::Notices, player: PlayerContext, track: PlayerTrack) {
    if song_or_notice(notices, &track) {
        player.play_track(track);
    }
}

/// Whether the pressed pick can play, or any of them when all were asked for.
fn picks_can_play(picks: &[PlayerTrack], pressed: Option<usize>) -> bool {
    match pressed {
        Some(index) => picks.get(index).is_some_and(has_song),
        None => picks.iter().any(has_song),
    }
}

/// Live reactive snapshot pushed from the main Studio window to the `360×110` Mini-Player.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MiniPlayerSnapshot {
    pub preview_can_count: Option<bool>,
    pub current_track: Option<PlayerTrack>,
    pub off: Option<ui::DecisionOff>,
    /// The controlled device cannot be reached, and this is the answer to a press.
    pub not_reached: Option<String>,
    pub status: PlaybackStatus,
    pub notice: Option<ui::PlaybackNotice>,
    /// Where the music is, when it is not simply on this computer.
    pub place: Option<ui::MusicPlace>,
    /// The controlled device cannot be reached.
    pub away: bool,
    pub undo: Option<MiniUndo>,
    pub outcome: Option<Arc<MiniOutcome>>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub oled_mode: bool,
    pub offline_only: bool,
    pub locale: ui::Locale,
}

/// The Drop that can still be taken back, with the deadline of the one Undo host.
#[derive(Debug, Clone, PartialEq)]
pub struct MiniUndo {
    pub notice: ui::UndoNotice,
    pub title: String,
    pub removal: ui::Removal,
}

/// What became of a decision, for a few seconds. The window where it was made says so.
#[derive(Debug, Clone, PartialEq)]
pub struct MiniOutcome {
    pub song_ids: Vec<String>,
    pub words: String,
    pub failed: bool,
}

/// User actions sent from the floating Mini-Player window back to the main Studio controller.
#[derive(Debug, Clone, PartialEq)]
pub enum MiniPlayerAction {
    TogglePlayPause,
    Recover(ui::FailureAction),
    Next,
    Previous,
    Seek(f64),
    Decide(Box<PlayerTrack>, SongDecision),
    /// The key says which Drop the button stood for, so a late press cannot meet the next one.
    Undo(String),
    RestoreStudio,
    ShowDevices,
    Closed(u64),
}

/// Cloneable channel handle passed into the secondary Mini-Player `VirtualDom`.
#[derive(Clone)]
pub struct MiniPlayerBridge {
    pub generation: u64,
    pub snapshot_rx: watch::Receiver<MiniPlayerSnapshot>,
    pub action_tx: mpsc::UnboundedSender<MiniPlayerAction>,
    pub core: Option<Arc<SoulbeetCore>>,
}

/// Background sync / outbox status rendered in Library & Activity panels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SyncUiStatus {
    pub syncing: bool,
    pub last_report: Option<SyncReport>,
    /// Since this account was opened. Until then the local library may only look empty.
    pub last_sync_unix: Option<i64>,
    pub problem: Option<SyncProblem>,
    pub pending_outbox_count: usize,
    pub dead_letter_count: usize,
    pub connect_online: bool,
}

/// Aggregated local SQLite snapshot for the Home view.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HomeSnapshot {
    pub recent_albums: Vec<LocalAlbum>,
    pub starred_tracks: Vec<PlayerTrack>,
    pub recent_tracks: Vec<PlayerTrack>,
    pub pending_discovery_count: usize,
    /// `None` when they could not be counted.
    pub total_track_count: Option<usize>,
    pub cached_track_count: usize,
}

/// Local SQLite playlist summary enriched with offline-pin state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopPlaylist {
    pub playlist: LocalPlaylist,
    /// Every pin that keeps it here. A mix can have one from its page and one from Discover.
    pub pins: Vec<PinTarget>,
    pub songs: SavedSongs,
    /// It belongs to another listener, so it can not be changed here.
    pub of_another: bool,
}

impl DesktopPlaylist {
    pub fn category(&self) -> ui::PlaylistCategory {
        classify_local_playlist_category(&self.playlist.kind, self.playlist.is_smart)
    }

    /// Whether the listener can rename it, delete it and put songs into it.
    pub fn is_editable(&self) -> bool {
        !self.playlist.is_smart && !self.of_another && !self.category().is_soulbeet_mix()
    }
}

/// How many of the songs of a collection are saved on this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SavedSongs {
    pub saved: usize,
    pub total: usize,
}

/// Builds a webview-safe local cover-art URL routed through `use_asset_handler("cover-art", ...)`.
pub fn desktop_cover_art_url(cover_art_id: Option<&str>) -> Option<String> {
    let id = cover_art_id?.trim();
    if id.is_empty() {
        return None;
    }
    Some(format!("/cover-art/{}", percent_encode_param(id)))
}

/// Registers the cross-platform `cover-art` asset handler on the current `dioxus-desktop` window.
pub fn use_cover_art_asset_handler(core_getter: impl Fn() -> Option<Arc<SoulbeetCore>> + 'static) {
    use_asset_handler("cover-art", move |request, responder| {
        let path = request.uri().path().to_string();
        let raw_id = path
            .strip_prefix("/cover-art/")
            .unwrap_or("")
            .trim_matches('/');
        let cover_id = percent_decode(raw_id);
        let core_opt = core_getter();

        tokio::spawn(async move {
            let Some(core) = core_opt else {
                responder.respond(not_found_response());
                return;
            };
            if cover_id.is_empty() {
                responder.respond(not_found_response());
                return;
            }
            let art_path = match core
                .cache()
                .get_or_fetch_cover_art(&cover_id, Some(320), core.is_offline_only())
                .await
            {
                Ok(p) => p,
                Err(_) => {
                    responder.respond(not_found_response());
                    return;
                }
            };
            match tokio::fs::read(&art_path).await {
                Ok(bytes) => {
                    let mime = match art_path.extension().and_then(|e| e.to_str()) {
                        Some("png") => "image/png",
                        Some("webp") => "image/webp",
                        _ => "image/jpeg",
                    };
                    let resp = HttpResponse::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, mime)
                        .header(header::CACHE_CONTROL, "public, max-age=86400")
                        .body(bytes)
                        .unwrap_or_else(|_| not_found_response());
                    responder.respond(resp);
                }
                Err(_) => responder.respond(not_found_response()),
            }
        });
    });
}

fn not_found_response() -> HttpResponse<Vec<u8>> {
    HttpResponse::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Vec::new())
        .expect("valid 404 response")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Converts a `client_core::LocalTrack` into a shared UI `PlayerTrack`.
pub fn local_track_to_player_track(
    track: &LocalTrack,
    cached_ids: &HashSet<String>,
    discovery_by_song: &HashMap<String, LocalDiscoveryTrack>,
) -> PlayerTrack {
    let disc = discovery_by_song.get(&track.id);
    let is_discovery =
        track.is_discovery || disc.is_some_and(|d| d.status.eq_ignore_ascii_case("pending"));
    let days_remaining = disc.and_then(compute_discovery_days_remaining);
    let reason_label = disc.and_then(|d| extract_reason_label(d.reason_json.as_deref()));
    let codec_badge = format_local_codec_badge(track.suffix.as_deref(), track.bit_rate);

    PlayerTrack {
        id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist_name.clone(),
        album_id: track.album_id.clone(),
        album: (!track.album_name.trim().is_empty()).then(|| track.album_name.clone()),
        cover_art_url: desktop_cover_art_url(track.cover_art_id.as_deref()),
        cover_art_id: track.cover_art_id.clone(),
        duration_secs: u32::try_from(track.duration_secs.max(0)).ok(),
        is_discovery,
        is_seasonal: track.is_seasonal || disc.is_some_and(LocalDiscoveryTrack::is_seasonal),
        discovery_track_id: disc.map(|d| d.id.clone()),
        days_remaining,
        starred: track.starred,
        rating: u8::try_from(track.user_rating.clamp(0, 5)).unwrap_or(0),
        codec_badge,
        suffix: track.suffix.clone(),
        content_type: track.content_type.clone(),
        is_offline_cached: cached_ids.contains(&track.id),
        reason_label,
        replay_gain: shared::replaygain::ReplayGainInfo {
            track_gain: track.rg_track_gain,
            album_gain: track.rg_album_gain,
            track_peak: track.rg_track_peak,
            album_peak: track.rg_album_peak,
        }
        .sanitized(),
        origin: QueueItemOrigin::Manual,
        untold: Default::default(),
    }
}

/// Converts a pending `LocalDiscoveryTrack` (optionally joined with a `LocalTrack`) into `PlayerTrack`.
pub fn discovery_to_player_track(
    disc: &LocalDiscoveryTrack,
    local_track: Option<&LocalTrack>,
    cached_ids: &HashSet<String>,
) -> PlayerTrack {
    let song_id = disc
        .song_id
        .clone()
        .or_else(|| local_track.map(|t| t.id.clone()))
        .unwrap_or_else(|| disc.id.clone());
    let cover_art_id = local_track.and_then(|t| t.cover_art_id.clone());
    let codec_badge = local_track
        .and_then(|t| format_local_codec_badge(t.suffix.as_deref(), t.bit_rate));

    PlayerTrack {
        id: song_id.clone(),
        title: disc.title.clone(),
        artist: disc.artist.clone(),
        album_id: None,
        album: disc
            .album
            .clone()
            .or_else(|| local_track.map(|t| t.album_name.clone())),
        cover_art_url: desktop_cover_art_url(cover_art_id.as_deref()),
        cover_art_id,
        duration_secs: local_track.and_then(|t| u32::try_from(t.duration_secs.max(0)).ok()),
        is_discovery: disc.status.eq_ignore_ascii_case("pending"),
        is_seasonal: disc.is_seasonal(),
        discovery_track_id: Some(disc.id.clone()),
        days_remaining: compute_discovery_days_remaining(disc),
        starred: local_track.is_some_and(|t| t.starred),
        rating: local_track
            .and_then(|t| u8::try_from(t.user_rating.clamp(0, 5)).ok())
            .unwrap_or(0),
        codec_badge,
        suffix: local_track.and_then(|t| t.suffix.clone()),
        content_type: local_track.and_then(|t| t.content_type.clone()),
        is_offline_cached: cached_ids.contains(&song_id),
        reason_label: extract_reason_label(disc.reason_json.as_deref()),
        replay_gain: local_track.and_then(|t| {
            shared::replaygain::ReplayGainInfo {
                track_gain: t.rg_track_gain,
                album_gain: t.rg_album_gain,
                track_peak: t.rg_track_peak,
                album_peak: t.rg_album_peak,
            }
            .sanitized()
        }),
        origin: QueueItemOrigin::Manual,
        untold: Default::default(),
    }
}

/// Converts an `EndlessTrack` returned by `SoulbeetCore::endless_next` or `start_radio`
/// into a shared UI `PlayerTrack`, hydrating cover art URLs, offline cache badges, and any
/// staged discovery metadata.
pub fn endless_track_to_player_track(
    track: &EndlessTrack,
    origin: QueueItemOrigin,
    cached_ids: &HashSet<String>,
    discovery_by_song: &HashMap<String, LocalDiscoveryTrack>,
) -> PlayerTrack {
    let cover_art_id = track
        .cover_art_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| (!track.song_id.trim().is_empty()).then(|| track.song_id.clone()));
    let disc = discovery_by_song.get(&track.song_id);
    let is_discovery =
        track.is_discovery || disc.is_some_and(|d| d.status.eq_ignore_ascii_case("pending"));
    let days_remaining = disc.and_then(compute_discovery_days_remaining);
    let reason_label = (!track.reason_label.trim().is_empty())
        .then(|| track.reason_label.clone())
        .or_else(|| disc.and_then(|d| extract_reason_label(d.reason_json.as_deref())));

    PlayerTrack {
        id: track.song_id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album_id: None,
        album: track
            .album
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        cover_art_url: desktop_cover_art_url(cover_art_id.as_deref()),
        cover_art_id,
        duration_secs: u32::try_from(track.duration.max(0)).ok().filter(|&d| d > 0),
        is_discovery,
        is_seasonal: disc.is_some_and(LocalDiscoveryTrack::is_seasonal),
        discovery_track_id: disc.map(|d| d.id.clone()),
        days_remaining,
        starred: track.starred,
        rating: track.rating.min(5),
        codec_badge: None,
        suffix: track.suffix.clone(),
        content_type: track.content_type.clone(),
        is_offline_cached: cached_ids.contains(&track.song_id),
        reason_label,
        replay_gain: track
            .replay_gain
            .and_then(shared::replaygain::ReplayGainInfo::sanitized),
        origin,
        untold: Default::default(),
    }
}

fn compute_discovery_days_remaining(disc: &LocalDiscoveryTrack) -> Option<u32> {
    if disc.is_seasonal() {
        return None;
    }
    if let Some(exp) = disc
        .expires_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(exp)
            .map(|d| d.with_timezone(&Utc))
            .or_else(|_| {
                chrono::NaiveDateTime::parse_from_str(exp, "%Y-%m-%d %H:%M:%S")
                    .map(|n| n.and_utc())
            })
        {
            let days = dt.signed_duration_since(Utc::now()).num_days().max(0);
            return u32::try_from(days).ok();
        }
    }
    disc.created_at
        .as_deref()
        .and_then(|c| discovery_days_remaining(c, 14))
}

fn format_local_codec_badge(suffix: Option<&str>, bit_rate: Option<i64>) -> Option<String> {
    let ext = suffix?.trim().to_ascii_uppercase();
    if ext.is_empty() {
        return None;
    }
    if shared::metadata::is_lossless_format(&ext) {
        Some(ext)
    } else if let Some(br) = bit_rate.filter(|&b| b > 0) {
        Some(format!("{ext} {br}"))
    } else {
        Some(ext)
    }
}

/// Whether a badge codec token (a file suffix or an mpv decoder label) names the decoded codec.
/// Suffixes name the container: `M4A` holds AAC, `OGG` holds Vorbis (mpv label `OGG`) or Opus.
fn badge_codec_matches_decoder(token: &str, decoder_label: &str) -> bool {
    let token = token.to_ascii_uppercase();
    match token.as_str() {
        "M4A" | "M4B" | "MP4" => decoder_label == "AAC",
        "OGG" | "OGA" => matches!(decoder_label, "OGG" | "OPUS"),
        _ => token == decoder_label,
    }
}

fn lossy_badge_has_bitrate(badge: &str, decoder_label: &str) -> bool {
    let mut parts = badge.split_whitespace();
    let Some(codec) = parts.next() else {
        return false;
    };
    if !badge_codec_matches_decoder(codec, decoder_label) {
        return false;
    }
    matches!(
        parts.next(),
        Some(tok) if !tok.is_empty() && tok.chars().all(|c| c.is_ascii_digit())
    ) && parts.next().is_none()
}

/// Returns the replacement `codec_badge` when live mpv telemetry carries a meaningful change.
/// Keeps lossless badges stable once bit depth/sample rate are set, and pins a lossy badge that
/// already shows a bitrate for the decoded codec so VBR ticks do not churn it.
fn resolve_telemetry_codec_badge(
    existing: Option<&str>,
    telemetry: &AudioTelemetry,
) -> Option<String> {
    let candidate = telemetry.format_codec_badge()?;
    if existing == Some(candidate.as_str()) {
        return None;
    }
    if !telemetry.is_lossless() {
        let candidate_codec = candidate.split_whitespace().next().unwrap_or("");
        if let Some(cur) = existing {
            if lossy_badge_has_bitrate(cur, candidate_codec) {
                return None;
            }
        }
    }
    Some(candidate)
}

fn apply_telemetry_codec_badge(
    player_state: &mut Signal<PlayerState>,
    telemetry: &AudioTelemetry,
) -> bool {
    let next_badge = {
        let st = player_state.peek();
        let Some(cur) = st.current_track.as_ref() else {
            return false;
        };
        resolve_telemetry_codec_badge(cur.codec_badge.as_deref(), telemetry)
    };
    let Some(badge) = next_badge else {
        return false;
    };
    let mut w = player_state.write();
    if let Some(ref mut cur) = w.current_track {
        cur.codec_badge = Some(badge);
        true
    } else {
        false
    }
}

fn desktop_playback_status(state: MpvPlaybackState) -> PlaybackStatus {
    match state {
        MpvPlaybackState::Idle => PlaybackStatus::Idle,
        MpvPlaybackState::Loading => PlaybackStatus::Loading,
        MpvPlaybackState::Buffering => PlaybackStatus::Buffering,
        MpvPlaybackState::Playing => PlaybackStatus::Playing,
        MpvPlaybackState::Paused => PlaybackStatus::Paused,
    }
}

fn apply_mpv_status_update(
    player_state: &mut Signal<PlayerState>,
    mapped: &PlaybackStatus,
    same_load: bool,
) -> bool {
    let next = recovery::merge_mpv_status(&player_state.peek().status, mapped, same_load);
    let Some(next) = next else {
        return false;
    };
    player_state.write().status = next;
    true
}

fn extract_reason_label(reason_json: Option<&str>) -> Option<String> {
    let raw = reason_json?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        if let Some(s) = val
            .get("summary")
            .or_else(|| val.get("label"))
            .or_else(|| val.get("reason"))
            .and_then(|v| v.as_str())
        {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
        if let Some(seed) = val.get("seed_artist").and_then(|v| v.as_str()) {
            return Some(format!("Similar to {seed}"));
        }
    }
    None
}

// --- Direct Sub-Millisecond SQLite Mirror Queries ---

pub async fn load_cached_track_ids(core: &SoulbeetCore) -> HashSet<String> {
    sqlx::query_scalar::<_, String>("SELECT track_id FROM offline_downloads")
        .fetch_all(core.pool())
        .await
        .unwrap_or_default()
        .into_iter()
        .collect()
}

pub async fn load_pinned_targets(core: &SoulbeetCore) -> HashSet<(String, String)> {
    sqlx::query_as::<_, (String, String)>("SELECT target_kind, target_id FROM offline_pins")
        .fetch_all(core.pool())
        .await
        .unwrap_or_default()
        .into_iter()
        .collect()
}

const UNDO_OFFLINE: &str = "offline";

fn offline_undo_key(target: &PinTarget) -> String {
    let (kind, id) = target.as_db_pair();
    format!("{UNDO_OFFLINE}:{kind}:{id}")
}

async fn kept_targets(core: &SoulbeetCore) -> Vec<PinTarget> {
    match core.list_pinned_targets().await {
        Ok(pins) => pins.into_iter().map(|pin| pin.target).collect(),
        Err(err) => {
            tracing::warn!("Failed to list offline pins: {err}");
            Vec::new()
        }
    }
}

pub async fn load_pending_discovery_map(
    core: &SoulbeetCore,
) -> HashMap<String, LocalDiscoveryTrack> {
    let rows = sqlx::query_as::<_, LocalDiscoveryTrack>(
        "SELECT * FROM discovery_tracks WHERE LOWER(status) = 'pending' ORDER BY updated_at DESC",
    )
    .fetch_all(core.pool())
    .await
    .unwrap_or_default();

    let mut map = HashMap::new();
    for row in rows {
        if let Some(ref sid) = row.song_id {
            map.insert(sid.clone(), row);
        }
    }
    map
}

pub async fn load_local_top_genres(core: &SoulbeetCore) -> Vec<String> {
    sqlx::query_scalar::<_, String>(
        r#"
        SELECT genre
        FROM tracks
        WHERE genre IS NOT NULL AND TRIM(genre) != ''
        GROUP BY LOWER(TRIM(genre))
        ORDER BY COUNT(1) DESC
        LIMIT 8
        "#,
    )
    .fetch_all(core.pool())
    .await
    .unwrap_or_default()
}

pub const HOME_STARRED_PREVIEW: i64 = 10;

pub enum StarredPlay {
    All,
    Shuffle,
    Track(String),
}

pub async fn load_library_starred_tracks(core: &SoulbeetCore) -> CoreResult<Vec<PlayerTrack>> {
    let songs = core.list_starred_tracks().await?;
    let cached_ids = load_cached_track_ids(core).await;
    let disc_map = load_pending_discovery_map(core).await;
    Ok(songs
        .iter()
        .map(|t| local_track_to_player_track(t, &cached_ids, &disc_map))
        .collect())
}

pub async fn load_home_snapshot(core: &SoulbeetCore, offline_only: bool) -> HomeSnapshot {
    let cached_ids = load_cached_track_ids(core).await;
    let disc_map = load_pending_discovery_map(core).await;

    let recent_albums = if offline_only {
        sqlx::query_as::<_, LocalAlbum>(
            r#"
            SELECT DISTINCT a.*
            FROM albums a
            INNER JOIN tracks t ON t.album_id = a.id
            INNER JOIN offline_downloads od ON od.track_id = t.id
            ORDER BY COALESCE(a.created_at, '') DESC, a.updated_at DESC
            LIMIT 12
            "#,
        )
        .fetch_all(core.pool())
        .await
        .unwrap_or_default()
    } else {
        sqlx::query_as::<_, LocalAlbum>(
            "SELECT * FROM albums ORDER BY COALESCE(created_at, '') DESC, updated_at DESC LIMIT 12",
        )
        .fetch_all(core.pool())
        .await
        .unwrap_or_default()
    };

    let starred_rows = core
        .list_starred_tracks_filtered(offline_only, Some(HOME_STARRED_PREVIEW))
        .await
        .unwrap_or_default();

    let mut recent_rows = if offline_only {
        sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.* FROM tracks t
            INNER JOIN offline_downloads od ON od.track_id = t.id
            ORDER BY COALESCE(t.last_played_at, 0) DESC, t.updated_at DESC
            LIMIT 24
            "#,
        )
        .fetch_all(core.pool())
        .await
        .unwrap_or_default()
    } else {
        sqlx::query_as::<_, LocalTrack>(
            "SELECT * FROM tracks ORDER BY COALESCE(last_played_at, 0) DESC, t.updated_at DESC LIMIT 24",
        )
        .fetch_all(core.pool())
        .await
        .unwrap_or_default()
    };
    let _ = client_core::db::hydrate_tracks_discovery_flags(core.pool(), &mut recent_rows).await;

    let total_track_count: Option<i64> = sqlx::query_scalar("SELECT COUNT(1) FROM tracks")
        .fetch_one(core.pool())
        .await
        .inspect_err(|error| tracing::warn!("Could not count the local songs: {error}"))
        .ok();
    let pending_discovery_sql = format!(
        "SELECT COUNT(1) FROM discovery_tracks WHERE LOWER(status) = 'pending' AND {}",
        client_core::db::NON_SEASONAL_DISCOVERY_SQL
    );
    let pending_discovery_count: i64 = sqlx::query_scalar(&pending_discovery_sql)
        .fetch_one(core.pool())
        .await
        .unwrap_or(0);

    HomeSnapshot {
        recent_albums,
        starred_tracks: starred_rows
            .iter()
            .map(|t| local_track_to_player_track(t, &cached_ids, &disc_map))
            .collect(),
        recent_tracks: recent_rows
            .iter()
            .map(|t| local_track_to_player_track(t, &cached_ids, &disc_map))
            .collect(),
        pending_discovery_count: pending_discovery_count.max(0) as usize,
        total_track_count: total_track_count.map(|count| count.max(0) as usize),
        cached_track_count: cached_ids.len(),
    }
}

/// The songs that wait for a decision, each with the profile of Discovery that found it.
pub async fn load_pending_discovery_tracks(
    core: &SoulbeetCore,
    offline_only: bool,
) -> Vec<(PlayerTrack, Option<String>)> {
    let cached_ids = load_cached_track_ids(core).await;
    let triage_sql = format!(
        "SELECT * FROM discovery_tracks WHERE LOWER(status) = 'pending' AND {} ORDER BY updated_at DESC LIMIT 100",
        client_core::db::NON_SEASONAL_DISCOVERY_SQL
    );
    let rows = sqlx::query_as::<_, LocalDiscoveryTrack>(&triage_sql)
        .fetch_all(core.pool())
        .await
        .unwrap_or_default();

    let song_ids: Vec<String> = rows.iter().filter_map(|r| r.song_id.clone()).collect();
    let local_tracks: HashMap<String, LocalTrack> =
        client_core::db::get_tracks_by_ids(core.pool(), &song_ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|t| (t.id.clone(), t))
            .collect();

    rows.iter()
        .map(|d| {
            let local = d.song_id.as_ref().and_then(|sid| local_tracks.get(sid));
            (discovery_to_player_track(d, local, &cached_ids), d.profile_slug.clone())
        })
        .filter(|(track, _)| !offline_only || track.is_offline_cached)
        .collect()
}

pub async fn load_desktop_playlists(core: &SoulbeetCore) -> Vec<DesktopPlaylist> {
    let kept = kept_targets(core).await;
    let rows = sqlx::query_as::<_, LocalPlaylist>(
        "SELECT * FROM playlists ORDER BY CASE kind WHEN 'seasonal' THEN 0 WHEN 'discovery' THEN 1 ELSE 2 END, name COLLATE NOCASE ASC",
    )
    .fetch_all(core.pool())
    .await
    .unwrap_or_default();

    let listener = core.listener().await.unwrap_or_default();
    let songs = load_saved_songs(
        core,
        "SELECT pt.playlist_id, COUNT(d.track_id), COUNT(*)
         FROM playlist_tracks pt JOIN tracks t ON t.id = pt.track_id
         LEFT JOIN offline_download_status d ON d.track_id = t.id AND d.is_current
         GROUP BY pt.playlist_id",
    )
    .await;
    rows.into_iter()
        .map(|playlist| {
            let is_drive_priority = playlist.offline_priority
                || playlist.slug.as_deref().is_some_and(|slug| {
                    matches!(
                        slug.trim().to_ascii_lowercase().as_str(),
                        "drive" | "drive_mix" | "drive-mix"
                    )
                });
            let seasonal_slug = playlist.slug.clone().filter(|_| playlist.kind == "seasonal");
            let held_by = [
                Some(PinTarget::Playlist(playlist.id.clone())),
                (playlist.kind == "discovery").then_some(PinTarget::WeeklyRadar),
                seasonal_slug.map(PinTarget::SeasonalPack),
                is_drive_priority.then_some(PinTarget::DriveMix),
            ];
            let pins = held_by.into_iter().flatten().filter(|pin| kept.contains(pin)).collect();
            let songs = songs.get(&playlist.id).copied().unwrap_or_default();
            let of_another = is_of_another(playlist.owner.as_deref(), listener.as_deref());
            DesktopPlaylist { playlist, pins, songs, of_another }
        })
        .collect()
}

/// `sql` selects the id of a collection, its saved songs and all of them.
async fn load_saved_songs(core: &SoulbeetCore, sql: &str) -> HashMap<String, SavedSongs> {
    let rows = sqlx::query_as::<_, (String, i64, i64)>(sql).fetch_all(core.pool()).await;
    rows.unwrap_or_default()
        .into_iter()
        .map(|(id, saved, total)| (id, SavedSongs { saved: saved as usize, total: total as usize }))
        .collect()
}

/// The albums of the library, with the songs of those that are kept offline.
pub async fn load_library_albums(
    core: &SoulbeetCore,
    offline_only: bool,
) -> Result<Vec<(LocalAlbum, Option<SavedSongs>)>, String> {
    let pins = load_pinned_targets(core).await;
    let rows = if offline_only {
        sqlx::query_as::<_, LocalAlbum>(
            r#"
            SELECT DISTINCT a.*
            FROM albums a
            INNER JOIN tracks t ON t.album_id = a.id
            INNER JOIN offline_downloads od ON od.track_id = t.id
            ORDER BY a.name COLLATE NOCASE ASC
            LIMIT 200
            "#,
        )
        .fetch_all(core.pool())
        .await
    } else {
        sqlx::query_as::<_, LocalAlbum>(
            "SELECT * FROM albums ORDER BY name COLLATE NOCASE ASC LIMIT 200",
        )
        .fetch_all(core.pool())
        .await
    }
    .map_err(|e| e.to_string())?;

    let songs = load_saved_songs(
        core,
        "SELECT t.album_id, COUNT(d.track_id), COUNT(*)
         FROM offline_pins p JOIN tracks t ON t.album_id = p.target_id
         LEFT JOIN offline_download_status d ON d.track_id = t.id AND d.is_current
         WHERE p.target_kind = 'album' GROUP BY t.album_id",
    )
    .await;
    Ok(rows
        .into_iter()
        .map(|alb| {
            let pinned = pins.contains(&("album".to_string(), alb.id.clone()));
            let kept = pinned.then(|| songs.get(&alb.id).copied().unwrap_or_default());
            (alb, kept)
        })
        .collect())
}

/// One page of local library tracks mapped to [`PlayerTrack`] plus the exact total matching count.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DesktopTrackPage {
    pub tracks: Vec<PlayerTrack>,
    pub total_count: u64,
}

/// The songs that are downloaded or still wait in Discovery.
#[derive(Default)]
pub struct TrackMarks {
    cached_ids: HashSet<String>,
    disc_map: HashMap<String, LocalDiscoveryTrack>,
}

impl TrackMarks {
    pub async fn read(core: &SoulbeetCore) -> Self {
        Self {
            cached_ids: load_cached_track_ids(core).await,
            disc_map: load_pending_discovery_map(core).await,
        }
    }
}

pub async fn load_library_tracks_page(
    core: &SoulbeetCore,
    query: &TrackListQuery,
    marks: &TrackMarks,
) -> Result<DesktopTrackPage, String> {
    let page = core.list_tracks(query).await.map_err(|e| e.to_string())?;
    let tracks = page
        .tracks
        .iter()
        .map(|t| local_track_to_player_track(t, &marks.cached_ids, &marks.disc_map))
        .collect();
    Ok(DesktopTrackPage {
        tracks,
        total_count: page.total_count,
    })
}

pub async fn load_tracks_for_album(core: &SoulbeetCore, album_id: &str) -> Vec<PlayerTrack> {
    songs_of_album(core, album_id).await.0
}

/// The songs, and the numbers of their files, see [`ui::numbers_of_files`].
async fn songs_of_album(
    core: &SoulbeetCore,
    album_id: &str,
) -> (Vec<PlayerTrack>, HashMap<String, u32>) {
    let disc_map = load_pending_discovery_map(core).await;
    let rows = core
        .list_tracks_by_album(album_id)
        .await
        .unwrap_or_default();
    let cached_ids = core
        .auto_browse()
        .offline_track_set_for(rows.iter().map(|track| track.id.as_str()))
        .await
        .unwrap_or_default();
    let number = |number: Option<i64>| number.and_then(|number| u32::try_from(number).ok());
    let files: Vec<_> = (rows.iter())
        .map(|t| {
            (
                t.id.clone(),
                ui::FileNumber {
                    disc: number(t.disc_number),
                    number: number(t.track_number),
                },
            )
        })
        .collect();

    let songs = rows
        .iter()
        .map(|t| local_track_to_player_track(t, &cached_ids, &disc_map))
        .collect();
    (songs, ui::numbers_of_files(&files))
}

pub async fn load_tracks_by_ids(core: &SoulbeetCore, ids: &[String]) -> Vec<PlayerTrack> {
    let rows = core.get_tracks_by_ids(ids).await.unwrap_or_default();
    let disc_map = load_pending_discovery_map(core).await;
    let cached_ids = core
        .auto_browse()
        .offline_track_set_for(ids.iter().map(String::as_str))
        .await
        .unwrap_or_default();
    rows.iter()
        .map(|t| local_track_to_player_track(t, &cached_ids, &disc_map))
        .collect()
}

pub async fn load_tracks_for_playlist(core: &SoulbeetCore, playlist_id: &str) -> Vec<PlayerTrack> {
    let disc_map = load_pending_discovery_map(core).await;
    let rows = client_core::db::list_tracks_for_playlist(core.pool(), playlist_id)
        .await
        .unwrap_or_default();

    let cached_ids = core.auto_browse()
        .offline_track_set_for(rows.iter().map(|track| track.id.as_str()))
        .await.unwrap_or_default();
    rows.iter()
        .map(|t| local_track_to_player_track(t, &cached_ids, &disc_map))
        .collect()
}

pub async fn load_album_detail(
    core: &SoulbeetCore,
    album_id: &str,
) -> Option<(LocalAlbum, bool, Vec<PlayerTrack>, HashMap<String, u32>)> {
    let album = core.get_album(album_id).await.ok().flatten()?;
    let pins = load_pinned_targets(core).await;
    let is_pinned = pins.contains(&("album".to_string(), album.id.clone()));
    let (tracks, numbers) = songs_of_album(core, album_id).await;
    Some((album, is_pinned, tracks, numbers))
}

pub async fn load_library_artists(
    core: &SoulbeetCore,
    offline_only: bool,
) -> Result<Vec<LocalArtist>, String> {
    if offline_only {
        sqlx::query_as::<_, LocalArtist>(
            r#"
            SELECT DISTINCT ar.*
            FROM artists ar
            INNER JOIN tracks t ON t.artist_id = ar.id
            INNER JOIN offline_downloads od ON od.track_id = t.id
            ORDER BY ar.name COLLATE NOCASE ASC
            LIMIT 250
            "#,
        )
        .fetch_all(core.pool())
        .await
    } else {
        sqlx::query_as::<_, LocalArtist>(
            "SELECT * FROM artists ORDER BY name COLLATE NOCASE ASC LIMIT 250",
        )
        .fetch_all(core.pool())
        .await
    }
    .map_err(|e| e.to_string())
}

pub async fn load_artist_detail(
    core: &SoulbeetCore,
    artist_id: &str,
    offline_only: bool,
) -> Option<(LocalArtist, Vec<(LocalAlbum, bool)>, Vec<PlayerTrack>)> {
    let artist = core.get_artist(artist_id).await.ok().flatten()?;
    let pins = load_pinned_targets(core).await;
    let disc_map = load_pending_discovery_map(core).await;

    let (album_rows, mut track_rows, cached_ids) = if offline_only {
        // Album and track credits can differ. Check the union before paging the track list.
        let candidates = sqlx::query_scalar::<_, String>(
            "SELECT t.id FROM tracks t JOIN offline_downloads od ON od.track_id = t.id
             WHERE t.artist_id = ? OR t.album_id IN (SELECT id FROM albums WHERE artist_id = ?)",
        )
        .bind(artist_id)
        .bind(artist_id)
        .fetch_all(core.pool())
        .await
        .ok()?;
        let cached = core
            .auto_browse()
            .offline_track_set_for(candidates.iter().map(String::as_str))
            .await
            .ok()?;
        let available = serde_json::to_string(&cached).ok()?;
        let albums = sqlx::query_as::<_, LocalAlbum>(
            "SELECT * FROM albums WHERE artist_id = ? AND id IN (
                SELECT album_id FROM tracks WHERE id IN (SELECT value FROM json_each(?))
             ) ORDER BY COALESCE(year, 0) DESC, name COLLATE NOCASE ASC",
        )
        .bind(artist_id)
        .bind(&available)
        .fetch_all(core.pool())
        .await
        .ok()?;
        let tracks = sqlx::query_as::<_, LocalTrack>(
            "SELECT * FROM tracks WHERE artist_id = ? AND id IN (SELECT value FROM json_each(?))
             ORDER BY album_name COLLATE NOCASE ASC, COALESCE(disc_number, 1) ASC,
                      COALESCE(track_number, 0) ASC LIMIT 250",
        )
        .bind(artist_id)
        .bind(&available)
        .fetch_all(core.pool())
        .await
        .ok()?;
        (albums, tracks, cached)
    } else {
        let albums = core.list_albums(Some(artist_id)).await.ok()?;
        let tracks = sqlx::query_as::<_, LocalTrack>(
            "SELECT * FROM tracks WHERE artist_id = ?
             ORDER BY album_name COLLATE NOCASE ASC, COALESCE(disc_number, 1) ASC,
                      COALESCE(track_number, 0) ASC LIMIT 250",
        )
        .bind(artist_id)
        .fetch_all(core.pool())
        .await
        .ok()?;
        let cached = core
            .auto_browse()
            .offline_track_set_for(tracks.iter().map(|track| track.id.as_str()))
            .await
            .ok()?;
        (albums, tracks, cached)
    };
    let albums = album_rows
        .into_iter()
        .map(|a| {
            let pinned = pins.contains(&("album".to_string(), a.id.clone()));
            (a, pinned)
        })
        .collect();
    client_core::db::hydrate_tracks_discovery_flags(core.pool(), &mut track_rows)
        .await
        .ok()?;
    let tracks = track_rows
        .iter()
        .map(|t| local_track_to_player_track(t, &cached_ids, &disc_map))
        .collect();

    Some((artist, albums, tracks))
}

const MAX_CONNECT_QUEUE_SONG_IDS: usize = 500;
const MAX_CONNECT_QUEUE_TRACKS: usize = 100;
const MAX_CONNECT_DEVICE_NAME_CHARS: usize = 128;

fn ui_repeat_to_core(mode: RepeatMode) -> CoreConnectRepeatMode {
    match mode {
        RepeatMode::Off => CoreConnectRepeatMode::Off,
        RepeatMode::All => CoreConnectRepeatMode::All,
        RepeatMode::One => CoreConnectRepeatMode::One,
    }
}

fn core_repeat_to_ui(mode: CoreConnectRepeatMode) -> RepeatMode {
    match mode {
        CoreConnectRepeatMode::Off => RepeatMode::Off,
        CoreConnectRepeatMode::All => RepeatMode::All,
        CoreConnectRepeatMode::One => RepeatMode::One,
    }
}

fn shared_repeat_to_ui(mode: SharedConnectRepeatMode) -> RepeatMode {
    match mode {
        SharedConnectRepeatMode::Off => RepeatMode::Off,
        SharedConnectRepeatMode::All => RepeatMode::All,
        SharedConnectRepeatMode::One => RepeatMode::One,
    }
}

fn core_repeat_to_shared(mode: CoreConnectRepeatMode) -> SharedConnectRepeatMode {
    match mode {
        CoreConnectRepeatMode::Off => SharedConnectRepeatMode::Off,
        CoreConnectRepeatMode::All => SharedConnectRepeatMode::All,
        CoreConnectRepeatMode::One => SharedConnectRepeatMode::One,
    }
}

fn shared_repeat_to_core(mode: SharedConnectRepeatMode) -> CoreConnectRepeatMode {
    match mode {
        SharedConnectRepeatMode::Off => CoreConnectRepeatMode::Off,
        SharedConnectRepeatMode::All => CoreConnectRepeatMode::All,
        SharedConnectRepeatMode::One => CoreConnectRepeatMode::One,
    }
}

fn player_track_to_connect_queue_item(track: &PlayerTrack) -> ConnectQueueItemDto {
    ConnectQueueItemDto {
        song_id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone().unwrap_or_default(),
        cover_art_id: track.cover_art_id.clone(),
        duration_ms: track
            .duration_secs
            .map(|s| u64::from(s).saturating_mul(1000))
            .unwrap_or(0),
        suffix: track.suffix.clone(),
        content_type: track.content_type.clone(),
    }
}

fn core_snapshot_to_shared(s: &PlaybackSnapshotDto) -> PlaybackSnapshot {
    PlaybackSnapshot {
        song_id: s.song_id.clone(),
        title: s.title.clone(),
        artist: s.artist.clone(),
        album: s.album.clone(),
        cover_art_id: s.cover_art_id.clone(),
        is_playing: s.is_playing,
        position_ms: s.position_ms,
        duration_ms: s.duration_ms,
        queue_song_ids: s.queue_song_ids.clone(),
        queue_endless: s.queue_endless.clone(),
        queue_index: s.queue_index,
        queue_window_start: s.queue_window_start,
        volume: s.volume,
        is_pending_discovery: s.is_pending_discovery,
        starred: s.starred,
        rating: s.rating,
        active_play: s.active_play.clone(),
        updated_at_unix: s.updated_at_unix,
        updated_at_ms: s.updated_at_ms,
        receipt: s.receipt.clone(),
        moved_away: s.moved_away,
        shuffle: s.shuffle,
        repeat_mode: core_repeat_to_shared(s.repeat_mode),
        muted: s.muted,
        endless: s.endless,
        suffix: s.suffix.clone(),
        content_type: s.content_type.clone(),
        queue_tracks: s
            .queue_tracks
            .iter()
            .map(|q| SharedConnectQueueItem {
                song_id: q.song_id.clone(),
                title: q.title.clone(),
                artist: q.artist.clone(),
                album: q.album.clone(),
                cover_art_id: q.cover_art_id.clone(),
                duration_ms: q.duration_ms,
                suffix: q.suffix.clone(),
                content_type: q.content_type.clone(),
            })
            .collect(),
        queue_tracks_offset: s.queue_tracks_offset,
    }
}

fn shared_snapshot_to_core(s: &PlaybackSnapshot) -> PlaybackSnapshotDto {
    PlaybackSnapshotDto {
        song_id: s.song_id.clone(),
        title: s.title.clone(),
        artist: s.artist.clone(),
        album: s.album.clone(),
        cover_art_id: s.cover_art_id.clone(),
        is_playing: s.is_playing,
        position_ms: s.position_ms,
        duration_ms: s.duration_ms,
        queue_song_ids: s.queue_song_ids.clone(),
        queue_endless: s.queue_endless.clone(),
        queue_index: s.queue_index,
        queue_window_start: s.queue_window_start,
        volume: s.volume,
        is_pending_discovery: s.is_pending_discovery,
        starred: s.starred,
        rating: s.rating,
        active_play: s.active_play.clone(),
        updated_at_unix: s.updated_at_unix,
        updated_at_ms: s.updated_at_ms,
        receipt: s.receipt.clone(),
        moved_away: s.moved_away,
        shuffle: s.shuffle,
        repeat_mode: shared_repeat_to_core(s.repeat_mode),
        muted: s.muted,
        endless: s.endless,
        suffix: s.suffix.clone(),
        content_type: s.content_type.clone(),
        queue_tracks: s
            .queue_tracks
            .iter()
            .map(|q| ConnectQueueItemDto {
                song_id: q.song_id.clone(),
                title: q.title.clone(),
                artist: q.artist.clone(),
                album: q.album.clone(),
                cover_art_id: q.cover_art_id.clone(),
                duration_ms: q.duration_ms,
                suffix: q.suffix.clone(),
                content_type: q.content_type.clone(),
            })
            .collect(),
        queue_tracks_offset: s.queue_tracks_offset,
    }
}

/// Builds a rich Connect 2.0 `PlaybackSnapshotDto` from a `PlayerState` and progress clock,
/// populating millisecond timestamps, playback modes, a 500-item `queue_song_ids` window
/// (`queue_window_start`), and up to 100 `queue_tracks` (`queue_tracks_offset`) around
/// `true_index` so remote controllers can display Up Next and target exact indices immediately.
pub fn build_connect_snapshot_from_state(
    st: &PlayerState,
    pos_secs: f64,
    dur_secs: f64,
    now_ms: i64,
) -> PlaybackSnapshotDto {
    let true_index = if st.queue.is_empty() {
        0
    } else {
        st.queue_index.unwrap_or(0).min(st.queue.len() - 1)
    };

    let queue_window_start = true_index
        .saturating_sub(MAX_CONNECT_QUEUE_SONG_IDS / 2)
        .min(st.queue.len().saturating_sub(MAX_CONNECT_QUEUE_SONG_IDS));
    let queue_index = true_index - queue_window_start;
    let (queue_song_ids, queue_endless) = st.queue[queue_window_start..]
        .iter()
        .take(MAX_CONNECT_QUEUE_SONG_IDS)
        .map(|t| (t.id.clone(), t.origin == QueueItemOrigin::Endless))
        .unzip();

    let (queue_tracks, queue_tracks_offset) = if st.queue.len() <= MAX_CONNECT_QUEUE_TRACKS {
        (
            st.queue
                .iter()
                .map(player_track_to_connect_queue_item)
                .collect(),
            0,
        )
    } else {
        let track_win_start = true_index
            .saturating_sub(20)
            .min(st.queue.len() - MAX_CONNECT_QUEUE_TRACKS);
        let track_win_end = (track_win_start + MAX_CONNECT_QUEUE_TRACKS).min(st.queue.len());
        (
            st.queue[track_win_start..track_win_end]
                .iter()
                .map(player_track_to_connect_queue_item)
                .collect(),
            track_win_start,
        )
    };

    let position_ms = if pos_secs.is_finite() && pos_secs > 0.0 {
        (pos_secs * 1000.0).round() as u64
    } else {
        0
    };
    let duration_ms = if dur_secs.is_finite() && dur_secs > 0.0 {
        (dur_secs * 1000.0).round() as u64
    } else {
        st.current_track
            .as_ref()
            .and_then(|t| t.duration_secs)
            .map(|s| u64::from(s).saturating_mul(1000))
            .unwrap_or(0)
    };

    PlaybackSnapshotDto {
        song_id: st.current_track.as_ref().map(|t| t.id.clone()),
        title: st.current_track.as_ref().map(|t| t.title.clone()),
        artist: st.current_track.as_ref().map(|t| t.artist.clone()),
        album: st.current_track.as_ref().and_then(|t| t.album.clone()),
        cover_art_id: st
            .current_track
            .as_ref()
            .and_then(|t| t.cover_art_id.clone()),
        is_playing: st.status.is_under_way(),
        position_ms,
        duration_ms,
        queue_song_ids,
        queue_endless,
        queue_index,
        queue_window_start,
        volume: if st.volume.is_finite() {
            st.volume.clamp(0.0, 1.0)
        } else {
            1.0
        },
        active_play: None,
        is_pending_discovery: st.current_track.as_ref().is_some_and(PlayerTrack::waits_for_decision),
        starred: st.current_track.as_ref().and_then(PlayerTrack::told_heart),
        rating: st.current_track.as_ref().and_then(PlayerTrack::told_stars),
        updated_at_unix: now_ms / 1000,
        updated_at_ms: now_ms,
        receipt: None,
        moved_away: false,
        shuffle: st.shuffle,
        repeat_mode: ui_repeat_to_core(st.repeat),
        muted: st.muted,
        endless: st.endless,
        suffix: st.current_track.as_ref().and_then(|t| t.suffix.clone()),
        content_type: st
            .current_track
            .as_ref()
            .and_then(|t| t.content_type.clone()),
        queue_tracks,
        queue_tracks_offset,
    }
}

/// Filters out tracks with blank IDs before sending a remote Connect `LoadQueue` command
/// and shifts `start_index` downward for every skipped blank entry preceding it.
pub fn collect_playable_song_ids(tracks: &[PlayerTrack], start_index: usize) -> (Vec<String>, usize) {
    let mut ids = Vec::with_capacity(tracks.len());
    let mut skipped_before = 0usize;
    for (idx, t) in tracks.iter().enumerate() {
        if t.id.trim().is_empty() {
            if idx < start_index {
                skipped_before += 1;
            }
        } else {
            ids.push(t.id.clone());
        }
    }
    if ids.is_empty() {
        return (ids, 0);
    }
    let resolved_start = start_index
        .saturating_sub(skipped_before)
        .min(ids.len() - 1);
    (ids, resolved_start)
}

/// Returns `Some(remote_device_id)` when Desktop should auto-enter Remote Control Mode for
/// an active sibling device. Idle/empty sibling devices (not playing and no loaded `song_id`)
/// do not hijack local idle state.
pub fn should_auto_enter_remote_control(
    devices: &[ConnectDevice],
    active_device_id: Option<&str>,
    local_device_id: &str,
    local_is_active: bool,
    left: &ui::LeftDevices,
) -> Option<String> {
    if local_is_active {
        return None;
    }
    let remote_id = active_device_id?;
    if remote_id == local_device_id || left.has(remote_id) {
        return None;
    }
    let remote_has_session = devices.iter().any(|dev| {
        dev.device_id == remote_id
            && dev.snapshot.as_ref().is_some_and(|s| {
                !s.is_unanswered()
                    && (s.is_playing
                        || s.song_id.as_deref().is_some_and(|id| !id.trim().is_empty()))
            })
    });
    remote_has_session.then(|| remote_id.to_string())
}

/// Resolves the `PlaybackSnapshotDto` to transfer when the user initiates `TransferTo`.
/// When Desktop is currently in Remote Control Mode (`controlled_device_id == Some(source_id)`),
/// takes the controlled source device's full snapshot interpolated to `now_ms` instead of the
/// windowed mirrored `PlayerState`.
pub fn resolve_transfer_snapshot(
    devices: &[ConnectDevice],
    controlled_device_id: Option<&str>,
    local_state: &PlayerState,
    pos_secs: f64,
    dur_secs: f64,
    now_ms: i64,
) -> PlaybackSnapshotDto {
    if let Some(source_id) = controlled_device_id {
        if let Some(mut src) = devices
            .iter()
            .find(|d| d.device_id == source_id)
            .and_then(|d| d.snapshot.clone())
        {
            src.position_ms = src.interpolated_position_ms(now_ms);
            src.updated_at_ms = now_ms;
            src.updated_at_unix = now_ms / 1000;
            return shared_snapshot_to_core(&src);
        }
    }
    build_connect_snapshot_from_state(local_state, pos_secs, dur_secs, now_ms)
}

#[allow(clippy::too_many_arguments)]
fn connect_queue_item_to_player_track(
    song_id: &str,
    title: &str,
    artist: &str,
    album: &str,
    cover_art_id: Option<&str>,
    duration_ms: u64,
    is_discovery: bool,
    suffix: Option<&str>,
    content_type: Option<&str>,
) -> PlayerTrack {
    let cover_id = cover_art_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let trimmed_album = album.trim();
    PlayerTrack {
        id: song_id.to_string(),
        title: if title.trim().is_empty() {
            "Unknown Track".to_string()
        } else {
            title.to_string()
        },
        artist: if artist.trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            artist.to_string()
        },
        album: (!trimmed_album.is_empty()).then(|| trimmed_album.to_string()),
        cover_art_url: desktop_cover_art_url(cover_id.as_deref()),
        cover_art_id: cover_id,
        duration_secs: (duration_ms > 0).then_some((duration_ms / 1000) as u32),
        is_discovery,
        suffix: suffix
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        content_type: content_type
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        origin: QueueItemOrigin::Manual,
        untold: Untold { heart: true, stars: true },
        ..Default::default()
    }
}

/// Converts a remote device's `PlaybackSnapshot` into mirrored `(queue, queue_index, current_track,
/// queue_offset)` for Desktop's Remote Control Mode. Uses explicit `queue_tracks_offset` and
/// `active_queue_track_row()` directly when present, falling back to the legacy `0/0` window
/// heuristic only for older senders that omit `queue_tracks_offset`.
pub fn build_mirrored_remote_queue(
    snap: &PlaybackSnapshot,
) -> (Vec<PlayerTrack>, Option<usize>, Option<PlayerTrack>, usize) {
    if !snap.queue_tracks.is_empty() {
        let mut queue: Vec<PlayerTrack> = snap
            .queue_tracks
            .iter()
            .map(|item| {
                connect_queue_item_to_player_track(
                    &item.song_id,
                    &item.title,
                    &item.artist,
                    &item.album,
                    item.cover_art_id.as_deref(),
                    item.duration_ms,
                    false,
                    item.suffix.as_deref(),
                    item.content_type.as_deref(),
                )
            })
            .collect();

        let has_explicit_offsets = snap.queue_tracks_offset > 0 || snap.queue_window_start > 0;
        let is_legacy_unoffset_window = !has_explicit_offsets
            && !snap.queue_song_ids.is_empty()
            && snap.queue_tracks.len() < snap.queue_song_ids.len()
            && snap.queue_song_ids.first() != snap.queue_tracks.first().map(|t| &t.song_id);

        let (offset, rel_idx) = if !is_legacy_unoffset_window {
            let row = snap.active_queue_track_row().unwrap_or_else(|| {
                if let Some(ref sid) = snap.song_id {
                    if let Some(pos) = queue.iter().position(|t| t.id == *sid) {
                        return pos;
                    }
                }
                snap.true_queue_index()
                    .saturating_sub(snap.queue_tracks_offset)
                    .min(queue.len() - 1)
            });
            (snap.queue_tracks_offset, row)
        } else {
            let win_len = snap.queue_tracks.len();
            let max_start = snap.queue_song_ids.len().saturating_sub(win_len);
            let mut matched: Option<(usize, usize)> = None;
            for start in 0..=max_start {
                if snap.queue_index >= start
                    && snap.queue_index < start + win_len
                    && snap.queue_song_ids[start] == snap.queue_tracks[0].song_id
                    && snap.queue_song_ids[snap.queue_index]
                        == snap.queue_tracks[snap.queue_index - start].song_id
                {
                    let all_match = snap
                        .queue_tracks
                        .iter()
                        .enumerate()
                        .all(|(i, item)| snap.queue_song_ids.get(start + i) == Some(&item.song_id));
                    if all_match {
                        matched = Some((start, snap.queue_index - start));
                        break;
                    }
                }
            }
            matched.unwrap_or_else(|| {
                if let Some(ref sid) = snap.song_id {
                    if let Some(pos) = queue.iter().position(|t| t.id == *sid) {
                        return (snap.queue_index.saturating_sub(pos), pos);
                    }
                }
                (0, snap.queue_index.min(queue.len() - 1))
            })
        };

        for (row, track) in queue.iter_mut().enumerate() {
            if let Some(slot) = offset.saturating_add(row).checked_sub(snap.queue_window_start) {
                track.origin = ui::connect_queue_origin(&snap.queue_endless, slot);
            }
        }
        if let Some(cur) = queue.get_mut(rel_idx) {
            if snap.is_pending_discovery {
                cur.is_discovery = true;
            }
            if cur.suffix.is_none() {
                cur.suffix = snap.suffix.clone();
            }
            if cur.content_type.is_none() {
                cur.content_type = snap.content_type.clone();
            }
        }
        let current = queue.get(rel_idx).cloned();
        return (queue, Some(rel_idx), current, offset);
    }

    if let Some(sid) = snap
        .song_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut track = connect_queue_item_to_player_track(
            sid,
            snap.title.as_deref().unwrap_or(""),
            snap.artist.as_deref().unwrap_or(""),
            snap.album.as_deref().unwrap_or(""),
            snap.cover_art_id.as_deref(),
            snap.duration_ms,
            snap.is_pending_discovery,
            snap.suffix.as_deref(),
            snap.content_type.as_deref(),
        );
        track.origin = ui::connect_queue_origin(&snap.queue_endless, snap.queue_index);
        return (vec![track.clone()], Some(0), Some(track), 0);
    }

    (Vec::new(), None, None, 0)
}

/// Snapshot of Desktop's local player state preserved while Remote Control Mode mirrors a sibling
/// device into `PlayerContext`, so switching back to Local restores the user's local queue cleanly.
#[derive(Debug, Clone)]
pub struct SavedLocalPlayerState {
    pub state: PlayerState,
    pub position_secs: f64,
    pub duration_secs: f64,
    /// The song that mpv may still hold.
    loaded_song: Option<String>,
    gone_before: ui::GoneBefore,
}

impl SavedLocalPlayerState {
    fn new(state: PlayerState, position_secs: f64, duration_secs: f64) -> Self {
        let loaded_song = state.current_track.as_ref().map(|track| track.id.clone());
        Self { state, position_secs, duration_secs, loaded_song, gone_before: Default::default() }
    }

    fn take_out(&mut self, song_id: &str) {
        if let Some(command) = self.state.without_dropped(song_id) {
            self.state.apply_local_command(&command, &mut self.position_secs, &mut self.duration_secs);
        }
    }

    /// Another song stands here now than the one mpv holds.
    fn needs_another_song(&self) -> bool {
        self.state.current_track.as_ref().map(|track| &track.id) != self.loaded_song.as_ref()
    }
}

pub fn convert_connect_devices(devices: &[ConnectDeviceDto]) -> Vec<ConnectDevice> {
    devices
        .iter()
        .map(|d| ConnectDevice {
            device_id: d.device_id.clone(),
            name: d.name.clone(),
            platform: match d.platform {
                CoreDevicePlatform::Web => SharedDevicePlatform::Web,
                CoreDevicePlatform::Desktop => SharedDevicePlatform::Desktop,
                CoreDevicePlatform::Android => SharedDevicePlatform::Android,
                CoreDevicePlatform::AndroidAuto => SharedDevicePlatform::AndroidAuto,
            },
            is_active: d.is_active,
            last_seen_unix: d.last_seen_unix,
            snapshot: d.snapshot.as_ref().map(core_snapshot_to_shared),
        })
        .collect()
}

/// Compares two Connect device slices ignoring volatile keepalive timestamps (`last_seen_unix`
/// and snapshot `updated_at_unix`) so periodic heartbeats do not cause redundant re-renders.
pub fn connect_devices_visibly_equal(a: &[ConnectDevice], b: &[ConnectDevice]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.device_id == y.device_id
                && x.name == y.name
                && x.platform == y.platform
                && x.is_active == y.is_active
                && match (x.snapshot.as_ref(), y.snapshot.as_ref()) {
                    (None, None) => true,
                    (Some(sx), Some(sy)) => {
                        sx.song_id == sy.song_id
                            && sx.title == sy.title
                            && sx.artist == sy.artist
                            && sx.album == sy.album
                            && sx.cover_art_id == sy.cover_art_id
                            && sx.is_playing == sy.is_playing
                            && sx.position_ms == sy.position_ms
                            && sx.duration_ms == sy.duration_ms
                            && sx.queue_song_ids == sy.queue_song_ids
                            && sx.queue_endless == sy.queue_endless
                            && sx.queue_index == sy.queue_index
                            && sx.queue_window_start == sy.queue_window_start
                            && sx.volume.to_bits() == sy.volume.to_bits()
                            && sx.is_pending_discovery == sy.is_pending_discovery
                            && sx.starred == sy.starred
                            && sx.rating == sy.rating
                            && sx.active_play == sy.active_play
                            && sx.shuffle == sy.shuffle
                            && sx.repeat_mode == sy.repeat_mode
                            && sx.muted == sy.muted
                            && sx.endless == sy.endless
                            && sx.suffix == sy.suffix
                            && sx.content_type == sy.content_type
                            && sx.receipt == sy.receipt
                            && sx.queue_tracks == sy.queue_tracks
                            && sx.queue_tracks_offset == sy.queue_tracks_offset
                            && (!sx.is_playing || sx.updated_at_ms == sy.updated_at_ms)
                    }
                    _ => false,
                }
        })
}


type Ending = Shared<LocalBoxFuture<'static, ()>>;

// Setup and the shell unmount each other. Account work belongs to their shared provider.
#[derive(Default)]
struct AccountTasks {
    generation: watch::Sender<u64>,
    cleanup: Option<watch::Receiver<bool>>,
    /// What closing the app still waits for.
    ending: Option<Ending>,
}

impl AccountTasks {
    fn invalidate(&self) {
        self.generation.send_modify(|g| *g = g.wrapping_add(1));
    }

    fn run(owner: Signal<Self>, work: impl std::future::Future<Output = ()> + 'static) {
        // The start of a task hands it from call to call, and a sync is too large for that.
        let work = Box::pin(work);
        let mut generation = owner.peek().generation.subscribe();
        let cleanup = owner.peek().cleanup.clone();
        dioxus::core::Runtime::current().in_scope(owner.origin_scope(), || {
            spawn(async move {
                tokio::select! {
                    biased;
                    _ = generation.changed() => {}
                    _ = async {
                        if let Some(mut pending) = cleanup {
                            let _ = pending.wait_for(|done| *done).await;
                        }
                        work.await;
                    } => {}
                }
            });
        });
    }

    /// What `work` comes to, or None if its account signs out before. It goes no further then.
    async fn while_signed_in<T>(
        owner: Signal<Self>,
        work: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        let mut generation = owner.peek().generation.subscribe();
        tokio::select! {
            biased;
            _ = generation.changed() => None,
            done = work => Some(done),
        }
    }

    /// Ends the session. `then` only follows while the app stays open.
    fn finish<T: 'static>(
        mut owner: Signal<Self>,
        work: impl std::future::Future<Output = T> + 'static,
        then: impl FnOnce(T) + 'static,
    ) {
        let work = Box::pin(work);
        owner.peek().invalidate();
        let (done, pending) = watch::channel(false);
        let (send, result) = tokio::sync::oneshot::channel();
        let earlier = owner.peek().ending.clone();
        let ending = async move {
            if let Some(earlier) = earlier {
                earlier.await;
            }
            let _ = send.send(work.await);
        };
        let ending = ending.boxed_local().shared();
        let previous = owner.with_mut(|tasks| {
            tasks.ending = Some(ending.clone());
            tasks.cleanup.replace(pending)
        });
        dioxus::core::Runtime::current().in_scope(owner.origin_scope(), || {
            spawn(async move {
                if let Some(mut pending) = previous {
                    let _ = pending.wait_for(|done| *done).await;
                }
                ending.await;
                if let Ok(result) = result.await {
                    then(result);
                }
                done.send_replace(true);
            });
        });
    }

    /// The end of the session as far as it is still running, for [`LAST_LIMIT`] at most.
    fn ending(&self) -> impl std::future::Future<Output = ()> {
        let ending = self.ending.clone();
        async move {
            if let Some(ending) = ending {
                let _ = tokio::time::timeout(LAST_LIMIT, ending).await;
            }
        }
    }
}

/// One change of a playlist at a time. It goes on when the page that asked for it is gone.
fn run_playlist_change(
    account: Signal<AccountTasks>,
    mut mutating: Signal<bool>,
    change: impl std::future::Future<Output = ()> + 'static,
) {
    mutating.set(true);
    AccountTasks::run(account, async move {
        change.await;
        mutating.set(false);
    });
}

/// A callback for a task that can outlive its component: without the component nothing happens.
fn while_mounted<T: 'static>(then: Option<EventHandler<T>>) -> impl FnOnce(T) {
    let (tell, told) = tokio::sync::oneshot::channel();
    if let Some(then) = then {
        spawn(async move {
            if let Ok(what) = told.await {
                then.call(what);
            }
        });
    }
    move |what| {
        let _ = tell.send(what);
    }
}

/// A slower save must never put an earlier queue back after a seek or Clear.
/// Assign revisions synchronously, before scheduling any database work.
#[derive(Default)]
struct SessionWrites {
    revision: AtomicU64,
    completed: watch::Sender<(u64, bool)>,
    writer: tokio::sync::Mutex<()>,
    shutdown: std::sync::OnceLock<()>,
}

impl SessionWrites {
    fn submit(
        self: &Arc<Self>,
        core: Arc<SoulbeetCore>,
        session: PersistedPlaybackSession,
    ) -> tokio::task::JoinHandle<()> {
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        let writes = self.clone();
        tokio::spawn(async move {
            let _guard = writes.writer.lock().await;
            if writes.revision.load(Ordering::SeqCst) == revision {
                let result = core.save_playback_session(&session).await;
                writes.completed.send_replace((revision, result.is_ok()));
                if let Err(err) = result {
                    tracing::warn!("Failed to save desktop playback session: {err}");
                }
            }
        })
    }

    fn saved(&self) -> impl std::future::Future<Output = bool> + 'static {
        let revision = self.revision.load(Ordering::SeqCst);
        let mut completed = self.completed.subscribe();
        async move {
            revision > 0 && completed
                .wait_for(|&(done, _)| done >= revision)
                .await
                .is_ok_and(|status| status.1)
        }
    }

    fn finish(&self, final_write: impl FnOnce() -> Option<tokio::task::JoinHandle<()>>) {
        self.shutdown.get_or_init(|| {
            if let Some(save) = final_write() {
                let result = tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(save)
                });
                if let Err(err) = result {
                    tracing::warn!("Failed to finish desktop playback session save: {err}");
                }
            }
        });
    }
}

fn needs_exit_checkpoint(status: &PlaybackStatus) -> bool {
    matches!(status, PlaybackStatus::Playing | PlaybackStatus::Buffering)
}

fn desktop_session(state: &PlayerState, position_secs: f64) -> PersistedPlaybackSession {
    PersistedPlaybackSession {
        active_play: None,
        queue_track_ids: state.queue.iter().map(|t| t.id.clone()).collect(),
        current_index: state.queue_index.unwrap_or(0),
        position_ms: if state.current_track.is_some() && position_secs.is_finite() {
            (position_secs * 1000.0).round() as u64
        } else {
            0
        },
        is_playing: state.current_track.is_some() && state.status.is_active(),
        source_label: state.current_track.as_ref().and_then(|t| t.album.clone()),
        shuffle_order: state
            .shuffle_order_snapshot()
            .into_iter()
            .map(|idx| idx as u32)
            .collect(),
        endless_indices: state
            .queue
            .iter()
            .enumerate()
            .filter(|(_, track)| track.origin == QueueItemOrigin::Endless)
            .map(|(idx, _)| idx as u32)
            .collect(),
        pick_indices: Vec::new(),
        updated_at: Utc::now().timestamp(),
    }
}

async fn load_session_tracks(
    core: &SoulbeetCore,
    ids: &[String],
) -> Result<HashMap<String, PlayerTrack>, CoreError> {
    let tracks = core.get_tracks_by_ids(ids).await?;
    let disc = load_pending_discovery_map(core).await;
    let cached = core
        .auto_browse()
        .offline_track_set_for(ids.iter().map(String::as_str))
        .await?;
    let offline = core.is_offline_only();
    Ok(tracks
        .into_iter()
        .filter(|t| !offline || cached.contains(&t.id))
        .map(|t| {
            let track = local_track_to_player_track(&t, &cached, &disc);
            (t.id, track)
        })
        .collect())
}

/// Remap by queue slot, including repeated songs. If the current song disappeared,
/// start its neighbour at the beginning instead of seeking into a different song.
fn restore_desktop_session(
    state: &mut PlayerState,
    session: &PersistedPlaybackSession,
    mut resolve: impl FnMut(&str) -> Option<PlayerTrack>,
) -> Option<(PlayerTrack, f64)> {
    let mut queue = Vec::new();
    let mut slots = vec![None; session.queue_track_ids.len()];
    let endless: HashSet<_> = session.endless_indices.iter().copied().collect();
    for (old, id) in session.queue_track_ids.iter().enumerate() {
        if let Some(mut track) = resolve(id) {
            if endless.contains(&(old as u32)) {
                track.origin = QueueItemOrigin::Endless;
            }
            slots[old] = Some(queue.len());
            queue.push(track);
        }
    }
    // Choose the next playable occurrence in listening order, then the nearest
    // predecessor. A removed raw slot need not be adjacent to either in shuffle.
    let mut order: Vec<_> = session.shuffle_order.iter().map(|&i| i as usize).collect();
    let mut seen = HashSet::new();
    let shuffled = !order.is_empty()
        && order.len() == slots.len()
        && order.iter().all(|&i| i < slots.len() && seen.insert(i));
    if !shuffled {
        order = (0..slots.len()).collect();
    }
    let cursor = order
        .iter()
        .position(|&i| i == session.current_index)
        .unwrap_or(order.len());
    let idx = order[cursor..]
        .iter()
        .chain(order[..cursor].iter().rev())
        .find_map(|&i| slots[i])?;
    let position = if slots
        .get(session.current_index)
        .is_some_and(Option::is_some)
    {
        session.position_ms as f64 / 1000.0
    } else {
        0.0
    };
    let order: Vec<_> = order.into_iter().filter_map(|i| slots[i]).collect();
    state.shuffle = shuffled;
    state.hydrate_restored_session_with_shuffle_order(
        queue,
        idx,
        PlaybackStatus::Paused,
        Some(&order),
    );
    Some((state.current_track.clone()?, position))
}

#[derive(Default)]
struct PinDownloads {
    serial: tokio::sync::Mutex<()>,
    active: Mutex<Option<PinTarget>>,
    cancelled: AtomicBool,
    /// When songs that failed are asked for again.
    retry_at: Mutex<Option<i64>>,
}

impl PinDownloads {
    fn is_loading(&self) -> bool {
        self.serial.try_lock().is_err()
    }

    // The serial lock spans network I/O. Cancellation must never wait for it.
    fn cancel(&self, target: Option<&PinTarget>) {
        let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if target.is_none() || active.as_ref() == target {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Call while holding `serial`. Register cancellation before the first
    /// await so unpinning while SQLite checks a large collection also wins.
    /// Answers how many songs came in and how the collection stands, `None` when it was stopped.
    async fn download_pinned_tracks(
        &self,
        core: &SoulbeetCore,
        target: &PinTarget,
        mut left: impl FnMut(usize),
    ) -> Result<Option<(usize, PendingPin)>, CoreError> {
        {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            *active = Some(target.clone());
            self.cancelled.store(false, Ordering::Relaxed);
        }
        let pending = core.cache().pending_manual_pin_tracks(target).await?;
        let (_, source) = target.as_db_pair();
        let mut completed = 0;
        for id in &pending.due {
            // A try that the listener did not ask for leaves the sign of an incomplete copy alone.
            if !pending.incomplete {
                left(pending.missing.len() - completed);
            }
            if self.cancelled.load(Ordering::Relaxed) || core.is_offline_only() {
                return Ok(None);
            }
            // The collection owns the pin. Never create an additional song pin.
            match core
                .download_track_cancellable(
                    id,
                    &AudioQualityProfile::LosslessFlac,
                    false,
                    Some(&source),
                    &self.cancelled,
                )
                .await
            {
                Ok(_) => completed += 1,
                Err(_) if self.cancelled.load(Ordering::Relaxed) => return Ok(None),
                Err(err @ CoreError::AudioStorageFull) => return Err(err),
                Err(err) if err.server_is_away() => return Err(err),
                Err(err) => tracing::warn!("Failed to download pinned track {id}: {err}"),
            }
        }
        let pending = core.cache().pending_manual_pin_tracks(target).await?;
        Ok((!self.cancelled.load(Ordering::Relaxed)).then_some((completed, pending)))
    }
}

/// A song of the catalog on its way to the library, found again by the server's `request_id`.
#[derive(Clone, Debug)]
pub struct ActiveAcquireRequest {
    pub row_key: String,
    pub remote: RemoteCatalogTrack,
    /// What was chosen to play when it was asked for. It plays only while that is still so, and
    /// never when it is none.
    pub plays: Option<(u64, Option<String>)>,
    /// What it downloads as, the last one first. The rows of a download carry its job.
    pub jobs: Vec<String>,
    /// Its end was missed, and nobody can say what became of it. News that still comes counts.
    pub is_unconfirmed: bool,
}

/// A song from the catalog that the server did not start, found no source for or knows nothing of,
/// and why.
#[derive(Clone, Debug, PartialEq)]
pub struct RefusedAcquire {
    pub remote: RemoteCatalogTrack,
    pub refusal: AcquireRefusal,
    /// It is being asked for again.
    pub is_asked: bool,
    /// What it was to download as, where the server had started it.
    pub jobs: Vec<String>,
}

fn is_listed(jobs: &[String], list: &TransferSnapshot) -> bool {
    let mut rows = list.cards.iter().flat_map(|card| &card.rows);
    rows.any(|row| row.job_id.as_ref().is_some_and(|job| jobs.contains(job)))
}

/// The songs of the catalog that the server was asked for.
#[derive(Clone, Copy)]
struct AskedSongs {
    badges: Signal<HashMap<String, AcquireStageBadge>>,
    refused: Signal<HashMap<String, RefusedAcquire>>,
    active: Signal<HashMap<String, ActiveAcquireRequest>>,
    early: Signal<PendingAcquireEventBuffer>,
    /// Goes up when all are forgotten. An answer to an earlier one is for nobody.
    session: Signal<u64>,
}

impl AskedSongs {
    /// False when the song is being asked for or on its way already.
    fn ask(mut self, key: &str) -> bool {
        if !begin_acquire(&mut self.badges.write(), key) {
            return false;
        }
        if let Some(refused) = self.refused.write().get_mut(key) {
            refused.is_asked = true;
        }
        // What is still heard of an earlier request says nothing about this one.
        (self.active.write()).retain(|_, earlier| earlier.row_key != key);
        true
    }

    /// Waits for the answer to the song, also when the page it was asked for on is left.
    fn send<F>(
        mut self,
        key: String,
        remote: RemoteCatalogTrack,
        answer: impl std::future::Future<Output = Result<AcquireAndPlayResponse, AcquireRefusal>> + 'static,
        accepted: impl FnOnce(AcquireAndPlayResponse) -> F + 'static,
    ) where
        F: std::future::Future<Output = ()> + 'static,
    {
        let session = *self.session.peek();
        spawn_studio_task(self.badges, async move {
            let answer = answer.await;
            if *self.session.peek() != session {
                return;
            }
            match answer {
                Ok(response) => {
                    self.refused.write().remove(&key);
                    accepted(response).await;
                }
                Err(refusal) => self.refuse(key, remote, refusal, vec![]),
            }
        });
    }

    /// Its row in Search and in Transfers says why there is no download of it.
    fn refuse(
        mut self,
        key: String,
        remote: RemoteCatalogTrack,
        refusal: AcquireRefusal,
        jobs: Vec<String>,
    ) {
        let message = Some(refusal.reason.clone());
        let badge = AcquireStageBadge::Failed { message };
        self.badges.write().insert(key.clone(), badge);
        let refused = RefusedAcquire {
            remote,
            refusal,
            is_asked: false,
            jobs,
        };
        self.refused.write().insert(key, refused);
    }

    /// What the server tells of a song on its way. Each end of one goes by here, seen or missed,
    /// and comes back.
    fn follow(
        mut self,
        request_id: &str,
        stage: &AcquireAndPlayStage,
        list: &TransferSnapshot,
        t: ui::Translator,
    ) -> Option<SongEnd> {
        let request = self.active.peek().get(request_id).cloned()?;
        let end = missed_request::end_of(t, stage);
        if end.is_some() {
            self.active.write().remove(request_id);
        }
        if request.is_unconfirmed {
            self.refused.write().remove(&request.row_key);
        }
        match &end {
            Some(SongEnd::Fail(refusal)) => {
                self.refuse(request.row_key, request.remote, refusal.clone(), request.jobs);
                self.leave_to(list);
            }
            Some(SongEnd::Choose) => {
                let message = Some(t.search_toast_no_match(&request.remote.title));
                let badge = AcquireStageBadge::NeedsManualChoice { message };
                self.badges.write().insert(request.row_key, badge);
            }
            // It is on its way until the library was read, or it could be asked for a second time.
            Some(SongEnd::Play { .. } | SongEnd::Show) => {
                self.badges.write().insert(request.row_key, AcquireStageBadge::Indexing);
            }
            Some(SongEnd::Listed) => {
                self.badges.write().remove(&request.row_key);
            }
            None => {
                if let Some(request) = self.active.write().get_mut(request_id) {
                    request.is_unconfirmed = false;
                    if let AcquireAndPlayStage::Acquiring { job_id: Some(job), .. } = stage {
                        request.jobs.retain(|known| known != job);
                        request.jobs.insert(0, job.clone());
                    }
                }
                if let Some(badge) = AcquireStageBadge::from_stage_localized(stage, t) {
                    self.badges.write().insert(request.row_key, badge);
                }
            }
        }
        match end {
            // Its listener was told that nobody knows, and has gone on.
            Some(SongEnd::Play { .. }) if request.is_unconfirmed => Some(SongEnd::Show),
            end => end,
        }
    }

    /// Nobody could say what became of the song.
    fn doubt(mut self, request_id: &str, list: &TransferSnapshot, t: ui::Translator) {
        let Some(request) = self.active.peek().get(request_id).cloned() else {
            return;
        };
        if let Some(request) = self.active.write().get_mut(request_id) {
            request.is_unconfirmed = true;
        }
        let refusal = missed_request::not_confirmed(t, &request.remote.title);
        self.refuse(request.row_key, request.remote, refusal, request.jobs);
        self.leave_to(list);
    }

    /// A song whose download the list has is on it as that, also once that row is taken off.
    fn leave_to(mut self, list: &TransferSnapshot) {
        let is_there = |song: &RefusedAcquire| is_listed(&song.jobs, list);
        if self.refused.peek().values().any(is_there) {
            self.refused.write().retain(|_, song| !is_there(song));
        }
        let is_known = |song: &ActiveAcquireRequest| song.is_unconfirmed && is_listed(&song.jobs, list);
        let known: Vec<String> = (self.active.peek().values())
            .filter(|song| is_known(song))
            .map(|song| song.row_key.clone())
            .collect();
        if !known.is_empty() {
            self.active.write().retain(|_, song| !is_known(song));
            self.badges.write().retain(|key, _| !known.contains(key));
        }
    }

    /// How far a song is, with its job, and whether nobody could confirm its end.
    fn in_search(self, key: &str) -> Option<(AcquireStageBadge, Option<String>, bool)> {
        let badge = self.badges.read().get(key).cloned()?;
        let active = self.active.read();
        let request = active.values().find(|request| request.row_key == key);
        let job = request.and_then(|request| request.jobs.first().cloned());
        Some((badge, job, request.is_some_and(|request| request.is_unconfirmed)))
    }

    fn dismiss(mut self, key: &str) {
        let is_over = (self.refused.peek().get(key)).is_some_and(|refused| !refused.is_asked);
        if is_over {
            self.refused.write().remove(key);
            self.badges.write().remove(key);
            self.active.write().retain(|_, song| song.row_key != key);
        }
    }

    fn forget_all(mut self) {
        *self.session.write() += 1;
        self.badges.write().clear();
        self.refused.write().clear();
        self.active.write().clear();
        self.early.write().clear();
    }
}

/// The songs that were asked for and have no download on the list yet.
fn songs_on_their_way<'a>(
    active: &'a HashMap<String, ActiveAcquireRequest>,
    list: &TransferSnapshot,
) -> Vec<&'a ActiveAcquireRequest> {
    (active.values())
        .filter(|song| !song.is_unconfirmed && !is_listed(&song.jobs, list))
        .collect()
}

fn acquire_rows(
    refused: &HashMap<String, RefusedAcquire>,
    on_their_way: Vec<&ActiveAcquireRequest>,
    badges: &HashMap<String, AcquireStageBadge>,
    waiting: &[WaitingRequest],
) -> Vec<AcquireTransferRow> {
    let asked_again: Vec<&RemoteCatalogTrack> = (on_their_way.iter().map(|song| &song.remote))
        .chain(refused.values().map(|song| &song.remote))
        .collect();
    let waiting_rows = waiting_rows(waiting, &asked_again);
    let on_their_way = on_their_way.into_iter().map(|song| {
        let (stage, service) = match badges.get(&song.row_key) {
            Some(AcquireStageBadge::Importing | AcquireStageBadge::Indexing) => {
                (AcquireStage::Adding, None)
            }
            Some(AcquireStageBadge::Acquiring { label }) => {
                (AcquireStage::Downloading, label.clone())
            }
            _ => (AcquireStage::Downloading, None),
        };
        AcquireTransferRow {
            key: song.row_key.clone(),
            title: song.remote.title.clone(),
            artist: song.remote.artist.clone(),
            stage,
            service,
            job_id: song.jobs.first().cloned(),
            is_album: false,
        }
    });
    let mut rows: Vec<AcquireTransferRow> = (refused.iter())
        .map(|(key, song)| {
            let reason = song.refusal.reason.clone();
            let told = (song.refusal.failure.as_ref())
                .map(|failure| failure.message.clone())
                .filter(|said| !said.is_empty());
            let query = song_query(&song.remote);
            AcquireTransferRow {
                key: key.clone(),
                title: song.remote.title.clone(),
                artist: song.remote.artist.clone(),
                stage: match song.is_asked {
                    true => AcquireStage::AskedAgain { reason, told },
                    false => AcquireStage::Failed {
                        reason,
                        told,
                        can_pick_source: waiting.iter().any(|request| request.is_for(&query)),
                    },
                },
                service: None,
                job_id: song.jobs.first().cloned(),
                is_album: false,
            }
        })
        .chain(on_their_way)
        .chain(waiting_rows)
        .collect();
    rows.sort_by(|a, b| (&a.title, &a.key).cmp(&(&b.title, &b.key)));
    rows
}

/// Until the app has opened its files and asks for the list, that is about to happen.
fn shown_freshness(is_wanted: bool, told: Freshness, is_refused: bool) -> Freshness {
    match told {
        _ if !is_wanted => Freshness::Off,
        Freshness::Off if !is_refused => Freshness::Asking,
        told => told,
    }
}

/// Whether a song that is there now may start: only where it was asked for, and not over music the
/// listener chose since.
fn may_play(asked: Option<&(u64, Option<String>)>, now: &(u64, Option<String>)) -> bool {
    asked == Some(now)
}

/// Whether the server has to be asked for the song: not while it is on its way.
fn begin_acquire(stages: &mut HashMap<String, AcquireStageBadge>, row_key: &str) -> bool {
    if stages.get(row_key).is_some_and(AcquireStageBadge::is_in_flight) {
        return false;
    }
    let badge = AcquireStageBadge::Acquiring { label: None };
    stages.insert(row_key.to_string(), badge);
    true
}

/// The one request that brings a song of the catalog.
fn song_request(
    client: &reqwest::Client,
    base: &str,
    auth: Option<SoulbeetAuth>,
    remote: &RemoteCatalogTrack,
    play: bool,
) -> reqwest::RequestBuilder {
    let said = |text: &str| Some(text.to_string()).filter(|text| !text.trim().is_empty());
    let payload = AcquireAndPlayRequest {
        artist: remote.artist.clone(),
        title: remote.title.clone(),
        album: said(&remote.album),
        recording_mbid: said(&remote.mbid),
        release_mbid: remote.release_mbid.as_deref().and_then(said),
        duration_s: (remote.duration_secs > 0).then_some(remote.duration_secs),
        // A song that is wanted at once comes from the fastest source.
        prefer_fast: play,
        play_now: Some(play),
        key: remote.key.clone(),
        disc: remote.disc,
        position: remote.position,
    };
    let request = client
        .post(format!("{}/api/acquire-and-play", base.trim_end_matches('/')))
        .json(&serde_json::json!({ "req": payload }));
    match auth {
        Some(auth) => {
            let (name, value) = auth.header_name_and_value();
            request.header(name, value)
        }
        None => request,
    }
}

fn resolve_mpv_start_position(
    initial_start_position_secs: Option<f64>,
    initial_seek_gen: u64,
    current_seek_gen: u64,
    current_position_secs: f64,
) -> Option<f64> {
    if current_seek_gen != initial_seek_gen && current_position_secs.is_finite() {
        let clamped = current_position_secs.max(0.0);
        (clamped > 0.0).then_some(clamped)
    } else {
        initial_start_position_secs
    }
}

/// Network loaders subscribe to these settings so volume changes do not restart requests.
#[derive(Clone, PartialEq)]
pub(crate) struct DesktopServer {
    pub offline_only: bool,
    pub base_url: Option<String>,
    pub auth: Option<SoulbeetAuth>,
}

fn use_desktop_server(config: Signal<DesktopConfig>) -> Memo<DesktopServer> {
    use_memo(move || {
        let cfg = config.read();
        DesktopServer {
            offline_only: cfg.offline_only,
            base_url: cfg
                .soulbeet_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            auth: cfg.soulbeet_auth(),
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StorageSave {
    Idle,
    Saving,
    TooLow,
    Failed,
}

/// Shared Dioxus context controlling the entire Desktop Studio app.
#[derive(Clone, Copy)]
pub struct DesktopStudio {
    pub config: Signal<DesktopConfig>,
    pub(crate) server: Memo<DesktopServer>,
    pub bootstrap: Signal<Option<ClientBootstrap>>,
    pub core: Signal<Option<Arc<SoulbeetCore>>>,
    account_tasks: Signal<AccountTasks>,
    /// This device could not save the sign-in or open its music cache.
    pub local_files_failed: Signal<bool>,
    /// The playlist link typed in the guide on Home. Kept while other pages are open.
    pub first_songs_link: Signal<String>,
    pub http_client: Signal<reqwest::Client>,
    pub active_section: Signal<StudioNavSection>,
    pub activity_tab: Signal<ActivityTab>,
    pub requested_library_tab: Signal<Option<LibrarySection>>,
    pub discover_panel: Signal<ui::DiscoverSubPanel>,
    pub vibe_initial_filter: Signal<Option<shared::vibe::VibeFilter>>,
    pub vibe_editing_mix: Signal<Option<shared::recommendation::ContextualMixDefinition>>,
    pub selected_playlist_id: Signal<Option<String>>,
    pub selected_album_id: Signal<Option<String>>,
    pub selected_artist_id: Signal<Option<String>>,
    pub collections: Collections,
    pub share_modal: Signal<Option<ShareModalTarget>>,
    pub inbox: ui::ShareInbox,
    pub share_submitting: Signal<bool>,
    pub playlist_mutating: Signal<bool>,
    pub search_seed_query: Signal<String>,
    pub active_drawer: Signal<Option<DrawerTab>>,
    pub inspected_track: Signal<Option<PlayerTrack>>,
    pub cmdk_open: Signal<bool>,
    pub devices_open: Signal<bool>,
    pub mini_player_open: Signal<bool>,
    pub mini_window: Signal<Option<DesktopContext>>,
    pub mini_gen: Signal<Arc<AtomicU64>>,
    pub telemetry: Signal<Option<AudioTelemetry>>,
    pub sync_status: Signal<SyncUiStatus>,
    pub cache_stats: Signal<Option<CacheStats>>,
    pub storage_save: Signal<StorageSave>,
    pub playlists: Signal<Vec<DesktopPlaylist>>,
    pub contextual_mixes: Signal<Vec<ContextualMixSummary>>,
    pub discovery_progress: Signal<Option<DiscoveryProgress>>,
    pub pending_drops: Signal<PendingDropQueue>,
    removal_file: Signal<RemovalFile>,
    /// What deletions that are on their way took out of the queue, by song.
    taken_out: Signal<HashMap<String, QueueCut>>,
    /// One look for refused changes at a time, so that each is told once.
    telling: Signal<Arc<tokio::sync::Mutex<()>>>,
    pub undo: ui::UndoHost,
    pub one_star: OneStar,
    pub decisions: Decisions,
    pub discovery_generating: Signal<bool>,
    pub discovery_progress_label: Signal<Option<String>>,
    pub discovery_progress_pct: Signal<Option<u8>>,
    pub discovery_refresh_error: Signal<Option<String>>,
    pub discovery_poll_gen: Signal<Arc<AtomicU64>>,
    pub acquiring_tracks: Signal<HashMap<String, AcquireStageBadge>>,
    /// Songs that came since the app was started, by the key they were asked for with.
    pub acquired_tracks: Signal<HashMap<String, PlayerTrack>>,
    /// The search and what it found for songs the listener has to choose a source for.
    pub acquire_choices: Signal<HashMap<String, SongChoice>>,
    pub no_sure_source: Signal<Option<NoSureSource>>,
    /// Songs that were last asked for without playing them, so trying again plays nothing either.
    pub downloads_only: Signal<HashSet<String>>,
    pub active_acquire_requests: Signal<HashMap<String, ActiveAcquireRequest>>,
    pub refused_acquires: Signal<HashMap<String, RefusedAcquire>>,
    pub pending_acquire_events: Signal<PendingAcquireEventBuffer>,
    pub acquire_session: Signal<u64>,
    /// What the server said about automatic downloads and nobody has taken yet.
    pub auto_downloads: Signal<Vec<AutoDownloadEvent>>,
    /// How many albums were asked for and the server has not answered yet.
    pub albums_asked: Signal<usize>,
    pub transfers_snapshot: Signal<TransferSnapshot>,
    /// Whether the server refused the session, so that no list is asked for any more.
    transfers_refused: Signal<bool>,
    pub connect_devices: Signal<Vec<ConnectDevice>>,
    pub connect_status: Signal<ui::ConnectHubStatus>,
    pub controlled_device_id: Signal<Option<String>>,
    pub saved_local_player: Signal<Option<SavedLocalPlayerState>>,
    pub remote_queue_offset: Signal<usize>,
    told_curation: Signal<ToldCuration>,
    /// The songs in the library here that wait in Discovery or leave with their season.
    known_picks: Signal<HashMap<String, LocalDiscoveryTrack>>,
    left_devices: Signal<ui::LeftDevices>,
    /// The controlled device as it was before it left the list.
    last_seen_device: Signal<Option<ConnectDevice>>,
    taken_music: Signal<Option<ui::TakenMusic>>,
    pub guard_modal_track: Signal<Option<PlayerTrack>>,
    /// What the check found for the song the dialog asks about, None while it runs.
    pub guard_modal_found: Signal<Option<DeleteGuardPreview>>,
    pub guard_preview: Signal<Option<DeleteGuardPreview>>,
    pub guard_loading: Signal<bool>,
    pub inspector_sound_profile: Signal<Option<shared::vibe::TrackSoundProfile>>,
    pub inspector_sound_profile_song_id: Signal<Option<String>>,
    pub inspector_sound_profile_loading: Signal<bool>,
    pub inspector_sound_profile_error: Signal<Option<String>>,
    pub inspector_sound_profile_offline: Signal<bool>,
    pub sound_profile_req_id: Signal<Arc<AtomicU64>>,
    pub notices: ui::Notices,
    pub kept_imports: ui::KeptImports,
    pub library_revision: Signal<u64>,
    /// How many of these a heart alone was the reason for.
    heart_bumps: Signal<u64>,
    pub pressed_hearts: Signal<hearts::PressedHearts>,
    pub refreshing_favorites: Signal<bool>,
    pub mpv_cmd_tx: Signal<Option<mpsc::Sender<MpvCommand>>>,
    pub mpv_error: Signal<Option<String>>,
    pub load_gen: Signal<Arc<AtomicU64>>,
    pub seek_gen: Signal<Arc<AtomicU64>>,
    prefetch_cancel: Signal<Arc<AtomicBool>>,
    session_writes: Signal<Arc<SessionWrites>>,
    pending_session: Signal<Option<tokio::task::JoinHandle<()>>>,
    pin_downloads: Signal<Arc<PinDownloads>>,
    pub connect_gen: Signal<Arc<AtomicU64>>,
    pub connect_cmd_gen: Signal<Arc<AtomicU64>>,
    connect_queue_edits: Signal<ui::ConnectQueueEdits>,
    pub device_moves: ui::DeviceMoves,
    pub offline: OfflineMode,
    pub transfers_gen: Signal<Arc<AtomicU64>>,
    pub transfers_supervisor_running: Signal<Arc<AtomicBool>>,
    pub volume_debounce_gen: Signal<Arc<AtomicU64>>,
    pub endless_in_flight: Signal<bool>,
    pub endless_retry_after: Signal<Option<Instant>>,
    pub endless_empty_key: Signal<Option<(u64, String, EndlessFeel)>>,
    pub resume_on_endless_append: Signal<bool>,
    pub endless_settings_gen: Signal<Arc<AtomicU64>>,
    pub endless_sync: Signal<EndlessSync>,
    pub radio_req_gen: Signal<Arc<AtomicU64>>,
    pub mini_snapshot_tx: Signal<Arc<watch::Sender<MiniPlayerSnapshot>>>,
    pub mini_action_tx: Signal<mpsc::UnboundedSender<MiniPlayerAction>>,
    pub media_controls: Signal<Arc<Mutex<MediaControlsBridge>>>,
    scrobbler: Signal<ScrobbleTracker>,
    /// The load whose source mpv holds, `None` once that source failed.
    live_source_gen: Signal<Option<u64>>,
    automatic_attempts: Signal<ui::AutomaticAttempts>,
    pub discovery_history: Signal<Option<client_core::DiscoveryHistory>>,
    pub library_preferences_revision: Signal<u64>,
    pub history_saving: Signal<bool>,
    pub history_loaded: Signal<bool>,
    pub history_fetch_failed: Signal<bool>,
    history_drain_id: Signal<u64>,
    pub preview_can_count: Signal<Option<bool>>,
    pub locale_ctx: Option<ui::LocaleContext>,
}

/// Bounded FIFO buffer for `AcquireAndPlayEvent` frames that arrive over `/api/downloads/updates`
/// before the initiating `POST /api/acquire-and-play` HTTP response registers `request_id` in
/// `active_acquire_requests`.
const MAX_PENDING_ACQUIRE_REQUESTS: usize = 32;
const MAX_PENDING_EVENTS_PER_REQUEST: usize = 16;

#[derive(Debug, Default, Clone)]
pub struct PendingAcquireEventBuffer {
    order: VecDeque<String>,
    events: HashMap<String, Vec<AcquireAndPlayEvent>>,
}

impl PendingAcquireEventBuffer {
    pub fn push(&mut self, event: AcquireAndPlayEvent) {
        if let Some(bucket) = self.events.get_mut(&event.request_id) {
            if bucket.len() >= MAX_PENDING_EVENTS_PER_REQUEST {
                bucket.remove(0);
            }
            bucket.push(event);
            return;
        }

        while self.events.len() >= MAX_PENDING_ACQUIRE_REQUESTS {
            if let Some(evicted) = self.order.pop_front() {
                self.events.remove(&evicted);
            } else {
                break;
            }
        }

        let req_id = event.request_id.clone();
        self.order.push_back(req_id.clone());
        self.events.insert(req_id, vec![event]);
    }

    pub fn take(&mut self, request_id: &str) -> Vec<AcquireAndPlayEvent> {
        let drained = self.events.remove(request_id).unwrap_or_default();
        if !drained.is_empty() {
            self.order.retain(|id| id != request_id);
        }
        drained
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.events.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.events.len()
    }
}

/// Clears the Desktop Transfers WS supervisor running flag when the active generation exits.
struct TransfersSupervisorGuard {
    gen_arc: Arc<AtomicU64>,
    my_gen: u64,
    running_arc: Arc<AtomicBool>,
}

impl Drop for TransfersSupervisorGuard {
    fn drop(&mut self) {
        if self.gen_arc.load(Ordering::SeqCst) == self.my_gen {
            self.running_arc.store(false, Ordering::SeqCst);
        }
    }
}

fn format_imported_tracks_toast(titles: &[String]) -> String {
    match titles {
        [] => "Added to your library".to_string(),
        [single] => {
            let trimmed = single.trim();
            if trimmed.is_empty() {
                "Added to your library".to_string()
            } else {
                format!("Added \"{trimmed}\" to your library")
            }
        }
        many => format!("Added {} tracks to your library", many.len()),
    }
}

/// Why a request about a download of `account` failed, for the card that asked. A card whose files
/// are gone starts over with what is left to do and cannot say it, so a notice does.
pub(crate) fn transfer_refusal(
    account: ui::TransferAccount,
    t: ui::Translator,
    notices: ui::Notices,
    error: &CoreError,
) -> String {
    let reason = refusal_reason(t, error);
    let is_gone = matches!(error, CoreError::TransferRefused { gone: true, .. });
    if is_gone && account.is_current() {
        notices.show(reason.clone());
    }
    reason
}

fn refused_import(reason: String, error: &CoreError) -> ui::RefusedRequest {
    let is_for_another = matches!(
        error,
        CoreError::TransferRefused {
            reason: shared::transfers::TransferRefusal::Changed,
            ..
        }
    );
    ui::RefusedRequest {
        reason,
        is_for_another,
    }
}

pub(crate) fn refusal_reason(t: ui::Translator, error: &CoreError) -> String {
    match error {
        CoreError::TransferRefused { reason, .. } => ui::refusal_text(t, *reason).into(),
        CoreError::ServerHttp { status: 401, .. } => t.errors_session_expired().into(),
        _ => discard_error(t, error),
    }
}

pub(crate) fn discard_error(t: ui::Translator, error: &CoreError) -> String {
    match error {
        CoreError::Http(_) | CoreError::Offline(_) => t.errors_server_unreachable().into(),
        _ => t.errors_try_again().into(),
    }
}

/// What the server says to a request for a song of the catalog.
async fn acquire_answer(
    request: reqwest::RequestBuilder,
    t: ui::Translator,
) -> Result<AcquireAndPlayResponse, AcquireRefusal> {
    let untold = |reason: &str| AcquireRefusal {
        reason: reason.into(),
        failure: None,
    };
    let response = request.send().await.map_err(|err| {
        tracing::warn!("Instant Play did not reach the server: {}", err.without_url());
        untold(t.errors_server_unreachable())
    })?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        tracing::warn!("Instant Play was refused: HTTP {}: {}", status.as_u16(), body.trim());
        return Err(acquire_refusal(&answered_error(status.as_u16(), &body), t));
    }
    response.json().await.map_err(|err| {
        tracing::warn!("Instant Play got no usable answer: {err}");
        untold(t.errors_try_again())
    })
}

// Navigation may unmount the caller while the studio still owns a pin or outbox write.
fn spawn_studio_task<T: 'static>(
    owner: Signal<T>,
    task: impl std::future::Future<Output = ()> + 'static,
) {
    // In a debug build each call on the way down copies the whole task, 2 MB for a heart.
    let task = Box::pin(task);
    dioxus::core::Runtime::current().in_scope(owner.origin_scope(), || spawn(task));
}

/// Whom or what a radio is named after.
fn radio_name(seed: &PlayerTrack) -> &str {
    let artist = seed.artist.trim();
    if artist.is_empty() {
        &seed.title
    } else {
        artist
    }
}

async fn check_song(core: &SoulbeetCore, t: ui::Translator, song_id: &str) -> DeleteGuardPreview {
    core.song_delete_preview(song_id)
        .await
        .unwrap_or_else(|err| {
            tracing::warn!("Song check failed: {err}");
            let reason = match err {
                CoreError::Http(_) | CoreError::Offline(_) => t.errors_server_unreachable(),
                _ => t.guard_song_check_failed(),
            };
            fail_closed_guard_preview(song_id.to_string(), reason.to_string())
        })
}

fn removal_mutations(item: &PendingDropItem, removal: Removal) -> Vec<OutboxMutation> {
    let song_id = item.song_id.clone();
    if removal == Removal::Hide {
        return vec![
            OutboxMutation::Star {
                song_id: song_id.clone(),
                starred: false,
                discovery_track_id: None,
            },
            OutboxMutation::Rate {
                song_id,
                rating: 1,
                discovery_track_id: None,
            },
        ];
    }
    vec![OutboxMutation::Drop {
        song_id,
        discovery_track_id: item.discovery_track_id.clone(),
        confirm_delete: removal == Removal::Delete,
    }]
}

async fn enqueue_removal(
    core: &SoulbeetCore,
    item: &PendingDropItem,
    removal: Removal,
) -> Result<(), CoreError> {
    for mutation in removal_mutations(item, removal) {
        core.enqueue_mutation(mutation).await?;
    }
    Ok(())
}

/// Sends a removal while the app closes or the session ends. It stays written down until the
/// server has answered: a Drop goes out at the next start, of the rest the listener is told.
fn send_last_removal(
    core: Arc<SoulbeetCore>,
    left: AccountNotes,
    item: PendingDropItem,
    removal: Removal,
    may_send: bool,
) -> impl std::future::Future<Output = ()> {
    left.remember(&item, removal);
    async move {
        if !may_send {
            return;
        }
        for mutation in removal_mutations(&item, removal) {
            if let Err(err) = core.send_mutation_now(&mutation).await {
                tracing::warn!("Failed to send a removal at the end: {err}");
                return;
            }
        }
        left.forget(&item);
    }
}

/// Sends what the outbox holds and starts nothing new after `end`. A play that is on its way then
/// has another second, because without its answer it would go out again.
async fn drain_until(core: &SoulbeetCore, end: tokio::time::Instant) {
    let is_over = AtomicBool::new(false);
    let mut drain = std::pin::pin!(core.drain_outbox_last(&is_over));
    if tokio::time::timeout_at(end, &mut drain).await.is_err() {
        is_over.store(true, Ordering::SeqCst);
        let _ = tokio::time::timeout(LAST_ANSWER, drain).await;
    }
}

/// What signing out gave up.
struct GivenUp {
    known: Vec<(PendingDropItem, Removal)>,
    /// Songs the outbox only knows by their id.
    others: usize,
}

/// Gives the server what is left while the sign-in still counts, and gives up the Drops and
/// deletions that do not get through, so that they cannot reach the next account.
async fn end_removals(
    core: &SoulbeetCore,
    leaving: impl std::future::Future<Output = ()>,
    server: &RemovalServer,
    left: &AccountNotes,
) -> GivenUp {
    let end = tokio::time::Instant::now() + LEAVE_LIMIT;
    tokio::join!(leaving, drain_until(core, end));
    core.set_soulbeet_auth(None).await;
    let waited = core.discard_removals().await.unwrap_or_else(|err| {
        tracing::warn!("Failed to give up the waiting removals: {err}");
        Vec::new()
    });
    // Before the server is asked: a deletion that arrived after all is no longer noted then.
    let noted = left.all();
    let others = waited
        .iter()
        .filter(|id| !noted.iter().any(|(item, _)| item.song_id == **id))
        .count();
    let mut known = lost_removals(core, server, left, end).await;
    known.extend(noted.into_iter().filter(|(_, removal)| removal.is_drop()));
    GivenUp { known, others }
}

/// Where to ask what became of a deletion.
struct RemovalServer {
    client: reqwest::Client,
    base: String,
    auth: Option<SoulbeetAuth>,
}

impl RemovalServer {
    /// None if the server cannot tell now.
    async fn still_has(&self, song_id: &str) -> Option<bool> {
        let url = format!(
            "{}/api/curation/guard-preview/{}",
            self.base.trim_end_matches('/'),
            percent_encode_param(song_id)
        );
        let mut req = self.client.get(&url);
        if let Some(auth) = &self.auth {
            let (name, value) = auth.header_name_and_value();
            req = req.header(name, value);
        }
        let resp = req.send().await.ok()?;
        if resp.status().is_success() {
            return ui::still_in_library(Ok(&resp.json().await.ok()?));
        }
        let refusal: serde_json::Value = resp.json().await.ok()?;
        ui::still_in_library(Err(ui::refusal_details(&refusal)))
    }
}

/// Drops the last run could not send go on their way.
async fn take_up_drops(core: &SoulbeetCore, left: &AccountNotes) {
    for (item, removal) in left.all() {
        if !removal.is_drop() {
            continue;
        }
        match enqueue_removal(core, &item, removal).await {
            Ok(()) => {
                left.forget(&item);
            }
            Err(err) => tracing::warn!("Failed to take up a waiting Drop: {err}"),
        }
    }
}

/// Whether a Drop or deletion of the song still waits for the server.
async fn is_on_its_way(core: &SoulbeetCore, song_id: &str) -> bool {
    let waits = |row: &OutboxRow| row.kind == "drop" && row.song_id == song_id;
    core.pending_outbox().await.map_or(true, |rows| rows.iter().any(waits))
}

/// Gives the removal to the outbox, which keeps it from here. The note of a deletion stays until
/// the server has answered.
async fn hand_over(
    core: &SoulbeetCore,
    left: &AccountNotes,
    item: &PendingDropItem,
    removal: Removal,
) -> Result<(), CoreError> {
    if removal == Removal::Delete {
        left.remember(item, removal);
    }
    let sent = enqueue_removal(core, item, removal).await;
    if removal != Removal::Delete || sent.is_err() {
        left.forget(item);
    }
    sent
}

async fn forget_if_answered(
    core: &SoulbeetCore,
    left: &AccountNotes,
    item: &PendingDropItem,
) {
    if !is_on_its_way(core, &item.song_id).await {
        left.forget(item);
    }
}

/// The removals that are over and did not happen. A deletion may have arrived without an answer, so
/// the server is asked, and as long as it cannot tell the deletion stays written down.
async fn lost_removals(
    core: &SoulbeetCore,
    server: &RemovalServer,
    left: &AccountNotes,
    until: tokio::time::Instant,
) -> Vec<(PendingDropItem, Removal)> {
    let asked = left.all().into_iter().map(|(item, removal)| async move {
        let there = match removal {
            Removal::Drop | Removal::FromMix => None,
            Removal::Hide => Some(true),
            Removal::Delete if is_on_its_way(core, &item.song_id).await => None,
            Removal::Delete => {
                let answer = tokio::time::timeout_at(until, server.still_has(&item.song_id));
                answer.await.ok().flatten()
            }
        };
        (item, removal, there)
    });
    let mut lost = Vec::new();
    for (item, removal, there) in futures::future::join_all(asked).await {
        match there {
            Some(true) => lost.push((item, removal)),
            Some(false) => {
                left.forget(&item);
            }
            None => {}
        }
    }
    lost
}

/// How long signing out and closing the app wait for the server.
const LEAVE_LIMIT: Duration = Duration::from_millis(ui::LEAVE_MS as u64);

/// How much longer what is on its way by then may take, because without its answer it would go out
/// again.
const LAST_ANSWER: Duration = Duration::from_secs(1);

/// How long closing the app waits for a sign-out: as long as it can take, and a moment for the
/// files on this computer.
const LAST_LIMIT: Duration = LEAVE_LIMIT
    .saturating_add(LAST_ANSWER)
    .saturating_add(Duration::from_millis(500));

/// Blocks until `work` is done. The window is gone by then and nothing else runs on this thread.
fn finish_before_exit(work: impl std::future::Future<Output = ()>) {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(work));
}

fn truncate_error_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let prefix: String = text.chars().take(keep).collect();
    format!("{}...", prefix.trim_end())
}

/// A mix that is still being prepared has no local playlist yet: only that one goes to
/// Discover. A synced mix keeps the same `mix:<slug>` id and opens like a playlist.
fn mix_opens_in_discover(playlist_id: &str, is_local_playlist: bool) -> bool {
    playlist_id.starts_with("mix:") && !is_local_playlist
}

/// Parses a Soulbeet server error body (Dioxus `ErrorPayload` JSON or raw text) and flags
/// `already_running` so callers can attach cleanly to an in-flight discovery run.
fn parse_server_error_message(body: &str, status: u16) -> (String, bool) {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        // A server function failure carries its clean text and code in `data.ServerError`;
        // the top-level `message` is the debug form of the full error.
        let code = val
            .pointer("/data/ServerError/details/code")
            .or_else(|| val.pointer("/data/code"))
            .and_then(|v| v.as_str());
        let msg = val
            .pointer("/data/ServerError/message")
            .or_else(|| val.get("message"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let already_running = code == Some("already_running")
            || msg.is_some_and(|m| m.to_ascii_lowercase().contains("already in progress"));
        let display = msg
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("Server returned HTTP {status}"));
        return (display, already_running);
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return (format!("Server returned HTTP {status}"), false);
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.starts_with('<') || lower.contains("<html") || lower.contains("<!doctype") {
        return (format!("Server error (HTTP {status})"), false);
    }
    let already_running = lower.contains("already in progress");
    let display_text = truncate_error_text(trimmed, 200);
    (format!("HTTP {status}: {display_text}"), already_running)
}

/// Fetches `GET {base}/api/discovery/progress` using the configured Soulbeet auth header.
async fn fetch_discovery_progress(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
) -> Result<Option<DiscoveryProgress>, String> {
    let url = format!("{}/api/discovery/progress", base.trim_end_matches('/'));
    let mut req = client.get(&url);
    if let Some(a) = auth {
        let (k, v) = a.header_name_and_value();
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let (msg, _) = parse_server_error_message(&body, status.as_u16());
        return Err(msg);
    }
    let body = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading discovery progress: {e}"))?;
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(None);
    }
    serde_json::from_str::<Option<DiscoveryProgress>>(trimmed)
        .map_err(|e| format!("Invalid discovery progress JSON: {e}"))
}

/// Returns `true` when `track` is an owned library track eligible to be shared with other users.
/// Pending discovery tracks and tracks without a song ID must never be shared.
pub fn can_share_track(track: &PlayerTrack) -> bool {
    !track.is_discovery && !track.id.trim().is_empty()
}

/// Maps a `client_core::CoreError` returned by sharing or settings endpoints into a clean,
/// user-facing message matching Soulbeet Desktop's error conventions.
pub fn format_core_share_error(err: &CoreError) -> String {
    match err {
        CoreError::ServerHttp { status, body } => parse_server_error_message(body, *status).0,
        CoreError::NotConfigured(_) => {
            "Connect a Soulbeet server in Settings to use Track Sharing.".to_string()
        }
        CoreError::Offline(_) => ui::i18n::active_translator().modal_offline_refused().to_string(),
        CoreError::InvalidInput(msg) => msg.clone(),
        CoreError::Http(e) => format!("Could not reach Soulbeet server: {e}"),
        other => other.to_string(),
    }
}

pub fn use_desktop_studio() -> DesktopStudio {
    use_context::<DesktopStudio>()
}

/// Goes on after a song that has ended, once there is something behind it. Until then the player
/// waits for more, also when Undo has only brought back a song from Earlier.
fn go_on_after_the_end(mut player: PlayerContext, mut awaited: Signal<bool>) -> bool {
    let mut pos = *player.position_signal().peek();
    let mut dur = *player.duration_signal().peek();
    let went_on = *awaited.peek()
        && player
            .state_signal()
            .write()
            .advance_after_endless_append(&mut pos, &mut dur);
    if went_on {
        awaited.set(false);
        player.set_progress(pos, dur);
    }
    went_on
}

fn next_gapless_id(state: &PlayerState) -> Option<&str> {
    state.effective_cursor()?;
    let track = if state.repeat == RepeatMode::One {
        state.current_track.as_ref()
    } else {
        state.peek_next_track()
    };
    track.map(|track| track.id.as_str())
}

#[derive(Debug, PartialEq, Eq)]
enum TrackEndAction {
    Ignore,
    Advance,
    StopAndReload,
    End,
}

fn reconcile_track_end(
    state: &PlayerState,
    active_gen: u64,
    ended_gen: u64,
    advanced_to: Option<&str>,
) -> TrackEndAction {
    if active_gen != ended_gen {
        return TrackEndAction::Ignore;
    }
    match advanced_to {
        Some(id) if next_gapless_id(state) == Some(id) => TrackEndAction::Advance,
        Some(_) => TrackEndAction::StopAndReload,
        None => TrackEndAction::End,
    }
}

impl DesktopStudio {
    pub fn http_client(&self) -> reqwest::Client {
        self.http_client.peek().clone()
    }

    pub fn open_album_detail(&mut self, album_id: String) {
        self.selected_playlist_id.set(None);
        self.selected_artist_id.set(None);
        self.selected_album_id.set(Some(album_id));
        self.active_section.set(StudioNavSection::Library);
    }

    pub fn open_playlist_detail(&mut self, playlist_id: String) {
        let is_local = self
            .playlists
            .peek()
            .iter()
            .any(|p| p.playlist.id == playlist_id);
        if mix_opens_in_discover(&playlist_id, is_local) {
            self.selected_playlist_id.set(None);
            self.selected_album_id.set(None);
            self.selected_artist_id.set(None);
            self.active_section.set(StudioNavSection::Discover);
            return;
        }
        self.selected_album_id.set(None);
        self.selected_artist_id.set(None);
        self.selected_playlist_id.set(Some(playlist_id));
        self.active_section.set(StudioNavSection::Library);
    }

    pub fn open_artist_detail(&mut self, artist_id: String) {
        self.selected_playlist_id.set(None);
        self.selected_album_id.set(None);
        self.selected_artist_id.set(Some(artist_id));
        self.active_section.set(StudioNavSection::Library);
    }

    /// Without the songs that were just kept or dropped here.
    pub fn undecided(
        &self,
        picks: Vec<(PlayerTrack, Option<String>)>,
    ) -> Vec<(PlayerTrack, Option<String>)> {
        let leaving = self.pending_drops.read();
        picks
            .into_iter()
            .filter(|(track, _)| {
                let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
                !leaving.waits(&PendingDropItem::from(track)) && !self.decisions.leaves_picks(&ids)
            })
            .collect()
    }

    pub fn open_starred_library(&mut self) {
        self.open_library_tab(LibrarySection::Starred);
    }

    pub fn open_library_tab(&mut self, tab: LibrarySection) {
        self.selected_playlist_id.set(None);
        self.selected_album_id.set(None);
        self.selected_artist_id.set(None);
        self.requested_library_tab.set(Some(tab));
        self.active_section.set(StudioNavSection::Library);
    }

    /// Resolves an artist name in the local SQLite mirror and opens Artist Detail, falling back to Search.
    pub fn open_artist_by_name(&mut self, artist_name: String) {
        let trimmed = artist_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            self.search_seed_query.set(trimmed);
            self.active_section.set(StudioNavSection::Search);
            return;
        };
        let mut studio = *self;
        spawn(async move {
            let exact: Option<String> = sqlx::query_scalar(
                "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
            )
            .bind(&trimmed)
            .fetch_optional(core.pool())
            .await
            .ok()
            .flatten();
            if let Some(id) = exact {
                studio.open_artist_detail(id);
                return;
            }
            let pattern = format!("%{trimmed}%");
            let fuzzy: Option<String> = sqlx::query_scalar(
                "SELECT id FROM artists WHERE name LIKE ? COLLATE NOCASE ORDER BY LENGTH(name) ASC LIMIT 1",
            )
            .bind(&pattern)
            .fetch_optional(core.pool())
            .await
            .ok()
            .flatten();
            if let Some(id) = fuzzy {
                studio.open_artist_detail(id);
            } else {
                studio.search_seed_query.set(trimmed);
                studio.active_section.set(StudioNavSection::Search);
            }
        });
    }

    /// Resolves an album name in the local SQLite mirror and opens Album Detail, falling back to Search.
    pub fn open_album_by_name(&mut self, album_name: String) {
        let trimmed = album_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            self.search_seed_query.set(trimmed);
            self.active_section.set(StudioNavSection::Search);
            return;
        };
        let mut studio = *self;
        spawn(async move {
            let exact: Option<String> = sqlx::query_scalar(
                "SELECT id FROM albums WHERE name = ? COLLATE NOCASE LIMIT 1",
            )
            .bind(&trimmed)
            .fetch_optional(core.pool())
            .await
            .ok()
            .flatten();
            if let Some(id) = exact {
                studio.open_album_detail(id);
                return;
            }
            let pattern = format!("%{trimmed}%");
            let fuzzy: Option<String> = sqlx::query_scalar(
                "SELECT id FROM albums WHERE name LIKE ? COLLATE NOCASE ORDER BY LENGTH(name) ASC LIMIT 1",
            )
            .bind(&pattern)
            .fetch_optional(core.pool())
            .await
            .ok()
            .flatten();
            if let Some(id) = fuzzy {
                studio.open_album_detail(id);
            } else {
                studio.search_seed_query.set(trimmed);
                studio.active_section.set(StudioNavSection::Search);
            }
        });
    }

    pub fn show_notice(&mut self, message: impl Into<String>) {
        self.notices.show(message.into());
    }

    /// Returns `true` when a Soulbeet server URL is configured (reactive read).
    pub fn has_soulbeet_server(&self) -> bool {
        self.server.read().base_url.is_some()
    }

    fn has_soulbeet_server_peek(&self) -> bool {
        self.config
            .peek()
            .soulbeet_base_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
    }

    /// Returns the authenticated user's ID from bootstrap, if available.
    pub fn current_user_id(&self) -> Option<String> {
        self.bootstrap
            .read()
            .as_ref()
            .map(|b| b.user_id.clone())
            .filter(|s| !s.trim().is_empty())
    }

    /// Returns the authenticated username from bootstrap (or Navidrome config fallback).
    pub fn current_username(&self) -> Option<String> {
        self.bootstrap
            .read()
            .as_ref()
            .map(|b| b.username.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.config
                    .read()
                    .navidrome
                    .as_ref()
                    .map(|n| n.username.clone())
                    .filter(|s| !s.trim().is_empty())
            })
    }

    pub fn open_share_modal(&mut self, target: ShareModalTarget) {
        if *self.share_submitting.peek() {
            return;
        }
        if !self.has_soulbeet_server_peek() {
            self.show_notice(self.settings_translator().discover_connect_server_first());
            return;
        }
        let offline = self.config.peek().offline_only
            || self.core.peek().as_ref().is_some_and(|c| c.is_offline_only());
        if offline {
            self.show_notice(ui::i18n::active_translator().modal_offline_refused());
            return;
        }
        self.share_modal.set(Some(target));
    }

    pub fn open_share_track(&mut self, track: &PlayerTrack) {
        if !can_share_track(track) {
            return;
        }
        self.open_share_modal(ShareModalTarget::Track {
            song_id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
        });
    }

    fn require_online_share_core(&self) -> Result<Arc<SoulbeetCore>, String> {
        if !self.has_soulbeet_server_peek() {
            return Err(
                "Connect a Soulbeet server in Settings to use Track Sharing.".to_string(),
            );
        }
        let core = self
            .core
            .peek()
            .clone()
            .ok_or_else(|| "Soulbeet client is not initialized yet.".to_string())?;
        if core.is_offline_only() || self.config.peek().offline_only {
            return Err(ui::i18n::active_translator().modal_offline_refused().to_string());
        }
        Ok(core)
    }

    pub async fn list_share_recipients(
        &self,
        song_id: Option<String>,
        album_id: Option<String>,
    ) -> Result<Vec<ShareRecipient>, String> {
        let core = self.require_online_share_core()?;
        core.list_share_recipients(song_id.as_deref(), album_id.as_deref())
            .await
            .map_err(|e| format_core_share_error(&e))
    }

    pub async fn share_tracks(
        &self,
        request: ShareTracksRequest,
    ) -> Result<ShareTracksResponse, String> {
        let core = self.require_online_share_core()?;
        core.share_tracks(&request)
            .await
            .map_err(|e| format_core_share_error(&e))
    }

    pub async fn get_share_history(
        &self,
        direction: ShareDirection,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<ShareHistoryPage, String> {
        let core = self.require_online_share_core()?;
        core.get_share_history(direction, limit, offset)
            .await
            .map_err(|e| refusal_reason(self.settings_translator(), &e))
    }

    fn invalidate_library_preferences(&mut self) {
        let next = self.library_preferences_revision.peek().wrapping_add(1);
        self.library_preferences_revision.set(next);
    }

    /// True if this event needs no library sync. A gap may hide another change.
    fn refresh_single_setting(
        &mut self,
        domain: StateDomain,
        previous: u64,
        rev: u64,
        resource_id: Option<&str>,
    ) -> bool {
        if domain != StateDomain::Settings {
            return false;
        }
        if history::history_only(domain, previous, rev, resource_id) {
            self.refresh_discovery_history();
            return true;
        }
        self.invalidate_library_preferences();
        previous.checked_add(1) == Some(rev) && resource_id == Some("lrclib_word_timing")
    }

    pub async fn refresh_library_preferences(
        &mut self,
    ) -> Result<client_core::LibraryPreferences, String> {
        let core = self.require_online_share_core()?;
        let result = core.get_library_preferences().await;
        if !self.is_current_core(&core) {
            return Err(self.settings_translator().settings_load_failed().into());
        }
        if !*self.history_saving.peek() {
            self.history_fetch_failed.set(result.is_err());
            self.adopt_history(&core);
        }
        result.map_err(|e| format_core_share_error(&e))
    }

    pub async fn set_lrclib_word_timing(&self, enabled: bool) -> Result<bool, String> {
        let core = self.require_online_share_core()?;
        core.set_lrclib_word_timing(enabled)
            .await
            .map_err(|e| format_core_share_error(&e))
    }

    pub async fn set_accept_shares(&self, accept_shares: bool) -> Result<bool, String> {
        let core = self.require_online_share_core()?;
        core.set_accept_shares(accept_shares)
            .await
            .map_err(|e| format_core_share_error(&e))
    }

    pub fn bump_library(&mut self) {
        let next = self.library_revision.peek().wrapping_add(1);
        self.library_revision.set(next);
    }

    #[allow(dead_code)]
    pub fn promote_threshold(&self) -> u8 {
        self.bootstrap
            .peek()
            .as_ref()
            .map(|b| b.promote_threshold.clamp(1, 5))
            .unwrap_or(4)
    }

    pub fn overlaid_contextual_mixes(&self) -> Vec<ContextualMixSummary> {
        let raw = self.contextual_mixes.read();
        let progress = self.discovery_progress.read();
        ui::overlay_mix_preparation(&raw, progress.as_ref())
    }

    pub fn spawn_refresh_contextual_mixes(&self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() {
            return;
        }
        let mut studio = *self;
        spawn(async move {
            if let Ok(mixes) = core.fetch_contextual_mixes().await {
                if !studio.is_current_core(&core) {
                    return;
                }
                if !shared::recommendation::same_display_mixes(
                    &studio.contextual_mixes.peek(),
                    &mixes,
                ) {
                    studio.contextual_mixes.set(mixes);
                }
            }
        });
    }

    pub fn sidebar_playlists(&self) -> Vec<SidebarPlaylistItem> {
        let overlaid = self.overlaid_contextual_mixes();
        let mut matched_mix_slugs = HashSet::<String>::new();
        let mut items: Vec<SidebarPlaylistItem> = self
            .playlists
            .read()
            .iter()
            .filter_map(|p| {
                let song_count = u32::try_from(p.playlist.song_count.max(0)).unwrap_or(0);
                let category = p.category();
                let matched_mix = listed_mix(&p.playlist.id, &overlaid);
                let is_preparing = matched_mix.is_some_and(|m| m.is_preparing());
                let is_actively_preparing = matched_mix.is_some_and(|m| m.is_actively_preparing());
                let is_queued = matched_mix.is_some_and(|m| m.is_queued());
                if category == ui::PlaylistCategory::Seasonal && song_count == 0 && !is_preparing {
                    return None;
                }
                if let Some(m) = matched_mix {
                    matched_mix_slugs.insert(m.slug.clone());
                }
                Some(SidebarPlaylistItem {
                    id: p.playlist.id.clone(),
                    name: matched_mix
                        .map(ui::format_mix_title)
                        .unwrap_or_else(|| p.playlist.name.clone()),
                    song_count,
                    is_smart: p.playlist.is_smart,
                    is_offline_pinned: !p.pins.is_empty(),
                    category,
                    is_preparing,
                    is_actively_preparing,
                    is_queued,
                    preparing_label: matched_mix.and_then(ui::sidebar_preparation_label),
                })
            })
            .collect();

        for mix in &overlaid {
            if !mix.is_preparing() || matched_mix_slugs.contains(&mix.slug) {
                continue;
            }
            let category = match mix.kind {
                ContextualMixKind::Seasonal => ui::PlaylistCategory::Seasonal,
                ContextualMixKind::Rolling => ui::PlaylistCategory::Discovery,
                ContextualMixKind::Moment => ui::PlaylistCategory::MomentMix,
            };
            items.push(SidebarPlaylistItem {
                id: format!("mix:{}", mix.slug),
                name: ui::format_mix_title(mix),
                song_count: mix.track_count,
                is_smart: true,
                is_offline_pinned: false,
                category,
                is_preparing: true,
                is_actively_preparing: mix.is_actively_preparing(),
                is_queued: mix.is_queued(),
                preparing_label: ui::sidebar_preparation_label(mix),
            });
        }

        items
    }

    pub fn toggle_drawer(&mut self, tab: DrawerTab) {
        let current = *self.active_drawer.peek();
        if current == Some(tab) {
            self.active_drawer.set(None);
        } else {
            self.active_drawer.set(Some(tab));
        }
    }

    pub fn inspect_track(&mut self, track: PlayerTrack) {
        self.inspected_track.set(Some(track));
        self.active_drawer.set(Some(DrawerTab::Inspector));
    }

    pub fn play_starred(
        &mut self,
        player: PlayerContext,
        tracks: Vec<PlayerTrack>,
        action: StarredPlay,
        t: ui::Translator,
    ) {
        let playable = filter_tracks_for_offline_play(tracks, player.offline_only());
        if playable.is_empty() {
            self.notices.show(t.home_no_playable_playlist_toast(t.library_favorites()));
            return;
        }
        match action {
            StarredPlay::All => player.play_all(playable),
            StarredPlay::Shuffle => player.play_queue_shuffled(playable),
            StarredPlay::Track(id) => {
                let Some(idx) = playable.iter().position(|t| t.id == id) else {
                    return;
                };
                player.play_queue(playable, idx);
            }
        }
        player.set_playback_source(None, None);
    }

    /// Plays `tracks` respecting `player.offline_only()` so album/playlist Play buttons never
    /// attempt to stream uncached tracks while offline.
    pub fn play_collection(
        &mut self,
        player: PlayerContext,
        tracks: Vec<PlayerTrack>,
        start_index: usize,
        label: &str,
    ) {
        self.play_collection_from_source(player, tracks, start_index, label, None, None);
    }

    /// Runs what starts the songs of an album, so that its card knows what plays.
    pub fn start_album(
        &mut self,
        player: PlayerContext,
        album_id: &str,
        start: impl FnOnce(&mut Self),
    ) {
        let choice = player.music_choice();
        start(self);
        // Offline there may be nothing to start.
        if player.music_choice() != choice {
            player.set_album_source(Some(album_id.to_string()));
        }
    }

    /// Plays `tracks` respecting `player.offline_only()` and records the originating mix/playlist
    /// source on `PlayerState` so active Mix Sleeve cards animate while playing.
    pub fn play_collection_from_source(
        &mut self,
        player: PlayerContext,
        tracks: Vec<PlayerTrack>,
        start_index: usize,
        label: &str,
        mix_slug: Option<String>,
        playlist_id: Option<String>,
    ) {
        let offline = player.offline_only();
        let (filtered, idx) = collection_queue(tracks, offline, start_index);
        if filtered.is_empty() {
            self.notices.show(if offline {
                format!("No tracks in \"{label}\" are cached offline: pin it first")
            } else {
                format!("No playable tracks in \"{label}\"")
            });
            return;
        }
        player.play_queue(filtered, idx);
        player.set_playback_source(mix_slug, playlist_id);
    }

    /// Plays New picks from the pressed one, or all of them. What plays now goes on when the
    /// pressed one has no song yet.
    pub fn play_picks(
        &mut self,
        player: PlayerContext,
        picks: Vec<PlayerTrack>,
        pressed: Option<usize>,
    ) {
        let t = ui::i18n::active_translator();
        if picks_can_play(&picks, pressed) {
            player.preview(|| {
                self.play_collection(player, picks, pressed.unwrap_or(0), t.discover_new_picks_heading());
            });
        } else {
            self.notices.show(t.discover_preview_pending().to_string());
        }
    }

    /// Whether `track` has a song by now. Says so when it has none, and what plays goes on.
    pub fn has_song_to_play(&self, track: &PlayerTrack) -> bool {
        song_or_notice(self.notices, track)
    }

    /// Shuffles `tracks` (respecting `player.offline_only()`) and starts playback from the top.
    pub fn shuffle_collection(
        &mut self,
        player: PlayerContext,
        tracks: Vec<PlayerTrack>,
        label: &str,
    ) {
        self.shuffle_collection_from_source(player, tracks, label, None, None);
    }

    /// Shuffles `tracks` (respecting `player.offline_only()`) and records the originating
    /// mix/playlist source on `PlayerState`.
    pub fn shuffle_collection_from_source(
        &mut self,
        player: PlayerContext,
        tracks: Vec<PlayerTrack>,
        label: &str,
        mix_slug: Option<String>,
        playlist_id: Option<String>,
    ) {
        let offline = player.offline_only();
        let filtered = filter_tracks_for_offline_play(tracks, offline);
        if filtered.is_empty() {
            self.notices.show(if offline {
                format!("No tracks in \"{label}\" are cached offline: pin it first")
            } else {
                format!("No playable tracks in \"{label}\"")
            });
            return;
        }
        player.play_queue_shuffled(filtered);
        player.set_playback_source(mix_slug, playlist_id);
    }

    pub fn push_mini_snapshot(&self, player: PlayerContext) {
        let state = player.state_signal();
        let st = state.peek();
        let pos = *player.position_signal().peek();
        let dur = *player.duration_signal().peek();
        let oled_mode = self.config.peek().oled_mode;
        let locale = self
            .locale_ctx
            .map(|ctx| *ctx.locale.peek())
            .unwrap_or(ui::Locale::En);
        let snap = MiniPlayerSnapshot {
            preview_can_count: if st.remote_device_id.is_none() {
                *self.preview_can_count.peek()
            } else {
                None
            },
            off: match &st.current_track {
                Some(track) if self.pending_drops.peek().waits(&track.into()) => {
                    Some(ui::DecisionOff::Leaving)
                }
                _ => st.remote_away.then_some(ui::DecisionOff::Away),
            },
            not_reached: st.remote_away.then(|| {
                let device = st.remote_device_name.as_deref().unwrap_or_default();
                ui::Translator(locale).player_connect_not_reached(device)
            }),
            current_track: st.current_track.clone(),
            status: st.status.clone(),
            notice: st.playback_notice(),
            place: Some(self.music_place(&st, locale)).filter(|place| place.alone.is_some()),
            away: st.remote_away,
            undo: self.pending_drops.peek().open_drop(self.undo).map(|(notice, title, removal)| MiniUndo {
                notice,
                title: title.to_string(),
                removal,
            }),
            outcome: self.mini_snapshot_tx.peek().borrow().outcome.clone(),
            position_secs: pos,
            duration_secs: dur,
            oled_mode,
            offline_only: st.offline_only,
            locale,
        };
        let _ = self.mini_snapshot_tx.peek().send(snap);
    }

    /// What became of decisions. The mini player hears it as well, a notice is only in this window.
    fn tell_outcome(self, song_ids: Vec<String>, words: String, failed: bool) {
        self.notices.show(words.clone());
        let mini = self.mini_snapshot_tx.peek().clone();
        let outcome = Arc::new(MiniOutcome { song_ids, words, failed });
        mini.send_modify(|snap| snap.outcome = Some(outcome.clone()));
        spawn_studio_task(self.core, async move {
            ui::sleep_ms(crate::mini_player::ANSWER_MS).await;
            mini.send_if_modified(|snap| {
                snap.outcome.take_if(|now| Arc::ptr_eq(now, &outcome)).is_some()
            });
        });
    }

    pub fn send_mpv(&self, cmd: MpvCommand) {
        if matches!(cmd, MpvCommand::Stop | MpvCommand::Shutdown) {
            self.prefetch_cancel.peek().store(true, Ordering::SeqCst);
        }
        if let Some(tx) = self.mpv_cmd_tx.peek().as_ref() {
            if let Err(err) = tx.try_send(cmd) {
                tracing::warn!("failed to send mpv command: {err}");
            }
        }
    }

    /// Resolves the next upcoming track in the queue (matching `shuffle` and `repeat` identically)
    /// and preloads it into `libmpv` for zero-gap transitions.
    pub fn schedule_gapless_prefetch(&self, player: PlayerContext) {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut cancel = self.prefetch_cancel;
        cancel
            .replace(cancelled.clone())
            .store(true, Ordering::SeqCst);
        let st = player.state_signal().peek().clone();
        let next_id = next_gapless_id(&st).map(str::to_owned);
        // Discard a superseded mpv entry before waiting for the new source.
        self.send_mpv(MpvCommand::RetainPrefetch(next_id.clone()));
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let Some(cur_pos) = st.effective_cursor() else {
            return;
        };
        let load_gen = self.load_gen.peek().load(Ordering::SeqCst);
        let queue_ids: Vec<String> = st
            .effective_queue_indices()
            .iter()
            .filter_map(|&idx| st.queue.get(idx).map(|t| t.id.clone()))
            .collect();
        let mpv_tx = self.mpv_cmd_tx.peek().clone();
        let offline_only = core.is_offline_only();

        spawn(async move {
            if let (Some(tx), Some(track_id)) = (mpv_tx, next_id) {
                let source = core
                    .resolve_playback_source(&track_id, &AudioQualityProfile::LosslessFlac)
                    .await;
                if cancelled.load(Ordering::SeqCst) {
                    return;
                }
                let cmd = match source {
                    Ok(source) => MpvCommand::PrefetchNext {
                        load_gen,
                        track_id,
                        source: playback_source_to_mpv(&core, source),
                    },
                    Err(_) => MpvCommand::RetainPrefetch(None),
                };
                let _ = tx.try_send(cmd);
            }
            if !cancelled.load(Ordering::SeqCst) && !offline_only && !queue_ids.is_empty() {
                let _ = core
                    .cache()
                    .prefetch_queue_cancellable(
                        &queue_ids,
                        cur_pos,
                        &AudioQualityProfile::LosslessFlac,
                        true,
                        &cancelled,
                    )
                    .await;
            }
        });
    }

    /// Loads `track` into `libmpv` using `client-core`'s offline-first resolver, guarded by a
    /// monotonic `load_gen` token so rapid track switching never lets a stale load clobber the
    /// active track. Supports `start_paused` and `start_position_secs` for session restoration
    /// and Connect `TransferPlayback`.
    pub fn load_current_track_in_mpv(
        &mut self,
        player: PlayerContext,
        track: PlayerTrack,
        start_paused: bool,
        start_position_secs: Option<f64>,
    ) {
        self.automatic_attempts.set(Default::default());
        self.load_track(player, track, start_paused, start_position_secs, false, None);
    }

    fn load_track(
        &mut self,
        player: PlayerContext,
        track: PlayerTrack,
        start_paused: bool,
        start_position_secs: Option<f64>,
        restored: bool,
        active_play: Option<client_core::ActiveDiscoveryPlay>,
    ) {
        let mut state = player.state_signal();
        if start_paused && state.peek().status != PlaybackStatus::Paused {
            state.write().status = PlaybackStatus::Paused;
        }
        let Some(core) = self.core.peek().clone() else {
            let load_gen = self.load_gen.peek().load(Ordering::SeqCst);
            self.playback_failed(player, load_gen, PlaybackFailure::NoServer);
            return;
        };
        self.prefetch_cancel.peek().store(true, Ordering::SeqCst);
        self.send_mpv(MpvCommand::RetainPrefetch(None));
        let my_gen = self.load_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
        let load_gen_arc = self.load_gen.peek().clone();
        let seek_gen_arc = self.seek_gen.peek().clone();
        let initial_seek_gen = seek_gen_arc.load(Ordering::SeqCst);
        let Some(mpv_tx) = self.mpv_cmd_tx.peek().clone() else {
            self.playback_failed(player, my_gen, PlaybackFailure::Load);
            return;
        };
        let mut studio = *self;

        self.scrobbler.write().prepare(&track, my_gen, restored, active_play);
        self.preview_can_count.set(None);
        self.resolve_play_origin(player);

        spawn(async move {
            let resolved = resolve_desktop_source(&core, &track.id).await;
            match resolved {
                Ok(source) => {
                    let Ok(slot) = mpv_tx.reserve().await else {
                        studio.playback_failed(player, my_gen, PlaybackFailure::Load);
                        return;
                    };
                    if load_gen_arc.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    // A pause or resume can land before the source resolves. While another device
                    // is controlled the bar shows that one, and the song here waits.
                    let controlled = studio.controlled_device_id.peek().is_some();
                    let start_paused =
                        controlled || state.peek().status == PlaybackStatus::Paused;
                    let position_secs = match studio.saved_local_player.peek().as_ref() {
                        Some(here) if controlled => here.position_secs,
                        _ => *player.position_signal().peek(),
                    };
                    // Refresh start position if the user sought while the playback source
                    // was resolving, while ignoring stale TimePos updates from a prior track.
                    let start_position_secs = resolve_mpv_start_position(
                        start_position_secs,
                        initial_seek_gen,
                        seek_gen_arc.load(Ordering::SeqCst),
                        position_secs,
                    );
                    slot.send(MpvCommand::LoadTrack {
                        load_gen: my_gen,
                        source: playback_source_to_mpv(&core, source),
                        start_paused,
                        start_position_secs,
                    });
                    studio.live_source_gen.set(Some(my_gen));
                    let local_art = match track.cover_art_id.as_deref() {
                        Some(cid) => core
                            .cache()
                            .get_or_fetch_cover_art(cid, Some(320), core.is_offline_only())
                            .await
                            .ok(),
                        None => None,
                    };
                    if load_gen_arc.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    studio.cover_is_ready(player, track.clone(), my_gen, local_art);
                    if matches!(player.state_signal().peek().status, PlaybackStatus::Error(_)) {
                        return;
                    }
                    studio.schedule_gapless_prefetch(player);
                    if start_paused
                        || !matches!(
                            player.state_signal().peek().status,
                            PlaybackStatus::Loading | PlaybackStatus::Recovering(_)
                        )
                    {
                        studio.publish_connect_snapshot(player);
                    }
                }
                Err(err) => {
                    if load_gen_arc.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    tracing::warn!("Could not resolve playback source for {}: {err}", track.id);
                    let failure = if track.id.trim().is_empty() {
                        PlaybackFailure::NotReady
                    } else {
                        crate::playback_cause::from_core_error(&err)
                    };
                    studio.playback_failed(player, my_gen, failure);
                }
            }
        });
    }

    /// Central handler for `PlayerCommand` dispatched by any shared Studio UI component.
    /// When Desktop is in Remote Control Mode (`controlled_device_id == Some(target_id)`),
    /// routes playback commands over Connect WS to `target_id` instead of local `libmpv`.
    pub fn handle_player_command(&mut self, player: PlayerContext, cmd: PlayerCommand) {
        if let PlayerCommand::SetOfflineOnly(on) = cmd {
            self.set_offline_only(player, on);
            return;
        }
        let controlled_target = self.controlled_device_id.peek().clone();
        if let Some(target_id) = controlled_target {
            self.press_while_controlling(player, target_id, cmd);
            return;
        }
        self.apply_local_player_command(player, cmd);
    }

    /// Maps a 0-based row inside the mirrored remote queue to the remote device's true 0-based
    /// queue index using `snapshot.remote_index_for_track_row(row)` when explicit offsets are
    /// present, falling back to the legacy heuristic offset otherwise.
    fn remote_index_for_row(&self, target_id: &str, row: usize) -> usize {
        if let Some(snap) = self
            .connect_devices
            .peek()
            .iter()
            .find(|d| d.device_id == target_id)
            .and_then(|d| d.snapshot.as_ref())
        {
            if snap.queue_tracks_offset > 0 || snap.queue_window_start > 0 {
                return snap.remote_index_for_track_row(row);
            }
        }
        (*self.remote_queue_offset.peek()).saturating_add(row)
    }

    /// Routes a `PlayerCommand` to the controlled remote Connect device (`target_id`), applying
    /// lightweight optimistic UI updates so transport toggles, scrubbing, and volume feel instant.
    fn handle_remote_player_command(
        &mut self,
        player: PlayerContext,
        target_id: String,
        cmd: PlayerCommand,
    ) {
        let remote_name = self
            .connect_devices
            .peek()
            .iter()
            .find(|d| d.device_id == target_id)
            .map(|d| d.name.clone())
            .or_else(|| player.state_signal().peek().remote_device_name.clone())
            .unwrap_or_else(|| "remote device".to_string());
        let now_ms = Utc::now().timestamp_millis();

        match cmd {
            PlayerCommand::PlayTrack(track) => {
                if track.id.trim().is_empty() {
                    return;
                }
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::LoadQueue {
                        song_ids: vec![track.id],
                        start_index: 0,
                        start_position_ms: 0,
                        autoplay: true,
                    },
                );
            }
            PlayerCommand::PlayQueue {
                tracks,
                start_index,
            } => {
                if tracks.is_empty() {
                    return;
                }
                let is_same_mirrored_queue = {
                    let st_sig = player.state_signal();
                    let st = st_sig.peek();
                    !st.queue.is_empty()
                        && tracks.len() == st.queue.len()
                        && tracks.iter().zip(st.queue.iter()).all(|(a, b)| a.id == b.id)
                };
                if is_same_mirrored_queue && start_index < tracks.len() {
                    let remote_index = self.remote_index_for_row(&target_id, start_index);
                    self.send_remote_connect_command(
                        target_id,
                        ConnectCommandDto::JumpToQueueIndex {
                            index: remote_index,
                        },
                    );
                } else {
                    let (song_ids, idx) = collect_playable_song_ids(&tracks, start_index);
                    if song_ids.is_empty() {
                        return;
                    }
                    self.send_remote_connect_command(
                        target_id,
                        ConnectCommandDto::LoadQueue {
                            song_ids,
                            start_index: idx,
                            start_position_ms: 0,
                            autoplay: true,
                        },
                    );
                }
            }
            PlayerCommand::LoadQueue {
                tracks,
                start_index,
                start_position_ms,
                autoplay,
            } => {
                let (song_ids, idx) = collect_playable_song_ids(&tracks, start_index);
                if song_ids.is_empty() {
                    return;
                }
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::LoadQueue {
                        song_ids,
                        start_index: idx,
                        start_position_ms,
                        autoplay,
                    },
                );
            }
            PlayerCommand::SelectQueueIndex(idx) => {
                let queue_len = player.state_signal().peek().queue.len();
                if idx < queue_len {
                    let remote_index = self.remote_index_for_row(&target_id, idx);
                    self.send_remote_connect_command(
                        target_id,
                        ConnectCommandDto::JumpToQueueIndex {
                            index: remote_index,
                        },
                    );
                }
            }
            PlayerCommand::PlayCollection { tracks, shuffle } => {
                let (song_ids, _) = collect_playable_song_ids(&tracks, 0);
                if song_ids.is_empty() {
                    return;
                }
                let start_index = if shuffle { (uuid::Uuid::new_v4().as_u128() as usize) % song_ids.len() } else { 0 };
                self.send_remote_connect_command(
                    target_id.clone(),
                    ConnectCommandDto::SetShuffle { enabled: shuffle },
                );
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::LoadQueue {
                        song_ids,
                        start_index,
                        start_position_ms: 0,
                        autoplay: true,
                    },
                );
            }
            PlayerCommand::ReplaceUpcoming { tracks } => {
                let song_ids: Vec<String> = tracks
                    .into_iter()
                    .map(|t| t.id)
                    .filter(|id| !id.trim().is_empty())
                    .collect();
                if song_ids.is_empty() {
                    return;
                }
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::ReplaceUpcoming { song_ids },
                );
                self.show_notice(self.settings_translator().player_devices_radio_queued(&remote_name));
            }
            PlayerCommand::TogglePlayPause => {
                let was_playing = player.state_signal().peek().status.is_playing();
                let next_playing = !was_playing;
                let cur_pos = *player.position_signal().peek();
                {
                    let mut st_sig = player.state_signal();
                    st_sig.write().status = if next_playing {
                        PlaybackStatus::Playing
                    } else {
                        PlaybackStatus::Paused
                    };
                }
                self.update_cached_remote_snapshot(&target_id, |snap| {
                    snap.position_ms = (cur_pos.max(0.0) * 1000.0).round() as u64;
                    snap.is_playing = next_playing;
                    snap.updated_at_ms = now_ms;
                    snap.updated_at_unix = now_ms / 1000;
                });
                let remote_cmd = if next_playing {
                    ConnectCommandDto::Play
                } else {
                    ConnectCommandDto::Pause
                };
                self.send_remote_connect_command(target_id, remote_cmd);
                self.push_mini_snapshot(player);
            }
            PlayerCommand::Next => {
                self.send_remote_connect_command(target_id, ConnectCommandDto::Next);
            }
            PlayerCommand::Previous => {
                self.send_remote_connect_command(target_id, ConnectCommandDto::Previous);
            }
            PlayerCommand::TrackEnded => {
                // Local mpv track-end events never drive a controlled remote device.
            }
            PlayerCommand::Seek(secs) => {
                let Some(position_ms) = ui::apply_remote_seek(
                    player.state_signal(),
                    player.position_signal(),
                    player.duration_signal(),
                    secs,
                ) else {
                    return;
                };
                self.update_cached_remote_snapshot(&target_id, |snap| {
                    snap.position_ms = position_ms;
                    snap.updated_at_ms = now_ms;
                    snap.updated_at_unix = now_ms / 1000;
                });
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::Seek { position_ms },
                );
                self.push_mini_snapshot(player);
            }
            PlayerCommand::SetVolume(vol) => {
                if !vol.is_finite() {
                    return;
                }
                let clamped = vol.clamp(0.0, 1.0);
                {
                    let mut st_sig = player.state_signal();
                    let mut w = st_sig.write();
                    w.volume = clamped;
                    if clamped > 0.0 {
                        w.muted = false;
                    }
                }
                self.update_cached_remote_snapshot(&target_id, |snap| {
                    snap.volume = clamped;
                    if clamped > 0.0 {
                        snap.muted = false;
                    }
                });
                // Lightly debounce remote SetVolume (~100ms) while dragging the slider.
                let deb_gen = self.volume_debounce_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
                let deb_arc = self.volume_debounce_gen.peek().clone();
                let studio = *self;
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if deb_arc.load(Ordering::SeqCst) == deb_gen
                        && studio.controlled_device_id.peek().as_deref()
                            == Some(target_id.as_str())
                    {
                        studio.send_remote_connect_command(
                            target_id,
                            ConnectCommandDto::SetVolume { volume: clamped },
                        );
                    }
                });
            }
            PlayerCommand::ToggleMute => {
                let next_muted = !player.state_signal().peek().muted;
                player.state_signal().write().muted = next_muted;
                self.update_cached_remote_snapshot(&target_id, |snap| {
                    snap.muted = next_muted;
                });
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::SetMute { muted: next_muted },
                );
            }
            PlayerCommand::ToggleShuffle => {
                let next_shuffle = !player.state_signal().peek().shuffle;
                player.state_signal().write().shuffle = next_shuffle;
                self.update_cached_remote_snapshot(&target_id, |snap| {
                    snap.shuffle = next_shuffle;
                });
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::SetShuffle {
                        enabled: next_shuffle,
                    },
                );
            }
            PlayerCommand::CycleRepeat => {
                let next_repeat = player.state_signal().peek().repeat.cycle();
                player.state_signal().write().repeat = next_repeat;
                let core_mode = ui_repeat_to_core(next_repeat);
                self.update_cached_remote_snapshot(&target_id, |snap| {
                    snap.repeat_mode = core_repeat_to_shared(core_mode);
                });
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::SetRepeat { mode: core_mode },
                );
            }
            PlayerCommand::EnqueueNext(track) => {
                if track.id.trim().is_empty() {
                    return;
                }
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::EnqueueNext {
                        song_ids: vec![track.id],
                        taken_out: None,
                    },
                );
            }
            PlayerCommand::EnqueueLast(track) => {
                if track.id.trim().is_empty() {
                    return;
                }
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::EnqueueLast {
                        song_ids: vec![track.id],
                    },
                );
            }
            PlayerCommand::EnqueueNextBatch(tracks) => {
                let song_ids: Vec<String> = tracks
                    .into_iter()
                    .map(|t| t.id)
                    .filter(|id| !id.trim().is_empty())
                    .collect();
                if song_ids.is_empty() {
                    return;
                }
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::EnqueueNext { song_ids, taken_out: None },
                );
            }
            PlayerCommand::EnqueueLastBatch(tracks) => {
                let song_ids: Vec<String> = tracks
                    .into_iter()
                    .map(|t| t.id)
                    .filter(|id| !id.trim().is_empty())
                    .collect();
                if song_ids.is_empty() {
                    return;
                }
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::EnqueueLast { song_ids },
                );
            }
            PlayerCommand::RemoveFromQueue(row) => {
                self.remove_remote_rows(player, target_id, vec![row]);
            }
            PlayerCommand::RemoveTrackFromQueue(track_id) => {
                let rows = player.state_signal().peek().copies_of(&track_id);
                self.remove_remote_rows(player, target_id, rows);
            }
            PlayerCommand::RemoveUpcomingTrackFromQueue(_) => {}
            PlayerCommand::MoveQueueItem { .. } => {
                // Reordering remote queues in place is not a dedicated Connect command.
            }
            PlayerCommand::ClearQueue => {
                self.send_remote_connect_command(target_id, ConnectCommandDto::Pause);
            }
            PlayerCommand::SetOfflineOnly(on) => self.set_offline_only(player, on),
            PlayerCommand::SetEndless(enabled) => {
                player.state_signal().write().endless = enabled;
                self.update_cached_remote_snapshot(&target_id, |snap| {
                    snap.endless = enabled;
                });
                self.send_remote_connect_command(
                    target_id,
                    ConnectCommandDto::SetEndless { enabled },
                );
            }
            PlayerCommand::SetReplayGainMode(_)
            | PlayerCommand::SetReplayGainPreampDb(_)
            | PlayerCommand::SetEndlessFeel(_)
            | PlayerCommand::AppendEndless { .. }
            | PlayerCommand::RefreshEndless
            | PlayerCommand::PromoteToManual(_)
            | PlayerCommand::ClearUpNext
            | PlayerCommand::ReleaseEndless(_)
            | PlayerCommand::SetEndlessLoading(_) => {}
            // It left the queue of this computer before another device was controlled.
            cmd @ PlayerCommand::RestoreToQueue(_) => {
                self.change_saved_player(|saved| {
                    let SavedLocalPlayerState { state, position_secs, duration_secs, .. } = saved;
                    state.apply_local_command(&cmd, position_secs, duration_secs);
                });
            }
        }
    }

    /// Ignore an uninitialized player and mirrored devices. Only a deliberate clear or
    /// removal of the final item should replace a saved queue with an empty one.
    fn checkpoint_session(&mut self, player: PlayerContext, allow_empty: bool) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let state = player.state_signal();
        let state = state.peek();
        if state.remote_device_id.is_some() || (!allow_empty && state.queue.is_empty()) {
            return;
        }
        let mut session = desktop_session(&state, *player.position_signal().peek());
        session.active_play = self.scrobbler.peek().active_for(
            state.current_track.as_ref().map(|t| t.id.as_str()),
        );
        let task = self.session_writes.peek().submit(core, session);
        self.pending_session.set(Some(task));
    }

    fn finish_session(mut self, player: PlayerContext) {
        let writes = self.session_writes.peek().clone();
        writes.finish(|| {
            if needs_exit_checkpoint(&player.state_signal().peek().status) {
                self.checkpoint_session(player, false);
            }
            self.pending_session.take()
        });
    }

    /// Applies a `PlayerCommand` strictly to Desktop's local `libmpv` audio engine and local
    /// `PlayerState` (used both in local mode and when executing incoming Connect commands).
    pub fn apply_local_player_command(&mut self, mut player: PlayerContext, cmd: PlayerCommand) {
        let generation = self.connect_cmd_gen.peek().load(Ordering::SeqCst);
        if self
            .connect_queue_edits
            .write()
            .defer_local(generation, &cmd)
        {
            return;
        }
        if supersedes_connect_hydration(&cmd) {
            self.connect_cmd_gen.peek().fetch_add(1, Ordering::SeqCst);
        }
        let (
            prev_track_id,
            prev_queue_index,
            prev_status,
            prev_had_next,
            prev_queue_gen,
            prev_queue_len,
        ) = {
            let st_sig = player.state_signal();
            let st = st_sig.peek();
            (
                st.current_track.as_ref().map(|t| t.id.clone()),
                st.queue_index,
                st.status.clone(),
                st.has_next_track(),
                st.queue_generation,
                st.queue.len(),
            )
        };

        let mut pos = *player.position_signal().peek();
        let mut dur = *player.duration_signal().peek();
        if prev_status.is_playing() {
            self.playback_progress(player, true, dur);
        }
        {
            let mut st_sig = player.state_signal();
            st_sig
                .write()
                .apply_local_command(&cmd, &mut pos, &mut dur);
        }
        player.set_progress(pos, dur);

        let next_state = player.state_signal().peek().clone();
        let next_track = next_state.current_track.clone();
        let next_track_id = next_track.as_ref().map(|t| t.id.clone());
        let mut publish_connect_now = true;
        let checkpoint = !matches!(
            &cmd,
            PlayerCommand::SetVolume(_)
                | PlayerCommand::ToggleMute
                | PlayerCommand::SetOfflineOnly(_)
                | PlayerCommand::SetReplayGainMode(_)
                | PlayerCommand::SetReplayGainPreampDb(_)
                | PlayerCommand::SetEndlessFeel(_)
                | PlayerCommand::SetEndlessLoading(_)
                | PlayerCommand::CycleRepeat
        );
        let allow_empty = prev_queue_len > 0 || matches!(&cmd, PlayerCommand::ClearQueue);

        match cmd {
            PlayerCommand::PlayTrack(_)
            | PlayerCommand::PlayQueue { .. }
            | PlayerCommand::PlayCollection { .. } => {
                self.resume_on_endless_append.set(false);
                self.endless_empty_key.set(None);
                self.endless_retry_after.set(None);
                if let Some(track) = next_track {
                    self.load_current_track_in_mpv(player, track, false, None);
                    self.maybe_trigger_endless_refill(player);
                } else {
                    self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
                    self.send_mpv(MpvCommand::Stop);
                }
            }
            PlayerCommand::SelectQueueIndex(idx) => {
                if idx < next_state.queue.len() {
                    self.resume_on_endless_append.set(false);
                    if next_state.status == PlaybackStatus::Loading {
                        if let Some(track) = next_track {
                            self.load_current_track_in_mpv(player, track, false, None);
                            self.maybe_trigger_endless_refill(player);
                        }
                    }
                }
            }
            PlayerCommand::ReplaceUpcoming { .. } => {
                self.resume_on_endless_append.set(false);
                self.endless_empty_key.set(None);
                self.endless_retry_after.set(None);
                self.schedule_gapless_prefetch(player);
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::LoadQueue { autoplay, start_position_ms, .. } => {
                self.resume_on_endless_append.set(false);
                self.endless_empty_key.set(None);
                self.endless_retry_after.set(None);
                if let Some(track) = next_track {
                    let seek = (start_position_ms > 0).then_some(start_position_ms as f64 / 1000.0);
                    self.load_current_track_in_mpv(player, track, !autoplay, seek);
                    if autoplay {
                        self.maybe_trigger_endless_refill(player);
                    }
                } else {
                    self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
                    self.send_mpv(MpvCommand::Stop);
                }
            }
            PlayerCommand::TogglePlayPause => {
                self.resume_on_endless_append.set(false);
                match next_state.status {
                    PlaybackStatus::Paused => {
                        self.tick_play(player, false, dur);
                        self.send_mpv(MpvCommand::Pause);
                        if let Ok(mut mc) = self.media_controls.peek().lock() {
                            mc.update_playback(&PlaybackStatus::Paused, pos);
                        }
                    }
                    PlaybackStatus::Playing => {
                        // The state leaves with this command, and mpv has not started yet.
                        if self.device_moves.waits_for_sound(next_track_id.as_deref()) {
                            player.state_signal().write().status = PlaybackStatus::Loading;
                        }
                        if self.has_live_source() {
                            self.send_mpv(MpvCommand::Play);
                        } else {
                            self.automatic_attempts.set(Default::default());
                            self.reload_current_track(player);
                        }
                        if let Ok(mut mc) = self.media_controls.peek().lock() {
                            mc.update_playback(&PlaybackStatus::Playing, pos);
                        }
                        self.maybe_trigger_endless_refill(player);
                    }
                    PlaybackStatus::Recovering(_) => {
                        self.show_in_system_panel(player);
                        self.automatic_attempts.set(Default::default());
                        self.reload_current_track(player);
                        self.maybe_trigger_endless_refill(player);
                    }
                    PlaybackStatus::Loading => {
                        if let Some(track) = next_track {
                            self.load_current_track_in_mpv(player, track, false, None);
                            self.maybe_trigger_endless_refill(player);
                        }
                    }
                    _ => {}
                }
            }
            PlayerCommand::Next | PlayerCommand::TrackEnded | PlayerCommand::Previous => {
                let is_forward_advance =
                    matches!(cmd, PlayerCommand::Next | PlayerCommand::TrackEnded);
                let is_previous = matches!(cmd, PlayerCommand::Previous);
                if is_previous {
                    self.resume_on_endless_append.set(false);
                }
                // A paused song can be moved to its end.
                let ended_while_paused = matches!(cmd, PlayerCommand::TrackEnded)
                    && prev_status == PlaybackStatus::Paused;
                if matches!(cmd, PlayerCommand::TrackEnded) {
                    self.live_source_gen.set(None);
                }
                let track_changed = next_track_id != prev_track_id;
                let restarted_same = next_state.status == PlaybackStatus::Loading
                    && !track_changed
                    && next_track.is_some();
                if track_changed || restarted_same {
                    if let Some(track) = next_track {
                        self.load_current_track_in_mpv(player, track, ended_while_paused, None);
                    }
                } else if matches!(next_state.status, PlaybackStatus::Paused)
                    && prev_status.is_active()
                {
                    self.send_mpv(MpvCommand::Pause);
                } else if pos == 0.0 {
                    self.seek_gen.peek().fetch_add(1, Ordering::SeqCst);
                    self.send_mpv(MpvCommand::Seek(0.0));
                }

                // EOF safety net: if the last track ended naturally or the user skipped Next at
                // the tail of the queue with Endless on and Repeat off, arm one-shot resume so
                // newly appended Endless tracks start playing cleanly.
                if is_forward_advance
                    && !ended_while_paused
                    && !prev_had_next
                    && next_state.endless
                    && next_state.repeat == RepeatMode::Off
                    && next_state.status == PlaybackStatus::Paused
                    && next_state.current_track.is_some()
                {
                    self.resume_on_endless_append.set(true);
                }
                if !is_previous {
                    self.maybe_trigger_endless_refill(player);
                }
            }
            PlayerCommand::Seek(secs) => {
                if secs.is_finite() {
                    self.seek_gen.peek().fetch_add(1, Ordering::SeqCst);
                    self.send_mpv(MpvCommand::Seek(pos));
                }
            }
            PlayerCommand::SetVolume(vol) => {
                publish_connect_now = false;
                let clamped = vol.clamp(0.0, 1.0);
                self.send_mpv(MpvCommand::SetVolume(clamped));
                if clamped > 0.0 {
                    self.send_mpv(MpvCommand::SetMute(false));
                }
                if let Ok(mut mc) = self.media_controls.peek().lock() {
                    mc.update_volume(clamped);
                }
                self.config.write().volume = clamped;
                // Debounce disk write + Connect WS broadcast (~300ms) while dragging volume slider.
                let deb_gen = self.volume_debounce_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
                let deb_arc = self.volume_debounce_gen.peek().clone();
                let studio = *self;
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    if deb_arc.load(Ordering::SeqCst) == deb_gen {
                        let _ = studio.config.peek().save_to_disk();
                        studio.publish_connect_snapshot(player);
                    }
                });
            }
            PlayerCommand::ToggleMute => {
                self.send_mpv(MpvCommand::SetMute(next_state.muted));
            }
            PlayerCommand::ToggleShuffle => {
                self.schedule_gapless_prefetch(player);
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::EnqueueNext(_)
            | PlayerCommand::EnqueueLast(_)
            | PlayerCommand::EnqueueNextBatch(_)
            | PlayerCommand::EnqueueLastBatch(_)
            | PlayerCommand::MoveQueueItem { .. } => {
                self.schedule_gapless_prefetch(player);
            }
            PlayerCommand::CycleRepeat => {
                self.schedule_gapless_prefetch(player);
                if next_state.repeat == RepeatMode::Off {
                    self.maybe_trigger_endless_refill(player);
                }
            }
            PlayerCommand::RemoveFromQueue(idx) => {
                let active_slot_removed = prev_queue_index == Some(idx);
                if next_track_id != prev_track_id || active_slot_removed {
                    if let Some(track) = next_track {
                        self.load_current_track_in_mpv(
                            player,
                            track,
                            !next_state.status.is_active(),
                            None,
                        );
                    } else {
                        self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
                        self.send_mpv(MpvCommand::Stop);
                        self.scrobbler.set(ScrobbleTracker::default());
                        self.preview_can_count.set(None);
                        if let Ok(mut mc) = self.media_controls.peek().lock() {
                            mc.clear();
                        }
                    }
                } else {
                    self.schedule_gapless_prefetch(player);
                }
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::RemoveTrackFromQueue(ref track_id) => {
                let active_slot_removed =
                    !track_id.is_empty() && prev_track_id.as_deref() == Some(track_id.as_str());
                if next_track_id != prev_track_id || active_slot_removed {
                    if let Some(track) = next_track {
                        self.load_current_track_in_mpv(
                            player,
                            track,
                            !next_state.status.is_active(),
                            None,
                        );
                    } else {
                        self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
                        self.send_mpv(MpvCommand::Stop);
                        self.scrobbler.set(ScrobbleTracker::default());
                        self.preview_can_count.set(None);
                        if let Ok(mut mc) = self.media_controls.peek().lock() {
                            mc.clear();
                        }
                    }
                } else {
                    self.schedule_gapless_prefetch(player);
                }
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::RemoveUpcomingTrackFromQueue(_) => {
                self.schedule_gapless_prefetch(player);
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::ClearQueue => {
                self.resume_on_endless_append.set(false);
                self.endless_empty_key.set(None);
                self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
                self.send_mpv(MpvCommand::Stop);
                self.scrobbler.set(ScrobbleTracker::default());
                self.preview_can_count.set(None);
                if let Ok(mut mc) = self.media_controls.peek().lock() {
                    mc.clear();
                }
            }
            PlayerCommand::SetOfflineOnly(enabled) => {
                self.apply_offline_only(enabled, player);
                if !enabled {
                    self.reason_is_gone(player, PlaybackFailure::OfflineOnly);
                    self.show_in_system_panel(player);
                }
            }
            PlayerCommand::SetReplayGainMode(_) | PlayerCommand::SetReplayGainPreampDb(_) => {}
            PlayerCommand::SetEndless(enabled) => {
                if enabled {
                    self.endless_empty_key.set(None);
                    self.endless_retry_after.set(None);
                    self.maybe_trigger_endless_refill(player);
                } else {
                    self.resume_on_endless_append.set(false);
                    self.schedule_gapless_prefetch(player);
                }
            }
            PlayerCommand::SetEndlessFeel(_) => {
                publish_connect_now = false;
                self.endless_empty_key.set(None);
                self.endless_retry_after.set(None);
            }
            PlayerCommand::AppendEndless {
                ref tracks,
                expected_generation,
            } => {
                let appended = expected_generation == prev_queue_gen
                    && next_state.endless
                    && next_state.queue.len() > prev_queue_len
                    && !tracks.is_empty();
                if appended {
                    self.play_on_or_prefetch(player);
                } else {
                    publish_connect_now = false;
                }
            }
            PlayerCommand::RefreshEndless => {
                self.endless_empty_key.set(None);
                self.endless_retry_after.set(None);
                self.schedule_gapless_prefetch(player);
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::PromoteToManual(_) | PlayerCommand::ClearUpNext => {
                self.schedule_gapless_prefetch(player);
            }
            PlayerCommand::RestoreToQueue(_) => {
                match next_track {
                    Some(track) if prev_track_id.is_none() => {
                        self.load_current_track_in_mpv(player, track, true, None);
                    }
                    _ => self.play_on_or_prefetch(player),
                }
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::ReleaseEndless(_) => {
                publish_connect_now = false;
                self.maybe_trigger_endless_refill(player);
            }
            PlayerCommand::SetEndlessLoading(_) => {
                publish_connect_now = false;
            }
        }

        if checkpoint {
            self.checkpoint_session(player, allow_empty);
        }
        self.push_mini_snapshot(player);
        if publish_connect_now {
            self.publish_connect_snapshot(player);
        }
    }

    /// Songs were added behind the current one: go on with them if it has already ended.
    fn play_on_or_prefetch(&mut self, player: PlayerContext) {
        if go_on_after_the_end(player, self.resume_on_endless_append) {
            if let Some(track) = player.current_track() {
                self.load_current_track_in_mpv(player, track, false, None);
            }
            return;
        }
        self.schedule_gapless_prefetch(player);
    }

    /// Proactively fetches the next batch of Endless tracks when local queue depth drops at or
    /// below the configured refill trigger. Runs online with a 1.5s timeout and falls back
    /// seamlessly to local SQLite sonic neighbors / metadata via `SoulbeetCore::endless_next`.
    pub fn maybe_trigger_endless_refill(&mut self, player: PlayerContext) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        if *self.endless_in_flight.peek() {
            return;
        }
        if self
            .endless_retry_after
            .peek()
            .is_some_and(|until| Instant::now() < until)
        {
            return;
        }

        let endless_cfg = self.config.peek().endless_settings();
        let trigger_remaining = endless_cfg.trigger_remaining as usize;
        let batch_size = endless_cfg.batch_size as usize;
        let include_discovery = endless_cfg.include_discovery;
        let waiting_eof = *self.resume_on_endless_append.peek();

        let (expected_generation, feel, cur_id, req) = {
            let st_sig = player.state_signal();
            let st = st_sig.peek();
            if !st.endless
                || st.endless_waits()
                || st.repeat != RepeatMode::Off
                || st.remote_device_id.is_some()
                || (!waiting_eof && matches!(st.status, PlaybackStatus::Idle | PlaybackStatus::Error(_)))
                || st.remaining_tracks_after_current() > trigger_remaining
            {
                return;
            }
            let Some(cur_track) = st.current_track.as_ref() else {
                return;
            };
            let cur_id = cur_track.id.trim().to_string();
            if cur_id.is_empty() {
                return;
            }
            if self
                .endless_empty_key
                .peek()
                .as_ref()
                .is_some_and(|(g, id, f)| {
                    *g == st.queue_generation && *id == cur_id && *f == st.endless_feel
                })
            {
                return;
            }

            let mut recent_played_ids: Vec<String> = Vec::with_capacity(10);
            recent_played_ids.push(cur_id.clone());
            for id in &st.recent_played_ids {
                if recent_played_ids.len() >= 10 {
                    break;
                }
                let trimmed = id.trim();
                if !trimmed.is_empty() && !recent_played_ids.iter().any(|x| x == trimmed) {
                    recent_played_ids.push(trimmed.to_string());
                }
            }

            let mut exclude_seen: HashSet<String> = HashSet::new();
            let mut exclude_song_ids: Vec<String> = Vec::new();
            let pending_drop_ids: Vec<String> = self
                .pending_drops
                .peek()
                .hidden_ids()
                .map(str::to_string)
                .collect();
            for id in st
                .queue
                .iter()
                .map(|t| t.id.as_str())
                .chain(st.session_history_ids.iter().map(String::as_str))
                .chain(pending_drop_ids.iter().map(String::as_str))
            {
                let trimmed = id.trim();
                if !trimmed.is_empty() && exclude_seen.insert(trimmed.to_string()) {
                    exclude_song_ids.push(trimmed.to_string());
                }
            }

            let req = EndlessRequest {
                recent_played_ids,
                recent_skipped_ids: st.recent_skipped_ids.clone(),
                exclude_song_ids,
                feel: Some(st.endless_feel),
                count: Some(batch_size),
                include_discovery: Some(include_discovery),
            };
            (st.queue_generation, st.endless_feel, cur_id, req)
        };

        self.endless_in_flight.set(true);
        self.apply_local_player_command(player, PlayerCommand::SetEndlessLoading(true));

        let mut studio = *self;
        spawn(async move {
            let res = core.endless_next(req).await;
            let cached_ids = load_cached_track_ids(&core).await;
            let disc_map = load_pending_discovery_map(&core).await;
            studio.endless_in_flight.set(false);

            if studio.controlled_device_id.peek().is_some() {
                if let Some(ref mut saved) = *studio.saved_local_player.write() {
                    saved.state.endless_loading = false;
                    if saved.state.queue_generation == expected_generation {
                        studio.resume_on_endless_append.set(false);
                    }
                } else if player.snapshot().queue_generation == expected_generation {
                    studio.resume_on_endless_append.set(false);
                }
                return;
            }

            let gen_changed = player.snapshot().queue_generation != expected_generation;

            match res {
                Ok(resp) => {
                    if gen_changed {
                        studio.apply_local_player_command(
                            player,
                            PlayerCommand::SetEndlessLoading(false),
                        );
                        studio.maybe_trigger_endless_refill(player);
                        return;
                    }
                    let tracks: Vec<PlayerTrack> = resp
                        .tracks
                        .iter()
                        .map(|t| {
                            endless_track_to_player_track(
                                t,
                                QueueItemOrigin::Endless,
                                &cached_ids,
                                &disc_map,
                            )
                        })
                        .collect();
                    if tracks.is_empty() {
                        studio
                            .endless_empty_key
                            .set(Some((expected_generation, cur_id, feel)));
                        if player.snapshot().queue_generation == expected_generation {
                            studio.resume_on_endless_append.set(false);
                        }
                        studio.apply_local_player_command(
                            player,
                            PlayerCommand::SetEndlessLoading(false),
                        );
                    } else {
                        studio.endless_empty_key.set(None);
                        studio.endless_retry_after.set(None);
                        studio.apply_local_player_command(
                            player,
                            PlayerCommand::AppendEndless {
                                tracks,
                                expected_generation,
                            },
                        );
                        let after = player.snapshot();
                        if after.queue_generation != expected_generation
                            || after.remaining_tracks_after_current() <= trigger_remaining
                        {
                            studio.maybe_trigger_endless_refill(player);
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!("Desktop Endless refill failed: {err}");
                    if gen_changed {
                        studio.apply_local_player_command(
                            player,
                            PlayerCommand::SetEndlessLoading(false),
                        );
                        studio.maybe_trigger_endless_refill(player);
                    } else {
                        studio
                            .endless_retry_after
                            .set(Some(Instant::now() + Duration::from_secs(15)));
                        if player.snapshot().queue_generation == expected_generation {
                            studio.resume_on_endless_append.set(false);
                        }
                        studio.apply_local_player_command(
                            player,
                            PlayerCommand::SetEndlessLoading(false),
                        );
                    }
                }
            }
        });
    }

    /// Toggles Endless continuation on the active player (local or remote over Connect) and
    /// persists the preference to `DesktopConfig` and `SoulbeetCore` in local mode.
    pub fn toggle_endless(&mut self, player: PlayerContext, enabled: bool) {
        let is_remote = self.controlled_device_id.peek().is_some();
        self.handle_player_command(player, PlayerCommand::SetEndless(enabled));
        if is_remote {
            return;
        }
        let mut settings = self.config.peek().endless_settings();
        settings.enabled = enabled;
        self.persist_endless_settings(player, settings);
    }

    /// Updates Endless feel on the active local player and persists the preference.
    pub fn set_endless_feel(&mut self, player: PlayerContext, feel: EndlessFeel) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        self.handle_player_command(player, PlayerCommand::SetEndlessFeel(feel));
        let mut settings = self.config.peek().endless_settings();
        settings.feel = feel;
        self.persist_endless_settings(player, settings);
    }

    /// Strips unplayed Endless tracks after the active track and fetches a fresh batch.
    pub fn refresh_endless(&mut self, player: PlayerContext) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        self.handle_player_command(player, PlayerCommand::RefreshEndless);
    }

    /// Updates all Endless preferences from Desktop Settings, syncing active playback state,
    /// `DesktopConfig` on disk, and `SoulbeetCore` (local cursor + server `/api/settings`).
    pub fn update_endless_settings(&mut self, player: PlayerContext, settings: EndlessSettings) {
        let clean = settings.sanitized();
        let prev = self.config.peek().endless_settings();
        self.persist_endless_settings(player, clean.clone());
        self.apply_endless_change(player, &prev, &clean);
    }

    fn apply_endless_change(
        &mut self,
        player: PlayerContext,
        prev: &EndlessSettings,
        clean: &EndlessSettings,
    ) {
        if self.controlled_device_id.peek().is_none() {
            if prev.enabled != clean.enabled {
                self.apply_local_player_command(player, PlayerCommand::SetEndless(clean.enabled));
            }
            if prev.feel != clean.feel {
                self.apply_local_player_command(player, PlayerCommand::SetEndlessFeel(clean.feel));
            }
            if clean.enabled
                && (prev.trigger_remaining != clean.trigger_remaining
                    || prev.include_discovery != clean.include_discovery)
            {
                self.endless_empty_key.set(None);
                self.maybe_trigger_endless_refill(player);
            }
        } else if let Some(ref mut saved) = *self.saved_local_player.write() {
            saved.state.endless = clean.enabled;
            saved.state.endless_feel = clean.feel;
        }
    }

    fn persist_endless_settings(&mut self, player: PlayerContext, settings: EndlessSettings) {
        let previous = self.config.peek().endless_settings();
        let clean = settings.sanitized();
        if previous == clean {
            return;
        }
        {
            let mut cfg = self.config.write();
            cfg.apply_endless_settings(&clean);
            let _ = cfg.save_to_disk();
        }
        self.sync_endless_settings(player, previous, Some(clean), false, None);
    }

    pub fn retry_endless_settings(&mut self, player: PlayerContext) {
        let previous = self.config.peek().endless_settings();
        self.sync_endless_settings(player, previous, None, true, None);
    }

    pub fn resolve_endless_settings(&mut self, player: PlayerContext, use_local: bool) {
        let previous = self.config.peek().endless_settings();
        self.sync_endless_settings(player, previous, None, false, Some(use_local));
    }

    fn sync_endless_settings(
        &mut self,
        player: PlayerContext,
        previous: EndlessSettings,
        edit: Option<EndlessSettings>,
        replay: bool,
        use_local: Option<bool>,
    ) {
        let Some(core) = self.core.peek().clone() else {
            self.endless_sync.set(EndlessSync::Unavailable);
            return;
        };
        let generation = self.endless_settings_gen.peek().clone();
        let id = generation.fetch_add(1, Ordering::SeqCst) + 1;
        let mut studio = *self;
        AccountTasks::run(self.account_tasks, async move {
            let result = core
                .sync_endless_settings(previous, edit, replay, use_local)
                .await;
            if generation.load(Ordering::SeqCst) != id {
                return;
            }
            let Ok(saved) = result else {
                studio.endless_sync.set(EndlessSync::Failed);
                return;
            };
            studio.endless_sync.set(saved.sync);
            let prev = studio.config.peek().endless_settings();
            if saved.sync != EndlessSync::Unavailable && prev != saved.settings {
                {
                    let mut cfg = studio.config.write();
                    cfg.apply_endless_settings(&saved.settings);
                    let _ = cfg.save_to_disk();
                }
                studio.apply_endless_change(player, &prev, &saved.settings);
            }
        });
    }

    /// Advance the queue and release the signal before triggering a refill,
    /// which can immediately write the same player state.
    fn advance_gapless_track(
        mut player: PlayerContext,
        status: PlaybackStatus,
    ) -> Option<PlayerTrack> {
        let mut pos = *player.position_signal().peek();
        let mut dur = *player.duration_signal().peek();
        let current = {
            let mut st_sig = player.state_signal();
            let mut st = st_sig.write();
            st.apply_local_command(&PlayerCommand::TrackEnded, &mut pos, &mut dur);
            if st.current_track.is_some() {
                st.status = status;
            }
            st.current_track.clone()
        };
        player.set_progress(0.0, dur);
        current
    }

    /// Puts the cover of `track` into the system panel, unless another song has come meanwhile.
    fn cover_is_ready(
        &self,
        player: PlayerContext,
        track: PlayerTrack,
        load_gen: u64,
        cover: Option<PathBuf>,
    ) {
        let shown = player
            .state_signal()
            .peek()
            .current_track
            .as_ref()
            .is_some_and(|current| current.id == track.id);
        if !shown
            || self.controlled_device_id.peek().is_some()
            || self.load_gen.peek().load(Ordering::SeqCst) != load_gen
        {
            return;
        }
        if let Ok(mut mc) = self.media_controls.peek().lock() {
            mc.update_metadata(&MediaTrackMeta {
                title: track.title,
                artist: track.artist,
                album: track.album,
                duration_secs: track.duration_secs,
                local_cover_art_path: cover,
                fallback_cover_url: None,
            });
        }
        self.show_in_system_panel(player);
    }

    /// Handles a seamless gapless transition emitted by `libmpv` without re-issuing `LoadTrack`.
    fn handle_gapless_advance(&mut self, player: PlayerContext, state: MpvPlaybackState) {
        let before = player.state_signal().peek().status.clone();
        let mapped = desktop_playback_status(state);
        let status = recovery::merge_mpv_status(&before, &mapped, true).unwrap_or(before);
        let current = Self::advance_gapless_track(player, status.clone());
        self.automatic_attempts.set(Default::default());
        if let Some(track) = current {
            let load_gen = self.load_gen.peek().load(Ordering::SeqCst);
            self.scrobbler.write().prepare(&track, load_gen, false, None);
            self.resolve_play_origin(player);
            if status.is_playing() {
                self.tick_play(player, true, 0.0);
            } else {
                self.preview_can_count.set(None);
                self.checkpoint_session(player, false);
            }
            if let Some(core) = self.core.peek().clone() {
                let studio = *self;
                spawn(async move {
                    let local_art = match track.cover_art_id.as_deref() {
                        Some(cid) => core
                            .cache()
                            .get_or_fetch_cover_art(cid, Some(320), core.is_offline_only())
                            .await
                            .ok(),
                        None => None,
                    };
                    studio.cover_is_ready(player, track, load_gen, local_art);
                });
            }
            self.schedule_gapless_prefetch(player);
            self.maybe_trigger_endless_refill(player);
        }

        self.push_mini_snapshot(player);
        self.publish_connect_snapshot(player);
    }

    /// The setting is saved: everything in the app follows it. See `set_offline_only`.
    fn apply_offline_only(&mut self, enabled: bool, player: PlayerContext) {
        self.prefetch_cancel.peek().store(true, Ordering::SeqCst);
        self.send_mpv(MpvCommand::RetainPrefetch(None));
        self.config.write().offline_only = enabled;
        let core_opt = self.core.peek().clone();
        if let Some(ref core) = core_opt {
            core.set_offline_only(enabled);
        }
        self.bump_library();

        if enabled {
            self.pin_downloads.peek().cancel(None);
            // Immediately sever Connect & Transfers WS and cancel reconnect supervisor loops.
            self.connect_gen.peek().fetch_add(1, Ordering::SeqCst);
            self.connect_cmd_gen.peek().fetch_add(1, Ordering::SeqCst);
            self.transfers_gen.peek().fetch_add(1, Ordering::SeqCst);
            self.transfers_supervisor_running
                .peek()
                .store(false, Ordering::SeqCst);
            self.left_devices.write().clear();
            self.taken_music.set(None);
            // Its answer cannot come here any more. The music stays paused where it was.
            self.device_moves.forget();
            if self.controlled_device_id.peek().is_some() {
                self.exit_remote_control_mode(player, true);
            }
            self.sync_status.write().connect_online = false;
            self.connect_devices.set(Vec::new());
            self.connect_status.set(ui::ConnectHubStatus::Connecting);
            self.transfers_snapshot.set(TransferSnapshot::default());
            self.forget_acquired();
            if let Some(core) = core_opt {
                // The core ends the connection of the transfers itself, and keeps what it cannot
                // ask for again.
                spawn(async move { core.connect_client().disconnect().await });
            }
        } else {
            self.drain_outbox_bg();
            if self.sync_status.peek().last_sync_unix.is_none() {
                self.read_library(player);
            }
            self.retry_endless_settings(player);
            if let Some(core) = core_opt {
                self.refresh_pinned_downloads(core.clone(), None);
                if self.config.peek().soulbeet_base_url.is_some() {
                    self.start_supervised_connect(core.clone(), player);
                    self.start_supervised_transfers(core, player);
                }
            }
        }
    }

    /// Connects once to `client-core`'s internal Connect WS supervisor and drives `connect_online`
    /// and `connect_devices` reactively from `subscribe_state()` without racing `client-core`'s
    /// built-in exponential-backoff reconnect loop.
    pub fn start_supervised_connect(&mut self, core: Arc<SoulbeetCore>, player: PlayerContext) {
        let my_gen = self.connect_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
        // The previous supervisor may have owned an unfinished edit slot.
        self.connect_queue_edits.write().cancel();
        self.device_moves.reset();
        let gen_arc = self.connect_gen.peek().clone();
        self.connect_status.set(ui::ConnectHubStatus::Connecting);
        let mut studio = *self;

        spawn(async move {
            let mut event_rx = core.connect_client().subscribe();
            let mut state_rx = core.connect_client().subscribe_state();

            // Retry ONLY the very first `connect_ws` dial until `client-core`'s own internal
            // reconnect supervisor starts cleanly.
            let mut backoff_secs = 2u64;
            let mut dial_failures = 0u32;
            loop {
                if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                    return;
                }
                match core.connect_ws(Duration::from_secs(20)).await {
                    Ok(()) => break,
                    Err(err) => {
                        tracing::debug!("Initial Connect WS dial failed: {err}");
                        dial_failures = dial_failures.saturating_add(1);
                        if studio.sync_status.peek().connect_online {
                            studio.sync_status.write().connect_online = false;
                        }
                        if dial_failures >= 2
                            && *studio.connect_status.peek() != ui::ConnectHubStatus::Unavailable
                        {
                            studio.connect_status.set(ui::ConnectHubStatus::Unavailable);
                        }
                        tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                        backoff_secs = (backoff_secs * 2).min(30);
                    }
                }
            }

            const DISCONNECT_UNAVAILABLE_AFTER: Duration = Duration::from_secs(5);
            let mut disconnected_since: Option<tokio::time::Instant> = None;
            let mut was_connected = false;
            let mut device_break = ui::DeviceBreak::default();

            let apply_state = |studio: &mut DesktopStudio,
                                   player: PlayerContext,
                                   snap: &client_core::connect::ConnectState,
                                   device_break: &mut ui::DeviceBreak,
                                   disconnected_since: &mut Option<tokio::time::Instant>,
                                   was_connected: &mut bool| {
                let became_connected = snap.connected && !*was_connected;
                if !snap.connected {
                    studio.moving(player).loses_the_others();
                }
                *was_connected = snap.connected;
                if studio.sync_status.peek().connect_online != snap.connected {
                    studio.sync_status.write().connect_online = snap.connected;
                }
                let next_status = if snap.connected {
                    *disconnected_since = None;
                    ui::ConnectHubStatus::Connected
                } else {
                    let since = disconnected_since.get_or_insert_with(tokio::time::Instant::now);
                    if since.elapsed() >= DISCONNECT_UNAVAILABLE_AFTER {
                        ui::ConnectHubStatus::Unavailable
                    } else {
                        ui::ConnectHubStatus::Connecting
                    }
                };
                if *studio.connect_status.peek() != next_status {
                    studio.connect_status.set(next_status);
                }
                let next_devices = convert_connect_devices(&snap.devices);
                let active_id = snap.active_device_id.clone().or_else(|| {
                    next_devices
                        .iter()
                        .find(|d| d.is_active)
                        .map(|d| d.device_id.clone())
                });
                let active_name = next_devices
                    .iter()
                    .find(|d| d.is_active)
                    .map(|d| d.name.clone());
                if player.state_signal().peek().active_device_name != active_name {
                    player.state_signal().write().active_device_name = active_name;
                }
                studio.keep_last_seen();
                if !connect_devices_visibly_equal(&studio.connect_devices.peek(), &next_devices) {
                    studio.connect_devices.set(next_devices.clone());
                }

                let moving = studio.moving(player).listed(&next_devices);
                studio.left_devices.write().hear(&next_devices);
                studio.stop_taken_music(player, &core, my_gen);
                let local_device_id = studio.config.peek().device_id.clone();

                // Reconcile Remote Control Mode with the live Connect device list.
                let current_controlled = studio.controlled_device_id.peek().clone();
                if let Some(ctrl_id) = current_controlled {
                    let away = player.state_signal().peek().remote_away;
                    let now_ms = ui::monotonic_ms();
                    if let Some(device) = device_break.heard(&next_devices, &ctrl_id, away, now_ms) {
                        studio.mirror_remote_device_into_player(player, device);
                    } else {
                        studio.wait_for_controlled_device(player, &ctrl_id, device_break);
                    }
                } else if !moving {
                    let local_is_active = player.state_signal().peek().status.is_active();
                    let entered = should_auto_enter_remote_control(
                        &next_devices,
                        active_id.as_deref(),
                        &local_device_id,
                        local_is_active,
                        &studio.left_devices.peek(),
                    );
                    if let Some(remote_active_id) = entered {
                        studio.enter_remote_control_mode(
                            player,
                            remote_active_id,
                            &next_devices,
                        );
                    }
                }

                if became_connected {
                    studio.drain_outbox_bg();
                    if matches!(*studio.endless_sync.peek(), EndlessSync::Failed | EndlessSync::Unavailable) {
                        studio.retry_endless_settings(player);
                    }
                    studio.publish_local_connect_snapshot(player);
                }
            };

            let initial_state = state_rx.borrow_and_update().clone();
            apply_state(
                &mut studio,
                player,
                &initial_state,
                &mut device_break,
                &mut disconnected_since,
                &mut was_connected,
            );

            loop {
                if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                    if core.is_offline_only() {
                        core.connect_client().disconnect().await;
                    }
                    break;
                }

                tokio::select! {
                    changed = state_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                            if core.is_offline_only() {
                                core.connect_client().disconnect().await;
                            }
                            break;
                        }
                        let snap = state_rx.borrow_and_update().clone();
                        apply_state(
                            &mut studio,
                            player,
                            &snap,
                            &mut device_break,
                            &mut disconnected_since,
                            &mut was_connected,
                        );
                    }
                    ev_res = event_rx.recv() => {
                        match ev_res {
                            Ok(ConnectServerEventDto::MemberCommand { command, delivery }) => {
                                if delivery.is_some_and(|stamp| stamp.is_fresh())
                                    && studio.member_target(&state_rx.borrow())
                                    && gen_arc.load(Ordering::SeqCst) == my_gen
                                    && studio.is_current_core(&core) && !core.is_offline_only()
                                {
                                    studio.apply_member_command(player, command);
                                }
                            }
                            Ok(ConnectServerEventDto::Command { from_device_id, command }) => {
                                if matches!(command, ConnectCommandDto::Pause)
                                    && ui::TakenMusic::holds_pause_of(
                                        &mut studio.taken_music.write(),
                                        &from_device_id,
                                        ui::monotonic_ms(),
                                    )
                                {
                                    continue;
                                }
                                apply_connect_command(
                                    studio,
                                    player,
                                    core.clone(),
                                    my_gen,
                                    command,
                                );
                            }
                            // Lists and mirrored states are driven by `state_rx.changed()` above.
                            Ok(ConnectServerEventDto::PlaybackUpdated { device_id, snapshot }) => {
                                let said = core_snapshot_to_shared(&snapshot);
                                studio.moving(player).heard(&device_id, &said);
                            }
                            Ok(ConnectServerEventDto::DeviceList { .. }) => {}
                            Err(broadcast::error::RecvError::Lagged(n)) => {
                                tracing::debug!("Connect WS lagged {n} events; continuing");
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {
                        if disconnected_since
                            .is_some_and(|since| since.elapsed() >= DISCONNECT_UNAVAILABLE_AFTER)
                            && *studio.connect_status.peek() != ui::ConnectHubStatus::Unavailable
                        {
                            studio.connect_status.set(ui::ConnectHubStatus::Unavailable);
                        }
                        let waits_for = studio.controlled_device_id.peek().clone();
                        if let Some(id) = waits_for.filter(|_| player.state_signal().peek().remote_away) {
                            studio.wait_for_controlled_device(player, &id, &mut device_break);
                        }
                    }
                }
            }

            if gen_arc.load(Ordering::SeqCst) == my_gen {
                if studio.sync_status.peek().connect_online {
                    studio.sync_status.write().connect_online = false;
                }
                if !studio.connect_devices.peek().is_empty() {
                    studio.connect_devices.set(Vec::new());
                }
                let exit_status = if core.is_offline_only() {
                    ui::ConnectHubStatus::Connecting
                } else {
                    ui::ConnectHubStatus::Unavailable
                };
                if *studio.connect_status.peek() != exit_status {
                    studio.connect_status.set(exit_status);
                }
            }
        });
    }

    /// Connects once to `client-core`'s `/api/downloads/updates` supervisor, keeps
    /// `transfers_snapshot` updated live, coalesces `Imported`-triggered library refreshes via a
    /// trailing debounce, and drives Acquire & Play stage progression without blind polling.
    pub fn start_supervised_transfers(&mut self, core: Arc<SoulbeetCore>, player: PlayerContext) {
        let my_gen = self.transfers_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
        let gen_arc = self.transfers_gen.peek().clone();
        let running_arc = self.transfers_supervisor_running.peek().clone();
        running_arc.store(true, Ordering::SeqCst);
        self.transfers_refused.set(false);
        let mut studio = *self;

        spawn(async move {
            let _running_guard = TransfersSupervisorGuard {
                gen_arc: gen_arc.clone(),
                my_gen,
                running_arc,
            };

            if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                return;
            }
            studio.inbox.reload();

            let mut snap_rx = core.transfers_client().subscribe_snapshot();
            let mut ev_rx = core.transfers_client().subscribe_events();

            // Call `connect_transfers_ws()` once: `TransfersClient::connect()` already spawns its
            // own internal exponential-backoff reconnect supervisor on transient dial failures.
            // Stop cleanly on HTTP 401/403 or unconfigured/offline errors instead of retrying forever.
            let dialed = {
                let dial = core.connect_transfers_ws();
                tokio::pin!(dial);
                loop {
                    tokio::select! {
                        dialed = &mut dial => break dialed,
                        Ok(()) = snap_rx.changed() => {
                            let snap = snap_rx.borrow_and_update().clone();
                            if gen_arc.load(Ordering::SeqCst) == my_gen {
                                studio.transfers_snapshot.set(snap);
                            }
                        }
                    }
                }
            };
            if gen_arc.load(Ordering::SeqCst) == my_gen {
                studio.hear_of_transfers(core.transfer_snapshot().await);
            }
            match dialed {
                Ok(()) => {}
                Err(CoreError::ServerHttp {
                    status: 401 | 403, ..
                }) => {
                    tracing::warn!(
                        "Transfers WS rejected with HTTP 401/403; stopping Desktop supervisor"
                    );
                    return;
                }
                Err(CoreError::Offline(_) | CoreError::NotConfigured(_) | CoreError::Url(_)) => {
                    tracing::debug!(
                        "Transfers WS unavailable for current configuration; stopping Desktop supervisor"
                    );
                    return;
                }
                Err(err) => {
                    tracing::debug!(
                        "Initial Transfers WS dial failed ({err}); waiting on client-core supervisor"
                    );
                }
            }

            if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                return;
            }

            studio.one_star.check();

            let import_sync_gen = Arc::new(AtomicU64::new(0));
            let domain_sync_gen = Arc::new(AtomicU64::new(0));
            let pending_import_titles: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let mut last_server_epoch: Option<String> = None;
            let mut first_answer = false;
            let mut applied_revisions = shared::events::DomainRevisions::default();
            let mut last_local_hour: u32 = chrono::Timelike::hour(&chrono::Local::now());
            let mut mixes_valid_until_ms: Option<i64> =
                core.mixes_valid_until_unix_ms().await.ok().flatten();
            let mut boundary_interval = tokio::time::interval(Duration::from_secs(16));
            boundary_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut liveness_interval = tokio::time::interval(Duration::from_secs(2));
            liveness_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            let trigger_silent_domain_sync = |domain_sync_gen: &Arc<AtomicU64>,
                                              core: &Arc<SoulbeetCore>,
                                              gen_arc: &Arc<AtomicU64>,
                                              my_gen: u64,
                                              mut studio_sync: DesktopStudio,
                                              player: PlayerContext| {
                let my_sync = domain_sync_gen.fetch_add(1, Ordering::SeqCst) + 1;
                let sync_gen_bg = domain_sync_gen.clone();
                let core_sync = core.clone();
                let gen_arc_sync = gen_arc.clone();
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    if sync_gen_bg.load(Ordering::SeqCst) != my_sync
                        || gen_arc_sync.load(Ordering::SeqCst) != my_gen
                        || core_sync.is_offline_only()
                    {
                        return;
                    }
                    let current = || gen_arc_sync.load(Ordering::SeqCst) == my_gen;
                    studio_sync.sync_in_silence(&core_sync, player, current).await;
                });
            };

            loop {
                if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                    break;
                }

                tokio::select! {
                    changed = snap_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                            break;
                        }
                        let snap = snap_rx.borrow_and_update().clone();
                        studio.hear_of_transfers(snap);
                    }
                    ev_res = ev_rx.recv() => {
                        if one_star::settings_may_have_changed(&ev_res) {
                            studio.one_star.check();
                        }
                        match ev_res {
                            Ok(TransferEvent::Imported { title, .. }) => {
                                if gen_arc.load(Ordering::SeqCst) != my_gen || core.is_offline_only() {
                                    break;
                                }
                                {
                                    let mut guard = pending_import_titles
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                                    guard.push(title);
                                }
                                let sync_gen = import_sync_gen.fetch_add(1, Ordering::SeqCst) + 1;
                                let core_sync = core.clone();
                                let gen_arc_sync = gen_arc.clone();
                                let import_sync_gen_bg = import_sync_gen.clone();
                                let pending_titles_bg = pending_import_titles.clone();
                                let mut studio_sync = studio;
                                spawn(async move {
                                    tokio::time::sleep(Duration::from_millis(1500)).await;
                                    if import_sync_gen_bg.load(Ordering::SeqCst) != sync_gen
                                        || gen_arc_sync.load(Ordering::SeqCst) != my_gen
                                        || core_sync.is_offline_only()
                                    {
                                        return;
                                    }
                                    let titles: Vec<String> = {
                                        let mut guard = pending_titles_bg
                                            .lock()
                                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                                        std::mem::take(&mut *guard)
                                    };
                                    if titles.is_empty() {
                                        return;
                                    }
                                    studio_sync.sync_silently(&core_sync).await;
                                    if gen_arc_sync.load(Ordering::SeqCst) != my_gen
                                        || core_sync.is_offline_only()
                                    {
                                        return;
                                    }
                                    studio_sync.refresh_cache_and_playlists().await;
                                    studio_sync.bump_library();
                                    studio_sync.refresh_pinned_downloads(core_sync, None);
                                    studio_sync.notices.show(format_imported_tracks_toast(&titles));
                                });
                            }
                            Ok(TransferEvent::AcquireAndPlay(acq_ev)) => {
                                handle_desktop_acquire_event(
                                    &mut studio,
                                    player,
                                    &core,
                                    acq_ev,
                                )
                                .await;
                            }
                            Ok(TransferEvent::RevisionsSync {
                                server_epoch,
                                revisions,
                            }) => {
                                first_answer |= last_server_epoch.is_none();
                                let missed = silent_sync::missed(
                                    &mut last_server_epoch,
                                    &mut applied_revisions,
                                    server_epoch,
                                    revisions,
                                );
                                if missed.messages {
                                    studio.inbox.reload();
                                }
                                if missed.settings {
                                    studio.invalidate_library_preferences();
                                }
                                if missed.library {
                                    trigger_silent_domain_sync(
                                        &domain_sync_gen,
                                        &core,
                                        &gen_arc,
                                        my_gen,
                                        studio,
                                        player,
                                    );
                                }
                            }
                            Ok(TransferEvent::DomainChanged {
                                domain,
                                rev,
                                curation_patch,
                                resource_id,
                            }) => {
                                let previous = applied_revisions.get(domain);
                                if rev <= previous {
                                    continue;
                                }
                                if studio.refresh_single_setting(domain, previous, rev, resource_id.as_deref()) {
                                    applied_revisions.set(domain, rev);
                                    continue;
                                }
                                if let Some(mut patch) = curation_patch {
                                    if patch.starred.is_some()
                                        && hearts::is_older(&core, &patch.song_id).await
                                    {
                                        patch.starred = None;
                                    }
                                    apply_desktop_remote_curation_patch(
                                        &mut studio,
                                        player,
                                        &core,
                                        &patch,
                                    );
                                }
                                applied_revisions.set(domain, rev);
                                if domain == StateDomain::Notifications {
                                    studio.inbox.reload();
                                    continue;
                                }
                                if domain == StateDomain::Settings {
                                    let previous = studio.config.peek().endless_settings();
                                    studio.sync_endless_settings(player, previous, None, false, None);
                                }
                                if matches!(
                                    domain,
                                    StateDomain::Mixes
                                        | StateDomain::Discovery
                                        | StateDomain::Settings
                                        | StateDomain::Playlists
                                ) {
                                    studio.spawn_refresh_contextual_mixes();
                                }
                                trigger_silent_domain_sync(
                                    &domain_sync_gen,
                                    &core,
                                    &gen_arc,
                                    my_gen,
                                    studio,
                                    player,
                                );
                            }
                            Ok(TransferEvent::Notification { notification, rev }) => {
                                if rev > applied_revisions.get(StateDomain::Notifications) {
                                    applied_revisions.set(StateDomain::Notifications, rev);
                                }
                                studio.inbox.arrived(*notification);
                            }
                            Ok(TransferEvent::DiscoveryProgress(progress)) => {
                                let prev = studio.discovery_progress.peek().clone();
                                let next_progress = *progress;
                                let profile_became_done =
                                    next_progress.profiles.iter().any(|pp| {
                                        pp.phase == ProfilePhase::Done
                                            && prev.as_ref().is_none_or(|old| {
                                                !old.profiles.iter().any(|op| {
                                                    op.profile.eq_ignore_ascii_case(&pp.profile)
                                                        && op.phase == ProfilePhase::Done
                                                })
                                            })
                                    });
                                let became_terminal = next_progress.is_terminal()
                                    && prev.as_ref().is_none_or(|old| !old.is_terminal());
                                let (label, pct) = ui::i18n::discovery_progress_summary_localized(
                                    &next_progress,
                                    &studio.contextual_mixes.peek(),
                                    studio.settings_translator(),
                                );
                                let running = next_progress.status == GenerationStatus::Running;
                                let next_label = running.then_some(label);
                                let next_pct = running.then_some(pct);
                                let next_opt = Some(next_progress);
                                if prev != next_opt {
                                    studio.discovery_progress.set(next_opt);
                                }
                                if *studio.discovery_generating.peek() != running {
                                    studio.discovery_generating.set(running);
                                }
                                if *studio.discovery_progress_label.peek() != next_label {
                                    studio.discovery_progress_label.set(next_label);
                                }
                                if *studio.discovery_progress_pct.peek() != next_pct {
                                    studio.discovery_progress_pct.set(next_pct);
                                }
                                if profile_became_done || became_terminal {
                                    studio.spawn_refresh_contextual_mixes();
                                    trigger_silent_domain_sync(
                                        &domain_sync_gen,
                                        &core,
                                        &gen_arc,
                                        my_gen,
                                        studio,
                                        player,
                                    );
                                }
                            }
                            Ok(TransferEvent::AutoDownload(event)) => {
                                studio.auto_downloads.write().push(event);
                            }
                            Ok(TransferEvent::Unconfirmed(request)) => {
                                let list = studio.transfers_snapshot.peek();
                                let t = studio.settings_translator();
                                studio.asked_songs().doubt(&request.request_id, &list, t);
                            }
                            Ok(TransferEvent::Snapshot(_))
                            | Ok(TransferEvent::LibraryImport(_)) => {}
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                tracing::warn!(
                                    skipped,
                                    "Transfers WS lagged; triggering silent domain resync"
                                );
                                studio.inbox.reload();
                                studio.invalidate_library_preferences();
                                trigger_silent_domain_sync(
                                    &domain_sync_gen,
                                    &core,
                                    &gen_arc,
                                    my_gen,
                                    studio,
                                    player,
                                );
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    _ = liveness_interval.tick() => {
                        // A line that has gone silent does not tell about it.
                        studio.one_star.adopt();
                        if first_answer {
                            let missed = silent_sync::missed_the_start(&studio.sync_status.peek());
                            first_answer = missed.is_none();
                            match missed {
                                Some(true) => trigger_silent_domain_sync(
                                    &domain_sync_gen,
                                    &core,
                                    &gen_arc,
                                    my_gen,
                                    studio,
                                    player,
                                ),
                                // That sync may have needed Navidrome only.
                                Some(false) => {
                                    let core = core.clone();
                                    spawn(async move { studio.tell_lost_removals(&core).await });
                                }
                                None => {}
                            }
                        }
                    }
                    _ = boundary_interval.tick() => {
                        let cur_hour = chrono::Timelike::hour(&chrono::Local::now());
                        let now_ms = Utc::now().timestamp_millis();
                        let expired = mixes_valid_until_ms.is_some_and(|until| now_ms >= until);
                        if cur_hour != last_local_hour || expired {
                            last_local_hour = cur_hour;
                            // Advance optimistically by 60s so we never tight-loop while sync runs
                            // or if the sync transiently fails.
                            mixes_valid_until_ms = Some(now_ms + 60_000);
                            trigger_silent_domain_sync(
                                &domain_sync_gen,
                                &core,
                                &gen_arc,
                                my_gen,
                                studio,
                                player,
                            );
                        } else if let Ok(Some(fresh_until)) = core.mixes_valid_until_unix_ms().await {
                            if mixes_valid_until_ms.is_none_or(|cur| fresh_until > cur) {
                                mixes_valid_until_ms = Some(fresh_until);
                            }
                        }
                    }
                }
            }

            if gen_arc.load(Ordering::SeqCst) == my_gen {
                studio.transfers_snapshot.set(TransferSnapshot::default());
            }
        });
    }

    /// Takes over what the running connection tells. It gives up only when its account is refused.
    fn hear_of_transfers(&mut self, told: TransferSnapshot) {
        let is_refused = told.freshness == Freshness::Off;
        if *self.transfers_refused.peek() != is_refused {
            self.transfers_refused.set(is_refused);
        }
        let was_live = self.transfers_snapshot.peek().freshness.allows_changes();
        if told.freshness.allows_changes() != was_live {
            self.one_star.adopt();
        }
        if *self.transfers_snapshot.peek() != told {
            self.asked_songs().leave_to(&told);
            let before = self.transfers_snapshot.peek().waiting.clone();
            if before != told.waiting {
                (self.asked_songs()).follow_waiting(self.acquire_choices, &before, &told.waiting);
            }
            self.transfers_snapshot.set(told);
        }
    }

    /// How far the list of transfers can be trusted.
    pub fn list_freshness(&self, player: PlayerContext) -> Freshness {
        let is_wanted = self.has_soulbeet_server() && !player.offline_only();
        let told = self.transfers_snapshot.read().freshness;
        shown_freshness(is_wanted, told, (self.transfers_refused)())
    }

    /// Stops the downloads of these items. The error says why the server refused one of them.
    pub async fn cancel_server_transfers(self, items: Vec<String>) -> Result<(), String> {
        let (core, account) = (self.transfers_core()?, ui::TransferAccount::now());
        let stopped = core.stop_downloads(&items).await;
        stopped.map_err(|e| self.transfer_refusal(account, &e))
    }

    /// Looks in the library again for these items. The error says why the server did not.
    pub async fn check_library(self, items: Vec<String>) -> Result<(), String> {
        let (core, account) = (self.transfers_core()?, ui::TransferAccount::now());
        let looked = core.check_library(&items).await;
        looked.map_err(|e| self.transfer_refusal(account, &e))
    }

    pub async fn fetch_transfer_match_choices(self, item: String) -> Result<MatchChoices, String> {
        let (core, account) = (self.transfers_core()?, ui::TransferAccount::now());
        let choices = core.fetch_import_choices(&item).await;
        choices.map_err(|e| self.transfer_refusal(account, &e))
    }

    pub async fn resolve_transfer_match(
        self,
        request: ImportRequest,
    ) -> Result<(), ui::RefusedRequest> {
        let (core, account) = (self.transfers_core()?, ui::TransferAccount::now());
        let ImportRequest { item, choice, job } = request;
        let accepted = core.resolve_import_choice(&item, choice, job).await;
        accepted.map_err(|e| refused_import(self.transfer_refusal(account, &e), &e))
    }

    fn transfer_refusal(self, account: ui::TransferAccount, error: &CoreError) -> String {
        transfer_refusal(account, self.settings_translator(), self.notices, error)
    }

    /// What the server recorded about a download.
    pub async fn job_diagnostics(self, job_id: String) -> Result<JobDiagnostics, String> {
        let (core, account) = (self.transfers_core()?, ui::TransferAccount::now());
        let recorded = core.job_diagnostics(&job_id).await;
        recorded.map_err(|e| self.transfer_refusal(account, &e))
    }

    /// Takes finished songs off the list of transfers. The server is not asked.
    pub fn clear_transfer_history(&self, items: Vec<String>) {
        if let Some(core) = self.core.peek().clone() {
            spawn(async move {
                core.clear_transfer_history(&items).await;
            });
        }
    }

    /// Takes transfers that ended with nothing kept off the list. The server is not asked.
    pub fn dismiss_transfers(&self, items: Vec<String>) {
        if let Some(core) = self.core.peek().clone() {
            spawn(async move {
                core.dismiss_transfers(&items).await;
            });
        }
    }

    pub async fn preview_discard(self, item: String) -> Result<DiscardReply, String> {
        let core = self.transfers_core()?;
        let reply = core.preview_discard(&item).await;
        reply.map_err(|e| discard_error(self.settings_translator(), &e))
    }

    pub async fn discard_downloads(
        self,
        item: String,
        scope: String,
    ) -> Result<DiscardReply, String> {
        let core = self.transfers_core()?;
        let reply = core.discard_downloads(&item, &scope).await;
        reply.map_err(|e| discard_error(self.settings_translator(), &e))
    }

    fn transfers_core(&self) -> Result<Arc<SoulbeetCore>, String> {
        let unreachable = || {
            self.settings_translator()
                .errors_server_unreachable()
                .to_string()
        };
        self.core.peek().clone().ok_or_else(unreachable)
    }

    /// A successful password change can still fail to save the renewed session on disk.
    pub async fn change_account_password(
        &mut self,
        current_password: String,
        new_password: String,
    ) -> Result<bool, String> {
        let Some(core) = self.core.peek().clone() else {
            return Err("Connect a Soulbeet server first.".into());
        };
        let renewed = core
            .change_password(&current_password, &new_password)
            .await
            .map_err(|e| e.to_string())?;
        if !self.is_current_core(&core) {
            return Err(self.settings_translator().settings_desktop_save_failed().into());
        }
        if let Some(new_token) = renewed {
            let mut cfg = self.config.peek().clone();
            cfg.auth_kind = DesktopAuthKind::SessionCookie;
            cfg.auth_token = Some(new_token);
            let saved = cfg.save_to_disk();
            self.config.set(cfg);
            return Ok(saved.is_ok());
        }
        Ok(true)
    }

    pub fn settings_translator(&self) -> ui::Translator {
        ui::Translator(
            self.locale_ctx
                .map(|ctx| *ctx.locale.peek())
                .unwrap_or(ui::Locale::En),
        )
    }

    fn save_device_settings(&mut self, next: DesktopConfig) -> bool {
        if next.save_to_disk().is_err() {
            self.show_notice(self.settings_translator().settings_desktop_save_failed());
            return false;
        }
        self.config.set(next);
        true
    }

    pub fn set_replaygain(&mut self, mode: ReplayGainMode) {
        let mut next = self.config.peek().clone();
        if next.replaygain == mode {
            return;
        }
        next.apply_replaygain(mode);
        if self.save_device_settings(next) {
            self.send_mpv(MpvCommand::SetReplayGain(mode));
        }
    }

    pub fn set_oled_mode(&mut self, enabled: bool, player: PlayerContext) {
        let mut next = self.config.peek().clone();
        next.oled_mode = enabled;
        if self.save_device_settings(next) {
            self.push_mini_snapshot(player);
        }
    }

    pub fn set_storage_limit(&mut self, gb: u64) {
        let Some(core) = self.core.peek().clone() else { return };
        let gb = gb.clamp(1, 512);
        if *self.storage_save.peek() == StorageSave::Saving || self.config.peek().cache_max_gb == gb {
            return;
        }
        self.storage_save.set(StorageSave::Saving);
        let mut studio = *self;
        AccountTasks::run(self.account_tasks, async move {
            let previous = core.cache_policy().await;
            let mut policy = previous.clone();
            policy.max_bytes = gb * 1024 * 1024 * 1024;
            let raised = policy.max_bytes > previous.max_bytes;
            let result = core.set_cache_policy(policy).await;
            if !studio.is_current_core(&core) {
                return;
            }
            match result {
                Ok(()) => {
                    let mut cfg = studio.config.peek().clone();
                    cfg.cache_max_gb = gb;
                    if studio.save_device_settings(cfg) {
                        studio.storage_save.set(StorageSave::Idle);
                        if raised {
                            studio.refresh_pinned_downloads(core.clone(), None);
                        }
                    } else {
                        let _ = core.set_cache_policy(previous).await;
                        studio.storage_save.set(StorageSave::Failed);
                    }
                }
                Err(CoreError::AudioStorageFull) => {
                    studio.storage_save.set(StorageSave::TooLow);
                }
                Err(_) => {
                    studio.storage_save.set(StorageSave::Failed);
                }
            }
            if let Ok(stats) = core.cache_stats().await {
                studio.cache_stats.set(Some(stats));
                studio.bump_library();
            }
        });
    }

    /// Updates Desktop's UI language preference, persisting non-pseudo choices to `DesktopConfig`
    /// and forwarding them to `SoulbeetCore` (`set_active_locale` + `set_locale_preference`).
    pub fn set_locale_preference(&mut self, choice: Option<ui::Locale>, player: PlayerContext) {
        if let Some(loc) = choice {
            if loc.is_pseudo() {
                if let Some(mut ctx) = self.locale_ctx {
                    ctx.set_override(loc);
                }
                self.push_mini_snapshot(player);
                return;
            }
        }

        let persisted_tag = choice.map(|loc| loc.bcp47().to_string());
        {
            let mut cfg = self.config.write();
            cfg.locale = persisted_tag.clone();
            let _ = cfg.save_to_disk();
        }

        let effective = ui::LocaleContext::resolve_effective(choice, ui::detect_system_locale());
        if let Some(mut ctx) = self.locale_ctx {
            ctx.set_preference(choice);
        }
        self.push_mini_snapshot(player);

        if let Some(core) = self.core.peek().clone() {
            core.set_active_locale(effective.bcp47().to_string());
            spawn(async move {
                if let Err(err) = core.set_locale_preference(persisted_tag).await {
                    tracing::warn!("Failed to persist locale preference in SoulbeetCore: {err}");
                }
            });
        }
    }

    /// Mirrors `SoulbeetCore`'s authoritative locale preference (post-bootstrap/sync) back into
    /// `DesktopConfig` and `LocaleContext`, keeping `core.set_active_locale` aligned with OS
    /// detection when preference is `None` (Auto/System) and refreshing the Mini-Player snapshot
    /// whenever the active locale changes.
    fn sync_locale_from_core(&mut self, core: &SoulbeetCore, player: Option<PlayerContext>) {
        let prev_active = self
            .locale_ctx
            .map(|ctx| *ctx.locale.peek())
            .unwrap_or_else(|| core.active_locale());
        let core_pref = core
            .get_locale_preference()
            .as_deref()
            .and_then(ui::Locale::from_bcp47)
            .filter(|loc| !loc.is_pseudo());
        let core_pref_tag = core_pref.map(|loc| loc.bcp47().to_string());
        if self.config.peek().locale != core_pref_tag {
            let mut cfg = self.config.write();
            cfg.locale = core_pref_tag;
            let _ = cfg.save_to_disk();
        }
        let next_active = if let Some(mut ctx) = self.locale_ctx {
            if ctx.locale.peek().is_pseudo() {
                ctx.preference.set(core_pref);
                return;
            }
            if *ctx.preference.peek() != core_pref {
                ctx.set_preference(core_pref);
            }
            let effective = *ctx.locale.peek();
            core.set_active_locale(effective.bcp47().to_string());
            effective
        } else {
            let effective =
                ui::LocaleContext::resolve_effective(core_pref, ui::detect_system_locale());
            core.set_active_locale(effective.bcp47().to_string());
            effective
        };
        if next_active != prev_active {
            if let Some(p) = player {
                self.push_mini_snapshot(p);
            } else {
                self.mini_snapshot_tx
                    .peek()
                    .send_modify(|snap| snap.locale = next_active);
            }
        }
    }

    // --- Offline-First Outbox Curation Actions ---

    async fn finish_curation(&mut self, core: &Arc<SoulbeetCore>) {
        self.bump_library();
        self.send_curation(core).await;
    }

    async fn send_curation(&mut self, core: &Arc<SoulbeetCore>) {
        self.refresh_outbox_counts().await;
        if !self.is_current_core(core) {
            return;
        }
        // The server may know more about a refused song, for example that it is gone.
        if !core.is_offline_only()
            && self.send_outbox(core).await
            && self.sync_silently(core).await
        {
            self.bump_library();
        }
    }

    /// Hides the song and takes it out of the queue. The outbox gets it when Undo is over.
    fn remove_with_undo(&mut self, player: PlayerContext, track: PlayerTrack, removal: Removal) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let studio = *self;
        let item = PendingDropItem::from(&track);
        let (undone, sent, last) = (item.clone(), item.clone(), item.clone());
        let last_core = core.clone();
        let removals = self.removals(player);
        if let Some(device) = removals.plays_on(&item).filter(|d| !self.reaches_device(&d.id)) {
            let t = self.settings_translator();
            self.notices.show(t.player_connect_not_reached(&device.name));
            return;
        }
        let home = core.clone();
        let notes = self.notes();
        let (of_undone, of_last) = (notes.clone(), notes.clone());
        let offered = removals.offer(
            &item,
            removal,
            self.settings_translator(),
            move |in_queue, there| {
                studio.decisions.undone(&song_ids(track.discovery_track_id.as_deref(), &track.id));
                of_undone.forget(&undone);
                studio.push_mini_snapshot(player);
                match there {
                    Some(device) => studio.bring_back(home, track, device, removal),
                    None => {
                        let t = studio.settings_translator();
                        studio.notices.show(removal.undone(t, &track.title, in_queue));
                    }
                }
            },
            move |cut| studio.send_removal(player, core, sent, removal, cut),
            move |may_send| send_last_removal(last_core, of_last, last, removal, may_send),
        );
        if offered && removal.is_drop() {
            notes.remember(&item, removal);
        }
        self.push_mini_snapshot(player);
    }

    fn account(&self) -> String {
        self.config.peek().account()
    }

    /// The waiting removals of the account that is signed in.
    fn notes(&self) -> AccountNotes {
        let names = self.config.peek().names(self.bootstrap.peek().as_ref());
        self.removal_file.peek().of(names)
    }

    fn removal_server(&self) -> RemovalServer {
        let config = self.config.peek();
        RemovalServer {
            client: self.http_client(),
            base: config.soulbeet_base_url.clone().unwrap_or_default(),
            auth: config.soulbeet_auth(),
        }
    }

    /// Says which deletions did not happen, as soon as the server can tell. What it refused during
    /// the sync before comes first.
    async fn tell_lost_removals(self, core: &Arc<SoulbeetCore>) {
        self.tell_refused_changes(core).await;
        let (left, account) = (self.notes(), self.account());
        let until = tokio::time::Instant::now() + Duration::from_secs(15);
        let mut known = lost_removals(core, &self.removal_server(), &left, until).await;
        if self.account() != account {
            return;
        }
        let telling = self.telling.peek().clone();
        let _alone = telling.lock().await;
        // What the server refused is told with its reason, see `tell_refused_changes`.
        let Ok(refused) = core.dead_letter_outbox().await else {
            return;
        };
        let open = self.pending_drops.peek().clone();
        known.retain(|(item, _)| {
            let is_refused = |row: &OutboxRow| row.kind == "drop" && row.song_id == item.song_id;
            !open.waits(item) && !refused.iter().any(is_refused)
        });
        self.tell_not_removed(&left, GivenUp { known, others: 0 });
    }

    fn tell_not_removed(self, left: &AccountNotes, given_up: GivenUp) {
        let GivenUp { mut known, others } = given_up;
        known.retain(|(item, _)| left.forget(item));
        let t = self.settings_translator();
        let text = match others {
            0 => ui::not_removed_notice(t, &known),
            _ => Some(t.undo_not_removed((known.len() + others) as u64)),
        };
        if let Some(text) = text {
            self.notices.show(text);
        }
    }

    fn removals(self, player: PlayerContext) -> SongRemovals<impl Fn() -> String + Copy + 'static> {
        SongRemovals {
            player,
            undo: self.undo,
            waiting: self.pending_drops,
            listener: move || self.account(),
        }
    }

    /// Without the songs whose Drop or deletion can still be undone or is on its way, and with the
    /// stars that wait for Undo. A song that was kept here no longer waits.
    pub fn without_leaving(self, mut tracks: Vec<PlayerTrack>) -> Vec<PlayerTrack> {
        let leaving = self.pending_drops.read();
        tracks.retain(|track| !leaving.leaves(track));
        self.show_waiting_ratings(tracks.iter_mut());
        tracks.iter_mut().for_each(|track| self.decisions.settle(track));
        tracks
    }

    /// The server lists a song as before until it has added it.
    pub fn song_of_mix(self, song: &ContextualMixTrack, cached_ids: &HashSet<String>) -> PlayerTrack {
        let mut track = crate::vibe_api::contextual_track_to_desktop_player_track(song, cached_ids);
        self.decisions.settle(&mut track);
        track
    }

    async fn send_removal(
        mut self,
        player: PlayerContext,
        core: Arc<SoulbeetCore>,
        item: PendingDropItem,
        removal: Removal,
        cut: Option<QueueCut>,
    ) {
        let left = self.notes();
        if let (Removal::Delete, Some(cut)) = (removal, &cut) {
            // Whoever hears first that it was refused puts the song back.
            self.taken_out.write().insert(item.song_id.clone(), cut.clone());
        }
        let sent = hand_over(&core, &left, &item, removal).await;
        if !self.is_current_core(&core) {
            return;
        }
        match sent {
            Ok(()) => {
                if removal == Removal::Hide {
                    self.change_players(player, |state| {
                        state.apply_curation_update(&item.song_id, Some(false), Some(1), false);
                    });
                    self.push_mini_snapshot(player);
                } else {
                    // Without a connection the server cannot tell this app that the song is gone.
                    self.take_out_of_saved_player(&item.song_id);
                }
                self.finish_curation(&core).await;
                if !self.is_current_core(&core) {
                    return;
                }
                if removal == Removal::Delete {
                    self.taken_out.write().remove(&item.song_id);
                }
                forget_if_answered(&core, &left, &item).await;
                // The lists have read the library again by now, so no row comes back for a moment.
                self.pending_drops.write().show(&item);
            }
            Err(err) => {
                item.ids().for_each(|id| player.song_is_back(id));
                self.taken_out.write().remove(&item.song_id);
                self.pending_drops.write().show(&item);
                self.decisions.came_back();
                if let Some(cut) = cut {
                    player.restore_to_queue(cut);
                }
                let t = self.settings_translator();
                let reason = refusal_reason(t, &err);
                self.notices.show(removal.failure(t, &item.title, &reason));
            }
        }
        self.push_mini_snapshot(player);
    }

    /// Carries out what the delete guard found for the song. Songs other listeners keep are only
    /// lowered for this one, so nothing can reach the file.
    pub fn confirm_library_remove(
        &mut self,
        player: PlayerContext,
        mut track: PlayerTrack,
        preview: DeleteGuardPreview,
    ) {
        // A second press finds the question answered.
        if self.guard_modal_track.write().take().is_none() {
            return;
        }
        // The device can have gone since the question was asked.
        if self.says_device_is_away(player, &track) {
            return;
        }
        let removal = match classify_guard_mode(&preview) {
            GuardModalMode::HardBlocked => return,
            GuardModalMode::ListenerProtected => Removal::Hide,
            GuardModalMode::PermanentDelete => Removal::Delete,
            GuardModalMode::PendingDiscovery => Removal::drop_of(&track),
        };
        track.discovery_track_id = match removal {
            Removal::Drop | Removal::FromMix => preview.discovery_track_id,
            Removal::Delete | Removal::Hide => None,
        };
        self.remove_with_undo(player, track, removal);
    }

    pub fn start_local_radio(&mut self, player: PlayerContext, seed: PlayerTrack) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let seed_song_id = (!seed.id.trim().is_empty()).then(|| seed.id.clone());
        let seed_artist = (!seed.artist.trim().is_empty()).then(|| seed.artist.clone());
        if seed_song_id.is_none() && seed_artist.is_none() {
            self.show_notice(
                self.settings_translator()
                    .library_radio_no_match(&seed.title),
            );
            return;
        }
        player.music_chosen();
        let radio_gen_arc = self.radio_req_gen.peek().clone();
        let my_gen = radio_gen_arc.fetch_add(1, Ordering::SeqCst) + 1;
        let seed_id_at_start = seed.id.trim().to_string();
        let seeded_from_current = !seed_id_at_start.is_empty()
            && player
                .state_signal()
                .peek()
                .current_track
                .as_ref()
                .map(|t| t.id.trim())
                == Some(seed_id_at_start.as_str());
        let mut studio = *self;
        let t = self.settings_translator();
        studio.show_notice(t.player_radio_starting());
        spawn(async move {
            let result = core.start_radio(seed_song_id, seed_artist, 20).await;
            if radio_gen_arc.load(Ordering::SeqCst) != my_gen {
                return;
            }
            match result {
                Ok(endless_tracks) => {
                    let cached_ids = load_cached_track_ids(&core).await;
                    let disc_map = load_pending_discovery_map(&core).await;
                    if radio_gen_arc.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    let seed_id = seed.id.trim();
                    let current_id = player
                        .state_signal()
                        .peek()
                        .current_track
                        .as_ref()
                        .map(|t| t.id.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let matches_current =
                        !seed_id.is_empty() && current_id.as_deref() == Some(seed_id);
                    if seeded_from_current && !matches_current {
                        return;
                    }
                    let mut radio: Vec<PlayerTrack> = endless_tracks
                        .iter()
                        .map(|t| {
                            endless_track_to_player_track(
                                t,
                                QueueItemOrigin::Manual,
                                &cached_ids,
                                &disc_map,
                            )
                        })
                        .collect();
                    if matches_current {
                        let upcoming: Vec<PlayerTrack> = radio
                            .into_iter()
                            .filter(|t| t.id.trim() != seed_id)
                            .collect();
                        if upcoming.is_empty() {
                            studio.show_notice(t.library_radio_no_more());
                        } else {
                            let count = upcoming.len();
                            studio.handle_player_command(
                                player,
                                PlayerCommand::ReplaceUpcoming { tracks: upcoming },
                            );
                            player.set_playback_source(None, None);
                            if studio.controlled_device_id.peek().is_none() {
                                studio.show_notice(
                                    t.library_radio_queued(count as u64, radio_name(&seed)),
                                );
                            }
                        }
                    } else {
                        if radio.is_empty() && !seed_id.is_empty() {
                            let mut fallback_seed = seed.clone();
                            fallback_seed.origin = QueueItemOrigin::Manual;
                            radio.push(fallback_seed);
                        }
                        if radio.is_empty() {
                            studio.show_notice(t.library_radio_no_match(radio_name(&seed)));
                        } else {
                            player.play_queue(radio, 0);
                            if studio.controlled_device_id.peek().is_none() {
                                studio.show_notice(t.library_radio_playing(radio_name(&seed)));
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!("Desktop Start Radio failed: {err}");
                    studio.show_notice(t.library_radio_failed(refusal_reason(t, &err)));
                }
            }
        });
    }

    fn asked_songs(&self) -> AskedSongs {
        AskedSongs {
            badges: self.acquiring_tracks,
            refused: self.refused_acquires,
            active: self.active_acquire_requests,
            early: self.pending_acquire_events,
            session: self.acquire_session,
        }
    }

    pub fn asked_in_search(&self, key: &str) -> Option<(AcquireStageBadge, Option<String>, bool)> {
        self.asked_songs().in_search(key)
    }

    /// The songs without a download as rows of the Transfers list.
    pub fn acquire_rows(&self) -> Vec<AcquireTransferRow> {
        let active = self.active_acquire_requests.read();
        let list = self.transfers_snapshot.read();
        acquire_rows(
            &self.refused_acquires.read(),
            songs_on_their_way(&active, &list),
            &self.acquiring_tracks.read(),
            &list.waiting,
        )
    }

    /// How many downloads and songs without one are under way, and how many wait for their listener.
    pub fn transfer_counts(&self) -> (usize, usize) {
        let list = self.transfers_snapshot.read();
        let rows = self.acquire_rows();
        let on_their_way = (rows.iter())
            .filter(|row| matches!(row.stage, AcquireStage::Downloading | AcquireStage::Adding))
            .count();
        // The list counts those that wait, also one that was asked for again since.
        let cards_waiting =
            (list.needs_attention_count as usize).saturating_sub(list.waiting.len());
        (
            list.active_count as usize + on_their_way,
            cards_waiting + rows.len() - on_their_way,
        )
    }

    /// Asks the server for a song of the catalog, once until it is there however often it is
    /// pressed. It plays then when `play` is set and nothing else was chosen in the meantime.
    /// Whether nothing can be asked for now, and says why. While the list of transfers is old, the
    /// song may be on its way already.
    pub fn holds_request(&mut self, player: PlayerContext) -> bool {
        let is_old = self.list_freshness(player).holds_requests();
        let held = PickHeld::of(self.config.peek().offline_only || player.offline_only(), is_old);
        if let Some(held) = held {
            self.notices.show(held.why(self.settings_translator()).into());
        }
        held.is_some()
    }

    pub fn acquire_remote(&mut self, player: PlayerContext, remote: RemoteCatalogTrack, play: bool) {
        let t = self.settings_translator();
        let cfg = self.config.peek().clone();
        if self.holds_request(player) {
            return;
        }
        let Some(base) = cfg.soulbeet_base_url.clone() else {
            self.notices.show(t.errors_server_unreachable().into());
            return;
        };
        let row_key = remote_track_acquire_key(&remote);
        let asked = self.asked_songs();
        if !asked.ask(&row_key) {
            return;
        }
        self.acquire_choices.write().remove(&row_key);
        if play {
            self.downloads_only.write().remove(&row_key);
        } else {
            self.downloads_only.write().insert(row_key.clone());
        }
        let plays = play.then(|| player.music_choice());
        let auth = cfg.soulbeet_auth();
        let request = song_request(&self.http_client(), &base, auth, &remote, play);
        let core_opt = self.core.peek().clone();
        let mut studio = *self;
        let answer = acquire_answer(request, t);

        asked.send(row_key.clone(), remote.clone(), answer, move |answer| async move {
            let id = answer.request_id;
            let mut request = ActiveAcquireRequest {
                row_key,
                remote,
                plays,
                jobs: vec![],
                is_unconfirmed: false,
            };
            match answer.status {
                AcquireAndPlayInitialStatus::AlreadyOwned {
                    navidrome_song_id,
                    codec,
                    ..
                } => {
                    studio.pending_acquire_events.write().take(&id);
                    studio
                        .finish_acquire(player, core_opt.as_deref(), request, Some(navidrome_song_id), codec, true)
                        .await;
                }
                AcquireAndPlayInitialStatus::Started { job_id, .. } => {
                    let followed = FollowedRequest {
                        request_id: id.clone(),
                        job_id: job_id.clone(),
                        artist: request.remote.artist.clone(),
                        title: request.remote.title.clone(),
                    };
                    if !play {
                        let title = &request.remote.title;
                        studio.notices.show(t.search_queued_item_download(title));
                    }
                    request.jobs = vec![job_id];
                    studio.active_acquire_requests.write().insert(id.clone(), request);
                    let Some(core) = core_opt else {
                        return;
                    };
                    core.follow_request(followed).await;
                    // Start live `/api/downloads/updates` tracking only when no
                    // Desktop supervisor is already running so we never tear down
                    // `TransfersClient`'s active reconnect loop.
                    let watched = studio.transfers_supervisor_running.peek().load(Ordering::SeqCst);
                    if !watched && !core.is_offline_only() {
                        studio.start_supervised_transfers(core.clone(), player);
                    }
                    // Replay any fast WS events that arrived before this HTTP response.
                    let early = studio.pending_acquire_events.write().take(&id);
                    for event in early {
                        if !studio.active_acquire_requests.peek().contains_key(&id) {
                            break;
                        }
                        handle_desktop_acquire_event(&mut studio, player, &core, event).await;
                    }
                }
            }
        });
    }

    /// What was asked of one server says nothing about another.
    fn forget_acquired(&mut self) {
        self.asked_songs().forget_all();
        self.acquired_tracks.write().clear();
        self.acquire_choices.write().clear();
        self.no_sure_source.set(None);
        self.downloads_only.write().clear();
        self.auto_downloads.write().clear();
    }

    /// The listener has sent a source for it, so nothing is left to choose or to try again.
    pub fn song_was_sent(&mut self, track: &shared::metadata::Track) {
        let key = track_key(track);
        self.acquire_choices.write().remove(&key);
        self.asked_songs().dismiss(&key);
        let mut stages = self.acquiring_tracks.write();
        if stages.get(&key).is_some_and(|stage| !stage.is_in_flight()) {
            stages.remove(&key);
        }
    }

    /// The song is in the library. It plays unless other music was chosen since it was asked for.
    async fn finish_acquire(
        &mut self,
        player: PlayerContext,
        core: Option<&SoulbeetCore>,
        request: ActiveAcquireRequest,
        song_id: Option<String>,
        codec: Option<String>,
        already_owned: bool,
    ) {
        let ActiveAcquireRequest { row_key, remote, plays, .. } = request;
        let local = match (core, song_id.as_deref()) {
            (None, _) => None,
            (Some(core), Some(id)) => core.get_track(id).await.ok().flatten(),
            (Some(core), None) => {
                let query = format!("{} {}", remote.artist, remote.title);
                let found = core.search_local(&query, 10).await.ok();
                found.and_then(|found| {
                    found.local_tracks.into_iter().find(|t| {
                        acquired_track_matches(&t.artist_name, &t.title, &remote.artist, &remote.title)
                    })
                })
            }
        };
        let track = match (core, local, song_id) {
            (Some(core), Some(local), _) => {
                let cached = load_cached_track_ids(core).await;
                let pending = load_pending_discovery_map(core).await;
                let track = local_track_to_player_track(&local, &cached, &pending);
                Some(PlayerTrack {
                    codec_badge: track.codec_badge.or(codec),
                    ..track
                })
            }
            (_, _, Some(id)) => Some(PlayerTrack {
                id,
                title: remote.title.clone(),
                artist: remote.artist.clone(),
                album: (!remote.album.trim().is_empty()).then(|| remote.album.clone()),
                cover_art_url: remote.cover_url.clone(),
                duration_secs: (remote.duration_secs > 0).then_some(remote.duration_secs),
                codec_badge: codec,
                origin: QueueItemOrigin::Manual,
                ..Default::default()
            }),
            _ => None,
        };
        if self.acquiring_tracks.write().remove(&row_key).is_none() {
            // The server was left in the meantime.
            return;
        }
        let t = self.settings_translator();
        let in_library = if already_owned {
            t.search_already_in_library(&remote.title)
        } else {
            t.search_added_named(&remote.title)
        };
        let Some(track) = track else {
            self.notices.show(in_library);
            return;
        };
        self.acquired_tracks.write().insert(row_key, track.clone());
        if may_play(plays.as_ref(), &player.music_choice()) {
            player.play_track(track);
            if self.controlled_device_id.peek().is_none() {
                self.notices.show(t.search_playing_named(&remote.title));
            }
        } else {
            self.notices.show(in_library);
        }
    }

    /// Calls `POST {base}/api/discovery/seasonal/steer` to adjust cultural mix steering on the server.
    pub fn steer_seasonal_pack(&mut self, slug: String, steering: CultureSteering) {
        let cfg = self.config.peek().clone();
        if cfg.offline_only {
            self.notices.show(ui::i18n::active_translator().modal_offline_refused().into());
            return;
        }
        let Some(base) = cfg.soulbeet_base_url.clone() else {
            return;
        };
        let auth = cfg.soulbeet_auth();
        let client = self.http_client();
        let mut studio = *self;
        spawn(async move {
            let url = format!(
                "{}/api/discovery/seasonal/steer",
                base.trim_end_matches('/')
            );
            let req_body = SteerSeasonalPackRequest { slug, steering };
            let mut req = client
                .post(&url)
                .json(&serde_json::json!({ "req": req_body }));
            if let Some(a) = auth {
                let (k, v) = a.header_name_and_value();
                req = req.header(k, v);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(summary) = resp.json::<ContextualMixSummary>().await {
                        studio.notices.show(format!(
                            "Updated seasonal mix steering ({} tracks)",
                            summary.track_count
                        ));
                    }
                    studio.sync_now(false);
                }
                Ok(resp) => {
                    tracing::warn!(
                        "seasonal steer returned HTTP {}",
                        resp.status().as_u16()
                    );
                }
                Err(err) => {
                    tracing::warn!("seasonal steer request failed: {err}");
                }
            }
        });
    }

    /// Triggers server-side discovery generation (`POST {base}/api/discovery/start-generation`),
    /// polls `GET {base}/api/discovery/progress` every 2.5s without consuming stale terminal
    /// snapshots from a prior run, and triggers `sync_now(false)` on completion so newly
    /// generated discovery tracks and seasonal mixes appear immediately in Desktop.
    pub fn refresh_discovery(&self) {
        let mut studio = *self;
        if *studio.discovery_generating.peek() {
            return;
        }
        let cfg = studio.config.peek().clone();
        if cfg.offline_only {
            studio.notices.show(ui::i18n::active_translator().modal_offline_refused().into());
            return;
        }
        let Some(base) = cfg
            .soulbeet_base_url
            .clone()
            .filter(|u| !u.trim().is_empty())
        else {
            studio.notices.show(
                "Connect a Soulbeet server in Settings to generate new discovery tracks.".into(),
            );
            return;
        };
        let auth = cfg.soulbeet_auth();
        let my_gen = studio.discovery_poll_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
        let poll_gen_arc = studio.discovery_poll_gen.peek().clone();

        studio.discovery_generating.set(true);
        studio.discovery_refresh_error.set(None);
        studio
            .discovery_progress_label
            .set(Some("Starting discovery refresh...".into()));
        studio.discovery_progress_pct.set(Some(8));

        let client = studio.http_client();
        spawn(async move {
            // Snapshot any prior terminal run BEFORE starting so we never consume a stale
            // Complete/Error cached for 5 minutes from a previous run.
            let initial_progress = fetch_discovery_progress(&client, &base, auth.as_ref())
                .await
                .ok()
                .flatten();
            let pre_click_started_at = initial_progress
                .as_ref()
                .and_then(|p| p.started_at.clone());
            let mut observed_running = initial_progress
                .as_ref()
                .is_some_and(|p| p.status == GenerationStatus::Running);

            if !observed_running {
                let start_url = format!(
                    "{}/api/discovery/start-generation",
                    base.trim_end_matches('/')
                );
                let mut req = client.post(&start_url).json(&serde_json::json!({}));
                if let Some(ref a) = auth {
                    let (k, v) = a.header_name_and_value();
                    req = req.header(k, v);
                }
                match req.send().await {
                    Ok(resp) if resp.status().is_success() => {}
                    Ok(resp) => {
                        let status = resp.status().as_u16();
                        let body = resp.text().await.unwrap_or_default();
                        let (msg, already_running) = parse_server_error_message(&body, status);
                        if already_running {
                            observed_running = true;
                        } else {
                            if poll_gen_arc.load(Ordering::SeqCst) == my_gen {
                                studio.discovery_generating.set(false);
                                studio.discovery_progress_label.set(None);
                                studio.discovery_progress_pct.set(None);
                                studio.discovery_refresh_error.set(Some(msg.clone()));
                                studio.notices.show(msg);
                            }
                            return;
                        }
                    }
                    Err(err) => {
                        if poll_gen_arc.load(Ordering::SeqCst) == my_gen {
                            let msg = format!("Could not start discovery refresh: {err}");
                            studio.discovery_generating.set(false);
                            studio.discovery_progress_label.set(None);
                            studio.discovery_progress_pct.set(None);
                            studio.discovery_refresh_error.set(Some(msg.clone()));
                            studio.notices.show(msg);
                        }
                        return;
                    }
                }
            }

            let mut consecutive_errors = 0u32;
            let mut consecutive_idle = 0u32;

            loop {
                if poll_gen_arc.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                match fetch_discovery_progress(&client, &base, auth.as_ref()).await {
                    Ok(Some(progress)) => {
                        consecutive_errors = 0;
                        let next_opt = Some(progress.clone());
                        if *studio.discovery_progress.peek() != next_opt {
                            studio.discovery_progress.set(next_opt);
                        }
                        match progress.status {
                            GenerationStatus::Running => {
                                consecutive_idle = 0;
                                observed_running = true;
                                let (label, pct) = ui::i18n::discovery_progress_summary_localized(
                                    &progress,
                                    &studio.contextual_mixes.peek(),
                                    studio.settings_translator(),
                                );
                                studio.discovery_progress_label.set(Some(label));
                                studio.discovery_progress_pct.set(Some(pct));
                            }
                            GenerationStatus::Complete => {
                                if observed_running
                                    || progress.started_at != pre_click_started_at
                                {
                                    let total_new = progress
                                        .result
                                        .as_ref()
                                        .map(|r| r.total_imported)
                                        .unwrap_or(0);
                                    let noun = if total_new == 1 { "track" } else { "tracks" };
                                    studio.discovery_generating.set(false);
                                    studio.discovery_progress_label.set(None);
                                    studio.discovery_progress_pct.set(None);
                                    studio.discovery_refresh_error.set(None);
                                    studio.notices.show(format!(
                                        "Discovery refreshed: {total_new} new {noun}. Syncing library..."
                                    ));
                                    studio.spawn_refresh_contextual_mixes();
                                    studio.sync_now(false);
                                    return;
                                }
                            }
                            GenerationStatus::Error => {
                                if observed_running
                                    || progress.started_at != pre_click_started_at
                                {
                                    let msg = progress
                                        .failure
                                        .as_ref()
                                        .map(|f| f.message.clone())
                                        .unwrap_or_else(|| {
                                            "Discovery generation failed".to_string()
                                        });
                                    studio.discovery_generating.set(false);
                                    studio.discovery_progress_label.set(None);
                                    studio.discovery_progress_pct.set(None);
                                    studio.discovery_refresh_error.set(Some(msg.clone()));
                                    studio.notices.show(msg);
                                    return;
                                }
                            }
                            GenerationStatus::Idle => {
                                consecutive_idle += 1;
                                if observed_running || consecutive_idle >= 3 {
                                    studio.discovery_generating.set(false);
                                    studio.discovery_progress_label.set(None);
                                    studio.discovery_progress_pct.set(None);
                                    studio.sync_now(false);
                                    return;
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        consecutive_errors = 0;
                        consecutive_idle += 1;
                        if observed_running || consecutive_idle >= 3 {
                            studio.discovery_generating.set(false);
                            studio.discovery_progress_label.set(None);
                            studio.discovery_progress_pct.set(None);
                            studio.sync_now(false);
                            return;
                        }
                    }
                    Err(err) => {
                        consecutive_errors += 1;
                        tracing::warn!("discovery progress poll failed: {err}");
                        if consecutive_errors >= 5 {
                            studio.discovery_generating.set(false);
                            studio.discovery_progress_label.set(None);
                            studio.discovery_progress_pct.set(None);
                            studio.discovery_refresh_error.set(Some(err.clone()));
                            studio.notices.show(err);
                            return;
                        }
                    }
                }

                tokio::time::sleep(Duration::from_millis(2500)).await;
            }
        });
    }

    // --- Sync, Outbox, Cache Pinning & Remote Metadata Helpers ---

    pub async fn refresh_outbox_counts(&mut self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        hearts::count_changes(&core, self.sync_status, || self.is_current_core(&core)).await;
    }

    pub async fn refresh_cache_and_playlists(&mut self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let stats = core.cache_stats().await;
        let pls = load_desktop_playlists(&core).await;
        if !self.is_current_core(&core) {
            return;
        }
        if let Ok(stats) = stats {
            self.cache_stats.set(Some(stats));
        }
        self.playlists.set(pls);
        self.refresh_outbox_counts().await;
    }

    pub fn sync_now(&mut self, force_full: bool) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() {
            self.notices.show(ui::i18n::active_translator().modal_offline_refused().into());
            return;
        }
        if self.sync_status.peek().syncing {
            return;
        }
        self.sync_status.write().syncing = true;
        self.sync_status.write().problem = None;
        let cfg = self.config.peek().clone();
        let mut studio = *self;
        AccountTasks::run(self.account_tasks, async move {
            let current = || studio.is_current_core(&core);
            silent_sync::ask_about_account(&core, &cfg, studio.bootstrap, current).await;
            studio.drain_preview_history(core.clone());
            studio.drain_outbox(&core).await;
            let sync_result = core.sync_now(force_full).await;
            if sync_result.is_ok() {
                studio.history_fetch_failed.set(false);
            }
            studio.adopt_history(&core);
            studio.sync_locale_from_core(&core, None);
            match sync_result {
                Ok(report) => {
                    {
                        let mut st = studio.sync_status.write();
                        st.syncing = false;
                        st.last_report = Some(report.clone());
                        st.last_sync_unix = Some(Utc::now().timestamp());
                        st.problem = None;
                    }
                    studio.refresh_cache_and_playlists().await;
                    studio.spawn_refresh_contextual_mixes();
                    studio.bump_library();
                    studio
                        .end_of_sync(
                            &core,
                            studio
                                .settings_translator()
                                .library_synced_toast()
                                .to_string(),
                        )
                        .await;
                    studio.refresh_pinned_downloads(core.clone(), None);
                    studio.tell_lost_removals(&core).await;
                }
                Err(err) => {
                    studio.refresh_outbox_counts().await;
                    tracing::warn!("Library sync failed: {err}");
                    {
                        let mut st = studio.sync_status.write();
                        st.syncing = false;
                        st.problem = Some(SyncProblem::of(&err));
                    }
                    let t = studio.settings_translator();
                    let unfinished = t.settings_desktop_activity_sync_unfinished();
                    studio.end_of_sync(&core, unfinished.into()).await;
                }
            }
        });
    }

    /// There is one place for notices, and what was refused is told only once.
    async fn end_of_sync(&mut self, core: &Arc<SoulbeetCore>, result: String) {
        if !self.tell_refused_changes(core).await {
            self.notices.mention(result);
        }
    }

    pub fn open_activity(&mut self, tab: ActivityTab) {
        self.activity_tab.set(tab);
        self.active_section.set(StudioNavSection::Activity);
    }

    pub fn drain_outbox_bg(&mut self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() {
            return;
        }
        self.drain_preview_history(core.clone());
        let mut studio = *self;
        spawn(async move {
            if let Err(err) = core.send_waiting().await {
                tracing::warn!("outbox drain failed: {err}");
            }
            studio.refresh_outbox_counts().await;
            studio.tell_refused_changes(&core).await;
        });
    }

    /// Sends the failed changes once more. An old decision goes out only when the listener asks.
    pub fn retry_failed_bg(&mut self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() {
            return;
        }
        let mut studio = *self;
        spawn(async move {
            if let Err(err) = core.retry_dead_letters().await {
                tracing::warn!("failed changes could not wait again: {err}");
            }
            studio.send_outbox(&core).await;
        });
    }

    /// The player that the provider of the studio hands to everything below it.
    fn player(&self) -> PlayerContext {
        dioxus::core::Runtime::current().in_scope(self.core.origin_scope(), consume_context)
    }

    pub fn is_current_core(&self, core: &Arc<SoulbeetCore>) -> bool {
        self.core
            .peek()
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, core))
    }

    async fn refresh_pin_state(&mut self, core: &Arc<SoulbeetCore>) {
        self.refresh_cache_and_playlists().await;
        if self.is_current_core(core) {
            self.spawn_refresh_contextual_mixes();
            self.bump_library();
        }
    }

    /// Reads the library again after a change on the server, and fetches what is new in kept music.
    async fn sync_changed_songs(&mut self, core: Option<Arc<SoulbeetCore>>) -> CoreResult<()> {
        let Some(core) = core.filter(|core| self.is_current_core(core) && !core.is_offline_only())
        else {
            return Ok(());
        };
        let synced = self.sync_quietly(&core).await;
        if self.is_current_core(&core) && !core.is_offline_only() {
            self.refresh_cache_and_playlists().await;
            self.bump_library();
            self.refresh_pinned_downloads(core, None);
        }
        synced.map(|_| ())
    }

    async fn say_what_is_missing(&self, core: &Arc<SoulbeetCore>, kept: &[PinTarget]) {
        for target in kept {
            let pending = core.cache().pending_manual_pin_tracks(target).await;
            if !self.is_current_core(core) {
                return;
            }
            if !self.collections.is_loading(target) {
                self.collections.set_offline_work(target, OfflineWork::at_rest(&pending));
            }
        }
    }

    /// Once the library is current, repair missing or replaced audio for manual
    /// pins. Serialize with explicit downloads and never recreate a removed pin.
    fn refresh_pinned_downloads(
        &mut self,
        core: Arc<SoulbeetCore>,
        requested: Option<(PinTarget, String)>,
    ) {
        let mut studio = *self;
        let downloads = self.pin_downloads.peek().clone();
        spawn_studio_task(self.pin_downloads, async move {
            if !studio.is_current_core(&core) {
                return;
            }
            let targets = match &requested {
                Some((target, _)) => vec![target.clone()],
                None => kept_targets(&core).await,
            };
            studio.say_what_is_missing(&core, &targets).await;
            if !studio.is_current_core(&core) || core.is_offline_only() {
                return;
            }
            let work = studio.collections;
            let (mut changed, mut away) = (false, false);
            for target in targets {
                if away {
                    break;
                }
                if work.leaves_with(&target).is_some_and(|undo| studio.undo.is_open(&undo)) {
                    continue;
                }
                work.stay(&target);
                let _guard = downloads.serial.lock().await;
                if !studio.is_current_core(&core) {
                    return;
                }
                let progress = |left| {
                    if studio.is_current_core(&core) {
                        work.set_offline_work(&target, Some(OfflineWork::Loading { left }));
                    }
                };
                let ended = downloads.download_pinned_tracks(&core, &target, progress).await;
                if !studio.is_current_core(&core) {
                    return;
                }
                let t = studio.settings_translator();
                match ended {
                    Ok(Some((completed, pending))) => {
                        changed |= completed > 0;
                        if pending.missing.is_empty() {
                            work.set_offline_work(&target, Some(OfflineWork::Loading { left: 0 }));
                            continue;
                        }
                        work.set_offline_work(&target, OfflineWork::at_rest(&Ok(pending)));
                        if let Some((_, label)) = &requested {
                            studio.show_notice(t.library_offline_partly_toast(label));
                        }
                        continue;
                    }
                    Ok(None) => {}
                    Err(CoreError::AudioStorageFull) => {
                        // Earlier songs can have come in before the limit was reached.
                        changed = true;
                        if requested.is_some() {
                            studio.show_notice(t.settings_desktop_storage_full());
                        }
                    }
                    Err(err) if err.server_is_away() => {
                        tracing::info!("Offline downloads wait for the server: {err}");
                        (changed, away) = (true, true);
                        if let Some((_, label)) = &requested {
                            studio.show_notice(t.library_offline_later_toast(label));
                        }
                    }
                    Err(err) => tracing::warn!("Failed to check offline pin: {err}"),
                }
                let pending = core.cache().pending_manual_pin_tracks(&target).await;
                if !studio.is_current_core(&core) {
                    return;
                }
                work.set_offline_work(&target, OfflineWork::at_rest(&pending));
            }
            if changed {
                studio.refresh_pin_state(&core).await;
            }
            if let Ok(Some(at)) = core.cache().next_pin_retry_at().await {
                studio.retry_pinned_downloads_at(at);
            }
        });
    }

    /// Asks again for the songs that failed, also when no sync comes along.
    fn retry_pinned_downloads_at(&self, at: i64) {
        let downloads = self.pin_downloads.peek().clone();
        {
            let mut planned = downloads.retry_at.lock().unwrap_or_else(|e| e.into_inner());
            if planned.is_some_and(|planned| planned <= at) {
                return;
            }
            *planned = Some(at);
        }
        let mut studio = *self;
        spawn_studio_task(self.pin_downloads, async move {
            let wait = at.saturating_sub(Utc::now().timestamp()).max(0) as u64 + 1;
            tokio::time::sleep(Duration::from_secs(wait)).await;
            {
                let mut planned = downloads.retry_at.lock().unwrap_or_else(|e| e.into_inner());
                if *planned != Some(at) {
                    return;
                }
                *planned = None;
            }
            let core = studio.core.peek().clone();
            if let Some(core) = core {
                studio.refresh_pinned_downloads(core, None);
            }
        });
    }

    pub fn pin_target_offline(&mut self, target: PinTarget, label: String) {
        if self.collections.leaves_with(&target).is_some_and(|undo| self.undo.undo(&undo)) {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        self.collections.stay(&target);
        self.collections.set_offline_work(&target, Some(OfflineWork::Waiting));
        let t = self.settings_translator();
        let mut studio = *self;
        spawn_studio_task(self.pin_downloads, async move {
            if !studio.is_current_core(&core) {
                return;
            }
            let result = core.pin(&target).await;
            if !studio.is_current_core(&core) {
                return;
            }
            match result {
                Ok(missing_ids) => {
                    let total = missing_ids.len();
                    studio.notices.show(if total == 0 {
                        t.library_offline_ready_toast(&label)
                    } else if core.is_offline_only() {
                        t.library_offline_later_toast(&label)
                    } else {
                        t.library_offline_queued_toast(&label)
                    });
                    studio.refresh_pin_state(&core).await;
                    if total > 0 && studio.is_current_core(&core) && !core.is_offline_only() {
                        studio.refresh_pinned_downloads(core, Some((target, label)));
                    }
                }
                Err(err) => {
                    tracing::warn!("Failed to pin music: {err}");
                    studio.show_notice(t.library_offline_keep_failed_toast(&label));
                }
            }
        });
    }

    /// Stops what is on its way for the collection that `pins` hold, and keeps the songs that are
    /// here. Only a first download that runs is given up as a whole. One that waits can have most of
    /// its songs, so it is removed like any other copy.
    pub fn stop_offline_download(&mut self, pins: Vec<PinTarget>, label: String) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let runs = pins.iter().any(|pin| self.collections.is_loading(pin));
        for pin in &pins {
            self.pin_downloads.peek().cancel(Some(pin));
        }
        let mut studio = *self;
        spawn_studio_task(self.pin_downloads, async move {
            let mut stopped = false;
            for pin in &pins {
                match core.cache().stop_pin_download(pin).await {
                    Ok(stays) => stopped |= stays,
                    Err(err) => {
                        tracing::warn!("Failed to stop a download: {err}");
                        return;
                    }
                }
            }
            if !studio.is_current_core(&core) {
                return;
            }
            if stopped {
                for pin in &pins {
                    studio.pin_downloads.peek().cancel(Some(pin));
                    studio.collections.set_offline_work(pin, Some(OfflineWork::Failed));
                }
                studio.refresh_pin_state(&core).await;
            } else if !runs {
                studio.unpin_target_offline(pins, label);
            } else if studio.give_up_offline_copy(&core, &pins, &label).await {
                let t = studio.settings_translator();
                studio.show_notice(t.library_offline_removed_toast(&label));
            }
        });
    }

    /// Removes the offline copy with every pin that holds it. Can be taken back until the notice is
    /// gone. Until then nothing of the copy is given up.
    pub fn unpin_target_offline(&mut self, mut pins: Vec<PinTarget>, label: String) {
        pins.retain(|pin| self.collections.leaves_with(pin).is_none());
        let (Some(core), Some(first)) = (self.core.peek().clone(), pins.first()) else {
            return;
        };
        let key = offline_undo_key(first);
        for pin in &pins {
            self.pin_downloads.peek().cancel(Some(pin));
        }
        self.collections.leave(&pins, &key);
        let notice = self.settings_translator().library_offline_removed_toast(&label);
        let (mut back, mut studio, kept) = (*self, *self, pins.clone());
        self.undo.offer(
            ui::UndoOffer::new(key, notice)
                .group(UNDO_OFFLINE)
                .on_undo(move || back.take_back_offline_removal(&kept))
                // Nothing on leave: whoever closes the window in that time keeps the copy.
                .on_commit(move || async move {
                    studio.give_up_offline_copy(&core, &pins, &label).await;
                }),
        );
    }

    fn take_back_offline_removal(&mut self, pins: &[PinTarget]) {
        for pin in pins {
            self.collections.stay(pin);
        }
        let core = self.core.peek().clone();
        if let Some(core) = core {
            self.refresh_pinned_downloads(core, None);
        }
    }

    async fn give_up_offline_copy(&mut self, core: &Arc<SoulbeetCore>, pins: &[PinTarget], label: &str) -> bool {
        let mut given_up = true;
        for pin in pins {
            if !self.is_current_core(core) {
                return false;
            }
            if let Err(err) = core.unpin(pin).await {
                tracing::warn!("Failed to unpin music: {err}");
                self.collections.stay(pin);
                given_up = false;
            }
            self.pin_downloads.peek().cancel(Some(pin));
        }
        if !self.is_current_core(core) {
            return false;
        }
        if !given_up {
            let t = self.settings_translator();
            self.show_notice(t.library_offline_remove_failed_toast(label));
        }
        self.refresh_pin_state(core).await;
        self.refresh_pinned_downloads(core.clone(), None);
        given_up
    }

    /// Who can be asked about a song, or why nobody can.
    fn delete_check(&self) -> Result<Arc<SoulbeetCore>, &'static str> {
        let t = self.settings_translator();
        let cfg = self.config.peek().clone();
        match no_server_reason(t, cfg.soulbeet_base_url.is_some(), cfg.offline_only) {
            Some(reason) => Err(reason),
            None => self
                .core
                .peek()
                .clone()
                .ok_or(t.guard_inspecting_protection()),
        }
    }

    /// Asks the server who else listens to the song in the side panel. Without an answer it can not
    /// be deleted.
    pub fn audit_delete_guard(&mut self, song_id: String) {
        let t = self.settings_translator();
        let core = self.delete_check();
        self.guard_loading.set(core.is_ok());
        let waiting = core
            .as_ref()
            .err()
            .copied()
            .unwrap_or_else(|| t.guard_inspecting_protection());
        self.guard_preview.set(Some(fail_closed_guard_preview(
            song_id.clone(),
            waiting.into(),
        )));
        let Ok(core) = core else {
            return;
        };
        let mut studio = *self;
        spawn_studio_task(self.guard_loading, async move {
            let checked = check_song(&core, t, &song_id).await;
            // Another song is asked about by now.
            if studio.guard_preview.peek().as_ref().is_none_or(|asked| asked.song_id != song_id) {
                return;
            }
            studio.guard_preview.set(Some(checked));
            studio.guard_loading.set(false);
        });
    }

    /// As `audit_delete_guard`, for the dialog. The side panel can ask about its own song meanwhile.
    fn check_for_dialog(&mut self, song_id: String) {
        let t = self.settings_translator();
        let core = self.delete_check();
        let refused = core
            .as_ref()
            .err()
            .map(|why| fail_closed_guard_preview(song_id.clone(), why.to_string()));
        self.guard_modal_found.set(refused);
        let Ok(core) = core else {
            return;
        };
        let mut studio = *self;
        spawn_studio_task(self.guard_modal_found, async move {
            let checked = check_song(&core, t, &song_id).await;
            if studio
                .guard_modal_track
                .peek()
                .as_ref()
                .is_some_and(|asked| asked.id == song_id)
            {
                studio.guard_modal_found.set(Some(checked));
            }
        });
    }

    /// Fetches human-translated Track Sound Profile & "Sounds Like This" tracks.
    /// Uses `/api/vibe/track-profile/{song_id}` when online, and falls back cleanly to
    /// `client-core`'s synced local `track_sonic_meta` + `track_sonic_neighbors` SQLite tables
    /// when `offline_only` is active or the server is unreachable.
    pub fn fetch_track_sound_profile(&mut self, song_id: String, offline_only: bool) {
        let clean = song_id.trim().to_string();
        if clean.is_empty() {
            return;
        }
        let req_counter = self.sound_profile_req_id.peek().clone();
        let next_req = req_counter.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        if self
            .inspector_sound_profile
            .peek()
            .as_ref()
            .is_some_and(|p| p.song_id != clean)
        {
            self.inspector_sound_profile.set(None);
        }
        self.inspector_sound_profile_song_id
            .set(Some(clean.clone()));
        self.inspector_sound_profile_error.set(None);
        self.inspector_sound_profile_loading.set(true);

        let cfg = self.config.peek().clone();
        let core_opt = self.core.peek().clone();
        let client = self.http_client();
        let mut studio = *self;

        spawn(async move {
            let mut resolved: Option<(shared::vibe::TrackSoundProfile, bool)> = None;
            let mut last_err: Option<String> = None;

            if !offline_only && !cfg.offline_only {
                if let Some(base) = cfg
                    .soulbeet_base_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let auth = cfg.soulbeet_auth();
                    match crate::vibe_api::fetch_track_sound_profile(
                        &client,
                        base,
                        auth.as_ref(),
                        &clean,
                        6,
                    )
                    .await
                    {
                        Ok(prof) => {
                            resolved = Some((prof, false));
                        }
                        Err(err) => {
                            last_err = Some(err);
                        }
                    }
                }
            }

            if resolved.is_none() {
                if let Some(ref core) = core_opt {
                    match crate::vibe_api::build_offline_track_sound_profile(
                        core,
                        &clean,
                        6,
                        offline_only || cfg.offline_only,
                    )
                    .await
                    {
                        Ok(prof) => {
                            resolved = Some((prof, true));
                        }
                        Err(err) => {
                            if last_err.is_none() {
                                last_err = Some(err);
                            }
                        }
                    }
                }
            }

            if req_counter.load(Ordering::SeqCst) != next_req {
                return;
            }
            match resolved {
                Some((prof, is_offline)) => {
                    studio.inspector_sound_profile.set(Some(prof));
                    studio.inspector_sound_profile_offline.set(is_offline);
                    studio.inspector_sound_profile_error.set(None);
                }
                None => {
                    studio.inspector_sound_profile.set(None);
                    studio.inspector_sound_profile_offline.set(offline_only);
                    studio.inspector_sound_profile_error.set(Some(
                        last_err.unwrap_or_else(|| "Could not load sound profile.".to_string()),
                    ));
                }
            }
            studio.inspector_sound_profile_loading.set(false);
        });
    }

    pub fn play_similar_track(
        &mut self,
        player: PlayerContext,
        sim: shared::vibe::SimilarLibraryTrack,
        enqueue_next: bool,
    ) {
        let core_opt = self.core.peek().clone();
        spawn(async move {
            let mut cached_ids: HashSet<String> = HashSet::new();
            let mut pt = None;
            if let Some(ref core) = core_opt {
                if let Ok(off) = core.list_offline_tracks().await {
                    cached_ids = off.into_iter().map(|e| e.track_id).collect();
                }
                if let Ok(Some(local)) = core.get_track(&sim.song_id).await {
                    let mut mapped =
                        local_track_to_player_track(&local, &cached_ids, &HashMap::new());
                    mapped.reason_label = Some(sim.match_reason.clone());
                    pt = Some(mapped);
                }
            }
            let track = pt.unwrap_or_else(|| {
                crate::vibe_api::similar_track_to_desktop_player_track(&sim, &cached_ids)
            });
            if enqueue_next {
                player.enqueue_next(track);
            } else {
                player.play_track(track);
            }
        });
    }

    pub fn drift_from_track(
        &mut self,
        player: PlayerContext,
        track: PlayerTrack,
        similar: Vec<shared::vibe::SimilarLibraryTrack>,
    ) {
        if similar.is_empty() {
            self.start_local_radio(player, track);
            return;
        }
        let core_opt = self.core.peek().clone();
        let mut studio = *self;
        spawn(async move {
            let seed_id = track.id.trim().to_string();
            let mut cached_ids: HashSet<String> = HashSet::new();
            let mut local_map: HashMap<String, LocalTrack> = HashMap::new();
            if let Some(ref core) = core_opt {
                if let Ok(off) = core.list_offline_tracks().await {
                    cached_ids = off.into_iter().map(|e| e.track_id).collect();
                }
                let ids: Vec<String> = similar.iter().map(|s| s.song_id.clone()).collect();
                if let Ok(list) = core.get_tracks_by_ids(&ids).await {
                    for t in list {
                        local_map.insert(t.id.clone(), t);
                    }
                }
            }
            let similar_tracks: Vec<PlayerTrack> = similar
                .iter()
                .filter(|s| s.song_id.trim() != seed_id)
                .map(|s| {
                    if let Some(local) = local_map.get(&s.song_id) {
                        let mut pt =
                            local_track_to_player_track(local, &cached_ids, &HashMap::new());
                        pt.reason_label = Some(s.match_reason.clone());
                        pt
                    } else {
                        crate::vibe_api::similar_track_to_desktop_player_track(s, &cached_ids)
                    }
                })
                .collect();

            if similar_tracks.is_empty() {
                studio.start_local_radio(player, track);
                return;
            }
            let is_current = !seed_id.is_empty()
                && player
                    .current_track()
                    .is_some_and(|cur| cur.id.trim() == seed_id);
            if is_current {
                let count = similar_tracks.len();
                player.replace_upcoming(similar_tracks);
                studio.notices.show(format!(
                    "Drifting from {} ({count} similar tracks queued)",
                    track.title
                ));
            } else {
                let mut queue = Vec::with_capacity(similar_tracks.len() + 1);
                queue.push(track.clone());
                queue.extend(similar_tracks);
                let count = queue.len();
                player.play_queue(queue, 0);
                studio.notices.show(format!(
                    "Drifting from {} ({count} tracks)",
                    track.title
                ));
            }
        });
    }

    pub fn play_contextual_mix_by_slug(&mut self, player: PlayerContext, slug: String) {
        let cfg = self.config.peek().clone();
        if cfg.offline_only || player.offline_only() {
            self.notices.show(ui::i18n::active_translator().modal_offline_refused().into());
            return;
        }
        let Some(base) = cfg
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            self.notices.show(
                self.settings_translator()
                    .discover_connect_server_first()
                    .into(),
            );
            return;
        };
        let auth = cfg.soulbeet_auth();
        let client = self.http_client();
        let core_opt = self.core.peek().clone();
        let studio = *self;
        let t = self.settings_translator();
        spawn(async move {
            match crate::vibe_api::fetch_contextual_mix_playlist(&client, &base, auth.as_ref(), &slug).await {
                Ok(pl) => {
                    let cached_ids: HashSet<String> = if let Some(ref core) = core_opt {
                        core.list_offline_tracks()
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|e| e.track_id)
                            .collect()
                    } else {
                        HashSet::new()
                    };
                    let tracks: Vec<PlayerTrack> = pl
                        .tracks
                        .iter()
                        .map(|song| studio.song_of_mix(song, &cached_ids))
                        .collect();
                    if tracks.is_empty() {
                        studio.notices.show(t.mix_detail_no_ready_tracks().into());
                    } else {
                        let title = ui::format_mix_title(&pl.summary);
                        player.play_queue(tracks, 0);
                        player.set_playback_source(
                            Some(pl.summary.slug.clone()),
                            pl.summary.navidrome_playlist_id.clone(),
                        );
                        studio.notices.show(t.search_playing_named(title));
                    }
                }
                Err(err) => {
                    tracing::warn!("Living Mix failed: {err}");
                    studio.notices.show(t.mix_detail_load_error().into());
                }
            }
        });
    }

    pub fn refresh_contextual_mixes_after_mutation(&self) {
        let core_opt = self.core.peek().clone();
        let mut studio = *self;
        spawn(async move {
            if let Some(ref core) = core_opt {
                let _ = core.sync_contextual_mixes_if_stale(true).await;
                if let Ok(mixes) = core.fetch_contextual_mixes().await {
                    studio.contextual_mixes.set(mixes);
                }
            }
            let next_rev = studio.library_revision.peek().wrapping_add(1);
            studio.library_revision.set(next_rev);
        });
    }

    pub fn publish_connect_snapshot(&self, player: PlayerContext) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        self.publish_local_connect_snapshot(player);
    }

    /// Publishes Desktop's own local playback snapshot (using `saved_local_player` when Desktop
    /// is currently in Remote Control Mode so sibling devices see Desktop's real local session
    /// on Connect WS connect / reconnect without ever republishing a mirrored remote snapshot).
    pub fn publish_local_connect_snapshot(&self, player: PlayerContext) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() {
            return;
        }
        let snap = self.own_snapshot(player);
        let volume = self.offers_member_controls(player).then_some(true);
        spawn(async move {
            let _ = core.connect_update_state_for_member(snap, volume).await;
        });
    }

    fn own_snapshot(&self, player: PlayerContext) -> PlaybackSnapshotDto {
        let now_ms = Utc::now().timestamp_millis();
        let (state, pos, dur) = if self.controlled_device_id.peek().is_some() {
            if let Some(saved) = self.saved_local_player.peek().as_ref() {
                (saved.state.clone(), saved.position_secs, saved.duration_secs)
            } else {
                let mut empty = PlayerState::default();
                empty.volume = self.config.peek().volume;
                (empty, 0.0, 0.0)
            }
        } else {
            let state = player.state_signal().peek().clone();
            (state, *player.position_signal().peek(), *player.duration_signal().peek())
        };
        let mut snap = build_connect_snapshot_from_state(&state, pos, dur, now_ms);
        snap.active_play = self.scrobbler.peek().active_for(snap.song_id.as_deref());
        snap.receipt = self.device_moves.answer(snap.song_id.as_deref(), &state.status);
        snap
    }

    pub fn send_remote_connect_command(&self, target_device_id: String, cmd: ConnectCommandDto) {
        let queued = match &cmd {
            ConnectCommandDto::EnqueueNext { song_ids, .. } => Some(self.notices.pending_queue(true, song_ids.len())),
            ConnectCommandDto::EnqueueLast { song_ids } => Some(self.notices.pending_queue(false, song_ids.len())),
            _ => None,
        };
        let Some(core) = self.core.peek().clone().filter(|core| !core.is_offline_only()) else {
            if let Some(complete) = queued {
                complete(false);
            }
            return;
        };
        spawn(async move {
            let sent = core.connect_send_command(target_device_id, cmd).await;
            if let Some(complete) = queued {
                complete(sent.is_ok());
            }
            if let Err(err) = sent {
                tracing::debug!("Failed to send remote Connect command: {err}");
            }
        });
    }

    fn update_cached_remote_snapshot(
        &mut self,
        target_device_id: &str,
        mutate: impl FnOnce(&mut PlaybackSnapshot),
    ) {
        let mut devices = self.connect_devices.write();
        if let Some(dev) = devices.iter_mut().find(|d| d.device_id == target_device_id) {
            if let Some(ref mut snap) = dev.snapshot {
                mutate(snap);
            }
        }
    }

    pub fn enter_remote_control_mode(
        &mut self,
        player: PlayerContext,
        target_device_id: String,
        devices: &[ConnectDevice],
    ) {
        let Some(target_dev) = devices.iter().find(|d| d.device_id == target_device_id) else {
            return;
        };
        self.decisions.player_changed();
        // Cancel any in-flight incoming Connect command hydration so it cannot clobber
        // Remote Control Mode once the user enters or switches controlled devices.
        self.connect_cmd_gen.peek().fetch_add(1, Ordering::SeqCst);

        let mut withdraw = false;
        if self.controlled_device_id.peek().is_none() {
            let mut local_st = player.state_signal().peek().clone();
            withdraw = local_st.status.is_active() || local_st.status == PlaybackStatus::Paused;
            let pos = *player.position_signal().peek();
            let dur = *player.duration_signal().peek();
            if local_st.status.is_active() {
                self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
                self.send_mpv(MpvCommand::Pause);
                local_st.status = PlaybackStatus::Paused;
                {
                    let mut st_sig = player.state_signal();
                    st_sig.write().status = PlaybackStatus::Paused;
                }
                self.tick_play(player, false, dur);
                if let Ok(mut mc) = self.media_controls.peek().lock() {
                    mc.update_playback(&PlaybackStatus::Paused, pos);
                }
            }
            local_st.remote_device_id = None;
            local_st.remote_device_name = None;
            local_st.remote_device_platform = None;
            self.checkpoint_session(player, false);
            self.saved_local_player.set(Some(SavedLocalPlayerState {
                gone_before: ui::GoneBefore::now(),
                ..SavedLocalPlayerState::new(local_st, pos, dur)
            }));
        }
        self.controlled_device_id.set(Some(target_device_id));
        if withdraw {
            // Withdraw member controls even if the local song was already paused.
            self.publish_local_connect_snapshot(player);
        }
        self.mirror_remote_device_into_player(player, target_dev);
    }

    pub fn exit_remote_control_mode(&mut self, mut player: PlayerContext, restore_local: bool) {
        self.decisions.player_changed();
        self.controlled_device_id.set(None);
        self.remote_queue_offset.set(0);
        let saved = self.saved_local_player.write().take();

        if restore_local {
            if let Some(mut saved) = saved {
                let decisions = self.decisions;
                saved.state.catch_up(
                    &mut saved.position_secs,
                    &mut saved.duration_secs,
                    &mut self.pending_drops.write(),
                    |track| decisions.settle(track),
                    &saved.gone_before.since(),
                );
                if saved.needs_another_song() {
                    self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
                    self.send_mpv(MpvCommand::Stop);
                }
                let (cur_offline, cur_active_name) = {
                    let st_sig = player.state_signal();
                    let st = st_sig.peek();
                    (st.offline_only, st.active_device_name.clone())
                };
                saved.state.offline_only = cur_offline;
                saved.state.active_device_name = cur_active_name;
                saved.state.remote_device_id = None;
                saved.state.remote_device_name = None;
                saved.state.remote_device_platform = None;
                player.state_signal().set(saved.state);
                player.set_progress(saved.position_secs, saved.duration_secs);
            } else {
                let mut st_sig = player.state_signal();
                let mut w = st_sig.write();
                w.remote_device_id = None;
                w.remote_device_name = None;
                w.remote_device_platform = None;
                w.remote_away = false;
            }
        } else {
            let mut st_sig = player.state_signal();
            let mut w = st_sig.write();
            w.remote_device_id = None;
            w.remote_device_name = None;
            w.remote_device_platform = None;
            w.remote_away = false;
        }
        self.push_mini_snapshot(player);
    }

    pub fn set_controlled_device(&mut self, player: PlayerContext, target: Option<String>) {
        let local_id = self.config.peek().device_id.clone();
        self.device_moves.forget();
        match target.filter(|id| *id != local_id) {
            None => self.leave_control(player),
            Some(target_id) => {
                self.left_devices.write().clear();
                let devices = self.connect_devices.peek().clone();
                if devices.iter().any(|d| d.device_id == target_id) {
                    self.enter_remote_control_mode(player, target_id, &devices);
                }
            }
        }
    }

    pub fn mirror_remote_device_into_player(
        &mut self,
        mut player: PlayerContext,
        device: &ConnectDevice,
    ) {
        ui::note_device_report(device);
        let now_ms = Utc::now().timestamp_millis();
        if let Some(ref snap) = device.snapshot {
            let (mut queue, queue_index, mut current_track, offset) =
                build_mirrored_remote_queue(snap);
            let told = ToldCuration::from(snap);
            let unknown = told.fill(
                &self.told_curation.peek(),
                &player.state_signal().peek(),
                queue.iter_mut().chain(&mut current_track),
            );
            self.told_curation.set(told);
            // The other device does not know the star that waits for Undo here.
            self.show_waiting_ratings(queue.iter_mut().chain(&mut current_track));
            self.look_up_curation(player, unknown);
            self.mark_picks(queue.iter_mut().chain(&mut current_track));
            self.remote_queue_offset.set(offset);
            let pos_secs = snap.interpolated_position_ms(now_ms) as f64 / 1000.0;
            let dur_secs = if snap.duration_ms > 0 {
                snap.duration_ms as f64 / 1000.0
            } else {
                current_track
                    .as_ref()
                    .and_then(|t| t.duration_secs)
                    .map(f64::from)
                    .unwrap_or(0.0)
            };
            let status = if snap.is_playing {
                PlaybackStatus::Playing
            } else if current_track.is_some() {
                PlaybackStatus::Paused
            } else {
                PlaybackStatus::Idle
            };
            let vol = if snap.volume.is_finite() {
                snap.volume.clamp(0.0, 1.0)
            } else {
                1.0
            };
            {
                let mut st_sig = player.state_signal();
                let mut w = st_sig.write();
                w.current_track = current_track;
                w.queue = queue;
                w.queue_index = queue_index;
                w.status = status;
                w.volume = vol;
                w.muted = snap.muted;
                w.shuffle = snap.shuffle;
                w.repeat = shared_repeat_to_ui(snap.repeat_mode);
                w.endless = snap.endless;
                w.autoplay_blocked = false;
                w.source_mix_slug = None;
                w.source_playlist_id = None;
                w.source_album_id = None;
                w.remote_device_id = Some(device.device_id.clone());
                w.remote_device_name = Some(device.name.clone());
                w.remote_device_platform = Some(device.platform);
                w.remote_away = false;
            }
            player.set_progress(pos_secs, dur_secs);
        } else {
            self.remote_queue_offset.set(0);
            {
                let mut st_sig = player.state_signal();
                let mut w = st_sig.write();
                w.current_track = None;
                w.queue.clear();
                w.queue_index = None;
                w.status = PlaybackStatus::Idle;
                w.autoplay_blocked = false;
                w.source_mix_slug = None;
                w.source_playlist_id = None;
                w.source_album_id = None;
                w.remote_device_id = Some(device.device_id.clone());
                w.remote_device_name = Some(device.name.clone());
                w.remote_device_platform = Some(device.platform);
                w.remote_away = false;
            }
            player.set_progress(0.0, 0.0);
        }
        self.push_mini_snapshot(player);
    }

    pub fn rename_connect_device(&mut self, name: String) {
        let trimmed = name.trim();
        let clean: String = trimmed.chars().take(MAX_CONNECT_DEVICE_NAME_CHARS).collect();
        if clean.is_empty() {
            return;
        }
        let mut next = self.config.peek().clone();
        next.device_name = clean.clone();
        if !self.save_device_settings(next) {
            return;
        }
        let local_id = self.config.peek().device_id.clone();
        {
            let mut devs = self.connect_devices.write();
            if let Some(local) = devs.iter_mut().find(|d| d.device_id == local_id) {
                local.name = clean.clone();
            }
        }
        if let Some(core) = self.core.peek().clone() {
            let name_for_ws = clean.clone();
            spawn(async move {
                if let Err(err) = core.connect_rename_device(name_for_ws).await {
                    tracing::debug!("Failed to broadcast Connect device rename: {err}");
                }
            });
        }
        self.show_notice(self.settings_translator().player_devices_renamed(&clean));
    }

    async fn restore_local_session(
        &mut self,
        core: &Arc<SoulbeetCore>,
        mut player: PlayerContext,
        revision: u64,
    ) -> Result<(), CoreError> {
        if !player.state_signal().peek().queue.is_empty() {
            return Ok(());
        }
        let Some(session) = core.load_playback_session().await? else {
            return Ok(());
        };
        if session.queue_track_ids.is_empty() {
            return Ok(());
        }
        let tracks = load_session_tracks(core, &session.queue_track_ids).await?;

        // Loading the library may race a new queue, a Clear, or a switch to another device.
        if self.session_writes.peek().revision.load(Ordering::SeqCst) != revision
            || self.controlled_device_id.peek().is_some()
            || !self
                .core
                .peek()
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(c, core))
            || !player.state_signal().peek().queue.is_empty()
        {
            return Ok(());
        }
        let restored =
            restore_desktop_session(&mut player.state_signal().write(), &session, |id| {
                tracks.get(id).cloned()
            });
        if let Some((track, position)) = restored {
            player.set_progress(position, track.duration_secs.map(f64::from).unwrap_or(0.0));
            let restored = session.queue_track_ids.get(session.current_index) == Some(&track.id);
            self.load_track(
                player,
                track,
                true,
                (position > 0.0).then_some(position),
                restored,
                session.active_play,
            );
        }
        Ok(())
    }

    /// Initializes or reloads `Arc<SoulbeetCore>` from `next_config`, saves config with `0o600`
    /// permissions, starts supervised Connect WS + sync, and loads any persisted playback session
    /// paused into `libmpv` at the exact saved position so pressing Play immediately resumes!
    pub fn connect_with_config(
        &mut self,
        mut next_config: DesktopConfig,
        initial_bootstrap: Option<ClientBootstrap>,
        player: PlayerContext,
    ) {
        if let Some(told) = &initial_bootstrap {
            next_config = next_config.signed_in(told);
        }
        if let Err(err) = next_config.save_to_disk() {
            tracing::warn!("Could not save the sign-in: {err}");
            self.local_files_failed.set(true);
            return;
        }
        self.start(next_config, initial_bootstrap, player);
    }

    fn start(
        &mut self,
        next_config: DesktopConfig,
        initial_bootstrap: Option<ClientBootstrap>,
        player: PlayerContext,
    ) {
        let is_same_account = {
            let (config, bootstrap) = (self.config.peek(), self.bootstrap.peek());
            account(&config, bootstrap.as_ref())
                == account(&next_config, initial_bootstrap.as_ref())
        };
        if !is_same_account {
            ui::forget_transfers();
        }
        self.prefetch_cancel.peek().store(true, Ordering::SeqCst);
        self.load_gen.peek().fetch_add(1, Ordering::SeqCst);
        self.reset_discovery_history();
        if self.account() != next_config.account() {
            self.undo.withdraw_all();
            self.pending_drops.set(PendingDropQueue::default());
        }
        self.config.set(next_config.clone());
        let mut client_cfg = next_config.to_client_config();
        if let Some(nav) = initial_bootstrap
            .as_ref()
            .and_then(|b| b.navidrome.as_ref())
        {
            client_cfg.navidrome = Some(bootstrap_credentials(nav));
        }
        let initial_boot_locale = initial_bootstrap.as_ref().and_then(|b| b.locale.clone());
        let has_initial_bootstrap = initial_bootstrap.is_some();
        if initial_bootstrap.is_some() {
            self.bootstrap.set(initial_bootstrap);
        }
        self.local_files_failed.set(false);
        self.offline.reset();
        self.forget_acquired();
        let mut studio = *self;

        let session_revision = studio.session_writes.peek().revision.load(Ordering::SeqCst);
        self.account_tasks.peek().invalidate();
        self.playlist_mutating.set(false);
        self.sync_status.set(SyncUiStatus::default());
        self.first_songs_link.set(String::new());
        AccountTasks::run(self.account_tasks, async move {
            match next_config.open_library(client_cfg).await {
                Ok((core, library)) => {
                    if next_config.library.as_ref() != Some(&library) {
                        let mut cfg = studio.config.write();
                        cfg.library = Some(library);
                        if let Err(err) = cfg.save_to_disk() {
                            tracing::warn!("Could not note which library is open: {err}");
                        }
                    }
                    let core = Arc::new(core);
                    studio.pin_downloads.peek().cancel(None);
                    studio.collections.clear();
                    studio.inbox.reset();
                    studio.decisions.end_all();
                    studio.kept_imports.clear();
                    withdraw_removals(studio.undo);
                    studio.undo.withdraw_group(UNDO_OFFLINE);
                    studio.one_star.forget();
                    studio.pending_drops.set(PendingDropQueue::default());
                    studio.taken_out.write().clear();
                    studio.endless_sync.set(EndlessSync::Loading);
                    take_up_drops(&core, &studio.notes()).await;
                    studio.core.set(Some(core.clone()));
                    let has_server = next_config.soulbeet_base_url.is_some();
                    studio.adopt_history(&core);
                    // Align embedded SoulbeetCore locale with DesktopConfig / initial bootstrap.
                    // On explicit sign-in (`has_initial_bootstrap`), the server's bootstrap locale
                    // is authoritative: adopt it locally without ever pushing a prior user's stale
                    // `next_config.locale` onto the newly signed-in account.
                    if has_initial_bootstrap {
                        let boot_loc = initial_boot_locale
                            .as_deref()
                            .and_then(ui::Locale::from_bcp47)
                            .filter(|loc| !loc.is_pseudo());
                        let boot_tag = boot_loc.map(|loc| loc.bcp47().to_string());
                        if studio.config.peek().locale != boot_tag {
                            let mut cfg = studio.config.write();
                            cfg.locale = boot_tag.clone();
                            let _ = cfg.save_to_disk();
                        }
                        if let Some(mut ctx) = studio.locale_ctx {
                            if ctx.locale.peek().is_pseudo() {
                                ctx.preference.set(boot_loc);
                            } else {
                                ctx.set_preference(boot_loc);
                            }
                        }
                        if let Err(err) = core.adopt_server_locale(boot_tag.as_deref()).await {
                            tracing::warn!("Failed to adopt server locale on sign-in: {err}");
                        }
                        let effective = studio
                            .locale_ctx
                            .map(|ctx| *ctx.locale.peek())
                            .unwrap_or_else(|| {
                                ui::LocaleContext::resolve_effective(
                                    boot_loc,
                                    ui::detect_system_locale(),
                                )
                            });
                        core.set_active_locale(effective.bcp47().to_string());
                        studio.push_mini_snapshot(player);
                    } else {
                        let local_pref = next_config.locale_preference();
                        let effective = studio
                            .locale_ctx
                            .map(|ctx| *ctx.locale.peek())
                            .unwrap_or_else(|| {
                                ui::LocaleContext::resolve_effective(
                                    local_pref,
                                    ui::detect_system_locale(),
                                )
                            });
                        core.set_active_locale(effective.bcp47().to_string());
                    }
                    let previous = studio.config.peek().endless_settings();
                    let generation = studio.endless_settings_gen.peek().clone();
                    let id = generation.load(Ordering::SeqCst);
                    let follow_transfers = || {
                        if !core.is_offline_only() && has_server {
                            studio.start_supervised_transfers(core.clone(), player);
                        }
                    };
                    let fetched =
                        start_with_transfers(&core, follow_transfers, previous.clone()).await;
                    if id == generation.load(Ordering::SeqCst) {
                        if let Ok(state) = fetched {
                            studio.endless_sync.set(state.sync);
                            let clean = state.settings;
                            if previous != clean {
                                let mut cfg = studio.config.write();
                                cfg.apply_endless_settings(&clean);
                                let _ = cfg.save_to_disk();
                            }
                            if studio.controlled_device_id.peek().is_none() {
                                let mut st_sig = player.state_signal();
                                let mut w = st_sig.write();
                                w.endless = clean.enabled;
                                w.endless_feel = clean.feel;
                            } else if let Some(ref mut saved) = *studio.saved_local_player.write() {
                                saved.state.endless = clean.enabled;
                                saved.state.endless_feel = clean.feel;
                            }
                        } else {
                            studio.endless_sync.set(EndlessSync::Unavailable);
                        }
                    }
                    studio.refresh_cache_and_playlists().await;
                    studio.say_what_is_missing(&core, &kept_targets(&core).await).await;
                    studio.spawn_refresh_contextual_mixes();
                    studio.bump_library();

                    if let Err(err) = studio
                        .restore_local_session(&core, player, session_revision)
                        .await
                    {
                        tracing::warn!("Failed to restore desktop playback session: {err}");
                    }

                    if !core.is_offline_only() && has_server {
                        studio.start_supervised_connect(core.clone(), player);
                    }

                    // Initial background sync when online
                    if core.is_offline_only() {
                        // Refused just before the app was closed the last time.
                        studio.tell_refused_changes(&core).await;
                    } else {
                        studio.sync_now(false);
                        studio.tell_lost_removals(&core).await;
                    }
                }
                Err(err) => {
                    tracing::warn!("Could not open local music cache: {err}");
                    studio.local_files_failed.set(true);
                }
            }
        });
    }

    pub fn disconnect_server(&mut self, player: PlayerContext) {
        self.notices.clear();
        self.inbox.reset();
        self.endless_sync.set(EndlessSync::Unavailable);
        self.endless_settings_gen.peek().fetch_add(1, Ordering::SeqCst);
        let left = self.notes();
        let server = self.removal_server();
        // One star that waits for Undo could delete a file, so it is not among what is sent now.
        self.one_star.forget();
        let leaving = self.undo.leave();
        self.pending_drops.set(PendingDropQueue::default());
        self.taken_out.write().clear();
        self.decisions.end_all();
        self.offline.reset();
        self.forget_acquired();
        self.transfers_snapshot.set(TransferSnapshot::default());
        ui::forget_transfers();
        self.discovery_poll_gen.peek().fetch_add(1, Ordering::SeqCst);
        self.discovery_generating.set(false);
        self.discovery_progress.set(None);
        self.discovery_progress_label.set(None);
        self.discovery_progress_pct.set(None);
        self.discovery_refresh_error.set(None);
        self.contextual_mixes.set(Vec::new());

        self.connect_gen.peek().fetch_add(1, Ordering::SeqCst);
        self.connect_cmd_gen.peek().fetch_add(1, Ordering::SeqCst);
        self.transfers_gen.peek().fetch_add(1, Ordering::SeqCst);
        self.transfers_supervisor_running
            .peek()
            .store(false, Ordering::SeqCst);
        let old_core = self.core.peek().clone();
        let studio = *self;
        let ended = left.clone();
        let ending = async move {
            let core = old_core?;
            let given_up = end_removals(&core, leaving, &server, &left).await;
            if let Err(err) = core.clear_locale_state().await {
                tracing::warn!("Failed to clear locale state on disconnect: {err}");
            }
            core.connect_client().disconnect().await;
            core.disconnect_transfers_ws().await;
            Some(given_up)
        };
        AccountTasks::finish(self.account_tasks, ending, move |given_up| {
            if let Some(given_up) = given_up {
                studio.tell_not_removed(&ended, given_up);
            }
        });
        self.controlled_device_id.set(None);
        self.saved_local_player.set(None);
        self.remote_queue_offset.set(0);
        self.left_devices.write().clear();
        self.last_seen_device.set(None);
        self.taken_music.set(None);
        {
            let mut st_sig = player.state_signal();
            let mut w = st_sig.write();
            w.remote_device_id = None;
            w.remote_device_name = None;
            w.remote_device_platform = None;
            w.remote_away = false;
            w.active_device_name = None;
        }
        self.apply_local_player_command(player, PlayerCommand::ClearQueue);
        self.close_mini_player();
        let mut cfg = self.config.peek().clone();
        if cfg.soulbeet_base_url.is_some() {
            let defaults = EndlessSettings::default();
            cfg.apply_endless_settings(&defaults);
            let mut st_sig = player.state_signal();
            let mut local = st_sig.write();
            local.endless = defaults.enabled;
            local.endless_feel = defaults.feel;
        }
        cfg.soulbeet_base_url = None;
        cfg.auth_token = None;
        cfg.navidrome = None;
        cfg.locale = None;
        cfg.library = None;
        cfg.account_key = None;
        let _ = cfg.save_to_disk();
        self.config.set(cfg);
        if let Some(mut ctx) = self.locale_ctx {
            if ctx.locale.peek().is_pseudo() {
                ctx.preference.set(None);
            } else {
                ctx.set_preference(None);
            }
        }
        self.bootstrap.set(None);
        self.reset_discovery_history();
        self.pin_downloads.peek().cancel(None);
        self.core.set(None);
        self.storage_save.set(StorageSave::Idle);
        self.cache_stats.set(None);
        self.kept_imports.clear();
        self.playlists.set(Vec::new());
        self.selected_playlist_id.set(None);
        self.selected_album_id.set(None);
        self.selected_artist_id.set(None);
        self.pressed_hearts.set(Default::default());
        self.refreshing_favorites.set(false);
        self.inspected_track.set(None);
        self.active_drawer.set(None);
        self.guard_modal_track.set(None);
        self.guard_modal_found.set(None);
        self.guard_preview.set(None);
        self.search_seed_query.set(String::new());
        self.vibe_initial_filter.set(None);
        self.vibe_editing_mix.set(None);
        self.collections.clear();
        self.share_modal.set(None);
        self.share_submitting.set(false);
        self.playlist_mutating.set(false);
        self.connect_devices.set(Vec::new());
        self.connect_status.set(ui::ConnectHubStatus::Connecting);
        self.sync_status.set(SyncUiStatus::default());
        self.first_songs_link.set(String::new());
        self.endless_in_flight.set(false);
        self.endless_retry_after.set(None);
        self.endless_empty_key.set(None);
        self.resume_on_endless_append.set(false);
    }

    // --- Authenticated Playlist CRUD against Soulbeet Server (/api/playlists/*) ---

    fn playlist_endpoint_context(&mut self) -> Option<(String, Option<SoulbeetAuth>, reqwest::Client)> {
        let cfg = self.config.peek().clone();
        let t = self.settings_translator();
        if cfg.offline_only {
            self.show_notice(t.playlists_offline_save_hint());
            return None;
        }
        let Some(base) = cfg
            .soulbeet_base_url
            .clone()
            .filter(|u| !u.trim().is_empty())
        else {
            self.show_notice(t.playlists_connect_edit_hint());
            return None;
        };
        Some((base, cfg.soulbeet_auth(), self.http_client()))
    }

    /// Creates a new static playlist via `POST /api/playlists/create` and syncs the local mirror.
    #[allow(clippy::too_many_arguments)]
    pub fn create_playlist(
        &mut self,
        name: String,
        comment: Option<String>,
        public: Option<bool>,
        song_ids: Option<Vec<String>>,
        open_it: bool,
        on_success: Option<EventHandler<()>>,
        // Gets the reason for a failure in place of a notice.
        on_failure: Option<EventHandler<String>>,
    ) {
        if *self.playlist_mutating.peek() {
            return;
        }
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            let t = self.settings_translator();
            self.show_notice(t.playlists_enter_name());
            return;
        }
        let Some((base, auth, client)) = self.playlist_endpoint_context() else {
            return;
        };
        let core_opt = self.core.peek().clone();
        let on_success = while_mounted(on_success);
        let opened = self.selected_playlist_id.peek().clone();
        let mut studio = *self;
        let t = self.settings_translator();
        let told_there = on_failure.is_some();
        let tell = while_mounted(on_failure);
        let failed = move |reason: String| {
            if told_there {
                tell(reason);
            } else {
                studio.notices.show(t.library_err_create_playlist(&reason));
            }
        };

        run_playlist_change(self.account_tasks, self.playlist_mutating, async move {
            let url = format!("{}/api/playlists/create", base.trim_end_matches('/'));
            let payload = serde_json::json!({
                "name": &trimmed,
                "comment": comment,
                "public": public,
                "song_ids": song_ids,
            });
            let mut req = client.post(&url).json(&payload);
            if let Some(a) = auth {
                let (k, v) = a.header_name_and_value();
                req = req.header(k, v);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    match resp.json::<DesktopPlaylistMutationResult>().await {
                        Ok(created) => {
                            let created_id = created.id.clone();
                            let created_name = created.name.clone();
                            let _ = studio.sync_changed_songs(core_opt).await;
                            // The listener can have opened something else meanwhile.
                            if open_it
                                && *studio.selected_playlist_id.peek() == opened
                                && studio.selected_album_id.peek().is_none()
                                && studio.selected_artist_id.peek().is_none()
                            {
                                studio.selected_playlist_id.set(Some(created_id));
                            }
                            studio.notices.confirm(t.library_created_playlist_toast(&created_name));
                            on_success(());
                        }
                        Err(err) => {
                            tracing::warn!("The new playlist could not be read: {err}");
                            studio.notices.confirm(t.library_created_playlist_toast(&trimmed));
                            studio.sync_now(false);
                            on_success(());
                        }
                    }
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    tracing::warn!("Failed to create a playlist: {status} {body}");
                    failed(ui::refusal_reason(status, &body, t));
                }
                Err(err) => {
                    tracing::warn!("Failed to create a playlist: {err}");
                    failed(t.errors_server_unreachable().into());
                }
            }
        });
    }

    /// Updates playlist metadata via `POST /api/playlists/update` and syncs the local mirror.
    pub fn update_playlist(
        &mut self,
        playlist_id: String,
        name: Option<String>,
        comment: Option<String>,
        public: Option<bool>,
        on_success: Option<EventHandler<()>>,
    ) {
        if *self.playlist_mutating.peek() {
            return;
        }
        let Some((base, auth, client)) = self.playlist_endpoint_context() else {
            return;
        };
        let core_opt = self.core.peek().clone();
        let on_success = while_mounted(on_success);
        let mut studio = *self;

        let t = self.settings_translator();
        run_playlist_change(self.account_tasks, self.playlist_mutating, async move {
            let url = format!("{}/api/playlists/update", base.trim_end_matches('/'));
            let payload = serde_json::json!({
                "playlist_id": playlist_id,
                "name": name,
                "comment": comment,
                "public": public,
            });
            let mut req = client.post(&url).json(&payload);
            if let Some(a) = auth {
                let (k, v) = a.header_name_and_value();
                req = req.header(k, v);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    let updated_name = resp
                        .json::<DesktopPlaylistMutationResult>()
                        .await
                        .map(|r| r.name)
                        .unwrap_or_else(|_| "Playlist".to_string());
                    let _ = studio.sync_changed_songs(core_opt).await;
                    studio.notices.confirm(t.library_updated_playlist_toast(&updated_name));
                    on_success(());
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    let (msg, _) = parse_server_error_message(&body, status);
                    studio.notices.show(t.library_err_update_playlist(&msg));
                }
                Err(err) => {
                    tracing::warn!("Could not update playlist: {err}");
                    studio.notices.show(t.library_err_update_playlist(t.errors_server_unreachable()));
                }
            }
        });
    }

    /// Deletes a user playlist via `POST /api/playlists/delete` and syncs the local mirror.
    pub fn delete_playlist(
        &mut self,
        playlist_id: String,
        playlist_name: String,
        on_success: Option<EventHandler<()>>,
    ) {
        if *self.playlist_mutating.peek() {
            return;
        }
        let Some((base, auth, client)) = self.playlist_endpoint_context() else {
            return;
        };
        let core_opt = self.core.peek().clone();
        let on_success = while_mounted(on_success);
        let mut studio = *self;

        let t = self.settings_translator();
        run_playlist_change(self.account_tasks, self.playlist_mutating, async move {
            let url = format!("{}/api/playlists/delete", base.trim_end_matches('/'));
            let payload = serde_json::json!({ "playlist_id": playlist_id });
            let mut req = client.post(&url).json(&payload);
            if let Some(a) = auth {
                let (k, v) = a.header_name_and_value();
                req = req.header(k, v);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    if studio.selected_playlist_id.peek().as_deref() == Some(playlist_id.as_str()) {
                        studio.selected_playlist_id.set(None);
                    }
                    studio
                        .playlists
                        .write()
                        .retain(|p| p.playlist.id != playlist_id);
                    if let Some(core) = core_opt {
                        if studio.is_current_core(&core) {
                            let _ = core.delete_playlist_local(&playlist_id).await;
                            studio.sync_silently(&core).await;
                            studio.refresh_cache_and_playlists().await;
                            studio.bump_library();
                        }
                    }
                    studio.notices.confirm(t.library_deleted_playlist_toast(&playlist_name));
                    on_success(());
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    let (msg, _) = parse_server_error_message(&body, status);
                    studio.notices.show(t.library_err_delete_playlist(&msg));
                }
                Err(err) => {
                    tracing::warn!("Could not delete playlist: {err}");
                    studio.notices.show(t.library_err_delete_playlist(t.errors_server_unreachable()));
                }
            }
        });
    }

    /// Appends one or more tracks to a playlist via `POST /api/playlists/add-tracks`.
    pub fn add_tracks_to_playlist(
        &mut self,
        playlist_id: String,
        playlist_name: String,
        song_ids: Vec<String>,
        on_success: Option<EventHandler<()>>,
    ) {
        if *self.playlist_mutating.peek() || song_ids.is_empty() {
            return;
        }
        let Some((base, auth, client)) = self.playlist_endpoint_context() else {
            return;
        };
        let core_opt = self.core.peek().clone();
        let on_success = while_mounted(on_success);
        let mut studio = *self;

        let t = self.settings_translator();
        run_playlist_change(self.account_tasks, self.playlist_mutating, async move {
            let url = format!("{}/api/playlists/add-tracks", base.trim_end_matches('/'));
            let payload = serde_json::json!({
                "playlist_id": playlist_id,
                "song_ids": song_ids,
            });
            let mut req = client.post(&url).json(&payload);
            if let Some(a) = auth {
                let (k, v) = a.header_name_and_value();
                req = req.header(k, v);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    let _ = studio.sync_changed_songs(core_opt).await;
                    studio.notices.confirm(t.library_added_to_playlist_toast(&playlist_name));
                    on_success(());
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    let (msg, _) = parse_server_error_message(&body, status);
                    studio.notices.show(t.library_err_update_playlist(&msg));
                }
                Err(err) => {
                    tracing::warn!("Could not add track to playlist: {err}");
                    studio.notices.show(t.library_err_update_playlist(t.errors_server_unreachable()));
                }
            }
        });
    }

    /// Removes a track from a static playlist via `POST /api/playlists/remove-tracks`.
    pub fn remove_track_from_playlist(
        &mut self,
        playlist_id: String,
        song_id: String,
        track_title: String,
    ) {
        if *self.playlist_mutating.peek() {
            return;
        }
        let Some((base, auth, client)) = self.playlist_endpoint_context() else {
            return;
        };
        let core_opt = self.core.peek().clone();
        let mut studio = *self;

        let t = self.settings_translator();
        run_playlist_change(self.account_tasks, self.playlist_mutating, async move {
            let url = format!("{}/api/playlists/remove-tracks", base.trim_end_matches('/'));
            let payload = serde_json::json!({
                "playlist_id": playlist_id,
                "song_ids": [song_id],
            });
            let mut req = client.post(&url).json(&payload);
            if let Some(a) = auth {
                let (k, v) = a.header_name_and_value();
                req = req.header(k, v);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    let _ = studio.sync_changed_songs(core_opt).await;
                    studio.notices.confirm(t.library_removed_from_playlist_toast(&track_title));
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    let (msg, _) = parse_server_error_message(&body, status);
                    studio.notices.show(t.library_err_update_playlist(&msg));
                }
                Err(err) => {
                    tracing::warn!("Could not remove track from playlist: {err}");
                    studio.notices.show(t.library_err_update_playlist(t.errors_server_unreachable()));
                }
            }
        });
    }

    // --- Floating 360×110 Mini-Player Window Lifecycle (Generation-Guarded) ---

    pub fn toggle_mini_player(&mut self, player: PlayerContext) {
        if *self.mini_player_open.peek() {
            self.close_mini_player();
        } else {
            self.open_mini_player(player);
        }
    }

    pub fn open_mini_player(&mut self, player: PlayerContext) {
        if *self.mini_player_open.peek() {
            if let Some(win) = self.mini_window.peek().as_ref() {
                win.set_focus();
            }
            return;
        }
        let my_gen = self.mini_gen.peek().fetch_add(1, Ordering::SeqCst) + 1;
        let gen_arc = self.mini_gen.peek().clone();
        self.push_mini_snapshot(player);
        let bridge = MiniPlayerBridge {
            generation: my_gen,
            snapshot_rx: self.mini_snapshot_tx.peek().subscribe(),
            action_tx: self.mini_action_tx.peek().clone(),
            core: self.core.peek().clone(),
        };
        self.mini_player_open.set(true);
        let mut studio = *self;
        spawn(async move {
            let ctx = open_mini_player_window(bridge).await;
            if gen_arc.load(Ordering::SeqCst) != my_gen {
                // Superseded by close/reopen while creating webview: close immediately!
                ctx.close();
                return;
            }
            studio.mini_window.set(Some(ctx));
        });
    }

    pub fn close_mini_player(&mut self) {
        self.mini_gen.peek().fetch_add(1, Ordering::SeqCst);
        if let Some(win) = self.mini_window.take() {
            win.close();
        }
        self.mini_player_open.set(false);
    }

    /// Quits by closing the windows, so the provider's drop hook saves the playback session.
    pub fn quit(&mut self) {
        self.close_mini_player();
        dioxus_desktop::window().close();
    }
}

fn apply_desktop_remote_curation_patch(
    studio: &mut DesktopStudio,
    player: PlayerContext,
    core: &Arc<SoulbeetCore>,
    patch: &CurationPatch,
) {
    let song_id = patch.song_id.trim();
    if song_id.is_empty() {
        return;
    }
    if patch.kept == Some(true) {
        studio.decisions.end_kept(&[song_id.to_string()]);
    }
    let cleared_discovery = patch.kept == Some(true) || patch.dropped == Some(true);
    if patch.dropped == Some(true) {
        studio.one_star.ratings.forget(song_id);
    }
    // One star that waits for Undo is newer than what the server still has.
    let rating = patch
        .rating
        .map(|r| r.min(5))
        .filter(|rating| studio.one_star.ratings.reported(song_id, *rating));

    if patch.starred.is_some() || rating.is_some() || cleared_discovery {
        studio.change_players(player, |state| {
            state.apply_curation_update(song_id, patch.starred, rating, cleared_discovery);
        });
    }

    if patch.dropped == Some(true) {
        player.song_is_gone(song_id);
        if studio.controlled_device_id.peek().is_none() {
            let leaves = player.state_signal().peek().without_dropped(song_id);
            if let Some(command) = leaves {
                studio.apply_local_player_command(player, command);
            }
        } else {
            // The mirrored rows wait for the device itself: their places count in its queue.
            studio.take_out_of_saved_player(song_id);
        }

        let core_del = Arc::clone(core);
        let id_owned = song_id.to_string();
        let mut studio_bg = *studio;
        spawn(async move {
            if core_del.delete_tracks_local(&[id_owned]).await.is_ok() {
                studio_bg.bump_library();
            }
        });
    }
}

async fn handle_desktop_acquire_event(
    studio: &mut DesktopStudio,
    player: PlayerContext,
    core: &Arc<SoulbeetCore>,
    event: AcquireAndPlayEvent,
) {
    let tracked = studio
        .active_acquire_requests
        .peek()
        .get(&event.request_id)
        .cloned();
    let Some(request) = tracked else {
        // Fast WS events can arrive before `POST /api/acquire-and-play` returns and registers
        // `request_id` in `active_acquire_requests`. Buffer them in a bounded FIFO queue for
        // immediate replay once registration completes.
        studio.pending_acquire_events.write().push(event);
        return;
    };

    let t = studio.settings_translator();
    let end = {
        let list = studio.transfers_snapshot.peek();
        let asked = studio.asked_songs();
        asked.follow(&event.request_id, &event.stage, &list, t)
    };
    match end {
        Some(end @ (SongEnd::Show | SongEnd::Play { .. })) => {
            studio.sync_silently(core).await;
            if !studio.is_current_core(core) {
                return;
            }
            let (request, song_id, codec) = match end {
                SongEnd::Play { song_id, codec } => (request, song_id, codec),
                _ => (ActiveAcquireRequest { plays: None, ..request }, None, None),
            };
            let already_owned = song_id.is_some()
                && matches!(event.stage, AcquireAndPlayStage::Ready { already_owned: true, .. });
            studio
                .finish_acquire(player, Some(core), request, song_id, codec, already_owned)
                .await;
            studio.bump_library();
            studio.refresh_pinned_downloads(core.clone(), None);
        }
        Some(SongEnd::Choose) => {
            if let AcquireAndPlayStage::NeedsManualChoice { search_id, results, .. } = event.stage {
                let choice = SongChoice {
                    query: song_query(&request.remote),
                    found: FoundSources {
                        search_id,
                        groups: results,
                    },
                };
                studio
                    .acquire_choices
                    .write()
                    .insert(request.row_key, choice.clone());
                let title = request.remote.title;
                studio
                    .no_sure_source
                    .set(Some(NoSureSource { title, choice }));
            }
        }
        Some(SongEnd::Listed | SongEnd::Fail(_)) | None => {}
    }
}

/// The server and who is signed in there, as far as it said.
fn account(config: &DesktopConfig, user: Option<&ClientBootstrap>) -> [Option<String>; 2] {
    let user = user.map(|user| user.user_id.clone());
    [config.soulbeet_base_url.clone(), user]
}

fn bootstrap_credentials(nav: &shared::client::NavidromeSessionInfo) -> NavidromeCredentials {
    NavidromeCredentials {
        base_url: nav.base_url.clone(),
        username: nav.username.clone(),
        subsonic_salt: nav.subsonic_salt.clone(),
        subsonic_token: nav.subsonic_token.clone(),
        api_version: nav.api_version.clone(),
        client_name: nav.client_name.clone(),
    }
}

async fn resolve_navidrome_credentials_for_hydration(
    studio: &DesktopStudio,
    core: &SoulbeetCore,
) -> Option<NavidromeCredentials> {
    let base_url = studio.config.peek().soulbeet_base_url.clone();
    if let Some(mut nav) = studio.config.peek().navidrome.clone() {
        nav.resolve_against_server(base_url.as_deref());
        if !nav.base_url.trim().is_empty() && !nav.username.trim().is_empty() {
            return Some(nav);
        }
    }
    if let Some(nav) = studio
        .bootstrap
        .peek()
        .as_ref()
        .and_then(|b| b.navidrome.clone())
    {
        let mut creds = bootstrap_credentials(&nav);
        creds.resolve_against_server(base_url.as_deref());
        if !creds.base_url.trim().is_empty() && !creds.username.trim().is_empty() {
            return Some(creds);
        }
    }
    if !core.is_offline_only() {
        if let Ok(Some(dto)) = core.fetch_bootstrap().await {
            if let Some(mut creds) = dto.navidrome {
                creds.resolve_against_server(base_url.as_deref());
                if !creds.base_url.trim().is_empty() && !creds.username.trim().is_empty() {
                    return Some(creds);
                }
            }
        }
    }
    None
}

async fn fetch_remote_subsonic_song(
    subsonic: &client_core::subsonic::SubsonicClient,
    song_id: &str,
) -> Option<PlayerTrack> {
    let song = subsonic.get_song(song_id).await.ok()?;
    let cover_id = song
        .cover_art
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let album_opt = (!song.album.trim().is_empty()).then_some(song.album);
    let duration_secs = u32::try_from(song.duration.max(0)).ok().filter(|&d| d > 0);
    let codec_badge = format_local_codec_badge(song.suffix.as_deref(), song.bit_rate);
    let rating = song
        .user_rating
        .and_then(|r| u8::try_from(r.clamp(0, 5)).ok())
        .unwrap_or(0);

    Some(PlayerTrack {
        id: song.id,
        title: if song.title.trim().is_empty() {
            "Unknown Track".to_string()
        } else {
            song.title
        },
        artist: if song.artist.trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            song.artist
        },
        album_id: None,
        album: album_opt,
        cover_art_url: desktop_cover_art_url(cover_id.as_deref()),
        cover_art_id: cover_id,
        duration_secs,
        is_discovery: false,
        is_seasonal: false,
        discovery_track_id: None,
        days_remaining: None,
        starred: song.starred.is_some(),
        rating,
        codec_badge,
        suffix: song.suffix,
        content_type: song.content_type,
        is_offline_cached: false,
        reason_label: None,
        replay_gain: song
            .replay_gain
            .and_then(shared::replaygain::ReplayGainInfo::sanitized),
        origin: QueueItemOrigin::Manual,
        untold: Default::default(),
    })
}

/// Selects up to `max_fetch` unique unresolved song IDs for remote OpenSubsonic hydration,
/// prioritizing `target_song_id` and its nearest neighbors around `start_index` so large
/// remote queues never starve the target track behind earlier missing entries.
fn prioritize_remote_missing_song_ids(
    song_ids: &[String],
    is_resolved: impl Fn(&str) -> bool,
    start_index: Option<usize>,
    target_song_id: Option<&str>,
    max_fetch: usize,
) -> Vec<String> {
    if song_ids.is_empty() || max_fetch == 0 {
        return Vec::new();
    }

    let mut result: Vec<String> = Vec::with_capacity(max_fetch.min(song_ids.len()));
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_if_missing = |raw: &str| -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() || is_resolved(trimmed) || seen.contains(trimmed) {
            return false;
        }
        let owned = trimmed.to_string();
        seen.insert(owned.clone());
        result.push(owned);
        result.len() >= max_fetch
    };

    let target_trimmed = target_song_id.map(str::trim).filter(|s| !s.is_empty());
    if let Some(tid) = target_trimmed {
        if push_if_missing(tid) {
            return result;
        }
    }

    let anchor_idx = target_trimmed
        .and_then(|tid| {
            start_index
                .filter(|&idx| song_ids.get(idx).map(|s| s.trim()) == Some(tid))
                .or_else(|| song_ids.iter().position(|s| s.trim() == tid))
        })
        .or(start_index);

    if let Some(raw_anchor) = anchor_idx {
        let anchor = raw_anchor.min(song_ids.len() - 1);
        if push_if_missing(&song_ids[anchor]) {
            return result;
        }
        let max_offset = anchor.max(song_ids.len() - 1 - anchor);
        for offset in 1..=max_offset {
            if let Some(right) = anchor.checked_add(offset).filter(|&i| i < song_ids.len()) {
                if push_if_missing(&song_ids[right]) {
                    return result;
                }
            }
            if let Some(left) = anchor.checked_sub(offset) {
                if push_if_missing(&song_ids[left]) {
                    return result;
                }
            }
        }
    } else {
        for id in song_ids {
            if push_if_missing(id) {
                return result;
            }
        }
    }

    result
}

/// The songs as the other device tells about them, for those the library here does not have.
fn songs_of_snapshot(snap: &PlaybackSnapshotDto) -> HashMap<String, PlayerTrack> {
    let mut songs = HashMap::new();
    for item in &snap.queue_tracks {
        if !item.song_id.trim().is_empty() {
            let is_cur = snap.song_id.as_deref() == Some(item.song_id.as_str());
            songs.insert(
                item.song_id.clone(),
                connect_queue_item_to_player_track(
                    &item.song_id,
                    &item.title,
                    &item.artist,
                    &item.album,
                    item.cover_art_id.as_deref(),
                    item.duration_ms,
                    is_cur && snap.is_pending_discovery,
                    item.suffix.as_deref(),
                    item.content_type.as_deref(),
                ),
            );
        }
    }
    if let Some(sid) = snap.song_id.as_ref().filter(|sid| !sid.trim().is_empty()) {
        let moved = songs.entry(sid.clone()).or_insert_with(|| {
            connect_queue_item_to_player_track(
                sid,
                snap.title.as_deref().unwrap_or(""),
                snap.artist.as_deref().unwrap_or(""),
                snap.album.as_deref().unwrap_or(""),
                snap.cover_art_id.as_deref(),
                snap.duration_ms,
                snap.is_pending_discovery,
                snap.suffix.as_deref(),
                snap.content_type.as_deref(),
            )
        });
        moved.set_marks(snap.starred, snap.rating);
    }
    songs
}

/// Hydrates `song_ids` into `PlayerTrack`s from local SQLite first, then falls back to
/// `snapshot.queue_tracks` / snapshot track fields and finally OpenSubsonic `getSong` so
/// freshly acquired tracks from Web or Android never silently disappear when transferred or queued.
async fn hydrate_connect_tracks(
    studio: &mut DesktopStudio,
    core: &SoulbeetCore,
    song_ids: &[String],
    snapshot: Option<&PlaybackSnapshotDto>,
    start_index: Option<usize>,
    target_song_id: Option<&str>,
) -> (Vec<PlayerTrack>, usize) {
    if song_ids.is_empty() {
        return (Vec::new(), 0);
    }

    let cmd_gen = studio.connect_cmd_gen.peek().clone();
    let generation = cmd_gen.load(Ordering::SeqCst);
    let cached = load_cached_track_ids(core).await;
    let disc = load_pending_discovery_map(core).await;
    let rows = client_core::db::get_tracks_by_ids(core.pool(), song_ids)
        .await
        .unwrap_or_default();
    let local_by_id: HashMap<String, LocalTrack> =
        rows.into_iter().map(|t| (t.id.clone(), t)).collect();

    let snap_by_id = snapshot.map(songs_of_snapshot).unwrap_or_default();

    let remote_missing_ids = prioritize_remote_missing_song_ids(
        song_ids,
        |id| local_by_id.contains_key(id) || snap_by_id.contains_key(id),
        start_index,
        target_song_id,
        MAX_CONNECT_QUEUE_SONG_IDS,
    );

    let mut remote_by_id: HashMap<String, PlayerTrack> = HashMap::new();
    if !remote_missing_ids.is_empty() && !core.is_offline_only() {
        if let Some(creds) = resolve_navidrome_credentials_for_hydration(studio, core).await {
            let http = core.http_client();
            let cfg_snap = studio.config.peek().clone();
            let soulbeet_auth = Arc::new(tokio::sync::RwLock::new(cfg_snap.soulbeet_auth()));
            let subsonic = client_core::subsonic::SubsonicClient::with_session_auth(
                http,
                creds,
                soulbeet_auth,
                cfg_snap.soulbeet_base_url.as_deref(),
            );
            const MAX_REMOTE_HYDRATE_CONCURRENCY: usize = 6;
            const REMOTE_HYDRATE_TIMEOUT: Duration = Duration::from_secs(5);

            let mut pending = remote_missing_ids.into_iter();
            let mut join_set: tokio::task::JoinSet<(String, Option<PlayerTrack>)> =
                tokio::task::JoinSet::new();

            for _ in 0..MAX_REMOTE_HYDRATE_CONCURRENCY {
                let Some(sid) = pending.next() else {
                    break;
                };
                let subsonic_c = subsonic.clone();
                join_set.spawn(async move {
                    let fetched = tokio::time::timeout(
                        REMOTE_HYDRATE_TIMEOUT,
                        fetch_remote_subsonic_song(&subsonic_c, &sid),
                    )
                    .await
                    .ok()
                    .flatten();
                    (sid, fetched)
                });
            }

            while let Some(joined) = join_set.join_next().await {
                if cmd_gen.load(Ordering::SeqCst) != generation || core.is_offline_only() {
                    return (Vec::new(), 0);
                }
                if let Ok((sid, Some(mut track))) = joined {
                    if let Some(d) = disc.get(&track.id) {
                        track.is_discovery = true;
                        track.is_seasonal = d.is_seasonal();
                        track.discovery_track_id = Some(d.id.clone());
                        track.days_remaining = compute_discovery_days_remaining(d);
                    }
                    track.is_offline_cached = cached.contains(&track.id);
                    remote_by_id.insert(sid, track);
                }
                if let Some(sid) = pending.next() {
                    let subsonic_c = subsonic.clone();
                    join_set.spawn(async move {
                        let fetched = tokio::time::timeout(
                            REMOTE_HYDRATE_TIMEOUT,
                            fetch_remote_subsonic_song(&subsonic_c, &sid),
                        )
                        .await
                        .ok()
                        .flatten();
                        (sid, fetched)
                    });
                }
            }
        }
    }

    let mut had_unsynced = false;
    let queue_endless = snapshot
        .map(|snap| snap.queue_endless.as_slice())
        .unwrap_or_default();
    let (queue, cursor) = ui::assemble_connect_queue(
        song_ids,
        queue_endless,
        start_index.unwrap_or_default(),
        |id| {
            let id = id.trim();
            if let Some(local) = local_by_id.get(id) {
                return Some(local_track_to_player_track(local, &cached, &disc));
            }
            let mut track = snap_by_id.get(id).or_else(|| remote_by_id.get(id))?.clone();
            track.is_offline_cached = cached.contains(&track.id);
            had_unsynced = true;
            Some(track)
        },
    );

    if had_unsynced && !core.is_offline_only() && !studio.sync_status.peek().syncing {
        studio.sync_now(false);
    }

    let idx = target_song_id
        .filter(|sid| queue.get(cursor).is_none_or(|track| track.id != *sid))
        .and_then(|sid| queue.iter().position(|t| t.id == sid))
        .unwrap_or_else(|| cursor.min(queue.len().saturating_sub(1)));
    (queue, idx)
}

/// A selection or transport action on the local queue wins over a replacement
/// still resolving song IDs. Additive edits and player callbacks may run concurrently.
fn supersedes_connect_hydration(cmd: &PlayerCommand) -> bool {
    matches!(
        cmd,
        PlayerCommand::PlayTrack(_)
            | PlayerCommand::PlayQueue { .. }
            | PlayerCommand::PlayCollection { .. }
            | PlayerCommand::LoadQueue { .. }
            | PlayerCommand::SelectQueueIndex(_)
            | PlayerCommand::ClearQueue
            | PlayerCommand::TogglePlayPause
            | PlayerCommand::Next
            | PlayerCommand::Previous
            | PlayerCommand::Seek(_)
    )
}

fn dispatch_connect_edits(
    studio: &mut DesktopStudio,
    player: PlayerContext,
    edits: Vec<PlayerCommand>,
) {
    if edits.is_empty() {
        return;
    }
    if studio.controlled_device_id.peek().is_some() {
        studio.left_devices.write().clear();
        studio.exit_remote_control_mode(player, true);
    }
    for cmd in edits {
        let PlayerCommand::RemoveFromQueue(row) = cmd else {
            studio.apply_local_player_command(player, cmd);
            continue;
        };
        let here = studio.connect_queue_edits.peek().row_here(row, &player.state_signal().peek());
        if let Some(row) = here {
            player.remove_for_other(studio.connect_queue_edits, row);
        }
    }
}

fn finish_connect_load(studio: &mut DesktopStudio, player: PlayerContext, generation: u64) {
    let edits = studio
        .connect_queue_edits
        .write()
        .finish_load(generation, generation);
    dispatch_connect_edits(studio, player, edits);
}

/// A moved queue can lose all its songs while it is loaded.
fn will_play(was_playing: bool, player: PlayerContext) -> bool {
    was_playing && player.current_track().is_some()
}

/// Drains ready deferred Connect edits into a freshly hydrated local queue before
/// checkpointing, loading libmpv, checking Endless refill, or publishing snapshots.
fn apply_hydrated_connect_edits(
    edits_store: &mut ui::ConnectQueueEdits,
    mut player: PlayerContext,
    generation: u64,
) {
    let edits = edits_store.finish_load(generation, generation);
    if edits.is_empty() {
        return;
    }
    let mut pos = *player.position_signal().peek();
    let mut dur = *player.duration_signal().peek();
    {
        let mut st = player.state_signal();
        let mut w = st.write();
        for cmd in edits {
            let PlayerCommand::RemoveFromQueue(row) = cmd else {
                w.apply_local_command(&cmd, &mut pos, &mut dur);
                continue;
            };
            if let Some(row) = edits_store.row_here(row, &w) {
                let cut = w.cut(vec![row]);
                w.apply_local_command(&PlayerCommand::RemoveFromQueue(row), &mut pos, &mut dur);
                w.seal(cut).into_iter().for_each(|cut| edits_store.keep_cut(cut));
            }
        }
    }
    player.set_progress(pos, dur);
}

/// Another device decides what plays here, so what was still being prepared here is void.
fn note_connect_choice(player: PlayerContext, cmd: &ConnectCommandDto) {
    if matches!(
        cmd,
        ConnectCommandDto::Play
            | ConnectCommandDto::TogglePlay
            | ConnectCommandDto::Next
            | ConnectCommandDto::Previous
            | ConnectCommandDto::JumpToQueueIndex { .. }
            | ConnectCommandDto::LoadQueue { .. }
            | ConnectCommandDto::TransferPlayback { .. }
            | ConnectCommandDto::EnqueueNext { .. }
            | ConnectCommandDto::EnqueueLast { .. }
            | ConnectCommandDto::RemoveFromQueue { .. }
            | ConnectCommandDto::ReplaceUpcoming { .. }
    ) {
        player.music_chosen();
    }
}

fn apply_connect_command(
    mut studio: DesktopStudio,
    mut player: PlayerContext,
    core: Arc<SoulbeetCore>,
    my_connect_gen: u64,
    cmd: ConnectCommandDto,
) {
    // Handle Pause cleanly without ejecting the user from Remote Control Mode when the server
    // sends a pause-ack after Desktop transferred playback to another device.
    if matches!(cmd, ConnectCommandDto::Pause) {
        studio.connect_cmd_gen.peek().fetch_add(1, Ordering::SeqCst);
        if studio.controlled_device_id.peek().is_some() {
            studio.load_gen.peek().fetch_add(1, Ordering::SeqCst);
            studio.send_mpv(MpvCommand::Pause);
            let paused_saved_snap = {
                let mut saved_guard = studio.saved_local_player.write();
                if let Some(ref mut saved) = *saved_guard {
                    if saved.state.status.is_active() {
                        saved.state.status = PlaybackStatus::Paused;
                    }
                    Some(build_connect_snapshot_from_state(
                        &saved.state,
                        saved.position_secs,
                        saved.duration_secs,
                        Utc::now().timestamp_millis(),
                    ))
                } else {
                    None
                }
            };
            if let Ok(mut mc) = studio.media_controls.peek().lock() {
                mc.update_playback(&PlaybackStatus::Paused, 0.0);
            }
            if let Some(mut paused_snap) = paused_saved_snap {
                paused_snap.is_playing = false;
                if !core.is_offline_only() {
                    spawn(async move {
                        let _ = core.connect_update_state(paused_snap).await;
                    });
                }
            }
        } else if player.state_signal().peek().status.is_active() {
            player.music_chosen();
            studio.apply_local_player_command(player, PlayerCommand::TogglePlayPause);
        } else {
            player.stay_silent();
        }
        return;
    }
    if let ConnectCommandDto::TransferPlayback { snapshot, move_id, .. } = &cmd {
        let sent = core_snapshot_to_shared(snapshot);
        if !studio.device_moves.arrives(move_id.as_deref(), &sent) {
            return;
        }
    }
    note_connect_choice(player, &cmd);

    // Commands that require async SQLite/HTTP hydration are spawned out of `start_supervised_connect`'s
    // `tokio::select!` loop with a generation guard and mid-await Remote Control Mode check.
    // Crucially, `saved_local_player` and `remote_device_id` are NOT dropped until hydration
    // succeeds with non-empty tracks and passes the staleness/remote-mode guard.
    let Some(cmd) = studio.change_for_other(player, cmd) else {
        return;
    };
    let enqueue_next = matches!(&cmd, ConnectCommandDto::EnqueueNext { .. });
    match cmd {
        ConnectCommandDto::EnqueueNext { song_ids, .. }
        | ConnectCommandDto::EnqueueLast { song_ids } => {
            if song_ids.is_empty() {
                return;
            }
            let connect_gen_arc = studio.connect_gen.peek().clone();
            let cmd_gen_arc = studio.connect_cmd_gen.peek().clone();
            let my_cmd_gen = cmd_gen_arc.load(Ordering::SeqCst);
            let initial_controlled = studio.controlled_device_id.peek().clone();
            let ticket = studio.connect_queue_edits.write().reserve(my_cmd_gen);
            spawn(async move {
                let (tracks, _) =
                    hydrate_connect_tracks(&mut studio, &core, &song_ids, None, None, None).await;
                let stale = connect_gen_arc.load(Ordering::SeqCst) != my_connect_gen
                    || cmd_gen_arc.load(Ordering::SeqCst) != my_cmd_gen
                    || core.is_offline_only();
                let cur_controlled = studio.controlled_device_id.peek().clone();
                if stale || (cur_controlled.is_some() && cur_controlled != initial_controlled) {
                    return;
                }
                let edits = studio.connect_queue_edits.write().complete(
                    my_cmd_gen,
                    ticket,
                    enqueue_next,
                    tracks,
                );
                dispatch_connect_edits(&mut studio, player, edits);
            });
        }
        ConnectCommandDto::ReplaceUpcoming { song_ids } => {
            let connect_gen_arc = studio.connect_gen.peek().clone();
            let cmd_gen_arc = studio.connect_cmd_gen.peek().clone();
            let my_cmd_gen = cmd_gen_arc.fetch_add(1, Ordering::SeqCst) + 1;
            studio.connect_queue_edits.write().begin_load(my_cmd_gen);
            let initial_controlled = studio.controlled_device_id.peek().clone();
            spawn(async move {
                let (tracks, _) =
                    hydrate_connect_tracks(&mut studio, &core, &song_ids, None, None, None).await;
                let stale = connect_gen_arc.load(Ordering::SeqCst) != my_connect_gen
                    || cmd_gen_arc.load(Ordering::SeqCst) != my_cmd_gen
                    || core.is_offline_only();
                let cur_controlled = studio.controlled_device_id.peek().clone();
                if stale || (cur_controlled.is_some() && cur_controlled != initial_controlled) {
                    return;
                }
                if tracks.is_empty() {
                    finish_connect_load(&mut studio, player, my_cmd_gen);
                    return;
                }
                if cur_controlled.is_some() {
                    studio.left_devices.write().clear();
                    studio.exit_remote_control_mode(player, true);
                }
                studio.apply_local_player_command(player, PlayerCommand::ReplaceUpcoming { tracks });
                player.set_playback_source(None, None);
                finish_connect_load(&mut studio, player, my_cmd_gen);
            });
        }
        ConnectCommandDto::LoadQueue {
            song_ids,
            start_index,
            start_position_ms,
            autoplay,
        } => {
            let connect_gen_arc = studio.connect_gen.peek().clone();
            let cmd_gen_arc = studio.connect_cmd_gen.peek().clone();
            let my_cmd_gen = cmd_gen_arc.fetch_add(1, Ordering::SeqCst) + 1;
            studio.connect_queue_edits.write().begin_load(my_cmd_gen);
            let initial_controlled = studio.controlled_device_id.peek().clone();
            spawn(async move {
                let target_song_id = song_ids.get(start_index).cloned();
                let (queue, idx) = hydrate_connect_tracks(
                    &mut studio,
                    &core,
                    &song_ids,
                    None,
                    Some(start_index),
                    target_song_id.as_deref(),
                )
                .await;
                let stale = connect_gen_arc.load(Ordering::SeqCst) != my_connect_gen
                    || cmd_gen_arc.load(Ordering::SeqCst) != my_cmd_gen
                    || core.is_offline_only();
                let cur_controlled = studio.controlled_device_id.peek().clone();
                if stale || (cur_controlled.is_some() && cur_controlled != initial_controlled) {
                    return;
                }
                if queue.is_empty() {
                    finish_connect_load(&mut studio, player, my_cmd_gen);
                    return;
                }
                if cur_controlled.is_some() {
                    studio.left_devices.write().clear();
                    studio.exit_remote_control_mode(player, false);
                }
                let current = queue.get(idx).cloned();
                let start_pos = start_position_ms as f64 / 1000.0;
                let dur = current
                    .as_ref()
                    .and_then(|t| t.duration_secs)
                    .map(f64::from)
                    .unwrap_or(0.0);
                let next_status = if autoplay {
                    PlaybackStatus::Loading
                } else {
                    PlaybackStatus::Paused
                };
                {
                    let mut st = player.state_signal();
                    let mut w = st.write();
                    w.queue_generation = w.queue_generation.wrapping_add(1);
                    w.endless_loading = false;
                    w.hydrate_restored_session(queue, idx, next_status);
                }
                player.set_playback_source(None, None);
                studio.resume_on_endless_append.set(false);
                studio.endless_empty_key.set(None);
                studio.endless_retry_after.set(None);
                player.set_progress(start_pos, dur);
                apply_hydrated_connect_edits(
                    &mut studio.connect_queue_edits.write(),
                    player,
                    my_cmd_gen,
                );
                if let Some(track) = current {
                    studio.load_current_track_in_mpv(
                        player,
                        track,
                        !autoplay,
                        (start_pos > 0.0).then_some(start_pos),
                    );
                    studio.checkpoint_session(player, false);
                    if autoplay {
                        studio.maybe_trigger_endless_refill(player);
                    }
                }
                studio.push_mini_snapshot(player);
                // Avoid flashing `is_playing: false` while libmpv transitions from `Loading` to
                // `Playing` when `autoplay == true`; `MpvEvent::StateChanged(Playing)` publishes.
                if !autoplay {
                    studio.publish_connect_snapshot(player);
                }
            });
        }
        ConnectCommandDto::TransferPlayback { snapshot, move_id, .. } => {
            let connect_gen_arc = studio.connect_gen.peek().clone();
            let cmd_gen_arc = studio.connect_cmd_gen.peek().clone();
            let my_cmd_gen = cmd_gen_arc.fetch_add(1, Ordering::SeqCst) + 1;
            studio.connect_queue_edits.write().begin_move(
                my_cmd_gen,
                snapshot.queue_window_start,
                snapshot.queue_song_ids.clone(),
            );
            let initial_controlled = studio.controlled_device_id.peek().clone();
            spawn(async move {
                let source_ids: Vec<String> = if !snapshot.queue_song_ids.is_empty() {
                    snapshot.queue_song_ids.clone()
                } else if let Some(ref sid) = snapshot.song_id {
                    vec![sid.clone()]
                } else {
                    Vec::new()
                };
                let target_song_id = snapshot
                    .song_id
                    .clone()
                    .or_else(|| source_ids.get(snapshot.queue_index).cloned());
                let (mut queue, idx) = hydrate_connect_tracks(
                    &mut studio,
                    &core,
                    &source_ids,
                    Some(&snapshot),
                    Some(snapshot.queue_index),
                    target_song_id.as_deref(),
                )
                .await;
                let stale = connect_gen_arc.load(Ordering::SeqCst) != my_connect_gen
                    || cmd_gen_arc.load(Ordering::SeqCst) != my_cmd_gen
                    || core.is_offline_only();
                let cur_controlled = studio.controlled_device_id.peek().clone();
                if stale || (cur_controlled.is_some() && cur_controlled != initial_controlled) {
                    return;
                }
                if queue.is_empty() {
                    finish_connect_load(&mut studio, player, my_cmd_gen);
                    return;
                }
                if cur_controlled.is_some() {
                    studio.left_devices.write().clear();
                    studio.exit_remote_control_mode(player, false);
                }
                if snapshot.is_pending_discovery {
                    if let Some(cur) = queue.get_mut(idx) {
                        if snapshot.song_id.is_none()
                            || snapshot.song_id.as_deref() == Some(cur.id.as_str())
                        {
                            cur.is_discovery = true;
                        }
                    }
                }
                let current = queue.get(idx).cloned();
                let start_pos = core_snapshot_to_shared(&snapshot)
                    .starts_at_ms(move_id.as_deref(), Utc::now().timestamp_millis())
                    as f64
                    / 1000.0;
                let dur = if snapshot.duration_ms > 0 {
                    snapshot.duration_ms as f64 / 1000.0
                } else {
                    current
                        .as_ref()
                        .and_then(|t| t.duration_secs)
                        .map(f64::from)
                        .unwrap_or(0.0)
                };
                let target_vol = if snapshot.volume.is_finite() {
                    snapshot.volume.clamp(0.0, 1.0)
                } else {
                    player.volume()
                };
                let starts = snapshot.is_playing && !studio.device_moves.holds();
                let next_status = if starts {
                    PlaybackStatus::Loading
                } else {
                    PlaybackStatus::Paused
                };
                {
                    let mut st = player.state_signal();
                    let mut w = st.write();
                    w.volume = target_vol;
                    w.muted = snapshot.muted;
                    w.shuffle = snapshot.shuffle;
                    w.repeat = core_repeat_to_ui(snapshot.repeat_mode);
                    w.endless = snapshot.endless;
                    w.queue_generation = w.queue_generation.wrapping_add(1);
                    w.endless_loading = false;
                    w.hydrate_restored_session(queue, idx, next_status);
                }
                player.set_playback_source(None, None);
                studio.resume_on_endless_append.set(false);
                studio.endless_empty_key.set(None);
                studio.endless_retry_after.set(None);
                player.set_progress(start_pos, dur);
                apply_hydrated_connect_edits(
                    &mut studio.connect_queue_edits.write(),
                    player,
                    my_cmd_gen,
                );
                studio.send_mpv(MpvCommand::SetVolume(target_vol));
                studio.send_mpv(MpvCommand::SetMute(snapshot.muted));
                // The moved song may have been dropped while its queue was on the way.
                let moved = current.map(|track| track.id);
                if let Some(track) = player.current_track() {
                    let start_pos = *player.position_signal().peek();
                    let active_play = snapshot.active_play.filter(|_| moved.as_ref() == Some(&track.id));
                    studio.load_track(
                        player,
                        track,
                        !starts,
                        (start_pos > 0.0).then_some(start_pos),
                        true,
                        active_play,
                    );
                    studio.checkpoint_session(player, false);
                    if starts {
                        studio.maybe_trigger_endless_refill(player);
                    }
                } else {
                    studio.send_mpv(MpvCommand::Stop);
                }
                studio.push_mini_snapshot(player);
                // Avoid flashing `is_playing: false` while libmpv transitions from `Loading` to
                // `Playing` when `starts`; `MpvEvent::StateChanged(Playing)`
                // publishes once playback begins. Without a song nothing begins.
                if !will_play(starts, player) {
                    studio.publish_connect_snapshot(player);
                }
            });
        }
        other_sync_cmd => {
            if studio.controlled_device_id.peek().is_some() {
                studio.left_devices.write().clear();
                studio.exit_remote_control_mode(player, true);
            }
            match other_sync_cmd {
                ConnectCommandDto::Play => {
                    if player.state_signal().peek().status.needs_toggle(true) {
                        studio.apply_local_player_command(player, PlayerCommand::TogglePlayPause);
                    }
                }
                ConnectCommandDto::TogglePlay => {
                    studio.apply_local_player_command(player, PlayerCommand::TogglePlayPause);
                }
                ConnectCommandDto::Next => {
                    studio.apply_local_player_command(player, PlayerCommand::Next);
                }
                ConnectCommandDto::Previous => {
                    studio.apply_local_player_command(player, PlayerCommand::Previous);
                }
                ConnectCommandDto::Seek { position_ms } => {
                    studio.apply_local_player_command(
                        player,
                        PlayerCommand::Seek(position_ms as f64 / 1000.0),
                    );
                }
                ConnectCommandDto::SetVolume { volume } => {
                    studio.apply_local_player_command(player, PlayerCommand::SetVolume(volume));
                }
                ConnectCommandDto::SetMute { muted } => {
                    if player.state_signal().peek().muted != muted {
                        studio.apply_local_player_command(player, PlayerCommand::ToggleMute);
                    } else {
                        studio.send_mpv(MpvCommand::SetMute(muted));
                        studio.publish_connect_snapshot(player);
                    }
                }
                ConnectCommandDto::SetShuffle { enabled } => {
                    if player.state_signal().peek().shuffle != enabled {
                        studio.apply_local_player_command(player, PlayerCommand::ToggleShuffle);
                    } else {
                        studio.publish_connect_snapshot(player);
                    }
                }
                ConnectCommandDto::SetRepeat { mode } => {
                    let next_mode = core_repeat_to_ui(mode);
                    if player.state_signal().peek().repeat != next_mode {
                        player.state_signal().write().repeat = next_mode;
                        studio.schedule_gapless_prefetch(player);
                        studio.push_mini_snapshot(player);
                    }
                    studio.publish_connect_snapshot(player);
                }
                ConnectCommandDto::JumpToQueueIndex { index } => {
                    let queue_len = player.state_signal().peek().queue.len();
                    if queue_len > 0 {
                        let clamped = index.min(queue_len - 1);
                        studio.apply_local_player_command(
                            player,
                            PlayerCommand::SelectQueueIndex(clamped),
                        );
                    }
                }
                ConnectCommandDto::RemoveFromQueue { index, song_id } => {
                    let row = player.state_signal().peek().row_to_remove(index, song_id.as_deref());
                    if let Some(row) = row {
                        player.remove_for_other(studio.connect_queue_edits, row);
                    }
                }
                ConnectCommandDto::SetEndless { enabled } => {
                    studio.apply_local_player_command(player, PlayerCommand::SetEndless(enabled));
                }
                ConnectCommandDto::Pause
                | ConnectCommandDto::EnqueueNext { .. }
                | ConnectCommandDto::EnqueueLast { .. }
                | ConnectCommandDto::ReplaceUpcoming { .. }
                | ConnectCommandDto::LoadQueue { .. }
                | ConnectCommandDto::TransferPlayback { .. } => unreachable!(),
            }
        }
    }
}

// Resolve local pins immediately. A restored online session may precede the first background sync.
async fn resolve_desktop_source(
    core: &SoulbeetCore,
    id: &str,
) -> Result<PlaybackSource, CoreError> {
    let quality = AudioQualityProfile::LosslessFlac;
    match core.resolve_playback_source(id, &quality).await {
        Err(CoreError::NotConfigured(_)) if !core.is_offline_only() => {
            core.fetch_bootstrap().await?;
            core.resolve_playback_source(id, &quality).await
        }
        resolved => resolved,
    }
}

fn playback_source_to_mpv(core: &Arc<SoulbeetCore>, source: PlaybackSource) -> MpvPlaybackSource {
    match source {
        PlaybackSource::LocalFile { path, .. } => MpvPlaybackSource::LocalFile { path },
        PlaybackSource::RemoteStream { url, headers, .. } => {
            MpvPlaybackSource::remote(core, url, !headers.is_empty())
        }
    }
}

/// What the studio knows, apart from the window it is in and its audio engine.
fn use_studio(
    initial_config: DesktopConfig,
    media_controls: Signal<Arc<Mutex<MediaControlsBridge>>>,
    mini_action_tx: Signal<mpsc::UnboundedSender<MiniPlayerAction>>,
    player_state: Signal<PlayerState>,
) -> DesktopStudio {
    let config = use_signal(move || initial_config);
    let server = use_desktop_server(config);
    let bootstrap = use_signal(|| None::<ClientBootstrap>);
    let core = use_signal(|| None::<Arc<SoulbeetCore>>);
    let account_tasks = use_signal(AccountTasks::default);
    let local_files_failed = use_signal(|| false);
    let first_songs_link = use_signal(String::new);
    let http_client = use_signal(build_desktop_http_client);
    let active_section = use_signal(|| StudioNavSection::Home);
    let requested_library_tab = use_signal(|| None::<LibrarySection>);
    let selected_playlist_id = use_signal(|| None::<String>);
    let selected_album_id = use_signal(|| None::<String>);
    let selected_artist_id = use_signal(|| None::<String>);
    let collections = collections::use_collections();
    let share_modal = use_signal(|| None::<ShareModalTarget>);
    let inbox = share_inbox::use_desktop_share_inbox(core);
    let share_submitting = use_signal(|| false);
    let playlist_mutating = use_signal(|| false);
    let search_seed_query = use_signal(String::new);
    let active_drawer = use_signal(|| None::<DrawerTab>);
    let inspected_track = use_signal(|| None::<PlayerTrack>);
    let cmdk_open = use_signal(|| false);
    let devices_open = use_signal(|| false);
    let mini_player_open = use_signal(|| false);
    let mini_window = use_signal(|| None::<DesktopContext>);
    let mini_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let telemetry = use_signal(|| None::<AudioTelemetry>);
    let sync_status = use_signal(SyncUiStatus::default);
    let cache_stats = use_signal(|| None::<CacheStats>);
    let storage_save = use_signal(|| StorageSave::Idle);
    let playlists = use_signal(Vec::<DesktopPlaylist>::new);
    let contextual_mixes = use_signal(Vec::<ContextualMixSummary>::new);
    let discovery_progress = use_signal(|| None::<DiscoveryProgress>);
    let pending_drops = ui::use_pending_drops();
    let removal_file = use_signal(|| RemovalFile::beside(&DesktopConfig::config_file_path()));
    let taken_out = use_signal(HashMap::new);
    let telling = use_signal(Default::default);
    let undo = ui::use_undo_host();
    let one_star = one_star::use_one_star(core, undo);
    let decisions = ui::use_decisions_provider();
    let discovery_generating = use_signal(|| false);
    let discovery_progress_label = use_signal(|| None::<String>);
    let discovery_progress_pct = use_signal(|| None::<u8>);
    let discovery_refresh_error = use_signal(|| None::<String>);
    let discovery_poll_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let acquiring_tracks = use_signal(HashMap::<String, AcquireStageBadge>::new);
    let active_acquire_requests = use_signal(HashMap::<String, ActiveAcquireRequest>::new);
    let refused_acquires = use_signal(HashMap::<String, RefusedAcquire>::new);
    let pending_acquire_events = use_signal(PendingAcquireEventBuffer::default);
    let acquire_session = use_signal(|| 0);
    let acquired_tracks = use_signal(HashMap::<String, PlayerTrack>::new);
    let acquire_choices = use_signal(HashMap::new);
    let downloads_only = use_signal(HashSet::new);
    let auto_downloads = use_signal(Vec::<AutoDownloadEvent>::new);
    let albums_asked = use_signal(|| 0);
    let transfers_snapshot = use_signal(TransferSnapshot::default);
    let transfers_refused = use_signal(|| false);
    let connect_devices = use_signal(Vec::<ConnectDevice>::new);
    let connect_status = use_signal(|| ui::ConnectHubStatus::Connecting);
    let controlled_device_id = use_signal(|| None::<String>);
    let saved_local_player = use_signal(|| None::<SavedLocalPlayerState>);
    let remote_queue_offset = use_signal(|| 0usize);
    let told_curation = use_signal(ToldCuration::default);
    let known_picks = use_signal(HashMap::new);
    let left_devices = use_signal(ui::LeftDevices::default);
    let last_seen_device = use_signal(|| None::<ConnectDevice>);
    let taken_music = ui::use_taken_music(player_state);
    let guard_modal_track = use_signal(|| None::<PlayerTrack>);
    let guard_modal_found = use_signal(|| None::<DeleteGuardPreview>);
    let guard_preview = use_signal(|| None::<DeleteGuardPreview>);
    let guard_loading = use_signal(|| false);
    let notices = ui::use_notices();
    let kept_imports = ui::use_kept_imports();
    let library_revision = use_signal(|| 0u64);
    let heart_bumps = use_signal(|| 0u64);
    let pressed_hearts = use_signal(hearts::PressedHearts::default);
    let refreshing_favorites = use_signal(|| false);
    let mpv_cmd_tx = use_signal(|| None::<mpsc::Sender<MpvCommand>>);
    let mpv_error = use_signal(|| None::<String>);
    let load_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let prefetch_cancel = use_signal(|| Arc::new(AtomicBool::new(false)));
    let seek_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let session_writes = use_signal(|| Arc::new(SessionWrites::default()));
    let pending_session = use_signal(|| None);
    let pin_downloads = use_signal(|| Arc::new(PinDownloads::default()));
    let connect_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let connect_cmd_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let connect_queue_edits = use_signal(ui::ConnectQueueEdits::default);
    let device_moves = ui::use_device_moves();
    let offline = offline_mode::use_offline_mode();
    let transfers_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let transfers_supervisor_running = use_signal(|| Arc::new(AtomicBool::new(false)));
    let volume_debounce_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let endless_in_flight = use_signal(|| false);
    let endless_retry_after = use_signal(|| None::<Instant>);
    let endless_empty_key = use_signal(|| None::<(u64, String, EndlessFeel)>);
    let resume_on_endless_append = use_signal(|| false);
    let endless_sync = use_signal(|| EndlessSync::Loading);
    let endless_settings_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let radio_req_gen = use_signal(|| Arc::new(AtomicU64::new(0)));
    let activity_tab = use_signal(ActivityTab::default);
    let discover_panel = use_signal(|| ui::DiscoverSubPanel::ForYou);
    let vibe_initial_filter = use_signal(|| None::<shared::vibe::VibeFilter>);
    let vibe_editing_mix =
        use_signal(|| None::<shared::recommendation::ContextualMixDefinition>);
    let inspector_sound_profile = use_signal(|| None::<shared::vibe::TrackSoundProfile>);
    let inspector_sound_profile_song_id = use_signal(|| None::<String>);
    let inspector_sound_profile_loading = use_signal(|| false);
    let inspector_sound_profile_error = use_signal(|| None::<String>);
    let inspector_sound_profile_offline = use_signal(|| false);
    let sound_profile_req_id = use_signal(|| Arc::new(AtomicU64::new(0)));

    let locale_ctx = ui::try_use_locale_context();
    let initial_active_locale = locale_ctx
        .map(|ctx| *ctx.locale.peek())
        .unwrap_or_else(|| {
            ui::LocaleContext::resolve_effective(
                config.peek().locale_preference(),
                ui::detect_system_locale(),
            )
        });
    let (mini_snap_tx_raw, _) = use_hook(|| {
        watch::channel(MiniPlayerSnapshot {
            locale: initial_active_locale,
            ..Default::default()
        })
    });
    let mini_snapshot_tx = use_signal(move || Arc::new(mini_snap_tx_raw));

    let scrobbler = use_signal(ScrobbleTracker::default);
    let live_source_gen = use_signal(|| None);
    let automatic_attempts = use_signal(ui::AutomaticAttempts::default);
    let discovery_history = use_signal(|| None);
    let library_preferences_revision = use_signal(|| 0u64);
    let history_saving = use_signal(|| false);
    let history_loaded = use_signal(|| false);
    let history_fetch_failed = use_signal(|| false);
    let history_drain_id = use_signal(|| 0u64);
    let preview_can_count = use_signal(|| None);

    let studio = DesktopStudio {
        config,
        server,
        bootstrap,
        core,
        account_tasks,
        local_files_failed,
        first_songs_link,
        http_client,
        active_section,
        activity_tab,
        requested_library_tab,
        discover_panel,
        vibe_initial_filter,
        vibe_editing_mix,
        selected_playlist_id,
        selected_album_id,
        selected_artist_id,
        collections,
        share_modal,
        inbox,
        share_submitting,
        playlist_mutating,
        search_seed_query,
        active_drawer,
        inspected_track,
        cmdk_open,
        devices_open,
        mini_player_open,
        mini_window,
        mini_gen,
        telemetry,
        sync_status,
        cache_stats,
        storage_save,
        playlists,
        contextual_mixes,
        discovery_progress,
        pending_drops,
        removal_file,
        taken_out,
        telling,
        undo,
        one_star,
        decisions,
        discovery_generating,
        discovery_progress_label,
        discovery_progress_pct,
        discovery_refresh_error,
        discovery_poll_gen,
        acquiring_tracks,
        active_acquire_requests,
        refused_acquires,
        pending_acquire_events,
        acquire_session,
        acquired_tracks,
        acquire_choices,
        no_sure_source: use_signal(|| None),
        downloads_only,
        auto_downloads,
        albums_asked,
        transfers_snapshot,
        transfers_refused,
        connect_devices,
        connect_status,
        controlled_device_id,
        saved_local_player,
        remote_queue_offset,
        told_curation,
        known_picks,
        left_devices,
        last_seen_device,
        taken_music,
        guard_modal_track,
        guard_modal_found,
        guard_preview,
        guard_loading,
        inspector_sound_profile,
        inspector_sound_profile_song_id,
        inspector_sound_profile_loading,
        inspector_sound_profile_error,
        inspector_sound_profile_offline,
        sound_profile_req_id,
        notices,
        kept_imports,
        library_revision,
        heart_bumps,
        pressed_hearts,
        refreshing_favorites,
        mpv_cmd_tx,
        mpv_error,
        load_gen,
        prefetch_cancel,
        seek_gen,
        session_writes,
        pending_session,
        pin_downloads,
        connect_gen,
        connect_cmd_gen,
        connect_queue_edits,
        device_moves,
        offline,
        transfers_gen,
        transfers_supervisor_running,
        volume_debounce_gen,
        endless_in_flight,
        endless_retry_after,
        endless_empty_key,
        resume_on_endless_append,
        endless_settings_gen,
        endless_sync,
        radio_req_gen,
        mini_snapshot_tx,
        mini_action_tx,
        media_controls,
        scrobbler,
        live_source_gen,
        automatic_attempts,
        discovery_history,
        library_preferences_revision,
        history_saving,
        history_loaded,
        history_fetch_failed,
        history_drain_id,
        preview_can_count,
        locale_ctx,
    };
    use_resource(move || {
        let _ = library_revision();
        studio.look_up_picks(core.read().clone())
    });
    studio
}

/// Top-level Dioxus provider that owns the `libmpv` worker, `souvlaki` MPRIS2/SMTC bridge,
/// `PlayerContext`, Mini-Player watch/action channels, and in-process `SoulbeetCore`.
#[component]
pub fn DesktopStudioProvider(children: Element) -> Element {
    let initial_config = use_hook(DesktopConfig::load_from_disk);
    let initial_offline = initial_config.offline_only;
    let initial_volume = initial_config.volume;
    let initial_replaygain = initial_config.replaygain;
    let initial_endless = initial_config.endless_enabled;
    let initial_endless_feel = initial_config.endless_feel;

    let mut player_state = use_signal(move || {
        let mut st = PlayerState::default();
        st.volume = initial_volume;
        st.offline_only = initial_offline;
        st.endless = initial_endless;
        st.endless_feel = initial_endless_feel;
        st
    });
    let position_secs = use_signal(|| 0.0f64);
    let duration_secs = use_signal(|| 0.0f64);
    let offline_only = ui::use_offline_only_memo(player_state);

    let mini_action_pair = use_hook(|| {
        let (tx, rx) = mpsc::unbounded_channel::<MiniPlayerAction>();
        (tx, Arc::new(Mutex::new(Some(rx))))
    });
    let mini_action_tx = use_signal({
        let tx = mini_action_pair.0.clone();
        move || tx
    });
    let mini_action_rx_slot = mini_action_pair.1.clone();

    let os_media_pair = use_hook(|| {
        let (tx, rx) = mpsc::unbounded_channel::<MediaKeyAction>();
        let hwnd = extract_windows_hwnd(&dioxus_desktop::window());
        let bridge = MediaControlsBridge::init(hwnd, tx);
        (Arc::new(Mutex::new(bridge)), Arc::new(Mutex::new(Some(rx))))
    });
    let media_controls = use_signal({
        let mc = os_media_pair.0.clone();
        move || mc
    });
    let os_media_rx_slot = os_media_pair.1.clone();
    let studio = use_studio(initial_config, media_controls, mini_action_tx, player_state);
    let DesktopStudio {
        config,
        core,
        mpv_cmd_tx,
        mpv_error,
        controlled_device_id,
        notices,
        locale_ctx,
        ..
    } = studio;

    // Reset LC_NUMERIC=C right after GTK3 initializes the window and before libmpv starts!
    let mpv_events_slot = use_hook(|| {
        ensure_c_numeric_locale();
        match MpvEngine::new(initial_replaygain, initial_volume) {
            Ok(mut engine) => {
                let cmd_tx = engine.command_sender();
                let events = engine.take_events();
                (
                    Arc::new(Mutex::new(Some(engine))),
                    Some(cmd_tx),
                    Arc::new(Mutex::new(events)),
                    None::<String>,
                )
            }
            Err(err) => {
                tracing::error!("Failed to initialize native libmpv: {err}");
                (
                    Arc::new(Mutex::new(None)),
                    None,
                    Arc::new(Mutex::new(None)),
                    Some(err),
                )
            }
        }
    });
    let _mpv_guard = mpv_events_slot.0.clone();

    // Seed mpv command sender & error once
    use_hook({
        let mut mpv_cmd_tx = mpv_cmd_tx;
        let mut mpv_error = mpv_error;
        let tx = mpv_events_slot.1.clone();
        let err = mpv_events_slot.3.clone();
        move || {
            mpv_cmd_tx.set(tx);
            mpv_error.set(err);
        }
    });

    // Register local `/cover-art/{id}` asset handler for zero-network offline artwork
    use_cover_art_asset_handler(move || core.peek().clone());
    crate::catalog_covers::use_catalog_covers(studio);

    use_context_provider(|| studio);
    use_context_provider(|| studio.member_remote());

    let noop = use_callback(|_: PlayerCommand| {});
    let on_command = use_callback(move |cmd: PlayerCommand| {
        let mut st = studio;
        let player = PlayerContext::new(
            player_state,
            position_secs,
            duration_secs,
            offline_only,
            noop,
        );
        st.handle_player_command(player, cmd);
    });

    let player_ctx = PlayerContext::new(
        player_state,
        position_secs,
        duration_secs,
        offline_only,
        on_command,
    )
    .with_queue_notices(notices, controlled_device_id);
    let clips = crate::clips::use_clips(studio, player_ctx);
    ui::use_queue_undo_host(player_ctx, studio.undo);
    use_effect(move || {
        let _ = offline_only();
        if core.read().is_some() {
            studio.one_star.check();
        }
    });

    // The desktop event loop exits with the last window. Drain the final SQLite
    // write here, including when Clear or a paused seek immediately preceded Close.
    use_drop(move || {
        let mut st = studio;
        let (leaving, ending) = (st.undo.leave(), st.account_tasks.peek().ending());
        finish_before_exit(async {
            tokio::join!(leaving, ending);
        });
        st.close_mini_player();
        st.finish_session(player_ctx);
    });

    dioxus_desktop::use_wry_event_handler(move |event, _| {
        use dioxus_desktop::tao::event::{Event, WindowEvent};
        if matches!(event, Event::WindowEvent { event: WindowEvent::Focused(true), .. }) {
            studio.check_link(player_ctx);
        }
    });

    // AppKit termination via the Dock or logout emits LoopDestroyed without dropping the window.
    #[cfg(target_os = "macos")]
    dioxus_desktop::use_wry_event_handler(move |event, _| {
        if matches!(event, dioxus_desktop::tao::event::Event::LoopDestroyed) {
            let (leaving, ending) = (studio.undo.leave(), studio.account_tasks.peek().ending());
            finish_before_exit(async {
                tokio::join!(leaving, ending);
            });
            studio.finish_session(player_ctx);
        }
    });

    // 1. Auto-initialize SoulbeetCore if already configured on disk
    use_hook(move || {
        let cfg = config.peek().clone();
        if cfg.is_configured() {
            let mut st = studio;
            st.connect_with_config(cfg, None, player_ctx);
        }
    });

    // 1b. Keep embedded SoulbeetCore active locale & floating Mini-Player synced on locale changes.
    use_effect(move || {
        let Some(ctx) = locale_ctx else {
            return;
        };
        let active = (ctx.locale)();
        if let Some(c) = core.read().clone() {
            c.set_active_locale(active.bcp47().to_string());
        }
        studio.push_mini_snapshot(player_ctx);
    });

    use_effect(move || {
        let _ = (studio.library_revision)();
        studio.resolve_play_origin(player_ctx);
        studio.look_up_untold(player_ctx);
    });

    use_effect(move || {
        let mut studio = studio;
        studio.server_may_be_connected(player_ctx);
    });

    use_effect(move || {
        let _ = (studio.preview_can_count)();
        studio.push_mini_snapshot(player_ctx);
    });

    // A move of the music to another device changes the second line of the mini player.
    use_effect(move || {
        let _ = studio.device_moves.open();
        studio.push_mini_snapshot(player_ctx);
    });

    // A Drop, its Undo and its end change the cover of the mini player.
    use_effect(move || {
        let _ = (studio.undo.latest(), studio.pending_drops.read());
        studio.push_mini_snapshot(player_ctx);
    });

    // 2. Pump `MpvEvent` stream into `PlayerContext`, Telemetry, Scrobbler, MPRIS2, and Mini-Player
    let mpv_rx_slot = mpv_events_slot.2.clone();
    use_future(move || {
        let rx_slot = mpv_rx_slot.clone();
        let mut st = studio;
        let mut p_ctx = player_ctx;
        async move {
            let Some(mut rx) = rx_slot.lock().ok().and_then(|mut g| g.take()) else {
                return;
            };
            let mut last_checkpoint = Instant::now();
            while let Some(ev) = rx.recv().await {
                let in_remote_mode = st.controlled_device_id.peek().is_some();
                match ev {
                    MpvEvent::Progress {
                        load_gen,
                        position_secs: pos,
                        duration_secs: dur,
                    } => {
                        // The place where a song failed is where Retry starts it again.
                        if !st.is_live(load_gen) {
                            continue;
                        }
                        if in_remote_mode {
                            if let Some(ref mut saved) = *st.saved_local_player.write() {
                                saved.position_secs = pos;
                                saved.duration_secs = dur;
                            }
                            continue;
                        }
                        p_ctx.set_progress(pos, dur);
                        let is_playing = player_state.peek().status.is_playing();
                        st.playback_progress(p_ctx, is_playing, dur);
                        if is_playing && last_checkpoint.elapsed() >= Duration::from_secs(10) {
                            st.checkpoint_session(p_ctx, false);
                            last_checkpoint = Instant::now();
                        }
                        st.push_mini_snapshot(p_ctx);
                    }
                    MpvEvent::Telemetry(t) => {
                        if st.telemetry.peek().as_ref() != Some(&t) {
                            st.telemetry.set(Some(t.clone()));
                        }
                        if in_remote_mode {
                            let next_badge = st
                                .saved_local_player
                                .peek()
                                .as_ref()
                                .and_then(|saved| saved.state.current_track.as_ref())
                                .and_then(|cur| {
                                    resolve_telemetry_codec_badge(cur.codec_badge.as_deref(), &t)
                                });
                            if let Some(b) = next_badge {
                                if let Some(ref mut saved) = *st.saved_local_player.write() {
                                    if let Some(ref mut cur) = saved.state.current_track {
                                        cur.codec_badge = Some(b);
                                    }
                                }
                            }
                        } else if apply_telemetry_codec_badge(&mut player_state, &t) {
                            st.push_mini_snapshot(p_ctx);
                        }
                    }
                    report => st.mpv_reported(p_ctx, report),
                }
            }
        }
    });

    // 3. Pump OS media key events (`souvlaki` MPRIS2 / SMTC)
    use_future(move || {
        let rx_slot = os_media_rx_slot.clone();
        let mut st = studio;
        let p_ctx = player_ctx;
        async move {
            let Some(mut rx) = rx_slot.lock().ok().and_then(|mut g| g.take()) else {
                return;
            };
            while let Some(action) = rx.recv().await {
                match action {
                    MediaKeyAction::Play | MediaKeyAction::Pause | MediaKeyAction::Toggle => {
                        if recovery::media_key_toggles(&action, &player_state.peek().status) {
                            p_ctx.dispatch(PlayerCommand::TogglePlayPause);
                        } else {
                            // Pause while the music waits for a clip.
                            clips.cut();
                        }
                    }
                    MediaKeyAction::Other(OsMediaCommand::Player(cmd)) => {
                        p_ctx.dispatch(*cmd);
                    }
                    MediaKeyAction::Other(OsMediaCommand::SetShuffle(target)) => {
                        if player_state.peek().shuffle != target {
                            p_ctx.dispatch(PlayerCommand::ToggleShuffle);
                        }
                    }
                    MediaKeyAction::Other(OsMediaCommand::SeekRelative(delta)) => {
                        let cur = *position_secs.peek();
                        p_ctx.dispatch(PlayerCommand::Seek((cur + delta).max(0.0)));
                    }
                    MediaKeyAction::Other(OsMediaCommand::Stop) => {
                        p_ctx.dispatch(PlayerCommand::ClearQueue);
                    }
                    MediaKeyAction::Other(OsMediaCommand::RaiseWindow) => {
                        dioxus_desktop::window().set_focus();
                    }
                    MediaKeyAction::Other(OsMediaCommand::Quit) => st.quit(),
                }
            }
        }
    });

    // 4. Pump floating Mini-Player window actions back into Studio controller
    use_future(move || {
        let rx_slot = mini_action_rx_slot.clone();
        let mut st = studio;
        let p_ctx = player_ctx;
        async move {
            let Some(mut rx) = rx_slot.lock().ok().and_then(|mut g| g.take()) else {
                return;
            };
            while let Some(action) = rx.recv().await {
                match action {
                    MiniPlayerAction::TogglePlayPause => {
                        p_ctx.dispatch(PlayerCommand::TogglePlayPause);
                    }
                    MiniPlayerAction::Recover(action) => {
                        p_ctx.recover_playback(action);
                        if action == ui::FailureAction::OpenSettings {
                            st.active_section.set(StudioNavSection::Settings);
                            st.close_mini_player();
                            dioxus_desktop::window().set_focus();
                        }
                    }
                    MiniPlayerAction::Next => {
                        p_ctx.dispatch(PlayerCommand::Next);
                    }
                    MiniPlayerAction::Previous => {
                        p_ctx.dispatch(PlayerCommand::Previous);
                    }
                    MiniPlayerAction::Seek(pos) => {
                        p_ctx.dispatch(PlayerCommand::Seek(pos));
                    }
                    MiniPlayerAction::Decide(track, decision) => {
                        st.decide(p_ctx, *track, decision);
                    }
                    MiniPlayerAction::Undo(key) => {
                        st.undo.undo(&key);
                    }
                    MiniPlayerAction::RestoreStudio => {
                        st.close_mini_player();
                        dioxus_desktop::window().set_focus();
                    }
                    MiniPlayerAction::ShowDevices => {
                        st.devices_open.set(true);
                        st.close_mini_player();
                        dioxus_desktop::window().set_focus();
                    }
                    MiniPlayerAction::Closed(closed_gen) => {
                        if st.mini_gen.peek().load(Ordering::SeqCst) == closed_gen {
                            st.mini_window.set(None);
                            st.mini_player_open.set(false);
                        }
                    }
                }
            }
        }
    });

    // 5. Periodic 5-second Connect snapshot publisher while local playback is actively playing
    use_future(move || {
        let st = studio;
        let p_ctx = player_ctx;
        async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if st.controlled_device_id.peek().is_some() {
                    continue;
                }
                if !st.sync_status.peek().connect_online {
                    continue;
                }
                if !player_state.peek().status.is_under_way() {
                    continue;
                }
                st.publish_connect_snapshot(p_ctx);
            }
        }
    });

    // 6. Lightweight 250ms remote position interpolation tick while controlling a playing remote device
    use_future(move || {
        let st = studio;
        let mut p_ctx = player_ctx;
        async move {
            let mut interval = tokio::time::interval(Duration::from_millis(250));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let Some(target_id) = st.controlled_device_id.peek().clone() else {
                    continue;
                };
                let maybe_snap = st
                    .connect_devices
                    .peek()
                    .iter()
                    .find(|d| d.device_id == target_id)
                    .and_then(|d| d.snapshot.clone());
                let Some(snap) = maybe_snap else {
                    continue;
                };
                if !snap.is_playing {
                    continue;
                }
                let now_ms = Utc::now().timestamp_millis();
                let pos_secs = snap.interpolated_position_ms(now_ms) as f64 / 1000.0;
                let dur_secs = if snap.duration_ms > 0 {
                    snap.duration_ms as f64 / 1000.0
                } else {
                    *duration_secs.peek()
                };
                p_ctx.set_progress(pos_secs, dur_secs);
                st.push_mini_snapshot(p_ctx);
            }
        }
    });

    let list_freshness = use_memo(move || studio.list_freshness(player_ctx));
    let ask_for_list = use_callback(move |()| -> ui::Attempt {
        let core = studio.core.peek().clone();
        Box::pin(async move {
            if let Some(core) = core {
                core.retry_transfers_now().await;
            }
        })
    });
    ui::use_transfers_link_provider(list_freshness.into(), ask_for_list);

    // Publish the configured player, including the listener's queue feedback.
    use_context_provider(|| player_ctx);
    ui::use_queue_after_preview(player_ctx, move || {
        let generation = studio.connect_cmd_gen.peek().load(Ordering::SeqCst);
        !player_ctx.offline_only() && studio.connect_queue_edits.read().is_loading(generation)
    });
    rsx! { {children} }
}

/// Stable key for tracking per-row Acquire & Play state on Desktop remote catalog results.
/// Prefers non-empty recording MBID, then non-empty provider track ID (e.g. `deezer:track:...`),
/// then Unicode-lowercased `artist::title::album` so distinct tracks never collide.
pub fn remote_acquire_key(
    mbid: Option<&str>,
    track_id: Option<&str>,
    artist: &str,
    title: &str,
    album: Option<&str>,
) -> String {
    if let Some(m) = mbid.map(str::trim).filter(|m| !m.is_empty()) {
        return format!("mbid:{}", m.to_ascii_lowercase());
    }
    if let Some(id) = track_id.map(str::trim).filter(|id| !id.is_empty()) {
        return format!("id:{}", id.to_lowercase());
    }
    format!(
        "{}::{}::{}",
        artist.trim().to_lowercase(),
        title.trim().to_lowercase(),
        album.unwrap_or_default().trim().to_lowercase()
    )
}

/// Convenience wrapper computing [`remote_acquire_key`] from a [`RemoteCatalogTrack`].
pub fn remote_track_acquire_key(remote: &RemoteCatalogTrack) -> String {
    remote_acquire_key(
        Some(&remote.mbid),
        Some(&remote.id),
        &remote.artist,
        &remote.title,
        Some(&remote.album),
    )
}

/// Matches a newly imported local track against the requested remote track using canonical
/// Unicode/accent/edition normalization so accents, smart quotes, and `(Remastered)` tags match.
pub fn acquired_track_matches(
    local_artist: &str,
    local_title: &str,
    remote_artist: &str,
    remote_title: &str,
) -> bool {
    shared::search_norm::track_dedup_key(local_artist, local_title)
        == shared::search_norm::track_dedup_key(remote_artist, remote_title)
}

#[cfg(test)]
mod studio_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_refused_download_request_is_told_in_plain_words() {
        use shared::transfers::TransferRefusal;
        let t = ui::Translator(ui::Locale::En);
        let refused = |reason| CoreError::TransferRefused {
            reason,
            gone: false,
        };
        let http = |status| CoreError::ServerHttp {
            status,
            body: "raw words of a server".into(),
        };
        for (error, said) in [
            (
                refused(TransferRefusal::MovedOn),
                t.downloads_refused_moved_on(),
            ),
            (
                refused(TransferRefusal::FilesGone),
                t.downloads_refused_files_gone(),
            ),
            (
                refused(TransferRefusal::LinkUnusable),
                t.downloads_refused_link(),
            ),
            (refused(TransferRefusal::Other), t.errors_try_again()),
            (http(401), t.errors_session_expired()),
            (http(403), t.errors_try_again()),
            (http(500), t.errors_try_again()),
            (
                CoreError::Offline("no route to host".into()),
                t.errors_server_unreachable(),
            ),
        ] {
            assert_eq!(refusal_reason(t, &error), said, "{error}");
        }
    }

    pub(super) fn catalog_song(title: &str) -> RemoteCatalogTrack {
        RemoteCatalogTrack {
            id: title.into(),
            mbid: String::new(),
            release_mbid: None,
            title: title.into(),
            artist: "Mira Vale".into(),
            artist_id: None,
            album: "Harbor".into(),
            album_id: None,
            duration_secs: 214,
            year: None,
            cover_url: None,
            variant_label: None,
            provider: "deezer".into(),
            key: None,
            disc: None,
            position: None,
            release_group_mbid: None,
        }
    }

    #[test]
    fn a_song_the_server_did_not_start_has_a_row_with_the_reason_and_its_words() {
        let t = ui::Translator(ui::Locale::De);
        let body = serde_json::json!({
            "message": "error running server function: No download backend is set up",
            "code": 409,
            "data": { "ServerError": {
                "message": "No download backend is set up", "code": 409,
                "details": {
                    "code": "backend_not_configured", "stage": "source_search",
                    "message": "No download backend is set up", "retry": "needs_user",
                },
            }},
        });
        let answers = [(409, body.to_string()), (401, String::new())];
        let refused: HashMap<String, RefusedAcquire> = (["Low Water", "Amber"].iter().zip(answers))
            .map(|(title, (status, body))| {
                let refusal = acquire_refusal(&answered_error(status, &body), t);
                let remote = catalog_song(title);
                (
                    title.to_string(),
                    RefusedAcquire {
                        remote,
                        refusal,
                        is_asked: false,
                        jobs: vec![],
                    },
                )
            })
            .collect();
        let rows = acquire_rows(&refused, vec![], &HashMap::new(), &[]);
        let titles: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(titles, ["Amber", "Low Water"]);
        let failed = |reason: &str, told: Option<&str>| AcquireStage::Failed {
            reason: reason.into(),
            told: told.map(String::from),
            can_pick_source: false,
        };
        assert_eq!(rows[0].stage, failed(t.errors_session_expired(), None));
        let told = Some("No download backend is set up");
        assert_eq!(
            rows[1].stage,
            failed(t.errors_code_backend_not_configured(), told)
        );
    }

    /// "Low Water" was refused before and has a row for it.
    pub(super) fn asked_songs(dom: &VirtualDom) -> AskedSongs {
        dom.in_scope(ScopeId::APP, || {
            let songs = AskedSongs {
                badges: Signal::new(HashMap::new()),
                refused: Signal::new(HashMap::new()),
                active: Signal::new(HashMap::new()),
                early: Signal::new(PendingAcquireEventBuffer::default()),
                session: Signal::new(0),
            };
            songs.refuse("low".into(), catalog_song("Low Water"), untold("No backend"), vec![]);
            songs
        })
    }

    fn untold(reason: &str) -> AcquireRefusal {
        AcquireRefusal {
            reason: reason.into(),
            failure: None,
        }
    }

    fn started() -> AcquireAndPlayResponse {
        AcquireAndPlayResponse {
            request_id: "r1".into(),
            status: AcquireAndPlayInitialStatus::Started {
                batch_id: "b1".into(),
                job_id: "j1".into(),
                backend_ids: vec![],
            },
        }
    }

    fn stages(songs: AskedSongs) -> Vec<AcquireStage> {
        let rows = acquire_rows(&songs.refused.peek(), vec![], &HashMap::new(), &[]);
        rows.into_iter().map(|row| row.stage).collect()
    }

    #[test]
    fn a_new_try_for_a_song_is_answered_after_its_page_is_left() {
        use std::{cell::Cell, rc::Rc};

        let failed = |reason: &str| AcquireStage::Failed {
            reason: reason.into(),
            told: None,
            can_pick_source: false,
        };
        let asked_again = AcquireStage::AskedAgain {
            reason: "No backend".into(),
            told: None,
        };
        for (answer, is_forgotten, left, badge) in [
            (Ok(started()), false, vec![], Some(true)),
            (Err(untold("Still none")), false, vec![failed("Still none")], Some(false)),
            // As by Offline Only and by signing out.
            (Ok(started()), true, vec![], None),
            (Err(untold("Still none")), true, vec![], None),
        ] {
            let says = format!("{answer:?}, forgotten {is_forgotten}");
            let (mut dom, page, mut showing) = mounted_album_detail();
            let songs = asked_songs(&dom);
            let accepted = Rc::new(Cell::new(0));
            let (give, held) = tokio::sync::oneshot::channel();
            let is_started = answer.is_ok();
            dom.in_scope(page, || {
                assert!(songs.ask("low"));
                assert!(!songs.ask("low"), "a second press sends nothing");
                let accepted = accepted.clone();
                songs.send(
                    "low".into(),
                    catalog_song("Low Water"),
                    async { held.await.unwrap() },
                    move |_| async move { accepted.set(accepted.get() + 1) },
                );
                songs.dismiss("low");
            });
            dom.process_events();
            assert_eq!(stages(songs), std::slice::from_ref(&asked_again), "{says}");

            dom.in_scope(ScopeId::ROOT, || showing.set(false));
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            assert!(dom.get_scope(page).is_none());
            if is_forgotten {
                dom.in_scope(ScopeId::APP, || songs.forget_all());
            }
            assert!(give.send(answer).is_ok(), "{says}: nobody waits for the answer");
            dom.process_events();
            assert_eq!(stages(songs), left, "{says}");
            let in_flight = songs.badges.peek().get("low").map(AcquireStageBadge::is_in_flight);
            assert_eq!(in_flight, badge, "{says}");
            assert_eq!(accepted.get() == 1, is_started && !is_forgotten, "{says}");
        }
    }

    /// The list with a download of each of these jobs.
    fn downloads_of(jobs: &[&str]) -> TransferSnapshot {
        use shared::download::DownloadProgress;

        let rows = jobs.iter().map(|job| DownloadProgress {
            job_id: Some(job.to_string()),
            ..DownloadProgress::queued(job.to_string(), "peer".into(), format!("{job}.flac"), 1)
        });
        TransferSnapshot {
            cards: shared::transfers::transfer_cards(&rows.collect::<Vec<_>>()),
            ..TransferSnapshot::default()
        }
    }

    /// "Low Water" was asked for and started as the job j1.
    fn started_song(dom: &VirtualDom) -> AskedSongs {
        let mut songs = asked_songs(dom);
        dom.in_scope(ScopeId::APP, || {
            songs.refused.write().clear();
            let request = ActiveAcquireRequest {
                row_key: "low".into(),
                remote: catalog_song("Low Water"),
                plays: None,
                jobs: vec!["j1".into()],
                is_unconfirmed: false,
            };
            songs.active.write().insert("r1".into(), request);
        });
        songs
    }

    /// The rows of the songs in `songs` beside those of the downloads.
    fn asked_rows(songs: AskedSongs, list: &TransferSnapshot) -> Vec<(AcquireStage, Option<String>)> {
        let active = songs.active.peek();
        let on_their_way = songs_on_their_way(&active, list);
        let rows = acquire_rows(
            &songs.refused.peek(),
            on_their_way,
            &songs.badges.peek(),
            &[],
        );
        rows.into_iter()
            .map(|row| (row.stage, row.job_id))
            .collect()
    }

    fn acquire_stage(stage: serde_json::Value) -> AcquireAndPlayStage {
        serde_json::from_value(stage).unwrap()
    }

    /// Searching while `job` is None, else a source was found and it downloads as that.
    fn acquiring(job: Option<&str>) -> AcquireAndPlayStage {
        acquire_stage(serde_json::json!({
            "stage": "acquiring", "backend_id": "slskd", "backend_name": "Soulseek",
            "source": job.map(|_| "peer"), "quality": null, "job_id": job,
        }))
    }

    fn acquire_failed(code: &str, stage: &str) -> AcquireAndPlayStage {
        acquire_stage(serde_json::json!({ "stage": "failed", "failure": {
            "code": code, "stage": stage, "message": "raw words", "retry": "other_source",
        }}))
    }

    /// It started and its row was in flight. The next list is without it, and its last message never
    /// came, so the core asks the server what became of it.
    #[test]
    fn a_song_that_ends_while_the_connection_is_lost_is_not_in_progress_for_good() {
        let t = ui::Translator(ui::Locale::En);
        let without_it = downloads_of(&["of another song"]);
        let lost = |answer: &dyn Fn(AskedSongs)| {
            let (dom, ..) = mounted_album_detail();
            let mut songs = started_song(&dom);
            dom.in_scope(ScopeId::APP, || {
                songs.follow("r1", &acquiring(Some("j1")), &without_it, t);
                assert_eq!(asked_rows(songs, &downloads_of(&["j1"])), []);
                answer(songs);
                let rows = asked_rows(songs, &without_it);
                let badge = songs.badges.peek().get("low").cloned();
                if badge == Some(AcquireStageBadge::Indexing) {
                    assert!(
                        !songs.ask("low"),
                        "it would come twice while the library is read"
                    );
                    songs.badges.write().remove("low");
                }
                let is_free = songs.ask("low");
                assert!(is_free, "it can be asked for again");
                songs.refused.write().clear();
                assert!(songs.active.peek().is_empty(), "nothing is left of it");
                (rows, badge)
            })
        };
        let failed = |reason: &str, told: Option<&str>| AcquireStage::Failed {
            reason: reason.into(),
            told: told.map(str::to_string),
            can_pick_source: false,
        };

        // In the library. It is not played, as nobody saw it end.
        let ready = acquire_stage(serde_json::json!({
            "stage": "ready", "navidrome_song_id": null, "codec": null, "is_lossy": false,
            "already_owned": true, "backend_id": null,
        }));
        let (rows, badge) = lost(&|songs| {
            assert_eq!(songs.follow("r1", &ready, &without_it, t), Some(SongEnd::Show));
        });
        assert_eq!((rows, badge), (vec![], Some(AcquireStageBadge::Indexing)));

        let (rows, badge) = lost(&|songs| {
            songs.follow("r1", &acquire_failed("transfer_timed_out", "transfer"), &without_it, t);
        });
        let too_long = t.downloads_problem_too_long();
        let job = Some("j1".to_string());
        assert_eq!(rows, [(failed(too_long, Some("raw words")), job.clone())]);
        let message = Some(too_long.to_string());
        assert_eq!(badge, Some(AcquireStageBadge::Failed { message }));

        // Nobody knows, and "Remove from list" is there.
        let doubt = "Couldn’t confirm. Low Water may be on its way. Check Transfers before you send it again.";
        let (rows, badge) = lost(&|songs| songs.doubt("r1", &without_it, t));
        assert_eq!(rows, [(failed(doubt, None), job)]);
        let message = Some(doubt.to_string());
        assert_eq!(badge, Some(AcquireStageBadge::Failed { message }));
        let (rows, badge) = lost(&|songs| {
            songs.doubt("r1", &without_it, t);
            songs.dismiss("low");
        });
        assert_eq!((rows, badge), (vec![], None));

        // The next list or answer knows more of it.
        let (rows, badge) = lost(&|songs| {
            songs.doubt("r1", &without_it, t);
            songs.leave_to(&downloads_of(&["j1"]));
        });
        assert_eq!((rows, badge), (vec![], None));
        let (rows, badge) = lost(&|songs| {
            songs.doubt("r1", &without_it, t);
            assert_eq!(songs.follow("r1", &ready, &without_it, t), Some(SongEnd::Show));
        });
        assert_eq!((rows, badge), (vec![], Some(AcquireStageBadge::Indexing)));
    }

    #[test]
    fn a_song_that_fails_is_on_the_list_once_whether_a_download_of_it_began_or_not() {
        let t = ui::Translator(ui::Locale::En);
        let no_source = || acquire_failed("search_no_results", "source_search");
        let not_queued = || acquire_failed("enqueue_failed", "enqueue");
        let not_found = t.downloads_problem_not_found();
        let not_finished = t.downloads_problem_download_failed();
        let of_a_later_server = || acquire_failed("from_a_later_server", "transfer");
        // How far it got, the jobs it had with the last one first, and why it failed.
        for (stages, jobs, failed, reason) in [
            (vec![acquiring(None)], vec!["j1"], no_source(), not_found),
            (vec![acquiring(Some("j1"))], vec!["j1"], not_queued(), not_finished),
            (vec![acquiring(Some("j1"))], vec!["j1"], of_a_later_server(), not_finished),
            (vec![acquiring(Some("j1")), acquiring(None)], vec!["j1"], no_source(), not_found),
            (
                vec![acquiring(Some("j1")), acquiring(None), acquiring(Some("j2"))],
                vec!["j2", "j1"],
                not_queued(),
                not_finished,
            ),
        ] {
            let says = format!("{stages:?}, {failed:?}");
            let none = TransferSnapshot::default();
            let job = Some(jobs[0].to_string());

            // No download began.
            let (dom, ..) = mounted_album_detail();
            let songs = started_song(&dom);
            dom.in_scope(ScopeId::APP, || {
                for stage in &stages {
                    songs.follow("r1", stage, &none, t);
                }
                let on_its_way = (AcquireStage::Downloading, job.clone());
                assert_eq!(asked_rows(songs, &none), [on_its_way], "{says}");
                songs.follow("r1", &failed, &none, t);
            });
            let row = AcquireStage::Failed {
                reason: reason.into(),
                told: Some("raw words".into()),
                can_pick_source: false,
            };
            assert_eq!(asked_rows(songs, &none), [(row, job)], "{says}");
            let badge = songs.badges.peek().get("low").cloned();
            let message = Some(reason.to_string());
            assert_eq!(badge, Some(AcquireStageBadge::Failed { message }), "{says}");
            assert!(songs.active.peek().is_empty(), "{says}");

            for job in jobs {
                let list = downloads_of(&[job, "of another song"]);
                // The list tells of the download before the song fails, or after it.
                for listed_first in [true, false] {
                    let says = format!("{says}, {job} listed first: {listed_first}");
                    let (dom, ..) = mounted_album_detail();
                    let songs = started_song(&dom);
                    dom.in_scope(ScopeId::APP, || {
                        for stage in &stages {
                            songs.follow("r1", stage, &none, t);
                        }
                        if listed_first {
                            assert_eq!(asked_rows(songs, &list), [], "{says}");
                            songs.follow("r1", &failed, &list, t);
                        } else {
                            songs.follow("r1", &failed, &downloads_of(&["of another song"]), t);
                            assert_eq!(asked_rows(songs, &none).len(), 1, "{says}");
                            songs.leave_to(&list);
                        }
                    });
                    // Also once the listener takes the download off the list.
                    assert_eq!(asked_rows(songs, &none), [], "{says}");
                }
            }
        }
    }

    #[test]
    fn a_song_on_its_way_says_that_it_is_added_to_the_library() {
        let t = ui::Translator(ui::Locale::En);
        let (dom, ..) = mounted_album_detail();
        let songs = started_song(&dom);
        let none = TransferSnapshot::default();
        dom.in_scope(ScopeId::APP, || {
            songs.follow("r1", &AcquireAndPlayStage::Importing, &none, t);
        });
        let added = (AcquireStage::Adding, Some("j1".to_string()));
        assert_eq!(asked_rows(songs, &none), [added]);
    }

    #[test]
    fn account_tasks_survive_setup_and_shell_unmounts_and_serialize_relogin() {
        use std::{cell::Cell, rc::Rc};
        use tokio::sync::oneshot;

        #[component]
        fn Page() -> Element {
            use_context::<Rc<Cell<Option<ScopeId>>>>().set(Some(dioxus::core::current_scope_id()));
            rsx! {}
        }

        let page = Rc::new(Cell::new(None::<ScopeId>));
        let mut dom = VirtualDom::new(|| {
            let visible = use_context::<Signal<bool>>();
            rsx! { if visible() { Page {} } }
        });
        let mut visible = dom.in_scope(ScopeId::ROOT, || Signal::new(true));
        dom.provide_root_context(visible);
        dom.provide_root_context(page.clone());
        dom.rebuild_in_place();
        let owner = dom.in_scope(ScopeId::APP, || Signal::new(AccountTasks::default()));
        let setup = page.get().unwrap();
        let (open, wait_open) = oneshot::channel();
        let (connected, mut opened) = oneshot::channel();
        dom.in_scope(setup, || {
            visible.set(false);
            AccountTasks::run(owner, async move {
                wait_open.await.unwrap();
                connected.send(dioxus::core::current_scope_id()).unwrap();
            });
        });
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert!(dom.get_scope(setup).is_none());
        open.send(()).unwrap();
        dom.process_events();
        assert_eq!(opened.try_recv().unwrap(), ScopeId::APP);

        dom.in_scope(ScopeId::ROOT, || visible.set(true));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let shell = page.get().unwrap();
        let (old, wait_old) = oneshot::channel();
        let (close, wait_close) = oneshot::channel();
        let (next, mut ready) = oneshot::channel();
        dom.in_scope(shell, || {
            AccountTasks::run(owner, async move {
                wait_old.await.unwrap();
                panic!("old sync published after logout");
            });
        });
        dom.process_events();
        dom.in_scope(shell, || {
            let ending = async move {
                wait_close.await.unwrap();
                assert_eq!(dioxus::core::current_scope_id(), ScopeId::APP);
            };
            AccountTasks::finish(owner, ending, |()| ());
            visible.set(false);
        });
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert!(dom.get_scope(shell).is_none());
        dom.in_scope(ScopeId::APP, || {
            AccountTasks::run(owner, async move { next.send(()).unwrap() });
        });
        dom.process_events();
        assert!(old.send(()).is_err());
        assert_eq!(ready.try_recv(), Err(oneshot::error::TryRecvError::Empty));
        close.send(()).unwrap();
        dom.process_events();
        assert_eq!(ready.try_recv(), Ok(()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_the_app_waits_for_a_sign_out_that_is_still_running() {
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        let owner = dom.in_scope(ScopeId::APP, || Signal::new(AccountTasks::default()));
        let (ended, told) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (at_end, at_told) = (ended.clone(), told.clone());
        let ending = dom.in_scope(ScopeId::APP, || {
            let work = async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                at_end.store(true, Ordering::SeqCst);
            };
            AccountTasks::finish(owner, work, move |()| at_told.store(true, Ordering::SeqCst));
            owner.peek().ending()
        });
        dom.process_events();
        assert!(!ended.load(Ordering::SeqCst));
        finish_before_exit(ending);
        assert!(ended.load(Ordering::SeqCst));
        assert!(!told.load(Ordering::SeqCst), "nobody reads a notice of a closed app");

        let silent = dom.in_scope(ScopeId::APP, || {
            AccountTasks::finish(owner, std::future::pending::<()>(), |()| ());
            owner.peek().ending()
        });
        let started = Instant::now();
        finish_before_exit(silent);
        assert!(started.elapsed() < Duration::from_secs(4));

        // The last request may start just before the limit, and its answer still counts.
        let sent = Arc::new(AtomicBool::new(false));
        let at_sent = sent.clone();
        let late = dom.in_scope(ScopeId::APP, || {
            let owner = Signal::new(AccountTasks::default());
            let work = async move {
                tokio::time::sleep(LEAVE_LIMIT + LAST_ANSWER).await;
                at_sent.store(true, Ordering::SeqCst);
            };
            AccountTasks::finish(owner, work, |()| ());
            let ending = owner.peek().ending();
            ending
        });
        dom.process_events();
        finish_before_exit(late);
        assert!(
            sent.load(Ordering::SeqCst),
            "a decision that was on its way is not cut off"
        );
    }

    #[test]
    fn local_track_to_player_track_preserves_discovery_status_across_sources() {
        let cached = HashSet::new();
        let mut disc_map = HashMap::new();
        disc_map.insert(
            "triage-song".to_string(),
            LocalDiscoveryTrack {
                id: "dt-1".to_string(),
                song_id: Some("triage-song".to_string()),
                artist: "Artist".to_string(),
                title: "Pending Track".to_string(),
                album: Some("Album".to_string()),
                folder_path: None,
                profile_slug: Some("Balanced".to_string()),
                mix_slug: None,
                status: "Pending".to_string(),
                created_at: None,
                expires_at: None,
                reason_json: None,
                exclude_from_core_taste: false,
                updated_at: 0,
            },
        );
        disc_map.insert(
            "promoted-song".to_string(),
            LocalDiscoveryTrack {
                id: "dt-2".to_string(),
                song_id: Some("promoted-song".to_string()),
                artist: "Artist".to_string(),
                title: "Promoted Track".to_string(),
                album: None,
                folder_path: None,
                profile_slug: None,
                mix_slug: None,
                status: "promoted".to_string(),
                created_at: None,
                expires_at: None,
                reason_json: None,
                exclude_from_core_taste: false,
                updated_at: 0,
            },
        );

        let make_local = |id: &str, is_discovery: bool| LocalTrack {
            id: id.to_string(),
            title: id.to_string(),
            artist_id: None,
            artist_name: "Artist".to_string(),
            album_id: None,
            album_name: "Album".to_string(),
            track_number: None,
            disc_number: None,
            duration_secs: 180,
            year: None,
            genre: None,
            bit_rate: None,
            suffix: Some("flac".to_string()),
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
            is_discovery,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: 0,
        };

        assert!(local_track_to_player_track(&make_local("flag-only", true), &cached, &disc_map).is_discovery);
        assert!(local_track_to_player_track(&make_local("triage-song", false), &cached, &disc_map).is_discovery);
        assert!(!local_track_to_player_track(&make_local("promoted-song", false), &cached, &disc_map).is_discovery);
        assert!(!local_track_to_player_track(&make_local("owned-song", false), &cached, &disc_map).is_discovery);
    }

    #[test]
    fn seasonal_discovery_tracks_omit_per_track_expiry_countdown_while_rolling_keeps_it() {
        let now_iso = Utc::now().to_rfc3339();
        let future_exp = (Utc::now() + chrono::Duration::days(10)).to_rfc3339();
        let cached = HashSet::new();

        let seasonal_by_slug = LocalDiscoveryTrack {
            id: "dt-seasonal-1".to_string(),
            song_id: Some("song-seasonal-1".to_string()),
            artist: "Festive Artist".to_string(),
            title: "Winter Song".to_string(),
            album: Some("Holiday Pack".to_string()),
            folder_path: None,
            profile_slug: Some("Seasonal:winter_holiday".to_string()),
            mix_slug: Some("winter_holiday".to_string()),
            status: "Pending".to_string(),
            created_at: Some(now_iso.clone()),
            expires_at: Some(future_exp.clone()),
            reason_json: None,
            exclude_from_core_taste: true,
            updated_at: 0,
        };
        let seasonal_by_profile = LocalDiscoveryTrack {
            id: "dt-seasonal-2".to_string(),
            song_id: Some("song-seasonal-2".to_string()),
            mix_slug: None,
            expires_at: None,
            ..seasonal_by_slug.clone()
        };
        let rolling = LocalDiscoveryTrack {
            id: "dt-rolling-1".to_string(),
            song_id: Some("song-rolling-1".to_string()),
            artist: "Indie Band".to_string(),
            title: "Fresh Cut".to_string(),
            album: Some("LP".to_string()),
            folder_path: None,
            profile_slug: Some("Balanced".to_string()),
            mix_slug: None,
            status: "Pending".to_string(),
            created_at: Some(now_iso),
            expires_at: None,
            reason_json: None,
            exclude_from_core_taste: false,
            updated_at: 0,
        };

        assert_eq!(
            discovery_to_player_track(&seasonal_by_slug, None, &cached).days_remaining,
            None
        );
        assert_eq!(
            discovery_to_player_track(&seasonal_by_profile, None, &cached).days_remaining,
            None
        );
        assert_eq!(
            discovery_to_player_track(&rolling, None, &cached).days_remaining,
            Some(14)
        );
        for (pick, waits) in [
            (&seasonal_by_slug, false),
            (&seasonal_by_profile, false),
            (&rolling, true),
        ] {
            let track = discovery_to_player_track(pick, None, &cached);
            assert!(track.is_discovery);
            assert_eq!(track.waits_for_decision(), waits, "{}", pick.id);
        }

        let mut disc_map = HashMap::new();
        disc_map.insert("song-seasonal-1".to_string(), seasonal_by_slug);
        disc_map.insert("song-rolling-1".to_string(), rolling);
        let make_local = |id: &str| LocalTrack {
            id: id.to_string(),
            title: id.to_string(),
            artist_id: None,
            artist_name: "Artist".to_string(),
            album_id: None,
            album_name: "Album".to_string(),
            track_number: None,
            disc_number: None,
            duration_secs: 180,
            year: None,
            genre: None,
            bit_rate: None,
            suffix: Some("flac".to_string()),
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
            is_discovery: true,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: 0,
        };
        let seasonal = local_track_to_player_track(&make_local("song-seasonal-1"), &cached, &disc_map);
        assert_eq!(seasonal.days_remaining, None);
        assert!(seasonal.is_discovery && !seasonal.waits_for_decision());
        assert_eq!(
            local_track_to_player_track(&make_local("song-rolling-1"), &cached, &disc_map)
                .days_remaining,
            Some(14)
        );
    }

    #[test]
    fn volume_changes_preserve_pending_share_saves_and_server_subscriptions() {
        use std::{cell::Cell, rc::Rc};

        fn flush(dom: &mut VirtualDom) {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            dom.process_events();
        }

        let mut dom = VirtualDom::new(|| {
            let config = use_context::<Signal<DesktopConfig>>();
            let generation = use_context::<Rc<Cell<u64>>>();
            let server = use_desktop_server(config);
            // Settings renders the full configuration but its sharing effect only reads the server.
            let _volume = config.read().volume;
            use_effect(move || {
                let _has_server = server.read().base_url.is_some();
                generation.set(generation.get() + 1);
            });
            rsx! {}
        });
        let mut config = dom.in_scope(ScopeId::ROOT, || {
            Signal::new(DesktopConfig {
                soulbeet_base_url: Some("https://music.example.com".into()),
                auth_token: Some("alice".into()),
                ..Default::default()
            })
        });
        let generation = Rc::new(Cell::new(0u64));
        dom.provide_root_context(config);
        dom.provide_root_context(generation.clone());
        dom.rebuild_in_place();
        flush(&mut dom);
        assert_eq!(generation.get(), 1);

        let (finish, pending) = tokio::sync::oneshot::channel::<()>();
        let saved = Rc::new(Cell::new(false));
        let save_id = generation.get() + 1;
        generation.set(save_id);
        dom.in_scope(ScopeId::ROOT, || {
            let generation = generation.clone();
            let saved = saved.clone();
            spawn(async move {
                pending.await.unwrap();
                saved.set(generation.get() == save_id);
            });
        });
        for volume in [0.2, 0.4, 0.9] {
            dom.in_scope(ScopeId::ROOT, || config.write().volume = volume);
            flush(&mut dom);
        }
        finish.send(()).unwrap();
        flush(&mut dom);
        assert!(saved.get());
        assert_eq!(generation.get(), save_id);

        dom.in_scope(ScopeId::ROOT, || {
            config.write().auth_token = Some("bob".into())
        });
        flush(&mut dom);
        assert_eq!(generation.get(), save_id + 1);
        dom.in_scope(ScopeId::ROOT, || config.write().offline_only = true);
        flush(&mut dom);
        assert_eq!(generation.get(), save_id + 2);
        dom.in_scope(ScopeId::ROOT, || config.write().soulbeet_base_url = None);
        flush(&mut dom);
        assert_eq!(generation.get(), save_id + 3);
    }

    #[test]
    fn another_user_or_server_is_another_account() {
        let on = |url: &str| DesktopConfig {
            soulbeet_base_url: Some(url.to_string()),
            ..DesktopConfig::default()
        };
        let user = |id: &str| -> ClientBootstrap {
            serde_json::from_value(serde_json::json!({
                "user_id": id, "username": "listener", "is_admin": false, "navidrome": null,
                "capabilities": shared::client::ServerCapabilities::default(),
                "promote_threshold": 3, "auto_delete_enabled": false, "discovery_enabled": true
            }))
            .unwrap()
        };
        let (home, ann, ben) = (on("http://home"), user("ann"), user("ben"));
        let had = account(&home, Some(&ann));
        // Other settings are no other account.
        let mut renamed = home.clone();
        renamed.volume = 0.2;
        assert_eq!(account(&renamed, Some(&ann)), had);
        assert_ne!(account(&home, Some(&ben)), had);
        assert_ne!(account(&on("http://away"), Some(&ann)), had);
    }

    #[test]
    fn device_volume_method_survives_legacy_upgrade_off_and_two_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let old = r#"{"replaygain":"album","volume":0.42,"cache_max_gb":12}"#;
        std::fs::write(&path, old).unwrap();
        let mut upgraded = DesktopConfig::load_from_path(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
        assert_eq!(upgraded.enabled_replaygain(), ReplayGainMode::Album);
        upgraded.apply_replaygain(ReplayGainMode::Off);
        upgraded.save_to_path(&path).unwrap();
        let mut restarted = DesktopConfig::load_from_path(&path).unwrap();
        assert_eq!(restarted.replaygain, ReplayGainMode::Off);
        restarted.apply_replaygain(restarted.enabled_replaygain());
        restarted.save_to_path(&path).unwrap();
        let restored = DesktopConfig::load_from_path(&path).unwrap();
        assert_eq!(restored.replaygain, ReplayGainMode::Album);
        assert_eq!(restored.volume, 0.42);
        assert_eq!(restored.cache_max_gb, 12);
        let old_off: DesktopConfig = serde_json::from_str(r#"{"replaygain":"off"}"#).unwrap();
        assert_eq!(old_off.replaygain, ReplayGainMode::Off);
        assert_eq!(old_off.enabled_replaygain(), ReplayGainMode::Track);
        assert_eq!(DesktopConfig::default().replaygain, ReplayGainMode::Track);
    }

    #[test]
    fn desktop_config_roundtrips_json_sets_0600_permissions_and_normalizes_tokens() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("subdir").join("config.json");

        let cfg = DesktopConfig {
            soulbeet_base_url: Some("https://music.example.com/".into()),
            auth_token: Some("Bearer secret-tok".into()),
            auth_kind: DesktopAuthKind::Bearer,
            navidrome: Some(NavidromeCredentials {
                base_url: "https://nav.example.com".into(),
                username: "alice".into(),
                subsonic_salt: "salt123".into(),
                subsonic_token: "md5tok".into(),
                api_version: "1.16.1".into(),
                client_name: "Soulbeet".into(),
            }),
            replaygain: ReplayGainMode::Album,
            oled_mode: true,
            offline_only: true,
            cache_max_gb: 12,
            volume: 0.72,
            ..Default::default()
        };
        assert!(cfg.is_configured());
        cfg.save_to_path(&cfg_path).expect("save config");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = std::fs::metadata(&cfg_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600, "config.json must be owner-read/write only");
            let dir_mode = std::fs::metadata(cfg_path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "config parent dir must be 0o700");
        }

        let loaded = DesktopConfig::load_from_path(&cfg_path).expect("load config");
        assert_eq!(loaded.replaygain, ReplayGainMode::Album);
        assert!(loaded.oled_mode);
        assert!(loaded.offline_only);
        assert_eq!(loaded.cache_max_gb, 12);
        assert_eq!(
            loaded.soulbeet_auth(),
            Some(SoulbeetAuth::Bearer("secret-tok".into()))
        );
        assert_eq!(
            normalize_auth_token("auth_token=abc123; Path=/", DesktopAuthKind::SessionCookie),
            "abc123"
        );
        assert_eq!(
            extract_auth_cookie_from_header("auth_token=xyz999; HttpOnly; SameSite=Lax").as_deref(),
            Some("xyz999")
        );

        let client_cfg = loaded.to_client_config();
        assert_eq!(
            client_cfg.soulbeet_base_url.as_deref(),
            Some("https://music.example.com")
        );
        assert_eq!(client_cfg.cache_policy.max_bytes, 12 * 1024 * 1024 * 1024);
        assert_eq!(client_cfg.platform, CoreDevicePlatform::Desktop);
    }

    #[test]
    fn desktop_config_locale_roundtrips_and_rejects_pseudo_preference() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("config.json");

        let mut cfg = DesktopConfig {
            locale: Some("fr".into()),
            ..Default::default()
        };
        assert_eq!(cfg.locale_preference(), Some(ui::Locale::Fr));
        cfg.save_to_path(&cfg_path).expect("save");
        let loaded = DesktopConfig::load_from_path(&cfg_path).expect("load");
        assert_eq!(loaded.locale.as_deref(), Some("fr"));
        assert_eq!(loaded.locale_preference(), Some(ui::Locale::Fr));

        // Pseudo-locale tags must never be treated as a persisted preference.
        cfg.locale = Some("en-x-pseudo".into());
        assert_eq!(cfg.locale_preference(), None);

        // MiniPlayerSnapshot defaults to English.
        assert_eq!(MiniPlayerSnapshot::default().locale, ui::Locale::En);
    }

    #[test]
    fn fail_closed_guard_preview_always_blocks_permanent_deletion() {
        let preview = fail_closed_guard_preview("song-1".into(), "Offline".into());
        assert!(!preview.can_delete);
        assert!(!preview.sole_owner);
        assert_eq!(classify_guard_mode(&preview), GuardModalMode::HardBlocked);
    }

    #[test]
    fn offline_album_queue_remaps_the_selected_row() {
        let tracks: Vec<_> = ["one", "two", "three", "four"]
            .into_iter()
            .map(|id| PlayerTrack {
                is_offline_cached: id != "two",
                ..song(id)
            })
            .collect();
        let (queue, index) = collection_queue(tracks.clone(), true, 0);
        assert_eq!(queue[index].id, "one");
        assert_eq!(queue[index + 1].id, "three");
        let (queue, index) = collection_queue(tracks.clone(), true, 2);
        assert_eq!(index, 1);
        assert_eq!(queue[index].id, "three");
        assert_eq!(collection_queue(tracks.clone(), false, 2), (tracks, 2));
    }

    #[test]
    fn offline_collection_filter_retains_only_cached_tracks() {
        let tracks = vec![
            PlayerTrack {
                id: "cached".into(),
                is_offline_cached: true,
                ..Default::default()
            },
            PlayerTrack {
                id: "uncached".into(),
                is_offline_cached: false,
                ..Default::default()
            },
        ];
        assert_eq!(filter_tracks_for_offline_play(tracks.clone(), false).len(), 2);
        let offline = filter_tracks_for_offline_play(tracks, true);
        assert_eq!(offline.len(), 1);
        assert_eq!(offline[0].id, "cached");
    }

    #[test]
    fn connect_device_visible_equality_ignores_keepalive_timestamps() {
        let base = ConnectDevice {
            device_id: "desk-1".into(),
            name: "Soulbeet Desktop".into(),
            platform: SharedDevicePlatform::Desktop,
            is_active: true,
            last_seen_unix: 1_000,
            snapshot: Some(PlaybackSnapshot {
                song_id: Some("track-1".into()),
                title: Some("Track".into()),
                artist: Some("Artist".into()),
                album: None,
                cover_art_id: None,
                is_playing: true,
                position_ms: 5_000,
                duration_ms: 180_000,
                queue_song_ids: vec!["track-1".into()],
                queue_endless: Vec::new(),
                queue_index: 0,
                queue_window_start: 0,
                volume: 0.85,
                is_pending_discovery: false,
                starred: None,
                rating: None,
                active_play: None,
                updated_at_unix: 1_000,
                updated_at_ms: 1_000_000,
                receipt: None,
                moved_away: false,
                shuffle: false,
                repeat_mode: SharedConnectRepeatMode::Off,
                muted: false,
                endless: true,
                suffix: None,
                content_type: None,
                queue_tracks: Vec::new(),
                queue_tracks_offset: 0,
            }),
        };
        let mut keepalive = base.clone();
        keepalive.last_seen_unix = 1_025;
        if let Some(ref mut snap) = keepalive.snapshot {
            snap.updated_at_unix = 1_025;
        }
        assert!(connect_devices_visibly_equal(
            std::slice::from_ref(&base),
            &[keepalive]
        ));

        let mut changed = base.clone();
        changed.name = "Renamed".into();
        assert!(!connect_devices_visibly_equal(
            std::slice::from_ref(&base),
            &[changed]
        ));

        let mut mode_changed = base.clone();
        if let Some(ref mut snap) = mode_changed.snapshot {
            snap.shuffle = true;
        }
        assert!(!connect_devices_visibly_equal(
            std::slice::from_ref(&base),
            &[mode_changed]
        ));

        let mut window_changed = base.clone();
        if let Some(ref mut snap) = window_changed.snapshot {
            snap.queue_window_start = 100;
        }
        assert!(!connect_devices_visibly_equal(
            std::slice::from_ref(&base),
            &[window_changed]
        ));

        let mut tracks_offset_changed = base.clone();
        if let Some(ref mut snap) = tracks_offset_changed.snapshot {
            snap.queue_tracks_offset = 40;
        }
        assert!(!connect_devices_visibly_equal(
            std::slice::from_ref(&base),
            &[tracks_offset_changed]
        ));

        let mut endless_changed = base.clone();
        if let Some(ref mut snap) = endless_changed.snapshot {
            snap.endless = false;
        }
        assert!(!connect_devices_visibly_equal(&[base], &[endless_changed]));
    }

    #[test]
    fn build_connect_snapshot_populates_rich_fields_and_caps_queue_window() {
        let queue: Vec<PlayerTrack> = (0..150)
            .map(|i| PlayerTrack {
                id: format!("song-{i}"),
                title: format!("Title {i}"),
                artist: format!("Artist {i}"),
                album: Some(format!("Album {i}")),
                cover_art_id: Some(format!("cov-{i}")),
                duration_secs: Some(200),
                ..Default::default()
            })
            .collect();
        let mut st = PlayerState::default();
        st.current_track = Some(queue[75].clone());
        st.queue = queue;
        st.queue_index = Some(75);
        st.status = PlaybackStatus::Playing;
        st.volume = 0.65;
        st.muted = true;
        st.shuffle = true;
        st.repeat = RepeatMode::One;

        let snap = build_connect_snapshot_from_state(&st, 42.5, 200.0, 1_700_000_000_250);
        assert_eq!(snap.song_id.as_deref(), Some("song-75"));
        assert!(snap.is_playing);
        assert_eq!(snap.position_ms, 42_500);
        assert_eq!(snap.duration_ms, 200_000);
        assert_eq!(snap.updated_at_unix, 1_700_000_000);
        assert_eq!(snap.updated_at_ms, 1_700_000_000_250);
        assert!(snap.shuffle);
        assert!(snap.muted);
        assert_eq!(snap.repeat_mode, CoreConnectRepeatMode::One);
        assert_eq!(snap.queue_song_ids.len(), 150);
        assert_eq!(snap.queue_window_start, 0);
        assert_eq!(snap.queue_index, 75);
        assert_eq!(snap.true_queue_index(), 75);
        assert_eq!(snap.queue_tracks.len(), MAX_CONNECT_QUEUE_TRACKS);
        assert_eq!(snap.queue_tracks_offset, 50);
        assert_eq!(snap.active_queue_track_row(), Some(25));
        // For a 150-track queue at index 75, window clamps to 50..150 (current track at relative 25).
        assert_eq!(snap.queue_tracks[0].song_id, "song-50");
        assert_eq!(snap.queue_tracks[25].song_id, "song-75");

        // Mirroring that windowed snapshot recovers exact offset 50 and relative index 25.
        let shared = core_snapshot_to_shared(&snap);
        assert_eq!(shared.queue_tracks_offset, 50);
        let (mirrored_q, mirrored_idx, mirrored_cur, offset) =
            build_mirrored_remote_queue(&shared);
        assert_eq!(mirrored_q.len(), MAX_CONNECT_QUEUE_TRACKS);
        assert_eq!(offset, 50);
        assert_eq!(mirrored_idx, Some(25));
        assert_eq!(mirrored_cur.as_ref().map(|t| t.id.as_str()), Some("song-75"));
        assert_eq!(shared.remote_index_for_track_row(25), 75);
    }

    #[test]
    fn build_connect_snapshot_windows_600_track_queue_with_exact_offsets() {
        let queue: Vec<PlayerTrack> = (0..600)
            .map(|i| PlayerTrack {
                id: format!("song-{i}"),
                title: format!("Title {i}"),
                artist: format!("Artist {i}"),
                duration_secs: Some(180),
                ..Default::default()
            })
            .collect();
        let mut st = PlayerState::default();
        st.current_track = Some(queue[450].clone());
        st.queue = queue;
        st.queue[451].origin = QueueItemOrigin::Endless;
        st.queue_index = Some(450);
        st.status = PlaybackStatus::Playing;

        let snap = build_connect_snapshot_from_state(&st, 30.0, 180.0, 1_700_000_000_000);
        assert_eq!(snap.queue_song_ids.len(), MAX_CONNECT_QUEUE_SONG_IDS);
        assert_eq!(snap.queue_window_start, 100);
        assert_eq!(snap.queue_index, 350);
        assert_eq!(snap.true_queue_index(), 450);
        assert_eq!(snap.queue_song_ids[0], "song-100");
        assert_eq!(snap.queue_song_ids[350], "song-450");
        assert_eq!(snap.queue_endless.len(), MAX_CONNECT_QUEUE_SONG_IDS);
        assert!(snap.queue_endless[351]);
        assert_eq!(snap.queue_tracks.len(), MAX_CONNECT_QUEUE_TRACKS);
        assert_eq!(snap.queue_tracks_offset, 430);
        assert_eq!(snap.active_queue_track_row(), Some(20));
        assert_eq!(snap.queue_tracks[0].song_id, "song-430");
        assert_eq!(snap.queue_tracks[20].song_id, "song-450");
        assert_eq!(snap.remote_index_for_track_row(0), 430);
        assert_eq!(snap.remote_index_for_track_row(20), 450);

        let shared = core_snapshot_to_shared(&snap);
        assert_eq!(shared.queue_window_start, 100);
        assert_eq!(shared.queue_tracks_offset, 430);
        let (mirrored_q, mirrored_idx, mirrored_cur, offset) =
            build_mirrored_remote_queue(&shared);
        assert_eq!(mirrored_q.len(), MAX_CONNECT_QUEUE_TRACKS);
        assert_eq!(offset, 430);
        assert_eq!(mirrored_idx, Some(20));
        assert_eq!(mirrored_q[20].origin, QueueItemOrigin::Manual);
        assert_eq!(mirrored_q[21].origin, QueueItemOrigin::Endless);
        assert_eq!(
            mirrored_cur.as_ref().map(|t| t.id.as_str()),
            Some("song-450")
        );

        // Transferring while controlling that 600-track remote device preserves the full 500-ID
        // source snapshot and interpolates position instead of shrinking to the 100-track mirror.
        let remote_dev = ConnectDevice {
            device_id: "phone-1".into(),
            name: "Pixel".into(),
            platform: SharedDevicePlatform::Android,
            is_active: true,
            last_seen_unix: 1_700_000_000,
            snapshot: Some(shared),
        };
        let mut mirrored_local_ui = PlayerState::default();
        mirrored_local_ui.current_track = mirrored_cur;
        mirrored_local_ui.queue = mirrored_q;
        mirrored_local_ui.queue_index = mirrored_idx;
        mirrored_local_ui.status = PlaybackStatus::Playing;
        let transferred = resolve_transfer_snapshot(
            &[remote_dev],
            Some("phone-1"),
            &mirrored_local_ui,
            30.0,
            180.0,
            1_700_000_005_000,
        );
        assert_eq!(transferred.queue_song_ids.len(), MAX_CONNECT_QUEUE_SONG_IDS);
        assert_eq!(transferred.queue_endless, snap.queue_endless);
        assert_eq!(transferred.queue_window_start, 100);
        assert_eq!(transferred.queue_index, 350);
        assert_eq!(transferred.queue_tracks_offset, 430);
        assert_eq!(transferred.position_ms, 35_000);
        assert_eq!(transferred.updated_at_ms, 1_700_000_005_000);
    }

    #[test]
    fn auto_enter_remote_control_ignores_idle_or_empty_sibling_devices() {
        use shared::device_move::MoveReceipt;

        let idle_empty = ConnectDevice {
            device_id: "web-1".into(),
            name: "Browser".into(),
            platform: SharedDevicePlatform::Web,
            is_active: true,
            last_seen_unix: 100,
            snapshot: Some(PlaybackSnapshot {
                song_id: None,
                title: None,
                artist: None,
                album: None,
                cover_art_id: None,
                is_playing: false,
                position_ms: 0,
                duration_ms: 0,
                queue_song_ids: Vec::new(),
                queue_endless: Vec::new(),
                queue_index: 0,
                queue_window_start: 0,
                volume: 1.0,
                is_pending_discovery: false,
                starred: None,
                rating: None,
                active_play: None,
                updated_at_unix: 100,
                updated_at_ms: 100_000,
                receipt: None,
                moved_away: false,
                shuffle: false,
                repeat_mode: SharedConnectRepeatMode::Off,
                muted: false,
                endless: false,
                suffix: None,
                content_type: None,
                queue_tracks: Vec::new(),
                queue_tracks_offset: 0,
            }),
        };
        assert_eq!(
            should_auto_enter_remote_control(
                std::slice::from_ref(&idle_empty),
                Some("web-1"),
                "desk-1",
                false,
                &Default::default(),
            ),
            None
        );

        // Another client has just sent music there. Nobody knows yet whether it plays.
        for (settled, expected) in
            [(Some(false), None), (Some(true), Some("web-1")), (None, Some("web-1"))]
        {
            let mut sent = idle_empty.clone();
            let snapshot = sent.snapshot.as_mut().unwrap();
            snapshot.song_id = Some("s1".into());
            snapshot.is_playing = true;
            snapshot.receipt = settled.map(|settled| MoveReceipt { move_id: "m1".into(), settled });
            let entered =
                should_auto_enter_remote_control(&[sent], Some("web-1"), "desk-1", false, &Default::default());
            assert_eq!(entered.as_deref(), expected, "{settled:?}");
        }

        let no_snap = ConnectDevice {
            snapshot: None,
            ..idle_empty.clone()
        };
        assert_eq!(
            should_auto_enter_remote_control(
                &[no_snap],
                Some("web-1"),
                "desk-1",
                false,
                &Default::default(),
            ),
            None
        );

        // Loaded (even paused) track counts as an active session.
        let mut paused_loaded = idle_empty.clone();
        paused_loaded.snapshot.as_mut().unwrap().song_id = Some("song-1".into());
        assert_eq!(
            should_auto_enter_remote_control(
                std::slice::from_ref(&paused_loaded),
                Some("web-1"),
                "desk-1",
                false,
                &Default::default(),
            ),
            Some("web-1".to_string())
        );

        // Respects dismissal (e.g. during ClaimActive) and active local playback.
        let mut left = ui::LeftDevices::default();
        left.leave(&[], "desk-1", Some("web-1"));
        assert_eq!(
            should_auto_enter_remote_control(
                std::slice::from_ref(&paused_loaded),
                Some("web-1"),
                "desk-1",
                false,
                &left,
            ),
            None
        );
        assert_eq!(
            should_auto_enter_remote_control(
                &[paused_loaded],
                Some("web-1"),
                "desk-1",
                true,
                &Default::default(),
            ),
            None
        );
    }

    #[test]
    fn collect_playable_song_ids_shifts_start_index_past_blank_entries() {
        let mk = |id: &str| PlayerTrack {
            id: id.into(),
            ..Default::default()
        };
        let tracks = vec![mk(""), mk("  "), mk("s1"), mk(""), mk("s2"), mk("s3")];
        let (ids, start) = collect_playable_song_ids(&tracks, 4);
        assert_eq!(ids, vec!["s1", "s2", "s3"]);
        assert_eq!(start, 1);

        // Start index pointing directly at a blank entry lands on the next playable entry.
        let (ids2, start2) = collect_playable_song_ids(&tracks, 3);
        assert_eq!(ids2, vec!["s1", "s2", "s3"]);
        assert_eq!(start2, 1);

        // All blank IDs return empty with start 0.
        let (empty_ids, empty_start) = collect_playable_song_ids(&[mk(""), mk(" ")], 1);
        assert!(empty_ids.is_empty());
        assert_eq!(empty_start, 0);
    }

    #[test]
    fn a_moved_song_brings_its_heart_and_stars_and_the_rest_is_not_told_as_a_no() {
        let song = |id: &str| PlayerTrack { id: id.into(), title: id.into(), ..Default::default() };
        let mut there = PlayerState::default();
        let mut favorite = song("a");
        (favorite.starred, favorite.rating) = (true, 5);
        there.hydrate_restored_session(vec![favorite, song("b")], 0, PlaybackStatus::Playing);
        let mut moved = build_connect_snapshot_from_state(&there, 0.0, 180.0, 0);

        let marks = |moved: &PlaybackSnapshotDto| {
            let songs = songs_of_snapshot(moved);
            ["a", "b"].map(|id| {
                let mut here = PlayerState::default();
                here.hydrate_restored_session(vec![songs[id].clone()], 0, PlaybackStatus::Paused);
                let told = build_connect_snapshot_from_state(&here, 0.0, 0.0, 0);
                (told.starred, told.rating)
            })
        };
        assert_eq!(marks(&moved), [(Some(true), Some(5)), (None, None)]);

        moved.queue_tracks.clear();
        assert_eq!(songs_of_snapshot(&moved)["a"].told_stars(), Some(5));

        (moved.starred, moved.rating) = (None, None);
        assert_eq!(songs_of_snapshot(&moved)["a"].told_heart(), None);
    }

    #[test]
    fn build_mirrored_remote_queue_handles_legacy_snapshot_without_queue_tracks() {
        let snap = PlaybackSnapshot {
            song_id: Some("s-legacy".into()),
            title: Some("Legacy Song".into()),
            artist: Some("Legacy Artist".into()),
            album: Some("Legacy Album".into()),
            cover_art_id: Some("cov-legacy".into()),
            is_playing: false,
            position_ms: 15_000,
            duration_ms: 180_000,
            queue_song_ids: vec!["s-legacy".into()],
            queue_endless: Vec::new(),
            queue_index: 0,
            queue_window_start: 0,
            volume: 0.9,
            is_pending_discovery: true,
            starred: None,
            rating: None,
            active_play: None,
            updated_at_unix: 1_700_000_000,
            updated_at_ms: 0,
            receipt: None,
            moved_away: false,
            shuffle: false,
            repeat_mode: SharedConnectRepeatMode::Off,
            muted: false,
            endless: true,
            suffix: None,
            content_type: None,
            queue_tracks: Vec::new(),
            queue_tracks_offset: 0,
        };
        let (q, idx, cur, offset) = build_mirrored_remote_queue(&snap);
        assert_eq!(offset, 0);
        assert_eq!(idx, Some(0));
        assert_eq!(q.len(), 1);
        let track = cur.expect("legacy track synthesized");
        assert_eq!(track.id, "s-legacy");
        assert_eq!(track.title, "Legacy Song");
        assert!(track.is_discovery);
        assert_eq!(track.cover_art_url.as_deref(), Some("/cover-art/cov-legacy"));
    }

    #[test]
    fn cover_art_url_encoding_and_decoding_roundtrip() {
        let url = desktop_cover_art_url(Some("al-123/456")).unwrap();
        assert_eq!(url, "/cover-art/al-123%2F456");
        assert_eq!(percent_decode("al-123%2F456"), "al-123/456");
        assert_eq!(desktop_cover_art_url(Some("  ")), None);
    }

    #[test]
    fn discovery_progress_summary_and_error_parser_handle_running_and_already_running() {
        let running = DiscoveryProgress {
            status: GenerationStatus::Running,
            profiles: vec![
                shared::navidrome::ProfileProgress {
                    profile: "Balanced".into(),
                    phase: ProfilePhase::Done,
                    current: 10,
                    total: 10,
                },
                shared::navidrome::ProfileProgress {
                    profile: "Adventurous".into(),
                    phase: ProfilePhase::Downloading,
                    current: 5,
                    total: 10,
                },
            ],
            ..Default::default()
        };
        let (label, pct) = ui::i18n::discovery_progress_summary_localized(
            &running,
            &[],
            ui::Translator(ui::Locale::En),
        );
        assert_eq!(label, "Deep Cuts: Downloading (5/10)");
        assert_eq!(pct, 75);

        let already_json = serde_json::json!({
            "message": "Discovery generation already in progress",
            "code": 409,
            "data": { "code": "already_running" }
        })
        .to_string();
        let (msg, already) = parse_server_error_message(&already_json, 409);
        assert_eq!(msg, "Discovery generation already in progress");
        assert!(already);

        let other_json = serde_json::json!({
            "message": "Discovery is not enabled",
            "code": 409,
            "data": { "code": "invalid_input" }
        })
        .to_string();
        let (msg, already) = parse_server_error_message(&other_json, 409);
        assert_eq!(msg, "Discovery is not enabled");
        assert!(!already);
    }

    #[test]
    fn remote_acquire_key_prefers_mbid_then_track_id_then_artist_title_album() {
        let k1 = remote_acquire_key(
            Some("11111111-1111-1111-1111-111111111111"),
            Some("deezer:track:100"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            Some("Agents of Fortune"),
        );
        let k2 = remote_acquire_key(
            Some("22222222-2222-2222-2222-222222222222"),
            Some("deezer:track:100"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            Some("Greatest Hits"),
        );
        assert_ne!(k1, k2);
        assert_eq!(k1, "mbid:11111111-1111-1111-1111-111111111111");

        let deezer_a = remote_acquire_key(
            Some(""),
            Some("deezer:track:101"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            Some("Agents of Fortune"),
        );
        let deezer_b = remote_acquire_key(
            None,
            Some("deezer:track:202"),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            Some("Agents of Fortune"),
        );
        assert_ne!(deezer_a, deezer_b);
        assert_eq!(deezer_a, "id:deezer:track:101");

        let fallback_a = remote_acquire_key(
            None,
            Some("  "),
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            Some("Agents of Fortune"),
        );
        let fallback_b = remote_acquire_key(
            None,
            None,
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
            Some("Greatest Hits"),
        );
        assert_ne!(fallback_a, fallback_b);
        assert_eq!(
            fallback_a,
            "blue öyster cult::(don't fear) the reaper::agents of fortune"
        );
    }

    #[test]
    fn acquired_track_matches_normalizes_accents_smart_quotes_and_remaster_tags() {
        assert!(acquired_track_matches(
            "Blue Öyster Cult",
            "(Don’t Fear) The Reaper (Remastered 2001)",
            "Blue Oyster Cult",
            "(Don't Fear) The Reaper",
        ));
        assert!(acquired_track_matches(
            "Hermanos Gutiérrez",
            "El Bueno y el Malo",
            "Hermanos Gutierrez",
            "El Bueno y el Malo - 2022 Remaster",
        ));
        assert!(!acquired_track_matches(
            "Blue Öyster Cult",
            "Godzilla",
            "Blue Öyster Cult",
            "(Don't Fear) The Reaper",
        ));
    }

    #[test]
    fn shared_http_client_builds_with_timeouts() {
        assert!(try_build_desktop_http_client().is_ok());
    }

    #[test]
    fn can_share_track_guards_owned_non_empty_tracks_only() {
        let owned = PlayerTrack {
            id: "song-123".into(),
            title: "Owned Song".into(),
            artist: "Artist".into(),
            album_id: None,
            album: Some("Album".into()),
            cover_art_url: None,
            cover_art_id: None,
            duration_secs: Some(210),
            is_discovery: false,
            is_seasonal: false,
            discovery_track_id: None,
            days_remaining: None,
            starred: false,
            rating: 0,
            codec_badge: None,
            suffix: None,
            content_type: None,
            is_offline_cached: false,
            reason_label: None,
            replay_gain: None,
            origin: QueueItemOrigin::Manual,
            untold: Default::default(),
        };
        assert!(can_share_track(&owned));

        let discovery = PlayerTrack {
            is_discovery: true,
            ..owned.clone()
        };
        assert!(!can_share_track(&discovery));

        let empty_id = PlayerTrack {
            id: "   ".into(),
            ..owned
        };
        assert!(!can_share_track(&empty_id));
    }

    #[test]
    fn format_core_share_error_unwraps_server_payload_and_maps_config_states() {
        let payload = serde_json::json!({
            "message": "Recipient does not accept shares",
            "code": 403
        })
        .to_string();
        assert_eq!(
            format_core_share_error(&CoreError::ServerHttp {
                status: 403,
                body: payload,
            }),
            "Recipient does not accept shares"
        );
        assert_eq!(
            format_core_share_error(&CoreError::NotConfigured("soulbeet_base_url")),
            "Connect a Soulbeet server in Settings to use Track Sharing."
        );
        assert_eq!(
            format_core_share_error(&CoreError::Offline("offline".into())),
            "Offline only is on. Go online first."
        );
        assert_eq!(
            format_core_share_error(&CoreError::InvalidInput("Select a recipient".into())),
            "Select a recipient"
        );
    }

    #[test]
    fn only_a_mix_without_a_local_playlist_opens_in_discover() {
        assert!(mix_opens_in_discover("mix:rainy_day", false));
        assert!(!mix_opens_in_discover("mix:rainy_day", true));
        assert!(!mix_opens_in_discover("pl-1", false));
        assert!(!mix_opens_in_discover("pl-1", true));
    }

    #[test]
    fn parse_server_error_message_suppresses_html_and_truncates_plain_text() {
        let html_502 = "<!DOCTYPE html><html><head><title>502 Bad Gateway</title></head><body><h1>502 Bad Gateway</h1><p>nginx/1.25</p></body></html>";
        let (msg, already) = parse_server_error_message(html_502, 502);
        assert_eq!(msg, "Server error (HTTP 502)");
        assert!(!already);
        assert!(!msg.contains('<'));

        let bare_tag = "  <html><body>Upstream down</body></html>";
        let (msg, already) = parse_server_error_message(bare_tag, 503);
        assert_eq!(msg, "Server error (HTTP 503)");
        assert!(!already);

        let embedded_html = "Proxy failure: <html><body>Bad Gateway</body></html>";
        let (msg, already) = parse_server_error_message(embedded_html, 502);
        assert_eq!(msg, "Server error (HTTP 502)");
        assert!(!already);

        let long_plain = "é".repeat(260);
        let (msg, already) = parse_server_error_message(&long_plain, 500);
        assert!(!already);
        let body_part = msg.strip_prefix("HTTP 500: ").expect("HTTP prefix");
        assert!(body_part.ends_with("..."));
        assert!(body_part.chars().count() <= 200);
    }

    #[test]
    fn parse_server_error_message_reads_the_clean_text_of_a_server_function_failure() {
        let body = serde_json::json!({
            "message": "error running server function: Discovery is not enabled (details: Some(\n    Object {\n        \"code\": String(\"invalid_input\"),\n    },\n))",
            "code": 409,
            "data": { "ServerError": {
                "message": "Discovery is not enabled",
                "code": 409,
                "details": { "code": "invalid_input", "message": "Discovery is not enabled" }
            }}
        })
        .to_string();
        let (msg, already) = parse_server_error_message(&body, 409);
        assert_eq!(msg, "Discovery is not enabled");
        assert!(!already);

        let running = serde_json::json!({
            "message": "error running server function: busy",
            "data": { "ServerError": {
                "message": "busy",
                "details": { "code": "already_running" }
            }}
        })
        .to_string();
        assert!(parse_server_error_message(&running, 409).1);
    }

    #[test]
    fn pending_acquire_event_buffer_buffers_and_replays_early_events_in_order() {
        let mut buf = PendingAcquireEventBuffer::default();
        let make_ev = |req_id: &str, stage: AcquireAndPlayStage| AcquireAndPlayEvent {
            request_id: req_id.to_string(),
            artist: "Boards of Canada".to_string(),
            title: "Roygbiv".to_string(),
            recording_mbid: None,
            stage,
        };

        let ev_importing = make_ev("req-fast", AcquireAndPlayStage::Importing);
        let ev_ready = make_ev(
            "req-fast",
            AcquireAndPlayStage::Ready {
                navidrome_song_id: Some("song-42".into()),
                codec: Some("FLAC".into()),
                is_lossy: false,
                already_owned: false,
                backend_id: Some("slskd".into()),
            },
        );
        let ev_manual = make_ev(
            "req-manual",
            AcquireAndPlayStage::NeedsManualChoice {
                search_id: "s-1".into(),
                results: vec![],
                best_score: 0.4,
                threshold: 0.7,
            },
        );
        let ev_failed = make_ev(
            "req-failed",
            AcquireAndPlayStage::Failed {
                failure: shared::failure::Failure::new(
                    shared::failure::FailureCode::MetadataNotFound,
                    shared::failure::Stage::SourceSearch,
                    shared::failure::RetryAdvice::NotRetryable,
                    "No matching sources found",
                ),
            },
        );

        buf.push(ev_importing.clone());
        buf.push(ev_ready.clone());
        buf.push(ev_manual.clone());
        buf.push(ev_failed.clone());
        assert_eq!(buf.len(), 3);

        // Taking replays buffered events for that request in FIFO order and clears only that entry.
        let replayed = buf.take("req-fast");
        assert_eq!(replayed, vec![ev_importing, ev_ready]);
        assert!(buf.take("req-fast").is_empty());
        assert_eq!(buf.len(), 2);

        assert_eq!(buf.take("req-manual"), vec![ev_manual]);
        assert_eq!(buf.take("req-failed"), vec![ev_failed]);
        assert_eq!(buf.len(), 0);
    }

    #[test]
    fn pending_acquire_event_buffer_enforces_fifo_cap() {
        let mut buf = PendingAcquireEventBuffer::default();
        for idx in 0..(MAX_PENDING_ACQUIRE_REQUESTS + 5) {
            buf.push(AcquireAndPlayEvent {
                request_id: format!("req-{idx}"),
                artist: "Artist".into(),
                title: format!("Track {idx}"),
                recording_mbid: None,
                stage: AcquireAndPlayStage::Indexing,
            });
        }
        assert_eq!(buf.len(), MAX_PENDING_ACQUIRE_REQUESTS);
        // Oldest 5 entries were evicted.
        for evicted in 0..5 {
            assert!(buf.take(&format!("req-{evicted}")).is_empty());
        }
        // Newest entry is retained and replayable.
        let latest = format!("req-{}", MAX_PENDING_ACQUIRE_REQUESTS + 4);
        assert_eq!(buf.take(&latest).len(), 1);
    }

    #[test]
    fn transfers_supervisor_guard_only_clears_matching_generation() {
        let gen_arc = Arc::new(AtomicU64::new(1));
        let running_arc = Arc::new(AtomicBool::new(true));

        {
            let _guard = TransfersSupervisorGuard {
                gen_arc: gen_arc.clone(),
                my_gen: 1,
                running_arc: running_arc.clone(),
            };
            // A newer supervisor generation supersedes gen 1 before gen 1 drops.
            gen_arc.store(2, Ordering::SeqCst);
        }
        assert!(
            running_arc.load(Ordering::SeqCst),
            "superseded generation must not clear the newer generation's running flag"
        );

        {
            let _guard = TransfersSupervisorGuard {
                gen_arc: gen_arc.clone(),
                my_gen: 2,
                running_arc: running_arc.clone(),
            };
        }
        assert!(
            !running_arc.load(Ordering::SeqCst),
            "active generation exiting must clear the running flag"
        );
    }

    #[test]
    fn format_imported_tracks_toast_coalesces_single_and_album_batches() {
        assert_eq!(format_imported_tracks_toast(&[]), "Added to your library");
        assert_eq!(
            format_imported_tracks_toast(&["   ".to_string()]),
            "Added to your library"
        );
        assert_eq!(
            format_imported_tracks_toast(&["Roygbiv".to_string()]),
            "Added \"Roygbiv\" to your library"
        );
        assert_eq!(
            format_imported_tracks_toast(&[
                "Track 1".to_string(),
                "Track 2".to_string(),
                "Track 3".to_string(),
            ]),
            "Added 3 tracks to your library"
        );
    }

    #[test]
    fn prioritize_remote_missing_song_ids_puts_target_and_neighbors_first() {
        let song_ids: Vec<String> = (0..60).map(|i| format!("song-{i}")).collect();
        let prioritized = prioritize_remote_missing_song_ids(
            &song_ids,
            |_| false,
            Some(40),
            Some("song-40"),
            25,
        );
        assert_eq!(prioritized.len(), 25);
        assert_eq!(prioritized[0], "song-40");
        assert_eq!(prioritized[1], "song-41");
        assert_eq!(prioritized[2], "song-39");
        assert_eq!(prioritized[3], "song-42");
        assert_eq!(prioritized[4], "song-38");

        // Works with start_index alone (no explicit target_song_id) and skips resolved neighbors.
        let resolved: HashSet<&str> = ["song-41", "song-39"].into_iter().collect();
        let prioritized_no_target = prioritize_remote_missing_song_ids(
            &song_ids,
            |id| resolved.contains(id),
            Some(40),
            None,
            25,
        );
        assert_eq!(prioritized_no_target.len(), 25);
        assert_eq!(prioritized_no_target[0], "song-40");
        assert_eq!(prioritized_no_target[1], "song-42");
        assert_eq!(prioritized_no_target[2], "song-38");

        // Without start_index or target_song_id, preserves sequential queue order up to cap.
        let sequential = prioritize_remote_missing_song_ids(&song_ids, |_| false, None, None, 25);
        assert_eq!(sequential.len(), 25);
        assert_eq!(sequential[0], "song-0");
        assert_eq!(sequential[24], "song-24");
    }

    #[test]
    fn desktop_config_deserializes_legacy_json_with_endless_defaults() {
        let legacy_json = r#"{
            "soulbeet_base_url": "https://music.example.com",
            "device_id": "desk-legacy",
            "device_name": "Legacy Desktop",
            "volume": 0.8
        }"#;
        let cfg: DesktopConfig = serde_json::from_str(legacy_json).expect("legacy json parses");
        assert!(cfg.endless_enabled);
        assert_eq!(cfg.endless_feel, EndlessFeel::Balanced);
        assert_eq!(cfg.endless_batch_size, 5);
        assert_eq!(cfg.endless_trigger_remaining, 2);
        assert!(!cfg.endless_include_discovery);

        let custom = EndlessSettings {
            enabled: false,
            feel: EndlessFeel::Adventurous,
            batch_size: 12,
            trigger_remaining: 4,
            include_discovery: true,
        };
        let mut updated = cfg;
        updated.apply_endless_settings(&custom);
        let roundtrip: DesktopConfig =
            serde_json::from_str(&serde_json::to_string(&updated).unwrap()).unwrap();
        assert_eq!(roundtrip.endless_settings(), custom);
    }

    #[test]
    fn endless_track_to_player_track_maps_origin_reason_art_and_replay_gain() {
        let endless = EndlessTrack {
            song_id: "s-42".into(),
            title: "Night Drive".into(),
            artist: "Chromatics".into(),
            album: Some("Kill for Love".into()),
            album_id: Some("alb-42".into()),
            cover_art_id: Some("cov-42".into()),
            duration: 245,
            rating: 5,
            starred: true,
            is_discovery: false,
            reason_label: "Similar sonic vibe".into(),
            replay_gain: Some(shared::replaygain::ReplayGainInfo {
                track_gain: Some(-6.4),
                album_gain: None,
                track_peak: Some(0.95),
                album_peak: None,
            }),
            score: 0.93,
            suffix: Some("flac".into()),
            content_type: Some("audio/flac".into()),
        };
        let cached: HashSet<String> = ["s-42".to_string()].into_iter().collect();
        let disc: HashMap<String, LocalDiscoveryTrack> = HashMap::new();

        let pt = endless_track_to_player_track(
            &endless,
            QueueItemOrigin::Endless,
            &cached,
            &disc,
        );
        assert_eq!(pt.id, "s-42");
        assert_eq!(pt.origin, QueueItemOrigin::Endless);
        assert_eq!(pt.reason_label.as_deref(), Some("Similar sonic vibe"));
        assert_eq!(pt.cover_art_url.as_deref(), Some("/cover-art/cov-42"));
        assert!(pt.is_offline_cached);
        assert!(pt.starred);
        assert_eq!(pt.rating, 5);
        assert_eq!(
            pt.replay_gain.as_ref().and_then(|rg| rg.track_gain),
            Some(-6.4)
        );
    }

    #[test]
    fn local_transport_supersedes_connect_hydration_but_enqueues_can_complete_together() {
        for cmd in [
            PlayerCommand::TogglePlayPause,
            PlayerCommand::Next,
            PlayerCommand::Previous,
            PlayerCommand::SelectQueueIndex(2),
            PlayerCommand::PlayTrack(PlayerTrack::default()),
            PlayerCommand::ClearQueue,
        ] {
            assert!(supersedes_connect_hydration(&cmd));
        }
        for cmd in [
            PlayerCommand::TrackEnded,
            PlayerCommand::SetVolume(0.5),
            PlayerCommand::EnqueueNextBatch(Vec::new()),
            PlayerCommand::EnqueueLastBatch(Vec::new()),
        ] {
            assert!(!supersedes_connect_hydration(&cmd));
        }
    }

    #[test]
    fn connect_snapshot_roundtrip_preserves_endless_flag() {
        let mut st = PlayerState::default();
        st.endless = false;
        let core_snap = build_connect_snapshot_from_state(&st, 0.0, 0.0, 1_700_000_000_000);
        assert!(!core_snap.endless);
        let shared_snap = core_snapshot_to_shared(&core_snap);
        assert!(!shared_snap.endless);
        let back_to_core = shared_snapshot_to_core(&shared_snap);
        assert!(!back_to_core.endless);

        st.endless = true;
        let core_on = build_connect_snapshot_from_state(&st, 0.0, 0.0, 1_700_000_000_000);
        assert!(core_on.endless);
        assert!(core_snapshot_to_shared(&core_on).endless);
    }

    pub(crate) fn test_client_config(dir: &Path) -> ClientConfig {
        ClientConfig {
            db_path: dir.join("desktop-test.db"),
            cache_dir: dir.join("cache"),
            cover_art_dir: dir.join("cover-art"),
            soulbeet_base_url: None,
            soulbeet_auth: None,
            navidrome: None,
            device_id: "test-dev".into(),
            device_name: "Test".into(),
            platform: CoreDevicePlatform::Desktop,
            offline_only: true,
            cache_policy: CachePolicy::default(),
        }
    }

    #[tokio::test]
    async fn restore_fetches_missing_proxy_credentials_before_first_remote_load() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let tmp = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut cfg = test_client_config(tmp.path());
        cfg.offline_only = false;
        cfg.soulbeet_base_url = Some(base.clone());
        cfg.soulbeet_auth = Some(SoulbeetAuth::SessionCookie("startup".into()));
        let core = SoulbeetCore::init(cfg).await.unwrap();
        let server = tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(client.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
            assert!(request.starts_with("get /api/client/bootstrap "));
            assert!(request.contains("\r\ncookie: auth_token=startup\r\n"));
            let body = serde_json::json!({
                "user_id":"1", "username":"user", "is_admin":false,
                "navidrome": {
                    "base_url":"/api/navidrome-proxy", "username":"user",
                    "subsonic_salt":"", "subsonic_token":"",
                    "api_version":"1.16.1", "client_name":"Soulbeet"
                }
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            client.write_all(response.as_bytes()).await.unwrap();
        });
        let source = resolve_desktop_source(&core, "song-1").await.unwrap();
        server.await.unwrap();
        let PlaybackSource::RemoteStream { url, headers, .. } = source else {
            panic!("expected remote stream");
        };
        assert!(url.starts_with(&format!("{base}/api/navidrome-proxy/rest/stream?")));
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].1, "auth_token=startup");
    }

    fn song(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            duration_secs: Some(180),
            ..Default::default()
        }
    }

    #[test]
    fn undo_of_an_earlier_song_leaves_an_ended_queue_waiting_for_endless() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut state = PlayerState::default();
            state.endless = true;
            state.hydrate_restored_session(vec![song("earlier"), song("last")], 1, PlaybackStatus::Paused);
            let mut state = Signal::new(state);
            let player = PlayerContext::new(
                state,
                Signal::new(180.0),
                Signal::new(180.0),
                Memo::new(|| false),
                Callback::new(|_| ()),
            );
            let awaited = Signal::new(true);
            assert!(!go_on_after_the_end(player, awaited));
            assert!(*awaited.peek(), "the songs of Endless are still to come");

            let mut more = song("more");
            more.origin = QueueItemOrigin::Endless;
            state.write().queue.push(more);
            assert!(go_on_after_the_end(player, awaited));
            assert_eq!(player.current_track().unwrap().id, "more");
            assert!(!*awaited.peek());
        });
    }

    #[test]
    fn delayed_gapless_event_rechecks_queue_order_and_load_generation() {
        let mut state = PlayerState::default();
        state.hydrate_restored_session(
            vec![song("a"), song("b"), song("c")],
            0,
            PlaybackStatus::Playing,
        );
        assert_eq!(next_gapless_id(&state), Some("b"));
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(1), &mut 0.0, &mut 0.0);
        assert_eq!(
            reconcile_track_end(&state, 4, 4, Some("b")),
            TrackEndAction::StopAndReload
        );
        assert_eq!(
            reconcile_track_end(&state, 4, 4, Some("c")),
            TrackEndAction::Advance
        );
        assert_eq!(reconcile_track_end(&state, 4, 4, None), TrackEndAction::End);
        for id in [Some("b"), Some("c"), None] {
            assert_eq!(reconcile_track_end(&state, 5, 4, id), TrackEndAction::Ignore);
        }
        state.repeat = RepeatMode::One;
        assert_eq!(next_gapless_id(&state), Some("a"));
        assert_eq!(
            reconcile_track_end(&state, 4, 4, Some("c")),
            TrackEndAction::StopAndReload
        );
        state.repeat = RepeatMode::Off;
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(1), &mut 0.0, &mut 0.0);
        assert_eq!(next_gapless_id(&state), None);
        assert_eq!(
            reconcile_track_end(&state, 4, 4, Some("c")),
            TrackEndAction::StopAndReload
        );
    }

    #[test]
    fn gapless_refill_and_shortcuts_can_write_the_player_immediately() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut state = PlayerState::default();
            state.endless = true;
            state.hydrate_restored_session(
                vec![song("a"), song("b"), song("c"), song("d")],
                0,
                PlaybackStatus::Playing,
            );
            let player = PlayerContext::new(
                Signal::new(state),
                Signal::new(179.0),
                Signal::new(180.0),
                Memo::new(|| false),
                Callback::new(|_| ()),
            );
            if let Some(track) = DesktopStudio::advance_gapless_track(player, PlaybackStatus::Playing) {
                assert_eq!(track.id, "b");
                player.state_signal().write().apply_local_command(
                    &PlayerCommand::SetEndlessLoading(true),
                    &mut 0.0,
                    &mut 180.0,
                );
            }
            if let Some(track) = player.current_track() {
                player.state_signal().write().apply_curation_update(
                    &track.id,
                    Some(true),
                    Some(5),
                    true,
                );
            }
            let state = player.snapshot();
            assert!(state.endless_loading);
            assert_eq!(state.remaining_tracks_after_current(), 2);
            assert!(state.queue[1].starred);
            assert_eq!(state.queue[1].rating, 5);
        });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn desktop_session_preserves_paused_edits_and_clears_after_pending_saves() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(
            SoulbeetCore::init(test_client_config(tmp.path()))
                .await
                .unwrap(),
        );
        let writes = Arc::new(SessionWrites::default());
        let mut state = PlayerState::default();
        state.hydrate_restored_session(vec![song("a"), song("b")], 1, PlaybackStatus::Playing);
        let (mut pos, mut dur) = (18.0, 180.0);
        for cmd in [
            PlayerCommand::TogglePlayPause,
            PlayerCommand::Seek(42.125),
            PlayerCommand::EnqueueNext(song("c")),
            PlayerCommand::RemoveFromQueue(0),
        ] {
            state.apply_local_command(&cmd, &mut pos, &mut dur);
            writes
                .submit(core.clone(), desktop_session(&state, pos))
                .await
                .unwrap();
        }
        let saved = core.load_playback_session().await.unwrap().unwrap();
        assert_eq!(saved.queue_track_ids, ["b", "c"]);
        assert_eq!(saved.current_index, 0);
        assert_eq!(saved.position_ms, 42_125);
        assert!(!saved.is_playing);
        let mut restored = PlayerState::default();
        let (track, resume) =
            restore_desktop_session(&mut restored, &saved, |id| Some(song(id))).unwrap();
        assert_eq!((track.id.as_str(), resume), ("b", 42.125));
        assert_eq!(restored.status, PlaybackStatus::Paused);

        let guard = writes.writer.lock().await;
        let previous = writes.submit(core.clone(), saved);
        state.apply_local_command(&PlayerCommand::ClearQueue, &mut pos, &mut dur);
        let saved = writes.saved();
        let clear = writes.submit(core.clone(), desktop_session(&state, pos));
        drop(guard);
        writes.finish(|| Some(clear));
        writes.finish(|| panic!("termination and window close must drain the session only once"));
        previous.await.unwrap();
        assert!(saved.await);
        core.pool().close().await;
        let reopened = SoulbeetCore::init(test_client_config(tmp.path()))
            .await
            .unwrap();
        let empty = reopened.load_playback_session().await.unwrap().unwrap();
        assert!(empty.queue_track_ids.is_empty());
        assert_eq!(empty.position_ms, 0);
        assert!(!empty.is_playing);
    }

    #[test]
    fn desktop_session_keeps_progress_if_playback_stalls_before_quit() {
        let mut state = PlayerState::default();
        state.hydrate_restored_session(vec![song("a")], 0, PlaybackStatus::Playing);
        assert!(needs_exit_checkpoint(&state.status));
        state.status = PlaybackStatus::Buffering;
        assert!(needs_exit_checkpoint(&state.status));
        let saved = desktop_session(&state, 18.5);
        assert_eq!(saved.position_ms, 18_500);
        assert!(saved.is_playing);
        assert!(!needs_exit_checkpoint(&PlaybackStatus::Loading));
        assert!(!needs_exit_checkpoint(&PlaybackStatus::Paused));
        assert!(!needs_exit_checkpoint(&PlaybackStatus::Idle));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn desktop_session_shutdown_persists_the_last_playing_position_once() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(
            SoulbeetCore::init(test_client_config(tmp.path()))
                .await
                .unwrap(),
        );
        let writes = Arc::new(SessionWrites::default());
        let mut state = PlayerState::default();
        state.hydrate_restored_session(vec![song("a"), song("b")], 1, PlaybackStatus::Playing);
        let previous = writes.submit(core.clone(), desktop_session(&state, 10.0));
        for position in [18.5, 0.0] {
            writes.finish(|| Some(writes.submit(core.clone(), desktop_session(&state, position))));
        }
        previous.await.unwrap();
        assert_eq!(writes.revision.load(Ordering::SeqCst), 2);
        let saved = core.load_playback_session().await.unwrap().unwrap();
        assert_eq!(saved.queue_track_ids, ["a", "b"]);
        assert_eq!(saved.current_index, 1);
        assert_eq!(saved.position_ms, 18_500);
        assert!(saved.is_playing);
        core.pool().close().await;
    }

    #[test]
    fn restored_shuffle_and_endless_follow_occurrences_after_library_changes() {
        let mut state = PlayerState::default();
        state.shuffle = true;
        let mut repeat = song("b");
        repeat.origin = QueueItemOrigin::Endless;
        state.hydrate_restored_session_with_shuffle_order(
            vec![song("gone"), song("b"), song("c"), repeat],
            3,
            PlaybackStatus::Playing,
            Some(&[2, 0, 1, 3]),
        );
        let saved = desktop_session(&state, 0.25);
        let mut restored = PlayerState::default();
        let (_, pos) = restore_desktop_session(&mut restored, &saved, |id| {
            (id != "gone").then(|| song(id))
        })
        .unwrap();
        assert_eq!(pos, 0.25);
        assert_eq!(restored.queue_index, Some(2));
        assert_eq!(restored.shuffle_order_snapshot(), vec![1, 0, 2]);
        assert_eq!(restored.queue[0].origin, QueueItemOrigin::Manual);
        assert_eq!(restored.queue[2].origin, QueueItemOrigin::Endless);
        let (track, pos) = restore_desktop_session(&mut restored, &saved, |id| {
            (id == "c").then(|| song(id))
        })
        .unwrap();
        assert_eq!((track.id.as_str(), pos), ("c", 0.0));
    }

    #[test]
    fn missing_song_resumes_at_the_next_shuffled_slot_or_the_previous_at_the_end() {
        let mut state = PlayerState::default();
        state.shuffle = true;
        for order in [[1, 0, 2], [2, 0, 1]] {
            state.hydrate_restored_session_with_shuffle_order(
                vec![song("a"), song("gone"), song("c")],
                1,
                PlaybackStatus::Playing,
                Some(&order),
            );
            let saved = desktop_session(&state, 42.0);
            let (track, pos) =
                restore_desktop_session(&mut state, &saved, |id| (id != "gone").then(|| song(id)))
                    .unwrap();
            assert_eq!((track.id.as_str(), pos), ("a", 0.0));
            assert!(state.shuffle);
        }
    }

    #[tokio::test]
    async fn offline_desktop_resume_excludes_missing_and_truncated_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(test_client_config(tmp.path()))
            .await
            .unwrap();
        let mut state = PlayerState::default();
        state.hydrate_restored_session(
            vec![song("uncached"), song("short"), song("gone"), song("full")],
            0,
            PlaybackStatus::Playing,
        );
        let saved = desktop_session(&state, 9.0);
        for id in &saved.queue_track_ids {
            sqlx::query(
                "INSERT INTO tracks (id, title, artist_name, album_name, album_id, updated_at) \
                 VALUES (?, 'Song', 'Band', 'LP', 'lp', 1)",
            )
            .bind(id)
            .execute(core.pool())
            .await
            .unwrap();
            if id == "uncached" {
                continue;
            }
            let path = tmp.path().join(id);
            std::fs::write(&path, b"fLaC").unwrap();
            core.cache()
                .register_cached_file(id, &path, "flac", None, 4, false, None, 1)
                .await
                .unwrap();
            match id.as_str() {
                "short" => std::fs::write(&path, b"fL").unwrap(),
                "gone" => std::fs::remove_file(&path).unwrap(),
                _ => {}
            }
        }
        let album = load_tracks_for_album(&core, "lp").await;
        let (playable, _) = collection_queue(album, true, 0);
        assert_eq!(playable.len(), 1);
        assert_eq!(playable[0].id, "full");
        let tracks = load_session_tracks(&core, &saved.queue_track_ids)
            .await
            .unwrap();
        let (track, pos) =
            restore_desktop_session(&mut state, &saved, |id| tracks.get(id).cloned()).unwrap();
        assert_eq!((track.id.as_str(), pos), ("full", 0.0));
        assert_eq!(state.queue.len(), 1);
        core.set_offline_only(false);
        let tracks = load_session_tracks(&core, &saved.queue_track_ids)
            .await
            .unwrap();
        assert_eq!(tracks.len(), 4);
        assert!(!tracks["short"].is_offline_cached);
    }

    async fn pinned_album_fixture() -> (
        tempfile::TempDir,
        SoulbeetCore,
        PinTarget,
        tokio::net::TcpListener,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = test_client_config(tmp.path());
        cfg.offline_only = false;
        cfg.navidrome = Some(NavidromeCredentials {
            base_url: format!("http://{}", listener.local_addr().unwrap()),
            username: "test".into(),
            subsonic_salt: "test".into(),
            subsonic_token: "test".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        });
        let core = SoulbeetCore::init(cfg).await.unwrap();
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_id, album_name, updated_at) \
             VALUES ('a','A','Band','lp','LP',1), ('b','B','Band','lp','LP',1)",
        )
        .execute(core.pool())
        .await
        .unwrap();
        let album = PinTarget::Album("lp".into());
        let missing = core.pin(&album).await.unwrap();
        assert_eq!(missing.len(), 2);
        (tmp, core, album, listener)
    }

    #[tokio::test]
    async fn offline_artist_detail_checks_files_before_limiting_tracks_and_albums() {
        let tmp = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(test_client_config(tmp.path()))
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO artists (id, name, updated_at) VALUES ('a','Alpha',1);
             INSERT INTO albums (id, name, artist_id, artist_name, updated_at) VALUES
                ('lost','A','a','Alpha',1), ('short','B','a','Alpha',1),
                ('guest','C','a','Alpha',1), ('solo','D','a','Alpha',1),
                ('other','E','b','Beta',1);
             WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n < 250)
             INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, updated_at)
                SELECT 'missing-' || n, 'Gone', 'a', 'Alpha', 'lost', 'A', 1 FROM seq;
             INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, updated_at) VALUES
                ('cut','Cut','a','Alpha','short','B',1),
                ('guest','Guest','b','Beta','guest','C',1),
                ('solo','Solo','a','Alpha','solo','D',1),
                ('duet','Duet','a','Alpha & Beta','other','E',1);",
        )
        .execute(core.pool())
        .await
        .unwrap();
        for id in ["guest", "solo", "duet"] {
            std::fs::write(tmp.path().join(id), b"fLaC").unwrap();
        }
        std::fs::write(tmp.path().join("cut"), b"fL").unwrap();
        sqlx::query(
            "INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, downloaded_at, last_accessed_at)
             SELECT id, ? || id, 'flac', 4, 1, 1 FROM tracks",
        )
        .bind(format!("{}/", tmp.path().display()))
        .execute(core.pool())
        .await
        .unwrap();

        let (_, albums, tracks) = load_artist_detail(&core, "a", true).await.unwrap();
        let album_ids: Vec<_> = albums.iter().map(|(a, _)| a.id.as_str()).collect();
        let track_ids: Vec<_> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(album_ids, ["guest", "solo"]);
        assert_eq!(track_ids, ["solo", "duet"]);
        assert!(tracks.iter().all(|t| t.is_offline_cached));

        let (_, albums, tracks) = load_artist_detail(&core, "a", false).await.unwrap();
        assert_eq!(albums.len(), 4);
        assert_eq!(tracks.len(), 250);
        assert!(tracks.iter().all(|t| !t.is_offline_cached));
    }

    #[tokio::test]
    async fn album_artist_detail_tracks_the_primary_id_and_library_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(test_client_config(tmp.path()))
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO artists (id, name, updated_at) VALUES ('a','Alpha',1);
             INSERT INTO albums (id, name, artist_id, artist_name, updated_at) VALUES
                ('duet','Duet','a','Alpha & Beta',1), ('solo','Solo','a','Alpha',1),
                ('other','Other','b','Alpha',1);
             INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, updated_at) VALUES
                ('t1','Shine','a','Alpha & Beta','duet','Duet',1),
                ('t2','Dusk','a','Alpha','solo','Solo',1),
                ('t3','Rain','b','Alpha','other','Other',1);",
        )
        .execute(core.pool())
        .await
        .unwrap();
        let duet = core.get_album("duet").await.unwrap().unwrap();
        let artist_id = duet.artist_id.unwrap();
        let (artist, albums, tracks) = load_artist_detail(&core, &artist_id, false).await.unwrap();
        assert_eq!(artist.name, "Alpha");
        assert_eq!(albums.len(), 2);
        assert_eq!(
            (albums[0].0.id.as_str(), albums[1].0.id.as_str()),
            ("duet", "solo")
        );
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[1].id, "t2");
        assert!(!tracks[1].starred);
        sqlx::query("UPDATE tracks SET starred = 1 WHERE id = 't2'")
            .execute(core.pool())
            .await
            .unwrap();
        let (_, _, tracks) = load_artist_detail(&core, &artist_id, false).await.unwrap();
        assert!(tracks[1].starred);
    }

    fn mounted_album_detail() -> (VirtualDom, ScopeId, Signal<bool>) {
        use std::{cell::Cell, rc::Rc};

        #[component]
        fn Detail() -> Element {
            let detail = use_context::<Rc<Cell<Option<ScopeId>>>>();
            detail.set(Some(dioxus::core::current_scope_id()));
            rsx! {}
        }

        let detail = Rc::new(Cell::new(None::<ScopeId>));
        let mut dom = VirtualDom::new(|| {
            ui::use_decisions_provider();
            let showing = use_context::<Signal<bool>>();
            rsx! { if showing() { Detail {} } }
        });
        let showing = dom.in_scope(ScopeId::ROOT, || Signal::new(true));
        dom.provide_root_context(showing);
        dom.provide_root_context(detail.clone());
        dom.rebuild_in_place();
        (dom, detail.get().unwrap(), showing)
    }

    #[test]
    fn a_decision_is_answered_and_a_displaced_drop_shown_after_back() {
        let (mut dom, page, mut showing) = mounted_album_detail();
        let song = ui::song_ids(Some("discovery"), "song");
        let (decisions, mut drops, displaced) = dom.in_scope(ScopeId::APP, || {
            let decisions = consume_context::<Decisions>();
            assert!(decisions.begin(&song, SongDecision::Keep));
            let drop = |id: &str| PendingDropItem {
                song_id: id.into(),
                discovery_track_id: None,
                title: id.into(),
            };
            let mut queue = PendingDropQueue::default();
            queue.hide(drop("first"), Removal::Drop);
            queue.hide(drop("second"), Removal::Drop);
            (
                decisions,
                Signal::new(queue),
                drop("first"),
            )
        });
        let (release, wait) = tokio::sync::oneshot::channel();
        dom.in_scope(page, || {
            spawn_studio_task(drops, async move {
                wait.await.unwrap();
                decisions.end_kept(&song);
                drops.write().show(&displaced);
            });
        });
        dom.process_events();
        dom.in_scope(ScopeId::ROOT, || showing.set(false));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert!(dom.get_scope(page).is_none());
        release.send(()).unwrap();
        dom.process_events();
        dom.in_scope(ScopeId::APP, || {
            let song = ["song".to_string()];
            assert!(decisions.was_kept(&song) && !decisions.is_running(&song));
            assert!(!drops.peek().is_hidden("first"));
            assert!(drops.peek().is_hidden("second"));
        });
    }

    #[test]
    fn album_pin_and_download_survive_back() {
        use tokio::sync::oneshot;

        let (mut dom, page, mut showing) = mounted_album_detail();
        let downloads = dom.in_scope(ScopeId::APP, || {
            Signal::new(Arc::new(PinDownloads::default()))
        });
        let (release, wait) = oneshot::channel();
        let (complete, mut done) = oneshot::channel();
        dom.in_scope(page, || {
            spawn_studio_task(downloads, async move {
                assert_eq!(dioxus::core::current_scope_id(), downloads.origin_scope());
                spawn_studio_task(downloads, async move {
                    wait.await.unwrap();
                    complete.send(dioxus::core::current_scope_id()).unwrap();
                });
            });
        });
        dom.process_events();
        dom.in_scope(ScopeId::ROOT, || showing.set(false));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert!(dom.get_scope(page).is_none());
        release.send(()).unwrap();
        dom.process_events();
        assert_eq!(done.try_recv().unwrap(), ScopeId::APP);
    }

    #[test]
    fn a_change_of_a_playlist_ends_after_back_and_leaves_the_closed_page_alone() {
        for goes_back in [false, true] {
            let (mut dom, page, mut showing) = mounted_album_detail();
            let (account, mutating, mut changed, mut told) = dom.in_scope(ScopeId::APP, || {
                (
                    Signal::new(AccountTasks::default()),
                    Signal::new(false),
                    Signal::new(false),
                    Signal::new(false),
                )
            });
            let (answer, request) = tokio::sync::oneshot::channel();
            dom.in_scope(page, || {
                let on_success = while_mounted(Some(EventHandler::new(move |()| told.set(true))));
                run_playlist_change(account, mutating, async move {
                    request.await.unwrap();
                    changed.set(true);
                    on_success(());
                });
            });
            dom.process_events();
            dom.in_scope(ScopeId::APP, || assert!(*mutating.peek()));
            if goes_back {
                dom.in_scope(ScopeId::ROOT, || showing.set(false));
                dom.render_immediate(&mut dioxus::core::NoOpMutations);
                assert!(dom.get_scope(page).is_none());
            }
            answer.send(()).unwrap();
            dom.process_events();
            dom.process_events();
            dom.in_scope(ScopeId::APP, || {
                assert!(*changed.peek(), "back: {goes_back}");
                assert!(!*mutating.peek(), "back: {goes_back}");
                assert_eq!(*told.peek(), !goes_back);
            });
        }
    }

    async fn serve_download(listener: &tokio::net::TcpListener, before_reply: impl FnOnce()) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut lines = BufReader::new(&mut stream).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            if line.is_empty() {
                break;
            }
        }
        before_reply();
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\n\
                  Content-Length: 4\r\nConnection: close\r\n\r\nfLaC",
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn unpin_and_account_switch_stop_an_in_flight_collection() {
        for account_switch in [false, true] {
            let (_tmp, core, album, listener) = pinned_album_fixture().await;
            let downloads = PinDownloads::default();
            let _guard = downloads.serial.lock().await;
            let (result, ()) = tokio::join!(
                downloads.download_pinned_tracks(&core, &album, |_| {}),
                serve_download(&listener, || {
                    downloads.cancel((!account_switch).then_some(&album));
                })
            );
            assert!(result.unwrap().is_none());
            assert!(core.cache().list_offline_tracks().await.unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn album_download_stops_at_the_limit_and_resumes_only_missing_songs() {
        let (_tmp, core, album, listener) = pinned_album_fixture().await;
        let downloads = PinDownloads::default();
        let _guard = downloads.serial.lock().await;
        let mut policy = core.cache_policy().await;
        policy.max_bytes = 4;
        core.set_cache_policy(policy.clone()).await.unwrap();
        let (first, ()) = tokio::join!(
            downloads.download_pinned_tracks(&core, &album, |_| {}),
            serve_download(&listener, || {})
        );
        assert!(matches!(first, Err(CoreError::AudioStorageFull)));
        assert_eq!(core.cache_stats().await.unwrap().pinned_audio_bytes, 4);
        policy.max_bytes = 8;
        core.set_cache_policy(policy).await.unwrap();
        let (resumed, ()) = tokio::join!(
            downloads.download_pinned_tracks(&core, &album, |_| {}),
            serve_download(&listener, || {})
        );
        assert_eq!(resumed.unwrap(), Some((1, PendingPin::default())));
        assert_eq!(core.cache_stats().await.unwrap().pinned_audio_bytes, 8);
    }

    #[tokio::test]
    async fn album_download_protects_only_the_separately_pinned_song_after_unpin() {
        let (_tmp, core, album, listener) = pinned_album_fixture().await;
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                serve_download(&listener, || {}).await;
            }
        });
        let downloads = PinDownloads::default();
        let _guard = downloads.serial.lock().await;
        let mut lefts = Vec::new();
        let result = downloads
            .download_pinned_tracks(&core, &album, |left| lefts.push(left))
            .await
            .unwrap();
        assert_eq!(result, Some((2, PendingPin::default())));
        assert_eq!(lefts, [2, 1]);
        server.await.unwrap();
        core.pin(&PinTarget::Track("b".into())).await.unwrap();
        core.unpin(&album).await.unwrap();
        let pinned = core.cache_stats().await.unwrap().pinned_audio_bytes;
        let previous = core.cache_policy().await.max_bytes;
        assert!(pinned > 0);
        let too_low = CachePolicy {
            max_bytes: pinned - 1,
            ..Default::default()
        };
        assert!(matches!(
            core.set_cache_policy(too_low).await,
            Err(CoreError::AudioStorageFull)
        ));
        assert_eq!(core.cache_policy().await.max_bytes, previous);
        core.set_cache_policy(CachePolicy {
            max_bytes: pinned,
            ..Default::default()
        })
        .await
        .unwrap();
        let remaining: Vec<String> = sqlx::query_scalar("SELECT track_id FROM offline_downloads")
            .fetch_all(core.pool())
            .await
            .unwrap();
        assert_eq!(remaining, ["b"]);
    }

    #[test]
    fn picks_without_a_song_never_reach_the_player() {
        let pick = |song: &str, own: &str| PlayerTrack {
            id: song.to_string(),
            discovery_track_id: Some(own.to_string()),
            is_discovery: true,
            ..Default::default()
        };
        let picks = vec![pick("dt-1", "dt-1"), pick("song-2", "dt-2"), pick("", "dt-3"), pick("song-4", "dt-4")];
        let ready = vec![picks[1].clone(), picks[3].clone()];

        assert_eq!(picks.iter().map(has_song).collect::<Vec<_>>(), [false, true, false, true]);
        assert_eq!(collection_queue(picks.clone(), false, 3), (ready.clone(), 1));
        assert_eq!(collection_queue(picks.clone(), false, 0), (ready, 0));

        // A press on a pick that waits for its song starts no other one.
        let can_play = [0, 1, 2, 3, 4].map(|index| picks_can_play(&picks, Some(index)));
        assert_eq!(can_play, [false, true, false, true, false]);
        assert!(picks_can_play(&picks, None));
        assert!(!picks_can_play(&picks[2..3], None));
    }

    #[tokio::test]
    async fn only_a_confirmed_removal_asks_for_the_file_to_be_deleted() {
        let mut sent = Vec::new();
        for removal in [Removal::Delete, Removal::Drop, Removal::Hide] {
            let tmp = tempfile::tempdir().unwrap();
            let cfg = test_client_config(tmp.path());
            let core = SoulbeetCore::init(cfg).await.unwrap();
            let item = PendingDropItem {
                song_id: "song-1".into(),
                discovery_track_id: None,
                title: "Moth Lantern".into(),
            };
            enqueue_removal(&core, &item, removal).await.unwrap();
            for row in core.pending_outbox().await.unwrap() {
                sent.push(serde_json::from_str::<OutboxMutation>(&row.payload_json).unwrap());
            }
        }
        let song_id = String::from("song-1");
        let dropped = |confirm_delete| OutboxMutation::Drop {
            song_id: song_id.clone(),
            discovery_track_id: None,
            confirm_delete,
        };
        let hidden = [
            OutboxMutation::Star {
                song_id: song_id.clone(),
                starred: false,
                discovery_track_id: None,
            },
            OutboxMutation::Rate {
                song_id: song_id.clone(),
                rating: 1,
                discovery_track_id: None,
            },
        ];
        assert_eq!(sent[..2], [dropped(true), dropped(false)]);
        assert_eq!(sent[2..], hidden);
    }

    type Requests = Arc<std::sync::Mutex<Vec<(String, String)>>>;

    /// Keeps the path and body of every request. Without a reply to its path the caller waits forever.
    async fn curation_server(
        reply: impl Fn(&str) -> Option<(u16, serde_json::Value)> + Send + 'static,
    ) -> (String, Requests) {
        curation_server_after(reply, std::future::ready(())).await
    }

    async fn curation_server_after(
        reply: impl Fn(&str) -> Option<(u16, serde_json::Value)> + Send + 'static,
        before_first_reply: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> (String, Requests) {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
        let mut before_first_reply = Some(before_first_reply);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Requests::default();
        let log = seen.clone();
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((client, _)) = listener.accept().await {
                let mut client = tokio::io::BufReader::new(client);
                let (mut path, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    client.read_line(&mut line).await.unwrap();
                    let line = line.trim_end().to_ascii_lowercase();
                    if path.is_empty() {
                        path = line.split(' ').nth(1).unwrap().to_string();
                    } else if let Some(value) = line.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    } else if line.is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                client.read_exact(&mut body).await.unwrap();
                let answer = reply(&path);
                log.lock().unwrap().push((path, String::from_utf8(body).unwrap()));
                if let Some(wait) = before_first_reply.take() {
                    wait.await;
                }
                if let Some((status, reply)) = answer {
                    let reply = reply.to_string();
                    let answer = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                    client.write_all(answer.as_bytes()).await.unwrap();
                }
                open.push(client);
            }
        });
        (base, seen)
    }

    async fn signed_in(dir: &Path, base: &str) -> (Arc<SoulbeetCore>, AccountNotes) {
        let mut cfg = test_client_config(dir);
        cfg.offline_only = false;
        cfg.soulbeet_base_url = Some(base.into());
        cfg.soulbeet_auth = Some(SoulbeetAuth::Bearer("first".into()));
        let core = Arc::new(SoulbeetCore::init(cfg).await.unwrap());
        (core, RemovalFile::beside(&dir.join("config.json")).of(vec![base.into()]))
    }

    fn leaving_song(id: &str) -> PendingDropItem {
        PendingDropItem {
            song_id: id.into(),
            discovery_track_id: None,
            title: id.into(),
        }
    }

    // Nothing listens on this port any more.
    async fn unreachable_server() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    }

    #[tokio::test]
    async fn closing_sends_a_confirmed_deletion_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let (base, asked) = curation_server(|_| Some((200, serde_json::json!({})))).await;
        let (core, left) = signed_in(tmp.path(), &base).await;
        let last = |id, removal, may_send| {
            send_last_removal(core.clone(), left.clone(), leaving_song(id), removal, may_send)
        };
        last("deleted", Removal::Delete, true).await;
        last("dropped", Removal::Drop, true).await;

        let seen = asked.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|(path, _)| path == "/api/curation/drop"));
        assert!(seen[0].1.contains("\"deleted\"") && seen[0].1.contains("\"confirm_delete\":true"));
        assert!(seen[1].1.contains("\"dropped\"") && seen[1].1.contains("\"confirm_delete\":false"));
        assert!(left.all().is_empty());
        assert!(core.pending_outbox().await.unwrap().is_empty());

        // Someone else is signed in by now: it is only written down for the listener who pressed.
        last("late", Removal::Delete, false).await;
        assert_eq!(left.all().len(), 1);
        assert_eq!(asked.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn the_next_start_sends_a_drop_and_only_tells_about_a_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let base = unreachable_server().await;
        let (core, left) = signed_in(tmp.path(), &base).await;
        for (id, removal) in [("deleted", Removal::Delete), ("dropped", Removal::Drop)] {
            let item = leaving_song(id);
            send_last_removal(core.clone(), left.clone(), item, removal, true).await;
        }
        assert!(core.pending_outbox().await.unwrap().is_empty(), "the outbox would carry it out");

        take_up_drops(&core, &left).await;
        let queued = core.pending_outbox().await.unwrap();
        assert_eq!(queued.len(), 1);
        assert!(queued[0].payload_json.contains("dropped"));

        assert!(lost(&core, &left, &base).await.is_empty());
        assert_eq!(left.all().len(), 1, "it is told as soon as the server answers");
    }

    async fn lost(core: &SoulbeetCore, left: &AccountNotes, base: &str) -> Vec<(PendingDropItem, Removal)> {
        let until = tokio::time::Instant::now() + LEAVE_LIMIT;
        lost_removals(core, &asking(base), left, until).await
    }

    fn asking(base: &str) -> RemovalServer {
        RemovalServer { client: reqwest::Client::new(), base: base.into(), auth: None }
    }

    fn still_there(can_delete: bool) -> Option<(u16, serde_json::Value)> {
        let preview = DeleteGuardPreview {
            can_delete,
            ..fail_closed_guard_preview("a".into(), String::new())
        };
        Some((200, serde_json::to_value(preview).unwrap()))
    }

    fn unknown_song() -> Option<(u16, serde_json::Value)> {
        let failure = shared::failure::Failure::new(
            shared::failure::FailureCode::UnknownHandle,
            shared::failure::Stage::Input,
            shared::failure::RetryAdvice::NotRetryable,
            "Song not found",
        );
        Some((409, serde_json::json!({ "message": "", "code": 409, "data": {
            "ServerError": { "message": "", "code": 409, "details": failure }
        }})))
    }

    #[tokio::test]
    async fn a_deletion_is_only_called_lost_while_the_song_is_there() {
        let cases = [
            (still_there(true), 1, 1),
            (still_there(false), 0, 1),
            (unknown_song(), 0, 0),
            (Some((503, serde_json::json!({}))), 0, 1),
        ];
        for (reply, told, noted) in cases {
            let tmp = tempfile::tempdir().unwrap();
            let (base, _) = curation_server(move |_| reply.clone()).await;
            let (core, left) = signed_in(tmp.path(), &base).await;
            left.remember(&leaving_song("a"), Removal::Delete);
            let lost = lost(&core, &left, &base).await;
            assert_eq!((lost.len(), left.all().len()), (told, noted));
        }
    }

    #[tokio::test]
    async fn a_deletion_stays_written_down_until_the_server_has_answered() {
        let tmp = tempfile::tempdir().unwrap();
        let is_down = Arc::new(AtomicBool::new(true));
        let down = is_down.clone();
        let (base, _) = curation_server(move |path| match path {
            "/api/curation/drop" if down.load(Ordering::SeqCst) => Some((503, serde_json::json!({}))),
            "/api/curation/drop" => Some((200, serde_json::json!({}))),
            _ => still_there(true),
        })
        .await;
        let (core, left) = signed_in(tmp.path(), &base).await;
        let (deleted, dropped) = (leaving_song("deleted"), leaving_song("dropped"));
        hand_over(&core, &left, &deleted, Removal::Delete).await.unwrap();
        hand_over(&core, &left, &dropped, Removal::Drop).await.unwrap();
        assert_eq!(left.all(), [(deleted.clone(), Removal::Delete)]);

        core.drain_outbox().await.unwrap();
        forget_if_answered(&core, &left, &deleted).await;
        assert_eq!(left.all().len(), 1);
        assert!(lost(&core, &left, &base).await.is_empty(), "it is still on its way");

        is_down.store(false, Ordering::SeqCst);
        core.drain_outbox_last(&AtomicBool::new(false)).await.unwrap();
        forget_if_answered(&core, &left, &deleted).await;
        assert!(left.all().is_empty());
    }

    #[tokio::test]
    async fn a_server_that_was_away_is_asked_about_a_deletion_when_it_is_back() {
        let tmp = tempfile::tempdir().unwrap();
        let is_away = Arc::new(AtomicBool::new(true));
        let away = is_away.clone();
        let (base, _) = curation_server(move |path| match path {
            _ if away.load(Ordering::SeqCst) => Some((503, serde_json::json!({}))),
            path if path.starts_with("/api/curation/") => still_there(true),
            path if path.starts_with("/rest/") => Some(empty_library()),
            _ => Some((404, serde_json::json!({}))),
        })
        .await;
        let (core, left) = signed_in(tmp.path(), &base).await;
        core.set_navidrome_credentials(music_sign_in(&base)).await;
        left.remember(&leaving_song("a"), Removal::Delete);
        let dom = VirtualDom::new(|| rsx! {});
        let (bootstrap, account, status) = dom.in_scope(ScopeId::ROOT, || {
            let account = Signal::new(AccountTasks::default());
            (Signal::new(None), account, Signal::new(SyncUiStatus::default()))
        });
        let config = DesktopConfig::default();
        let told = std::cell::RefCell::new(Vec::new());
        let sync = || {
            let tell = async {
                let lost = lost(&core, &left, &base).await;
                told.borrow_mut().extend(lost);
            };
            async {
                let sync = silent_sync::sync_quietly(&core, &config, bootstrap, account, status, || true);
                if matches!(sync.await, Ok(true)) {
                    tell.await;
                }
            }
        };

        sync().await;
        assert!(told.borrow().is_empty());
        is_away.store(false, Ordering::SeqCst);
        sync().await;
        assert_eq!(*told.borrow(), [(leaving_song("a"), Removal::Delete)]);
    }

    fn music_sign_in(base: &str) -> NavidromeCredentials {
        NavidromeCredentials {
            base_url: base.into(),
            username: "listener".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "token".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        }
    }

    fn empty_library() -> (u16, serde_json::Value) {
        let library = serde_json::json!({
            "status": "ok", "artists": {}, "albumList2": {}, "playlists": {}, "starred2": {},
            "genres": {}, "searchResult3": {},
        });
        (200, serde_json::json!({ "subsonic-response": library }))
    }

    #[tokio::test]
    async fn a_play_that_is_on_its_way_at_the_limit_is_not_sent_again() {
        let tmp = tempfile::tempdir().unwrap();
        let (received, first) = std::sync::mpsc::channel();
        let (base, seen) = curation_server_after(|_| Some(empty_library()), async move {
            received.send(()).unwrap();
            // Answer just after the deadline, inside the grace period for the current play.
            tokio::time::sleep(LEAVE_LIMIT + LAST_ANSWER / 2).await;
            tokio::time::resume();
        })
        .await;
        let mut cfg = test_client_config(tmp.path());
        cfg.offline_only = false;
        cfg.navidrome = Some(music_sign_in(&base));
        let core = SoulbeetCore::init(cfg).await.unwrap();
        for song_id in ["first", "second"] {
            let play = OutboxMutation::Scrobble {
                song_id: song_id.into(),
                submission: true,
                played_at_unix: Utc::now().timestamp(),
            };
            core.enqueue_mutation(play).await.unwrap();
        }
        // A blocking task keeps Tokio's paused clock from jumping to the deadline
        // while SQLite and the socket are getting the first request to the server.
        tokio::time::pause();
        let started = tokio::task::spawn_blocking(move || first.recv_timeout(Duration::from_secs(10)));
        drain_until(&core, tokio::time::Instant::now() + LEAVE_LIMIT).await;
        started.await.unwrap().expect("the server never received the first play");

        assert_eq!(seen.lock().unwrap().len(), 1, "nothing new starts after the limit");
        let waiting = core.pending_outbox().await.unwrap();
        assert_eq!(waiting.iter().map(|row| row.song_id.as_str()).collect::<Vec<_>>(), ["second"]);
    }

    #[tokio::test]
    async fn signing_out_sends_what_is_open_while_the_sign_in_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let (base, seen) = curation_server(|_| Some((200, serde_json::json!({})))).await;
        let (core, left) = signed_in(tmp.path(), &base).await;
        let item = leaving_song("deleted");
        let leaving = send_last_removal(core.clone(), left.clone(), item, Removal::Delete, true);
        let given_up = end_removals(&core, leaving, &asking(&base), &left).await;
        assert!(given_up.known.is_empty() && given_up.others == 0);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn signing_out_gives_up_removals_only_and_counts_each_of_them_once() {
        for (answer, known) in [(still_there(true), 1), (unknown_song(), 0)] {
            let tmp = tempfile::tempdir().unwrap();
            let (base, _) = curation_server(move |path| match path {
                path if path.contains("guard-preview") => answer.clone(),
                _ => Some((503, serde_json::json!({}))),
            })
            .await;
            let (core, left) = signed_in(tmp.path(), &base).await;
            let deleted = leaving_song("deleted");
            hand_over(&core, &left, &deleted, Removal::Delete).await.unwrap();
            for id in ["one", "two"] {
                hand_over(&core, &left, &leaving_song(id), Removal::Drop).await.unwrap();
            }
            hand_over(&core, &left, &leaving_song("three"), Removal::Hide).await.unwrap();

            let given_up = end_removals(&core, async {}, &asking(&base), &left).await;
            assert_eq!((given_up.known.len(), given_up.others), (known, 2));
            let kept = core.pending_outbox().await.unwrap();
            assert_eq!(kept.iter().map(|row| row.kind.as_str()).collect::<Vec<_>>(), ["star", "rate"]);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn signing_out_takes_two_seconds_at_most_and_calls_nothing_lost_without_an_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let (base, _) = curation_server(|_| None).await;
        let (core, left) = signed_in(tmp.path(), &base).await;
        let started = Instant::now();
        let work = |item, removal| {
            let work = send_last_removal(core.clone(), left.clone(), item, removal, true);
            async move { drop(tokio::time::timeout(LEAVE_LIMIT, work).await) }
        };
        let (deleted, dropped) = (leaving_song("deleted"), leaving_song("dropped"));
        let open = [work(deleted.clone(), Removal::Delete), work(dropped.clone(), Removal::Drop)];
        let leaving = async { drop(futures::future::join_all(open).await) };
        let given_up = end_removals(&core, leaving, &asking(&base), &left).await;
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!((given_up.known.as_slice(), given_up.others), (&[(dropped, Removal::Drop)][..], 0));
        assert!(left.all().contains(&(deleted, Removal::Delete)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn waiting_hearts_go_out_when_the_same_listener_signs_in_again_and_never_for_another() {
        let tmp = tempfile::tempdir().unwrap();
        let is_away = Arc::new(AtomicBool::new(false));
        let away = is_away.clone();
        let (base, seen) = curation_server(move |path| match path {
            _ if away.load(Ordering::SeqCst) => None,
            path if path.starts_with("/rest/") => Some(empty_library()),
            _ => Some((200, serde_json::json!({}))),
        })
        .await;
        let sign_in = |listener: &str| {
            let config = DesktopConfig {
                soulbeet_base_url: Some(base.clone()),
                auth_token: Some(listener.into()),
                auth_kind: DesktopAuthKind::Bearer,
                ..Default::default()
            };
            let client = ClientConfig {
                soulbeet_base_url: Some(base.clone()),
                soulbeet_auth: config.soulbeet_auth(),
                navidrome: Some(music_sign_in(&base)),
                offline_only: false,
                ..test_client_config(tmp.path())
            };
            async move {
                let core = config.open_library(client).await.unwrap().0;
                // As the studio does after every sign-in.
                core.drain_outbox().await.unwrap();
                core.sync_now(false).await.unwrap();
                (core, config.account())
            }
        };
        let hearts = || {
            let seen = seen.lock().unwrap();
            let hearts = seen.iter().filter(|(path, _)| path == "/api/curation/star");
            hearts.map(|(_, body)| body.clone()).collect::<Vec<_>>()
        };

        let (core, account) = sign_in("anna").await;
        let left = RemovalFile::beside(&tmp.path().join("config.json")).of(vec![account]);
        let on = |song_id: &str| OutboxMutation::Star {
            song_id: song_id.into(),
            starred: true,
            discovery_track_id: None,
        };
        core.enqueue_mutation(on("off")).await.unwrap();
        core.drain_outbox().await.unwrap();
        assert_eq!(hearts().len(), 1, "the server has this heart");
        is_away.store(true, Ordering::SeqCst);
        core.enqueue_mutation(on("pressed")).await.unwrap();
        core.take_heart_off_with_undo("off").await.unwrap();
        // Nobody heard of this heart, so once it is off again there is nothing to say.
        core.enqueue_mutation(on("never sent")).await.unwrap();
        core.take_heart_off_with_undo("never sent").await.unwrap();
        let waiting = core.pending_outbox().await.unwrap();
        assert_eq!(waiting.iter().map(|row| row.song_id.as_str()).collect::<Vec<_>>(), ["pressed", "off"]);
        hand_over(&core, &left, &leaving_song("dropped"), Removal::Drop).await.unwrap();
        let leaving = async { core.send_heart("off").await.unwrap() };
        let given_up = end_removals(&core, leaving, &asking(&base), &left).await;
        assert_eq!((given_up.known.len(), given_up.others), (0, 1), "only the Drop is given up");
        drop(core);
        is_away.store(false, Ordering::SeqCst);
        let sent = hearts().len();
        let asked = seen.lock().unwrap().len();

        let (core, _) = sign_in("ben").await;
        assert!(core.pending_outbox().await.unwrap().is_empty());
        assert_eq!(hearts().len(), sent, "another listener sends nothing of it");
        drop(core);

        let (core, _) = sign_in("anna").await;
        assert!(core.pending_outbox().await.unwrap().is_empty());
        let now = hearts().split_off(sent);
        assert_eq!(now.len(), 2, "{now:?}");
        for (song, starred) in [("pressed", true), ("off", false)] {
            let said = [format!("\"{song}\""), format!("\"starred\":{starred}")];
            assert!(now.iter().any(|body| said.iter().all(|part| body.contains(part))), "{song}: {now:?}");
        }
        let after = seen.lock().unwrap().split_off(asked);
        assert!(after.iter().all(|(path, _)| path != "/api/curation/drop"), "what was given up stays so");
    }

    #[tokio::test]
    async fn play_now_in_the_details_says_that_a_pick_has_no_song_and_changes_nothing() {
        let mut dom = VirtualDom::new(|| {
            let notices = ui::use_notices();
            rsx! { ui::FloatingNotice { notices } }
        });
        dom.rebuild_in_place();
        let mut press = |song: &str| {
            let sent = dom.in_scope(ScopeId::APP, || {
                let sent = CopyValue::new(Vec::new());
                let player = PlayerContext::new(
                    Signal::new(PlayerState::default()),
                    Signal::new(0.0),
                    Signal::new(0.0),
                    Memo::new(|| false),
                    Callback::new(move |command| {
                        let mut sent = sent;
                        sent.write().push(command);
                    }),
                );
                let pick = PlayerTrack {
                    id: song.to_string(),
                    discovery_track_id: Some("dt-1".to_string()),
                    ..Default::default()
                };
                play_inspected(consume_context(), player, pick);
                let sent = sent.peek().clone();
                sent
            });
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            (sent, dioxus_ssr::render(&dom))
        };
        for waiting in ["", "dt-1"] {
            let (sent, html) = press(waiting);
            assert!(sent.is_empty(), "{sent:?}");
            assert!(html.contains("ready yet."), "{html}");
        }
        let (sent, _) = press("song-1");
        assert!(matches!(sent.as_slice(), [PlayerCommand::PlayTrack(track)] if track.id == "song-1"), "{sent:?}");
    }

    #[tokio::test]
    async fn desktop_triage_excludes_seasonals_while_pending_map_retains_them() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = test_client_config(tmp.path());
        let core = SoulbeetCore::init(cfg).await.unwrap();

        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, artist, title, album, profile_slug, mix_slug, status, exclude_from_core_taste, updated_at) \
             VALUES \
                ('dt-roll', 'song-roll', 'Rolling Artist', 'Rolling Track', 'LP', 'Balanced', NULL, 'Pending', 0, 100), \
                ('dt-seas-slug', 'song-seas-slug', 'Winter Artist', 'Snow Track', 'Holiday', 'Balanced', 'winter_holiday', 'Pending', 1, 200), \
                ('dt-seas-prof', 'song-seas-prof', 'Autumn Artist', 'Leaf Track', 'Fall', 'Seasonal:Autumn', NULL, 'Pending', 1, 300)",
        )
        .execute(core.pool())
        .await
        .unwrap();

        let pending_map = load_pending_discovery_map(&core).await;
        assert_eq!(pending_map.len(), 3, "pending map must keep seasonal rows for is_discovery and scrobble suppression");
        assert!(pending_map.contains_key("song-roll"));
        assert!(pending_map.contains_key("song-seas-slug"));
        assert!(pending_map.contains_key("song-seas-prof"));

        let snap = load_home_snapshot(&core, false).await;
        assert_eq!(snap.pending_discovery_count, 1, "home triage count must exclude seasonal rows");

        let triage_tracks = load_pending_discovery_tracks(&core, false).await;
        assert_eq!(triage_tracks.len(), 1, "discover triage queue must exclude seasonal rows");
        assert_eq!(triage_tracks[0].0.id, "song-roll");
    }

    #[tokio::test]
    async fn desktop_starred_home_previews_ten_and_playback_loads_the_full_list() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = test_client_config(tmp.path());
        let core = SoulbeetCore::init(cfg).await.unwrap();

        // Insert 30 starred tracks (exceeding the old LIMIT 24 cap) with one shared updated_at.
        for i in 0..30i64 {
            let id = format!("star-{i:02}");
            let track = LocalTrack {
                id: id.clone(),
                title: format!("Track {:02}", 30 - i),
                artist_id: Some("ar-1".into()),
                artist_name: "Artist".into(),
                album_id: Some("al-1".into()),
                album_name: "Album".into(),
                track_number: Some(i + 1),
                disc_number: Some(1),
                duration_secs: 180,
                year: Some(2025),
                genre: None,
                bit_rate: None,
                suffix: Some("flac".into()),
                content_type: None,
                size_bytes: None,
                cover_art_id: None,
                path: None,
                starred: true,
                starred_at: Some(1_700_000_000_000 + i * 1_000),
                user_rating: 0,
                play_count: 30 - i,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: false,
                is_seasonal: false,
                created_at: None,
                rg_track_gain: None,
                rg_album_gain: None,
                rg_track_peak: None,
                rg_album_peak: None,
                updated_at: 9_999,
            };
            client_core::db::upsert_track(core.pool(), &track, false)
                .await
                .unwrap();
        }

        // Cache only two tracks offline (one older, one newer).
        for id in ["star-05", "star-27"] {
            let file_path = tmp.path().join(format!("{id}.flac"));
            tokio::fs::write(&file_path, b"audio").await.unwrap();
            sqlx::query(
                "INSERT INTO offline_downloads \
                    (track_id, local_path, format, size_bytes, downloaded_at, last_accessed_at) \
                 VALUES (?, ?, 'flac', 5, 100, 100)",
            )
            .bind(id)
            .bind(file_path.to_string_lossy().to_string())
            .execute(core.pool())
            .await
            .unwrap();
        }

        let library_starred = load_library_starred_tracks(&core).await.unwrap();
        assert_eq!(library_starred.len(), 30);
        assert_eq!(library_starred.first().unwrap().id, "star-29");
        assert_eq!(library_starred.last().unwrap().id, "star-00");

        let home_online = load_home_snapshot(&core, false).await;
        assert_eq!(home_online.starred_tracks.len(), 10);
        assert_eq!(home_online.starred_tracks.first().unwrap().id, "star-29");
        assert_eq!(home_online.starred_tracks.last().unwrap().id, "star-20");

        let home_offline = load_home_snapshot(&core, true).await;
        assert_eq!(
            home_offline
                .starred_tracks
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["star-27", "star-05"]
        );
    }

    #[test]
    fn what_another_device_starts_here_counts_as_a_choice_of_music() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let player = PlayerContext::new(
                Signal::new(PlayerState::default()),
                Signal::new(0.0),
                Signal::new(0.0),
                Memo::new(|| false),
                Callback::new(|_| ()),
            );
            let mut seen = player.music_choice();
            let mut chosen = |act: &dyn Fn()| {
                act();
                let before = std::mem::replace(&mut seen, player.music_choice());
                before != seen
            };
            let song_ids = vec!["moth".to_string()];
            for cmd in [
                ConnectCommandDto::LoadQueue {
                    song_ids: song_ids.clone(),
                    start_index: 0,
                    start_position_ms: 0,
                    autoplay: true,
                },
                ConnectCommandDto::JumpToQueueIndex { index: 2 },
                ConnectCommandDto::Next,
                ConnectCommandDto::EnqueueLast { song_ids },
                ConnectCommandDto::RemoveFromQueue { index: 1, song_id: None },
            ] {
                assert!(chosen(&|| note_connect_choice(player, &cmd)), "{cmd:?}");
            }
            for cmd in [
                ConnectCommandDto::SetVolume { volume: 0.4 },
                ConnectCommandDto::SetEndless { enabled: true },
            ] {
                assert!(!chosen(&|| note_connect_choice(player, &cmd)), "{cmd:?}");
            }
            // The command goes to the device under control and changes nothing here.
            assert!(chosen(&|| player.play_queue(vec![song("moth")], 0)));
            assert!(chosen(&|| player.set_offline_only(true)));
        });
    }

    #[test]
    fn hydrated_connect_edits_drain_before_checkpoint_refill_and_snapshot() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut edits = ui::ConnectQueueEdits::default();
            edits.begin_load(9);
            let t1 = edits.reserve(9);
            assert!(edits.complete(9, t1, true, vec![song("up-next")]).is_empty());
            assert!(edits.defer_local(9, &PlayerCommand::EnqueueLast(song("tail"))));

            let mut state = PlayerState::default();
            state.hydrate_restored_session(vec![song("active")], 0, PlaybackStatus::Paused);
            let player = PlayerContext::new(
                Signal::new(state),
                Signal::new(24.0),
                Signal::new(180.0),
                Memo::new(|| false),
                Callback::new(|_| ()),
            );

            apply_hydrated_connect_edits(&mut edits, player, 9);

            let snap_state = player.snapshot();
            let ids: Vec<_> = snap_state.queue.iter().map(|t| t.id.as_str()).collect();
            assert_eq!(ids, ["active", "up-next", "tail"]);
            assert_eq!(snap_state.remaining_tracks_after_current(), 2);
            assert_eq!(*player.position_signal().peek(), 24.0);

            let session = desktop_session(&snap_state, *player.position_signal().peek());
            assert_eq!(session.queue_track_ids, ["active", "up-next", "tail"]);
            let connect_snap = build_connect_snapshot_from_state(&snap_state, 24.0, 180.0, 1_000);
            assert_eq!(connect_snap.queue_song_ids, ["active", "up-next", "tail"]);
        });
    }

    #[test]
    fn a_song_dropped_while_its_queue_was_on_the_way_does_not_play_and_undo_puts_it_back() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let ids = |player: PlayerContext| {
                let queue = player.snapshot().queue;
                queue.iter().map(|t| t.id.clone()).collect::<Vec<_>>().join(" ")
            };
            let mut edits = Signal::new(ui::ConnectQueueEdits::default());
            let moved = ["a", "b", "c", "d"].map(String::from).to_vec();
            edits.write().begin_move(9, 20, moved);
            assert!(edits.write().take_out_later(9, 21, Some("b")));

            // "a" cannot be had here.
            let mut state = Signal::new(PlayerState::default());
            let queue = ["b", "c", "d"].map(song).to_vec();
            state.write().hydrate_restored_session(queue, 0, PlaybackStatus::Loading);
            let (position, duration) = (Signal::new(42.0), Signal::new(180.0));
            let apply = Callback::new(move |cmd: PlayerCommand| {
                state.write().apply_local_command(&cmd, &mut 0.0, &mut 0.0);
            });
            let player = PlayerContext::new(state, position, duration, Memo::new(|| false), apply);

            apply_hydrated_connect_edits(&mut edits.write(), player, 9);
            assert_eq!(ids(player), "c d");
            assert_eq!(player.current_track().map(|t| t.id).as_deref(), Some("c"));
            assert_eq!(*position.peek(), 0.0, "the next song starts at its beginning");

            assert!(player.bring_back(edits, vec!["b".into()], 1).is_empty());
            assert_eq!(ids(player), "b c d");

            // Nothing is left of the next one: no sound will tell the others about it.
            let moved = ["b", "c", "d"].map(String::from);
            edits.write().begin_move(10, 0, moved.to_vec());
            for (row, id) in moved.iter().enumerate() {
                assert!(edits.write().take_out_later(10, row, Some(id)));
            }
            assert!(will_play(true, player) && !will_play(false, player));
            apply_hydrated_connect_edits(&mut edits.write(), player, 10);
            assert_eq!(ids(player), "");
            assert!(!will_play(true, player));
        });
    }

    /// Paused here, then another device is controlled, a song is dropped there, and Local.
    #[test]
    fn play_loads_the_song_that_stands_here_when_the_one_before_it_was_dropped_elsewhere() {
        for (dropped, shown, loads) in [("a", "b", true), ("b", "a", false), ("z", "a", false)] {
            let mut state = PlayerState::default();
            let queue = ["a", "b", "c"].map(song).to_vec();
            state.hydrate_restored_session(queue, 0, PlaybackStatus::Paused);
            let mut saved = SavedLocalPlayerState::new(state, 42.0, 180.0);
            assert!(!saved.needs_another_song());
            saved.take_out(dropped);
            assert_eq!(saved.state.current_track.as_ref().map(|t| t.id.as_str()), Some(shown));
            assert_eq!(saved.needs_another_song(), loads, "{dropped}");
        }
        let mut state = PlayerState::default();
        state.hydrate_restored_session(vec![song("a")], 0, PlaybackStatus::Paused);
        let mut saved = SavedLocalPlayerState::new(state, 42.0, 180.0);
        saved.take_out("a");
        assert!(saved.needs_another_song(), "nothing is left to play");
    }

    #[test]
    fn a_list_that_was_not_asked_for_yet_is_not_a_refused_one() {
        use Freshness::{Asking, Live, Off, Stale};
        for (is_wanted, told, is_refused, shown) in [
            (true, Off, false, Asking),
            (true, Off, true, Off),
            (true, Live, false, Live),
            (true, Stale, false, Stale),
            (false, Stale, false, Off),
            (false, Off, false, Off),
        ] {
            assert_eq!(shown_freshness(is_wanted, told, is_refused), shown);
        }
    }

    #[test]
    fn a_song_is_asked_for_once_until_it_is_there_or_has_failed() {
        let mut stages = HashMap::new();
        assert!(begin_acquire(&mut stages, "song"));
        assert!(!begin_acquire(&mut stages, "song"), "a double click");
        assert!(begin_acquire(&mut stages, "other"));
        stages.insert("song".into(), AcquireStageBadge::Importing);
        assert!(!begin_acquire(&mut stages, "song"));
        stages.insert("song".into(), AcquireStageBadge::Failed { message: None });
        assert!(begin_acquire(&mut stages, "song"));
        assert!(stages["song"].is_in_flight());
    }

    /// Answers every request for a song the same, and tells what was asked.
    async fn song_server(
        status: &'static str,
        body: serde_json::Value,
    ) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let (asked, requests) = tokio::sync::mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = Vec::new();
                while !request.ends_with(b"}}") {
                    request.push(stream.read_u8().await.unwrap());
                }
                asked.send(String::from_utf8(request).unwrap()).unwrap();
                let body = body.to_string();
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(head.as_bytes()).await.unwrap();
            }
        });
        (base, requests, server)
    }

    fn tidal_memory() -> RemoteCatalogTrack {
        RemoteCatalogTrack {
            id: "3".into(),
            mbid: String::new(),
            release_mbid: None,
            title: "Tidal Memory".into(),
            artist: "Low Tide Choir".into(),
            artist_id: None,
            album: "Salt Lines".into(),
            album_id: Some("7".into()),
            duration_secs: 214,
            year: None,
            cover_url: None,
            variant_label: None,
            provider: "deezer".into(),
            key: None,
            disc: None,
            position: None,
            release_group_mbid: None,
        }
    }

    #[test]
    fn a_song_that_waits_is_asked_for_again_with_its_place_in_the_catalog() {
        let row = RemoteCatalogTrack {
            key: Some("mb:track:r:t".into()),
            disc: Some(2),
            position: Some(7),
            ..tidal_memory()
        };
        let waits = WaitingRequest {
            job_id: "j1".into(),
            wanted: song_query(&row),
            from_playlist: false,
        };
        let again = waiting::song_of(&waits).unwrap();
        assert_eq!((&again.key, again.disc, again.position), (&row.key, row.disc, row.position));
        let client = reqwest::Client::new();
        let sent = song_request(&client, "http://server", None, &again, true)
            .build()
            .unwrap();
        let body: serde_json::Value =
            serde_json::from_slice(sent.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(body["req"]["key"], "mb:track:r:t");
        assert_eq!((&body["req"]["disc"], &body["req"]["position"]), (&2.into(), &7.into()));
    }

    #[tokio::test]
    async fn a_refused_song_says_why() {
        let details = serde_json::json!({
            "cause": null, "code": "importer_broken", "message": "No metadata source plugin loaded",
            "retry": "needs_user", "retry_after_seconds": null, "stage": "import",
        });
        let refusal = serde_json::json!({
            "message": "error running server function", "code": 409,
            "data": {"ServerError": {"message": "-", "code": 409, "details": details}},
        });
        let (base, _requests, server) = song_server("409 Conflict", refusal).await;
        let t = ui::Translator(ui::Locale::En);
        let client = reqwest::Client::new();
        let request = song_request(&client, &base, None, &tidal_memory(), true);
        let answer = acquire_answer(request, t).await;
        server.abort();
        let why = answer.err().map(|refusal| refusal.reason);
        assert_eq!(why.as_deref(), Some("Could not be added to your library"));
    }

    #[tokio::test]
    async fn the_list_the_details_and_the_menu_together_send_one_request() {
        let started = serde_json::json!({
            "request_id": "r1",
            "status": {"kind": "started", "batch_id": "b1", "job_id": "j1", "backend_ids": ["slskd"]},
        });
        let (base, mut requests, server) = song_server("200 OK", started).await;
        let song = tidal_memory();
        // The same song as the page of its album has it.
        let on_album_page = RemoteCatalogTrack {
            album_id: None,
            cover_url: Some("https://covers.example/7.jpg".into()),
            ..song.clone()
        };
        let client = reqwest::Client::new();
        let t = ui::Translator(ui::Locale::En);
        let mut stages = HashMap::new();
        let mut answers = 0;
        for pressed in [&song, &song, &on_album_page, &song] {
            if begin_acquire(&mut stages, &remote_track_acquire_key(pressed)) {
                let auth = Some(SoulbeetAuth::SessionCookie("signed-in".into()));
                let request = song_request(&client, &base, auth, pressed, false);
                let answer = acquire_answer(request, t).await.unwrap();
                assert_eq!(answer.request_id, "r1");
                answers += 1;
            }
        }
        server.abort();
        assert_eq!(answers, 1);
        let request = requests.recv().await.unwrap();
        assert!(request.starts_with("POST /api/acquire-and-play "), "{request}");
        assert!(request.to_ascii_lowercase().contains("cookie: auth_token=signed-in"), "{request}");
        assert!(request.contains(r#""prefer_fast":false"#), "Download only is in no hurry: {request}");
        assert!(request.contains(r#""play_now":false"#), "nobody waits to hear it: {request}");
        assert!(requests.recv().await.is_none(), "nothing else was asked for");
    }

    #[test]
    fn a_song_plays_only_where_it_was_asked_for_and_while_nothing_else_was_chosen() {
        let choice = |count, device: Option<&str>| (count, device.map(str::to_string));
        let here = choice(4, None);
        assert!(may_play(Some(&here), &here));
        assert!(!may_play(Some(&here), &choice(5, None)), "a later choice");
        assert!(!may_play(Some(&here), &choice(4, Some("phone"))), "another device");
        let phone = choice(4, Some("phone"));
        assert!(may_play(Some(&phone), &phone));
        assert!(!may_play(None, &here), "Download only");
    }

    #[test]
    fn mpv_start_position_refreshes_only_when_user_sought_mid_load() {
        // Without a mid-load seek, stale TimePos from a prior track must not override start position.
        assert_eq!(resolve_mpv_start_position(None, 5, 5, 91.0), None);
        assert_eq!(resolve_mpv_start_position(Some(12.5), 5, 5, 91.0), Some(12.5));

        // Mid-load user seek updates the start position passed to libmpv.
        assert_eq!(resolve_mpv_start_position(None, 5, 6, 48.25), Some(48.25));
        assert_eq!(
            resolve_mpv_start_position(Some(12.5), 5, 6, 48.25),
            Some(48.25)
        );
        // Mid-load seek or restart back to 0.0 clears a stale non-zero restore position.
        assert_eq!(resolve_mpv_start_position(Some(42.0), 5, 6, 0.0), None);
    }

    #[test]
    fn telemetry_codec_badge_and_status_guards_skip_noop_player_state_writes() {
        use std::cell::Cell;
        use std::rc::Rc;

        #[component]
        fn StateObserver(state: Signal<PlayerState>, renders: Rc<Cell<usize>>) -> Element {
            let _ = state.read().status;
            renders.set(renders.get() + 1);
            rsx! {}
        }

        let renders = Rc::new(Cell::new(0usize));
        let mut dom = VirtualDom::new(|| {
            let state = use_context::<Signal<PlayerState>>();
            let renders = use_context::<Rc<Cell<usize>>>();
            rsx! {
                StateObserver { state, renders }
            }
        });
        let mut player_state = dom.in_scope(ScopeId::ROOT, || {
            let mut st = PlayerState::default();
            let mut track = song("flac-1");
            track.codec_badge = Some("FLAC".to_string());
            st.current_track = Some(track);
            st.status = PlaybackStatus::Playing;
            Signal::new(st)
        });
        dom.provide_root_context(player_state);
        dom.provide_root_context(renders.clone());
        dom.rebuild_in_place();
        assert_eq!(renders.get(), 1);

        // First lossless telemetry upgrades "FLAC" -> "FLAC · 24/96" (1 write).
        let flac_tel_1 = AudioTelemetry {
            codec_name: Some("flac".into()),
            sample_rate_hz: Some(96_000),
            sample_format: Some("s32p".into()),
            bitrate_bps: Some(2_840_000),
            replaygain_mode: ReplayGainMode::Track,
            is_local_cache: true,
        };
        let changed =
            dom.in_scope(ScopeId::ROOT, || apply_telemetry_codec_badge(&mut player_state, &flac_tel_1));
        assert!(changed);
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 2);
        assert_eq!(
            dom.in_scope(ScopeId::ROOT, || {
                player_state
                    .peek()
                    .current_track
                    .as_ref()
                    .and_then(|t| t.codec_badge.clone())
            })
            .as_deref(),
            Some("FLAC · 24/96")
        );

        // Subsequent lossless telemetry ticks with fluctuating bitrate produce the same badge -> 0 writes.
        for bps in [2_910_000u64, 2_760_000, 3_010_000] {
            let mut tick = flac_tel_1.clone();
            tick.bitrate_bps = Some(bps);
            let tick_changed = dom.in_scope(ScopeId::ROOT, || {
                apply_telemetry_codec_badge(&mut player_state, &tick)
            });
            assert!(!tick_changed);
        }
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 2);

        // Lossy VBR track with nominal metadata badge stays stable across instantaneous bitrate ticks.
        dom.in_scope(ScopeId::ROOT, || {
            let mut track = song("opus-1");
            track.codec_badge = Some("OPUS 160".to_string());
            player_state.write().current_track = Some(track);
        });
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 3);

        for bps in [148_000u64, 173_000, 152_000] {
            let vbr_tick = AudioTelemetry {
                codec_name: Some("opus".into()),
                sample_rate_hz: Some(48_000),
                sample_format: Some("floatp".into()),
                bitrate_bps: Some(bps),
                replaygain_mode: ReplayGainMode::Track,
                is_local_cache: false,
            };
            let vbr_changed = dom.in_scope(ScopeId::ROOT, || {
                apply_telemetry_codec_badge(&mut player_state, &vbr_tick)
            });
            assert!(!vbr_changed);
        }
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 3);
        assert_eq!(
            dom.in_scope(ScopeId::ROOT, || {
                player_state
                    .peek()
                    .current_track
                    .as_ref()
                    .and_then(|t| t.codec_badge.clone())
            })
            .as_deref(),
            Some("OPUS 160")
        );

        // Live server transcoding (FLAC metadata -> OPUS stream) updates once, then stays stable.
        dom.in_scope(ScopeId::ROOT, || {
            let mut track = song("transcoded-1");
            track.codec_badge = Some("FLAC".to_string());
            player_state.write().current_track = Some(track);
        });
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 4);

        let opus_128 = AudioTelemetry {
            codec_name: Some("opus".into()),
            sample_rate_hz: Some(48_000),
            sample_format: Some("floatp".into()),
            bitrate_bps: Some(128_000),
            replaygain_mode: ReplayGainMode::Track,
            is_local_cache: false,
        };
        assert!(dom.in_scope(ScopeId::ROOT, || {
            apply_telemetry_codec_badge(&mut player_state, &opus_128)
        }));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 5);
        let mut opus_145 = opus_128;
        opus_145.bitrate_bps = Some(145_000);
        assert!(!dom.in_scope(ScopeId::ROOT, || {
            apply_telemetry_codec_badge(&mut player_state, &opus_145)
        }));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 5);

        // Status guard skips identical PlaybackStatus updates and writes only on transitions.
        assert!(!dom.in_scope(ScopeId::ROOT, || {
            apply_mpv_status_update(&mut player_state, &PlaybackStatus::Playing, true)
        }));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 5);

        assert!(dom.in_scope(ScopeId::ROOT, || {
            apply_mpv_status_update(&mut player_state, &PlaybackStatus::Buffering, true)
        }));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 6);

        assert!(!dom.in_scope(ScopeId::ROOT, || {
            apply_mpv_status_update(&mut player_state, &PlaybackStatus::Buffering, true)
        }));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 6);

        fn lossy_tick(codec: &str, bps: u64) -> AudioTelemetry {
            AudioTelemetry {
                codec_name: Some(codec.into()),
                sample_rate_hz: Some(44_100),
                sample_format: Some("floatp".into()),
                bitrate_bps: Some(bps),
                replaygain_mode: ReplayGainMode::Track,
                is_local_cache: true,
            }
        }

        // Suffix badges name the container: "M4A 256" keeps its nominal bitrate while mpv decodes AAC.
        dom.in_scope(ScopeId::ROOT, || {
            let mut track = song("m4a-1");
            track.codec_badge = Some("M4A 256".to_string());
            player_state.write().current_track = Some(track);
        });
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 7);
        for bps in [251_000u64, 262_000, 244_000] {
            let tick = lossy_tick("aac", bps);
            assert!(!dom.in_scope(ScopeId::ROOT, || {
                apply_telemetry_codec_badge(&mut player_state, &tick)
            }));
        }
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        assert_eq!(renders.get(), 7);
        assert_eq!(
            dom.in_scope(ScopeId::ROOT, || {
                player_state
                    .peek()
                    .current_track
                    .as_ref()
                    .and_then(|t| t.codec_badge.clone())
            })
            .as_deref(),
            Some("M4A 256")
        );

        // OGG holds Opus or Vorbis, so both decoder labels keep the nominal badge.
        assert_eq!(
            resolve_telemetry_codec_badge(Some("OGG 160"), &lossy_tick("opus", 148_000)),
            None
        );
        assert_eq!(
            resolve_telemetry_codec_badge(Some("OGG 160"), &lossy_tick("vorbis", 171_000)),
            None
        );

        // A different decoded codec (server transcoding) still lets live telemetry update the badge.
        assert_eq!(
            resolve_telemetry_codec_badge(Some("M4A 256"), &lossy_tick("opus", 128_000)).as_deref(),
            Some("OPUS 128")
        );
        assert_eq!(
            resolve_telemetry_codec_badge(Some("MP3 320"), &lossy_tick("aac", 192_000)).as_deref(),
            Some("AAC 192")
        );
    }

    #[tokio::test]
    async fn fetch_remote_subsonic_song_uses_session_auth_only_for_empty_token_proxy_urls() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        type SeenSongReqs =
            Arc<tokio::sync::Mutex<Vec<(String, Option<String>, Option<String>)>>>;
        let seen: SeenSongReqs = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_seen = seen.clone();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let srv_seen = srv_seen.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = match sock.read(&mut buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let mut lines = raw.lines();
                    let req_line = lines.next().unwrap_or("");
                    let path_and_query = req_line.split_whitespace().nth(1).unwrap_or("");
                    let path = path_and_query.split('?').next().unwrap_or("").to_string();
                    let mut auth_hdr = None;
                    let mut cookie_hdr = None;
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("authorization") {
                                auth_hdr = Some(v.trim().to_string());
                            } else if k.eq_ignore_ascii_case("cookie") {
                                cookie_hdr = Some(v.trim().to_string());
                            }
                        }
                    }
                    srv_seen
                        .lock()
                        .await
                        .push((path.clone(), auth_hdr.clone(), cookie_hdr.clone()));

                    // Proxy path requires Soulbeet session when t= is empty.
                    if path == "/soulbeet/api/navidrome-proxy/rest/getSong"
                        && path_and_query.contains("t=&")
                        && cookie_hdr.as_deref() != Some("auth_token=sso-sess")
                    {
                        let _ = sock
                            .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }

                    let body = r#"{"subsonic-response":{"status":"ok","song":{"id":"song-42","title":"Hydrated SSO","artist":"Alice","album":"Vault","duration":185,"suffix":"flac","bitRate":900,"coverArt":"cov-42","userRating":4}}}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let http = reqwest::Client::new();
        let soulbeet_base = format!("http://{addr}/soulbeet");
        let auth = Arc::new(tokio::sync::RwLock::new(Some(SoulbeetAuth::SessionCookie(
            "sso-sess".into(),
        ))));

        // 1. Empty token + proxy URL -> attaches Soulbeet session and hydrates track
        let sso_creds = NavidromeCredentials {
            base_url: format!("{soulbeet_base}/api/navidrome-proxy"),
            username: "alice".into(),
            subsonic_salt: String::new(),
            subsonic_token: String::new(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        };
        let sso_client = client_core::subsonic::SubsonicClient::with_session_auth(
            http.clone(),
            sso_creds,
            auth.clone(),
            Some(&soulbeet_base),
        );
        let track = fetch_remote_subsonic_song(&sso_client, "song-42")
            .await
            .expect("hydrated track for SSO user");
        assert_eq!(track.id, "song-42");
        assert_eq!(track.title, "Hydrated SSO");
        assert_eq!(track.rating, 4);

        // 2. Non-empty token -> sends NO Soulbeet session
        let tok_creds = NavidromeCredentials {
            base_url: format!("{soulbeet_base}/api/navidrome-proxy"),
            username: "alice".into(),
            subsonic_salt: "s1".into(),
            subsonic_token: "t1".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        };
        let tok_client = client_core::subsonic::SubsonicClient::with_session_auth(
            http.clone(),
            tok_creds,
            auth.clone(),
            Some(&soulbeet_base),
        );
        assert!(fetch_remote_subsonic_song(&tok_client, "song-42").await.is_some());

        // 3. Co-hosted non-proxy subpath (/navidrome) -> sends NO Soulbeet session
        let cohosted_creds = NavidromeCredentials {
            base_url: format!("http://{addr}/navidrome"),
            username: "alice".into(),
            subsonic_salt: String::new(),
            subsonic_token: String::new(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        };
        let cohosted_client = client_core::subsonic::SubsonicClient::with_session_auth(
            http,
            cohosted_creds,
            auth,
            Some(&soulbeet_base),
        );
        assert!(fetch_remote_subsonic_song(&cohosted_client, "song-42").await.is_some());

        assert_eq!(
            *seen.lock().await,
            vec![
                (
                    "/soulbeet/api/navidrome-proxy/rest/getSong".to_string(),
                    None,
                    Some("auth_token=sso-sess".to_string()),
                ),
                (
                    "/soulbeet/api/navidrome-proxy/rest/getSong".to_string(),
                    None,
                    None,
                ),
                ("/navidrome/rest/getSong".to_string(), None, None),
            ]
        );
    }
}
