//! What a list of songs shows, and whether it answers what its listener asked for last.

use std::collections::HashSet;

use shared::navidrome::{LibrarySongItem, LibrarySongSort};

use crate::PlayerTrack;

/// Songs asked for at once, by opening the list or by loading more of it.
pub const SONG_PAGE_SIZE: u32 = 100;

/// Whose songs a list shows, and which of them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SongSource {
    pub session: String,
    pub server: String,
    pub username: String,
    pub offline_only: bool,
}

impl SongSource {
    fn same_account(&self, other: &Self) -> bool {
        (&self.session, &self.server, &self.username)
            == (&other.session, &other.server, &other.username)
    }
}

/// The words in the filter, without the spaces around them, and the order of the songs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongQuery {
    pub text: String,
    pub sort: LibrarySongSort,
    pub ascending: bool,
}

impl Default for SongQuery {
    fn default() -> Self {
        let sort = LibrarySongSort::default();
        Self {
            text: String::new(),
            sort,
            ascending: sort.default_ascending(),
        }
    }
}

/// A row of a song list, known by the id of its song.
pub trait SongRow: Clone + 'static {
    fn song_id(&self) -> &str;
}

impl SongRow for LibrarySongItem {
    fn song_id(&self) -> &str {
        &self.id
    }
}

impl SongRow for PlayerTrack {
    fn song_id(&self) -> &str {
        &self.id
    }
}

/// Songs from the start of a query, or the ones that follow those already there.
#[derive(Debug, Clone, PartialEq)]
pub struct SongRun<R> {
    pub songs: Vec<R>,
    pub total: u64,
    pub next_offset: u32,
    pub has_more: bool,
}

impl<R> Default for SongRun<R> {
    fn default() -> Self {
        Self {
            songs: Vec::new(),
            total: 0,
            next_offset: 0,
            has_more: false,
        }
    }
}

/// Adds a page to `existing` without the songs that are already there. The offset moves by the
/// length of the page as the service sent it.
pub fn merge_library_song_page<R: SongRow>(
    existing: &mut Vec<R>,
    page: Vec<R>,
    offset: u32,
    total: u64,
) -> (u32, bool) {
    let raw_len = page.len() as u32;
    let next_offset = offset.saturating_add(raw_len);
    let mut seen: HashSet<String> = existing.iter().map(|s| s.song_id().to_string()).collect();
    for song in page {
        if seen.insert(song.song_id().to_string()) {
            existing.push(song);
        }
    }
    let has_more = raw_len > 0 && u64::from(next_offset) < total;
    (next_offset, has_more)
}

/// One request a list waits for. Its answer only counts while no newer one was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongLoad {
    run: u64,
    pub query: SongQuery,
    pub offset: u32,
    pub count: u32,
}

/// What a press on Play All or Shuffle plays.
#[derive(Debug, Clone, PartialEq)]
pub enum QueuePlan<R> {
    /// Every song is here already.
    Ready(Vec<R>),
    /// The songs of this request have to be collected first.
    Collect(QueueLoad),
}

/// Collects the songs for one press on Play All or Shuffle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueLoad {
    press: u64,
    pub query: SongQuery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Work {
    #[default]
    None,
    /// The first songs of a query that is not shown yet.
    Loading,
    /// The shown query again.
    Refreshing,
    More,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    Loading,
    Refreshing,
}

#[derive(Debug, Clone, PartialEq)]
struct Shown<R> {
    source: SongSource,
    query: SongQuery,
    run: SongRun<R>,
    updated_at: String,
}

/// What the line above the songs says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SongListLine {
    /// Nothing to say: the place of the songs says it.
    Empty,
    Count { total: u64, filtered: bool },
    Searching(String),
    Sorting,
    LoadingAll,
    SearchFailed(String),
    SortFailed,
    LoadFailed,
    RefreshFailed { updated_at: String },
    /// The query has no answer yet and cannot get one now.
    Offline,
}

/// The songs of a list and the query they answer.
#[derive(Debug, Clone, PartialEq)]
pub struct SongList<R> {
    source: Option<SongSource>,
    query: SongQuery,
    shown: Option<Shown<R>>,
    unfiltered_total: Option<u64>,
    work: Work,
    failure: Option<Failure>,
    /// The request that failed is on its way again.
    retrying: bool,
    more_failed: bool,
    /// More songs were asked for while the shown ones are refreshed. They come right after.
    more_wanted: bool,
    /// The library may differ from what is shown.
    changed: bool,
    /// The library changed after the request under way was sent.
    changed_since: bool,
    refresh_pressed: bool,
    open: bool,
    online: bool,
    run: u64,
    press: u64,
    /// The press being prepared, and whether it shuffles.
    preparing: Option<(u64, bool)>,
}

impl<R> Default for SongList<R> {
    fn default() -> Self {
        Self {
            source: None,
            query: SongQuery::default(),
            shown: None,
            unfiltered_total: None,
            work: Work::None,
            failure: None,
            retrying: false,
            more_failed: false,
            more_wanted: false,
            changed: false,
            changed_since: false,
            refresh_pressed: false,
            open: false,
            online: false,
            run: 0,
            press: 0,
            preparing: None,
        }
    }
}

impl<R: SongRow> SongList<R> {
    pub fn query(&self) -> &SongQuery {
        &self.query
    }

    /// The newest request. It changes with everything that makes an older one worthless.
    pub fn run(&self) -> u64 {
        self.run
    }

    /// The shown songs answer the words in the filter and the chosen order. Only then may
    /// anything act on them as a list.
    pub fn settled(&self) -> bool {
        self.shown.as_ref().is_some_and(|shown| {
            Some(&shown.source) == self.source.as_ref() && shown.query == self.query
        })
    }

    /// The songs to look at, which can still be those of the query before.
    pub fn songs(&self) -> &[R] {
        self.shown.as_ref().map_or(&[], |s| &s.run.songs)
    }

    /// The songs a play command may use.
    pub fn playable(&self) -> Option<&[R]> {
        Some(self.songs()).filter(|songs| self.settled() && !songs.is_empty())
    }

    /// The query the shown songs answer.
    pub fn shown_query(&self) -> Option<&SongQuery> {
        self.shown.as_ref().map(|s| &s.query)
    }

    pub fn total(&self) -> Option<u64> {
        self.shown.as_ref().map(|s| s.run.total)
    }

    /// How many songs there are without a filter, once that is known.
    pub fn unfiltered_total(&self) -> Option<u64> {
        self.unfiltered_total
    }

    pub fn has_more(&self) -> bool {
        self.settled() && self.shown.as_ref().is_some_and(|s| s.run.has_more)
    }

    /// More songs are on their way, or will be once a refresh is done.
    pub fn loading_more(&self) -> bool {
        self.work == Work::More || self.more_wanted
    }

    pub fn more_failed(&self) -> bool {
        self.more_failed
    }

    /// Refresh was pressed and its answer is still out.
    pub fn refreshing(&self) -> bool {
        self.refresh_pressed
    }

    /// An answer to what was asked is on its way.
    pub fn pending(&self) -> bool {
        !self.settled() && !self.load_failed() && self.online && self.source.is_some()
    }

    /// The query has no answer, and the last try failed.
    pub fn load_failed(&self) -> bool {
        self.failure == Some(Failure::Loading)
    }

    /// What failed is being tried again.
    pub fn retrying(&self) -> bool {
        self.retrying
    }

    /// There is a Retry button, in the line or in the place of the songs.
    pub fn offers_retry(&self) -> bool {
        self.failure.is_some() || (self.retrying && self.songs().is_empty())
    }

    /// The songs can be asked for.
    pub fn online(&self) -> bool {
        self.online
    }

    /// The shown songs were found for other words than those in the filter.
    pub fn other_words(&self) -> bool {
        self.shown_query()
            .is_some_and(|shown| shown.text != self.query.text)
    }

    /// Play All (`false`) or Shuffle (`true`) is collecting songs.
    pub fn preparing(&self) -> Option<bool> {
        self.preparing.map(|(_, shuffle)| shuffle)
    }

    pub fn line(&self) -> SongListLine {
        let text = &self.query.text;
        if let Some(shown) = self.shown.as_ref().filter(|_| self.settled()) {
            return match self.failure {
                Some(_) => SongListLine::RefreshFailed {
                    updated_at: shown.updated_at.clone(),
                },
                None => SongListLine::Count {
                    total: shown.run.total,
                    filtered: !text.is_empty(),
                },
            };
        }
        if self.source.is_none() || (!self.online && self.songs().is_empty()) {
            return SongListLine::Empty;
        }
        if !self.online {
            return SongListLine::Offline;
        }
        let reordered = self
            .shown_query()
            .is_some_and(|shown| shown.text == *text && shown != &self.query);
        match (self.load_failed(), self.songs().is_empty()) {
            (true, true) => SongListLine::Empty,
            (true, false) if reordered => SongListLine::SortFailed,
            (true, false) if text.is_empty() => SongListLine::LoadFailed,
            (true, false) => SongListLine::SearchFailed(text.clone()),
            (false, _) if reordered => SongListLine::Sorting,
            (false, _) if !text.is_empty() => SongListLine::Searching(text.clone()),
            (false, _) if self.shown.is_some() => SongListLine::LoadingAll,
            (false, _) => SongListLine::Empty,
        }
    }

    /// Changes one song where it is shown, for a heart or a rating just given.
    pub fn edit(&mut self, song_id: &str, change: impl FnOnce(&mut R)) {
        let songs = self.shown.iter_mut().flat_map(|s| &mut s.run.songs);
        if let Some(song) = songs.into_iter().find(|s| s.song_id() == song_id) {
            change(song);
        }
    }

    fn forget_requests(&mut self) {
        self.run += 1;
        self.press += 1;
        self.work = Work::None;
        self.failure = None;
        self.retrying = false;
        self.more_failed = false;
        self.more_wanted = false;
        self.refresh_pressed = false;
        self.preparing = None;
    }

    /// Asks for something else. Everything still under way for the query before is void.
    pub fn set_query(&mut self, query: SongQuery) {
        if self.query != query {
            self.query = query;
            self.forget_requests();
        }
    }

    pub fn set_source(&mut self, source: Option<SongSource>) {
        if self.source == source {
            return;
        }
        self.forget_requests();
        let shown = self.shown.as_ref().map(|s| &s.source);
        if !shown.zip(source.as_ref()).is_some_and(|(a, b)| a.same_account(b)) {
            self.shown = None;
        }
        self.unfiltered_total = None;
        self.source = source;
    }

    /// Whether the list is on screen, and whether its songs can be asked for at all.
    pub fn set_reach(&mut self, open: bool, online: bool) {
        if self.online && !online {
            self.forget_requests();
        }
        self.open = open;
        self.online = online;
    }

    /// Something in the library changed, so the shown songs are asked for again.
    pub fn library_changed(&mut self) {
        self.changed = true;
        self.changed_since = true;
        if self.failure == Some(Failure::Refreshing) {
            self.failure = None;
        }
    }

    /// Refresh, or Enter on a query that is shown already.
    pub fn refresh(&mut self) {
        self.failure = None;
        if self.settled() {
            self.changed = true;
            self.refresh_pressed = true;
        }
    }

    /// Tries again what failed.
    pub fn retry(&mut self) {
        self.retrying = self.load_failed();
        self.failure = None;
    }

    fn begin(&mut self, work: Work, offset: u32, count: u32) -> SongLoad {
        self.run += 1;
        self.work = work;
        if work != Work::More {
            self.changed_since = false;
        }
        SongLoad {
            run: self.run,
            query: self.query.clone(),
            offset,
            count,
        }
    }

    /// The request the list needs now, if any.
    pub fn start(&mut self) -> Option<SongLoad> {
        if !self.open || !self.online || self.source.is_none() {
            return None;
        }
        if self.more_wanted && self.work == Work::None {
            self.more_wanted = false;
            if let Some(more) = self.start_more() {
                return Some(more);
            }
        }
        if self.failure.is_some() {
            return None;
        }
        if !self.settled() {
            if self.work == Work::Loading {
                return None;
            }
            return Some(self.begin(Work::Loading, 0, SONG_PAGE_SIZE));
        }
        if !self.changed || self.work != Work::None {
            return None;
        }
        let loaded = self.shown.as_ref().map_or(0, |s| s.run.next_offset);
        Some(self.begin(Work::Refreshing, 0, loaded.max(SONG_PAGE_SIZE)))
    }

    /// The next page of the shown songs. While they are refreshed the page waits for its turn.
    pub fn start_more(&mut self) -> Option<SongLoad> {
        if !self.online || !self.has_more() || self.loading_more() {
            return None;
        }
        self.more_failed = false;
        if self.work != Work::None {
            self.more_wanted = true;
            return None;
        }
        let offset = self.shown.as_ref()?.run.next_offset;
        Some(self.begin(Work::More, offset, SONG_PAGE_SIZE))
    }

    /// Somebody still waits for this request.
    pub fn waits_for(&self, load: &SongLoad) -> bool {
        self.run == load.run
    }

    /// Takes the answer of a request, unless a newer one was started since.
    pub fn finish(&mut self, load: &SongLoad, answer: Option<SongRun<R>>, now: String) {
        if !self.waits_for(load) {
            return;
        }
        let work = std::mem::take(&mut self.work);
        if work != Work::More {
            self.refresh_pressed = false;
            self.retrying = false;
        }
        match (work, answer) {
            (Work::More, Some(next)) => {
                if load.query.text.is_empty() {
                    self.unfiltered_total = Some(next.total);
                }
                if let Some(shown) = &mut self.shown {
                    let run = &mut shown.run;
                    (run.next_offset, run.has_more) = merge_library_song_page(
                        &mut run.songs,
                        next.songs,
                        load.offset,
                        next.total,
                    );
                    run.total = next.total;
                }
            }
            (Work::More, None) => self.more_failed = true,
            (_, Some(run)) => {
                if load.query.text.is_empty() {
                    self.unfiltered_total = Some(run.total);
                }
                self.more_failed = false;
                self.changed = self.changed_since;
                self.shown = self.source.clone().map(|source| Shown {
                    source,
                    query: load.query.clone(),
                    run,
                    updated_at: now,
                });
            }
            (Work::Refreshing, None) => self.failure = Some(Failure::Refreshing),
            (_, None) => self.failure = Some(Failure::Loading),
        }
    }

    /// A press on Play All or Shuffle. Nothing happens while the shown songs answer another query.
    pub fn prepare(&mut self, shuffle: bool, cap: usize) -> Option<QueuePlan<R>> {
        if self.preparing.is_some() {
            return None;
        }
        let songs = self.playable()?;
        if !self.has_more() || songs.len() >= cap {
            return Some(QueuePlan::Ready(songs.to_vec()));
        }
        if !self.online {
            return None;
        }
        self.press += 1;
        self.preparing = Some((self.press, shuffle));
        Some(QueuePlan::Collect(QueueLoad {
            press: self.press,
            query: self.query.clone(),
        }))
    }

    /// The press is still wanted: neither the query nor the source changed since.
    pub fn prepares(&self, load: &QueueLoad) -> bool {
        self.preparing.is_some_and(|(press, _)| press == load.press)
    }

    /// Something else was chosen to play since the press.
    pub fn drop_queue(&mut self) {
        self.preparing = None;
    }

    /// Ends the preparation. `true` when its songs may be played.
    pub fn prepared(&mut self, load: &QueueLoad) -> bool {
        let wanted = self.prepares(load);
        if wanted {
            self.preparing = None;
        }
        wanted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> LibrarySongItem {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "artist": "Static Harbor", "album": "Glass Atlas"
        }))
        .unwrap()
    }

    fn run(ids: &[&str], total: u64) -> SongRun<LibrarySongItem> {
        let mut answer = SongRun::default();
        let page: Vec<_> = ids.iter().map(|id| song(id)).collect();
        (answer.next_offset, answer.has_more) =
            merge_library_song_page(&mut answer.songs, page, 0, total);
        answer.total = total;
        answer
    }

    fn source(username: &str) -> SongSource {
        SongSource {
            session: "session".into(),
            server: "https://music.example".into(),
            username: username.into(),
            offline_only: false,
        }
    }

    fn asked(text: &str) -> SongQuery {
        SongQuery {
            text: text.into(),
            ..SongQuery::default()
        }
    }

    type Songs = SongList<LibrarySongItem>;

    fn opened() -> Songs {
        let mut list = Songs::default();
        list.set_source(Some(source("ann")));
        list.set_reach(true, true);
        list
    }

    fn answer(list: &mut Songs, ids: &[&str], total: u64) {
        let load = list.start().expect("the list asks for its songs");
        list.finish(&load, Some(run(ids, total)), "14:32".into());
    }

    /// Four songs of the whole library.
    fn listed() -> Songs {
        let mut list = opened();
        answer(&mut list, &["moth", "kiln", "antenna", "wisteria"], 4);
        list
    }

    fn ids(songs: &[LibrarySongItem]) -> Vec<&str> {
        songs.iter().map(|s| s.id.as_str()).collect()
    }

    fn plays(list: &mut Songs) -> Option<Vec<String>> {
        match list.prepare(false, 500) {
            Some(QueuePlan::Ready(songs)) => Some(songs.into_iter().map(|s| s.id).collect()),
            Some(QueuePlan::Collect(_)) | None => None,
        }
    }

    #[test]
    fn nothing_plays_from_the_first_letter_until_the_answer_is_there() {
        let mut list = listed();
        assert_eq!(plays(&mut list).unwrap().len(), 4);

        list.set_query(asked("adagio"));
        assert_eq!(ids(list.songs()).len(), 4, "the old songs stay to look at");
        assert_eq!(list.playable(), None, "before the request is even sent");
        assert_eq!(plays(&mut list), None);

        let load = list.start().unwrap();
        assert_eq!(list.playable(), None, "while it is under way");
        assert_eq!(plays(&mut list), None);
        assert_eq!(list.line(), SongListLine::Searching("adagio".into()));

        list.finish(&load, Some(run(&[], 0)), "14:33".into());
        assert_eq!(list.playable(), None, "and no match has nothing to play");
        assert_eq!(
            list.line(),
            SongListLine::Count { total: 0, filtered: true }
        );
        assert_eq!(list.unfiltered_total(), Some(4), "the whole library keeps its count");
    }

    #[test]
    fn a_slow_first_answer_never_replaces_a_fast_second_one() {
        let mut list = listed();
        list.set_query(asked("mo"));
        let slow = list.start().unwrap();
        list.set_query(asked("moth"));
        let fast = list.start().unwrap();
        list.finish(&fast, Some(run(&["moth"], 1)), "14:33".into());
        list.finish(&slow, Some(run(&["moth", "motion"], 2)), "14:34".into());
        assert_eq!(ids(list.playable().unwrap()), ["moth"]);
        list.finish(&slow, None, "14:34".into());
        assert_eq!(list.line(), SongListLine::Count { total: 1, filtered: true });
    }

    #[test]
    fn going_back_to_the_shown_words_needs_no_new_answer() {
        let mut list = listed();
        list.set_query(asked("moth"));
        answer(&mut list, &["moth"], 1);
        list.set_query(asked("mothe"));
        let other = list.start().unwrap();
        list.set_query(asked("moth"));
        assert_eq!(ids(list.playable().unwrap()), ["moth"]);
        assert_eq!(list.start(), None);
        list.finish(&other, Some(run(&["mother"], 1)), "14:35".into());
        assert_eq!(ids(list.playable().unwrap()), ["moth"]);
    }

    #[test]
    fn enter_and_the_end_of_the_pause_send_one_request() {
        let mut list = listed();
        list.set_query(asked("moth"));
        assert!(list.start().is_some());
        assert_eq!(list.start(), None);
    }

    #[test]
    fn a_failed_search_keeps_the_old_songs_and_plays_none_of_them() {
        let mut list = listed();
        list.set_query(asked("adagio"));
        let load = list.start().unwrap();
        list.finish(&load, None, "14:33".into());
        assert_eq!(list.line(), SongListLine::SearchFailed("adagio".into()));
        assert_eq!(list.songs().len(), 4);
        assert_eq!(plays(&mut list), None);
        assert_eq!(list.start(), None, "it is not tried again by itself");

        list.set_query(asked("moth"));
        assert_eq!(list.line(), SongListLine::Searching("moth".into()));
        let load = list.start().unwrap();
        list.finish(&load, None, "14:33".into());
        list.retry();
        let load = list.start().unwrap();
        assert_eq!(load.query.text, "moth", "with the words of now");
        list.finish(&load, Some(run(&["moth"], 1)), "14:34".into());
        assert_eq!(plays(&mut list).unwrap(), ["moth"]);
    }

    #[test]
    fn clearing_the_field_brings_back_the_whole_list_in_the_chosen_order() {
        let mut list = listed();
        let by_year = SongQuery {
            sort: LibrarySongSort::Year,
            ascending: false,
            ..SongQuery::default()
        };
        list.set_query(by_year.clone());
        assert_eq!(list.line(), SongListLine::Sorting);
        assert_eq!(list.playable(), None);
        let sorting = list.start().unwrap();
        list.set_query(SongQuery {
            text: "adagio".into(),
            ..by_year.clone()
        });
        let searching = list.start().unwrap();
        list.finish(&sorting, Some(run(&["kiln", "moth"], 2)), "14:33".into());
        assert_eq!(list.playable(), None, "the order alone is no answer to the words");
        list.finish(&searching, Some(run(&[], 0)), "14:33".into());
        list.set_query(by_year);
        assert_eq!(list.line(), SongListLine::LoadingAll);
        let load = list.start().unwrap();
        assert_eq!(load.query.sort, LibrarySongSort::Year);
        assert!(!load.query.ascending);
        list.finish(&load, None, "14:34".into());
        assert_eq!(list.line(), SongListLine::Empty, "nothing is kept that a line could stand over");
        assert!(list.load_failed());
    }

    #[test]
    fn a_failed_change_of_order_says_so() {
        let mut list = listed();
        list.set_query(SongQuery {
            ascending: false,
            ..SongQuery::default()
        });
        let load = list.start().unwrap();
        list.finish(&load, None, "14:33".into());
        assert_eq!(list.line(), SongListLine::SortFailed);
        list.set_query(asked(""));
        assert_eq!(list.line(), SongListLine::Count { total: 4, filtered: false });
    }

    #[test]
    fn another_account_never_sees_the_songs_of_the_one_before() {
        let mut list = listed();
        list.set_query(asked("moth"));
        let load = list.start().unwrap();
        list.set_source(Some(source("ben")));
        assert!(list.songs().is_empty());
        assert_eq!((list.total(), list.unfiltered_total()), (None, None));
        list.finish(&load, Some(run(&["moth"], 1)), "14:33".into());
        assert!(list.songs().is_empty());
        answer(&mut list, &["bens"], 1);
        assert_eq!(ids(list.playable().unwrap()), ["bens"]);

        list.set_source(None);
        assert!(list.songs().is_empty());
        assert_eq!(list.start(), None);
        assert_eq!(list.line(), SongListLine::Empty);
    }

    #[test]
    fn offline_only_keeps_the_songs_to_look_at_until_the_downloads_are_listed() {
        let mut list = listed();
        list.set_source(Some(SongSource {
            offline_only: true,
            ..source("ann")
        }));
        assert_eq!((list.songs().len(), list.playable()), (4, None));
        assert_eq!(list.line(), SongListLine::LoadingAll);
        answer(&mut list, &["kiln"], 1);
        assert_eq!(ids(list.playable().unwrap()), ["kiln"]);
    }

    #[test]
    fn the_first_answer_has_no_count_until_it_is_there() {
        let mut list = opened();
        assert_eq!((list.line(), list.total()), (SongListLine::Empty, None));
        let load = list.start().unwrap();
        list.finish(&load, None, "14:32".into());
        assert_eq!((list.line(), list.total()), (SongListLine::Empty, None));
        assert!(list.load_failed());
        list.retry();
        assert!(list.retrying() && list.pending() && !list.load_failed());
        answer(&mut list, &["moth"], 1);
        assert!(!list.retrying());
        assert_eq!(list.line(), SongListLine::Count { total: 1, filtered: false });
    }

    #[test]
    fn a_failed_refresh_keeps_songs_count_and_the_time_of_the_last_success() {
        let mut list = listed();
        list.refresh();
        let load = list.start().unwrap();
        assert!(list.refreshing());
        assert_eq!(list.playable().unwrap().len(), 4, "the songs still answer the query");
        list.finish(&load, None, "15:00".into());
        assert!(!list.refreshing());
        assert_eq!(
            list.line(),
            SongListLine::RefreshFailed { updated_at: "14:32".into() }
        );
        assert_eq!((list.total(), list.playable().unwrap().len()), (Some(4), 4));
        assert_eq!(list.start(), None);
        list.retry();
        answer(&mut list, &["moth"], 1);
        assert_eq!(ids(list.songs()), ["moth"]);
    }

    #[test]
    fn a_change_in_the_library_waits_for_what_is_under_way() {
        let mut list = opened();
        let load = list.start().unwrap();
        list.library_changed();
        assert_eq!(list.start(), None);
        list.finish(&load, Some(run(&["moth"], 1)), "14:32".into());
        answer(&mut list, &["moth", "kiln"], 2);
        assert_eq!(list.songs().len(), 2);
        assert_eq!(list.start(), None, "one refresh is enough");

        list.library_changed();
        list.start().unwrap();
        list.set_query(asked("ki"));
        list.start().unwrap();
        list.set_query(asked(""));
        assert!(list.start().is_some(), "the refresh left unfinished is made up for");
    }

    #[test]
    fn a_refresh_asks_for_everything_that_is_shown() {
        let mut list = opened();
        let page: Vec<String> = (0..100).map(|n| format!("song-{n}")).collect();
        let page: Vec<&str> = page.iter().map(String::as_str).collect();
        answer(&mut list, &page, 121);
        let more = list.start_more().unwrap();
        assert_eq!((more.offset, more.count), (100, SONG_PAGE_SIZE));
        let next: Vec<String> = (99..120).map(|n| format!("song-{n}")).collect();
        let next: Vec<&str> = next.iter().map(String::as_str).collect();
        list.finish(&more, Some(run(&next, 121)), "14:33".into());
        assert_eq!(list.songs().len(), 120, "a song that moved is not listed twice");
        assert!(!list.has_more());
        list.refresh();
        assert_eq!(list.start().unwrap().count, 121);
    }

    #[test]
    fn a_page_that_failed_is_asked_for_again_at_the_same_place() {
        let mut list = opened();
        answer(&mut list, &["moth", "kiln"], 4);
        let more = list.start_more().unwrap();
        assert!(list.loading_more());
        assert_eq!(list.start_more(), None, "once");
        list.finish(&more, None, "14:33".into());
        assert!(list.more_failed());
        assert_eq!(list.line(), SongListLine::Count { total: 4, filtered: false });
        assert_eq!(list.playable().unwrap().len(), 2);
        let again = list.start_more().unwrap();
        assert_eq!(again.offset, more.offset);
        list.finish(&again, Some(run(&["antenna", "wisteria"], 4)), "14:34".into());
        assert_eq!(ids(list.songs()), ["moth", "kiln", "antenna", "wisteria"]);
    }

    #[test]
    fn a_late_second_page_is_dropped_with_its_query() {
        let mut list = opened();
        answer(&mut list, &["moth", "kiln"], 4);
        let more = list.start_more().unwrap();
        list.set_query(asked("ki"));
        list.finish(&more, Some(run(&["antenna", "wisteria"], 4)), "14:33".into());
        assert_eq!(list.songs().len(), 2);
        assert_eq!(list.start_more(), None, "no page of a query nobody asked for");
        answer(&mut list, &["kiln"], 1);
        assert_eq!(ids(list.playable().unwrap()), ["kiln"]);
    }

    #[test]
    fn play_all_collects_what_is_missing_and_stops_when_the_question_changes() {
        let mut list = opened();
        answer(&mut list, &["moth", "kiln"], 4);
        let Some(QueuePlan::Collect(press)) = list.prepare(true, 500) else {
            panic!("two songs are missing");
        };
        assert_eq!(list.preparing(), Some(true));
        assert_eq!(list.prepare(false, 500), None, "one press at a time");
        list.library_changed();
        list.start().unwrap();
        assert!(list.prepares(&press), "a quiet refresh does not stop it");
        list.set_query(asked("ki"));
        assert_eq!(list.preparing(), None);
        assert!(!list.prepared(&press));

        list.set_query(asked(""));
        let Some(QueuePlan::Collect(press)) = list.prepare(false, 500) else {
            panic!("the list is whole again");
        };
        assert!(list.prepared(&press));
        assert!(!list.prepared(&press), "it plays once");
        for stop in [
            |list: &mut Songs| list.set_source(Some(source("ben"))),
            |list: &mut Songs| list.set_reach(true, false),
        ] {
            let mut list = list.clone();
            let Some(QueuePlan::Collect(press)) = list.prepare(false, 500) else {
                panic!("the list is still there");
            };
            stop(&mut list);
            assert!(!list.prepared(&press));
        }
    }

    #[test]
    fn songs_loaded_past_the_cap_all_play() {
        let mut list = opened();
        answer(&mut list, &["moth", "kiln", "antenna"], 9);
        assert!(matches!(list.prepare(false, 3), Some(QueuePlan::Ready(songs)) if songs.len() == 3));
        assert!(matches!(list.prepare(false, 2), Some(QueuePlan::Ready(songs)) if songs.len() == 3));
        assert!(matches!(list.prepare(false, 4), Some(QueuePlan::Collect(_))));
    }

    #[test]
    fn another_section_keeps_what_is_under_way_and_offline_only_drops_it() {
        let mut list = listed();
        list.set_query(asked("moth"));
        let load = list.start().unwrap();
        list.set_reach(false, true);
        list.finish(&load, Some(run(&["moth"], 1)), "14:33".into());
        assert_eq!(list.playable().unwrap().len(), 1);
        list.library_changed();
        assert_eq!(list.start(), None, "nothing is asked for out of sight");
        list.set_reach(true, true);
        assert!(list.start().is_some());

        list.set_query(asked("kiln"));
        let load = list.start().unwrap();
        list.set_reach(true, false);
        assert_eq!(list.line(), SongListLine::Offline);
        list.finish(&load, Some(run(&["kiln"], 1)), "14:34".into());
        assert_eq!(list.playable(), None);
        list.set_reach(true, true);
        answer(&mut list, &["kiln"], 1);
        assert_eq!(ids(list.playable().unwrap()), ["kiln"]);
    }

    #[test]
    fn a_heart_changes_its_song_only() {
        let mut list = listed();
        list.edit("kiln", |song| song.starred = true);
        let hearts: Vec<bool> = list.songs().iter().map(|s| s.starred).collect();
        assert_eq!(hearts, [false, true, false, false]);
    }
}
