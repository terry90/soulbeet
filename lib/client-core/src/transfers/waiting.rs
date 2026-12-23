//! The songs and albums that wait until their listener picks a source, as the server lists them.
//! It is asked after everything that may have changed them, on any device.

use std::time::Duration;

use shared::download::{AcquireAndPlayStage, AutoDownloadEvent, DownloadProgress, RequestEnd};
use shared::waiting::WaitingRequest;

use super::connection::Feed;
use super::{TransferEvent, TransfersClient, TransfersInner};
use crate::error::{CoreError, CoreResult};
use crate::sources::SourcesClient;

/// News often comes in a row, and one answer covers it all.
const NEWS_SETTLES: Duration = Duration::from_millis(150);

/// Asks for the list over the connection `gen` as often as somebody wants it.
pub(super) async fn keep_waiting_list(feed: &Feed, gen: u64, server: &SourcesClient) {
    let mut wanted = feed.waiting_wanted.subscribe();
    while wanted.changed().await.is_ok() {
        tokio::time::sleep(NEWS_SETTLES).await;
        wanted.mark_unchanged();
        let mut waiting = match server.waiting().await {
            Ok(waiting) => waiting,
            Err(CoreError::ServerHttp {
                status: 404 | 405, ..
            }) => {
                tracing::debug!("this server keeps no list of songs that need a source");
                continue;
            }
            Err(error) => {
                tracing::warn!(
                    "the songs that need a source are not known ({})",
                    error.kind()
                );
                continue;
            }
        };
        if !feed.lists_playlist_songs() {
            waiting.retain(|request| !request.from_playlist);
        }
        feed.change_as(gen, |list, _| list.waiting = waiting).await;
    }
}

/// Whether the song or album may wait for its listener now.
pub(super) fn may_wait(event: &TransferEvent) -> bool {
    match event {
        TransferEvent::AcquireAndPlay(news) => {
            matches!(news.stage, AcquireAndPlayStage::NeedsManualChoice { .. })
        }
        TransferEvent::AutoDownload(news) => {
            matches!(news, AutoDownloadEvent::FallbackToManual { .. })
        }
        _ => false,
    }
}

impl TransfersInner {
    /// Whether `row` says for the first time that nothing comes of its file.
    pub(super) fn has_just_failed(&self, row: &DownloadProgress) -> bool {
        let wont_come =
            |row: &DownloadProgress| matches!(row.request_end(), RequestEnd::WontCome(_));
        wont_come(row) && !self.raw_rows.get(&row.item).is_some_and(wont_come)
    }
}

impl TransfersClient {
    /// For an app without a list of its own for the songs of imported playlists.
    pub(crate) fn list_playlist_songs(&self) {
        self.feed.list_playlist_songs();
    }

    pub fn refresh_waiting(&self) {
        self.feed.want_waiting();
    }

    /// Takes a request off the list for good. It is gone here at once and comes back if the server
    /// did not hear of it.
    pub async fn dismiss_waiting(&self, server: &SourcesClient, job_id: &str) -> CoreResult<()> {
        let mut taken: Option<WaitingRequest> = None;
        let take = |list: &mut TransfersInner, _: u64| {
            let at = list
                .waiting
                .iter()
                .position(|request| request.job_id == job_id);
            taken = at.map(|at| list.waiting.remove(at));
        };
        self.feed.change(take).await;
        let answer = server.dismiss_waiting(job_id).await;
        if answer.is_err() {
            let put_back = |list: &mut TransfersInner, _: u64| list.waiting.extend(taken);
            self.feed.change(put_back).await;
        }
        self.refresh_waiting();
        answer
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::ws::{Message, WebSocketUpgrade};
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use reqwest::Client;
    use serde_json::{json, Value};
    use shared::download::{DownloadEvent, DownloadQuery, DownloadState};
    use shared::metadata::Track;
    use shared::transfers::TransferSection;
    use tokio::sync::{broadcast, RwLock};

    use super::*;
    use crate::models::SoulbeetAuth;
    use crate::transfers::TransferSnapshot;

    #[derive(Clone)]
    struct Server {
        waiting: Arc<Mutex<Result<Vec<WaitingRequest>, StatusCode>>>,
        refuses: Arc<Mutex<bool>>,
        news: broadcast::Sender<String>,
        rows: Arc<Mutex<Vec<DownloadProgress>>>,
    }

    fn song(job: &str, title: &str) -> WaitingRequest {
        let track: Track = serde_json::from_value(json!({
            "id": "", "title": title, "artist": "Nora Vance",
        }))
        .unwrap();
        WaitingRequest {
            job_id: job.into(),
            wanted: DownloadQuery::new(vec![track]),
            from_playlist: false,
        }
    }

    fn row(job: &str, state: DownloadState) -> DownloadProgress {
        DownloadProgress {
            job_id: Some(job.into()),
            ..DownloadProgress::queued(job.into(), "peer".into(), format!("{job}.flac"), 1)
                .with_state(state)
        }
    }

    impl Server {
        async fn start(waiting: Result<Vec<WaitingRequest>, StatusCode>) -> (Self, Listener) {
            let server = Self {
                waiting: Arc::new(Mutex::new(waiting)),
                refuses: Arc::default(),
                news: broadcast::channel(16).0,
                rows: Arc::default(),
            };
            async fn updates(State(server): State<Server>, line: WebSocketUpgrade) -> Response {
                line.on_upgrade(|mut line| async move {
                    let mut news = server.news.subscribe();
                    let rows = server.rows.lock().unwrap().clone();
                    let first = serde_json::to_string(&DownloadEvent::Snapshot(rows)).unwrap();
                    let _ = line.send(Message::Text(first.into())).await;
                    while let Ok(text) = news.recv().await {
                        let _ = line.send(Message::Text(text.into())).await;
                    }
                })
            }
            async fn waiting_list(State(server): State<Server>) -> Response {
                match server.waiting.lock().unwrap().clone() {
                    Ok(waiting) => Json(waiting).into_response(),
                    Err(status) => status.into_response(),
                }
            }
            async fn dismiss(State(server): State<Server>, Json(body): Json<Value>) -> Response {
                if *server.refuses.lock().unwrap() {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                if let Ok(waiting) = server.waiting.lock().unwrap().as_mut() {
                    waiting.retain(|request| request.job_id != body["job_id"].as_str().unwrap());
                }
                Json(()).into_response()
            }
            let app = Router::new()
                .route("/api/downloads/updates", get(updates))
                .route("/api/downloads/waiting", get(waiting_list))
                .route("/api/downloads/waiting/dismiss", post(dismiss))
                .with_state(server.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await });
            let account = Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("jwt".into()))));
            let client = TransfersClient::new(Client::new(), Some(url), account.clone());
            client.connect().await.unwrap();
            (server, Listener { client, account })
        }

        fn now_waiting(&self, waiting: Vec<WaitingRequest>) {
            *self.waiting.lock().unwrap() = Ok(waiting);
        }

        fn tells(&self, event: &DownloadEvent) {
            self.news
                .send(serde_json::to_string(event).unwrap())
                .unwrap();
        }
    }

    struct Listener {
        client: TransfersClient,
        account: Arc<RwLock<Option<SoulbeetAuth>>>,
    }

    impl Listener {
        async fn sees(&self, what: impl Fn(&TransferSnapshot) -> bool) -> TransferSnapshot {
            let mut list = self.client.subscribe_snapshot();
            let seen = async {
                let seen = list.wait_for(|list| what(list)).await;
                seen.map(|seen| seen.clone())
            };
            let seen = tokio::time::timeout(Duration::from_secs(5), seen).await;
            seen.expect("it is never shown").unwrap()
        }

        async fn sees_jobs(&self, jobs: &[&str]) -> TransferSnapshot {
            self.sees(|list| {
                let shown = list.waiting.iter().map(|request| request.job_id.as_str());
                shown.eq(jobs.iter().copied())
            })
            .await
        }
    }

    #[tokio::test]
    async fn what_waits_is_listed_after_a_restart_and_counts() {
        let waiting = vec![song("j1", "Slow Harbor"), song("j2", "Salt Choir")];
        let (_server, listener) = Server::start(Ok(waiting)).await;
        let list = listener.sees_jobs(&["j2", "j1"]).await;
        assert_eq!((list.needs_attention_count, list.active_count), (2, 0));
    }

    #[tokio::test]
    async fn a_request_goes_with_its_download_and_comes_back_when_that_fails() {
        let (server, listener) = Server::start(Ok(vec![song("j1", "Salt Choir")])).await;
        listener.sees_jobs(&["j1"]).await;
        // Before the server lists it no more.
        server.tells(&DownloadEvent::Progress(vec![row(
            "j1",
            DownloadState::InProgress,
        )]));
        let list = listener.sees_jobs(&[]).await;
        assert_eq!((list.needs_attention_count, list.active_count), (0, 1));
        server.now_waiting(vec![]);
        listener.client.refresh_waiting();
        tokio::time::sleep(NEWS_SETTLES * 3).await;

        server.now_waiting(vec![song("j1", "Salt Choir")]);
        let failed = row("j1", DownloadState::Failed("gone".into()));
        server.tells(&DownloadEvent::Progress(vec![failed]));
        let list = listener.sees_jobs(&["j1"]).await;
        assert!(list.cards.is_empty(), "the two are one row");
        assert_eq!(list.needs_attention_count, 1);
    }

    #[tokio::test]
    async fn a_song_that_finds_no_sure_source_is_listed_at_once_on_every_device() {
        let (server, listener) = Server::start(Ok(vec![])).await;
        listener.sees(|list| list.connected).await;
        tokio::time::sleep(NEWS_SETTLES * 2).await;
        server.now_waiting(vec![song("j1", "Salt Choir")]);
        let news = json!({
            "request_id": "of another device", "artist": "Nora Vance", "title": "Salt Choir",
            "recording_mbid": null,
            "stage": serde_json::to_value(AcquireAndPlayStage::NeedsManualChoice {
                search_id: "s1".into(), results: vec![], best_score: 0.0, threshold: 1.0,
            }).unwrap(),
        });
        let news = serde_json::from_value(news).unwrap();
        server.tells(&DownloadEvent::AcquireAndPlay(news));
        listener.sees_jobs(&["j1"]).await;
    }

    #[tokio::test]
    async fn an_older_server_has_no_such_list_and_nothing_else_changes() {
        for status in [StatusCode::NOT_FOUND, StatusCode::BAD_GATEWAY] {
            let (server, listener) = Server::start(Err(status)).await;
            server.tells(&DownloadEvent::Progress(vec![row(
                "j1",
                DownloadState::InProgress,
            )]));
            let list = listener.sees(|list| list.active_count == 1).await;
            tokio::time::sleep(NEWS_SETTLES * 2).await;
            assert!(list.waiting.is_empty() && list.connected);
            assert_eq!(list.cards.len(), 1);
            assert!(!list
                .cards
                .iter()
                .any(|card| card.section() == TransferSection::Failed));
        }
    }

    #[tokio::test]
    async fn a_request_taken_off_the_list_stays_away_unless_the_server_did_not_hear() {
        let (server, listener) = Server::start(Ok(vec![song("j1", "Salt Choir")])).await;
        listener.sees_jobs(&["j1"]).await;
        let sources = listener.client.sources();
        *server.refuses.lock().unwrap() = true;
        assert!(listener
            .client
            .dismiss_waiting(&sources, "j1")
            .await
            .is_err());
        listener.sees_jobs(&["j1"]).await;
        *server.refuses.lock().unwrap() = false;
        listener
            .client
            .dismiss_waiting(&sources, "j1")
            .await
            .unwrap();
        listener.sees_jobs(&[]).await;
        assert_eq!(*server.waiting.lock().unwrap(), Ok(vec![]));
    }

    #[tokio::test]
    async fn another_account_never_sees_what_waited_for_the_last_one() {
        let (server, listener) = Server::start(Ok(vec![song("j1", "Salt Choir")])).await;
        listener.sees_jobs(&["j1"]).await;
        *server.waiting.lock().unwrap() = Err(StatusCode::BAD_GATEWAY);
        *listener.account.write().await = Some(SoulbeetAuth::Bearer("other".into()));
        listener.client.account_changed().await;
        listener.sees_jobs(&[]).await;
        *listener.account.write().await = None;
        listener.client.account_changed().await;
        assert!(listener.client.snapshot().await.waiting.is_empty());
    }

    #[tokio::test]
    async fn songs_of_a_playlist_are_listed_only_where_the_playlist_has_no_place() {
        let mut of_playlist = song("j1", "Salt Choir");
        of_playlist.from_playlist = true;
        let all = vec![of_playlist, song("j2", "Slow Harbor")];
        let (_server, listener) = Server::start(Ok(all)).await;
        listener.sees_jobs(&["j2"]).await;
        listener.client.list_playlist_songs();
        listener.sees_jobs(&["j1", "j2"]).await;
    }
}
