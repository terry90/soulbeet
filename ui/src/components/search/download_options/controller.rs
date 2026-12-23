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
    services_to_ask, BarAction, PickBar, PickView, Presses, SearchFor, SendRequest, SentRecord,
    SourcePick, SourceSort, Unanswered,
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
    /// None when nobody can say.
    pub has_folder: Callback<(), Pending<Option<bool>>>,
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
    /// What a source can be picked for.
    pub choice: Option<DownloadQuery>,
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
    /// The last answer it was told of, as the record counts them.
    heard: u64,
}

/// What the pages of an app have in common: the record of what was sent, and who asks the server
/// about it. There is one for the listener who is signed in.
#[derive(Clone, Copy, PartialEq)]
pub struct PickSession {
    server: PickServer,
    record: CopyValue<SentRecord>,
    /// Another number each time a page has to read the record again.
    news: Signal<u64>,
    /// Every view with pages of its own.
    handles: CopyValue<Vec<PickHandle>>,
    rounds: CopyValue<u64>,
    now_ms: Signal<i64>,
    watching: CopyValue<bool>,
    /// The change of the transfers that was looked at last, none when there is a song to look for.
    looked_at: CopyValue<Option<u64>>,
    run: Callback<Pending<()>>,
    notice: PickNotice,
    on_queued: EventHandler<DownloadQuery>,
}

/// The pages of one view, one of them at a time.
#[derive(Clone, Copy, PartialEq)]
pub struct PickHandle {
    session: PickSession,
    pages: Signal<Vec<Opened>>,
    /// The round of the page that is open.
    open: Signal<Option<u64>>,
    /// How many views show the open page. Another section can be in front of it.
    views: CopyValue<usize>,
    presses: CopyValue<Presses>,
    /// Stays open once everything is queued.
    stays: bool,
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

/// What became of the songs is told in `notice` when their page does not show it. `on_queued` gets
/// what a page was opened for, once all of its songs are queued.
pub fn use_pick_session(
    server: PickServer,
    notice: PickNotice,
    on_queued: EventHandler<DownloadQuery>,
) -> PickSession {
    PickSession {
        server,
        record: use_hook(|| CopyValue::new(SentRecord::default())),
        news: use_signal(|| 0),
        handles: use_hook(|| CopyValue::new(Vec::new())),
        rounds: use_hook(|| CopyValue::new(0)),
        now_ms: use_signal(clock),
        watching: use_hook(|| CopyValue::new(false)),
        looked_at: use_hook(|| CopyValue::new(None)),
        run: use_callback(|task: Pending<()>| {
            spawn(task);
        }),
        notice,
        on_queued,
    }
}

/// The pages of the calling view. One that `stays` is not closed by a download.
pub fn use_source_pick(session: PickSession, stays: bool) -> PickHandle {
    let handle = PickHandle {
        session,
        pages: use_signal(Vec::new),
        open: use_signal(|| None),
        views: use_hook(|| CopyValue::new(0)),
        presses: use_hook(|| CopyValue::new(Presses::default())),
        stays,
    };
    use_hook(|| {
        let mut handles = session.handles;
        handles.write().push(handle);
        focus::watch_presses();
    });
    handle
}

impl PickSession {
    /// Forgets what was sent, and every page, as another server or listener has nothing to do with
    /// them.
    pub fn forget(&self) {
        for handle in self.handles.peek().iter() {
            handle.close();
            handle.forget_pages(|_| false);
        }
        self.hear(SentRecord::forget);
    }

    /// Does what the pages show with the record.
    fn hear<T>(&self, change: impl FnOnce(&mut SentRecord) -> T) -> T {
        let (mut record, mut news) = (self.record, self.news);
        let changed = change(&mut record.write());
        *news.write() += 1;
        changed
    }

    fn any_page(&self, is_so: impl Fn(&Opened, &SentRecord) -> bool) -> bool {
        let (record, handles) = (self.record.peek(), self.handles.peek());
        (handles.iter()).any(|handle| handle.pages.peek().iter().any(|page| is_so(page, &record)))
    }

    fn is_any_in_sight(&self) -> bool {
        let is_in_sight = |handle: &PickHandle| handle.is_open_now() && *handle.views.peek() > 0;
        self.handles.peek().iter().any(is_in_sight)
    }

    /// A song that failed since can be sent again, which only the server can say.
    fn check(&self) {
        let (mut record, mut looked_at) = (self.record, self.looked_at);
        record.write().check(clock());
        // Nobody followed Transfers while no page was in sight.
        looked_at.set(None);
        self.look();
        self.watch();
    }

    /// Lets each page say what became of its songs, and waits for what may still change.
    fn settle(&self) {
        for handle in self.handles.peek().clone() {
            handle.settle();
        }
        // There may be songs to look for that were not there the last time.
        let mut looked_at = self.looked_at;
        looked_at.set(None);
        self.watch();
    }

    /// Looks at Transfers and at the clock each second while a page waits for either, and asks the
    /// server for the answers that never came.
    fn watch(&self) {
        let waits = |this: &Self| {
            let (shown, now) = (*this.now_ms.peek(), clock());
            let record = this.record.peek();
            record.waits(now)
                || this.is_any_in_sight()
                || this.any_page(|page, record| page.pick.counts_down(record, shown))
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
        let (mut now_ms, mut looked_at) = (self.now_ms, self.looked_at);
        let shown = *now_ms.peek();
        if self.any_page(|page, record| page.pick.counts_down(record, shown)) {
            now_ms.set(now);
        }
        let mut record = self.record;
        let change = self.server.transfers_change.call(());
        let looked = *looked_at.peek();
        if looked != Some(change) {
            looked_at.set(Some(change));
            if looked.is_some() && self.is_any_in_sight() {
                record.write().transfers_changed(now);
            }
            let is_unsure = record.peek().is_unsure();
            if is_unsure || self.is_any_in_sight() {
                let listed = self.server.transfers.call(());
                let is_news = record.write().compare_with_transfers(&listed, now);
                if record.write().sees_others(&listed) {
                    self.hear(|_| {});
                }
                self.on_news(is_news);
            }
        }
        let questions = record.write().ask(now);
        if questions.is_empty() {
            return;
        }
        let this = *self;
        self.run.call(Box::pin(async move {
            // One after the other: there is one for each search something was sent from.
            for asked in questions {
                let Some(states) = this.server.sent.call(asked.clone()).await else {
                    continue;
                };
                let mut record = this.record;
                let is_news = record.write().told(&asked, &states, clock());
                this.on_news(is_news);
            }
        }));
    }

    /// The record was changed, if there was news.
    fn on_news(&self, is_news: bool) {
        if is_news {
            self.hear(|_| {});
            self.settle();
        }
    }
}

impl PickHandle {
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
        let (record, pages) = (self.session.record.peek(), self.pages.peek());
        let page = pages.iter().find(|page| Some(page.round) == open);
        page.is_some_and(|page| {
            page.query == *query
                && page.among == among
                && page.pick.view(&record, clock()).searching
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
        let now = (self.session.now_ms)();
        self.session.news.read();
        let record = self.session.record.peek();
        self.of_open(|page| page.pick.view(&record, now))
    }

    pub(super) fn answers(&self) -> u64 {
        self.of_open(|page| page.answers).unwrap_or(0)
    }

    /// What a message said of the page is on the page itself.
    pub(super) fn came_into_sight(&self) {
        let mut views = self.views;
        *views.write() += 1;
        self.take_message_back();
        // It is drawn just now, and news may close it.
        let this = *self;
        (self.session.run).call(Box::pin(async move { this.check() }));
    }

    /// Asks what may have changed while nobody saw the page.
    fn check(&self) {
        self.session.check();
        self.check_folder();
    }

    fn check_folder(&self) {
        let (this, open) = (*self, *self.open.peek());
        let Some(round) = open else { return };
        self.session.run.call(Box::pin(async move {
            if let Some(has) = this.session.server.has_folder.call(()).await {
                this.change(round, |page| page.pick.set_folder_missing(!has));
            }
        }));
    }

    fn take_message_back(&self) {
        let open = *self.open.peek();
        let pages = self.pages.peek();
        if let Some(page) = pages.iter().find(|page| Some(page.round) == open) {
            self.session.notice.clear_of(&page.query);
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
        let round = match self.known(&query) {
            Some(round) => {
                self.show(round);
                let has_nothing = self.change(round, |page| page.pick.has_nothing());
                if !self.stays && has_nothing != Some(true) {
                    return;
                }
                // A search was asked for, not a page, or there is no page to come back to.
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
        match self.known(&query) {
            Some(round) => {
                self.change(round, |page| {
                    if page.pick.show_found(search_id, groups) {
                        page.searches += 1;
                    }
                });
                self.show(round);
            }
            None => {
                self.add(SourcePick::with_found(search_id, groups), query, Vec::new());
            }
        }
    }

    /// The page that was opened for `query` before.
    fn known(&self, query: &DownloadQuery) -> Option<u64> {
        let pages = self.pages.peek();
        let page = pages.iter().find(|page| page.query == *query)?;
        (*query != DownloadQuery::new(Vec::new())).then_some(page.round)
    }

    fn show(&self, round: u64) {
        focus::remember_opener();
        self.forget_pages(|page| page.round == round || page.pick.has_open_songs());
        if self.stays {
            // They are searched for anew when they are asked for again.
            let mut pages = self.pages;
            let mut pages = pages.write();
            for page in pages.iter_mut().filter(|page| page.round != round) {
                page.searches += 1;
                page.pick.put_away();
            }
        }
        let (mut now_ms, mut open) = (self.session.now_ms, self.open);
        now_ms.set(clock());
        open.set(Some(round));
        self.take_message_back();
        // Else it is done when a view shows it.
        if self.is_in_sight(round) {
            self.check();
        }
    }

    fn add(&self, pick: SourcePick, query: DownloadQuery, among: Vec<String>) -> u64 {
        let (mut rounds, mut pages) = (self.session.rounds, self.pages);
        let round = rounds.peek().wrapping_add(1);
        rounds.set(round);
        pages.write().push(Opened {
            round,
            pick,
            query,
            among,
            searches: 0,
            answers: 0,
            heard: 0,
        });
        self.show(round);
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

    /// Does `change` with the page of `round`, unless it is gone.
    fn change<T>(&self, round: u64, change: impl FnOnce(&mut Opened) -> T) -> Option<T> {
        let mut pages = self.pages;
        let at = pages.peek().iter().position(|page| page.round == round)?;
        let changed = pages.write().get_mut(at).map(change);
        changed
    }

    fn on_page<T>(&self, change: impl FnOnce(&mut SourcePick, &SentRecord) -> T) -> Option<T> {
        let round = (*self.open.peek())?;
        let record = self.session.record.peek();
        self.change(round, |page| change(&mut page.pick, &record))
    }

    pub(super) fn toggle_card(&self, card: &str) {
        self.on_page(|pick, record| pick.toggle_card(record, card));
    }

    pub(super) fn toggle_song(&self, song: &str) {
        self.on_page(|pick, record| pick.toggle_song(record, song));
    }

    pub(super) fn toggle_all(&self, card: &str) {
        self.on_page(|pick, record| pick.toggle_all(record, card));
    }

    pub(super) fn set_sort(&self, sort: SourceSort) {
        self.on_page(|pick, record| pick.set_sort(record, sort));
    }

    pub(super) fn set_service(&self, service: Option<String>) {
        self.on_page(|pick, record| pick.set_service(record, service));
    }

    // Searching

    /// Which services are asked depends on the settings, so those are read first.
    fn search(&self, round: u64, whose: SearchFor) {
        let this = *self;
        self.session.run.call(Box::pin(async move {
            let Some((among, direct, nth)) = this.change(round, |page| {
                (page.among.clone(), page.query.is_direct(), page.searches)
            }) else {
                return;
            };
            let on = async {
                match among.is_empty() {
                    true => this.session.server.services.call(()).await,
                    false => Some(among),
                }
            };
            let (on, takes_lossy) =
                futures::future::join(on, this.session.server.takes_lossy.call(())).await;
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
        self.session.run.call(Box::pin(async move {
            let asked = this.change(round, |page| {
                let query = match whose {
                    SearchFor::Page => Some(page.query.clone()),
                    SearchFor::OtherSource => {
                        let record = this.session.record.peek();
                        page.pick.other_source_query(&record, &page.query)
                    }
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
            let Some(search_id) = this.session.server.start.call(query).await else {
                failed();
                return;
            };
            loop {
                let Some(found) = this.session.server.poll.call(search_id.clone()).await else {
                    failed();
                    return;
                };
                let done = found.state != SearchState::InProgress;
                let kept = this.on_search(round, nth, |page| {
                    let record = this.session.record.peek();
                    let (pick, groups) = (&mut page.pick, found.groups);
                    pick.search_found(&record, whose, &service, &search_id, groups, done);
                    if found.state == SearchState::TimedOut {
                        pick.search_timed_out(whose, &service);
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
        let whose = self.on_page(|pick, record| pick.ask_again(record, &service));
        if let Some(whose) = whose.flatten() {
            self.ask(round, whose, service);
        }
    }

    /// Searches all services again.
    pub(super) fn search_again(&self) {
        let Some(round) = *self.open.peek() else {
            return;
        };
        let whose = self.on_page(|pick, record| pick.search_again(record));
        if let Some(whose) = whose.flatten() {
            self.check_folder();
            self.search(round, whose);
        }
    }

    // Sending

    /// Whether a press on the bar counts. Told of every one, also where the button is locked.
    pub(super) fn takes_press(&self, action: BarAction, held_ms: u64) -> bool {
        let mut presses = self.presses;
        let takes = presses.write().takes(action, clock(), held_ms);
        takes
    }

    pub(super) fn download(&self) {
        self.send(|pick, record, now, listed| pick.send_ticked(record, now, listed));
    }

    pub(super) fn retry(&self) {
        self.send(|pick, record, now, listed| pick.retry(record, now, listed));
    }

    fn send(
        &self,
        requests: impl FnOnce(
            &mut SourcePick,
            &mut SentRecord,
            i64,
            &[DownloadProgress],
        ) -> Vec<SendRequest>,
    ) {
        let Some(round) = *self.open.peek() else {
            return;
        };
        let session = self.session;
        let listed = session.server.transfers.call(());
        let requests = session.hear(|record| {
            self.change(round, |page| {
                requests(&mut page.pick, record, clock(), &listed)
            })
        });
        // Transfers may have known better, so that there was nothing left to send.
        if requests.as_ref().is_some_and(Vec::is_empty) {
            session.settle();
        }
        for request in requests.into_iter().flatten() {
            let this = *self;
            session.run.call(Box::pin(async move {
                let answer = session.server.send.call(request.clone()).await;
                let (mut now_ms, now) = (session.now_ms, clock());
                now_ms.set(now);
                session.hear(|record| record.answered(&request, answer, now));
                this.change(round, |page| {
                    let is_over = !page.pick.is_sending(&session.record.peek());
                    page.answers += u64::from(is_over);
                });
                session.settle();
            }));
        }
    }

    /// Says what became of the songs of each page that heard something new.
    fn settle(&self) {
        let news: Vec<u64> = {
            let (record, pages) = (self.session.record.peek(), self.pages.peek());
            let has_news = |page: &&Opened| {
                !page.pick.is_sending(&record) && page.pick.heard_last(&record) > page.heard
            };
            pages
                .iter()
                .filter(has_news)
                .map(|page| page.round)
                .collect()
        };
        for round in news {
            self.tell(round);
        }
    }

    fn tell(&self, round: u64) {
        let t = active_translator();
        let in_sight = self.is_in_sight(round);
        let done = self.change(round, |page| {
            let record = self.session.record.peek();
            page.heard = page.pick.heard_last(&record);
            let done = page.pick.take_all_queued(&record);
            let bar = page.pick.view(&record, clock()).bar;
            (done, bar, page.query.clone())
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
                    choice: None,
                    opened_for,
                })
            }
            // Out of sight the bar tells it to nobody.
            (None, PickBar::Result(result)) if !in_sight => Some(PickMessage {
                text: words::heading(t, result.heading),
                all_queued: false,
                detail: Some(words::reasons(t, &result, false)),
                transfers: result.transfers,
                choice: None,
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
            self.session.on_queued.call(query);
        }
        if let Some(message) = message {
            self.session.notice.show(message);
        }
    }

    // Another source

    pub(super) fn choose_other_source(&self) {
        let Some(round) = *self.open.peek() else {
            return;
        };
        let must_search = self.on_page(|pick, record| {
            let must_search = pick.choose_other_source(record);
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
        (self.on_page(|pick, record| pick.leave_other_source(record))).flatten()
    }
}
