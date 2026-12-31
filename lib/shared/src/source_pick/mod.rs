//! The Download options page, worked out once for every client: the sources a search found, the
//! songs ticked in them, what became of each song that was sent, and what the bar says about it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::backends::{self, Delivery};
use crate::download::{
    DirectSearchScope, DownloadProgress, DownloadQuery, DownloadableGroup, DownloadableItem,
};
use crate::failure::{Failure, FailureCode, RetryAdvice, Stage};
use crate::metadata::Track;
use crate::search_norm::canonical_title_key;
use crate::transfers::song_name;

mod answer;
mod facts;
mod press;
mod record;
mod result;
mod same;
mod services;
mod view;

pub use answer::{Doubt, Help, Refusal, RefusalReason, SongAnswer};
pub use facts::{named_quality, song_quality, SourceSort};
pub use press::{BarAction, Presses};
pub use record::{SentRecord, Unanswered};
pub use result::{answer_for_song, Heading, HeadingKind, PickResult, Reason, ReasonKind};
pub use services::{services_to_ask, Asked, LeftOut};
pub use view::{
    AllTicked, Filters, Missing, NoAnswer, PickBar, PickCard, PickSong, PickView, Service,
    SongState,
};

use record::{decisive, Named, Try, TryId};
use result::{result_of, Answered};
use same::{bare_title, Identity};

/// Whose search it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFor {
    Page,
    /// The songs that need another source.
    OtherSource,
}

/// One service's part of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Searched {
    backend: String,
    state: SearchState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchState {
    Running,
    Done,
    /// It found nothing in its time, which does not mean there is nothing.
    TimedOut,
    Failed,
}

/// A source, and the search it is asked for under.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    search_id: String,
    group: DownloadableGroup,
    /// One for each file of the group.
    identities: Vec<Identity>,
}

/// A file of a source.
#[derive(Clone, Copy)]
struct File<'a> {
    found: &'a Found,
    item: &'a DownloadableItem,
    identity: &'a Identity,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Search {
    /// It ran, or a search the server made was opened.
    asked: bool,
    /// Which services to ask is not known yet.
    preparing: bool,
    services: Vec<Searched>,
    found: Vec<Found>,
    /// What was said before they were asked again.
    missed: Option<NoAnswer>,
}

/// A song this page asked for. Where it stands is in the record.
#[derive(Debug, Clone, PartialEq)]
struct AskedSong {
    /// From its first source and from each one tried after it. Never none.
    tries: Vec<TryId>,
    /// Told as queued before, so the bar no longer counts it.
    settled: bool,
}

impl AskedSong {
    fn first<'a>(&self, record: &'a SentRecord) -> &'a Try {
        record.at(self.tries[0])
    }

    /// Every try of the song, from whichever page, the newest first.
    fn all_tries<'a>(&self, record: &'a SentRecord) -> Vec<(TryId, &'a Try)> {
        let own: Vec<Named> = (self.tries.iter())
            .map(|&id| record.at(id).named())
            .collect();
        record.tries_of(&own)
    }

    fn pending<'a>(&self, record: &'a SentRecord) -> Option<&'a Try> {
        (self.tries.last().map(|&id| record.at(id))).filter(|tried| tried.answer.is_none())
    }

    /// The try that says where the song stands. While this page sends the song again it is one
    /// before, and there is none while the song is sent for the first time or from another page.
    fn counts<'a>(&self, record: &'a SentRecord) -> Option<(TryId, &'a Try)> {
        let mut tries = self.all_tries(record);
        tries.retain(|(id, tried)| tried.answer.is_some() || !self.tries.contains(id));
        decisive(&tries).filter(|(_, tried)| tried.answer.is_some())
    }

    fn answer(&self, record: &SentRecord) -> Option<SongAnswer> {
        self.counts(record)?.1.answer
    }

    fn is_accepted(&self, record: &SentRecord) -> bool {
        (self.answer(record)).is_some_and(SongAnswer::is_accepted)
    }

    /// It can be sent again, from its source or from another one.
    fn is_missing(&self, record: &SentRecord) -> bool {
        !self.settled && (self.answer(record)).is_some_and(|answer| !answer.is_spoken_for())
    }

    fn refusal(&self, record: &SentRecord) -> Option<Refusal> {
        match self.answer(record).filter(|_| !self.settled)? {
            SongAnswer::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }

    fn wait(&self, record: &SentRecord, now_ms: i64) -> Option<u32> {
        let seconds = self.refusal(record)?.retry_after_seconds?;
        let until = self.counts(record)?.1.answered_at_ms + i64::from(seconds) * 1000;
        u32::try_from((until - now_ms + 999) / 1000)
            .ok()
            .filter(|&seconds| seconds > 0)
    }
}

/// The choice of another source for some of the sent songs.
#[derive(Debug, Clone, PartialEq)]
struct OtherSource {
    /// Which of the songs asked for.
    songs: Vec<usize>,
    /// The file ticked for each of them.
    ticked: HashMap<usize, String>,
    /// It ends with the answer to all of these.
    sent: Vec<TryId>,
    open: HashSet<String>,
    touched: bool,
    placed: Vec<String>,
}

/// Files to ask the server for in one request: it takes those of one search only.
#[derive(Debug, Clone, PartialEq)]
pub struct SendRequest {
    pub search_id: String,
    pub items: Vec<DownloadableItem>,
    tries: Vec<TryId>,
}

/// Every song asked for is queued or was already downloading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllQueued {
    pub queued: usize,
    pub already_running: usize,
    /// The album all of the queued ones are from.
    pub album: Option<String>,
    /// The names of the services they come from.
    pub services: Vec<String>,
}

/// The state behind the page. It outlives the page, so coming back shows what was left. What became
/// of a song it reads from the record of the listener, which is the same for every page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourcePick {
    page: Search,
    elsewhere: Search,
    open: HashSet<String>,
    /// The listener opened, closed or ticked something, so nothing opens by itself any more.
    touched: bool,
    /// From then on the sources in the order they have on the page.
    placed: Vec<String>,
    ticked: HashSet<String>,
    sort: SourceSort,
    service: Option<String>,
    asked: Vec<AskedSong>,
    other: Option<OtherSource>,
    folder_missing: bool,
    left_out: Option<LeftOut>,
}

impl SourcePick {
    /// A page with what a search of the server already found.
    pub fn with_found(search_id: &str, groups: Vec<DownloadableGroup>) -> Self {
        let mut pick = Self::default();
        pick.show_found(search_id, groups);
        pick
    }

    /// Shows what a search of the server already found in place of what was there. Not when that is
    /// what it shows: then a search that runs goes on.
    pub fn show_found(&mut self, search_id: &str, groups: Vec<DownloadableGroup>) -> bool {
        if (self.page.found.iter()).any(|found| found.search_id == search_id) {
            return false;
        }
        self.put_away();
        for group in groups {
            self.page
                .add(search_id, facts::backend_id(&group).to_string(), group);
        }
        self.page.services = self.services_of(&self.page.found);
        self.page.asked = true;
        true
    }

    /// Its search is over and found nothing, so there is nothing to come back to.
    pub fn has_nothing(&self) -> bool {
        let is_running = |service: &Searched| service.state == SearchState::Running;
        self.page.found.is_empty()
            && !self.page.preparing
            && !self.page.services.iter().any(is_running)
    }

    fn services_of(&self, found: &[Found]) -> Vec<Searched> {
        let mut services: Vec<Searched> = Vec::new();
        for found in found {
            let backend = facts::backend_id(&found.group);
            if !services.iter().any(|service| service.backend == backend) {
                services.push(Searched {
                    backend: backend.to_string(),
                    state: SearchState::Done,
                });
            }
        }
        services
    }

    pub fn set_folder_missing(&mut self, missing: bool) {
        self.folder_missing = missing;
    }

    pub fn set_left_out(&mut self, left_out: Option<LeftOut>) {
        self.left_out = left_out;
    }

    // Searching

    fn search_mut(&mut self, whose: SearchFor) -> &mut Search {
        match whose {
            SearchFor::Page => &mut self.page,
            SearchFor::OtherSource => &mut self.elsewhere,
        }
    }

    /// A search is about to start, once it is known whom to ask.
    pub fn search_opened(&mut self, whose: SearchFor) {
        let left_out = self.left_out;
        let search = self.search_mut(whose);
        search.remember_miss(left_out);
        search.preparing = true;
    }

    /// Opens the search of the page once more, unless one still runs. Gives what it is for.
    pub fn search_again(&mut self, record: &SentRecord) -> Option<SearchFor> {
        let whose = self.searches_for(record);
        let is_free = !self.search_mut(whose).is_running();
        is_free.then(|| {
            self.search_opened(whose);
            whose
        })
    }

    /// The same for one service.
    pub fn ask_again(&mut self, record: &SentRecord, backend: &str) -> Option<SearchFor> {
        let whose = self.asked_last(record);
        let is_free = !self.search_mut(whose).is_asking(backend);
        is_free.then(|| {
            self.search_started(whose, [backend]);
            whose
        })
    }

    /// The listener searches for the same once more.
    pub fn search_anew(&mut self) {
        self.put_away();
        self.search_opened(SearchFor::Page);
    }

    /// Forgets everything but the songs it asked for.
    pub fn put_away(&mut self) {
        *self = Self {
            asked: std::mem::take(&mut self.asked),
            folder_missing: self.folder_missing,
            ..Self::default()
        };
    }

    /// `backends` are asked now, for the first time or again.
    pub fn search_started<'a>(
        &mut self,
        whose: SearchFor,
        backends: impl IntoIterator<Item = &'a str>,
    ) {
        let left_out = self.left_out;
        let search = self.search_mut(whose);
        search.remember_miss(left_out);
        (search.asked, search.preparing) = (true, false);
        for backend in backends {
            search.set_state(backend, SearchState::Running);
        }
    }

    /// What `backend` found so far.
    pub fn search_found(
        &mut self,
        record: &SentRecord,
        whose: SearchFor,
        backend: &str,
        search_id: &str,
        groups: Vec<DownloadableGroup>,
        done: bool,
    ) {
        let search = self.search_mut(whose);
        for group in groups {
            search.add(search_id, backend.to_string(), group);
        }
        if done {
            search.set_state(backend, SearchState::Done);
        }
        self.place_sources(record);
        self.choose_first_other_source(record);
    }

    pub fn search_failed(&mut self, whose: SearchFor, backend: &str) {
        self.search_mut(whose)
            .set_state(backend, SearchState::Failed);
    }

    /// `backend` ran out of time. It counts as an answer when it found something.
    pub fn search_timed_out(&mut self, whose: SearchFor, backend: &str) {
        let search = self.search_mut(whose);
        let mut found = search.found.iter();
        let state = match found.any(|found| facts::backend_id(&found.group) == backend) {
            true => SearchState::Done,
            false => SearchState::TimedOut,
        };
        search.set_state(backend, state);
    }

    /// What to search for when no source found so far has all of the missing songs. `searched` is
    /// what the page was opened for.
    pub fn other_source_query(
        &self,
        record: &SentRecord,
        searched: &DownloadQuery,
    ) -> Option<DownloadQuery> {
        let nowhere = self.songs_found_nowhere(record);
        let wanted = match nowhere.is_empty() {
            true => self.songs_of(record, self.other(record)?).collect(),
            false => nowhere,
        };
        let missing: Vec<&DownloadableItem> = (wanted.iter())
            .map(|&song| &self.asked[song].first(record).item)
            .collect();
        if searched.is_direct() {
            let (artist, title) = names(missing.first()?);
            let text = format!("{artist} {}", bare_title(&title));
            return Some(DownloadQuery::direct(text.trim(), DirectSearchScope::Files));
        }
        let track = |item: &&DownloadableItem| {
            let title = canonical_title_key(&names(item).1);
            let known =
                (searched.tracks.iter()).find(|track| canonical_title_key(&track.title) == title);
            known.cloned().unwrap_or_else(|| Track {
                id: String::new(),
                title: item.title.clone(),
                artist: item.artist.clone(),
                album_id: None,
                album_title: Some(item.album.clone()).filter(|album| !album.is_empty()),
                release_date: None,
                duration: item
                    .duration
                    .map(|secs| format!("{}:{:02}", secs / 60, secs % 60)),
                mbid: None,
                release_mbid: None,
                disc: None,
                key: None,
                position: None,
            })
        };
        Some(DownloadQuery::new(missing.iter().map(track).collect()))
    }

    // Choosing

    /// Opens or closes a source.
    pub fn toggle_card(&mut self, record: &SentRecord, card: &str) {
        self.touch(record);
        let is_other = self.other(record).is_some();
        let open = match self.other.as_mut().filter(|_| is_other) {
            Some(other) => &mut other.open,
            None => &mut self.open,
        };
        if !open.remove(card) {
            open.insert(card.to_string());
        }
    }

    pub fn toggle_song(&mut self, record: &SentRecord, song: &str) {
        if self.is_sending(record) {
            return;
        }
        self.touch(record);
        if self.other(record).is_some() {
            let missing = self.missing_song_of(record, song);
            if let (Some(missing), Some(other)) = (missing, &mut self.other) {
                if (other.ticked.get(&missing)).is_some_and(|ticked| ticked == song) {
                    other.ticked.remove(&missing);
                } else {
                    other.ticked.insert(missing, song.to_string());
                }
            }
        } else if !self.ticked.remove(song) {
            self.tick(record, song);
        }
    }

    /// Ticks a song, in one source only: ticking it in another one moves the tick.
    fn tick(&mut self, record: &SentRecord, song: &str) {
        let Some(identity) = (self.file(record, song))
            .filter(|file| self.has_box(record, file))
            .map(|file| file.identity.clone())
        else {
            return;
        };
        let is_same = |key: &&String| {
            (self.file(record, key)).is_none_or(|file| file.identity.is_surely(&identity))
        };
        let same: Vec<String> = self.ticked.iter().filter(is_same).cloned().collect();
        for key in same {
            self.ticked.remove(&key);
        }
        self.ticked.insert(song.to_string());
    }

    /// The ticked files that still have a box. Any of the others may have been sent from another
    /// page since.
    fn ticks<'a>(&'a self, record: &'a SentRecord) -> impl Iterator<Item = File<'a>> {
        (self.ticked.iter())
            .filter_map(|key| self.file(record, key))
            .filter(|file| self.has_box(record, file))
    }

    /// Ticks every song of a source that can still be ticked, or none when all of them are.
    pub fn toggle_all(&mut self, record: &SentRecord, card: &str) {
        if self.is_sending(record) {
            return;
        }
        let Some(card) = (self.cards(record).into_iter()).find(|shown| shown.key == card) else {
            return;
        };
        self.touch(record);
        let boxes = card.songs.iter().filter_map(|song| match song.state {
            SongState::Box { ticked } => Some((song.key.as_str(), ticked)),
            _ => None,
        });
        if card.all == AllTicked::All {
            for (song, _) in boxes.filter(|(_, ticked)| *ticked) {
                self.toggle_song(record, song);
            }
            return;
        }
        // The better file first, as a folder can have a song in two formats.
        let mut open: Vec<&str> = boxes
            .filter_map(|(song, ticked)| (!ticked).then_some(song))
            .collect();
        let quality =
            |song: &str| (self.file(record, song)).map_or(0.0, |file| file.item.quality_score);
        open.sort_by(|a, b| quality(b).total_cmp(&quality(a)));
        for song in open {
            if !self.is_ticked_beside(record, song) {
                self.toggle_song(record, song);
            }
        }
    }

    /// Whether another file of the same source is ticked for the same song.
    fn is_ticked_beside(&self, record: &SentRecord, song: &str) -> bool {
        let is_page = self.other(record).is_none();
        let Some(wanted) = self.file(record, song).filter(|_| is_page) else {
            return false;
        };
        (wanted.found.files()).any(|file| {
            self.ticked.contains(&song_key(file.item)) && file.identity.is_surely(wanted.identity)
        })
    }

    pub fn set_sort(&mut self, record: &SentRecord, sort: SourceSort) {
        self.sort = sort;
        self.placed.clear();
        self.place_sources(record);
    }

    /// Shows the sources of one service, or of every one.
    pub fn set_service(&mut self, record: &SentRecord, service: Option<String>) {
        self.service = service;
        if self.touched {
            let cards = self.cards(record);
            if let Some(first) = cards
                .first()
                .filter(|_| cards.iter().all(|card| !card.open))
            {
                self.open.insert(first.key.clone());
            }
        }
    }

    /// From here on only the listener opens and closes sources.
    fn touch(&mut self, record: &SentRecord) {
        let open = || -> HashSet<String> {
            (self.cards(record).iter().filter(|card| card.open))
                .map(|card| card.key.clone())
                .collect()
        };
        match self.other(record).map(|other| other.touched) {
            Some(false) => {
                let open = open();
                if let Some(other) = &mut self.other {
                    (other.open, other.touched) = (open, true);
                }
            }
            None if !self.touched => (self.open, self.touched) = (open(), true),
            _ => return,
        }
        self.place_sources(record);
    }

    /// Whoever ticks and reads must not have the page move under them, so every source keeps the
    /// place it has now, and those found later come below.
    fn place_sources(&mut self, record: &SentRecord) {
        if self.touched {
            self.placed = self.page_order().iter().map(|found| found.key()).collect();
        }
        let placed = (self.other(record).filter(|other| other.touched)).map(|other| {
            self.other_cards(record, other)
                .into_iter()
                .map(|card| card.key)
        });
        let placed = placed.map(Iterator::collect);
        if let (Some(other), Some(placed)) = (&mut self.other, placed) {
            other.placed = placed;
        }
    }

    // Sending

    pub fn is_sending(&self, record: &SentRecord) -> bool {
        self.asked.iter().any(|song| song.pending(record).is_some())
    }

    /// Whether a source is waited for.
    pub fn counts_down(&self, record: &SentRecord, now_ms: i64) -> bool {
        (self.asked.iter()).any(|song| song.wait(record, now_ms).is_some())
    }

    /// The number of the last answer to a try of this page, for a song that is not told as queued.
    pub fn heard_last(&self, record: &SentRecord) -> u64 {
        let open = self.asked.iter().filter(|song| !song.settled);
        let answers = open
            .flat_map(|song| &song.tries)
            .map(|&id| record.at(id).answered_nth);
        answers.max().unwrap_or_default()
    }

    /// Sends the ticked songs. `listed` are the transfers known so far.
    pub fn send_ticked<'a>(
        &mut self,
        record: &mut SentRecord,
        now_ms: i64,
        listed: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<SendRequest> {
        if self.is_sending(record) || self.folder_missing {
            return Vec::new();
        }
        let listed = compared(record, listed, now_ms);
        self.touch(record);
        let mut tries: Vec<TryId> = Vec::new();
        if let Some(other) = self.other(record) {
            let ticks: Vec<(usize, File)> = self.ticks_elsewhere(record, other).collect();
            let sent: Vec<(usize, TryId)> = (ticks.into_iter())
                .map(|(song, file)| (song, record.starts(file, &listed)))
                .collect();
            for (song, id) in sent {
                self.asked[song].tries.push(id);
                tries.push(id);
            }
            if let Some(other) = &mut self.other {
                other.sent.clone_from(&tries);
            }
        } else {
            let ticked: HashSet<String> =
                self.ticks(record).map(|file| song_key(file.item)).collect();
            let mut taken: Vec<usize> = Vec::new();
            for found in self.in_order(&self.page.found, SourceSort::BestMatch) {
                for file in found.files() {
                    let key = song_key(file.item);
                    let is_new = |&id: &TryId| record.at(id).key != key;
                    if !ticked.contains(&key) || !tries.iter().all(is_new) {
                        continue;
                    }
                    let song = self.missing_song(record, file.identity, &taken);
                    taken.push(song.unwrap_or(usize::MAX));
                    tries.push(record.starts(file, &listed));
                }
            }
            for (&id, song) in tries.iter().zip(taken) {
                match self.asked.get_mut(song) {
                    Some(asked) => asked.tries.push(id),
                    None => self.asked.push(AskedSong {
                        tries: vec![id],
                        settled: false,
                    }),
                }
            }
            self.ticked.clear();
        }
        requests(record, &tries)
    }

    /// The missing song that `song` takes the place of, but none of `taken`.
    fn missing_song(&self, record: &SentRecord, song: &Identity, taken: &[usize]) -> Option<usize> {
        let missing = || {
            (self.asked.iter().enumerate())
                .filter(|(at, asked)| asked.is_missing(record) && !taken.contains(at))
        };
        let is_surely = |asked: &AskedSong| {
            (asked.tries.iter()).any(|&id| record.at(id).identity.is_surely(song))
        };
        (missing().find(|(_, asked)| is_surely(asked)))
            .or_else(|| missing().find(|(_, asked)| song.replaces(&asked.first(record).identity)))
            .map(|(at, _)| at)
    }

    /// Sends the songs again that their source takes now.
    pub fn retry<'a>(
        &mut self,
        record: &mut SentRecord,
        now_ms: i64,
        listed: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<SendRequest> {
        if self.is_sending(record) {
            return Vec::new();
        }
        let listed = compared(record, listed, now_ms);
        let mut tries = Vec::new();
        for asked in &mut self.asked {
            let helps = |refusal: Refusal| refusal.help == Help::Retry;
            let is_ready =
                asked.refusal(record).is_some_and(helps) && asked.wait(record, now_ms).is_none();
            if let Some((last, _)) = asked.counts(record).filter(|_| is_ready) {
                let id = record.starts_again(last, &listed);
                asked.tries.push(id);
                tries.push(id);
            }
        }
        requests(record, &tries)
    }

    /// Something, once, when no song is left to do something about and this page was the last to
    /// hear of one.
    pub fn take_all_queued(&mut self, record: &SentRecord) -> Option<AllQueued> {
        let open: Vec<(&AskedSong, (TryId, &Try))> = (self.asked.iter())
            .filter(|song| !song.settled)
            .filter_map(|song| Some((song, song.counts(record)?)))
            .collect();
        let is_queued = |song: &AskedSong| song.settled || song.is_accepted(record);
        if self.is_sending(record)
            || self.other(record).is_some()
            || self.ticks(record).next().is_some()
            || !self.asked.iter().all(is_queued)
        {
            return None;
        }
        let (last, (last_try, _)) =
            (open.iter()).max_by_key(|(_, (_, tried))| tried.answered_nth)?;
        let is_told_here = last.tries.contains(last_try);
        let queued: Vec<&DownloadableItem> = (open.iter())
            .filter(|(_, (_, tried))| tried.answer == Some(SongAnswer::Queued))
            .map(|(_, (_, tried))| &tried.item)
            .collect();
        let album = queued.first().map(|first| first.album.trim());
        let same_album =
            |name: &&str| (queued.iter()).all(|item| item.album.trim().eq_ignore_ascii_case(name));
        let done = AllQueued {
            queued: queued.len(),
            already_running: open.len() - queued.len(),
            album: album
                .filter(|name| !name.is_empty())
                .filter(same_album)
                .map(str::to_string),
            services: names_of(queued.iter().map(|item| item.backend.as_str())),
        };
        for song in &mut self.asked {
            song.settled = true;
        }
        is_told_here.then_some(done)
    }

    // Another source

    /// Looks for another source of the songs that need one. Says whether to search for it, because
    /// none of those found so far has one of them.
    pub fn choose_other_source(&mut self, record: &SentRecord) -> bool {
        let needs_one = |song: &AskedSong| {
            (song.refusal(record)).is_some_and(|refusal| refusal.help == Help::OtherSource)
        };
        let songs: Vec<usize> = (0..self.asked.len())
            .filter(|&at| needs_one(&self.asked[at]))
            .collect();
        if songs.is_empty() || self.is_sending(record) {
            return false;
        }
        self.other = Some(OtherSource {
            songs,
            ticked: HashMap::new(),
            sent: Vec::new(),
            open: HashSet::new(),
            touched: false,
            placed: Vec::new(),
        });
        self.choose_first_other_source(record);
        !self.songs_found_nowhere(record).is_empty() && !self.elsewhere.is_running()
    }

    /// The choice, while it is not over: some of its songs are still missing, and no answer came.
    fn other(&self, record: &SentRecord) -> Option<&OtherSource> {
        let has_answer = |&id: &TryId| record.at(id).answer.is_some();
        let is_answered =
            |other: &OtherSource| !other.sent.is_empty() && other.sent.iter().all(has_answer);
        (self.other.as_ref())
            .filter(|other| !is_answered(other) && self.songs_of(record, other).next().is_some())
    }

    /// Those of its songs that are still missing.
    fn songs_of<'a>(
        &'a self,
        record: &'a SentRecord,
        other: &'a OtherSource,
    ) -> impl Iterator<Item = usize> + 'a {
        let is_missing = |&song: &usize| self.asked[song].is_missing(record);
        other.songs.iter().copied().filter(is_missing)
    }

    /// The missing songs that no other source found so far has.
    fn songs_found_nowhere(&self, record: &SentRecord) -> Vec<usize> {
        let has = |song: usize| {
            (self.sources(record))
                .flat_map(|found| self.files_elsewhere(record, found))
                .any(|(found, _)| found == song)
        };
        let other = self.other(record).into_iter();
        (other.flat_map(|other| self.songs_of(record, other)))
            .filter(|&song| !has(song))
            .collect()
    }

    /// The songs were chosen already, so the first source is ticked until the listener chooses.
    fn choose_first_other_source(&mut self, record: &SentRecord) {
        if self.other(record).is_none_or(|other| other.touched) {
            return;
        }
        let first: Vec<String> = (self.cards(record).first())
            .map(|card| card.songs.iter().map(|song| song.key.clone()).collect())
            .unwrap_or_default();
        let ticked: HashMap<usize, String> = first
            .into_iter()
            .filter_map(|song| Some((self.missing_song_of(record, &song)?, song)))
            .collect();
        if let Some(other) = &mut self.other {
            other.ticked = ticked;
        }
    }

    /// Back to the result, also while a song is sent. Gives the song to go back to.
    pub fn leave_other_source(&mut self, record: &SentRecord) -> Option<String> {
        let first = *self.other.take()?.songs.first()?;
        Some(self.asked[first].first(record).key.clone())
    }

    /// The files another source has for the missing songs, one for each song.
    fn files_elsewhere<'a, 'r>(
        &'a self,
        record: &'r SentRecord,
        found: &'a Found,
    ) -> impl Iterator<Item = (usize, File<'a>)> + 'r
    where
        'a: 'r,
    {
        let is_known = !record.expired.contains(&found.search_id);
        let other = self.other(record).filter(|_| is_known);
        (other.into_iter())
            .flat_map(|other| self.songs_of(record, other))
            .filter_map(move |song| {
                let first = &self.asked[song].first(record).identity;
                // The one on its way stays on the page until it is answered. What was asked for under
                // a search the server forgot was never asked of its source.
                let tried = self.asked[song].all_tries(record);
                let was_tried = |file: &File| {
                    (tried.iter().map(|(_, known)| known)).any(|known| {
                        known.answer.is_some()
                            && !record.expired.contains(&known.search_id)
                            && known.item.backend == file.item.backend
                            && known.item.source == file.item.source
                    })
                };
                (found.files())
                    .filter(|file| file.identity.replaces(first))
                    .filter(|file| !was_tried(file) && self.has_box(record, file))
                    .max_by(|a, b| {
                        let is_sure = |file: &File| file.identity.is_surely(first);
                        (is_sure(a).cmp(&is_sure(b)))
                            .then(a.item.quality_score.total_cmp(&b.item.quality_score))
                    })
                    .map(|file| (song, file))
            })
    }

    /// The file ticked for each of its songs, while it still has a box.
    fn ticks_elsewhere<'a, 'r>(
        &'a self,
        record: &'r SentRecord,
        other: &'a OtherSource,
    ) -> impl Iterator<Item = (usize, File<'a>)> + 'r
    where
        'a: 'r,
    {
        self.songs_of(record, other).filter_map(move |song| {
            let key = other.ticked.get(&song)?;
            (self.sources(record))
                .flat_map(|found| self.files_elsewhere(record, found))
                .find(|(of, file)| *of == song && song_key(file.item) == *key)
        })
    }

    fn missing_song_of(&self, record: &SentRecord, key: &str) -> Option<usize> {
        self.sources(record).find_map(|found| {
            (self.files_elsewhere(record, found))
                .find(|(_, file)| song_key(file.item) == key)
                .map(|(song, _)| song)
        })
    }

    // Looking things up

    /// Those the server still knows come first, as the same file may be in both.
    fn sources<'a, 'r>(&'a self, record: &'r SentRecord) -> impl Iterator<Item = &'a Found> + 'r
    where
        'a: 'r,
    {
        let all = || self.page.found.iter().chain(&self.elsewhere.found);
        let is_expired = |found: &&Found| record.expired.contains(&found.search_id);
        (all().filter(move |found| !is_expired(found))).chain(all().filter(is_expired))
    }

    fn file<'a>(&'a self, record: &SentRecord, key: &str) -> Option<File<'a>> {
        self.sources(record)
            .find_map(|found| found.files().find(|file| song_key(file.item) == key))
    }

    fn started(&self, id: TryId) -> bool {
        self.asked.iter().any(|song| song.tries.contains(&id))
    }

    /// Where the song of a file stands. When it will not come it has its box again, but for the
    /// files this page tried: those say why, until the song fails after the listener was told that
    /// it is queued.
    fn state_of(&self, record: &SentRecord, file: &File) -> SongState {
        let key = song_key(file.item);
        // What this page sent for the song is known from every page by the files it sent.
        let own = (self.asked.iter().flat_map(|song| &song.tries))
            .map(|&id| record.at(id).named())
            .filter(|(sent, identity)| *sent == key || identity.is_surely(file.identity));
        let files: Vec<Named> = own.chain([(&*key, file.identity)]).collect();
        let mut tries = record.tries_of(&files);
        // What this page sends stays as it was until the answer is there.
        let is_mine = |id: TryId, tried: &Try| tried.answer.is_none() && self.started(id);
        let is_sent_here =
            (tries.iter()).any(|(id, tried)| is_mine(*id, tried) && tried.key == key);
        tries.retain(|(id, tried)| !is_mine(*id, tried));
        match decisive(&tries).map(|(_, tried)| tried.answer) {
            Some(None) => return SongState::Sending,
            Some(Some(answer)) if answer.is_spoken_for() => return SongState::Answered(answer),
            None if record.is_asked_for_elsewhere(file.identity) => {
                return SongState::Answered(SongAnswer::AlreadyRunning)
            }
            _ => {}
        }
        let is_open = |song: &&AskedSong| {
            !song.settled || song.answer(record).is_some_and(SongAnswer::is_spoken_for)
        };
        let is_sent_anew = |tried: &Try| {
            tried.search_id != file.found.search_id && record.expired.contains(&tried.search_id)
        };
        let is_tried_here = (self.asked.iter().filter(is_open))
            .flat_map(|song| song.tries.iter().map(|&id| record.at(id)))
            .any(|tried| tried.key == key && !is_sent_anew(tried));
        let said_last = (tries.iter().find(|(_, tried)| tried.key == key))
            .and_then(|(_, tried)| tried.answer)
            .filter(|_| is_tried_here);
        match said_last {
            Some(answer) => SongState::Answered(answer),
            None => SongState::Box {
                ticked: is_sent_here || self.ticked.contains(&key),
            },
        }
    }

    fn has_box(&self, record: &SentRecord, file: &File) -> bool {
        matches!(self.state_of(record, file), SongState::Box { .. })
    }

    fn in_order<'a>(&self, found: &'a [Found], sort: SourceSort) -> Vec<&'a Found> {
        let mut found: Vec<&Found> = found.iter().collect();
        found.sort_by(|a, b| facts::compare(&a.group, &b.group, sort));
        found
    }

    /// The sources of the page, whether they are shown or not.
    fn page_order(&self) -> Vec<&Found> {
        let mut found = self.in_order(&self.page.found, self.sort);
        found.sort_by_cached_key(|found| place_in(&self.placed, &found.key()));
        found
    }

    // The page

    /// What a new search is for.
    pub fn searches_for(&self, record: &SentRecord) -> SearchFor {
        match self.other(record) {
            Some(_) => SearchFor::OtherSource,
            None => SearchFor::Page,
        }
    }

    /// Whose search the services are named of that did not answer.
    pub fn asked_last(&self, record: &SentRecord) -> SearchFor {
        match self.elsewhere.asked || self.elsewhere.preparing {
            true => self.searches_for(record),
            false => SearchFor::Page,
        }
    }

    pub fn view(&self, record: &SentRecord, now_ms: i64) -> PickView {
        let other = self.other(record);
        let search = match self.asked_last(record) {
            SearchFor::OtherSource => &self.elsewhere,
            SearchFor::Page => &self.page,
        };
        let cards = self.cards(record);
        let searching = search.is_running() || self.page.is_running();
        let is_empty = match other {
            Some(_) => cards.is_empty(),
            None => self.page.found.is_empty() && self.page.asked,
        };
        let no_answer = match searching {
            true => search.missed,
            false => search.no_answer(self.left_out),
        };
        let no_answer = no_answer.filter(|_| is_empty);
        PickView {
            other_source: other.map(|other| self.missing(record, other)),
            searching,
            nothing_found: is_empty && !searching && no_answer.is_none(),
            no_answer,
            left_out: self.left_out,
            sources: match other {
                Some(_) => cards.len(),
                None => self.page.found.len(),
            },
            asked: (search.services.iter())
                .map(|service| backends::name(&service.backend).to_string())
                .collect(),
            unavailable: (search.services.iter())
                .filter(|service| service.is_unanswered())
                .map(|service| service_of(&service.backend))
                .collect(),
            filters: self.filters(),
            sending: self.is_sending(record),
            has_open_songs: self.has_open_songs(),
            bar: self.bar(record, &cards, now_ms),
            cards,
        }
    }

    /// Such a page is kept when it is put away.
    pub fn has_open_songs(&self) -> bool {
        self.asked.iter().any(|song| !song.settled)
    }

    fn missing(&self, record: &SentRecord, other: &OtherSource) -> Missing {
        let songs: Vec<usize> = self.songs_of(record, other).collect();
        let is_other = |&at: &usize| !songs.contains(&at) && !self.asked[at].settled;
        let others = || (0..self.asked.len()).filter(is_other);
        let all_queued = others().all(|at| self.asked[at].is_accepted(record));
        Missing {
            title: match songs[..] {
                [song] => Some(self.asked[song].first(record).title()),
                _ => None,
            },
            songs: songs.len(),
            others_queued: if all_queued { others().count() } else { 0 },
        }
    }

    fn filters(&self) -> Filters {
        let count = |backend: &str| {
            (self.page.found.iter())
                .filter(|found| facts::backend_id(&found.group) == backend)
                .count()
        };
        Filters {
            sort: self.sort,
            service: self.service.clone(),
            services: (self.page.services.iter())
                .map(|service| (service_of(&service.backend), count(&service.backend)))
                .filter(|(_, sources)| *sources > 0)
                .collect(),
            active: usize::from(self.sort != SourceSort::default())
                + usize::from(self.service.is_some()),
        }
    }

    fn cards(&self, record: &SentRecord) -> Vec<PickCard> {
        match self.other(record) {
            Some(other) => self.other_cards(record, other),
            None => self.page_cards(record),
        }
    }

    fn page_cards(&self, record: &SentRecord) -> Vec<PickCard> {
        let best = (self
            .in_order(&self.page.found, SourceSort::BestMatch)
            .first())
        .filter(|_| self.page.found.len() > 1)
        .map(|found| found.key());
        let shown = self.page_order().into_iter().filter(|found| {
            (self.service.as_deref()).is_none_or(|only| facts::backend_id(&found.group) == only)
        });
        let mut cards: Vec<PickCard> = Vec::new();
        for found in shown {
            let songs =
                (found.files()).map(|file| pick_song(file.item, self.state_of(record, &file)));
            let mut card = card(found, songs.collect());
            if card.all == AllTicked::Some && self.is_all_ticked(record, &card) {
                card.all = AllTicked::All;
            }
            card.best = best.as_ref() == Some(&card.key);
            card.open = match self.touched {
                true => self.open.contains(&card.key),
                false => cards.is_empty(),
            };
            cards.push(card);
        }
        mark_lossy(&mut cards);
        cards
    }

    /// Whether every song is ticked, where a source has some of them in two formats.
    fn is_all_ticked(&self, record: &SentRecord, card: &PickCard) -> bool {
        (card.songs.iter())
            .filter(|song| song.state == SongState::Box { ticked: false })
            .all(|song| self.is_ticked_beside(record, &song.key))
    }

    fn other_cards(&self, record: &SentRecord, other: &OtherSource) -> Vec<PickCard> {
        let mut cards: Vec<PickCard> = Vec::new();
        for found in (self
            .in_order(&self.page.found, SourceSort::BestMatch)
            .into_iter())
        .chain(self.in_order(&self.elsewhere.found, SourceSort::BestMatch))
        {
            let songs: Vec<PickSong> = (self.files_elsewhere(record, found))
                .map(|(song, file)| {
                    let ticked = other.ticked.get(&song) == Some(&song_key(file.item));
                    pick_song(file.item, SongState::Box { ticked })
                })
                .collect();
            let card = card(found, songs);
            if !card.songs.is_empty() && !cards.iter().any(|known| known.key == card.key) {
                cards.push(card);
            }
        }
        cards.sort_by_cached_key(|card| {
            let place = place_in(&other.placed, &card.key);
            (place, std::cmp::Reverse(card.songs.len()))
        });
        for (at, card) in cards.iter_mut().enumerate() {
            card.expected = None;
            card.bytes = card.songs.iter().filter_map(|song| song.bytes).sum();
            card.open = match other.touched {
                true => other.open.contains(&card.key),
                false => at == 0,
            };
        }
        mark_lossy(&mut cards);
        cards
    }

    fn bar(&self, record: &SentRecord, cards: &[PickCard], now_ms: i64) -> PickBar {
        let other = self.other(record);
        let ticked: HashSet<String> = match other {
            Some(other) => (self.ticks_elsewhere(record, other))
                .map(|(_, file)| song_key(file.item))
                .collect(),
            None => {
                // Files sent for the first time stay ticked until the answer is there.
                let on_the_way = self.asked.iter().filter_map(|song| {
                    let key = &song.pending(record)?.key;
                    let is_sent_again =
                        (song.counts(record)).is_some_and(|(_, last)| last.key == *key);
                    (!is_sent_again).then(|| key.clone())
                });
                let ticks = self.ticks(record).map(|file| song_key(file.item));
                ticks.chain(on_the_way).collect()
            }
        };
        if ticked.is_empty() && other.is_none() {
            if let Some(result) = self.result(record, now_ms) {
                return PickBar::Result(result);
            }
        }
        let backends = (self.sources(record))
            .filter(|found| (found.group.items.iter()).any(|item| ticked.contains(&song_key(item))))
            .map(|found| facts::backend_id(&found.group));
        let services = names_of(backends);
        let in_sight = (cards.iter().flat_map(|card| &card.songs))
            .filter(|song| ticked.contains(&song.key))
            .count();
        PickBar::Choose {
            songs: ticked.len(),
            name_services: services.len() > 1 || in_sight < ticked.len(),
            services,
            folder_missing: self.folder_missing,
        }
    }

    fn result(&self, record: &SentRecord, now_ms: i64) -> Option<PickResult> {
        let songs: Vec<Answered> = (self.asked.iter().filter(|song| !song.settled))
            .filter_map(|song| {
                Some(Answered {
                    title: song.first(record).title(),
                    answer: song.answer(record)?,
                    wait: song.wait(record, now_ms),
                })
            })
            .collect();
        result_of(&songs)
    }
}

impl Searched {
    fn is_unanswered(&self) -> bool {
        matches!(self.state, SearchState::Failed | SearchState::TimedOut)
    }
}

/// Takes over what the transfers say, and gives their ids.
fn compared<'a>(
    record: &mut SentRecord,
    listed: impl IntoIterator<Item = &'a DownloadProgress>,
    now_ms: i64,
) -> Arc<HashSet<String>> {
    let listed: Vec<&DownloadProgress> = listed.into_iter().collect();
    record.compare_with_transfers(listed.iter().copied(), now_ms);
    Arc::new(listed.iter().map(|row| row.id.clone()).collect())
}

fn requests(record: &SentRecord, tries: &[TryId]) -> Vec<SendRequest> {
    let mut requests: Vec<SendRequest> = Vec::new();
    for &id in tries {
        let tried = record.at(id);
        let same = |request: &&mut SendRequest| {
            request.search_id == tried.search_id && request.items[0].backend == tried.item.backend
        };
        match requests.iter_mut().find(same) {
            Some(request) => {
                request.items.push(tried.item.clone());
                request.tries.push(id);
            }
            None => requests.push(SendRequest {
                search_id: tried.search_id.clone(),
                items: vec![tried.item.clone()],
                tries: vec![id],
            }),
        }
    }
    requests
}

impl Search {
    /// Why nobody can say whether there is something, once the search is over.
    fn no_answer(&self, left_out: Option<LeftOut>) -> Option<NoAnswer> {
        if self.is_running() || !self.asked {
            return None;
        }
        if self.services.is_empty() {
            return left_out.map(|left_out| match left_out {
                LeftOut::NoneOn => NoAnswer::NoneOn,
                LeftOut::Lossy | LeftOut::NoDirectSearch => NoAnswer::NoneFits,
            });
        }
        let is_late = |service: &Searched| service.state == SearchState::TimedOut;
        match self.services.iter().all(Searched::is_unanswered) {
            true if self.services.iter().all(is_late) => Some(NoAnswer::TimedOut),
            true => Some(NoAnswer::Failed),
            false => None,
        }
    }

    fn remember_miss(&mut self, left_out: Option<LeftOut>) {
        if !self.is_running() {
            self.missed = self.no_answer(left_out);
        }
    }

    fn is_running(&self) -> bool {
        let running = |service: &Searched| service.state == SearchState::Running;
        self.preparing || self.services.iter().any(running)
    }

    fn is_asking(&self, backend: &str) -> bool {
        let asks = |service: &Searched| {
            service.backend == backend && service.state == SearchState::Running
        };
        self.preparing || self.services.iter().any(asks)
    }

    fn set_state(&mut self, backend: &str, state: SearchState) {
        match (self.services.iter_mut()).find(|service| service.backend == backend) {
            Some(service) => service.state = state,
            None => self.services.push(Searched {
                backend: backend.to_string(),
                state,
            }),
        }
    }

    fn add(&mut self, search_id: &str, backend: String, mut group: DownloadableGroup) {
        for item in &mut group.items {
            if item.backend.is_empty() {
                item.backend.clone_from(&backend);
            }
        }
        if group.items.is_empty() {
            return;
        }
        let found = Found {
            search_id: search_id.to_string(),
            identities: group.items.iter().map(Identity::of).collect(),
            group,
        };
        match (self.found.iter_mut()).find(|known| known.key() == found.key()) {
            Some(known) => *known = found,
            None => self.found.push(found),
        }
    }
}

impl Found {
    fn key(&self) -> String {
        let backend = facts::backend_id(&self.group);
        format!("{backend}::{}::{}", self.group.source, self.group.group_id)
    }

    fn files(&self) -> impl Iterator<Item = File<'_>> + Clone {
        (self.group.items.iter().zip(&self.identities)).map(|(item, identity)| File {
            found: self,
            item,
            identity,
        })
    }
}

impl Try {
    fn title(&self) -> String {
        names(&self.item).1
    }
}

/// Those that have no place yet come after all others.
fn place_in(placed: &[String], card: &str) -> usize {
    (placed.iter().position(|known| known == card)).unwrap_or(placed.len())
}

/// Whether two files offered for one request are the same song.
pub fn is_same_song(one: &DownloadableItem, other: &DownloadableItem) -> bool {
    song_key(one) == song_key(other) || Identity::of(one).is_surely(&Identity::of(other))
}

/// What one file is known by on the whole page.
pub fn song_key(item: &DownloadableItem) -> String {
    format!("{}::{}::{}", item.backend, item.id, item.source)
}

/// The failure of a request the server answered with an error: the one it sent, else a general one
/// for an answer that says the request itself was refused. None when it may have been carried out.
pub fn request_failure(status: u16, details: Option<&serde_json::Value>) -> Option<Failure> {
    let sent = details.and_then(|details| serde::Deserialize::deserialize(details).ok());
    sent.or_else(|| {
        let code = match status {
            429 => FailureCode::RateLimited,
            400..=499 => FailureCode::EnqueueFailed,
            _ => return None,
        };
        Some(Failure::new(
            code,
            Stage::Enqueue,
            RetryAdvice::SameSourceLater,
            String::new(),
        ))
    })
}

/// The service a source is on, and the quality of its songs.
pub fn source_about(group: &DownloadableGroup) -> String {
    let service = backends::name(facts::backend_id(group));
    format!("{service} · {}", facts::quality(group))
}

fn service_of(backend: &str) -> Service {
    Service {
        id: backend.to_string(),
        name: backends::name(backend).to_string(),
    }
}

/// The names of the backends, each once.
fn names_of<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for id in ids {
        let name = backends::name(id).to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The artist and the title, from the file's name when the search gave no title.
fn names(item: &DownloadableItem) -> (String, String) {
    if !item.title.trim().is_empty() {
        return (item.artist.clone(), item.title.clone());
    }
    let text = String::new;
    let mut row = DownloadProgress::queued(text(), text(), item.id.clone(), 0);
    row.backend = Some(item.backend.clone());
    song_name(&row, true)
}

fn pick_song(item: &DownloadableItem, state: SongState) -> PickSong {
    PickSong {
        key: song_key(item),
        title: names(item).1,
        file: facts::file_name(item),
        seconds: item.duration.filter(|&seconds| seconds > 0),
        bytes: item.size.filter(|&bytes| bytes > 0),
        state,
    }
}

fn card(found: &Found, songs: Vec<PickSong>) -> PickCard {
    let group = &found.group;
    let backend = facts::backend_id(group);
    let ticked = |song: &PickSong| match song.state {
        SongState::Box { ticked } => Some(ticked),
        _ => None,
    };
    let boxes: Vec<bool> = songs.iter().filter_map(ticked).collect();
    let all = match boxes.iter().filter(|ticked| **ticked).count() {
        _ if boxes.is_empty() || songs.len() == 1 => AllTicked::NoBox,
        0 => AllTicked::None,
        n if n == boxes.len() => AllTicked::All,
        _ => AllTicked::Some,
    };
    PickCard {
        key: found.key(),
        title: group.title.clone(),
        artist: (group.artist.clone()).filter(|artist| !artist.trim().is_empty()),
        service: service_of(backend),
        credit: backends::meta(backend).and_then(|meta| meta.attribution),
        best: false,
        starts_lossy: false,
        quality: facts::quality(group),
        expected: group.expected_count.filter(|&songs| songs > 1),
        bytes: facts::total_bytes(group),
        speed: facts::upload_speed(group),
        owner: facts::owner(group),
        free_slot: facts::has_free_slot(group),
        queue: facts::queue_length(group).filter(|&songs| songs > 0),
        page: facts::page(group),
        open: false,
        all,
        songs,
    }
}

fn mark_lossy(cards: &mut [PickCard]) {
    let mut before: Option<String> = None;
    for card in cards {
        let lossy = backends::delivery(&card.service.id) == Delivery::LossyOnly;
        card.starts_lossy = lossy && before.as_ref() != Some(&card.service.id);
        before = lossy.then(|| card.service.id.clone());
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod test_support {
    use crate::download::{DownloadableGroup, DownloadableItem, FileFacts};

    /// A song of `source` on Soulseek, titled "Song {id}" after the last part of its file name.
    pub(crate) fn song(source: &str, id: &str) -> DownloadableItem {
        let name = id.rsplit('/').next().unwrap_or(id);
        DownloadableItem {
            id: id.into(),
            backend: crate::slskd::BACKEND_ID.into(),
            source: source.into(),
            title: format!("Song {name}"),
            artist: "Static Harbor".into(),
            album: "Driftwood Codes".into(),
            size: Some(30_000_000),
            duration: Some(200),
            quality: "flac".into(),
            quality_score: 1.0,
            backend_data: None,
            match_score: 1.0,
            below_floor: false,
            facts: FileFacts {
                extension: Some("flac".into()),
                ..FileFacts::default()
            },
        }
    }

    pub(crate) fn source(score: f64, items: Vec<DownloadableItem>) -> DownloadableGroup {
        let first = &items[0];
        DownloadableGroup {
            source: first.source.clone(),
            group_id: "Driftwood Codes".into(),
            title: "Driftwood Codes".into(),
            artist: Some("Static Harbor".into()),
            item_count: items.len(),
            expected_count: None,
            total_size: 0,
            quality: first.quality.clone(),
            score,
            items,
        }
    }
}
