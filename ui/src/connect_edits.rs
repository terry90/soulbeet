use crate::{PlayerCommand, PlayerTrack};
use std::collections::VecDeque;

/// Metadata requests may finish in any order. Reserve a place at receipt time,
/// then release each contiguous run only after the destination queue is known.
#[derive(Default)]
pub struct ConnectQueueEdits {
    generation: u64,
    loading: bool,
    next_ticket: u64,
    pending: VecDeque<(u64, Option<PlayerCommand>)>,
}

impl ConnectQueueEdits {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlaybackStatus, PlayerState};

    fn track(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            duration_secs: Some(180),
            ..Default::default()
        }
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
