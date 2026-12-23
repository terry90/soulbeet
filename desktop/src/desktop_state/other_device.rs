//! Songs that play on another device while this app controls it.

use std::sync::Arc;

use client_core::models::ConnectCommandDto;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::client::PlaybackSnapshot;
use ui::{DeviceBreak, OtherDevice, PlayerCommand, PlayerContext, PlayerState, PlayerTrack, Removal};

use super::DesktopStudio;

/// What the controlled device last said about the favorite and the rating of its current song.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToldCuration {
    song_id: String,
    starred: Option<bool>,
    rating: Option<u8>,
}

impl From<&PlaybackSnapshot> for ToldCuration {
    fn from(snap: &PlaybackSnapshot) -> Self {
        Self {
            song_id: snap.song_id.clone().unwrap_or_default(),
            starred: snap.starred,
            rating: snap.rating.map(|rating| rating.min(5)),
        }
    }
}

impl ToldCuration {
    /// The device may repeat an old state after a decision here, so only news from it change what
    /// is known. Gives back the songs nobody has told about yet.
    pub(super) fn fill<'a>(
        &self,
        before: &Self,
        known: &PlayerState,
        tracks: impl Iterator<Item = &'a mut PlayerTrack>,
    ) -> Vec<String> {
        let same_song = before.song_id == self.song_id;
        let mut unknown = Vec::new();
        for track in tracks {
            let seen = known.queue.iter().chain(&known.current_track).find(|t| t.id == track.id);
            if let Some(seen) = seen {
                track.starred = seen.starred;
                track.rating = seen.rating;
            }
            let told = track.id == self.song_id;
            if let Some(starred) = self.starred.filter(|_| told) {
                if seen.is_none() || !same_song || before.starred != self.starred {
                    track.starred = starred;
                }
            }
            if let Some(rating) = self.rating.filter(|_| told) {
                if seen.is_none() || !same_song || before.rating != self.rating {
                    track.rating = rating;
                }
            }
            if seen.is_none() && !(told && self.starred.is_some()) && !unknown.contains(&track.id) {
                unknown.push(track.id.clone());
            }
        }
        unknown
    }
}

impl DesktopStudio {
    /// The device is there to get a command.
    pub(super) fn reaches_device(&self, device_id: &str) -> bool {
        self.connect_devices.peek().iter().any(|d| d.device_id == device_id)
    }

    /// The song plays on a device that cannot be reached. Then nothing is decided about it.
    pub(super) fn says_device_is_away(self, player: PlayerContext, track: &PlayerTrack) -> bool {
        let Some(device) = player.waits_for_device_of(track) else {
            return false;
        };
        let t = self.settings_translator();
        self.notices.show(t.player_connect_not_reached(&device));
        true
    }

    /// Control stays with the chosen device while it is away, and ends if it does not come back.
    pub(super) fn wait_for_controlled_device(
        &mut self,
        player: PlayerContext,
        connected: bool,
        device_break: &mut DeviceBreak,
    ) {
        let mut state = player.state_signal();
        if !connected {
            device_break.reset();
        } else if device_break.missing(ui::monotonic_ms()) {
            let device = state.peek().remote_device_name.clone().unwrap_or_default();
            device_break.reset();
            // Another device is the active one by now. Play has to start here all the same.
            self.set_controlled_device(player, None);
            let t = self.settings_translator();
            self.notices.show(t.player_connect_lost(&device));
            return;
        }
        if !state.peek().remote_away {
            state.write().remote_away = true;
            self.push_mini_snapshot(player);
        }
    }

    /// Removes copies of one song, the last one first, so that no position moves under the next
    /// command. If the device is not reached, the Drop of the song does not count either.
    pub(super) fn remove_remote_rows(
        mut self,
        player: PlayerContext,
        target_id: String,
        rows: Vec<usize>,
    ) {
        let Some((core, &row)) = self.core.peek().clone().zip(rows.first()) else {
            return;
        };
        let song_id = player.state_signal().peek().song_in_row(row);
        let commands: Vec<_> = rows
            .into_iter()
            .rev()
            .map(|row| ConnectCommandDto::RemoveFromQueue {
                index: self.remote_index_for_row(&target_id, row),
                song_id: song_id.clone(),
            })
            .collect();
        spawn(async move {
            for command in commands {
                if core.connect_send_command(target_id.clone(), command).await.is_err() {
                    if self.is_current_core(&core) {
                        self.removal_not_sent(player, song_id.as_deref().unwrap_or_default());
                    }
                    return;
                }
            }
        });
    }

    fn removal_not_sent(&mut self, player: PlayerContext, song_id: &str) {
        let waiting = self.pending_drops.peek().find(song_id).cloned();
        if let Some(item) = waiting {
            self.undo.withdraw(&item.undo_key());
            self.pending_drops.write().show(&item);
        }
        let device = player.state_signal().peek().remote_device_name.clone();
        let t = self.settings_translator();
        self.notices.show(t.player_connect_not_reached(device.unwrap_or_default()));
        self.push_mini_snapshot(player);
    }

    /// Favorites and ratings of songs the device does not tell about, from the library here.
    pub(super) fn look_up_curation(self, player: PlayerContext, song_ids: Vec<String>) {
        let Some(core) = self.core.peek().clone().filter(|_| !song_ids.is_empty()) else {
            return;
        };
        spawn(async move {
            let songs = core.get_tracks_by_ids(&song_ids).await.unwrap_or_default();
            if self.is_current_core(&core) && player.state_signal().peek().remote_device_id.is_some() {
                let mut state = player.state_signal();
                let mut state = state.write();
                for song in songs {
                    state.apply_curation_update(
                        &song.id,
                        Some(song.starred),
                        Some(self.waiting_rating(&song.id).unwrap_or(song.user_rating.clamp(0, 5) as u8)),
                        false,
                    );
                }
            }
        });
    }

    /// Another device takes a row out of the queue here and may ask for it back.
    pub(super) fn remove_here(&mut self, player: PlayerContext, row: usize) {
        if self.controlled_device_id.peek().is_none() {
            player.remove_for_other(self.connect_queue_edits, row);
        } else {
            self.apply_local_player_command(player, PlayerCommand::RemoveFromQueue(row));
        }
    }

    /// The Undo of another device: its song returns to its place. What is left to do is returned.
    pub(super) fn bring_back_here(
        &self,
        player: PlayerContext,
        cmd: ConnectCommandDto,
    ) -> ConnectCommandDto {
        match cmd {
            ConnectCommandDto::EnqueueNext { song_ids, taken_out: Some(copies) }
                if self.controlled_device_id.peek().is_none() =>
            {
                let song_ids = player.bring_back(self.connect_queue_edits, song_ids, copies);
                ConnectCommandDto::EnqueueNext { song_ids, taken_out: None }
            }
            cmd => cmd,
        }
    }

    /// Undo brings a song back where it was on the device it left.
    pub(super) fn bring_back(
        self,
        core: Arc<SoulbeetCore>,
        track: PlayerTrack,
        device: OtherDevice,
        removal: Removal,
    ) {
        let reached = self.reaches_device(&device.id) && !core.is_offline_only();
        spawn(async move {
            let command = ConnectCommandDto::EnqueueNext {
                song_ids: vec![track.id],
                taken_out: Some(device.copies),
            };
            let sent = reached && core.connect_send_command(device.id, command).await.is_ok();
            if !self.is_current_core(&core) {
                return;
            }
            let t = self.settings_translator();
            self.notices.show(removal.undone(t, &track.title, sent));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(song_id: &str, starred: Option<bool>, rating: Option<u8>) -> ToldCuration {
        ToldCuration { song_id: song_id.into(), starred, rating }
    }

    /// What the player shows after the device told something: id, favorite, rating and the songs
    /// to look up here.
    fn mirror(known: &mut PlayerState, before: &ToldCuration, now: &ToldCuration) -> (String, Vec<String>) {
        let mut queue: Vec<PlayerTrack> = ["a", "b"]
            .map(|id| PlayerTrack { id: id.into(), ..Default::default() })
            .into();
        let unknown = now.fill(before, known, queue.iter_mut());
        let shown = queue
            .iter()
            .map(|t| format!("{} {} {}", t.id, t.starred, t.rating))
            .collect::<Vec<_>>()
            .join(", ");
        known.current_track = queue.first().cloned();
        known.queue = queue;
        (shown, unknown)
    }

    #[test]
    fn a_favorite_of_another_device_is_shown_and_stays_whatever_it_repeats() {
        let nothing = ToldCuration::default();
        let favorite = told("a", Some(true), Some(4));
        let mut known = PlayerState::default();
        let (shown, unknown) = mirror(&mut known, &nothing, &favorite);
        assert_eq!((shown.as_str(), unknown), ("a true 4, b false 0", vec!["b".to_string()]));

        // The listener takes the heart away and rates here. The device repeats its old state.
        known.apply_curation_update("a", Some(false), Some(2), false);
        known.apply_curation_update("b", Some(true), Some(5), false);
        for _ in 0..2 {
            let (shown, unknown) = mirror(&mut known, &favorite, &favorite);
            assert_eq!((shown.as_str(), unknown.len()), ("a false 2, b true 5", 0));
        }
        // Somebody rated the song there.
        let (shown, _) = mirror(&mut known, &favorite, &told("a", Some(true), Some(1)));
        assert_eq!(shown, "a false 1, b true 5");
    }

    #[test]
    fn an_older_device_tells_nothing_and_the_library_here_is_asked_once() {
        let silent = told("a", None, None);
        let mut known = PlayerState::default();
        let (_, unknown) = mirror(&mut known, &ToldCuration::default(), &silent);
        assert_eq!(unknown, ["a", "b"]);
        known.apply_curation_update("a", Some(true), Some(4), false);
        let (shown, unknown) = mirror(&mut known, &silent, &silent);
        assert_eq!((shown.as_str(), unknown.len()), ("a true 4, b false 0", 0));
    }
}
