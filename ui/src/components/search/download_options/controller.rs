//! Runs the searches and the requests behind the pages. It belongs to the shell of the app, so an
//! answer still counts after a page was put away, and the page comes back as it was.

use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::{
    DownloadProgress, DownloadQuery, DownloadableGroup, QueuedDownload, SearchResult, SearchState,
    SentFileState,
};
use shared::failure::Failure;
use shared::source_pick::{
    services_to_ask, BarAction, PickBar, PickView, Presses, SearchFor, SendRequest, SourcePick,
    SourceSort, Unanswered,
};

use super::{focus, words, PickNotice};
use crate::i18n::active_translator;
use crate::sleep_ms;

const POLL_MS: u32 = 350;

pub type Pending<T> = Pin<Box<dyn Future<Output = T>>>;

/// What became of each song, or why the server refused the whole request, where it said so.
pub type SendAnswer = Result<Vec<QueuedDownload>, Option<Failure>>;

/// How the page reaches the server. The web and the desktop app each have their own way.
#[derive(Clone, Copy, PartialEq)]
pub struct PickServer {
    /// The ids of the services that are on. None when nobody can say.
    pub services: Callback<(), Pending<Option<Vec<String>>>>,
    pub takes_lossy: Callback<(), Pending<bool>>,
    pub has_folder: Callback<(), Pending<bool>>,
    /// Gives the id of the search, or none when the service did not answer.
    pub start: Callback<DownloadQuery, Pending<Option<String>>>,
    pub poll: Callback<String, Pending<Option<SearchResult>>>,
    pub send: Callback<SendRequest, Pending<SendAnswer>>,
    /// What became of files whose answer never came, or none when nobody can say.
    pub sent: Callback<Unanswered, Pending<Option<Vec<SentFileState>>>>,
    /// The transfers as far as they are known.
    pub transfers: Callback<(), Vec<DownloadProgress>>,
    /// Another number each time they changed.
    pub transfers_change: Callback<(), u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PickMessage {
    pub text: String,
    /// Nothing is missing.
    pub all_queued: bool,
    pub detail: Option<String>,
    /// Transfers has something to show for it.
    pub transfers: bool,
    /// What its page was opened for, when it comes from one.
    pub opened_for: Option<DownloadQuery>,
}

/// One page. It is kept while it is put away.
#[derive(Clone, PartialEq)]
struct Opened {
    round: u64,
    pick: SourcePick,
    query: DownloadQuery,
    /// The only services to ask, or none for every one that is on.
    among: Vec<String>,
    /// How often it was searched for, so that a late answer of an earlier search does not count.
    searches: u64,
    /// How often the server answered.
    answers: u64,
}

impl Opened {
    /// It knows of songs that must not be sent again.
    fn has_open_songs(&self) -> bool {
        self.pick.view(clock()).has_open_songs
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct PickHandle {
    server: PickServer,
    pages: Signal<Vec<Opened>>,
    /// The round of the page that is open.
    open: Signal<Option<u64>>,
    rounds: Signal<u64>,
    /// How many views show the open page. Another section can be in front of it.
    views: CopyValue<usize>,
    presses: CopyValue<Presses>,
    now_ms: Signal<i64>,
    watching: CopyValue<bool>,
    /// The change of the transfers that was looked at last, none when there is a song to look for.
    looked_at: CopyValue<Option<u64>>,
    /// Stays open once everything is queued.
    stays: bool,
    /// Other pages on the same server.
    beside: CopyValue<Vec<PickHandle>>,
    run: Callback<Pending<()>>,
    notice: PickNotice,
    on_queued: EventHandler<DownloadQuery>,
}

#[cfg(test)]
thread_local! {
    /// How far a test is ahead of the time.
    pub(super) static AHEAD_MS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

fn clock() -> i64 {
    let now = chrono::Utc::now().timestamp_millis();
    #[cfg(test)]
    let now = now + AHEAD_MS.get();
    now
}

/// The pages of the calling view, one at a time. One that `stays` is not closed by a download.
/// What became of the songs is told in `notice` when the page does not show it. `on_queued` gets
/// what the page was opened for, once all of its songs are queued.
pub fn use_source_pick(
    server: PickServer,
    stays: bool,
    notice: PickNotice,
    on_queued: EventHandler<DownloadQuery>,
) -> PickHandle {
    PickHandle {
        server,
        pages: use_signal(Vec::new),
        open: use_signal(|| None),
        rounds: use_signal(|| 0),
        views: use_hook(|| CopyValue::new(0)),
        presses: use_hook(|| CopyValue::new(Presses::default())),
        now_ms: use_signal(clock),
        watching: use_hook(|| CopyValue::new(false)),
        looked_at: use_hook(|| CopyValue::new(None)),
        stays,
        beside: use_hook(|| CopyValue::new(Vec::new())),
        run: use_callback(|task: Pending<()>| {
            spawn(task);
        }),
        notice,
        on_queued,
    }
}

impl PickHandle {
    /// A song sent from a page of one of them is not sent again from a page of the other.
    pub fn stand_beside(self, other: PickHandle) {
        for (one, two) in [(self, other), (other, self)] {
            let mut beside = one.beside;
            beside.write().push(two);
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.read().is_some()
    }

    /// As `is_open`, for who does not have to know of it later.
    pub fn is_open_now(&self) -> bool {
        self.open.peek().is_some()
    }

    pub fn is_searching(&self) -> bool {
        self.view().is_some_and(|view| view.searching)
    }

    /// The open page still looks for the same in the same services.
    pub(in crate::components::search) fn is_looking_for(
        &self,
        query: &DownloadQuery,
        among: &[String],
    ) -> bool {
        let open = *self.open.peek();
        let pages = self.pages.peek();
        let page = pages.iter().find(|page| Some(page.round) == open);
        page.is_some_and(|page| {
            page.query == *query && page.among == among && page.pick.view(clock()).searching
        })
    }

    /// Another number for each page.
    pub(super) fn round(&self) -> Option<u64> {
        (self.open)()
    }

    fn of_open<T>(&self, read: impl FnOnce(&Opened) -> T) -> Option<T> {
        let round = (*self.open.read())?;
        let pages = self.pages.read();
        pages.iter().find(|page| page.round == round).map(read)
    }

    pub(super) fn view(&self) -> Option<PickView> {
        let now = (self.now_ms)();
        self.of_open(|page| page.pick.view(now))
    }

    pub(super) fn answers(&self) -> u64 {
        self.of_open(|page| page.answers).unwrap_or(0)
    }

    /// What a message said of the page is on the page itself.
    pub(super) fn came_into_sight(&self) {
        let mut views = self.views;
        *views.write() += 1;
        self.take_message_back();
    }

    fn take_message_back(&self) {
        let open = *self.open.peek();
        let pages = self.pages.peek();
        if let Some(page) = pages.iter().find(|page| Some(page.round) == open) {
            self.notice.clear_of(&page.query);
        }
    }

    pub(super) fn went_out_of_sight(&self) {
        let mut views = self.views;
        if views.try_peek().is_ok() {
            *views.write() -= 1;
        }
    }

    fn is_in_sight(&self, round: u64) -> bool {
        *self.open.peek() == Some(round) && *self.views.peek() > 0
    }

    /// Opens the page for `query`, as it was left when it was open before, else with a search in
    /// the services `among` or in all that are on.
    pub fn open(&self, query: DownloadQuery, among: Vec<String>) {
        let known = self.known(&query, |page| !self.stays || page.pick.has_sent());
        let round = match known {
            Some(round) => {
                self.show_again(round);
                if !self.stays {
                    return;
                }
                // Here a search was asked for, not a page.
                self.change(round, |page| {
                    page.among = among;
                    page.searches += 1;
                    page.pick.search_anew();
                });
                round
            }
            None => {
                let mut pick = SourcePick::default();
                pick.search_opened(SearchFor::Page);
                self.add(pick, query, among)
            }
        };
        self.search(round, SearchFor::Page);
    }

    /// Opens the page with the sources the server found for `query` on its own.
    pub fn open_found(
        &self,
        search_id: &str,
        groups: Vec<DownloadableGroup>,
        query: DownloadQuery,
    ) {
        match self.known(&query, Opened::has_open_songs) {
            Some(round) => self.show_again(round),
            None => {
                self.add(SourcePick::with_found(search_id, groups), query, Vec::new());
            }
        }
    }

    /// The page that was opened for `query` before, when it `fits`.
    fn known(&self, query: &DownloadQuery, fits: impl Fn(&Opened) -> bool) -> Option<u64> {
        let pages = self.pages.peek();
        let page = (pages.iter()).find(|page| page.query == *query && fits(page))?;
        (*query != DownloadQuery::new(Vec::new())).then_some(page.round)
    }

    fn show(&self, round: u64) {
        focus::remember_opener();
        let stays = self.stays;
        self.forget_pages(|page| {
            let is_kept = page.has_open_songs() || stays && page.pick.has_sent();
            page.round == round || is_kept
        });
        if stays {
            // They are searched for anew when they are asked for again.
            let mut pages = self.pages;
            let mut pages = pages.write();
            for page in pages.iter_mut().filter(|page| page.round != round) {
                page.searches += 1;
                page.pick.put_away();
            }
        }
        let (mut now_ms, mut open) = (self.now_ms, self.open);
        now_ms.set(clock());
        open.set(Some(round));
        self.take_message_back();
        self.watch();
    }

    /// As `show`. A song that failed since can be sent again, which the server has to say.
    fn show_again(&self, round: u64) {
        self.show(round);
        self.change(round, |page| page.pick.check_again(clock()));
        self.look();
    }

    fn all_beside(&self) -> Vec<Self> {
        let beside = self.beside.peek();
        std::iter::once(*self)
            .chain(beside.iter().copied())
            .collect()
    }

    /// Lets every other page know which songs of the page of `round` must not be sent again.
    fn tell_the_others(&self, round: u64) {
        let songs = {
            let pages = self.pages.peek();
            let page = pages.iter().find(|page| page.round == round);
            page.map(|page| page.pick.on_their_way())
        };
        let Some(songs) = songs.filter(|songs| !songs.is_empty()) else {
            return;
        };
        for handle in self.all_beside() {
            let is_other = |page: &&Opened| handle != *self || page.round != round;
            let others: Vec<u64> = (handle.pages.peek().iter().filter(is_other))
                .map(|page| page.round)
                .collect();
            for other in others {
                handle.change(other, |page| page.pick.take_in(&songs));
            }
            handle.look_anew();
        }
    }

    fn add(&self, mut pick: SourcePick, query: DownloadQuery, among: Vec<String>) -> u64 {
        for handle in self.all_beside() {
            for page in handle.pages.peek().iter() {
                pick.take_in(&page.pick.on_their_way());
            }
        }
        let (mut rounds, mut pages) = (self.rounds, self.pages);
        let round = rounds.peek().wrapping_add(1);
        rounds.set(round);
        pages.write().push(Opened {
            round,
            pick,
            query,
            among,
            searches: 0,
            answers: 0,
        });
        self.show(round);
        let this = *self;
        self.run.call(Box::pin(async move {
            if !this.server.has_folder.call(()).await {
                this.change(round, |page| page.pick.set_folder_missing(true));
            }
        }));
        round
    }

    fn forget_pages(&self, keep: impl Fn(&Opened) -> bool) {
        let mut pages = self.pages;
        let keeps_all = pages.peek().iter().all(&keep);
        if !keeps_all {
            pages.write().retain(keep);
        }
    }

    /// Puts the page away. What becomes of its songs is told in a message.
    pub fn close(&self) {
        let mut open = self.open;
        let is_open = open.peek().is_some();
        if is_open {
            open.set(None);
        }
    }

    /// As `close`, and the button that opened the page has the focus again.
    pub(super) fn go_back(&self) {
        self.close();
        focus::on_opener();
    }

    /// Forgets every page, as another server or listener has nothing to do with them.
    pub fn forget(&self) {
        self.close();
        self.forget_pages(|_| false);
    }

    /// Does `change` with the page of `round`, unless it is gone.
    fn change<T>(&self, round: u64, change: impl FnOnce(&mut Opened) -> T) -> Option<T> {
        let mut pages = self.pages;
        let at = pages.peek().iter().position(|page| page.round == round)?;
        let changed = pages.write().get_mut(at).map(change);
        changed
    }

    fn on_page<T>(&self, change: impl FnOnce(&mut SourcePick) -> T) -> Option<T> {
        let round = (*self.open.peek())?;
        self.change(round, |page| change(&mut page.pick))
    }

    pub(super) fn toggle_card(&self, card: &str) {
        self.on_page(|pick| pick.toggle_card(card));
    }

    pub(super) fn toggle_song(&self, song: &str) {
        self.on_page(|pick| pick.toggle_song(song));
    }

    pub(super) fn toggle_all(&self, card: &str) {
        self.on_page(|pick| pick.toggle_all(card));
    }

    pub(super) fn set_sort(&self, sort: SourceSort) {
        self.on_page(|pick| pick.set_sort(sort));
    }

    pub(super) fn set_service(&self, service: Option<String>) {
        self.on_page(|pick| pick.set_service(service));
    }

    // Searching

    /// Which services are asked depends on the settings, so those are read first.
    fn search(&self, round: u64, whose: SearchFor) {
        let this = *self;
        self.run.call(Box::pin(async move {
            let Some((among, direct, nth)) = this.change(round, |page| {
                (page.among.clone(), page.query.is_direct(), page.searches)
            }) else {
                return;
            };
            let on = async {
                match among.is_empty() {
                    true => this.server.services.call(()).await,
                    false => Some(among),
                }
            };
            let (on, takes_lossy) =
                futures::future::join(on, this.server.takes_lossy.call(())).await;
            let asked = services_to_ask(on.as_deref(), takes_lossy, direct);
            let services = asked.services.clone();
            let started = this.on_search(round, nth, |page| {
                page.pick.set_left_out(asked.left_out);
                (page.pick).search_started(whose, services.iter().map(String::as_str));
            });
            for service in asked.services.into_iter().filter(|_| started.is_some()) {
                this.ask(round, whose, service);
            }
        }));
    }

    /// As `change`, but only while the page still shows its search number `nth`.
    fn on_search<T>(
        &self,
        round: u64,
        nth: u64,
        change: impl FnOnce(&mut Opened) -> T,
    ) -> Option<T> {
        let is_it = |page: &Opened| page.round == round && page.searches == nth;
        let is_shown = self.pages.peek().iter().any(is_it);
        is_shown.then(|| self.change(round, change)).flatten()
    }

    /// Searches one service, for the first time or again.
    fn ask(&self, round: u64, whose: SearchFor, service: String) {
        let this = *self;
        self.run.call(Box::pin(async move {
            let asked = this.change(round, |page| {
                let query = match whose {
                    SearchFor::Page => Some(page.query.clone()),
                    SearchFor::OtherSource => page.pick.other_source_query(&page.query),
                };
                (query, page.searches)
            });
            let Some((Some(query), nth)) = asked else {
                return;
            };
            let query = DownloadQuery {
                backend: Some(service.clone()),
                ..query
            };
            let failed = || {
                this.on_search(round, nth, |page| page.pick.search_failed(whose, &service));
            };
            let Some(search_id) = this.server.start.call(query).await else {
                failed();
                return;
            };
            loop {
                let Some(found) = this.server.poll.call(search_id.clone()).await else {
                    failed();
                    return;
                };
                let done = found.state != SearchState::InProgress;
                let kept = this.on_search(round, nth, |page| {
                    (page.pick).search_found(whose, &service, &search_id, found.groups, done);
                    if found.state == SearchState::TimedOut {
                        page.pick.search_timed_out(whose, &service);
                    }
                });
                if done || kept.is_none() {
                    return;
                }
                sleep_ms(POLL_MS).await;
            }
        }));
    }

    pub(super) fn ask_again(&self, service: String) {
        let Some(round) = *self.open.peek() else {
            return;
        };
        if let Some(whose) = self.on_page(|pick| pick.ask_again(&service)).flatten() {
            self.ask(round, whose, service);
        }
    }

    /// Searches all services again.
    pub(super) fn search_again(&self) {
        let Some(round) = *self.open.peek() else {
            return;
        };
        if let Some(whose) = self.on_page(SourcePick::search_again).flatten() {
            self.search(round, whose);
        }
    }

    // Sending

    /// Whether a press on the bar counts. Told of every one, also where the button is locked.
    pub(super) fn takes_press(&self, action: BarAction) -> bool {
        let mut presses = self.presses;
        let takes = presses.write().takes(action, clock());
        takes
    }

    pub(super) fn download(&self) {
        self.send(|pick, now, listed| pick.send_ticked(now, listed));
    }

    pub(super) fn retry(&self) {
        self.send(|pick, now, listed| pick.retry(now, listed));
    }

    fn send(
        &self,
        requests: impl FnOnce(&mut SourcePick, i64, &[DownloadProgress]) -> Vec<SendRequest>,
    ) {
        let Some(round) = *self.open.peek() else {
            return;
        };
        let listed = self.server.transfers.call(());
        let requests = self.on_page(|pick| requests(pick, clock(), &listed));
        // Transfers may have known better, so that there was nothing left to send.
        if requests.as_ref().is_some_and(Vec::is_empty) {
            self.settle(round);
        }
        for request in requests.into_iter().flatten() {
            let this = *self;
            self.run.call(Box::pin(async move {
                let answer = this.server.send.call(request.clone()).await;
                let now = clock();
                let mut now_ms = this.now_ms;
                now_ms.set(now);
                let sending = this.change(round, |page| {
                    page.pick.answered(&request, answer, now);
                    page.answers += u64::from(!page.pick.is_sending());
                    page.pick.is_sending()
                });
                if sending == Some(false) {
                    this.settle(round);
                }
            }));
        }
    }

    /// Says that everything is queued, or waits for what may still change.
    fn settle(&self, round: u64) {
        self.tell_the_others(round);
        let t = active_translator();
        let in_sight = self.is_in_sight(round);
        let done = self.change(round, |page| {
            let done = page.pick.take_all_queued();
            (done, page.pick.view(clock()).bar, page.query.clone())
        });
        let Some((done, bar, query)) = done else {
            return;
        };
        let opened_for = Some(query.clone());
        let message = match (&done, bar) {
            (Some(done), _) => {
                let (text, detail) = words::all_queued(t, done);
                Some(PickMessage {
                    text,
                    all_queued: true,
                    detail,
                    transfers: true,
                    opened_for,
                })
            }
            // Out of sight the bar tells it to nobody.
            (None, PickBar::Result(result)) if !in_sight => Some(PickMessage {
                text: words::heading(t, result.heading),
                all_queued: false,
                detail: Some(words::reasons(t, &result, false)),
                transfers: result.transfers,
                opened_for,
            }),
            (None, _) => None,
        };
        let is_open = *self.open.peek() == Some(round);
        if done.is_some() && !self.stays {
            match in_sight {
                true => self.go_back(),
                false if is_open => self.close(),
                false => {}
            }
            self.forget_pages(|page| page.round != round);
        }
        if done.is_some() {
            self.on_queued.call(query);
        }
        if let Some(message) = message {
            self.notice.show(message);
        }
        self.look_anew();
    }

    /// There are songs to look for that were not there the last time.
    fn look_anew(&self) {
        let mut looked_at = self.looked_at;
        looked_at.set(None);
        self.watch();
    }

    /// Looks at Transfers and at the clock each second while a page waits for either, and asks the
    /// server for the answers that never came.
    fn watch(&self) {
        let waits = |this: &Self| {
            let (shown, now) = (*this.now_ms.peek(), clock());
            (this.pages.peek().iter())
                .any(|page| page.pick.counts_down(shown) || page.pick.waits(now))
        };
        let mut watching = self.watching;
        if *watching.peek() || !waits(self) {
            return;
        }
        watching.set(true);
        let this = *self;
        self.run.call(Box::pin(async move {
            while waits(&this) {
                sleep_ms(1000).await;
                this.look();
            }
            let mut watching = this.watching;
            watching.set(false);
        }));
    }

    /// Draws nothing anew unless there is news.
    pub(super) fn look(&self) {
        let now = clock();
        let mut now_ms = self.now_ms;
        let shown = *now_ms.peek();
        let pages = self.pages;
        let counts_down = (pages.peek().iter()).any(|page| page.pick.counts_down(shown));
        if counts_down {
            now_ms.set(now);
        }
        let rounds_where = |is_so: &dyn Fn(&Opened) -> bool| -> Vec<u64> {
            let pages = pages.peek();
            let rounds = pages.iter().filter(|page| is_so(page));
            rounds.map(|page| page.round).collect()
        };
        let (change, mut looked_at) = (self.server.transfers_change.call(()), self.looked_at);
        let is_new = *looked_at.peek() != Some(change);
        if is_new && !rounds_where(&|page| page.pick.is_unsure()).is_empty() {
            looked_at.set(Some(change));
            let listed = self.server.transfers.call(());
            for round in rounds_where(&|page| page.pick.has_news_in(&listed)) {
                self.change(round, |page| page.pick.compare_with_transfers(&listed, now));
                self.settle(round);
            }
        }
        let is_due = |page: &Opened| page.pick.asks_at_ms().is_some_and(|at| at <= now);
        for round in rounds_where(&is_due) {
            let asked = self.change(round, |page| page.pick.ask(now));
            for asked in asked.into_iter().flatten() {
                self.ask_what_became_of(round, asked);
            }
        }
    }

    fn ask_what_became_of(&self, round: u64, asked: Unanswered) {
        let this = *self;
        self.run.call(Box::pin(async move {
            let Some(states) = this.server.sent.call(asked.clone()).await else {
                return;
            };
            let news = this.change(round, |page| page.pick.told(&asked, &states, clock()));
            if news == Some(true) {
                this.settle(round);
            }
        }));
    }

    // Another source

    pub(super) fn choose_other_source(&self) {
        let Some(round) = *self.open.peek() else {
            return;
        };
        let must_search = self.on_page(|pick| {
            let must_search = pick.choose_other_source();
            if must_search {
                pick.search_opened(SearchFor::OtherSource);
            }
            must_search
        });
        if must_search == Some(true) {
            self.search(round, SearchFor::OtherSource);
        }
    }

    /// Back to the result. Gives the song to go back to.
    pub(super) fn leave_other_source(&self) -> Option<String> {
        self.on_page(SourcePick::leave_other_source).flatten()
    }
}
