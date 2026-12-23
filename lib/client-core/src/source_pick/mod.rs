//! Runs the searches and the requests behind the Download options page of the Android app.

mod ffi;

use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use shared::download::{
    DownloadQuery, DownloadableGroup, EnqueueStatus, QueuedDownload, SearchState,
};
use shared::failure::Failure;
use shared::source_pick::{services_to_ask, PickView, SearchFor, SendRequest, SourcePick};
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
    watching: bool,
}

/// One page. It outlives the sheet that shows it, and ends once nobody holds it.
struct Controller {
    page: Mutex<Page>,
    /// None in offline-only mode.
    server: Option<SourcesClient>,
    transfers: watch::Receiver<TransferSnapshot>,
    runtime: Handle,
    listener: Box<dyn SourcePickListener>,
}

fn clock() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Controller {
    fn open(
        query: DownloadQuery,
        found: Option<(String, Vec<DownloadableGroup>)>,
        among: Vec<String>,
        server: Option<SourcesClient>,
        transfers: watch::Receiver<TransferSnapshot>,
        runtime: Handle,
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
                watching: false,
            }),
            server,
            transfers,
            runtime,
            listener,
        });
        this.check_folder();
        if must_search {
            this.search(SearchFor::Page);
        }
        this
    }

    fn page(&self) -> MutexGuard<'_, Page> {
        self.page
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn view(&self) -> PickView {
        self.page().pick.view(clock())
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
                    Some(server) if among.is_empty() => server.services().await.unwrap_or_default(),
                    _ => among,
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
            let asked = services_to_ask(on.iter().map(String::as_str), takes_lossy, direct);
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
            });
            if done {
                return Some(());
            }
            tokio::time::sleep(POLL).await;
        }
    }

    fn whose(&self) -> SearchFor {
        match self.view().other_source {
            Some(_) => SearchFor::OtherSource,
            None => SearchFor::Page,
        }
    }

    fn ask_again(self: &Arc<Self>, service: String) {
        let whose = self.whose();
        self.change(|page| page.pick.search_started(whose, [service.as_str()]));
        self.ask(whose, service);
    }

    fn search_again(self: &Arc<Self>) {
        let whose = self.whose();
        self.change(|page| page.pick.search_opened(whose));
        self.search(whose);
    }

    // Sending

    fn send(
        self: &Arc<Self>,
        requests: impl FnOnce(&mut SourcePick, &TransferSnapshot) -> Vec<SendRequest>,
    ) {
        let known = self.transfers.borrow().clone();
        for request in self.change(|page| requests(&mut page.pick, &known)) {
            // Held until the answer is there, also when the page is left meanwhile.
            let this = self.clone();
            self.runtime.spawn(async move {
                let answer = match &this.server {
                    Some(server) => server.queue(&request.search_id, &request.items).await,
                    None => Err(None),
                };
                let done = this.change(|page| {
                    page.transfers.extend(transfers_of(&request, &answer));
                    page.pick.answered(&request, answer, clock());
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
        let queued = {
            let mut page = self.page();
            let queued = page.pick.take_all_queued();
            queued.map(|queued| FfiPickQueued::new(queued, page.transfers.clone()))
        };
        self.listener.on_answered(queued);
        self.watch();
    }

    /// Looks at Transfers each second, and at the clock, while a song waits for either.
    fn watch(self: &Arc<Self>) {
        {
            let mut page = self.page();
            if page.watching || !page.pick.waits(clock()) {
                return;
            }
            page.watching = true;
        }
        let this = Arc::downgrade(self);
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                let Some(this) = this.upgrade() else { return };
                let known = this.transfers.borrow().clone();
                let (changed, waits) = this.change(|page| {
                    let rows = known.cards.iter().flat_map(|card| &card.rows);
                    let now = clock();
                    let is_live = known.freshness.allows_changes();
                    let changed = (page.pick).compare_with_transfers(rows, is_live, now);
                    page.watching = page.pick.waits(now);
                    (changed, page.watching)
                });
                if changed {
                    this.settle();
                }
                if !waits {
                    return;
                }
            }
        });
    }

    // Another source

    fn choose_other_source(self: &Arc<Self>) {
        let must_search = self.change(|page| {
            let none_found = page.pick.choose_other_source();
            if none_found {
                page.pick.search_opened(SearchFor::OtherSource);
            }
            none_found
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
