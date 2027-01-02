//! What the player does with one song, mix, playlist, album or mood, for the buttons that start it.

use std::collections::HashSet;

use dioxus::prelude::*;
use shared::endless::QueueItemOrigin;
use shared::vibe::VibeFilter;

use super::{PlaybackStatus, PlayerCommand, PlayerContext, PlayerState, PlayerTrack};
use crate::normalize_mix_slug;

/// How something stands in the player, on this device or on the one under control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InPlayer {
    #[default]
    No,
    Paused,
    /// Its sound is on the way.
    Loading,
    Playing,
}

impl InPlayer {
    pub(crate) fn of(status: &PlaybackStatus) -> Self {
        match status {
            PlaybackStatus::Playing => Self::Playing,
            status if status.is_busy() => Self::Loading,
            _ => Self::Paused,
        }
    }

    pub fn is_here(self) -> bool {
        self != Self::No
    }

    /// Whether a press pauses. It stops a sound that is on the way too.
    pub fn pauses(self) -> bool {
        matches!(self, Self::Loading | Self::Playing)
    }

    /// The press on a button that shows this: it pauses, goes on at the same place, or starts what
    /// the player does not have.
    pub fn press(self, player: impl Into<Option<PlayerContext>>, start: impl FnOnce()) {
        match player.into() {
            Some(player) if self.pauses() || self.is_here() && player.can_go_on() => {
                player.toggle_play_pause();
            }
            _ => start(),
        }
    }
}

/// What the listener last started from here. A device under control does not say where its queue
/// came from, and a mood has no page that the queue could name.
pub(super) static STARTED: GlobalSignal<Started> = Signal::global(Started::default);

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Started {
    /// The device under control that got the songs.
    device: Option<String>,
    songs: HashSet<String>,
    source: Source,
    mood: Option<VibeFilter>,
}

impl Started {
    /// Songs of somebody else in the queue mean that other music was started since.
    fn is_in(&self, state: &PlayerState) -> bool {
        !state.queue.is_empty()
            && !state.queue_waits()
            && self.device == state.remote_device_id
            && (state.queue.iter())
                .all(|song| song.origin == QueueItemOrigin::Endless || self.songs.contains(&song.id))
    }
}

/// Where a queue came from.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Source {
    pub mix: Option<String>,
    pub playlist: Option<String>,
    pub album: Option<String>,
}

impl Source {
    /// Of the queue on this device, or of the one on the device under control.
    pub(crate) fn of(state: &PlayerState) -> Self {
        if state.remote_device_id.is_some() {
            let started = STARTED.read();
            return if started.is_in(state) { started.source.clone() } else { Self::default() };
        }
        Self {
            mix: state.source_mix_slug.clone(),
            playlist: state.source_playlist_id.clone(),
            // The player forgets it once a song of another album joins, for ReplayGain.
            album: state.source_album_id.clone().or_else(|| {
                let started = STARTED.read();
                started.source.album.clone().filter(|_| started.is_in(state))
            }),
        }
    }

    fn is_mix(&self, slug: &str) -> bool {
        (self.mix.as_deref()).is_some_and(|mix| normalize_mix_slug(mix) == normalize_mix_slug(slug))
    }
}

impl PlayerContext {
    pub fn song_in_player(&self, id: &str) -> InPlayer {
        let state = self.state.read();
        let is_it = !id.is_empty() && state.current_track.as_ref().is_some_and(|song| song.id == id);
        if is_it { InPlayer::of(&state.status) } else { InPlayer::No }
    }

    pub fn mix_in_player(&self, slug: &str) -> InPlayer {
        self.queue_in_player(|state| Source::of(state).is_mix(slug))
    }

    /// `slug` is the one of its mix, when a mix fills the playlist.
    pub fn playlist_in_player(&self, id: &str, slug: Option<&str>) -> InPlayer {
        self.queue_in_player(|state| {
            let source = Source::of(state);
            source.playlist.as_deref() == Some(id) || slug.is_some_and(|slug| source.is_mix(slug))
        })
    }

    pub fn album_in_player(&self, id: &str) -> InPlayer {
        self.queue_in_player(|state| Source::of(state).album.as_deref() == Some(id))
    }

    pub fn mood_in_player(&self, is_it: impl Fn(&VibeFilter) -> bool) -> InPlayer {
        self.queue_in_player(|state| {
            let started = STARTED.read();
            started.is_in(state) && started.mood.as_ref().is_some_and(is_it)
        })
    }

    fn queue_in_player(&self, is_it: impl FnOnce(&PlayerState) -> bool) -> InPlayer {
        let state = self.state.read();
        if state.current_track.is_some() && is_it(&state) {
            InPlayer::of(&state.status)
        } else {
            InPlayer::No
        }
    }

    /// Not after the end of the last song, which would only play again, and not when its song failed
    /// for good.
    pub(crate) fn can_go_on(&self) -> bool {
        let state = self.state.peek();
        let duration = *self.duration_secs.peek();
        let is_over = duration > 0.0
            && *self.position_secs.peek() >= duration - 0.5
            && !state.has_next_track();
        let failed = matches!(state.status, PlaybackStatus::Error(why) if why.action().is_none());
        !is_over && !failed
    }

    pub fn play_mood(&self, songs: Vec<PlayerTrack>, mood: VibeFilter) {
        self.play_queue(songs, 0);
        STARTED.write().mood = Some(mood);
    }

    /// Every start passes here before the songs change.
    pub(super) fn note_started(&self, command: &PlayerCommand) {
        let ids = |songs: &[PlayerTrack]| songs.iter().map(|song| song.id.clone()).collect();
        let (songs, joins): (HashSet<String>, bool) = match command {
            PlayerCommand::PlayTrack(song) => (ids(std::slice::from_ref(song)), false),
            PlayerCommand::PlayQueue { tracks, .. }
            | PlayerCommand::LoadQueue { tracks, .. }
            | PlayerCommand::PlayCollection { tracks, .. }
            | PlayerCommand::ReplaceUpcoming { tracks } => (ids(tracks), false),
            PlayerCommand::EnqueueNext(song) | PlayerCommand::EnqueueLast(song) => {
                (ids(std::slice::from_ref(song)), true)
            }
            PlayerCommand::EnqueueNextBatch(songs) | PlayerCommand::EnqueueLastBatch(songs) => {
                (ids(songs), true)
            }
            _ => return,
        };
        let (device, is_empty) = {
            let state = self.state.peek();
            let device = state.remote_device_id.clone();
            // A device under control may not have said yet what it plays.
            let is_empty = device.is_none() && state.queue.is_empty();
            (device, is_empty)
        };
        let mut started = STARTED.write();
        if joins && !is_empty {
            started.songs.extend(songs);
        } else if started.device != device || started.songs != songs {
            *started = Started { device, songs, ..Default::default() };
        }
    }

    pub(super) fn note_source(&self, source: Source) {
        if STARTED.peek().source != source {
            let mut started = STARTED.write();
            started.source = source;
            started.mood = None;
        }
    }
}
