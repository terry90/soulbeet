//! The Download options page, worked out once for every client: the sources a search found, the
//! songs ticked in them, what became of each song that was sent, and what the bar says about it.

use std::collections::{HashMap, HashSet};

use crate::backends::{self, Delivery};
use crate::download::{
    DirectSearchScope, DownloadProgress, DownloadQuery, DownloadableGroup, DownloadableItem,
    QueuedDownload,
};
use crate::failure::{Failure, FailureCode, RetryAdvice, Stage};
use crate::metadata::Track;
use crate::search_norm::canonical_title_key;
use crate::transfers::song_name;

mod answer;
mod facts;
mod result;
mod services;
mod view;

pub use answer::{Doubt, Help, Refusal, RefusalReason, SongAnswer};
pub use facts::{named_quality, song_quality, SourceSort};
pub use result::{answer_for_song, Heading, HeadingKind, PickResult, Reason, ReasonKind};
pub use services::{services_to_ask, Asked, LeftOut};
pub use view::{
    AllTicked, Filters, Missing, PickBar, PickCard, PickSong, PickView, Service, SongState,
};

use answer::read_answers;
use result::{result_of, Answered};

/// How long Transfers may take to show a song the server gave no answer for.
const TRANSFERS_GRACE_MS: i64 = 10_000;

/// Two files of one song differ no more than this in length, as for the server's own choice of
/// another source.
const SAME_SONG_SECONDS: u32 = 30;

/// Without an answer, and Transfers does not have it either.
const LOST: SongAnswer = SongAnswer::Refused(Refusal {
    reason: RefusalReason::NotInTransfers,
    help: Help::Retry,
    retry_after_seconds: None,
});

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
    Failed,
}

/// A source, and the search it is asked for under.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    search_id: String,
    group: DownloadableGroup,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Search {
    /// It ran, or a search the server made was opened.
    asked: bool,
    /// Which services to ask is not known yet.
    preparing: bool,
    services: Vec<Searched>,
    found: Vec<Found>,
}

/// One song on its way from one source.
#[derive(Debug, Clone, PartialEq)]
struct Try {
    key: String,
    search_id: String,
    item: DownloadableItem,
    /// The last answer, which stays until the next one is there.
    answer: Option<SongAnswer>,
    answered_at_ms: i64,
}

/// A song that was sent, from its first source and from each one tried after it.
#[derive(Debug, Clone, PartialEq)]
struct Sent {
    /// Never none.
    tries: Vec<Try>,
    pending: bool,
    /// Told as queued before, so the bar no longer counts it.
    settled: bool,
}

impl Sent {
    fn last(&self) -> &Try {
        self.tries.last().expect("a sent song has a source")
    }

    fn title(&self) -> String {
        names(&self.tries[0].item).1
    }

    fn answer(&self) -> Option<SongAnswer> {
        self.last().answer
    }

    fn is_accepted(&self) -> bool {
        self.answer().is_some_and(SongAnswer::is_accepted)
    }

    /// Nobody can say what became of it, so Transfers may.
    fn may_be_listed(&self) -> bool {
        !self.pending
            && (self.answer()).is_some_and(|answer| {
                matches!(answer, SongAnswer::Unconfirmed(_)) || answer == LOST
            })
    }

    fn needs_other_source(&self) -> bool {
        matches!(self.answer(), Some(SongAnswer::Refused(refusal)) if refusal.help == Help::OtherSource)
    }

    fn wait(&self, now_ms: i64) -> Option<u32> {
        let Some(SongAnswer::Refused(refusal)) = self.answer() else {
            return None;
        };
        let until = self.last().answered_at_ms + i64::from(refusal.retry_after_seconds?) * 1000;
        u32::try_from((until - now_ms + 999) / 1000)
            .ok()
            .filter(|&seconds| seconds > 0)
    }
}

/// The choice of another source for some of the sent songs.
#[derive(Debug, Clone, PartialEq)]
struct OtherSource {
    /// Which of the sent songs.
    songs: Vec<usize>,
    /// The file ticked for each of them.
    ticked: HashMap<usize, String>,
    open: HashSet<String>,
    touched: bool,
}

/// Files to ask the server for in one request: it takes those of one search only.
#[derive(Debug, Clone, PartialEq)]
pub struct SendRequest {
    pub search_id: String,
    pub items: Vec<DownloadableItem>,
    songs: Vec<usize>,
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

/// The state behind the page. It outlives the page, so coming back shows what was left.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourcePick {
    page: Search,
    elsewhere: Search,
    open: HashSet<String>,
    /// The listener opened, closed or ticked something, so nothing opens by itself any more.
    touched: bool,
    ticked: HashSet<String>,
    sort: SourceSort,
    service: Option<String>,
    sent: Vec<Sent>,
    /// The transfers listed before the last send.
    listed_before: HashSet<String>,
    other: Option<OtherSource>,
    folder_missing: bool,
    left_out: Option<LeftOut>,
}

impl SourcePick {
    /// A page with what a search of the server already found.
    pub fn with_found(search_id: &str, groups: Vec<DownloadableGroup>) -> Self {
        let mut pick = Self::default();
        for group in groups {
            pick.page
                .add(search_id, facts::backend_id(&group).to_string(), group);
        }
        pick.page.services = pick.services_of(&pick.page.found);
        pick.page.asked = true;
        pick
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
        self.search_mut(whose).preparing = true;
    }

    /// `backends` are asked now, for the first time or again.
    pub fn search_started<'a>(
        &mut self,
        whose: SearchFor,
        backends: impl IntoIterator<Item = &'a str>,
    ) {
        let search = self.search_mut(whose);
        (search.asked, search.preparing) = (true, false);
        for backend in backends {
            search.set_state(backend, SearchState::Running);
        }
    }

    /// What `backend` found so far.
    pub fn search_found(
        &mut self,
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
        self.choose_first_other_source();
    }

    pub fn search_failed(&mut self, whose: SearchFor, backend: &str) {
        self.search_mut(whose)
            .set_state(backend, SearchState::Failed);
    }

    /// What to search for when no source found so far has the missing songs. `searched` is what
    /// the page was opened for.
    pub fn other_source_query(&self, searched: &DownloadQuery) -> Option<DownloadQuery> {
        let missing: Vec<&DownloadableItem> = (self.other.as_ref()?.songs.iter())
            .map(|&song| &self.sent[song].tries[0].item)
            .collect();
        let name = |item: &DownloadableItem| {
            let (artist, title) = names(item);
            format!("{artist} {title}").trim().to_string()
        };
        if searched.is_direct() {
            let first = missing.first()?;
            return Some(DownloadQuery::direct(name(first), DirectSearchScope::Files));
        }
        let track = |item: &&DownloadableItem| {
            let known = (searched.tracks.iter())
                .find(|track| canonical_title_key(&track.title) == title_key(item));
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
            })
        };
        Some(DownloadQuery::new(missing.iter().map(track).collect()))
    }

    // Choosing

    /// Opens or closes a source.
    pub fn toggle_card(&mut self, card: &str) {
        self.touch();
        let open = match &mut self.other {
            Some(other) => &mut other.open,
            None => &mut self.open,
        };
        if !open.remove(card) {
            open.insert(card.to_string());
        }
    }

    pub fn toggle_song(&mut self, song: &str) {
        if self.is_sending() {
            return;
        }
        self.touch();
        if self.other.is_some() {
            let Some(missing) = self.missing_song_of(song) else {
                return;
            };
            if let Some(other) = &mut self.other {
                if other
                    .ticked
                    .get(&missing)
                    .is_some_and(|ticked| ticked == song)
                {
                    other.ticked.remove(&missing);
                } else {
                    other.ticked.insert(missing, song.to_string());
                }
            }
        } else if self.try_of(song).is_none() && !self.ticked.remove(song) {
            self.ticked.insert(song.to_string());
        }
    }

    /// Ticks every song of a source that can still be ticked, or none when all of them are.
    pub fn toggle_all(&mut self, card: &str) {
        if self.is_sending() {
            return;
        }
        let boxes: Vec<(String, bool)> = (self.cards().iter())
            .find(|shown| shown.key == card)
            .into_iter()
            .flat_map(|shown| &shown.songs)
            .filter_map(|song| match song.state {
                SongState::Box { ticked } => Some((song.key.clone(), ticked)),
                SongState::Answered(_) => None,
            })
            .collect();
        let all = boxes.iter().all(|(_, ticked)| *ticked);
        for (song, ticked) in boxes {
            if ticked == all {
                self.toggle_song(&song);
            }
        }
    }

    pub fn set_sort(&mut self, sort: SourceSort) {
        self.sort = sort;
    }

    /// Shows the sources of one service, or of every one.
    pub fn set_service(&mut self, service: Option<String>) {
        self.service = service;
        if self.touched {
            let cards = self.cards();
            if let Some(first) = cards
                .first()
                .filter(|_| cards.iter().all(|card| !card.open))
            {
                self.open.insert(first.key.clone());
            }
        }
    }

    /// From here on only the listener opens and closes sources.
    fn touch(&mut self) {
        let open = || -> HashSet<String> {
            (self.cards().iter().filter(|card| card.open))
                .map(|card| card.key.clone())
                .collect()
        };
        match &self.other {
            Some(other) if !other.touched => {
                let open = open();
                if let Some(other) = &mut self.other {
                    (other.open, other.touched) = (open, true);
                }
            }
            None if !self.touched => (self.open, self.touched) = (open(), true),
            _ => {}
        }
    }

    // Sending

    pub fn is_sending(&self) -> bool {
        self.sent.iter().any(|song| song.pending)
    }

    /// Sends the ticked songs. `listed` are the transfers known so far.
    pub fn send_ticked<'a>(
        &mut self,
        listed: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<SendRequest> {
        if self.is_sending() || self.folder_missing {
            return Vec::new();
        }
        self.touch();
        let next = |found: &Found, item: &DownloadableItem| Try {
            key: song_key(item),
            search_id: found.search_id.clone(),
            item: item.clone(),
            answer: None,
            answered_at_ms: 0,
        };
        let mut sending = Vec::new();
        if let Some(other) = &self.other {
            let mut tries: Vec<(usize, Try)> = Vec::new();
            for (&song, key) in &other.ticked {
                if let Some((found, item)) = self.file(key) {
                    tries.push((song, next(found, item)));
                }
            }
            tries.sort_by_key(|(song, _)| *song);
            for (song, next) in tries {
                self.sent[song].tries.push(next);
                sending.push(song);
            }
        } else {
            let mut tries: Vec<Try> = Vec::new();
            for found in self.in_order(&self.page.found, SourceSort::BestMatch) {
                for item in &found.group.items {
                    let key = song_key(item);
                    if self.ticked.contains(&key) && !tries.iter().any(|known| known.key == key) {
                        tries.push(next(found, item));
                    }
                }
            }
            for next in tries {
                sending.push(self.sent.len());
                self.sent.push(Sent {
                    tries: vec![next],
                    pending: false,
                    settled: false,
                });
            }
            self.ticked.clear();
        }
        self.requests(sending, listed)
    }

    /// Sends the songs again that their source takes now.
    pub fn retry<'a>(
        &mut self,
        now_ms: i64,
        listed: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<SendRequest> {
        if self.is_sending() {
            return Vec::new();
        }
        let again = |song: &Sent| match song.answer() {
            Some(SongAnswer::Refused(refusal)) => {
                refusal.help == Help::Retry && song.wait(now_ms).is_none()
            }
            _ => false,
        };
        let songs = (0..self.sent.len()).filter(|&at| again(&self.sent[at]));
        self.requests(songs.collect(), listed)
    }

    fn requests<'a>(
        &mut self,
        songs: Vec<usize>,
        listed: impl IntoIterator<Item = &'a DownloadProgress>,
    ) -> Vec<SendRequest> {
        if songs.is_empty() {
            return Vec::new();
        }
        self.listed_before = listed.into_iter().map(|row| row.id.clone()).collect();
        let mut requests: Vec<SendRequest> = Vec::new();
        for song in songs {
            self.sent[song].pending = true;
            let sent = self.sent[song].last();
            let same = |request: &&mut SendRequest| {
                request.search_id == sent.search_id && request.items[0].backend == sent.item.backend
            };
            match requests.iter_mut().find(same) {
                Some(request) => {
                    request.items.push(sent.item.clone());
                    request.songs.push(song);
                }
                None => requests.push(SendRequest {
                    search_id: sent.search_id.clone(),
                    items: vec![sent.item.clone()],
                    songs: vec![song],
                }),
            }
        }
        requests
    }

    /// The server's answer to a request: a line for each song it says something of, its refusal
    /// of all of them, or nothing when the request ended without an answer.
    pub fn answered(
        &mut self,
        request: &SendRequest,
        answer: Result<Vec<QueuedDownload>, Option<Failure>>,
        now_ms: i64,
    ) {
        let answers = match answer {
            Ok(lines) => read_answers(&request.items, &lines),
            Err(Some(failure)) => {
                vec![SongAnswer::of_refusal(&failure); request.items.len()]
            }
            Err(None) => read_answers(&request.items, &[]),
        };
        for (&song, answer) in request.songs.iter().zip(answers) {
            let sent = &mut self.sent[song];
            sent.pending = false;
            if let Some(last) = sent.tries.last_mut() {
                (last.answer, last.answered_at_ms) = (Some(answer), now_ms);
            }
        }
        if !self.is_sending() {
            self.other = None;
        }
    }

    /// Something, once, when no song is left to do something about.
    pub fn take_all_queued(&mut self) -> Option<AllQueued> {
        let open = || self.sent.iter().filter(|song| !song.settled);
        if self.is_sending()
            || self.other.is_some()
            || !self.ticked.is_empty()
            || open().next().is_none()
            || !open().all(Sent::is_accepted)
        {
            return None;
        }
        let queued: Vec<&DownloadableItem> = open()
            .filter(|song| song.answer() == Some(SongAnswer::Queued))
            .map(|song| &song.last().item)
            .collect();
        let album = queued.first().map(|first| first.album.trim());
        let same_album =
            |name: &&str| (queued.iter()).all(|item| item.album.trim().eq_ignore_ascii_case(name));
        let done = AllQueued {
            queued: queued.len(),
            already_running: open().count() - queued.len(),
            album: album
                .filter(|name| !name.is_empty())
                .filter(same_album)
                .map(str::to_string),
            services: names_of(queued.iter().map(|item| item.backend.as_str())),
        };
        for song in &mut self.sent {
            song.settled = true;
        }
        Some(done)
    }

    /// Compares the songs nobody could answer for with the transfers. Those are `loaded` once the
    /// whole list is there. Says whether anything changed.
    pub fn compare_with_transfers<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a DownloadProgress>,
        loaded: bool,
        now_ms: i64,
    ) -> bool {
        let open: Vec<usize> = (0..self.sent.len())
            .filter(|&at| self.sent[at].may_be_listed())
            .collect();
        if open.is_empty() {
            return false;
        }
        let rows: Vec<&DownloadProgress> = rows.into_iter().collect();
        let mut changed = false;
        for song in open {
            let on_the_list = {
                let item = &self.sent[song].last().item;
                (rows.iter()).any(|row| self.is_transfer_of(row, item))
            };
            let sent = &mut self.sent[song];
            let Some(last) = sent.tries.last_mut() else {
                continue;
            };
            let next = if on_the_list {
                SongAnswer::Queued
            } else if last.answer == Some(SongAnswer::Unconfirmed(Doubt::NoAnswer))
                && loaded
                && now_ms - last.answered_at_ms >= TRANSFERS_GRACE_MS
            {
                LOST
            } else {
                continue;
            };
            changed |= last.answer != Some(next);
            last.answer = Some(next);
        }
        changed
    }

    fn is_transfer_of(&self, row: &DownloadProgress, item: &DownloadableItem) -> bool {
        let new = !self.listed_before.contains(&row.id);
        let same_file = row.item == item.id && row.source == item.source;
        // The server may have gone on to another source, whose file has another name.
        let same_title = || {
            let title = canonical_title_key(&song_name(row, true).1);
            !title.is_empty() && title == title_key(item)
        };
        (same_file && (new || row.in_flight())) || (new && same_title())
    }

    /// Whether the page still changes by itself: Transfers may tell what became of a song, or a
    /// source is waited for.
    pub fn waits(&self, now_ms: i64) -> bool {
        (self.sent.iter()).any(|song| song.may_be_listed() || song.wait(now_ms).is_some())
    }

    // Another source

    /// Looks for another source of the songs that need one. Says whether to search for it, because
    /// none of those found so far has any.
    pub fn choose_other_source(&mut self) -> bool {
        let songs: Vec<usize> = (0..self.sent.len())
            .filter(|&at| self.sent[at].needs_other_source())
            .collect();
        if songs.is_empty() || self.is_sending() {
            return false;
        }
        self.other = Some(OtherSource {
            songs,
            ticked: HashMap::new(),
            open: HashSet::new(),
            touched: false,
        });
        self.choose_first_other_source();
        self.cards().is_empty() && !self.elsewhere.is_running()
    }

    /// The songs were chosen already, so the first source is ticked until the listener chooses.
    fn choose_first_other_source(&mut self) {
        if self.other.as_ref().is_none_or(|other| other.touched) {
            return;
        }
        let first: Vec<String> = (self.cards().first())
            .map(|card| card.songs.iter().map(|song| song.key.clone()).collect())
            .unwrap_or_default();
        let ticked: HashMap<usize, String> = first
            .into_iter()
            .filter_map(|song| Some((self.missing_song_of(&song)?, song)))
            .collect();
        if let Some(other) = &mut self.other {
            other.ticked = ticked;
        }
    }

    /// Back to the result. Gives the song to go back to.
    pub fn leave_other_source(&mut self) -> Option<String> {
        if self.is_sending() {
            return None;
        }
        let first = *self.other.take()?.songs.first()?;
        Some(self.sent[first].tries[0].key.clone())
    }

    /// The files another source has for the missing songs, one for each song.
    fn files_elsewhere<'a>(
        &'a self,
        found: &'a Found,
    ) -> impl Iterator<Item = (usize, &'a DownloadableItem)> {
        let songs = self.other.as_ref().map_or(&[][..], |other| &other.songs);
        songs.iter().filter_map(move |&song| {
            let sent = &self.sent[song];
            // The one on its way stays on the page until it is answered.
            let answered = sent.tries.iter().filter(|known| known.answer.is_some());
            let tried = |item: &DownloadableItem| {
                (answered.clone()).any(|known| {
                    known.item.backend == item.backend && known.item.source == item.source
                })
            };
            let files = found.group.items.iter();
            files
                .filter(|item| !tried(item) && is_same_song(&sent.tries[0].item, item))
                .max_by(|a, b| a.quality_score.total_cmp(&b.quality_score))
                .map(|item| (song, item))
        })
    }

    fn missing_song_of(&self, key: &str) -> Option<usize> {
        self.sources().find_map(|found| {
            (self.files_elsewhere(found))
                .find(|(_, item)| song_key(item) == key)
                .map(|(song, _)| song)
        })
    }

    // Looking things up

    fn sources(&self) -> impl Iterator<Item = &Found> {
        self.page.found.iter().chain(&self.elsewhere.found)
    }

    fn file(&self, key: &str) -> Option<(&Found, &DownloadableItem)> {
        self.sources().find_map(|found| {
            let item = found
                .group
                .items
                .iter()
                .find(|item| song_key(item) == key)?;
            Some((found, item))
        })
    }

    fn try_of(&self, key: &str) -> Option<(&Sent, &Try)> {
        self.sent.iter().find_map(|sent| {
            let tried = sent.tries.iter().find(|tried| tried.key == key)?;
            Some((sent, tried))
        })
    }

    fn in_order<'a>(&self, found: &'a [Found], sort: SourceSort) -> Vec<&'a Found> {
        let mut found: Vec<&Found> = found.iter().collect();
        found.sort_by(|a, b| facts::compare(&a.group, &b.group, sort));
        found
    }

    // The page

    pub fn view(&self, now_ms: i64) -> PickView {
        let search = match self.other {
            Some(_) => &self.elsewhere,
            None => &self.page,
        };
        let cards = self.cards();
        let searching = search.is_running() || self.page.is_running();
        let nothing_found = !searching
            && match self.other {
                Some(_) => cards.is_empty(),
                None => self.page.found.is_empty() && self.page.asked,
            };
        PickView {
            other_source: self.other.as_ref().map(|other| self.missing(other)),
            searching,
            nothing_found,
            left_out: self.left_out,
            sources: match self.other {
                Some(_) => cards.len(),
                None => self.page.found.len(),
            },
            unavailable: (search.services.iter())
                .filter(|service| service.state == SearchState::Failed)
                .map(|service| service_of(&service.backend))
                .collect(),
            filters: self.filters(),
            sending: self.is_sending(),
            bar: self.bar(&cards, now_ms),
            cards,
        }
    }

    fn missing(&self, other: &OtherSource) -> Missing {
        let is_missing = |at: usize| other.songs.contains(&at);
        let others = || (0..self.sent.len()).filter(|&at| !is_missing(at));
        let all_queued = others().all(|at| self.sent[at].is_accepted());
        Missing {
            title: match other.songs[..] {
                [song] => Some(self.sent[song].title()),
                _ => None,
            },
            songs: other.songs.len(),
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

    fn cards(&self) -> Vec<PickCard> {
        match &self.other {
            Some(other) => self.other_cards(other),
            None => self.page_cards(),
        }
    }

    fn page_cards(&self) -> Vec<PickCard> {
        let best = (self
            .in_order(&self.page.found, SourceSort::BestMatch)
            .first())
        .filter(|_| self.page.found.len() > 1)
        .map(|found| found.key());
        let shown = (self.in_order(&self.page.found, self.sort).into_iter()).filter(|found| {
            (self.service.as_deref()).is_none_or(|only| facts::backend_id(&found.group) == only)
        });
        let mut cards: Vec<PickCard> = Vec::new();
        for found in shown {
            let songs = found.group.items.iter().map(|item| {
                let key = song_key(item);
                let state = match self.try_of(&key) {
                    None => SongState::Box {
                        ticked: self.ticked.contains(&key),
                    },
                    Some((sent, tried)) => {
                        match (sent.is_accepted(), sent.answer(), tried.answer) {
                            (true, Some(answer), _) | (_, _, Some(answer)) => {
                                SongState::Answered(answer)
                            }
                            _ => SongState::Box { ticked: true },
                        }
                    }
                };
                pick_song(item, state)
            });
            let mut card = card(found, songs.collect());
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

    fn other_cards(&self, other: &OtherSource) -> Vec<PickCard> {
        let mut cards: Vec<PickCard> = Vec::new();
        for found in (self
            .in_order(&self.page.found, SourceSort::BestMatch)
            .into_iter())
        .chain(self.in_order(&self.elsewhere.found, SourceSort::BestMatch))
        {
            let songs: Vec<PickSong> = (self.files_elsewhere(found))
                .map(|(song, item)| {
                    let ticked = other.ticked.get(&song) == Some(&song_key(item));
                    pick_song(item, SongState::Box { ticked })
                })
                .collect();
            let card = card(found, songs);
            if !card.songs.is_empty() && !cards.iter().any(|known| known.key == card.key) {
                cards.push(card);
            }
        }
        cards.sort_by_key(|card| std::cmp::Reverse(card.songs.len()));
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

    fn bar(&self, cards: &[PickCard], now_ms: i64) -> PickBar {
        let ticked: Vec<String> = match &self.other {
            Some(other) => other.ticked.values().cloned().collect(),
            None => self.ticked.iter().cloned().collect(),
        };
        // Files sent for the first time stay ticked until the answer is there.
        let on_the_way = (self.sent.iter())
            .filter(|song| song.pending && song.answer().is_none())
            .map(|song| song.last().key.clone());
        let ticked: HashSet<String> = ticked.into_iter().chain(on_the_way).collect();
        if ticked.is_empty() && self.other.is_none() {
            if let Some(result) = self.result(now_ms) {
                return PickBar::Result(result);
            }
        }
        let backends = (self.sources())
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

    fn result(&self, now_ms: i64) -> Option<PickResult> {
        let songs: Vec<Answered> = (self.sent.iter().filter(|song| !song.settled))
            .filter_map(|song| {
                Some(Answered {
                    title: song.title(),
                    answer: song.answer()?,
                    wait: song.wait(now_ms),
                })
            })
            .collect();
        result_of(&songs)
    }
}

impl Search {
    fn is_running(&self) -> bool {
        let running = |service: &Searched| service.state == SearchState::Running;
        self.preparing || self.services.iter().any(running)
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

fn title_key(item: &DownloadableItem) -> String {
    canonical_title_key(&names(item).1)
}

fn is_same_song(wanted: &DownloadableItem, other: &DownloadableItem) -> bool {
    let known = |item: &DownloadableItem| item.duration.filter(|&seconds| seconds > 0);
    let as_long = match (known(wanted), known(other)) {
        (Some(wanted), Some(other)) => wanted.abs_diff(other) <= SAME_SONG_SECONDS,
        _ => true,
    };
    let title = title_key(wanted);
    as_long && !title.is_empty() && title == title_key(other)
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
        SongState::Answered(_) => None,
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
