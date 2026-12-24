//! Shared state/modal structs and small triage/acquire predicates for the Web Studio player.

use std::collections::HashMap;
use std::rc::Rc;

use shared::client::DeleteGuardPreview;
use shared::download::{
    AcquireAndPlayRequest, AcquireAndPlayStage, DownloadProgress, DownloadableGroup,
};
use shared::failure::Failure;
use shared::navidrome::DiscoveryTrack;
use shared::transfers::{song_status, SongStatus};
use ui::{
    discovery_days_remaining, song_ids, AcquireStageBadge, PendingDropQueue, PlayerState,
    PlayerTrack,
};

/// Counts Acquire & Play requests currently requiring user attention
/// (`NeedsManualChoice` or `Failed`) that no download on the list stands for.
pub(crate) fn count_acquire_needs_attention<'a>(
    acquire_states: impl IntoIterator<Item = &'a AcquireTrackState>,
    downloads: &HashMap<String, DownloadProgress>,
) -> usize {
    acquire_states
        .into_iter()
        .filter(|s| {
            matches!(
                s.badge,
                AcquireStageBadge::NeedsManualChoice { .. } | AcquireStageBadge::Failed { .. }
            )
        })
        .filter(|s| s.listed(downloads).is_none())
        .count()
}

/// The same for the requests that are on their way.
pub(super) fn count_active_acquires<'a>(
    acquire_states: impl IntoIterator<Item = &'a AcquireTrackState>,
    downloads: &HashMap<String, DownloadProgress>,
) -> usize {
    acquire_states
        .into_iter()
        .filter(|s| s.badge.is_in_flight() && s.listed(downloads).is_none())
        .count()
}

/// Counts total items needing attention across downloads and Acquire & Play requests.
#[cfg(test)]
pub(crate) fn count_total_needs_attention(
    downloads: &HashMap<String, DownloadProgress>,
    acquire_states: &HashMap<String, AcquireTrackState>,
) -> usize {
    let cards = shared::transfers::transfer_cards(downloads.values());
    shared::transfers::attention_count(&cards)
        + count_acquire_needs_attention(acquire_states.values(), downloads)
}

/// See [`ui::PlayerContext::music_choice`].
pub(super) type MusicChoice = (u64, Option<String>);

/// In-flight or terminal state for an `Acquire & Play` request.
#[derive(Debug, Clone, PartialEq)]
pub struct AcquireTrackState {
    /// Each submission gets a fresh allocation, even when retrying the same request.
    pub request: Rc<AcquireAndPlayRequest>,
    pub request_id: Option<String>,
    pub job_id: Option<String>,
    pub catalog_id: Option<String>,
    pub badge: AcquireStageBadge,
    /// Why the server gave up on it.
    pub failure: Option<Failure>,
    /// Its end was missed, and the server could not say what became of it. What it does say later
    /// still counts.
    pub is_unconfirmed: bool,
    pub manual_choice: Option<(String, Vec<DownloadableGroup>)>,
    pub auto_play: bool,
    pub(super) playback_device_id: Option<String>,
    /// What was chosen to play when it was asked for. It never replaces a later choice.
    pub(super) music_choice: Option<MusicChoice>,
    /// Events can precede the HTTP response. Only its request ID can confirm a match.
    pub(super) early_stages: HashMap<String, Rc<AcquireAndPlayStage>>,
}

impl AcquireTrackState {
    pub(crate) fn pending(
        request: AcquireAndPlayRequest,
        catalog_id: Option<String>,
        auto_play: bool,
        playback_device_id: Option<String>,
    ) -> Self {
        Self {
            request: Rc::new(request),
            request_id: None,
            job_id: None,
            catalog_id,
            badge: AcquireStageBadge::Acquiring { label: None },
            failure: None,
            is_unconfirmed: false,
            manual_choice: None,
            auto_play,
            playback_device_id,
            music_choice: None,
            early_stages: HashMap::new(),
        }
    }

    /// The download on the list that was made for this request. The two are one and the same.
    fn listed<'a>(
        &self,
        downloads: &'a HashMap<String, DownloadProgress>,
    ) -> Option<&'a DownloadProgress> {
        let job = self.job_id.as_deref()?;
        (downloads.values()).find(|row| row.job_id.as_deref() == Some(job))
    }

    /// Whether its download tells all that is left of it. Only one that failed and left nothing
    /// behind has to start over, which the request can.
    pub(super) fn is_left_to_its_download(
        &self,
        downloads: &HashMap<String, DownloadProgress>,
    ) -> bool {
        matches!(self.badge, AcquireStageBadge::Failed { .. })
            && self
                .listed(downloads)
                .is_some_and(|row| song_status(row) != SongStatus::Failed || row.keeps_download())
    }

    /// Whether the server may still tell more about it.
    #[cfg(any(feature = "web", test))]
    pub(super) fn is_awaited(&self) -> bool {
        self.badge.is_in_flight() || self.is_unconfirmed
    }

    pub(super) fn retry(&self) -> Option<Self> {
        // Transfers offers Retry for both failed downloads and manual source choices.
        (!self.badge.is_in_flight()).then(|| {
            Self::pending(
                (*self.request).clone(),
                self.catalog_id.clone(),
                self.auto_play,
                self.playback_device_id.clone(),
            )
        })
    }
}

/// Active manual source picker modal opened from `AcquireAndPlayStage::NeedsManualChoice`.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualChoiceModalState {
    pub recording_mbid: Option<String>,
    pub catalog_id: Option<String>,
    pub artist: String,
    pub title: String,
    pub search_id: String,
    pub groups: Vec<DownloadableGroup>,
}

/// Active Multi-Listener Delete Guard confirmation modal state.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardModalState {
    pub track: PlayerTrack,
    /// What the check found, `None` while it runs.
    pub preview: Option<DeleteGuardPreview>,
}

/// Active playlist management modal state (Create, Edit, or Add Tracks).
#[derive(Debug, Clone, PartialEq)]
pub enum PlaylistModalState {
    Create {
        initial_name: String,
        initial_song_ids: Vec<String>,
    },
    Edit {
        playlist_id: String,
        initial_name: String,
        initial_comment: String,
        initial_public: bool,
    },
    AddTracks {
        item_label: String,
        song_ids: Vec<String>,
    },
    /// The queue as it was when the dialog opened, in playback order.
    SaveQueue {
        song_ids: Vec<String>,
    },
}

/// Normalized lookup key for mapping `Acquire & Play` events back to search/catalog rows.
/// Prefers the MusicBrainz recording MBID when present, then a catalog track ID (for providers
/// like Deezer where `mbid` is `None`), and finally normalized `artist::title` so distinct
/// recordings sharing the same `(artist, title)` never collide.
pub fn acquire_key(
    recording_mbid: Option<&str>,
    catalog_id: Option<&str>,
    artist: &str,
    title: &str,
) -> String {
    if let Some(mbid) = recording_mbid.map(str::trim).filter(|m| !m.is_empty()) {
        return format!("mbid:{}", mbid.to_ascii_lowercase());
    }
    if let Some(cid) = catalog_id.map(str::trim).filter(|id| !id.is_empty()) {
        return format!("id:{}", cid.to_ascii_lowercase());
    }
    format!(
        "{}::{}",
        artist.trim().to_lowercase(),
        title.trim().to_lowercase()
    )
}

#[derive(Debug, Clone)]
pub(super) struct LocalPlaybackBackup {
    pub state: PlayerState,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub gone_before: ui::GoneBefore,
}

/// Reactive per-session star/rating/discovery overrides synced across visible track rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrackCurationOverride {
    pub starred: Option<bool>,
    pub rating: Option<u8>,
    pub is_discovery: Option<bool>,
}

/// Returns `true` when a `DiscoveryTrack` belongs to a seasonal pack (which uses a
/// seasonal window rather than a per-track rolling expiry countdown).
pub(crate) fn is_seasonal_discovery_track(dt: &DiscoveryTrack) -> bool {
    dt.pack_slug
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || dt.profile.starts_with("Seasonal:")
}

/// Computes remaining days for a `DiscoveryTrack`, returning `None` for seasonal pack
/// tracks and delegating to `discovery_days_remaining` for rolling discovery profiles.
pub(crate) fn discovery_track_days_remaining(
    dt: &DiscoveryTrack,
    lifetimes: &HashMap<String, u32>,
) -> Option<u32> {
    if is_seasonal_discovery_track(dt) {
        return None;
    }
    let lifetime = lifetimes.get(&dt.profile).copied().unwrap_or(14);
    discovery_days_remaining(&dt.created_at, lifetime)
}

/// What is known of a song of the library that is still in Discovery.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingPick {
    id: String,
    days: Option<u32>,
    seasonal: bool,
}

impl PendingPick {
    pub(super) fn new(pick: &DiscoveryTrack, lifetimes: &HashMap<String, u32>) -> Self {
        Self {
            id: pick.id.clone(),
            days: discovery_track_days_remaining(pick, lifetimes),
            seasonal: pick.is_seasonal(),
        }
    }

    #[cfg(feature = "web")]
    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn is_marked_on(&self, track: &PlayerTrack) -> bool {
        track.is_discovery
            && track.is_seasonal == self.seasonal
            && track.discovery_track_id.is_some()
            && track.days_remaining == self.days
    }

    pub(super) fn mark(&self, track: &mut PlayerTrack) {
        track.is_discovery = true;
        track.is_seasonal = self.seasonal;
        track.discovery_track_id.get_or_insert_with(|| self.id.clone());
        track.days_remaining = self.days;
    }
}

/// Both ids of a song that waits in Discovery.
pub(super) fn pick_ids(pick: &DiscoveryTrack) -> Vec<String> {
    song_ids(Some(&pick.id), pick.song_id.as_deref().unwrap_or_default())
}

/// Returns `true` when `track` is optimistically hidden by the 5s pending-drop queue
/// (matching either its `song_id` or its `discovery_track_id`), using the same key
/// matching semantics as `visible_triage_tracks`.
pub(crate) fn is_player_track_hidden_by_pending_drop(
    pending: &PendingDropQueue,
    track: &PlayerTrack,
) -> bool {
    (!track.id.is_empty() && pending.is_hidden(&track.id))
        || track
            .discovery_track_id
            .as_deref()
            .filter(|d| !d.is_empty())
            .is_some_and(|did| pending.is_hidden(did))
}

/// Only a removal takes a song out of its mix. One that was added to the library stays.
pub(crate) fn is_shown_in_mix(
    pending: &PendingDropQueue,
    committed: &[(u64, String, Option<String>)],
    track: &PlayerTrack,
) -> bool {
    !is_player_track_hidden_by_pending_drop(pending, track)
        && !committed.iter().any(|(_, song_id, disc_id)| {
            (!song_id.is_empty() && track.id == *song_id)
                || disc_id
                    .as_deref()
                    .is_some_and(|did| !did.is_empty() && track.discovery_track_id.as_deref() == Some(did))
        })
}
