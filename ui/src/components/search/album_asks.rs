//! Albums asked for with one press. One place knows how far each of them is, so a row, a page and a
//! menu show the same and never ask twice.

use std::collections::HashMap;

use dioxus::prelude::*;
use shared::download::{
    AutoDownloadEvent, DownloadProgress, DownloadState, DownloadableGroup, ManualReason,
};
use shared::metadata::CatalogAlbum;
use shared::search_norm::canonical_album_key;
use shared::transfers::problem;

use super::catalog_view::{is_running, percent_of, CatalogState};
use super::{CatalogSlot, Pending, PickMessage, PickNotice};
use crate::i18n::active_translator;
use crate::{failure_code_message, problem_text, sleep_ms};

/// By then the files of an album that was sent are among the transfers.
const LISTED_AFTER_MS: u32 = 5_000;
/// Events wait here for the answer that names their batch.
const MAX_EARLY: usize = 32;

#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// The server looks for a source.
    Asked,
    /// It has found one, and the files are not among the transfers yet.
    Coming,
    /// From here on only the transfers know more.
    Sent,
    /// None of the sources is clearly the right one.
    Choose {
        search_id: String,
        found: Vec<DownloadableGroup>,
    },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Ask {
    turn: u64,
    title: String,
    batch: Option<String>,
    step: Step,
}

/// Belongs to the shell, so an answer counts after Search was left.
#[derive(Clone, Copy, PartialEq)]
pub struct AlbumAsks {
    asks: Signal<HashMap<String, Ask>>,
    turns: CopyValue<u64>,
    early: CopyValue<Vec<AutoDownloadEvent>>,
    notice: PickNotice,
    send: Callback<CatalogAlbum, Pending<Result<String, String>>>,
    run: Callback<Pending<()>>,
}

/// `send` asks the server for an album and answers with its batch, or with why it was refused.
/// `said` is what the server tells about automatic downloads and is emptied here.
pub fn use_album_asks_provider(
    notice: PickNotice,
    send: Callback<CatalogAlbum, Pending<Result<String, String>>>,
    mut said: Signal<Vec<AutoDownloadEvent>>,
) -> AlbumAsks {
    let asks = use_signal(HashMap::new);
    let turns = use_hook(|| CopyValue::new(0));
    let early = use_hook(|| CopyValue::new(Vec::new()));
    let run = use_callback(|task: Pending<()>| {
        spawn(task);
    });
    let albums = use_context_provider(|| AlbumAsks {
        asks,
        turns,
        early,
        notice,
        send,
        run,
    });
    use_effect(move || {
        if !said.read().is_empty() {
            let events = std::mem::take(&mut *said.write());
            events.into_iter().for_each(|event| albums.hear(event));
        }
    });
    albums
}

pub fn use_album_asks() -> AlbumAsks {
    use_context()
}

impl AlbumAsks {
    /// What the slot of an album shows, given everything among the transfers.
    pub fn state<'a>(
        self,
        album: &CatalogAlbum,
        transfers: impl Iterator<Item = &'a DownloadProgress> + Clone,
    ) -> CatalogState {
        let asks = self.asks.read();
        album_state(asks.get(&album.id), transfers, &album.title)
    }

    /// Asks once, however many times it is called before the album is there.
    pub fn get(self, album: CatalogAlbum) {
        let id = album.id.clone();
        let waits = |ask: &Ask| matches!(ask.step, Step::Asked | Step::Coming);
        if self.asks.peek().get(&id).is_some_and(waits) {
            return;
        }
        let mut turns = self.turns;
        *turns.write() += 1;
        let turn = *turns.peek();
        let mut asks = self.asks;
        asks.write().insert(
            id.clone(),
            Ask {
                turn,
                title: album.title.clone(),
                batch: None,
                step: Step::Asked,
            },
        );
        self.run.call(Box::pin(async move {
            let answer = self.send.call(album).await;
            // It was let go in the meantime.
            if self.asks.peek().get(&id).is_none_or(|ask| ask.turn != turn) {
                return;
            }
            match answer {
                Ok(batch) => {
                    if let Some(ask) = asks.write().get_mut(&id) {
                        ask.batch = Some(batch.clone());
                    }
                    let mut early = self.early;
                    let (own, others) = std::mem::take(&mut *early.write())
                        .into_iter()
                        .partition(|event| event.batch_id() == batch);
                    early.set(others);
                    let own: Vec<AutoDownloadEvent> = own;
                    own.into_iter().for_each(|event| self.hear(event));
                }
                Err(why) => self.fail(&id, why),
            }
        }));
    }

    /// Takes what the server says about its search for an album.
    pub fn hear(self, event: AutoDownloadEvent) {
        let asked = (self.asks.peek().iter())
            .find(|(_, ask)| ask.batch.as_deref() == Some(event.batch_id()))
            .map(|(id, ask)| (id.clone(), ask.title.clone()));
        let Some((id, title)) = asked else {
            let mut early = self.early;
            let mut early = early.write();
            if early.len() == MAX_EARLY {
                early.remove(0);
            }
            early.push(event);
            return;
        };
        let t = active_translator();
        match event {
            AutoDownloadEvent::Searching { .. } | AutoDownloadEvent::ScoringResults { .. } => {}
            AutoDownloadEvent::PickedSource {
                quality,
                track_count,
                ..
            } => {
                let count = (track_count > 1).then(|| t.player_track_count(track_count as u64));
                let quality = Some(quality).filter(|quality| !quality.trim().is_empty());
                let detail: Vec<String> = count.into_iter().chain(quality).collect();
                self.coming(&id, &title, detail.join(" · "));
            }
            AutoDownloadEvent::Downloading { .. } => self.coming(&id, &title, String::new()),
            AutoDownloadEvent::FallbackToManual {
                search_id,
                results,
                reason,
                ..
            } => {
                let why = match reason {
                    ManualReason::NoConfidentMatch => t.search_toast_no_match(&title),
                    ManualReason::LossyOnly { backend } => {
                        t.search_toast_lossy_only(shared::backends::name(&backend), &title)
                    }
                    ManualReason::IncompleteAlbum { found, expected } => {
                        t.search_toast_incomplete(u64::from(expected), found, &title)
                    }
                };
                let found = results;
                self.set(&id, Step::Choose { search_id, found });
                self.tell(why, false, None);
            }
            AutoDownloadEvent::Failed { failure, .. } => {
                self.fail(&id, failure_code_message(failure.code, t).to_string());
            }
        }
    }

    /// The sources that were found for an album that waits for a choice.
    pub fn found(self, id: &str) -> Option<(String, Vec<DownloadableGroup>)> {
        match &self.asks.peek().get(id)?.step {
            Step::Choose { search_id, found } => Some((search_id.clone(), found.clone())),
            _ => None,
        }
    }

    /// The listener has sent it from a page of sources, so nothing is left to choose.
    pub fn sent(self, id: &str) {
        let mut asks = self.asks;
        if asks.peek().contains_key(id) {
            asks.write().remove(id);
        }
    }

    /// What one server was asked for says nothing about another.
    pub fn forget(self) {
        let mut asks = self.asks;
        let mut early = self.early;
        asks.write().clear();
        early.write().clear();
    }

    fn set(self, id: &str, step: Step) {
        let mut asks = self.asks;
        if let Some(ask) = asks.write().get_mut(id) {
            ask.step = step;
        };
    }

    fn coming(self, id: &str, title: &str, detail: String) {
        let mut asks = self.asks;
        let turn = match self.asks.peek().get(id) {
            Some(ask) if ask.step == Step::Asked => ask.turn,
            // It is told once.
            _ => return,
        };
        self.set(id, Step::Coming);
        let text = active_translator().search_queued_item_download(title);
        self.tell(text, true, Some(detail).filter(|detail| !detail.is_empty()));
        let id = id.to_string();
        self.run.call(Box::pin(async move {
            sleep_ms(LISTED_AFTER_MS).await;
            if let Some(ask) = asks.write().get_mut(&id) {
                if ask.turn == turn && ask.step == Step::Coming {
                    ask.step = Step::Sent;
                }
            }
        }));
    }

    fn fail(self, id: &str, why: String) {
        let title = self.asks.peek().get(id).map(|ask| ask.title.clone());
        let title = title.unwrap_or_default();
        self.set(id, Step::Failed(why.clone()));
        let text = active_translator().search_auto_download_failed(&title);
        self.tell(text, false, Some(why));
    }

    fn tell(self, text: String, queued: bool, detail: Option<String>) {
        self.notice.show(PickMessage {
            text,
            all_queued: queued,
            detail,
            transfers: queued,
            opened_for: None,
        });
    }
}

fn album_state<'a>(
    ask: Option<&Ask>,
    transfers: impl Iterator<Item = &'a DownloadProgress> + Clone,
    title: &str,
) -> CatalogState {
    let batch = ask.and_then(|ask| ask.batch.as_deref());
    let label = canonical_album_key(title);
    let rows = transfers.filter(|row| match batch {
        Some(batch) => row.batch_id.as_deref() == Some(batch),
        // It was asked for on another device, or from a page of sources.
        None => {
            let named = || row.batch_label.as_deref().map(canonical_album_key);
            is_running(row) && !label.is_empty() && named().as_ref() == Some(&label)
        }
    });
    if rows.clone().any(is_running) {
        return (CatalogSlot::Getting { percent: percent_of(rows) }, None);
    }
    match ask.map(|ask| &ask.step) {
        Some(Step::Choose { .. }) => return (CatalogSlot::Choose, None),
        Some(Step::Failed(why)) => return (CatalogSlot::Failed, Some(why.clone())),
        Some(Step::Asked | Step::Coming) if rows.clone().next().is_none() => {
            return (CatalogSlot::Getting { percent: None }, None);
        }
        _ => {}
    }
    // What has come can play. Transfers knows about the rest.
    if rows.clone().any(|row| row.state == DownloadState::Imported) {
        return (CatalogSlot::Ready, None);
    }
    match rows.clone().next() {
        None => (CatalogSlot::Get, None),
        Some(_) => {
            let why = (rows.clone().find(|row| row.state != DownloadState::Cancelled))
                .map(|row| problem_text(active_translator(), problem(row)).to_string());
            (CatalogSlot::Failed, why)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::search::{bare_album, use_pick_notice};
    use crate::components::simple::settle;
    use futures::channel::oneshot;
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use shared::metadata::CatalogProvider;
    use std::cell::RefCell;

    type Answer = Result<String, String>;

    thread_local! {
        static SENT: RefCell<Vec<oneshot::Sender<Answer>>> = const { RefCell::new(Vec::new()) };
        static ASKS: RefCell<Option<AlbumAsks>> = const { RefCell::new(None) };
    }

    fn album(title: &str) -> CatalogAlbum {
        let id = format!("deezer:album:{title}");
        bare_album(id, title.into(), "Static Harbor".into(), CatalogProvider::Deezer)
    }

    fn app() -> Element {
        let notice = use_pick_notice();
        let send = use_callback(|_| -> Pending<Answer> {
            let (tx, rx) = oneshot::channel();
            SENT.with_borrow_mut(|sent| sent.push(tx));
            Box::pin(async move { rx.await.unwrap_or(Err("gone".into())) })
        });
        let asks = use_album_asks_provider(notice, send, use_signal(Vec::new));
        ASKS.set(Some(asks));
        let (slot, why) = asks.state(&album("Driftwood Codes"), std::iter::empty());
        let told = notice.message().map(|message| (message.text, message.detail));
        rsx! { "{slot:?} {why:?} {told:?}" }
    }

    fn start() -> VirtualDom {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dom
    }

    fn with(dom: &mut VirtualDom, act: impl FnOnce(AlbumAsks)) -> String {
        let asks = ASKS.with_borrow(|asks| asks.expect("mounted"));
        dom.in_scope(ScopeId::APP, || act(asks));
        settle(dom);
        dioxus_ssr::render(dom).replace("&#34;", "\"")
    }

    fn answer(dom: &mut VirtualDom, answer: Answer) -> String {
        let tx = SENT.with_borrow_mut(|sent| sent.remove(0));
        let _ = tx.send(answer);
        settle(dom);
        dioxus_ssr::render(dom).replace("&#34;", "\"")
    }

    fn row(batch: &str, state: DownloadState, size: u64, come: u64) -> DownloadProgress {
        serde_json::from_value::<DownloadProgress>(serde_json::json!({
            "id": format!("{batch}-{size}"), "source": "archive", "item": "Tidal Memory",
            "size": size, "transferred": come, "state": state, "percent": 0.0, "error": null,
            "batch_id": batch, "batch_label": "Driftwood Codes",
        }))
        .expect("a transfer")
    }

    #[tokio::test]
    async fn an_album_is_asked_for_once_from_wherever_it_is_pressed() {
        let mut dom = start();
        let shown = with(&mut dom, |asks| {
            asks.get(album("Driftwood Codes"));
            asks.get(album("Driftwood Codes"));
        });
        assert!(shown.starts_with("Getting"), "{shown}");
        assert_eq!(SENT.with_borrow(Vec::len), 1);
        answer(&mut dom, Ok("batch-1".into()));
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        assert_eq!(SENT.with_borrow(Vec::len), 0, "the server still looks for a source");
    }

    #[tokio::test]
    async fn an_event_that_comes_before_its_answer_counts() {
        let mut dom = start();
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        let shown = with(&mut dom, |asks| {
            asks.hear(AutoDownloadEvent::Failed {
                batch_id: "batch-1".into(),
                failure: Failure::new(
                    FailureCode::SearchNoResults,
                    Stage::SourceSearch,
                    RetryAdvice::SameSourceLater,
                    "raw words",
                ),
            });
        });
        assert!(shown.starts_with("Getting"), "{shown}");
        let shown = answer(&mut dom, Ok("batch-1".into()));
        assert!(shown.starts_with("Failed Some(\"No matching files were found.\")"), "{shown}");
        assert!(shown.contains("Driftwood Codes"), "the message names it: {shown}");
        // Retry asks again.
        let shown = with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        assert!(shown.starts_with("Getting"), "{shown}");
        assert_eq!(SENT.with_borrow(Vec::len), 1);
        assert!(answer(&mut dom, Err("Offline".into())).starts_with("Failed Some(\"Offline\")"));
    }

    #[tokio::test]
    async fn sources_that_need_a_choice_wait_in_the_row() {
        let mut dom = start();
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        answer(&mut dom, Ok("batch-1".into()));
        let shown = with(&mut dom, |asks| {
            asks.hear(AutoDownloadEvent::FallbackToManual {
                batch_id: "batch-1".into(),
                search_id: "search-1".into(),
                results: Vec::new(),
                best_score: 0.4,
                threshold: 0.7,
                reason: ManualReason::NoConfidentMatch,
            });
            assert_eq!(asks.found("deezer:album:Driftwood Codes"), Some(("search-1".into(), vec![])));
        });
        assert!(shown.starts_with("Choose"), "{shown}");
        let shown = with(&mut dom, |asks| asks.sent("deezer:album:Driftwood Codes"));
        assert!(shown.starts_with("Get "), "{shown}");
    }

    #[test]
    fn the_files_of_an_album_say_how_far_it_is() {
        use DownloadState::{Cancelled, Imported, InProgress, Queued};
        let ask = |step| Ask {
            turn: 1,
            title: "Driftwood Codes".into(),
            batch: Some("b1".into()),
            step,
        };
        let sent = ask(Step::Sent);
        let slot = |rows: &[DownloadProgress], ask: Option<&Ask>| {
            album_state(ask, rows.iter(), "Driftwood Codes").0
        };
        let half = [row("b1", InProgress, 100, 50), row("b1", Queued, 300, 0)];
        assert_eq!(slot(&half, Some(&sent)), CatalogSlot::Getting { percent: Some(12) });
        // Another device asked for it.
        let theirs = [row("b2", InProgress, 100, 50)];
        assert_eq!(slot(&theirs, None), CatalogSlot::Getting { percent: Some(50) });
        assert_eq!(slot(&theirs, Some(&sent)), CatalogSlot::Get);
        let part = [row("b1", Imported, 100, 100), row("b1", Cancelled, 100, 0)];
        assert_eq!(slot(&part, Some(&sent)), CatalogSlot::Ready);
        assert_eq!(slot(&part, Some(&ask(Step::Asked))), CatalogSlot::Ready);
        let none = [row("b1", Cancelled, 100, 0)];
        assert_eq!(slot(&none, Some(&sent)), CatalogSlot::Failed);
        let lost = [none[0].clone(), row("b1", DownloadState::Failed("raw words".into()), 100, 0)];
        let why = album_state(Some(&sent), lost.iter(), "Driftwood Codes").1;
        assert_eq!(why.as_deref(), Some("The download did not finish"));
        assert_eq!(slot(&[], Some(&sent)), CatalogSlot::Get);
        assert_eq!(slot(&[], Some(&ask(Step::Asked))), CatalogSlot::Getting { percent: None });
    }
}
