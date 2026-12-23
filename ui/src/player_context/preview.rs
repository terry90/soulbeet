//! New picks are listened to in front of the queue. When that is over, the queue comes back paused
//! where it was.

use dioxus::prelude::*;

use super::{PlayerCommand, PlayerContext, PlayerState, PlayerTrack};

/// The queue behind the picks that play now.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Preview {
    /// Empty when nothing was there.
    tracks: Vec<PlayerTrack>,
    index: usize,
    position_secs: f64,
    shuffle_order: Vec<usize>,
    mix_slug: Option<String>,
    playlist_id: Option<String>,
    album_id: Option<String>,
    /// The picks as they were started, and the epoch of their queue. In another epoch something
    /// newer was started.
    picks: Vec<String>,
    epoch: u64,
    /// The last pick was played to its end or skipped.
    pub(super) ended: bool,
}

impl Preview {
    fn is_waiting(&self) -> bool {
        !self.tracks.is_empty()
    }

    pub(super) fn tracks_mut(&mut self) -> &mut [PlayerTrack] {
        &mut self.tracks
    }

    fn holds(&self, tracks: &[PlayerTrack]) -> bool {
        self.tracks.len() == tracks.len() && self.tracks.iter().zip(tracks).all(|(a, b)| a.id == b.id)
    }

    /// The song was dropped or deleted, so it does not come back with the queue either.
    pub(super) fn forget(&mut self, id: &str) {
        let stays = |t: &PlayerTrack| t.id != id && t.discovery_track_id.as_deref() != Some(id);
        if self.tracks.iter().all(stays) {
            return;
        }
        if self.tracks.get(self.index).is_some_and(|t| !stays(t)) {
            self.position_secs = 0.0;
        }
        let place = |at: usize| self.tracks[..at].iter().filter(|t| stays(t)).count();
        let index = place(self.index);
        self.shuffle_order = self
            .shuffle_order
            .iter()
            .filter(|&&at| stays(&self.tracks[at]))
            .map(|&at| place(at))
            .collect();
        self.tracks.retain(stays);
        self.index = index.min(self.tracks.len().saturating_sub(1));
    }
}

impl PlayerState {
    fn running_preview(&self) -> Option<&Preview> {
        self.preview.as_ref().filter(|preview| preview.epoch == self.queue_epoch)
    }

    /// The queue that waits behind New picks if they start now. A second pick has the same queue
    /// behind it as the first.
    fn behind_picks(&self, position_secs: f64) -> Preview {
        if let Some(preview) = self.running_preview() {
            return preview.clone();
        }
        let Some(index) = self.queue_index.filter(|index| *index < self.queue.len()) else {
            return Preview::default();
        };
        Preview {
            tracks: self.queue.clone(),
            index,
            position_secs,
            shuffle_order: self.shuffle_order.clone(),
            mix_slug: self.source_mix_slug.clone(),
            playlist_id: self.source_playlist_id.clone(),
            album_id: self.source_album_id.clone(),
            ..Default::default()
        }
    }

    /// Endless adds nothing while a queue can still come back: a cleared one, or the one behind New
    /// picks, which would never return if songs followed the last pick.
    pub fn endless_waits(&self) -> bool {
        self.endless_held() || self.running_preview().is_some_and(Preview::is_waiting)
    }

    fn begin_preview(&mut self, behind: Preview) {
        self.preview = Some(Preview {
            picks: self.queue.iter().map(|t| t.id.clone()).collect(),
            epoch: self.queue_epoch,
            ended: false,
            ..behind
        });
    }

    fn preview_is_over(&self) -> bool {
        self.running_preview().is_some_and(|preview| {
            preview.is_waiting() && (preview.ended || self.current_track.is_none())
        })
    }

    /// Whether leaving the picks loses nothing that was put into the queue since.
    fn plays_only_picks(&self) -> bool {
        self.running_preview().is_some_and(|preview| {
            preview.is_waiting() && self.queue.iter().all(|t| preview.picks.contains(&t.id))
        })
    }

    fn queue_behind(&self) -> Option<PlayerCommand> {
        let preview = self.running_preview().filter(|preview| preview.is_waiting())?;
        Some(PlayerCommand::LoadQueue {
            tracks: preview.tracks.clone(),
            start_index: preview.index,
            start_position_ms: (preview.position_secs.max(0.0) * 1000.0) as u64,
            autoplay: false,
        })
    }

    /// Takes the preview away. `Some` when `tracks` is the queue that waited behind it.
    pub(super) fn take_preview_behind(&mut self, tracks: &[PlayerTrack]) -> Option<Preview> {
        let running = self.running_preview().is_some();
        self.preview.take().filter(|preview| running && preview.is_waiting() && preview.holds(tracks))
    }

    pub(super) fn come_back(&mut self, preview: Preview) {
        self.source_mix_slug = preview.mix_slug;
        self.source_playlist_id = preview.playlist_id;
        self.source_album_id = preview.album_id;
        self.take_shuffle_order(Some(&preview.shuffle_order));
    }
}

impl PlayerContext {
    /// `start` plays New picks. The queue of this device waits behind them.
    pub fn preview(&self, start: impl FnOnce()) {
        let mut state = self.state;
        let (behind, epoch) = {
            let state = state.peek();
            (state.behind_picks(*self.position_secs.peek()), state.queue_epoch)
        };
        start();
        let started = {
            let state = state.peek();
            state.queue_epoch != epoch && state.remote_device_id.is_none()
        };
        if started {
            state.write().begin_preview(behind);
        }
    }

    /// The pick that plays was pressed again. False when no queue waits or a song was added since.
    pub fn leave_preview(&self) -> bool {
        let only_picks = self.state.peek().plays_only_picks();
        only_picks && self.show_queue_behind()
    }

    // Not a choice of the listener, so a press that still collects its songs stays valid.
    fn show_queue_behind(&self) -> bool {
        let Some(command) = self.state.peek().queue_behind() else {
            return false;
        };
        self.dispatcher.call(command);
        true
    }
}

/// Brings the queue back when the last pick has ended or was dropped. Stands once in a client.
pub fn use_queue_after_preview(player: PlayerContext) {
    let over = use_memo(move || player.state.read().preview_is_over());
    use_effect(move || {
        if over() {
            player.show_queue_behind();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::testing::settle;
    use crate::{PlaybackStatus, RepeatMode};

    fn track(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            duration_secs: Some(200),
            ..Default::default()
        }
    }

    fn tracks(ids: &[&str]) -> Vec<PlayerTrack> {
        ids.iter().map(|id| track(id)).collect()
    }

    struct Player {
        state: PlayerState,
        position: f64,
        duration: f64,
    }

    impl Player {
        /// Plays `b` of a, b and c at 61 seconds.
        fn new() -> Self {
            let mut player = Self { state: PlayerState::default(), position: 0.0, duration: 0.0 };
            player.run(PlayerCommand::PlayQueue { tracks: tracks(&["a", "b", "c"]), start_index: 1 });
            player.position = 61.0;
            player
        }

        fn run(&mut self, command: PlayerCommand) {
            self.state.apply_local_command(&command, &mut self.position, &mut self.duration);
            if self.state.status == PlaybackStatus::Loading {
                self.state.status = PlaybackStatus::Playing;
            }
        }

        fn preview(&mut self, ids: &[&str], start_index: usize) {
            let behind = self.state.behind_picks(self.position);
            self.run(PlayerCommand::PlayQueue { tracks: tracks(ids), start_index });
            self.state.begin_preview(behind);
        }

        fn come_back(&mut self) {
            let command = self.state.queue_behind().expect("a queue waits");
            self.run(command);
        }

        fn queue(&self) -> String {
            self.state.queue.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join(" ")
        }

        fn shows_the_old_queue(&self) {
            assert_eq!(self.queue(), "a b c");
            assert_eq!(self.state.queue_index, Some(1));
            assert_eq!((self.position, &self.state.status), (61.0, &PlaybackStatus::Paused));
            assert!(self.state.running_preview().is_none() && !self.state.endless_waits());
        }
    }

    #[test]
    fn the_queue_comes_back_paused_after_the_last_pick() {
        for end in [PlayerCommand::TrackEnded, PlayerCommand::Next] {
            let mut player = Player::new();
            player.state.source_playlist_id = Some("p1".into());
            player.preview(&["x", "y"], 0);
            assert!(player.state.endless_waits() && player.state.source_playlist_id.is_none());
            player.run(end.clone());
            assert!(!player.state.preview_is_over(), "y plays");
            player.position = 12.0;
            player.preview(&["x", "y"], 1);
            player.run(end);
            assert!(player.state.preview_is_over());
            player.come_back();
            player.shows_the_old_queue();
            assert_eq!(player.state.source_playlist_id.as_deref(), Some("p1"));
        }
    }

    #[test]
    fn dropping_the_last_pick_ends_the_preview_also_when_earlier_picks_are_left() {
        for (picks, at, last) in [(vec!["x"], 0, "x"), (vec!["x", "y"], 1, "y")] {
            let mut player = Player::new();
            player.preview(&picks, at);
            player.run(PlayerCommand::RemoveTrackFromQueue(last.into()));
            assert!(player.state.preview_is_over());
            player.come_back();
            player.shows_the_old_queue();
        }
        // Dropping one that has another behind it goes on.
        let mut player = Player::new();
        player.preview(&["x", "y"], 0);
        player.run(PlayerCommand::RemoveTrackFromQueue("x".into()));
        assert!(!player.state.preview_is_over() && player.state.plays_only_picks());
    }

    #[test]
    fn something_newer_keeps_its_place() {
        let newer = [
            PlayerCommand::PlayTrack(track("n")),
            PlayerCommand::PlayQueue { tracks: tracks(&["n"]), start_index: 0 },
            PlayerCommand::PlayCollection { tracks: tracks(&["n"]), shuffle: false },
            PlayerCommand::ClearQueue,
        ];
        for command in newer {
            let mut player = Player::new();
            player.preview(&["x"], 0);
            player.run(command.clone());
            player.run(PlayerCommand::TrackEnded);
            assert!(!player.state.preview_is_over(), "{command:?}");
            assert!(player.state.queue_behind().is_none(), "{command:?}");
        }

        let mut player = Player::new();
        player.preview(&["x"], 0);
        player.run(PlayerCommand::EnqueueLast(track("n")));
        assert!(!player.state.plays_only_picks(), "a press would throw the new song away");
    }

    #[test]
    fn endless_waits_for_the_queue_in_the_running_app() {
        let app = |picks: usize| {
            let mut state = use_signal(PlayerState::default);
            let (pos, dur) = (use_signal(|| 0.0), use_signal(|| 0.0));
            let apply = use_callback(move |command: PlayerCommand| {
                state.write().apply_local_command(&command, &mut 0.0, &mut 0.0);
            });
            let offline = use_memo(|| false);
            let player = use_hook(|| PlayerContext::new(state, pos, dur, offline, apply));
            let host = crate::use_undo_host();
            crate::use_queue_undo_host(player, host);
            use_queue_after_preview(player);
            use_hook(|| {
                player.play_queue(tracks(&["a", "b"]), 0);
                player.preview(|| player.play_queue(tracks(&["x", "y"]), 0));
                for _ in 0..picks {
                    player.next();
                }
            });
            let state = state.read();
            let song = state.current_track.as_ref().map(|t| t.id.clone());
            rsx! { "{song:?} {state.endless_waits()}" }
        };
        for (skipped, shown) in [(1, "Some(\"y\") true"), (2, "Some(\"a\") false")] {
            let mut dom = VirtualDom::new_with_props(app, skipped);
            dom.rebuild_in_place();
            settle(&mut dom);
            assert_eq!(dioxus_ssr::render(&dom).replace("&quot;", "\"").replace("&#34;", "\""), shown);
        }
    }

    #[test]
    fn a_preview_without_a_queue_behind_it_only_ends() {
        let mut player = Player { state: PlayerState::default(), position: 0.0, duration: 0.0 };
        player.preview(&["x"], 0);
        assert!(!player.state.endless_waits() && !player.state.plays_only_picks());
        player.preview(&["x", "y"], 1);
        player.run(PlayerCommand::TrackEnded);
        assert!(!player.state.preview_is_over() && player.state.queue_behind().is_none());
    }

    #[test]
    fn repeat_goes_on_with_the_picks() {
        let mut player = Player::new();
        player.state.repeat = RepeatMode::All;
        player.preview(&["x"], 0);
        player.run(PlayerCommand::TrackEnded);
        assert!(!player.state.preview_is_over());
    }

    #[test]
    fn a_shuffled_queue_comes_back_in_the_same_order() {
        let mut player = Player::new();
        player.run(PlayerCommand::ToggleShuffle);
        player.run(PlayerCommand::Next);
        let (order, cursor) = (player.state.shuffle_order.clone(), player.state.shuffle_cursor);
        let index = player.state.queue_index;
        player.preview(&["x", "y", "z"], 0);
        player.come_back();
        assert_eq!(player.state.shuffle_order, order);
        assert_eq!((player.state.shuffle_cursor, player.state.queue_index), (cursor, index));
    }

    #[test]
    fn a_heart_given_during_the_preview_also_counts_in_the_queue_behind_it() {
        let mut player = Player::new();
        player.preview(&["b", "x"], 0);
        player.state.apply_curation_update("b", Some(true), None, false);
        player.come_back();
        player.shows_the_old_queue();
        assert!(player.state.queue[1].starred && !player.state.queue[0].starred);
    }

    #[test]
    fn a_dropped_song_does_not_come_back_with_the_queue() {
        let mut player = Player::new();
        player.preview(&["a", "x"], 0);
        player.run(PlayerCommand::RemoveTrackFromQueue("a".into()));
        player.come_back();
        assert_eq!((player.queue().as_str(), player.state.queue_index), ("b c", Some(0)));
        assert_eq!(player.position, 61.0);

        let mut player = Player::new();
        player.preview(&["b"], 0);
        player.run(PlayerCommand::RemoveTrackFromQueue("b".into()));
        player.come_back();
        assert_eq!((player.queue().as_str(), player.state.queue_index), ("a c", Some(1)));
        assert_eq!(player.position, 0.0, "c starts at its beginning");
    }
}
