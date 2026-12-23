//! Ratings on their way to the server, and new one-star ratings that can still be taken back.
//!
//! One request is under way for a song at most, so an older rating can never arrive after a newer
//! one. While one-star deletion is on, or may be on, one star waits for Undo before it is sent.

use std::collections::HashMap;
use std::future::Future;

use dioxus::prelude::*;
use soulbeet_i18n::Translator;

use crate::undo::monotonic_ms;
use crate::{UndoHost, UndoOffer, UndoWarning};

const UNDO_ONE_STAR: &str = "one-star";

/// A press on the same star within this time belongs to the one before.
const SAME_PRESS_MS: u64 = 500;

/// How long the server may take to report a rating back that was sent from here.
const ECHO_MS: u64 = 30_000;

/// Stands in for the title while the sentence around it is taken apart.
const TITLE_MARK: &str = "\u{FFFC}";

/// What this player knows about the deletion of songs rated one star.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OneStarDeletion {
    #[default]
    Checking,
    On,
    Off,
    /// The setting could not be read, so it may be on.
    Unknown,
}

impl OneStarDeletion {
    pub fn known(enabled: bool) -> Self {
        if enabled {
            Self::On
        } else {
            Self::Off
        }
    }

    pub fn is_known(self) -> bool {
        matches!(self, Self::On | Self::Off)
    }

    pub fn may_delete(self) -> bool {
        self != Self::Off
    }

    /// What the notice for one star says.
    pub fn warning(self, t: Translator, title: &str) -> UndoWarning {
        let sentence = match self {
            Self::On => t.undo_one_star(TITLE_MARK),
            _ => t.undo_one_star_unknown(TITLE_MARK),
        };
        let (before, after) = sentence.split_once(TITLE_MARK).unwrap_or((&sentence, ""));
        UndoWarning {
            before: before.to_string(),
            title: title.to_string(),
            after: after.to_string(),
            link: t.undo_one_star_link().to_string(),
        }
    }
}

impl From<Option<bool>> for OneStarDeletion {
    fn from(enabled: Option<bool>) -> Self {
        enabled.map_or(Self::Unknown, Self::known)
    }
}

/// What to do after a rating was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatingStep {
    Send,
    /// Offer Undo first.
    Hold,
    /// The request under way takes care of it.
    Wait,
    /// The star that waits was pressed again. What is shown stays, or Undo has changed it.
    Same,
}

/// How the answer to a request leaves a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatingEnd {
    /// The server has this rating.
    Settled(u8),
    /// The listener rated the song again in the meantime. Send that.
    Again,
    /// A newer one star waits for Undo. What is shown stays.
    Held,
    /// Not saved, and this is what the server has.
    Back(u8),
    /// Not asked for any more.
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Open {
    confirmed: u8,
    wished: u8,
    under_way: bool,
    /// What the server reported last while a request is under way, and whether that was this
    /// request or came after it.
    heard: Option<(u8, bool)>,
    /// The rating to return to, while one star waits for Undo.
    held_over: Option<u8>,
    pressed_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenRatings {
    open: HashMap<String, Open>,
    /// Sent from here and not reported back yet, oldest first, with the time.
    sent: HashMap<String, Vec<(u8, u64)>>,
}

impl OpenRatings {
    /// `shown` counts only if nothing is open for the song. Only one star is ever put on `hold`.
    /// `None` takes the star back that waits: it was pressed again.
    pub fn press(
        &mut self,
        song: &str,
        shown: u8,
        rating: u8,
        hold: bool,
        now: u64,
    ) -> Option<RatingStep> {
        if let Some(open) = self.open.get_mut(song).filter(|open| open.held_over.is_some()) {
            // The star that is shown clears the rating, so its second press asks for none.
            if rating <= 1 {
                let quick = now.saturating_sub(open.pressed_ms) < SAME_PRESS_MS;
                open.pressed_ms = now;
                return quick.then_some(RatingStep::Same);
            }
        }
        if hold && self.shown(song).unwrap_or(shown) == 1 {
            return Some(RatingStep::Same);
        }
        let open = self.open.entry(song.to_string()).or_insert(Open {
            confirmed: shown,
            wished: shown,
            under_way: false,
            heard: None,
            held_over: None,
            pressed_ms: now,
        });
        open.held_over = hold.then_some(open.wished);
        open.wished = rating;
        open.pressed_ms = now;
        Some(match (hold, open.under_way) {
            (true, _) => RatingStep::Hold,
            (false, true) => RatingStep::Wait,
            (false, false) => RatingStep::Send,
        })
    }

    fn shown(&self, song: &str) -> Option<u8> {
        self.open.get(song).map(|open| open.wished)
    }

    /// What the server had when the open rating was given.
    fn confirmed(&self, song: &str) -> Option<u8> {
        self.open.get(song).map(|open| open.confirmed)
    }

    /// The five seconds are over.
    pub fn release(&mut self, song: &str) -> RatingStep {
        let Some(open) = self.open.get_mut(song) else {
            return RatingStep::Wait;
        };
        if open.held_over.take().is_some() && !open.under_way {
            RatingStep::Send
        } else {
            RatingStep::Wait
        }
    }

    /// Undo. Returns the rating the song had before.
    pub fn take_back(&mut self, song: &str) -> Option<u8> {
        let open = self.open.get_mut(song)?;
        let before = open.held_over.take()?;
        open.wished = before;
        if !open.under_way {
            self.open.remove(song);
        }
        Some(before)
    }

    /// The rating to ask the server for now.
    pub fn send(&mut self, song: &str, now: u64) -> Option<u8> {
        let open = self.open.get_mut(song)?;
        if open.under_way || open.held_over.is_some() {
            return None;
        }
        open.under_way = true;
        open.heard = None;
        let rating = open.wished;
        self.sent.retain(|_, sent| {
            sent.retain(|(_, at)| now.saturating_sub(*at) < ECHO_MS);
            !sent.is_empty()
        });
        self.sent.entry(song.to_string()).or_default().push((rating, now));
        Some(rating)
    }

    pub fn answered(&mut self, song: &str, sent: u8, confirmed: u8) -> RatingEnd {
        let heard = self.open.get(song).and_then(|open| open.heard);
        let newest = heard.filter(|(_, after)| *after).map(|(rating, _)| rating);
        self.end(song, sent, newest.unwrap_or(confirmed))
    }

    /// The server has not taken it.
    pub fn refused(&mut self, song: &str, sent: u8) -> RatingEnd {
        let Some(open) = self.open.get(song) else {
            return RatingEnd::Gone;
        };
        let has = open.heard.map_or(open.confirmed, |(rating, _)| rating);
        self.found(song, sent, has)
    }

    /// The answer was lost, and this is what the server has.
    pub fn found(&mut self, song: &str, sent: u8, has: u8) -> RatingEnd {
        if let Some(own) = self.sent.get_mut(song).filter(|_| has != sent) {
            // It will not be reported back, but somebody else may give the same rating.
            own.pop_if(|(rating, _)| *rating == sent);
        }
        match self.end(song, sent, has) {
            RatingEnd::Settled(has) if has != sent => RatingEnd::Back(has),
            end => end,
        }
    }

    fn end(&mut self, song: &str, sent: u8, has: u8) -> RatingEnd {
        let Some(open) = self.open.get_mut(song).filter(|open| open.under_way) else {
            return RatingEnd::Gone;
        };
        open.under_way = false;
        open.confirmed = has;
        if let Some(before) = &mut open.held_over {
            *before = has;
            return RatingEnd::Held;
        }
        if open.wished != sent {
            return RatingEnd::Again;
        }
        self.open.remove(song);
        RatingEnd::Settled(has)
    }

    /// Whether the request under way has reached the server, by what the server reported since.
    /// Another rating the listener gave meanwhile makes the question idle.
    fn known_without_answer(&self, song: &str, sent: u8) -> Option<u8> {
        let open = self.open.get(song)?;
        match open.heard {
            Some((rating, true)) => Some(rating),
            _ if open.wished != sent && open.held_over.is_none() => Some(open.confirmed),
            _ => None,
        }
    }

    /// The server says what it has. False when what is shown here is newer.
    pub fn reported(&mut self, song: &str, rating: u8, now: u64) -> bool {
        let own = self.own_echo(song, rating, now);
        let Some(open) = self.open.get_mut(song) else {
            return own != Some(Echo::Older);
        };
        if open.under_way {
            if own != Some(Echo::Older) {
                let after = open.heard.is_some_and(|(_, after)| after);
                open.heard = Some((rating, after || own == Some(Echo::Last)));
            }
            return false;
        }
        if own.is_some() || rating == open.confirmed {
            return false;
        }
        self.open.remove(song);
        true
    }

    /// A rating that was sent from here comes back once.
    fn own_echo(&mut self, song: &str, rating: u8, now: u64) -> Option<Echo> {
        let sent = self.sent.get_mut(song)?;
        sent.retain(|(_, at)| now.saturating_sub(*at) < ECHO_MS);
        let at = sent.iter().position(|(own, _)| *own == rating)?;
        sent.drain(..=at);
        Some(if sent.is_empty() { Echo::Last } else { Echo::Older })
    }

    fn held(&self) -> Vec<String> {
        let held = self.open.iter().filter(|(_, open)| open.held_over.is_some());
        held.map(|(song, _)| song.clone()).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Echo {
    Last,
    /// A later one is on its way.
    Older,
}

/// The open ratings of this player, with Undo for one star.
#[derive(Clone, Copy)]
pub struct Ratings {
    undo: UndoHost,
    open: Signal<OpenRatings>,
}

pub fn use_ratings(undo: UndoHost) -> Ratings {
    let open = use_signal(OpenRatings::default);
    Ratings { undo, open }
}

fn undo_key(song: &str) -> String {
    format!("one-star:{song}")
}

impl Ratings {
    /// Notes a rating. One star for the file of a song in the library waits when `deletion` may
    /// delete it.
    pub fn press(
        mut self,
        song: &str,
        shown: u8,
        rating: u8,
        deletion: Option<OneStarDeletion>,
    ) -> RatingStep {
        let hold = rating == 1 && deletion.is_some_and(OneStarDeletion::may_delete);
        let now = monotonic_ms();
        let step = self.open.write().press(song, shown, rating, hold, now);
        match step {
            None => {
                self.undo.undo(&undo_key(song));
                RatingStep::Same
            }
            Some(step) => {
                if matches!(step, RatingStep::Send | RatingStep::Wait) {
                    self.undo.withdraw(&undo_key(song));
                }
                step
            }
        }
    }

    /// Offers Undo for one star. One of `undone`, `send` and `leave` runs, once, or none if the
    /// song gets another rating or the session ends. `undone` gets the rating from before.
    pub fn hold<F: Future<Output = ()> + 'static>(
        self,
        song: &str,
        warning: UndoWarning,
        undone: impl FnOnce(u8) + 'static,
        send: impl FnOnce() -> F + 'static,
        leave: impl FnOnce() + 'static,
    ) {
        let mut open = self.open;
        let message = format!("{}{}{}", warning.before, warning.title, warning.after);
        let (back, due) = (song.to_string(), song.to_string());
        self.undo.offer(
            UndoOffer::new(undo_key(song), message)
                .warning(warning)
                .group(UNDO_ONE_STAR)
                .on_undo(move || {
                    let before = open.write().take_back(&back);
                    if let Some(before) = before {
                        undone(before);
                    }
                })
                .on_commit(move || {
                    let step = open.write().release(&due);
                    async move {
                        if step == RatingStep::Send {
                            send().await;
                        }
                    }
                })
                .on_leave(move || {
                    leave();
                    async {}
                }),
        );
    }

    /// What the listener chose for a song and the server does not have yet.
    pub fn shown(self, song: &str) -> Option<u8> {
        self.open.read().shown(song)
    }

    /// What an open rating replaces. The computer may have slept while it waited for Undo, so the
    /// song may have another one by now.
    pub fn replaced(self, song: &str) -> Option<u8> {
        self.open.peek().confirmed(song)
    }

    pub fn send(mut self, song: &str) -> Option<u8> {
        self.open.write().send(song, monotonic_ms())
    }

    pub fn answered(mut self, song: &str, sent: u8, confirmed: u8) -> RatingEnd {
        self.open.write().answered(song, sent, confirmed)
    }

    pub fn refused(mut self, song: &str, sent: u8) -> RatingEnd {
        self.open.write().refused(song, sent)
    }

    /// See [`OpenRatings::found`].
    pub fn found(mut self, song: &str, sent: u8, has: u8) -> RatingEnd {
        self.open.write().found(song, sent, has)
    }

    /// What the server has, or had, if nobody needs to ask it after a lost answer.
    pub fn known_without_answer(self, song: &str, sent: u8) -> Option<u8> {
        self.open.peek().known_without_answer(song, sent)
    }

    /// The server reports the rating of a song. False when what is shown here is newer. A rating
    /// given somewhere else ends the one star that waits here.
    pub fn reported(mut self, song: &str, rating: u8) -> bool {
        let news = self.open.write().reported(song, rating, monotonic_ms());
        if news {
            self.undo.withdraw(&undo_key(song));
        }
        news
    }

    /// The song is gone, and its stars with it.
    pub fn forget(mut self, song: &str) {
        self.undo.withdraw(&undo_key(song));
        let mut open = self.open.write();
        open.open.remove(song);
        open.sent.remove(song);
    }

    /// Before signing out: every star that still waits is taken back and never sent.
    pub fn take_back_all(self) {
        let held = self.open.peek().held();
        for song in held {
            self.undo.undo(&undo_key(&song));
        }
    }

    /// Another account: nothing of the last one is sent or shown.
    pub fn forget_all(mut self) {
        self.undo.withdraw_group(UNDO_ONE_STAR);
        self.open.set(OpenRatings::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sleep_ms;
    use crate::undo::tests::{with_host, Log};

    #[test]
    fn a_newer_rating_replaces_the_one_that_waits() {
        let mut open = OpenRatings::default();
        assert_eq!(open.press("a", 3, 1, true, 0), Some(RatingStep::Hold));
        assert_eq!(open.send("a", 0), None, "one star waits for Undo");
        assert_eq!(open.confirmed("a"), Some(3), "what the star replaces");
        assert_eq!(open.press("a", 1, 4, false, 100), Some(RatingStep::Send));
        assert_eq!(open.release("a"), RatingStep::Wait, "a late timer sends nothing");
        assert_eq!(open.take_back("a"), None);
        assert_eq!(open.send("a", 100), Some(4));
        assert_eq!(open.refused("a", 4), RatingEnd::Back(3), "not the star that was never sent");
        assert!(open.open.is_empty());
    }

    #[test]
    fn the_star_that_waits_is_taken_back_by_a_later_press_and_not_by_a_double_press() {
        for again in [0, 1] {
            let mut open = OpenRatings::default();
            open.press("a", 4, 1, true, 1_000);
            assert_eq!(open.press("a", 1, again, again == 1, 1_200), Some(RatingStep::Same));
            assert_eq!(open.press("a", 1, again, again == 1, 1_650), Some(RatingStep::Same));
            assert_eq!(open.shown("a"), Some(1));
            assert_eq!(open.press("a", 1, again, again == 1, 2_150), None);
            assert_eq!(open.take_back("a"), Some(4));
            assert_eq!(open, OpenRatings::default());
        }
    }

    #[test]
    fn a_song_that_shows_one_star_already_is_left_alone() {
        let mut open = OpenRatings::default();
        assert_eq!(open.press("a", 1, 1, true, 0), Some(RatingStep::Same));
        assert_eq!(open, OpenRatings::default());
        let sent = open.press("a", 1, 1, false, 0);
        assert_eq!(sent, Some(RatingStep::Send), "as long as nothing is deleted");
    }

    #[test]
    fn one_request_is_under_way_for_a_song_and_the_last_rating_wins() {
        let mut open = OpenRatings::default();
        assert_eq!(open.press("a", 0, 2, false, 0), Some(RatingStep::Send));
        assert_eq!(open.send("a", 0), Some(2));
        assert_eq!(open.press("a", 2, 5, false, 0), Some(RatingStep::Wait));
        assert_eq!(open.send("a", 0), None);
        assert_eq!(open.answered("a", 2, 2), RatingEnd::Again);
        assert_eq!(open.send("a", 0), Some(5));
        assert_eq!(open.answered("a", 5, 5), RatingEnd::Settled(5));
        assert_eq!(open.answered("a", 5, 5), RatingEnd::Gone);
    }

    #[test]
    fn undo_returns_to_what_the_server_ended_up_with() {
        for (refused, before) in [(false, 4), (true, 2)] {
            let mut open = OpenRatings::default();
            open.press("a", 2, 4, false, 0);
            open.send("a", 0);
            assert_eq!(open.press("a", 4, 1, true, 0), Some(RatingStep::Hold));
            let end = if refused { open.refused("a", 4) } else { open.answered("a", 4, 4) };
            assert_eq!(end, RatingEnd::Held);
            assert_eq!(open.take_back("a"), Some(before));
            assert!(open.open.is_empty());
        }
    }

    #[test]
    fn a_rating_from_elsewhere_ends_the_wait_and_an_echo_does_not() {
        let mut open = OpenRatings::default();
        open.press("a", 3, 1, true, 0);
        assert!(!open.reported("a", 3, 0), "a heart also brings the old stars");
        assert!(open.reported("a", 5, 0));
        assert_eq!(open.release("a"), RatingStep::Wait);
        assert!(open.reported("b", 2, 0));
    }

    #[test]
    fn an_own_rating_that_comes_back_late_is_no_news() {
        let mut open = OpenRatings::default();
        for (at, rating) in [(0, 5), (300, 4)] {
            open.press("a", 0, rating, false, at);
            open.send("a", at);
            open.answered("a", rating, rating);
        }
        open.press("a", 4, 1, true, 600);
        assert!(!open.reported("a", 5, 700));
        assert!(!open.reported("a", 4, 750));
        assert_eq!(open.shown("a"), Some(1), "the star still waits");
        assert!(open.reported("a", 5, 800), "it came back already, so this is another one");
        assert_eq!(open.shown("a"), None);

        open.press("a", 2, 5, false, 900);
        open.send("a", 900);
        open.refused("a", 5);
        open.press("a", 2, 1, true, 1_000);
        assert!(open.reported("a", 5, 1_100), "the own one was refused");

        open.press("a", 2, 5, false, 2_000);
        open.send("a", 2_000);
        open.answered("a", 5, 5);
        open.press("a", 5, 4, false, 2_100);
        open.send("a", 2_100);
        open.answered("a", 4, 4);
        assert!(!open.reported("a", 5, 2_200), "the page shows the later one");
        assert!(open.reported("a", 4, 2_300));
        open.press("a", 4, 5, false, 3_000);
        open.send("a", 3_000);
        open.answered("a", 5, 5);
        open.press("a", 5, 4, false, 3_100);
        open.send("a", 3_100);
        open.answered("a", 4, 4);
        open.press("a", 4, 1, true, 3_200);
        assert!(open.reported("a", 5, 3_100 + ECHO_MS), "too late to be the own one");
    }

    #[test]
    fn what_the_server_reports_meanwhile_stands_in_for_a_lost_answer() {
        let sent_one = || {
            let mut open = OpenRatings::default();
            open.press("a", 4, 1, false, 0);
            open.send("a", 0);
            open
        };
        let mut open = sent_one();
        assert_eq!(open.known_without_answer("a", 1), None);
        assert!(!open.reported("a", 4, 0), "a heart also brings the old stars");
        assert_eq!(open.known_without_answer("a", 1), None);
        assert!(!open.reported("a", 1, 0));
        assert_eq!(open.known_without_answer("a", 1), Some(1));
        assert_eq!(open.refused("a", 1), RatingEnd::Settled(1), "one star is stored");

        let mut open = sent_one();
        open.reported("a", 1, 0);
        open.reported("a", 5, 0);
        assert_eq!(open.answered("a", 1, 1), RatingEnd::Settled(5), "somebody rated it since");

        let mut open = sent_one();
        open.reported("a", 5, 0);
        assert_eq!(open.answered("a", 1, 1), RatingEnd::Settled(1), "this one came later");

        assert_eq!(sent_one().found("a", 1, 1), RatingEnd::Settled(1));
        assert_eq!(sent_one().found("a", 1, 4), RatingEnd::Back(4));
        assert_eq!(sent_one().refused("a", 1), RatingEnd::Back(4));

        let mut open = sent_one();
        open.press("a", 1, 3, false, 0);
        let had = open.known_without_answer("a", 1).unwrap();
        assert_eq!(open.found("a", 1, had), RatingEnd::Again, "it is replaced anyway");
        assert_eq!(open.send("a", 0), Some(3));
    }

    fn rate(ratings: Ratings, log: &Log, song: &str, shown: u8, rating: u8, deletion: OneStarDeletion) {
        let step = ratings.press(song, shown, rating, Some(deletion));
        if step == RatingStep::Same {
            return;
        }
        if step != RatingStep::Hold {
            if let Some(rating) = ratings.send(song) {
                log.borrow_mut().push(format!("send {song} {rating}"));
                ratings.answered(song, rating, rating);
            }
            return;
        }
        let (undone, sent, left) = (log.clone(), log.clone(), log.clone());
        let (a, b, c) = (song.to_string(), song.to_string(), song.to_string());
        ratings.hold(
            song,
            deletion.warning(Translator::default(), song),
            move |before| undone.borrow_mut().push(format!("back {a} {before}")),
            move || async move {
                let rating = ratings.send(&b).unwrap();
                sent.borrow_mut().push(format!("send {b} {rating}"));
            },
            move || left.borrow_mut().push(format!("leave {c}")),
        );
    }

    fn with_ratings<F: Future<Output = ()> + 'static>(
        script: impl FnOnce(UndoHost, Ratings, Log) -> F + 'static,
    ) -> Vec<String> {
        with_host(move |undo, log, _| {
            let open = Signal::new(OpenRatings::default());
            script(undo, Ratings { undo, open }, log)
        })
    }

    use OneStarDeletion::*;

    #[test]
    fn undo_sends_nothing_and_the_end_of_the_five_seconds_sends_once() {
        for deletion in [On, Unknown, Checking] {
            let log = with_ratings(move |undo, ratings, log| async move {
                rate(ratings, &log, "a", 4, 1, deletion);
                sleep_ms(2_000).await;
                rate(ratings, &log, "b", 0, 1, deletion);
                assert!(undo.undo("one-star:a"));
                sleep_ms(4_900).await;
                assert_eq!(*log.borrow(), ["back a 4"]);
                sleep_ms(5_000).await;
            });
            assert_eq!(log, ["back a 4", "send b 1"], "{deletion:?}");
        }
    }

    #[test]
    fn only_one_star_waits_and_only_while_it_may_delete() {
        let log = with_ratings(|undo, ratings, log| async move {
            rate(ratings, &log, "a", 0, 1, Off);
            rate(ratings, &log, "b", 1, 2, On);
            rate(ratings, &log, "c", 3, 0, Unknown);
            assert!(undo.latest().is_none());
        });
        assert_eq!(log, ["send a 1", "send b 2", "send c 0"]);
    }

    #[test]
    fn another_rating_of_the_song_takes_the_notice_away() {
        let log = with_ratings(|undo, ratings, log| async move {
            rate(ratings, &log, "a", 0, 1, On);
            rate(ratings, &log, "b", 0, 1, On);
            rate(ratings, &log, "b", 1, 3, On);
            assert_eq!(undo.latest().unwrap().key, "one-star:a", "the other song still waits");
            rate(ratings, &log, "a", 1, 5, Off);
            assert!(undo.latest().is_none());
            sleep_ms(6_000).await;
        });
        assert_eq!(log, ["send b 3", "send a 5"]);
    }

    #[test]
    fn the_same_star_again_is_undo_and_a_double_press_is_one() {
        let log = with_ratings(|undo, ratings, log| async move {
            rate(ratings, &log, "a", 4, 1, On);
            sleep_ms(200).await;
            rate(ratings, &log, "a", 1, 0, On);
            assert!(undo.is_open("one-star:a"));
            sleep_ms(600).await;
            rate(ratings, &log, "a", 1, 0, Off);
            assert!(undo.latest().is_none());
            sleep_ms(6_000).await;
        });
        assert_eq!(log, ["back a 4"]);
    }

    #[test]
    fn nothing_that_waits_survives_the_session() {
        let log = with_ratings(|undo, ratings, log| async move {
            rate(ratings, &log, "a", 4, 1, On);
            rate(ratings, &log, "b", 2, 1, On);
            ratings.take_back_all();
            assert!(undo.latest().is_none());
            undo.flush().await;
            log.borrow_mut().sort();
            assert_eq!(*log.borrow(), ["back a 4", "back b 2"]);
            log.borrow_mut().clear();

            rate(ratings, &log, "a", 4, 1, On);
            ratings.forget_all();
            assert!(undo.latest().is_none());
            sleep_ms(6_000).await;
        });
        assert!(log.is_empty(), "{log:?}");
    }

    #[test]
    fn the_notice_says_what_is_known() {
        let said = |deletion: OneStarDeletion| {
            let warning = deletion.warning(Translator::default(), "Moth Lantern");
            format!("{}{}{}", warning.before, warning.title, warning.after)
        };
        assert_eq!(said(On), "One star for Moth Lantern. Its file may be deleted at sync.");
        let unsure = "One star for Moth Lantern. Its file may be deleted if one-star deletion is on.";
        assert_eq!(said(Unknown), unsure);
        assert_eq!(said(Checking), unsure);
        for locale in soulbeet_i18n::Locale::selectable() {
            for deletion in [On, Unknown] {
                let warning = deletion.warning(Translator(*locale), "X");
                assert!(!warning.after.is_empty() && !warning.before.contains(TITLE_MARK), "{locale:?}");
            }
        }
    }
}
