//! The library imports of the account in the native apps: one list that follows the live
//! connection of the transfers.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::{Client, RequestBuilder};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use shared::download::ImportChoice;
use shared::failure::{is_from_a_proxy, Failure};
use shared::import_card::{ImportControl, ImportRefusal, OpenKind};
use shared::import_list::{
    ImportAnswer, ImportCall, ImportList, ImportRequest, ImportsView, Press, MOST_AT_ONCE,
};
use shared::library_import::{
    LibraryImportBatch, LibraryImportBatchDetail, LibraryImportItemStatus as ItemStatus,
    LibraryImportMode, LibraryScanPreview,
};
use shared::transfers::TransferRefusal;
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, watch, Notify, RwLock};

use crate::models::SoulbeetAuth;
use crate::transfers::{error_details, TransferEvent, TransferSnapshot, TransfersClient};

#[derive(Default)]
struct State {
    list: ImportList,
    /// Whose imports these are.
    account: Option<SoulbeetAuth>,
}

/// Why there is no answer that can be used.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    NoAnswer,
    /// What the server sent beside its refusal.
    Details(Value),
    Other,
}

impl Refused {
    /// The refusal as the server tells it, in a form that can be translated.
    pub fn failure(&self) -> Option<Failure> {
        match self {
            Self::Details(details) => serde_json::from_value(details.clone()).ok(),
            Self::NoAnswer | Self::Other => None,
        }
    }
}

impl From<Refused> for ImportRefusal {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::NoAnswer => Self::NoAnswer,
            Refused::Details(details) => Self::of(&details),
            Refused::Other => Self::Said(TransferRefusal::Other),
        }
    }
}

const BATCHES: &str = "/api/library-import/batches";

/// Clones share one list.
#[derive(Clone)]
pub struct LibraryImportsClient {
    http: Client,
    base_url: Option<String>,
    auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    runtime: Handle,
    opened: Instant,
    state: Arc<Mutex<State>>,
    view_tx: watch::Sender<ImportsView>,
    /// The time of the next change by itself may be another one now.
    changed: Arc<Notify>,
}

impl LibraryImportsClient {
    pub fn new(
        http: Client,
        base_url: Option<String>,
        auth: Arc<RwLock<Option<SoulbeetAuth>>>,
        runtime: Handle,
    ) -> Self {
        Self {
            http,
            base_url,
            auth,
            runtime,
            opened: Instant::now(),
            state: Arc::default(),
            view_tx: watch::channel(ImportsView::default()).0,
            changed: Arc::default(),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<ImportsView> {
        self.view_tx.subscribe()
    }

    pub fn view(&self) -> ImportsView {
        self.view_tx.borrow().clone()
    }

    /// Milliseconds on the clock of the list, which the clock of the device does not move.
    pub fn now_ms(&self) -> u64 {
        u64::try_from(self.opened.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Keeps the list in line with the live connection for as long as `transfers` lives.
    pub fn follow(&self, transfers: &TransfersClient) {
        let imports = self.clone();
        let snapshots = transfers.subscribe_snapshot();
        let events = transfers.subscribe_events();
        self.runtime.spawn(imports.run(snapshots, events));
    }

    async fn run(
        self,
        mut snapshots: watch::Receiver<TransferSnapshot>,
        mut events: broadcast::Receiver<TransferEvent>,
    ) {
        let mut was_connected = false;
        self.sign_in().await;
        loop {
            let left = {
                let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.list.changes_in(self.now_ms())
            };
            let changes_by_itself = async {
                match left {
                    Some(left) => tokio::time::sleep(Duration::from_millis(left)).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                changed = snapshots.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let is_connected = snapshots.borrow_and_update().connected;
                    if was_connected != is_connected {
                        was_connected = is_connected;
                        self.connection(is_connected, ImportList::opened).await;
                    }
                }
                event = events.recv() => match event {
                    Ok(TransferEvent::LibraryImport(event)) => {
                        self.change(|list, now| list.event(*event, now));
                    }
                    // The server sends it on every connection, also where one that ended was
                    // followed by the next too fast to be seen, and after events went missing.
                    Ok(TransferEvent::RevisionsSync { .. }) | Err(RecvError::Lagged(_)) => {
                        was_connected = snapshots.borrow().connected;
                        self.connection(was_connected, |list, _| list.connected()).await;
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => return,
                },
                () = self.changed.notified() => {}
                () = changes_by_itself => self.change(|_, _| ()),
            }
        }
    }

    async fn connection(&self, is_open: bool, open: fn(&mut ImportList, u64)) {
        if is_open {
            self.sign_in().await;
            self.change(open);
        } else {
            self.change(|list, now| list.disconnected(now));
        }
    }

    /// The account that is signed in now. The imports of another one are forgotten.
    pub async fn sign_in(&self) {
        let account = self.auth.read().await.clone();
        self.change_state(|state, now| {
            if state.account == account {
                return;
            }
            state.list.stop();
            if account.is_some() {
                state.list.start(now);
            }
            state.account = account;
        });
    }

    /// Whether the imports are on a screen. Only then their songs are read.
    pub fn show(&self, is_shown: bool) {
        self.change(|list, _| list.show(is_shown));
    }

    /// For listeners whose words come with the view, after their language changed.
    pub(crate) fn tell_again(&self) {
        self.view_tx.send_modify(|_| ());
    }

    pub fn refresh(&self) {
        self.change(|list, _| list.refresh());
    }

    /// What an import of this folder of the server, or of the library itself, would bring in.
    pub async fn scan(&self, source: Option<String>) -> Result<LibraryScanPreview, Refused> {
        let request = self.http.post(self.url("/api/library-import/scan")?);
        self.fetch(request.json(&json!({ "source_path": source })))
            .await
    }

    pub async fn start(
        &self,
        source: Option<String>,
        mode: LibraryImportMode,
    ) -> Result<LibraryImportBatch, Refused> {
        let request = self.http.post(self.url("/api/library-import/start")?);
        let asked = json!({ "source_path": source, "mode": mode });
        let batch: LibraryImportBatch = self.fetch(request.json(&asked)).await?;
        self.change(|list, now| list.started(batch.clone(), now));
        Ok(batch)
    }

    pub fn show_kind(&self, batch: &str, kind: OpenKind) {
        self.change(|list, _| list.show_kind(batch, kind));
    }

    /// To the song after the one shown, or the one before it.
    pub fn turn(&self, batch: &str, forward: bool) {
        self.change(|list, _| list.turn(batch, forward));
    }

    /// Reads the songs of an import that could not be loaded.
    pub fn read_again(&self, batch: &str) {
        self.change(|list, _| list.read_again(batch));
    }

    /// `held_ms` before now the finger or key of the press went down, here and below.
    pub async fn control(
        &self,
        batch: &str,
        control: ImportControl,
        held_ms: u64,
    ) -> Result<(), ImportRefusal> {
        let request =
            self.change(|list, now| list.control(batch, control, Press::new(now, held_ms)));
        self.ask(request).await
    }

    pub async fn import(
        &self,
        batch: &str,
        item: &str,
        choice: ImportChoice,
        held_ms: u64,
    ) -> Result<(), ImportRefusal> {
        let request = self.change(|list, now| {
            list.import(batch, item, choice.clone(), Press::new(now, held_ms))
        });
        (self.ask(request).await).map_err(|refusal| refusal.of_choice(&choice))
    }

    /// Takes a song off the list. No file is touched.
    pub async fn remove(
        &self,
        batch: &str,
        item: &str,
        held_ms: u64,
    ) -> Result<(), ImportRefusal> {
        let request = self.change(|list, now| list.remove(batch, item, Press::new(now, held_ms)));
        self.ask(request).await
    }

    /// Sends what the listener asked for, and goes on when nobody waits for the answer any more.
    async fn ask(&self, request: Option<ImportRequest>) -> Result<(), ImportRefusal> {
        let Some(request) = request else {
            return Ok(());
        };
        let imports = self.clone();
        (self.runtime)
            .spawn(async move { imports.answered(request).await })
            .await
            .unwrap_or(Err(ImportRefusal::NoAnswer))
    }

    fn change<T>(&self, change: impl FnOnce(&mut ImportList, u64) -> T) -> T {
        self.change_state(|state, now| change(&mut state.list, now))
    }

    fn change_state<T>(&self, change: impl FnOnce(&mut State, u64) -> T) -> T {
        let now = self.now_ms();
        let (result, requests) = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let result = change(&mut state, now);
            let requests = state.list.requests(now);
            let view = state.list.view(now);
            self.view_tx.send_if_modified(|shown| {
                let is_new = *shown != view;
                if is_new {
                    *shown = view;
                }
                is_new
            });
            (result, requests)
        };
        for request in requests {
            let imports = self.clone();
            self.runtime.spawn(async move {
                let _ = imports.answered(request).await;
            });
        }
        self.changed.notify_one();
        result
    }

    async fn answered(&self, request: ImportRequest) -> Result<(), ImportRefusal> {
        let answer = self.send(&request.call).await.map_err(ImportRefusal::from);
        self.change(|list, now| list.answer(&request, answer, now))
    }

    fn url(&self, path: &str) -> Result<String, Refused> {
        let base = self.base_url.as_deref().ok_or(Refused::NoAnswer)?;
        Ok(format!("{}{path}", base.trim_end_matches('/')))
    }

    async fn send(&self, call: &ImportCall) -> Result<ImportAnswer, Refused> {
        match call {
            ImportCall::List => {
                let request = self.http.get(self.url(BATCHES)?);
                self.fetch(request).await.map(ImportAnswer::List)
            }
            ImportCall::Songs {
                batch,
                kind,
                offset,
                limit,
            } => {
                (self.songs(batch, kind.status(), *offset, *limit).await).map(ImportAnswer::Detail)
            }
            ImportCall::Working { batch } => {
                let songs = self.songs(batch, ItemStatus::Importing, 0, MOST_AT_ONCE);
                songs.await.map(ImportAnswer::Detail)
            }
            ImportCall::Control { batch, control } => {
                let verb = match control {
                    ImportControl::Pause => "pause",
                    ImportControl::Resume => "resume",
                    ImportControl::Cancel => "cancel",
                };
                let path = format!("{BATCHES}/{batch}/{verb}");
                let request = self.http.post(self.url(&path)?);
                (self.fetch(request.json(&json!({}))).await)
                    .map(|batch| ImportAnswer::Batch(Box::new(batch)))
            }
            ImportCall::Resolve { item, action } => {
                let path = format!("/api/library-import/items/{item}/resolve");
                let request = self.http.post(self.url(&path)?);
                (self.fetch(request.json(&json!({ "action": action }))).await)
                    .map(ImportAnswer::Detail)
            }
        }
    }

    async fn songs(
        &self,
        batch: &str,
        status: ItemStatus,
        offset: u32,
        limit: u32,
    ) -> Result<Box<LibraryImportBatchDetail>, Refused> {
        let page = [
            ("status", status.as_str().to_string()),
            ("limit", limit.to_string()),
            ("offset", offset.to_string()),
        ];
        let request = self.http.get(self.url(&format!("{BATCHES}/{batch}"))?);
        self.fetch(request.query(&page)).await
    }

    async fn fetch<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, Refused> {
        let mut request = request.header("Accept", "application/json");
        if let Some(auth) = self.auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let lost = |error: reqwest::Error| {
            tracing::warn!("Library import request failed: {}", error.without_url());
            Refused::NoAnswer
        };
        let answer = request.send().await.map_err(lost)?;
        if answer.status().is_success() {
            return answer.json().await.map_err(lost);
        }
        let status = answer.status().as_u16();
        let body = answer.text().await.unwrap_or_default();
        tracing::warn!(status, "The server refused a library import request");
        Err(
            match error_details(&body).filter(|details| !details.is_null()) {
                Some(details) => Refused::Details(details),
                None if is_from_a_proxy(status) => Refused::NoAnswer,
                None => Refused::Other,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::ItemStatus as Item;
    use super::*;
    use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
    use axum::extract::{Path, Query, State as Shared};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use shared::download::DownloadEvent;
    use shared::failure::{FailureCode, RetryAdvice, Stage};
    use shared::import_card::Sent;
    use shared::import_list::ImportsLoad;
    use shared::library_import::{
        LibraryImportBatchStatus as Status, LibraryImportEvent, LibraryImportItem,
        LibraryImportOrigin,
    };
    use std::collections::HashMap;

    /// The songs of one import, and what was asked about them.
    struct Imports {
        songs: Vec<Item>,
        status: Status,
        asked: Vec<String>,
        refusal: Option<(StatusCode, String)>,
        /// Whether the proxy gives up on a song before the server is done with it.
        is_slow: bool,
        events: broadcast::Sender<Option<DownloadEvent>>,
    }

    impl Imports {
        fn batch(&self) -> LibraryImportBatch {
            let of = |status| self.songs.iter().filter(|song| **song == status).count() as u64;
            LibraryImportBatch {
                id: "one".into(),
                user_id: "u1".into(),
                target_folder_id: "f1".into(),
                target_path: "/music/library".into(),
                source_path: "/music/incoming".into(),
                mode: LibraryImportMode::TagAndOrganize,
                status: self.status,
                total_units: self.songs.len() as u64,
                total_files: self.songs.len() as u64,
                completed_units: self.songs.len() as u64 - of(Item::Pending),
                imported_units: of(Item::Imported),
                needs_decision_units: of(Item::NeedsDecision),
                skipped_units: of(Item::SkippedDuplicate),
                failed_units: of(Item::Failed),
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
                error: None,
                created_at: "2026-12-22 09:41:00".into(),
                updated_at: "2026-12-22 09:41:00".into(),
                finished_at: None,
            }
        }

        fn page(&self, status: Option<&str>) -> LibraryImportBatchDetail {
            let items: Vec<_> = (self.songs.iter().enumerate())
                .filter(|(_, song)| status.is_none_or(|status| song.as_str() == status))
                .map(|(seq, song)| LibraryImportItem {
                    id: format!("song-{seq}"),
                    batch_id: "one".into(),
                    seq: seq as u64,
                    source_path: format!("/music/incoming/{seq}.flac"),
                    display_name: format!("{seq}.flac"),
                    is_album_dir: false,
                    file_count: 1,
                    status: *song,
                    skip_kind: None,
                    failure: None,
                    choices: None,
                    updated_at: "2026-12-22 09:41:00".into(),
                })
                .collect();
            LibraryImportBatchDetail {
                batch: self.batch(),
                total_matching_items: items.len() as u64,
                items,
            }
        }
    }

    type Server = Arc<Mutex<Imports>>;

    /// Notes what was asked and answers with a refusal when there is one.
    fn answer<T: serde::Serialize>(
        server: &Server,
        headers: &HeaderMap,
        asked: String,
        reply: impl FnOnce(&mut Imports) -> Result<T, StatusCode>,
    ) -> Response {
        let mut imports = server.lock().unwrap();
        imports.asked.push(asked);
        if headers.get("cookie").is_none() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        match imports.refusal.clone() {
            Some(refusal) => refusal.into_response(),
            None => reply(&mut imports).map(Json).into_response(),
        }
    }

    async fn list(Shared(server): Shared<Server>, headers: HeaderMap) -> Response {
        answer(&server, &headers, "list".into(), |imports| {
            Ok(vec![imports.batch()])
        })
    }

    async fn songs(
        Shared(server): Shared<Server>,
        Query(page): Query<HashMap<String, String>>,
        headers: HeaderMap,
    ) -> Response {
        let status = page["status"].clone();
        let asked = format!("songs {status} {}", page["offset"]);
        answer(&server, &headers, asked, |imports| {
            Ok(imports.page(Some(&status)))
        })
    }

    async fn control(
        Shared(server): Shared<Server>,
        Path(verb): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        answer(&server, &headers, verb.clone(), |imports| {
            imports.status = match verb.as_str() {
                "pause" => Status::Paused,
                "resume" => Status::Running,
                _ => Status::Cancelled,
            };
            Ok(imports.batch())
        })
    }

    async fn resolve(
        Shared(server): Shared<Server>,
        Path(item): Path<String>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> Response {
        answer(
            &server,
            &headers,
            format!("{item} {}", body["action"]),
            |imports| {
                let seq: usize = item["song-".len()..].parse().unwrap();
                imports.songs[seq] = match imports.is_slow {
                    true => Item::Importing,
                    false => Item::Imported,
                };
                match imports.is_slow {
                    true => Err(StatusCode::GATEWAY_TIMEOUT),
                    false => Ok(imports.page(None)),
                }
            },
        )
    }

    async fn start(
        Shared(server): Shared<Server>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> Response {
        answer(&server, &headers, format!("start {body}"), |imports| {
            Ok(imports.batch())
        })
    }

    async fn updates(Shared(server): Shared<Server>, ws: WebSocketUpgrade) -> Response {
        let mut events = server.lock().unwrap().events.subscribe();
        ws.on_upgrade(|mut socket: WebSocket| async move {
            send(&mut socket, &hello()).await;
            send(&mut socket, &DownloadEvent::Snapshot(vec![])).await;
            // Nothing cuts the connection.
            while let Ok(Some(event)) = events.recv().await {
                send(&mut socket, &event).await;
            }
        })
    }

    async fn send(socket: &mut WebSocket, event: &DownloadEvent) {
        let text = serde_json::to_string(event).unwrap();
        let _ = socket.send(Message::Text(text.into())).await;
    }

    fn hello() -> DownloadEvent {
        DownloadEvent::Hello {
            build_id: "test".into(),
            server_epoch: "1".into(),
            revisions: shared::events::DomainRevisions::default(),
            checks_library: false,
        }
    }

    struct Fixture {
        server: Server,
        transfers: TransfersClient,
        imports: LibraryImportsClient,
        auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    }

    impl Fixture {
        async fn new(items: &[Item]) -> Self {
            let server = Arc::new(Mutex::new(Imports {
                songs: items.to_vec(),
                status: Status::Running,
                asked: vec![],
                refusal: None,
                is_slow: false,
                events: broadcast::channel(16).0,
            }));
            let app = Router::new()
                .route("/api/library-import/batches", get(list))
                .route("/api/library-import/batches/one", get(songs))
                .route("/api/library-import/batches/one/{verb}", post(control))
                .route("/api/library-import/items/{item}/resolve", post(resolve))
                .route("/api/library-import/start", post(start))
                .route("/api/downloads/updates", get(updates))
                .with_state(server.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await });

            let auth = Arc::new(RwLock::new(Some(SoulbeetAuth::SessionCookie("a".into()))));
            let http = crate::test_http_client();
            let transfers = TransfersClient::new(http.clone(), Some(base.clone()), auth.clone());
            let imports =
                LibraryImportsClient::new(http, Some(base), auth.clone(), Handle::current());
            imports.follow(&transfers);
            Self {
                server,
                transfers,
                imports,
                auth,
            }
        }

        async fn connected(songs: &[Item]) -> Self {
            let fixture = Self::new(songs).await;
            fixture.transfers.connect().await.unwrap();
            fixture
                .until(|view| view.load == ImportsLoad::Known && !view.is_held)
                .await;
            fixture
        }

        async fn until(&self, is_so: impl FnMut(&ImportsView) -> bool) -> ImportsView {
            let mut views = self.imports.subscribe();
            let wait = Duration::from_secs(10);
            let view = tokio::time::timeout(wait, views.wait_for(is_so)).await;
            match view {
                Ok(view) => view.unwrap().clone(),
                Err(_) => panic!("it stays at {:?}", self.imports.view()),
            }
        }

        fn asked(&self) -> Vec<String> {
            std::mem::take(&mut self.server.lock().unwrap().asked)
        }

        /// The server tells what became of this song.
        fn ends(&self, song: usize, status: Item) {
            self.change(|imports| {
                imports.songs[song] = status;
                let event = LibraryImportEvent {
                    batch: imports.batch(),
                    latest_item: Some(imports.page(None).items.remove(song)),
                };
                let event = DownloadEvent::LibraryImport(Box::new(event));
                imports.events.send(Some(event)).unwrap();
            });
        }

        fn change(&self, change: impl FnOnce(&mut Imports)) {
            change(&mut self.server.lock().unwrap());
        }
    }

    /// A press this soon after a song came was meant for what stood in its place.
    async fn look_at_the_song() {
        tokio::time::sleep(Duration::from_millis(600)).await;
    }

    fn shown(view: &ImportsView) -> Option<String> {
        let open = view.cards.first()?.open.as_ref()?;
        Some(open.song.as_ref()?.id.clone())
    }

    fn refused(code: FailureCode) -> String {
        let failure = Failure::new(code, Stage::Import, RetryAdvice::NeedsUser, "in English");
        json!({ "message": "in English", "code": 409,
            "data": { "ServerError": { "message": "in English", "code": 409, "details": failure } } })
        .to_string()
    }

    #[tokio::test]
    async fn songs_are_counted_from_the_list_and_read_only_for_a_screen() {
        let of =
            Fixture::connected(&[Item::Imported, Item::NeedsDecision, Item::NeedsDecision]).await;
        assert_eq!(of.imports.view().open_songs, 2);
        assert!(of.asked().iter().all(|asked| asked == "list"));

        of.imports.show(true);
        of.until(|view| shown(view).as_deref() == Some("song-1"))
            .await;
        assert_eq!(of.asked(), ["songs needs_decision 0"]);

        look_at_the_song().await;
        of.imports
            .import("one", "song-1", ImportChoice::Auto, 0)
            .await
            .unwrap();
        let view = of
            .until(|view| shown(view).as_deref() == Some("song-2"))
            .await;
        assert_eq!(view.open_songs, 1);
        assert_eq!(of.asked()[0], r#"song-1 {"Choose":"Auto"}"#);

        // A press right after the song took the place of another one does not count.
        of.imports.remove("one", "song-2", 0).await.unwrap();
        assert_eq!(of.asked(), Vec::<String>::new());
        look_at_the_song().await;
        of.imports.remove("one", "song-2", 0).await.unwrap();
        assert_eq!(of.asked()[0], r#"song-2 "Dismiss""#);
    }

    #[tokio::test]
    async fn what_another_client_did_while_the_connection_was_gone_is_known_after_it() {
        let of = Fixture::connected(&[Item::Failed, Item::Pending]).await;
        of.change(|imports| {
            imports.songs = vec![Item::SkippedDuplicate, Item::Dismissed];
            imports.status = Status::Completed;
            imports.events.send(None).unwrap();
        });
        let view = of.until(|view| view.open_songs == 0).await;
        let card = &view.cards[0];
        assert_eq!(
            (card.status, card.imported, card.skipped),
            (Status::Completed, 0, 1)
        );
        of.until(|view| !view.is_held && !view.is_offline).await;
    }

    #[tokio::test]
    async fn a_server_that_greets_again_lost_events_so_the_list_is_asked_again() {
        let of = Fixture::connected(&[Item::Failed]).await;
        of.change(|imports| {
            imports.songs = vec![Item::Dismissed];
            imports.events.send(Some(hello())).unwrap();
        });
        of.until(|view| view.open_songs == 0).await;
        assert_eq!(of.asked(), ["list", "list"]);
    }

    #[tokio::test]
    async fn an_event_moves_the_import_without_a_request() {
        let of = Fixture::connected(&[Item::Pending, Item::Pending]).await;
        of.asked();
        of.ends(0, Item::Imported);
        let view = of.until(|view| view.cards[0].imported == 1).await;
        assert_eq!(view.cards[0].progress, Some((1, 2)));
        assert_eq!(of.asked(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn why_the_server_refused_can_be_said_in_any_language() {
        let of = Fixture::connected(&[Item::Failed]).await;
        of.imports.show(true);
        of.until(|view| shown(view).is_some()).await;
        let refusal = |status: u16, body: String| {
            of.change(|imports| {
                imports.refusal = Some((StatusCode::from_u16(status).unwrap(), body));
            });
        };

        refusal(409, refused(FailureCode::AlreadyRunning));
        let resumed = of
            .imports
            .start(None, LibraryImportMode::TagAndOrganize)
            .await;
        assert_eq!(
            resumed.map_err(ImportRefusal::from),
            Err(ImportRefusal::AnotherRunning)
        );

        for silent in [503, 408, 524] {
            look_at_the_song().await;
            refusal(silent, "<html>Bad gateway</html>".into());
            let paused = of.imports.control("one", ImportControl::Pause, 0).await;
            assert_eq!(paused, Err(ImportRefusal::NoAnswer), "{silent}");
        }

        look_at_the_song().await;
        refusal(500, "panicked at main.rs".into());
        let tried = of.imports.import("one", "song-0", ImportChoice::Auto, 0).await;
        assert_eq!(tried, Err(ImportRefusal::Said(TransferRefusal::Other)));
    }

    #[tokio::test]
    async fn a_connection_asks_for_the_list_once_and_goes_on_asking_when_it_fails() {
        let of = Fixture::connected(&[Item::Failed]).await;
        assert_eq!(of.asked(), ["list"]);

        of.change(|imports| {
            imports.refusal = Some((StatusCode::INTERNAL_SERVER_ERROR, String::new()));
            imports.events.send(None).unwrap();
        });
        let view = of.until(|view| view.refresh_refused.is_some()).await;
        assert!(view.is_held && !view.is_offline);
        of.change(|imports| imports.refusal = None);
        of.until(|view| !view.is_held && view.refresh_refused.is_none())
            .await;
        assert_eq!(of.asked(), ["list", "list"]);
    }

    #[tokio::test]
    async fn a_song_that_takes_longer_than_the_request_waits_for_its_event() {
        let of = Fixture::connected(&[Item::Failed, Item::Failed]).await;
        of.imports.show(true);
        of.until(|view| shown(view).is_some()).await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        of.change(|imports| imports.is_slow = true);
        of.asked();
        let tried = of.imports.import("one", "song-0", ImportChoice::Auto, 0).await;
        assert_eq!(tried, Ok(()));
        let sent = |view: &ImportsView| {
            let open = view.cards[0].open.as_ref()?;
            Some((open.song.as_ref()?.id.clone(), open.song.as_ref()?.sent))
        };
        let on_its_way = Some(("song-0".to_string(), Some(Sent::Import)));
        while !of
            .server
            .lock()
            .unwrap()
            .asked
            .contains(&"songs importing 0".into())
        {
            assert_eq!(sent(&of.imports.view()), on_its_way);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        of.ends(1, Item::Failed);
        assert_eq!(sent(&of.imports.view()), on_its_way);
        of.ends(0, Item::Imported);
        let view = of.until(|view| view.solved.is_some()).await;
        assert_eq!(sent(&view), Some(("song-1".to_string(), None)));
        assert!(view.solved.unwrap().is_imported);
    }

    #[tokio::test]
    async fn another_account_starts_without_the_imports_of_the_one_before() {
        let of = Fixture::connected(&[Item::Failed]).await;
        assert_eq!(of.imports.view().open_songs, 1);
        of.transfers.disconnect().await;
        of.until(|view| view.is_offline || view.is_held).await;

        *of.auth.write().await = None;
        of.imports.sign_in().await;
        let view = of.imports.view();
        assert_eq!(
            (view.open_songs, view.cards.len(), view.is_offline),
            (0, 0, true)
        );
        of.imports
            .control("one", ImportControl::Cancel, 0)
            .await
            .unwrap();
        assert!(!of.asked().contains(&"cancel".to_string()));
    }
}
