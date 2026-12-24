//! What a listener decides about a song: keep it, drop it, love it. One decision at a time for
//! each song, and none about a song that has only just come into the place of another one.

use dioxus::prelude::*;
use soulbeet_i18n::Translator;

use crate::{monotonic_ms, PlayerTrack};

/// What a press on the buttons of a song asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SongDecision {
    /// A Discovery song leaves, with Undo.
    Drop,
    /// A Discovery song stays and becomes a favorite.
    FavoriteAndKeep,
    /// A Discovery song stays.
    Keep,
    /// A song of the library is to go. This only asks.
    Remove,
    /// A seasonal song goes into the library and stays in its mix.
    AddToLibrary,
    /// A seasonal song is to leave its mix. This only asks.
    RemoveFromMix,
    /// The heart of a song that is in the library.
    Favorite(bool),
    /// Starts the radio of the song.
    Radio,
}

impl SongDecision {
    /// What the heart means for this song, for keys and menus without buttons of their own.
    pub fn heart(track: &PlayerTrack) -> Self {
        if track.waits_for_decision() {
            Self::FavoriteAndKeep
        } else {
            Self::Favorite(!track.starred)
        }
    }

    /// Everything that can be decided about this song, in the order of its buttons.
    pub fn all_for(track: &PlayerTrack) -> Vec<Self> {
        if track.waits_for_decision() {
            vec![Self::Drop, Self::FavoriteAndKeep, Self::Keep, Self::Radio]
        } else if track.leaves_with_season() {
            vec![Self::RemoveFromMix, Self::AddToLibrary, Self::heart(track), Self::Radio]
        } else {
            vec![Self::Remove, Self::heart(track), Self::Radio]
        }
    }

    /// Puts a song that is not in the library yet into it.
    pub fn keeps(self) -> bool {
        matches!(self, Self::Keep | Self::FavoriteAndKeep | Self::AddToLibrary)
    }

    pub fn is_a_heart(self) -> bool {
        matches!(self, Self::FavoriteAndKeep | Self::Favorite(true))
    }
}

/// What a screen reader hears after a song was kept. The buttons show it.
pub fn kept_words(t: Translator, favorite: bool) -> &'static str {
    if favorite {
        t.player_favorited()
    } else {
        t.player_kept()
    }
}

/// Where a seasonal song is now. Its buttons do not say it.
pub fn kept_notice(t: Translator, track: &PlayerTrack, favorite: bool) -> Option<&'static str> {
    track.leaves_with_season().then(|| {
        if favorite {
            t.player_favorited_and_added()
        } else {
            t.android_added_to_library()
        }
    })
}

pub fn keep_failed(t: Translator, track: &PlayerTrack, reason: &str) -> String {
    if track.leaves_with_season() {
        t.player_add_to_library_failed(&track.title, reason)
    } else {
        t.player_keep_failed(&track.title, reason)
    }
}

/// The approved time lock: after a decision another song may stand in the place, or in the row
/// that moved up, and for this long no press counts there.
pub const NEXT_SONG_LOCK_MS: u64 = 600;

/// A song as a place shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecisionSong {
    /// The ids of the song, in the library and in Discovery.
    pub ids: Vec<String>,
    /// It waits for its decision.
    pub discovery: bool,
    /// It leaves with its season unless it is added.
    pub seasonal: bool,
    pub favorite: bool,
}

impl DecisionSong {
    pub fn is(&self, ids: &[String]) -> bool {
        self.ids.iter().any(|id| ids.contains(id))
    }

    /// Only such a song can go into a playlist: any other would leave it again.
    pub fn in_library(&self) -> bool {
        !(self.discovery || self.seasonal)
    }

    /// A New pick that is still being added has no ID yet, so nothing can be decided about it.
    pub fn is_ready(&self) -> bool {
        self.in_library() || !self.ids.is_empty()
    }
}

impl From<&PlayerTrack> for DecisionSong {
    fn from(track: &PlayerTrack) -> Self {
        Self {
            ids: song_ids(track.discovery_track_id.as_deref(), &track.id),
            discovery: track.waits_for_decision(),
            seasonal: track.leaves_with_season(),
            favorite: track.starred,
        }
    }
}

/// Both ids of a song without empty or equal ones.
pub fn song_ids(discovery_id: Option<&str>, song_id: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for id in discovery_id.into_iter().chain([song_id]) {
        if !id.is_empty() && !ids.iter().any(|known| known == id) {
            ids.push(id.to_string());
        }
    }
    ids
}

/// The form of a control with words, measured once for the language, the text size and the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordForm {
    /// Icon and word on one line.
    #[default]
    Beside,
    /// The word under its button, on up to two lines.
    Below,
    /// Very large text: icons with a spoken name.
    Icons,
}

impl WordForm {
    /// `beside` and `below` are what the longest words take in each form.
    pub fn choose(room: f64, beside: f64, below: f64) -> Self {
        // Sizes are rounded to fractions of a pixel.
        let fits = |needed: f64| needed <= room + 0.5;
        if fits(beside) {
            Self::Beside
        } else if fits(below) {
            Self::Below
        } else {
            Self::Icons
        }
    }
}

/// What the hidden copy of the words measured, see `DecisionRuler`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DecisionMeasures {
    pub window: Option<f64>,
    /// The narrowest place of a page, the card on Discover.
    pub page: Option<f64>,
    /// The details panel.
    pub panel: Option<f64>,
    /// The inside of the wide card on Discover.
    pub card: Option<f64>,
    pub beside: Option<f64>,
    pub below: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
struct Running {
    ids: Vec<String>,
    decision: SongDecision,
}

/// The decisions of a client that the server has not answered yet, and what all its controls
/// share.
#[derive(Clone, Copy, PartialEq)]
pub struct Decisions {
    running: Signal<Vec<Running>>,
    /// Kept here. A list that was loaded before still says that the song waits.
    kept: Signal<Vec<String>>,
    /// The last song a decision was made about, and when.
    last: CopyValue<Option<(Vec<String>, u64)>>,
    /// In the time of [`monotonic_ms`]. Open to the tests of the apps, which must not wait for it.
    pub locked_until: CopyValue<u64>,
    /// The song whose Drop the listener has just undone.
    undone: CopyValue<Vec<String>>,
    measures: Signal<DecisionMeasures>,
    /// What was decided, for a screen reader. The number makes the same word new again.
    said: Signal<(u32, String)>,
}

/// Creates the store and hands it to everything below.
pub fn use_decisions_provider() -> Decisions {
    let running = use_signal(Vec::new);
    let kept = use_signal(Vec::new);
    let last = use_hook(|| CopyValue::new(None));
    let locked_until = use_hook(|| CopyValue::new(0));
    let undone = use_hook(|| CopyValue::new(Vec::new()));
    let measures = use_signal(DecisionMeasures::default);
    let said = use_signal(|| (0, String::new()));
    use_context_provider(|| Decisions {
        running,
        kept,
        last,
        locked_until,
        undone,
        measures,
        said,
    })
}

impl Decisions {
    /// Claims the song and starts the lock. False while an earlier decision about it runs or while
    /// the lock holds: then nothing may be sent. A Drop is over at once, the others run until
    /// [`Self::end_kept`] or [`Self::end_refused`].
    pub fn begin(mut self, ids: &[String], decision: SongDecision) -> bool {
        if !self.takes(ids, decision) || self.is_running(ids) {
            return false;
        }
        self.last.set(Some((ids.to_vec(), monotonic_ms())));
        self.lock();
        if decision != SongDecision::Drop {
            self.running.write().push(Running {
                ids: ids.to_vec(),
                decision,
            });
        }
        true
    }

    /// The song is in the library now.
    pub fn end_kept(mut self, ids: &[String]) {
        self.kept.write().extend(ids.iter().cloned());
        self.end(ids);
    }

    /// The song waits for its decision again, or still does.
    pub fn end_refused(mut self, ids: &[String]) {
        if self.kept.peek().iter().any(|id| ids.contains(id)) {
            self.kept.write().retain(|id| !ids.contains(id));
        }
        self.end(ids);
        self.came_back();
    }

    /// A song is in the lists again and has moved the rows below it, so no press counts for a moment.
    pub fn came_back(self) {
        self.lock();
    }

    /// The listener took the Drop of this song back. Unlike anything else it can be kept at once.
    pub fn undone(mut self, ids: &[String]) {
        self.came_back();
        self.undone.set(ids.to_vec());
    }

    fn end(mut self, ids: &[String]) {
        if self.is_running(ids) {
            self.running
                .write()
                .retain(|other| !other.ids.iter().any(|id| ids.contains(id)));
        }
    }

    /// The part of the app it belongs to was closed while an answer was on its way, for example by
    /// signing out. Nothing of it may be touched then.
    pub fn is_gone(self) -> bool {
        self.running.try_peek().is_err()
    }

    pub fn end_all(mut self) {
        if !self.running.peek().is_empty() {
            self.running.write().clear();
        }
        if !self.kept.peek().is_empty() {
            self.kept.write().clear();
        }
    }

    /// The song was kept here. Reading it subscribes the component.
    pub fn was_kept(self, ids: &[String]) -> bool {
        self.kept.read().iter().any(|id| ids.contains(id))
    }

    /// It was kept here or is being kept, so it no longer waits for a decision.
    pub fn leaves_picks(self, ids: &[String]) -> bool {
        let running = self.running(ids);
        self.was_kept(ids) || running.is_some_and(SongDecision::keeps)
    }

    /// What is being decided about the song. Reading it subscribes the component.
    pub fn running(self, ids: &[String]) -> Option<SongDecision> {
        self.decision_of(ids, &self.running.read())
    }

    pub fn is_running(self, ids: &[String]) -> bool {
        self.decision_of(ids, &self.running.peek()).is_some()
    }

    fn decision_of(self, ids: &[String], running: &[Running]) -> Option<SongDecision> {
        running
            .iter()
            .find(|other| other.ids.iter().any(|id| ids.contains(id)))
            .map(|other| other.decision)
    }

    /// A decision about the song was the last one here.
    pub(crate) fn decided_last(self, ids: &[String]) -> bool {
        let last = self.last.peek();
        last.as_ref()
            .is_some_and(|(decided, _)| decided.iter().any(|id| ids.contains(id)))
    }

    /// A place that showed `before` shows `now`. Only a decision about one of them locks it: the
    /// next song came, or a refused one came back. A place that was only just opened locks nothing.
    pub(crate) fn place_changed(self, before: &DecisionSong, now: &DecisionSong) {
        if before.ids.is_empty() {
            return;
        }
        let decided = self.last.peek().as_ref().is_some_and(|(ids, at)| {
            let ago = monotonic_ms().saturating_sub(*at);
            before.is(ids) && ago < 10_000 || now.is(ids) && ago < 60_000
        });
        if decided {
            self.lock();
        }
    }

    /// A list or another device may still say that a song waits which was kept here.
    pub fn settle(self, track: &mut PlayerTrack) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        if track.is_discovery && self.is_kept(&ids) {
            track.is_discovery = false;
            track.discovery_track_id = None;
            track.days_remaining = None;
        }
    }

    /// Like [`Self::leaves_picks`] without subscribing.
    fn is_kept(self, ids: &[String]) -> bool {
        self.kept.peek().iter().any(|id| ids.contains(id))
            || self.decision_of(ids, &self.running.peek()).is_some_and(SongDecision::keeps)
    }

    /// Control of another device began or ended: another song stands in every place of the player.
    pub fn player_changed(self) {
        self.lock();
    }

    fn lock(mut self) {
        self.locked_until.set(monotonic_ms() + NEXT_SONG_LOCK_MS);
        self.undone.set(Vec::new());
    }

    pub fn is_locked(self) -> bool {
        monotonic_ms() < *self.locked_until.peek()
    }

    /// Whether this decision about this song counts now. Buttons, keys, menus and other windows
    /// all have to ask.
    pub fn takes(self, ids: &[String], decision: SongDecision) -> bool {
        !self.is_locked() || decision.keeps() && self.undone.peek().iter().any(|id| ids.contains(id))
    }

    /// Says a result once, politely.
    pub fn say(mut self, words: &str) {
        let count = self.said.peek().0.wrapping_add(1);
        self.said.set((count, words.to_string()));
    }

    pub(crate) fn said(self) -> (u32, String) {
        self.said.read().clone()
    }

    pub(crate) fn measure(mut self, change: impl FnOnce(&mut DecisionMeasures)) {
        let mut next = *self.measures.peek();
        change(&mut next);
        if next != *self.measures.peek() {
            self.measures.set(next);
        }
    }

    /// The form of the words on a page. The full player and the card on Discover share it.
    pub fn page_form(self) -> WordForm {
        let m = self.measures.read();
        form(m.page, m.beside, m.below)
    }

    pub fn panel_form(self) -> WordForm {
        let m = self.measures.read();
        form(m.panel, m.beside, m.below)
    }

    /// The wide card gives its words 12 px at their sides, not 8.
    pub fn card_form(self) -> WordForm {
        let m = self.measures.read();
        form(m.card, m.beside.map(|width| width + 24.0), m.below)
    }

    /// Below 768 px, where rows show two buttons of 40 px.
    pub fn on_phone(self) -> bool {
        self.measures.read().window.is_some_and(|width| width < 768.0)
    }
}

fn form(room: Option<f64>, beside: Option<f64>, below: Option<f64>) -> WordForm {
    match (room, beside, below) {
        (Some(room), Some(beside), Some(below)) => WordForm::choose(room, beside, below),
        _ => WordForm::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::testing;

    /// Runs `check` with a store. Not while a component is drawn: a failed assertion would be
    /// caught there and the test would pass.
    fn with_decisions(check: fn(Decisions)) {
        let mut dom = VirtualDom::new(|| {
            use_decisions_provider();
            rsx! {}
        });
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::APP, || check(consume_context::<Decisions>()));
    }

    fn ids(id: &str) -> Vec<String> {
        vec![id.to_string()]
    }

    fn song(id: &str) -> DecisionSong {
        DecisionSong {
            ids: ids(id),
            discovery: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_song_is_known_by_both_ids_without_empty_or_equal_ones() {
        assert_eq!(song_ids(Some("disc-1"), "song-9"), ["disc-1", "song-9"]);
        assert_eq!(song_ids(Some("same"), "same"), ["same"]);
        assert_eq!(song_ids(Some("disc-1"), ""), ["disc-1"]);
        assert_eq!(song_ids(None, "song-9"), ["song-9"]);
        assert!(song_ids(Some(""), "").is_empty());
    }

    #[test]
    fn a_seasonal_song_is_never_put_to_keep_or_drop() {
        let rolling = PlayerTrack {
            id: "carol".into(),
            is_discovery: true,
            ..Default::default()
        };
        let seasonal = PlayerTrack { is_seasonal: true, ..rolling.clone() };
        assert!(DecisionSong::from(&rolling).discovery);
        assert!(!DecisionSong::from(&seasonal).discovery);
        assert_eq!(SongDecision::heart(&rolling), SongDecision::FavoriteAndKeep);
        assert_eq!(SongDecision::heart(&seasonal), SongDecision::Favorite(true));
        let offered = SongDecision::all_for(&seasonal);
        assert!(!offered.contains(&SongDecision::Keep) && !offered.contains(&SongDecision::Drop));
        assert_eq!(
            crate::TrackRowState::of(&seasonal, false),
            crate::TrackRowState::of(&PlayerTrack { is_discovery: false, ..seasonal.clone() }, false),
        );
    }

    #[test]
    fn a_second_decision_waits_until_the_first_is_answered() {
        with_decisions(|decisions| {
            let both = song_ids(Some("disc"), "song");
            assert!(decisions.begin(&both, SongDecision::Keep));
            assert!(!decisions.begin(&both, SongDecision::Keep));
            assert!(!decisions.begin(&ids("song"), SongDecision::FavoriteAndKeep));
            assert_eq!(decisions.running(&ids("disc")), Some(SongDecision::Keep));
            assert!(!decisions.is_running(&ids("other")));

            assert!(decisions.leaves_picks(&ids("song")));
            decisions.end_refused(&ids("song"));
            assert_eq!(decisions.running(&both), None);
            assert!(!decisions.leaves_picks(&both), "it waits again");

            decisions.locked_until.clone().set(0);
            assert!(decisions.begin(&both, SongDecision::Keep));
            decisions.end_kept(&both);
            assert!(decisions.was_kept(&ids("disc")) && decisions.was_kept(&ids("song")));
            decisions.end_refused(&both);
            assert!(!decisions.was_kept(&both), "refused after all");
        });
    }

    #[test]
    fn a_song_that_comes_back_late_locks_the_rows_that_it_moves() {
        with_decisions(|decisions| {
            let open = |decisions: Decisions| decisions.locked_until.clone().set(0);
            assert!(decisions.begin(&ids("a"), SongDecision::Keep));
            open(decisions);
            assert!(decisions.begin(&ids("b"), SongDecision::Drop));
            open(decisions);

            decisions.end_refused(&ids("a"));
            assert!(!decisions.begin(&ids("c"), SongDecision::Drop), "the row of c moved down");
            open(decisions);

            decisions.undone(&ids("b"));
            for decision in [SongDecision::Drop, SongDecision::Radio] {
                assert!(!decisions.takes(&ids("b"), decision));
            }
            assert!(!decisions.takes(&ids("c"), SongDecision::Keep));
            assert!(decisions.begin(&ids("b"), SongDecision::Keep), "kept after all");
            assert!(!decisions.takes(&ids("b"), SongDecision::Keep), "once");
        });
    }

    #[test]
    fn a_view_that_is_opened_on_the_song_decided_last_takes_a_press_at_once() {
        with_decisions(|decisions| {
            assert!(decisions.begin(&ids("a"), SongDecision::Keep));
            decisions.locked_until.clone().set(0);
            decisions.place_changed(&DecisionSong::default(), &song("a"));
            assert!(!decisions.is_locked());
        });
    }

    #[test]
    fn a_decision_locks_the_next_song_and_a_change_by_itself_does_not() {
        with_decisions(|decisions| {
            decisions.place_changed(&song("a"), &song("b"));
            assert!(!decisions.is_locked());

            assert!(decisions.begin(&ids("a"), SongDecision::Drop));
            assert!(!decisions.is_running(&ids("a")), "nothing to wait for");
            assert!(decisions.is_locked());
            assert!(!decisions.begin(&ids("b"), SongDecision::Keep));
        });
        with_decisions(|decisions| {
            assert!(decisions.begin(&ids("a"), SongDecision::Keep));
            assert!(!decisions.begin(&ids("b"), SongDecision::Drop), "the row that moved up");
        });
        with_decisions(|decisions| {
            assert!(decisions.begin(&ids("a"), SongDecision::Keep));
            decisions.locked_until.clone().set(0);
            decisions.place_changed(&song("b"), &song("a"));
            assert!(decisions.is_locked(), "a refused song comes back");
        });
        with_decisions(|decisions| {
            assert!(decisions.begin(&ids("a"), SongDecision::Keep));
            decisions.locked_until.clone().set(0);
            decisions.place_changed(&song("a"), &song("b"));
            assert!(decisions.is_locked(), "the kept song gave its place away late");
        });
    }

    #[test]
    fn when_control_begins_or_ends_no_press_and_no_key_counts_for_a_moment() {
        with_decisions(|decisions| {
            decisions.player_changed();
            assert!(!decisions.begin(&ids("a"), SongDecision::Drop));
            decisions.locked_until.clone().set(0);
            assert!(decisions.begin(&ids("a"), SongDecision::Drop));
        });
    }

    #[test]
    fn a_kept_song_stays_kept_whatever_an_old_state_says() {
        with_decisions(|decisions| {
            let waiting = |id: &str| PlayerTrack {
                id: id.into(),
                is_discovery: true,
                discovery_track_id: Some(format!("disc-{id}")),
                days_remaining: Some(3),
                ..Default::default()
            };
            assert!(decisions.begin(&ids("disc-a"), SongDecision::Keep));
            for answered in [false, true] {
                if answered {
                    decisions.end_kept(&ids("disc-a"));
                }
                let mut track = waiting("a");
                decisions.settle(&mut track);
                assert!(!track.is_discovery && track.days_remaining.is_none());
                assert_eq!(track.discovery_track_id, None);
            }
            let mut other = waiting("b");
            decisions.settle(&mut other);
            assert_eq!(other, waiting("b"));

            decisions.end_refused(&ids("disc-a"));
            let mut track = waiting("a");
            decisions.settle(&mut track);
            assert!(track.is_discovery, "refused, so it waits again");
        });
    }

    #[test]
    fn only_a_pick_without_any_id_is_not_ready() {
        for (discovery_id, id, ready) in
            [(None, "", false), (Some(""), "", false), (Some("d"), "", true), (None, "s", true)]
        {
            let mut track = PlayerTrack {
                id: id.into(),
                discovery_track_id: discovery_id.map(Into::into),
                is_discovery: true,
                ..Default::default()
            };
            assert_eq!(DecisionSong::from(&track).is_ready(), ready, "{discovery_id:?} {id:?}");
            track.is_discovery = false;
            assert!(DecisionSong::from(&track).is_ready());
        }
    }

    #[test]
    fn the_heart_of_a_pick_keeps_it() {
        let mut track = PlayerTrack { is_discovery: true, ..Default::default() };
        assert_eq!(SongDecision::heart(&track), SongDecision::FavoriteAndKeep);
        track.is_discovery = false;
        assert_eq!(SongDecision::heart(&track), SongDecision::Favorite(true));
        track.starred = true;
        assert_eq!(SongDecision::heart(&track), SongDecision::Favorite(false));
    }

    #[test]
    fn the_form_follows_what_the_longest_words_take() {
        for (room, form) in [
            (332.0, WordForm::Beside),
            (318.2, WordForm::Beside),
            (317.0, WordForm::Below),
            (262.0, WordForm::Below),
            (190.0, WordForm::Icons),
        ] {
            assert_eq!(WordForm::choose(room, 318.4, 214.0), form, "{room}");
        }
    }

    #[test]
    fn a_late_answer_knows_that_its_part_of_the_app_was_closed() {
        use std::{cell::RefCell, rc::Rc};
        type Seen = Rc<RefCell<Option<(Decisions, Signal<bool>)>>>;

        #[component]
        fn Studio(open: Signal<bool>) -> Element {
            let seen = use_context::<Seen>();
            let decisions = use_decisions_provider();
            use_hook(|| *seen.borrow_mut() = Some((decisions, open)));
            rsx! {}
        }

        let seen = Seen::default();
        let mut dom = VirtualDom::new_with_props(
            |seen: Seen| {
                use_context_provider(|| seen);
                let open = use_signal(|| true);
                rsx! {
                    if open() {
                        Studio { open }
                    }
                }
            },
            seen.clone(),
        );
        dom.rebuild_in_place();
        let (decisions, mut open) = seen.take().unwrap();
        assert!(!dom.in_scope(ScopeId::ROOT, || decisions.is_gone()));
        dom.in_scope(ScopeId::ROOT, || open.set(false));
        testing::settle(&mut dom);
        assert!(dom.in_scope(ScopeId::ROOT, || decisions.is_gone()));
    }
}
