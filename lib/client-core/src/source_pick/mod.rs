//! Runs the searches and the requests behind the Download options page of the Android app.

mod ffi;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use shared::download::{
    DownloadProgress, DownloadQuery, DownloadableGroup, EnqueueStatus, QueuedDownload, SearchState,
};
use shared::failure::Failure;
use shared::source_pick::{
    services_to_ask, BarAction, PickView, Presses, SearchFor, SendRequest, SentRecord, SourcePick,
    Unanswered,
};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::sources::SourcesClient;
use crate::transfers::TransferSnapshot;

pub use ffi::*;

const POLL: Duration = Duration::from_millis(350);
const LOOK: Duration = Duration::from_secs(1);

type SendAnswer = Result<Vec<QueuedDownload>, Option<Failure>>;

struct Page {
    pick: SourcePick,
    query: DownloadQuery,
    /// The only services to ask, or none for every one that is on.
    among: Vec<String>,
    /// What Transfers may call the songs that were sent.
    transfers: Vec<String>,
    presses: Presses,
    /// The last answer it was told of, as the record counts them.
    heard: u64,
}

/// What the pages of an app have in common. It goes with the listener and the server, as the app
/// does. Of its locks and those of a page the one named first is taken first.
#[derive(Default)]
pub(crate) struct Session {
    looks: Mutex<Looks>,
    record: Mutex<SentRecord>,
    pages: Mutex<Vec<Weak<Controller>>>,
    /// How far a test is ahead of the time.
    #[cfg(test)]
    ahead_ms: std::sync::atomic::AtomicI64,
}

#[derive(Default)]
struct Looks {
    running: bool,
    /// There are songs to look for in Transfers that were not there the last time.
    anew: bool,
}

impl Session {
    fn add(&self, page: &Arc<Controller>) {
        locked(&self.pages).push(Arc::downgrade(page));
    }

    fn pages(&self) -> Vec<Arc<Controller>> {
        let mut pages = locked(&self.pages);
        pages.retain(|page| page.strong_count() > 0);
        pages.iter().filter_map(Weak::upgrade).collect()
    }

    /// Does what the pages show with the record, then tells of it with nothing locked.
    fn hear<T>(&self, change: impl FnOnce(&mut SentRecord) -> T) -> T {
        let changed = change(&mut locked(&self.record));
        for page in self.pages() {
            page.listener.on_changed();
        }
        changed
    }

    fn is_any_in_sight(&self) -> bool {
        let is_in_sight = |page: &Arc<Controller>| page.in_sight.load(Ordering::Relaxed);
        self.pages().iter().any(is_in_sight)
    }

    fn waits(&self, now_ms: i64) -> bool {
        let (pages, is_seen) = (self.pages(), self.is_any_in_sight());
        let record = locked(&self.record);
        record.waits(now_ms)
            || is_seen
            || (pages.iter()).any(|page| page.page().pick.counts_down(&record, now_ms))
    }
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a page needs of its app.
struct App {
    /// None in offline-only mode.
    server: Option<SourcesClient>,
    transfers: watch::Receiver<TransferSnapshot>,
    session: Arc<Session>,
    runtime: Handle,
}

/// One page. It outlives the sheet that shows it, and ends once nobody holds it.
struct Controller {
    page: Mutex<Page>,
    /// None in offline-only mode.
    server: Option<SourcesClient>,
    transfers: Mutex<watch::Receiver<TransferSnapshot>>,
    session: Arc<Session>,
    /// A sheet shows it.
    in_sight: AtomicBool,
    runtime: Handle,
    listener: Box<dyn SourcePickListener>,
}

impl Controller {
    fn open(
        query: DownloadQuery,
        found: Option<(String, Vec<DownloadableGroup>)>,
        among: Vec<String>,
        app: App,
        listener: Box<dyn SourcePickListener>,
    ) -> Arc<Self> {
        let must_search = found.is_none();
        let pick = match found {
            Some((search_id, groups)) => SourcePick::with_found(&search_id, groups),
            None => {
                let mut pick = SourcePick::default();
                pick.search_opened(SearchFor::Page);
                pick
            }
        };
        let this = Arc::new(Self {
            page: Mutex::new(Page {
                pick,
                query,
                among,
                transfers: Vec::new(),
                presses: Presses::default(),
                heard: 0,
            }),
            server: app.server,
            transfers: Mutex::new(app.transfers),
            session: app.session,
            in_sight: AtomicBool::new(true),
            runtime: app.runtime,
            listener,
        });
        this.session.add(&this);
        this.check();
        if must_search {
            this.search(SearchFor::Page);
        }
        this
    }

    fn now(&self) -> i64 {
        let now = chrono::Utc::now().timestamp_millis();
        #[cfg(test)]
        let now = now + self.session.ahead_ms.load(Ordering::Relaxed);
        now
    }

    fn page(&self) -> MutexGuard<'_, Page> {
        locked(&self.page)
    }

    fn view(&self) -> PickView {
        let record = locked(&self.session.record);
        let view = self.page().pick.view(&record, self.now());
        view
    }

    /// Does `change`, then tells of it with nothing locked.
    fn change<T>(&self, change: impl FnOnce(&mut SourcePick, &SentRecord) -> T) -> T {
        let changed = {
            let record = locked(&self.session.record);
            let mut page = self.page();
            change(&mut page.pick, &record)
        };
        self.listener.on_changed();
        changed
    }

    fn check_folder(self: &Arc<Self>) {
        let (this, server) = (Arc::downgrade(self), self.server.clone());
        self.runtime.spawn(async move {
            let Some(server) = server else { return };
            if let (Ok(has), Some(this)) = (server.has_folder().await, this.upgrade()) {
                this.change(|pick, _| pick.set_folder_missing(!has));
            }
        });
    }

    // Searching

    /// Which services are asked depends on the settings, so those are read first.
    fn search(self: &Arc<Self>, whose: SearchFor) {
        let (among, direct) = {
            let page = self.page();
            (page.among.clone(), page.query.is_direct())
        };
        let (this, server) = (Arc::downgrade(self), self.server.clone());
        self.runtime.spawn(async move {
            let services = async {
                match &server {
                    Some(server) if among.is_empty() => server.services().await.ok(),
                    _ => Some(among).filter(|among| !among.is_empty()),
                }
            };
            let takes_lossy = async {
                match &server {
                    Some(server) => server.takes_lossy().await.unwrap_or(true),
                    None => true,
                }
            };
            let (on, takes_lossy) = tokio::join!(services, takes_lossy);
            let Some(this) = this.upgrade() else { return };
            let asked = services_to_ask(on.as_deref(), takes_lossy, direct);
            this.change(|pick, _| {
                pick.set_left_out(asked.left_out);
                pick.search_started(whose, asked.services.iter().map(String::as_str));
            });
            for service in asked.services {
                this.ask(whose, service);
            }
        });
    }

    /// Searches one service, for the first time or again.
    fn ask(self: &Arc<Self>, whose: SearchFor, service: String) {
        let (this, server) = (Arc::downgrade(self), self.server.clone());
        self.runtime.spawn(async move {
            if Self::found_by(&this, server, whose, &service)
                .await
                .is_none()
            {
                if let Some(this) = this.upgrade() {
                    this.change(|pick, _| pick.search_failed(whose, &service));
                }
            }
        });
    }

    /// None when the service did not answer.
    async fn found_by(
        this: &Weak<Self>,
        server: Option<SourcesClient>,
        whose: SearchFor,
        service: &str,
    ) -> Option<()> {
        let server = server?;
        let query = {
            let this = this.upgrade()?;
            let record = locked(&this.session.record);
            let page = this.page();
            match whose {
                SearchFor::Page => page.query.clone(),
                SearchFor::OtherSource => page.pick.other_source_query(&record, &page.query)?,
            }
        };
        let search_id = server.start_search(&query.backend(service)).await.ok()?;
        loop {
            let found = server.poll_search(&search_id).await.ok()?;
            let done = found.state != SearchState::InProgress;
            this.upgrade()?.change(|pick, record| {
                pick.search_found(record, whose, service, &search_id, found.groups, done);
                if found.state == SearchState::TimedOut {
                    pick.search_timed_out(whose, service);
                }
            });
            if done {
                return Some(());
            }
            tokio::time::sleep(POLL).await;
        }
    }

    fn ask_again(self: &Arc<Self>, service: String) {
        if let Some(whose) = self.change(|pick, record| pick.ask_again(record, &service)) {
            self.ask(whose, service);
        }
    }

    fn search_again(self: &Arc<Self>) {
        if let Some(whose) = self.change(|pick, record| pick.search_again(record)) {
            self.check_folder();
            self.search(whose);
        }
    }

    // Sending

    /// Whether a press on the bar counts. Told of every one, also where the button is locked.
    fn takes_press(&self, action: BarAction, held_ms: u64) -> bool {
        let now = self.now();
        self.page().presses.takes(action, now, held_ms)
    }

    fn download(self: &Arc<Self>) {
        self.send(|pick, record, now, listed| pick.send_ticked(record, now, listed));
    }

    fn retry(self: &Arc<Self>) {
        self.send(|pick, record, now, listed| pick.retry(record, now, listed));
    }

    fn listed(&self) -> Vec<DownloadProgress> {
        let transfers = locked(&self.transfers);
        let known = transfers.borrow();
        let rows = known.cards.iter().flat_map(|card| &card.rows);
        rows.cloned().collect()
    }

    fn send(
        self: &Arc<Self>,
        requests: impl FnOnce(
            &mut SourcePick,
            &mut SentRecord,
            i64,
            &[DownloadProgress],
        ) -> Vec<SendRequest>,
    ) {
        let (now, listed) = (self.now(), self.listed());
        let requests =
            (self.session).hear(|record| requests(&mut self.page().pick, record, now, &listed));
        // Transfers may have known better, so that there was nothing left to send.
        if requests.is_empty() {
            self.settle();
        }
        for request in requests {
            // Held until the answer is there, also when the page is left meanwhile.
            let this = self.clone();
            self.runtime.spawn(async move {
                let answer = match &this.server {
                    Some(server) => server.queue(&request.search_id, &request.items).await,
                    None => Err(None),
                };
                (this.page().transfers).extend(transfers_of(&request, &answer));
                let now = this.now();
                (this.session).hear(|record| record.answered(&request, answer, now));
                this.settle();
            });
        }
    }

    /// Lets each page say what became of its songs, and waits for what may still change.
    fn settle(self: &Arc<Self>) {
        for page in self.session.pages() {
            page.tell();
        }
        locked(&self.session.looks).anew = true;
        self.watch();
    }

    /// Says what became of the songs of the page, if it heard something new.
    fn tell(&self) {
        let queued = {
            let record = locked(&self.session.record);
            let mut page = self.page();
            let heard = page.pick.heard_last(&record);
            if page.pick.is_sending(&record) || heard <= page.heard {
                return;
            }
            page.heard = heard;
            let queued = page.pick.take_all_queued(&record);
            queued.map(|queued| FfiPickQueued::new(queued, page.transfers.clone()))
        };
        self.listener.on_answered(queued);
    }

    /// The listener opens the page once more, maybe with what the server `found` since.
    fn opens_again(self: &Arc<Self>, found: Option<(String, Vec<DownloadableGroup>)>) {
        let has_nothing = self.change(|pick, _| {
            if let Some((search_id, groups)) = found {
                pick.show_found(&search_id, groups);
            }
            let has_nothing = pick.has_nothing();
            if has_nothing {
                pick.search_anew();
            }
            has_nothing
        });
        self.comes_into_sight(true);
        if has_nothing {
            self.search(SearchFor::Page);
        }
    }

    /// The page is shown, or put away.
    fn comes_into_sight(self: &Arc<Self>, in_sight: bool) {
        self.in_sight.store(in_sight, Ordering::Relaxed);
        if in_sight {
            self.check();
        }
    }

    /// A song that failed since can be sent again, which only the server can say. The listener may
    /// have a folder by now.
    fn check(self: &Arc<Self>) {
        locked(&self.session.record).check(self.now());
        // Nobody followed Transfers while no page was in sight.
        locked(&self.session.looks).anew = true;
        self.look();
        self.watch();
        self.check_folder();
    }

    /// Looks at Transfers and at the clock each second while a page waits for either, and asks the
    /// server for the answers that never came.
    fn watch(self: &Arc<Self>) {
        let session = self.session.clone();
        {
            let mut looks = locked(&session.looks);
            if looks.running || !session.waits(self.now()) {
                return;
            }
            looks.running = true;
        }
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                // Any page can look for all of them.
                let page = session.pages().pop();
                if let Some(page) = &page {
                    page.look();
                }
                let mut looks = locked(&session.looks);
                looks.running = page.is_some_and(|page| session.waits(page.now()));
                if !looks.running {
                    return;
                }
            }
        });
    }

    /// Tells of nothing unless there is news.
    fn look(self: &Arc<Self>) {
        let (now, session) = (self.now(), &self.session);
        let is_seen = session.is_any_in_sight();
        let (is_news, questions) = {
            let mut looks = locked(&session.looks);
            let mut record = locked(&session.record);
            let mut transfers = locked(&self.transfers);
            let has_changed = transfers.has_changed().unwrap_or(false);
            let known = transfers.borrow_and_update();
            if has_changed && is_seen {
                record.transfers_changed(now);
            }
            let mut is_news = false;
            if (has_changed || looks.anew) && (is_seen || record.is_unsure()) {
                looks.anew = false;
                let rows = || known.cards.iter().flat_map(|card| &card.rows);
                is_news = record.compare_with_transfers(rows(), now);
                is_news |= record.sees_others(rows());
            }
            (is_news, record.ask(now))
        };
        self.on_news(is_news);
        for page in session.pages() {
            let shown = now - LOOK.as_millis() as i64;
            let counts_down = {
                let record = locked(&session.record);
                let counts_down = page.page().pick.counts_down(&record, shown);
                counts_down
            };
            if counts_down {
                page.listener.on_changed();
            }
        }
        if !questions.is_empty() {
            self.ask_what_became_of(questions);
        }
    }

    /// One after the other: there is a question for each search something was sent from.
    fn ask_what_became_of(self: &Arc<Self>, questions: Vec<Unanswered>) {
        let (this, server) = (Arc::downgrade(self), self.server.clone());
        self.runtime.spawn(async move {
            let Some(server) = server else { return };
            for asked in questions {
                let Ok(states) = server.sent(&asked.search_id, &asked.files).await else {
                    continue;
                };
                let Some(this) = this.upgrade() else { return };
                let now = this.now();
                let is_news = locked(&this.session.record).told(&asked, &states, now);
                this.on_news(is_news);
            }
        });
    }

    /// The record was changed, if there was news.
    fn on_news(self: &Arc<Self>, is_news: bool) {
        if is_news {
            self.session.hear(|_| {});
            self.settle();
        }
    }

    // Another source

    fn choose_other_source(self: &Arc<Self>) {
        let must_search = self.change(|pick, record| {
            let must_search = pick.choose_other_source(record);
            if must_search {
                pick.search_opened(SearchFor::OtherSource);
            }
            must_search
        });
        if must_search {
            self.search(SearchFor::OtherSource);
        }
    }
}

/// The names Transfers may know the songs of `request` by that were not refused.
fn transfers_of(request: &SendRequest, answer: &SendAnswer) -> Vec<String> {
    let lines = match answer {
        Ok(lines) => lines.as_slice(),
        Err(Some(_)) => return Vec::new(),
        Err(None) => &[],
    };
    let ids = request.items.iter().map(|item| &item.id);
    let unanswered = ids.filter(|id| !lines.iter().any(|line| line.item == **id));
    (lines.iter())
        .filter(|line| !matches!(line.status, EnqueueStatus::Failed(_)))
        .flat_map(|line| [&line.id, &line.item])
        .chain(unanswered)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests;
