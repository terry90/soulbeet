//! New picks are listened to in front of the queue. When that is over, the queue comes back paused
//! where it was. The rule is in docs/discovery.md.

use std::collections::HashSet;

use dioxus::prelude::*;

use super::in_player::STARTED;
use super::{PlayerCommand, PlayerContext, PlayerState, PlayerTrack, QueueItemOrigin};

/// Songs that left for good since the queue was put aside. Not part of [`Preview`], because the
/// state of this device is parked as a copy while another one is controlled.
static GONE: GlobalSignal<HashSet<String>> = Signal::global(HashSet::new);

/// What had left for good when control of another device began. One of these songs that stands in
/// the queue here was put into it again by the listener.
#[derive(Debug, Clone, Default)]
pub struct GoneBefore(HashSet<String>);

impl GoneBefore {
    pub fn now() -> Self {
        Self(GONE.peek().clone())
    }

    /// What was dropped or deleted since then.
    pub fn since(&self) -> Vec<String> {
        GONE.peek().difference(&self.0).cloned().collect()
    }
}

/// The queue behind the picks that play now.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Preview {
    /// Empty when nothing was there.
    tracks: Vec<PlayerTrack>,
    index: usize,
    position_secs: f64,
    shuffle_order: Vec<usize>,
    endless_epoch: u64,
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

    /// Songs that were put between the picks play after it.
    fn follow_with<'a>(&mut self, added: impl Iterator<Item = &'a PlayerTrack>) {
        for track in added {
            if self.tracks.iter().all(|t| t.id != track.id) {
                if !self.shuffle_order.is_empty() {
                    self.shuffle_order.push(self.tracks.len());
                }
                self.tracks.push(track.clone());
            }
        }
    }

    /// The listener cleared the queue. Behind these picks nothing waits any more.
    pub(super) fn clear(&mut self) {
        let (picks, epoch) = (std::mem::take(&mut self.picks), self.epoch);
        *self = Self { picks, epoch, ..Default::default() };
    }

    /// If the song it stood on is gone, the next one in the order of play starts from its beginning.
    fn leave_out(&mut self, gone: &HashSet<String>, keep_endless: bool) {
        if keep_endless && gone.is_empty() {
            return;
        }
        let is_gone = |id: &String| gone.contains(id);
        let left = |t: &PlayerTrack| is_gone(&t.id) || t.discovery_track_id.as_ref().is_some_and(is_gone);
        let mut stays: Vec<bool> = self.tracks.iter().map(|t| !left(t)).collect();
        let order = match self.shuffle_order.as_slice() {
            [] => (0..stays.len()).collect(),
            order => order.to_vec(),
        };
        let turn = order.iter().position(|&at| at == self.index).unwrap_or_default();
        if !keep_endless {
            for &at in order.iter().skip(turn + 1) {
                stays[at] &= self.tracks[at].origin != QueueItemOrigin::Endless;
            }
        }
        if !stays.get(self.index).copied().unwrap_or(true) {
            let mut nearest = order[turn..].iter().chain(order[..turn].iter().rev());
            self.index = nearest.find(|&&at| stays[at]).copied().unwrap_or_default();
            self.position_secs = 0.0;
        }
        let place = |at: usize| stays[..at].iter().filter(|stays| **stays).count();
        self.index = place(self.index);
        let order = self.shuffle_order.iter().filter(|&&at| stays[at]);
        self.shuffle_order = order.map(|&at| place(at)).collect();
        let mut stays = stays.iter();
        self.tracks.retain(|_| stays.next().is_some_and(|stays| *stays));
    }
}

impl PlayerState {
    /// `None` while another device is controlled: the queue belongs to this one.
    fn running_preview(&self) -> Option<&Preview> {
        let preview = self.preview.as_ref().filter(|_| self.remote_device_id.is_none());
        preview.filter(|preview| preview.epoch == self.queue_epoch)
    }

    /// A queue comes back when no New pick is left to play.
    pub fn queue_waits(&self) -> bool {
        self.running_preview().is_some_and(Preview::is_waiting)
    }

    /// The queue that waits behind New picks if they start now. A second pick has the same queue
    /// behind it as the first, or none if nothing but picks plays.
    fn behind_picks(&self, position_secs: f64) -> Preview {
        if let Some(preview) = self.running_preview() {
            let mut behind = preview.clone();
            if behind.is_waiting() {
                behind.follow_with(self.queue.iter().filter(|t| !preview.picks.contains(&t.id)));
                return behind;
            }
            if self.has_only_picks(preview) {
                return behind;
            }
        }
        let Some(index) = self.queue_index.filter(|index| *index < self.queue.len()) else {
            return Preview::default();
        };
        Preview {
            tracks: self.queue.clone(),
            index,
            position_secs,
            endless_epoch: self.endless_epoch,
            shuffle_order: match self.is_shuffle_order_active() {
                true => self.shuffle_order.clone(),
                false => Vec::new(),
            },
            mix_slug: self.source_mix_slug.clone(),
            playlist_id: self.source_playlist_id.clone(),
            album_id: self.source_album_id.clone(),
            ..Default::default()
        }
    }

    /// Endless adds nothing while a queue can still come back: a cleared one, or the one behind New
    /// picks, which would never return if songs followed the last pick.
    pub fn endless_waits(&self) -> bool {
        self.endless_held() || self.queue_waits()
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

    /// What Endless put behind the picks is not a choice of the listener.
    fn has_only_picks(&self, preview: &Preview) -> bool {
        let is_pick = |t: &PlayerTrack| preview.picks.contains(&t.id);
        self.current_track.as_ref().is_none_or(is_pick)
            && self.queue.iter().all(|t| is_pick(t) || t.origin == QueueItemOrigin::Endless)
    }

    /// Whether leaving the picks loses nothing that was put into the queue since.
    pub fn plays_only_picks(&self) -> bool {
        self.running_preview()
            .is_some_and(|preview| preview.is_waiting() && self.has_only_picks(preview))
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
        let (behind, epoch, waits) = {
            let state = state.peek();
            (state.behind_picks(*self.position_secs.peek()), state.queue_epoch, state.queue_waits())
        };
        let before = STARTED.peek().clone();
        start();
        let started = {
            let state = state.peek();
            state.queue_epoch != epoch && state.remote_device_id.is_none()
        };
        if started {
            if !waits {
                GONE.write().clear();
            }
            state.write().begin_preview(behind);
            *STARTED.write() = before;
        }
    }

    /// The song was dropped and Undo is over, or it was deleted. A queue that waits comes back
    /// without it. One that is only hidden stays.
    pub fn song_is_gone(&self, id: &str) {
        let id = id.trim();
        if !id.is_empty() && !GONE.peek().contains(id) {
            GONE.write().insert(id.to_string());
        }
    }

    /// The server did not take it.
    pub fn song_is_back(&self, id: &str) {
        if GONE.peek().contains(id.trim()) {
            GONE.write().remove(id.trim());
        }
    }

    /// The pick that plays was pressed again. False when no queue waits or a song was added since.
    pub fn leave_preview(&self) -> bool {
        let only_picks = self.state.peek().plays_only_picks();
        only_picks && self.show_queue_behind()
    }

    // Not a choice of the listener, so a press that still collects its songs stays valid.
    fn show_queue_behind(&self) -> bool {
        let mut state = self.state;
        {
            let mut state = state.write();
            let endless = state.endless.then_some(state.endless_epoch);
            if let Some(preview) = state.preview.as_mut() {
                preview.leave_out(&GONE.peek(), endless == Some(preview.endless_epoch));
            }
        }
        let Some(command) = state.peek().queue_behind() else {
            return false;
        };
        self.dispatcher.call(command);
        true
    }
}

/// Brings the queue back when no pick is left to play. Stands once in a client. `coming` tells that
/// the songs of a queue from another device are still being looked up, which is newer.
pub fn use_queue_after_preview(player: PlayerContext, coming: impl Fn() -> bool + 'static) {
    let over = use_memo(move || player.state.read().preview_is_over());
    use_effect(move || {
        if over() && !coming() {
            player.show_queue_behind();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::testing::settle;
    use crate::{PendingDropItem, PlaybackStatus, Removal, RepeatMode, SongRemovals};
    use std::cell::RefCell;
    use std::rc::Rc;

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
            let mut player = Self::empty();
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

        fn empty() -> Self {
            Self { state: PlayerState::default(), position: 0.0, duration: 0.0 }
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
        // The last one in the order of play is not the last one of the list.
        let mut player = Player::new();
        player.preview(&["x", "y", "z"], 0);
        player.run(PlayerCommand::ToggleShuffle);
        player.state.shuffle_order = vec![0, 2, 1];
        player.state.shuffle_cursor = Some(0);
        player.run(PlayerCommand::Next);
        player.run(PlayerCommand::RemoveTrackFromQueue("z".into()));
        assert!(!player.state.preview_is_over());
        player.run(PlayerCommand::RemoveTrackFromQueue("y".into()));
        assert!(player.state.preview_is_over(), "x was heard, nothing is left to play");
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
            PlayerCommand::LoadQueue {
                tracks: tracks(&["n"]),
                start_index: 0,
                start_position_ms: 0,
                autoplay: true,
            },
            PlayerCommand::ReplaceUpcoming { tracks: tracks(&["n"]) },
            PlayerCommand::ClearQueue,
            PlayerCommand::ClearUpNext,
        ];
        for command in newer {
            let mut player = Player::new();
            player.preview(&["x"], 0);
            player.run(command.clone());
            player.state.endless_holds.clear();
            assert!(!player.state.endless_waits(), "{command:?}");
            player.run(PlayerCommand::TrackEnded);
            player.run(PlayerCommand::TrackEnded);
            assert!(!player.state.preview_is_over(), "{command:?}");
            assert!(player.state.queue_behind().is_none(), "{command:?}");
        }

        let mut player = Player::new();
        player.preview(&["x"], 0);
        player.run(PlayerCommand::EnqueueLast(track("n")));
        assert!(!player.state.plays_only_picks(), "a press would throw the new song away");
    }

    /// The player as a client runs it, on a clock that only the test moves.
    #[derive(Clone, Copy)]
    struct Parts {
        player: PlayerContext,
        songs: SongRemovals<fn() -> String>,
        queue: crate::QueueUndo,
        coming: Signal<bool>,
    }

    struct App {
        dom: VirtualDom,
        parts: Parts,
    }

    impl App {
        /// Plays the New picks `picks` in front of a, b and c, which stood on b at 61 seconds.
        fn listening_to(picks: &'static [&'static str]) -> Self {
            type Slot = Rc<RefCell<Option<Parts>>>;
            // The clock begins at its first use.
            crate::monotonic_ms();
            let slot = Slot::default();
            let app = |slot: Slot| {
                let state = use_signal(PlayerState::default);
                let (mut pos, mut dur) = (use_signal(|| 0.0), use_signal(|| 0.0));
                let apply = use_callback(move |command: PlayerCommand| {
                    let mut state = state;
                    let (mut at, mut end) = (*pos.peek(), *dur.peek());
                    state.write().apply_local_command(&command, &mut at, &mut end);
                    pos.set(at);
                    dur.set(end);
                });
                let offline = use_memo(|| false);
                let player = use_hook(|| PlayerContext::new(state, pos, dur, offline, apply));
                let undo = crate::use_undo_host();
                let waiting = crate::use_pending_drops();
                let queue = crate::use_queue_undo_host(player, undo);
                let coming = use_signal(|| false);
                use_queue_after_preview(player, move || *coming.read());
                let songs = SongRemovals { player, undo, waiting, listener: (|| "anna".into()) as fn() -> String };
                use_hook(|| *slot.borrow_mut() = Some(Parts { player, songs, queue, coming }));
                rsx! {}
            };
            let mut dom = VirtualDom::new_with_props(app, slot.clone());
            dom.rebuild_in_place();
            let parts = slot.borrow_mut().take().unwrap();
            let mut app = Self { dom, parts };
            app.act(|on| on.player.play_queue(tracks(&["a", "b", "c"]), 1));
            app.act(|on| on.player.seek(61.0));
            app.act(|on| on.player.preview(|| on.player.play_queue(tracks(picks), 0)));
            app
        }

        /// Runs `act` in the app and everything that follows from it.
        fn act<T>(&mut self, act: impl FnOnce(Parts) -> T) -> T {
            let parts = self.parts;
            let done = self.dom.in_scope(ScopeId::APP, || act(parts));
            settle(&mut self.dom);
            done
        }

        async fn wait(&mut self, ms: u64) {
            settle(&mut self.dom);
            tokio::time::advance(std::time::Duration::from_millis(ms)).await;
            settle(&mut self.dom);
        }

        fn remove(&mut self, id: &str, removal: Removal) {
            let title = id.to_string();
            let item = PendingDropItem { song_id: id.into(), discovery_track_id: None, title };
            let t = soulbeet_i18n::Translator::default();
            let offered =
                self.act(|on| on.songs.offer(&item, removal, t, |_, _| {}, |_| async {}, |_| async {}));
            assert!(offered);
        }

        /// Shows another device that plays b, and gives what a client puts aside meanwhile.
        fn control(&mut self) -> (PlayerState, f64, GoneBefore) {
            self.act(|on| {
                let mut state = on.player.state_signal();
                let aside = (state.peek().clone(), on.player.position_secs(), GoneBefore::now());
                let mut there = PlayerState::default();
                there.hydrate_restored_session(tracks(&["b", "z"]), 0, PlaybackStatus::Playing);
                there.remote_device_id = Some("kitchen".into());
                state.set(there);
                aside
            })
        }

        /// Back to this device, as every client does it.
        fn local(&mut self, (mut state, mut position, before): (PlayerState, f64, GoneBefore)) {
            self.act(|mut on| {
                let (mut waiting, mut duration) = (on.songs.waiting, 200.0);
                let gone = before.since();
                state.catch_up(&mut position, &mut duration, &mut waiting.write(), |_| {}, &gone);
                on.player.state_signal().set(state);
                on.player.set_progress(position, duration);
            });
        }

        fn undo(&mut self, id: &str) {
            assert!(self.act(|on| on.songs.undo.undo(&format!("remove:{id}"))));
        }

        /// The queue with a star at its song, then the position. A song that plays has no "paused".
        fn shown(&mut self) -> String {
            self.act(|on| {
                let state = on.player.state_signal();
                let state = state.peek();
                let songs = state.queue.iter().enumerate().map(|(at, track)| {
                    let star = if state.queue_index == Some(at) { "*" } else { "" };
                    format!("{star}{} ", track.id)
                });
                let paused = if state.status == PlaybackStatus::Paused { " paused" } else { "" };
                format!("{}{}{paused}", songs.collect::<String>(), on.player.position_secs())
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_that_undo_brought_back_was_never_missing_from_the_queue_that_waits() {
        let mut app = App::listening_to(&["b", "x"]);
        app.remove("b", Removal::Drop);
        assert_eq!(app.shown(), "*x 0");
        app.undo("b");
        assert_eq!(app.shown(), "b *x 0");
        app.wait(6_000).await;
        assert!(app.act(|on| on.player.leave_preview()));
        assert_eq!(app.shown(), "a *b c 61 paused");
    }

    #[tokio::test(start_paused = true)]
    async fn songs_that_are_gone_by_then_are_left_out() {
        for removal in [Removal::Drop, Removal::Delete, Removal::Hide] {
            let mut app = App::listening_to(&["x", "y"]);
            app.remove("b", removal);
            app.wait(5_100).await;
            app.act(|on| on.player.leave_preview());
            let shown = match removal {
                Removal::Hide => "a *b c 61 paused",
                _ => "a *c 0 paused",
            };
            assert_eq!(app.shown(), shown, "{removal:?}, c starts at its beginning");
        }
        // Deleted with its album, or dropped on another device.
        let mut app = App::listening_to(&["x"]);
        app.act(|on| on.player.song_is_gone("a"));
        app.act(|on| on.player.next());
        assert_eq!(app.shown(), "*b c 61 paused");

        // The server kept it.
        let mut app = App::listening_to(&["x"]);
        app.act(|on| on.player.song_is_gone("b"));
        app.act(|on| on.player.song_is_back("b"));
        app.act(|on| on.player.next());
        assert_eq!(app.shown(), "a *b c 61 paused");

        // Nothing is left of it, so Endless goes on.
        let mut app = App::listening_to(&["x"]);
        app.act(|on| ["a", "b", "c"].iter().for_each(|id| on.player.song_is_gone(id)));
        app.act(|on| on.player.next());
        assert_eq!(app.shown(), "*x 200 paused");
        assert!(!app.act(|on| on.player.state_signal().peek().endless_waits()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_dropped_song_stays_in_the_queue_that_came_back_until_undo_is_over() {
        for (removal, then) in [(Removal::Drop, "a *c 0 paused"), (Removal::Hide, "a *b c 61 paused")] {
            let mut app = App::listening_to(&["b"]);
            app.remove("b", removal);
            assert_eq!(app.shown(), "a *b c 61 paused");
            app.wait(5_100).await;
            assert_eq!(app.shown(), then, "{removal:?}");
        }

        let mut app = App::listening_to(&["b"]);
        app.remove("b", Removal::Drop);
        app.undo("b");
        app.wait(6_000).await;
        assert_eq!(app.shown(), "a *b c 61 paused");
    }

    #[test]
    fn in_a_shuffled_queue_the_next_one_in_the_order_of_play_takes_the_place() {
        for (gone, order, ready) in [
            (vec!["b"], [2, 1, 0], "a"),
            (vec!["b"], [0, 2, 1], "c"),
            (vec!["b", "a"], [2, 1, 0], "c"),
        ] {
            let mut player = Player::new();
            player.run(PlayerCommand::ToggleShuffle);
            player.state.shuffle_order = order.to_vec();
            player.preview(&["x"], 0);
            let gone: HashSet<String> = gone.into_iter().map(Into::into).collect();
            player.state.preview.as_mut().unwrap().leave_out(&gone, true);
            player.come_back();
            let track = player.state.current_track.as_ref().unwrap();
            assert_eq!((track.id.as_str(), player.position), (ready, 0.0), "{gone:?} {order:?}");
            assert_eq!(player.state.shuffle_order.len(), 3 - gone.len());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_queue_waits_while_another_device_is_controlled() {
        let mut app = App::listening_to(&["x"]);
        let kitchen = |on: Parts, id: Option<&str>| {
            on.player.state_signal().write().remote_device_id = id.map(Into::into);
        };
        app.act(|on| {
            let mut state = on.player.state_signal();
            let mut state = state.write();
            // Nothing is loaded there.
            state.remote_device_id = Some("kitchen".into());
            (state.current_track, state.queue_index) = (None, None);
            state.queue.clear();
        });
        assert_eq!(app.shown(), "0");
        assert!(!app.act(|on| on.player.leave_preview()));
        app.act(|on| on.player.song_is_gone("c"));
        app.act(|on| kitchen(on, None));
        assert_eq!(app.shown(), "a *b 61 paused");
    }

    #[tokio::test(start_paused = true)]
    async fn a_queue_on_its_way_from_another_device_is_newer() {
        let mut app = App::listening_to(&["x"]);
        app.act(|on| on.coming.clone().set(true));
        app.act(|on| on.player.next());
        assert_eq!(app.shown(), "*x 200 paused");
        app.act(|on| on.coming.clone().set(false));
        assert_eq!(app.shown(), "a *b c 61 paused", "its songs could not be found");

        let mut app = App::listening_to(&["x"]);
        app.act(|on| on.coming.clone().set(true));
        app.act(|on| on.player.next());
        app.act(|on| {
            on.player.play_queue_with_autoplay(tracks(&["n"]), 0, true);
            on.coming.clone().set(false);
        });
        assert_eq!(app.shown(), "*n 0");
    }

    #[tokio::test(start_paused = true)]
    async fn clear_ends_the_wait_and_its_undo_brings_it_back() {
        let waits = |app: &mut App| app.act(|on| on.player.state_signal().peek().queue_waits());
        let mut app = App::listening_to(&["x", "y"]);
        app.act(|on| on.queue.clear_up_next());
        assert!(!waits(&mut app));
        app.act(|on| on.songs.undo.undo("queue:1"));
        assert_eq!(app.shown(), "*x y 0");
        assert!(waits(&mut app));

        app.act(|on| on.queue.clear_up_next());
        app.wait(5_100).await;
        app.act(|on| on.player.next());
        assert_eq!(app.shown(), "*x 200 paused");
        assert!(!app.act(|on| on.player.state_signal().peek().endless_waits()));

        // The next picks have nothing behind them either, the ones before them least of all.
        app.act(|on| on.player.preview(|| on.player.play_queue(tracks(&["z"]), 0)));
        assert!(!waits(&mut app));
        app.act(|on| on.player.next());
        assert_eq!(app.shown(), "*z 200 paused");
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_dropped_for_good_during_control_is_not_in_the_queue_that_comes_back() {
        let mut app = App::listening_to(&["b"]);
        app.remove("b", Removal::Drop);
        assert_eq!(app.shown(), "a *b c 61 paused");
        // Dropped before, and put into the queue again.
        app.act(|on| on.player.song_is_gone("c"));
        let aside = app.control();
        app.wait(5_100).await;
        app.local(aside);
        assert_eq!(app.shown(), "a *c 0 paused");
    }

    #[tokio::test(start_paused = true)]
    async fn what_was_decided_on_another_device_counts_for_the_queue_here() {
        for undo_is_over in [true, false] {
            for (removal, left) in [
                (Removal::Drop, "a *c 0 paused"),
                (Removal::Delete, "a *c 0 paused"),
                (Removal::Hide, "a *b c 61 paused"),
            ] {
                let decided = |app: &mut App| {
                    let aside = app.control();
                    app.remove("b", removal);
                    aside
                };
                // The queue itself waits here.
                let mut app = App::listening_to(&["x"]);
                app.act(|on| on.player.next());
                assert_eq!(app.shown(), "a *b c 61 paused");
                let aside = decided(&mut app);
                app.wait(if undo_is_over { 5_100 } else { 1_000 }).await;
                app.local(aside);
                assert_eq!(app.shown(), left, "{removal:?}, undo is over: {undo_is_over}");

                // New picks wait here, with the queue behind them.
                let mut app = App::listening_to(&["x"]);
                let aside = decided(&mut app);
                app.wait(if undo_is_over { 5_100 } else { 1_000 }).await;
                app.local(aside);
                assert_eq!(app.shown(), "*x 0", "{removal:?}");
                app.wait(5_100).await;
                app.act(|on| on.player.leave_preview());
                assert_eq!(app.shown(), left, "{removal:?} behind New picks");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn endless_waits_for_the_queue_in_the_running_app() {
        let mut app = App::listening_to(&["x", "y"]);
        for (shown, waits) in [("x *y 0", true), ("a *b c 61 paused", false)] {
            app.act(|on| on.player.next());
            assert_eq!(app.shown(), shown);
            assert_eq!(app.act(|on| on.player.state_signal().peek().endless_waits()), waits);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn discarded_endless_songs_stay_out_of_the_queue_behind_picks() {
        for (shuffled, undo) in [(false, false), (true, false), (true, true)] {
            let mut app = App::listening_to(&["x"]);
            app.act(|on| on.player.leave_preview());
            app.act(|on| {
                let player = on.player;
                let generation = player.state_signal().peek().queue_generation;
                player.append_endless(tracks(&["e", "f", "g"]), generation);
                if shuffled {
                    player.toggle_shuffle();
                    player.move_queue_item(5, 3);
                }
                player.select_queue_index(if shuffled { 3 } else { 4 });
                player.enqueue_next(track("n"));
                player.seek(61.0);
            });
            app.act(|on| on.player.preview(|| on.player.play_queue(tracks(&["x", "y"]), 0)));
            if undo {
                app.act(|on| on.queue.clear_up_next());
                app.act(|on| on.player.refresh_endless());
                assert!(app.act(|on| on.songs.undo.undo_latest()));
            } else {
                app.act(|on| on.player.set_endless(false));
            }
            assert!(app.act(|on| on.player.leave_preview()));
            let (paused, next) = if shuffled {
                ("a b c *e n g 61 paused", "a b c e *n g 0")
            } else {
                ("a b c e *f n 61 paused", "a b c e f *n 0")
            };
            assert_eq!(app.shown(), paused);
            app.act(|on| on.player.next());
            assert_eq!(app.shown(), next);
            assert!(!app.act(|on| on.player.state_signal().peek().has_next_track()));
        }
    }

    #[test]
    fn a_preview_without_a_queue_behind_it_only_ends() {
        let mut player = Player::empty();
        player.preview(&["x"], 0);
        assert!(!player.state.endless_waits() && !player.state.plays_only_picks());
        player.preview(&["x", "y"], 1);
        player.run(PlayerCommand::TrackEnded);
        assert!(!player.state.preview_is_over() && player.state.queue_behind().is_none());
    }

    #[test]
    fn a_second_pick_puts_aside_what_was_added_to_an_empty_queue() {
        let mut player = Player::empty();
        player.preview(&["x"], 0);
        player.run(PlayerCommand::EnqueueLastBatch(tracks(&["n", "m"])));
        player.run(PlayerCommand::Next);
        player.position = 12.0;
        player.preview(&["y"], 0);
        assert!(player.state.queue_waits());
        player.come_back();
        assert_eq!((player.queue().as_str(), player.state.queue_index), ("x n m", Some(1)));
        assert_eq!(player.position, 12.0);
    }

    #[test]
    fn what_endless_put_behind_a_pick_waits_only_if_it_was_played() {
        for played in [false, true] {
            let mut player = Player::empty();
            player.preview(&["x"], 0);
            let origin = QueueItemOrigin::Endless;
            player.state.queue.push(PlayerTrack { origin, ..track("e") });
            if played {
                player.run(PlayerCommand::Next);
            }
            player.preview(&["y"], 0);
            assert_eq!(player.state.queue_waits(), played);
        }
    }

    #[test]
    fn songs_added_to_the_picks_join_the_queue_that_waits() {
        for shuffled in [false, true] {
            let mut player = Player::new();
            if shuffled {
                player.run(PlayerCommand::ToggleShuffle);
            }
            let order = player.state.shuffle_order.clone();
            player.preview(&["x"], 0);
            player.run(PlayerCommand::EnqueueLastBatch(tracks(&["n", "b"])));
            player.preview(&["y"], 0);
            player.come_back();
            assert_eq!(player.queue(), "a b c n", "b stands there already");
            assert_eq!((player.state.queue_index, player.position), (Some(1), 61.0));
            if shuffled {
                assert_eq!(player.state.shuffle_order, [order, vec![3]].concat());
            }
        }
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
}
