use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};
use std::time::Duration;

use serde::Deserialize;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::cache::PendingPin;
use crate::catalog::{catalog_miss, FfiCatalogMiss, FfiCatalogSection, FfiCatalogTabs, LastSearch};
use crate::connect::ConnectState;
use crate::diagnosis::FfiDiagnosis;
use crate::endless::{EndlessSettings, FfiEndlessSync};
use crate::deletions::RefusedDeletion;
use crate::hearts::RefusedHeart;
use crate::ratings::RefusedRating;
use crate::insights::FfiLibraryInsights;
use crate::error::{CoreError, CoreResult};
pub use crate::mixes::{FfiDiscoveryMix, FfiDiscoveryMixSettings};
use crate::models::{
    AudioQualityProfile, AutoBrowseGroupKind, AutoBrowseKind, AutoBrowseNode, CachePolicy,
    CacheStats, ClientBootstrapDto, ClientConfig, ConnectCommandDto, ConnectDeviceDto,
    ConnectQueueItemDto, ConnectRepeatMode, ConnectServerEventDto, DevicePlatform, DrainReport,
    LibraryStats, LocalAlbum, LocalArtist, LocalDiscoveryTrack, LocalPlaylist, LocalTrack,
    MoveReceipt, NavidromeCredentials, NavidromeLink, OfflineTrackEntry, OutboxMutation, OutboxRow, OutboxSummary,
    PersistedPlaybackSession, PinRecord, PinTarget, PlaybackSnapshotDto, PlaybackSource,
    RefusedDecision, RemoteAlbumDetail, RemoteArtistDetail, RemoteCatalogAlbum, RemoteCatalogArtist,
    RemoteCatalogResults, RemoteCatalogTrack, SearchResults, SoulbeetAuth, SyncReport,
    TrackListQuery, TrackPage, TrackSort, VoiceMatchKind, VoiceMatchResult,
};
use crate::share::{
    ShareDirection, ShareHistoryEntry, ShareHistoryPage, ShareRecipient, ShareTargetCheck,
    ShareTrackEntry,
    ShareTracksRequest, ShareTracksResponse,
};
use crate::source_pick::{FfiPickFound, FfiPickTarget};
use crate::transfers::{
    error_details, map_transfer_item, FollowedRequest, TransferEvent, TransferItem,
    TransferSnapshot, TransferState,
};
use crate::{ActiveDiscoveryPlay, SoulbeetCore};
use shared::catalog_search::{in_stages, CatalogAsk, CatalogMiss, CatalogTrouble};
use shared::download::{
    AcquireAndPlayEvent, AcquireAndPlayStage, AsIsTagOverrides, AutoDownloadEvent, DiscardReply,
    DownloadProgress, DownloadableGroup, ImportChoice, ManualReason, MatchCandidate, MatchChoices,
    MatchKind, TrackFit,
};
use shared::endless::{EndlessFeel, EndlessRequest, EndlessResponse, EndlessTrack};
use shared::failure::{Failure, FailureCode};
use shared::freshness::Freshness;
use shared::search_norm::album_dedup_key;
use shared::standing::{name_key, Left, NameKey, OnItsWay, Standing};
use shared::transfers::{
    find_card, history_items, misses_in_library, problem, song_key, CheckOffer, LookEnd,
    SongResult, TransferAction, TransferCard, TransferNote, TransferProblem, TransferRefusal,
    TransferSection,
};
use shared::waiting::{WaitingRequest, WAITING_MAIN, WAITING_MENU, WAITING_SECTION};
use soulbeet_i18n::Translator;

mod clips;
pub use clips::*;
mod library_imports;
mod member_remote;
pub use library_imports::*;
pub use member_remote::*;

// ============================================================================
// Errors
// ============================================================================

#[derive(Debug, Error, uniffi::Error)]
pub enum FfiError {
    #[error("database error: {detail}")]
    Database { detail: String },
    #[error("migration error: {detail}")]
    Migration { detail: String },
    #[error("http error: {detail}")]
    Http { detail: String },
    #[error("json error: {detail}")]
    Json { detail: String },
    #[error("io error: {detail}")]
    Io { detail: String },
    #[error("url parse error: {detail}")]
    Url { detail: String },
    #[error("websocket error: {detail}")]
    WebSocket { detail: String },
    #[error("not configured: {field}")]
    NotConfigured { field: String },
    #[error("offline mode active and resource not cached: {detail}")]
    Offline { detail: String },
    #[error("subsonic error {code}: {detail}")]
    Subsonic { code: i64, detail: String },
    #[error("server returned HTTP {status}: {body}")]
    ServerHttp { status: u16, body: String },
    #[error("the server refused: {reason:?}")]
    TransferRefused {
        reason: FfiTransferRefusal,
        /// Nothing of the download is kept any more, so its row has no place left for the reason.
        gone: bool,
    },
    #[error("the server refused the download: {code}")]
    DownloadRefused {
        code: String,
        problem: FfiTransferProblem,
    },
    #[error("invalid input: {detail}")]
    InvalidInput { detail: String },
    #[error("internal runtime error: {detail}")]
    Internal { detail: String },
    #[error("audio storage limit reached")]
    AudioStorageFull,
}

impl From<CoreError> for FfiError {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::Db(e) => Self::Database {
                detail: e.to_string(),
            },
            CoreError::Migrate(e) => Self::Migration {
                detail: e.to_string(),
            },
            CoreError::Http(e) => Self::Http {
                detail: e.to_string(),
            },
            CoreError::Json(e) => Self::Json {
                detail: e.to_string(),
            },
            CoreError::Io(e) => Self::Io {
                detail: e.to_string(),
            },
            CoreError::AudioStorageFull => Self::AudioStorageFull,
            CoreError::Url(e) => Self::Url {
                detail: e.to_string(),
            },
            CoreError::WebSocket(detail) => Self::WebSocket { detail },
            CoreError::NotConfigured(field) => Self::NotConfigured {
                field: field.to_string(),
            },
            CoreError::Offline(detail) => Self::Offline { detail },
            CoreError::Subsonic { code, message } => Self::Subsonic {
                code,
                detail: message,
            },
            CoreError::ServerHttp { status, body } => Self::ServerHttp { status, body },
            CoreError::TransferRefused { reason, gone } => Self::TransferRefused {
                reason: reason.into(),
                gone,
            },
            CoreError::DownloadRefused(failure) => Self::DownloadRefused {
                code: failure.code.as_str().to_string(),
                problem: TransferProblem::of(&failure).into(),
            },
            CoreError::InvalidInput(detail) => Self::InvalidInput { detail },
        }
    }
}

/// Why the server refused what was asked of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferRefusal {
    /// It ended, or another device took care of it.
    MovedOn,
    /// Another import of it is kept by now than the one the choice was made for.
    Changed,
    FilesGone,
    MatchUnusable,
    LinkUnusable,
    InputUnusable,
    /// The source picked is not known any more, so another search has to find one.
    SourceGone,
    Other,
}

impl From<TransferRefusal> for FfiTransferRefusal {
    fn from(v: TransferRefusal) -> Self {
        match v {
            TransferRefusal::MovedOn => Self::MovedOn,
            TransferRefusal::Changed => Self::Changed,
            TransferRefusal::FilesGone => Self::FilesGone,
            TransferRefusal::MatchUnusable => Self::MatchUnusable,
            TransferRefusal::LinkUnusable => Self::LinkUnusable,
            TransferRefusal::InputUnusable => Self::InputUnusable,
            TransferRefusal::SourceGone => Self::SourceGone,
            TransferRefusal::Other => Self::Other,
        }
    }
}

// ============================================================================
// Config & Auth DTOs
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiDevicePlatform {
    Web,
    Desktop,
    Android,
    AndroidAuto,
}

impl From<FfiDevicePlatform> for DevicePlatform {
    fn from(v: FfiDevicePlatform) -> Self {
        match v {
            FfiDevicePlatform::Web => Self::Web,
            FfiDevicePlatform::Desktop => Self::Desktop,
            FfiDevicePlatform::Android => Self::Android,
            FfiDevicePlatform::AndroidAuto => Self::AndroidAuto,
        }
    }
}

impl From<DevicePlatform> for FfiDevicePlatform {
    fn from(v: DevicePlatform) -> Self {
        match v {
            DevicePlatform::Web => Self::Web,
            DevicePlatform::Desktop => Self::Desktop,
            DevicePlatform::Android => Self::Android,
            DevicePlatform::AndroidAuto => Self::AndroidAuto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiNavidromeCredentials {
    pub base_url: String,
    pub username: String,
    pub subsonic_salt: String,
    pub subsonic_token: String,
    pub api_version: String,
    pub client_name: String,
}

impl From<FfiNavidromeCredentials> for NavidromeCredentials {
    fn from(v: FfiNavidromeCredentials) -> Self {
        Self {
            base_url: v.base_url,
            username: v.username,
            subsonic_salt: v.subsonic_salt,
            subsonic_token: v.subsonic_token,
            api_version: v.api_version,
            client_name: v.client_name,
        }
    }
}

impl From<NavidromeCredentials> for FfiNavidromeCredentials {
    fn from(v: NavidromeCredentials) -> Self {
        Self {
            base_url: v.base_url,
            username: v.username,
            subsonic_salt: v.subsonic_salt,
            subsonic_token: v.subsonic_token,
            api_version: v.api_version,
            client_name: v.client_name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiSoulbeetAuth {
    None,
    Bearer { token: String },
    SessionCookie { token: String },
}

impl From<FfiSoulbeetAuth> for Option<SoulbeetAuth> {
    fn from(v: FfiSoulbeetAuth) -> Self {
        match v {
            FfiSoulbeetAuth::None => None,
            FfiSoulbeetAuth::Bearer { token } => Some(SoulbeetAuth::Bearer(token)),
            FfiSoulbeetAuth::SessionCookie { token } => Some(SoulbeetAuth::SessionCookie(token)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAudioQualityProfile {
    LosslessFlac,
    CellularOpus160,
    CustomTranscode { format: String, max_bit_rate: u32 },
}

impl From<FfiAudioQualityProfile> for AudioQualityProfile {
    fn from(v: FfiAudioQualityProfile) -> Self {
        match v {
            FfiAudioQualityProfile::LosslessFlac => Self::LosslessFlac,
            FfiAudioQualityProfile::CellularOpus160 => Self::CellularOpus160,
            FfiAudioQualityProfile::CustomTranscode {
                format,
                max_bit_rate,
            } => Self::CustomTranscode {
                format,
                max_bit_rate,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCachePolicy {
    pub max_bytes: u64,
    pub cover_art_max_bytes: u64,
    pub wifi_only_auto_cache: bool,
    pub prefetch_queue_count: u32,
    pub auto_pin_starred: bool,
    pub auto_pin_weekly_radar: bool,
    pub auto_pin_active_seasonal: bool,
    pub auto_pin_drive_mix: bool,
}

impl From<FfiCachePolicy> for CachePolicy {
    fn from(v: FfiCachePolicy) -> Self {
        Self {
            max_bytes: v.max_bytes,
            cover_art_max_bytes: v.cover_art_max_bytes,
            wifi_only_auto_cache: v.wifi_only_auto_cache,
            prefetch_queue_count: v.prefetch_queue_count as usize,
            auto_pin_starred: v.auto_pin_starred,
            auto_pin_weekly_radar: v.auto_pin_weekly_radar,
            auto_pin_active_seasonal: v.auto_pin_active_seasonal,
            auto_pin_drive_mix: v.auto_pin_drive_mix,
        }
    }
}

impl From<CachePolicy> for FfiCachePolicy {
    fn from(v: CachePolicy) -> Self {
        Self {
            max_bytes: v.max_bytes,
            cover_art_max_bytes: v.cover_art_max_bytes,
            wifi_only_auto_cache: v.wifi_only_auto_cache,
            prefetch_queue_count: u32::try_from(v.prefetch_queue_count).unwrap_or(u32::MAX),
            auto_pin_starred: v.auto_pin_starred,
            auto_pin_weekly_radar: v.auto_pin_weekly_radar,
            auto_pin_active_seasonal: v.auto_pin_active_seasonal,
            auto_pin_drive_mix: v.auto_pin_drive_mix,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiClientConfig {
    pub db_path: String,
    pub cache_dir: String,
    pub cover_art_dir: String,
    pub soulbeet_base_url: Option<String>,
    pub soulbeet_auth: FfiSoulbeetAuth,
    pub navidrome: Option<FfiNavidromeCredentials>,
    pub device_id: String,
    pub device_name: String,
    pub platform: FfiDevicePlatform,
    pub offline_only: bool,
    pub cache_policy: FfiCachePolicy,
}

impl From<FfiClientConfig> for ClientConfig {
    fn from(v: FfiClientConfig) -> Self {
        Self {
            db_path: PathBuf::from(v.db_path),
            cache_dir: PathBuf::from(v.cache_dir),
            cover_art_dir: PathBuf::from(v.cover_art_dir),
            soulbeet_base_url: v.soulbeet_base_url,
            soulbeet_auth: v.soulbeet_auth.into(),
            navidrome: v.navidrome.map(Into::into),
            device_id: v.device_id,
            device_name: v.device_name,
            platform: v.platform.into(),
            offline_only: v.offline_only,
            cache_policy: v.cache_policy.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiClientBootstrap {
    pub user_id: String,
    pub username: String,
    pub is_admin: bool,
    pub navidrome: Option<FfiNavidromeCredentials>,
    pub promote_threshold: u8,
    pub auto_delete_enabled: Option<bool>,
    pub discovery_enabled: bool,
    pub locale: Option<String>,
    pub scrobble_discovery_previews: Option<bool>,
    pub scrobble_discovery_generation: Option<i64>,
    /// The server keeps catalog covers: ask `catalog_cover` for them.
    #[uniffi(default = false)]
    pub catalog_covers: bool,
    /// Songs outside the library can have a preview: ask `find_clips` for them.
    #[uniffi(default = false)]
    pub clips: bool,
}

impl From<ClientBootstrapDto> for FfiClientBootstrap {
    fn from(v: ClientBootstrapDto) -> Self {
        Self {
            user_id: v.user_id,
            username: v.username,
            is_admin: v.is_admin,
            navidrome: v.navidrome.map(Into::into),
            promote_threshold: v.promote_threshold,
            auto_delete_enabled: v.auto_delete_enabled,
            discovery_enabled: v.discovery_enabled,
            locale: v.locale,
            scrobble_discovery_previews: v.scrobble_discovery_previews,
            scrobble_discovery_generation: v.scrobble_discovery_generation,
            catalog_covers: v.capabilities.catalog_covers,
            clips: v.clips,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiLibraryPreferences {
    pub accept_shares: bool,
    /// Absent on servers without word timing preferences.
    pub lrclib_word_timing: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, uniffi::Record)]
pub struct FfiDiscoveryHistory {
    pub server: String,
    pub user_id: String,
    pub session_id: String,
    pub enabled: bool,
    pub generation: i64,
}

// ============================================================================
// Playback & Cache DTOs
// ============================================================================

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiHttpHeader {
    pub name: String,
    pub value: String,
}

// The value carries the Soulbeet session, so Debug shows only the name.
impl std::fmt::Debug for FfiHttpHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FfiHttpHeader")
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

impl From<(String, String)> for FfiHttpHeader {
    fn from((name, value): (String, String)) -> Self {
        Self { name, value }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPlaybackSource {
    LocalFile {
        path: String,
        format: String,
        bit_rate: Option<u32>,
    },
    StreamUrl {
        url: String,
        format: String,
        bit_rate: Option<u32>,
        headers: Vec<FfiHttpHeader>,
    },
}

impl std::fmt::Debug for FfiPlaybackSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LocalFile {
                path,
                format,
                bit_rate,
            } => f
                .debug_struct("LocalFile")
                .field("path", path)
                .field("format", format)
                .field("bit_rate", bit_rate)
                .finish(),
            Self::StreamUrl {
                format,
                bit_rate,
                headers,
                ..
            } => f
                .debug_struct("StreamUrl")
                .field("url", &"[REDACTED]")
                .field("format", format)
                .field("bit_rate", bit_rate)
                .field("headers", headers)
                .finish(),
        }
    }
}

impl From<PlaybackSource> for FfiPlaybackSource {
    fn from(v: PlaybackSource) -> Self {
        match v {
            PlaybackSource::LocalFile {
                path,
                format,
                bit_rate,
            } => Self::LocalFile {
                path,
                format,
                bit_rate,
            },
            PlaybackSource::RemoteStream {
                url,
                format,
                bit_rate,
                headers,
            } => Self::StreamUrl {
                url,
                format,
                bit_rate,
                headers: headers.into_iter().map(Into::into).collect(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCacheStats {
    pub total_audio_bytes: u64,
    pub pinned_audio_bytes: u64,
    pub unpinned_audio_bytes: u64,
    pub cached_track_count: u64,
    pub pinned_track_count: u64,
    pub total_cover_art_bytes: u64,
    pub cached_cover_art_count: u64,
    pub max_audio_bytes: u64,
}

impl From<CacheStats> for FfiCacheStats {
    fn from(v: CacheStats) -> Self {
        Self {
            total_audio_bytes: v.total_audio_bytes,
            pinned_audio_bytes: v.pinned_audio_bytes,
            unpinned_audio_bytes: v.unpinned_audio_bytes,
            cached_track_count: v.cached_track_count,
            pinned_track_count: v.pinned_track_count,
            total_cover_art_bytes: v.total_cover_art_bytes,
            cached_cover_art_count: v.cached_cover_art_count,
            max_audio_bytes: v.max_audio_bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPinTarget {
    Track { id: String },
    Album { id: String },
    Artist { id: String },
    Playlist { id: String },
    Starred,
    WeeklyRadar,
    SeasonalPack { slug: String },
    DriveMix,
}

impl From<FfiPinTarget> for PinTarget {
    fn from(v: FfiPinTarget) -> Self {
        match v {
            FfiPinTarget::Track { id } => Self::Track(id),
            FfiPinTarget::Album { id } => Self::Album(id),
            FfiPinTarget::Artist { id } => Self::Artist(id),
            FfiPinTarget::Playlist { id } => Self::Playlist(id),
            FfiPinTarget::Starred => Self::Starred,
            FfiPinTarget::WeeklyRadar => Self::WeeklyRadar,
            FfiPinTarget::SeasonalPack { slug } => Self::SeasonalPack(slug),
            FfiPinTarget::DriveMix => Self::DriveMix,
        }
    }
}

impl From<PinTarget> for FfiPinTarget {
    fn from(v: PinTarget) -> Self {
        match v {
            PinTarget::Track(id) => Self::Track { id },
            PinTarget::Album(id) => Self::Album { id },
            PinTarget::Artist(id) => Self::Artist { id },
            PinTarget::Playlist(id) => Self::Playlist { id },
            PinTarget::Starred => Self::Starred,
            PinTarget::WeeklyRadar => Self::WeeklyRadar,
            PinTarget::SeasonalPack(slug) => Self::SeasonalPack { slug },
            PinTarget::DriveMix => Self::DriveMix,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPinState {
    pub target: FfiPinTarget,
    pub pinned_at: i64,
}

impl From<PinRecord> for FfiPinState {
    fn from(v: PinRecord) -> Self {
        Self {
            target: v.target.into(),
            pinned_at: v.pinned_at,
        }
    }
}

/// What a kept collection still lacks.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPendingPin {
    pub missing: Vec<String>,
    /// The missing songs to load now. The others failed a moment ago or were stopped.
    pub due: Vec<String>,
    /// A download of it ended without every song. It stays so until none is missing.
    pub incomplete: bool,
}

impl From<PendingPin> for FfiPendingPin {
    fn from(v: PendingPin) -> Self {
        Self { missing: v.missing, due: v.due, incomplete: v.incomplete }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDownloadOutcome {
    pub track_id: String,
    pub local_path: String,
    pub format: String,
    pub bit_rate: Option<u32>,
    pub size_bytes: u64,
    pub pinned: bool,
    pub pin_source: Option<String>,
    pub downloaded_at: i64,
    pub last_accessed_at: i64,
}

impl From<OfflineTrackEntry> for FfiDownloadOutcome {
    fn from(v: OfflineTrackEntry) -> Self {
        Self {
            track_id: v.track_id,
            local_path: v.local_path,
            format: v.format,
            bit_rate: v.bit_rate.map(|b| u32::try_from(b.max(0)).unwrap_or(u32::MAX)),
            size_bytes: v.size_bytes.max(0) as u64,
            pinned: v.pinned,
            pin_source: v.pin_source,
            downloaded_at: v.downloaded_at,
            last_accessed_at: v.last_accessed_at,
        }
    }
}

// ============================================================================
// Sync & Library DTOs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiSyncReport {
    pub full_sync: bool,
    pub artists_synced: u64,
    pub albums_synced: u64,
    pub tracks_synced: u64,
    pub playlists_synced: u64,
    pub discovery_tracks_synced: u64,
    pub starred_reconciled: u64,
    pub warnings: Vec<String>,
}

impl From<SyncReport> for FfiSyncReport {
    fn from(v: SyncReport) -> Self {
        Self {
            full_sync: v.full_sync,
            artists_synced: v.artists_synced as u64,
            albums_synced: v.albums_synced as u64,
            tracks_synced: v.tracks_synced as u64,
            playlists_synced: v.playlists_synced as u64,
            discovery_tracks_synced: v.discovery_tracks_synced as u64,
            starred_reconciled: v.starred_reconciled as u64,
            warnings: v.warnings,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiArtist {
    pub id: String,
    pub name: String,
    pub album_count: i64,
    pub cover_art_id: Option<String>,
    pub starred: bool,
    pub musicbrainz_id: Option<String>,
    pub updated_at: i64,
}

impl From<LocalArtist> for FfiArtist {
    fn from(v: LocalArtist) -> Self {
        Self {
            id: v.id,
            name: v.name,
            album_count: v.album_count,
            cover_art_id: v.cover_art_id,
            starred: v.starred,
            musicbrainz_id: v.musicbrainz_id,
            updated_at: v.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAlbum {
    pub id: String,
    pub name: String,
    pub artist_id: Option<String>,
    pub artist_name: String,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub song_count: i64,
    pub duration_secs: i64,
    pub cover_art_id: Option<String>,
    pub starred: bool,
    pub created_at: Option<String>,
    pub updated_at: i64,
    /// The same as of the `FfiOnlineAlbumMatch` that is this album.
    #[uniffi(default = None)]
    pub library_key: Option<String>,
}

impl From<LocalAlbum> for FfiAlbum {
    fn from(v: LocalAlbum) -> Self {
        Self {
            library_key: Some(one_key(album_dedup_key(&v.artist_name, &v.name))),
            id: v.id,
            name: v.name,
            artist_id: v.artist_id,
            artist_name: v.artist_name,
            year: v.year,
            genre: v.genre,
            song_count: v.song_count,
            duration_secs: v.duration_secs,
            cover_art_id: v.cover_art_id,
            starred: v.starred,
            created_at: v.created_at,
            updated_at: v.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiTrack {
    pub id: String,
    pub title: String,
    pub artist_id: Option<String>,
    pub artist_name: String,
    pub album_id: Option<String>,
    pub album_name: String,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    pub duration_secs: i64,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub bit_rate: Option<i64>,
    pub suffix: Option<String>,
    pub content_type: Option<String>,
    pub size_bytes: Option<i64>,
    pub cover_art_id: Option<String>,
    pub path: Option<String>,
    pub starred: bool,
    pub user_rating: i64,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
    pub musicbrainz_id: Option<String>,
    pub is_discovery: bool,
    pub rg_track_gain: Option<f32>,
    pub rg_album_gain: Option<f32>,
    pub rg_track_peak: Option<f32>,
    pub rg_album_peak: Option<f32>,
    pub updated_at: i64,
    /// Its bitrate says nothing about its quality.
    #[uniffi(default = false)]
    pub is_lossless: bool,
    /// A Discovery song of a seasonal mix. It leaves with its season, so nobody is asked about it.
    #[uniffi(default = false)]
    pub is_seasonal: bool,
}

impl From<LocalTrack> for FfiTrack {
    fn from(v: LocalTrack) -> Self {
        Self {
            is_seasonal: v.is_seasonal,
            is_lossless: v
                .suffix
                .as_deref()
                .is_some_and(shared::metadata::is_lossless_format),
            id: v.id,
            title: v.title,
            artist_id: v.artist_id,
            artist_name: v.artist_name,
            album_id: v.album_id,
            album_name: v.album_name,
            track_number: v.track_number,
            disc_number: v.disc_number,
            duration_secs: v.duration_secs,
            year: v.year,
            genre: v.genre,
            bit_rate: v.bit_rate,
            suffix: v.suffix,
            content_type: v.content_type,
            size_bytes: v.size_bytes,
            cover_art_id: v.cover_art_id,
            path: v.path,
            starred: v.starred,
            user_rating: v.user_rating,
            play_count: v.play_count,
            last_played_at: v.last_played_at,
            musicbrainz_id: v.musicbrainz_id,
            is_discovery: v.is_discovery,
            rg_track_gain: v.rg_track_gain,
            rg_album_gain: v.rg_album_gain,
            rg_track_peak: v.rg_track_peak,
            rg_album_peak: v.rg_album_peak,
            updated_at: v.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPlaylist {
    pub id: String,
    pub name: String,
    pub comment: Option<String>,
    pub owner: Option<String>,
    pub song_count: i64,
    pub duration_secs: i64,
    pub cover_art_id: Option<String>,
    pub is_smart: bool,
    pub kind: String,
    pub slug: Option<String>,
    pub changed_at: Option<String>,
    pub offline_priority: bool,
    pub updated_at: i64,
}

impl From<LocalPlaylist> for FfiPlaylist {
    fn from(v: LocalPlaylist) -> Self {
        Self {
            id: v.id,
            name: v.name,
            comment: v.comment,
            owner: v.owner,
            song_count: v.song_count,
            duration_secs: v.duration_secs,
            cover_art_id: v.cover_art_id,
            is_smart: v.is_smart,
            kind: v.kind,
            slug: v.slug,
            changed_at: v.changed_at,
            offline_priority: v.offline_priority,
            updated_at: v.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiscoveryTrack {
    pub id: String,
    pub song_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub folder_path: Option<String>,
    pub profile_slug: Option<String>,
    pub mix_slug: Option<String>,
    pub status: String,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
    pub reason_json: Option<String>,
    pub exclude_from_core_taste: bool,
    pub updated_at: i64,
}

impl From<LocalDiscoveryTrack> for FfiDiscoveryTrack {
    fn from(v: LocalDiscoveryTrack) -> Self {
        Self {
            id: v.id,
            song_id: v.song_id,
            artist: v.artist,
            title: v.title,
            album: v.album,
            folder_path: v.folder_path,
            profile_slug: v.profile_slug,
            mix_slug: v.mix_slug,
            status: v.status,
            created_at: v.created_at,
            expires_at: v.expires_at,
            reason_json: v.reason_json,
            exclude_from_core_taste: v.exclude_from_core_taste,
            updated_at: v.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiLibraryStats {
    pub artist_count: u64,
    pub album_count: u64,
    pub track_count: u64,
    pub playlist_count: u64,
    pub starred_track_count: u64,
    pub pending_discovery_count: u64,
    /// Whether the whole library was read from the server once. Until then no songs means nothing.
    pub read_whole: bool,
    /// `None` until the server has said it.
    pub navidrome: Option<FfiNavidromeLink>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiNavidromeLink {
    Linked,
    NotLinked,
    /// The server has no Navidrome at all.
    NotSetUp,
}

impl From<NavidromeLink> for FfiNavidromeLink {
    fn from(v: NavidromeLink) -> Self {
        match v {
            NavidromeLink::Linked => Self::Linked,
            NavidromeLink::NotLinked => Self::NotLinked,
            NavidromeLink::NotSetUp => Self::NotSetUp,
        }
    }
}

impl From<LibraryStats> for FfiLibraryStats {
    fn from(v: LibraryStats) -> Self {
        Self {
            artist_count: v.artist_count,
            album_count: v.album_count,
            track_count: v.track_count,
            playlist_count: v.playlist_count,
            starred_track_count: v.starred_track_count,
            pending_discovery_count: v.pending_discovery_count,
            read_whole: v.read_whole,
            navidrome: v.navidrome.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTrackSort {
    Title,
    Artist,
    Album,
    RecentlyAdded,
    PlayCount,
    Rating,
    Year,
    Duration,
}

impl From<FfiTrackSort> for TrackSort {
    fn from(v: FfiTrackSort) -> Self {
        match v {
            FfiTrackSort::Title => Self::Title,
            FfiTrackSort::Artist => Self::Artist,
            FfiTrackSort::Album => Self::Album,
            FfiTrackSort::RecentlyAdded => Self::RecentlyAdded,
            FfiTrackSort::PlayCount => Self::PlayCount,
            FfiTrackSort::Rating => Self::Rating,
            FfiTrackSort::Year => Self::Year,
            FfiTrackSort::Duration => Self::Duration,
        }
    }
}

impl From<TrackSort> for FfiTrackSort {
    fn from(v: TrackSort) -> Self {
        match v {
            TrackSort::Title => Self::Title,
            TrackSort::Artist => Self::Artist,
            TrackSort::Album => Self::Album,
            TrackSort::RecentlyAdded => Self::RecentlyAdded,
            TrackSort::PlayCount => Self::PlayCount,
            TrackSort::Rating => Self::Rating,
            TrackSort::Year => Self::Year,
            TrackSort::Duration => Self::Duration,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiTrackPage {
    pub tracks: Vec<FfiTrack>,
    pub total_count: u64,
}

impl From<TrackPage> for FfiTrackPage {
    fn from(v: TrackPage) -> Self {
        Self {
            tracks: v.tracks.into_iter().map(Into::into).collect(),
            total_count: v.total_count,
        }
    }
}

// ============================================================================
// Outbox & Curation DTOs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, sqlx::FromRow)]
pub struct FfiDiscoveryPlay {
    pub play_id: String,
    pub song_id: String,
    pub discovery_track_id: Option<String>,
    pub started_at_ms: i64,
    pub generation: i64,
    pub expected_user_id: String,
    pub expected_server: String,
    pub expected_session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiOutboxMutation {
    Scrobble {
        song_id: String,
        submission: bool,
        played_at_unix: i64,
    },
    Keep {
        song_id: String,
        discovery_track_id: Option<String>,
        target_folder_id: Option<String>,
    },
    Star {
        song_id: String,
        discovery_track_id: Option<String>,
    },
    Unstar {
        song_id: String,
        discovery_track_id: Option<String>,
    },
    Rate {
        song_id: String,
        rating: u8,
        discovery_track_id: Option<String>,
    },
    Drop {
        song_id: String,
        discovery_track_id: Option<String>,
        confirm_delete: bool,
    },
}

impl TryFrom<FfiOutboxMutation> for OutboxMutation {
    type Error = FfiError;

    fn try_from(v: FfiOutboxMutation) -> Result<Self, Self::Error> {
        match v {
            FfiOutboxMutation::Scrobble {
                song_id,
                submission,
                played_at_unix,
            } => Ok(Self::Scrobble {
                song_id,
                submission,
                played_at_unix,
            }),
            FfiOutboxMutation::Keep {
                song_id,
                discovery_track_id,
                target_folder_id,
            } => Ok(Self::Keep {
                song_id,
                discovery_track_id,
                target_folder_id,
            }),
            FfiOutboxMutation::Star {
                song_id,
                discovery_track_id,
            } => Ok(Self::Star {
                song_id,
                starred: true,
                discovery_track_id,
            }),
            FfiOutboxMutation::Unstar {
                song_id,
                discovery_track_id,
            } => Ok(Self::Star {
                song_id,
                starred: false,
                discovery_track_id,
            }),
            FfiOutboxMutation::Rate {
                song_id,
                rating,
                discovery_track_id,
            } => {
                if rating > 5 {
                    return Err(FfiError::InvalidInput {
                        detail: format!("rating must be between 0 and 5 (got {rating})"),
                    });
                }
                Ok(Self::Rate {
                    song_id,
                    rating,
                    discovery_track_id,
                })
            }
            FfiOutboxMutation::Drop {
                song_id,
                discovery_track_id,
                confirm_delete,
            } => Ok(Self::Drop {
                song_id,
                discovery_track_id,
                confirm_delete,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiOutboxRow {
    pub seq: i64,
    pub idempotency_key: String,
    pub kind: String,
    pub song_id: String,
    pub payload_json: String,
    pub created_at: i64,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub next_retry_at: i64,
    pub dead_letter: bool,
}

impl From<OutboxRow> for FfiOutboxRow {
    fn from(v: OutboxRow) -> Self {
        Self {
            seq: v.seq,
            idempotency_key: v.idempotency_key,
            kind: v.kind,
            song_id: v.song_id,
            payload_json: v.payload_json,
            created_at: v.created_at,
            attempts: v.attempts,
            last_error: v.last_error,
            next_retry_at: v.next_retry_at,
            dead_letter: v.dead_letter,
        }
    }
}

/// A Keep that the server would not take. The song is what it was before.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiRefusedDecision {
    pub song_id: String,
    pub discovery_track_id: Option<String>,
    pub title: String,
    pub artist: String,
    /// It waits in Discovery again.
    pub waits_again: bool,
}

impl From<RefusedDecision> for FfiRefusedDecision {
    fn from(v: RefusedDecision) -> Self {
        Self {
            song_id: v.song_id,
            discovery_track_id: v.discovery_track_id,
            title: v.title,
            artist: v.artist,
            waits_again: v.waits_again,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiOutboxSummary {
    pub pending_count: u64,
    pub dead_letter_count: u64,
    pub oldest_pending_at: Option<i64>,
    pub last_error: Option<String>,
}

impl From<OutboxSummary> for FfiOutboxSummary {
    fn from(v: OutboxSummary) -> Self {
        Self {
            pending_count: v.pending_count as u64,
            dead_letter_count: v.dead_letter_count as u64,
            oldest_pending_at: v.oldest_pending_at,
            last_error: v.last_error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDrainReport {
    pub replayed: u64,
    pub failed: u64,
    pub remaining: u64,
    pub next_retry_at: Option<i64>,
}

impl From<DrainReport> for FfiDrainReport {
    fn from(v: DrainReport) -> Self {
        Self {
            replayed: v.replayed as u64,
            failed: v.failed as u64,
            remaining: v.remaining as u64,
            next_retry_at: v.next_retry_at,
        }
    }
}

// ============================================================================
// Unified Search DTOs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiOnlineTrackMatch {
    pub id: String,
    pub mbid: String,
    pub release_mbid: Option<String>,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub album: String,
    pub album_id: Option<String>,
    pub duration_secs: u32,
    pub year: Option<u32>,
    pub cover_url: Option<String>,
    pub variant_label: Option<String>,
    pub provider: String,
    /// Finds it in `FfiOnItsWay.songs`.
    #[uniffi(default = None)]
    pub name_key: Option<String>,
    /// The same after a rebuild of the catalog, see `CatalogTrack`.
    #[uniffi(default = None)]
    pub key: Option<String>,
    #[uniffi(default = None)]
    pub disc: Option<u32>,
    #[uniffi(default = None)]
    pub position: Option<u32>,
    #[uniffi(default = None)]
    pub release_group_mbid: Option<String>,
}

impl From<RemoteCatalogTrack> for FfiOnlineTrackMatch {
    fn from(v: RemoteCatalogTrack) -> Self {
        Self {
            name_key: name_key(&v.artist, &v.title).map(one_key),
            id: v.id,
            mbid: v.mbid,
            release_mbid: v.release_mbid,
            title: v.title,
            artist: v.artist,
            artist_id: v.artist_id,
            album: v.album,
            album_id: v.album_id,
            duration_secs: v.duration_secs,
            year: v.year,
            cover_url: v.cover_url,
            variant_label: v.variant_label,
            provider: v.provider,
            key: v.key,
            disc: v.disc,
            position: v.position,
            release_group_mbid: v.release_group_mbid,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiOnlineAlbumMatch {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub release_date: Option<String>,
    pub cover_url: Option<String>,
    pub mbid: Option<String>,
    pub release_types: Vec<String>,
    pub track_count: Option<u32>,
    pub provider: String,
    /// Finds it in `FfiOnItsWay.albums`.
    #[uniffi(default = None)]
    pub name_key: Option<String>,
    /// Finds any edition of it in the library, see `FfiAlbum`.
    #[uniffi(default = None)]
    pub library_key: Option<String>,
    #[uniffi(default = None)]
    pub release_group_mbid: Option<String>,
    #[uniffi(default = None)]
    pub country: Option<String>,
    #[uniffi(default = None)]
    pub format: Option<String>,
    /// What tells this edition from the others.
    #[uniffi(default = None)]
    pub edition: Option<String>,
}

/// `album` with the keys it is found by, for one put together outside the core.
#[uniffi::export]
pub fn keyed_album(album: FfiOnlineAlbumMatch) -> FfiOnlineAlbumMatch {
    RemoteCatalogAlbum::from(album).into()
}

impl From<RemoteCatalogAlbum> for FfiOnlineAlbumMatch {
    fn from(v: RemoteCatalogAlbum) -> Self {
        Self {
            name_key: name_key(&v.artist, &v.title).map(one_key),
            library_key: Some(one_key(album_dedup_key(&v.artist, &v.title))),
            id: v.id,
            title: v.title,
            artist: v.artist,
            artist_id: v.artist_id,
            release_date: v.release_date,
            cover_url: v.cover_url,
            mbid: v.mbid,
            release_types: v.release_types,
            track_count: v.track_count,
            provider: v.provider,
            release_group_mbid: v.release_group_mbid,
            country: v.country,
            format: v.format,
            edition: v.edition,
        }
    }
}

impl From<FfiOnlineAlbumMatch> for RemoteCatalogAlbum {
    fn from(v: FfiOnlineAlbumMatch) -> Self {
        Self {
            id: v.id,
            title: v.title,
            artist: v.artist,
            artist_id: v.artist_id,
            release_date: v.release_date,
            cover_url: v.cover_url,
            mbid: v.mbid,
            release_types: v.release_types,
            track_count: v.track_count,
            provider: v.provider,
            release_group_mbid: v.release_group_mbid,
            country: v.country,
            format: v.format,
            edition: v.edition,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiOnlineArtistMatch {
    pub id: String,
    pub name: String,
    pub disambiguation: Option<String>,
    pub picture_url: Option<String>,
    pub fan_count: Option<u64>,
    pub mbid: Option<String>,
    pub provider: String,
}

impl From<RemoteCatalogArtist> for FfiOnlineArtistMatch {
    fn from(v: RemoteCatalogArtist) -> Self {
        Self {
            id: v.id,
            name: v.name,
            disambiguation: v.disambiguation,
            picture_url: v.picture_url,
            fan_count: v.fan_count,
            mbid: v.mbid,
            provider: v.provider,
        }
    }
}

/// Hears an answer of the catalog while the rest of it is still looked up. A search that the app
/// has dropped can still call once.
#[uniffi::export(callback_interface)]
pub trait CatalogSearchListener: Send + Sync {
    /// Takes the place of the part before, whose rows it starts with in the same order.
    fn on_part(&self, found: FfiRemoteCatalogResults);
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiRemoteCatalogResults {
    pub query: String,
    pub provider: String,
    pub fallback_used: bool,
    pub tracks: Vec<FfiOnlineTrackMatch>,
    pub albums: Vec<FfiOnlineAlbumMatch>,
    pub artists: Vec<FfiOnlineArtistMatch>,
    pub tabs: FfiCatalogTabs,
    /// The kinds of rows still being looked up. `tabs` says nothing of them yet.
    #[uniffi(default = [])]
    pub pending: Vec<FfiCatalogSection>,
}

impl FfiRemoteCatalogResults {
    fn new(ask: &CatalogAsk, v: RemoteCatalogResults) -> Self {
        Self {
            tabs: FfiCatalogTabs::new(ask, &v.rows()),
            query: v.query,
            provider: v.provider,
            fallback_used: v.fallback_used,
            tracks: v.tracks.into_iter().map(Into::into).collect(),
            albums: v.albums.into_iter().map(Into::into).collect(),
            artists: v.artists.into_iter().map(Into::into).collect(),
            pending: v.pending.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiRemoteAlbumDetail {
    pub album: FfiOnlineAlbumMatch,
    pub tracks: Vec<FfiOnlineTrackMatch>,
}

impl From<RemoteAlbumDetail> for FfiRemoteAlbumDetail {
    fn from(v: RemoteAlbumDetail) -> Self {
        Self {
            album: v.album.into(),
            tracks: v.tracks.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiRemoteArtistDetail {
    pub artist: FfiOnlineArtistMatch,
    pub provider: String,
    pub others: Vec<FfiOnlineArtistMatch>,
    pub top_tracks: Vec<FfiOnlineTrackMatch>,
    pub albums: Vec<FfiOnlineAlbumMatch>,
    /// Whether nothing of what the artist released is left out of `albums`.
    #[uniffi(default = true)]
    pub complete: bool,
    /// More albums are still being looked up.
    #[uniffi(default = false)]
    pub albums_pending: bool,
}

/// Hears the page of an artist while more albums are still looked up. A page that the app has
/// dropped can still call once.
#[uniffi::export(callback_interface)]
pub trait CatalogArtistListener: Send + Sync {
    fn on_part(&self, found: FfiRemoteArtistDetail);
}

impl From<RemoteArtistDetail> for FfiRemoteArtistDetail {
    fn from(v: RemoteArtistDetail) -> Self {
        Self {
            artist: v.artist.into(),
            provider: v.provider,
            others: v.others.into_iter().map(Into::into).collect(),
            top_tracks: v.top_tracks.into_iter().map(Into::into).collect(),
            albums: v.albums.into_iter().map(Into::into).collect(),
            complete: v.albums_complete && v.singles_complete,
            albums_pending: !v.pending.is_empty(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiSearchResults {
    pub query: String,
    pub offline_only: bool,
    pub elapsed_ms: u64,
    pub local_tracks: Vec<FfiTrack>,
    pub local_albums: Vec<FfiAlbum>,
    pub local_artists: Vec<FfiArtist>,
    pub online_tracks: Vec<FfiOnlineTrackMatch>,
    pub online_albums: Vec<FfiOnlineAlbumMatch>,
    pub online_artists: Vec<FfiOnlineArtistMatch>,
    pub remote_provider: Option<String>,
    pub remote_fallback_used: bool,
}

impl From<SearchResults> for FfiSearchResults {
    fn from(v: SearchResults) -> Self {
        Self {
            query: v.query,
            offline_only: v.offline_only,
            elapsed_ms: v.elapsed_ms,
            local_tracks: v.local_tracks.into_iter().map(Into::into).collect(),
            local_albums: v.local_albums.into_iter().map(Into::into).collect(),
            local_artists: v.local_artists.into_iter().map(Into::into).collect(),
            online_tracks: v.remote_tracks.into_iter().map(Into::into).collect(),
            online_albums: v.remote_albums.into_iter().map(Into::into).collect(),
            online_artists: v.remote_artists.into_iter().map(Into::into).collect(),
            remote_provider: v.remote_provider,
            remote_fallback_used: v.remote_fallback_used,
        }
    }
}

// ============================================================================
// Android Auto DTOs
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAutoNodeKind {
    Tab,
    Folder,
    Playlist,
    Album,
    Artist,
    Track,
    RadioSeed,
}

impl From<AutoBrowseKind> for FfiAutoNodeKind {
    fn from(v: AutoBrowseKind) -> Self {
        match v {
            AutoBrowseKind::Tab => Self::Tab,
            AutoBrowseKind::Folder => Self::Folder,
            AutoBrowseKind::Playlist => Self::Playlist,
            AutoBrowseKind::Album => Self::Album,
            AutoBrowseKind::Artist => Self::Artist,
            AutoBrowseKind::Track => Self::Track,
            AutoBrowseKind::RadioSeed => Self::RadioSeed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAutoBrowseGroupKind {
    RightNow,
    DailyMixes,
    Discover,
    ContinueListening,
    QuickStations,
    Genres,
    ArtistRadio,
    Artists,
    Albums,
}

impl From<AutoBrowseGroupKind> for FfiAutoBrowseGroupKind {
    fn from(v: AutoBrowseGroupKind) -> Self {
        match v {
            AutoBrowseGroupKind::RightNow => Self::RightNow,
            AutoBrowseGroupKind::DailyMixes => Self::DailyMixes,
            AutoBrowseGroupKind::Discover => Self::Discover,
            AutoBrowseGroupKind::ContinueListening => Self::ContinueListening,
            AutoBrowseGroupKind::QuickStations => Self::QuickStations,
            AutoBrowseGroupKind::Genres => Self::Genres,
            AutoBrowseGroupKind::ArtistRadio => Self::ArtistRadio,
            AutoBrowseGroupKind::Artists => Self::Artists,
            AutoBrowseGroupKind::Albums => Self::Albums,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAutoBrowseNode {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub kind: FfiAutoNodeKind,
    pub playable: bool,
    pub browsable: bool,
    pub cover_art_id: Option<String>,
    pub cover_art_local_path: Option<String>,
    pub is_offline_ready: bool,
    pub is_pending_discovery: bool,
    pub group_title: Option<String>,
    pub group_kind: Option<FfiAutoBrowseGroupKind>,
    pub sleeve_slug: Option<String>,
}

impl From<AutoBrowseNode> for FfiAutoBrowseNode {
    fn from(v: AutoBrowseNode) -> Self {
        Self {
            id: v.id,
            title: v.title,
            subtitle: v.subtitle,
            kind: v.kind.into(),
            playable: v.playable,
            browsable: v.browsable,
            cover_art_id: v.cover_art_id,
            cover_art_local_path: v.cover_art_local_path,
            is_offline_ready: v.is_offline_ready,
            is_pending_discovery: v.is_pending_discovery,
            group_title: v.group_title,
            group_kind: v.group_kind.map(Into::into),
            sleeve_slug: v.sleeve_slug,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiVoiceMatchKind {
    Playlist,
    Artist,
    Album,
    Track,
}

impl From<VoiceMatchKind> for FfiVoiceMatchKind {
    fn from(v: VoiceMatchKind) -> Self {
        match v {
            VoiceMatchKind::Playlist => Self::Playlist,
            VoiceMatchKind::Artist => Self::Artist,
            VoiceMatchKind::Album => Self::Album,
            VoiceMatchKind::Track => Self::Track,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiVoiceMatchResult {
    pub kind: FfiVoiceMatchKind,
    pub target_id: String,
    pub label: String,
    pub track_ids: Vec<String>,
    pub elapsed_ms: u64,
}

impl From<VoiceMatchResult> for FfiVoiceMatchResult {
    fn from(v: VoiceMatchResult) -> Self {
        Self {
            kind: v.kind.into(),
            target_id: v.target_id,
            label: v.label,
            track_ids: v.track_ids,
            elapsed_ms: v.elapsed_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiActiveDiscoveryPlay {
    pub play_id: String,
    pub song_id: String,
    pub discovery_track_id: Option<String>,
    pub started_at_ms: i64,
    pub expected_server: String,
    pub expected_user_id: String,
    pub generation: Option<i64>,
    pub is_preview: Option<bool>,
    pub listened_ms: u64,
    pub submitted: bool,
}

impl From<FfiActiveDiscoveryPlay> for ActiveDiscoveryPlay {
    fn from(v: FfiActiveDiscoveryPlay) -> Self {
        Self {
            play_id: v.play_id,
            song_id: v.song_id,
            discovery_track_id: v.discovery_track_id,
            started_at_ms: v.started_at_ms,
            expected_server: v.expected_server,
            expected_user_id: v.expected_user_id,
            generation: v.generation,
            is_preview: v.is_preview,
            listened_ms: v.listened_ms,
            submitted: v.submitted,
        }
    }
}

impl From<ActiveDiscoveryPlay> for FfiActiveDiscoveryPlay {
    fn from(v: ActiveDiscoveryPlay) -> Self {
        Self {
            play_id: v.play_id,
            song_id: v.song_id,
            discovery_track_id: v.discovery_track_id,
            started_at_ms: v.started_at_ms,
            expected_server: v.expected_server,
            expected_user_id: v.expected_user_id,
            generation: v.generation,
            is_preview: v.is_preview,
            listened_ms: v.listened_ms,
            submitted: v.submitted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPersistedPlaybackSession {
    pub queue_track_ids: Vec<String>,
    pub current_index: u32,
    pub position_ms: u64,
    pub is_playing: bool,
    pub source_label: Option<String>,
    pub updated_at: i64,
    #[uniffi(default = [])]
    pub shuffle_order: Vec<u32>,
    #[uniffi(default = [])]
    pub endless_indices: Vec<u32>,
    #[uniffi(default = [])]
    pub pick_indices: Vec<u32>,
    #[uniffi(default = None)]
    pub active_play: Option<FfiActiveDiscoveryPlay>,
}

impl From<FfiPersistedPlaybackSession> for PersistedPlaybackSession {
    fn from(v: FfiPersistedPlaybackSession) -> Self {
        Self {
            queue_track_ids: v.queue_track_ids,
            current_index: v.current_index as usize,
            position_ms: v.position_ms,
            is_playing: v.is_playing,
            source_label: v.source_label,
            updated_at: v.updated_at,
            shuffle_order: v.shuffle_order,
            endless_indices: v.endless_indices,
            pick_indices: v.pick_indices,
            active_play: v.active_play.map(Into::into),
        }
    }
}

impl From<PersistedPlaybackSession> for FfiPersistedPlaybackSession {
    fn from(v: PersistedPlaybackSession) -> Self {
        Self {
            queue_track_ids: v.queue_track_ids,
            current_index: u32::try_from(v.current_index).unwrap_or(u32::MAX),
            position_ms: v.position_ms,
            is_playing: v.is_playing,
            source_label: v.source_label,
            updated_at: v.updated_at,
            shuffle_order: v.shuffle_order,
            endless_indices: v.endless_indices,
            pick_indices: v.pick_indices,
            active_play: v.active_play.map(Into::into),
        }
    }
}

// ============================================================================
// Multi-Device Connect WS DTOs
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum FfiConnectRepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl From<FfiConnectRepeatMode> for ConnectRepeatMode {
    fn from(v: FfiConnectRepeatMode) -> Self {
        match v {
            FfiConnectRepeatMode::Off => Self::Off,
            FfiConnectRepeatMode::All => Self::All,
            FfiConnectRepeatMode::One => Self::One,
        }
    }
}

impl From<ConnectRepeatMode> for FfiConnectRepeatMode {
    fn from(v: ConnectRepeatMode) -> Self {
        match v {
            ConnectRepeatMode::Off => Self::Off,
            ConnectRepeatMode::All => Self::All,
            ConnectRepeatMode::One => Self::One,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiConnectQueueItem {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_art_id: Option<String>,
    pub duration_ms: u64,
}

impl From<FfiConnectQueueItem> for ConnectQueueItemDto {
    fn from(v: FfiConnectQueueItem) -> Self {
        Self {
            song_id: v.song_id,
            title: v.title,
            artist: v.artist,
            album: v.album,
            cover_art_id: v.cover_art_id,
            duration_ms: v.duration_ms,
            suffix: None,
            content_type: None,
        }
    }
}

impl From<ConnectQueueItemDto> for FfiConnectQueueItem {
    fn from(v: ConnectQueueItemDto) -> Self {
        Self {
            song_id: v.song_id,
            title: v.title,
            artist: v.artist,
            album: v.album,
            cover_art_id: v.cover_art_id,
            duration_ms: v.duration_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMoveReceipt {
    pub move_id: String,
    /// The song that was sent plays there, or is held there if it was sent paused.
    pub settled: bool,
}

impl From<FfiMoveReceipt> for MoveReceipt {
    fn from(v: FfiMoveReceipt) -> Self {
        Self { move_id: v.move_id, settled: v.settled }
    }
}

impl From<MoveReceipt> for FfiMoveReceipt {
    fn from(v: MoveReceipt) -> Self {
        Self { move_id: v.move_id, settled: v.settled }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiPlaybackSnapshot {
    pub song_id: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub cover_art_id: Option<String>,
    pub is_playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub queue_song_ids: Vec<String>,
    pub queue_endless: Vec<bool>,
    pub queue_index: u32,
    pub queue_window_start: u32,
    pub volume: f32,
    pub is_pending_discovery: bool,
    pub updated_at_unix: i64,
    pub updated_at_ms: i64,
    pub shuffle: bool,
    pub repeat_mode: FfiConnectRepeatMode,
    pub muted: bool,
    pub queue_tracks: Vec<FfiConnectQueueItem>,
    pub queue_tracks_offset: u32,
    pub endless: bool,
    #[uniffi(default = None)]
    pub active_play: Option<FfiActiveDiscoveryPlay>,
    /// The favorite and the rating of the current song, if the device tells them.
    #[uniffi(default = None)]
    pub starred: Option<bool>,
    #[uniffi(default = None)]
    pub rating: Option<u8>,
    /// The answer of the device to the music that was last sent to it.
    #[uniffi(default = None)]
    pub receipt: Option<FfiMoveReceipt>,
    /// The music that is left on the device plays or waits on another one now. Only the server
    /// writes it.
    #[uniffi(default = false)]
    pub moved_away: bool,
}

fn validate_volume(volume: f32) -> Result<f32, FfiError> {
    if !volume.is_finite() {
        return Err(FfiError::InvalidInput {
            detail: format!("volume must be finite (got {volume})"),
        });
    }
    Ok(volume.clamp(0.0, 1.0))
}

impl TryFrom<FfiPlaybackSnapshot> for PlaybackSnapshotDto {
    type Error = FfiError;

    fn try_from(v: FfiPlaybackSnapshot) -> Result<Self, Self::Error> {
        let volume = validate_volume(v.volume)?;
        Ok(Self {
            song_id: v.song_id,
            title: v.title,
            artist: v.artist,
            album: v.album,
            cover_art_id: v.cover_art_id,
            is_playing: v.is_playing,
            position_ms: v.position_ms,
            duration_ms: v.duration_ms,
            queue_song_ids: v.queue_song_ids,
            queue_endless: v.queue_endless,
            queue_index: v.queue_index as usize,
            queue_window_start: v.queue_window_start as usize,
            volume,
            is_pending_discovery: v.is_pending_discovery,
            starred: v.starred,
            rating: v.rating,
            updated_at_unix: v.updated_at_unix,
            updated_at_ms: v.updated_at_ms,
            shuffle: v.shuffle,
            repeat_mode: v.repeat_mode.into(),
            muted: v.muted,
            queue_tracks: v.queue_tracks.into_iter().map(Into::into).collect(),
            queue_tracks_offset: v.queue_tracks_offset as usize,
            endless: v.endless,
            active_play: v.active_play.map(Into::into),
            suffix: None,
            content_type: None,
            receipt: v.receipt.map(Into::into),
            moved_away: v.moved_away,
        })
    }
}

impl From<PlaybackSnapshotDto> for FfiPlaybackSnapshot {
    fn from(v: PlaybackSnapshotDto) -> Self {
        Self {
            song_id: v.song_id,
            title: v.title,
            artist: v.artist,
            album: v.album,
            cover_art_id: v.cover_art_id,
            is_playing: v.is_playing,
            position_ms: v.position_ms,
            duration_ms: v.duration_ms,
            queue_song_ids: v.queue_song_ids,
            queue_endless: v.queue_endless,
            queue_index: u32::try_from(v.queue_index).unwrap_or(u32::MAX),
            queue_window_start: u32::try_from(v.queue_window_start).unwrap_or(u32::MAX),
            volume: v.volume,
            is_pending_discovery: v.is_pending_discovery,
            starred: v.starred,
            rating: v.rating,
            updated_at_unix: v.updated_at_unix,
            updated_at_ms: v.updated_at_ms,
            shuffle: v.shuffle,
            repeat_mode: v.repeat_mode.into(),
            muted: v.muted,
            queue_tracks: v.queue_tracks.into_iter().map(Into::into).collect(),
            queue_tracks_offset: u32::try_from(v.queue_tracks_offset).unwrap_or(u32::MAX),
            endless: v.endless,
            active_play: v.active_play.map(Into::into),
            receipt: v.receipt.map(Into::into),
            moved_away: v.moved_away,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiConnectDevice {
    pub device_id: String,
    pub name: String,
    pub platform: FfiDevicePlatform,
    pub is_active: bool,
    pub last_seen_unix: i64,
    pub snapshot: Option<FfiPlaybackSnapshot>,
}

impl From<ConnectDeviceDto> for FfiConnectDevice {
    fn from(v: ConnectDeviceDto) -> Self {
        Self {
            device_id: v.device_id,
            name: v.name,
            platform: v.platform.into(),
            is_active: v.is_active,
            last_seen_unix: v.last_seen_unix,
            snapshot: v.snapshot.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiConnectState {
    pub connected: bool,
    pub devices: Vec<FfiConnectDevice>,
    pub active_device_id: Option<String>,
    pub snapshots: HashMap<String, FfiPlaybackSnapshot>,
}

impl From<ConnectState> for FfiConnectState {
    fn from(v: ConnectState) -> Self {
        Self {
            connected: v.connected,
            devices: v.devices.into_iter().map(Into::into).collect(),
            active_device_id: v.active_device_id,
            snapshots: v
                .snapshots
                .into_iter()
                .map(|(k, snap)| (k, snap.into()))
                .collect(),
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FfiConnectCommand {
    Play,
    Pause,
    TogglePlay,
    Next,
    Previous,
    Seek {
        position_ms: u64,
    },
    SetVolume {
        volume: f32,
    },
    LoadQueue {
        song_ids: Vec<String>,
        start_index: u32,
        start_position_ms: u64,
        autoplay: bool,
    },
    TransferPlayback {
        from_device_id: String,
        snapshot: FfiPlaybackSnapshot,
        /// This device answers with it in its next snapshot.
        move_id: Option<String>,
    },
    SetMute {
        muted: bool,
    },
    SetShuffle {
        enabled: bool,
    },
    SetRepeat {
        mode: FfiConnectRepeatMode,
    },
    JumpToQueueIndex {
        index: u32,
    },
    EnqueueNext {
        song_ids: Vec<String>,
        /// How many copies of each song return to their places. Null for songs that are new there.
        taken_out: Option<u32>,
    },
    EnqueueLast {
        song_ids: Vec<String>,
    },
    RemoveFromQueue {
        index: u32,
        song_id: Option<String>,
    },
    SetEndless {
        enabled: bool,
    },
    ReplaceUpcoming {
        song_ids: Vec<String>,
    },
}

impl TryFrom<FfiConnectCommand> for ConnectCommandDto {
    type Error = FfiError;

    fn try_from(v: FfiConnectCommand) -> Result<Self, Self::Error> {
        match v {
            FfiConnectCommand::Play => Ok(Self::Play),
            FfiConnectCommand::Pause => Ok(Self::Pause),
            FfiConnectCommand::TogglePlay => Ok(Self::TogglePlay),
            FfiConnectCommand::Next => Ok(Self::Next),
            FfiConnectCommand::Previous => Ok(Self::Previous),
            FfiConnectCommand::Seek { position_ms } => Ok(Self::Seek { position_ms }),
            FfiConnectCommand::SetVolume { volume } => Ok(Self::SetVolume {
                volume: validate_volume(volume)?,
            }),
            FfiConnectCommand::LoadQueue {
                song_ids,
                start_index,
                start_position_ms,
                autoplay,
            } => Ok(Self::LoadQueue {
                song_ids,
                start_index: start_index as usize,
                start_position_ms,
                autoplay,
            }),
            FfiConnectCommand::TransferPlayback {
                from_device_id,
                snapshot,
                move_id,
            } => Ok(Self::TransferPlayback {
                from_device_id,
                snapshot: snapshot.try_into()?,
                move_id,
            }),
            FfiConnectCommand::SetMute { muted } => Ok(Self::SetMute { muted }),
            FfiConnectCommand::SetShuffle { enabled } => Ok(Self::SetShuffle { enabled }),
            FfiConnectCommand::SetRepeat { mode } => Ok(Self::SetRepeat { mode: mode.into() }),
            FfiConnectCommand::JumpToQueueIndex { index } => Ok(Self::JumpToQueueIndex {
                index: index as usize,
            }),
            FfiConnectCommand::EnqueueNext { song_ids, taken_out } => Ok(Self::EnqueueNext {
                song_ids,
                taken_out: taken_out.map(|copies| copies as usize),
            }),
            FfiConnectCommand::EnqueueLast { song_ids } => Ok(Self::EnqueueLast { song_ids }),
            FfiConnectCommand::RemoveFromQueue { index, song_id } => Ok(Self::RemoveFromQueue {
                index: index as usize,
                song_id,
            }),
            FfiConnectCommand::SetEndless { enabled } => Ok(Self::SetEndless { enabled }),
            FfiConnectCommand::ReplaceUpcoming { song_ids } => Ok(Self::ReplaceUpcoming { song_ids }),
        }
    }
}

impl From<ConnectCommandDto> for FfiConnectCommand {
    fn from(v: ConnectCommandDto) -> Self {
        match v {
            ConnectCommandDto::Play => Self::Play,
            ConnectCommandDto::Pause => Self::Pause,
            ConnectCommandDto::TogglePlay => Self::TogglePlay,
            ConnectCommandDto::Next => Self::Next,
            ConnectCommandDto::Previous => Self::Previous,
            ConnectCommandDto::Seek { position_ms } => Self::Seek { position_ms },
            ConnectCommandDto::SetVolume { volume } => Self::SetVolume { volume },
            ConnectCommandDto::LoadQueue {
                song_ids,
                start_index,
                start_position_ms,
                autoplay,
            } => Self::LoadQueue {
                song_ids,
                start_index: u32::try_from(start_index).unwrap_or(u32::MAX),
                start_position_ms,
                autoplay,
            },
            ConnectCommandDto::TransferPlayback {
                from_device_id,
                snapshot,
                move_id,
            } => Self::TransferPlayback {
                from_device_id,
                snapshot: snapshot.into(),
                move_id,
            },
            ConnectCommandDto::SetMute { muted } => Self::SetMute { muted },
            ConnectCommandDto::SetShuffle { enabled } => Self::SetShuffle { enabled },
            ConnectCommandDto::SetRepeat { mode } => Self::SetRepeat { mode: mode.into() },
            ConnectCommandDto::JumpToQueueIndex { index } => Self::JumpToQueueIndex {
                index: u32::try_from(index).unwrap_or(u32::MAX),
            },
            ConnectCommandDto::EnqueueNext { song_ids, taken_out } => Self::EnqueueNext {
                song_ids,
                taken_out: taken_out.map(|copies| u32::try_from(copies).unwrap_or(u32::MAX)),
            },
            ConnectCommandDto::EnqueueLast { song_ids } => Self::EnqueueLast { song_ids },
            ConnectCommandDto::RemoveFromQueue { index, song_id } => Self::RemoveFromQueue {
                index: u32::try_from(index).unwrap_or(u32::MAX),
                song_id,
            },
            ConnectCommandDto::SetEndless { enabled } => Self::SetEndless { enabled },
            ConnectCommandDto::ReplaceUpcoming { song_ids } => Self::ReplaceUpcoming { song_ids },
        }
    }
}

// ============================================================================
// Endless Continuation & Radio DTOs
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiEndlessFeel {
    Tight,
    Balanced,
    Adventurous,
}

impl From<EndlessFeel> for FfiEndlessFeel {
    fn from(v: EndlessFeel) -> Self {
        match v {
            EndlessFeel::Tight => Self::Tight,
            EndlessFeel::Balanced => Self::Balanced,
            EndlessFeel::Adventurous => Self::Adventurous,
        }
    }
}

impl From<FfiEndlessFeel> for EndlessFeel {
    fn from(v: FfiEndlessFeel) -> Self {
        match v {
            FfiEndlessFeel::Tight => Self::Tight,
            FfiEndlessFeel::Balanced => Self::Balanced,
            FfiEndlessFeel::Adventurous => Self::Adventurous,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiEndlessRequest {
    pub recent_played_ids: Vec<String>,
    pub recent_skipped_ids: Vec<String>,
    pub exclude_song_ids: Vec<String>,
    pub feel: Option<FfiEndlessFeel>,
    pub count: Option<u32>,
    pub include_discovery: Option<bool>,
}

impl From<FfiEndlessRequest> for EndlessRequest {
    fn from(v: FfiEndlessRequest) -> Self {
        Self {
            recent_played_ids: v.recent_played_ids,
            recent_skipped_ids: v.recent_skipped_ids,
            exclude_song_ids: v.exclude_song_ids,
            feel: v.feel.map(Into::into),
            count: v.count.map(|c| c as usize),
            include_discovery: v.include_discovery,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiEndlessTrack {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub duration: i64,
    pub rating: u8,
    pub starred: bool,
    pub is_discovery: bool,
    pub reason_label: String,
    pub rg_track_gain: Option<f32>,
    pub rg_album_gain: Option<f32>,
    pub rg_track_peak: Option<f32>,
    pub rg_album_peak: Option<f32>,
    pub score: f32,
}

impl From<EndlessTrack> for FfiEndlessTrack {
    fn from(v: EndlessTrack) -> Self {
        let rg = v.replay_gain;
        Self {
            song_id: v.song_id,
            title: v.title,
            artist: v.artist,
            album: v.album,
            album_id: v.album_id,
            cover_art_id: v.cover_art_id,
            duration: v.duration,
            rating: v.rating,
            starred: v.starred,
            is_discovery: v.is_discovery,
            reason_label: v.reason_label,
            rg_track_gain: rg.and_then(|r| r.track_gain),
            rg_album_gain: rg.and_then(|r| r.album_gain),
            rg_track_peak: rg.and_then(|r| r.track_peak),
            rg_album_peak: rg.and_then(|r| r.album_peak),
            score: v.score,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiEndlessResponse {
    pub tracks: Vec<FfiEndlessTrack>,
    pub feel: FfiEndlessFeel,
    pub used_sonic: bool,
}

impl From<EndlessResponse> for FfiEndlessResponse {
    fn from(v: EndlessResponse) -> Self {
        Self {
            tracks: v.tracks.into_iter().map(Into::into).collect(),
            feel: v.feel.into(),
            used_sonic: v.used_sonic,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiEndlessSettings {
    pub enabled: bool,
    pub feel: FfiEndlessFeel,
    pub batch_size: u32,
    pub trigger_remaining: u32,
    pub include_discovery: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiEndlessState {
    pub settings: FfiEndlessSettings,
    pub sync: FfiEndlessSync,
}

impl From<EndlessSettings> for FfiEndlessSettings {
    fn from(v: EndlessSettings) -> Self {
        Self {
            enabled: v.enabled,
            feel: v.feel.into(),
            batch_size: v.batch_size,
            trigger_remaining: v.trigger_remaining,
            include_discovery: v.include_discovery,
        }
    }
}

impl From<FfiEndlessSettings> for EndlessSettings {
    fn from(v: FfiEndlessSettings) -> Self {
        Self {
            enabled: v.enabled,
            feel: v.feel.into(),
            batch_size: v.batch_size,
            trigger_remaining: v.trigger_remaining,
            include_discovery: v.include_discovery,
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FfiConnectEvent {
    DeviceList {
        devices: Vec<FfiConnectDevice>,
        active_device_id: Option<String>,
    },
    Command {
        from_device_id: String,
        command: FfiConnectCommand,
    },
    PlaybackUpdated {
        device_id: String,
        snapshot: FfiPlaybackSnapshot,
    },
    MemberCommand {
        command: FfiMemberCommand,
    },
}

impl From<ConnectServerEventDto> for FfiConnectEvent {
    fn from(v: ConnectServerEventDto) -> Self {
        match v {
            ConnectServerEventDto::DeviceList {
                devices,
                active_device_id,
            } => Self::DeviceList {
                devices: devices.into_iter().map(Into::into).collect(),
                active_device_id,
            },
            ConnectServerEventDto::Command {
                from_device_id,
                command,
            } => Self::Command {
                from_device_id,
                command: command.into(),
            },
            ConnectServerEventDto::PlaybackUpdated {
                device_id,
                snapshot,
            } => Self::PlaybackUpdated {
                device_id,
                snapshot: snapshot.into(),
            },
            ConnectServerEventDto::MemberCommand { command, .. } => Self::MemberCommand {
                command: command.into(),
            },
        }
    }
}

// ============================================================================
// Track & Album Sharing DTOs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareRecipient {
    pub user_id: String,
    pub username: String,
    pub owned_track_count: Option<u32>,
    pub total_track_count: Option<u32>,
}

impl From<ShareRecipient> for FfiShareRecipient {
    fn from(v: ShareRecipient) -> Self {
        Self {
            user_id: v.user_id,
            username: v.username,
            owned_track_count: v.owned_track_count,
            total_track_count: v.total_track_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareTargetCheck {
    pub recipients: Vec<FfiShareRecipient>,
    pub shareable_track_count: u32,
    pub unshareable_track_count: u32,
    pub blocked_reason: Option<String>,
    pub blocked_message: Option<String>,
}

impl From<ShareTargetCheck> for FfiShareTargetCheck {
    fn from(v: ShareTargetCheck) -> Self {
        Self {
            recipients: v.recipients.into_iter().map(Into::into).collect(),
            shareable_track_count: v.shareable_track_count,
            unshareable_track_count: v.unshareable_track_count,
            blocked_reason: v.blocked_reason,
            blocked_message: v.blocked_message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareTracksRequest {
    pub song_ids: Vec<String>,
    pub album_id: Option<String>,
    pub recipient_user_ids: Vec<String>,
    pub dry_run: bool,
}

impl From<FfiShareTracksRequest> for ShareTracksRequest {
    fn from(v: FfiShareTracksRequest) -> Self {
        Self {
            song_ids: v.song_ids,
            album_id: v.album_id,
            recipient_user_ids: v.recipient_user_ids,
            dry_run: v.dry_run,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareTrackEntry {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub recipient_user_id: String,
    pub recipient_username: String,
    pub status: String,
    pub link_mode: Option<String>,
    pub target_path: Option<String>,
    pub target_song_id: Option<String>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

impl From<ShareTrackEntry> for FfiShareTrackEntry {
    fn from(v: ShareTrackEntry) -> Self {
        Self {
            song_id: v.song_id,
            title: v.title,
            artist: v.artist,
            album: v.album,
            recipient_user_id: v.recipient_user_id,
            recipient_username: v.recipient_username,
            status: v.status,
            link_mode: v.link_mode,
            target_path: v.target_path,
            target_song_id: v.target_song_id,
            error: v.error,
            warnings: v.warnings,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareTracksResponse {
    pub batch_id: String,
    pub dry_run: bool,
    pub shared_count: u64,
    pub already_in_library_count: u64,
    pub failed_count: u64,
    pub scan_status: Option<String>,
    pub entries: Vec<FfiShareTrackEntry>,
}

impl From<ShareTracksResponse> for FfiShareTracksResponse {
    fn from(v: ShareTracksResponse) -> Self {
        Self {
            batch_id: v.batch_id,
            dry_run: v.dry_run,
            shared_count: v.shared_count,
            already_in_library_count: v.already_in_library_count,
            failed_count: v.failed_count,
            scan_status: v.scan_status,
            entries: v.entries.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiShareDirection {
    All,
    Incoming,
    Outgoing,
}

impl From<FfiShareDirection> for ShareDirection {
    fn from(v: FfiShareDirection) -> Self {
        match v {
            FfiShareDirection::All => Self::All,
            FfiShareDirection::Incoming => Self::Incoming,
            FfiShareDirection::Outgoing => Self::Outgoing,
        }
    }
}

impl From<ShareDirection> for FfiShareDirection {
    fn from(v: ShareDirection) -> Self {
        match v {
            ShareDirection::All => Self::All,
            ShareDirection::Incoming => Self::Incoming,
            ShareDirection::Outgoing => Self::Outgoing,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareHistoryEntry {
    pub id: String,
    pub batch_id: String,
    pub sender_user_id: String,
    pub sender_username: String,
    pub recipient_user_id: String,
    pub recipient_username: String,
    pub source_song_id: String,
    pub target_song_id: Option<String>,
    pub source_path: String,
    pub target_path: String,
    pub artist: String,
    pub album: String,
    pub title: String,
    pub link_mode: String,
    pub origin: String,
    pub created_at: String,
}

impl From<ShareHistoryEntry> for FfiShareHistoryEntry {
    fn from(v: ShareHistoryEntry) -> Self {
        Self {
            id: v.id,
            batch_id: v.batch_id,
            sender_user_id: v.sender_user_id,
            sender_username: v.sender_username,
            recipient_user_id: v.recipient_user_id,
            recipient_username: v.recipient_username,
            source_song_id: v.source_song_id,
            target_song_id: v.target_song_id,
            source_path: v.source_path,
            target_path: v.target_path,
            artist: v.artist,
            album: v.album,
            title: v.title,
            link_mode: v.link_mode,
            origin: v.origin,
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareHistoryPage {
    pub entries: Vec<FfiShareHistoryEntry>,
    pub next_cursor: Option<String>,
}

impl From<ShareHistoryPage> for FfiShareHistoryPage {
    fn from(v: ShareHistoryPage) -> Self {
        Self {
            entries: v.entries.into_iter().map(Into::into).collect(),
            next_cursor: v.next_cursor,
        }
    }
}

// ============================================================================
// Server Transfers & Match Picker DTOs
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferState {
    Queued,
    Downloading,
    /// Behind other imports.
    Waiting,
    /// Being imported.
    Organizing,
    /// Imported, and the library is about to show it.
    Adding,
    InLibrary,
    /// It was there before the download.
    AlreadyInLibrary,
    /// Imported, and nobody says whether the library shows it.
    Imported,
    NeedsMatch,
    /// Imported, but the library does not show it.
    NeedsAttention,
    Failed,
    Cancelled,
}

impl From<TransferState> for FfiTransferState {
    fn from(v: TransferState) -> Self {
        match v {
            TransferState::Queued => Self::Queued,
            TransferState::Downloading => Self::Downloading,
            TransferState::Waiting => Self::Waiting,
            TransferState::Organizing => Self::Organizing,
            TransferState::Adding => Self::Adding,
            TransferState::InLibrary => Self::InLibrary,
            TransferState::AlreadyInLibrary => Self::AlreadyInLibrary,
            TransferState::Imported => Self::Imported,
            TransferState::NeedsMatch => Self::NeedsMatch,
            TransferState::NeedsAttention => Self::NeedsAttention,
            TransferState::Failed => Self::Failed,
            TransferState::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiTransferItem {
    pub id: String,
    pub item: String,
    pub source: String,
    pub backend: Option<String>,
    pub batch_id: Option<String>,
    pub batch_label: Option<String>,
    pub title: String,
    pub artist: String,
    pub state: FfiTransferState,
    pub progress: f64,
    pub speed_bps: f64,
    pub size_bytes: u64,
    pub transferred_bytes: u64,
    pub error: Option<String>,
    pub skip_reason: Option<String>,
    pub candidate_count: Option<u32>,
    pub can_cancel: bool,
    pub needs_attention: bool,
    pub is_active: bool,
    /// Why it failed.
    pub problem: Option<FfiTransferProblem>,
    /// What it offers besides its album, in the order of its menu.
    pub menu: Vec<FfiTransferAction>,
    /// Whether its own import was asked for already, and the server has not answered with a new
    /// row.
    pub import_sent: bool,
    /// Whether the library is looked through for it once more.
    pub is_checking: bool,
    /// Where its menu offers them.
    pub details: Option<FfiTransferDetails>,
}

impl FfiTransferItem {
    fn of(card: &TransferCard, row: &DownloadProgress, freshness: Freshness) -> Self {
        let v: TransferItem = map_transfer_item(row, card.is_album);
        let menu: Vec<FfiTransferAction> = match card.is_album {
            true => (card.song_offer(row).into_iter()).map(Into::into).collect(),
            false => vec![],
        };
        let alone = (!menu.is_empty())
            .then(|| find_card(std::slice::from_ref(card), &song_key(row)))
            .flatten();
        Self {
            problem: (v.state == TransferState::Failed).then(|| problem(row).into()),
            menu,
            import_sent: row.import_sent,
            is_checking: row.is_checking(),
            details: (alone.as_ref()).map(|song| FfiTransferDetails::of(song, freshness)),
            id: v.id,
            item: v.item,
            source: v.source,
            backend: v.backend,
            batch_id: v.batch_id,
            batch_label: v.batch_label,
            title: v.title,
            artist: v.artist,
            state: v.state.into(),
            progress: v.progress,
            speed_bps: v.speed_bps,
            size_bytes: v.size_bytes,
            transferred_bytes: v.transferred_bytes,
            error: v.error,
            skip_reason: v.skip_reason,
            candidate_count: v.candidate_count,
            can_cancel: v.can_cancel,
            needs_attention: v.needs_attention,
            is_active: v.is_active,
        }
    }
}

/// The sections of the list, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferSection {
    NeedsSource,
    NeedsMatch,
    /// Imported, but the library does not show it.
    NeedsAttention,
    Failed,
    InProgress,
    Completed,
}

impl From<TransferSection> for FfiTransferSection {
    fn from(v: TransferSection) -> Self {
        match v {
            TransferSection::NeedsSource => Self::NeedsSource,
            TransferSection::NeedsMatch => Self::NeedsMatch,
            TransferSection::NeedsAttention => Self::NeedsAttention,
            TransferSection::Failed => Self::Failed,
            TransferSection::InProgress => Self::InProgress,
            TransferSection::Completed => Self::Completed,
        }
    }
}

/// Why a download is under Failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferProblem {
    SourceOffline,
    SourceRefused,
    TookTooLong,
    BadFile,
    DiskFull,
    DownloadFailed,
    NotAdded,
    /// Imported, but a step after it failed.
    AddedWithProblem,
    /// The library has it, and the server still keeps the new copy.
    AlreadyOwned,
    /// No source had it.
    NotFound,
}

impl From<TransferProblem> for FfiTransferProblem {
    fn from(v: TransferProblem) -> Self {
        match v {
            TransferProblem::SourceOffline => Self::SourceOffline,
            TransferProblem::SourceRefused => Self::SourceRefused,
            TransferProblem::TookTooLong => Self::TookTooLong,
            TransferProblem::BadFile => Self::BadFile,
            TransferProblem::DiskFull => Self::DiskFull,
            TransferProblem::DownloadFailed => Self::DownloadFailed,
            TransferProblem::NotAdded => Self::NotAdded,
            TransferProblem::AddedWithProblem => Self::AddedWithProblem,
            TransferProblem::AlreadyOwned => Self::AlreadyOwned,
            TransferProblem::NotFound => Self::NotFound,
        }
    }
}

/// One part of the line under a download's name. `songs` is how many songs of an album it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferNote {
    Problem {
        problem: FfiTransferProblem,
    },
    NeedAttention {
        songs: u32,
    },
    AlreadyIn {
        songs: u32,
    },
    ImportedSongs {
        songs: u32,
    },
    StillDownloading {
        songs: u32,
    },
    AddingSongs {
        songs: u32,
    },
    Cancelled {
        songs: u32,
    },
    FailedSongs {
        songs: u32,
    },
    Downloading {
        percent: u8,
    },
    /// What was downloaded when the connection went.
    LastUpdate {
        percent: u8,
    },
    Queued {
        at_source: bool,
        position: Option<u32>,
    },
    Waiting {
        ahead: u32,
    },
    Organizing,
    Adding,
    Imported,
    /// The server is too old to look for the songs that miss.
    CheckNeedsUpdate,
    /// The server does not know the songs that miss any more.
    CheckGone,
    /// Nobody has to do anything: the import runs again by itself then, in seconds since 1970.
    TriesAgain {
        at: i64,
    },
}

impl From<TransferNote> for FfiTransferNote {
    fn from(v: TransferNote) -> Self {
        let songs = |songs: usize| u32::try_from(songs).unwrap_or(u32::MAX);
        match v {
            TransferNote::Problem(problem) => Self::Problem {
                problem: problem.into(),
            },
            TransferNote::NeedAttention(n) => Self::NeedAttention { songs: songs(n) },
            TransferNote::AlreadyIn(n) => Self::AlreadyIn { songs: songs(n) },
            TransferNote::ImportedSongs(n) => Self::ImportedSongs { songs: songs(n) },
            TransferNote::StillDownloading(n) => Self::StillDownloading { songs: songs(n) },
            TransferNote::AddingSongs(n) => Self::AddingSongs { songs: songs(n) },
            TransferNote::Cancelled(n) => Self::Cancelled { songs: songs(n) },
            TransferNote::FailedSongs(n) => Self::FailedSongs { songs: songs(n) },
            TransferNote::Downloading(percent) => Self::Downloading { percent },
            TransferNote::LastUpdate(percent) => Self::LastUpdate { percent },
            TransferNote::Queued {
                at_source,
                position,
            } => Self::Queued {
                at_source,
                position,
            },
            TransferNote::Waiting { ahead } => Self::Waiting { ahead },
            TransferNote::Organizing => Self::Organizing,
            TransferNote::Adding => Self::Adding,
            TransferNote::Imported => Self::Imported,
            TransferNote::CheckNeedsUpdate => Self::CheckNeedsUpdate,
            TransferNote::CheckGone => Self::CheckGone,
            TransferNote::TriesAgain { at } => Self::TriesAgain { at },
        }
    }
}

/// Whether the library can be asked again for the songs that miss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiCheckOffer {
    Ready,
    /// The server was asked for it, and has not answered.
    Asked,
    /// The server asks the library.
    Running,
    NeedsUpdate,
    Gone,
}

impl From<CheckOffer> for FfiCheckOffer {
    fn from(v: CheckOffer) -> Self {
        match v {
            CheckOffer::Ready => Self::Ready,
            CheckOffer::Asked => Self::Asked,
            CheckOffer::Running => Self::Running,
            CheckOffer::NeedsUpdate => Self::NeedsUpdate,
            CheckOffer::Gone => Self::Gone,
        }
    }
}

/// The songs of a download the library does not show, and where another look for them stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiLibraryCheck {
    pub missing: u32,
    /// What `check_library` is asked for.
    pub items: Vec<String>,
    pub offer: FfiCheckOffer,
    /// How the last look ended that did not find them all, since `forget_looks`.
    pub ended: Option<FfiLookEnd>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiLookEnd {
    NotThere,
    /// The library did not answer.
    NoAnswer,
    /// It answered, but could not be looked through. The details say why.
    Failed,
}

impl From<LookEnd> for FfiLookEnd {
    fn from(v: LookEnd) -> Self {
        match v {
            LookEnd::NotThere => Self::NotThere,
            LookEnd::NoAnswer => Self::NoAnswer,
            LookEnd::Failed => Self::Failed,
        }
    }
}

/// What a row of the list offers, in the order of its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferAction {
    PickSource,
    /// The same request once more: the kept import.
    TryAgain,
    MatchAgain,
    ChooseMatch,
    /// Opens the same picker, where the tags to type are what is missing.
    EditTags,
    CurrentTags,
    /// Looks for the songs that miss once more. It downloads, imports and deletes nothing.
    CheckLibrary,
    /// Stops the songs of an album that still download behind the one it waits for.
    StopDownloads,
    Details,
    RemoveFromList,
    /// Opens the review of a discard. By itself it deletes nothing.
    Discard,
}

impl From<TransferAction> for FfiTransferAction {
    fn from(v: TransferAction) -> Self {
        match v {
            TransferAction::PickSource => Self::PickSource,
            TransferAction::TryAgain => Self::TryAgain,
            TransferAction::MatchAgain => Self::MatchAgain,
            TransferAction::ChooseMatch => Self::ChooseMatch,
            TransferAction::CurrentTags => Self::CurrentTags,
            TransferAction::StopDownloads => Self::StopDownloads,
            TransferAction::Details => Self::Details,
            TransferAction::RemoveFromList => Self::RemoveFromList,
            TransferAction::Discard => Self::Discard,
            TransferAction::CheckLibrary => Self::CheckLibrary,
            TransferAction::EditTags => Self::EditTags,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiNotListed {
    /// The library was looked through, and it was not there.
    NotThere,
    /// Nothing can make the library look for it.
    NoScan,
    ScanFailed,
    Unreachable,
    /// The library failed too often to be asked for now.
    Paused,
    /// The library does not take the saved sign-in.
    SignIn,
    NotLinked,
    Refused,
}

/// How songs of a download ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiSongResult {
    Problem {
        problem: FfiTransferProblem,
        /// In the words of the server, for the details only.
        said: String,
    },
    /// Imported, but the library did not list it.
    NotListed {
        why: FfiNotListed,
    },
    /// Imported, and waiting for the library to show it.
    WaitingForScan,
    InLibrary,
    /// Imported, and nobody says whether the library shows it.
    Imported,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiTransferResult {
    pub result: FfiSongResult,
    pub songs: Vec<String>,
}

/// The technical side of a download, which the list itself leaves out.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiTransferDetails {
    /// Every different result, with the songs it is about.
    pub results: Vec<FfiTransferResult>,
    /// When the library was last looked through for it, in seconds since 1970.
    pub last_check: Option<i64>,
    pub service: Option<String>,
    pub sources: Vec<String>,
    pub size_bytes: u64,
    pub speed_bps: f64,
    pub file: Option<String>,
    pub kept_in: Option<String>,
    /// What the importer wrote.
    pub output: Option<String>,
    /// What the server recorded is asked for by it.
    pub job_id: Option<String>,
    /// When its import runs again by itself, in seconds since 1970.
    #[uniffi(default = None)]
    pub tries_again_at: Option<i64>,
}

impl FfiTransferDetails {
    /// Nothing is known to come down any more on a list that is old.
    fn of(card: &TransferCard, freshness: Freshness) -> Self {
        let results = card.results(|result| match result {
            SongResult::Problem { problem, said } => FfiSongResult::Problem {
                problem: problem.into(),
                said: said.to_string(),
            },
            SongResult::NotListed(failure) => FfiSongResult::NotListed {
                why: match failure.code {
                    FailureCode::IndexNoScanPossible => FfiNotListed::NoScan,
                    FailureCode::ScanFailed => FfiNotListed::ScanFailed,
                    FailureCode::NavidromeUnreachable => FfiNotListed::Unreachable,
                    FailureCode::NavidromeCircuitOpen => FfiNotListed::Paused,
                    FailureCode::NavidromeAuthFailed => FfiNotListed::SignIn,
                    FailureCode::NavidromeNotLinked => FfiNotListed::NotLinked,
                    FailureCode::NavidromeRefused => FfiNotListed::Refused,
                    _ => FfiNotListed::NotThere,
                },
            },
            SongResult::WaitingForScan => FfiSongResult::WaitingForScan,
            SongResult::InLibrary => FfiSongResult::InLibrary,
            SongResult::Imported => FfiSongResult::Imported,
            SongResult::Cancelled => FfiSongResult::Cancelled,
        });
        let known = card.details();
        Self {
            results: (results.into_iter())
                .map(|(result, songs)| FfiTransferResult { result, songs })
                .collect(),
            last_check: known.last_check,
            service: known.service.map(|service| service.name.to_string()),
            sources: known.sources,
            size_bytes: known.size_bytes,
            speed_bps: match freshness.allows_changes() {
                true => known.speed_bps,
                false => 0.0,
            },
            file: known.file,
            kept_in: known.kept_in,
            output: known.output,
            job_id: known.job_id,
            tries_again_at: known.tries_again_at,
        }
    }
}

/// One download on the list: an album, or a song by itself.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiTransferGroup {
    pub group_id: String,
    pub batch_id: Option<String>,
    pub is_album: bool,
    pub title: String,
    pub artist: String,
    pub section: FfiTransferSection,
    /// The line under its name, part by part.
    pub notes: Vec<FfiTransferNote>,
    /// How it ended, when that is true of every song.
    pub ending: Option<FfiTransferState>,
    /// None while no song misses in the library.
    pub check: Option<FfiLibraryCheck>,
    /// How much of it is downloaded, in percent.
    pub percent: u8,
    pub items: Vec<FfiTransferItem>,
    pub active_count: u32,
    pub needs_attention_count: u32,
    pub completed_count: u32,
    /// The `item` whose kept download another import, or a discard, is asked for.
    pub kept_item: Option<String>,
    /// Whether its import was asked for already, and the server has not answered with a new row.
    pub import_sent: bool,
    /// The service of its songs that has lossy files only, if there is one.
    pub lossy_service: Option<String>,
    /// Its button.
    pub main: Option<FfiTransferAction>,
    /// What is behind its dots.
    pub menu: Vec<FfiTransferAction>,
    /// Those of `main`, of `menu` and of its songs that wait for an up to date list.
    #[uniffi(default = [])]
    pub held: Vec<FfiTransferAction>,
    /// Whether pressing the row itself opens its details.
    pub opens_details: bool,
    pub details: FfiTransferDetails,
    /// The items "Remove from list" takes off.
    pub removable: Vec<String>,
    /// Set for a song or an album whose listener has to pick a source. It has no items.
    #[uniffi(default = None)]
    pub waiting: Option<FfiWaiting>,
}

/// What waits until a source is picked for it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiWaiting {
    /// Its sources are asked for by it, and it is taken off the list by it.
    pub job_id: String,
    pub target: FfiPickTarget,
    /// The one of the same song or album in the catalog.
    pub name_key: Option<String>,
}

impl FfiTransferGroup {
    fn waiting(v: WaitingRequest, freshness: Freshness) -> Self {
        let actions = || std::iter::once(WAITING_MAIN).chain(WAITING_MENU);
        Self {
            group_id: format!("waiting:{}", v.job_id),
            batch_id: None,
            is_album: v.is_album(),
            title: v.title().to_string(),
            artist: v.artist().to_string(),
            section: WAITING_SECTION.into(),
            notes: Vec::new(),
            ending: None,
            check: None,
            percent: 0,
            items: Vec::new(),
            active_count: 0,
            needs_attention_count: 1,
            completed_count: 0,
            kept_item: None,
            import_sent: false,
            lossy_service: None,
            main: Some(WAITING_MAIN.into()),
            menu: WAITING_MENU.map(Into::into).to_vec(),
            held: (actions().filter(|action| !freshness.allows(*action)))
                .map(Into::into)
                .collect(),
            opens_details: false,
            details: FfiTransferDetails {
                results: Vec::new(),
                last_check: None,
                service: None,
                sources: Vec::new(),
                size_bytes: 0,
                speed_bps: 0.0,
                file: None,
                kept_in: None,
                output: None,
                job_id: Some(v.job_id.clone()),
                tries_again_at: None,
            },
            removable: Vec::new(),
            waiting: Some(FfiWaiting {
                name_key: name_key(v.artist(), v.title()).map(one_key),
                target: v.wanted.into(),
                job_id: v.job_id,
            }),
        }
    }

    fn of(v: TransferCard, looked: Option<LookEnd>, freshness: Freshness) -> Self {
        let items: Vec<FfiTransferItem> = (v.rows.iter())
            .map(|row| FfiTransferItem::of(&v, row, freshness))
            .collect();
        let count = |which: fn(&FfiTransferItem) -> bool| {
            u32::try_from(items.iter().filter(|item| which(item)).count()).unwrap_or(u32::MAX)
        };
        let offer = v.offer();
        let songs = (v.rows.iter())
            .filter(|_| v.is_album)
            .flat_map(|row| v.song_offer(row));
        let mut held: Vec<TransferAction> = Vec::new();
        for action in (offer.main.iter().chain(&offer.menu).copied()).chain(songs) {
            if !freshness.allows(action) && !held.contains(&action) {
                held.push(action);
            }
        }
        Self {
            batch_id: v.rows.first().and_then(|row| row.batch_id.clone()),
            section: v.section().into(),
            notes: (v.notes().into_iter())
                .map(|note| note.when(freshness).into())
                .collect(),
            ending: v.ending().map(|status| TransferState::from(status).into()),
            check: v.check().map(|offer| FfiLibraryCheck {
                missing: u32::try_from(v.missing()).unwrap_or(u32::MAX),
                items: v.checkable(),
                offer: offer.into(),
                ended: looked.map(Into::into),
            }),
            percent: v.percent(),
            active_count: count(|item| item.is_active),
            needs_attention_count: count(|item| item.needs_attention),
            completed_count: count(|item| {
                matches!(
                    item.state,
                    FfiTransferState::InLibrary
                        | FfiTransferState::AlreadyInLibrary
                        | FfiTransferState::Imported
                )
            }),
            // Where songs miss, the card is about them, and a kept one is asked for by itself.
            kept_item: (v.section() != TransferSection::NeedsAttention)
                .then(|| v.kept().map(|row| row.item.clone()))
                .flatten(),
            import_sent: v.import_sent(),
            lossy_service: v.lossy_service().map(|service| service.name.to_string()),
            main: offer.main.map(Into::into),
            menu: offer.menu.into_iter().map(Into::into).collect(),
            held: held.into_iter().map(Into::into).collect(),
            opens_details: v.opens_details(),
            details: FfiTransferDetails::of(&v, freshness),
            removable: v.removable(),
            waiting: None,
            group_id: v.key,
            is_album: v.is_album,
            title: v.title,
            artist: v.artist,
            items,
        }
    }
}

/// What the files of a song or an album say together (`shared::standing`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiStanding {
    /// Its listener stopped it.
    Free,
    Getting { percent: Option<u8> },
    Failed { problem: FfiTransferProblem },
    /// Downloaded, and Transfers says what is left to do.
    NeedsMatch,
    NotShown,
    Imported,
    /// Something of it is in the library and nothing is on its way.
    Ready,
}

impl From<Standing> for FfiStanding {
    fn from(v: Standing) -> Self {
        match v {
            Standing::Getting { percent } => Self::Getting { percent },
            Standing::Ready => Self::Ready,
            Standing::InTransfers(Left::NeedsMatch) => Self::NeedsMatch,
            Standing::InTransfers(Left::NotShown) => Self::NotShown,
            Standing::InTransfers(Left::Imported) => Self::Imported,
            Standing::Failed(Some(problem)) => Self::Failed {
                problem: problem.into(),
            },
            // Only a request leaves a choice, or fails without files.
            Standing::Free | Standing::Choose | Standing::Failed(None) => Self::Free,
        }
    }
}

/// `shared::standing::OnItsWay`.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct FfiOnItsWay {
    /// By job and by batch.
    pub requests: HashMap<String, FfiStanding>,
    /// By the `name_key` of a song or an album of the catalog. Songs only on their way, for the rest
    /// ask `listed_songs`.
    pub songs: HashMap<String, FfiStanding>,
    pub albums: HashMap<String, FfiStanding>,
}

/// The names hold no line break.
fn one_key((artist, title): NameKey) -> String {
    format!("{artist}\n{title}")
}

impl From<OnItsWay> for FfiOnItsWay {
    fn from(v: OnItsWay) -> Self {
        fn all<K>(of: HashMap<K, Standing>, key: fn(K) -> String) -> HashMap<String, FfiStanding> {
            (of.into_iter()).map(|(name, standing)| (key(name), standing.into())).collect()
        }
        Self {
            requests: all(v.requests, |id| id),
            songs: all(v.songs, one_key),
            albums: all(v.albums, one_key),
        }
    }
}

/// See [`Freshness`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiFreshness {
    /// Asked for the first time.
    Asking,
    /// Still no list, after an attempt that failed or took long. The next one is on its way.
    Unanswered,
    /// The list is up to date.
    Live,
    /// The last complete list. Its connection is gone, and the next one is on its way.
    Stale,
    /// Nobody asks for a list: signed out, refused, or Offline Only.
    Off,
}

impl From<Freshness> for FfiFreshness {
    fn from(v: Freshness) -> Self {
        match v {
            Freshness::Asking => Self::Asking,
            Freshness::Unanswered => Self::Unanswered,
            Freshness::Live => Self::Live,
            Freshness::Stale => Self::Stale,
            Freshness::Off => Self::Off,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiTransferSnapshot {
    /// Whether a socket is open, which says nothing about the list.
    pub connected: bool,
    /// How far the list can be trusted.
    pub freshness: FfiFreshness,
    pub items: Vec<FfiTransferItem>,
    pub groups: Vec<FfiTransferGroup>,
    /// The items "Clear history" takes off.
    pub history: Vec<String>,
    pub active_count: u32,
    pub needs_attention_count: u32,
    /// How many complete lists came. What was said before the last one may be lost.
    #[uniffi(default = 0)]
    pub lists: u32,
    #[uniffi(default = None)]
    pub on_its_way: Option<FfiOnItsWay>,
    /// Whether what is asked of the server waits until the list is up to date.
    #[uniffi(default = false)]
    pub holds_requests: bool,
}

impl From<TransferSnapshot> for FfiTransferSnapshot {
    fn from(v: TransferSnapshot) -> Self {
        let on_its_way = OnItsWay::of(v.cards.iter().flat_map(|card| &card.rows));
        let history = history_items(&v.cards);
        let waiting = v.waiting.into_iter();
        let waiting = waiting.map(|request| FfiTransferGroup::waiting(request, v.freshness));
        let groups: Vec<FfiTransferGroup> = waiting
            .chain(v.cards.into_iter().map(|card| {
                let looked = v.looks.get(&card.key).copied();
                FfiTransferGroup::of(card, looked, v.freshness)
            }))
            .collect();
        Self {
            connected: v.connected,
            lists: v.lists,
            on_its_way: Some(on_its_way.into()),
            freshness: v.freshness.into(),
            items: (groups.iter())
                .flat_map(|group| group.items.iter().cloned())
                .collect(),
            history,
            groups,
            active_count: v.active_count,
            needs_attention_count: v.needs_attention_count,
            holds_requests: v.freshness.holds_requests(),
        }
    }
}

/// Where a discard of a kept download stands (`DiscardReply`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiDiscardReply {
    /// To be looked at before `scope` confirms it. `items` are the rows it stops, `files` the
    /// names of what it deletes.
    Review {
        scope: String,
        items: Vec<String>,
        files: Vec<String>,
    },
    /// `left` names the files still on disk.
    Discarded { deleted: u32, left: Vec<String> },
    /// The server keeps nothing for it any more.
    Gone,
    /// The server cannot say first what it would delete, so nothing is asked of it.
    Unsupported,
    /// No answer came back, so the files may or may not be deleted.
    Unconfirmed,
}

impl From<DiscardReply> for FfiDiscardReply {
    fn from(v: DiscardReply) -> Self {
        match v {
            DiscardReply::Review(preview) => Self::Review {
                scope: preview.scope,
                items: preview.items,
                files: preview.files,
            },
            DiscardReply::Discarded(report) => Self::Discarded {
                deleted: u32::try_from(report.deleted).unwrap_or(u32::MAX),
                left: report.left,
            },
            DiscardReply::Gone => Self::Gone,
            DiscardReply::Unsupported => Self::Unsupported,
            DiscardReply::Unconfirmed => Self::Unconfirmed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMatchKind {
    Track,
    Album,
}

impl From<MatchKind> for FfiMatchKind {
    fn from(v: MatchKind) -> Self {
        match v {
            MatchKind::Track => Self::Track,
            MatchKind::Album => Self::Album,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiTrackFit {
    pub matched: u32,
    pub total: u32,
    pub extra_files: u32,
}

impl From<TrackFit> for FfiTrackFit {
    fn from(v: TrackFit) -> Self {
        Self {
            matched: v.matched,
            total: v.total,
            extra_files: v.extra_files,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMatchCandidate {
    pub data_source: String,
    pub id: String,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub year: Option<u32>,
    pub country: Option<String>,
    pub disambig: Option<String>,
    /// In what it differs from the files, as a sentence.
    pub difference: Option<String>,
    pub length_secs: Option<u32>,
    pub tracks: Option<FfiTrackFit>,
}

impl FfiMatchCandidate {
    fn new(v: MatchCandidate, t: Translator) -> Self {
        Self {
            difference: t.match_difference(&v.differs),
            data_source: v.data_source,
            id: v.id,
            artist: v.artist,
            title: v.title,
            album: v.album,
            year: v.year,
            country: v.country,
            disambig: v.disambig,
            length_secs: v.length_secs,
            tracks: v.tracks.map(Into::into),
        }
    }
}

/// The tags of an import as they are typed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiImportTags {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub year: Option<String>,
}

impl From<AsIsTagOverrides> for FfiImportTags {
    fn from(v: AsIsTagOverrides) -> Self {
        Self {
            artist: v.artist,
            title: v.title,
            album: v.album,
            year: v.year,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMatchChoices {
    pub kind: FfiMatchKind,
    pub candidates: Vec<FfiMatchCandidate>,
    pub missing_tags: bool,
    /// Whether each of its files could be imported by itself.
    pub can_separate: bool,
    /// The tags to start from when they are typed by hand.
    pub tags: FfiImportTags,
    /// Names the import they are for, and goes back with the choice.
    pub job: Option<String>,
}

impl FfiMatchChoices {
    fn new(v: MatchChoices, item: &str, batch_label: Option<&str>, t: Translator) -> Self {
        Self {
            kind: v.kind.into(),
            missing_tags: v.missing_tags,
            can_separate: v.can_separate(),
            tags: v.first_tags(item, batch_label).into(),
            job: v.job,
            candidates: (v.candidates.into_iter())
                .map(|candidate| FfiMatchCandidate::new(candidate, t))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiImportChoice {
    Auto,
    AsIs,
    AsIsWithTags {
        artist: String,
        title: String,
        album: Option<String>,
        album_artist: Option<String>,
        year: Option<String>,
    },
    AsSingletons,
    Candidate {
        data_source: String,
        id: String,
    },
    MusicBrainz {
        query: String,
    },
}

impl From<FfiImportChoice> for ImportChoice {
    fn from(v: FfiImportChoice) -> Self {
        match v {
            FfiImportChoice::Auto => Self::Auto,
            FfiImportChoice::AsIs => Self::AsIs,
            FfiImportChoice::AsIsWithTags {
                artist,
                title,
                album,
                album_artist,
                year,
            } => Self::AsIsWithTags(AsIsTagOverrides {
                artist,
                title,
                album,
                album_artist,
                year,
            }),
            FfiImportChoice::AsSingletons => Self::AsSingletons,
            FfiImportChoice::Candidate { data_source, id } => Self::Candidate { data_source, id },
            FfiImportChoice::MusicBrainz { query } => Self::MusicBrainz(query),
        }
    }
}

/// Monotonic per-domain revision counters sent on WS Hello / post-lag recovery.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDomainRevisions {
    pub library: u64,
    pub playlists: u64,
    pub curation: u64,
    pub mixes: u64,
    pub discovery: u64,
    pub settings: u64,
    pub notifications: u64,
}

impl From<shared::events::DomainRevisions> for FfiDomainRevisions {
    fn from(r: shared::events::DomainRevisions) -> Self {
        Self {
            library: r.library,
            playlists: r.playlists,
            curation: r.curation,
            mixes: r.mixes,
            discovery: r.discovery,
            settings: r.settings,
            notifications: r.notifications,
        }
    }
}

/// Typed share payload carried by a `share_received` notification.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareNotificationPayload {
    pub batch_id: String,
    pub sender_user_id: String,
    pub sender_username: String,
    pub is_album: bool,
    pub track_count: u32,
    pub already_owned_count: u32,
    pub lead_title: String,
    pub lead_artist: String,
    pub lead_album: String,
    pub lead_song_id: Option<String>,
    pub cover_art_id: Option<String>,
}

impl From<shared::notifications::ShareNotificationPayload> for FfiShareNotificationPayload {
    fn from(p: shared::notifications::ShareNotificationPayload) -> Self {
        Self {
            batch_id: p.batch_id,
            sender_user_id: p.sender_user_id,
            sender_username: p.sender_username,
            is_album: p.is_album,
            track_count: p.track_count.min(u32::MAX as usize) as u32,
            already_owned_count: p.already_owned_count.min(u32::MAX as usize) as u32,
            lead_title: p.lead_title,
            lead_artist: p.lead_artist,
            lead_album: p.lead_album,
            lead_song_id: p.lead_song_id,
            cover_art_id: p.cover_art_id,
        }
    }
}

/// One notification in the user's inbox or delivered live over WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiUserNotification {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub share_payload: Option<FfiShareNotificationPayload>,
    pub created_at: String,
    pub read_at: Option<String>,
}

impl From<shared::notifications::UserNotificationDto> for FfiUserNotification {
    fn from(n: shared::notifications::UserNotificationDto) -> Self {
        let share_payload = n.share_payload().map(Into::into);
        Self {
            id: n.id,
            kind: n.kind.as_str().to_string(),
            title: n.title,
            body: n.body,
            share_payload,
            created_at: n.created_at,
            read_at: n.read_at,
        }
    }
}

/// Paginated response returned by `GET /api/notifications`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiNotificationListPage {
    pub items: Vec<FfiUserNotification>,
    pub unread_count: u64,
    pub next_cursor: Option<String>,
    /// The last notification that arrived. `None` from an older server.
    pub newest_id: Option<String>,
}

impl From<shared::notifications::NotificationListPage> for FfiNotificationListPage {
    fn from(p: shared::notifications::NotificationListPage) -> Self {
        Self {
            items: p.items.into_iter().map(Into::into).collect(),
            unread_count: p.unread_count,
            next_cursor: p.next_cursor,
            newest_id: p.newest_id,
        }
    }
}

/// Availability status of a track inside a shared batch preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiShareBatchTrackStatus {
    Ready,
    Indexing,
    Removed,
}

impl From<shared::notifications::ShareBatchTrackStatus> for FfiShareBatchTrackStatus {
    fn from(s: shared::notifications::ShareBatchTrackStatus) -> Self {
        match s {
            shared::notifications::ShareBatchTrackStatus::Ready => Self::Ready,
            shared::notifications::ShareBatchTrackStatus::Indexing => Self::Indexing,
            shared::notifications::ShareBatchTrackStatus::Removed => Self::Removed,
        }
    }
}

/// One track inside `FfiShareBatchDetail`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareBatchTrack {
    pub share_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_s: Option<u32>,
    pub song_id: Option<String>,
    pub album_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub status: FfiShareBatchTrackStatus,
}

impl From<shared::notifications::ShareBatchTrackDto> for FfiShareBatchTrack {
    fn from(t: shared::notifications::ShareBatchTrackDto) -> Self {
        Self {
            share_id: t.share_id,
            title: t.title,
            artist: t.artist,
            album: t.album,
            duration_s: t.duration_s,
            song_id: t.song_id,
            album_id: t.album_id,
            cover_art_id: t.cover_art_id,
            status: t.status.into(),
        }
    }
}

/// Role-safe preview returned by `GET /api/shares/batch/{batch_id}`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiShareBatchDetail {
    pub batch_id: String,
    pub sender_username: String,
    pub recipient_usernames: Vec<String>,
    pub is_recipient: bool,
    pub created_at: String,
    pub is_album: bool,
    pub album_name: Option<String>,
    pub album_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub already_owned_count: u32,
    pub indexing_count: u32,
    pub tracks: Vec<FfiShareBatchTrack>,
}

impl From<shared::notifications::ShareBatchDetailDto> for FfiShareBatchDetail {
    fn from(d: shared::notifications::ShareBatchDetailDto) -> Self {
        Self {
            batch_id: d.batch_id,
            sender_username: d.sender_username,
            recipient_usernames: d.recipient_usernames,
            is_recipient: d.is_recipient,
            created_at: d.created_at,
            is_album: d.is_album,
            album_name: d.album_name,
            album_id: d.album_id,
            cover_art_id: d.cover_art_id,
            already_owned_count: d.already_owned_count.min(u32::MAX as usize) as u32,
            indexing_count: d.indexing_count.min(u32::MAX as usize) as u32,
            tracks: d.tracks.into_iter().map(Into::into).collect(),
        }
    }
}

/// Fine-grained curation patch pushed immediately over WebSocket for zero-latency cross-device sync.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCurationPatch {
    pub song_id: String,
    pub starred: Option<bool>,
    pub rating: Option<u8>,
    pub dropped: Option<bool>,
    pub kept: Option<bool>,
}

impl From<shared::events::CurationPatch> for FfiCurationPatch {
    fn from(p: shared::events::CurationPatch) -> Self {
        Self {
            song_id: p.song_id,
            starred: p.starred,
            rating: p.rating,
            dropped: p.dropped,
            kept: p.kept,
        }
    }
}

/// Candidate source group returned when Acquire & Play or Auto-Download falls back to manual choice.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiAcquireChoiceCandidate {
    pub source: String,
    pub group_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub backend: Option<String>,
    pub item_count: u32,
    pub expected_count: Option<u32>,
    pub total_size: u64,
    pub quality: String,
    pub score: f64,
    pub raw_items_json: Vec<String>,
}

impl From<DownloadableGroup> for FfiAcquireChoiceCandidate {
    fn from(g: DownloadableGroup) -> Self {
        let backend = g.items.first().map(|item| item.backend.clone());
        let quality = g.format_label();
        let raw_items_json = g
            .items
            .iter()
            .filter_map(|item| serde_json::to_string(item).ok())
            .collect();
        Self {
            source: g.source,
            group_id: g.group_id,
            title: g.title,
            artist: g.artist,
            backend,
            item_count: g.item_count.min(u32::MAX as usize) as u32,
            expected_count: g.expected_count,
            total_size: g.total_size,
            quality,
            score: g.score,
            raw_items_json,
        }
    }
}

/// Real-time stage progression for an in-flight Acquire & Play request.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FfiAcquireAndPlayStage {
    Acquiring {
        backend_id: String,
        backend_name: String,
        source: Option<String>,
        quality: Option<String>,
    },
    Importing,
    Indexing,
    Ready {
        navidrome_song_id: Option<String>,
        codec: Option<String>,
        is_lossy: bool,
        already_owned: bool,
        backend_id: Option<String>,
    },
    NeedsManualChoice {
        search_id: String,
        results: Vec<FfiAcquireChoiceCandidate>,
        best_score: f64,
        threshold: f64,
    },
    Failed {
        code: String,
        message: String,
        /// Whether the song was imported and does not show. Its download is on the list, and says
        /// the rest.
        misses_in_library: bool,
        problem: FfiTransferProblem,
    },
    /// The end was missed, and the server could not say what became of it.
    Unconfirmed,
}

impl From<AcquireAndPlayStage> for FfiAcquireAndPlayStage {
    fn from(stage: AcquireAndPlayStage) -> Self {
        match stage {
            AcquireAndPlayStage::Acquiring {
                backend_id,
                backend_name,
                source,
                quality,
                ..
            } => Self::Acquiring {
                backend_id,
                backend_name,
                source,
                quality,
            },
            AcquireAndPlayStage::Importing => Self::Importing,
            AcquireAndPlayStage::Indexing => Self::Indexing,
            AcquireAndPlayStage::Ready {
                navidrome_song_id,
                codec,
                is_lossy,
                already_owned,
                backend_id,
            } => Self::Ready {
                navidrome_song_id,
                codec,
                is_lossy,
                already_owned,
                backend_id,
            },
            AcquireAndPlayStage::NeedsManualChoice {
                search_id,
                results,
                best_score,
                threshold,
            } => Self::NeedsManualChoice {
                search_id,
                results: results.into_iter().map(Into::into).collect(),
                best_score,
                threshold,
            },
            AcquireAndPlayStage::Failed { failure } => Self::Failed {
                problem: TransferProblem::of(&failure).into(),
                code: failure.code.as_str().to_string(),
                misses_in_library: misses_in_library(&failure),
                message: failure.message,
            },
        }
    }
}

/// Why the server does not get a song or an album.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDownloadRefusal {
    pub code: String,
    pub problem: FfiTransferProblem,
}

/// Reads it from the body of the answer. None when that is not the server's own refusal.
#[uniffi::export]
pub fn download_refusal(body: String) -> Option<FfiDownloadRefusal> {
    let failure = Failure::deserialize(error_details(&body)?).ok()?;
    Some(FfiDownloadRefusal {
        code: failure.code.as_str().to_string(),
        problem: TransferProblem::of(&failure).into(),
    })
}

/// WebSocket event pushed during 1-tap Acquire & Play.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiAcquireAndPlayEvent {
    pub request_id: String,
    pub artist: String,
    pub title: String,
    pub recording_mbid: Option<String>,
    pub stage: FfiAcquireAndPlayStage,
}

impl From<AcquireAndPlayEvent> for FfiAcquireAndPlayEvent {
    fn from(ev: AcquireAndPlayEvent) -> Self {
        Self {
            request_id: ev.request_id,
            artist: ev.artist,
            title: ev.title,
            recording_mbid: ev.recording_mbid,
            stage: ev.stage.into(),
        }
    }
}

impl From<FollowedRequest> for FfiAcquireAndPlayEvent {
    fn from(request: FollowedRequest) -> Self {
        Self {
            request_id: request.request_id,
            artist: request.artist,
            title: request.title,
            recording_mbid: None,
            stage: FfiAcquireAndPlayStage::Unconfirmed,
        }
    }
}

/// Why an auto-download paused for manual source selection.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiManualReason {
    NoConfidentMatch,
    LossyOnly { backend: String },
    IncompleteAlbum { found: u32, expected: u32 },
}

impl From<ManualReason> for FfiManualReason {
    fn from(reason: ManualReason) -> Self {
        match reason {
            ManualReason::NoConfidentMatch => Self::NoConfidentMatch,
            ManualReason::LossyOnly { backend } => Self::LossyOnly { backend },
            ManualReason::IncompleteAlbum { found, expected } => {
                Self::IncompleteAlbum { found, expected }
            }
        }
    }
}

/// WebSocket event pushed during auto-download execution.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum FfiAutoDownloadEvent {
    Searching {
        batch_id: String,
        query: String,
        backend_count: u32,
    },
    ScoringResults {
        batch_id: String,
        result_count: u32,
        best_score: f64,
    },
    PickedSource {
        batch_id: String,
        source: String,
        score: f64,
        quality: String,
        track_count: u32,
    },
    Downloading {
        batch_id: String,
    },
    FallbackToManual {
        batch_id: String,
        search_id: String,
        results: Vec<FfiAcquireChoiceCandidate>,
        best_score: f64,
        threshold: f64,
        reason: FfiManualReason,
    },
    Failed {
        batch_id: String,
        code: String,
        message: String,
        problem: FfiTransferProblem,
    },
}

impl From<AutoDownloadEvent> for FfiAutoDownloadEvent {
    fn from(ev: AutoDownloadEvent) -> Self {
        match ev {
            AutoDownloadEvent::Searching {
                batch_id,
                query,
                backend_count,
            } => Self::Searching {
                batch_id,
                query,
                backend_count: backend_count.min(u32::MAX as usize) as u32,
            },
            AutoDownloadEvent::ScoringResults {
                batch_id,
                result_count,
                best_score,
            } => Self::ScoringResults {
                batch_id,
                result_count: result_count.min(u32::MAX as usize) as u32,
                best_score,
            },
            AutoDownloadEvent::PickedSource {
                batch_id,
                source,
                score,
                quality,
                track_count,
            } => Self::PickedSource {
                batch_id,
                source,
                score,
                quality,
                track_count: track_count.min(u32::MAX as usize) as u32,
            },
            AutoDownloadEvent::Downloading { batch_id } => Self::Downloading { batch_id },
            AutoDownloadEvent::FallbackToManual {
                batch_id,
                search_id,
                results,
                best_score,
                threshold,
                reason,
            } => Self::FallbackToManual {
                batch_id,
                search_id,
                results: results.into_iter().map(Into::into).collect(),
                best_score,
                threshold,
                reason: reason.into(),
            },
            AutoDownloadEvent::Failed { batch_id, failure } => Self::Failed {
                batch_id,
                problem: TransferProblem::of(&failure).into(),
                code: failure.code.as_str().to_string(),
                message: failure.message,
            },
        }
    }
}

/// Shared audio documents are managed by the host. Callbacks run on blocking
/// workers and must not re-enter the cache. Each publish creates a fresh URI.
#[uniffi::export(callback_interface)]
pub trait SharedAudioStorage: Send + Sync {
    /// None selects private storage. An empty string signals a lost grant.
    fn destination(&self) -> Option<String>;
    fn publish(
        &self,
        destination: String,
        source_path: String,
        artist: String,
        title: String,
        format: String,
    ) -> Option<String>;
    /// Return one byte count per URI, -1 if missing, -2 if inaccessible.
    fn sizes(&self, uris: Vec<String>) -> Vec<i64>;
    fn remove(&self, uri: String) -> bool;
}

/// Callback interface for live server transfer snapshot, import-completion, and reactive domain
/// invalidation notifications.
#[uniffi::export(callback_interface)]
pub trait TransferEventListener: Send + Sync {
    fn on_transfers_changed(&self, snapshot: FfiTransferSnapshot);
    fn on_transfer_imported(&self, item: String, title: String, batch_id: Option<String>);
    fn on_revisions_sync(&self, server_epoch: String, revisions: FfiDomainRevisions);
    fn on_domain_changed(
        &self,
        domain: String,
        rev: u64,
        curation_patch: Option<FfiCurationPatch>,
        resource_id: Option<String>,
    );
    fn on_acquire_and_play(&self, event: FfiAcquireAndPlayEvent);
    fn on_auto_download(&self, event: FfiAutoDownloadEvent);
    fn on_notification_received(&self, notification: FfiUserNotification, rev: u64);
    fn on_events_lagged(&self, skipped: u64);
}

// ============================================================================
// Reactive Event Callback Interface
// ============================================================================

/// Callback interface implemented by Kotlin/Android clients to receive reactive
/// updates from `SoulbeetCoreHandle`.
///
/// All callbacks are dispatched on a dedicated background thread with zero internal
/// locks held, so implementations may safely re-enter `SoulbeetCoreHandle` without
/// deadlocking.
#[uniffi::export(callback_interface)]
pub trait CoreEventListener: Send + Sync {
    fn on_connect_state_changed(&self, state: FfiConnectState);
    fn on_connect_event(&self, event: FfiConnectEvent);
    fn on_sync_completed(&self, report: FfiSyncReport);
    fn on_outbox_drained(&self, report: FfiDrainReport);
    fn on_cache_changed(&self, stats: FfiCacheStats);
}

struct RegisteredListener {
    since: tokio::time::Instant,
    callback: Arc<dyn CoreEventListener>,
}

enum CoreEvent {
    ConnectEvent(Box<ConnectServerEventDto>),
    SyncCompleted(FfiSyncReport),
    OutboxDrained(FfiDrainReport),
}

/// Bounded capacity for FFI discrete event delivery so a slow foreign listener
/// cannot trigger unbounded memory growth.
const EVENT_CHANNEL_CAPACITY: usize = 256;

/// Aborts the wrapped Tokio [`JoinHandle`] if the outer future is dropped (e.g.
/// when Kotlin cancels a `suspend fun` coroutine) instead of detaching a zombie task.
/// Only used for pure read/query futures; state mutators use cooperative cancellation.
struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Signals cooperative cancellation to a spawned state-mutating task when the caller
/// future is dropped, allowing any in-flight HTTP dispatch + DB commit to finish
/// atomically before stopping at the next item boundary.
struct CancelFlagGuard(Arc<AtomicBool>);

impl Drop for CancelFlagGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

// ============================================================================
// Owned Tokio Runtime Wrapper (Safe Drop from Any Context)
// ============================================================================

struct OwnedRuntime {
    inner: Option<tokio::runtime::Runtime>,
}

impl OwnedRuntime {
    fn new() -> Result<Self, FfiError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("soulbeet-core")
            .enable_all()
            .build()
            .map_err(|e| FfiError::Internal {
                detail: format!("failed to initialize Tokio runtime: {e}"),
            })?;
        Ok(Self { inner: Some(rt) })
    }

    fn handle(&self) -> &tokio::runtime::Handle {
        self.inner
            .as_ref()
            .expect("OwnedRuntime accessed after drop")
            .handle()
    }
}

impl Drop for OwnedRuntime {
    fn drop(&mut self) {
        if let Some(rt) = self.inner.take() {
            // `shutdown_background` never panics even if `SoulbeetCoreHandle` is dropped
            // inside an active Tokio runtime context (e.g. a coroutine callback or async test).
            rt.shutdown_background();
        }
    }
}

// ============================================================================
// Top-Level Helper Functions
// ============================================================================

#[uniffi::export]
pub fn default_cache_policy() -> FfiCachePolicy {
    CachePolicy::default().into()
}

/// Whether others can read what is sent to this server address.
#[uniffi::export]
pub fn is_public_http_address(address: String) -> bool {
    shared::handoff::is_public_http_address(&address)
}

/// Whether this address leads to the computer it is opened on, wherever that is.
#[uniffi::export]
pub fn is_loopback_address(address: String) -> bool {
    shared::handoff::is_loopback_address(&address)
}

/// The row a `RemoveFromQueue` means in the queue as it is now. None when the named song is gone.
#[uniffi::export]
pub fn connect_row_to_remove(
    queue: Vec<String>,
    index: u32,
    song_id: Option<String>,
) -> Option<u32> {
    shared::client::queue_row_to_remove(&queue, index as usize, song_id.as_deref())
        .and_then(|row| u32::try_from(row).ok())
}

// ============================================================================
// SoulbeetCoreHandle — Main UniFFI Object
// ============================================================================

#[derive(uniffi::Object)]
pub struct SoulbeetCoreHandle {
    core: Arc<SoulbeetCore>,
    runtime: OwnedRuntime,
    listener: Arc<StdRwLock<Option<RegisteredListener>>>,
    transfer_listener: Arc<StdRwLock<Option<Arc<dyn TransferEventListener>>>>,
    event_tx: mpsc::Sender<CoreEvent>,
    cache_stats_tx: watch::Sender<Option<FfiCacheStats>>,
    background_tasks: StdMutex<Vec<JoinHandle<()>>>,
    pub(crate) source_picks: Arc<crate::source_pick::Session>,
    library_imports_task: StdMutex<Option<AbortOnDrop<()>>>,
    last_search: Arc<LastSearch>,
}

impl Drop for SoulbeetCoreHandle {
    fn drop(&mut self) {
        // Release any registered foreign listener outside the RwLock guard so its Drop
        // cannot deadlock if it re-enters or triggers foreign cleanup.
        let prev = {
            let mut guard = self
                .listener
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        drop(prev);

        let prev_transfer = {
            let mut guard = self
                .transfer_listener
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        drop(prev_transfer);

        let mut tasks = self
            .background_tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for handle in tasks.drain(..) {
            handle.abort();
        }
    }
}

impl SoulbeetCoreHandle {
    fn build_from_initialized(runtime: OwnedRuntime, core: SoulbeetCore) -> Arc<Self> {
        // The app shows no imported playlists, whose songs would wait unseen.
        core.transfers_client().list_playlist_songs();
        let core = Arc::new(core);
        let listener = Arc::new(StdRwLock::new(None::<RegisteredListener>));
        let transfer_listener: Arc<StdRwLock<Option<Arc<dyn TransferEventListener>>>> =
            Arc::new(StdRwLock::new(None));
        let (event_tx, mut event_rx) = mpsc::channel::<CoreEvent>(EVENT_CHANNEL_CAPACITY);
        let (cache_stats_tx, mut cache_stats_rx) = watch::channel::<Option<FfiCacheStats>>(None);
        let (resync_state_tx, mut resync_state_rx) = watch::channel::<Option<FfiConnectState>>(None);

        // 1. Dedicated sequential event dispatcher: clones the listener Arc out of the
        //    RwLock (dropping the lock immediately) and runs each callback on Tokio's
        //    blocking pool so foreign code can safely call back into `SoulbeetCoreHandle`
        //    without deadlocking or blocking async workers.
        //    Latest-value state updates (`ConnectState`, `CacheStats`) travel via `watch`
        //    channels so they coalesce cleanly and are never dropped under queue pressure.
        let dispatch_listener = listener.clone();
        let mut connect_state_rx = core.connect_client().subscribe_state();
        let dispatcher_task = runtime.handle().spawn(async move {
            let mut event_open = true;
            let mut state_open = true;
            let mut resync_open = true;
            let mut cache_open = true;

            while event_open || state_open || resync_open || cache_open {
                enum DispatchItem {
                    Event(CoreEvent),
                    ConnectState(FfiConnectState),
                    CacheStats(FfiCacheStats),
                }

                let item = tokio::select! {
                    maybe_ev = event_rx.recv(), if event_open => match maybe_ev {
                        Some(ev) => Some(DispatchItem::Event(ev)),
                        None => {
                            event_open = false;
                            None
                        }
                    },
                    changed = connect_state_rx.changed(), if state_open => match changed {
                        Ok(()) => {
                            let st = connect_state_rx.borrow_and_update().clone();
                            Some(DispatchItem::ConnectState(st.into()))
                        }
                        Err(_) => {
                            state_open = false;
                            None
                        }
                    },
                    changed = resync_state_rx.changed(), if resync_open => match changed {
                        Ok(()) => resync_state_rx
                            .borrow_and_update()
                            .clone()
                            .map(DispatchItem::ConnectState),
                        Err(_) => {
                            resync_open = false;
                            None
                        }
                    },
                    changed = cache_stats_rx.changed(), if cache_open => match changed {
                        Ok(()) => cache_stats_rx
                            .borrow_and_update()
                            .clone()
                            .map(DispatchItem::CacheStats),
                        Err(_) => {
                            cache_open = false;
                            None
                        }
                    },
                };

                let Some(item) = item else {
                    continue;
                };

                let cb = {
                    let guard = dispatch_listener
                        .read()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.as_ref().map(|registered| registered.callback.clone())
                };
                let Some(cb) = cb else {
                    continue;
                };
                let active_listener = dispatch_listener.clone();
                let res = tokio::task::spawn_blocking(move || match item {
                    DispatchItem::ConnectState(state) => cb.on_connect_state_changed(state),
                    DispatchItem::CacheStats(stats) => cb.on_cache_changed(stats),
                    DispatchItem::Event(CoreEvent::ConnectEvent(event)) => {
                        if let ConnectServerEventDto::MemberCommand { delivery, .. } = &*event {
                            let Some(delivery) = delivery.as_ref().filter(|d| d.is_fresh()) else {
                                return;
                            };
                            let current = active_listener
                                .read()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            if !current.as_ref().is_some_and(|listener| {
                                listener.since <= delivery.received
                                    && Arc::ptr_eq(&listener.callback, &cb)
                            }) {
                                return;
                            }
                        }
                        cb.on_connect_event((*event).into())
                    }
                    DispatchItem::Event(CoreEvent::SyncCompleted(report)) => {
                        cb.on_sync_completed(report)
                    }
                    DispatchItem::Event(CoreEvent::OutboxDrained(report)) => {
                        cb.on_outbox_drained(report)
                    }
                })
                .await;
                if let Err(err) = res {
                    if err.is_panic() {
                        tracing::error!("CoreEventListener callback panicked: {err}");
                    }
                }
            }
        });

        // 2. Forward ConnectClient server events into the dispatcher.
        //    Commands (`TransferPlayback`, `LoadQueue`, etc.) await channel space instead of
        //    dropping; on `broadcast` lag or full channel for state-carrying events, immediately
        //    push an authoritative `ConnectState` resync so the foreign listener never drifts.
        let mut connect_ev_rx = core.connect_client().subscribe();
        let connect_tx = event_tx.clone();
        let forwarder_core = core.clone();
        let connect_forwarder_task = runtime.handle().spawn(async move {
            loop {
                match connect_ev_rx.recv().await {
                    Ok(event @ ConnectServerEventDto::MemberCommand { .. }) => {
                        // Never wait or replay a live control behind a slow listener.
                        let _ = connect_tx.try_send(CoreEvent::ConnectEvent(Box::new(event)));
                    }
                    Ok(event) => {
                        let is_command = matches!(event, ConnectServerEventDto::Command { .. });
                        let event = CoreEvent::ConnectEvent(Box::new(event));
                        if is_command {
                            if connect_tx.send(event).await.is_err() {
                                break;
                            }
                        } else {
                            match connect_tx.try_send(event) {
                                Ok(()) => {}
                                Err(mpsc::error::TrySendError::Full(_)) => {
                                    tracing::warn!(
                                        "FFI event channel full ({EVENT_CHANNEL_CAPACITY}); triggering ConnectState resync"
                                    );
                                    let latest = forwarder_core.connect_client().state().await;
                                    let _ = resync_state_tx.send(Some(latest.into()));
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => break,
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(
                            skipped,
                            "FFI Connect event forwarder lagged; triggering ConnectState resync"
                        );
                        let latest = forwarder_core.connect_client().state().await;
                        let _ = resync_state_tx.send(Some(latest.into()));
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        // 3. Forward TransfersClient snapshots and imported events to the transfer listener.
        let transfer_dispatch_listener = transfer_listener.clone();
        let mut transfers_snap_rx = core.transfers_client().subscribe_snapshot();
        let mut transfers_ev_rx = core.transfers_client().subscribe_events();
        let transfers_forwarder_task = runtime.handle().spawn(async move {
            let mut snap_open = true;
            let mut ev_open = true;
            while snap_open || ev_open {
                enum TransferDispatch {
                    Snapshot(FfiTransferSnapshot),
                    Imported {
                        item: String,
                        title: String,
                        batch_id: Option<String>,
                    },
                    RevisionsSync {
                        server_epoch: String,
                        revisions: FfiDomainRevisions,
                    },
                    DomainChanged {
                        domain: String,
                        rev: u64,
                        curation_patch: Option<FfiCurationPatch>,
                        resource_id: Option<String>,
                    },
                    AcquireAndPlay(FfiAcquireAndPlayEvent),
                    AutoDownload(FfiAutoDownloadEvent),
                    Notification {
                        notification: FfiUserNotification,
                        rev: u64,
                    },
                    EventsLagged {
                        skipped: u64,
                    },
                }

                let item = tokio::select! {
                    changed = transfers_snap_rx.changed(), if snap_open => match changed {
                        Ok(()) => {
                            let snap = transfers_snap_rx.borrow_and_update().clone();
                            Some(TransferDispatch::Snapshot(snap.into()))
                        }
                        Err(_) => {
                            snap_open = false;
                            None
                        }
                    },
                    ev = transfers_ev_rx.recv(), if ev_open => match ev {
                        Ok(TransferEvent::Imported { item, title, batch_id }) => {
                            Some(TransferDispatch::Imported { item, title, batch_id })
                        }
                        Ok(TransferEvent::RevisionsSync { server_epoch, revisions }) => {
                            Some(TransferDispatch::RevisionsSync {
                                server_epoch,
                                revisions: revisions.into(),
                            })
                        }
                        Ok(TransferEvent::DomainChanged {
                            domain,
                            rev,
                            curation_patch,
                            resource_id,
                        }) => Some(TransferDispatch::DomainChanged {
                            domain: domain.as_str().to_string(),
                            rev,
                            curation_patch: curation_patch.map(Into::into),
                            resource_id,
                        }),
                        Ok(TransferEvent::AcquireAndPlay(event)) => {
                            Some(TransferDispatch::AcquireAndPlay(event.into()))
                        }
                        Ok(TransferEvent::Unconfirmed(request)) => {
                            Some(TransferDispatch::AcquireAndPlay(request.into()))
                        }
                        Ok(TransferEvent::AutoDownload(event)) => {
                            Some(TransferDispatch::AutoDownload(event.into()))
                        }
                        Ok(TransferEvent::Notification { notification, rev }) => {
                            Some(TransferDispatch::Notification {
                                notification: (*notification).into(),
                                rev,
                            })
                        }
                        Ok(TransferEvent::Snapshot(_))
                        | Ok(TransferEvent::DiscoveryProgress(_))
                        | Ok(TransferEvent::LibraryImport(_)) => None,
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            tracing::warn!(
                                "transfers event channel lagged by {skipped} events; signaling resync"
                            );
                            Some(TransferDispatch::EventsLagged { skipped })
                        }
                        Err(broadcast::error::RecvError::Closed) => {
                            ev_open = false;
                            None
                        }
                    },
                };

                let Some(item) = item else {
                    continue;
                };

                let cb = {
                    let guard = transfer_dispatch_listener
                        .read()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.clone()
                };
                let Some(cb) = cb else {
                    continue;
                };

                let res = tokio::task::spawn_blocking(move || match item {
                    TransferDispatch::Snapshot(snap) => cb.on_transfers_changed(snap),
                    TransferDispatch::Imported {
                        item,
                        title,
                        batch_id,
                    } => cb.on_transfer_imported(item, title, batch_id),
                    TransferDispatch::RevisionsSync {
                        server_epoch,
                        revisions,
                    } => cb.on_revisions_sync(server_epoch, revisions),
                    TransferDispatch::DomainChanged {
                        domain,
                        rev,
                        curation_patch,
                        resource_id,
                    } => cb.on_domain_changed(domain, rev, curation_patch, resource_id),
                    TransferDispatch::AcquireAndPlay(event) => cb.on_acquire_and_play(event),
                    TransferDispatch::AutoDownload(event) => cb.on_auto_download(event),
                    TransferDispatch::Notification { notification, rev } => {
                        cb.on_notification_received(notification, rev)
                    }
                    TransferDispatch::EventsLagged { skipped } => cb.on_events_lagged(skipped),
                })
                .await;
                if let Err(err) = res {
                    if err.is_panic() {
                        tracing::error!("TransferEventListener callback panicked: {err}");
                    }
                }
            }
        });

        Arc::new(Self {
            core,
            runtime,
            listener,
            transfer_listener,
            event_tx,
            cache_stats_tx,
            background_tasks: StdMutex::new(vec![
                dispatcher_task,
                connect_forwarder_task,
                transfers_forwarder_task,
            ]),
            source_picks: Default::default(),
            library_imports_task: StdMutex::default(),
            last_search: Default::default(),
        })
    }

    pub(crate) async fn run_async<F, T>(&self, fut: F) -> Result<T, FfiError>
    where
        F: Future<Output = Result<T, FfiError>> + Send + 'static,
        T: Send + 'static,
    {
        let mut guard = AbortOnDrop(self.runtime.handle().spawn(fut));
        (&mut guard.0).await.map_err(|e| FfiError::Internal {
            detail: format!("core runtime task failed: {e}"),
        })?
    }

    async fn ask_catalog<F, T>(&self, ask: &CatalogAsk, fut: F) -> Result<T, FfiCatalogMiss>
    where
        F: Future<Output = CoreResult<T>> + Send + 'static,
        T: Send + 'static,
    {
        let answer = self.run_async(async move { Ok(fut.await) }).await;
        let miss = match answer {
            Ok(Ok(answer)) => return Ok(answer),
            Ok(Err(error)) => {
                tracing::warn!("the catalog gave no answer: {error}");
                catalog_miss(&error)
            }
            Err(_) => CatalogMiss::new(CatalogTrouble::Failed),
        };
        Err(FfiCatalogMiss::new(ask, miss))
    }

    /// For the page of an album or artist called `name`. None says that the catalog has no such.
    async fn ask_for_page<F, T>(&self, name: String, fut: F) -> Result<T, FfiCatalogMiss>
    where
        F: Future<Output = CoreResult<Option<T>>> + Send + 'static,
        T: Send + 'static,
    {
        let ask = CatalogAsk {
            query: name,
            provider: None,
        };
        let found = self.ask_catalog(&ask, fut).await?;
        found.ok_or_else(|| FfiCatalogMiss::new(&ask, CatalogMiss::new(CatalogTrouble::NotThere)))
    }

    /// Runs a non-cancel-safe state mutator on the internal Tokio runtime without aborting
    /// mid-flight if the foreign coroutine cancels; the task runs its atomic operation to completion.
    async fn run_async_uninterruptible<F, T>(&self, fut: F) -> Result<T, FfiError>
    where
        F: Future<Output = Result<T, FfiError>> + Send + 'static,
        T: Send + 'static,
    {
        self.runtime
            .handle()
            .spawn(fut)
            .await
            .map_err(|e| FfiError::Internal {
                detail: format!("core runtime task failed: {e}"),
            })?
    }

    /// Runs a multi-step state mutator with cooperative cancellation between items.
    /// Dropping the outer future sets the cancellation flag instead of aborting the Tokio task,
    /// guaranteeing in-flight HTTP dispatches and SQLite commits finish cleanly.
    async fn run_async_cooperative<Mk, F, T>(&self, make_fut: Mk) -> Result<T, FfiError>
    where
        Mk: FnOnce(Arc<AtomicBool>) -> F,
        F: Future<Output = Result<T, FfiError>> + Send + 'static,
        T: Send + 'static,
    {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let _cancel_guard = CancelFlagGuard(cancel_flag.clone());
        let handle = self.runtime.handle().spawn(make_fut(cancel_flag));
        handle.await.map_err(|e| FfiError::Internal {
            detail: format!("core runtime task failed: {e}"),
        })?
    }

    fn run_blocking<F, T>(&self, fut: F) -> Result<T, FfiError>
    where
        F: Future<Output = Result<T, FfiError>> + Send + 'static,
        T: Send + 'static,
    {
        if tokio::runtime::Handle::try_current().is_ok() {
            let handle = self.runtime.handle().clone();
            std::thread::Builder::new()
                .name("soulbeet-core-bridge".to_string())
                .spawn(move || handle.block_on(fut))
                .map_err(|e| FfiError::Internal {
                    detail: format!("failed to spawn core blocking bridge thread: {e}"),
                })?
                .join()
                .map_err(|_| FfiError::Internal {
                    detail: "core blocking bridge thread panicked".to_string(),
                })?
        } else {
            self.runtime.handle().block_on(fut)
        }
    }

    fn emit_event(&self, event: CoreEvent) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.event_tx.try_send(event) {
            tracing::warn!(
                "FFI event channel full ({EVENT_CHANNEL_CAPACITY}); dropping event notification"
            );
        }
    }

    fn emit_cache_changed(&self, stats: FfiCacheStats) {
        let _ = self.cache_stats_tx.send(Some(stats));
    }

    pub(crate) fn runtime_handle(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    /// Exposes the underlying Rust [`SoulbeetCore`] for in-process Rust tests and callers.
    pub fn core(&self) -> &Arc<SoulbeetCore> {
        &self.core
    }
}

// ============================================================================
// Exported FFI Surface (Executor-Agnostic Async + Zero-Coroutine Sync Methods)
// ============================================================================

#[uniffi::export]
impl SoulbeetCoreHandle {
    /// Asynchronously opens and migrates the local SQLite database and initializes the core engine.
    #[uniffi::constructor]
    pub async fn open(config: FfiClientConfig) -> Result<Arc<Self>, FfiError> {
        let runtime = OwnedRuntime::new()?;
        let core_config: ClientConfig = config.into();
        let mut init_guard = AbortOnDrop(
            runtime
                .handle()
                .spawn(async move { SoulbeetCore::init(core_config).await.map_err(FfiError::from) }),
        );
        let core = (&mut init_guard.0)
            .await
            .map_err(|e| FfiError::Internal {
                detail: format!("core init task failed: {e}"),
            })??;
        Ok(Self::build_from_initialized(runtime, core))
    }

    /// Synchronously opens and migrates the local SQLite database and initializes the core engine.
    /// Safe to call from non-Tokio threads (e.g. Android `Application.onCreate` or `ContentProvider`).
    #[uniffi::constructor]
    pub fn open_sync(config: FfiClientConfig) -> Result<Arc<Self>, FfiError> {
        let runtime = OwnedRuntime::new()?;
        let core_config: ClientConfig = config.into();
        let core = if tokio::runtime::Handle::try_current().is_ok() {
            let handle = runtime.handle().clone();
            std::thread::Builder::new()
                .name("soulbeet-core-init".to_string())
                .spawn(move || handle.block_on(SoulbeetCore::init(core_config)))
                .map_err(|e| FfiError::Internal {
                    detail: format!("failed to spawn core init bridge thread: {e}"),
                })?
                .join()
                .map_err(|_| FfiError::Internal {
                    detail: "core init bridge thread panicked".to_string(),
                })?
                .map_err(FfiError::from)?
        } else {
            runtime
                .handle()
                .block_on(SoulbeetCore::init(core_config))
                .map_err(FfiError::from)?
        };
        Ok(Self::build_from_initialized(runtime, core))
    }

    pub fn is_offline_only(&self) -> bool {
        self.core.is_offline_only()
    }

    pub fn set_offline_only(&self, offline_only: bool) {
        self.core.set_offline_only(offline_only);
    }

    /// Install once before exposing this client to playback or background work.
    pub fn set_shared_audio_storage(&self, storage: Box<dyn SharedAudioStorage>) {
        self.core.cache().audio_storage.install(storage);
    }

    /// Registers a reactive [`CoreEventListener`] for state, sync, outbox, and cache notifications.
    ///
    /// **Lifecycle note:** Avoid holding a strong reference to `SoulbeetCoreHandle` inside the
    /// listener implementation (use a weak reference), OR call [`Self::clear_event_listener`] /
    /// [`Self::shutdown`] during teardown to break any cross-FFI reference cycle.
    pub fn set_event_listener(&self, listener: Box<dyn CoreEventListener>) {
        let arc_listener: Arc<dyn CoreEventListener> = Arc::from(listener);
        let prev = {
            let mut guard = self
                .listener
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.replace(RegisteredListener {
                since: tokio::time::Instant::now(),
                callback: arc_listener,
            })
        };
        // Drop previous listener outside the RwLock write guard to prevent re-entrancy deadlocks.
        drop(prev);
    }

    /// Clears the registered [`CoreEventListener`], dropping it outside internal locks.
    pub fn clear_event_listener(&self) {
        let prev = {
            let mut guard = self
                .listener
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        drop(prev);
    }

    /// Registers a reactive [`TransferEventListener`] for live server transfer updates.
    pub fn set_transfer_listener(&self, listener: Box<dyn TransferEventListener>) {
        let arc_listener: Arc<dyn TransferEventListener> = Arc::from(listener);
        let prev = {
            let mut guard = self
                .transfer_listener
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.replace(arc_listener)
        };
        drop(prev);
    }

    /// Clears the registered [`TransferEventListener`], dropping it outside internal locks.
    pub fn clear_transfer_listener(&self) {
        let prev = {
            let mut guard = self
                .transfer_listener
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        drop(prev);
    }

    /// Sets or clears coarse weather coordinates (rounded to 0.1 degree) sent with contextual mix
    /// requests. Pass `None` to clear immediately.
    pub fn set_weather_coordinates(&self, lat: Option<f64>, lon: Option<f64>) {
        self.core.set_weather_coordinates(lat, lon);
    }

    /// Returns the earliest Unix timestamp (ms) at which locally mirrored SQLite contextual
    /// mixes become stale, or `None` if unknown.
    pub async fn get_mixes_valid_until_unix_ms(&self) -> Result<Option<i64>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.mixes_valid_until_unix_ms()
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    /// Lightweight contextual-mix refresh gated by `CURSOR_MIXES_VALID_UNTIL_MS`.
    /// Returns `Ok(false)` when offline-only or still fresh (unless `force` is `true`).
    pub async fn sync_contextual_mixes_if_stale(&self, force: bool) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async_cooperative(|cancel| async move {
            core.sync_contextual_mixes_if_stale_cancellable(force, &cancel)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    /// Gracefully shuts down this handle: clears any registered event listener (breaking
    /// cross-FFI reference cycles), disconnects WebSockets, aborts background
    /// forwarder tasks, and closes the SQLite connection pool.
    pub async fn shutdown(&self) -> Result<(), FfiError> {
        self.clear_event_listener();
        self.clear_transfer_listener();
        {
            let mut tasks = self
                .background_tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for handle in tasks.drain(..) {
                handle.abort();
            }
        }
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.disconnect_ws().await;
            core.disconnect_transfers_ws().await;
            core.pool().close().await;
            Ok(())
        })
        .await
    }

    /// Returns the 4 fixed Android Auto root tabs without touching disk or network.
    pub fn auto_root_tabs(&self) -> Vec<FfiAutoBrowseNode> {
        self.core
            .auto_root_tabs()
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// Pure read-only local SQLite + filesystem cover-art lookup with zero network I/O and
    /// zero SQLite writes. Designed for Android Auto's synchronous `ContentProvider.openFile`
    /// Binder threads.
    pub fn cover_art_local_path_sync(&self, cover_art_id: String) -> Result<Option<String>, FfiError> {
        let core = self.core.clone();
        self.run_blocking(async move {
            let path = core
                .cover_art_local_path(&cover_art_id)
                .await
                .map_err(FfiError::from)?;
            Ok(path.map(|p| p.display().to_string()))
        })
    }

    // --- Auth & Bootstrap ---

    pub async fn set_soulbeet_auth(&self, auth: FfiSoulbeetAuth) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_auth: Option<SoulbeetAuth> = auth.into();
        self.run_async_uninterruptible(async move {
            core.replace_auth(native_auth).await.map_err(FfiError::from)
        })
        .await
    }

    /// Install a server-renewed credential only if the original session is still current.
    pub async fn renew_soulbeet_auth(
        &self,
        expected: FfiSoulbeetAuth,
        renewed: FfiSoulbeetAuth,
    ) -> Result<bool, FfiError> {
        let (Some(expected), Some(renewed)) = (expected.into(), renewed.into()) else {
            return Ok(false);
        };
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.renew_soulbeet_auth(expected, renewed)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn set_navidrome_credentials(
        &self,
        creds: FfiNavidromeCredentials,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_creds: NavidromeCredentials = creds.into();
        self.run_async_uninterruptible(async move {
            core.set_navidrome_credentials(native_creds).await;
            Ok(())
        })
        .await
    }

    pub async fn clear_navidrome_credentials(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.clear_navidrome_credentials().await;
            Ok(())
        })
        .await
    }

    pub async fn fetch_bootstrap(&self) -> Result<Option<FfiClientBootstrap>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let dto = core.fetch_bootstrap().await.map_err(FfiError::from)?;
            Ok(dto.map(Into::into))
        })
        .await
    }

    pub async fn discovery_mix_settings(&self) -> Result<Option<FfiDiscoveryMixSettings>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.discovery_mix_settings().await.map_err(FfiError::from) })
            .await
    }

    pub async fn set_discovery_mix_settings(
        &self,
        expected: FfiDiscoveryMixSettings,
        updated: FfiDiscoveryMixSettings,
    ) -> Result<FfiDiscoveryMixSettings, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.set_discovery_mix_settings(expected, updated)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn resume_tiles(&self) -> Result<Vec<crate::resume::FfiResumeTile>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.resume_tiles().await.map_err(FfiError::from) }).await
    }

    pub async fn record_listen(&self, listen: crate::resume::FfiListen) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move { core.record_listen(listen).await.map_err(FfiError::from) }).await
    }

    pub async fn sync_resume_points(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.sync_resume_points().await.map_err(FfiError::from) }).await
    }

    pub fn discovery_history_sync(&self) -> Option<FfiDiscoveryHistory> {
        self.core.discovery_history_sync()
    }

    pub async fn discovery_history(&self) -> Result<Option<FfiDiscoveryHistory>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.discovery_history().await.map_err(FfiError::from) })
            .await
    }

    pub async fn refresh_discovery_history(&self) -> Result<Option<FfiDiscoveryHistory>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.refresh_discovery_history().await.map_err(FfiError::from) })
            .await
    }

    pub async fn set_discovery_history(
        &self,
        expected: FfiDiscoveryHistory,
        enabled: bool,
    ) -> Result<FfiDiscoveryHistory, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.set_discovery_history(expected, enabled)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    // --- Locale Preference & Active Runtime Locale ---

    pub async fn set_locale_preference(&self, locale: Option<String>) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.set_locale_preference(locale)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub fn get_locale_preference(&self) -> Option<String> {
        self.core.get_locale_preference()
    }

    pub fn set_active_locale(&self, bcp47: String) {
        self.core.set_active_locale(bcp47);
        self.core.library_imports().tell_again();
    }

    pub fn get_active_locale(&self) -> String {
        self.core.get_active_locale()
    }

    // --- Sync ---

    pub async fn sync_now(&self, force_full: bool) -> Result<FfiSyncReport, FfiError> {
        let core = self.core.clone();
        let report: FfiSyncReport = self
            .run_async_cooperative(|cancel| async move {
                let rep = core
                    .sync_now_cancellable(force_full, &cancel)
                    .await
                    .map_err(FfiError::from)?;
                Ok(rep.into())
            })
            .await?;
        self.emit_event(CoreEvent::SyncCompleted(report.clone()));
        Ok(report)
    }

    pub async fn sync_song_by_id(&self, song_id: String) -> Result<Option<FfiTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let track = core
                .sync_song_by_id(&song_id)
                .await
                .map_err(FfiError::from)?;
            Ok(track.map(Into::into))
        })
        .await
    }

    // --- Library Queries (Pure Local SQLite) ---

    pub async fn get_track(&self, track_id: String) -> Result<Option<FfiTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let track = core.get_track(&track_id).await.map_err(FfiError::from)?;
            Ok(track.map(Into::into))
        })
        .await
    }

    pub async fn get_tracks_by_ids(&self, ids: Vec<String>) -> Result<Vec<FfiTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let tracks = core.get_tracks_by_ids(&ids).await.map_err(FfiError::from)?;
            Ok(tracks.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn get_album(&self, album_id: String) -> Result<Option<FfiAlbum>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let album = core.get_album(&album_id).await.map_err(FfiError::from)?;
            Ok(album.map(Into::into))
        })
        .await
    }

    pub async fn get_artist(&self, artist_id: String) -> Result<Option<FfiArtist>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let artist = core.get_artist(&artist_id).await.map_err(FfiError::from)?;
            Ok(artist.map(Into::into))
        })
        .await
    }

    pub async fn list_artists(&self) -> Result<Vec<FfiArtist>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let artists = core.list_artists().await.map_err(FfiError::from)?;
            Ok(artists.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn list_albums(&self, artist_id: Option<String>) -> Result<Vec<FfiAlbum>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let albums = core
                .list_albums(artist_id.as_deref())
                .await
                .map_err(FfiError::from)?;
            Ok(albums.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn list_tracks_by_album(&self, album_id: String) -> Result<Vec<FfiTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let tracks = core
                .list_tracks_by_album(&album_id)
                .await
                .map_err(FfiError::from)?;
            Ok(tracks.into_iter().map(Into::into).collect())
        })
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_tracks(
        &self,
        query: Option<String>,
        sort: FfiTrackSort,
        ascending: bool,
        offline_only: bool,
        starred_only: bool,
        limit: u32,
        offset: u32,
    ) -> Result<FfiTrackPage, FfiError> {
        let core = self.core.clone();
        let req = TrackListQuery {
            query,
            sort: sort.into(),
            ascending,
            offline_only,
            starred_only,
            limit,
            offset,
        };
        self.run_async(async move {
            let page = core.list_tracks(&req).await.map_err(FfiError::from)?;
            Ok(page.into())
        })
        .await
    }

    pub async fn list_tracks_by_playlist(
        &self,
        playlist_id: String,
    ) -> Result<Vec<FfiTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let tracks = core
                .list_tracks_by_playlist(&playlist_id)
                .await
                .map_err(FfiError::from)?;
            Ok(tracks.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn list_playlists(&self) -> Result<Vec<FfiPlaylist>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let playlists = core.list_playlists().await.map_err(FfiError::from)?;
            Ok(playlists.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn delete_playlist_local(&self, playlist_id: String) -> Result<bool, FfiError> {
        let core = self.core.clone();
        let (deleted, maybe_stats) = self
            .run_async_uninterruptible(async move {
                let (deleted, pin_removed) = core
                    .delete_playlist_local_with_pin_status(&playlist_id)
                    .await
                    .map_err(FfiError::from)?;
                let stats = if pin_removed {
                    Some(FfiCacheStats::from(
                        core.cache_stats().await.map_err(FfiError::from)?,
                    ))
                } else {
                    None
                };
                Ok((deleted, stats))
            })
            .await?;
        if let Some(stats) = maybe_stats {
            self.emit_cache_changed(stats);
        }
        Ok(deleted)
    }

    pub async fn delete_album_local(&self, album_id: String) -> Result<bool, FfiError> {
        let core = self.core.clone();
        let (deleted, maybe_stats) = self
            .run_async_uninterruptible(async move {
                let (deleted, pin_removed) = core
                    .delete_album_local_with_pin_status(&album_id)
                    .await
                    .map_err(FfiError::from)?;
                let stats = if pin_removed {
                    Some(FfiCacheStats::from(
                        core.cache_stats().await.map_err(FfiError::from)?,
                    ))
                } else {
                    None
                };
                Ok((deleted, stats))
            })
            .await?;
        if let Some(stats) = maybe_stats {
            self.emit_cache_changed(stats);
        }
        Ok(deleted)
    }

    pub async fn delete_tracks_local(&self, song_ids: Vec<String>) -> Result<u64, FfiError> {
        let core = self.core.clone();
        let (removed, maybe_stats) = self
            .run_async_uninterruptible(async move {
                let (removed, cache_changed) = core
                    .delete_tracks_local_with_cache_status(&song_ids)
                    .await
                    .map_err(FfiError::from)?;
                let stats = if cache_changed {
                    Some(FfiCacheStats::from(
                        core.cache_stats().await.map_err(FfiError::from)?,
                    ))
                } else {
                    None
                };
                Ok((removed, stats))
            })
            .await?;
        if let Some(stats) = maybe_stats {
            self.emit_cache_changed(stats);
        }
        Ok(removed)
    }

    pub async fn list_starred_tracks(&self) -> Result<Vec<FfiTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let tracks = core.list_starred_tracks().await.map_err(FfiError::from)?;
            Ok(tracks.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn list_discovery_triage(
        &self,
        pending_only: bool,
    ) -> Result<Vec<FfiDiscoveryTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let tracks = core
                .list_discovery_triage(pending_only)
                .await
                .map_err(FfiError::from)?;
            Ok(tracks.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn library_stats(&self) -> Result<FfiLibraryStats, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let stats = core.library_stats().await.map_err(FfiError::from)?;
            Ok(stats.into())
        })
        .await
    }

    pub async fn library_insights(&self) -> Result<FfiLibraryInsights, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            Ok(core.library_insights().await.map_err(FfiError::from)?.into())
        })
        .await
    }

    /// The whole library was fetched at least once, so a list without songs is really empty.
    pub async fn has_synced(&self) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.has_synced().await.map_err(FfiError::from) })
            .await
    }

    /// The account has a music server, so there are songs to ask for.
    pub async fn has_music_server(&self) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.has_music_server().await) })
            .await
    }

    /// The hearts that went back since the last call, each told once.
    pub async fn take_refused_hearts(&self) -> Result<Vec<RefusedHeart>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.take_refused_hearts().await.map_err(FfiError::from) })
            .await
    }

    /// The songs the server did not delete, each told once. They are in the library again.
    pub async fn take_refused_deletions(&self) -> Result<Vec<RefusedDeletion>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.take_refused_deletions().await.map_err(FfiError::from) })
            .await
    }

    /// The ratings that waited and were not sent, each told once. The songs keep what they have.
    pub async fn take_refused_ratings(&self) -> Result<Vec<RefusedRating>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.take_refused_ratings().await.map_err(FfiError::from) })
            .await
    }

    /// Takes a song out of the favorites here and tells the server once Undo is over, see
    /// `send_heart`. Undo is a press that puts the heart on again.
    pub async fn take_heart_off_with_undo(&self, song_id: String) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.take_heart_off_with_undo(&song_id).await.map_err(FfiError::from)
        })
        .await
    }

    /// Undo is over: the heart goes out with the next `drain_outbox`.
    pub async fn send_heart(&self, song_id: String) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.send_heart(&song_id).await.map_err(FfiError::from)
        })
        .await
    }

    /// Whether the heart of a song is newer here than what a message of the server says about it.
    pub async fn is_heart_ahead(&self, song_id: String) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.is_heart_ahead(&song_id).await.map_err(FfiError::from) })
            .await
    }

    // --- Playback, Cache & Cover Art ---

    pub async fn playback_session_headers(
        &self,
        url: String,
    ) -> Result<Vec<FfiHttpHeader>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            Ok(core
                .playback_session_headers(&url)
                .await
                .into_iter()
                .map(Into::into)
                .collect())
        })
        .await
    }

    pub async fn resolve_playback_source(
        &self,
        track_id: String,
        profile: FfiAudioQualityProfile,
    ) -> Result<FfiPlaybackSource, FfiError> {
        self.resolve_playback_source_with_offline(track_id, profile, false)
            .await
    }

    pub async fn resolve_playback_source_with_offline(
        &self,
        track_id: String,
        profile: FfiAudioQualityProfile,
        offline_only: bool,
    ) -> Result<FfiPlaybackSource, FfiError> {
        let core = self.core.clone();
        let native_profile: AudioQualityProfile = profile.into();
        self.run_async(async move {
            let src = core
                .resolve_playback_source_with_offline(&track_id, &native_profile, offline_only)
                .await
                .map_err(FfiError::from)?;
            Ok(src.into())
        })
        .await
    }

    pub async fn resolve_stream_source(
        &self,
        track_id: String,
        profile: FfiAudioQualityProfile,
    ) -> Result<FfiPlaybackSource, FfiError> {
        let core = self.core.clone();
        let native_profile: AudioQualityProfile = profile.into();
        self.run_async(async move {
            let src = core
                .resolve_stream_source(&track_id, &native_profile)
                .await
                .map_err(FfiError::from)?;
            Ok(src.into())
        })
        .await
    }

    pub async fn download_track(
        &self,
        track_id: String,
        profile: FfiAudioQualityProfile,
        pinned: bool,
        pin_source: Option<String>,
    ) -> Result<FfiDownloadOutcome, FfiError> {
        let core = self.core.clone();
        let native_profile: AudioQualityProfile = profile.into();
        let (outcome, stats) = self
            .run_async_cooperative(|cancel| async move {
                let entry = core
                    .download_track_cancellable(
                        &track_id,
                        &native_profile,
                        pinned,
                        pin_source.as_deref(),
                        &cancel,
                    )
                    .await
                    .map_err(FfiError::from)?;
                let stats = core.cache_stats().await.map_err(FfiError::from)?;
                Ok((FfiDownloadOutcome::from(entry), FfiCacheStats::from(stats)))
            })
            .await?;
        self.emit_cache_changed(stats);
        Ok(outcome)
    }

    pub async fn prefetch_queue(
        &self,
        queue_track_ids: Vec<String>,
        current_index: u32,
        profile: FfiAudioQualityProfile,
        is_wifi: bool,
    ) -> Result<Vec<String>, FfiError> {
        let core = self.core.clone();
        let native_profile: AudioQualityProfile = profile.into();
        let (downloaded, maybe_stats) = self
            .run_async_cooperative(|cancel| async move {
                let evictions = core.cache().audio_evictions();
                let ids = core
                    .prefetch_queue_cancellable(
                        &queue_track_ids,
                        current_index as usize,
                        &native_profile,
                        is_wifi,
                        &cancel,
                    )
                    .await
                    .map_err(FfiError::from)?;
                let stats = if ids.is_empty() && core.cache().audio_evictions() == evictions {
                    None
                } else {
                    Some(FfiCacheStats::from(
                        core.cache_stats().await.map_err(FfiError::from)?,
                    ))
                };
                Ok((ids, stats))
            })
            .await?;
        if let Some(stats) = maybe_stats {
            self.emit_cache_changed(stats);
        }
        Ok(downloaded)
    }

    pub async fn run_auto_cache_rules(
        &self,
        profile: FfiAudioQualityProfile,
        is_wifi: bool,
    ) -> Result<Vec<String>, FfiError> {
        let core = self.core.clone();
        let native_profile: AudioQualityProfile = profile.into();
        let (completed, maybe_stats) = self
            .run_async_cooperative(|cancel| async move {
                let evictions = core.cache().audio_evictions();
                let ids = core
                    .run_auto_cache_rules_cancellable(&native_profile, is_wifi, &cancel)
                    .await
                    .map_err(FfiError::from)?;
                let stats = if ids.is_empty() && core.cache().audio_evictions() == evictions {
                    None
                } else {
                    Some(FfiCacheStats::from(
                        core.cache_stats().await.map_err(FfiError::from)?,
                    ))
                };
                Ok((ids, stats))
            })
            .await?;
        if let Some(stats) = maybe_stats {
            self.emit_cache_changed(stats);
        }
        Ok(completed)
    }

    pub async fn pin(&self, target: FfiPinTarget) -> Result<Vec<String>, FfiError> {
        let core = self.core.clone();
        let native_target: PinTarget = target.into();
        let (missing, stats) = self
            .run_async_uninterruptible(async move {
                let missing = core.pin(&native_target).await.map_err(FfiError::from)?;
                let stats = core.cache_stats().await.map_err(FfiError::from)?;
                Ok((missing, FfiCacheStats::from(stats)))
            })
            .await?;
        self.emit_cache_changed(stats);
        Ok(missing)
    }

    pub async fn pending_manual_pin_tracks(
        &self,
        target: FfiPinTarget,
    ) -> Result<FfiPendingPin, FfiError> {
        let core = self.core.clone();
        let target = target.into();
        self.run_async(async move {
            let pending = core.cache().pending_manual_pin_tracks(&target).await;
            pending.map(FfiPendingPin::from).map_err(FfiError::from)
        })
        .await
    }

    /// Ends the download of music that is already kept. `false` for a first download, which only
    /// `unpin` gives up.
    pub async fn stop_pin_download(&self, target: FfiPinTarget) -> Result<bool, FfiError> {
        let core = self.core.clone();
        let target = target.into();
        self.run_async_uninterruptible(async move {
            core.cache().stop_pin_download(&target).await.map_err(FfiError::from)
        })
        .await
    }

    /// When the next song of kept music that failed is to be tried again, in seconds since 1970.
    pub async fn next_pin_retry_at(&self) -> Result<Option<i64>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.cache().next_pin_retry_at().await.map_err(FfiError::from) })
            .await
    }

    pub async fn unpin(&self, target: FfiPinTarget) -> Result<u64, FfiError> {
        let core = self.core.clone();
        let native_target: PinTarget = target.into();
        let (evicted, stats) = self
            .run_async_uninterruptible(async move {
                let evicted = core.unpin(&native_target).await.map_err(FfiError::from)?;
                let stats = core.cache_stats().await.map_err(FfiError::from)?;
                Ok((evicted as u64, FfiCacheStats::from(stats)))
            })
            .await?;
        self.emit_cache_changed(stats);
        Ok(evicted)
    }

    pub async fn list_pinned_targets(&self) -> Result<Vec<FfiPinState>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let pins = core.list_pinned_targets().await.map_err(FfiError::from)?;
            Ok(pins.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn list_offline_tracks(&self) -> Result<Vec<FfiDownloadOutcome>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let rows = core
                .cache()
                .list_host_offline_tracks()
                .await
                .map_err(FfiError::from)?;
            Ok(rows.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn cache_policy(&self) -> Result<FfiCachePolicy, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.cache_policy().await.into()) })
            .await
    }

    pub async fn set_cache_policy(&self, policy: FfiCachePolicy) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_policy: CachePolicy = policy.into();
        let stats = self
            .run_async_uninterruptible(async move {
                core.set_cache_policy(native_policy)
                    .await
                    .map_err(FfiError::from)?;
                let stats = core.cache_stats().await.map_err(FfiError::from)?;
                Ok(FfiCacheStats::from(stats))
            })
            .await?;
        self.emit_cache_changed(stats);
        Ok(())
    }

    pub async fn enforce_cache_budget(&self) -> Result<u64, FfiError> {
        let core = self.core.clone();
        let (evicted, stats) = self
            .run_async_uninterruptible(async move {
                let evicted = core.enforce_cache_budget().await.map_err(FfiError::from)?;
                let stats = core.cache_stats().await.map_err(FfiError::from)?;
                Ok((evicted as u64, FfiCacheStats::from(stats)))
            })
            .await?;
        if evicted > 0 {
            self.emit_cache_changed(stats);
        }
        Ok(evicted)
    }

    pub async fn clear_unpinned_cache(&self) -> Result<u64, FfiError> {
        let core = self.core.clone();
        let (evicted, stats) = self
            .run_async_uninterruptible(async move {
                let evicted = core.cache().clear_unpinned_cache().await.map_err(FfiError::from)?;
                let stats = core.cache_stats().await.map_err(FfiError::from)?;
                Ok((evicted as u64, FfiCacheStats::from(stats)))
            })
            .await?;
        if evicted > 0 {
            self.emit_cache_changed(stats);
        }
        Ok(evicted)
    }

    pub async fn cache_stats(&self) -> Result<FfiCacheStats, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let stats = core.cache_stats().await.map_err(FfiError::from)?;
            Ok(stats.into())
        })
        .await
    }

    pub async fn cover_art_local_path(
        &self,
        cover_art_id: String,
    ) -> Result<Option<String>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let path = core
                .cover_art_local_path(&cover_art_id)
                .await
                .map_err(FfiError::from)?;
            Ok(path.map(|p| p.display().to_string()))
        })
        .await
    }

    pub async fn get_or_fetch_cover_art(
        &self,
        cover_art_id: String,
        size: Option<u32>,
    ) -> Result<String, FfiError> {
        let core = self.core.clone();
        let (path, maybe_stats) = self
            .run_async_uninterruptible(async move {
                let (path, newly_fetched) = core
                    .get_or_fetch_cover_art_with_status(&cover_art_id, size)
                    .await
                    .map_err(FfiError::from)?;
                let stats = if newly_fetched {
                    Some(FfiCacheStats::from(
                        core.cache_stats().await.map_err(FfiError::from)?,
                    ))
                } else {
                    None
                };
                Ok((path.display().to_string(), stats))
            })
            .await?;
        if let Some(stats) = maybe_stats {
            self.emit_cache_changed(stats);
        }
        Ok(path)
    }

    pub async fn warm_cover_art_cache(
        &self,
        max_items: u32,
        size: Option<u32>,
    ) -> Result<u32, FfiError> {
        let core = self.core.clone();
        let (warmed, maybe_stats) = self
            .run_async_cooperative(|cancel| async move {
                let count = core
                    .warm_cover_art_cache_cancellable(max_items as usize, size, &cancel)
                    .await
                    .map_err(FfiError::from)?;
                let stats = if count > 0 {
                    Some(FfiCacheStats::from(
                        core.cache_stats().await.map_err(FfiError::from)?,
                    ))
                } else {
                    None
                };
                Ok((u32::try_from(count).unwrap_or(u32::MAX), stats))
            })
            .await?;
        if let Some(stats) = maybe_stats {
            self.emit_cache_changed(stats);
        }
        Ok(warmed)
    }

    // --- Outbox & Curation ---

    pub async fn classify_discovery(&self, track_id: String) -> Result<Option<bool>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.classify_discovery(&track_id)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn enqueue_discovery_play(&self, play: FfiDiscoveryPlay) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.enqueue_discovery_play(play)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn drain_discovery_plays(&self) -> Result<Option<i64>, FfiError> {
        let core = self.core.clone();
        self.run_async_cooperative(|cancel| async move {
            core.drain_discovery_plays_cancellable(&cancel)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn enqueue_mutation(&self, mutation: FfiOutboxMutation) -> Result<i64, FfiError> {
        let core = self.core.clone();
        let native_mut: OutboxMutation = mutation.try_into()?;
        self.run_async_uninterruptible(async move {
            core.enqueue_mutation(native_mut)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn enqueue_mutation_with_key(
        &self,
        mutation: FfiOutboxMutation,
        idempotency_key: String,
    ) -> Result<i64, FfiError> {
        let core = self.core.clone();
        let native_mut: OutboxMutation = mutation.try_into()?;
        self.run_async_uninterruptible(async move {
            core.enqueue_mutation_with_key(native_mut, idempotency_key)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn outbox_summary(&self) -> Result<FfiOutboxSummary, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let summary = core.outbox_summary().await.map_err(FfiError::from)?;
            Ok(summary.into())
        })
        .await
    }

    pub async fn pending_outbox(&self) -> Result<Vec<FfiOutboxRow>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let rows = core.pending_outbox().await.map_err(FfiError::from)?;
            Ok(rows.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn dead_letter_outbox(&self) -> Result<Vec<FfiOutboxRow>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let rows = core.dead_letter_outbox().await.map_err(FfiError::from)?;
            Ok(rows.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn retry_dead_letters(&self) -> Result<u64, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            let n = core.retry_dead_letters().await.map_err(FfiError::from)?;
            Ok(n as u64)
        })
        .await
    }

    /// The Keeps and hearts that the server refused since the last call, each of them once.
    pub async fn take_refused_decisions(&self) -> Result<Vec<FfiRefusedDecision>, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            let refused = core.take_refused_decisions().await.map_err(FfiError::from)?;
            Ok(refused.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn drain_outbox(&self) -> Result<FfiDrainReport, FfiError> {
        let core = self.core.clone();
        let report: FfiDrainReport = self
            .run_async_cooperative(|cancel| async move {
                let rep = core
                    .drain_outbox_cancellable(&cancel)
                    .await
                    .map_err(FfiError::from)?;
                Ok(rep.into())
            })
            .await?;
        self.emit_event(CoreEvent::OutboxDrained(report.clone()));
        Ok(report)
    }

    /// Tries everything once more before the session ends, whenever its next turn would have been.
    pub async fn drain_outbox_last(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_cooperative(|cancel| async move {
            core.drain_outbox_last(&cancel).await.map_err(FfiError::from)?;
            Ok(())
        })
        .await
    }

    // --- Unified Search & Android Auto ---

    pub async fn search(&self, query: String, limit: u32) -> Result<FfiSearchResults, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let res = core
                .search(&query, limit as usize)
                .await
                .map_err(FfiError::from)?;
            Ok(res.into())
        })
        .await
    }

    pub async fn search_local(
        &self,
        query: String,
        limit: u32,
    ) -> Result<FfiSearchResults, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let res = core
                .search_local(&query, limit as usize)
                .await
                .map_err(FfiError::from)?;
            Ok(res.into())
        })
        .await
    }

    /// `more` hears each part of the answer that comes before the complete one, which is returned.
    pub async fn search_remote(
        &self,
        query: String,
        provider: Option<String>,
        limit: u32,
        more: Box<dyn CatalogSearchListener>,
    ) -> Result<FfiRemoteCatalogResults, FfiCatalogMiss> {
        let ask = CatalogAsk {
            query: query.trim().to_string(),
            provider: crate::parse_catalog_provider(provider.as_deref()).unwrap_or_default(),
        };
        let (core, asked) = (self.core.clone(), ask.clone());
        let last = self.last_search.clone();
        self.ask_catalog(&ask, async move {
            let shown = |found| FfiRemoteCatalogResults::new(&asked, last.go_on(&asked, found));
            let answer = in_stages(
                |seen| {
                    core.search_remote(&query, provider.as_deref(), limit as usize, Some(seen))
                },
                |part: &RemoteCatalogResults| more.on_part(shown(part.clone())),
            );
            answer.await.map(shown)
        })
        .await
    }

    pub async fn get_remote_album(
        &self,
        album_id: String,
        title: String,
    ) -> Result<FfiRemoteAlbumDetail, FfiCatalogMiss> {
        let core = self.core.clone();
        self.ask_for_page(title, async move {
            Ok(Some(core.get_remote_album(&album_id).await?.into()))
        })
        .await
    }

    /// The bytes of a release's front cover, else of its group. None when there is none. Only for
    /// a server whose bootstrap says `catalog_covers`.
    pub async fn catalog_cover(
        &self,
        release_mbid: String,
        release_group_mbid: Option<String>,
    ) -> Result<Option<Vec<u8>>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let group = release_group_mbid.as_deref();
            let cover = core.catalog_cover(&release_mbid, group).await;
            Ok(cover.map_err(FfiError::from)?.map(|cover| cover.bytes))
        })
        .await
    }

    /// `more` hears the page when more albums are still looked up. What is returned has them where
    /// they belong.
    pub async fn get_remote_artist(
        &self,
        artist_id: String,
        name: Option<String>,
        more: Box<dyn CatalogArtistListener>,
    ) -> Result<FfiRemoteArtistDetail, FfiCatalogMiss> {
        let core = self.core.clone();
        self.ask_for_page(name.clone().unwrap_or_default(), async move {
            let ask = |seen| {
                let found = core.get_remote_artist(&artist_id, name.as_deref(), seen);
                async move { found.await.map_err(Some)?.ok_or(None) }
            };
            let show = |part: &RemoteArtistDetail| more.on_part(part.clone().into());
            match in_stages(ask, show).await {
                Ok(found) => Ok(Some(found.into())),
                Err(None) => Ok(None),
                Err(Some(error)) => Err(error),
            }
        })
        .await
    }

    pub async fn download_remote_album(
        &self,
        album: FfiOnlineAlbumMatch,
    ) -> Result<String, FfiError> {
        let core = self.core.clone();
        let native_album: RemoteCatalogAlbum = album.into();
        self.run_async_uninterruptible(async move {
            core.download_remote_album(&native_album)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn auto_children(&self, parent_id: String) -> Result<Vec<FfiAutoBrowseNode>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let nodes = core
                .auto_children(&parent_id)
                .await
                .map_err(FfiError::from)?;
            Ok(nodes.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn auto_children_with_offline(
        &self,
        parent_id: String,
        offline_only: bool,
    ) -> Result<Vec<FfiAutoBrowseNode>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let nodes = core
                .auto_children_with_offline(&parent_id, offline_only)
                .await
                .map_err(FfiError::from)?;
            Ok(nodes.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn voice_search(
        &self,
        query: String,
    ) -> Result<Option<FfiVoiceMatchResult>, FfiError> {
        self.voice_search_with_offline(query, false).await
    }

    pub async fn voice_search_with_offline(
        &self,
        query: String,
        offline_only: bool,
    ) -> Result<Option<FfiVoiceMatchResult>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let res = core
                .voice_search_with_offline(&query, offline_only)
                .await
                .map_err(FfiError::from)?;
            Ok(res.map(Into::into))
        })
        .await
    }

    pub async fn save_playback_session(
        &self,
        session: FfiPersistedPlaybackSession,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_session: PersistedPlaybackSession = session.into();
        self.run_async_uninterruptible(async move {
            core.save_playback_session(&native_session)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn load_playback_session(
        &self,
    ) -> Result<Option<FfiPersistedPlaybackSession>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let session = core
                .load_playback_session()
                .await
                .map_err(FfiError::from)?;
            Ok(session.map(Into::into))
        })
        .await
    }

    // --- Multi-Device Connect WS ---

    pub async fn connect_ws(&self, heartbeat_interval_secs: u64) -> Result<(), FfiError> {
        let core = self.core.clone();
        let interval = Duration::from_secs(heartbeat_interval_secs.clamp(1, 3600));
        self.run_async(async move {
            core.connect_ws(interval).await.map_err(FfiError::from)
        })
        .await
    }

    pub async fn disconnect_ws(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.disconnect_ws().await;
            Ok(())
        })
        .await
    }

    pub async fn connect_state(&self) -> Result<FfiConnectState, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.connect_state().await.into()) })
            .await
    }

    pub async fn connect_update_state(&self, snapshot: FfiPlaybackSnapshot) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_snap: PlaybackSnapshotDto = snapshot.try_into()?;
        self.run_async(async move {
            core.connect_update_state(native_snap)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn connect_send_command(
        &self,
        target_device_id: String,
        command: FfiConnectCommand,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_cmd: ConnectCommandDto = command.try_into()?;
        self.run_async(async move {
            core.connect_send_command(target_device_id, native_cmd)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn connect_claim_active(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.connect_claim_active().await.map_err(FfiError::from)
        })
        .await
    }

    pub async fn connect_rename_device(&self, name: String) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.connect_rename_device(name)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn connect_transfer_playback_to(
        &self,
        target_device_id: String,
        snapshot: FfiPlaybackSnapshot,
        move_id: Option<String>,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_snap: PlaybackSnapshotDto = snapshot.try_into()?;
        self.run_async(async move {
            core.connect_transfer_playback_to(target_device_id, native_snap, move_id)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    // --- Track & Album Sharing ---

    pub async fn list_share_recipients(
        &self,
        song_id: Option<String>,
        album_id: Option<String>,
    ) -> Result<Vec<FfiShareRecipient>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let recipients = core
                .list_share_recipients(song_id.as_deref(), album_id.as_deref())
                .await
                .map_err(FfiError::from)?;
            Ok(recipients.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn check_share_target(
        &self,
        song_id: Option<String>,
        album_id: Option<String>,
    ) -> Result<FfiShareTargetCheck, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let check = core
                .check_share_target(song_id.as_deref(), album_id.as_deref())
                .await
                .map_err(FfiError::from)?;
            Ok(check.into())
        })
        .await
    }

    pub async fn share_tracks(
        &self,
        request: FfiShareTracksRequest,
    ) -> Result<FfiShareTracksResponse, FfiError> {
        let core = self.core.clone();
        let native_req: ShareTracksRequest = request.into();
        self.run_async_uninterruptible(async move {
            let response = core
                .share_tracks(&native_req)
                .await
                .map_err(FfiError::from)?;
            Ok(response.into())
        })
        .await
    }

    pub async fn get_share_history(
        &self,
        direction: FfiShareDirection,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<FfiShareHistoryPage, FfiError> {
        let core = self.core.clone();
        let native_dir: ShareDirection = direction.into();
        self.run_async(async move {
            let page = core
                .get_share_history(native_dir, limit, offset)
                .await
                .map_err(FfiError::from)?;
            Ok(page.into())
        })
        .await
    }

    pub async fn get_library_preferences(&self) -> Result<FfiLibraryPreferences, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.get_library_preferences().await.map_err(FfiError::from) })
            .await
    }

    pub async fn set_lrclib_word_timing(&self, enabled: bool) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.set_lrclib_word_timing(enabled)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn get_accept_shares(&self) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.get_accept_shares().await.map_err(FfiError::from) })
            .await
    }

    pub async fn set_accept_shares(&self, accept_shares: bool) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.set_accept_shares(accept_shares)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    /// None while nobody could ask. It does not mean off.
    pub fn one_star_deletion(&self) -> Option<bool> {
        self.core.one_star_deletion()
    }

    /// For the setting itself: the last answer, also while nobody would tell of a change.
    pub fn one_star_deletion_read(&self) -> Option<bool> {
        self.core.one_star_deletion_read()
    }

    pub async fn refresh_one_star_deletion(&self) -> Result<Option<bool>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.refresh_one_star_deletion()
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    /// After an error `one_star_deletion_read` tells a refusal from a change nobody knows about.
    pub async fn set_one_star_deletion(&self, on: bool) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.set_one_star_deletion(on).await.map_err(FfiError::from)
        })
        .await
    }

    // --- User Notifications & Shared Batch Previews ---

    pub async fn list_notifications(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
        unread_only: Option<bool>,
    ) -> Result<FfiNotificationListPage, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let page = core
                .list_notifications(limit, offset, unread_only)
                .await
                .map_err(FfiError::from)?;
            Ok(page.into())
        })
        .await
    }

    pub async fn get_unread_notification_count(&self) -> Result<u64, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.get_unread_notification_count()
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn mark_notifications_read(
        &self,
        ids: Vec<String>,
        all: bool,
    ) -> Result<u64, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.mark_notifications_read(&ids, all)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    /// Marks every notification read that had arrived when `up_to` did.
    pub async fn mark_all_notifications_read(
        &self,
        up_to: Option<String>,
    ) -> Result<u64, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.mark_all_notifications_read(up_to.as_deref())
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn dismiss_notifications(
        &self,
        ids: Vec<String>,
        all: bool,
    ) -> Result<u64, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.dismiss_notifications(&ids, all)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn get_share_batch(
        &self,
        batch_id: String,
        recipient_user_id: Option<String>,
    ) -> Result<FfiShareBatchDetail, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let detail = core
                .get_share_batch(&batch_id, recipient_user_id.as_deref())
                .await
                .map_err(FfiError::from)?;
            Ok(detail.into())
        })
        .await
    }

    // --- Live Server Transfers, Match Picker & Account Password ---

    pub async fn connect_transfers_ws(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.connect_transfers_ws().await.map_err(FfiError::from)
        })
        .await
    }

    pub async fn disconnect_transfers_ws(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.disconnect_transfers_ws().await;
            Ok(())
        })
        .await
    }

    pub async fn transfer_snapshot(&self) -> Result<FfiTransferSnapshot, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.transfer_snapshot().await.into()) })
            .await
    }

    /// What was found for the song or album of `job_id`, or none when it waits no more.
    pub async fn waiting_sources(&self, job_id: String) -> Result<Option<FfiPickFound>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let found = core.waiting_sources(&job_id).await?;
            Ok(found.map(|found| FfiPickFound {
                search_id: found.search_id,
                candidates: found.groups.into_iter().map(Into::into).collect(),
            }))
        })
        .await
    }

    /// Takes it off the list without a download.
    pub async fn dismiss_waiting(&self, job_id: String) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.dismiss_waiting(&job_id).await?) })
            .await
    }

    /// Makes sure that the end of a song asked for here is told, also after a break in the
    /// connection.
    pub async fn follow_request(
        &self,
        request_id: String,
        job_id: String,
        artist: String,
        title: String,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        let request = FollowedRequest {
            request_id,
            job_id,
            artist,
            title,
        };
        self.run_async(async move {
            core.follow_request(request).await;
            Ok(())
        })
        .await
    }

    /// What the list of transfers says of these songs of a catalog, in their order. None for one
    /// that is not on it.
    pub async fn listed_songs(
        &self,
        songs: Vec<FfiOnlineTrackMatch>,
    ) -> Result<Vec<Option<FfiTransferState>>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let listed = core.listed_songs().await;
            let states = songs.iter().map(|song| {
                let album = Some(song.album.trim()).filter(|album| !album.is_empty());
                let status = listed.status(&song.artist, &song.title, album)?;
                Some(TransferState::from(status).into())
            });
            Ok(states.collect())
        })
        .await
    }

    /// Whether songs of an album of a catalog were imported and do not show, so that downloading
    /// the album would bring them a second time.
    pub async fn misses_songs_of(
        &self,
        album: FfiOnlineAlbumMatch,
        songs: Vec<FfiOnlineTrackMatch>,
    ) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let songs = (songs.iter()).map(|song| (song.artist.as_str(), song.title.as_str()));
            let listed = core.listed_songs().await;
            Ok(listed.misses_songs_of(&album.artist, &album.title, songs))
        })
        .await
    }

    /// Stops the downloads of `items`, one after the other.
    pub async fn stop_downloads(&self, items: Vec<String>) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.stop_downloads(&items).await.map_err(FfiError::from)
        })
        .await
    }

    /// Looks in the library again for `items`, which it did not list after their import. The rows
    /// say how it goes. It downloads, imports and deletes nothing.
    pub async fn check_library(&self, items: Vec<String>) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.check_library(&items).await.map_err(FfiError::from)
        })
        .await
    }

    /// The list was opened anew, so it tells no more how the looks before it ended.
    pub async fn forget_looks(&self) -> Result<(), FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.forget_looks().await;
            Ok(())
        })
        .await
    }

    pub async fn fetch_import_choices(&self, item: String) -> Result<FfiMatchChoices, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let found = core.fetch_import_choices(&item).await?;
            let snapshot = core.transfer_snapshot().await;
            let album = (snapshot.items.iter())
                .find(|known| known.item == item)
                .and_then(|known| known.batch_label.as_deref());
            let t = Translator(core.active_locale());
            Ok(FfiMatchChoices::new(found, &item, album, t))
        })
        .await
    }

    pub async fn resolve_import_choice(
        &self,
        item: String,
        choice: FfiImportChoice,
        job: Option<String>,
    ) -> Result<(), FfiError> {
        let core = self.core.clone();
        let native_choice: ImportChoice = choice.into();
        self.run_async_uninterruptible(async move {
            core.resolve_import_choice(&item, native_choice, job)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    /// Takes those of `items` that are finished history off the list. Asks the server nothing.
    pub async fn clear_transfer_history(&self, items: Vec<String>) -> Result<u32, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.clear_transfer_history(&items).await) })
            .await
    }

    /// Takes those of `items` off the list that ended with nothing kept, such as failed downloads.
    /// Asks the server nothing.
    pub async fn dismiss_transfers(&self, items: Vec<String>) -> Result<u32, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { Ok(core.dismiss_transfers(&items).await) })
            .await
    }

    /// What the server recorded about a download.
    pub async fn job_diagnosis(&self, job_id: String) -> Result<FfiDiagnosis, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.job_diagnostics(&job_id)
                .await
                .map(Into::into)
                .map_err(FfiError::from)
        })
        .await
    }

    /// What discarding the download kept for `item` would delete.
    pub async fn preview_discard(&self, item: String) -> Result<FfiDiscardReply, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            core.preview_discard(&item)
                .await
                .map(Into::into)
                .map_err(FfiError::from)
        })
        .await
    }

    /// Discards the download kept for `item` as reviewed: `scope` is the review's.
    pub async fn discard_downloads(
        &self,
        item: String,
        scope: String,
    ) -> Result<FfiDiscardReply, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.discard_downloads(&item, &scope)
                .await
                .map(Into::into)
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn change_password(
        &self,
        current_password: String,
        new_password: String,
    ) -> Result<Option<String>, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            core.change_password(&current_password, &new_password)
                .await
                .map_err(FfiError::from)
        })
        .await
    }

    // --- Endless Continuation, Radio & Sonic Availability ---

    pub async fn endless_next(
        &self,
        req: FfiEndlessRequest,
    ) -> Result<FfiEndlessResponse, FfiError> {
        self.endless_next_with_offline(req, false).await
    }

    pub async fn endless_next_with_offline(
        &self,
        req: FfiEndlessRequest,
        offline_only: bool,
    ) -> Result<FfiEndlessResponse, FfiError> {
        let core = self.core.clone();
        let native_req: EndlessRequest = req.into();
        self.run_async(async move {
            core.endless_next_with_offline(native_req, offline_only)
                .await
                .map(Into::into)
                .map_err(FfiError::from)
        })
        .await
    }

    pub async fn start_radio(
        &self,
        seed_song_id: Option<String>,
        seed_artist: Option<String>,
        limit: u32,
    ) -> Result<Vec<FfiEndlessTrack>, FfiError> {
        let core = self.core.clone();
        self.run_async(async move {
            let tracks = core
                .start_radio(seed_song_id, seed_artist, limit as usize)
                .await
                .map_err(FfiError::from)?;
            Ok(tracks.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn sync_endless_settings(
        &self,
        previous: FfiEndlessSettings,
        edit: Option<FfiEndlessSettings>,
        replay: bool,
        use_local: Option<bool>,
    ) -> Result<FfiEndlessState, FfiError> {
        let core = self.core.clone();
        self.run_async_uninterruptible(async move {
            let state = core
                .sync_endless_settings(previous.into(), edit.map(Into::into), replay, use_local)
                .await
                .map_err(FfiError::from)?;
            Ok(FfiEndlessState {
                settings: state.settings.into(),
                sync: state.sync,
            })
        })
        .await
    }

    pub async fn is_sonic_available(&self) -> Result<bool, FfiError> {
        let core = self.core.clone();
        self.run_async(async move { core.is_sonic_available().await.map_err(FfiError::from) })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soulbeet_i18n::Locale;
    use shared::catalog_search::CatalogSection;

    #[test]
    fn the_apps_get_the_place_of_each_row_and_what_is_still_looked_up() {
        let song = RemoteCatalogTrack::from(shared::metadata::CatalogTrack {
            key: Some("mb:track:r:t".into()),
            disc: Some(2),
            position: Some(7),
            release_group_mbid: Some("group".into()),
            ..serde_json::from_value(serde_json::json!({
                "id": "1", "title": "Salt Choir", "artist": "Nora Vance", "provider": "musicbrainz"
            }))
            .unwrap()
        });
        let album = RemoteCatalogAlbum {
            id: "a1".into(),
            title: "Harbor".into(),
            artist: "Nora Vance".into(),
            artist_id: None,
            release_date: None,
            cover_url: None,
            mbid: None,
            release_types: Vec::new(),
            track_count: None,
            provider: "musicbrainz".into(),
            release_group_mbid: Some("group".into()),
            country: Some("FR".into()),
            format: Some("CD".into()),
            edition: Some("2009 remaster".into()),
        };
        let ask = CatalogAsk {
            query: "salt".into(),
            provider: None,
        };
        let results = RemoteCatalogResults {
            query: "salt".into(),
            provider: "musicbrainz".into(),
            fallback_used: false,
            tracks: vec![song],
            albums: vec![album.clone()],
            artists: Vec::new(),
            owned_tracks: 0,
            owned_albums: 0,
            unanswered: Vec::new(),
            stage: 1,
            pending: vec![CatalogSection::Artists],
        };
        let shown = FfiRemoteCatalogResults::new(&ask, results);
        assert_eq!(shown.pending, vec![FfiCatalogSection::Artists]);
        let track = &shown.tracks[0];
        assert_eq!(track.key.as_deref(), Some("mb:track:r:t"));
        assert_eq!((track.disc, track.position), (Some(2), Some(7)));
        assert_eq!(track.release_group_mbid.as_deref(), Some("group"));
        assert_eq!(RemoteCatalogAlbum::from(keyed_album(shown.albums[0].clone())), album);
    }

    #[test]
    fn what_waits_for_a_source_comes_first_and_is_held_while_the_list_is_old() {
        let track = shared::metadata::Track {
            id: String::new(),
            title: "Salt Choir".into(),
            artist: "Nora Vance".into(),
            album_id: None,
            album_title: Some("Harbor".into()),
            release_date: None,
            duration: Some("3:34".into()),
            mbid: None,
            release_mbid: None,
            disc: None,
            key: None,
            position: None,
        };
        let listed = |freshness| {
            let list = TransferSnapshot {
                freshness,
                waiting: vec![WaitingRequest {
                    job_id: "j1".into(),
                    wanted: shared::download::DownloadQuery::new(vec![track.clone()]),
                    from_playlist: false,
                }],
                ..TransferSnapshot::default()
            };
            FfiTransferSnapshot::from(list).groups.remove(0)
        };
        let group = listed(Freshness::Live);
        assert_eq!(group.section, FfiTransferSection::NeedsSource);
        assert_eq!(group.main, Some(FfiTransferAction::PickSource));
        assert_eq!(group.details.job_id.as_deref(), Some("j1"));
        assert!(group.held.is_empty() && group.items.is_empty());
        let waiting = group.waiting.unwrap();
        assert_eq!(waiting.job_id, "j1");
        let song = FfiPickTarget::Song {
            title: "Salt Choir".into(),
            artist: "Nora Vance".into(),
            album: Some("Harbor".into()),
            recording_mbid: None,
            seconds: Some(214),
            disc: None,
            key: None,
            position: None,
        };
        assert_eq!(waiting.target, song);
        let held = [
            FfiTransferAction::PickSource,
            FfiTransferAction::TryAgain,
            FfiTransferAction::RemoveFromList,
        ];
        assert_eq!(listed(Freshness::Stale).held, held);
    }

    #[test]
    fn matches_say_how_they_differ_in_the_language_of_the_app() {
        let edition = MatchCandidate {
            data_source: "MusicBrainz".into(),
            id: "r1".into(),
            artist: "Hollow Pines".into(),
            title: "Night Garden".into(),
            album: None,
            year: Some(2021),
            country: None,
            disambig: None,
            per_mille: 714,
            differs: vec!["album".into(), "missing tracks".into()],
            length_secs: None,
            tracks: None,
        };
        let found = MatchChoices {
            kind: MatchKind::Album,
            candidates: vec![edition],
            missing_tags: false,
            job: Some("night-garden".into()),
            files: Some(1),
        };
        let shown =
            |locale| FfiMatchChoices::new(found.clone(), "a/b/1.flac", None, Translator(locale));
        let difference = |locale| shown(locale).candidates[0].difference.clone();
        assert_eq!(
            difference(Locale::En).as_deref(),
            Some("Album and track list differ")
        );
        assert_ne!(difference(Locale::De), difference(Locale::En));
        let english = shown(Locale::En);
        assert!(!english.can_separate, "it has a single file");
        assert_eq!(english.job.as_deref(), Some("night-garden"));
        assert_eq!(english.tags.artist, "Hollow Pines");
        assert_eq!(english.tags.year.as_deref(), Some("2021"));
    }

    #[test]
    fn a_failed_song_says_why_and_what_it_offers_beside_the_card() {
        use shared::download::{DownloadProgress, DownloadState};
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
        let song = |name: &str, state| {
            let item = format!("Night Garden/{name}.flac");
            DownloadProgress::queued(item.clone(), "peer".into(), item, 1)
                .with_batch("b1".into(), "Hollow Pines - Night Garden".into())
                .with_state(state)
        };
        let unsure = DownloadProgress {
            retryable: true,
            ..song("01 Cold Frame", DownloadState::ImportSkipped)
        };
        let offline = Failure::new(
            FailureCode::PeerOffline,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "raw words",
        );
        let failed = DownloadProgress {
            failure: Some(offline),
            ..song("02 Last Frost", DownloadState::Failed("raw words".into()))
        };
        let cards = shared::transfers::transfer_cards(&[unsure, failed]);
        let group = FfiTransferGroup::of(cards[0].clone(), None, Freshness::Live);
        assert_eq!(group.section, FfiTransferSection::NeedsMatch);
        assert_eq!(group.notes, [FfiTransferNote::FailedSongs { songs: 1 }]);
        let [unsure, offer] = &group.items[..] else {
            panic!("{:?}", group.items)
        };
        assert!(unsure.menu.is_empty(), "{unsure:?}");
        assert_eq!(offer.item, "Night Garden/02 Last Frost.flac");
        assert_eq!(offer.problem, Some(FfiTransferProblem::SourceOffline));
        assert_eq!(
            offer.menu,
            [
                FfiTransferAction::Details,
                FfiTransferAction::RemoveFromList
            ]
        );
        assert_eq!(offer.details.as_ref().map(|told| told.results.len()), Some(1));
    }

    #[test]
    fn typed_tags_reach_the_server_whole() {
        let choice = FfiImportChoice::AsIsWithTags {
            artist: "Duo".into(),
            title: String::new(),
            album: Some("Live".into()),
            album_artist: Some("Duo".into()),
            year: Some("1999".into()),
        };
        let tags = AsIsTagOverrides {
            artist: "Duo".into(),
            title: String::new(),
            album: Some("Live".into()),
            album_artist: Some("Duo".into()),
            year: Some("1999".into()),
        };
        assert_eq!(ImportChoice::from(choice), ImportChoice::AsIsWithTags(tags));
        assert_eq!(
            ImportChoice::from(FfiImportChoice::AsSingletons),
            ImportChoice::AsSingletons
        );
    }
}
