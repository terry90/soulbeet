use std::collections::VecDeque;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use shared::download::{DirectSearchScope, DownloadProgress};
use shared::transfers::transfer_cards;
use tokio::sync::{mpsc, RwLock};

use super::*;
use crate::ffi::FfiAcquireChoiceCandidate;

/// What the server is asked, and what it says to each request for songs.
#[derive(Clone, Default)]
struct Server {
    asked: Arc<Mutex<Vec<String>>>,
    sent: Arc<Mutex<Vec<Vec<String>>>>,
    says: Arc<Mutex<VecDeque<Value>>>,
    /// What became of each file whose answer got lost. An older server cannot say.
    knows: Arc<Mutex<Option<Value>>>,
    questions: Arc<Mutex<usize>>,
    all_off: Arc<Mutex<bool>>,
    /// Its services run out of time and find nothing.
    slow: Arc<Mutex<bool>>,
    has_no_folder: Arc<Mutex<bool>>,
}

struct Told(mpsc::UnboundedSender<Option<FfiPickQueued>>);

impl SourcePickListener for Told {
    fn on_changed(&self) {}

    fn on_answered(&self, queued: Option<FfiPickQueued>) {
        let _ = self.0.send(queued);
    }
}

const SONGS: [&str; 3] = ["Tidal Memory", "Rust and Salt", "Lighthouse Arithmetic"];

fn item(service: &str, title: &str) -> Value {
    json!({
        "id": format!("{service}/{title}.flac"), "backend": service, "source": format!("{service}_peer"),
        "title": title, "artist": "Static Harbor", "album": "Driftwood Codes", "size": 1000,
        "duration": 200, "quality": "FLAC", "quality_score": 1.0,
    })
}

fn group(service: &str) -> Value {
    json!({
        "source": format!("{service}_peer"), "group_id": service, "title": "Driftwood Codes",
        "artist": "Static Harbor", "item_count": 3, "expected_count": 3, "total_size": 3000,
        "quality": "FLAC", "score": if service == "slskd" { 0.9 } else { 0.8 },
        "items": SONGS.map(|title| item(service, title)),
    })
}

fn refused(code: &str, retry: &str) -> Value {
    json!({ "Failed": {
        "code": code, "stage": "enqueue", "message": "as the server says", "cause": null,
        "retry": retry, "retry_after_seconds": null, "user_action": null,
    } })
}

impl Server {
    fn routes(self) -> Router {
        Router::new()
            .route(
                "/api/backends/enabled",
                get(|State(server): State<Self>| async move {
                    match *server.all_off.lock().unwrap() {
                        true => Json(json!([])),
                        false => Json(json!([{ "id": "slskd" }, { "id": "archive" }])),
                    }
                }),
            )
            .route("/api/settings", get(|| async { Json(json!({})) }))
            .route("/api/folder", get(Self::folder))
            .route("/api/download/search/start", post(Self::start))
            .route("/api/download/search/poll", post(Self::poll))
            .route("/api/downloads/queue", post(Self::queue))
            .route("/api/downloads/sent", post(Self::became))
            .with_state(self)
    }

    async fn folder(State(server): State<Self>) -> Json<Value> {
        match *server.has_no_folder.lock().unwrap() {
            true => Json(Value::Null),
            false => Json(json!({ "id": "f" })),
        }
    }

    async fn start(State(server): State<Self>, Json(body): Json<Value>) -> Json<Value> {
        let service = body["data"]["backend"].as_str().unwrap().to_string();
        server.asked.lock().unwrap().push(service.clone());
        Json(json!(service))
    }

    async fn poll(State(server): State<Self>, Json(body): Json<Value>) -> Json<Value> {
        let service = body["input"]["search_id"].as_str().unwrap();
        let (groups, state) = match *server.slow.lock().unwrap() {
            true => (json!([]), "TimedOut"),
            false => (json!([group(service)]), "Completed"),
        };
        Json(json!({
            "search_id": service, "groups": groups, "has_more": false, "state": state,
        }))
    }

    async fn queue(State(server): State<Self>, Json(body): Json<Value>) -> Response {
        let items = body["req"]["items"].as_array().unwrap().clone();
        let ids = items
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_string());
        server.sent.lock().unwrap().push(ids.collect());
        let Some(says) = server.says.lock().unwrap().pop_front() else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        let lines = items
            .iter()
            .zip(says.as_array().unwrap())
            .map(|(item, status)| {
                json!({
                    "id": format!("transfer of {}", item["title"].as_str().unwrap()),
                    "source": item["source"], "item": item["id"], "size": 1000, "status": status,
                })
            });
        Json(Value::from(lines.collect::<Vec<_>>())).into_response()
    }

    async fn became(State(server): State<Self>, Json(body): Json<Value>) -> Response {
        let files = body["req"]["files"].as_array().unwrap();
        assert_eq!(body["req"]["search_id"], "slskd");
        assert_eq!(files[0]["item"], "slskd/Tidal Memory.flac");
        *server.questions.lock().unwrap() += 1;
        match server.knows.lock().unwrap().clone() {
            Some(states) => Json(states).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    }

    fn says(&self, answers: Value) {
        self.says.lock().unwrap().push_back(answers);
    }

    fn sent(&self) -> Vec<Vec<String>> {
        self.sent.lock().unwrap().clone()
    }

    fn asked(&self) -> Vec<String> {
        let mut asked = self.asked.lock().unwrap().clone();
        asked.sort();
        asked
    }
}

struct Opened {
    page: Arc<Controller>,
    server: Server,
    told: mpsc::UnboundedReceiver<Option<FfiPickQueued>>,
    transfers: watch::Sender<TransferSnapshot>,
}

async fn open(found: Option<(String, Vec<DownloadableGroup>)>, among: &[&str]) -> Opened {
    open_among(Default::default(), found, among).await
}

async fn open_among(
    session: Arc<Session>,
    found: Option<(String, Vec<DownloadableGroup>)>,
    among: &[&str],
) -> Opened {
    let server = Server::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = server.clone().routes();
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let client = SourcesClient::new(
        crate::test_http_client(),
        Some(base),
        Arc::new(RwLock::new(None)),
    );
    let (transfers, known) = watch::channel(TransferSnapshot::default());
    let (tell, told) = mpsc::unbounded_channel();
    let page = Controller::open(
        FfiPickTarget::Album {
            id: "deezer:album:1".into(),
            title: "Driftwood Codes".into(),
            artist: "Static Harbor".into(),
        }
        .into(),
        found,
        among.iter().map(|id| id.to_string()).collect(),
        App {
            server: Some(client),
            transfers: known,
            session,
            runtime: Handle::current(),
        },
        Box::new(Told(tell)),
    );
    Opened {
        page,
        server,
        told,
        transfers,
    }
}

impl Opened {
    /// Waits until the page is as `is` wants it.
    async fn until(&self, is: impl Fn(&FfiPickView) -> bool) -> FfiPickView {
        for _ in 0..500 {
            let view = FfiPickView::from(self.page.view());
            if is(&view) {
                return view;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("still {:#?}", self.page.view());
    }

    async fn searched(&self) -> FfiPickView {
        self.until(|view| !view.searching && view.sources > 0).await
    }

    fn ahead(&self, ms: i64) {
        let ahead_ms = &self.page.session.ahead_ms;
        ahead_ms.store(ms, std::sync::atomic::Ordering::Relaxed);
    }

    async fn queues_all(&mut self) {
        let view = self.searched().await;
        (self.server).says(json!(["Enqueued", "Enqueued", "Enqueued"]));
        self.send_all_of(&view.cards[0].key);
        assert_eq!(self.answer().await.unwrap().queued, 3);
    }

    fn states(&self) -> Vec<FfiPickSongState> {
        let view = FfiPickView::from(self.page.view());
        view.cards[0].songs.iter().map(|song| song.state).collect()
    }

    fn send_all_of(&self, card: &str) {
        self.page
            .change(|pick, record| pick.toggle_all(record, card));
        self.page.download();
    }

    async fn answer(&mut self) -> Option<FfiPickQueued> {
        let wait = Duration::from_secs(20);
        (tokio::time::timeout(wait, self.told.recv()).await.unwrap()).unwrap()
    }
}

fn result(view: &FfiPickView) -> FfiPickResult {
    match &view.bar {
        FfiPickBar::Result { result } => result.clone(),
        bar => panic!("{bar:?}"),
    }
}

#[tokio::test]
async fn retry_sends_only_the_song_its_source_was_too_busy_for() {
    let mut opened = open(None, &[]).await;
    let view = opened.searched().await;
    assert_eq!(opened.server.asked(), ["archive", "slskd"]);
    assert_eq!(view.cards.len(), 2);

    let busy = refused("transfer_rejected_peer_busy", "same_source_later");
    opened.server.says(json!(["Enqueued", busy, "Enqueued"]));
    opened.send_all_of(&view.cards[0].key);
    assert_eq!(opened.answer().await, None);
    let told = result(&FfiPickView::from(opened.page.view()));
    assert_eq!((told.queued, told.songs, told.retry), (2, 1, 1));
    assert_eq!(told.reasons[0].why, FfiPickWhy::Busy);

    opened.server.says(json!(["Enqueued"]));
    opened.page.retry();
    let queued = opened.answer().await.unwrap();
    assert_eq!(opened.server.sent()[1], ["slskd/Rust and Salt.flac"]);
    assert_eq!(queued.album.as_deref(), Some("Driftwood Codes"));
    for title in SONGS {
        assert!(queued.transfers.contains(&format!("transfer of {title}")));
        assert!(queued.transfers.contains(&format!("slskd/{title}.flac")));
    }
}

#[tokio::test]
async fn a_song_no_longer_shared_is_sent_from_another_source() {
    let mut opened = open(None, &[]).await;
    let view = opened.searched().await;
    let gone = refused("transfer_rejected_not_shared", "other_source");
    opened.server.says(json!(["Enqueued", gone, "Enqueued"]));
    opened.send_all_of(&view.cards[0].key);
    assert_eq!(opened.answer().await, None);

    let presses = |action, ms| {
        opened.ahead(ms);
        opened.page.takes_press(action, 0)
    };
    assert!(presses(BarAction::OtherSource, 10_000));
    opened.page.choose_other_source();
    assert!(!presses(BarAction::Download, 10_400), "of a double tap");
    assert!(!presses(BarAction::Download, 10_800));
    assert!(presses(BarAction::Download, 11_500));
    let view = FfiPickView::from(opened.page.view());
    let missing = view.other_source.unwrap();
    assert_eq!(missing.title.as_deref(), Some("Rust and Salt"));
    assert_eq!(view.cards[0].songs[0].state, FfiPickSongState::Ticked);

    opened.server.says(json!(["Enqueued"]));
    opened.page.download();
    let queued = opened.answer().await.unwrap();
    assert_eq!(opened.server.sent()[1], ["archive/Rust and Salt.flac"]);
    let names = &queued.transfers;
    assert!(names.contains(&"archive/Rust and Salt.flac".to_string()));
    assert!(!names.contains(&"slskd/Rust and Salt.flac".to_string()));
}

#[tokio::test]
async fn a_reply_that_got_lost_is_settled_by_transfers() {
    let mut opened = open(None, &[]).await;
    let view = opened.searched().await;
    opened.send_all_of(&view.cards[0].key);
    assert_eq!(opened.answer().await, None);
    let view = FfiPickView::from(opened.page.view());
    let states: Vec<_> = view.cards[0].songs.iter().map(|song| song.state).collect();
    assert_eq!(states, [FfiPickSongState::NotConfirmed; 3]);
    assert_eq!(result(&view).retry, 0);

    let rows = SONGS.map(|title| {
        let item: shared::download::DownloadableItem =
            serde_json::from_value(item("slskd", title)).unwrap();
        DownloadProgress::queued(item.id.clone(), item.source.clone(), item.id, 1000)
    });
    opened.transfers.send_replace(TransferSnapshot {
        connected: true,
        cards: transfer_cards(rows.iter()),
        ..TransferSnapshot::default()
    });
    let queued = opened.answer().await.unwrap();
    assert_eq!(queued.queued, 3);
    assert_eq!(opened.server.sent().len(), 1);
}

#[tokio::test]
async fn a_reply_that_got_lost_is_asked_for() {
    let mut opened = open(None, &[]).await;
    let view = opened.searched().await;
    opened.send_all_of(&view.cards[0].key);
    assert_eq!(opened.answer().await, None);

    // An older server knows no answer, so nobody can say.
    opened.ahead(11_000);
    opened.page.look();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let view = FfiPickView::from(opened.page.view());
    assert_eq!(result(&view).heading, FfiPickHeading::NotConfirmed);
    assert_eq!((result(&view).retry, view.has_open_songs), (0, true));

    let unknown = serde_json::to_value(shared::download::SentFileState::Unknown).unwrap();
    let queued = serde_json::to_value(shared::download::SentFileState::Queued).unwrap();
    *opened.server.knows.lock().unwrap() = Some(json!([queued, unknown, queued]));
    opened.ahead(100_000);
    opened.page.look();
    assert_eq!(opened.answer().await, None);
    let view = FfiPickView::from(opened.page.view());
    let states: Vec<_> = view.cards[0].songs.iter().map(|song| song.state).collect();
    use FfiPickSongState::{NotSent, Queued};
    assert_eq!(states, [Queued, NotSent, Queued]);
    assert_eq!(result(&view).retry, 1);
    assert_eq!(result(&view).reasons[0].why, FfiPickWhy::NeverArrived);

    opened.server.says(json!(["Enqueued"]));
    opened.page.retry();
    assert_eq!(opened.answer().await.unwrap().queued, 3);
    assert_eq!(opened.server.sent()[1], ["slskd/Rust and Salt.flac"]);
}

#[tokio::test]
async fn a_page_that_was_let_go_of_still_tells_of_the_songs_on_their_way() {
    let mut opened = open(None, &[]).await;
    let view = opened.searched().await;
    let done = json!(["Enqueued", "Enqueued", "Enqueued"]);
    opened.server.says(done);
    opened.send_all_of(&view.cards[0].key);
    let page = Arc::downgrade(&opened.page);
    drop(opened.page);
    let queued = opened.told.recv().await.unwrap().unwrap();
    assert_eq!(queued.queued, 3);
    // Its listener goes with it.
    assert_eq!(opened.told.recv().await, None);
    assert!(page.upgrade().is_none());
}

#[tokio::test]
async fn an_older_server_is_left_alone_after_ten_minutes_and_asked_again_with_the_page() {
    let mut opened = open(None, &[]).await;
    let view = opened.searched().await;
    opened.send_all_of(&view.cards[0].key);
    assert_eq!(opened.answer().await, None);
    let questions = opened.server.questions.clone();
    let asked = || *questions.lock().unwrap();
    for minute in 1..=60 {
        opened.ahead(minute * 60_000 + 1_000);
        opened.page.look();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!((9..=11).contains(&asked()), "{}", asked());
    assert_eq!(opened.states(), [FfiPickSongState::NotConfirmed; 3]);

    let queued = serde_json::to_value(shared::download::SentFileState::Queued).unwrap();
    *opened.server.knows.lock().unwrap() = Some(json!([queued, queued, queued]));
    opened.page.comes_into_sight(true);
    assert_eq!(opened.answer().await.unwrap().queued, 3);
}

#[tokio::test]
async fn a_song_queued_on_its_own_page_is_queued_on_the_album_page_too() {
    let session = Arc::new(Session::default());
    let mut album = open_among(session.clone(), None, &[]).await;
    let view = album.searched().await;
    let gone = refused("transfer_rejected_not_shared", "other_source");
    album.server.says(json!(["Enqueued", gone, "Enqueued"]));
    album.send_all_of(&view.cards[0].key);
    assert_eq!(album.answer().await, None);

    let mut song = open_among(session.clone(), None, &["archive"]).await;
    song.searched().await;
    use FfiPickSongState::{Open, Queued};
    assert_eq!(song.states(), [Queued, Open, Queued]);
    song.server.says(json!(["Enqueued"]));
    song.send_all_of("archive::archive_peer::archive");
    assert_eq!(song.answer().await.unwrap().queued, 1);
    assert_eq!(song.server.sent(), [["archive/Rust and Salt.flac"]]);

    assert_eq!(album.states(), [Queued; 3]);
    album.page.choose_other_source();
    album.page.download();
    assert_eq!(album.server.sent().len(), 1);
    drop(song);
    assert_eq!(
        session.pages().len(),
        1,
        "a page that is closed is forgotten"
    );
}

#[tokio::test]
async fn a_song_that_failed_later_can_be_sent_again_from_every_page() {
    let session = Arc::new(Session::default());
    let mut opened = open_among(session.clone(), None, &[]).await;
    opened.queues_all().await;

    let failed = refused("peer_offline", "other_source")["Failed"].clone();
    let knows = Some(json!(["queued", { "refused": failed }, "undecided"]));
    *opened.server.knows.lock().unwrap() = knows;
    opened.ahead(11_000);
    opened.page.comes_into_sight(true);
    use FfiPickSongState::{Open, Queued};
    let sent = opened.until(|view| view.cards[0].songs[1].state == Open);
    sent.await;
    assert_eq!(opened.states(), [Queued, Open, Queued]);
    let new = open_among(session, None, &["archive"]).await;
    new.searched().await;
    assert_eq!(new.states(), [Queued, Open, Queued]);
}

#[tokio::test]
async fn a_new_page_asks_what_became_of_the_songs_of_the_others() {
    let session = Arc::new(Session::default());
    let mut opened = open_among(session.clone(), None, &[]).await;
    opened.queues_all().await;
    opened.page.comes_into_sight(false);

    opened.ahead(11_000);
    let new = open_among(session, None, &["archive"]).await;
    let failed = refused("peer_offline", "other_source")["Failed"].clone();
    // Its question went out through its own server.
    *new.server.knows.lock().unwrap() = Some(json!(["queued", "queued", { "refused": failed }]));
    use FfiPickSongState::{Open, Queued};
    let is_known = |view: &FfiPickView| {
        let mut songs = view.cards.iter().flat_map(|card| &card.songs);
        !view.searching && songs.any(|song| song.state == Open)
    };
    new.until(is_known).await;
    assert_eq!(new.states(), [Queued, Queued, Open]);
    assert_eq!(
        opened.states(),
        [Queued, Queued, Open],
        "it is the same record"
    );
}

#[tokio::test]
async fn a_change_in_transfers_asks_again_while_a_page_is_in_sight() {
    let mut opened = open(None, &[]).await;
    opened.queues_all().await;
    let record = || locked(&opened.page.session.record).clone();
    let changes = |ms| {
        opened.transfers.send_replace(TransferSnapshot::default());
        opened.ahead(ms);
        opened.page.look();
    };
    opened.page.comes_into_sight(false);
    let before = record();
    changes(20_000);
    assert!(record() == before, "nobody sees it, so nothing is asked");
    opened.page.in_sight.store(true, Ordering::Relaxed);
    changes(40_000);
    assert!(record() != before);
    let questions = opened.server.questions.clone();
    opened.until(|_| *questions.lock().unwrap() == 1).await;
}

#[tokio::test]
async fn a_page_that_is_opened_again_asks_for_the_folder_again() {
    let opened = open(None, &[]).await;
    opened.searched().await;
    let is_missing = |view: &FfiPickView| {
        matches!(
            &view.bar,
            FfiPickBar::Choose {
                folder_missing: true,
                ..
            }
        )
    };
    for has_no_folder in [true, false, true] {
        *opened.server.has_no_folder.lock().unwrap() = has_no_folder;
        opened.page.comes_into_sight(false);
        opened.page.opens_again(None);
        opened.until(|view| is_missing(view) == has_no_folder).await;
    }
    *opened.server.has_no_folder.lock().unwrap() = false;
    opened.page.search_again();
    opened.until(|view| !is_missing(view)).await;
    assert_eq!(opened.server.asked().len(), 4, "searched for twice");
}

#[tokio::test]
async fn a_page_that_is_opened_again_shows_what_the_server_found_since() {
    let found = |service: &str| {
        let found = FfiPickFound {
            search_id: format!("found in {service}"),
            candidates: vec![candidate(service, true)],
        };
        ffi::known_from(Some(found)).sources
    };
    let keys = |opened: &Opened| -> Vec<String> {
        let view = FfiPickView::from(opened.page.view());
        view.cards.into_iter().map(|card| card.key).collect()
    };
    let opened = open(None, &[]).await;
    opened.searched().await;
    opened.page.opens_again(found("archive"));
    assert_eq!(keys(&opened), ["archive::archive_peer::archive"]);

    // The same ones again take nothing back.
    let ticked = |opened: &Opened| match FfiPickView::from(opened.page.view()).bar {
        FfiPickBar::Choose { songs, .. } => songs,
        bar => panic!("{bar:?}"),
    };
    (opened.page).change(|pick, record| pick.toggle_all(record, "archive::archive_peer::archive"));
    opened.page.opens_again(found("archive"));
    assert_eq!(ticked(&opened), 3);
    opened.page.opens_again(found("slskd"));
    assert_eq!(keys(&opened), ["slskd::slskd_peer::slskd"]);
    assert_eq!(ticked(&opened), 0);
}

#[tokio::test]
async fn a_page_with_nothing_in_it_is_searched_for_again() {
    let opened = open(Some(("s".into(), Vec::new())), &[]).await;
    assert_eq!(opened.server.asked(), [""; 0]);
    opened.page.opens_again(None);
    let view = opened.searched().await;
    assert_eq!(view.sources, 2);
    opened.page.opens_again(None);
    assert_eq!(opened.server.asked(), ["archive", "slskd"]);
}

#[tokio::test]
async fn a_song_that_is_being_sent_has_no_box_on_another_page() {
    let session = Arc::new(Session::default());
    let first = open_among(session.clone(), None, &[]).await;
    let view = first.searched().await;
    let other = open_among(session, None, &[]).await;
    other.searched().await;
    first.server.says(json!(["Enqueued"]));
    let song = &view.cards[0].songs[1].key;
    first
        .page
        .change(|pick, record| pick.toggle_song(record, song));
    first.page.download();
    use FfiPickSongState::{Open, Queued, Sending};
    // The request cannot be answered before this test waits for something.
    assert_eq!(other.states(), [Open, Sending, Open]);
    other
        .until(|view| view.cards[0].songs[1].state == Queued)
        .await;
}

fn candidate(service: &str, with_files: bool) -> FfiAcquireChoiceCandidate {
    let group: DownloadableGroup = serde_json::from_value(group(service)).unwrap();
    let candidate = FfiAcquireChoiceCandidate::from(group);
    match with_files {
        true => candidate,
        false => FfiAcquireChoiceCandidate {
            raw_items_json: Vec::new(),
            ..candidate
        },
    }
}

#[tokio::test]
async fn sources_the_server_found_need_no_search() {
    let known = ffi::known_from(Some(FfiPickFound {
        search_id: "s".into(),
        candidates: vec![candidate("archive", true), candidate("slskd", false)],
    }));
    let opened = open(known.sources, &[]).await;
    let view = FfiPickView::from(opened.page.view());
    assert_eq!((view.sources, view.searching), (1, false));
    assert_eq!(view.cards[0].songs.len(), 3);
    assert_eq!(known.among, ["archive", "slskd"]);
    assert_eq!(opened.server.asked(), [""; 0]);
}

#[tokio::test]
async fn a_folder_that_mixes_flac_and_mp3_names_both_and_comes_after_all_flac() {
    let found = |service: &str, extensions: [&str; 3]| {
        let mut group = group(service);
        for (at, extension) in extensions.iter().enumerate() {
            group["items"][at]["facts"] = json!({ "extension": extension });
        }
        let group: DownloadableGroup = serde_json::from_value(group).unwrap();
        FfiAcquireChoiceCandidate::from(group)
    };
    let known = ffi::known_from(Some(FfiPickFound {
        search_id: "s".into(),
        candidates: vec![
            found("slskd", ["mp3", "flac", "flac"]),
            found("archive", ["flac"; 3]),
        ],
    }));
    let opened = open(known.sources, &[]).await;
    (opened.page).change(|pick, record| pick.set_sort(record, FfiPickSort::Lossless.into()));
    let cards = FfiPickView::from(opened.page.view()).cards;
    let shown: Vec<(&str, &str)> = (cards.iter())
        .map(|card| (&*card.service, &*card.quality))
        .collect();
    assert_eq!(
        shown,
        [("Internet Archive", "FLAC"), ("Soulseek", "FLAC + MP3")]
    );
}

#[tokio::test]
async fn a_source_without_its_files_is_searched_for_in_its_own_service() {
    let known = ffi::known_from(Some(FfiPickFound {
        search_id: "s".into(),
        candidates: vec![candidate("archive", false)],
    }));
    assert!(known.sources.is_none());
    let earlier = &known.earlier[0];
    assert_eq!(earlier.service, "Internet Archive");
    assert_eq!((earlier.tracks, earlier.expected), (3, Some(3)));
    let among: Vec<&str> = known.among.iter().map(String::as_str).collect();
    let opened = open(None, &among).await;
    opened.searched().await;
    assert_eq!(opened.server.asked(), ["archive"]);
}

#[test]
fn an_album_without_a_catalog_id_is_searched_by_its_name() {
    let album = |id: &str| -> DownloadQuery {
        FfiPickTarget::Album {
            id: id.into(),
            title: " Driftwood Codes ".into(),
            artist: "Static Harbor".into(),
        }
        .into()
    };
    for id in ["deezer:album:12", "6f0e6a43-6d9c-4c7e-9a56-0c2a3a4b5c6d"] {
        assert_eq!(album(id).album.unwrap().id, id);
    }
    for id in ["", "al-12", "deezer:album:x"] {
        let direct = album(id).direct.unwrap();
        assert_eq!(direct.query, "Static Harbor Driftwood Codes");
    }
}

#[test]
fn direct_search_asks_for_the_words_among_the_services_that_know_words() {
    let words = |scope| FfiPickTarget::Words {
        text: " Driftwood Codes ".into(),
        scope,
        services: vec!["slskd".into()],
    };
    for (scope, expected) in [
        (FfiDirectScope::Folders, DirectSearchScope::Folders),
        (FfiDirectScope::Files, DirectSearchScope::Files),
    ] {
        let direct = DownloadQuery::from(words(scope)).direct.unwrap();
        assert_eq!(direct.query, "Driftwood Codes");
        assert_eq!(direct.scope, expected);
    }
    let on = ["slskd", "ytdlp", "archive"].map(String::from);
    let names = direct_services(&on).into_iter().map(|service| service.name);
    assert_eq!(names.collect::<Vec<_>>(), ["Soulseek", "Internet Archive"]);
}

#[test]
fn a_song_is_searched_with_its_length_and_recording() {
    let query: DownloadQuery = FfiPickTarget::Song {
        title: "Rust and Salt".into(),
        artist: "Static Harbor".into(),
        album: Some(" ".into()),
        recording_mbid: None,
        seconds: Some(247),
        key: None,
        disc: None,
        position: None,
    }
    .into();
    let song = &query.tracks[0];
    assert_eq!(song.duration.as_deref(), Some("4:07"));
    assert_eq!((&song.album_title, &song.mbid), (&None, &None));
}

#[test]
fn a_song_that_waits_keeps_its_place_in_the_catalog() {
    let song = FfiPickTarget::Song {
        title: "Rust and Salt".into(),
        artist: "Static Harbor".into(),
        album: None,
        recording_mbid: None,
        seconds: None,
        key: Some("mb:track:r:t".into()),
        disc: Some(2),
        position: Some(7),
    };
    let query = DownloadQuery::from(song.clone());
    assert_eq!(FfiPickTarget::from(query), song);
}

#[tokio::test]
async fn sources_that_were_too_slow_are_not_told_as_nothing_and_are_asked_again() {
    let opened = open(None, &[]).await;
    opened.searched().await;
    *opened.server.slow.lock().unwrap() = true;
    opened.page.change(|pick, _| pick.search_anew());
    opened.page.search(SearchFor::Page);
    let view = opened.until(|view| !view.searching).await;
    assert_eq!(view.no_answer, Some(FfiPickNoAnswer::TimedOut));
    assert!(!view.nothing_found);
    assert_eq!(view.unavailable.len(), 2);

    *opened.server.slow.lock().unwrap() = false;
    opened.server.asked.lock().unwrap().clear();
    // Two presses before the page is drawn again.
    opened.page.search_again();
    opened.page.search_again();
    let view = FfiPickView::from(opened.page.view());
    assert_eq!(view.no_answer, Some(FfiPickNoAnswer::TimedOut), "meanwhile");
    assert_eq!(opened.searched().await.no_answer, None);
    assert_eq!(opened.server.asked().len(), 2, "each service once");
}

#[tokio::test]
async fn nobody_is_asked_while_no_service_is_on() {
    let opened = open(None, &[]).await;
    opened.searched().await;
    opened.server.asked.lock().unwrap().clear();
    *opened.server.all_off.lock().unwrap() = true;
    opened.page.change(|pick, _| pick.search_anew());
    opened.page.search(SearchFor::Page);
    let view = opened.until(|view| !view.searching).await;
    assert_eq!(view.no_answer, Some(FfiPickNoAnswer::NoneOn));
    assert_eq!(view.left_out, Some(FfiPickLeftOut::NoneOn));
    assert_eq!(opened.server.asked(), [""; 0]);
}
