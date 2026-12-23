//! Taking songs out of the queue in a way that can be reversed copy by copy.
//!
//! The queue may change before Undo, so a removed copy is remembered by the songs around it and
//! not by an index. The same song can stand in the queue twice, and copies are interchangeable.

use std::collections::{HashMap, VecDeque};

use super::preview::Preview;
use super::{PlaybackStatus, PlayerState, PlayerTrack};
use shared::client::queue_row_to_remove;
use shared::endless::QueueItemOrigin;

/// Above this many comparisons repeated songs are matched by their count instead of by neighbours.
const MAX_ALIGN_CELLS: usize = 4_000_000;

/// Songs that left the queue, and where each copy stood.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueueCut {
    songs: Vec<CutSong>,
    /// The songs that stayed, in queue order and in playback order.
    linear: Vec<String>,
    playback: Vec<String>,
    /// What the queue was after the cut. Later values mean it is another queue or another shuffle.
    epoch: u64,
    shuffle_nonce: u64,
    endless_epoch: u64,
    /// Clear also ended the wait of the queue behind New picks.
    pub(super) behind: Option<Box<Preview>>,
    /// Set by Clear up next, which keeps Endless waiting until this cut is over.
    pub(super) hold: Option<EndlessHold>,
}

/// One Clear up next that can still be undone. Several can be open at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndlessHold(u64);

#[derive(Debug, Clone, PartialEq)]
struct CutSong {
    track: PlayerTrack,
    /// How many of the songs that stayed stood before it.
    linear_rank: usize,
    playback_rank: usize,
    /// Its own position in playback order, for neighbours that left together.
    turn: usize,
    was_current: bool,
}

impl QueueCut {
    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    pub(crate) fn is_of(&self, song_id: &str) -> bool {
        self.songs.first().is_some_and(|song| song.track.id == song_id)
    }

    pub fn hold(&self) -> Option<EndlessHold> {
        self.hold
    }
}

fn ids(tracks: impl Iterator<Item = impl std::borrow::Borrow<PlayerTrack>>) -> Vec<String> {
    tracks.map(|t| t.borrow().id.clone()).collect()
}

/// Where each of `old` stands in `now`, keeping the order of both.
fn align(old: &[String], now: &[String]) -> Vec<Option<usize>> {
    let head = old.iter().zip(now).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(now[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_end, now_end) = (old.len() - tail, now.len() - tail);
    let mut found: Vec<Option<usize>> = (0..head).map(Some).collect();
    found.extend(align_changed(&old[head..old_end], &now[head..now_end]).map(|at| at.map(|i| head + i)));
    found.extend((now_end..now.len()).map(Some));
    found
}

fn align_changed(old: &[String], now: &[String]) -> std::vec::IntoIter<Option<usize>> {
    let mut found = vec![None; old.len()];
    let width = now.len() + 1;
    if (old.len() + 1).saturating_mul(width) > MAX_ALIGN_CELLS {
        let mut places: HashMap<&String, VecDeque<usize>> = HashMap::new();
        for (i, id) in now.iter().enumerate() {
            places.entry(id).or_default().push_back(i);
        }
        let pairs: Vec<(usize, usize)> = old
            .iter()
            .enumerate()
            .filter_map(|(i, id)| Some((i, places.get_mut(id)?.pop_front()?)))
            .collect();
        for (i, j) in longest_rising(&pairs) {
            found[i] = Some(j);
        }
        return found.into_iter();
    }
    // Longest common subsequence, counted from the end so that the walk goes forward.
    let mut best = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..now.len()).rev() {
            best[i * width + j] = if old[i] == now[j] {
                best[(i + 1) * width + j + 1] + 1
            } else {
                best[(i + 1) * width + j].max(best[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < now.len() {
        if old[i] == now[j] {
            found[i] = Some(j);
            (i, j) = (i + 1, j + 1);
        } else if best[(i + 1) * width + j] >= best[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    found.into_iter()
}

/// The longest run of pairs that also rises in its second value.
fn longest_rising(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    // `ends[n]` is the pair with the smallest end among the runs of length n + 1.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    for (at, &(_, value)) in pairs.iter().enumerate() {
        let len = ends.partition_point(|&end| pairs[end].1 < value);
        before.push(len.checked_sub(1).map(|n| ends[n]));
        if len == ends.len() {
            ends.push(at);
        } else {
            ends[len] = at;
        }
    }
    let mut run: Vec<_> = std::iter::successors(ends.last().copied(), |&at| before[at])
        .map(|at| pairs[at])
        .collect();
    run.reverse();
    run
}

/// The index in `now` in front of which each rank belongs. Never decreasing for rising ranks.
fn places(
    old: &[String],
    now: &[String],
    ranks: impl Iterator<Item = usize>,
    cursor: Option<usize>,
    is_endless: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let found = align(old, now);
    ranks
        .map(|rank| {
            let rank = rank.min(found.len());
            let before = found[..rank].iter().rev().find_map(|at| *at);
            let after = found[rank..].iter().find_map(|at| *at);
            let Some(before) = before else {
                return after.unwrap_or(0);
            };
            let mut place = before + 1;
            if Some(before) == cursor {
                // What was asked to play next in the meantime keeps its turn.
                let end = after.unwrap_or(now.len());
                while place < end && !is_endless(place) {
                    place += 1;
                }
            }
            place
        })
        .collect()
}

impl PlayerState {
    /// Remembers the songs at these queue indices before they are removed.
    pub fn cut(&self, mut indices: Vec<usize>) -> QueueCut {
        indices.retain(|&i| i < self.queue.len());
        indices.sort_unstable();
        indices.dedup();
        let order = self.effective_queue_indices();
        let gone = |i: &usize| indices.binary_search(i).is_ok();
        let mut turns = HashMap::new();
        for (turn, i) in order.iter().enumerate().filter(|(_, i)| gone(i)) {
            turns.insert(*i, (turn, turn - turns.len()));
        }
        QueueCut {
            songs: indices
                .iter()
                .enumerate()
                .map(|(earlier, &i)| {
                    let (turn, playback_rank) = turns.get(&i).copied().unwrap_or_default();
                    CutSong {
                        track: self.queue[i].clone(),
                        linear_rank: i - earlier,
                        playback_rank,
                        turn,
                        was_current: self.queue_index == Some(i),
                    }
                })
                .collect(),
            linear: ids((0..self.queue.len()).filter(|i| !gone(i)).map(|i| &self.queue[i])),
            playback: ids(order.iter().filter(|i| !gone(i)).map(|&i| &self.queue[i])),
            ..QueueCut::default()
        }
    }

    /// Every copy of a song, by library or Discovery ID.
    pub fn copies_of(&self, track_id: &str) -> Vec<usize> {
        let id = track_id.trim();
        let same = |t: &PlayerTrack| {
            t.id == id || t.discovery_track_id.as_deref() == Some(id)
        };
        (0..self.queue.len())
            .filter(|&i| !id.is_empty() && same(&self.queue[i]))
            .collect()
    }

    /// The row another device wants removed, see [`queue_row_to_remove`].
    pub fn row_to_remove(&self, index: usize, song_id: Option<&str>) -> Option<usize> {
        let ids: Vec<&str> = self.queue.iter().map(|t| t.id.as_str()).collect();
        queue_row_to_remove(&ids, index, song_id)
    }

    /// The id of the song in a row, to name it to the device the queue belongs to.
    pub fn song_in_row(&self, row: usize) -> Option<String> {
        self.queue.get(row).map(|t| t.id.clone()).filter(|id| !id.trim().is_empty())
    }

    /// Everything that would play after the current song, generated songs included.
    pub fn upcoming_indices(&self) -> Vec<usize> {
        let from = self.effective_cursor().map_or(0, |c| c + 1);
        self.effective_queue_indices().split_off(from.min(self.queue.len()))
    }

    /// Ties the cut to the queue it left behind. `None` if the songs did not leave.
    pub fn seal(&self, mut cut: QueueCut) -> Option<QueueCut> {
        if cut.is_empty() || self.remote_device_id.is_some() || ids(self.queue.iter()) != cut.linear
        {
            return None;
        }
        cut.epoch = self.queue_epoch;
        cut.shuffle_nonce = self.shuffle_nonce;
        cut.endless_epoch = self.endless_epoch;
        Some(cut)
    }

    /// Changes when nothing taken out of the queue so far can return.
    pub fn queue_identity(&self) -> (u64, Option<&str>) {
        (self.queue_epoch, self.remote_device_id.as_deref())
    }

    /// Whether the queue is still the one the songs were taken from.
    pub fn can_restore(&self, cut: &QueueCut) -> bool {
        self.remote_device_id.is_none() && self.queue_epoch == cut.epoch
    }

    /// Whether a cleared queue can still come back. Endless adds nothing before that is over.
    pub(crate) fn endless_held(&self) -> bool {
        !self.endless_holds.is_empty()
    }

    /// The hold of the Clear up next that ran last.
    pub(super) fn newest_hold(&self) -> Option<EndlessHold> {
        self.endless_holds.last().copied()
    }

    pub(crate) fn release_endless(&mut self, hold: EndlessHold) {
        self.endless_holds.retain(|open| *open != hold);
    }

    pub(super) fn clear_up_next(&mut self) {
        let mut gone = self.upcoming_indices();
        if gone.is_empty() {
            return;
        }
        self.bump_queue_generation();
        self.endless_loading = false;
        self.endless_holds.push(EndlessHold(self.queue_generation));
        let shuffled = self.is_shuffle_order_active();
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            self.queue.remove(i);
            if let Some(current) = self.queue_index.as_mut().filter(|c| i < **c) {
                *current -= 1;
            }
            if shuffled {
                self.shuffle_order.retain(|&at| at != i);
                for at in self.shuffle_order.iter_mut().filter(|at| **at > i) {
                    *at -= 1;
                }
            }
        }
        if shuffled {
            self.shuffle_cursor = self.shuffle_order.len().checked_sub(1);
            self.last_shuffle_order = self.shuffle_order.clone();
        }
    }

    /// Puts the songs back without touching the one that plays. If nothing plays any more, the
    /// song that played when it was removed is ready again, paused.
    pub(super) fn restore_cut(
        &mut self,
        cut: &QueueCut,
        position_secs: &mut f64,
        duration_secs: &mut f64,
    ) {
        if let Some(hold) = cut.hold {
            self.release_endless(hold);
        }
        if !self.can_restore(cut) {
            return;
        }
        let keep_endless = self.endless && self.endless_epoch == cut.endless_epoch;
        let songs: Vec<&CutSong> = cut
            .songs
            .iter()
            .filter(|s| keep_endless || s.track.origin != QueueItemOrigin::Endless)
            .collect();
        if songs.is_empty() {
            return;
        }
        let shuffled = self.shuffle && self.shuffle_order.len() == self.queue.len();
        let same_shuffle = shuffled && self.shuffle_nonce == cut.shuffle_nonce;

        let linear_places = places(
            &cut.linear,
            &ids(self.queue.iter()),
            songs.iter().map(|s| s.linear_rank),
            self.queue_index,
            |i| self.queue[i].origin == QueueItemOrigin::Endless,
        );
        // Songs in playback order, each with its place among the entries that are there now.
        let mut playback: Vec<(usize, usize)> = Vec::new();
        if same_shuffle {
            let mut by_turn: Vec<usize> = (0..songs.len()).collect();
            by_turn.sort_by_key(|&n| songs[n].turn);
            let order = &self.shuffle_order;
            let turns = places(
                &cut.playback,
                &ids(order.iter().map(|&i| &self.queue[i])),
                by_turn.iter().map(|&n| songs[n].playback_rank),
                self.shuffle_cursor,
                |turn| self.queue[order[turn]].origin == QueueItemOrigin::Endless,
            );
            playback = turns.into_iter().zip(by_turn).collect();
        } else if shuffled {
            let from = self.shuffle_cursor.map_or(0, |c| c + 1);
            let end = self.shuffle_order.len();
            let first_endless = (from..end)
                .find(|&t| self.queue[self.shuffle_order[t]].origin == QueueItemOrigin::Endless)
                .unwrap_or(end);
            playback = songs
                .iter()
                .enumerate()
                .map(|(n, s)| match s.track.origin {
                    QueueItemOrigin::Endless => (end, n),
                    _ => (first_endless, n),
                })
                .collect();
            playback.sort_by_key(|&(turn, _)| turn);
        }

        let old_queue = std::mem::take(&mut self.queue);
        let mut moved = Vec::with_capacity(old_queue.len());
        let mut new_index = vec![0; songs.len()];
        let mut next = 0;
        for (i, track) in old_queue.into_iter().map(Some).chain([None]).enumerate() {
            while next < songs.len() && linear_places[next] <= i {
                new_index[next] = self.queue.len();
                self.queue.push(songs[next].track.clone());
                next += 1;
            }
            if let Some(track) = track {
                moved.push(self.queue.len());
                self.queue.push(track);
            }
        }
        self.queue_index = self.queue_index.map(|i| moved[i]);

        if shuffled {
            let old_order = std::mem::take(&mut self.shuffle_order);
            let mut turns = playback.into_iter().peekable();
            for (turn, at) in old_order.into_iter().map(Some).chain([None]).enumerate() {
                while let Some((_, n)) = turns.next_if(|&(place, _)| place <= turn) {
                    self.shuffle_order.push(new_index[n]);
                }
                self.shuffle_order.extend(at.map(|i| moved[i]));
            }
        }

        let played = songs.iter().position(|s| s.was_current);
        if let (None, Some(n)) = (self.queue_index, played) {
            self.autoplay_blocked = false;
            let paused = PlaybackStatus::Paused;
            self.select_queue_index(new_index[n], paused, position_secs, duration_secs);
        }
        if shuffled {
            self.shuffle_cursor = self
                .queue_index
                .and_then(|q| self.shuffle_order.iter().position(|&i| i == q));
            self.last_shuffle_order = self.shuffle_order.clone();
        } else if self.shuffle {
            self.sync_shuffle_order();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::PlayerCommand;
    use super::*;

    fn song(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.trim_start_matches('~').into(),
            title: id.to_uppercase(),
            duration_secs: Some(100),
            origin: if id.starts_with('~') {
                QueueItemOrigin::Endless
            } else {
                QueueItemOrigin::Manual
            },
            ..PlayerTrack::default()
        }
    }

    struct Player {
        state: PlayerState,
        position: f64,
        duration: f64,
    }

    impl Player {
        /// `*` marks the playing song and `~` a generated one.
        fn new(queue: &str) -> Self {
            let words: Vec<&str> = queue.split(' ').collect();
            let mut player = Self {
                state: PlayerState::default(),
                position: 0.0,
                duration: 0.0,
            };
            player.run(PlayerCommand::PlayQueue {
                tracks: words.iter().map(|w| song(w.trim_end_matches('*'))).collect(),
                start_index: words.iter().position(|w| w.ends_with('*')).unwrap(),
            });
            player.state.status = PlaybackStatus::Playing;
            player.position = 42.0;
            player
        }

        fn shuffled(queue: &str, order: &[usize]) -> Self {
            let mut player = Self::new(queue);
            player.run(PlayerCommand::ToggleShuffle);
            player.state.shuffle_order = order.to_vec();
            player.state.shuffle_cursor = player
                .state
                .queue_index
                .and_then(|q| order.iter().position(|&i| i == q));
            player
        }

        fn run(&mut self, command: PlayerCommand) {
            self.state
                .apply_local_command(&command, &mut self.position, &mut self.duration);
        }

        fn take(&mut self, indices: Vec<usize>, command: PlayerCommand) -> QueueCut {
            let cut = self.state.cut(indices);
            self.run(command);
            self.state.seal(cut).expect("the songs left")
        }

        fn remove(&mut self, index: usize) -> QueueCut {
            self.take(vec![index], PlayerCommand::RemoveFromQueue(index))
        }

        fn clear(&mut self) -> QueueCut {
            let cut = self.take(self.state.upcoming_indices(), PlayerCommand::ClearUpNext);
            QueueCut { hold: self.state.newest_hold(), ..cut }
        }

        fn commit(&mut self, cut: QueueCut) {
            if let Some(hold) = cut.hold() {
                self.run(PlayerCommand::ReleaseEndless(hold));
            }
        }

        fn restore(&mut self, cut: QueueCut) {
            self.run(PlayerCommand::RestoreToQueue(Box::new(cut)));
        }

        fn words(&self, indices: impl Iterator<Item = usize>) -> String {
            let word = |i: usize| {
                let track = &self.state.queue[i];
                let mark = if track.origin == QueueItemOrigin::Endless { "~" } else { "" };
                let star = if self.state.queue_index == Some(i) { "*" } else { "" };
                format!("{mark}{}{star}", track.id)
            };
            indices.map(word).collect::<Vec<_>>().join(" ")
        }

        fn queue(&self) -> String {
            self.words(0..self.state.queue.len())
        }

        fn turns(&self) -> String {
            self.words(self.state.effective_queue_indices().into_iter())
        }
    }

    #[test]
    fn the_same_copy_returns_to_its_slot_without_touching_the_playing_song() {
        for index in [0, 2, 3, 5] {
            let mut player = Player::new("a b* a c a ~e");
            let cut = player.remove(index);
            player.restore(cut);
            assert_eq!(player.queue(), "a b* a c a ~e", "copy at {index}");
            assert_eq!((player.position, &player.state.status), (42.0, &PlaybackStatus::Playing));
        }
    }

    #[test]
    fn a_shuffled_queue_gets_back_its_order_and_its_permutation() {
        for index in 0..5 {
            let mut player = Player::shuffled("a b c* a d", &[3, 2, 4, 0, 1]);
            let before = (player.queue(), player.turns());
            let cut = player.remove(index);
            player.restore(cut);
            if index != 2 {
                assert_eq!((player.queue(), player.turns()), before, "slot {index}");
                assert_eq!(player.state.shuffle_order, [3, 2, 4, 0, 1]);
                assert_eq!(player.state.shuffle_cursor, Some(1));
            } else {
                assert_eq!(player.turns(), "a c d* a b", "the next song keeps playing");
            }
        }
    }

    #[test]
    fn a_queue_that_changed_meanwhile_keeps_its_changes() {
        let mut player = Player::new("a* b c d e");
        let cut = player.remove(2);
        player.run(PlayerCommand::MoveQueueItem { from: 1, to: 3 });
        assert_eq!(player.queue(), "a* d e b");
        player.restore(cut);
        assert_eq!(player.queue(), "a* c d e b", "after its last neighbour that stayed in place");

        let mut player = Player::new("a* b c");
        let cut = player.remove(1);
        player.run(PlayerCommand::EnqueueNext(song("n")));
        player.restore(cut);
        assert_eq!(player.queue(), "a* n b c", "a song asked for meanwhile keeps its turn");

        let mut player = Player::new("a* b c");
        let cut = player.remove(1);
        player.run(PlayerCommand::Next);
        player.restore(cut);
        assert_eq!(player.queue(), "a b c*");

        let mut player = Player::new("a* b ~e");
        let cut = player.remove(1);
        player.run(PlayerCommand::RefreshEndless);
        let generation = player.state.queue_generation;
        player.run(PlayerCommand::AppendEndless {
            tracks: vec![song("~f")],
            expected_generation: generation,
        });
        player.restore(cut);
        assert_eq!(player.queue(), "a* b ~f", "chosen songs stay ahead of generated ones");
    }

    #[test]
    fn several_removals_come_back_one_after_the_other() {
        let mut player = Player::shuffled("a* b c d", &[0, 3, 1, 2]);
        let first = player.remove(1);
        let second = player.remove(1);
        assert_eq!(player.queue(), "a* d");
        player.restore(second);
        player.restore(first);
        assert_eq!(player.queue(), "a* b c d");
        assert_eq!(player.state.shuffle_order, [0, 3, 1, 2]);
    }

    #[test]
    fn clearing_what_follows_keeps_the_song_and_what_played_before() {
        let mut player = Player::new("a b* c c ~e");
        let cut = player.clear();
        assert_eq!((cut.len(), player.queue().as_str()), (3, "a b*"));
        assert_eq!((player.position, &player.state.status), (42.0, &PlaybackStatus::Playing));
        assert!(player.state.endless_held());
        player.restore(cut);
        assert_eq!(player.queue(), "a b* c c ~e");
        assert!(!player.state.endless_held());

        let mut player = Player::shuffled("a b c* d ~e", &[3, 2, 0, 1, 4]);
        let cut = player.clear();
        assert_eq!(player.turns(), "d c*");
        player.restore(cut);
        assert_eq!(player.queue(), "a b c* d ~e");
        assert_eq!(player.state.shuffle_order, [3, 2, 0, 1, 4]);
    }

    #[test]
    fn only_the_cleared_queue_itself_lets_endless_go_on() {
        // Remove, clear, the first five seconds are over.
        let mut player = Player::new("a b* c d ~e");
        let removed = player.remove(2);
        let cleared = player.clear();
        player.commit(removed);
        assert!(player.state.endless_held());
        player.commit(cleared);
        assert!(!player.state.endless_held());

        // Another song comes back while the cleared ones still can.
        let mut player = Player::new("a b* c d ~e");
        let cleared = player.clear();
        let removed = player.remove(0);
        player.restore(removed);
        assert!(player.state.endless_held());
        player.restore(cleared);
        assert!(!player.state.endless_held());

        // Cleared twice, and only one of them is over.
        let mut player = Player::new("a* b");
        let first = player.clear();
        player.run(PlayerCommand::EnqueueNext(song("n")));
        let second = player.clear();
        player.restore(second);
        assert!(player.state.endless_held());
        player.commit(first);
        assert!(!player.state.endless_held());

        // Nothing to clear holds nothing.
        let mut player = Player::new("a*");
        player.run(PlayerCommand::ClearUpNext);
        assert!(!player.state.endless_held());
    }

    #[test]
    fn a_late_refill_cannot_fill_a_cleared_queue() {
        let mut player = Player::new("a* b");
        let asked = player.state.queue_generation;
        let cut = player.clear();
        player.run(PlayerCommand::AppendEndless {
            tracks: vec![song("~late")],
            expected_generation: asked,
        });
        assert_eq!(player.queue(), "a*");
        player.restore(cut);
        assert_eq!(player.queue(), "a* b");
    }

    #[test]
    fn songs_that_endless_threw_away_stay_away() {
        for command in [PlayerCommand::SetEndless(false), PlayerCommand::RefreshEndless] {
            let mut player = Player::new("a* b ~e");
            let cut = player.clear();
            player.run(command);
            player.restore(cut);
            assert_eq!(player.queue(), "a* b");
        }
    }

    #[test]
    fn a_replaced_queue_never_gets_songs_of_the_old_one() {
        let same_again = || PlayerCommand::PlayQueue {
            tracks: vec![song("a"), song("b"), song("c")],
            start_index: 0,
        };
        for command in [
            same_again(),
            PlayerCommand::PlayTrack(song("z")),
            PlayerCommand::ReplaceUpcoming { tracks: vec![song("r")] },
            PlayerCommand::ClearQueue,
        ] {
            let mut player = Player::new("a* b c");
            let cut = player.remove(1);
            player.run(command);
            let before = player.queue();
            assert!(!player.state.can_restore(&cut));
            player.restore(cut);
            assert_eq!(player.queue(), before);
        }
    }

    #[test]
    fn the_last_song_comes_back_paused_at_its_start() {
        for shuffle in [false, true] {
            let mut player = Player::new("a*");
            if shuffle {
                player.run(PlayerCommand::ToggleShuffle);
            }
            let cut = player.remove(0);
            assert_eq!(player.queue(), "");
            player.restore(cut);
            assert_eq!(player.queue(), "a*");
            assert_eq!((player.position, &player.state.status), (0.0, &PlaybackStatus::Paused));
            assert_eq!(player.state.shuffle_order.len(), usize::from(shuffle));
        }
        let mut player = Player::new("a b*");
        let removed = player.remove(0);
        let last = player.remove(0);
        player.restore(last);
        player.restore(removed);
        assert_eq!(player.queue(), "a b*");
    }

    #[test]
    fn shuffle_switched_meanwhile_leaves_the_song_among_the_upcoming_ones() {
        let mut player = Player::new("a* b c ~e");
        let cut = player.remove(1);
        player.run(PlayerCommand::ToggleShuffle);
        player.restore(cut);
        assert_eq!(player.queue(), "a* b c ~e");
        assert_eq!(player.turns(), "a* c b ~e");

        let mut player = Player::shuffled("a* b c", &[0, 2, 1]);
        let cut = player.remove(2);
        player.run(PlayerCommand::ToggleShuffle);
        player.restore(cut);
        assert_eq!(player.queue(), "a* b c");
        assert!(!player.state.is_shuffle_order_active());
    }

    #[test]
    fn every_copy_of_a_dropped_song_returns() {
        let mut player = Player::shuffled("x a* x b x", &[1, 4, 0, 3, 2]);
        let copies = player.state.copies_of("x");
        let cut = player.take(copies, PlayerCommand::RemoveTrackFromQueue("x".into()));
        assert_eq!(player.queue(), "a* b");
        player.restore(cut);
        assert_eq!(player.queue(), "x a* x b x");
        assert_eq!(player.state.shuffle_order, [1, 4, 0, 3, 2]);
    }

    #[test]
    fn long_queues_are_matched_around_a_moved_song() {
        let old: Vec<String> = (0..3_000).map(|i| i.to_string()).collect();
        let mut now = old.clone();
        now.swap(0, 2_999);
        now.insert(1_500, "new".into());
        let found = align(&old, &now);
        assert_eq!((found[0], found[2_999]), (None, None));
        assert_eq!((found[1_000], found[2_000]), (Some(1_000), Some(2_001)));
    }

    #[test]
    fn a_remote_queue_offers_no_way_back() {
        let mut player = Player::new("a* b");
        player.state.remote_device_id = Some("kitchen".into());
        let cut = player.state.cut(vec![1]);
        player.run(PlayerCommand::RemoveFromQueue(1));
        assert!(player.state.seal(cut).is_none());
    }
}
