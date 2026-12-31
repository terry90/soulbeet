use crate::{FailureAction, PlaybackFailure, PlaybackNotice, Recovery};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use shared::client::{ConnectDevice, DeviceMusic};
use shared::endless::{EndlessFeel, QueueItemOrigin};
use shared::member_remote::{MemberAction, MemberCommand};
use shared::replaygain::{sanitize_preamp_db, ReplayGainInfo, ReplayGainMode};

mod clip;
mod preview;
mod queue_cut;
pub(crate) use clip::use_clip_ends_below;
pub use clip::{use_clip_host, ClipHost, ClipPlayer};
pub use preview::{use_queue_after_preview, GoneBefore};
pub use queue_cut::{EndlessHold, QueueCut};

use preview::Preview;

const MAX_RECENT_ENDLESS_IDS: usize = 10;
const MAX_SESSION_HISTORY_IDS: usize = 100;

/// Current playback lifecycle status for the active audio backend.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PlaybackStatus {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Buffering,
    /// The same song is being loaded again after it failed.
    Recovering(Recovery),
    Error(PlaybackFailure),
}

impl PlaybackStatus {
    pub fn is_playing(&self) -> bool {
        matches!(self, Self::Playing)
    }

    pub fn is_active(&self) -> bool {
        self.is_playing() || self.is_busy()
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Loading | Self::Buffering | Self::Recovering(_))
    }

    /// What other devices hear. A first load is left out: a tab that is opened again would take
    /// over from the device that plays.
    pub fn is_under_way(&self) -> bool {
        self.is_active() && *self != Self::Loading
    }

    /// Whether Play or Pause from a media key, the system panel or another device has to press the
    /// button. A song on its way counts as playing: Play lets it come and Pause stops it.
    pub fn needs_toggle(&self, play: bool) -> bool {
        play != self.is_active()
    }

    /// The listener asked for sound and the song still has to be loaded.
    pub fn is_starting(&self) -> bool {
        matches!(self, Self::Loading | Self::Recovering(Recovery::Retry))
    }
}

/// Queue repeat behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub const fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub const fn aria_label(self) -> &'static str {
        match self {
            Self::Off => "Repeat off",
            Self::All => "Repeat all",
            Self::One => "Repeat one",
        }
    }
}

/// What another device did not tell about its song. Nobody may hear "no" about it from here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Untold {
    pub heart: bool,
    pub stars: bool,
}

/// Unified UI representation for an owned, staged discovery, or acquiring track.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album_id: Option<String>,
    pub album: Option<String>,
    pub cover_art_url: Option<String>,
    pub cover_art_id: Option<String>,
    pub duration_secs: Option<u32>,
    /// It is not in the library yet.
    pub is_discovery: bool,
    /// A Discovery song of a seasonal mix. It leaves with its season.
    pub is_seasonal: bool,
    pub discovery_track_id: Option<String>,
    pub days_remaining: Option<u32>,
    pub starred: bool,
    pub rating: u8,
    pub codec_badge: Option<String>,
    pub suffix: Option<String>,
    pub content_type: Option<String>,
    pub is_offline_cached: bool,
    pub reason_label: Option<String>,
    pub replay_gain: Option<ReplayGainInfo>,
    pub origin: QueueItemOrigin,
    pub untold: Untold,
}

impl PlayerTrack {
    /// Whether the listener is asked to keep or drop it.
    pub fn waits_for_decision(&self) -> bool {
        self.is_discovery && !self.is_seasonal
    }

    /// A song of a seasonal mix that is not in the library yet. Nobody has to decide about it.
    pub fn leaves_with_season(&self) -> bool {
        self.is_discovery && self.is_seasonal
    }

    pub fn set_marks(&mut self, starred: Option<bool>, rating: Option<u8>) {
        if let Some(starred) = starred {
            self.starred = starred;
            self.untold.heart = false;
        }
        if let Some(rating) = rating {
            self.rating = rating.min(5);
            self.untold.stars = false;
        }
    }

    /// Only what nobody has told yet.
    pub fn fill_marks(&mut self, starred: Option<bool>, rating: Option<u8>) {
        let Untold { heart, stars } = self.untold;
        self.set_marks(starred.filter(|_| heart), rating.filter(|_| stars));
    }

    pub fn told_heart(&self) -> Option<bool> {
        (!self.untold.heart).then_some(self.starred)
    }

    pub fn told_stars(&self) -> Option<u8> {
        (!self.untold.stars).then_some(self.rating)
    }
}

/// A song can occur more than once, with a different origin in each queue slot.
pub fn connect_queue_origin(flags: &[bool], slot: usize) -> QueueItemOrigin {
    if flags.get(slot) == Some(&true) {
        QueueItemOrigin::Endless
    } else {
        QueueItemOrigin::Manual
    }
}

/// Apply origins by source position, independently of metadata cached by song ID.
/// Return the matching cursor after any unavailable entries before it were skipped.
pub fn assemble_connect_queue(
    song_ids: &[String],
    queue_endless: &[bool],
    requested_index: usize,
    mut lookup: impl FnMut(&str) -> Option<PlayerTrack>,
) -> (Vec<PlayerTrack>, usize) {
    let mut tracks = Vec::with_capacity(song_ids.len());
    let mut index = 0;
    for (slot, id) in song_ids.iter().enumerate() {
        if let Some(mut track) = lookup(id) {
            track.origin = connect_queue_origin(queue_endless, slot);
            if slot < requested_index {
                index += 1;
            }
            tracks.push(track);
        }
    }
    (tracks, index)
}

/// A single queue item paired with both its 0-based visual playback position (`display_index`)
/// and its underlying 0-based linear queue slot (`queue_index`).
#[derive(Debug, Clone, PartialEq)]
pub struct QueueDisplayEntry {
    pub display_index: usize,
    pub queue_index: usize,
    pub track: PlayerTrack,
}

/// Queue partitioned into visual sections in effective playback order (linear or shuffled).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueueDisplaySections {
    pub earlier: Vec<QueueDisplayEntry>,
    pub now_playing: Option<QueueDisplayEntry>,
    pub up_next: Vec<QueueDisplayEntry>,
    pub endless: Vec<QueueDisplayEntry>,
    pub upcoming_start_display_index: usize,
}

/// Platform-agnostic playback commands dispatched from shared UI components
/// and fulfilled by either HTML5 Audio (`web`) or `libmpv` + `client-core` (`desktop`).
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerCommand {
    PlayTrack(PlayerTrack),
    PlayQueue {
        tracks: Vec<PlayerTrack>,
        start_index: usize,
    },
    /// Loads a queue at `start_index`, either auto-playing (`PlaybackStatus::Loading`)
    /// or staying paused (`PlaybackStatus::Paused`) when `autoplay == false`.
    LoadQueue {
        tracks: Vec<PlayerTrack>,
        start_index: usize,
        start_position_ms: u64,
        autoplay: bool,
    },
    /// Jumps directly to an existing linear queue slot without reshuffling or clearing
    /// the originating playback source.
    SelectQueueIndex(usize),
    /// An explicit Play All or Shuffle choice overrides the previous queue's mode.
    PlayCollection {
        tracks: Vec<PlayerTrack>,
        shuffle: bool,
    },
    /// Replaces all upcoming tracks after the currently active track without interrupting playback.
    ReplaceUpcoming {
        tracks: Vec<PlayerTrack>,
    },
    TogglePlayPause,
    /// Explicit user skip to the next track (advances even under `RepeatMode::One`).
    Next,
    /// Natural end-of-track event from the audio engine (obeys `RepeatMode::One`).
    TrackEnded,
    Previous,
    Seek(f64),
    SetVolume(f32),
    ToggleMute,
    ToggleShuffle,
    CycleRepeat,
    EnqueueNext(PlayerTrack),
    EnqueueLast(PlayerTrack),
    /// Inserts a batch of tracks immediately after the active track in forward order
    /// without interrupting playback (or seeds an empty queue while staying Idle/Paused).
    EnqueueNextBatch(Vec<PlayerTrack>),
    /// Appends a batch of tracks after manual upcoming tracks and before any Endless radio
    /// tail without interrupting playback (or seeds an empty queue while staying Idle/Paused).
    EnqueueLastBatch(Vec<PlayerTrack>),
    RemoveFromQueue(usize),
    /// Moves a queued item from `from` to `to`, keeping playback and gapless prefetch in sync.
    MoveQueueItem {
        from: usize,
        to: usize,
    },
    /// Atomically removes every occurrence of the given track ID from the queue,
    /// advancing playback once when the active track was removed.
    RemoveTrackFromQueue(String),
    /// Removes every non-current occurrence of the given track ID from the queue
    /// without interrupting or advancing the currently active track (used for
    /// cross-device drop cleanup).
    RemoveUpcomingTrackFromQueue(String),
    ClearQueue,
    /// Keeps the current song and what played before it. Endless waits for `ReleaseEndless`.
    ClearUpNext,
    /// Puts songs back where they were taken from.
    RestoreToQueue(Box<QueueCut>),
    /// Lets Endless look for songs again once a cleared queue can no longer come back.
    ReleaseEndless(EndlessHold),
    SetOfflineOnly(bool),
    SetReplayGainMode(ReplayGainMode),
    SetReplayGainPreampDb(f32),
    SetEndless(bool),
    SetEndlessFeel(EndlessFeel),
    AppendEndless {
        tracks: Vec<PlayerTrack>,
        expected_generation: u64,
    },
    RefreshEndless,
    PromoteToManual(usize),
    SetEndlessLoading(bool),
}

impl PlayerCommand {
    /// Every press that starts, chooses, skips, pauses or stops music or changes the queue, also on
    /// a media key, a headset or the lock screen. A song that ends, Endless, a pause of the system
    /// and how the music sounds do not count.
    fn chooses_music(&self) -> bool {
        matches!(
            self,
            Self::PlayTrack(_)
                | Self::PlayQueue { .. }
                | Self::LoadQueue { .. }
                | Self::PlayCollection { .. }
                | Self::ReplaceUpcoming { .. }
                | Self::SelectQueueIndex(_)
                | Self::TogglePlayPause
                | Self::Next
                | Self::Previous
                | Self::EnqueueNext(_)
                | Self::EnqueueLast(_)
                | Self::EnqueueNextBatch(_)
                | Self::EnqueueLastBatch(_)
                | Self::RemoveFromQueue(_)
                | Self::RemoveTrackFromQueue(_)
                | Self::MoveQueueItem { .. }
                | Self::PromoteToManual(_)
                | Self::ClearQueue
                | Self::ClearUpNext
                | Self::RestoreToQueue(_)
                | Self::SetOfflineOnly(_)
        )
    }
}

/// How often the listener chose what plays, on this device or on the one it controls.
static MUSIC_CHOICES: GlobalSignal<u64> = Signal::global(|| 0);

/// Changes with every choice of the listener.
pub(crate) fn music_choices() -> u64 {
    MUSIC_CHOICES()
}

pub(crate) fn peek_music_choices() -> u64 {
    *MUSIC_CHOICES.peek()
}

static DEVICE_MUSIC: GlobalSignal<DeviceMusic> = Signal::global(DeviceMusic::default);

/// Every report of the device under control passes here. Music that somebody starts on that device
/// itself is a choice too, and a late start from here must not replace it.
pub fn note_device_report(device: &ConnectDevice) {
    let now = chrono::Utc::now().timestamp_millis();
    if DEVICE_MUSIC.write().report(&device.device_id, device.snapshot.as_ref(), now) {
        *MUSIC_CHOICES.write() += 1;
    }
}

/// Reactive playback state shared across navigation shells, player bars, queues,
/// and track rows.
///
/// High-frequency progress ticks (`position_secs` / `duration_secs`) live on dedicated
/// signals inside [`PlayerContext`] so 4–10Hz audio time updates do not re-render
/// unrelated components subscribing to `PlayerState`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerState {
    pub current_track: Option<PlayerTrack>,
    pub queue: Vec<PlayerTrack>,
    pub queue_index: Option<usize>,
    pub status: PlaybackStatus,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub offline_only: bool,
    pub replay_gain_mode: ReplayGainMode,
    pub replay_gain_preamp_db: f32,
    pub endless: bool,
    pub endless_feel: EndlessFeel,
    pub endless_loading: bool,
    pub queue_generation: u64,
    /// The Clear up next actions that can still be undone, see [`Self::endless_waits`].
    pub endless_holds: Vec<EndlessHold>,
    /// Changes when another queue replaces this one, not when songs enter or leave it.
    queue_epoch: u64,
    /// Changes when the generated songs are thrown away.
    endless_epoch: u64,
    /// Distinguish intentional seeks from jitter in the playback clock.
    pub(crate) seek_revision: u64,
    pub recent_played_ids: Vec<String>,
    pub recent_skipped_ids: Vec<String>,
    pub session_history_ids: Vec<String>,
    pub active_device_name: Option<String>,
    pub remote_device_id: Option<String>,
    pub remote_device_name: Option<String>,
    pub remote_device_platform: Option<shared::client::DevicePlatform>,
    /// The controlled device cannot be reached. Its last known song stays on the screen.
    pub remote_away: bool,
    /// True when browser autoplay policy blocked auto-resume after reload until user interaction.
    pub autoplay_blocked: bool,
    /// Curated mix slug that originated the current queue, if any.
    pub source_mix_slug: Option<String>,
    /// Playlist ID that originated the current queue, if any.
    pub source_playlist_id: Option<String>,
    /// Album ID that originated the current queue, if any.
    pub source_album_id: Option<String>,
    /// Shuffled index order (`0..queue.len()`) when `shuffle` is enabled.
    shuffle_order: Vec<usize>,
    /// Current cursor inside `shuffle_order`.
    shuffle_cursor: Option<usize>,
    /// Monotonic counter mixed into shuffle entropy so toggling Shuffle OFF then ON
    /// generates a fresh permutation.
    shuffle_nonce: u64,
    /// Most recent shuffle order (retained across Shuffle OFF -> ON) to avoid identical re-shuffles.
    last_shuffle_order: Vec<usize>,
    /// New picks play, and the queue from before waits.
    preview: Option<Preview>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            current_track: None,
            queue: Vec::new(),
            queue_index: None,
            status: PlaybackStatus::Idle,
            volume: 1.0,
            muted: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            offline_only: false,
            replay_gain_mode: ReplayGainMode::default(),
            replay_gain_preamp_db: 0.0,
            endless: true,
            endless_feel: EndlessFeel::Balanced,
            endless_loading: false,
            queue_generation: 0,
            endless_holds: Vec::new(),
            queue_epoch: 0,
            endless_epoch: 0,
            seek_revision: 0,
            recent_played_ids: Vec::new(),
            recent_skipped_ids: Vec::new(),
            session_history_ids: Vec::new(),
            active_device_name: None,
            remote_device_id: None,
            remote_device_name: None,
            remote_device_platform: None,
            remote_away: false,
            autoplay_blocked: false,
            source_mix_slug: None,
            source_playlist_id: None,
            source_album_id: None,
            shuffle_order: Vec::new(),
            shuffle_cursor: None,
            shuffle_nonce: 0,
            last_shuffle_order: Vec::new(),
            preview: None,
        }
    }
}

fn member_duration(state: &PlayerState, duration_secs: f64) -> f64 {
    if duration_secs == 0.0 {
        return state
            .current_track
            .as_ref()
            .and_then(|song| song.duration_secs)
            .map(f64::from)
            .unwrap_or_default();
    }
    duration_secs
}

/// A member may use a settled local player, never a mirror or an empty or finished queue.
pub fn can_share_playback(state: &PlayerState, position_secs: f64, duration_secs: f64) -> bool {
    let Some(song) = state.current_track.as_ref() else {
        return false;
    };
    let duration_secs = member_duration(state, duration_secs);
    matches!(state.status, PlaybackStatus::Playing | PlaybackStatus::Paused)
        && !state.offline_only
        && !state.autoplay_blocked
        && state.remote_device_id.is_none()
        && !song.id.trim().is_empty()
        && state
            .queue_index
            .and_then(|i| state.queue.get(i))
            .is_some_and(|t| t.id == song.id)
        && position_secs.is_finite()
        && position_secs >= 0.0
        && duration_secs.is_finite()
        && (duration_secs == 0.0 || position_secs < duration_secs)
}

/// Recheck the song and play state at the moment of dispatch, before translating to a toggle.
fn local_member_action(
    state: &PlayerState,
    position_secs: f64,
    duration_secs: f64,
    command: MemberCommand,
) -> Option<PlayerCommand> {
    if !can_share_playback(state, position_secs, duration_secs)
        || !command.matches(
            state.song_to_move(),
            state.queue_index?,
            state.status.is_playing(),
            (member_duration(state, duration_secs) * 1000.0).round() as u64,
            true,
        )
    {
        return None;
    }
    Some(match command.action {
        MemberAction::Play | MemberAction::Pause => PlayerCommand::TogglePlayPause,
        MemberAction::Next => PlayerCommand::Next,
        MemberAction::Previous => PlayerCommand::Previous,
        MemberAction::Seek { position_ms } => PlayerCommand::Seek(position_ms as f64 / 1000.0),
        MemberAction::Volume { volume } => PlayerCommand::SetVolume(volume),
    })
}

impl PlayerState {
    /// The song that would move to another device. Without one there is no music.
    pub fn song_to_move(&self) -> Option<&str> {
        let current = self.current_track.as_ref();
        current.or_else(|| self.queue.get(self.queue_index?)).map(|track| track.id.as_str())
    }

    /// Returns the originating mix slug while local playback is actively playing or loading.
    pub fn active_mix_slug(&self) -> Option<&str> {
        if self.remote_device_id.is_none() && self.status.is_active() {
            self.source_mix_slug.as_deref()
        } else {
            None
        }
    }

    /// Returns the originating playlist ID while local playback is actively playing or loading.
    pub fn active_playlist_id(&self) -> Option<&str> {
        if self.remote_device_id.is_none() && self.status.is_active() {
            self.source_playlist_id.as_deref()
        } else {
            None
        }
    }

    /// Returns `true` when local playback has a valid active shuffle permutation.
    pub fn is_shuffle_order_active(&self) -> bool {
        self.shuffle
            && self.remote_device_id.is_none()
            && self.shuffle_order.len() == self.queue.len()
            && !self.shuffle_order.is_empty()
    }

    /// Returns queue indices in effective playback order (`shuffle_order` when shuffle is active,
    /// otherwise linear `0..queue.len()`).
    pub fn effective_queue_indices(&self) -> Vec<usize> {
        if self.is_shuffle_order_active() {
            self.shuffle_order.clone()
        } else {
            (0..self.queue.len()).collect()
        }
    }

    /// Returns the 0-based playback cursor in effective display order (`shuffle_cursor` when
    /// shuffle is active, otherwise `queue_index`).
    pub fn effective_cursor(&self) -> Option<usize> {
        if self.is_shuffle_order_active() {
            self.shuffle_cursor
        } else {
            self.queue_index
        }
    }

    /// Partitions the queue in effective playback order into `Earlier`, `Now Playing`,
    /// `Up Next` (manual), and `Endless` sections.
    pub fn display_sections(&self) -> QueueDisplaySections {
        let cursor = self.effective_cursor();
        let upcoming_start_display_index = cursor.map_or(0, |c| c + 1);
        let mut sections = QueueDisplaySections {
            upcoming_start_display_index,
            ..Default::default()
        };
        for (display_index, queue_index) in self.effective_queue_indices().into_iter().enumerate() {
            let Some(track) = self.queue.get(queue_index).cloned() else {
                continue;
            };
            let entry = QueueDisplayEntry {
                display_index,
                queue_index,
                track,
            };
            match cursor {
                Some(c) if display_index < c => sections.earlier.push(entry),
                Some(c) if display_index == c => sections.now_playing = Some(entry),
                _ => {
                    if entry.track.origin == QueueItemOrigin::Endless {
                        sections.endless.push(entry);
                    } else {
                        sections.up_next.push(entry);
                    }
                }
            }
        }
        sections
    }

    /// Returns a snapshot of `shuffle_order` when shuffle order is active, otherwise empty.
    pub fn shuffle_order_snapshot(&self) -> Vec<usize> {
        if self.is_shuffle_order_active() {
            self.shuffle_order.clone()
        } else {
            Vec::new()
        }
    }

    /// Returns the queue index that [`PlayerCommand::Next`] (or track completion when not in
    /// [`RepeatMode::One`]) will advance to, respecting shuffle order and [`RepeatMode::All`].
    pub fn peek_next_queue_index(&self) -> Option<usize> {
        if self.queue.is_empty() {
            return None;
        }
        if self.is_shuffle_order_active() {
            match self.shuffle_cursor {
                Some(cur) if cur + 1 < self.shuffle_order.len() => {
                    self.shuffle_order.get(cur + 1).copied()
                }
                None => self.shuffle_order.first().copied(),
                Some(_) if self.repeat == RepeatMode::All => self.shuffle_order.first().copied(),
                Some(_) => None,
            }
        } else {
            match self.queue_index {
                Some(cur) if cur + 1 < self.queue.len() => Some(cur + 1),
                None => Some(0),
                Some(_) if self.repeat == RepeatMode::All => Some(0),
                Some(_) => None,
            }
        }
    }

    /// Returns the next [`PlayerTrack`] in the queue (respecting shuffle order and
    /// [`RepeatMode::All`]), or `None` when playback will stop at the end of the current track.
    pub fn peek_next_track(&self) -> Option<&PlayerTrack> {
        self.peek_next_queue_index()
            .and_then(|idx| self.queue.get(idx))
    }

    /// Returns `true` when dispatching [`PlayerCommand::Next`] will advance to another track
    /// in the queue (respecting active shuffle order and [`RepeatMode::All`] wrap-around).
    pub fn has_next_track(&self) -> bool {
        if self.queue.is_empty() {
            return false;
        }
        if self.is_shuffle_order_active() {
            match self.shuffle_cursor {
                Some(cur) if cur + 1 < self.shuffle_order.len() => true,
                None => true,
                Some(_) => self.repeat == RepeatMode::All && self.shuffle_order.len() > 1,
            }
        } else {
            match self.queue_index {
                Some(cur) if cur + 1 < self.queue.len() => true,
                None => true,
                Some(_) => self.repeat == RepeatMode::All && self.queue.len() > 1,
            }
        }
    }

    /// Returns the number of tracks remaining after the currently active track,
    /// accounting for both linear (`queue_index`) and shuffled (`shuffle_order` + `shuffle_cursor`) modes.
    pub fn remaining_tracks_after_current(&self) -> usize {
        if self.queue.is_empty() {
            return 0;
        }
        if self.is_shuffle_order_active() {
            match self.shuffle_cursor {
                Some(cur) => self.shuffle_order.len().saturating_sub(cur + 1),
                None => self.shuffle_order.len(),
            }
        } else {
            match self.queue_index {
                Some(cur) => self.queue.len().saturating_sub(cur + 1),
                None => self.queue.len(),
            }
        }
    }

    fn bump_queue_generation(&mut self) {
        self.queue_generation = self.queue_generation.wrapping_add(1);
    }

    /// Another queue starts: nothing taken out of the old one may return.
    fn begin_other_queue(&mut self) {
        self.bump_queue_generation();
        self.queue_epoch = self.queue_epoch.wrapping_add(1);
        self.endless_loading = false;
        self.endless_holds.clear();
    }

    fn discard_generated(&mut self) {
        self.bump_queue_generation();
        self.endless_epoch = self.endless_epoch.wrapping_add(1);
        self.endless_loading = false;
        self.endless_holds.clear();
        self.strip_unplayed_endless_after_current();
    }

    fn record_recent_id(list: &mut Vec<String>, id: &str, max: usize) {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return;
        }
        list.retain(|existing| existing != trimmed);
        list.insert(0, trimmed.to_string());
        if list.len() > max {
            list.truncate(max);
        }
    }

    fn record_session_id(&mut self, id: &str) {
        Self::record_recent_id(&mut self.session_history_ids, id, MAX_SESSION_HISTORY_IDS);
    }

    /// Queue positions also used when replaying edits to a transferred queue.
    pub fn enqueue_next_index(&self) -> usize {
        if self.current_track.is_none() {
            return 0;
        }
        self.queue_index.map_or(0, |idx| (idx + 1).min(self.queue.len()))
    }

    pub fn enqueue_last_index(&self, all_endless: bool) -> usize {
        if all_endless || self.current_track.is_none() {
            return self.queue.len();
        }
        self.queue
            .iter()
            .enumerate()
            .skip(self.enqueue_next_index())
            .find_map(|(i, t)| (t.origin == QueueItemOrigin::Endless).then_some(i))
            .unwrap_or(self.queue.len())
    }

    /// Unique indices in queue order, including when playback is shuffled.
    pub fn unplayed_endless_indices(&self) -> Vec<usize> {
        let mut to_remove: Vec<usize> = if self.is_shuffle_order_active() {
            let start_pos = self.shuffle_cursor.map_or(0, |c| c + 1);
            self.shuffle_order
                .iter()
                .skip(start_pos)
                .copied()
                .filter(|&idx| {
                    Some(idx) != self.queue_index
                        && self
                            .queue
                            .get(idx)
                            .is_some_and(|t| t.origin == QueueItemOrigin::Endless)
                })
                .collect()
        } else {
            self.queue
                .iter()
                .enumerate()
                .filter_map(|(idx, t)| {
                    let is_after = self.queue_index.is_none_or(|cur| idx > cur);
                    (is_after
                        && Some(idx) != self.queue_index
                        && t.origin == QueueItemOrigin::Endless)
                        .then_some(idx)
                })
                .collect()
        };

        to_remove.sort_unstable();
        to_remove.dedup();
        to_remove
    }

    /// Keep manual tracks and the existing shuffle order intact.
    fn strip_unplayed_endless_after_current(&mut self) {
        let to_remove = self.unplayed_endless_indices();
        if to_remove.is_empty() {
            return;
        }
        let had_shuffle_order = self.is_shuffle_order_active();
        for idx in to_remove.into_iter().rev() {
            self.queue.remove(idx);
            if let Some(cur) = self.queue_index {
                if idx < cur {
                    self.queue_index = Some(cur - 1);
                }
            }
            if had_shuffle_order {
                self.shuffle_order.retain(|&i| i != idx);
                for entry in &mut self.shuffle_order {
                    if *entry > idx {
                        *entry -= 1;
                    }
                }
            }
        }

        if had_shuffle_order {
            self.shuffle_cursor = self
                .queue_index
                .and_then(|q| self.shuffle_order.iter().position(|&i| i == q));
            self.last_shuffle_order = self.shuffle_order.clone();
        }
    }

    fn clear_playback_source(&mut self) {
        self.source_mix_slug = None;
        self.source_playlist_id = None;
        self.source_album_id = None;
    }

    fn clear_album_source_if_mismatched(&mut self, incoming: &PlayerTrack) {
        if self.source_album_id.is_none() {
            return;
        }
        let incoming_album = incoming
            .album
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty());
        let existing_album = self
            .queue
            .first()
            .and_then(|t| t.album.as_deref())
            .map(str::trim)
            .filter(|a| !a.is_empty());
        let matches = match (existing_album, incoming_album) {
            (Some(existing), Some(inc)) => existing.eq_ignore_ascii_case(inc),
            _ => false,
        };
        if !matches {
            self.source_album_id = None;
        }
    }

    /// Returns `true` when the active queue represents sequential album playback
    /// (used by [`ReplayGainMode::Auto`] to choose album gain over track gain).
    pub fn is_album_context(&self) -> bool {
        if self.shuffle {
            return false;
        }
        if self
            .current_track
            .as_ref()
            .is_some_and(|t| t.origin == QueueItemOrigin::Endless)
        {
            return false;
        }
        if self.source_mix_slug.is_some() || self.source_playlist_id.is_some() {
            return false;
        }
        if self.source_album_id.is_some() {
            return true;
        }
        let mut manual_tracks = self
            .queue
            .iter()
            .filter(|t| t.origin == QueueItemOrigin::Manual);
        let Some(first_track) = manual_tracks.next() else {
            return false;
        };
        let Some(first_album) = first_track
            .album
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        else {
            return false;
        };
        let mut manual_count = 1usize;
        for t in manual_tracks {
            manual_count += 1;
            if !t
                .album
                .as_deref()
                .map(str::trim)
                .is_some_and(|a| a.eq_ignore_ascii_case(first_album))
            {
                return false;
            }
        }
        manual_count >= 2
    }

    fn queue_ids_match(&self, tracks: &[PlayerTrack]) -> bool {
        self.queue.len() == tracks.len()
            && self
                .queue
                .iter()
                .zip(tracks.iter())
                .all(|(a, b)| a.id == b.id)
    }
    /// Replaces the queue and active index in place (e.g. when hydrating a Connect
    /// transfer window) without interrupting playback status, rebuilding `shuffle_order`
    /// when shuffle is active so `shuffle_order.len()` stays in sync with `queue.len()`.
    pub fn reconcile_queue_in_place(&mut self, queue: Vec<PlayerTrack>, active_idx: usize) {
        self.queue_epoch = self.queue_epoch.wrapping_add(1);
        if queue.is_empty() {
            self.queue.clear();
            self.queue_index = None;
            self.current_track = None;
        } else {
            let idx = active_idx.min(queue.len() - 1);
            self.current_track = Some(queue[idx].clone());
            self.queue = queue;
            self.queue_index = Some(idx);
        }
        self.source_mix_slug = None;
        self.source_playlist_id = None;
        self.sync_shuffle_order();
    }

    /// Hydrates a restored playback session (e.g. from browser `sessionStorage` on reload),
    /// rebuilding the shuffle order when `self.shuffle` is enabled.
    pub fn hydrate_restored_session(
        &mut self,
        queue: Vec<PlayerTrack>,
        queue_index: usize,
        status: PlaybackStatus,
    ) {
        self.hydrate_restored_session_with_shuffle_order(queue, queue_index, status, None);
    }

    /// Hydrates a restored playback session and validates/restores a persisted `shuffle_order`
    /// permutation when `self.shuffle` is enabled, falling back to `sync_shuffle_order()`.
    pub fn hydrate_restored_session_with_shuffle_order(
        &mut self,
        queue: Vec<PlayerTrack>,
        queue_index: usize,
        status: PlaybackStatus,
        saved_shuffle_order: Option<&[usize]>,
    ) {
        self.queue_epoch = self.queue_epoch.wrapping_add(1);
        if queue.is_empty() {
            self.queue.clear();
            self.queue_index = None;
            self.current_track = None;
            self.status = PlaybackStatus::Idle;
            self.autoplay_blocked = false;
            self.clear_playback_source();
            self.shuffle_order.clear();
            self.last_shuffle_order.clear();
            self.shuffle_cursor = None;
            return;
        }
        let idx = queue_index.min(queue.len() - 1);
        self.current_track = Some(queue[idx].clone());
        self.queue = queue;
        self.queue_index = Some(idx);
        self.status = status;
        self.autoplay_blocked = false;
        self.clear_playback_source();

        self.take_shuffle_order(saved_shuffle_order);
    }

    /// Goes on with an order from before if it still fits the queue, else makes a new one.
    fn take_shuffle_order(&mut self, saved: Option<&[usize]>) {
        let order = saved.filter(|_| self.shuffle).zip(self.queue_index).filter(|(order, idx)| {
            Self::is_valid_shuffle_permutation(order, self.queue.len(), *idx)
        });
        let Some((order, idx)) = order else {
            self.sync_shuffle_order();
            return;
        };
        self.shuffle_order = order.to_vec();
        self.last_shuffle_order = self.shuffle_order.clone();
        self.shuffle_cursor = self.shuffle_order.iter().position(|&i| i == idx);
    }

    fn is_valid_shuffle_permutation(order: &[usize], len: usize, active_idx: usize) -> bool {
        if order.len() != len || len == 0 || active_idx >= len {
            return false;
        }
        let mut seen = vec![false; len];
        let mut contains_active = false;
        for &slot in order {
            if slot >= len || seen[slot] {
                return false;
            }
            seen[slot] = true;
            if slot == active_idx {
                contains_active = true;
            }
        }
        contains_active
    }
    /// Applies deterministic queue, transport, and preference transitions locally.
    /// Concrete backends (`web` HTML5 `<audio>`, `desktop` `libmpv`) can call this alongside
    /// their clock signals to keep UI state synchronized immediately while issuing side effects
    /// to the audio engine.
    pub fn apply_local_command(
        &mut self,
        command: &PlayerCommand,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) {
        match command {
            PlayerCommand::PlayTrack(track) => {
                self.autoplay_blocked = false;
                self.begin_other_queue();
                self.clear_playback_source();
                let dur = track.duration_secs.map(f64::from).unwrap_or(0.0);
                self.queue = vec![track.clone()];
                self.queue_index = Some(0);
                self.current_track = Some(track.clone());
                self.record_session_id(&track.id);
                *position_secs = 0.0;
                *duration_secs = dur;
                self.status = PlaybackStatus::Loading;
                self.sync_shuffle_order();
            }
            PlayerCommand::PlayQueue { tracks, start_index } => {
                self.start_queue(tracks, *start_index, position_secs, duration_secs);
            }
            PlayerCommand::PlayCollection { tracks, shuffle } => {
                self.shuffle = *shuffle;
                let start = if *shuffle && !tracks.is_empty() {
                    self.shuffled_start(tracks)
                } else {
                    0
                };
                self.start_queue(tracks, start, position_secs, duration_secs);
            }
            PlayerCommand::LoadQueue {
                tracks,
                start_index,
                start_position_ms,
                autoplay,
            } => {
                let behind = self.take_preview_behind(tracks);
                self.autoplay_blocked = false;
                if tracks.is_empty() {
                    self.begin_other_queue();
                    self.clear_playback(position_secs, duration_secs);
                    return;
                }
                self.begin_other_queue();
                if !self.queue_ids_match(tracks) {
                    self.clear_playback_source();
                }
                let idx = (*start_index).min(tracks.len() - 1);
                let next_status = if *autoplay {
                    PlaybackStatus::Loading
                } else {
                    PlaybackStatus::Paused
                };
                self.queue = tracks.clone();
                for t in tracks {
                    self.record_session_id(&t.id);
                }
                self.record_session_id(&tracks[idx].id);
                self.select_queue_index(idx, next_status, position_secs, duration_secs);
                *position_secs = *start_position_ms as f64 / 1000.0;
                match behind {
                    Some(preview) => self.come_back(preview),
                    None => self.sync_shuffle_order(),
                }
            }
            PlayerCommand::SelectQueueIndex(idx) => {
                self.autoplay_blocked = false;
                if *idx >= self.queue.len() {
                    return;
                }
                self.select_queue_index(
                    *idx,
                    PlaybackStatus::Loading,
                    position_secs,
                    duration_secs,
                );
                if let Some(cur_id) = self.current_track.as_ref().map(|t| t.id.clone()) {
                    self.record_session_id(&cur_id);
                }
                if self.is_shuffle_order_active() {
                    self.shuffle_cursor = self.shuffle_order.iter().position(|&i| i == *idx);
                }
            }
            PlayerCommand::ReplaceUpcoming { tracks } => {
                let Some(cur_idx) = self.queue_index.filter(|&i| i < self.queue.len()) else {
                    return;
                };
                let cur_id = self
                    .current_track
                    .as_ref()
                    .map(|t| t.id.trim().to_string())
                    .filter(|id| !id.is_empty())
                    .or_else(|| {
                        let qid = self.queue[cur_idx].id.trim();
                        (!qid.is_empty()).then(|| qid.to_string())
                    });

                let mut seen_ids = std::collections::HashSet::new();
                if let Some(ref cid) = cur_id {
                    seen_ids.insert(cid.clone());
                }
                let mut upcoming_radio: Vec<PlayerTrack> = Vec::with_capacity(tracks.len());
                for t in tracks {
                    let trimmed = t.id.trim();
                    if !trimmed.is_empty() && !seen_ids.insert(trimmed.to_string()) {
                        continue;
                    }
                    let mut item = t.clone();
                    item.origin = QueueItemOrigin::Manual;
                    upcoming_radio.push(item);
                }

                if self.is_shuffle_order_active() {
                    let cur_pos = self
                        .shuffle_cursor
                        .filter(|&p| p < self.shuffle_order.len())
                        .or_else(|| self.shuffle_order.iter().position(|&i| i == cur_idx))
                        .unwrap_or(0);
                    let mut rebuilt: Vec<PlayerTrack> =
                        Vec::with_capacity(cur_pos + 1 + upcoming_radio.len());
                    for &q_idx in &self.shuffle_order[..=cur_pos] {
                        if let Some(t) = self.queue.get(q_idx) {
                            rebuilt.push(t.clone());
                        }
                    }
                    let new_cur = rebuilt.len().saturating_sub(1);
                    for t in &upcoming_radio {
                        self.record_session_id(&t.id);
                    }
                    rebuilt.extend(upcoming_radio);
                    self.queue = rebuilt;
                    self.queue_index = Some(new_cur);
                    self.shuffle_order = (0..self.queue.len()).collect();
                    self.last_shuffle_order = self.shuffle_order.clone();
                    self.shuffle_cursor = Some(new_cur);
                } else {
                    self.queue.truncate(cur_idx + 1);
                    for t in &upcoming_radio {
                        self.record_session_id(&t.id);
                    }
                    self.queue.extend(upcoming_radio);
                    self.queue_index = Some(cur_idx);
                    if self.shuffle {
                        self.shuffle_order = (0..self.queue.len()).collect();
                        self.last_shuffle_order = self.shuffle_order.clone();
                        self.shuffle_cursor = Some(cur_idx);
                    }
                }

                self.clear_playback_source();
                self.begin_other_queue();
            }
            PlayerCommand::TogglePlayPause => {
                self.autoplay_blocked = false;
                match self.status {
                    PlaybackStatus::Playing => self.status = PlaybackStatus::Paused,
                    PlaybackStatus::Loading
                    | PlaybackStatus::Buffering
                    | PlaybackStatus::Recovering(_) => {
                        if self.current_track.is_some() {
                            self.status = PlaybackStatus::Paused;
                        }
                    }
                    PlaybackStatus::Paused => self.status = PlaybackStatus::Playing,
                    PlaybackStatus::Error(failure) => {
                        if self.current_track.is_some() && failure.action().is_some() {
                            self.status = PlaybackStatus::Recovering(Recovery::Retry);
                        }
                    }
                    PlaybackStatus::Idle => {
                        if self.current_track.is_some() {
                            self.status = PlaybackStatus::Loading;
                        } else if !self.queue.is_empty() {
                            self.select_queue_index(
                                0,
                                PlaybackStatus::Loading,
                                position_secs,
                                duration_secs,
                            );
                            self.sync_shuffle_order();
                        }
                    }
                }
            }
            PlayerCommand::Next => {
                self.autoplay_blocked = false;
                if let Some(cur) = self.current_track.as_ref() {
                    let track_id = cur.id.clone();
                    let effective_dur = if *duration_secs > 0.0 {
                        *duration_secs
                    } else {
                        cur.duration_secs.map(f64::from).unwrap_or(0.0)
                    };
                    let skip_threshold = effective_dur.min(30.0).min(effective_dur * 0.30);
                    if effective_dur > 5.0 && *position_secs < skip_threshold {
                        Self::record_recent_id(
                            &mut self.recent_skipped_ids,
                            &track_id,
                            MAX_RECENT_ENDLESS_IDS,
                        );
                    } else {
                        Self::record_recent_id(
                            &mut self.recent_played_ids,
                            &track_id,
                            MAX_RECENT_ENDLESS_IDS,
                        );
                    }
                    self.record_session_id(&track_id);
                }
                self.advance_next(false, position_secs, duration_secs);
            }
            PlayerCommand::TrackEnded => {
                self.autoplay_blocked = false;
                if let Some(cur) = self.current_track.as_ref() {
                    let track_id = cur.id.clone();
                    Self::record_recent_id(
                        &mut self.recent_played_ids,
                        &track_id,
                        MAX_RECENT_ENDLESS_IDS,
                    );
                    self.record_session_id(&track_id);
                }
                self.advance_next(true, position_secs, duration_secs);
            }
            PlayerCommand::Previous => {
                self.autoplay_blocked = false;
                if self.queue.is_empty() {
                    return;
                }
                if *position_secs > 3.0 {
                    *position_secs = 0.0;
                    return;
                }
                if self.is_shuffle_order_active() {
                    let cur_pos = self.shuffle_cursor.unwrap_or(0);
                    if cur_pos > 0 {
                        let next_pos = cur_pos - 1;
                        let target = self.shuffle_order[next_pos];
                        self.shuffle_cursor = Some(next_pos);
                        self.select_queue_index(
                            target,
                            PlaybackStatus::Loading,
                            position_secs,
                            duration_secs,
                        );
                    } else if self.repeat == RepeatMode::All {
                        let last_pos = self.shuffle_order.len() - 1;
                        let target = self.shuffle_order[last_pos];
                        self.shuffle_cursor = Some(last_pos);
                        self.select_queue_index(
                            target,
                            PlaybackStatus::Loading,
                            position_secs,
                            duration_secs,
                        );
                    } else {
                        *position_secs = 0.0;
                    }
                    return;
                }
                let cur = self.queue_index.unwrap_or(0);
                if cur > 0 {
                    self.select_queue_index(
                        cur - 1,
                        PlaybackStatus::Loading,
                        position_secs,
                        duration_secs,
                    );
                } else if self.repeat == RepeatMode::All {
                    let last = self.queue.len() - 1;
                    self.select_queue_index(
                        last,
                        PlaybackStatus::Loading,
                        position_secs,
                        duration_secs,
                    );
                } else {
                    *position_secs = 0.0;
                }
            }
            PlayerCommand::Seek(secs) => {
                if !secs.is_finite() {
                    return;
                }
                self.seek_revision = self.seek_revision.wrapping_add(1);
                *position_secs = if *duration_secs > 0.0 {
                    secs.clamp(0.0, *duration_secs)
                } else {
                    secs.max(0.0)
                };
            }
            PlayerCommand::SetVolume(volume) => {
                if !volume.is_finite() {
                    return;
                }
                let clamped = volume.clamp(0.0, 1.0);
                self.volume = clamped;
                if clamped > 0.0 {
                    self.muted = false;
                }
            }
            PlayerCommand::ToggleMute => {
                self.muted = !self.muted;
            }
            PlayerCommand::ToggleShuffle => {
                self.shuffle = !self.shuffle;
                self.sync_shuffle_order();
            }
            PlayerCommand::CycleRepeat => {
                self.repeat = self.repeat.cycle();
            }
            PlayerCommand::EnqueueNext(track) => {
                if self.queue.is_empty() {
                    self.source_album_id = None;
                    self.queue.push(track.clone());
                    self.record_session_id(&track.id);
                    let keep_status = self.status.clone();
                    self.select_queue_index(0, keep_status, position_secs, duration_secs);
                    self.sync_shuffle_order();
                } else if self.current_track.is_none() {
                    self.clear_album_source_if_mismatched(track);
                    self.queue.insert(0, track.clone());
                    self.record_session_id(&track.id);
                    let keep_status = self.status.clone();
                    self.select_queue_index(0, keep_status, position_secs, duration_secs);
                    self.sync_shuffle_order();
                } else {
                    let was_shuffle_active = self.is_shuffle_order_active();
                    self.clear_album_source_if_mismatched(track);
                    let insert_at = self.enqueue_next_index();
                    self.queue.insert(insert_at, track.clone());
                    self.record_session_id(&track.id);
                    if was_shuffle_active {
                        for entry in &mut self.shuffle_order {
                            if *entry >= insert_at {
                                *entry += 1;
                            }
                        }
                        let insert_pos = self
                            .shuffle_cursor
                            .map_or(0, |c| (c + 1).min(self.shuffle_order.len()));
                        self.shuffle_order.insert(insert_pos, insert_at);
                        self.last_shuffle_order = self.shuffle_order.clone();
                    } else if self.shuffle {
                        self.sync_shuffle_order();
                    }
                }
            }
            PlayerCommand::EnqueueLast(track) => {
                let was_empty = self.queue.is_empty();
                let was_shuffle_active = self.is_shuffle_order_active();
                if was_empty {
                    self.source_album_id = None;
                } else {
                    self.clear_album_source_if_mismatched(track);
                }
                let insert_pos = self.enqueue_last_index(track.origin == QueueItemOrigin::Endless);
                self.queue.insert(insert_pos, track.clone());
                self.record_session_id(&track.id);
                if was_empty || self.current_track.is_none() {
                    let idx = if was_empty { 0 } else { insert_pos };
                    let keep_status = self.status.clone();
                    self.select_queue_index(idx, keep_status, position_secs, duration_secs);
                    self.sync_shuffle_order();
                } else if was_shuffle_active {
                    for entry in &mut self.shuffle_order {
                        if *entry >= insert_pos {
                            *entry += 1;
                        }
                    }
                    let shuffle_insert_pos = if track.origin == QueueItemOrigin::Endless {
                        self.shuffle_order.len()
                    } else {
                        let upcoming_start = self.shuffle_cursor.map_or(0, |c| c + 1);
                        self.shuffle_order
                            .iter()
                            .enumerate()
                            .skip(upcoming_start)
                            .find_map(|(pos, &q_idx)| {
                                self.queue
                                    .get(q_idx)
                                    .is_some_and(|t| t.origin == QueueItemOrigin::Endless)
                                    .then_some(pos)
                            })
                            .unwrap_or(self.shuffle_order.len())
                    };
                    self.shuffle_order.insert(shuffle_insert_pos, insert_pos);
                    self.last_shuffle_order = self.shuffle_order.clone();
                } else if self.shuffle {
                    self.sync_shuffle_order();
                }
            }
            PlayerCommand::EnqueueNextBatch(tracks) => {
                if tracks.is_empty() {
                    return;
                }
                if self.queue.is_empty() {
                    self.source_album_id = None;
                    for t in tracks {
                        self.record_session_id(&t.id);
                        self.queue.push(t.clone());
                    }
                    let keep_status = self.status.clone();
                    self.select_queue_index(0, keep_status, position_secs, duration_secs);
                    if self.shuffle {
                        self.shuffle_order = (0..self.queue.len()).collect();
                        self.last_shuffle_order = self.shuffle_order.clone();
                        self.shuffle_cursor = Some(0);
                    } else {
                        self.sync_shuffle_order();
                    }
                } else if self.current_track.is_none() {
                    let was_shuffle_active = self.is_shuffle_order_active();
                    for t in tracks {
                        self.clear_album_source_if_mismatched(t);
                    }
                    let count = tracks.len();
                    self.queue.splice(0..0, tracks.iter().cloned());
                    for t in tracks {
                        self.record_session_id(&t.id);
                    }
                    let keep_status = self.status.clone();
                    self.select_queue_index(0, keep_status, position_secs, duration_secs);
                    if was_shuffle_active {
                        for entry in &mut self.shuffle_order {
                            *entry += count;
                        }
                        self.shuffle_order.splice(0..0, 0..count);
                        self.shuffle_cursor = Some(0);
                        self.last_shuffle_order = self.shuffle_order.clone();
                    } else if self.shuffle {
                        self.shuffle_order = (0..self.queue.len()).collect();
                        self.last_shuffle_order = self.shuffle_order.clone();
                        self.shuffle_cursor = Some(0);
                    } else {
                        self.sync_shuffle_order();
                    }
                } else {
                    let was_shuffle_active = self.is_shuffle_order_active();
                    for t in tracks {
                        self.clear_album_source_if_mismatched(t);
                    }
                    let count = tracks.len();
                    let insert_at = self.enqueue_next_index();
                    self.queue.splice(insert_at..insert_at, tracks.iter().cloned());
                    for t in tracks {
                        self.record_session_id(&t.id);
                    }
                    if was_shuffle_active {
                        for entry in &mut self.shuffle_order {
                            if *entry >= insert_at {
                                *entry += count;
                            }
                        }
                        let insert_pos = self
                            .shuffle_cursor
                            .map_or(0, |c| (c + 1).min(self.shuffle_order.len()));
                        self.shuffle_order
                            .splice(insert_pos..insert_pos, insert_at..(insert_at + count));
                        self.last_shuffle_order = self.shuffle_order.clone();
                    } else if self.shuffle {
                        self.sync_shuffle_order();
                    }
                }
            }
            PlayerCommand::EnqueueLastBatch(tracks) => {
                if tracks.is_empty() {
                    return;
                }
                let was_empty = self.queue.is_empty();
                let was_shuffle_active = self.is_shuffle_order_active();
                if was_empty {
                    self.source_album_id = None;
                } else {
                    for t in tracks {
                        self.clear_album_source_if_mismatched(t);
                    }
                }
                let all_endless = tracks.iter().all(|t| t.origin == QueueItemOrigin::Endless);
                let insert_pos = self.enqueue_last_index(all_endless);
                let count = tracks.len();
                self.queue.splice(insert_pos..insert_pos, tracks.iter().cloned());
                for t in tracks {
                    self.record_session_id(&t.id);
                }
                if was_empty {
                    let keep_status = self.status.clone();
                    self.select_queue_index(0, keep_status, position_secs, duration_secs);
                    if self.shuffle {
                        self.shuffle_order = (0..self.queue.len()).collect();
                        self.last_shuffle_order = self.shuffle_order.clone();
                        self.shuffle_cursor = Some(0);
                    } else {
                        self.sync_shuffle_order();
                    }
                } else if self.current_track.is_none() {
                    let keep_status = self.status.clone();
                    self.select_queue_index(insert_pos, keep_status, position_secs, duration_secs);
                    self.sync_shuffle_order();
                } else if was_shuffle_active {
                    for entry in &mut self.shuffle_order {
                        if *entry >= insert_pos {
                            *entry += count;
                        }
                    }
                    let shuffle_insert_pos = if all_endless {
                        self.shuffle_order.len()
                    } else {
                        let upcoming_start = self.shuffle_cursor.map_or(0, |c| c + 1);
                        self.shuffle_order
                            .iter()
                            .enumerate()
                            .skip(upcoming_start)
                            .find_map(|(pos, &q_idx)| {
                                self.queue
                                    .get(q_idx)
                                    .is_some_and(|t| t.origin == QueueItemOrigin::Endless)
                                    .then_some(pos)
                            })
                            .unwrap_or(self.shuffle_order.len())
                    };
                    self.shuffle_order.splice(
                        shuffle_insert_pos..shuffle_insert_pos,
                        insert_pos..(insert_pos + count),
                    );
                    self.last_shuffle_order = self.shuffle_order.clone();
                } else if self.shuffle {
                    self.sync_shuffle_order();
                }
            }
            PlayerCommand::RemoveFromQueue(idx) => {
                self.remove_queue_index(*idx, position_secs, duration_secs);
            }
            PlayerCommand::MoveQueueItem { from, to } => {
                self.move_queue_item(*from, *to);
            }
            PlayerCommand::RemoveTrackFromQueue(track_id) => {
                let trimmed = track_id.trim();
                if trimmed.is_empty() {
                    return;
                }
                let matches_id = |t: &PlayerTrack| {
                    (!t.id.is_empty() && t.id == trimmed)
                        || t.discovery_track_id
                            .as_deref()
                            .is_some_and(|did| !did.is_empty() && did == trimmed)
                };
                let matching = self.copies_of(trimmed);
                if matching.is_empty() {
                    if self.current_track.as_ref().is_some_and(matches_id) {
                        self.clear_playback(position_secs, duration_secs);
                    }
                    return;
                }
                // Phase 1: remove all non-current duplicates in descending order so the active
                // track advances at most once and never lands on another copy of the dropped ID.
                let cur_initial = self.queue_index;
                for idx in matching.into_iter().rev() {
                    if Some(idx) != cur_initial {
                        self.remove_queue_index(idx, position_secs, duration_secs);
                    }
                }
                // Phase 2: remove the (possibly shifted) active track last.
                if let Some(cur) = self.queue_index {
                    if self.queue.get(cur).is_some_and(matches_id) {
                        self.remove_queue_index(cur, position_secs, duration_secs);
                    }
                }
            }
            PlayerCommand::RemoveUpcomingTrackFromQueue(track_id) => {
                self.remove_upcoming_track_from_queue(track_id, position_secs, duration_secs);
            }
            PlayerCommand::ClearQueue => {
                self.begin_other_queue();
                self.clear_playback(position_secs, duration_secs);
            }
            PlayerCommand::ClearUpNext => {
                self.clear_up_next();
                if let Some(preview) = self.preview.as_mut() {
                    preview.clear();
                }
            }
            PlayerCommand::RestoreToQueue(cut) => {
                self.restore_cut(cut, position_secs, duration_secs);
                if cut.behind.is_some() && self.can_restore(cut) {
                    self.preview = cut.behind.as_deref().cloned();
                }
            }
            PlayerCommand::ReleaseEndless(hold) => {
                self.release_endless(*hold);
            }
            PlayerCommand::SetOfflineOnly(enabled) => {
                self.offline_only = *enabled;
                if !*enabled {
                    self.forget_failure(PlaybackFailure::OfflineOnly);
                }
            }
            PlayerCommand::SetReplayGainMode(mode) => {
                self.replay_gain_mode = *mode;
            }
            PlayerCommand::SetReplayGainPreampDb(preamp_db) => {
                self.replay_gain_preamp_db = sanitize_preamp_db(*preamp_db);
            }
            PlayerCommand::SetEndless(enabled) => {
                self.endless = *enabled;
                if !*enabled {
                    self.discard_generated();
                }
            }
            PlayerCommand::SetEndlessFeel(feel) => {
                self.endless_feel = *feel;
            }
            PlayerCommand::AppendEndless {
                tracks,
                expected_generation,
            } => {
                if *expected_generation != self.queue_generation || !self.endless {
                    return;
                }
                self.endless_loading = false;
                if tracks.is_empty() {
                    return;
                }
                let start_len = self.queue.len();
                for track in tracks {
                    let mut item = track.clone();
                    item.origin = QueueItemOrigin::Endless;
                    self.record_session_id(&item.id);
                    self.queue.push(item);
                }
                if self.shuffle {
                    if self.shuffle_order.is_empty() || self.shuffle_order.len() != start_len {
                        self.sync_shuffle_order();
                    } else {
                        self.shuffle_order.extend(start_len..self.queue.len());
                        if self.shuffle_cursor.is_none() {
                            self.shuffle_cursor = self
                                .queue_index
                                .and_then(|q| self.shuffle_order.iter().position(|&i| i == q));
                        }
                        self.last_shuffle_order = self.shuffle_order.clone();
                    }
                }
            }
            PlayerCommand::RefreshEndless => {
                self.discard_generated();
            }
            PlayerCommand::PromoteToManual(idx) => {
                if self.is_shuffle_order_active() {
                    if let Some(track) = self.queue.get_mut(*idx) {
                        track.origin = QueueItemOrigin::Manual;
                        if self.queue_index == Some(*idx) {
                            if let Some(ref mut cur) = self.current_track {
                                cur.origin = QueueItemOrigin::Manual;
                            }
                        } else if let Some(from_pos) =
                            self.shuffle_order.iter().position(|&i| i == *idx)
                        {
                            let upcoming_start = self.shuffle_cursor.map_or(0, |c| c + 1);
                            if from_pos >= upcoming_start {
                                if let Some(first_endless_pos) = self.shuffle_order
                                    [upcoming_start..from_pos]
                                    .iter()
                                    .position(|&q_idx| {
                                        self.queue
                                            .get(q_idx)
                                            .is_some_and(|t| t.origin == QueueItemOrigin::Endless)
                                    })
                                    .map(|offset| upcoming_start + offset)
                                {
                                    self.move_queue_item(from_pos, first_endless_pos);
                                }
                            }
                        }
                    }
                } else if let Some(track) = self.queue.get_mut(*idx) {
                    track.origin = QueueItemOrigin::Manual;
                    if self.queue_index == Some(*idx) {
                        if let Some(ref mut cur) = self.current_track {
                            cur.origin = QueueItemOrigin::Manual;
                        }
                    } else if self.queue_index.is_none_or(|cur| *idx > cur) {
                        let upcoming_start = self.queue_index.map_or(0, |cur| cur + 1);
                        if let Some(first_endless) = self.queue[upcoming_start..*idx]
                            .iter()
                            .position(|t| t.origin == QueueItemOrigin::Endless)
                            .map(|offset| upcoming_start + offset)
                        {
                            self.move_queue_item(*idx, first_endless);
                        }
                    }
                }
            }
            PlayerCommand::SetEndlessLoading(loading) => {
                self.endless_loading = *loading;
            }
        }
    }

    /// Advances to the next track after an Endless EOF refill without double-recording
    /// play/skip history for the already-completed track.
    pub fn advance_after_endless_append(
        &mut self,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) -> bool {
        if !self.has_next_track() {
            return false;
        }
        self.advance_next(false, position_secs, duration_secs);
        true
    }

    /// Moves a queued track from `from` to `to` in display coordinates (`0..len`) while preserving
    /// `queue_index` and `shuffle_order` invariants cleanly. Under active shuffle, this reorders
    /// `shuffle_order` directly without mutating the underlying linear `queue`. Moving an `Endless`
    /// track upward so that it lands before any `Manual` upcoming track (or into/before the
    /// `Up Next` boundary) promotes it to `QueueItemOrigin::Manual`.
    pub fn move_queue_item(&mut self, from: usize, to: usize) {
        if self.is_shuffle_order_active() {
            let len = self.shuffle_order.len();
            if from >= len || to >= len || from == to {
                return;
            }
            let moved_q_idx = self.shuffle_order.remove(from);
            let moved_was_endless = self
                .queue
                .get(moved_q_idx)
                .is_some_and(|t| t.origin == QueueItemOrigin::Endless);
            self.shuffle_order.insert(to, moved_q_idx);

            if let Some(cur) = self.shuffle_cursor {
                self.shuffle_cursor = Some(if cur == from {
                    to
                } else if from < cur && cur <= to {
                    cur - 1
                } else if to <= cur && cur < from {
                    cur + 1
                } else {
                    cur
                });
            }

            if moved_was_endless && to < from {
                let upcoming_start = self.shuffle_cursor.map_or(0, |c| c + 1);
                let landed_before_manual = self.shuffle_order.iter().skip(to + 1).any(|&q_idx| {
                    self.queue
                        .get(q_idx)
                        .is_some_and(|t| t.origin == QueueItemOrigin::Manual)
                });
                if landed_before_manual || to < upcoming_start {
                    if let Some(track) = self.queue.get_mut(moved_q_idx) {
                        track.origin = QueueItemOrigin::Manual;
                    }
                    if self.queue_index == Some(moved_q_idx) {
                        if let Some(ref mut cur) = self.current_track {
                            cur.origin = QueueItemOrigin::Manual;
                        }
                    }
                }
            }

            self.last_shuffle_order = self.shuffle_order.clone();
            return;
        }

        if from >= self.queue.len() || to >= self.queue.len() || from == to {
            return;
        }
        let moved_was_endless = self.queue[from].origin == QueueItemOrigin::Endless;
        let track = self.queue.remove(from);
        self.queue.insert(to, track);

        if let Some(cur) = self.queue_index {
            self.queue_index = Some(if cur == from {
                to
            } else if from < cur && cur <= to {
                cur - 1
            } else if to <= cur && cur < from {
                cur + 1
            } else {
                cur
            });
        }

        if moved_was_endless && to < from {
            let upcoming_start = self.queue_index.map_or(0, |c| c + 1);
            let landed_before_manual = self
                .queue
                .iter()
                .skip(to + 1)
                .any(|t| t.origin == QueueItemOrigin::Manual);
            if landed_before_manual || to < upcoming_start {
                self.queue[to].origin = QueueItemOrigin::Manual;
                if self.queue_index == Some(to) {
                    if let Some(ref mut cur) = self.current_track {
                        cur.origin = QueueItemOrigin::Manual;
                    }
                }
            }
        }

        if self.shuffle {
            self.sync_shuffle_order();
        }
    }

    /// Removes every non-current occurrence of `track_id` from the queue without
    /// interrupting or advancing the currently active track.
    /// Returns `true` if at least one queue entry was removed.
    fn remove_upcoming_track_from_queue(
        &mut self,
        track_id: &str,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) -> bool {
        let trimmed = track_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        let matches_id = |t: &PlayerTrack| {
            (!t.id.is_empty() && t.id == trimmed)
                || t.discovery_track_id
                    .as_deref()
                    .is_some_and(|did| !did.is_empty() && did == trimmed)
        };
        let cur_initial = self.queue_index;
        let matching: Vec<usize> = self
            .queue
            .iter()
            .enumerate()
            .filter_map(|(i, t)| (Some(i) != cur_initial && matches_id(t)).then_some(i))
            .collect();
        if matching.is_empty() {
            return false;
        }
        for idx in matching.into_iter().rev() {
            self.remove_queue_index(idx, position_secs, duration_secs);
        }
        true
    }

    fn remove_queue_index(
        &mut self,
        idx: usize,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) {
        if idx >= self.queue.len() {
            return;
        }
        let had_shuffle_order = self.is_shuffle_order_active();
        let shuffle_next_after_removal = if had_shuffle_order && self.queue_index == Some(idx) {
            let cur_pos = self.shuffle_cursor.unwrap_or(0);
            let orig_target = if cur_pos + 1 < self.shuffle_order.len() {
                Some(self.shuffle_order[cur_pos + 1])
            } else if self.repeat == RepeatMode::All {
                self.shuffle_order.iter().copied().find(|&i| i != idx)
            } else {
                None
            };
            orig_target.map(|orig| if orig > idx { orig - 1 } else { orig })
        } else {
            None
        };

        self.queue.remove(idx);
        if self.queue.is_empty() {
            self.clear_playback(position_secs, duration_secs);
            return;
        }

        // Preserve existing shuffle order and history in place instead of reshuffling already-played tracks.
        if had_shuffle_order {
            self.shuffle_order.retain(|&i| i != idx);
            for entry in &mut self.shuffle_order {
                if *entry > idx {
                    *entry -= 1;
                }
            }
        }

        let Some(cur) = self.queue_index else {
            if had_shuffle_order {
                self.shuffle_cursor = None;
            } else {
                self.sync_shuffle_order();
            }
            return;
        };

        if idx < cur {
            self.queue_index = Some(cur - 1);
        } else if idx == cur {
            self.autoplay_blocked = false;
            let next_status = if self.status.is_active() {
                PlaybackStatus::Loading
            } else if matches!(self.status, PlaybackStatus::Error(_)) {
                PlaybackStatus::Paused
            } else {
                self.status.clone()
            };
            let target_idx = if had_shuffle_order {
                shuffle_next_after_removal.filter(|&t| t < self.queue.len())
            } else if idx < self.queue.len() {
                Some(idx)
            } else if self.repeat == RepeatMode::All {
                Some(0)
            } else {
                None
            };
            if let Some(next_idx) = target_idx {
                self.select_queue_index(next_idx, next_status, position_secs, duration_secs);
            } else {
                // Removed the last track under Repeat::Off / Repeat::One: stop cleanly
                // without jumping backwards or unexpectedly auto-playing an earlier track.
                self.current_track = None;
                self.queue_index = None;
                self.status = PlaybackStatus::Idle;
                *position_secs = 0.0;
                *duration_secs = 0.0;
            }
        }

        if had_shuffle_order {
            self.shuffle_cursor = self
                .queue_index
                .and_then(|q| self.shuffle_order.iter().position(|&i| i == q));
            self.last_shuffle_order = self.shuffle_order.clone();
        } else {
            self.sync_shuffle_order();
        }
    }

    fn advance_next(
        &mut self,
        obey_repeat_one: bool,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) {
        if self.queue.is_empty() {
            return;
        }
        if obey_repeat_one && self.repeat == RepeatMode::One && self.current_track.is_some() {
            *position_secs = 0.0;
            self.status = PlaybackStatus::Loading;
            return;
        }
        if self.is_shuffle_order_active() {
            match self.shuffle_cursor {
                Some(cur) if cur + 1 < self.shuffle_order.len() => {
                    let next_pos = cur + 1;
                    let target = self.shuffle_order[next_pos];
                    self.shuffle_cursor = Some(next_pos);
                    self.select_queue_index(
                        target,
                        PlaybackStatus::Loading,
                        position_secs,
                        duration_secs,
                    );
                }
                None => {
                    let target = self.shuffle_order[0];
                    self.shuffle_cursor = Some(0);
                    self.select_queue_index(
                        target,
                        PlaybackStatus::Loading,
                        position_secs,
                        duration_secs,
                    );
                }
                Some(_) if self.repeat == RepeatMode::All => {
                    let target = self.shuffle_order[0];
                    self.shuffle_cursor = Some(0);
                    self.select_queue_index(
                        target,
                        PlaybackStatus::Loading,
                        position_secs,
                        duration_secs,
                    );
                }
                Some(_) => self.end_of_queue(position_secs, *duration_secs),
            }
            return;
        }
        match self.queue_index {
            Some(cur) if cur + 1 < self.queue.len() => {
                self.select_queue_index(
                    cur + 1,
                    PlaybackStatus::Loading,
                    position_secs,
                    duration_secs,
                );
            }
            None => {
                self.select_queue_index(0, PlaybackStatus::Loading, position_secs, duration_secs);
            }
            Some(_) if self.repeat == RepeatMode::All => {
                self.select_queue_index(0, PlaybackStatus::Loading, position_secs, duration_secs);
            }
            Some(_) => self.end_of_queue(position_secs, *duration_secs),
        }
    }

    fn end_of_queue(&mut self, position_secs: &mut f64, duration_secs: f64) {
        *position_secs = duration_secs;
        self.status = PlaybackStatus::Paused;
        if let Some(preview) = self.preview.as_mut() {
            preview.ended = true;
        }
    }

    fn start_queue(
        &mut self,
        tracks: &[PlayerTrack],
        start_index: usize,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) {
        self.autoplay_blocked = false;
        if tracks.is_empty() {
            self.begin_other_queue();
            self.clear_playback(position_secs, duration_secs);
            return;
        }
        self.begin_other_queue();
        if !self.queue_ids_match(tracks) {
            self.clear_playback_source();
        }
        let idx = start_index.min(tracks.len() - 1);
        self.queue = tracks.to_vec();
        for t in tracks {
            self.record_session_id(&t.id);
        }
        self.record_session_id(&tracks[idx].id);
        self.select_queue_index(idx, PlaybackStatus::Loading, position_secs, duration_secs);
        self.sync_shuffle_order();
    }

    fn shuffled_start(&self, tracks: &[PlayerTrack]) -> usize {
        let eligible: Vec<usize> = tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| (t.origin != QueueItemOrigin::Endless).then_some(i))
            .collect();
        let pick_seed = splitmix64(
            shuffle_entropy_u64()
                ^ self.shuffle_nonce.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (tracks.len() as u64),
        );
        if eligible.is_empty() {
            (pick_seed as usize) % tracks.len()
        } else {
            eligible[(pick_seed as usize) % eligible.len()]
        }
    }

    fn sync_shuffle_order(&mut self) {
        if self.queue.is_empty() {
            self.shuffle_order.clear();
            self.last_shuffle_order.clear();
            self.shuffle_cursor = None;
            return;
        }
        if !self.shuffle {
            if !self.shuffle_order.is_empty() {
                self.last_shuffle_order = std::mem::take(&mut self.shuffle_order);
            }
            self.shuffle_cursor = None;
            return;
        }
        let len = self.queue.len();
        let previous_order = if !self.shuffle_order.is_empty() {
            self.shuffle_order.clone()
        } else {
            self.last_shuffle_order.clone()
        };
        let current = self.queue_index.filter(|&i| i < len);
        let mut manual_others: Vec<usize> = Vec::with_capacity(len);
        let mut endless_others: Vec<usize> = Vec::new();
        for i in 0..len {
            if Some(i) == current {
                continue;
            }
            if self.queue[i].origin == QueueItemOrigin::Endless {
                endless_others.push(i);
            } else {
                manual_others.push(i);
            }
        }

        self.shuffle_nonce = self.shuffle_nonce.wrapping_add(1);
        let mut seed = (len as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ self.shuffle_nonce.wrapping_mul(0xBF58_476D_1CE4_E5B9)
            ^ shuffle_entropy_u64()
            ^ 0xA076_1D64_78BD_642F;
        for track in &self.queue {
            for b in track.id.bytes().chain(track.title.bytes()) {
                seed = seed.wrapping_mul(0x517C_C1B7_2722_0A95) ^ u64::from(b);
            }
        }

        let fisher_yates = |slice: &mut [usize], rng: &mut u64| {
            let mut i = slice.len();
            while i > 1 {
                i -= 1;
                *rng = splitmix64(*rng);
                let j = (*rng as usize) % (i + 1);
                slice.swap(i, j);
            }
        };
        let build_order = |cur: Option<usize>, manual: &[usize], endless: &[usize]| -> Vec<usize> {
            let mut out = Vec::with_capacity(len);
            if let Some(c) = cur {
                out.push(c);
            }
            out.extend_from_slice(manual);
            out.extend_from_slice(endless);
            out
        };

        fisher_yates(&mut manual_others, &mut seed);
        let mut candidate = build_order(current, &manual_others, &endless_others);
        if manual_others.len() >= 2 && candidate == previous_order {
            seed = splitmix64(seed ^ 0x94D0_49BB_1331_11EB);
            fisher_yates(&mut manual_others, &mut seed);
            candidate = build_order(current, &manual_others, &endless_others);
            if candidate == previous_order {
                manual_others.swap(0, 1);
                candidate = build_order(current, &manual_others, &endless_others);
            }
        }

        self.shuffle_order = candidate;
        self.last_shuffle_order = self.shuffle_order.clone();
        self.shuffle_cursor = current.map(|_| 0);
    }

    fn select_queue_index(
        &mut self,
        index: usize,
        next_status: PlaybackStatus,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) {
        if let Some(track) = self.queue.get(index).cloned() {
            let dur = track.duration_secs.map(f64::from).unwrap_or(0.0);
            self.queue_index = Some(index);
            self.current_track = Some(track);
            *position_secs = 0.0;
            *duration_secs = dur;
            self.status = next_status;
        }
    }

    fn clear_playback(&mut self, position_secs: &mut f64, duration_secs: &mut f64) {
        self.bump_queue_generation();
        self.endless_loading = false;
        self.queue.clear();
        self.queue_index = None;
        self.current_track = None;
        self.shuffle_order.clear();
        self.last_shuffle_order.clear();
        self.shuffle_cursor = None;
        self.autoplay_blocked = false;
        self.clear_playback_source();
        *position_secs = 0.0;
        *duration_secs = 0.0;
        self.status = PlaybackStatus::Idle;
    }

    /// The song that plays, the queue, and the queue that waits behind New picks.
    fn all_songs(&mut self) -> impl Iterator<Item = &mut PlayerTrack> {
        let waiting = self.preview.as_mut().map(Preview::tracks_mut).into_iter().flatten();
        self.current_track.iter_mut().chain(&mut self.queue).chain(waiting)
    }

    /// Applies curation mutations (`starred`, `rating`, discovery promotion) to `current_track`
    /// and every matching item in `queue`. Empty `song_id` values are safely ignored.
    pub fn apply_curation_update(
        &mut self,
        song_id: &str,
        starred: Option<bool>,
        rating: Option<u8>,
        promoted_discovery: bool,
    ) {
        if song_id.trim().is_empty() {
            return;
        }
        let update_one = |t: &mut PlayerTrack| {
            let matches = (!t.id.is_empty() && t.id == song_id)
                || t.discovery_track_id
                    .as_deref()
                    .is_some_and(|did| !did.is_empty() && did == song_id);
            if !matches {
                return;
            }
            t.set_marks(starred, rating);
            if promoted_discovery {
                t.is_discovery = false;
                t.days_remaining = None;
            }
        };
        self.all_songs().for_each(update_one);
    }

    /// The library knows what another device did not tell about a song.
    pub fn tell_untold(&mut self, known: &PlayerTrack) {
        for track in self.queue.iter_mut().chain(&mut self.current_track) {
            if track.id == known.id {
                track.fill_marks(known.told_heart(), known.told_stars());
            }
        }
    }

    /// Clears `discovery_track_id` on matching tracks ONLY after server/outbox confirmation
    /// succeeds, so optimistic Keep / Favorite & Keep rollbacks can always match on
    /// `discovery_track_id` even when `song_id` is empty.
    pub fn finalize_promoted_discovery(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
    ) {
        let has_song = !song_id.trim().is_empty();
        let has_disc = discovery_track_id.is_some_and(|d| !d.trim().is_empty());
        if !has_song && !has_disc {
            return;
        }
        let finalize_one = |t: &mut PlayerTrack| {
            let matches = (has_song && !t.id.is_empty() && t.id == song_id)
                || (has_disc
                    && t.discovery_track_id
                        .as_deref()
                        .is_some_and(|did| Some(did) == discovery_track_id));
            if !matches {
                return;
            }
            t.is_discovery = false;
            t.discovery_track_id = None;
            t.days_remaining = None;
        };
        self.all_songs().for_each(finalize_one);
    }

    /// Restores discovery staging metadata on matching tracks when an optimistic Keep or
    /// Favorite & Keep mutation fails and must be rolled back.
    pub fn restore_discovery_state(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
        days_remaining: Option<u32>,
        is_seasonal: bool,
    ) {
        let has_song = !song_id.trim().is_empty();
        let has_disc = discovery_track_id.is_some_and(|d| !d.trim().is_empty());
        if !has_song && !has_disc {
            return;
        }
        let restore_one = |t: &mut PlayerTrack| {
            let matches = (has_song && !t.id.is_empty() && t.id == song_id)
                || (has_disc
                    && t.discovery_track_id
                        .as_deref()
                        .is_some_and(|did| Some(did) == discovery_track_id));
            if !matches {
                return;
            }
            t.is_discovery = true;
            t.is_seasonal = is_seasonal;
            if let Some(did) = discovery_track_id.filter(|d| !d.trim().is_empty()) {
                t.discovery_track_id = Some(did.to_string());
            }
            t.days_remaining = days_remaining;
        };
        self.all_songs().for_each(restore_one);
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn shuffle_entropy_u64() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        #[wasm_bindgen::prelude::wasm_bindgen]
        extern "C" {
            #[wasm_bindgen(js_namespace = Math)]
            fn random() -> f64;
            #[wasm_bindgen(js_namespace = Date)]
            fn now() -> f64;
        }
        let r = (random() * (u64::MAX as f64)) as u64;
        let t = now().to_bits();
        splitmix64(r ^ t.rotate_left(17))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let nanos = chrono::Utc::now()
            .timestamp_nanos_opt()
            .map(|n| n as u64)
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis() as u64);
        splitmix64(nanos)
    }
}

/// Apply a Connect seek to the mirrored clock and return the same target in milliseconds.
/// Run the local state transition so a seek also invalidates pending lyric highlights.
pub fn apply_remote_seek(
    mut state: Signal<PlayerState>,
    mut position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    requested_secs: f64,
) -> Option<u64> {
    if !requested_secs.is_finite() {
        return None;
    }
    let mut position = *position_secs.peek();
    let mut duration = *duration_secs.peek();
    state.write().apply_local_command(
        &PlayerCommand::Seek(requested_secs),
        &mut position,
        &mut duration,
    );
    position_secs.set(position);
    Some((position * 1000.0).round() as u64)
}

/// Shared Dioxus context exposing reactive playback state, isolated high-frequency clock
/// signals (`position_secs` / `duration_secs`), and command dispatch.
#[derive(Clone, Copy)]
pub struct PlayerContext {
    state: Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    offline_only: Memo<bool>,
    dispatcher: Callback<PlayerCommand>,
    queue_notices: Option<(crate::Notices, Signal<Option<String>>)>,
}

impl PlayerContext {
    /// `offline_only` is the [`use_offline_only_memo`] memo over the same `state`.
    pub fn new(
        state: Signal<PlayerState>,
        position_secs: Signal<f64>,
        duration_secs: Signal<f64>,
        offline_only: Memo<bool>,
        dispatcher: Callback<PlayerCommand>,
    ) -> Self {
        Self {
            state,
            position_secs,
            duration_secs,
            offline_only,
            dispatcher,
            queue_notices: None,
        }
    }

    /// Underlying state signal for platform backends (`web`, `desktop`) to push
    /// track, queue, status, or Connect device updates.
    pub fn state_signal(&self) -> Signal<PlayerState> {
        self.state
    }

    /// Dedicated high-frequency playback position signal (isolated from `PlayerState`
    /// so progress ticks only re-render scrubbers and timestamp labels).
    pub fn position_signal(&self) -> Signal<f64> {
        self.position_secs
    }

    /// Dedicated track duration signal in seconds.
    pub fn duration_signal(&self) -> Signal<f64> {
        self.duration_secs
    }

    /// Updates playback progress clock without notifying `PlayerState` subscribers.
    pub fn set_progress(&mut self, position: f64, duration: f64) {
        if position.is_finite() {
            self.position_secs.set(position.max(0.0));
        }
        if duration.is_finite() {
            self.duration_secs.set(duration.max(0.0));
        }
    }

    /// Returns a cloned snapshot of the current playback state, subscribing the caller.
    pub fn snapshot(&self) -> PlayerState {
        self.state.read().clone()
    }

    pub fn current_track(&self) -> Option<PlayerTrack> {
        self.state.read().current_track.clone()
    }

    pub fn status(&self) -> PlaybackStatus {
        self.state.read().status.clone()
    }

    pub fn is_playing(&self) -> bool {
        self.state.read().status.is_playing()
    }

    pub fn is_track_playing(&self, track_id: &str) -> bool {
        let s = self.state.read();
        s.current_track
            .as_ref()
            .is_some_and(|t| t.id == track_id && s.status.is_playing())
    }

    pub fn is_track_current(&self, track_id: &str) -> bool {
        self.state
            .read()
            .current_track
            .as_ref()
            .is_some_and(|t| t.id == track_id)
    }

    pub fn queue(&self) -> Vec<PlayerTrack> {
        self.state.read().queue.clone()
    }

    pub fn queue_len(&self) -> usize {
        self.state.read().queue.len()
    }

    pub fn queue_index(&self) -> Option<usize> {
        self.state.read().queue_index
    }

    pub fn position_secs(&self) -> f64 {
        *self.position_secs.read()
    }

    pub fn duration_secs(&self) -> f64 {
        *self.duration_secs.read()
    }

    pub fn volume(&self) -> f32 {
        self.state.read().volume
    }

    pub fn muted(&self) -> bool {
        self.state.read().muted
    }

    pub fn shuffle(&self) -> bool {
        self.state.read().shuffle
    }

    pub fn repeat(&self) -> RepeatMode {
        self.state.read().repeat
    }

    pub fn offline_only(&self) -> bool {
        *self.offline_only.read()
    }

    pub fn active_device_name(&self) -> Option<String> {
        self.state.read().active_device_name.clone()
    }

    pub fn remote_device_id(&self) -> Option<String> {
        self.state.read().remote_device_id.clone()
    }

    pub fn remote_device_name(&self) -> Option<String> {
        self.state.read().remote_device_name.clone()
    }

    pub fn is_remote_controlled(&self) -> bool {
        self.state.read().remote_device_id.is_some()
    }

    pub fn autoplay_blocked(&self) -> bool {
        self.state.read().autoplay_blocked
    }

    pub fn set_autoplay_blocked(&self, blocked: bool) {
        let mut state = self.state;
        if state.peek().autoplay_blocked != blocked {
            state.write().autoplay_blocked = blocked;
        }
    }

    /// Sets the originating mix slug and/or playlist ID for the current playback queue.
    pub fn set_playback_source(&self, mix_slug: Option<String>, playlist_id: Option<String>) {
        let mut state = self.state;
        let (target_mix, target_playlist) = if state.peek().remote_device_id.is_some() {
            (None, None)
        } else {
            (mix_slug, playlist_id)
        };
        let changed = {
            let s = state.peek();
            s.source_mix_slug != target_mix
                || s.source_playlist_id != target_playlist
                || s.source_album_id.is_some()
        };
        if changed {
            let mut s = state.write();
            s.source_mix_slug = target_mix;
            s.source_playlist_id = target_playlist;
            s.source_album_id = None;
        }
    }

    /// Marks the active local queue as originating from an album (used by `ReplayGainMode::Auto`).
    pub fn set_album_source(&self, album_id: Option<String>) {
        let mut state = self.state;
        let target_album = if state.peek().remote_device_id.is_some() {
            None
        } else {
            album_id.map(|id| id.trim().to_string()).filter(|id| !id.is_empty())
        };
        let changed = state.peek().source_album_id != target_album;
        if changed {
            let mut s = state.write();
            s.source_album_id = target_album;
            if s.source_album_id.is_some() {
                s.source_mix_slug = None;
                s.source_playlist_id = None;
            }
        }
    }

    /// Returns the currently active mix slug while playback is playing or loading.
    pub fn active_mix_slug(&self) -> Option<String> {
        self.state.read().active_mix_slug().map(str::to_string)
    }

    /// Returns the currently active playlist ID while playback is playing or loading.
    pub fn active_playlist_id(&self) -> Option<String> {
        self.state.read().active_playlist_id().map(str::to_string)
    }

    pub fn dispatch(&self, command: PlayerCommand) {
        if command.chooses_music() {
            self.music_chosen();
        }
        self.dispatcher.call(command);
    }

    /// Something else plays from now on. Every start passes here: through `dispatch`, or directly
    /// where a device takes over a queue that another one sent.
    pub fn music_chosen(&self) {
        *MUSIC_CHOICES.write() += 1;
        if self.state.peek().remote_device_id.is_some() {
            DEVICE_MUSIC.write().chosen_from_here(chrono::Utc::now().timestamp_millis());
        }
    }

    /// Changes with every choice of the listener and with the device that plays. Songs that are
    /// still being collected for a press are void once it differs: compare it before and after.
    pub fn music_choice(&self) -> (u64, Option<String>) {
        (MUSIC_CHOICES(), self.remote_device_id())
    }

    pub fn play_track(&self, track: PlayerTrack) {
        self.dispatch(PlayerCommand::PlayTrack(track));
    }

    pub fn play_track_with_autoplay(&self, track: PlayerTrack, autoplay: bool) {
        self.dispatch(PlayerCommand::LoadQueue {
            tracks: vec![track],
            start_index: 0,
            start_position_ms: 0,
            autoplay,
        });
    }

    pub fn play_queue(&self, tracks: Vec<PlayerTrack>, start_index: usize) {
        self.dispatch(PlayerCommand::PlayQueue {
            tracks,
            start_index,
        });
    }

    pub fn play_queue_with_autoplay(
        &self,
        tracks: Vec<PlayerTrack>,
        start_index: usize,
        autoplay: bool,
    ) {
        self.dispatch(PlayerCommand::LoadQueue {
            tracks,
            start_index,
            start_position_ms: 0,
            autoplay,
        });
    }

    pub fn resume_collection(&self, tracks: Vec<PlayerTrack>, point: &shared::resume::ResumePoint) {
        let ids = tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>();
        let (start_index, start_position_ms) = point.target(&ids);
        self.dispatch(PlayerCommand::LoadQueue {
            tracks,
            start_index,
            start_position_ms,
            autoplay: true,
        });
    }

    /// Jumps to `index` in the existing queue without reshuffling or clearing playback source.
    pub fn select_queue_index(&self, index: usize) {
        self.dispatch(PlayerCommand::SelectQueueIndex(index));
    }

    pub fn play_all(&self, tracks: Vec<PlayerTrack>) {
        self.dispatch(PlayerCommand::PlayCollection { tracks, shuffle: false });
    }

    /// Starts `tracks` in shuffled mode while preserving the original linear collection order.
    pub fn play_queue_shuffled(&self, tracks: Vec<PlayerTrack>) {
        self.dispatch(PlayerCommand::PlayCollection { tracks, shuffle: true });
    }

    /// Replaces upcoming tracks after the currently active track without restarting playback.
    pub fn replace_upcoming(&self, tracks: Vec<PlayerTrack>) {
        self.dispatch(PlayerCommand::ReplaceUpcoming { tracks });
    }

    pub fn toggle_play_pause(&self) {
        self.dispatch(PlayerCommand::TogglePlayPause);
    }

    /// Runs the button of a failed song. A press that comes too late, because the song already
    /// plays again or another one was chosen, does nothing.
    pub fn recover_playback(&self, action: FailureAction) {
        let offered = self
            .state
            .peek()
            .playback_notice()
            .and_then(PlaybackNotice::failure)
            .and_then(PlaybackFailure::action);
        if offered != Some(action) || action == FailureAction::OpenSettings {
            return;
        }
        // Past `dispatch`: the same song once more is no new choice of music.
        if action == FailureAction::GoOnline {
            self.dispatcher.call(PlayerCommand::SetOfflineOnly(false));
            // Elsewhere the switch only takes the reason away. Here it is part of one attempt.
            let mut state = self.state;
            state.write().status = PlaybackStatus::Error(PlaybackFailure::OfflineOnly);
        }
        self.dispatcher.call(PlayerCommand::TogglePlayPause);
    }

    pub fn next(&self) {
        self.dispatch(PlayerCommand::Next);
    }

    pub fn track_ended(&self) {
        self.dispatch(PlayerCommand::TrackEnded);
    }

    pub fn previous(&self) {
        self.dispatch(PlayerCommand::Previous);
    }

    pub fn seek(&self, position_secs: f64) {
        self.dispatch(PlayerCommand::Seek(position_secs));
    }

    pub fn set_volume(&self, volume: f32) {
        self.dispatch(PlayerCommand::SetVolume(volume));
    }

    pub fn toggle_mute(&self) {
        self.dispatch(PlayerCommand::ToggleMute);
    }

    pub fn toggle_shuffle(&self) {
        self.dispatch(PlayerCommand::ToggleShuffle);
    }

    pub fn cycle_repeat(&self) {
        self.dispatch(PlayerCommand::CycleRepeat);
    }

    pub fn with_queue_notices(
        mut self,
        notices: crate::Notices,
        controlled_device: Signal<Option<String>>,
    ) -> Self {
        self.queue_notices = Some((notices, controlled_device));
        self
    }

    /// Only a listener's enqueue action needs feedback. Connect replay uses raw dispatch,
    /// and remote controllers acknowledge the command when their transport accepts it.
    fn enqueue(&self, command: PlayerCommand) {
        if let Some((notices, controlled_device)) = self.queue_notices {
            if controlled_device.peek().is_none() {
                notices.queue_action(&command);
            }
        }
        self.dispatch(command);
    }

    pub fn enqueue_next(&self, track: PlayerTrack) {
        self.enqueue(PlayerCommand::EnqueueNext(track));
    }

    pub fn enqueue_last(&self, track: PlayerTrack) {
        self.enqueue(PlayerCommand::EnqueueLast(track));
    }

    pub fn enqueue_next_batch(&self, tracks: Vec<PlayerTrack>) {
        if tracks.is_empty() {
            return;
        }
        self.enqueue(PlayerCommand::EnqueueNextBatch(tracks));
    }

    pub fn enqueue_last_batch(&self, tracks: Vec<PlayerTrack>) {
        if tracks.is_empty() {
            return;
        }
        self.enqueue(PlayerCommand::EnqueueLastBatch(tracks));
    }

    /// Removes one copy. The result puts it back, unless another device plays.
    pub fn remove_from_queue(&self, index: usize) -> Option<QueueCut> {
        self.take_out(vec![index], PlayerCommand::RemoveFromQueue(index))
    }

    /// Keeps the current song and drops everything after it.
    pub fn clear_up_next(&self) -> Option<QueueCut> {
        let (upcoming, behind) = {
            let state = self.state.peek();
            (state.upcoming_indices(), state.preview.clone().map(Box::new))
        };
        let mut cut = self.take_out(upcoming, PlayerCommand::ClearUpNext)?;
        cut.behind = behind;
        cut.hold = self.state.peek().newest_hold();
        Some(cut)
    }

    /// Returns where the first of the songs stands again.
    pub fn restore_to_queue(&self, cut: QueueCut) -> Option<usize> {
        let ids = || -> Vec<String> {
            let state = self.state.peek();
            state.queue.iter().map(|t| t.id.clone()).collect()
        };
        let before = ids();
        self.dispatch(PlayerCommand::RestoreToQueue(Box::new(cut)));
        let after = ids();
        let same = before.iter().zip(&after).take_while(|(a, b)| a == b).count();
        (after.len() > before.len()).then_some(same)
    }

    pub fn release_endless(&self, hold: EndlessHold) {
        let waits = {
            let state = self.state.peek();
            state.endless_held() && state.remote_device_id.is_none()
        };
        if waits {
            self.dispatch(PlayerCommand::ReleaseEndless(hold));
        }
    }

    fn take_out(&self, indices: Vec<usize>, command: PlayerCommand) -> Option<QueueCut> {
        let cut = self.state.peek().cut(indices);
        self.dispatch(command);
        self.state.peek().seal(cut)
    }

    /// Dispatches a queue reorder command so audio engines stay synchronized.
    pub fn move_queue_item(&self, from: usize, to: usize) {
        self.dispatch(PlayerCommand::MoveQueueItem { from, to });
    }

    /// Atomically removes every occurrence of `track_id` from the playback queue.
    /// When `track_id` is the active track, removing it immediately advances to the next
    /// queued track (or stops cleanly if it was the last track under `Repeat::Off`).
    pub fn remove_track_from_queue(&self, track_id: &str) -> Option<QueueCut> {
        if track_id.is_empty() {
            return None;
        }
        let copies = self.state.peek().copies_of(track_id);
        self.take_out(
            copies,
            PlayerCommand::RemoveTrackFromQueue(track_id.to_string()),
        )
    }

    pub fn set_offline_only(&self, enabled: bool) {
        // The switch counts as a choice of music, and that would leave it paused.
        if enabled {
            clip::leave_clip();
        }
        self.dispatch(PlayerCommand::SetOfflineOnly(enabled));
    }

    pub fn replay_gain_mode(&self) -> ReplayGainMode {
        self.state.read().replay_gain_mode
    }

    pub fn replay_gain_preamp_db(&self) -> f32 {
        self.state.read().replay_gain_preamp_db
    }

    pub fn set_replay_gain_mode(&self, mode: ReplayGainMode) {
        self.dispatch(PlayerCommand::SetReplayGainMode(mode));
    }

    pub fn set_replay_gain_preamp_db(&self, preamp_db: f32) {
        self.dispatch(PlayerCommand::SetReplayGainPreampDb(preamp_db));
    }

    pub fn endless(&self) -> bool {
        self.state.read().endless
    }

    pub fn endless_feel(&self) -> EndlessFeel {
        self.state.read().endless_feel
    }

    pub fn endless_loading(&self) -> bool {
        self.state.read().endless_loading
    }

    pub fn set_endless(&self, enabled: bool) {
        self.dispatch(PlayerCommand::SetEndless(enabled));
    }

    pub fn set_endless_feel(&self, feel: EndlessFeel) {
        self.dispatch(PlayerCommand::SetEndlessFeel(feel));
    }

    pub fn refresh_endless(&self) {
        self.dispatch(PlayerCommand::RefreshEndless);
    }

    pub fn append_endless(&self, tracks: Vec<PlayerTrack>, expected_generation: u64) {
        self.dispatch(PlayerCommand::AppendEndless {
            tracks,
            expected_generation,
        });
    }

    pub fn promote_to_manual(&self, index: usize) {
        self.dispatch(PlayerCommand::PromoteToManual(index));
    }

    pub fn set_endless_loading(&self, loading: bool) {
        self.dispatch(PlayerCommand::SetEndlessLoading(loading));
    }
}

/// Access the active `PlayerContext`. Panics if no provider is mounted.
pub fn use_player() -> PlayerContext {
    use_context::<PlayerContext>()
}

/// Try to access the active `PlayerContext` without panicking if absent.
pub fn try_use_player() -> Option<PlayerContext> {
    try_use_context::<PlayerContext>()
}

/// Offline-only flag derived from `PlayerState`. The memo only notifies readers when the
/// flag itself flips, so `offline_only()` readers ignore other playback state writes.
pub fn use_offline_only_memo(state: Signal<PlayerState>) -> Memo<bool> {
    use_memo(move || state.read().offline_only)
}

/// Provider component wired by a platform backend (`web` HTML5 Audio or `desktop` `libmpv`).
#[component]
pub fn PlayerProvider(
    state: Signal<PlayerState>,
    position_secs: Signal<f64>,
    duration_secs: Signal<f64>,
    on_command: Callback<PlayerCommand>,
    children: Element,
) -> Element {
    let offline_only = use_offline_only_memo(state);
    use_context_provider(|| {
        PlayerContext::new(
            state,
            position_secs,
            duration_secs,
            offline_only,
            on_command,
        )
    });
    rsx! { {children} }
}

/// Self-contained local provider for previews, tests, and offline/noop shells.
/// Applies all commands deterministically to local reactive state and clock signals.
#[component]
pub fn LocalPlayerProvider(
    #[props(default)] initial_state: Option<PlayerState>,
    children: Element,
) -> Element {
    let initial_dur = initial_state
        .as_ref()
        .and_then(|s| s.current_track.as_ref())
        .and_then(|t| t.duration_secs)
        .map(f64::from)
        .unwrap_or(0.0);

    let mut state = use_signal(move || initial_state.clone().unwrap_or_default());
    let mut position_secs = use_signal(|| 0.0f64);
    let mut duration_secs = use_signal(move || initial_dur);
    let offline_only = use_offline_only_memo(state);

    let dispatcher = use_callback(move |cmd: PlayerCommand| {
        let mut pos = *position_secs.peek();
        let mut dur = *duration_secs.peek();
        let (prev_pos, prev_dur) = (pos, dur);
        state.write().apply_local_command(&cmd, &mut pos, &mut dur);
        if (pos - prev_pos).abs() > f64::EPSILON {
            position_secs.set(pos);
        }
        if (dur - prev_dur).abs() > f64::EPSILON {
            duration_secs.set(dur);
        }
    });

    use_context_provider(|| {
        PlayerContext::new(
            state,
            position_secs,
            duration_secs,
            offline_only,
            dispatcher,
        )
    });
    rsx! { {children} }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, duration_secs: u32) -> PlayerTrack {
        PlayerTrack {
            id: id.to_string(),
            title: format!("Track {id}"),
            artist: "Artist".to_string(),
            duration_secs: Some(duration_secs),
            ..Default::default()
        }
    }

    #[test]
    fn member_remote_only_controls_the_same_local_song_and_queue_position() {
        let mut state = PlayerState::default();
        state.hydrate_restored_session(
            vec![track("song", 180), track("song", 180)],
            1,
            PlaybackStatus::Playing,
        );
        let command = MemberCommand {
            song_id: "song".into(),
            queue_index: 1,
            playing: true,
            action: MemberAction::Pause,
        };
        let press = |state: &PlayerState| local_member_action(state, 30., 180., command.clone());
        assert_eq!(press(&state), Some(PlayerCommand::TogglePlayPause));
        assert_eq!(local_member_action(&state, 180., 180., command.clone()), None);
        state.queue_index = Some(0);
        assert_eq!(press(&state), None);
        state.queue_index = Some(1);
        state.remote_device_id = Some("kitchen".into());
        assert_eq!(press(&state), None);
        state.remote_device_id = None;
        state.offline_only = true;
        assert_eq!(press(&state), None);
        state.offline_only = false;
        for status in [PlaybackStatus::Idle, PlaybackStatus::Loading, PlaybackStatus::Buffering] {
            state.status = status;
            assert!(!can_share_playback(&state, 30., 180.));
        }
        state.status = PlaybackStatus::Paused;
        assert!(can_share_playback(&state, 30., 180.));
        assert_eq!(press(&state), None, "a second pause must not start playback");
        state.autoplay_blocked = true;
        assert!(!can_share_playback(&state, 30., 180.));
    }

    #[test]
    fn shortcut_can_update_the_current_track_inside_an_if_let() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let song = track("s1", 180);
            let player = PlayerContext::new(
                Signal::new(PlayerState {
                    current_track: Some(song.clone()),
                    queue: vec![song],
                    ..Default::default()
                }),
                Signal::new(0.0),
                Signal::new(180.0),
                Memo::new(|| false),
                Callback::new(|_| ()),
            );
            if let Some(track) = player.current_track() {
                player.state_signal().write().apply_curation_update(
                    &track.id,
                    Some(true),
                    Some(5),
                    false,
                );
            }
            assert!(player.current_track().unwrap().starred);
            assert!(player.state_signal().peek().queue[0].starred);
        });
    }

    /// Whether `act` is a choice of the listener, in a queue of three songs that plays.
    fn chooses(act: impl FnOnce(PlayerContext)) -> bool {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut state = PlayerState::default();
            state.hydrate_restored_session(
                vec![track("a", 180), track("b", 180), track("c", 180)],
                1,
                PlaybackStatus::Playing,
            );
            let mut state = Signal::new(state);
            let player = PlayerContext::new(
                state,
                Signal::new(0.0),
                Signal::new(0.0),
                Memo::new(|| false),
                Callback::new(move |cmd: PlayerCommand| {
                    state.write().apply_local_command(&cmd, &mut 0.0, &mut 0.0);
                }),
            );
            let before = player.music_choice();
            act(player);
            player.music_choice() != before
        })
    }

    #[test]
    fn every_change_of_the_queue_is_a_choice_of_the_listener() {
        assert!(!chooses(|_| {}));
        assert!(chooses(|p| p.next()));
        assert!(chooses(|p| p.promote_to_manual(2)));
        assert!(chooses(|p| p.move_queue_item(2, 0)));
        assert!(chooses(|p| drop(p.clear_up_next())));
        assert!(chooses(|p| p.replace_upcoming(vec![track("d", 180)])));
        // The queue ends as it was, but a mix would still have come on top of a choice.
        assert!(chooses(|p| {
            p.enqueue_last(track("d", 180));
            p.remove_from_queue(3);
        }));
        let undone = std::cell::Cell::new(false);
        chooses(|p| {
            let cut = p.remove_from_queue(2).unwrap();
            let removed = p.music_choice();
            p.restore_to_queue(cut);
            undone.set(p.music_choice() != removed);
        });
        assert!(undone.get());
    }

    #[test]
    fn music_that_goes_on_or_pauses_by_itself_is_no_choice() {
        assert!(!chooses(|p| p.track_ended()));
        assert!(!chooses(|p| p.set_endless_loading(true)));
        chooses(|p| {
            let hold = p.clear_up_next().unwrap().hold().unwrap();
            let cleared = p.music_choice();
            p.dispatch(PlayerCommand::ReleaseEndless(hold));
            assert_eq!(p.music_choice(), cleared);
        });
        assert!(!chooses(|p| p.dispatch(PlayerCommand::SetEndlessFeel(EndlessFeel::Tight))));
        assert!(!chooses(|p| p.dispatch(PlayerCommand::RemoveUpcomingTrackFromQueue("c".into()))));
    }

    #[test]
    fn every_press_on_play_pause_skip_or_stop_is_a_choice() {
        // Media keys, a headset and the lock screen send these too.
        for command in [
            PlayerCommand::TogglePlayPause,
            PlayerCommand::Next,
            PlayerCommand::Previous,
            PlayerCommand::ClearQueue,
        ] {
            assert!(chooses(|p| p.dispatch(command.clone())), "{command:?}");
        }
        assert!(!chooses(|p| p.dispatch(PlayerCommand::Seek(20.0))));
        assert!(!chooses(|p| p.dispatch(PlayerCommand::SetVolume(0.2))));
    }

    #[test]
    fn a_choice_belongs_to_the_device_it_was_made_for() {
        let control = |player: PlayerContext, device: Option<&str>| {
            player.state_signal().write().remote_device_id = device.map(str::to_string);
        };
        assert!(chooses(|p| control(p, Some("kitchen"))));
        assert!(!chooses(|p| {
            control(p, Some("kitchen"));
            control(p, None);
        }));
    }

    #[test]
    fn music_started_on_the_device_under_control_is_a_choice() {
        let kitchen = |song: &str, seconds: i64| {
            let snapshot = serde_json::json!({
                "song_id": song, "is_playing": true, "position_ms": 0, "duration_ms": 180_000,
                "queue_song_ids": ["a", "b", song], "queue_index": 2, "volume": 1.0,
                "updated_at_unix": 1_700_000_000 + seconds,
            });
            ConnectDevice {
                device_id: "kitchen".into(),
                name: "Kitchen".into(),
                platform: shared::client::DevicePlatform::Web,
                is_active: true,
                last_seen_unix: 0,
                snapshot: Some(serde_json::from_value(snapshot).unwrap()),
            }
        };
        let control = |player: PlayerContext| {
            player.state_signal().write().remote_device_id = Some("kitchen".into());
            note_device_report(&kitchen("c", 0));
        };
        // `chooses` compares with the phone in hand, so the device is taken over before.
        let on_kitchen = |act: &dyn Fn(PlayerContext)| {
            let differs = std::cell::Cell::new(false);
            chooses(|p| {
                control(p);
                let before = p.music_choice();
                act(p);
                differs.set(p.music_choice() != before);
            });
            differs.get()
        };
        assert!(!on_kitchen(&|_| note_device_report(&kitchen("c", 20))));
        assert!(on_kitchen(&|_| note_device_report(&kitchen("other", 20))));
        let answer = std::cell::Cell::new(0);
        on_kitchen(&|p| {
            p.next();
            let pressed = p.music_choice().0;
            note_device_report(&kitchen("d", 20));
            answer.set(p.music_choice().0 - pressed);
        });
        assert_eq!(answer.get(), 0);
    }

    #[test]
    fn play_queue_clamps_start_index_and_sets_metadata() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 180), track("b", 240)],
                start_index: 99,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().unwrap().id, "b");
        assert_eq!(dur, 240.0);
        assert_eq!(state.status, PlaybackStatus::Loading);
    }

    #[test]
    fn track_ended_obeys_repeat_one_while_explicit_next_advances() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 200)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.repeat = RepeatMode::One;
        pos = 95.0;

        // TrackEnded restarts current track under RepeatMode::One
        state.apply_local_command(&PlayerCommand::TrackEnded, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.current_track.as_ref().unwrap().id, "a");
        assert_eq!(pos, 0.0);

        // Explicit Next skips past current track even under RepeatMode::One
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().unwrap().id, "b");
    }

    #[test]
    fn next_and_previous_respect_repeat_all_and_3s_restart_rule() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 200)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );

        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(1));

        // Past end with Repeat::Off pauses at end of duration
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert_eq!(pos, 200.0);

        // Previous when position > 3s restarts current track instead of skipping back
        state.apply_local_command(&PlayerCommand::Previous, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(pos, 0.0);

        // Previous at 0s moves back to first track
        state.apply_local_command(&PlayerCommand::Previous, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(0));

        // Repeat::All wraps around both directions
        state.apply_local_command(&PlayerCommand::CycleRepeat, &mut pos, &mut dur);
        assert_eq!(state.repeat, RepeatMode::All);
        state.apply_local_command(&PlayerCommand::Previous, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(1));
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(0));
    }

    #[test]
    fn enqueue_on_empty_queue_selects_track_without_autoplaying() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::EnqueueLast(track("a", 150)),
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.current_track.as_ref().unwrap().id, "a");
        assert_eq!(dur, 150.0);
        assert_eq!(state.status, PlaybackStatus::Idle);

        // TogglePlayPause starts the queued track cleanly
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Loading);
    }

    #[test]
    fn remove_from_queue_preserves_paused_state_and_stops_cleanly_at_end() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 120), track("c", 140)],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Paused;

        // Removing active track while Paused stays Paused (never auto-plays!)
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(1), &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().unwrap().id, "c");
        assert_eq!(state.status, PlaybackStatus::Paused);

        // Removing the last track under Repeat::Off stops cleanly instead of jumping back to "a"
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(1), &mut pos, &mut dur);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.queue_index, None);
        assert!(state.current_track.is_none());
        assert_eq!(state.status, PlaybackStatus::Idle);

        // Removing the last track under Repeat::All wraps cleanly to index 0
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 120)],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Playing;
        state.repeat = RepeatMode::All;
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(1), &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.current_track.as_ref().unwrap().id, "a");
        assert_eq!(state.status, PlaybackStatus::Loading);
    }

    #[test]
    fn toggle_play_pause_retries_errored_track_and_empty_song_id_is_ignored() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        let mut unindexed = track("", 120);
        unindexed.is_discovery = true;
        state.apply_local_command(&PlayerCommand::PlayTrack(unindexed), &mut pos, &mut dur);
        state.status = PlaybackStatus::Error(PlaybackFailure::Load);

        // A failed song starts again as a retry, a second press pauses it.
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Recovering(Recovery::Retry));
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Paused);

        // Empty song_id never mutates unindexed tracks
        state.apply_curation_update("", Some(true), Some(5), true);
        assert!(state.current_track.as_ref().unwrap().is_discovery);
        assert!(!state.current_track.as_ref().unwrap().starred);
    }

    #[test]
    fn shuffle_visits_every_track_preserving_current_and_supports_previous() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("a", 100),
                    track("b", 100),
                    track("c", 100),
                    track("d", 100),
                    track("e", 100),
                ],
                start_index: 2,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert!(state.shuffle);
        assert_eq!(state.current_track.as_ref().unwrap().id, "c");

        let mut visited = vec![state.current_track.as_ref().unwrap().id.clone()];
        for _ in 0..4 {
            state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
            visited.push(state.current_track.as_ref().unwrap().id.clone());
        }
        let unique: std::collections::HashSet<_> = visited.iter().cloned().collect();
        assert_eq!(
            unique.len(),
            5,
            "shuffle must visit all 5 unique tracks: {visited:?}"
        );

        // Next at end of shuffle with Repeat::Off pauses cleanly
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Paused);

        // Previous walks backwards through the shuffled order
        pos = 0.0;
        state.apply_local_command(&PlayerCommand::Previous, &mut pos, &mut dur);
        assert_eq!(state.current_track.as_ref().unwrap().id, visited[3]);
    }

    #[test]
    fn remote_seek_matches_the_mirrored_clock_and_ignores_invalid_targets() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let state = Signal::new(PlayerState::default());
            let position = Signal::new(4.9);
            let mut duration = Signal::new(30.0);
            let seek = move |secs| apply_remote_seek(state, position, duration, secs);
            assert_eq!(seek(f64::NAN), None);
            assert_eq!(seek(f64::INFINITY), None);
            assert_eq!(*position.peek(), 4.9);
            assert_eq!(state.peek().seek_revision, 0);

            assert_eq!(seek(5.1237), Some(5_124));
            assert_eq!(*position.peek(), 5.1237);
            assert_eq!(seek(99.0), Some(30_000));
            assert_eq!(*position.peek(), 30.0);
            assert_eq!(seek(-1.0), Some(0));
            assert_eq!(*position.peek(), 0.0);
            duration.set(0.0);
            assert_eq!(seek(8.0), Some(8_000));
            assert_eq!(*position.peek(), 8.0);
            assert_eq!(state.peek().seek_revision, 4);
        });
    }

    #[test]
    fn seek_and_volume_ignore_non_finite_and_clamp_safely() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayTrack(track("a", 120)),
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::Seek(42.0), &mut pos, &mut dur);
        assert_eq!(pos, 42.0);
        // Non-finite seek is ignored instead of resetting position to 0
        state.apply_local_command(&PlayerCommand::Seek(f64::NAN), &mut pos, &mut dur);
        assert_eq!(pos, 42.0);
        state.apply_local_command(&PlayerCommand::Seek(f64::INFINITY), &mut pos, &mut dur);
        assert_eq!(pos, 42.0);
        state.apply_local_command(&PlayerCommand::Seek(999.0), &mut pos, &mut dur);
        assert_eq!(pos, 120.0);
        state.apply_local_command(&PlayerCommand::Seek(-10.0), &mut pos, &mut dur);
        assert_eq!(pos, 0.0);

        state.apply_local_command(&PlayerCommand::SetVolume(0.4), &mut pos, &mut dur);
        state.apply_local_command(&PlayerCommand::ToggleMute, &mut pos, &mut dur);
        assert!(state.muted);
        // Non-finite volume is ignored without unmuting or resetting to 1.0
        state.apply_local_command(&PlayerCommand::SetVolume(f32::NAN), &mut pos, &mut dur);
        assert_eq!(state.volume, 0.4);
        assert!(state.muted);
        state.apply_local_command(&PlayerCommand::SetVolume(f32::INFINITY), &mut pos, &mut dur);
        assert_eq!(state.volume, 0.4);
        assert!(state.muted);

        // Valid finite volume unmutes and clamps
        state.apply_local_command(&PlayerCommand::SetVolume(2.5), &mut pos, &mut dur);
        assert_eq!(state.volume, 1.0);
        assert!(!state.muted);
    }

    #[test]
    fn load_queue_respects_autoplay_flag() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);

        state.apply_local_command(
            &PlayerCommand::LoadQueue {
                tracks: vec![track("a", 180), track("b", 210)],
                start_index: 1,
                start_position_ms: 0,
                autoplay: false,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));
        assert_eq!(dur, 210.0);

        state.apply_local_command(
            &PlayerCommand::LoadQueue {
                tracks: vec![track("a", 180), track("b", 210)],
                start_index: 0,
                start_position_ms: 0,
                autoplay: true,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.status, PlaybackStatus::Loading);
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("a"));
    }

    #[test]
    fn remove_from_queue_advances_on_drop_clears_error_and_respects_shuffle() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);

        // 1. Removing active playing track skips immediately to next and removes it from queue
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 120), track("b", 180), track("c", 200)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Playing;
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(0), &mut pos, &mut dur);
        assert_eq!(state.queue.len(), 2);
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));
        assert_eq!(state.status, PlaybackStatus::Loading);

        // 2. Removing an upcoming track leaves current playback undisturbed
        state.status = PlaybackStatus::Playing;
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(1), &mut pos, &mut dur);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));
        assert_eq!(state.status, PlaybackStatus::Playing);

        // 3. Removing an errored current track resets next track to Paused instead of carrying Error
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("x", 100), track("y", 150)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Error(PlaybackFailure::Load);
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(0), &mut pos, &mut dur);
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("y"));
        assert_eq!(state.status, PlaybackStatus::Paused);

        // 4. Removing current track under shuffle advances to next shuffled track, preserves
        // already-played shuffle history (does not replay played tracks), and stops cleanly at end.
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 100), track("c", 100), track("d", 100)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        let original_order_ids: Vec<String> = state
            .shuffle_order
            .iter()
            .map(|&i| state.queue[i].id.clone())
            .collect();
        // Advance through 2 tracks (keep them), then drop the 3rd track (cursor = 2).
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(
            state.current_track.as_ref().map(|t| t.id.as_str()),
            Some(original_order_ids[2].as_str())
        );
        state.status = PlaybackStatus::Playing;
        let dropped_idx = state.queue_index.unwrap();
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(dropped_idx), &mut pos, &mut dur);
        assert_eq!(
            state.current_track.as_ref().map(|t| t.id.as_str()),
            Some(original_order_ids[3].as_str())
        );
        assert_eq!(state.status, PlaybackStatus::Loading);
        assert!(!state.queue.iter().any(|t| t.id == original_order_ids[2]));
        // Advancing past the final shuffled track under Repeat::Off must stop, not replay 0 or 1.
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert_eq!(
            state.current_track.as_ref().map(|t| t.id.as_str()),
            Some(original_order_ids[3].as_str())
        );

        // 5. Atomic RemoveTrackFromQueue removes earlier duplicates before advancing active track.
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur); // shuffle off
        state.repeat = RepeatMode::All;
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 100), track("a", 100)],
                start_index: 2,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Playing;
        state.apply_local_command(
            &PlayerCommand::RemoveTrackFromQueue("a".into()),
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.queue[0].id, "b");
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));
        assert_eq!(state.status, PlaybackStatus::Loading);
    }

    #[test]
    fn optimistic_promotion_preserves_discovery_id_for_rollback_until_finalized() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        let mut unindexed = track("", 180);
        unindexed.is_discovery = true;
        unindexed.discovery_track_id = Some("disc-42".into());
        unindexed.days_remaining = Some(7);
        state.apply_local_command(&PlayerCommand::PlayTrack(unindexed), &mut pos, &mut dur);

        // Optimistic promotion marks non-discovery but keeps discovery_track_id intact.
        state.apply_curation_update("disc-42", Some(true), None, true);
        let cur = state.current_track.as_ref().unwrap();
        assert!(!cur.is_discovery);
        assert!(cur.starred);
        assert_eq!(cur.discovery_track_id.as_deref(), Some("disc-42"));
        assert_eq!(cur.days_remaining, None);

        // Rollback with empty song_id still matches via discovery_track_id.
        state.apply_curation_update("disc-42", Some(false), None, false);
        state.restore_discovery_state("", Some("disc-42"), Some(7), false);
        let cur = state.current_track.as_ref().unwrap();
        assert!(cur.is_discovery);
        assert!(!cur.starred);
        assert_eq!(cur.discovery_track_id.as_deref(), Some("disc-42"));
        assert_eq!(cur.days_remaining, Some(7));

        // Confirmed promotion clears discovery_track_id via finalize_promoted_discovery.
        state.apply_curation_update("disc-42", None, None, true);
        state.finalize_promoted_discovery("", Some("disc-42"));
        let cur = state.current_track.as_ref().unwrap();
        assert!(!cur.is_discovery);
        assert_eq!(cur.discovery_track_id, None);
        assert_eq!(cur.days_remaining, None);
    }

    #[test]
    fn move_queue_item_preserves_current_track_and_shuffle_order() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 100), track("c", 100), track("d", 100)],
                start_index: 1, // "b"
            },
            &mut pos,
            &mut dur,
        );

        // Move active item "b" from 1 to 3
        state.move_queue_item(1, 3);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c", "d", "b"]);
        assert_eq!(state.queue_index, Some(3));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));

        // Move "a" (index 0, before active 3) to index 2 (still before active 3)
        state.move_queue_item(0, 2);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "d", "a", "b"]);
        assert_eq!(state.queue_index, Some(3));

        // Move "c" (index 0) past active (index 3) -> active shifts left to 2
        state.move_queue_item(0, 3);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["d", "a", "b", "c"]);
        assert_eq!(state.queue_index, Some(2));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));

        // Move "c" (index 3) before active (index 2) to index 1 -> active shifts right to 3
        state.move_queue_item(3, 1);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["d", "c", "a", "b"]);
        assert_eq!(state.queue_index, Some(3));

        // Out-of-bounds or no-op moves do not panic or corrupt state
        state.move_queue_item(2, 2);
        state.move_queue_item(99, 0);
        assert_eq!(state.queue_index, Some(3));
    }

    #[test]
    fn move_queue_item_command_applies_via_local_command_dispatcher() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 120), track("c", 140)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Playing;
        state.apply_local_command(
            &PlayerCommand::MoveQueueItem { from: 2, to: 1 },
            &mut pos,
            &mut dur,
        );
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c", "b"]);
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("a"));
        assert_eq!(state.status, PlaybackStatus::Playing);
    }

    #[test]
    fn autoplay_blocked_resets_on_user_playback_transitions_and_preserves_on_prefs() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        assert!(!state.autoplay_blocked);

        // Hydrate restored session and simulate browser autoplay rejection
        state.shuffle = true;
        state.hydrate_restored_session(
            vec![track("a", 120), track("b", 180), track("c", 200)],
            1,
            PlaybackStatus::Paused,
        );
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));
        assert!(!state.autoplay_blocked);
        assert_eq!(state.shuffle_order.len(), 3);
        assert_eq!(state.shuffle_order[0], 1);

        state.autoplay_blocked = true;

        // Adjusting volume or mute does not dismiss the blocked banner prematurely
        state.apply_local_command(&PlayerCommand::SetVolume(0.5), &mut pos, &mut dur);
        assert!(state.autoplay_blocked);
        state.apply_local_command(&PlayerCommand::ToggleMute, &mut pos, &mut dur);
        assert!(state.autoplay_blocked);

        // TogglePlayPause resumes and clears autoplay_blocked
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert!(!state.autoplay_blocked);
        assert_eq!(state.status, PlaybackStatus::Playing);

        // PlayTrack, PlayQueue, LoadQueue, Next, Previous, ClearQueue all clear autoplay_blocked
        for cmd in [
            PlayerCommand::PlayTrack(track("x", 100)),
            PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 120)],
                start_index: 0,
            },
            PlayerCommand::LoadQueue {
                tracks: vec![track("a", 100), track("b", 120)],
                start_index: 0,
                start_position_ms: 0,
                autoplay: false,
            },
            PlayerCommand::Next,
            PlayerCommand::Previous,
            PlayerCommand::ClearQueue,
        ] {
            state.autoplay_blocked = true;
            state.apply_local_command(&cmd, &mut pos, &mut dur);
            assert!(
                !state.autoplay_blocked,
                "expected autoplay_blocked to clear on {cmd:?}"
            );
        }

        // Removing the active track clears autoplay_blocked
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 100), track("b", 120)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Paused;
        state.autoplay_blocked = true;
        state.apply_local_command(&PlayerCommand::RemoveFromQueue(0), &mut pos, &mut dur);
        assert!(!state.autoplay_blocked);
    }

    #[test]
    fn toggle_play_pause_transitions_loading_and_buffering_to_paused() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (42.0, 180.0);

        // Loading with an active track -> Paused (preserving position and clearing autoplay_blocked)
        state.hydrate_restored_session(vec![track("a", 180)], 0, PlaybackStatus::Loading);
        state.autoplay_blocked = true;
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert!(!state.autoplay_blocked);
        assert_eq!(pos, 42.0);

        // Buffering with an active track -> Paused (preserving position and clearing autoplay_blocked)
        state.status = PlaybackStatus::Buffering;
        state.autoplay_blocked = true;
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert!(!state.autoplay_blocked);
        assert_eq!(pos, 42.0);

        // Loading/Buffering without a current track does not invent a Paused trackless state
        let mut empty = PlayerState {
            status: PlaybackStatus::Loading,
            ..Default::default()
        };
        empty.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(empty.status, PlaybackStatus::Loading);

        empty.status = PlaybackStatus::Buffering;
        empty.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(empty.status, PlaybackStatus::Buffering);
    }

    #[test]
    fn playback_source_tracks_active_mix_and_clears_on_new_queue_or_clear() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);

        let mix_tracks = vec![track("m1", 180), track("m2", 200)];
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: mix_tracks.clone(),
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.source_mix_slug = Some("rainy_day".to_string());
        state.source_playlist_id = Some("pl-42".to_string());

        // Active while Loading or Playing
        assert_eq!(state.status, PlaybackStatus::Loading);
        assert_eq!(state.active_mix_slug(), Some("rainy_day"));
        assert_eq!(state.active_playlist_id(), Some("pl-42"));

        state.status = PlaybackStatus::Playing;
        assert_eq!(state.active_mix_slug(), Some("rainy_day"));
        assert_eq!(state.active_playlist_id(), Some("pl-42"));

        // Rests when Paused (keeps stored source for resume)
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(state.status, PlaybackStatus::Paused);
        assert_eq!(state.active_mix_slug(), None);
        assert_eq!(state.active_playlist_id(), None);
        assert_eq!(state.source_mix_slug.as_deref(), Some("rainy_day"));

        // Resuming restores active mix & playlist
        state.apply_local_command(&PlayerCommand::TogglePlayPause, &mut pos, &mut dur);
        assert_eq!(state.active_mix_slug(), Some("rainy_day"));

        // Jumping inside the exact same queue preserves source
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: mix_tracks,
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.active_mix_slug(), Some("rainy_day"));
        assert_eq!(state.active_playlist_id(), Some("pl-42"));

        // Starting a different queue clears source
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("other", 150)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.source_mix_slug, None);
        assert_eq!(state.source_playlist_id, None);

        // PlayTrack and ClearQueue both clear source
        state.source_mix_slug = Some("spring".to_string());
        state.apply_local_command(&PlayerCommand::PlayTrack(track("solo", 90)), &mut pos, &mut dur);
        assert_eq!(state.source_mix_slug, None);

        state.source_mix_slug = Some("autumn".to_string());
        state.apply_local_command(&PlayerCommand::ClearQueue, &mut pos, &mut dur);
        assert_eq!(state.source_mix_slug, None);
        assert_eq!(state.source_playlist_id, None);
    }

    #[test]
    fn enqueueing_different_album_clears_album_source_for_auto_replaygain() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        let mut t1 = track("t1", 180);
        t1.album = Some("OutRun".to_string());
        let mut t2 = track("t2", 200);
        t2.album = Some("OutRun".to_string());
        let mut other = track("t3", 190);
        other.album = Some("Discovery".to_string());

        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![t1.clone()],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.source_album_id = Some("al-outrun".to_string());
        assert!(state.is_album_context());

        // Enqueueing another track from the same album preserves album context.
        state.apply_local_command(&PlayerCommand::EnqueueLast(t2), &mut pos, &mut dur);
        assert_eq!(state.source_album_id.as_deref(), Some("al-outrun"));
        assert!(state.is_album_context());

        // Enqueueing a track from a different album clears album context.
        state.apply_local_command(&PlayerCommand::EnqueueNext(other), &mut pos, &mut dur);
        assert_eq!(state.source_album_id, None);
        assert!(!state.is_album_context());
    }

    #[test]
    fn has_next_track_matches_linear_shuffle_and_repeat_modes() {
        let mut state = PlayerState::default();
        let mut pos = 0.0;
        let mut dur = 0.0;
        assert!(!state.has_next_track());

        // Single track cannot advance to a distinct next track even under RepeatMode::All.
        state.apply_local_command(&PlayerCommand::PlayTrack(track("a", 180)), &mut pos, &mut dur);
        assert!(!state.has_next_track());
        state.repeat = RepeatMode::All;
        assert!(!state.has_next_track());
        state.repeat = RepeatMode::Off;

        // Multi-track linear queue.
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 180), track("b", 200)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        assert!(state.has_next_track());
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert!(!state.has_next_track());
        state.repeat = RepeatMode::One;
        assert!(!state.has_next_track());
        state.repeat = RepeatMode::All;
        assert!(state.has_next_track());

        // Shuffle mode respects shuffle_cursor and RepeatMode::All.
        state.repeat = RepeatMode::Off;
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert!(state.has_next_track());
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert!(!state.has_next_track());
        state.repeat = RepeatMode::All;
        assert!(state.has_next_track());
    }

    #[test]
    fn append_endless_preserves_shuffle_order_without_reshuffling() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("m1", 180),
                    track("m2", 180),
                    track("m3", 180),
                    track("m4", 180),
                ],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        let original_order = state.shuffle_order.clone();
        let gen = state.queue_generation;

        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 200), track("e2", 210)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );

        assert_eq!(state.queue.len(), 6);
        assert_eq!(state.queue[4].origin, QueueItemOrigin::Endless);
        assert_eq!(state.queue[5].origin, QueueItemOrigin::Endless);
        let mut expected_order = original_order;
        expected_order.extend([4, 5]);
        assert_eq!(state.shuffle_order, expected_order);
        assert!(state.session_history_ids.contains(&"e1".to_string()));
        assert!(state.session_history_ids.contains(&"e2".to_string()));
    }

    #[test]
    fn stale_append_endless_with_mismatched_generation_is_discarded() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(&PlayerCommand::PlayTrack(track("a", 180)), &mut pos, &mut dur);
        let old_gen = state.queue_generation;

        state.apply_local_command(&PlayerCommand::PlayTrack(track("b", 180)), &mut pos, &mut dur);
        assert_ne!(state.queue_generation, old_gen);

        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("stale", 200)],
                expected_generation: old_gen,
            },
            &mut pos,
            &mut dur,
        );

        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.queue[0].id, "b");
    }

    #[test]
    fn set_endless_false_strips_unplayed_endless_while_preserving_manual_tracks() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("m1", 180), track("m2", 180)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 200), track("e2", 210)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.queue.len(), 4);

        let gen_before = state.queue_generation;
        state.apply_local_command(&PlayerCommand::SetEndless(false), &mut pos, &mut dur);
        assert!(!state.endless);
        assert_ne!(state.queue_generation, gen_before);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["m1", "m2"]);

        // Also verify in shuffle mode that shuffle_order drops Endless indices cleanly without reshuffling.
        state.apply_local_command(&PlayerCommand::SetEndless(true), &mut pos, &mut dur);
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        let before_shuffle = state.shuffle_order.clone();
        let gen2 = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e3", 200), track("e4", 210)],
                expected_generation: gen2,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::SetEndless(false), &mut pos, &mut dur);
        assert_eq!(state.shuffle_order, before_shuffle);
    }

    #[test]
    fn move_queue_item_promotes_endless_moved_into_up_next_to_manual() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("cur", 180), track("m1", 180)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 200), track("e2", 200)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.queue[2].origin, QueueItemOrigin::Endless);

        // Move e1 (index 2) above m1 (index 1) -> lands before Manual upcoming track -> promoted.
        state.apply_local_command(
            &PlayerCommand::MoveQueueItem { from: 2, to: 1 },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.queue[1].id, "e1");
        assert_eq!(state.queue[1].origin, QueueItemOrigin::Manual);
        assert_eq!(state.queue[2].id, "m1");
        assert_eq!(state.queue[2].origin, QueueItemOrigin::Manual);
        assert_eq!(state.queue[3].id, "e2");
        assert_eq!(state.queue[3].origin, QueueItemOrigin::Endless);

        // Explicit PromoteToManual works on remaining Endless item.
        state.apply_local_command(&PlayerCommand::PromoteToManual(3), &mut pos, &mut dur);
        assert_eq!(state.queue[3].origin, QueueItemOrigin::Manual);
    }

    #[test]
    fn early_next_records_skip_while_late_next_and_track_ended_record_played() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("t1", 200), track("t2", 200), track("t3", 200)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );

        // Skip t1 early at 10s (< min(30, 60))
        pos = 10.0;
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.recent_skipped_ids, vec!["t1"]);
        assert!(state.recent_played_ids.is_empty());

        // Skip t2 late at 45s (>= 30s threshold) -> recorded as played
        pos = 45.0;
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.recent_skipped_ids, vec!["t1"]);
        assert_eq!(state.recent_played_ids, vec!["t2"]);

        // Natural TrackEnded on t3 -> pushed to front of recent_played_ids
        pos = 200.0;
        state.apply_local_command(&PlayerCommand::TrackEnded, &mut pos, &mut dur);
        assert_eq!(state.recent_played_ids, vec!["t3", "t2"]);
    }

    #[test]
    fn remaining_tracks_after_current_works_in_linear_and_shuffle_modes() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        assert_eq!(state.remaining_tracks_after_current(), 0);

        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 180), track("b", 180), track("c", 180)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.remaining_tracks_after_current(), 2);

        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.remaining_tracks_after_current(), 1);

        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.remaining_tracks_after_current(), 0);

        // Toggle shuffle when at last linear track puts current at cursor 0, leaving 2 unplayed.
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert_eq!(state.remaining_tracks_after_current(), 2);

        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.remaining_tracks_after_current(), 1);

        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.remaining_tracks_after_current(), 0);
    }

    #[test]
    fn replaygain_album_context_preserved_for_manual_album_tracks_and_disabled_for_endless() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);

        let mut a1 = track("a1", 180);
        a1.album = Some("OutRun".to_string());
        let mut a2 = track("a2", 200);
        a2.album = Some("OutRun".to_string());

        let mut e1 = track("e1", 210);
        e1.album = Some("Discovery".to_string());
        let mut e2 = track("e2", 190);
        e2.album = Some("Random Access Memories".to_string());

        // Case 1: Fallback album uniformity (source_album_id == None)
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![a1.clone(), a2.clone()],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.endless = true;
        assert_eq!(state.source_album_id, None);
        assert!(state.is_album_context());

        // Appending Endless tracks from other albums must NOT break Album Gain for Manual tracks.
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![e1.clone(), e2.clone()],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        assert!(state.is_album_context());

        // Advancing to the second Manual track of the album still keeps Album Gain.
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(
            state.current_track.as_ref().map(|t| t.origin),
            Some(QueueItemOrigin::Manual)
        );
        assert!(state.is_album_context());

        // Advancing onto the first Endless track must switch to Track Gain (is_album_context = false).
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(
            state.current_track.as_ref().map(|t| t.origin),
            Some(QueueItemOrigin::Endless)
        );
        assert!(!state.is_album_context());

        // Case 2: Explicit source_album_id set; Endless track must still return false.
        state.source_album_id = Some("al-outrun".to_string());
        assert!(!state.is_album_context());

        // Returning to a Manual track restores Album Gain.
        pos = 0.0;
        state.apply_local_command(&PlayerCommand::Previous, &mut pos, &mut dur);
        assert_eq!(
            state.current_track.as_ref().map(|t| t.origin),
            Some(QueueItemOrigin::Manual)
        );
        assert!(state.is_album_context());
    }

    #[test]
    fn remove_upcoming_track_preserves_current_and_purges_manual_and_endless_copies() {
        let mut state = PlayerState::default();
        let mut pos = 0.0;
        let mut dur = 0.0;

        let mut e_drop = track("drop-me", 180);
        e_drop.origin = QueueItemOrigin::Endless;
        let mut e_keep = track("keep-endless", 190);
        e_keep.origin = QueueItemOrigin::Endless;

        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("drop-me", 180),
                    track("drop-me", 180), // active track at index 1
                    track("other-1", 200),
                    track("drop-me", 180), // upcoming manual duplicate
                    e_drop,                // upcoming endless duplicate
                    e_keep,
                ],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Playing;
        pos = 42.5;
        dur = 180.0;

        state.apply_local_command(
            &PlayerCommand::RemoveUpcomingTrackFromQueue("drop-me".into()),
            &mut pos,
            &mut dur,
        );

        // Currently playing slot stays intact, uninterrupted, with shifted index 0.
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(
            state.current_track.as_ref().map(|t| t.id.as_str()),
            Some("drop-me")
        );
        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(pos, 42.5);
        assert_eq!(dur, 180.0);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["drop-me", "other-1", "keep-endless"]);

        // Now remove an upcoming-only track when another track is playing.
        state.apply_local_command(
            &PlayerCommand::RemoveUpcomingTrackFromQueue("keep-endless".into()),
            &mut pos,
            &mut dur,
        );
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["drop-me", "other-1"]);
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(pos, 42.5);
    }

    #[test]
    fn remove_upcoming_track_preserves_shuffle_order_invariants() {
        let mut state = PlayerState::default();
        let mut pos = 0.0;
        let mut dur = 0.0;

        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("a", 180),
                    track("b", 180),
                    track("drop", 180),
                    track("c", 180),
                    track("drop", 180),
                ],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        state.status = PlaybackStatus::Playing;
        pos = 15.0;

        state.apply_local_command(
            &PlayerCommand::RemoveUpcomingTrackFromQueue("drop".into()),
            &mut pos,
            &mut dur,
        );

        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c"]);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));
        assert_eq!(pos, 15.0);
        assert_eq!(state.shuffle_order.len(), 3);
        assert!(state.shuffle_order.iter().all(|&i| i < state.queue.len()));
        assert_eq!(
            state.shuffle_cursor.map(|c| state.shuffle_order[c]),
            state.queue_index
        );
    }

    #[test]
    fn remove_track_from_queue_matches_discovery_track_id_and_removes_all_copies() {
        let mut state = PlayerState::default();
        let mut pos = 0.0;
        let mut dur = 0.0;

        let mut d1 = track("song-d1", 180);
        d1.discovery_track_id = Some("disc-uuid-1".into());
        let mut d2 = track("song-d1", 180);
        d2.discovery_track_id = Some("disc-uuid-1".into());
        d2.origin = QueueItemOrigin::Endless;

        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("a", 180), d1, track("b", 180), d2],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );

        state.apply_local_command(
            &PlayerCommand::RemoveTrackFromQueue("disc-uuid-1".into()),
            &mut pos,
            &mut dur,
        );

        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("b"));
    }

    #[test]
    fn display_sections_reflects_linear_shuffled_remote_and_endless_states() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("t0", 180),
                    track("t1", 180),
                    track("t2", 180),
                    track("t3", 180),
                ],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e0", 200), track("e1", 210)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );

        // Linear mode
        let lin = state.display_sections();
        assert_eq!(lin.earlier.len(), 1);
        assert_eq!(lin.earlier[0].display_index, 0);
        assert_eq!(lin.earlier[0].queue_index, 0);
        assert_eq!(lin.now_playing.as_ref().unwrap().display_index, 1);
        assert_eq!(lin.now_playing.as_ref().unwrap().queue_index, 1);
        assert_eq!(lin.now_playing.as_ref().unwrap().track.id, "t1");
        assert_eq!(
            lin.up_next.iter().map(|e| (e.display_index, e.queue_index)).collect::<Vec<_>>(),
            vec![(2, 2), (3, 3)]
        );
        assert_eq!(
            lin.endless.iter().map(|e| (e.display_index, e.queue_index)).collect::<Vec<_>>(),
            vec![(4, 4), (5, 5)]
        );
        assert_eq!(lin.upcoming_start_display_index, 2);

        // Shuffled mode: current is at display_index 0, manual tracks follow, Endless stays at tail
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert!(state.is_shuffle_order_active());
        // Advance once so Earlier has 1 track
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        let shuf = state.display_sections();
        assert_eq!(shuf.earlier.len(), 1);
        assert_eq!(shuf.earlier[0].display_index, 0);
        assert_eq!(shuf.earlier[0].track.id, "t1");
        assert_eq!(shuf.now_playing.as_ref().unwrap().display_index, 1);
        assert_eq!(shuf.now_playing.as_ref().unwrap().queue_index, state.shuffle_order[1]);
        assert_eq!(shuf.up_next.len(), 2);
        assert_eq!(shuf.endless.len(), 2);
        assert_eq!(shuf.endless[0].display_index, 4);
        assert_eq!(shuf.endless[1].display_index, 5);
        assert_eq!(shuf.upcoming_start_display_index, 2);

        // Remote mode ignores local shuffle_order and renders mirrored linear order
        state.remote_device_id = Some("phone-1".into());
        assert!(!state.is_shuffle_order_active());
        assert_eq!(state.effective_queue_indices(), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(state.effective_cursor(), state.queue_index);
    }

    #[test]
    fn enqueue_next_and_enqueue_last_under_shuffle_preserve_order_and_history() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("a", 180),
                    track("b", 180),
                    track("c", 180),
                    track("d", 180),
                ],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 190)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        // Advance once so Earlier has 1 track and cursor == 1
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        let before_ids: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(before_ids.last().map(String::as_str), Some("e1"));

        // EnqueueNext inserts right after shuffle_cursor without reshuffling any other slot
        state.apply_local_command(
            &PlayerCommand::EnqueueNext(track("next_manual", 180)),
            &mut pos,
            &mut dur,
        );
        let after_next_ids: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(after_next_ids[0], before_ids[0]);
        assert_eq!(after_next_ids[1], before_ids[1]);
        assert_eq!(after_next_ids[2], "next_manual");
        assert_eq!(&after_next_ids[3..], &before_ids[2..]);
        assert_eq!(state.peek_next_track().map(|t| t.id.as_str()), Some("next_manual"));

        // EnqueueLast inserts before Endless tail without reshuffling
        state.apply_local_command(
            &PlayerCommand::EnqueueLast(track("last_manual", 180)),
            &mut pos,
            &mut dur,
        );
        let after_last_ids: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(after_last_ids[after_last_ids.len() - 2], "last_manual");
        assert_eq!(after_last_ids[after_last_ids.len() - 1], "e1");
        assert_eq!(&after_last_ids[..5], &after_next_ids[..5]);
    }

    #[test]
    fn move_and_promote_under_shuffle_reorder_shuffle_order_leaving_linear_queue_intact() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("a", 180),
                    track("b", 180),
                    track("c", 180),
                    track("d", 180),
                ],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 200), track("e2", 200)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);

        let linear_before: Vec<String> = state.queue.iter().map(|t| t.id.clone()).collect();
        let eff_before: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(eff_before[4], "e1");
        assert_eq!(eff_before[5], "e2");

        // Move display index 2 up to display index 1
        state.apply_local_command(
            &PlayerCommand::MoveQueueItem { from: 2, to: 1 },
            &mut pos,
            &mut dur,
        );
        let eff_after_move: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(eff_after_move[1], eff_before[2]);
        assert_eq!(eff_after_move[2], eff_before[1]);
        // Underlying linear queue is completely untouched
        let linear_after: Vec<String> = state.queue.iter().map(|t| t.id.clone()).collect();
        assert_eq!(linear_after, linear_before);

        // Move Endless track e1 (display index 4) above manual display index 3 -> promoted to Manual
        state.apply_local_command(
            &PlayerCommand::MoveQueueItem { from: 4, to: 3 },
            &mut pos,
            &mut dur,
        );
        let e1_q_idx = state.queue.iter().position(|t| t.id == "e1").unwrap();
        assert_eq!(state.queue[e1_q_idx].origin, QueueItemOrigin::Manual);

        // PromoteToManual on e2 moves it right before remaining Endless (or keeps at manual boundary)
        let e2_q_idx = state.queue.iter().position(|t| t.id == "e2").unwrap();
        state.apply_local_command(&PlayerCommand::PromoteToManual(e2_q_idx), &mut pos, &mut dur);
        assert_eq!(state.queue[e2_q_idx].origin, QueueItemOrigin::Manual);

        // Toggling shuffle OFF restores original linear order
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert!(!state.shuffle);
        let linear_restored: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(linear_restored, linear_before);
    }

    #[test]
    fn select_queue_index_under_shuffle_moves_cursor_without_reshuffling_or_clearing_source() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("a", 120),
                    track("b", 150),
                    track("c", 180),
                    track("d", 210),
                ],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.source_mix_slug = Some("late_night".into());
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);

        let order_before = state.shuffle_order.clone();
        let gen_before = state.queue_generation;
        let target_q_idx = order_before[2];
        pos = 55.0;

        state.apply_local_command(
            &PlayerCommand::SelectQueueIndex(target_q_idx),
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.shuffle_order, order_before);
        assert_eq!(state.shuffle_cursor, Some(2));
        assert_eq!(state.queue_index, Some(target_q_idx));
        assert_eq!(
            state.current_track.as_ref().map(|t| t.id.as_str()),
            Some(state.queue[target_q_idx].id.as_str())
        );
        assert_eq!(state.status, PlaybackStatus::Loading);
        assert_eq!(pos, 0.0);
        assert_eq!(state.source_mix_slug.as_deref(), Some("late_night"));
        assert_eq!(state.queue_generation, gen_before);
    }

    #[test]
    fn play_all_after_shuffle_plays_every_track_in_display_order() {
        let mut state = PlayerState::default();
        let tracks: Vec<_> = (0..1000).map(|i| track(&i.to_string(), 180)).collect();
        let (mut pos, mut dur) = (0.0, 0.0);
        for shuffle in [true, false] {
            state.apply_local_command(
                &PlayerCommand::PlayCollection { tracks: tracks.clone(), shuffle },
                &mut pos,
                &mut dur,
            );
            assert_eq!(state.shuffle, shuffle);
            assert_eq!(state.is_shuffle_order_active(), shuffle);
        }
        for song in &tracks {
            assert_eq!(state.current_track.as_ref(), Some(song));
            state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        }
    }

    #[test]
    fn play_queue_shuffled_preserves_linear_order_and_reshuffle_changes_order() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        let original = vec![
            track("t0", 180),
            track("t1", 180),
            track("t2", 180),
            track("t3", 180),
            track("t4", 180),
        ];
        state.apply_local_command(
            &PlayerCommand::PlayCollection {
                tracks: original.clone(),
                shuffle: true,
            },
            &mut pos,
            &mut dur,
        );
        assert!(state.shuffle);
        assert!(state.is_shuffle_order_active());
        assert_eq!(state.shuffle_cursor, Some(0));
        assert_eq!(state.status, PlaybackStatus::Loading);
        // Linear queue stays in original collection order
        let linear_ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(linear_ids, vec!["t0", "t1", "t2", "t3", "t4"]);

        // Append Endless and re-shuffle via OFF -> ON: must produce a different order and keep Endless at tail
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 200), track("e2", 210)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        let first_order = state.shuffle_order.clone();
        assert_eq!(&first_order[5..], &[5, 6]);

        // Toggle OFF restores linear order
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert!(!state.shuffle);
        assert_eq!(state.effective_queue_indices(), vec![0, 1, 2, 3, 4, 5, 6]);

        // Toggle ON produces a fresh non-identical order with Endless still at tail
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert!(state.shuffle);
        assert_ne!(state.shuffle_order, first_order);
        assert_eq!(state.shuffle_order[0], state.queue_index.unwrap());
        assert_eq!(&state.shuffle_order[5..], &[5, 6]);
    }

    #[test]
    fn replace_upcoming_keeps_live_track_uninterrupted_in_linear_and_shuffled_modes() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("t0", 180),
                    track("t1", 200),
                    track("t2", 210),
                    track("t3", 220),
                ],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        state.status = PlaybackStatus::Playing;
        state.source_album_id = Some("alb-1".into());
        state.endless_loading = true;
        pos = 64.5;
        dur = 200.0;
        let gen_before = state.queue_generation;

        let mut e_radio = track("r1", 190);
        e_radio.origin = QueueItemOrigin::Endless;
        state.apply_local_command(
            &PlayerCommand::ReplaceUpcoming {
                tracks: vec![
                    track("t1", 200), // duplicate of active track: must be stripped
                    e_radio,
                    track("r2", 185),
                    track("r1", 190), // duplicate radio track: must be deduped
                ],
            },
            &mut pos,
            &mut dur,
        );

        // Live track and playback clock are completely untouched
        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(pos, 64.5);
        assert_eq!(dur, 200.0);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("t1"));
        assert_eq!(state.source_album_id, None);
        assert_ne!(state.queue_generation, gen_before);
        assert!(!state.endless_loading);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t0", "t1", "r1", "r2"]);
        assert_eq!(state.queue[2].origin, QueueItemOrigin::Manual);
        assert_eq!(state.queue[3].origin, QueueItemOrigin::Manual);

        // Shuffled mode: advance 2 tracks so Earlier has 2 played tracks, then ReplaceUpcoming
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("a", 180),
                    track("b", 180),
                    track("c", 180),
                    track("d", 180),
                    track("e", 180),
                ],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        state.status = PlaybackStatus::Playing;
        pos = 42.0;
        dur = 180.0;
        let played_history: Vec<String> = state.shuffle_order[..=2]
            .iter()
            .map(|&i| state.queue[i].id.clone())
            .collect();
        let active_id = played_history[2].clone();
        let gen_shuf = state.queue_generation;

        state.apply_local_command(
            &PlayerCommand::ReplaceUpcoming {
                tracks: vec![
                    track(&active_id, 180),
                    track("radio-1", 190),
                    track("radio-2", 210),
                ],
            },
            &mut pos,
            &mut dur,
        );

        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(pos, 42.0);
        assert_eq!(dur, 180.0);
        assert_ne!(state.queue_generation, gen_shuf);
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some(active_id.as_str()));
        let sections = state.display_sections();
        assert_eq!(
            sections.earlier.iter().map(|e| e.track.id.clone()).collect::<Vec<_>>(),
            played_history[..2].to_vec()
        );
        assert_eq!(sections.now_playing.as_ref().unwrap().track.id, active_id);
        assert_eq!(
            sections.up_next.iter().map(|e| e.track.id.as_str()).collect::<Vec<_>>(),
            vec!["radio-1", "radio-2"]
        );
        assert!(sections.endless.is_empty());
        // No stale unplayed tracks remain even if shuffle is toggled OFF
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        let mut expected_clean = played_history;
        expected_clean.extend(["radio-1".to_string(), "radio-2".to_string()]);
        let after_off: Vec<String> = state.queue.iter().map(|t| t.id.clone()).collect();
        assert_eq!(after_off, expected_clean);
    }

    #[test]
    fn session_restore_preserves_shuffle_order() {
        // Hydrating with a valid saved permutation restores it verbatim
        let mut restored = PlayerState {
            shuffle: true,
            ..Default::default()
        };
        restored.hydrate_restored_session_with_shuffle_order(
            vec![track("a", 100), track("b", 100), track("c", 100)],
            1,
            PlaybackStatus::Paused,
            Some(&[2, 1, 0]),
        );
        assert_eq!(restored.shuffle_order_snapshot(), vec![2, 1, 0]);
        assert_eq!(restored.effective_cursor(), Some(1));

        // Invalid saved permutation falls back cleanly to sync_shuffle_order()
        let mut fallback = PlayerState {
            shuffle: true,
            ..Default::default()
        };
        fallback.hydrate_restored_session_with_shuffle_order(
            vec![track("a", 100), track("b", 100), track("c", 100)],
            1,
            PlaybackStatus::Paused,
            Some(&[0, 0, 1]),
        );
        assert_eq!(fallback.shuffle_order_snapshot().len(), 3);
        assert_eq!(fallback.shuffle_order_snapshot()[0], 1);
    }

    #[test]
    fn reconcile_queue_in_place_syncs_shuffle_order_for_next_prev_and_endless() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        // Start with 1 track and shuffle ON (simulating initial single-track TransferPlayback)
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![track("t12", 180)],
                start_index: 0,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        assert!(state.is_shuffle_order_active());
        assert_eq!(state.shuffle_order_snapshot(), vec![0]);

        // Hydrate full 50-track queue with active track at index 12
        let hydrated: Vec<PlayerTrack> = (0..50)
            .map(|i| track(&format!("t{i}"), 180))
            .collect();
        state.reconcile_queue_in_place(hydrated, 12);

        assert!(state.is_shuffle_order_active());
        assert_eq!(state.queue.len(), 50);
        assert_eq!(state.queue_index, Some(12));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("t12"));
        assert_eq!(state.shuffle_order_snapshot().len(), 50);
        assert_eq!(state.shuffle_order_snapshot()[0], 12);
        assert_eq!(state.effective_cursor(), Some(0));

        // Next advances to shuffle_order[1]
        let expected_second_idx = state.shuffle_order_snapshot()[1];
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(expected_second_idx));
        assert_eq!(state.effective_cursor(), Some(1));

        // Previous returns to t12 at shuffle_cursor 0
        pos = 0.0;
        state.apply_local_command(&PlayerCommand::Previous, &mut pos, &mut dur);
        assert_eq!(state.queue_index, Some(12));
        assert_eq!(state.effective_cursor(), Some(0));

        // AppendEndless appends cleanly in shuffle mode without desyncing shuffle_order
        state.apply_local_command(&PlayerCommand::SetEndless(true), &mut pos, &mut dur);
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 200), track("e2", 210)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        assert!(state.is_shuffle_order_active());
        assert_eq!(state.queue.len(), 52);
        assert_eq!(state.shuffle_order_snapshot().len(), 52);
        assert_eq!(&state.shuffle_order_snapshot()[50..], &[50, 51]);
        assert_eq!(state.effective_cursor(), Some(0));
    }

    #[test]
    fn enqueue_batch_on_empty_queue_stays_idle_and_preserves_sequential_order_even_when_shuffled() {
        let album_tracks = || {
            vec![
                track("a1", 180),
                track("a2", 200),
                track("a3", 210),
                track("a4", 220),
            ]
        };

        // EnqueueNextBatch on empty linear queue
        let mut s1 = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        s1.apply_local_command(
            &PlayerCommand::EnqueueNextBatch(album_tracks()),
            &mut pos,
            &mut dur,
        );
        assert_eq!(s1.status, PlaybackStatus::Idle);
        assert_eq!(s1.queue_index, Some(0));
        assert_eq!(s1.current_track.as_ref().map(|t| t.id.as_str()), Some("a1"));
        assert_eq!(dur, 180.0);
        let ids1: Vec<&str> = s1.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids1, vec!["a1", "a2", "a3", "a4"]);

        // EnqueueNextBatch on empty shuffled queue preserves sequential album order
        let mut s2 = PlayerState {
            shuffle: true,
            ..Default::default()
        };
        let (mut pos, mut dur) = (0.0, 0.0);
        s2.apply_local_command(
            &PlayerCommand::EnqueueNextBatch(album_tracks()),
            &mut pos,
            &mut dur,
        );
        assert_eq!(s2.status, PlaybackStatus::Idle);
        assert!(s2.is_shuffle_order_active());
        assert_eq!(s2.effective_queue_indices(), vec![0, 1, 2, 3]);
        assert_eq!(s2.effective_cursor(), Some(0));
        assert_eq!(s2.peek_next_track().map(|t| t.id.as_str()), Some("a2"));

        // EnqueueLastBatch on empty shuffled queue also stays Idle and sequential
        let mut s3 = PlayerState {
            shuffle: true,
            ..Default::default()
        };
        let (mut pos, mut dur) = (0.0, 0.0);
        s3.apply_local_command(
            &PlayerCommand::EnqueueLastBatch(album_tracks()),
            &mut pos,
            &mut dur,
        );
        assert_eq!(s3.status, PlaybackStatus::Idle);
        assert!(s3.is_shuffle_order_active());
        assert_eq!(s3.effective_queue_indices(), vec![0, 1, 2, 3]);
        assert_eq!(s3.effective_cursor(), Some(0));
        assert_eq!(s3.current_track.as_ref().map(|t| t.id.as_str()), Some("a1"));

        // Empty batches are a no-op
        let mut s4 = PlayerState::default();
        s4.apply_local_command(&PlayerCommand::EnqueueNextBatch(vec![]), &mut pos, &mut dur);
        s4.apply_local_command(&PlayerCommand::EnqueueLastBatch(vec![]), &mut pos, &mut dur);
        assert!(s4.queue.is_empty());
        assert_eq!(s4.status, PlaybackStatus::Idle);
    }

    #[test]
    fn enqueue_next_and_last_batch_preserve_active_track_and_respect_endless_tail() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        let mut t0 = track("t0", 180);
        t0.album = Some("Album A".into());
        let mut t1 = track("t1", 190);
        t1.album = Some("Album A".into());
        let mut t2 = track("t2", 200);
        t2.album = Some("Album A".into());
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![t0, t1, t2],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        state.source_album_id = Some("alb-a".into());
        state.status = PlaybackStatus::Playing;
        pos = 48.0;
        dur = 190.0;

        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 210), track("e2", 220)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );

        // EnqueueNextBatch inserts right after active t1 in forward order without touching playback
        let mut b1 = track("b1", 170);
        b1.album = Some("Shared Album".into());
        let mut b2 = track("b2", 175);
        b2.album = Some("Shared Album".into());
        state.apply_local_command(
            &PlayerCommand::EnqueueNextBatch(vec![b1, b2]),
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(pos, 48.0);
        assert_eq!(dur, 190.0);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.current_track.as_ref().map(|t| t.id.as_str()), Some("t1"));
        assert_eq!(state.source_album_id, None);
        let ids_after_next: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids_after_next, vec!["t0", "t1", "b1", "b2", "t2", "e1", "e2"]);

        // EnqueueLastBatch inserts after manual t2 and before Endless tail [e1, e2]
        state.apply_local_command(
            &PlayerCommand::EnqueueLastBatch(vec![track("c1", 160), track("c2", 165)]),
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(pos, 48.0);
        assert_eq!(state.queue_index, Some(1));
        let ids_after_last: Vec<&str> = state.queue.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids_after_last,
            vec!["t0", "t1", "b1", "b2", "t2", "c1", "c2", "e1", "e2"]
        );
    }

    #[test]
    fn enqueue_next_and_last_batch_under_shuffle_preserve_order_cursor_and_endless_tail() {
        let mut state = PlayerState::default();
        let (mut pos, mut dur) = (0.0, 0.0);
        state.apply_local_command(
            &PlayerCommand::PlayQueue {
                tracks: vec![
                    track("m0", 180),
                    track("m1", 180),
                    track("m2", 180),
                    track("m3", 180),
                ],
                start_index: 1,
            },
            &mut pos,
            &mut dur,
        );
        state.apply_local_command(&PlayerCommand::ToggleShuffle, &mut pos, &mut dur);
        let gen = state.queue_generation;
        state.apply_local_command(
            &PlayerCommand::AppendEndless {
                tracks: vec![track("e1", 200), track("e2", 210)],
                expected_generation: gen,
            },
            &mut pos,
            &mut dur,
        );
        // Advance 1 step so shuffle_cursor is at 1 (non-zero cursor)
        state.apply_local_command(&PlayerCommand::Next, &mut pos, &mut dur);
        state.status = PlaybackStatus::Playing;
        pos = 33.5;
        dur = 180.0;

        let active_id_before = state.current_track.as_ref().unwrap().id.clone();
        let eff_before: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(state.effective_cursor(), Some(1));
        assert_eq!(eff_before[1], active_id_before);

        // EnqueueNextBatch splices [n1, n2, n3] directly after shuffle_cursor (1)
        state.apply_local_command(
            &PlayerCommand::EnqueueNextBatch(vec![
                track("n1", 150),
                track("n2", 155),
                track("n3", 160),
            ]),
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(pos, 33.5);
        assert_eq!(state.effective_cursor(), Some(1));
        assert_eq!(
            state.current_track.as_ref().map(|t| t.id.as_str()),
            Some(active_id_before.as_str())
        );
        let eff_after_next: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        assert_eq!(eff_after_next[0], eff_before[0]);
        assert_eq!(eff_after_next[1], active_id_before);
        assert_eq!(&eff_after_next[2..5], &["n1", "n2", "n3"]);
        assert_eq!(&eff_after_next[5..], &eff_before[2..]);

        // EnqueueLastBatch splices [l1, l2] before the Endless tail [e1, e2]
        state.apply_local_command(
            &PlayerCommand::EnqueueLastBatch(vec![track("l1", 170), track("l2", 175)]),
            &mut pos,
            &mut dur,
        );
        assert_eq!(state.status, PlaybackStatus::Playing);
        assert_eq!(pos, 33.5);
        assert_eq!(state.effective_cursor(), Some(1));
        let eff_after_last: Vec<String> = state
            .effective_queue_indices()
            .into_iter()
            .map(|i| state.queue[i].id.clone())
            .collect();
        let len = eff_after_last.len();
        assert_eq!(len, 11);
        assert_eq!(eff_after_last[1], active_id_before);
        assert_eq!(&eff_after_last[2..5], &["n1", "n2", "n3"]);
        assert_eq!(&eff_after_last[len - 4..], &["l1", "l2", "e1", "e2"]);

        // Verify shuffle_order remains a valid bijection over 0..queue.len()
        let mut sorted = state.shuffle_order_snapshot();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..state.queue.len()).collect::<Vec<_>>());
    }

    #[test]
    fn offline_only_memo_ignores_unrelated_player_state_writes() {
        use futures::FutureExt;
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        fn flush_dom(dom: &mut VirtualDom) {
            for _ in 0..8 {
                dom.render_immediate(&mut dioxus::core::NoOpMutations);
                if dom.wait_for_work().now_or_never().is_none() {
                    break;
                }
            }
        }

        #[derive(Clone)]
        struct Probe {
            renders: Rc<Cell<usize>>,
            effect_values: Rc<RefCell<Vec<bool>>>,
            player_slot: Rc<RefCell<Option<PlayerContext>>>,
        }

        #[component]
        fn OfflineSubscriber() -> Element {
            let probe = use_context::<Probe>();
            let player = use_player();
            if probe.player_slot.borrow().is_none() {
                *probe.player_slot.borrow_mut() = Some(player);
            }
            let offline = player.offline_only();
            probe.renders.set(probe.renders.get() + 1);
            let effect_values = probe.effect_values.clone();
            use_effect(move || {
                effect_values.borrow_mut().push(player.offline_only());
            });
            rsx! { span { "{offline}" } }
        }

        let probe = Probe {
            renders: Rc::new(Cell::new(0)),
            effect_values: Rc::new(RefCell::new(Vec::new())),
            player_slot: Rc::new(RefCell::new(None)),
        };

        let mut dom = VirtualDom::new(|| {
            rsx! {
                LocalPlayerProvider {
                    OfflineSubscriber {}
                }
            }
        });
        dom.provide_root_context(probe.clone());
        dom.rebuild_in_place();
        flush_dom(&mut dom);

        assert_eq!(probe.renders.get(), 1);
        assert_eq!(*probe.effect_values.borrow(), vec![false]);

        let player = probe
            .player_slot
            .borrow()
            .expect("mounted child should capture PlayerContext");

        // Mutate PlayerState fields (track, status, volume, codec_badge); offline_only subscribers must stay idle.
        dom.in_scope(ScopeId::ROOT, || {
            let mut st = player.state_signal();
            let mut w = st.write();
            w.current_track = Some(track("t1", 210));
            w.status = PlaybackStatus::Playing;
            w.volume = 0.65;
            if let Some(ref mut cur) = w.current_track {
                cur.codec_badge = Some("FLAC · 24/96".to_string());
            }
        });
        flush_dom(&mut dom);

        assert_eq!(
            probe.renders.get(),
            1,
            "PlayerState mutations must not re-render offline_only() readers"
        );
        assert_eq!(
            *probe.effect_values.borrow(),
            vec![false],
            "PlayerState mutations must not re-run effects reading offline_only()"
        );

        // Toggling offline_only through PlayerContext commands must wake both component and effect.
        dom.in_scope(ScopeId::ROOT, || player.set_offline_only(true));
        flush_dom(&mut dom);
        assert_eq!(probe.renders.get(), 2);
        assert_eq!(*probe.effect_values.borrow(), vec![false, true]);
        assert!(dom.in_scope(ScopeId::ROOT, || player.state_signal().peek().offline_only));

        // Setting the same offline_only value again must be a no-op for offline_only subscribers.
        dom.in_scope(ScopeId::ROOT, || player.set_offline_only(true));
        flush_dom(&mut dom);
        assert_eq!(probe.renders.get(), 2);
        assert_eq!(*probe.effect_values.borrow(), vec![false, true]);

        // Turning it off flips PlayerState, and the derived memo wakes subscribers again.
        dom.in_scope(ScopeId::ROOT, || player.set_offline_only(false));
        flush_dom(&mut dom);
        assert_eq!(probe.renders.get(), 3);
        assert_eq!(*probe.effect_values.borrow(), vec![false, true, false]);
        assert!(!dom.in_scope(ScopeId::ROOT, || player.state_signal().peek().offline_only));
    }
}
