//! What the Download options page asks the server: where a song or an album is offered, and to
//! queue the songs that were picked.

use std::sync::Arc;

use reqwest::{Client, RequestBuilder};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use shared::download::{
    DownloadQuery, DownloadableItem, QueuedDownload, SearchResult, SentFile, SentFileState,
};
use shared::failure::Failure;
use shared::source_pick::request_failure;
use shared::waiting::{FoundSources, WaitingRequest};
use tokio::sync::{watch, RwLock};

use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;
use crate::transfers::error_details;

#[derive(Clone)]
pub struct SourcesClient {
    http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    /// Goes up when there may be fewer or more songs that need a source.
    changes: watch::Sender<u64>,
}

impl SourcesClient {
    pub fn new(
        http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> Self {
        Self {
            http,
            soulbeet_base_url: crate::normalize_base_url(soulbeet_base_url),
            soulbeet_auth,
            changes: watch::channel(0).0,
        }
    }

    pub(crate) fn telling(self, changes: watch::Sender<u64>) -> Self {
        Self { changes, ..self }
    }

    fn url(&self, path: &str) -> CoreResult<String> {
        let base = self.soulbeet_base_url.as_deref();
        let base = base.ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        Ok(format!("{base}{path}"))
    }

    async fn answer<T: DeserializeOwned>(&self, request: RequestBuilder) -> CoreResult<T> {
        let mut request = request.header("Accept", "application/json");
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: response.text().await.unwrap_or_default(),
            });
        }
        Ok(response.json().await?)
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> CoreResult<T> {
        self.answer(self.http.get(self.url(path)?)).await
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> CoreResult<T> {
        self.answer(self.http.post(self.url(path)?).json(&body))
            .await
    }

    /// The ids of the services that are on.
    pub async fn services(&self) -> CoreResult<Vec<String>> {
        #[derive(Deserialize)]
        struct Enabled {
            id: String,
        }
        let on: Vec<Enabled> = self.get("/api/backends/enabled").await?;
        Ok(on.into_iter().map(|service| service.id).collect())
    }

    /// Whether the user lets lossy services be searched.
    pub async fn takes_lossy(&self) -> CoreResult<bool> {
        let settings: Value = self.get("/api/settings").await?;
        Ok(settings.get("lossy_fallback").and_then(Value::as_str) != Some("never"))
    }

    /// Whether the user has a folder to download to.
    pub async fn has_folder(&self) -> CoreResult<bool> {
        let folder: Option<Value> = self.get("/api/folder").await?;
        Ok(folder.is_some())
    }

    /// Gives the id of the search.
    pub async fn start_search(&self, query: &DownloadQuery) -> CoreResult<String> {
        self.post("/api/download/search/start", json!({ "data": query }))
            .await
    }

    pub async fn poll_search(&self, search_id: &str) -> CoreResult<SearchResult> {
        let body = json!({ "input": { "search_id": search_id } });
        self.post("/api/download/search/poll", body).await
    }

    /// What became of each song, or why the server refused the whole request, where it said so.
    pub async fn queue(
        &self,
        search_id: &str,
        items: &[DownloadableItem],
    ) -> Result<Vec<QueuedDownload>, Option<Failure>> {
        let body = json!({ "req": { "search_id": search_id, "items": items } });
        let answer = self.post("/api/downloads/queue", body).await;
        self.changes.send_modify(|changes| *changes += 1);
        answer.map_err(|error| match error {
            CoreError::ServerHttp { status, body } => {
                request_failure(status, error_details(&body).as_ref())
            }
            _ => None,
        })
    }

    /// The songs and albums whose listener has to pick a source.
    pub(crate) async fn waiting(&self) -> CoreResult<Vec<WaitingRequest>> {
        self.get("/api/downloads/waiting").await
    }

    /// What was found for one of them, or none when it waits no more.
    pub async fn waiting_sources(&self, job_id: &str) -> CoreResult<Option<FoundSources>> {
        let body = json!({ "job_id": job_id });
        let found: Option<FoundSources> = self.post("/api/downloads/waiting/sources", body).await?;
        if found.is_none() {
            self.changes.send_modify(|changes| *changes += 1);
        }
        Ok(found)
    }

    pub(crate) async fn dismiss_waiting(&self, job_id: &str) -> CoreResult<()> {
        let body = json!({ "job_id": job_id });
        self.post("/api/downloads/waiting/dismiss", body).await
    }

    /// What became of files that were sent before, when the answer never came.
    pub async fn sent(
        &self,
        search_id: &str,
        files: &[SentFile],
    ) -> CoreResult<Vec<SentFileState>> {
        let body = json!({ "req": { "search_id": search_id, "files": files } });
        self.post("/api/downloads/sent", body).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use shared::download::SearchState;
    use shared::failure::{FailureCode, RetryAdvice, Stage};

    type Sent = Arc<Mutex<Vec<Value>>>;

    async fn client(routes: Router) -> SourcesClient {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/music/", listener.local_addr().unwrap());
        let app = Router::new().nest("/music", routes);
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        SourcesClient::new(
            crate::test_http_client(),
            Some(server),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("t".into())))),
        )
    }

    fn song(id: &str) -> DownloadableItem {
        let song = json!({
            "id": id, "backend": "slskd", "source": "alice", "title": id, "artist": "",
            "album": "", "quality": "FLAC", "quality_score": 1.0,
        });
        serde_json::from_value(song).unwrap()
    }

    #[tokio::test]
    async fn says_which_services_are_on_and_what_the_user_takes() {
        let routes = Router::new()
            .route(
                "/api/backends/enabled",
                get(|headers: HeaderMap| async move {
                    assert_eq!(headers["authorization"], "Bearer t");
                    Json(json!([{ "id": "slskd", "name": "Soulseek" }, { "id": "archive" }]))
                }),
            )
            .route(
                "/api/settings",
                get(|| async { Json(json!({ "lossy_fallback": "never" })) }),
            )
            .route("/api/folder", get(|| async { Json(Value::Null) }));
        let client = client(routes).await;
        assert_eq!(client.services().await.unwrap(), ["slskd", "archive"]);
        assert!(!client.takes_lossy().await.unwrap());
        assert!(!client.has_folder().await.unwrap());
    }

    #[tokio::test]
    async fn searches_and_queues_in_the_words_of_the_server() {
        let sent = Sent::default();
        let keep = |answer: Value| {
            post(
                move |State(sent): State<Sent>, Json(body): Json<Value>| async move {
                    sent.lock().unwrap().push(body);
                    Json(answer)
                },
            )
        };
        let queued = json!([
            { "id": "t1", "source": "alice", "item": "one", "size": 1, "status": "Enqueued" },
        ]);
        let found =
            json!({ "groups": [], "search_id": "s1", "has_more": false, "state": "Completed" });
        let routes = Router::new()
            .route("/api/download/search/start", keep(json!("s1")))
            .route("/api/download/search/poll", keep(found))
            .route("/api/downloads/queue", keep(queued))
            .with_state(sent.clone());
        let client = client(routes).await;

        let mut query = DownloadQuery::new(Vec::new());
        query.backend = Some("slskd".to_string());
        assert_eq!(client.start_search(&query).await.unwrap(), "s1");
        let found = client.poll_search("s1").await.unwrap();
        assert_eq!(found.state, SearchState::Completed);
        let answer = client
            .queue("s1", &[song("one"), song("two")])
            .await
            .unwrap();
        assert_eq!(answer.len(), 1);

        let sent = sent.lock().unwrap();
        assert_eq!(sent[0]["data"]["backend"], "slskd");
        assert_eq!(sent[1], json!({ "input": { "search_id": "s1" } }));
        assert_eq!(sent[2]["req"]["search_id"], "s1");
        assert_eq!(sent[2]["req"]["items"][1]["id"], "two");
    }

    #[tokio::test]
    async fn tells_a_refused_request_from_one_that_may_have_been_carried_out() {
        let failure = Failure::new(
            FailureCode::FolderRequired,
            Stage::Enqueue,
            RetryAdvice::NeedsUser,
            "no folder".to_string(),
        );
        let refused = json!({
            "message": "error running server function",
            "code": 409,
            "data": { "ServerError": { "message": "no folder", "code": 409, "details": failure } },
        });
        let answers: Vec<(StatusCode, String)> = vec![
            (StatusCode::CONFLICT, refused.to_string()),
            (StatusCode::TOO_MANY_REQUESTS, "slow down".to_string()),
            (StatusCode::BAD_GATEWAY, "<html>".to_string()),
        ];
        let left = Arc::new(Mutex::new(answers));
        let routes = Router::new().route(
            "/api/downloads/queue",
            post(move || async move {
                let answer: Response = left.lock().unwrap().remove(0).into_response();
                answer
            }),
        );
        let client = client(routes).await;
        let refusal = |answer: Result<_, Option<Failure>>| answer.unwrap_err().map(|why| why.code);

        let picked = [song("one")];
        let answer = client.queue("s1", &picked).await;
        assert_eq!(refusal(answer), Some(FailureCode::FolderRequired));
        let answer = client.queue("s1", &picked).await;
        assert_eq!(refusal(answer), Some(FailureCode::RateLimited));
        assert_eq!(refusal(client.queue("s1", &picked).await), None);
    }
}
