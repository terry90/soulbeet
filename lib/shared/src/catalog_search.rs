//! What became of a question to the catalog, told the same way on every client.

use std::future::Future;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::failure::{Failure, FailureCode, Service};
use crate::metadata::{ArtistCatalog, CatalogAlbum, CatalogProvider, UnifiedCatalogSearch};

/// How long a client waits for the catalog before it says that it took too long.
pub const CATALOG_WAIT_SECS: u64 = 12;
/// An album or artist can take several questions to a slow catalog.
pub const CATALOG_PAGE_WAIT_SECS: u64 = 30;

/// How much of what the listener typed fits into a sentence about it.
const SHOWN_LETTERS: usize = 60;

/// `words` as a sentence repeats them. A letter is never cut in two.
pub fn short_words(words: &str) -> String {
    if words.graphemes(true).nth(SHOWN_LETTERS).is_none() {
        return words.to_string();
    }
    let start: String = words.graphemes(true).take(SHOWN_LETTERS - 1).collect();
    format!("{}…", start.trim_end())
}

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
    /// The server does not know this device any more.
    SignedOut,
    /// There is no server.
    NotConnected,
    /// Offline Only is on.
    Offline,
    /// It answered that it does not have the album or artist asked for.
    NotThere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogMiss {
    pub trouble: CatalogTrouble,
    /// MusicBrainz was asked already, so asking there only repeats the question.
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
        let Some(failure) = failure else {
            return Self::new(CatalogTrouble::Failed);
        };
        match failure.code {
            // The server names whom it waited for.
            FailureCode::SearchTimeout => Self {
                trouble: CatalogTrouble::TimedOut,
                musicbrainz_tried: (failure.cause.as_ref())
                    .is_some_and(|cause| cause.service == Service::Musicbrainz),
            },
            FailureCode::MetadataNotFound => Self::new(CatalogTrouble::NotThere),
            // It asks MusicBrainz second, so what it calls unavailable is MusicBrainz too.
            _ => Self {
                trouble: CatalogTrouble::Failed,
                musicbrainz_tried: true,
            },
        }
    }

    /// An answer that is not a success, with what the server said in it.
    pub fn of_status(status: u16, failure: Option<&Failure>) -> Self {
        match (status, failure) {
            (401, None) => Self::new(CatalogTrouble::SignedOut),
            (408 | 504, None) => Self::new(CatalogTrouble::TimedOut),
            _ => Self::of_failure(failure),
        }
    }
}

/// How many rows of each kind there are to show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogRows {
    /// Who answered.
    pub provider: Option<CatalogProvider>,
    pub tracks: usize,
    pub albums: usize,
    pub artists: usize,
    /// Left out because the library has them.
    pub owned_tracks: usize,
    pub owned_albums: usize,
    pub unanswered: Vec<CatalogSection>,
    /// Still being looked up.
    pub pending: Vec<CatalogSection>,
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
    /// More of the answer is on its way.
    Pending,
}

/// The kinds of rows that are missing beside those that were found. Never all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogGap {
    Tracks,
    Albums,
    Artists,
    TracksAlbums,
    TracksArtists,
    AlbumsArtists,
}

impl CatalogRows {
    /// `tab` is None for the tab that shows every kind.
    pub fn outcome(&self, tab: Option<CatalogSection>) -> CatalogOutcome {
        let owned = self.owned_tracks + self.owned_albums;
        let owned_here = match tab {
            Some(CatalogSection::Tracks) => self.owned_tracks,
            Some(CatalogSection::Albums) => self.owned_albums,
            Some(CatalogSection::Artists) => 0,
            None => owned,
        };
        if self.of(tab) > 0 {
            CatalogOutcome::Found
        } else if self.is_pending(tab) {
            CatalogOutcome::Pending
        } else if tab.map_or(self.has_unanswered(), |tab| self.unanswered.contains(&tab)) {
            CatalogOutcome::Unanswered
        } else if owned_here > 0 {
            CatalogOutcome::AllOwned
        } else if self.of(None) > 0 {
            CatalogOutcome::OtherTab
        } else if owned > 0 {
            CatalogOutcome::AllOwned
        } else if self.has_unanswered() {
            CatalogOutcome::Unanswered
        } else {
            CatalogOutcome::Nothing
        }
    }

    /// Whether `tab` can still get rows. None asks for every kind.
    pub fn is_pending(&self, tab: Option<CatalogSection>) -> bool {
        tab.map_or(!self.pending.is_empty(), |tab| self.pending.contains(&tab))
    }

    fn has_unanswered(&self) -> bool {
        !self.unanswered.is_empty()
    }

    /// What a page that shows every kind has to say beside its rows.
    pub fn gap(&self) -> Option<CatalogGap> {
        use CatalogSection::*;
        // One that has rows was only not looked for any further.
        let is_missing =
            |section| self.unanswered.contains(&section) && self.of(Some(section)) == 0;
        if self.of(None) == 0 {
            return None;
        }
        match (is_missing(Tracks), is_missing(Albums), is_missing(Artists)) {
            (true, false, false) => Some(CatalogGap::Tracks),
            (false, true, false) => Some(CatalogGap::Albums),
            (false, false, true) => Some(CatalogGap::Artists),
            (true, true, false) => Some(CatalogGap::TracksAlbums),
            (true, false, true) => Some(CatalogGap::TracksArtists),
            (false, true, true) => Some(CatalogGap::AlbumsArtists),
            (false, false, false) | (true, true, true) => None,
        }
    }

    /// The same, when the songs and albums of `tab` stand on the page already as part of the library.
    pub fn with_owned(&self, tab: Option<CatalogSection>) -> Self {
        let mut rows = self.clone();
        if tab.is_none_or(|tab| tab == CatalogSection::Tracks) {
            rows.owned_tracks += std::mem::take(&mut rows.tracks);
        }
        if tab.is_none_or(|tab| tab == CatalogSection::Albums) {
            rows.owned_albums += std::mem::take(&mut rows.albums);
        }
        rows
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
            provider: Some(self.found.provider),
            tracks,
            albums,
            artists: self.found.artists.len(),
            owned_tracks: self.owned_tracks + self.found.tracks.len().saturating_sub(tracks),
            owned_albums: self.owned_albums + self.found.albums.len().saturating_sub(albums),
            unanswered: self.found.unanswered.clone(),
            pending: self.found.pending.clone(),
        }
    }
}

/// An answer that can come in stages, see `UnifiedCatalogSearch`.
pub trait Staged {
    fn stage(&self) -> u32;
    fn is_complete(&self) -> bool;
    /// What was still looked up goes unanswered.
    fn give_up(&mut self);
    /// `shown` is an earlier answer to the same question. Its rows stay where this one could not look
    /// for them, or not yet.
    fn keep_rows(&mut self, _shown: &Self) {}
}

impl Staged for UnifiedCatalogSearch {
    fn stage(&self) -> u32 {
        self.stage
    }

    fn is_complete(&self) -> bool {
        self.pending.is_empty()
    }

    fn give_up(&mut self) {
        give_up(&mut self.pending, &mut self.unanswered);
    }
}

/// Its albums are all that can come later. Without them the page is whole all the same.
impl Staged for ArtistCatalog {
    fn stage(&self) -> u32 {
        self.stage
    }

    fn is_complete(&self) -> bool {
        self.pending.is_empty()
    }

    fn give_up(&mut self) {
        self.pending.clear();
    }
}

/// The page of an artist while its stages come in. No album that the listener can see moves: those
/// that come after are offered, and shown over the others when the listener asks for them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ArtistPage {
    catalog: Option<ArtistCatalog>,
    has_seen_albums: bool,
    late: Vec<CatalogAlbum>,
}

impl ArtistPage {
    pub fn catalog(&self) -> Option<&ArtistCatalog> {
        self.catalog.as_ref()
    }

    /// The albums on offer.
    pub fn late(&self) -> &[CatalogAlbum] {
        &self.late
    }

    pub fn take(&mut self, stage: ArtistCatalog) {
        let shown = match &mut self.catalog {
            Some(shown) if self.has_seen_albums => shown,
            shown => {
                *shown = Some(stage);
                return;
            }
        };
        shown.pending = stage.pending;
        let is_new = |album: &CatalogAlbum| {
            let group = album.release_group_mbid.as_ref();
            let is_it = |row: &CatalogAlbum| {
                row.id == album.id || group.is_some() && row.release_group_mbid.as_ref() == group
            };
            !shown.albums.iter().any(is_it)
        };
        self.late = stage.albums.into_iter().filter(is_new).collect();
    }

    pub fn see_albums(&mut self) {
        self.has_seen_albums = true;
    }

    pub fn show_late(&mut self) {
        if let Some(shown) = &mut self.catalog {
            shown.albums.splice(0..0, self.late.drain(..));
        }
    }
}

/// Rows of one kind that came together: those from `from` up to `until` among all of that kind.
/// Without any it says that nothing was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CatalogBlock {
    kind: CatalogSection,
    from: usize,
    until: usize,
}

/// A part of the page of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogPart {
    pub kind: CatalogSection,
    pub shows: PartShows,
    /// False when the part above has the heading of this kind.
    pub is_named: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartShows {
    /// Each by its place among all of its kind in the answer.
    Rows(Vec<usize>),
    /// They are still looked up.
    Pending,
    /// They could not be looked up.
    Missed,
    /// They were waited for, and there are none.
    Nothing,
}

/// The page of a search while its stages come in. No row that the listener can see moves: those
/// that come later stand below everything that is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultsPage {
    question: u64,
    blocks: Vec<CatalogBlock>,
    /// The kinds that were looked up after others were shown, in the order in which they were asked.
    waited: Vec<CatalogSection>,
}

impl ResultsPage {
    /// `found` counts all that is there of the answer to `question`, also what the library has.
    pub fn take(&mut self, question: u64, found: &CatalogRows) {
        use CatalogSection::*;
        if self.question != question {
            *self = Self {
                question,
                ..Self::default()
            };
        }
        let count = |kind| found.of(Some(kind));
        let is_none = |kind| {
            count(kind) == 0 && !found.is_pending(Some(kind)) && !found.unanswered.contains(&kind)
        };
        // The same question can have fewer rows when it is asked again.
        self.blocks.retain_mut(|block| {
            let had_rows = block.until > 0;
            block.until = block.until.min(count(block.kind));
            block.from < block.until || !had_rows && is_none(block.kind)
        });
        // The last block goes on, then the places fill in their order. A new page has none yet.
        let last = self.blocks.last().map(|block| block.kind);
        let kinds = last.into_iter().chain(self.waited.clone());
        for kind in kinds.chain([Artists, Tracks, Albums]) {
            let shown = self.blocks.iter().rfind(|block| block.kind == kind);
            let from = shown.map_or(0, |block| block.until);
            let until = count(kind);
            let says_none = shown.is_none() && is_none(kind) && self.waited.contains(&kind);
            match self.blocks.last_mut() {
                Some(last) if last.kind == kind && from < until => last.until = until,
                _ if from < until || says_none => {
                    self.blocks.push(CatalogBlock { kind, from, until })
                }
                _ => {}
            }
        }
        self.waited.retain(|kind| !found.pending.contains(kind));
        for kind in found.pending.iter().chain(&found.unanswered) {
            if !self.waited.contains(kind) {
                self.waited.push(*kind);
            }
        }
    }

    /// What stands under `tab`, from the top. `rows` counts what `is_shown` of the answer.
    pub fn parts(
        &self,
        tab: Option<CatalogSection>,
        rows: &CatalogRows,
        is_shown: impl Fn(CatalogSection, usize) -> bool,
    ) -> Vec<CatalogPart> {
        let is_under = |kind| tab.is_none_or(|tab| tab == kind);
        let mut parts: Vec<CatalogPart> = Vec::new();
        for &CatalogBlock { kind, from, until } in &self.blocks {
            let shown: Vec<usize> = (from..until).filter(|at| is_shown(kind, *at)).collect();
            if !is_under(kind) || shown.is_empty() && (until > 0 || tab.is_some()) {
                continue;
            }
            match parts.last_mut() {
                Some(CatalogPart {
                    kind: above,
                    shows: PartShows::Rows(rows),
                    ..
                }) if *above == kind => rows.extend(shown),
                _ => parts.push(CatalogPart {
                    kind,
                    shows: match shown.is_empty() {
                        true => PartShows::Nothing,
                        false => PartShows::Rows(shown),
                    },
                    is_named: true,
                }),
            }
        }
        for &kind in self.waited.iter().filter(|kind| is_under(**kind)) {
            let is_missed = rows.unanswered.contains(&kind) && rows.of(Some(kind)) == 0;
            if !is_missed && !rows.is_pending(Some(kind)) {
                continue;
            }
            parts.push(CatalogPart {
                kind,
                // Try again never moves, so it comes when no more rows can come above it.
                shows: match rows.pending.is_empty() {
                    true => PartShows::Missed,
                    false => PartShows::Pending,
                },
                is_named: parts.last().is_none_or(|above| above.kind != kind),
            });
        }
        parts
    }
}

impl Staged for CatalogAnswer {
    fn stage(&self) -> u32 {
        self.found.stage()
    }

    fn is_complete(&self) -> bool {
        self.found.is_complete()
    }

    fn give_up(&mut self) {
        self.found.give_up();
    }

    fn keep_rows(&mut self, shown: &Self) {
        use CatalogSection::*;
        let (found, old) = (&mut self.found, &shown.found);
        let is_open = |kind| found.pending.contains(&kind) || found.unanswered.contains(&kind);
        let tracks = (&mut found.tracks, &mut self.owned_tracks);
        keep_rows(is_open(Tracks), tracks, (&old.tracks, shown.owned_tracks));
        let albums = (&mut found.albums, &mut self.owned_albums);
        keep_rows(is_open(Albums), albums, (&old.albums, shown.owned_albums));
        let artists = (&mut found.artists, &mut 0);
        keep_rows(is_open(Artists), artists, (&old.artists, 0));
    }
}

/// One kind of row, each time with how many were left out because the library has them.
pub fn keep_rows<T: Clone>(
    is_open: bool,
    (rows, owned): (&mut Vec<T>, &mut usize),
    (old, old_owned): (&[T], usize),
) {
    if is_open && rows.len() + *owned < old.len() + old_owned {
        *rows = old.to_vec();
        *owned = old_owned;
    }
}

pub fn give_up(pending: &mut Vec<CatalogSection>, unanswered: &mut Vec<CatalogSection>) {
    for section in pending.drain(..) {
        if !unanswered.contains(&section) {
            unanswered.push(section);
        }
    }
}

/// Asks with the stage that is shown, 0 at first, until the answer is complete, and shows each
/// stage before it. A later stage that fails takes nothing away.
pub async fn in_stages<A: Staged, E, F: Future<Output = Result<A, E>>>(
    mut ask: impl FnMut(u32) -> F,
    mut show: impl FnMut(&A),
) -> Result<A, E> {
    let mut shown: Option<A> = None;
    loop {
        let seen = shown.as_ref().map_or(0, Staged::stage);
        let mut last = match (ask(seen).await, shown) {
            (Ok(answer), _) if answer.is_complete() => return Ok(answer),
            (Ok(answer), _) if answer.stage() > seen => {
                show(&answer);
                shown = Some(answer);
                continue;
            }
            (Ok(answer), None) => answer,
            (_, Some(shown)) => shown,
            (Err(error), None) => return Err(error),
        };
        last.give_up();
        return Ok(last);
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
    /// It answered. Never `Found`, `Unanswered` or `Pending`.
    Empty(CatalogOutcome),
}

/// What stands in the place of the rows, and the ways on from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEnd {
    pub why: CatalogWhy,
    pub offers_musicbrainz: bool,
    /// Only MusicBrainz was asked, as the listener wanted.
    pub was_musicbrainz: bool,
    /// Another tab has something, or could not be asked.
    pub offers_all: bool,
}

impl CatalogAsk {
    fn is_musicbrainz(&self) -> bool {
        self.provider == Some(CatalogProvider::Musicbrainz)
    }

    /// How it ended without an answer. None when the page says that itself.
    pub fn missed(&self, miss: CatalogMiss) -> Option<CatalogEnd> {
        use CatalogTrouble::*;
        let could_ask = matches!(miss.trouble, TimedOut | Failed) && !miss.musicbrainz_tried;
        (miss.trouble != Offline).then_some(CatalogEnd {
            why: CatalogWhy::Missed(miss.trouble),
            offers_musicbrainz: could_ask && !self.is_musicbrainz(),
            was_musicbrainz: self.is_musicbrainz(),
            offers_all: false,
        })
    }

    /// How it ended under `tab`. None with rows to show there.
    pub fn answered(&self, rows: &CatalogRows, tab: Option<CatalogSection>) -> Option<CatalogEnd> {
        let outcome = rows.outcome(tab);
        let has_more = rows.of(None) > 0 || rows.has_unanswered() || rows.is_pending(None);
        let is_missed = outcome == CatalogOutcome::Unanswered;
        let by_musicbrainz =
            self.is_musicbrainz() || rows.provider == Some(CatalogProvider::Musicbrainz);
        let has_end = !matches!(outcome, CatalogOutcome::Found | CatalogOutcome::Pending);
        has_end.then_some(CatalogEnd {
            why: match is_missed {
                true => CatalogWhy::Missed(CatalogTrouble::Failed),
                false => CatalogWhy::Empty(outcome),
            },
            offers_musicbrainz: is_missed && !by_musicbrainz,
            was_musicbrainz: self.is_musicbrainz(),
            offers_all: !is_missed && tab.is_some() && has_more,
        })
    }
}

/// `end` while the page may be asking again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogCard {
    pub end: CatalogEnd,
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
    /// `answer` is the first part of what runs.
    is_partly_there: bool,
    /// The round that asked for `answer` first.
    question: u64,
    /// What `answer` is to.
    answered: Option<CatalogAsk>,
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
            is_partly_there: false,
            question: 0,
            answered: None,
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
        if self.is_waiting() || (self.miss.is_none() && self.answer.is_none()) {
            return None;
        }
        Some((self.start(ask.clone(), true), ask))
    }

    fn start(&mut self, ask: CatalogAsk, is_repeat: bool) -> u64 {
        self.round += 1;
        self.running = Some(ask);
        self.is_repeat = is_repeat;
        self.is_partly_there = false;
        self.round
    }

    /// Shows the first part of the answer of `round`, which goes on. False when it came too late.
    pub fn show(&mut self, round: u64, answer: A) -> bool {
        let Some(asked) = self.running.clone().filter(|_| self.round == round) else {
            return false;
        };
        self.note_question(&asked);
        self.answer = Some(answer);
        self.miss = None;
        self.ask = Some(asked);
        self.is_partly_there = true;
        true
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
                self.note_question(&asked);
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

    /// The next answer takes the place of the one before, unless it is to the same question.
    fn note_question(&mut self, asked: &CatalogAsk) {
        if self.answer_to(asked).is_none() {
            self.question = self.round;
            self.answered = Some(asked.clone());
        }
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

    /// Nothing of the answer is there yet, so asking again would change nothing.
    pub fn is_waiting(&self) -> bool {
        self.is_running() && !self.is_partly_there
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

    /// What is shown, when it is an answer to `ask`.
    pub fn answer_to(&self, ask: &CatalogAsk) -> Option<&A> {
        let is_same = self.answered.as_ref() == Some(ask);
        self.answer.as_ref().filter(|_| is_same)
    }

    /// Which question the answer is to. It stays the same when it was asked again.
    pub fn question(&self) -> u64 {
        self.question
    }

    pub fn miss(&self) -> Option<CatalogMiss> {
        self.miss
    }

    /// A new question, whose answer takes the place of everything that was said.
    fn is_new_question(&self) -> bool {
        self.is_waiting() && !self.is_repeat
    }

    /// None while there is nothing to say: rows to show, or no answer yet. `rows` is what is left
    /// of the answer.
    pub fn end(
        &self,
        rows: Option<&CatalogRows>,
        tab: Option<CatalogSection>,
    ) -> Option<CatalogCard> {
        let ask = self.ask.as_ref().filter(|_| !self.is_new_question())?;
        let end = match self.miss {
            Some(miss) => ask.missed(miss),
            None => ask.answered(rows?, tab),
        };
        end.map(|end| CatalogCard {
            end,
            asking: self.is_waiting(),
            asking_musicbrainz: self.is_asking_musicbrainz(),
        })
    }

    /// The kinds that are missing beside the `rows` of a page that shows every kind. None while a
    /// card says more.
    pub fn gap(&self, rows: Option<&CatalogRows>) -> Option<CatalogGap> {
        let says_nothing_else = self.miss.is_none() && !self.is_new_question();
        rows.filter(|_| says_nothing_else)?.gap()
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
            (401, CatalogTrouble::SignedOut),
            (403, CatalogTrouble::Failed),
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

        let rows = CatalogRows {
            unanswered: vec![Albums],
            ..Default::default()
        };
        assert_eq!(
            rows.outcome(Some(Artists)),
            CatalogOutcome::Unanswered,
            "nobody knows yet that there is nothing"
        );
    }

    #[test]
    fn a_tab_leads_to_the_others_when_they_have_more() {
        use CatalogSection::*;
        let ends = |rows: &CatalogRows, tab| {
            let end = ask("driftwood").answered(rows, tab).unwrap();
            (end.why, end.offers_all)
        };
        let owned = CatalogWhy::Empty(CatalogOutcome::AllOwned);
        let mut rows = CatalogRows {
            owned_tracks: 2,
            ..Default::default()
        };
        assert_eq!(ends(&rows, Some(Tracks)), (owned, false));
        assert_eq!(ends(&rows, None), (owned, false));
        rows.unanswered = vec![Artists];
        assert_eq!(ends(&rows, Some(Tracks)), (owned, true), "or may have");
        rows.unanswered.clear();
        rows.albums = 1;
        assert_eq!(ends(&rows, Some(Tracks)), (owned, true));
        let other = CatalogWhy::Empty(CatalogOutcome::OtherTab);
        assert_eq!(ends(&rows, Some(Artists)), (other, true));

        // The album stands above already, as part of the library.
        assert_eq!(ask("driftwood").answered(&rows, Some(Albums)), None);
        let above = rows.with_owned(Some(Albums));
        assert_eq!(ends(&above, Some(Albums)), (owned, false));
        assert_eq!(ends(&rows.with_owned(None), None), (owned, false));
        rows.artists = 1;
        assert_eq!(
            ends(&rows.with_owned(Some(Albums)), Some(Albums)),
            (owned, true)
        );
    }

    #[test]
    fn a_page_of_every_kind_names_those_that_could_not_be_asked() {
        use CatalogSection::*;
        let mut search = CatalogSearch::default();
        let round = search.begin(ask("driftwood"));
        let rows = CatalogRows {
            provider: Some(CatalogProvider::Deezer),
            tracks: 1,
            unanswered: vec![Artists, Albums],
            ..Default::default()
        };
        assert_eq!(search.gap(Some(&rows)), None, "still searching");
        search.settle(round, Ok(()));
        let gap = Some(CatalogGap::AlbumsArtists);
        assert_eq!(search.gap(Some(&rows)), gap);
        assert_eq!(search.end(Some(&rows), None), None, "its rows stay");
        let on_albums = search.end(Some(&rows), Some(Albums)).unwrap();
        assert!(on_albums.end.offers_musicbrainz, "it was not asked");
        let by_musicbrainz = CatalogRows {
            provider: Some(CatalogProvider::Musicbrainz),
            ..rows.clone()
        };
        let on_albums = search.end(Some(&by_musicbrainz), Some(Albums)).unwrap();
        assert!(!on_albums.end.offers_musicbrainz);

        let (round, asked) = search.again().unwrap();
        assert_eq!(asked, ask("driftwood"));
        assert_eq!(search.gap(Some(&rows)), gap, "it stays while it is asked");
        search.settle(round, Err(CatalogMiss::new(CatalogTrouble::Failed)));
        assert!(search.end(Some(&rows), None).is_some());
        assert_eq!(search.gap(Some(&rows)), None, "the card says it");

        let nothing = CatalogRows {
            unanswered: vec![Albums],
            ..Default::default()
        };
        assert_eq!(nothing.gap(), None, "the card says it");
    }

    #[test]
    fn long_words_are_shortened_between_two_letters() {
        assert_eq!(short_words("driftwood"), "driftwood");
        let sixty = "a".repeat(60);
        assert_eq!(short_words(&sixty), sixty);
        assert_eq!(
            short_words(&format!("{sixty}a")),
            format!("{}…", &sixty[1..])
        );
        // A letter with two accents, and a family of four people joined to one sign.
        for letter in ["e\u{301}\u{323}", "👨\u{200d}👩\u{200d}👧\u{200d}👦"] {
            let shown = short_words(&letter.repeat(61));
            assert_eq!(shown, format!("{}…", letter.repeat(59)));
        }
        let spaced = format!("{} {}", "a".repeat(58), "b".repeat(9));
        assert_eq!(short_words(&spaced), format!("{}…", "a".repeat(58)));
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
        let mut search = CatalogSearch::<()>::default();
        assert_eq!(search.end(None, None), None, "nothing was asked");
        let round = search.begin(ask("driftwood"));
        assert_eq!(search.end(None, None), None, "still searching");
        search.settle(round, Err(CatalogMiss::new(CatalogTrouble::TimedOut)));
        let slow = CatalogCard {
            end: CatalogEnd {
                why: CatalogWhy::Missed(CatalogTrouble::TimedOut),
                offers_musicbrainz: true,
                was_musicbrainz: false,
                offers_all: false,
            },
            asking: false,
            asking_musicbrainz: false,
        };
        assert_eq!(search.end(None, None), Some(slow));
        let (round, _) = search.again().unwrap();
        let again = CatalogCard {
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
        let on_albums = |search: &CatalogSearch<()>| {
            let card = search.end(Some(&partly), Some(Albums)).unwrap();
            (card.end.why, card.asking)
        };
        let failed = CatalogWhy::Missed(CatalogTrouble::Failed);
        assert_eq!(on_albums(&search), (failed, false));
        assert!(search.again().is_some(), "that tab can try again too");
        assert_eq!(on_albums(&search), (failed, true));
    }

    #[test]
    fn a_page_that_is_offline_says_so_itself() {
        let miss = CatalogMiss::new(CatalogTrouble::Offline);
        assert_eq!(ask("driftwood").missed(miss), None);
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
        let end = search.end(None, None).unwrap().end;
        assert!(end.was_musicbrainz && !end.offers_musicbrainz);
        assert_eq!(search.answer(), Some(&"rows"));
        assert!(search.miss().is_some());
    }

    #[test]
    fn musicbrainz_is_offered_only_when_it_was_not_asked() {
        let by_musicbrainz = CatalogAsk {
            provider: Some(CatalogProvider::Musicbrainz),
            ..ask("driftwood")
        };
        let offers = |ask: &CatalogAsk, miss| ask.missed(miss).unwrap().offers_musicbrainz;
        let refused = |failure: Failure| CatalogMiss::of_failure(Some(&failure));
        let slow = refused(failure(FailureCode::SearchTimeout));
        assert!(offers(&ask("driftwood"), slow));
        assert!(offers(&ask("driftwood"), CatalogMiss::of_failure(None)));
        assert!(!offers(&by_musicbrainz, slow));
        let both_down = refused(failure(FailureCode::MetadataUnavailable));
        let waited_for_it =
            failure(FailureCode::SearchTimeout).with_cause(Service::Musicbrainz, None, "slow");
        let waited_for_it = refused(waited_for_it);
        assert_eq!(waited_for_it.trouble, CatalogTrouble::TimedOut);
        for miss in [
            both_down,
            waited_for_it,
            CatalogMiss::new(CatalogTrouble::NotConnected),
            CatalogMiss::new(CatalogTrouble::SignedOut),
        ] {
            assert!(!offers(&ask("driftwood"), miss), "{miss:?}");
        }

        let mut search = CatalogSearch::<()>::default();
        let round = search.begin(ask("driftwood"));
        search.settle(round, Err(slow));
        let (_, asked) = search.ask_musicbrainz().unwrap();
        assert_eq!(asked, by_musicbrainz);
        assert_eq!(search.ask_musicbrainz(), None);
        let card = search.end(None, None).unwrap();
        assert!(card.asking_musicbrainz && card.end.offers_musicbrainz);
    }

    #[test]
    fn the_card_stays_as_it_is_when_musicbrainz_fails_too() {
        let mut search = CatalogSearch::<&str>::default();
        let round = search.begin(ask("driftwood"));
        search.settle(round, Err(CatalogMiss::new(CatalogTrouble::TimedOut)));
        let (round, _) = search.ask_musicbrainz().unwrap();
        let before = search.miss();
        assert!(search.settle(round, Err(CatalogMiss::new(CatalogTrouble::Failed))));
        assert_eq!(search.miss(), before);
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

        let later = older.replace("}", r#","unanswered":["podcasts","albums",{"of":1}]}"#);
        let later: UnifiedCatalogSearch = serde_json::from_str(&later).unwrap();
        assert_eq!(later.unanswered, [CatalogSection::Albums]);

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

    fn staged(stage: u32, tracks: usize, pending: &[CatalogSection]) -> UnifiedCatalogSearch {
        let track = serde_json::json!({
            "id": "1", "title": "Salt Choir", "artist": "Nora Vance", "provider": "musicbrainz"
        });
        serde_json::from_value(serde_json::json!({
            "query": "salt", "provider": "musicbrainz", "tracks": vec![track; tracks],
            "albums": [], "artists": [], "stage": stage, "pending": pending,
        }))
        .unwrap()
    }

    type Asked = (Result<UnifiedCatalogSearch, &'static str>, Vec<u32>, Vec<u32>);

    /// What came of it, the stages that were asked with, and the stages that were shown.
    fn asked_in_stages(answers: Vec<Result<UnifiedCatalogSearch, &'static str>>) -> Asked {
        let (mut seen, mut shown) = (Vec::new(), Vec::new());
        let mut answers = answers.into_iter();
        let done = {
            let done = std::pin::pin!(in_stages(
                |stage| {
                    seen.push(stage);
                    std::future::ready(answers.next().expect("no more questions"))
                },
                |answer| shown.push(answer.stage),
            ));
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            match done.poll(&mut context) {
                std::task::Poll::Ready(done) => done,
                std::task::Poll::Pending => panic!("every answer is there"),
            }
        };
        (done, seen, shown)
    }

    #[test]
    fn an_answer_is_shown_stage_by_stage_until_it_is_complete() {
        use CatalogSection::*;
        let (done, seen, shown) = asked_in_stages(vec![
            Ok(staged(1, 0, &[Tracks, Albums])),
            Ok(staged(3, 2, &[Albums])),
            Ok(staged(4, 2, &[])),
        ]);
        assert_eq!((seen, shown), (vec![0, 1, 3], vec![1, 3]));
        assert_eq!(done.unwrap().stage, 4);

        let (done, seen, shown) = asked_in_stages(vec![Ok(staged(0, 2, &[]))]);
        assert_eq!((seen, shown), (vec![0], vec![]), "an older server");
        assert_eq!(done.unwrap().tracks.len(), 2);
    }

    #[test]
    fn a_later_stage_that_fails_takes_nothing_away() {
        use CatalogSection::*;
        let first = || Ok(staged(1, 2, &[Albums, Artists]));
        for second in [Err("down"), Ok(staged(1, 0, &[Albums]))] {
            let (done, _, shown) = asked_in_stages(vec![first(), second]);
            let done = done.unwrap();
            assert_eq!((shown, done.tracks.len()), (vec![1], 2));
            assert_eq!((done.pending, done.unanswered), (vec![], vec![Albums, Artists]));
        }
        let (done, seen, _) = asked_in_stages(vec![Err("down")]);
        assert_eq!((done, seen), (Err("down"), vec![0]));
    }

    #[test]
    fn an_answer_to_the_same_question_keeps_the_rows_it_does_not_know_about() {
        use CatalogSection::*;
        let shown = CatalogAnswer {
            owned_tracks: 2,
            ..staged(2, 3, &[]).into()
        };
        let asked_again = |mut answer: CatalogAnswer| {
            answer.keep_rows(&shown);
            (answer.found.tracks.len(), answer.owned_tracks)
        };
        assert_eq!(asked_again(staged(1, 1, &[Tracks]).into()), (3, 2));
        assert_eq!(asked_again(staged(1, 6, &[Tracks]).into()), (6, 0), "there are more");
        assert_eq!(asked_again(staged(2, 1, &[Albums]).into()), (1, 0), "it knows");
        let mut failed = CatalogAnswer::from(staged(2, 0, &[Tracks]));
        failed.give_up();
        assert_eq!(asked_again(failed), (3, 2));
    }

    #[test]
    fn a_kind_that_is_still_looked_up_is_neither_empty_nor_missing() {
        use CatalogSection::*;
        let rows = CatalogRows {
            pending: vec![Tracks],
            ..Default::default()
        };
        assert_eq!(rows.outcome(None), CatalogOutcome::Pending);
        assert_eq!(rows.outcome(Some(Tracks)), CatalogOutcome::Pending);
        assert_eq!(ask("salt").answered(&rows, Some(Tracks)), None);
        assert_eq!(rows.gap(), None);

        let albums = ask("salt").answered(&rows, Some(Albums)).unwrap();
        assert_eq!(albums.why, CatalogWhy::Empty(CatalogOutcome::Nothing));
        assert!(albums.offers_all, "the songs can still come");
    }

    #[test]
    fn the_first_stage_is_shown_while_the_rest_is_on_its_way() {
        use CatalogSection::*;
        let mut search = CatalogSearch::default();
        let round = search.begin(ask("salt"));
        assert!(search.show(round, "first"));
        assert!(search.is_running());
        assert_eq!(search.answer(), Some(&"first"));

        let rows = CatalogRows {
            unanswered: vec![Albums],
            pending: vec![Artists],
            ..Default::default()
        };
        let card = search.end(Some(&rows), Some(Albums)).unwrap();
        assert!(!card.asking, "nobody pressed Try again");
        assert!(search.end(Some(&rows), Some(Artists)).is_none());

        assert!(search.settle(round, Ok("all")));
        assert!(!search.is_running());
        assert_eq!(search.answer(), Some(&"all"));
        assert!(!search.show(round, "late"));

        let old = search.begin(ask("salt"));
        search.show(old, "first");
        let (new, _) = search.again().expect("what could not be asked can be tried at once");
        assert!(!search.show(old, "late") && search.waits_for(new));
    }

    #[test]
    fn a_question_that_is_asked_again_is_the_same_until_another_one_is_answered() {
        let mut search = CatalogSearch::<&str>::default();
        let first = search.begin(ask("salt"));
        search.show(first, "some");
        assert_eq!(search.question(), first);
        search.settle(first, Ok("all"));
        let (again, _) = search.again().unwrap();
        search.settle(again, Ok("all of it"));
        assert_eq!(search.question(), first);

        let pressed = search.begin(ask("salt"));
        search.show(pressed, "some");
        let pressed = search.begin(ask("salt"));
        search.settle(pressed, Ok("all"));
        assert_eq!(search.question(), first, "the same words were sent again");

        let deeper = CatalogAsk {
            provider: Some(CatalogProvider::Musicbrainz),
            ..ask("salt")
        };
        let missed = search.begin(deeper.clone());
        assert_eq!(search.question(), first, "its rows are still there");
        search.settle(missed, Err(CatalogMiss::new(CatalogTrouble::Failed)));
        assert_eq!(search.question(), first, "and stay");
        let deeper = search.begin(deeper);
        search.show(deeper, "some");
        assert_eq!(search.question(), deeper);
        search.settle(deeper, Ok("all"));
        assert_eq!(search.question(), deeper);

        let missed = search.begin(ask("codes"));
        search.settle(missed, Err(CatalogMiss::new(CatalogTrouble::Failed)));
        let (again, _) = search.again().unwrap();
        search.settle(again, Ok("found"));
        assert_eq!(search.question(), again, "nothing was shown before");
    }

    /// A page of results, and what is there of the answer.
    #[derive(Default)]
    struct Results {
        page: ResultsPage,
        question: u64,
        found: CatalogRows,
        owned: Vec<(CatalogSection, usize)>,
    }

    impl Results {
        /// The next stage has this many songs, albums and artists, with `pending` still to come.
        fn stage(&mut self, rows: [usize; 3], pending: &[CatalogSection]) -> Vec<String> {
            self.ends(rows, pending, &[])
        }

        fn ends(
            &mut self,
            [tracks, albums, artists]: [usize; 3],
            pending: &[CatalogSection],
            unanswered: &[CatalogSection],
        ) -> Vec<String> {
            self.found = CatalogRows {
                tracks,
                albums,
                artists,
                pending: pending.to_vec(),
                unanswered: unanswered.to_vec(),
                ..Default::default()
            };
            self.page.take(self.question, &self.found);
            self.under(None)
        }

        /// Each part in a line. One without a heading begins with a plus.
        fn under(&self, tab: Option<CatalogSection>) -> Vec<String> {
            let is_shown = |kind, at| !self.owned.contains(&(kind, at));
            let owned = |kind| self.owned.iter().filter(|(of, _)| *of == kind).count();
            let shown = CatalogRows {
                tracks: self.found.tracks - owned(CatalogSection::Tracks),
                albums: self.found.albums - owned(CatalogSection::Albums),
                ..self.found.clone()
            };
            let parts = self.page.parts(tab, &shown, is_shown).into_iter();
            let lines = parts.map(|CatalogPart { kind, shows, is_named }| {
                let plus = if is_named { "" } else { "+" };
                match shows {
                    PartShows::Rows(rows) => format!("{plus}{kind:?} {rows:?}"),
                    shows => format!("{plus}{kind:?} {shows:?}"),
                }
            });
            lines.collect()
        }
    }

    #[test]
    fn the_kinds_stand_in_the_order_in_which_they_come() {
        use CatalogSection::*;
        for order in [
            [Tracks, Albums, Artists],
            [Tracks, Artists, Albums],
            [Albums, Tracks, Artists],
            [Albums, Artists, Tracks],
            [Artists, Tracks, Albums],
            [Artists, Albums, Tracks],
        ] {
            let mut results = Results::default();
            let mut rows = [0; 3];
            for came in 0..=3usize {
                if let Some(at) = came.checked_sub(1) {
                    rows[order[at] as usize] = 2;
                }
                let lines = |(at, kind)| match at < came {
                    true => format!("{kind:?} [0, 1]"),
                    false => format!("{kind:?} Pending"),
                };
                let page: Vec<_> = order.iter().enumerate().map(lines).collect();
                assert_eq!(results.stage(rows, &order[came..]), page, "{order:?}");
            }
        }
    }

    #[test]
    fn rows_that_come_later_stand_below_all_that_are_shown() {
        use CatalogSection::*;
        let mut results = Results::default();
        assert_eq!(
            results.stage([2, 3, 0], &[Tracks, Artists]),
            ["Tracks [0, 1]", "Albums [0, 1, 2]", "Tracks Pending", "Artists Pending"]
        );
        assert_eq!(
            results.stage([4, 3, 0], &[Artists]),
            ["Tracks [0, 1]", "Albums [0, 1, 2]", "Tracks [2, 3]", "Artists Pending"]
        );
        let whole = ["Tracks [0, 1]", "Albums [0, 1, 2]", "Tracks [2, 3]", "Artists [0]"];
        assert_eq!(results.stage([4, 3, 1], &[]), whole);
        assert_eq!(results.stage([4, 3, 1], &[]), whole, "it is only drawn again");
    }

    #[test]
    fn rows_that_follow_their_own_kind_go_on_without_another_heading() {
        use CatalogSection::*;
        let mut results = Results::default();
        assert_eq!(
            results.stage([2, 0, 0], &[Tracks, Albums]),
            ["Tracks [0, 1]", "+Tracks Pending", "Albums Pending"]
        );
        assert_eq!(results.stage([3, 0, 0], &[Albums]), ["Tracks [0, 1, 2]", "Albums Pending"]);
        assert_eq!(results.stage([3, 1, 0], &[]), ["Tracks [0, 1, 2]", "Albums [0]"]);

        let mut results = Results::default();
        results.stage([1, 1, 0], &[Albums, Artists]);
        let both = results.stage([1, 2, 1], &[]);
        assert_eq!(both, ["Tracks [0]", "Albums [0, 1]", "Artists [0]"]);
    }

    #[test]
    fn what_is_there_at_once_begins_with_artists_and_each_question_begins_anew() {
        use CatalogSection::*;
        let at_once = ["Artists [0]", "Tracks [0]", "Albums [0]"];
        let mut results = Results::default();
        assert_eq!(results.stage([1, 1, 1], &[]), at_once);

        results.question = 1;
        results.stage([1, 0, 0], &[Albums, Artists]);
        let late = results.stage([1, 1, 1], &[]);
        assert_eq!(late, ["Tracks [0]", "Albums [0]", "Artists [0]"]);
        assert_eq!(results.stage([1, 1, 1], &[]), late, "asked again");
        results.question = 2;
        assert_eq!(results.stage([1, 1, 1], &[]), at_once);
        assert_eq!(results.stage([1, 0, 0], &[]), ["Tracks [0]"], "nobody waited for the others");
    }

    #[test]
    fn a_kind_without_rows_says_so_in_its_place_and_later_rows_stand_below() {
        use CatalogSection::*;
        let mut results = Results::default();
        results.stage([1, 0, 0], &[Albums, Artists]);
        assert_eq!(
            results.stage([1, 0, 0], &[Artists]),
            ["Tracks [0]", "Albums Nothing", "Artists Pending"]
        );
        assert_eq!(
            results.stage([1, 0, 2], &[]),
            ["Tracks [0]", "Albums Nothing", "Artists [0, 1]"]
        );

        let mut results = Results::default();
        results.stage([1, 0, 0], &[Artists, Albums]);
        assert_eq!(
            results.stage([1, 1, 0], &[]),
            ["Tracks [0]", "Artists Nothing", "Albums [0]"]
        );
    }

    #[test]
    fn what_could_not_be_loaded_is_told_below_all_rows_once_no_more_can_come() {
        use CatalogSection::*;
        let mut results = Results::default();
        results.stage([1, 0, 0], &[Albums, Artists]);
        assert_eq!(
            results.ends([1, 0, 0], &[Artists], &[Albums]),
            ["Tracks [0]", "Albums Pending", "Artists Pending"],
            "Try again would move when the artists come"
        );
        let missed = ["Tracks [0]", "Artists [0]", "Albums Missed"];
        assert_eq!(results.ends([1, 0, 1], &[], &[Albums]), missed);
        let more = results.ends([1, 0, 1], &[], &[Albums, Tracks]);
        assert_eq!(more, missed, "songs that are there are not missed");

        // Asked again, and it answers now.
        assert_eq!(
            results.stage([1, 0, 1], &[Tracks, Albums]),
            ["Tracks [0]", "Artists [0]", "Tracks Pending", "Albums Pending"]
        );
        let asked = results.page.clone();
        assert_eq!(
            results.stage([1, 2, 1], &[]),
            ["Tracks [0]", "Artists [0]", "Albums [0, 1]"]
        );
        results.page = asked;
        assert_eq!(
            results.stage([1, 0, 1], &[]),
            ["Tracks [0]", "Artists [0]", "Albums Nothing"]
        );
    }

    #[test]
    fn the_tab_of_one_kind_has_one_block() {
        use CatalogSection::*;
        let mut results = Results::default();
        results.stage([2, 1, 0], &[Tracks, Artists]);
        assert_eq!(results.under(Some(Tracks)), ["Tracks [0, 1]", "+Tracks Pending"]);
        assert_eq!(results.under(Some(Albums)), ["Albums [0]"]);
        assert_eq!(results.under(Some(Artists)), ["Artists Pending"]);
        results.stage([4, 1, 0], &[]);
        assert_eq!(results.under(Some(Tracks)), ["Tracks [0, 1, 2, 3]"]);
        assert_eq!(results.under(Some(Artists)), [""; 0], "its card says it");
        assert_eq!(
            results.under(None),
            ["Tracks [0, 1]", "Albums [0]", "Tracks [2, 3]", "Artists Nothing"]
        );
    }

    #[test]
    fn what_the_library_has_leaves_neither_a_heading_nor_another_order() {
        use CatalogSection::*;
        let mut results = Results {
            owned: vec![(Tracks, 0), (Albums, 0)],
            ..Default::default()
        };
        assert_eq!(results.stage([2, 1, 0], &[Tracks]), ["Tracks [1]", "+Tracks Pending"]);
        assert_eq!(results.stage([3, 1, 0], &[]), ["Tracks [1, 2]"]);
        results.owned.pop();
        assert_eq!(results.under(None), ["Tracks [1]", "Albums [0]", "Tracks [2]"]);
        results.owned.push((Tracks, 1));
        assert_eq!(results.under(None), ["Albums [0]", "Tracks [2]"]);
    }

    #[test]
    fn the_same_question_can_have_fewer_rows_when_it_is_asked_again() {
        use CatalogSection::*;
        let mut results = Results::default();
        results.stage([2, 2, 0], &[Tracks]);
        results.stage([4, 2, 0], &[]);
        assert_eq!(results.stage([3, 0, 0], &[]), ["Tracks [0, 1, 2]"]);
        assert_eq!(results.stage([1, 2, 0], &[]), ["Tracks [0]", "Albums [0, 1]"]);
    }

    fn artist_page(stage: u32, pending: &[&str], albums: &[&str]) -> ArtistCatalog {
        let row = |id: &&str| {
            serde_json::json!({ "id": id, "title": id, "artist": "Marrow Choir", "provider": "musicbrainz" })
        };
        let albums: Vec<_> = albums.iter().map(row).collect();
        let artist = serde_json::json!({ "id": "a", "name": "Marrow Choir", "provider": "musicbrainz" });
        serde_json::from_value(serde_json::json!({
            "artist": artist, "provider": "musicbrainz", "albums": albums,
            "stage": stage, "pending": pending,
        }))
        .unwrap()
    }

    fn titles(albums: &[CatalogAlbum]) -> Vec<&str> {
        albums.iter().map(|album| album.title.as_str()).collect()
    }

    #[test]
    fn late_albums_take_their_place_until_the_listener_got_to_the_others() {
        let first = artist_page(1, &["albums"], &["1994", "2001"]);
        assert!(!first.is_complete());
        let later = artist_page(2, &[], &["1994", "1997", "2001", "2026"]);

        let mut page = ArtistPage::default();
        page.take(first.clone());
        page.take(later.clone());
        let shown = |page: &ArtistPage| titles(&page.catalog().unwrap().albums).join(" ");
        assert_eq!(shown(&page), "1994 1997 2001 2026");
        assert!(page.late().is_empty());

        let mut page = ArtistPage::default();
        page.take(first);
        page.see_albums();
        page.take(later);
        assert_eq!(shown(&page), "1994 2001", "nothing moves");
        assert_eq!(titles(page.late()), ["1997", "2026"]);
        assert!(page.catalog().unwrap().is_complete());
        page.show_late();
        assert_eq!(shown(&page), "1997 2026 1994 2001");
        assert!(page.late().is_empty());
    }

    #[test]
    fn an_album_that_another_catalog_shows_by_another_edition_is_not_offered_again() {
        let of_group = |stage, id: &str| {
            let mut page = artist_page(stage, &[], &[id]);
            page.albums[0].release_group_mbid = Some("group".into());
            page
        };
        let mut page = ArtistPage::default();
        page.take(of_group(1, "cd"));
        page.see_albums();
        page.take(of_group(2, "vinyl"));
        assert_eq!(page.late(), []);
    }

    #[test]
    fn a_page_stays_as_it_is_when_the_rest_does_not_come() {
        let mut page = artist_page(1, &["albums"], &["1994"]);
        page.give_up();
        assert!(page.is_complete());
        assert_eq!(titles(&page.albums), ["1994"]);
    }
}
