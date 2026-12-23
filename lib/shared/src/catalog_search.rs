//! What became of a question to the catalog, told the same way on every client.

use serde::{Deserialize, Serialize};

use crate::failure::{Failure, FailureCode};
use crate::metadata::{CatalogProvider, UnifiedCatalogSearch};

/// How long a client waits for the catalog before it says that it took too long.
pub const CATALOG_WAIT_SECS: u64 = 12;
/// An album or artist can take several questions to a slow catalog.
pub const CATALOG_PAGE_WAIT_SECS: u64 = 30;

/// One kind of row a catalog answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSection {
    Tracks,
    Albums,
    Artists,
}

/// Why the catalog has no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogTrouble {
    TimedOut,
    Failed,
    /// No server, or none that knows this device.
    NotConnected,
    /// Offline Only is on.
    Offline,
    /// It answered that it does not have the album or artist asked for.
    NotThere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogMiss {
    pub trouble: CatalogTrouble,
    /// The server asks MusicBrainz second, so what it calls unavailable is MusicBrainz too, and
    /// asking there only repeats the question.
    pub musicbrainz_tried: bool,
}

impl CatalogMiss {
    pub fn new(trouble: CatalogTrouble) -> Self {
        Self {
            trouble,
            musicbrainz_tried: false,
        }
    }

    /// `failure` is what the server said about it, None when something in front of it answered or
    /// nothing did.
    pub fn of_failure(failure: Option<&Failure>) -> Self {
        match failure.map(|f| f.code) {
            None => Self::new(CatalogTrouble::Failed),
            Some(FailureCode::SearchTimeout) => Self::new(CatalogTrouble::TimedOut),
            Some(FailureCode::MetadataNotFound) => Self::new(CatalogTrouble::NotThere),
            Some(_) => Self {
                trouble: CatalogTrouble::Failed,
                musicbrainz_tried: true,
            },
        }
    }

    /// An answer that is not a success, with what the server said in it.
    pub fn of_status(status: u16, failure: Option<&Failure>) -> Self {
        match (status, failure) {
            (401 | 403, None) => Self::new(CatalogTrouble::NotConnected),
            (408 | 504, None) => Self::new(CatalogTrouble::TimedOut),
            _ => Self::of_failure(failure),
        }
    }
}

/// How many rows of each kind there are to show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogRows {
    pub tracks: usize,
    pub albums: usize,
    pub artists: usize,
    /// Left out because the library has them.
    pub owned_tracks: usize,
    pub owned_albums: usize,
    pub unanswered: Vec<CatalogSection>,
}

/// What an answer of the catalog comes to under one of the tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogOutcome {
    Found,
    Nothing,
    AllOwned,
    /// Nothing of this kind, but of another.
    OtherTab,
    /// The catalog said nothing about this kind.
    Unanswered,
}

impl CatalogRows {
    /// `tab` is None for the tab that shows every kind.
    pub fn outcome(&self, tab: Option<CatalogSection>) -> CatalogOutcome {
        let (all, here) = (self.of(None), self.of(tab));
        let unanswered = match tab {
            None => !self.unanswered.is_empty(),
            Some(section) => self.unanswered.contains(&section),
        };
        let owned_here = match tab {
            Some(CatalogSection::Tracks) => self.owned_tracks,
            Some(CatalogSection::Albums) => self.owned_albums,
            Some(CatalogSection::Artists) => 0,
            None => self.owned_tracks + self.owned_albums,
        };
        if here > 0 {
            CatalogOutcome::Found
        } else if unanswered {
            CatalogOutcome::Unanswered
        } else if owned_here > 0 {
            CatalogOutcome::AllOwned
        } else if all > 0 {
            CatalogOutcome::OtherTab
        } else if self.owned_tracks + self.owned_albums > 0 {
            CatalogOutcome::AllOwned
        } else {
            CatalogOutcome::Nothing
        }
    }

    /// How many rows `tab` shows.
    pub fn of(&self, tab: Option<CatalogSection>) -> usize {
        match tab {
            None => self.tracks + self.albums + self.artists,
            Some(CatalogSection::Tracks) => self.tracks,
            Some(CatalogSection::Albums) => self.albums,
            Some(CatalogSection::Artists) => self.artists,
        }
    }
}

/// An answer of the catalog, and how much of it the app left out because the library has it.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogAnswer {
    pub found: UnifiedCatalogSearch,
    pub owned_tracks: usize,
    pub owned_albums: usize,
}

impl From<UnifiedCatalogSearch> for CatalogAnswer {
    fn from(found: UnifiedCatalogSearch) -> Self {
        Self {
            found,
            owned_tracks: 0,
            owned_albums: 0,
        }
    }
}

impl CatalogAnswer {
    /// The page still shows `tracks` and `albums` of it.
    pub fn rows(&self, tracks: usize, albums: usize) -> CatalogRows {
        CatalogRows {
            tracks,
            albums,
            artists: self.found.artists.len(),
            owned_tracks: self.owned_tracks + self.found.tracks.len().saturating_sub(tracks),
            owned_albums: self.owned_albums + self.found.albums.len().saturating_sub(albums),
            unanswered: self.found.unanswered.clone(),
        }
    }
}

impl UnifiedCatalogSearch {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.albums.is_empty() && self.artists.is_empty()
    }
}

/// A question as it was put, so that Try again can put the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogAsk {
    pub query: String,
    /// None leaves the choice to the server.
    pub provider: Option<CatalogProvider>,
}

/// Why there are no rows of the catalog to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogWhy {
    Missed(CatalogTrouble),
    /// It answered. Never `Found` or `Unanswered`.
    Empty(CatalogOutcome),
}

/// What stands in the place of the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEnd {
    pub why: CatalogWhy,
    pub offers_musicbrainz: bool,
    /// Only MusicBrainz was asked, as the listener wanted.
    pub was_musicbrainz: bool,
    /// Try again is on its way, and what was said before stays until then.
    pub asking: bool,
    pub asking_musicbrainz: bool,
}

/// The catalog half of a search page: what was asked, and what came back for exactly that.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogSearch<A> {
    /// Goes up with every question and every reason to drop one, so a late answer finds no place.
    round: u64,
    ask: Option<CatalogAsk>,
    running: Option<CatalogAsk>,
    /// What runs was asked before.
    is_repeat: bool,
    answer: Option<A>,
    miss: Option<CatalogMiss>,
}

impl<A> Default for CatalogSearch<A> {
    fn default() -> Self {
        Self {
            round: 0,
            ask: None,
            running: None,
            is_repeat: false,
            answer: None,
            miss: None,
        }
    }
}

impl<A> CatalogSearch<A> {
    /// Asks something new. Gives the round its answer has to name.
    pub fn begin(&mut self, ask: CatalogAsk) -> u64 {
        if self.ask.as_ref().is_none_or(|old| old.query != ask.query) {
            self.answer = None;
        }
        self.miss = None;
        self.ask = Some(ask.clone());
        self.start(ask, false)
    }

    /// Asks again. What was said about the last answer stays until the next one is there. None when
    /// there was none yet or a question is already on its way.
    pub fn again(&mut self) -> Option<(u64, CatalogAsk)> {
        self.recover(self.ask.clone()?)
    }

    /// Puts the words of a miss to MusicBrainz alone.
    pub fn ask_musicbrainz(&mut self) -> Option<(u64, CatalogAsk)> {
        let query = self.ask.as_ref()?.query.clone();
        self.recover(CatalogAsk {
            query,
            provider: Some(CatalogProvider::Musicbrainz),
        })
    }

    fn recover(&mut self, ask: CatalogAsk) -> Option<(u64, CatalogAsk)> {
        if self.is_running() || (self.miss.is_none() && self.answer.is_none()) {
            return None;
        }
        Some((self.start(ask.clone(), true), ask))
    }

    fn start(&mut self, ask: CatalogAsk, is_repeat: bool) -> u64 {
        self.round += 1;
        self.running = Some(ask);
        self.is_repeat = is_repeat;
        self.round
    }

    /// Takes the answer of `round`. False when it came too late to count.
    pub fn settle(&mut self, round: u64, result: Result<A, CatalogMiss>) -> bool {
        if round != self.round {
            return false;
        }
        let Some(asked) = self.running.take() else {
            return false;
        };
        match result {
            Ok(answer) => {
                self.answer = Some(answer);
                self.miss = None;
                self.ask = Some(asked);
            }
            // The card stays as it is when only the other way out of it failed.
            Err(_) if self.ask.as_ref() != Some(&asked) => {}
            Err(miss) => self.miss = Some(miss),
        }
        true
    }

    /// Forgets the question and whatever is still on its way.
    pub fn clear(&mut self) {
        *self = Self {
            round: self.round + 1,
            ..Self::default()
        };
    }

    /// Another one with every question.
    pub fn round(&self) -> u64 {
        self.round
    }

    pub fn waits_for(&self, round: u64) -> bool {
        self.is_running() && self.round == round
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// The words of a miss are on their way to MusicBrainz.
    pub fn is_asking_musicbrainz(&self) -> bool {
        self.is_running() && self.running != self.ask
    }

    pub fn ask(&self) -> Option<&CatalogAsk> {
        self.ask.as_ref()
    }

    pub fn answer(&self) -> Option<&A> {
        self.answer.as_ref()
    }

    pub fn miss(&self) -> Option<CatalogMiss> {
        self.miss
    }

    /// None while there is nothing to say: rows to show, or no answer yet. `rows` is what is left
    /// of the answer.
    pub fn end(
        &self,
        rows: Option<&CatalogRows>,
        tab: Option<CatalogSection>,
    ) -> Option<CatalogEnd> {
        if self.is_running() && !self.is_repeat {
            return None;
        }
        let why = match (self.miss, rows) {
            // The page says that itself.
            (Some(miss), _) if miss.trouble == CatalogTrouble::Offline => return None,
            (Some(miss), _) => CatalogWhy::Missed(miss.trouble),
            (None, None) => return None,
            (None, Some(rows)) => match rows.outcome(tab) {
                CatalogOutcome::Found => return None,
                CatalogOutcome::Unanswered => CatalogWhy::Missed(CatalogTrouble::Failed),
                outcome => CatalogWhy::Empty(outcome),
            },
        };
        Some(CatalogEnd {
            why,
            offers_musicbrainz: self.offers_musicbrainz(),
            was_musicbrainz: self.asked() == Some(CatalogProvider::Musicbrainz),
            asking: self.is_running(),
            asking_musicbrainz: self.is_asking_musicbrainz(),
        })
    }

    /// MusicBrainz was not asked about these words when they were missed.
    pub fn offers_musicbrainz(&self) -> bool {
        self.miss.is_some_and(|miss| {
            matches!(
                miss.trouble,
                CatalogTrouble::TimedOut | CatalogTrouble::Failed
            ) && !miss.musicbrainz_tried
        }) && self.asked() != Some(CatalogProvider::Musicbrainz)
    }

    fn asked(&self) -> Option<CatalogProvider> {
        self.ask.as_ref()?.provider
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::{RetryAdvice, Stage};

    fn ask(query: &str) -> CatalogAsk {
        CatalogAsk {
            query: query.into(),
            provider: None,
        }
    }

    fn failure(code: FailureCode) -> Failure {
        Failure::new(code, Stage::Metadata, RetryAdvice::SameSourceLater, "raw")
    }

    #[test]
    fn a_refusal_tells_too_slow_from_down_from_not_there() {
        let trouble = |code| CatalogMiss::of_failure(Some(&failure(code))).trouble;
        assert_eq!(
            trouble(FailureCode::SearchTimeout),
            CatalogTrouble::TimedOut
        );
        assert_eq!(
            trouble(FailureCode::MetadataUnavailable),
            CatalogTrouble::Failed
        );
        assert_eq!(
            trouble(FailureCode::MetadataNotFound),
            CatalogTrouble::NotThere
        );
        for (status, expected) in [
            (401, CatalogTrouble::NotConnected),
            (503, CatalogTrouble::Failed),
            (504, CatalogTrouble::TimedOut),
        ] {
            assert_eq!(
                CatalogMiss::of_status(status, None),
                CatalogMiss::new(expected)
            );
        }
        let slow = failure(FailureCode::SearchTimeout);
        assert_eq!(
            CatalogMiss::of_status(409, Some(&slow)).trouble,
            CatalogTrouble::TimedOut
        );
    }

    #[test]
    fn an_empty_tab_says_which_kind_of_empty_it_is() {
        use CatalogSection::*;
        let rows = CatalogRows::default();
        assert_eq!(rows.outcome(None), CatalogOutcome::Nothing);
        assert_eq!(rows.outcome(Some(Albums)), CatalogOutcome::Nothing);

        let rows = CatalogRows {
            tracks: 3,
            unanswered: vec![Albums],
            ..Default::default()
        };
        assert_eq!(rows.outcome(None), CatalogOutcome::Found);
        assert_eq!(rows.outcome(Some(Tracks)), CatalogOutcome::Found);
        assert_eq!(rows.outcome(Some(Albums)), CatalogOutcome::Unanswered);
        assert_eq!(rows.outcome(Some(Artists)), CatalogOutcome::OtherTab);

        let rows = CatalogRows {
            owned_tracks: 2,
            ..Default::default()
        };
        assert_eq!(rows.outcome(None), CatalogOutcome::AllOwned);
        assert_eq!(rows.outcome(Some(Tracks)), CatalogOutcome::AllOwned);
        assert_eq!(rows.outcome(Some(Artists)), CatalogOutcome::AllOwned);

        let rows = CatalogRows {
            albums: 1,
            owned_tracks: 2,
            ..Default::default()
        };
        assert_eq!(rows.outcome(Some(Tracks)), CatalogOutcome::AllOwned);
    }

    #[test]
    fn a_late_answer_never_lands_on_newer_words() {
        let mut search = CatalogSearch::<&str>::default();
        let old = search.begin(ask("drift"));
        let new = search.begin(ask("driftwood"));
        assert!(!search.settle(old, Ok("old")));
        assert!(search.is_running());
        assert!(search.settle(new, Ok("new")));
        assert_eq!(search.answer(), Some(&"new"));

        let cleared = search.begin(ask("codes"));
        assert_eq!(search.answer(), None, "rows of other words go at once");
        search.clear();
        assert!(!search.settle(cleared, Err(CatalogMiss::new(CatalogTrouble::Failed))));
        let empty = CatalogSearch {
            round: search.round,
            ..Default::default()
        };
        assert_eq!(search, empty);
    }

    #[test]
    fn try_again_puts_the_same_question_once() {
        let mut search = CatalogSearch::<&str>::default();
        let asked = CatalogAsk {
            query: "driftwood".into(),
            provider: Some(CatalogProvider::Musicbrainz),
        };
        let first = search.begin(asked.clone());
        assert_eq!(search.again(), None, "nothing was missed yet");
        search.settle(first, Err(CatalogMiss::new(CatalogTrouble::TimedOut)));

        let (second, again) = search.again().unwrap();
        assert_eq!(again, asked);
        assert_eq!(search.again(), None, "a second press while it runs");
        assert!(search.miss().is_some(), "the card stays while it runs");
        assert!(search.settle(second, Ok("found")));
        assert_eq!(search.miss(), None);
    }

    #[test]
    fn the_place_of_the_rows_says_how_the_search_ended() {
        use CatalogSection::*;
        let missed = |trouble, asking| CatalogEnd {
            why: CatalogWhy::Missed(trouble),
            offers_musicbrainz: trouble == CatalogTrouble::TimedOut,
            was_musicbrainz: false,
            asking,
            asking_musicbrainz: false,
        };
        let mut search = CatalogSearch::<()>::default();
        assert_eq!(search.end(None, None), None, "nothing was asked");
        let round = search.begin(ask("driftwood"));
        assert_eq!(search.end(None, None), None, "still searching");
        search.settle(round, Err(CatalogMiss::new(CatalogTrouble::TimedOut)));
        let slow = missed(CatalogTrouble::TimedOut, false);
        assert_eq!(search.end(None, None), Some(slow));
        let (round, _) = search.again().unwrap();
        let again = CatalogEnd {
            asking: true,
            ..slow
        };
        assert_eq!(search.end(None, None), Some(again), "it stays meanwhile");

        search.settle(round, Ok(()));
        let partly = CatalogRows {
            tracks: 1,
            unanswered: vec![Albums],
            ..Default::default()
        };
        assert_eq!(search.end(Some(&partly), None), None);
        assert_eq!(
            search.end(Some(&partly), Some(Albums)),
            Some(missed(CatalogTrouble::Failed, false))
        );
        assert!(search.again().is_some(), "that tab can try again too");
        assert_eq!(
            search.end(Some(&partly), Some(Albums)),
            Some(missed(CatalogTrouble::Failed, true))
        );
        let empty = |tab| match search.end(Some(&partly), tab).unwrap().why {
            CatalogWhy::Empty(outcome) => outcome,
            other => panic!("{other:?}"),
        };
        assert_eq!(empty(Some(Artists)), CatalogOutcome::OtherTab);
    }

    #[test]
    fn rows_that_were_found_stay_when_a_deeper_search_of_the_same_words_fails() {
        let mut search = CatalogSearch::default();
        let first = search.begin(ask("driftwood"));
        search.settle(first, Ok("rows"));
        let deeper = search.begin(CatalogAsk {
            query: "driftwood".into(),
            provider: Some(CatalogProvider::Musicbrainz),
        });
        search.settle(deeper, Err(CatalogMiss::new(CatalogTrouble::Failed)));
        assert!(search.end(None, None).unwrap().was_musicbrainz);
        assert_eq!(search.answer(), Some(&"rows"));
        assert!(search.miss().is_some());
        assert!(!search.offers_musicbrainz());
    }

    #[test]
    fn musicbrainz_is_offered_only_when_it_was_not_asked() {
        let offers = |provider, miss| {
            let mut search = CatalogSearch::<()>::default();
            let round = search.begin(CatalogAsk {
                query: "driftwood".into(),
                provider,
            });
            search.settle(round, Err(miss));
            search.offers_musicbrainz()
        };
        let slow = CatalogMiss::of_failure(Some(&failure(FailureCode::SearchTimeout)));
        let both_down = CatalogMiss::of_failure(Some(&failure(FailureCode::MetadataUnavailable)));
        let proxy = CatalogMiss::of_failure(None);
        assert!(offers(None, slow));
        assert!(offers(None, proxy));
        assert!(!offers(None, both_down));
        assert!(!offers(Some(CatalogProvider::Musicbrainz), slow));
        assert!(!offers(
            None,
            CatalogMiss::new(CatalogTrouble::NotConnected)
        ));

        let mut search = CatalogSearch::<()>::default();
        let round = search.begin(ask("driftwood"));
        search.settle(round, Err(slow));
        let (_, ask) = search.ask_musicbrainz().unwrap();
        assert_eq!(ask.query, "driftwood");
        assert_eq!(ask.provider, Some(CatalogProvider::Musicbrainz));
        assert_eq!(search.ask_musicbrainz(), None);
        assert!(search.is_asking_musicbrainz() && search.offers_musicbrainz());
    }

    #[test]
    fn the_card_stays_as_it_is_when_musicbrainz_fails_too() {
        let mut search = CatalogSearch::<&str>::default();
        let round = search.begin(ask("driftwood"));
        search.settle(round, Err(CatalogMiss::new(CatalogTrouble::TimedOut)));
        let (round, _) = search.ask_musicbrainz().unwrap();
        let before = (search.miss(), search.offers_musicbrainz());
        assert!(search.settle(round, Err(CatalogMiss::new(CatalogTrouble::Failed))));
        assert_eq!((search.miss(), search.offers_musicbrainz()), before);
        let (round, again) = search.again().unwrap();
        assert_eq!(again, ask("driftwood"), "Try again keeps the first choice");
        assert!(!search.is_asking_musicbrainz());

        search.settle(round, Err(CatalogMiss::new(CatalogTrouble::TimedOut)));
        let (round, asked) = search.ask_musicbrainz().unwrap();
        search.settle(round, Ok("rows"));
        assert_eq!(
            (search.answer(), search.ask()),
            (Some(&"rows"), Some(&asked))
        );
    }

    #[test]
    fn an_answer_of_an_older_server_is_whole_and_an_older_app_reads_a_newer_one() {
        let older = r#"{"query":"x","provider":"deezer","tracks":[]}"#;
        let read: UnifiedCatalogSearch = serde_json::from_str(older).unwrap();
        assert!(read.unanswered.is_empty() && read.is_empty());
        assert!(!serde_json::to_string(&read).unwrap().contains("unanswered"));

        /// What an app of before `unanswered` reads.
        #[derive(Deserialize)]
        struct Older {
            query: String,
            provider: CatalogProvider,
        }
        let newer = UnifiedCatalogSearch {
            unanswered: vec![CatalogSection::Albums],
            ..read
        };
        let read: Older = serde_json::from_str(&serde_json::to_string(&newer).unwrap()).unwrap();
        assert_eq!(
            (read.query.as_str(), read.provider),
            ("x", CatalogProvider::Deezer)
        );
    }
}
