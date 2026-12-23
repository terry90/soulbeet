use crate::{PlayerCommand, PlayerContext, PlayerTrack, QueueCut};
use dioxus::prelude::*;
use std::collections::VecDeque;

/// More than one listener takes out while Undo is offered.
const CUTS_KEPT: usize = 20;

/// Metadata requests may finish in any order. Reserve a place at receipt time,
/// then release each contiguous run only after the destination queue is known.
#[derive(Default)]
pub struct ConnectQueueEdits {
    generation: u64,
    loading: bool,
    next_ticket: u64,
    pending: VecDeque<(u64, Option<PlayerCommand>)>,
    /// What other devices took out of the queue here, the newest last.
    cuts: VecDeque<QueueCut>,
}

impl ConnectQueueEdits {
    fn keep_cut(&mut self, cut: QueueCut) {
        if self.cuts.len() == CUTS_KEPT {
            self.cuts.pop_front();
        }
        self.cuts.push_back(cut);
    }

    /// The last `copies` of the song that were taken out, the newest first.
    fn take_cuts(&mut self, song_id: &str, copies: usize) -> Vec<QueueCut> {
        let mut taken = Vec::new();
        for i in (0..self.cuts.len()).rev() {
            if taken.len() < copies && self.cuts[i].first().is_some_and(|song| song.id == song_id) {
                taken.extend(self.cuts.remove(i));
            }
        }
        taken
    }

    pub fn cancel(&mut self) {
        self.loading = false;
        self.pending.clear();
    }

    pub fn begin_load(&mut self, generation: u64) {
        self.generation = generation;
        self.loading = true;
        self.pending.clear();
    }

    /// The songs of another queue are still being looked up.
    pub fn is_loading(&self, generation: u64) -> bool {
        self.loading && self.generation == generation
    }

    pub fn reserve(&mut self, generation: u64) -> u64 {
        if self.generation != generation {
            self.cancel();
            self.generation = generation;
        }
        self.push(None)
    }

    fn push(&mut self, command: Option<PlayerCommand>) -> u64 {
        let ticket = self.next_ticket;
        self.next_ticket = ticket.wrapping_add(1);
        self.pending.push_back((ticket, command));
        ticket
    }

    /// A successful web queue install advances the player's generation. Keep
    /// outstanding tickets valid across that install, never across a new intent.
    pub fn rebase(&mut self, previous: u64, current: u64) {
        if self.generation == previous {
            self.generation = current;
        }
    }

    pub fn is_pending(&self, generation: u64, ticket: u64) -> bool {
        self.generation == generation
            && self
                .pending
                .iter()
                .any(|(id, cmd)| *id == ticket && cmd.is_none())
    }

    pub fn defer_local(&mut self, generation: u64, cmd: &PlayerCommand) -> bool {
        if !matches!(
            cmd,
            PlayerCommand::EnqueueNext(_)
                | PlayerCommand::EnqueueLast(_)
                | PlayerCommand::EnqueueNextBatch(_)
                | PlayerCommand::EnqueueLastBatch(_)
        ) {
            return false;
        }
        self.defer_command(generation, cmd.clone())
    }

    pub fn defer_command(&mut self, generation: u64, cmd: PlayerCommand) -> bool {
        if !self.is_loading(generation) {
            return false;
        }
        self.push(Some(cmd));
        true
    }

    pub fn cancel_deferred_navigation(&mut self, generation: u64) {
        if !self.is_loading(generation) {
            return;
        }
        self.pending.retain(|(_, cmd)| {
            !matches!(
                cmd,
                Some(
                    PlayerCommand::Next
                        | PlayerCommand::Previous
                        | PlayerCommand::TrackEnded
                        | PlayerCommand::SelectQueueIndex(_)
                )
            )
        });
    }

    pub fn has_pending(&self, generation: u64) -> bool {
        self.generation == generation && !self.pending.is_empty()
    }

    pub fn complete(
        &mut self,
        generation: u64,
        ticket: u64,
        next: bool,
        tracks: Vec<PlayerTrack>,
    ) -> Vec<PlayerCommand> {
        if self.generation != generation {
            return Vec::new();
        }
        let Some((_, cmd)) = self.pending.iter_mut().find(|(id, _)| *id == ticket) else {
            return Vec::new();
        };
        *cmd = Some(if next {
            PlayerCommand::EnqueueNextBatch(tracks)
        } else {
            PlayerCommand::EnqueueLastBatch(tracks)
        });
        self.take_ready()
    }

    /// On total metadata failure the original queue remains the destination.
    pub fn finish_load(&mut self, generation: u64, current: u64) -> Vec<PlayerCommand> {
        if !self.is_loading(generation) {
            return Vec::new();
        }
        self.rebase(generation, current);
        self.loading = false;
        self.take_ready()
    }

    fn take_ready(&mut self) -> Vec<PlayerCommand> {
        let mut ready = Vec::new();
        if self.loading {
            return ready;
        }
        while self.pending.front().is_some_and(|(_, cmd)| cmd.is_some()) {
            if let Some((_, Some(cmd))) = self.pending.pop_front() {
                if !matches!(
                    &cmd,
                    PlayerCommand::EnqueueNextBatch(items) | PlayerCommand::EnqueueLastBatch(items)
                        if items.is_empty()
                ) {
                    ready.push(cmd);
                }
            }
        }
        ready
    }
}

impl PlayerContext {
    /// Another device removes a row here. Its Undo asks for the song with [`Self::bring_back`].
    pub fn remove_for_other(self, mut edits: Signal<ConnectQueueEdits>, row: usize) {
        if let Some(cut) = self.remove_from_queue(row) {
            edits.write().keep_cut(cut);
        }
    }

    /// Puts songs another device took out back where they were. The ones whose place is gone are
    /// returned, to be played next.
    pub fn bring_back(
        self,
        mut edits: Signal<ConnectQueueEdits>,
        mut song_ids: Vec<String>,
        copies: usize,
    ) -> Vec<String> {
        song_ids.retain(|id| {
            let cuts = edits.write().take_cuts(id, copies);
            let returned = cuts.into_iter().filter(|cut| self.restore_to_queue(cut.clone()).is_some());
            returned.count() == 0
        });
        song_ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::tests::with_host;
    use crate::{PlaybackStatus, PlayerState};

    fn track(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            duration_secs: Some(180),
            ..Default::default()
        }
    }

    /// `*` marks the playing song.
    fn listening_to(queue: &str) -> PlayerContext {
        let mut state = Signal::new(PlayerState::default());
        let (pos, dur) = (Signal::new(0.0), Signal::new(0.0));
        let apply = Callback::new(move |cmd: PlayerCommand| {
            state.write().apply_local_command(&cmd, &mut 0.0, &mut 0.0);
        });
        let player = PlayerContext::new(state, pos, dur, Memo::new(|| false), apply);
        let at = queue.split(' ').position(|id| id.ends_with('*')).unwrap();
        player.play_queue(queue.split(' ').map(|id| track(id.trim_end_matches('*'))).collect(), at);
        player
    }

    fn queue_of(player: PlayerContext) -> String {
        let state = player.state_signal();
        let state = state.peek();
        let mark = |(i, t): (usize, &PlayerTrack)| {
            format!("{}{}", t.id, if state.queue_index == Some(i) { "*" } else { "" })
        };
        state.queue.iter().enumerate().map(mark).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_song_another_device_took_out_returns_to_its_places() {
        with_host(|_, _, _| async move {
            let edits = Signal::new(ConnectQueueEdits::default());
            let back = |player: PlayerContext, id: &str, copies| {
                player.bring_back(edits, vec![id.to_string()], copies)
            };
            for (queue, rows, left) in [
                ("a b c* d e", vec![3], "a b c* e"),
                ("a b c* d e", vec![2], "a b d* e"),
                ("a x b* x c", vec![3, 1], "a b* c"),
                ("a* b c d a", vec![4, 0], "b* c d"),
            ] {
                let player = listening_to(queue);
                let id = player.state_signal().peek().song_in_row(rows[0]).unwrap();
                let copies = rows.len();
                rows.into_iter().for_each(|row| player.remove_for_other(edits, row));
                assert_eq!(queue_of(player), left);
                assert!(back(player, &id, copies).is_empty(), "{queue}");
                assert_eq!(queue_of(player).replace('*', ""), queue.replace('*', ""));
                let plays = |queue: &str| queue.split(' ').find(|id| id.ends_with('*')).map(str::to_string);
                assert_eq!(plays(&queue_of(player)), plays(left), "what plays goes on");
                assert_eq!(back(player, &id, copies), [id.as_str()], "it returns once");
            }

            // A copy that was only taken out of the queue does not return with the Drop of another.
            let player = listening_to("a* x b x");
            player.remove_for_other(edits, 1);
            player.remove_for_other(edits, 2);
            assert!(back(player, "x", 1).is_empty());
            assert_eq!(queue_of(player), "a* b x");
        });
    }

    #[test]
    fn a_song_whose_queue_is_gone_is_left_for_play_next() {
        with_host(|_, _, _| async move {
            let edits = Signal::new(ConnectQueueEdits::default());
            let player = listening_to("a* b");
            player.remove_for_other(edits, 1);
            player.play_queue(vec![track("other")], 0);
            assert_eq!(player.bring_back(edits, vec!["b".into(), "c".into()], 1), ["b", "c"]);
            assert_eq!(queue_of(player), "other*");
        });
    }

    #[test]
    fn cold_load_installs_before_warm_enqueue_and_preserves_playback_intent() {
        for autoplay in [false, true] {
            for installed_generation in [1, 2] {
                let mut state = PlayerState::default();
                let (mut pos, mut dur) = (0.0, 0.0);
                state.apply_local_command(
                    &PlayerCommand::PlayTrack(track("X")),
                    &mut pos,
                    &mut dur,
                );
                let mut edits = ConnectQueueEdits::default();
                edits.begin_load(1);
                let last = edits.reserve(1);
                assert!(edits.complete(1, last, false, vec![track("X")]).is_empty());
                state.apply_local_command(
                    &PlayerCommand::LoadQueue {
                        tracks: vec![track("A"), track("B")],
                        start_index: 1,
                        start_position_ms: 0,
                        autoplay,
                    },
                    &mut pos,
                    &mut dur,
                );
                state.apply_local_command(&PlayerCommand::Seek(42.0), &mut pos, &mut dur);
                for cmd in edits.finish_load(1, installed_generation) {
                    state.apply_local_command(&cmd, &mut pos, &mut dur);
                }
                let ids: Vec<_> = state.queue.iter().map(|t| t.id.as_str()).collect();
                assert_eq!(ids, ["A", "B", "X"]);
                assert_eq!(state.current_track.unwrap().id, "B");
                assert_eq!(state.queue_index, Some(1));
                assert_eq!(pos, 42.0);
                assert_eq!(
                    state.status,
                    if autoplay {
                        PlaybackStatus::Loading
                    } else {
                        PlaybackStatus::Paused
                    }
                );
            }
        }
    }

    #[test]
    fn cold_enqueue_finishing_after_install_does_not_get_overtaken() {
        let mut edits = ConnectQueueEdits::default();
        edits.begin_load(3);
        let first = edits.reserve(3);
        let local = PlayerCommand::EnqueueLast(track("Y"));
        assert!(edits.defer_local(3, &local));
        assert!(edits.finish_load(3, 4).is_empty());
        let last = edits.reserve(4);
        assert!(edits.complete(4, last, false, vec![track("Z")]).is_empty());
        assert!(edits.is_pending(4, first));
        assert_eq!(
            edits.complete(4, first, true, vec![track("X")]),
            [
                PlayerCommand::EnqueueNextBatch(vec![track("X")]),
                local,
                PlayerCommand::EnqueueLastBatch(vec![track("Z")]),
            ]
        );
    }

    #[test]
    fn failed_load_releases_edits_and_missing_tracks_do_not_block_later_edits() {
        let mut edits = ConnectQueueEdits::default();
        edits.begin_load(1);
        let missing = edits.reserve(1);
        let local = PlayerCommand::EnqueueNext(track("ok"));
        assert!(edits.defer_local(1, &local));
        assert!(edits.complete(1, missing, false, vec![]).is_empty());
        assert_eq!(edits.finish_load(1, 1), [local]);
        assert!(edits.finish_load(1, 1).is_empty());
    }

    #[test]
    fn superseding_load_or_transport_discards_only_prior_tickets() {
        let mut edits = ConnectQueueEdits::default();
        edits.begin_load(1);
        let stale = edits.reserve(1);
        edits.begin_load(2);
        let current = edits.reserve(2);
        assert!(edits.finish_load(1, 2).is_empty());
        assert!(edits
            .complete(2, stale, false, vec![track("old")])
            .is_empty());
        assert!(edits
            .complete(2, current, false, vec![track("new")])
            .is_empty());
        assert_eq!(
            edits.finish_load(2, 2),
            [PlayerCommand::EnqueueLastBatch(vec![track("new")])]
        );
        edits.begin_load(3);
        let paused = edits.reserve(3);
        assert!(!edits.defer_local(3, &PlayerCommand::TogglePlayPause));
        assert!(edits
            .complete(4, paused, false, vec![track("old")])
            .is_empty());
        let live = edits.reserve(4);
        assert_eq!(
            edits.complete(4, live, true, vec![track("live")]),
            [PlayerCommand::EnqueueNextBatch(vec![track("live")])]
        );
    }

    #[test]
    fn warm_enqueue_is_immediate_and_rebasing_keeps_sibling_tickets() {
        let mut edits = ConnectQueueEdits::default();
        let first = edits.reserve(1);
        let second = edits.reserve(1);
        assert_eq!(
            edits.complete(1, first, false, vec![track("X")]),
            [PlayerCommand::EnqueueLastBatch(vec![track("X")])]
        );
        edits.rebase(1, 2);
        assert_eq!(
            edits.complete(2, second, false, vec![track("Y")]),
            [PlayerCommand::EnqueueLastBatch(vec![track("Y")])]
        );
    }
}
