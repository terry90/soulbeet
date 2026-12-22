//! One-time codes that sign this listener in on another device. The server checks the session of
//! every request and only knows a code to the account that made it.

use serde::de::DeserializeOwned;
use serde_json::json;
use shared::handoff::{CreatePairingResponse, PairingStatusResponse};
use url::Url;

use super::TransfersClient;
use crate::error::{CoreError, CoreResult};

/// The answer, or the body of the refusal with its `details` for [`super::error_details`].
async fn read<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> CoreResult<T> {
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

impl TransfersClient {
    pub async fn create_pairing_code(&self) -> CoreResult<CreatePairingResponse> {
        let url = self.endpoint_url("/api/auth/pairing/create")?;
        read(self.authorized_post(&url).await.json(&json!({}))).await
    }

    pub async fn pairing_status(&self, id: &str) -> CoreResult<PairingStatusResponse> {
        let url = self.endpoint_url("/api/auth/pairing/status")?;
        let url = Url::parse_with_params(&url, [("id", id)])?;
        read(self.authorized(self.http.get(url)).await).await
    }

    pub async fn revoke_pairing_code(&self, id: &str) -> CoreResult<()> {
        let url = self.endpoint_url("/api/auth/pairing/revoke")?;
        let body = json!({ "pairing_id": id });
        read(self.authorized_post(&url).await.json(&body)).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::extract::{Query, Request};
    use axum::http::{header, StatusCode};
    use axum::middleware::{from_fn, Next};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::Value;
    use shared::handoff::PairingState;
    use tokio::sync::RwLock;

    use super::*;
    use crate::error_details;
    use crate::models::SoulbeetAuth;

    async fn client_of(app: Router) -> TransfersClient {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let auth = SoulbeetAuth::Bearer("session".into());
        TransfersClient::new(
            crate::test_http_client(),
            Some(base),
            Arc::new(RwLock::new(Some(auth))),
        )
    }

    async fn only_with_session(request: Request, next: Next) -> Response {
        if request.headers()[header::AUTHORIZATION] == "Bearer session" {
            next.run(request).await
        } else {
            StatusCode::UNAUTHORIZED.into_response()
        }
    }

    #[tokio::test]
    async fn a_code_is_made_followed_and_given_back_with_the_session_of_this_device() {
        let app = Router::new()
            .route(
                "/api/auth/pairing/create",
                post(|| async {
                    Json(json!({
                        "pairing_id": "a/b", "server_url": "https://music.example.com",
                        "qr_uri": "", "qr_svg": "", "manual_code": "0000-0000",
                        "expires_at": 90, "ttl_secs": 90, "is_cleartext_public_http": false,
                    }))
                }),
            )
            .route(
                "/api/auth/pairing/status",
                get(|Query(asked): Query<Vec<(String, String)>>| async move {
                    assert_eq!(asked, [("id".to_string(), "a/b".to_string())]);
                    Json(json!({"state": "pending", "expires_in_secs": 41}))
                }),
            )
            .route(
                "/api/auth/pairing/revoke",
                post(|Json(body): Json<Value>| async move {
                    assert_eq!(body, json!({"pairing_id": "a/b"}));
                    Json(Value::Null)
                }),
            )
            .layer(from_fn(only_with_session));
        let client = client_of(app).await;

        let code = client.create_pairing_code().await.unwrap();
        assert_eq!((code.pairing_id.as_str(), code.ttl_secs), ("a/b", 90));
        let status = client.pairing_status(&code.pairing_id).await.unwrap();
        assert_eq!(status.state, PairingState::Pending);
        assert_eq!(status.expires_in_secs, Some(41));
        client.revoke_pairing_code(&code.pairing_id).await.unwrap();
    }

    #[tokio::test]
    async fn a_refusal_keeps_its_status_and_details() {
        let app = Router::new().route(
            "/api/auth/pairing/create",
            post(|| async {
                let details = json!({"reason": "wait", "seconds": 42});
                let error = json!({"message": "Too many", "code": 429, "details": details});
                let body = json!({"message": "Too many", "data": {"ServerError": error}});
                (StatusCode::TOO_MANY_REQUESTS, Json(body))
            }),
        );
        let refused = client_of(app).await.create_pairing_code().await;
        let Err(CoreError::ServerHttp { status, body }) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(status, 429);
        assert_eq!(
            error_details(&body),
            Some(json!({"reason": "wait", "seconds": 42}))
        );
        assert_eq!(error_details("<html>Bad gateway</html>"), None);
    }
}
