//! The player of this app that waited while another device was controlled. What was decided about its
//! songs meanwhile counts here too.

use crate::{PendingDropQueue, PlayerCommand, PlayerState, PlayerTrack};

impl PlayerState {
    /// How a song leaves that was dropped on another device. Only what is heard right now goes on
    /// to its end.
    pub fn without_dropped(&self, song_id: &str) -> Option<PlayerCommand> {
        let copies = self.copies_of(song_id);
        let heard = self.queue_index.filter(|_| self.status.is_active());
        let leaves = copies.iter().any(|&row| Some(row) != heard);
        leaves.then(|| match heard {
            Some(_) => PlayerCommand::RemoveUpcomingTrackFromQueue(song_id.to_string()),
            None => PlayerCommand::RemoveTrackFromQueue(song_id.to_string()),
        })
    }

    /// Control ended and this player comes back. `settle` puts in what is known about a song now.
    /// The songs that were dropped leave, the current one too: then the next one stands there,
    /// paused. While a Drop can still be undone its place is remembered.
    pub fn catch_up(
        &mut self,
        position_secs: &mut f64,
        duration_secs: &mut f64,
        waiting: &mut PendingDropQueue,
        settle: impl Fn(&mut PlayerTrack),
        was_dropped: impl Fn(&PlayerTrack) -> bool,
    ) {
        self.queue.iter_mut().chain(&mut self.current_track).for_each(settle);
        let is_gone = |track: &PlayerTrack| was_dropped(track) || waiting.leaves(track);
        let mut gone: Vec<String> = Vec::new();
        for track in self.queue.iter().filter(|track| is_gone(track)) {
            if !gone.contains(&track.id) {
                gone.push(track.id.clone());
            }
        }
        for song_id in gone {
            let cut = self.cut(self.copies_of(&song_id));
            let command = PlayerCommand::RemoveTrackFromQueue(song_id.clone());
            self.apply_local_command(&command, position_secs, duration_secs);
            if let Some(cut) = self.seal(cut) {
                waiting.keep_place(&song_id, cut);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PendingDropItem, PlaybackStatus, Removal};

    fn song(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            title: id.into(),
            is_discovery: true,
            discovery_track_id: Some(format!("pick-{id}")),
            duration_secs: Some(180),
            ..Default::default()
        }
    }

    fn player(ids: &[&str], at: usize, status: PlaybackStatus) -> PlayerState {
        let mut state = PlayerState::default();
        state.hydrate_restored_session(ids.iter().map(|id| song(id)).collect(), at, status);
        state
    }

    fn ids(state: &PlayerState) -> Vec<&str> {
        state.queue.iter().map(|track| track.id.as_str()).collect()
    }

    fn current(state: &PlayerState) -> Option<&str> {
        state.current_track.as_ref().map(|track| track.id.as_str())
    }

    fn come_back(state: &mut PlayerState, waiting: &mut PendingDropQueue, dropped: &[&str]) {
        let (mut position, mut duration) = (42.0, 180.0);
        state.catch_up(
            &mut position,
            &mut duration,
            waiting,
            |track| {
                if track.id == "b" {
                    (track.is_discovery, track.starred, track.rating) = (false, true, 5);
                }
            },
            |track| dropped.contains(&track.id.as_str()),
        );
    }

    #[test]
    fn what_was_decided_meanwhile_counts_when_the_player_comes_back() {
        let mut state = player(&["a", "b", "a", "c"], 1, PlaybackStatus::Paused);
        come_back(&mut state, &mut PendingDropQueue::default(), &["c"]);
        assert_eq!(ids(&state), ["a", "b", "a"]);
        for kept in [state.current_track.as_ref().unwrap(), &state.queue[1]] {
            assert!(!kept.is_discovery && kept.starred);
            assert_eq!(kept.rating, 5);
        }
        assert!(state.queue[0].is_discovery, "nobody decided about it");

        let mut state = player(&["a", "b", "a", "c"], 0, PlaybackStatus::Paused);
        come_back(&mut state, &mut PendingDropQueue::default(), &["a"]);
        assert_eq!(ids(&state), ["b", "c"]);
        assert_eq!(current(&state), Some("b"), "the next one stands there");
        assert_eq!(state.status, PlaybackStatus::Paused);

        let mut state = player(&["a"], 0, PlaybackStatus::Paused);
        come_back(&mut state, &mut PendingDropQueue::default(), &["a"]);
        assert_eq!((ids(&state).len(), current(&state)), (0, None));
    }

    #[test]
    fn a_drop_that_can_still_be_undone_returns_to_its_place_here_too() {
        let mut waiting = PendingDropQueue::default();
        let item = PendingDropItem::from(&song("a"));
        waiting.hide(item.clone(), Removal::Drop);
        waiting.hide(PendingDropItem::from(&song("c")), Removal::Hide);
        let mut state = player(&["a", "b", "c"], 0, PlaybackStatus::Paused);
        come_back(&mut state, &mut waiting, &[]);
        assert_eq!(ids(&state), ["b", "c"], "a song that is only hidden stays");

        let cut = waiting.show(&item).expect("its place");
        let command = PlayerCommand::RestoreToQueue(Box::new(cut));
        state.apply_local_command(&command, &mut 0.0, &mut 180.0);
        assert_eq!(ids(&state), ["a", "b", "c"]);
        assert_eq!(waiting.show(&item), None);
    }

    #[test]
    fn a_song_dropped_elsewhere_leaves_unless_it_is_heard_right_now() {
        let leaves = |at, status, id: &str| player(&["a", "b", "a"], at, status).without_dropped(id);
        let all = |id: &str| Some(PlayerCommand::RemoveTrackFromQueue(id.into()));
        let upcoming = |id: &str| Some(PlayerCommand::RemoveUpcomingTrackFromQueue(id.into()));
        assert_eq!(leaves(0, PlaybackStatus::Paused, "a"), all("a"));
        assert_eq!(leaves(0, PlaybackStatus::Paused, "pick-b"), all("pick-b"));
        assert_eq!(leaves(0, PlaybackStatus::Playing, "a"), upcoming("a"));
        assert_eq!(leaves(1, PlaybackStatus::Playing, "b"), None);
        assert_eq!(leaves(1, PlaybackStatus::Paused, "z"), None);
    }
}
