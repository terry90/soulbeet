//! Songs that play on another device while this app controls it.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use client_core::models::{ConnectCommandDto, LocalDiscoveryTrack};
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::client::PlaybackSnapshot;
use ui::{
    AfterReturn, DeviceBreak, OtherDevice, PlayerCommand, PlayerContext, PlayerState, PlayerTrack, Reach,
    RemotePress, Removal, TakenMusic, Untold,
};

use super::{apply_connect_command, compute_discovery_days_remaining, load_pending_discovery_map, DesktopStudio};

/// What the controlled device last said about its current song.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToldCuration {
    song_id: String,
    starred: Option<bool>,
    rating: Option<u8>,
    /// It has Keep and Drop there.
    waits: bool,
}

impl From<&PlaybackSnapshot> for ToldCuration {
    fn from(snap: &PlaybackSnapshot) -> Self {
        Self {
            song_id: snap.song_id.clone().unwrap_or_default(),
            starred: snap.starred,
            rating: snap.rating.map(|rating| rating.min(5)),
            waits: snap.is_pending_discovery,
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
                (track.starred, track.rating, track.untold) = (seen.starred, seen.rating, seen.untold);
            }
            let told = track.id == self.song_id;
            if let Some(starred) = self.starred.filter(|_| told) {
                if seen.is_none() || !same_song || before.starred != self.starred {
                    track.set_marks(Some(starred), None);
                }
            }
            if let Some(rating) = self.rating.filter(|_| told) {
                if seen.is_none() || !same_song || before.rating != self.rating {
                    track.set_marks(None, Some(rating));
                }
            }
            if seen.is_none() && !(told && self.starred.is_some()) && !unknown.contains(&track.id) {
                unknown.push(track.id.clone());
            }
        }
        unknown
    }

    /// Devices tell nothing about a season, and only of their current song whether it waits. The
    /// rest comes from the library here.
    fn mark_pick(&self, track: &mut PlayerTrack, picks: &HashMap<String, LocalDiscoveryTrack>) {
        let told = (track.id == self.song_id).then_some(self.waits);
        let pick = picks.get(&track.id).filter(|pick| pick.is_seasonal() || told != Some(false));
        track.is_discovery = pick.is_some() || told == Some(true);
        track.is_seasonal = pick.is_some_and(LocalDiscoveryTrack::is_seasonal);
        track.discovery_track_id = pick.map(|pick| pick.id.clone());
        track.days_remaining = pick.and_then(compute_discovery_days_remaining);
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

    /// The listener is back in this app, or the device did not return. It is remembered, so that
    /// it does not take this app back by itself.
    pub(super) fn leave_control(&mut self, player: PlayerContext) {
        self.left_devices.write().leave(
            &self.connect_devices.peek(),
            &self.config.peek().device_id,
            self.controlled_device_id.peek().as_deref(),
        );
        if self.controlled_device_id.peek().is_some() {
            self.exit_remote_control_mode(player, true);
        }
    }

    pub(super) fn press_while_controlling(
        &mut self,
        player: PlayerContext,
        device_id: String,
        command: PlayerCommand,
    ) {
        let pressed = {
            let state = player.state_signal();
            let shown = state.peek();
            let reach = Reach::of(&self.connect_devices.peek(), &device_id, shown.remote_away);
            command.pressed(reach, &shown)
        };
        match pressed {
            RemotePress::Send(command) => self.handle_remote_player_command(player, device_id, command),
            RemotePress::PlayHere(command) => {
                self.leave_control(player);
                self.apply_local_player_command(player, command);
            }
            RemotePress::NotReached => {
                let device = player.state_signal().peek().remote_device_name.clone();
                let t = self.settings_translator();
                self.notices.show(t.player_connect_not_reached(device.unwrap_or_default()));
            }
        }
    }

    /// What the controlled device said last, before it leaves the list.
    pub(super) fn keep_last_seen(&mut self) {
        let device = self.controlled_device_id.peek().as_ref().and_then(|id| {
            let devices = self.connect_devices.peek();
            devices.iter().find(|d| d.device_id == *id && d.snapshot.is_some()).cloned()
        });
        if device.is_some() {
            self.last_seen_device.set(device);
        }
    }

    /// The device whose music was brought here is back: only one of the two goes on.
    pub(super) fn stop_taken_music(&mut self, player: PlayerContext, core: &Arc<SoulbeetCore>, connection: u64) {
        if self.taken_music.peek().is_none() {
            return;
        }
        let after = TakenMusic::hear(
            &mut self.taken_music.write(),
            &self.connect_devices.peek(),
            &player.state_signal().peek(),
            ui::monotonic_ms(),
        );
        match after {
            Some(AfterReturn::PauseThere(device_id)) => {
                self.send_remote_connect_command(device_id, ConnectCommandDto::Pause);
            }
            Some(AfterReturn::PauseHere) => {
                apply_connect_command(*self, player, core.clone(), connection, ConnectCommandDto::Pause);
            }
            None => {}
        }
    }

    /// Control stays with the chosen device while it is away, and ends if it does not come back.
    pub(super) fn wait_for_controlled_device(
        &mut self,
        player: PlayerContext,
        device_id: &str,
        device_break: &mut DeviceBreak,
    ) {
        let mut state = player.state_signal();
        let (away, now_ms) = (state.peek().remote_away, ui::monotonic_ms());
        let back = device_break.heard(&self.connect_devices.peek(), device_id, away, now_ms).cloned();
        if let Some(device) = back {
            self.mirror_remote_device_into_player(player, &device);
            return;
        }
        if device_break.is_over(&self.connect_devices.peek(), device_id, now_ms) {
            let device = state.peek().remote_device_name.clone().unwrap_or_default();
            device_break.reset();
            self.leave_control(player);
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

    /// The songs of another device get the buttons they have in the library here.
    pub(super) fn mark_picks<'a>(self, tracks: impl Iterator<Item = &'a mut PlayerTrack>) {
        let (told, picks) = (self.told_curation.peek(), self.known_picks.peek());
        for track in tracks {
            told.mark_pick(track, &picks);
            self.decisions.settle(track);
        }
    }

    /// The library here is another one, or has changed.
    pub(super) async fn look_up_picks(mut self, core: Option<Arc<SoulbeetCore>>) {
        let picks = match core {
            Some(core) => load_pending_discovery_map(&core).await,
            None => HashMap::new(),
        };
        self.known_picks.set(picks);
        if self.controlled_device_id.peek().is_some() {
            let player = self.player();
            player.state_signal().with_mut(|state| {
                self.mark_picks(state.queue.iter_mut().chain(&mut state.current_track));
            });
            self.push_mini_snapshot(player);
        }
    }

    /// Favorites and ratings of songs another device does not tell about, from the library here.
    pub(super) fn look_up_curation(self, player: PlayerContext, song_ids: Vec<String>) {
        let Some(core) = self.core.peek().clone().filter(|_| !song_ids.is_empty()) else {
            return;
        };
        spawn(async move {
            let songs = core.get_tracks_by_ids(&song_ids).await.unwrap_or_default();
            if songs.is_empty() || !self.is_current_core(&core) {
                return;
            }
            let (cached, picks) = Default::default();
            for song in songs {
                let mut known = super::local_track_to_player_track(&song, &cached, &picks);
                self.show_waiting_ratings(std::iter::once(&mut known));
                player.state_signal().write().tell_untold(&known);
            }
            if self.controlled_device_id.peek().is_none() {
                self.publish_local_connect_snapshot(player);
            }
        });
    }

    /// The library is newer, and may know songs now that came from another device.
    pub(super) fn look_up_untold(self, player: PlayerContext) {
        let state = player.state_signal();
        let untold = state.peek().queue.iter()
            .filter(|track| track.untold != Untold::default())
            .map(|track| track.id.clone())
            .collect();
        self.look_up_curation(player, untold);
    }

    /// Another device takes a song out of the queue here or brings it back. What is left to do is
    /// returned.
    pub(super) fn change_for_other(
        &self,
        player: PlayerContext,
        cmd: ConnectCommandDto,
    ) -> Option<ConnectCommandDto> {
        let generation = self.connect_cmd_gen.peek().load(Ordering::SeqCst);
        let mut edits = self.connect_queue_edits;
        match cmd {
            ConnectCommandDto::RemoveFromQueue { index, song_id } => {
                let waits = edits.write().take_out_later(generation, index, song_id.as_deref());
                (!waits).then_some(ConnectCommandDto::RemoveFromQueue { index, song_id })
            }
            ConnectCommandDto::EnqueueNext { mut song_ids, taken_out: Some(copies) } => {
                let others = edits.write().stay(generation, &song_ids, copies);
                if let Some(others) = others {
                    song_ids = others;
                } else if self.controlled_device_id.peek().is_none() {
                    song_ids = player.bring_back(edits, song_ids, copies);
                }
                Some(ConnectCommandDto::EnqueueNext { song_ids, taken_out: None })
            }
            cmd => Some(cmd),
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
        ToldCuration { song_id: song_id.into(), starred, rating, waits: false }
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
