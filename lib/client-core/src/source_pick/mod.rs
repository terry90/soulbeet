//! Runs the searches and the requests behind the Download options page of the Android app.

mod ffi;

use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use shared::download::{
    DownloadProgress, DownloadQuery, DownloadableGroup, EnqueueStatus, QueuedDownload, SearchState,
};
use shared::failure::Failure;
use shared::source_pick::{
    services_to_ask, BarAction, PickView, Presses, SearchFor, SendRequest, SourcePick, Unanswered,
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
    watching: bool,
    /// There are songs to look for in Transfers that were not there the last time.
    looks_anew: bool,
}

/// Every page of one app. A song that is sent from one of them is not sent again from another.
#[derive(Clone, Default)]
pub(crate) struct Pages(Arc<Mutex<Vec<Weak<Controller>>>>);

impl Pages {
    fn add(&self, page: &Arc<Controller>) {
        locked(&self.0).push(Arc::downgrade(page));
    }

    fn all(&self) -> Vec<Arc<Controller>> {
        let mut pages = locked(&self.0);
        pages.retain(|page| page.strong_count() > 0);
        pages.iter().filter_map(Weak::upgrade).collect()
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
    pages: Pages,
    runtime: Handle,
}

/// One page. It outlives the sheet that shows it, and ends once nobody holds it.
struct Controller {
    page: Mutex<Page>,
    /// None in offline-only mode.
    server: Option<SourcesClient>,
    transfers: Mutex<watch::Receiver<TransferSnapshot>>,
    pages: Pages,
    runtime: Handle,
    listener: Box<dyn SourcePickListener>,
    /// How far a test is ahead of the time.
    #[cfg(test)]
    ahead_ms: std::sync::atomic::AtomicI64,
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
        let mut pick = match found {
            Some((search_id, groups)) => SourcePick::with_found(&search_id, groups),
            None => {
                let mut pick = SourcePick::default();
                pick.search_opened(SearchFor::Page);
                pick
            }
        };
        for other in app.pages.all() {
            pick.take_in(&other.page().pick.on_their_way());
        }
        let this = Arc::new(Self {
            page: Mutex::new(Page {
                pick,
                query,
                among,
                transfers: Vec::new(),
                presses: Presses::default(),
                watching: false,
                looks_anew: true,
            }),
            server: app.server,
            transfers: Mutex::new(app.transfers),
            pages: app.pages,
            runtime: app.runtime,
            listener,
            #[cfg(test)]
            ahead_ms: Default::default(),
        });
        this.pages.add(&this);
        this.watch();
        this.check_folder();
        if must_search {
            this.search(SearchFor::Page);
        }
        this
    }

    fn now(&self) -> i64 {
        let now = chrono::Utc::now().timestamp_millis();
        #[cfg(test)]
        let now = now + self.ahead_ms.load(std::sync::atomic::Ordering::Relaxed);
        now
    }

    fn page(&self) -> MutexGuard<'_, Page> {
        locked(&self.page)
    }

    fn view(&self) -> PickView {
        self.page().pick.view(self.now())
    }

    /// Does `change`, then tells of it with nothing locked.
    fn change<T>(&self, change: impl FnOnce(&mut Page) -> T) -> T {
        let changed = change(&mut self.page());
        self.listener.on_changed();
        changed
    }

    fn check_folder(self: &Arc<Self>) {
        let (this, server) = (Arc::downgrade(self), self.server.clone());
        self.runtime.spawn(async move {
            let Some(server) = server else { return };
            if let (Ok(false), Some(this)) = (server.has_folder().await, this.upgrade()) {
                this.change(|page| page.pick.set_folder_missing(true));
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
            this.change(|page| {
                page.pick.set_left_out(asked.left_out);
                (page.pick).search_started(whose, asked.services.iter().map(String::as_str));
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
                    this.change(|page| page.pick.search_failed(whose, &service));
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
            let page = this.page();
            match whose {
                SearchFor::Page => page.query.clone(),
                SearchFor::OtherSource => page.pick.other_source_query(&page.query)?,
            }
        };
        let search_id = server.start_search(&query.backend(service)).await.ok()?;
        loop {
            let found = server.poll_search(&search_id).await.ok()?;
            let done = found.state != SearchState::InProgress;
            this.upgrade()?.change(|page| {
                (page.pick).search_found(whose, service, &search_id, found.groups, done);
                if found.state == SearchState::TimedOut {
                    page.pick.search_timed_out(whose, service);
                }
            });
            if done {
                return Some(());
            }
            tokio::time::sleep(POLL).await;
        }
    }

    fn ask_again(self: &Arc<Self>, service: String) {
        let whose = self.change(|page| {
            let whose = page.pick.asked_last();
            page.pick.search_started(whose, [service.as_str()]);
            whose
        });
        self.ask(whose, service);
    }

    fn search_again(self: &Arc<Self>) {
        let whose = self.change(|page| {
            let whose = page.pick.searches_for();
            page.pick.search_opened(whose);
            whose
        });
        self.search(whose);
    }

    // Sending

    /// Whether a press on the bar counts. Told of every one, also where the button is locked.
    fn takes_press(&self, action: BarAction) -> bool {
        let now = self.now();
        self.page().presses.takes(action, now)
    }

    fn download(self: &Arc<Self>) {
        self.send(|pick, now, listed| pick.send_ticked(now, listed));
    }

    fn retry(self: &Arc<Self>) {
        self.send(|pick, now, listed| pick.retry(now, listed));
    }

    fn listed(&self) -> Vec<DownloadProgress> {
        let transfers = locked(&self.transfers);
        let known = transfers.borrow();
        let rows = known.cards.iter().flat_map(|card| &card.rows);
        rows.cloned().collect()
    }

    fn send(
        self: &Arc<Self>,
        requests: impl FnOnce(&mut SourcePick, i64, &[DownloadProgress]) -> Vec<SendRequest>,
    ) {
        let (now, listed) = (self.now(), self.listed());
        let requests = self.change(|page| requests(&mut page.pick, now, &listed));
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
                let now = this.now();
                let done = this.change(|page| {
                    page.transfers.extend(transfers_of(&request, &answer));
                    page.pick.answered(&request, answer, now);
                    !page.pick.is_sending()
                });
                if done {
                    this.settle();
                }
            });
        }
    }

    /// Says what came of it, or waits for what may still change.
    fn settle(self: &Arc<Self>) {
        self.tell_the_others();
        let queued = {
            let mut page = self.page();
            page.looks_anew = true;
            let queued = page.pick.take_all_queued();
            queued.map(|queued| FfiPickQueued::new(queued, page.transfers.clone()))
        };
        self.listener.on_answered(queued);
        self.watch();
    }

    /// Lets every other page know which songs must not be sent again.
    fn tell_the_others(self: &Arc<Self>) {
        let songs = self.page().pick.on_their_way();
        if songs.is_empty() {
            return;
        }
        for other in self.pages.all() {
            if Arc::ptr_eq(self, &other) {
                continue;
            }
            let is_new = {
                let mut page = other.page();
                let is_new = page.pick.take_in(&songs);
                page.looks_anew |= is_new;
                is_new
            };
            if is_new {
                other.listener.on_changed();
                other.watch();
            }
        }
    }

    /// The listener opens the page once more. A song that failed since can be sent again, which
    /// the server has to say.
    fn opened_again(self: &Arc<Self>) {
        let now = self.now();
        self.page().pick.check_again(now);
        self.look();
        self.watch();
    }

    /// Looks at Transfers and at the clock each second while a song waits for either, and asks the
    /// server for the answers that never came.
    fn watch(self: &Arc<Self>) {
        let now = self.now();
        {
            let mut page = self.page();
            if page.watching || !page.pick.waits(now) {
                return;
            }
            page.watching = true;
        }
        let this = Arc::downgrade(self);
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                let Some(this) = this.upgrade() else { return };
                this.look();
                let now = this.now();
                let mut page = this.page();
                page.watching = page.pick.waits(now);
                if !page.watching {
                    return;
                }
            }
        });
    }

    /// Tells of nothing unless there is news.
    fn look(self: &Arc<Self>) {
        let now = self.now();
        let (is_news, asked) = {
            let mut page = self.page();
            let mut transfers = locked(&self.transfers);
            let has_changed = page.looks_anew || transfers.has_changed().unwrap_or(false);
            let is_news = has_changed && page.pick.is_unsure() && {
                page.looks_anew = false;
                let known = transfers.borrow_and_update();
                let rows = known.cards.iter().flat_map(|card| &card.rows);
                page.pick.compare_with_transfers(rows, now)
            };
            (is_news, page.pick.ask(now))
        };
        if is_news {
            self.listener.on_changed();
            self.settle();
        } else if self.page().pick.counts_down(now - LOOK.as_millis() as i64) {
            self.listener.on_changed();
        }
        for asked in asked {
            self.ask_what_became_of(asked);
        }
    }

    fn ask_what_became_of(self: &Arc<Self>, asked: Unanswered) {
        let (this, server) = (Arc::downgrade(self), self.server.clone());
        self.runtime.spawn(async move {
            let Some(server) = server else { return };
            let Ok(states) = server.sent(&asked.search_id, &asked.files).await else {
                return;
            };
            let Some(this) = this.upgrade() else { return };
            let now = this.now();
            if this.change(|page| page.pick.told(&asked, &states, now)) {
                this.settle();
            }
        });
    }

    // Another source

    fn choose_other_source(self: &Arc<Self>) {
        let must_search = self.change(|page| {
            let must_search = page.pick.choose_other_source();
            if must_search {
                page.pick.search_opened(SearchFor::OtherSource);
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
