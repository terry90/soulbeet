//! Songs that stay out of sight while their Drop or deletion can still be undone or is on its way.

use std::future::Future;

use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use soulbeet_i18n::Translator;

use crate::components::favorites::UNDO_HEARTS;
use crate::{PlayerContext, PlayerTrack, QueueCut, UndoHost, UndoNotice, UndoOffer};

/// The next Drop sends the one before, see [`UndoOffer::alone`].
const UNDO_DROPS: &str = "drops";
/// Nothing shortens the five seconds of a deletion, so several can wait.
const UNDO_DELETIONS: &str = "deletions";

/// How a song leaves for good once Undo is over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Removal {
    /// Out of Discovery.
    #[default]
    Drop,
    /// The same for a seasonal song, which was never put to Keep or Drop.
    FromMix,
    /// The file goes.
    Delete,
    /// The file stays for other listeners, without this listener's favorite.
    Hide,
}

impl Removal {
    pub fn drop_of(track: &PlayerTrack) -> Self {
        if track.leaves_with_season() {
            Self::FromMix
        } else {
            Self::Drop
        }
    }

    /// The song was never in the library, so nothing of it can get lost.
    pub fn is_drop(self) -> bool {
        matches!(self, Self::Drop | Self::FromMix)
    }

    pub fn notice(self, t: Translator, title: &str) -> String {
        match self {
            Self::Drop => t.undo_dropped(title),
            Self::FromMix => t.undo_removed_from_mix(title),
            Self::Delete => t.undo_deleting(title),
            Self::Hide => t.undo_hiding(title),
        }
    }

    /// What Undo did. A song that is not in the queue again is told where it is instead.
    pub fn undone(self, t: Translator, title: &str, in_queue: bool) -> String {
        match self {
            Self::Drop if !in_queue => t.undo_back_in_discover(title),
            Self::Drop | Self::FromMix | Self::Delete | Self::Hide => t.undo_restored(title),
        }
    }

    pub fn failure(self, t: Translator, title: &str, error: &str) -> String {
        match self {
            Self::Drop => t.undo_drop_failed(title, error),
            Self::FromMix => t.undo_remove_from_mix_failed(title, error),
            Self::Delete => t.undo_delete_failed(error, title),
            Self::Hide => t.undo_hide_failed(error, title),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingDropItem {
    pub song_id: String,
    pub discovery_track_id: Option<String>,
    pub title: String,
}

impl From<&PlayerTrack> for PendingDropItem {
    fn from(track: &PlayerTrack) -> Self {
        Self {
            song_id: track.id.clone(),
            discovery_track_id: track.discovery_track_id.clone(),
            title: track.title.clone(),
        }
    }
}

impl PendingDropItem {
    /// The library and Discovery ID, as far as the song has them.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        [Some(self.song_id.as_str()), self.discovery_track_id.as_deref()]
            .into_iter()
            .flatten()
            .filter(|id| !id.is_empty())
    }

    /// The same song again is the same action.
    pub fn undo_key(&self) -> String {
        format!("remove:{}", self.ids().next().unwrap_or_default())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingDropQueue(Vec<Waiting>);

#[derive(Debug, Clone, PartialEq)]
struct Waiting {
    item: PendingDropItem,
    removal: Removal,
    /// Where it stood in the queue here, if it was dropped on another device and then left this one.
    place: Option<QueueCut>,
}

impl PendingDropQueue {
    pub fn hide(&mut self, item: PendingDropItem, removal: Removal) {
        if !self.waits(&item) {
            self.0.push(Waiting { item, removal, place: None });
        }
    }

    /// Gives back the place that [`Self::keep_place`] has remembered.
    pub fn show(&mut self, item: &PendingDropItem) -> Option<QueueCut> {
        let at = self.0.iter().position(|other| other.item == *item)?;
        self.0.remove(at).place
    }

    pub fn keep_place(&mut self, id: &str, place: QueueCut) {
        if let Some(waiting) = self.0.iter_mut().find(|other| other.item.ids().any(|own| own == id)) {
            waiting.place = Some(place);
        }
    }

    /// What can still be brought back or has no answer yet, oldest first.
    pub fn waiting(&self) -> impl Iterator<Item = (&PendingDropItem, Removal)> {
        self.0.iter().map(|waiting| (&waiting.item, waiting.removal))
    }

    /// The newest Drop that can still be taken back, also while the notice of another action lies
    /// in front of it, and the title of its song.
    pub fn open_drop(&self, undo: UndoHost) -> Option<(UndoNotice, &str, Removal)> {
        let mut drops = self.0.iter().rev().filter(|other| other.removal.is_drop());
        drops.find_map(|other| {
            Some((undo.peek(&other.item.undo_key())?, other.item.title.as_str(), other.removal))
        })
    }

    /// The song, by either ID, can still be brought back or is on its way.
    pub fn waits(&self, item: &PendingDropItem) -> bool {
        item.ids().any(|id| self.is_hidden(id))
    }

    /// Drops and deletions leave every list. A song that is only hidden leaves the mixes.
    pub fn leaves(&self, track: &PlayerTrack) -> bool {
        let item = PendingDropItem::from(track);
        self.0
            .iter()
            .filter(|other| other.removal != Removal::Hide)
            .any(|other| other.item.ids().any(|id| item.ids().any(|own| own == id)))
    }

    /// The hidden song with this library or Discovery ID.
    pub fn find(&self, id: &str) -> Option<&PendingDropItem> {
        self.0.iter().map(|other| &other.item).find(|item| item.ids().any(|own| own == id))
    }

    pub fn is_hidden(&self, id: &str) -> bool {
        self.find(id).is_some()
    }

    pub fn hidden_ids(&self) -> impl Iterator<Item = &str> {
        self.0.iter().flat_map(|other| other.item.ids())
    }
}

/// Creates the list of the songs that wait for Undo and hands it to everything below.
pub fn use_pending_drops() -> Signal<PendingDropQueue> {
    let waiting = use_signal(PendingDropQueue::default);
    use_context_provider(|| waiting)
}

/// Why nothing can be decided about a song now. Its buttons stay in their places and keep the
/// focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionOff {
    /// It was dropped or deleted, and its device plays on until it has heard of it.
    Leaving,
    /// Its device cannot be reached. A press is handed on all the same: the answer says so.
    Away,
}

impl DecisionOff {
    /// `off` as the buttons get it.
    pub fn takes_a_press(off: Option<Self>) -> bool {
        off != Some(Self::Leaving)
    }
}

/// For a song with these ids, in the player or in any list.
pub fn use_decision_off(ids: Vec<String>) -> Option<DecisionOff> {
    let player = use_hook(try_consume_context::<PlayerContext>);
    let waiting = use_hook(try_consume_context::<Signal<PendingDropQueue>>);
    let off = use_memo(use_reactive((&ids,), move |(ids,)| {
        if waiting.is_some_and(|waiting| ids.iter().any(|id| waiting.read().is_hidden(id))) {
            return Some(DecisionOff::Leaving);
        }
        player?.state_signal().read().waits_for_device_of(&ids).then_some(DecisionOff::Away)
    }));
    off()
}

/// The device another client controls, as far as one of its songs is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherDevice {
    pub id: String,
    pub name: String,
    /// How often the song stands in its queue.
    pub copies: usize,
}

/// Drops and deletions of songs, each with five seconds to take it back.
#[derive(Clone, Copy)]
pub struct SongRemovals<L> {
    pub player: PlayerContext,
    pub undo: UndoHost,
    pub waiting: Signal<PendingDropQueue>,
    /// Who is signed in. A removal is only sent for the listener who pressed.
    pub listener: L,
}

impl<L: Fn() -> String + Copy + 'static> SongRemovals<L> {
    /// The controlled device, if the song stands in its queue.
    pub fn plays_on(&self, item: &PendingDropItem) -> Option<OtherDevice> {
        let state = self.player.state_signal();
        let state = state.peek();
        let id = state.remote_device_id.clone()?;
        let copies = state.copies_of(&item.song_id).len();
        (copies > 0).then(|| OtherDevice {
            id,
            name: state.remote_device_name.clone().unwrap_or_default(),
            copies,
        })
    }

    /// Hides the song and takes it out of the queue. False, and nothing happens, if it already
    /// waits or has no ID at all. One of `undone`, `commit` and `leave` runs, once. `commit` gets
    /// what left the queue. `undone` hears whether the song is in the queue here again, or gets the
    /// other device whose queue it left: there the caller has to bring it back, whichever is
    /// controlled by then. If someone else is signed in by then, the song is only shown again, and
    /// `leave` gets false: it may send nothing.
    pub fn offer<F: Future<Output = ()> + 'static, E: Future<Output = ()> + 'static>(
        mut self,
        item: &PendingDropItem,
        removal: Removal,
        t: Translator,
        undone: impl FnOnce(bool, Option<OtherDevice>) + 'static,
        commit: impl FnOnce(Option<QueueCut>) -> F + 'static,
        leave: impl FnOnce(bool) -> E + 'static,
    ) -> bool {
        if self.waiting.peek().waits(item) {
            return false;
        }
        // A song that is not in the library yet stands in the queue under its Discovery ID.
        let queue = self.player.state_signal();
        let in_queue = |id: &&str| !queue.peek().copies_of(id).is_empty();
        let Some(id) = item.ids().find(in_queue).or_else(|| item.ids().next()) else {
            return false;
        };
        let there = self.plays_on(item);
        let cut = self.player.remove_track_from_queue(id);
        self.waiting.write().hide(item.clone(), removal);

        let pressed = (self.listener)();
        let is_same = move || (self.listener)() == pressed;
        let is_same_leaving = is_same.clone();
        let (back, dropped, left) = (item.clone(), item.clone(), cut.clone());
        let offer = UndoOffer::new(item.undo_key(), removal.notice(t, &item.title))
            .naming(&item.title)
            .on_undo(move || {
                let place = self.waiting.write().show(&back);
                if there.as_ref().is_some_and(|device| self.player.remote_device_id().as_ref() == Some(&device.id)) {
                    self.player.music_chosen();
                }
                // While another device is controlled, the queue here is kept out of sight.
                let elsewhere = self.player.state_signal().peek().remote_device_id.is_some();
                let in_queue =
                    cut.or(place).is_some_and(|cut| self.player.restore_to_queue(cut).is_some() || elsewhere);
                undone(in_queue, there);
            })
            .on_commit(move || {
                let work = is_same().then(|| commit(self.leave_for_good(&dropped, removal).or(left)));
                async move {
                    match work {
                        Some(work) => work.await,
                        None => {
                            self.waiting.write().show(&dropped);
                        }
                    }
                }
            })
            .on_leave(move || leave(is_same_leaving()));
        self.undo.offer(match removal {
            Removal::Drop | Removal::FromMix => offer.group(UNDO_DROPS).alone(),
            Removal::Delete | Removal::Hide => offer.group(UNDO_DELETIONS),
        });
        true
    }

    /// Undo is over. The song also leaves a queue that came back meanwhile from behind New picks,
    /// unless it is only hidden.
    fn leave_for_good(self, item: &PendingDropItem, removal: Removal) -> Option<QueueCut> {
        if removal == Removal::Hide {
            return None;
        }
        item.ids().for_each(|id| self.player.song_is_gone(id));
        let state = self.player.state_signal();
        let id = {
            let state = state.peek();
            let here = state.remote_device_id.is_none();
            item.ids().find(|id| here && !state.copies_of(id).is_empty())
        };
        self.player.remove_track_from_queue(id?)
    }
}

/// Forgets every Drop, deletion and heart that is still open, for a new connection.
pub fn withdraw_removals(undo: UndoHost) {
    undo.withdraw_group(UNDO_DROPS);
    undo.withdraw_group(UNDO_DELETIONS);
    undo.withdraw_group(UNDO_HEARTS);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(song: &str, discovery: Option<&str>) -> PendingDropItem {
        PendingDropItem {
            song_id: song.into(),
            discovery_track_id: discovery.map(Into::into),
            title: song.into(),
        }
    }

    #[test]
    fn a_song_is_hidden_by_both_ids_until_it_is_shown_again() {
        let (first, second) = (item("s1", Some("d1")), item("", Some("d2")));
        let mut queue = PendingDropQueue::default();
        queue.hide(first.clone(), Removal::Drop);
        queue.hide(second.clone(), Removal::Drop);
        assert!(["s1", "d1", "d2"].iter().all(|id| queue.is_hidden(id)));
        assert!(!queue.is_hidden(""));
        assert_eq!(second.undo_key(), "remove:d2");

        queue.show(&first);
        assert_eq!(queue.hidden_ids().collect::<Vec<_>>(), ["d2"]);
    }

    #[test]
    fn a_song_that_is_only_hidden_stays_in_the_library() {
        let track = |id: &str| PlayerTrack { id: id.into(), ..Default::default() };
        let mut queue = PendingDropQueue::default();
        queue.hide(item("kept", None), Removal::Hide);
        queue.hide(item("gone", None), Removal::Delete);
        queue.hide(item("", Some("d1")), Removal::Drop);
        assert!(queue.waits(&item("kept", None)) && !queue.leaves(&track("kept")));
        assert!(queue.leaves(&track("gone")) && !queue.leaves(&track("")));
        let preview = PlayerTrack { discovery_track_id: Some("d1".into()), ..track("other") };
        assert!(queue.leaves(&preview));
    }

    #[test]
    fn a_failed_removal_says_what_went_wrong_and_names_the_song_once() {
        let t = Translator::new(soulbeet_i18n::Locale::En);
        let says = |removal: Removal| removal.failure(t, "Moth Lantern", "The file is locked.");
        assert_eq!(says(Removal::Delete), "Not deleted. The file is locked. (Moth Lantern)");
        assert_eq!(says(Removal::Hide), "Not hidden. The file is locked. (Moth Lantern)");
        assert_eq!(says(Removal::Drop), "Couldn’t drop “Moth Lantern”: The file is locked.");
    }

    use crate::undo::tests::{with_host, Log};
    use crate::{sleep_ms, PlayerCommand, PlayerState};

    /// Two copies of every song, so that a removal has more than one slot to restore.
    fn listening_to(ids: &[&str]) -> PlayerContext {
        let song = |id: &&str| PlayerTrack { id: id.to_string(), title: id.to_string(), ..Default::default() };
        let mut state = Signal::new(PlayerState::default());
        let (pos, dur) = (Signal::new(0.0), Signal::new(0.0));
        let apply = Callback::new(move |cmd: PlayerCommand| {
            state.write().apply_local_command(&cmd, &mut 0.0, &mut 0.0);
        });
        let player = PlayerContext::new(state, pos, dur, Memo::new(|| false), apply);
        player.play_queue(ids.iter().chain(ids).map(song).collect(), 0);
        player
    }

    fn queue_of(player: PlayerContext) -> String {
        let state = player.state_signal();
        let state = state.peek();
        state.queue.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join(" ")
    }

    fn removals(player: PlayerContext, undo: UndoHost) -> SongRemovals<impl Fn() -> String + Copy + 'static> {
        SongRemovals { player, undo, waiting: Signal::new(Default::default()), listener: || "anna".to_string() }
    }

    fn remove<L: Fn() -> String + Copy + 'static>(
        songs: SongRemovals<L>,
        log: &Log,
        id: &str,
        removal: Removal,
    ) -> bool {
        remove_item(songs, log, item(id, None), removal)
    }

    fn remove_item<L: Fn() -> String + Copy + 'static>(
        songs: SongRemovals<L>,
        log: &Log,
        item: PendingDropItem,
        removal: Removal,
    ) -> bool {
        let (undone, sent, left) = (log.clone(), log.clone(), log.clone());
        let a = item.title.clone();
        let (b, c) = (a.clone(), a.clone());
        songs.offer(
            &item,
            removal,
            Translator::default(),
            move |in_queue, there| {
                let place = match there {
                    Some(device) => format!(" on {}, {} times", device.id, device.copies),
                    None if in_queue => String::new(),
                    None => " outside the queue".into(),
                };
                undone.borrow_mut().push(format!("undo {a}{place}"));
            },
            move |_| async move { sent.borrow_mut().push(format!("send {b}")) },
            move |may_send| async move {
                let what = if may_send { "leave" } else { "note" };
                left.borrow_mut().push(format!("{what} {c}"));
            },
        )
    }

    #[test]
    fn a_song_that_waits_for_undo_cannot_be_removed_again() {
        for removal in [Removal::Delete, Removal::Drop, Removal::Hide] {
            let log = with_host(move |undo, log, _| async move {
                let player = listening_to(&["a", "b"]);
                let songs = removals(player, undo);
                assert!(remove(songs, &log, "b", removal));
                sleep_ms(2_000).await;
                for again in [Removal::Delete, Removal::Drop, Removal::Hide] {
                    assert!(!remove(songs, &log, "b", again));
                }
                sleep_ms(100).await;
                assert!(log.borrow().is_empty(), "nothing is sent before the five seconds are over");
                assert_eq!(queue_of(player), "a a");

                assert!(undo.undo("remove:b"));
                assert_eq!(queue_of(player), "a b a b");
                assert!(!songs.waiting.peek().is_hidden("b"));
                sleep_ms(6_000).await;
            });
            assert_eq!(log, ["undo b"], "{removal:?}");
        }
    }

    #[test]
    fn a_song_on_another_device_is_removed_with_one_command() {
        with_host(|undo, log, _| async move {
            let mut state = Signal::new(PlayerState::default());
            state.write().remote_device_id = Some("kitchen".into());
            let sent = log.clone();
            let send = Callback::new(move |cmd: PlayerCommand| sent.borrow_mut().push(format!("{cmd:?}")));
            let (pos, dur) = (Signal::new(0.0), Signal::new(0.0));
            let player = PlayerContext::new(state, pos, dur, Memo::new(|| false), send);
            let songs = removals(player, undo);
            assert!(remove(songs, &log, "b", Removal::Drop));
            for again in [Removal::Drop, Removal::Delete] {
                assert!(!remove(songs, &log, "b", again));
            }
            assert_eq!(*log.borrow(), ["RemoveTrackFromQueue(\"b\")"]);
        });
    }

    #[test]
    fn undo_names_the_device_the_song_left_whichever_is_controlled_by_then() {
        with_host(|undo, log, _| async move {
            let player = listening_to(&["a", "b"]);
            let songs = removals(player, undo);
            let mut state = player.state_signal();
            state.write().remote_device_id = Some("kitchen".into());
            assert!(remove(songs, &log, "b", Removal::Drop));
            state.write().remote_device_id = Some("attic".into());
            let before = player.music_choice();
            assert!(undo.undo("remove:b"));
            assert!(player.music_choice() == before, "the queue of the attic is the same");
            assert!(remove(songs, &log, "elsewhere", Removal::Drop));
            assert!(undo.undo("remove:elsewhere"));
            state.write().remote_device_id = None;
            assert!(remove(songs, &log, "a", Removal::Drop));
            state.write().remote_device_id = Some("attic".into());
            assert!(undo.undo("remove:a"));
            assert_eq!(
                *log.borrow(),
                ["undo b on kitchen, 2 times", "undo elsewhere outside the queue", "undo a"]
            );
        });
    }

    #[test]
    fn a_song_that_returns_to_the_device_under_control_is_a_choice_of_music() {
        with_host(|undo, log, _| async move {
            let player = listening_to(&["a", "b"]);
            let songs = removals(player, undo);
            player.state_signal().write().remote_device_id = Some("kitchen".into());
            assert!(remove(songs, &log, "b", Removal::Drop));
            let before = player.music_choice();
            assert!(undo.undo("remove:b"));
            assert!(player.music_choice() != before);
        });
    }

    #[test]
    fn undo_tells_when_the_queue_of_the_song_is_gone() {
        let log = with_host(|undo, log, _| async move {
            let player = listening_to(&["a", "b"]);
            let songs = removals(player, undo);
            remove(songs, &log, "b", Removal::Drop);
            player.play_queue(vec![PlayerTrack { id: "c".into(), ..Default::default() }], 0);
            assert!(undo.undo("remove:b"));
            assert_eq!(queue_of(player), "c");

            remove(songs, &log, "c", Removal::Drop);
            assert_eq!(queue_of(player), "");
            assert!(undo.undo("remove:c"));
            assert_eq!(queue_of(player), "c");
        });
        assert_eq!(log, ["undo b outside the queue", "undo c"]);

        let t = Translator::default();
        assert_eq!(Removal::Drop.undone(t, "Quiet Antenna", false), "“Quiet Antenna” is back in Discover");
        assert_eq!(Removal::Drop.undone(t, "Quiet Antenna", true), "Restored “Quiet Antenna”");
        assert_eq!(Removal::Delete.undone(t, "Quiet Antenna", false), "Restored “Quiet Antenna”");
    }

    #[test]
    fn a_deletion_keeps_its_five_seconds_whatever_follows() {
        let log = with_host(|undo, log, _| async move {
            let player = listening_to(&["a", "b", "c", "d"]);
            let songs = removals(player, undo);
            remove(songs, &log, "a", Removal::Delete);
            sleep_ms(1_000).await;
            remove(songs, &log, "b", Removal::Delete);
            remove(songs, &log, "c", Removal::Drop);
            sleep_ms(1_000).await;
            remove(songs, &log, "d", Removal::Drop);
            sleep_ms(1_000).await;
            assert_eq!(*log.borrow(), ["send c"], "only the older Drop is sent early");
            assert!(undo.undo("remove:a"));
            sleep_ms(6_000).await;
        });
        assert_eq!(log, ["send c", "undo a", "send b", "send d"]);
    }

    #[test]
    fn every_window_offers_the_same_undo_with_the_same_end() {
        let log = with_host(|undo, log, _| async move {
            let player = listening_to(&["a", "b", "c"]);
            let songs = removals(player, undo);
            let shown = move || {
                let waiting = songs.waiting.peek();
                waiting.open_drop(undo).map(|(notice, title, _)| (notice, title.to_string()))
            };
            assert!(shown().is_none());
            remove(songs, &log, "a", Removal::Drop);
            let end = shown().unwrap().0.deadline_ms;
            assert_eq!(undo.latest(), Some(shown().unwrap().0));

            // A deletion lies in front of it in the big window. The small one still has the Drop.
            sleep_ms(4_900).await;
            remove(songs, &log, "b", Removal::Delete);
            let (notice, title) = shown().unwrap();
            assert_eq!((notice.key.as_str(), title.as_str(), notice.deadline_ms), ("remove:a", "a", end));
            assert_eq!(undo.latest().unwrap().key, "remove:b");
            assert!(undo.undo(&notice.key) && !undo.undo(&notice.key), "two windows, one press counts");
            assert!(shown().is_none());
            assert_eq!(queue_of(player), "a c a c");

            sleep_ms(5_100).await;
            assert!(!undo.undo(&notice.key), "a late press leaves the next song alone");
            assert_eq!(queue_of(player), "a c a c");
        });
        assert_eq!(log, ["undo a", "send b"]);
    }

    #[test]
    fn a_seasonal_song_leaves_as_a_drop_does_and_says_so_in_its_own_words() {
        let log = with_host(|undo, log, _| async move {
            let player = listening_to(&["a", "b"]);
            let songs = removals(player, undo);
            remove(songs, &log, "a", Removal::FromMix);
            assert_eq!(undo.latest().unwrap().message, "Removed “a” from the mix");
            assert_eq!(queue_of(player), "b b");
            assert!(undo.undo("remove:a"));
            assert_eq!(queue_of(player), "a b a b");
            remove(songs, &log, "a", Removal::FromMix);
            assert_eq!(songs.waiting.peek().open_drop(undo).unwrap().2, Removal::FromMix);
            remove(songs, &log, "b", Removal::Drop);
            assert!(!undo.undo("remove:a"), "one Drop waits at a time");
        });
        assert_eq!(log[..2], ["undo a", "send a"]);
        let pick = PlayerTrack { is_discovery: true, ..Default::default() };
        let carol = PlayerTrack { is_seasonal: true, ..pick.clone() };
        assert_eq!([&pick, &carol].map(Removal::drop_of), [Removal::Drop, Removal::FromMix]);
        let t = Translator(crate::Locale::En);
        assert_eq!(Removal::FromMix.failure(t, "a", "gone"), "Couldn’t remove “a” from the mix: gone");
    }

    #[test]
    fn a_second_drop_ends_the_first_and_has_its_own_five_seconds() {
        let log = with_host(|undo, log, _| async move {
            let player = listening_to(&["a", "b"]);
            let songs = removals(player, undo);
            remove(songs, &log, "a", Removal::Drop);
            sleep_ms(1_000).await;
            remove(songs, &log, "b", Removal::Drop);
            assert_eq!(queue_of(player), "");
            assert!(!undo.undo("remove:a"));
            sleep_ms(4_900).await;
            let key = songs.waiting.peek().open_drop(undo).unwrap().0.key;
            assert!(undo.undo(&key));
            assert_eq!(queue_of(player), "b b");
            assert!(!player.state_signal().peek().status.is_playing(), "nothing starts by itself");
        });
        assert_eq!(log, ["send a", "undo b"]);
    }

    #[test]
    fn a_song_without_a_library_id_leaves_the_queue_and_returns_too() {
        let log = with_host(|undo, log, _| async move {
            let player = listening_to(&["a"]);
            let pick = PlayerTrack { discovery_track_id: Some("d1".into()), ..Default::default() };
            player.enqueue_last(pick);
            let songs = removals(player, undo);
            let without_song = PendingDropItem { title: "pick".into(), ..item("", Some("d1")) };
            assert!(remove_item(songs, &log, without_song, Removal::Drop));
            assert_eq!(queue_of(player), "a a");
            assert!(undo.undo("remove:d1"));
            assert_eq!(queue_of(player), "a a ");

            assert!(!remove_item(songs, &log, item("", None), Removal::Drop));
            assert!(undo.latest().is_none(), "a song that nothing names is not dropped");
        });
        assert_eq!(log, ["undo pick"]);
    }

    #[test]
    fn nothing_is_sent_for_the_next_listener() {
        let log = with_host(|undo, log, _| async move {
            let mut signed_in = Signal::new("anna".to_string());
            let SongRemovals { player, undo, waiting, .. } = removals(listening_to(&["a", "b", "c", "d"]), undo);
            let songs = SongRemovals { player, undo, waiting, listener: move || signed_in.peek().clone() };
            remove(songs, &log, "a", Removal::Delete);
            remove(songs, &log, "b", Removal::Drop);
            sleep_ms(1_000).await;
            signed_in.set("ben".into());
            sleep_ms(5_000).await;
            assert!(log.borrow().is_empty());
            assert!(waiting.peek().waiting().next().is_none(), "the songs are back");

            remove(songs, &log, "c", Removal::Delete);
            sleep_ms(6_000).await;
            remove(songs, &log, "d", Removal::Hide);
            signed_in.set(String::new());
            undo.leave().await;
        });
        assert_eq!(log, ["send c", "note d"]);
    }

    #[test]
    fn a_new_connection_forgets_drops_and_deletions() {
        let log = with_host(|undo, log, _| async move {
            let songs = removals(listening_to(&["a", "b"]), undo);
            remove(songs, &log, "a", Removal::Delete);
            remove(songs, &log, "b", Removal::Drop);
            withdraw_removals(undo);
            assert!(undo.latest().is_none());
            sleep_ms(6_000).await;
        });
        assert!(log.is_empty());
    }
}
