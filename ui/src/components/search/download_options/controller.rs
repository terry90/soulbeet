//! Runs the searches and the requests behind the page. It belongs to the view that opens the page,
//! so an answer still counts after the page was left.

use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::{
    DownloadProgress, DownloadQuery, DownloadableGroup, QueuedDownload, SearchResult, SearchState,
};
use shared::failure::Failure;
use shared::source_pick::{
    services_to_ask, PickBar, PickView, SearchFor, SendRequest, SourcePick, SourceSort,
};

use super::words;
use crate::i18n::active_translator;
use crate::sleep_ms;

const POLL_MS: u32 = 350;

pub type Pending<T> = Pin<Box<dyn Future<Output = T>>>;

/// What became of each song, or why the server refused the whole request, where it said so.
pub type SendAnswer = Result<Vec<QueuedDownload>, Option<Failure>>;

/// How the page reaches the server. The web and the desktop app each have their own way.
#[derive(Clone, Copy, PartialEq)]
pub struct PickServer {
    /// The ids of the services that are on, none when nobody can say.
    pub services: Callback<(), Pending<Vec<String>>>,
    pub takes_lossy: Callback<(), Pending<bool>>,
    pub has_folder: Callback<(), Pending<bool>>,
    /// Gives the id of the search, or none when the service did not answer.
    pub start: Callback<DownloadQuery, Pending<Option<String>>>,
    pub poll: Callback<String, Pending<Option<SearchResult>>>,
    pub send: Callback<SendRequest, Pending<SendAnswer>>,
    pub transfers: Callback<(), Transfers>,
}

/// The transfers as far as they are known.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transfers {
    pub rows: Vec<DownloadProgress>,
    /// The whole list is there and up to date.
    pub loaded: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PickMessage {
    pub text: String,
    /// Nothing is missing.
    pub all_queued: bool,
    pub detail: Option<String>,
    /// Transfers has something to show for it.
    pub transfers: bool,
}

/// One opening of the page.
#[derive(Clone, PartialEq)]
struct Opened {
    round: u64,
    pick: SourcePick,
    query: DownloadQuery,
    /// The only services to ask, or none for every one that is on.
    among: Vec<String>,
    /// How often the server answered.
    answers: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub struct PickHandle {
    server: PickServer,
    page: Signal<Option<Opened>>,
    /// Pages that were left with songs still on their way.
    left: Signal<Vec<Opened>>,
    rounds: Signal<u64>,
    now_ms: Signal<i64>,
    watching: Signal<bool>,
    bar_height: Signal<f64>,
    /// Stays open once everything is queued.
    stays: bool,
    run: Callback<Pending<()>>,
    on_message: EventHandler<PickMessage>,
}

fn clock() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The page of the calling view. One that `stays` is not closed by a download.
pub fn use_source_pick(
    server: PickServer,
    stays: bool,
    on_message: EventHandler<PickMessage>,
) -> PickHandle {
    PickHandle {
        server,
        page: use_signal(|| None),
        left: use_signal(Vec::new),
        rounds: use_signal(|| 0),
        now_ms: use_signal(clock),
        watching: use_signal(|| false),
        bar_height: use_signal(|| 0.0),
        stays,
        run: use_callback(|task: Pending<()>| {
            spawn(task);
        }),
        on_message,
    }
}

impl PickHandle {
    pub fn is_open(&self) -> bool {
        self.page.read().is_some()
    }

    pub fn is_searching(&self) -> bool {
        self.view().is_some_and(|view| view.searching)
    }

    pub(super) fn view(&self) -> Option<PickView> {
        let page = self.page.read();
        Some(page.as_ref()?.pick.view((self.now_ms)()))
    }

    /// Changes with every page that is opened.
    pub fn round(&self) -> u64 {
        self.page.read().as_ref().map_or(0, |page| page.round)
    }

    /// How much of the lower edge the bar covers, in px.
    pub fn bar_height(&self) -> f64 {
        match self.is_open() {
            true => (self.bar_height)(),
            false => 0.0,
        }
    }

    pub(super) fn set_bar_height(&self, height: f64) {
        let mut bar_height = self.bar_height;
        if *bar_height.peek() != height {
            bar_height.set(height);
        }
    }

    pub(super) fn answers(&self) -> u64 {
        self.page.read().as_ref().map_or(0, |page| page.answers)
    }

    /// Opens the page and searches for `query`, in the services `among` or in all that are on.
    pub fn open(&self, query: DownloadQuery, among: Vec<String>) {
        let mut pick = SourcePick::default();
        pick.search_opened(SearchFor::Page);
        let round = self.show(pick, query, among);
        self.search(round, SearchFor::Page);
    }

    /// Opens the page with the sources the server found for `query` on its own.
    pub fn open_found(
        &self,
        search_id: &str,
        groups: Vec<DownloadableGroup>,
        query: DownloadQuery,
    ) {
        self.show(SourcePick::with_found(search_id, groups), query, Vec::new());
    }

    fn show(&self, pick: SourcePick, query: DownloadQuery, among: Vec<String>) -> u64 {
        self.close();
        let mut rounds = self.rounds;
        let round = rounds.peek().wrapping_add(1);
        rounds.set(round);
        let mut now_ms = self.now_ms;
        now_ms.set(clock());
        let mut page = self.page;
        page.set(Some(Opened {
            round,
            pick,
            query,
            among,
            answers: 0,
        }));
        let this = *self;
        self.run.call(Box::pin(async move {
            if !this.server.has_folder.call(()).await {
                this.change(round, |page| page.pick.set_folder_missing(true));
            }
        }));
        round
    }

    /// Songs still on their way are told of in a message once the server answered.
    pub fn close(&self) {
        let mut page = self.page;
        if page.peek().is_none() {
            return;
        }
        if let Some(opened) = page.take().filter(|opened| opened.pick.is_sending()) {
            let mut left = self.left;
            left.write().push(opened);
        }
    }

    /// Does `change` with the page of `round`, unless it is gone.
    fn change<T>(&self, round: u64, change: impl FnOnce(&mut Opened) -> T) -> Option<T> {
        let is_it = |opened: &Opened| opened.round == round;
        let mut page = self.page;
        if page.peek().as_ref().is_some_and(is_it) {
            return page.write().as_mut().map(change);
        }
        let mut left = self.left;
        let at = left.peek().iter().position(is_it)?;
        let changed = left.write().get_mut(at).map(change);
        changed
    }

    fn on_page(&self, change: impl FnOnce(&mut SourcePick)) {
        let mut page = self.page;
        let mut page = page.write();
        if let Some(opened) = page.as_mut() {
            change(&mut opened.pick);
        }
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
            let Some((among, direct)) =
                this.change(round, |page| (page.among.clone(), page.query.is_direct()))
            else {
                return;
            };
            let on = async {
                match among.is_empty() {
                    true => this.server.services.call(()).await,
                    false => among,
                }
            };
            let (on, takes_lossy) =
                futures::future::join(on, this.server.takes_lossy.call(())).await;
            let asked = services_to_ask(on.iter().map(String::as_str), takes_lossy, direct);
            let services = asked.services.clone();
            this.change(round, |page| {
                page.pick.set_left_out(asked.left_out);
                (page.pick).search_started(whose, services.iter().map(String::as_str));
            });
            for service in asked.services {
                this.ask(round, whose, service);
            }
        }));
    }

    /// Searches one service, for the first time or again.
    fn ask(&self, round: u64, whose: SearchFor, service: String) {
        let this = *self;
        self.run.call(Box::pin(async move {
            let query = this.change(round, |page| match whose {
                SearchFor::Page => Some(page.query.clone()),
                SearchFor::OtherSource => page.pick.other_source_query(&page.query),
            });
            let Some(Some(query)) = query else {
                return;
            };
            let query = DownloadQuery {
                backend: Some(service.clone()),
                ..query
            };
            let failed = || this.change(round, |page| page.pick.search_failed(whose, &service));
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
                let kept = this.change(round, |page| {
                    (page.pick).search_found(whose, &service, &search_id, found.groups, done);
                });
                if done || kept.is_none() {
                    return;
                }
                sleep_ms(POLL_MS).await;
            }
        }));
    }

    fn whose(view: &PickView) -> SearchFor {
        match view.other_source {
            Some(_) => SearchFor::OtherSource,
            None => SearchFor::Page,
        }
    }

    pub(super) fn ask_again(&self, service: String) {
        let Some(whose) = self.view().as_ref().map(Self::whose) else {
            return;
        };
        let round = self.round();
        self.on_page(|pick| pick.search_started(whose, [service.as_str()]));
        self.ask(round, whose, service);
    }

    /// Searches all services again.
    pub(super) fn search_again(&self) {
        let Some(whose) = self.view().as_ref().map(Self::whose) else {
            return;
        };
        let round = self.round();
        self.on_page(|pick| pick.search_opened(whose));
        self.search(round, whose);
    }

    // Sending

    pub(super) fn download(&self) {
        let listed = self.server.transfers.call(()).rows;
        self.send(|pick| pick.send_ticked(&listed));
    }

    pub(super) fn retry(&self) {
        let listed = self.server.transfers.call(()).rows;
        self.send(|pick| pick.retry(clock(), &listed));
    }

    fn send(&self, requests: impl FnOnce(&mut SourcePick) -> Vec<SendRequest>) {
        let round = self.round();
        let requests = self.change(round, |page| requests(&mut page.pick));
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
        let t = active_translator();
        let is_shown = self
            .page
            .peek()
            .as_ref()
            .is_some_and(|page| page.round == round);
        let now = *self.now_ms.peek();
        let done = self.change(round, |page| {
            (page.pick.take_all_queued(), page.pick.view(now).bar)
        });
        let message = match done {
            None => return,
            Some((Some(done), _)) => {
                let (text, detail) = words::all_queued(t, &done);
                Some(PickMessage {
                    text,
                    all_queued: true,
                    detail,
                    transfers: true,
                })
            }
            // Without its bar the page has no other place to say it.
            Some((None, PickBar::Result(result))) if !is_shown => Some(PickMessage {
                text: words::heading(t, result.heading),
                all_queued: false,
                detail: Some(words::reasons(t, &result, false)),
                transfers: result.transfers,
            }),
            Some(_) => None,
        };
        let all_queued = message.is_some();
        if let Some(message) = message {
            self.on_message.call(message);
        }
        if !is_shown {
            let mut left = self.left;
            left.write().retain(|page| page.round != round);
        } else if all_queued && !self.stays {
            self.close();
        } else {
            self.watch();
        }
    }

    /// Looks at Transfers each second, and at the clock, while a song waits for either.
    fn watch(&self) {
        let waiting = |this: &Self| {
            let page = this.page.peek();
            (page.as_ref()).is_some_and(|page| page.pick.waits(clock()))
        };
        let mut watching = self.watching;
        if *watching.peek() || !waiting(self) {
            return;
        }
        watching.set(true);
        let this = *self;
        self.run.call(Box::pin(async move {
            while waiting(&this) {
                sleep_ms(1000).await;
                let now = clock();
                let mut now_ms = this.now_ms;
                now_ms.set(now);
                let page = this.page.peek().clone();
                let Some(Opened {
                    round, mut pick, ..
                }) = page
                else {
                    break;
                };
                let transfers = this.server.transfers.call(());
                if pick.compare_with_transfers(&transfers.rows, transfers.loaded, now) {
                    this.change(round, |page| page.pick = pick);
                    this.settle(round);
                }
            }
            let mut watching = this.watching;
            watching.set(false);
        }));
    }

    // Another source

    pub(super) fn choose_other_source(&self) {
        let round = self.round();
        let must_search = self.change(round, |page| {
            let none_found = page.pick.choose_other_source();
            if none_found {
                page.pick.search_opened(SearchFor::OtherSource);
            }
            none_found
        });
        if must_search == Some(true) {
            self.search(round, SearchFor::OtherSource);
        }
    }

    /// Back to the result. Gives the song to go back to.
    pub(super) fn leave_other_source(&self) -> Option<String> {
        let round = self.round();
        self.change(round, |page| page.pick.leave_other_source())?
    }
}
