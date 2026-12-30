use serde::{Deserialize, Serialize};

use crate::device_move::{is_heard, MoveReceipt};
use crate::navidrome::DeletionReason;

/// Initial session payload returned by `GET /api/client/bootstrap` for Web, Desktop, and Android
/// clients. Carries authenticated OpenSubsonic token coordinates (never the plaintext password),
/// user curation settings, active discovery context, and server capabilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientBootstrap {
    pub user_id: String,
    pub username: String,
    pub is_admin: bool,
    pub navidrome: Option<NavidromeSessionInfo>,
    pub capabilities: ServerCapabilities,
    pub promote_threshold: u8,
    pub auto_delete_enabled: bool,
    pub discovery_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrobble_discovery_previews: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrobble_discovery_generation: Option<i64>,
    #[serde(default)]
    pub active_culture_profile: Option<CultureProfileSummary>,
    #[serde(default)]
    pub active_seasonal_packs: Vec<SeasonalPackSummary>,
    #[serde(default)]
    pub locale: Option<String>,
    /// Names this user of this server, the same at every address. It can only be compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_key: Option<String>,
    /// Songs outside the library can have a clip, see `POST /api/clips`.
    #[serde(default)]
    pub clips: bool,
}

/// One qualifying preview listen. Keep the payload unchanged through handoffs and retries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryPlayRequest {
    pub play_id: String,
    pub song_id: String,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
    pub started_at_ms: i64,
    pub generation: i64,
    pub expected_user_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryPlayOutcome {
    Forwarded,
    Duplicate,
    Revoked,
    Unavailable,
    Conflict,
    /// Delivery could have succeeded. Never send this occurrence again.
    Uncertain,
    /// Temporary failure before dispatch. Retry with the same play ID.
    Retry,
}

/// Scoped Navidrome OpenSubsonic connection parameters for direct media streaming, cover art,
/// offline caching, and delta sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavidromeSessionInfo {
    pub base_url: String,
    pub username: String,
    pub subsonic_salt: String,
    pub subsonic_token: String,
    pub api_version: String,
    pub client_name: String,
    #[serde(default)]
    pub server_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ServerCapabilities {
    pub acquire_and_play: bool,
    pub connect_ws: bool,
    pub lyrics_fetch: bool,
    pub discovery: bool,
    pub multi_listener_guard: bool,
    #[serde(default)]
    pub sonic_analysis: bool,
    /// The server has no Navidrome at all. Older servers do not say.
    #[serde(default)]
    pub navidrome_missing: bool,
    /// The server keeps catalog covers, at `catalog_cover::catalog_cover_path`.
    #[serde(default)]
    pub catalog_covers: bool,
}

/// Lightweight summary of a user's inferred/configured cultural listening profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CultureProfileSummary {
    pub home_country: String,
    pub primary_languages: Vec<String>,
    pub local_culture_ratio: f32,
    #[serde(default)]
    pub weather_city: Option<String>,
}

/// Lightweight summary of an active seasonal discovery pack for client bootstrap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeasonalPackSummary {
    pub slug: String,
    pub title: String,
    pub subtitle: String,
    pub track_count: u32,
    pub local_ratio: f32,
}

/// Structured or plain-text lyrics for a track returned to clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackLyrics {
    #[serde(default)]
    pub display_artist: Option<String>,
    #[serde(default)]
    pub display_title: Option<String>,
    #[serde(default)]
    pub lang: String,
    pub synced: bool,
    #[serde(default)]
    pub offset_ms: Option<i64>,
    pub lines: Vec<TrackLyricLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackLyricLine {
    /// Timestamp in milliseconds from start of track when synced.
    #[serde(default)]
    pub start_ms: Option<i64>,
    pub text: String,
    /// When each word is sung, if known. Their texts, spaces included, make up `text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<TrackLyricWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackLyricWord {
    /// Timestamp in milliseconds from start of track.
    pub start_ms: i64,
    /// When it ends, if that is known and not simply the start of the next word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<i64>,
    pub text: String,
}

// --- Unified Curation ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepTrackRequest {
    pub song_id: String,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
    #[serde(default)]
    pub target_folder_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StarTrackRequest {
    pub song_id: String,
    pub starred: bool,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateTrackRequest {
    pub song_id: String,
    /// Rating from 0 (clear) to 5.
    pub rating: u8,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
    /// For a rating that waited: what the listener saw. Any other rating the song has is newer and
    /// stays. `None` replaces whatever is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropTrackRequest {
    pub song_id: String,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
    /// For permanent library tracks where the caller is the sole owner, must be `true` to
    /// actually unlink the file from disk; `false` returns the guard preview without deleting.
    #[serde(default)]
    pub confirm_delete: bool,
    #[serde(default)]
    pub reason: Option<DeletionReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurationAction {
    /// Pending discovery track promoted to permanent library, or library track affirmed.
    Kept,
    /// Track starred (and promoted if it was pending discovery).
    Starred,
    /// Track unstarred.
    Unstarred,
    /// Track rating updated (and promoted if >= threshold on pending discovery).
    Rated,
    /// Nothing changed: the song has a newer rating than the one that waited. Only for a request
    /// with `replaces`.
    NewerRatingKept,
    /// Pending discovery track removed from staging and recorded as rejected.
    DroppedDiscovery,
    /// Permanent library track deleted from disk (sole owner confirmed).
    DeletedFromLibrary,
    /// Permanent library track protected by another listener: file kept, unstarred & 1★ for caller.
    ProtectedAndUnstarred,
    /// Guard preview returned without mutating disk (awaiting confirmation).
    ConfirmationRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurationResult {
    pub song_id: String,
    pub action: CurationAction,
    pub promoted_discovery: bool,
    #[serde(default)]
    pub starred: Option<bool>,
    #[serde(default)]
    pub rating: Option<u8>,
    pub deleted_from_disk: bool,
    /// Hook flag indicating a background archival FLAC upgrade was queued on Keep/Star.
    pub archival_upgrade_queued: bool,
    #[serde(default)]
    pub guard_preview: Option<DeleteGuardPreview>,
    pub message: String,
}

/// Pre-delete and Track Inspector summary of Soulbeet's Multi-Listener Delete Guard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteGuardPreview {
    pub song_id: String,
    pub is_pending_discovery: bool,
    #[serde(default)]
    pub discovery_track_id: Option<String>,
    pub can_delete: bool,
    pub sole_owner: bool,
    #[serde(default)]
    pub other_listeners: Vec<ListenerProtection>,
    #[serde(default)]
    pub own_playlists: Vec<String>,
    #[serde(default)]
    pub block_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenerProtection {
    pub kind: ListenerProtectionKind,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListenerProtectionKind {
    OtherListenerMark,
    OtherListenerPlaylist,
    UnreadableListener,
    OutsideLibrary,
    PathUnresolved,
    InUse,
    Other,
}

/// Per-track breakdown entry returned inside [`AlbumDeleteGuardPreview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumTrackGuardSummary {
    pub song_id: String,
    pub title: String,
    pub can_delete: bool,
    pub is_pending_discovery: bool,
    pub protected_by_other_listener: bool,
    #[serde(default)]
    pub block_reason: Option<String>,
}

/// Pre-delete summary of Soulbeet's Multi-Listener Delete Guard across every track of an album.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumDeleteGuardPreview {
    pub album_id: String,
    pub album_name: String,
    pub artist: String,
    pub total_tracks: u32,
    pub deletable_tracks: u32,
    pub pending_discovery_tracks: u32,
    pub protected_tracks: u32,
    pub hard_blocked_tracks: u32,
    /// Total byte size on disk of permanent library tracks that will be unlinked.
    #[serde(default)]
    pub deletable_bytes: u64,
    #[serde(default)]
    pub other_listeners: Vec<ListenerProtection>,
    #[serde(default)]
    pub own_playlists: Vec<String>,
    /// Deduplicated hard-block messages for tracks that can neither be deleted nor protected.
    #[serde(default)]
    pub block_reasons: Vec<String>,
    #[serde(default)]
    pub tracks: Vec<AlbumTrackGuardSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropAlbumRequest {
    pub album_id: String,
    /// Must be `true` to mutate disk/annotations; prevents accidental unconfirmed deletion.
    #[serde(default)]
    pub confirm_delete: bool,
    /// When `true`, never unlinks any files from disk; only unstars and rates 1★ for the caller
    /// to hide a shared album from personal mixes (prevents TOCTOU deletion on `ProtectAll`).
    #[serde(default)]
    pub protect_only: bool,
    #[serde(default)]
    pub reason: Option<DeletionReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumCurationResult {
    pub album_id: String,
    pub album_name: String,
    pub deleted_tracks: u32,
    pub dropped_discovery_tracks: u32,
    pub protected_tracks: u32,
    pub blocked_tracks: u32,
    #[serde(default)]
    pub deleted_song_ids: Vec<String>,
    #[serde(default)]
    pub protected_song_ids: Vec<String>,
    #[serde(default)]
    pub blocked_song_ids: Vec<String>,
    pub message: String,
}

// --- Multi-Device Connect ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevicePlatform {
    Web,
    Desktop,
    Android,
    AndroidAuto,
}

impl DevicePlatform {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "desktop" => Self::Desktop,
            "android" => Self::Android,
            "android_auto" | "android-auto" | "auto" => Self::AndroidAuto,
            _ => Self::Web,
        }
    }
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
pub struct ConnectQueueItem {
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
pub struct ConnectDevice {
    pub device_id: String,
    pub name: String,
    pub platform: DevicePlatform,
    pub is_active: bool,
    pub last_seen_unix: i64,
    #[serde(default)]
    pub snapshot: Option<PlaybackSnapshot>,
}

/// One playback occurrence, independent of the current queue position or Keep status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveDiscoveryPlay {
    pub play_id: String,
    pub song_id: String,
    pub discovery_track_id: Option<String>,
    pub started_at_ms: i64,
    pub expected_server: String,
    pub expected_user_id: String,
    /// Absent when preview history was unavailable or disabled at playback start.
    pub generation: Option<i64>,
    /// Absent while the original song's Discovery status is unresolved.
    pub is_preview: Option<bool>,
    pub listened_ms: u64,
    pub submitted: bool,
}

impl ActiveDiscoveryPlay {
    /// Ignore an unreadable checkpoint without discarding the queue or position.
    pub fn deserialize_optional<'de, D>(deserializer: D) -> Result<Option<Self>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).ok())
    }

    pub fn matches_song(&self, song_id: Option<&str>) -> bool {
        song_id == Some(self.song_id.as_str())
            && !self.song_id.trim().is_empty()
            && !self.play_id.trim().is_empty()
            && self.started_at_ms > 0
            && self.listened_ms <= i64::MAX as u64
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaybackSnapshot {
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
    pub queue_tracks: Vec<ConnectQueueItem>,
    /// 0-based index of `queue_tracks[0]` in the sender's full queue.
    #[serde(default)]
    pub queue_tracks_offset: usize,
    #[serde(default)]
    pub endless: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// The answer of this device to the music that was last sent to it. The server writes one that
    /// is not settled while it only believes that the music is there. Older versions leave it out.
    #[serde(
        default,
        deserialize_with = "MoveReceipt::deserialize_optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub receipt: Option<MoveReceipt>,
    /// The music that is left on this device plays or waits on another one now. Only the server
    /// writes it. Older versions leave it out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved_away: bool,
}

impl PlaybackSnapshot {
    /// It plays, and not only because somebody sent music there.
    pub fn is_heard(&self) -> bool {
        is_heard(self.is_playing, self.receipt.as_ref())
    }

    /// Music was sent there and the device has not said yet that it has it.
    pub fn is_unanswered(&self) -> bool {
        self.receipt.as_ref().is_some_and(|receipt| !receipt.settled)
    }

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

    /// Where music that arrives with this state starts. Whoever moves it with an id has paused
    /// first, so the place is exact. An older source plays on until the message is through.
    pub fn starts_at_ms(&self, move_id: Option<&str>, now_ms: i64) -> u64 {
        let is_exact = move_id.is_some() || self.effective_updated_at_ms() <= 0;
        let place = if is_exact { self.position_ms } else { self.interpolated_position_ms(now_ms) };
        if self.duration_ms > 0 {
            place.min(self.duration_ms)
        } else {
            place
        }
    }

    /// Interpolates the current playback position at `now_ms` (Unix epoch milliseconds).
    /// A playing device advances only from a known timestamp, up to the end of the song.
    pub fn interpolated_position_ms(&self, now_ms: i64) -> u64 {
        if !self.is_playing {
            return self.position_ms;
        }
        let reported = self.effective_updated_at_ms();
        let elapsed_ms = if reported > 0 {
            now_ms.saturating_sub(reported).max(0) as u64
        } else {
            0
        };
        let interpolated = self.position_ms.saturating_add(elapsed_ms);
        if self.duration_ms > 0 {
            interpolated.min(self.duration_ms)
        } else {
            interpolated
        }
    }

    /// Whether somebody chose other music or other songs on this device since `before`. A song that
    /// was over and the songs of Endless change the report as well, but nobody chose them.
    pub fn chosen_since(&self, before: &Self) -> bool {
        self.queue_changed_since(before)
            || (self.song_id != before.song_id && !self.song_was_over(before))
    }

    fn song_was_over(&self, before: &Self) -> bool {
        /// Lengths are rounded, and a report takes its time.
        const EARLY_MS: u64 = 5_000;
        let heard = before.interpolated_position_ms(self.effective_updated_at_ms());
        before.song_id.is_some()
            && (before.duration_ms == 0
                || (before.is_playing && heard.saturating_add(EARLY_MS) >= before.duration_ms))
    }

    fn queue_changed_since(&self, before: &Self) -> bool {
        if self.shuffle || before.shuffle {
            // Shuffle may order the songs anew, so only the songs themselves are compared.
            let songs = |report: &Self| {
                let mut songs: Vec<String> = (0..report.queue_song_ids.len())
                    .filter(|row| !report.is_endless(*row))
                    .map(|row| report.queue_song_ids[row].clone())
                    .collect();
                songs.sort_unstable();
                songs
            };
            return self.has_whole_queue() && before.has_whole_queue() && songs(self) != songs(before);
        }
        let end = |report: &Self| report.queue_window_start + report.queue_song_ids.len();
        let first = self.queue_window_start.max(before.queue_window_start);
        (first..end(self).max(end(before))).any(|place| {
            match (self.queue_place(place), before.queue_place(place)) {
                (Some((now, _)), Some((then, _))) if now == then => false,
                (Some((_, endless_now)), Some((_, endless_then))) => !(endless_now && endless_then),
                (Some((_, endless)), None) => !endless && before.has_whole_queue(),
                (None, Some((_, endless))) => !endless && self.has_whole_queue(),
                (None, None) => false,
            }
        })
    }

    /// The song at a place of the full queue, and whether Endless put it there.
    fn queue_place(&self, place: usize) -> Option<(&str, bool)> {
        let row = place.checked_sub(self.queue_window_start)?;
        let song = self.queue_song_ids.get(row)?;
        Some((song, self.is_endless(row)))
    }

    /// An older app does not tell which songs are from Endless, so with Endless on any may be.
    fn is_endless(&self, row: usize) -> bool {
        self.queue_endless.get(row).copied().unwrap_or(self.endless)
    }

    /// A report holds no more than 500 songs around the current one.
    fn has_whole_queue(&self) -> bool {
        self.queue_song_ids.len() < 500
    }
}

/// Notices music that somebody starts on the device under control itself.
#[derive(Debug, Clone, Default)]
pub struct DeviceMusic {
    last: Option<(String, Option<PlaybackSnapshot>)>,
    answer_due_ms: i64,
}

impl DeviceMusic {
    /// The listener chose something from here. The next change the device reports is its answer.
    pub fn chosen_from_here(&mut self, now_ms: i64) {
        self.answer_due_ms = now_ms.saturating_add(15_000);
    }

    /// Takes a report and says whether somebody else chose what the device plays now.
    pub fn report(
        &mut self,
        device_id: &str,
        report: Option<&PlaybackSnapshot>,
        now_ms: i64,
    ) -> bool {
        let last = self.last.replace((device_id.to_string(), report.cloned()));
        let (Some((last_id, before)), Some(now)) = (last, report) else {
            return false;
        };
        if last_id != device_id {
            return false;
        }
        let (chosen, changed) = match before {
            Some(before) => {
                let chosen = now.chosen_since(&before);
                let changed = now.song_id != before.song_id || now.is_playing != before.is_playing;
                (chosen, chosen || changed)
            }
            None => (now.song_id.is_some(), now.song_id.is_some()),
        };
        let answers = now_ms < self.answer_due_ms;
        if answers && changed {
            // The song and the queue may come in two reports.
            self.answer_due_ms = self.answer_due_ms.min(now_ms.saturating_add(1_000));
        }
        chosen && !answers
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectCommand {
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
        snapshot: PlaybackSnapshot,
        /// The device answers with it in its next `PlaybackSnapshot::receipt`.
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

/// The row a `RemoveFromQueue` means in the queue as it is now: `index` if the named song stands
/// there, else the nearest copy of it, else none. Without a name only `index` counts.
pub fn queue_row_to_remove(
    queue: &[impl AsRef<str>],
    index: usize,
    song_id: Option<&str>,
) -> Option<usize> {
    match song_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => (0..queue.len())
            .filter(|&row| queue[row].as_ref() == id)
            .min_by_key(|row| row.abs_diff(index)),
        None => (index < queue.len()).then_some(index),
    }
}

/// Messages sent from a client device over `WS /api/ws/connect`.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectClientMessage {
    Register {
        device_id: String,
        name: String,
        platform: DevicePlatform,
    },
    Heartbeat,
    UpdateState {
        snapshot: PlaybackSnapshot,
        /// Absent for older players and while local playback cannot be shared.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        member_volume: Option<bool>,
    },
    SendCommand {
        target_device_id: String,
        command: ConnectCommand,
    },
    ClaimActive,
    RenameDevice {
        name: String,
    },
    TransferTo {
        target_device_id: String,
        snapshot: PlaybackSnapshot,
        /// Names this move, so that the answer to it can be told from an older one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        move_id: Option<String>,
    },
}

/// Events sent from the server to a client device over `WS /api/ws/connect`.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectServerEvent {
    MemberCommand {
        command: crate::member_remote::MemberCommand,
    },
    DeviceList {
        devices: Vec<ConnectDevice>,
        active_device_id: Option<String>,
    },
    Command {
        from_device_id: String,
        command: ConnectCommand,
    },
    PlaybackUpdated {
        device_id: String,
        snapshot: PlaybackSnapshot,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_bootstrap_is_not_preview_consent() {
        let old = serde_json::json!({
            "user_id": "one", "username": "listener", "is_admin": false,
            "navidrome": null, "capabilities": ServerCapabilities::default(),
            "promote_threshold": 3, "auto_delete_enabled": false, "discovery_enabled": true
        });
        let session: ClientBootstrap = serde_json::from_value(old).unwrap();
        assert_eq!(session.scrobble_discovery_previews, None);
        assert_eq!(session.scrobble_discovery_generation, None);
        assert_eq!(session.account_key, None);
        assert!(!session.clips);
    }

    fn base_snapshot(is_playing: bool) -> PlaybackSnapshot {
        PlaybackSnapshot {
            song_id: Some("song-1".to_string()),
            title: Some("Track".to_string()),
            artist: Some("Artist".to_string()),
            album: Some("Album".to_string()),
            cover_art_id: Some("cov-1".to_string()),
            is_playing,
            position_ms: 10_000,
            duration_ms: 60_000,
            queue_song_ids: vec!["song-1".to_string()],
            queue_endless: Vec::new(),
            queue_index: 0,
            queue_window_start: 0,
            volume: 0.8,
            is_pending_discovery: false,
            starred: None,
            rating: None,
            active_play: None,
            updated_at_unix: 1_700_000_000,
            updated_at_ms: 1_700_000_000_500,
            shuffle: false,
            repeat_mode: ConnectRepeatMode::Off,
            muted: false,
            queue_tracks: Vec::new(),
            queue_tracks_offset: 0,
            endless: false,
            suffix: None,
            content_type: None,
            receipt: None,
            moved_away: false,
        }
    }

    /// Four songs, the last one from Endless, in the middle of the first, ten seconds later.
    fn before_and_after() -> (PlaybackSnapshot, PlaybackSnapshot) {
        let mut before = base_snapshot(true);
        before.duration_ms = 180_000;
        before.endless = true;
        before.queue_song_ids = ["song-1", "song-2", "song-3", "more-1"].map(String::from).into();
        before.queue_endless = vec![false, false, false, true];
        let mut after = before.clone();
        after.position_ms += 10_000;
        after.updated_at_ms += 10_000;
        (before, after)
    }

    #[test]
    fn music_that_goes_on_by_itself_was_not_chosen_on_the_device() {
        let (before, after) = before_and_after();
        assert!(!after.chosen_since(&before));

        let mut paused = after.clone();
        paused.is_playing = false;
        assert!(!paused.chosen_since(&before));

        // The first song had 170 seconds to go.
        let mut next = after.clone();
        next.song_id = Some("song-2".into());
        next.queue_index = 1;
        next.position_ms = 0;
        next.is_playing = false;
        next.updated_at_ms = before.updated_at_ms + 170_000;
        assert!(!next.chosen_since(&before));
        // Endless takes its songs back and adds others.
        next.queue_song_ids = ["song-1", "song-2", "song-3", "more-2", "more-3"].map(String::from).into();
        next.queue_endless = vec![false, false, false, true, true];
        assert!(!next.chosen_since(&before));
        // An older app does not tell which songs are from Endless.
        next.queue_endless.clear();
        assert!(!next.chosen_since(&before));

        let mut shuffled = after.clone();
        shuffled.shuffle = true;
        shuffled.queue_song_ids = ["song-1", "song-3", "song-2", "more-1"].map(String::from).into();
        assert!(!shuffled.chosen_since(&before));
    }

    #[test]
    fn a_long_queue_is_reported_in_parts_that_move_with_the_song() {
        let part = |start: usize, song: usize| {
            let (mut report, _) = before_and_after();
            report.queue_song_ids = (start..start + 500).map(|n| format!("song-{n}")).collect();
            report.queue_endless = vec![false; 500];
            report.queue_window_start = start;
            report.queue_index = song - start;
            report.song_id = Some(format!("song-{song}"));
            report
        };
        let before = part(50, 300);
        let mut after = part(51, 301);
        after.updated_at_ms = before.updated_at_ms + 170_000;
        assert!(!after.chosen_since(&before));
        after.queue_song_ids.insert(251, "added".into());
        after.queue_song_ids.truncate(500);
        assert!(after.chosen_since(&before));
    }

    #[test]
    fn music_somebody_starts_on_the_device_was_chosen() {
        let (before, after) = before_and_after();
        let chosen = |change: fn(&mut PlaybackSnapshot)| {
            let mut after = after.clone();
            change(&mut after);
            after.chosen_since(&before)
        };
        assert!(chosen(|now| now.song_id = Some("song-2".into())), "Next in the middle of a song");
        assert!(chosen(|now| {
            now.song_id = Some("other-1".into());
            now.queue_song_ids = vec!["other-1".into(), "other-2".into()];
            now.queue_endless = vec![false; 2];
        }));
        assert!(chosen(|now| {
            now.queue_song_ids.insert(1, "added".into());
            now.queue_endless.insert(1, false);
        }));
        assert!(chosen(|now| {
            now.queue_song_ids.insert(3, "added".into());
            now.queue_endless.insert(3, false);
        }));
        assert!(chosen(|now| now.queue_song_ids.swap(1, 2)));
        assert!(chosen(|now| {
            now.queue_song_ids.remove(2);
            now.queue_endless.remove(2);
        }));
        assert!(chosen(|now| {
            now.song_id = None;
            now.queue_song_ids.clear();
            now.queue_endless.clear();
        }));

        let mut idle = before.clone();
        idle.is_playing = false;
        idle.song_id = None;
        idle.queue_song_ids.clear();
        idle.queue_endless.clear();
        assert!(after.chosen_since(&idle));
    }

    #[test]
    fn the_answer_to_a_press_from_here_is_not_somebody_else() {
        let (first, _) = before_and_after();
        let playing = |song: &str| {
            let mut report = first.clone();
            report.song_id = Some(song.into());
            report
        };
        let mut music = DeviceMusic::default();
        assert!(!music.report("kitchen", Some(&first), 0));
        assert!(music.report("kitchen", Some(&playing("song-3")), 1_000));

        // Next, pressed here, and what the kitchen makes of it.
        music.chosen_from_here(2_000);
        assert!(!music.report("kitchen", Some(&playing("song-3")), 2_100));
        assert!(!music.report("kitchen", Some(&playing("more-1")), 6_000));
        assert!(!music.report("kitchen", Some(&playing("song-1")), 6_500));
        assert!(music.report("kitchen", Some(&playing("song-2")), 7_500));

        // An answer that never came does not hide others for long.
        music.chosen_from_here(8_000);
        assert!(music.report("kitchen", Some(&playing("song-1")), 23_000));

        // Another device plays something else, which nobody chose just now.
        assert!(!music.report("study", Some(&playing("song-3")), 24_000));
        assert!(!music.report("study", None, 25_000));
        assert!(music.report("study", Some(&playing("song-3")), 26_000));
    }

    #[test]
    fn a_snapshot_with_and_without_the_favorite_of_its_song_can_be_read() {
        let old = serde_json::to_value(base_snapshot(true)).unwrap();
        assert!(old.get("starred").is_none() && old.get("rating").is_none(), "nothing new is sent");
        let read: PlaybackSnapshot = serde_json::from_value(old.clone()).unwrap();
        assert_eq!((read.starred, read.rating), (None, None));

        let mut told = old;
        told["starred"] = false.into();
        told["rating"] = 4.into();
        let read: PlaybackSnapshot = serde_json::from_value(told.clone()).unwrap();
        assert_eq!((read.starred, read.rating), (Some(false), Some(4)));
        assert_eq!(serde_json::to_value(read).unwrap(), told);
    }

    #[test]
    fn interpolated_position_advances_when_playing_and_clamps_to_duration() {
        let snap = base_snapshot(true);
        assert_eq!(snap.effective_updated_at_ms(), 1_700_000_000_500);
        // +5s elapsed
        assert_eq!(snap.interpolated_position_ms(1_700_000_005_500), 15_000);
        // Past duration -> clamped to 60_000
        assert_eq!(snap.interpolated_position_ms(1_700_000_120_500), 60_000);
        // Clock skew in the past -> no negative rewind
        assert_eq!(snap.interpolated_position_ms(1_700_000_000_000), 10_000);
    }

    #[test]
    fn interpolated_position_keeps_the_reported_place_without_a_timestamp() {
        let mut playing = base_snapshot(true);
        playing.updated_at_ms = 0;
        playing.updated_at_unix = 0;
        let now = 1_700_000_050_000;
        assert_eq!(playing.interpolated_position_ms(now), 10_000);
        playing.duration_ms = 0;
        assert_eq!(playing.interpolated_position_ms(now), 10_000);
        playing.updated_at_unix = -1;
        assert_eq!(playing.interpolated_position_ms(now), 10_000);
        playing.duration_ms = 8_000;
        assert_eq!(playing.interpolated_position_ms(now), 8_000);
    }

    #[test]
    fn interpolated_position_holds_when_paused_and_falls_back_to_unix_secs() {
        let mut paused = base_snapshot(false);
        assert_eq!(paused.interpolated_position_ms(1_700_000_050_000), 10_000);

        paused.is_playing = true;
        paused.updated_at_ms = 0;
        paused.duration_ms = 0;
        assert_eq!(paused.effective_updated_at_ms(), 1_700_000_000_000);
        // duration_ms == 0 does not clamp
        assert_eq!(paused.interpolated_position_ms(1_700_000_020_000), 30_000);
    }

    #[test]
    fn playback_snapshot_deserializes_legacy_payload_with_defaults() {
        let legacy_json = r#"{
            "song_id": "s1",
            "title": "Song",
            "artist": "Artist",
            "album": "Album",
            "cover_art_id": null,
            "is_playing": true,
            "position_ms": 5000,
            "duration_ms": 180000,
            "queue_song_ids": ["s1"],
            "queue_index": 0,
            "volume": 0.75,
            "is_pending_discovery": false,
            "updated_at_unix": 1700000000
        }"#;
        let snap: PlaybackSnapshot = serde_json::from_str(legacy_json).unwrap();
        assert!(snap.active_play.is_none());
        let mut malformed = serde_json::to_value(&snap).unwrap();
        assert!(malformed.get("active_play").is_none());
        malformed["active_play"] = serde_json::json!({"song_id": "s1", "listened_ms": -1});
        assert_eq!(
            serde_json::from_value::<PlaybackSnapshot>(malformed).unwrap(),
            snap
        );
        assert_eq!(snap.updated_at_ms, 0);
        assert!(!snap.shuffle);
        assert_eq!(snap.repeat_mode, ConnectRepeatMode::Off);
        assert!(!snap.muted);
        assert!(snap.queue_tracks.is_empty());
        assert!(snap.queue_endless.is_empty());
        assert_eq!(snap.queue_window_start, 0);
        assert_eq!(snap.queue_tracks_offset, 0);
        assert!(!snap.endless);
        assert_eq!(snap.suffix, None);
        assert_eq!(snap.content_type, None);
        assert_eq!(snap.true_queue_index(), 0);
        assert_eq!(snap.effective_updated_at_ms(), 1_700_000_000_000);
    }

    #[test]
    fn playback_snapshot_window_helpers_resolve_true_indices_and_rows() {
        let mut snap = base_snapshot(true);
        snap.queue_song_ids = (100..600).map(|i| format!("s{i}")).collect();
        snap.queue_window_start = 100;
        snap.queue_index = 450; // track 550
        snap.queue_tracks = (500..600)
            .map(|i| ConnectQueueItem {
                song_id: format!("s{i}"),
                title: format!("Track {i}"),
                artist: "Artist".into(),
                album: "Album".into(),
                cover_art_id: None,
                duration_ms: 180_000,
                suffix: None,
                content_type: None,
            })
            .collect();
        snap.queue_tracks_offset = 500;

        assert_eq!(snap.true_queue_index(), 550);
        assert_eq!(snap.active_queue_track_row(), Some(50));
        assert_eq!(snap.remote_index_for_track_row(51), 551);

        // Active track outside queue_tracks window returns None
        snap.queue_tracks_offset = 560;
        assert_eq!(snap.active_queue_track_row(), None);
        snap.queue_tracks_offset = 400;
        assert_eq!(snap.active_queue_track_row(), None);
    }

    #[test]
    fn a_remove_command_hits_the_song_it_names() {
        for (queue, index, song, row) in [
            ("a b c", 1, Some("b"), Some(1)),
            ("b c", 1, Some("b"), Some(0)),
            ("x a b c", 1, Some("b"), Some(2)),
            ("a c", 1, Some("b"), None),
            ("b a b c b", 1, Some("b"), Some(0)),
            ("b a a b b", 5, Some("b"), Some(4)),
            ("a b", 5, Some("a"), Some(0)),
            ("a b", 1, None, Some(1)),
            ("a b", 1, Some(" "), Some(1)),
            ("a b", 2, None, None),
            ("", 0, Some("a"), None),
        ] {
            let ids: Vec<&str> = queue.split_whitespace().collect();
            assert_eq!(queue_row_to_remove(&ids, index, song), row, "{song:?} at {index} of {queue}");
        }
    }

    #[test]
    fn a_remove_command_from_an_old_and_to_an_old_version_still_works() {
        let named = r#"{"type":"remove_from_queue","index":3,"song_id":"a"}"#;
        let plain = r#"{"type":"remove_from_queue","index":3}"#;
        for json in [named, plain] {
            let command: ConnectCommand = serde_json::from_str(json).unwrap();
            assert_eq!(serde_json::to_string(&command).unwrap(), json);
        }

        /// The command as clients before the name read it.
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Old {
            RemoveFromQueue { index: usize },
        }
        for json in [named, plain] {
            assert_eq!(serde_json::from_str::<Old>(json).unwrap(), Old::RemoveFromQueue { index: 3 });
        }
    }

    #[test]
    fn a_song_that_returns_is_played_next_by_an_older_device() {
        let returns = r#"{"type":"enqueue_next","song_ids":["a"],"taken_out":2}"#;
        let plain = r#"{"type":"enqueue_next","song_ids":["a"]}"#;
        for (json, copies) in [(returns, Some(2)), (plain, None)] {
            let command: ConnectCommand = serde_json::from_str(json).unwrap();
            assert_eq!(serde_json::to_string(&command).unwrap(), json);
            assert_eq!(command, ConnectCommand::EnqueueNext { song_ids: vec!["a".into()], taken_out: copies });
        }

        /// The command as clients before the places read it.
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Old {
            EnqueueNext { song_ids: Vec<String> },
        }
        for json in [returns, plain] {
            let old = Old::EnqueueNext { song_ids: vec!["a".into()] };
            assert_eq!(serde_json::from_str::<Old>(json).unwrap(), old);
        }
    }

    #[test]
    fn connect_2_commands_and_messages_roundtrip_serde() {
        let cmds = vec![
            ConnectCommand::SetMute { muted: true },
            ConnectCommand::SetShuffle { enabled: true },
            ConnectCommand::SetRepeat {
                mode: ConnectRepeatMode::One,
            },
            ConnectCommand::JumpToQueueIndex { index: 3 },
            ConnectCommand::EnqueueNext {
                song_ids: vec!["a".into(), "b".into()],
                taken_out: None,
            },
            ConnectCommand::EnqueueLast {
                song_ids: vec!["c".into()],
            },
            ConnectCommand::RemoveFromQueue { index: 1, song_id: None },
            ConnectCommand::SetEndless { enabled: true },
            ConnectCommand::ReplaceUpcoming {
                song_ids: vec!["d".into(), "e".into()],
            },
        ];
        for cmd in cmds {
            let json = serde_json::to_string(&cmd).unwrap();
            let decoded: ConnectCommand = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, cmd);
        }

        let msgs = vec![
            ConnectClientMessage::RenameDevice {
                name: "Living Room".into(),
            },
            ConnectClientMessage::TransferTo {
                target_device_id: "phone-1".into(),
                snapshot: base_snapshot(false),
                move_id: None,
            },
        ];
        for msg in msgs {
            let json = serde_json::to_string(&msg).unwrap();
            let decoded: ConnectClientMessage = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, msg);
        }
    }
}
