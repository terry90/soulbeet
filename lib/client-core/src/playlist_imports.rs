//! The songs of playlist imports that are on their way or need their listener.

use std::sync::Arc;

use reqwest::{Client, RequestBuilder};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::{json, Value};
use shared::download::{ImportChoice, MatchChoices};
use shared::playlist_import::ImportJobSummary;
use shared::transfers::TransferRefusal;
use tokio::sync::RwLock;

use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;
use crate::transfers::refused_as;

const JOBS: &str = "/api/playlists/import/jobs";

/// What the server keeps about them, and what a listener does with them. Nothing is kept here.
#[derive(Clone)]
pub struct PlaylistImportsClient {
    http: Client,
    base_url: Option<String>,
    auth: Arc<RwLock<Option<SoulbeetAuth>>>,
}

impl PlaylistImportsClient {
    pub fn new(
        http: Client,
        base_url: Option<String>,
        auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> Self {
        Self {
            http,
            base_url,
            auth,
        }
    }

    pub async fn list(&self) -> CoreResult<Vec<ImportJobSummary>> {
        self.answer(self.http.get(self.url("")?), TransferRefusal::of)
            .await
    }

    pub async fn choices(&self, job: &str) -> CoreResult<MatchChoices> {
        self.ask("/choices", json!({ "job_id": job })).await
    }

    pub async fn import(&self, job: &str, choice: ImportChoice) -> CoreResult<()> {
        let asked = json!({ "job_id": job, "decision": { "Import": choice } });
        let answer: CoreResult<IgnoredAny> = self.ask("/decide", asked).await;
        answer.map(|_| ()).map_err(|error| match error {
            CoreError::TransferRefused { reason, gone } => CoreError::TransferRefused {
                reason: reason.of_choice(&choice),
                gone,
            },
            error => error,
        })
    }

    /// Takes the source at this place for a song. None goes on without the song.
    pub async fn pick_source(&self, job: &str, place: Option<usize>) -> CoreResult<()> {
        let asked = json!({ "job_id": job, "candidate_index": place });
        let of = match place {
            Some(_) => TransferRefusal::of_source,
            None => TransferRefusal::of,
        };
        let request = self.http.post(self.url("/resolve")?).json(&asked);
        let IgnoredAny = self.answer(request, of).await?;
        Ok(())
    }

    pub async fn retry(&self, job: &str) -> CoreResult<()> {
        let IgnoredAny = self.ask("/retry", json!({ "job_id": job })).await?;
        Ok(())
    }

    /// Takes a failed song off the list. A retry brings it back.
    pub async fn remove(&self, job: &str) -> CoreResult<()> {
        let IgnoredAny = self.ask("/dismiss", json!({ "job_id": job })).await?;
        Ok(())
    }

    /// Takes everything that is over off the list, and says how much that was.
    pub async fn clear(&self) -> CoreResult<u64> {
        self.ask("/clear-finished", json!({})).await
    }

    fn url(&self, path: &str) -> CoreResult<String> {
        let base = (self.base_url.as_deref().map(str::trim))
            .filter(|base| !base.is_empty())
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        Ok(format!("{}{JOBS}{path}", base.trim_end_matches('/')))
    }

    async fn ask<T: DeserializeOwned>(&self, path: &str, body: Value) -> CoreResult<T> {
        let request = self.http.post(self.url(path)?).json(&body);
        self.answer(request, TransferRefusal::of).await
    }

    /// `of` reads why something was refused.
    async fn answer<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        of: fn(&Value) -> TransferRefusal,
    ) -> CoreResult<T> {
        let mut request = request.header("Accept", "application/json");
        if let Some(auth) = self.auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let answer = request.send().await?;
        let status = answer.status();
        if !status.is_success() {
            let body = answer.text().await.unwrap_or_default();
            return Err(refused_as(status.as_u16(), &body, of));
        }
        Ok(answer.json().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::{HeaderMap, Method, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use axum::{Json, Router};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use std::sync::Mutex;

    type Asked = Arc<Mutex<Vec<String>>>;

    async fn answer(
        State(asked): State<Asked>,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: String,
    ) -> Response {
        assert!(headers.contains_key("authorization"), "{uri}");
        let what = uri.path().trim_start_matches(JOBS).to_string();
        asked
            .lock()
            .unwrap()
            .push(format!("{method} {what} {body}"));
        let refusal = |code: FailureCode| {
            let details = Failure::new(code, Stage::Input, RetryAdvice::NotRetryable, "words");
            let body = json!({ "data": { "ServerError": { "details": details } } });
            (StatusCode::CONFLICT, Json(body)).into_response()
        };
        match what.as_str() {
            "" => Json(json!([{
                "job_id": "j1", "batch_id": "b1", "artist": "Aveline", "title": "Low Water",
                "state": "needs_decision",
            }]))
            .into_response(),
            "/choices" => Json(json!({
                "kind": "Track", "candidates": [], "missing_tags": true,
            }))
            .into_response(),
            "/decide" if body.contains("Auto") => Json("Importing").into_response(),
            "/decide" => refusal(FailureCode::ImportChoiceInvalid),
            "/resolve" if body.contains("null") => Json(Value::Null).into_response(),
            "/resolve" => refusal(FailureCode::UnknownHandle),
            "/dismiss" => Json(true).into_response(),
            "/clear-finished" => Json(3).into_response(),
            "/retry" => (StatusCode::BAD_GATEWAY, "upstream").into_response(),
            path => panic!("{path}"),
        }
    }

    async fn server() -> (PlaylistImportsClient, Asked) {
        let asked = Asked::default();
        let app = Router::new().fallback(answer).with_state(asked.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let auth = SoulbeetAuth::Bearer("token".into());
        let auth = Arc::new(RwLock::new(Some(auth)));
        let client = PlaylistImportsClient::new(crate::test_http_client(), Some(url), auth);
        (client, asked)
    }

    #[tokio::test]
    async fn every_request_is_the_one_of_the_website() {
        let (imports, asked) = server().await;
        assert_eq!(imports.list().await.unwrap()[0].title, "Low Water");
        assert!(imports.choices("j1").await.unwrap().missing_tags);
        imports.import("j1", ImportChoice::Auto).await.unwrap();
        imports.pick_source("j1", None).await.unwrap();
        imports.remove("j1").await.unwrap();
        assert_eq!(imports.clear().await.unwrap(), 3);
        let asked = asked.lock().unwrap();
        assert_eq!(
            *asked,
            [
                r#"GET  "#,
                r#"POST /choices {"job_id":"j1"}"#,
                r#"POST /decide {"decision":{"Import":"Auto"},"job_id":"j1"}"#,
                r#"POST /resolve {"candidate_index":null,"job_id":"j1"}"#,
                r#"POST /dismiss {"job_id":"j1"}"#,
                "POST /clear-finished {}",
            ]
        );
    }

    #[tokio::test]
    async fn a_refusal_says_what_was_wrong_with_what_was_asked() {
        let (imports, _asked) = server().await;
        let link = ImportChoice::MusicBrainz("https://musicbrainz.org/recording/1".into());
        for (answer, reason) in [
            (
                imports.import("j1", link).await,
                TransferRefusal::LinkUnusable,
            ),
            (
                imports.pick_source("j1", Some(2)).await,
                TransferRefusal::SourceGone,
            ),
        ] {
            let Err(CoreError::TransferRefused { reason: said, .. }) = answer else {
                panic!("{answer:?}");
            };
            assert_eq!(said, reason);
        }
        assert!(matches!(
            imports.retry("j1").await,
            Err(CoreError::ServerHttp { status: 502, .. })
        ));
    }
}
