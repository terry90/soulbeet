use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use shared::failure::Failure;
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, ImportOutcome,
    PlaylistImportPreview, RetryPlaylistImportRequest,
};
use tokio::sync::RwLock;

use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;

/// Every song of a long playlist is looked up before the server answers.
const IMPORT_TIMEOUT: Duration = Duration::from_secs(180);

/// Reads an external playlist and imports it through the Soulbeet server.
#[derive(Clone)]
pub struct PlaylistImportClient {
    http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
}

/// The server's own reason for an error, when it gave one.
pub fn refusal_of(error: &CoreError) -> Option<Failure> {
    let CoreError::ServerHttp { body, .. } = error else {
        return None;
    };
    serde_json::from_value(crate::transfers::error_details(body)?).ok()
}

impl PlaylistImportClient {
    pub fn new(
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> CoreResult<Self> {
        let http = crate::api_http_client_builder()
            .read_timeout(IMPORT_TIMEOUT)
            .timeout(IMPORT_TIMEOUT)
            .build()?;
        Ok(Self {
            http,
            soulbeet_base_url,
            soulbeet_auth,
        })
    }

    pub async fn preview(&self, url: &str) -> CoreResult<PlaylistImportPreview> {
        let body = json!({ "url": url });
        self.ask("/api/playlists/import/preview", Some(body)).await
    }

    pub async fn commit(
        &self,
        request: &CommitPlaylistImportRequest,
    ) -> CoreResult<CommitPlaylistImportResponse> {
        let body = json!({ "req": request });
        self.ask("/api/playlists/import/commit", Some(body)).await
    }

    pub async fn retry_refused(
        &self,
        request: &RetryPlaylistImportRequest,
    ) -> CoreResult<Vec<ImportOutcome>> {
        let body = json!({ "req": request });
        self.ask("/api/playlists/import/retry-refused", Some(body))
            .await
    }

    /// Whether the account has a folder for new songs.
    pub async fn has_folder(&self) -> CoreResult<bool> {
        Ok(self
            .ask::<Option<Value>>("/api/folder", None)
            .await?
            .is_some())
    }

    async fn ask<T: DeserializeOwned>(&self, path: &str, body: Option<Value>) -> CoreResult<T> {
        let base = (self.soulbeet_base_url.as_deref().map(str::trim))
            .filter(|base| !base.is_empty())
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let url = format!("{}{path}", base.trim_end_matches('/'));
        let mut request = match body {
            Some(body) => self.http.post(url).json(&body),
            None => self.http.get(url),
        };
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let answer = request.send().await?;
        let status = answer.status();
        if !status.is_success() {
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: answer.text().await.unwrap_or_default(),
            });
        }
        Ok(answer.json().await?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use axum::extract::State;
    use axum::http::{StatusCode, Uri};
    use axum::{Json, Router};
    use shared::failure::FailureCode;
    use shared::playlist_import::{CommitPlaylistImportTrack, PlaylistImportTarget};

    use super::*;

    type Asked = Arc<Mutex<Vec<(String, Value)>>>;

    async fn client_with(status: StatusCode, answer: Value) -> (PlaylistImportClient, Asked) {
        let asked = Asked::default();
        let app = Router::new()
            .fallback(
                move |State(asked): State<Asked>, uri: Uri, body: String| async move {
                    let body = serde_json::from_str(&body).unwrap_or_default();
                    asked.lock().unwrap().push((uri.path().to_string(), body));
                    (status, Json(answer))
                },
            )
            .with_state(asked.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = PlaylistImportClient::new(Some(base), Arc::default()).unwrap();
        (client, asked)
    }

    fn request() -> CommitPlaylistImportRequest {
        CommitPlaylistImportRequest {
            target: PlaylistImportTarget::Create {
                name: "Night Walk".into(),
                comment: None,
                allow_duplicate_name: false,
            },
            tracks: vec![CommitPlaylistImportTrack {
                artist: "Hollow Pines".into(),
                title: "Wisteria".into(),
                album: None,
                duration_s: Some(200),
                recording_mbid: None,
            }],
            request_id: Some("one".into()),
        }
    }

    #[tokio::test]
    async fn an_import_sends_every_song_and_reads_the_answer_of_an_older_server() {
        let answer = json!({
            "batch_id": null, "playlist_id": "p", "playlist_name": "Night Walk",
            "already_in_library": 1, "queued_for_download": 0,
            "already_running": 0, "refused": 0,
        });
        let (client, asked) = client_with(StatusCode::OK, answer).await;
        let done = client.commit(&request()).await.unwrap();
        assert_eq!((done.already_in_library, done.refused), (1, 0));
        assert!(done.outcomes.is_empty());
        let asked = asked.lock().unwrap();
        assert_eq!(asked[0].0, "/api/playlists/import/commit");
        assert_eq!(asked[0].1["req"]["request_id"], "one");
        assert_eq!(asked[0].1["req"]["tracks"][0]["title"], "Wisteria");
    }

    #[tokio::test]
    async fn a_refusal_keeps_the_reason_of_the_server() {
        let answer = json!({ "data": { "ServerError": { "details": {
            "code": "playlist_name_taken", "stage": "playlist",
            "message": "taken", "retry": "not_retryable",
        }}}});
        let (client, _) = client_with(StatusCode::CONFLICT, answer).await;
        let error = client.commit(&request()).await.unwrap_err();
        assert_eq!(
            refusal_of(&error).unwrap().code,
            FailureCode::PlaylistNameTaken
        );

        let (client, _) = client_with(StatusCode::BAD_GATEWAY, json!("a proxy")).await;
        assert!(refusal_of(&client.commit(&request()).await.unwrap_err()).is_none());
    }

    #[tokio::test]
    async fn an_account_without_a_folder_is_told_from_one_with_a_folder() {
        for (answer, has_folder) in [(json!(null), false), (json!({ "id": "f" }), true)] {
            let (client, _) = client_with(StatusCode::OK, answer).await;
            assert_eq!(client.has_folder().await.unwrap(), has_folder);
        }
    }
}
