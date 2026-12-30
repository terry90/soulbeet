use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use shared::catalog_search::{give_up, keep_rows, CatalogRows, CatalogSection, Staged};
pub use shared::client::ActiveDiscoveryPlay;
pub use shared::device_move::MoveReceipt;

use crate::parse_catalog_provider;

/// OpenSubsonic connection parameters scoped to a user (no plaintext password stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavidromeCredentials {
    pub base_url: String,
    pub username: String,
    pub subsonic_salt: String,
    pub subsonic_token: String,
    pub api_version: String,
    pub client_name: String,
}

impl NavidromeCredentials {
    pub fn normalized_base_url(&self) -> String {
        self.base_url.trim().trim_end_matches('/').to_string()
    }

    /// Resolves a root-relative `base_url` (such as `"/api/navidrome-proxy"`) against the
    /// configured Soulbeet `server_url` so native clients (`reqwest`, `libmpv`, ExoPlayer)
    /// always have a complete absolute HTTP(S) URL.
    pub fn resolve_against_server(&mut self, soulbeet_base_url: Option<&str>) {
        self.base_url = resolve_navidrome_base_url(&self.base_url, soulbeet_base_url);
    }
}

/// Resolves a Navidrome `base_url` returned by `/api/client/bootstrap` against the client's
/// configured Soulbeet `server_url`.
///
/// - Absolute URLs (e.g. `https://navidrome.example.com`) are returned with trailing slashes trimmed.
/// - Root-relative paths starting with a single `/` (e.g. `"/api/navidrome-proxy"`) are joined onto
///   `soulbeet_base_url`, preserving any non-root base path on `soulbeet_base_url` (for example
///   `https://example.com/soulbeet` + `"/api/navidrome-proxy"` becomes
///   `https://example.com/soulbeet/api/navidrome-proxy`).
/// - Protocol-relative URLs (`//...`) are never treated as relative proxy paths.
pub fn resolve_navidrome_base_url(base_url: &str, soulbeet_base_url: Option<&str>) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if !trimmed.starts_with('/') || trimmed.starts_with("//") {
        return trimmed.to_string();
    }
    let Some(server) = soulbeet_base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return trimmed.to_string();
    };
    if let Ok(mut parsed) = url::Url::parse(server) {
        if matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some() {
            parsed.set_query(None);
            parsed.set_fragment(None);
            let server_path = parsed.path().trim_end_matches('/');
            let joined_path = format!("{server_path}{trimmed}");
            parsed.set_path(&joined_path);
            return parsed.as_str().trim_end_matches('/').to_string();
        }
    }
    format!("{}{}", server.trim_end_matches('/'), trimmed)
}

/// Typed authentication credential for Soulbeet HTTP and WebSocket requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "token", rename_all = "snake_case")]
pub enum SoulbeetAuth {
    /// Sends `Authorization: Bearer <token>`.
    Bearer(String),
    /// Sends `Cookie: auth_token=<token>`.
    SessionCookie(String),
}

impl SoulbeetAuth {
    /// Returns the lowercase HTTP header name and formatted header value.
    pub fn header_name_and_value(&self) -> (&'static str, String) {
        match self {
            Self::Bearer(token) => ("authorization", format!("Bearer {token}")),
            Self::SessionCookie(token) => ("cookie", format!("auth_token={token}")),
        }
    }
}

/// Device platform identifier for Connect & quality profile defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevicePlatform {
    Web,
    Desktop,
    Android,
    AndroidAuto,
}

impl DevicePlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Desktop => "desktop",
            Self::Android => "android",
            Self::AndroidAuto => "android_auto",
        }
    }
}

/// Profile-aware streaming & offline download quality policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AudioQualityProfile {
    /// Desktop / Wi-Fi direct lossless stream or download (`format=raw`).
    LosslessFlac,
    /// Mobile / Cellular bandwidth-friendly transcode (`format=opus&maxBitRate=160`).
    CellularOpus160,
    /// Custom Navidrome OpenSubsonic transcoding profile.
    CustomTranscode { format: String, max_bit_rate: u32 },
}

impl AudioQualityProfile {
    pub fn format_label(&self) -> &str {
        match self {
            Self::LosslessFlac => "flac",
            Self::CellularOpus160 => "opus",
            Self::CustomTranscode { format, .. } => format.as_str(),
        }
    }

    pub fn max_bit_rate(&self) -> Option<u32> {
        match self {
            Self::LosslessFlac => None,
            Self::CellularOpus160 => Some(160),
            Self::CustomTranscode { max_bit_rate, .. } => Some(*max_bit_rate),
        }
    }

    pub fn file_extension(&self) -> &str {
        match self {
            Self::LosslessFlac => "flac",
            Self::CellularOpus160 => "opus",
            Self::CustomTranscode { format, .. } => format.as_str(),
        }
    }
}

/// Local offline cache budget and auto-pinning preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachePolicy {
    /// Maximum disk budget in bytes for cached audio files (default: 4 GiB).
    pub max_bytes: u64,
    /// Maximum disk budget in bytes for cached cover art (default: 256 MiB).
    pub cover_art_max_bytes: u64,
    /// When true, background auto-caching & queue prefetch only run on Wi-Fi.
    pub wifi_only_auto_cache: bool,
    /// Number of upcoming tracks in the active queue to prefetch into cache.
    pub prefetch_queue_count: usize,
    pub auto_pin_starred: bool,
    pub auto_pin_weekly_radar: bool,
    pub auto_pin_active_seasonal: bool,
    #[serde(default = "default_true")]
    pub auto_pin_drive_mix: bool,
}

fn default_true() -> bool {
    true
}

impl Default for CachePolicy {
    fn default() -> Self {
        Self {
            max_bytes: 4 * 1024 * 1024 * 1024,
            cover_art_max_bytes: 256 * 1024 * 1024,
            wifi_only_auto_cache: true,
            prefetch_queue_count: 3,
            auto_pin_starred: true,
            auto_pin_weekly_radar: true,
            auto_pin_active_seasonal: true,
            auto_pin_drive_mix: true,
        }
    }
}

/// Top-level initialization configuration for [`crate::SoulbeetCore`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    pub db_path: PathBuf,
    pub cache_dir: PathBuf,
    pub cover_art_dir: PathBuf,
    /// Optional Soulbeet server URL (e.g. `https://music.example.com`).
    pub soulbeet_base_url: Option<String>,
    /// Optional typed authentication credential (Bearer token or session cookie) for Soulbeet API calls.
    pub soulbeet_auth: Option<SoulbeetAuth>,
    pub navidrome: Option<NavidromeCredentials>,
    pub device_id: String,
    pub device_name: String,
    pub platform: DevicePlatform,
    pub offline_only: bool,
    pub cache_policy: CachePolicy,
}

// --- Local SQLite Mirror Models ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct LocalArtist {
    pub id: String,
    pub name: String,
    pub album_count: i64,
    pub cover_art_id: Option<String>,
    pub starred: bool,
    pub musicbrainz_id: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct LocalAlbum {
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct LocalTrack {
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
    #[serde(default)]
    pub starred_at: Option<i64>,
    pub user_rating: i64,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
    pub musicbrainz_id: Option<String>,
    pub is_discovery: bool,
    /// A Discovery song of a seasonal mix. It leaves with its season, so nobody is asked about it.
    /// Known once `hydrate_tracks_discovery_flags` has looked.
    #[serde(default)]
    #[sqlx(default)]
    pub is_seasonal: bool,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub rg_track_gain: Option<f32>,
    #[serde(default)]
    pub rg_album_gain: Option<f32>,
    #[serde(default)]
    pub rg_track_peak: Option<f32>,
    #[serde(default)]
    pub rg_album_peak: Option<f32>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct LocalPlaylist {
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
    #[serde(default)]
    pub offline_priority: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct LocalDiscoveryTrack {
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

impl LocalDiscoveryTrack {
    /// Returns true when this discovery track belongs to a seasonal pack rather than a
    /// rolling discovery profile.
    pub fn is_seasonal(&self) -> bool {
        self.mix_slug
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || self
                .profile_slug
                .as_deref()
                .is_some_and(|p| p.to_ascii_lowercase().starts_with("seasonal:"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct OfflineTrackEntry {
    pub track_id: String,
    pub local_path: String,
    pub format: String,
    pub bit_rate: Option<i64>,
    pub size_bytes: i64,
    pub pinned: bool,
    pub pin_source: Option<String>,
    pub downloaded_at: i64,
    pub last_accessed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    pub total_audio_bytes: u64,
    pub pinned_audio_bytes: u64,
    pub unpinned_audio_bytes: u64,
    pub cached_track_count: u64,
    pub pinned_track_count: u64,
    pub total_cover_art_bytes: u64,
    pub cached_cover_art_count: u64,
    pub max_audio_bytes: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum PlaybackSource {
    LocalFile {
        path: String,
        format: String,
        bit_rate: Option<u32>,
    },
    RemoteStream {
        url: String,
        format: String,
        bit_rate: Option<u32>,
        /// HTTP headers (name, value) the player must send with the stream request.
        #[serde(default)]
        headers: Vec<(String, String)>,
    },
}

// Both the URL query and HTTP headers can carry credentials.
impl std::fmt::Debug for PlaybackSource {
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
            Self::RemoteStream {
                format,
                bit_rate,
                headers,
                ..
            } => f
                .debug_struct("RemoteStream")
                .field("url", &"[REDACTED]")
                .field("format", format)
                .field("bit_rate", bit_rate)
                .field(
                    "headers",
                    &headers
                        .iter()
                        .map(|(name, _)| (name, "[REDACTED]"))
                        .collect::<Vec<_>>(),
                )
                .finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum PinTarget {
    Track(String),
    Album(String),
    Artist(String),
    Playlist(String),
    Starred,
    WeeklyRadar,
    SeasonalPack(String),
    DriveMix,
}

impl PinTarget {
    pub fn as_db_pair(&self) -> (&'static str, String) {
        match self {
            Self::Track(id) => ("track", id.clone()),
            Self::Album(id) => ("album", id.clone()),
            Self::Artist(id) => ("artist", id.clone()),
            Self::Playlist(id) => ("playlist", id.clone()),
            Self::Starred => ("starred", "starred".to_string()),
            Self::WeeklyRadar => ("weekly_radar", "weekly_radar".to_string()),
            Self::SeasonalPack(slug) => ("seasonal_pack", slug.clone()),
            Self::DriveMix => ("drive_mix", "drive_mix".to_string()),
        }
    }

    pub fn from_db_pair(kind: &str, id: &str) -> Option<Self> {
        match kind {
            "track" => Some(Self::Track(id.to_string())),
            "album" => Some(Self::Album(id.to_string())),
            "artist" => Some(Self::Artist(id.to_string())),
            "playlist" => Some(Self::Playlist(id.to_string())),
            "starred" => Some(Self::Starred),
            "weekly_radar" => Some(Self::WeeklyRadar),
            "seasonal_pack" => Some(Self::SeasonalPack(id.to_string())),
            "drive_mix" => Some(Self::DriveMix),
            _ => None,
        }
    }
}

// --- Mutation Outbox ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutboxMutation {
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
        starred: bool,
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

impl OutboxMutation {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Scrobble { .. } => "scrobble",
            Self::Keep { .. } => "keep",
            Self::Star { .. } => "star",
            Self::Rate { .. } => "rate",
            Self::Drop { .. } => "drop",
        }
    }

    pub fn song_id(&self) -> &str {
        match self {
            Self::Scrobble { song_id, .. }
            | Self::Keep { song_id, .. }
            | Self::Star { song_id, .. }
            | Self::Rate { song_id, .. }
            | Self::Drop { song_id, .. } => song_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct OutboxRow {
    pub seq: i64,
    pub idempotency_key: String,
    pub kind: String,
    pub song_id: String,
    pub payload_json: String,
    pub created_at: i64,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub next_retry_at: i64,
    #[serde(default)]
    pub dead_letter: bool,
}

/// A Keep that the server would not take. The song is what it was before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedDecision {
    pub song_id: String,
    pub discovery_track_id: Option<String>,
    pub title: String,
    pub artist: String,
    /// It waits in Discovery again.
    pub waits_again: bool,
}

/// What a dropped song was called, beside the change in its `payload_json`: the library forgets
/// the song at once. Changes of an earlier version do not have it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct DroppedSong {
    pub title: String,
    pub artist: String,
}

impl OutboxRow {
    pub fn dropped_song(&self) -> Option<DroppedSong> {
        serde_json::from_str(&self.payload_json).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DrainReport {
    pub replayed: usize,
    pub failed: usize,
    pub remaining: usize,
    /// Unix seconds at which the first blocked song may resume, excluding dead letters.
    #[serde(default)]
    pub next_retry_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OutboxSummary {
    pub pending_count: usize,
    pub dead_letter_count: usize,
    pub oldest_pending_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRecord {
    pub target: PinTarget,
    pub pinned_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LibraryStats {
    pub artist_count: u64,
    pub album_count: u64,
    pub track_count: u64,
    pub playlist_count: u64,
    pub starred_track_count: u64,
    pub pending_discovery_count: u64,
    /// Whether the whole library was read from the server once. Until then no songs means nothing.
    pub read_whole: bool,
    /// `None` until the server has said it.
    pub navidrome: Option<NavidromeLink>,
}

/// What the server said about the listener's Navidrome when it was last asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavidromeLink {
    Linked,
    NotLinked,
    /// The server has no Navidrome at all.
    NotSetUp,
}

impl NavidromeLink {
    pub(crate) fn of(boot: &ClientBootstrapDto) -> Self {
        match &boot.navidrome {
            Some(_) => Self::Linked,
            None if boot.capabilities.navidrome_missing => Self::NotSetUp,
            None => Self::NotLinked,
        }
    }
}

/// Sort key for paginated local library track listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackSort {
    #[default]
    Title,
    Artist,
    Album,
    RecentlyAdded,
    PlayCount,
    Rating,
    Year,
    Duration,
}

/// Query parameters for paginated, sorted, and filtered local library track listings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackListQuery {
    pub query: Option<String>,
    pub sort: TrackSort,
    pub ascending: bool,
    pub offline_only: bool,
    pub starred_only: bool,
    pub limit: u32,
    pub offset: u32,
}

impl Default for TrackListQuery {
    fn default() -> Self {
        Self {
            query: None,
            sort: TrackSort::Title,
            ascending: true,
            offline_only: false,
            starred_only: false,
            limit: 100,
            offset: 0,
        }
    }
}

/// One page of local library tracks paired with the exact total matching count.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackPage {
    pub tracks: Vec<LocalTrack>,
    pub total_count: u64,
}

// --- Unified Search ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCatalogTrack {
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
    pub key: Option<String>,
    pub disc: Option<u32>,
    pub position: Option<u32>,
    pub release_group_mbid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCatalogAlbum {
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
    pub release_group_mbid: Option<String>,
    pub country: Option<String>,
    pub format: Option<String>,
    pub edition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCatalogArtist {
    pub id: String,
    pub name: String,
    pub disambiguation: Option<String>,
    pub picture_url: Option<String>,
    pub fan_count: Option<u64>,
    pub mbid: Option<String>,
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCatalogResults {
    pub query: String,
    pub provider: String,
    pub fallback_used: bool,
    pub tracks: Vec<RemoteCatalogTrack>,
    pub albums: Vec<RemoteCatalogAlbum>,
    pub artists: Vec<RemoteCatalogArtist>,
    /// Left out above because the library has them.
    pub owned_tracks: usize,
    pub owned_albums: usize,
    pub unanswered: Vec<CatalogSection>,
    /// See `UnifiedCatalogSearch`.
    pub stage: u32,
    pub pending: Vec<CatalogSection>,
}

impl RemoteCatalogResults {
    pub fn rows(&self) -> CatalogRows {
        CatalogRows {
            provider: parse_catalog_provider(Some(&self.provider)).unwrap_or_default(),
            tracks: self.tracks.len(),
            albums: self.albums.len(),
            artists: self.artists.len(),
            owned_tracks: self.owned_tracks,
            owned_albums: self.owned_albums,
            unanswered: self.unanswered.clone(),
            pending: self.pending.clone(),
        }
    }
}

impl Staged for RemoteCatalogResults {
    fn stage(&self) -> u32 {
        self.stage
    }

    fn is_complete(&self) -> bool {
        self.pending.is_empty()
    }

    fn give_up(&mut self) {
        give_up(&mut self.pending, &mut self.unanswered);
    }

    fn keep_rows(&mut self, shown: &Self) {
        use CatalogSection::*;
        let is_open = |kind| self.pending.contains(&kind) || self.unanswered.contains(&kind);
        let tracks = (&mut self.tracks, &mut self.owned_tracks);
        keep_rows(is_open(Tracks), tracks, (&shown.tracks, shown.owned_tracks));
        let albums = (&mut self.albums, &mut self.owned_albums);
        keep_rows(is_open(Albums), albums, (&shown.albums, shown.owned_albums));
        let artists = (&mut self.artists, &mut 0);
        keep_rows(is_open(Artists), artists, (&shown.artists, 0));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAlbumDetail {
    pub album: RemoteCatalogAlbum,
    pub tracks: Vec<RemoteCatalogTrack>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteArtistDetail {
    pub artist: RemoteCatalogArtist,
    pub provider: String,
    pub others: Vec<RemoteCatalogArtist>,
    pub top_tracks: Vec<RemoteCatalogTrack>,
    pub albums: Vec<RemoteCatalogAlbum>,
    /// Whether every album and every single the artist has is among `albums`.
    #[serde(default)]
    pub albums_complete: bool,
    #[serde(default)]
    pub singles_complete: bool,
    /// See `ArtistCatalog`.
    #[serde(default)]
    pub stage: u32,
    #[serde(default)]
    pub pending: Vec<CatalogSection>,
}

impl Staged for RemoteArtistDetail {
    fn stage(&self) -> u32 {
        self.stage
    }

    fn is_complete(&self) -> bool {
        self.pending.is_empty()
    }

    fn give_up(&mut self) {
        self.pending.clear();
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResults {
    pub query: String,
    pub offline_only: bool,
    pub elapsed_ms: u64,
    pub local_tracks: Vec<LocalTrack>,
    pub local_albums: Vec<LocalAlbum>,
    pub local_artists: Vec<LocalArtist>,
    pub remote_tracks: Vec<RemoteCatalogTrack>,
    pub remote_albums: Vec<RemoteCatalogAlbum>,
    pub remote_artists: Vec<RemoteCatalogArtist>,
    pub remote_provider: Option<String>,
    pub remote_fallback_used: bool,
}

// --- Android Auto Bounded Browse & Ignition Resumption ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoBrowseKind {
    Tab,
    Folder,
    Playlist,
    Album,
    Artist,
    Track,
    RadioSeed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoBrowseGroupKind {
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

impl AutoBrowseGroupKind {
    pub const fn default_title(self) -> &'static str {
        match self {
            Self::RightNow => crate::auto_browse::GROUP_RIGHT_NOW,
            Self::DailyMixes => crate::auto_browse::GROUP_DAILY_MIXES,
            Self::Discover => crate::auto_browse::GROUP_DISCOVER,
            Self::ContinueListening => crate::auto_browse::GROUP_CONTINUE_LISTENING,
            Self::QuickStations => crate::auto_browse::GROUP_QUICK_STATIONS,
            Self::Genres => crate::auto_browse::GROUP_GENRES,
            Self::ArtistRadio => crate::auto_browse::GROUP_ARTIST_RADIO,
            Self::Artists => crate::auto_browse::GROUP_ARTISTS,
            Self::Albums => crate::auto_browse::GROUP_ALBUMS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoBrowseNode {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub kind: AutoBrowseKind,
    pub playable: bool,
    pub browsable: bool,
    pub cover_art_id: Option<String>,
    pub cover_art_local_path: Option<String>,
    pub is_offline_ready: bool,
    pub is_pending_discovery: bool,
    #[serde(default)]
    pub group_title: Option<String>,
    #[serde(default)]
    pub group_kind: Option<AutoBrowseGroupKind>,
    #[serde(default)]
    pub sleeve_slug: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceMatchKind {
    Playlist,
    Artist,
    Album,
    Track,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceMatchResult {
    pub kind: VoiceMatchKind,
    pub target_id: String,
    pub label: String,
    pub track_ids: Vec<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedPlaybackSession {
    pub queue_track_ids: Vec<String>,
    pub current_index: usize,
    pub position_ms: u64,
    pub is_playing: bool,
    pub source_label: Option<String>,
    pub updated_at: i64,
    /// Full permutation of raw queue indices, or empty when shuffle is disabled.
    #[serde(default)]
    pub shuffle_order: Vec<u32>,
    /// Raw indices of generated occurrences, including repeated track IDs.
    #[serde(default)]
    pub endless_indices: Vec<u32>,
    /// Raw indices of the songs that were started as New picks.
    #[serde(default)]
    pub pick_indices: Vec<u32>,
    #[serde(
        default,
        deserialize_with = "ActiveDiscoveryPlay::deserialize_optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub active_play: Option<ActiveDiscoveryPlay>,
}

// --- Sync Report ---

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub full_sync: bool,
    pub artists_synced: usize,
    pub albums_synced: usize,
    pub tracks_synced: usize,
    pub playlists_synced: usize,
    pub discovery_tracks_synced: usize,
    pub starred_reconciled: usize,
    pub warnings: Vec<String>,
}

// --- Soulbeet Wire DTOs (compatible with PR 1A / 1B / 1C) ---

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientBootstrapDto {
    pub user_id: String,
    pub username: String,
    pub is_admin: bool,
    pub navidrome: Option<NavidromeCredentials>,
    #[serde(default)]
    pub capabilities: shared::client::ServerCapabilities,
    #[serde(default = "default_promote_threshold")]
    pub promote_threshold: u8,
    /// None from a server that does not say.
    #[serde(default)]
    pub auto_delete_enabled: Option<bool>,
    #[serde(default)]
    pub discovery_enabled: bool,
    #[serde(default)]
    pub scrobble_discovery_previews: Option<bool>,
    #[serde(default)]
    pub scrobble_discovery_generation: Option<i64>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub account_key: Option<String>,
    /// False from a server that does not say.
    #[serde(default)]
    pub clips: bool,
}

fn default_promote_threshold() -> u8 {
    3
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectRepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectQueueItemDto {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectDeviceDto {
    pub device_id: String,
    pub name: String,
    pub platform: DevicePlatform,
    pub is_active: bool,
    pub last_seen_unix: i64,
    #[serde(default)]
    pub snapshot: Option<PlaybackSnapshotDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackSnapshotDto {
    #[serde(default)]
    pub song_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    pub is_playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    #[serde(default)]
    pub queue_song_ids: Vec<String>,
    /// Per-occurrence Endless flags in the same window and order as `queue_song_ids`.
    /// Older senders omit the flags, in which case every entry is treated as manual.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue_endless: Vec<bool>,
    pub queue_index: usize,
    /// 0-based index of `queue_song_ids[0]` in the sender's full queue (`0` when not windowed).
    /// The sender's true active queue index is `queue_window_start + queue_index`.
    #[serde(default)]
    pub queue_window_start: usize,
    pub volume: f32,
    #[serde(default)]
    pub is_pending_discovery: bool,
    /// The favorite and the rating of the current song. Older senders leave them out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(
        default,
        deserialize_with = "ActiveDiscoveryPlay::deserialize_optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub active_play: Option<ActiveDiscoveryPlay>,
    pub updated_at_unix: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat_mode: ConnectRepeatMode,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub queue_tracks: Vec<ConnectQueueItemDto>,
    /// 0-based index of `queue_tracks[0]` in the sender's full queue.
    #[serde(default)]
    pub queue_tracks_offset: usize,
    #[serde(default)]
    pub endless: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// The answer of this device to the music that was last sent to it. Older versions leave it out.
    #[serde(
        default,
        deserialize_with = "MoveReceipt::deserialize_optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub receipt: Option<MoveReceipt>,
    /// The music that is left on this device plays or waits on another one now. Only the server
    /// writes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved_away: bool,
}

impl PlaybackSnapshotDto {
    /// Returns the sender's true 0-based active index in its full queue.
    pub fn true_queue_index(&self) -> usize {
        self.queue_window_start.saturating_add(self.queue_index)
    }

    /// Returns the 0-based row inside `queue_tracks` corresponding to the active track,
    /// or `None` if the active track falls outside the `queue_tracks` window.
    pub fn active_queue_track_row(&self) -> Option<usize> {
        self.true_queue_index()
            .checked_sub(self.queue_tracks_offset)
            .filter(|&row| row < self.queue_tracks.len())
    }

    /// Maps a 0-based row inside `queue_tracks` to the sender's true 0-based queue index
    /// for remote queue commands (`JumpToQueueIndex`, `RemoveFromQueue`).
    pub fn remote_index_for_track_row(&self, row: usize) -> usize {
        self.queue_tracks_offset.saturating_add(row)
    }

    /// Returns `updated_at_ms` when populated (`> 0`), falling back to `updated_at_unix * 1000`.
    pub fn effective_updated_at_ms(&self) -> i64 {
        if self.updated_at_ms > 0 {
            self.updated_at_ms
        } else {
            self.updated_at_unix.saturating_mul(1000)
        }
    }

    /// Interpolates the current playback position at `now_ms` (Unix epoch milliseconds).
    pub fn interpolated_position_ms(&self, now_ms: i64) -> u64 {
        if !self.is_playing {
            return self.position_ms;
        }
        let elapsed_ms = now_ms
            .saturating_sub(self.effective_updated_at_ms())
            .max(0) as u64;
        let interpolated = self.position_ms.saturating_add(elapsed_ms);
        if self.duration_ms > 0 {
            interpolated.min(self.duration_ms)
        } else {
            interpolated
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectCommandDto {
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
        start_index: usize,
        start_position_ms: u64,
        autoplay: bool,
    },
    TransferPlayback {
        from_device_id: String,
        snapshot: PlaybackSnapshotDto,
        /// The device answers with it in its next `PlaybackSnapshotDto::receipt`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        move_id: Option<String>,
    },
    SetMute {
        muted: bool,
    },
    SetShuffle {
        enabled: bool,
    },
    SetRepeat {
        mode: ConnectRepeatMode,
    },
    JumpToQueueIndex {
        index: usize,
    },
    EnqueueNext {
        song_ids: Vec<String>,
        /// How many copies of each song this device was just told to remove. They return to their
        /// places. An older sender leaves it out, an older receiver plays the songs next.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        taken_out: Option<usize>,
    },
    EnqueueLast {
        song_ids: Vec<String>,
    },
    RemoveFromQueue {
        index: usize,
        /// The song in that row. An older sender leaves it out, an older receiver ignores it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        song_id: Option<String>,
    },
    SetEndless {
        enabled: bool,
    },
    ReplaceUpcoming {
        song_ids: Vec<String>,
    },
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectClientMessageDto {
    Register {
        device_id: String,
        name: String,
        platform: DevicePlatform,
    },
    Heartbeat,
    UpdateState {
        snapshot: PlaybackSnapshotDto,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        member_volume: Option<bool>,
    },
    SendCommand {
        target_device_id: String,
        command: ConnectCommandDto,
    },
    ClaimActive,
    RenameDevice {
        name: String,
    },
    TransferTo {
        target_device_id: String,
        snapshot: PlaybackSnapshotDto,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        move_id: Option<String>,
    },
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectServerEventDto {
    MemberCommand {
        command: shared::member_remote::MemberCommand,
        #[serde(skip)]
        delivery: Option<crate::connect::MemberDelivery>,
    },
    DeviceList {
        devices: Vec<ConnectDeviceDto>,
        active_device_id: Option<String>,
    },
    Command {
        from_device_id: String,
        command: ConnectCommandDto,
    },
    PlaybackUpdated {
        device_id: String,
        snapshot: PlaybackSnapshotDto,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_source_debug_redacts_url_and_stream_header_values() {
        let source = PlaybackSource::RemoteStream {
            url: "https://music.example.com/api/navidrome-proxy/rest/stream?id=1&t=secret-token&s=secret-salt".into(),
            format: "flac".into(),
            bit_rate: Some(900),
            headers: vec![("cookie".into(), "auth_token=secret-session".into())],
        };

        for rendered in [
            format!("{source:?}"),
            format!("{:?}", crate::ffi::FfiPlaybackSource::from(source.clone())),
        ] {
            assert!(rendered.contains("cookie"), "{rendered}");
            assert!(rendered.contains("[REDACTED]"), "{rendered}");
            assert!(!rendered.contains("secret-session"), "{rendered}");
            assert!(!rendered.contains("secret-token"), "{rendered}");
            assert!(!rendered.contains("secret-salt"), "{rendered}");
        }
        assert!(serde_json::to_string(&source)
            .unwrap()
            .contains("auth_token=secret-session"));
    }

    #[test]
    fn resolves_relative_proxy_base_url_against_soulbeet_server_url() {
        assert_eq!(
            resolve_navidrome_base_url("/api/navidrome-proxy", Some("https://soulbeet.example.com")),
            "https://soulbeet.example.com/api/navidrome-proxy"
        );
        assert_eq!(
            resolve_navidrome_base_url(
                "/api/navidrome-proxy/",
                Some("https://soulbeet.example.com/")
            ),
            "https://soulbeet.example.com/api/navidrome-proxy"
        );
        assert_eq!(
            resolve_navidrome_base_url(
                "/api/navidrome-proxy",
                Some("http://192.168.1.50:9765/")
            ),
            "http://192.168.1.50:9765/api/navidrome-proxy"
        );
        // Preserves non-root subpath on reverse-proxied Soulbeet server URLs.
        assert_eq!(
            resolve_navidrome_base_url(
                "/api/navidrome-proxy",
                Some("https://example.com/soulbeet")
            ),
            "https://example.com/soulbeet/api/navidrome-proxy"
        );
        assert_eq!(
            resolve_navidrome_base_url(
                "/api/navidrome-proxy",
                Some("https://example.com/soulbeet/?foo=bar#frag")
            ),
            "https://example.com/soulbeet/api/navidrome-proxy"
        );
    }

    #[test]
    fn preserves_absolute_and_non_relative_navidrome_urls() {
        assert_eq!(
            resolve_navidrome_base_url(
                "https://navidrome.example.com/",
                Some("https://soulbeet.example.com")
            ),
            "https://navidrome.example.com"
        );
        assert_eq!(
            resolve_navidrome_base_url(
                "//evil.example.com/api",
                Some("https://soulbeet.example.com")
            ),
            "//evil.example.com/api"
        );
        assert_eq!(
            resolve_navidrome_base_url("/api/navidrome-proxy", None),
            "/api/navidrome-proxy"
        );
    }

    #[test]
    fn a_remove_command_keeps_the_name_of_its_song_on_the_way_to_the_apps() {
        for json in [
            r#"{"type":"remove_from_queue","index":3,"song_id":"a"}"#,
            r#"{"type":"remove_from_queue","index":3}"#,
        ] {
            let command: ConnectCommandDto = serde_json::from_str(json).unwrap();
            let app = crate::ffi::FfiConnectCommand::from(command.clone());
            let back = ConnectCommandDto::try_from(app).unwrap();
            assert_eq!(serde_json::to_string(&back).unwrap(), json);
            let shared: shared::client::ConnectCommand = serde_json::from_str(json).unwrap();
            assert_eq!(serde_json::to_string(&shared).unwrap(), serde_json::to_string(&command).unwrap());
        }
    }

    #[test]
    fn connect_2_dtos_wire_compatible_with_shared() {
        let dto_snap = PlaybackSnapshotDto {
            song_id: Some("s1".into()),
            title: Some("Track".into()),
            artist: Some("Artist".into()),
            album: Some("Album".into()),
            cover_art_id: Some("cov-1".into()),
            is_playing: true,
            position_ms: 12_000,
            duration_ms: 200_000,
            queue_song_ids: vec!["s1".into(), "s2".into()],
            queue_endless: vec![false, true],
            queue_index: 0,
            queue_window_start: 100,
            volume: 0.75,
            is_pending_discovery: false,
            starred: Some(true),
            rating: Some(4),
            active_play: Some(ActiveDiscoveryPlay {
                play_id: "play-1".into(),
                song_id: "s1".into(),
                discovery_track_id: Some("mix-1".into()),
                started_at_ms: 1_700_000_000_000,
                expected_server: "https://music.example".into(),
                expected_user_id: "listener".into(),
                generation: Some(2),
                is_preview: Some(true),
                listened_ms: 8_000,
                submitted: false,
            }),
            updated_at_unix: 1_700_000_000,
            updated_at_ms: 1_700_000_000_250,
            shuffle: true,
            repeat_mode: ConnectRepeatMode::All,
            muted: true,
            queue_tracks: vec![ConnectQueueItemDto {
                song_id: "s1".into(),
                title: "Track".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                cover_art_id: Some("cov-1".into()),
                duration_ms: 200_000,
                suffix: Some("flac".into()),
                content_type: Some("audio/flac".into()),
            }],
            queue_tracks_offset: 100,
            endless: true,
            suffix: Some("flac".into()),
            content_type: Some("audio/flac".into()),
            receipt: Some(MoveReceipt { move_id: "m0".into(), settled: true }),
            moved_away: true,
        };
        assert_eq!(dto_snap.true_queue_index(), 100);
        assert_eq!(dto_snap.active_queue_track_row(), Some(0));
        assert_eq!(dto_snap.remote_index_for_track_row(0), 100);

        let msg = ConnectClientMessageDto::TransferTo {
            target_device_id: "phone-1".into(),
            snapshot: dto_snap.clone(),
            move_id: Some("m1".into()),
        };
        let wire = serde_json::to_string(&msg).unwrap();
        let parsed: shared::client::ConnectClientMessage = serde_json::from_str(&wire).unwrap();
        assert!(matches!(
            parsed,
            shared::client::ConnectClientMessage::TransferTo { target_device_id, snapshot, move_id }
                if target_device_id == "phone-1"
                    && move_id.as_deref() == Some("m1")
                    && snapshot.receipt == dto_snap.receipt
                    && snapshot.active_play == dto_snap.active_play
                    && snapshot.queue_endless == [false, true]
                    && snapshot.shuffle
                    && snapshot.muted
                    && snapshot.endless
                    && snapshot.repeat_mode == shared::client::ConnectRepeatMode::All
                    && snapshot.queue_tracks.len() == 1
                    && snapshot.queue_window_start == 100
                    && snapshot.queue_tracks_offset == 100
                    && snapshot.true_queue_index() == 100
                    && snapshot.active_queue_track_row() == Some(0)
                    && snapshot.starred == Some(true)
                    && snapshot.rating == Some(4)
        ));

        let rename_wire = serde_json::to_string(&ConnectClientMessageDto::RenameDevice {
            name: "Studio".into(),
        })
        .unwrap();
        let parsed_rename: shared::client::ConnectClientMessage =
            serde_json::from_str(&rename_wire).unwrap();
        assert_eq!(
            parsed_rename,
            shared::client::ConnectClientMessage::RenameDevice {
                name: "Studio".into()
            }
        );

        for cmd in [
            ConnectCommandDto::SetMute { muted: true },
            ConnectCommandDto::SetShuffle { enabled: true },
            ConnectCommandDto::SetRepeat {
                mode: ConnectRepeatMode::One,
            },
            ConnectCommandDto::JumpToQueueIndex { index: 2 },
            ConnectCommandDto::EnqueueNext {
                song_ids: vec!["a".into()],
                taken_out: Some(2),
            },
            ConnectCommandDto::EnqueueLast {
                song_ids: vec!["b".into()],
            },
            ConnectCommandDto::RemoveFromQueue { index: 1, song_id: None },
            ConnectCommandDto::SetEndless { enabled: true },
            ConnectCommandDto::ReplaceUpcoming {
                song_ids: vec!["c".into(), "d".into()],
            },
        ] {
            let json = serde_json::to_string(&cmd).unwrap();
            let _: shared::client::ConnectCommand = serde_json::from_str(&json).unwrap();
        }
    }
}
