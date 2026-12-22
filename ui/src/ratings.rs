//! Ratings on their way to the server, and new one-star ratings that can still be taken back.
//!
//! One request is under way for a song at most, so an older rating can never arrive after a newer
//! one. While one-star deletion is on, or may be on, one star waits for Undo before it is sent.

use std::collections::HashMap;
use std::future::Future;

use dioxus::prelude::*;
use soulbeet_i18n::Translator;

use crate::{UndoHost, UndoOffer, UndoWarning};

const UNDO_ONE_STAR: &str = "one-star";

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

    pub fn may_delete(self) -> bool {
        self != Self::Off
    }

    /// The same after a while in which a change could not be heard of.
    pub fn or_older(self) -> Self {
        if self == Self::Off {
            Self::Unknown
        } else {
            self
        }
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
    /// The request under way or the open Undo takes care of it.
    Wait,
}

/// How the answer to a request leaves a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatingEnd {
    Settled,
    /// The listener rated the song again in the meantime. Send that.
    Again,
    /// A newer one star waits for Undo. What is shown stays.
    Held,
    /// Refused, and this is what the server still has.
    Back(u8),
    /// Not asked for any more.
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Open {
    confirmed: u8,
    wished: u8,
    under_way: bool,
    /// The rating to return to, while one star waits for Undo.
    held_over: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenRatings(HashMap<String, Open>);

impl OpenRatings {
    /// `shown` counts only if nothing is open for the song. Only one star is ever put on `hold`.
    pub fn press(&mut self, song: &str, shown: u8, rating: u8, hold: bool) -> RatingStep {
        if hold && self.0.get(song).map_or(shown, |open| open.wished) == 1 {
            return RatingStep::Wait;
        }
        let open = self.0.entry(song.to_string()).or_insert(Open {
            confirmed: shown,
            wished: shown,
            under_way: false,
            held_over: None,
        });
        open.held_over = hold.then_some(open.wished);
        open.wished = rating;
        match (hold, open.under_way) {
            (true, _) => RatingStep::Hold,
            (false, true) => RatingStep::Wait,
            (false, false) => RatingStep::Send,
        }
    }

    /// The five seconds are over.
    pub fn release(&mut self, song: &str) -> RatingStep {
        let Some(open) = self.0.get_mut(song) else {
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
        let open = self.0.get_mut(song)?;
        let before = open.held_over.take()?;
        open.wished = before;
        if !open.under_way {
            self.0.remove(song);
        }
        Some(before)
    }

    /// The rating to ask the server for now.
    pub fn send(&mut self, song: &str) -> Option<u8> {
        let open = self.0.get_mut(song)?;
        if open.under_way || open.held_over.is_some() {
            return None;
        }
        open.under_way = true;
        Some(open.wished)
    }

    pub fn answered(&mut self, song: &str, sent: u8, confirmed: u8) -> RatingEnd {
        let Some(open) = self.0.get_mut(song).filter(|open| open.under_way) else {
            return RatingEnd::Gone;
        };
        open.under_way = false;
        open.confirmed = confirmed;
        if let Some(before) = &mut open.held_over {
            *before = confirmed;
            return RatingEnd::Held;
        }
        if open.wished != sent {
            return RatingEnd::Again;
        }
        self.0.remove(song);
        RatingEnd::Settled
    }

    pub fn refused(&mut self, song: &str, sent: u8) -> RatingEnd {
        let Some(confirmed) = self.0.get(song).map(|open| open.confirmed) else {
            return RatingEnd::Gone;
        };
        match self.answered(song, sent, confirmed) {
            RatingEnd::Settled => RatingEnd::Back(confirmed),
            end => end,
        }
    }

    /// The server says what it has. False when what is shown here is newer.
    pub fn reported(&mut self, song: &str, rating: u8) -> bool {
        let Some(open) = self.0.get(song) else {
            return true;
        };
        if open.under_way || rating == open.confirmed {
            return false;
        }
        self.0.remove(song);
        true
    }

    fn held(&self) -> Vec<String> {
        let held = self.0.iter().filter(|(_, open)| open.held_over.is_some());
        held.map(|(song, _)| song.clone()).collect()
    }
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
        let step = self.open.write().press(song, shown, rating, hold);
        if !hold {
            self.undo.withdraw(&undo_key(song));
        }
        step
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
                .on_leave(leave),
        );
    }

    /// What the listener chose for a song and the server does not have yet.
    pub fn shown(self, song: &str) -> Option<u8> {
        self.open.read().0.get(song).map(|open| open.wished)
    }

    pub fn send(mut self, song: &str) -> Option<u8> {
        self.open.write().send(song)
    }

    pub fn answered(mut self, song: &str, sent: u8, confirmed: u8) -> RatingEnd {
        self.open.write().answered(song, sent, confirmed)
    }

    pub fn refused(mut self, song: &str, sent: u8) -> RatingEnd {
        self.open.write().refused(song, sent)
    }

    /// The server reports the rating of a song. False when what is shown here is newer. A rating
    /// given somewhere else ends the one star that waits here.
    pub fn reported(mut self, song: &str, rating: u8) -> bool {
        let news = self.open.write().reported(song, rating);
        if news {
            self.undo.withdraw(&undo_key(song));
        }
        news
    }

    /// The song is gone, and its stars with it.
    pub fn forget(mut self, song: &str) {
        self.undo.withdraw(&undo_key(song));
        self.open.write().0.remove(song);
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
        assert_eq!(open.press("a", 3, 1, true), RatingStep::Hold);
        assert_eq!(open.send("a"), None, "one star waits for Undo");
        assert_eq!(open.press("a", 1, 1, true), RatingStep::Wait, "its five seconds run on");
        assert_eq!(open.press("a", 1, 4, false), RatingStep::Send);
        assert_eq!(open.release("a"), RatingStep::Wait, "a late timer sends nothing");
        assert_eq!(open.take_back("a"), None);
        assert_eq!(open.send("a"), Some(4));
        assert_eq!(open.refused("a", 4), RatingEnd::Back(3), "not the star that was never sent");
        assert_eq!(open, OpenRatings::default());
    }

    #[test]
    fn a_song_that_shows_one_star_already_is_left_alone() {
        let mut open = OpenRatings::default();
        assert_eq!(open.press("a", 1, 1, true), RatingStep::Wait);
        assert_eq!(open, OpenRatings::default());
        assert_eq!(open.press("a", 1, 1, false), RatingStep::Send, "as long as nothing is deleted");
    }

    #[test]
    fn one_request_is_under_way_for_a_song_and_the_last_rating_wins() {
        let mut open = OpenRatings::default();
        assert_eq!(open.press("a", 0, 2, false), RatingStep::Send);
        assert_eq!(open.send("a"), Some(2));
        assert_eq!(open.press("a", 2, 5, false), RatingStep::Wait);
        assert_eq!(open.send("a"), None);
        assert_eq!(open.answered("a", 2, 2), RatingEnd::Again);
        assert_eq!(open.send("a"), Some(5));
        assert_eq!(open.answered("a", 5, 5), RatingEnd::Settled);
        assert_eq!(open.answered("a", 5, 5), RatingEnd::Gone);
    }

    #[test]
    fn undo_returns_to_what_the_server_ended_up_with() {
        for (refused, before) in [(false, 4), (true, 2)] {
            let mut open = OpenRatings::default();
            open.press("a", 2, 4, false);
            open.send("a");
            assert_eq!(open.press("a", 4, 1, true), RatingStep::Hold);
            let end = if refused { open.refused("a", 4) } else { open.answered("a", 4, 4) };
            assert_eq!(end, RatingEnd::Held);
            assert_eq!(open.take_back("a"), Some(before));
            assert_eq!(open, OpenRatings::default());
        }
    }

    #[test]
    fn a_rating_from_elsewhere_ends_the_wait_and_an_echo_does_not() {
        let mut open = OpenRatings::default();
        open.press("a", 3, 1, true);
        assert!(!open.reported("a", 3), "a heart also brings the old stars");
        assert!(open.reported("a", 5));
        assert_eq!(open.release("a"), RatingStep::Wait);
        assert!(open.reported("b", 2));
    }

    fn rate(ratings: Ratings, log: &Log, song: &str, shown: u8, rating: u8, deletion: OneStarDeletion) {
        if ratings.press(song, shown, rating, Some(deletion)) != RatingStep::Hold {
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
            rate(ratings, &log, "a", 1, 1, Off);
            assert!(undo.latest().is_none());
            sleep_ms(6_000).await;
        });
        assert_eq!(log, ["send b 3", "send a 1"]);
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
