//! Asks the server for previews of songs that are not in the library.

use std::time::Duration;

use shared::clips::{ClipAnswer, ClipAsk, CLIP_WAIT_SECS};

use crate::{CoreError, CoreResult, SoulbeetCore};

impl SoulbeetCore {
    /// Which of these songs have a clip, and where the device streams it from. Only for a server
    /// whose bootstrap says `clips`, and only when `ClipRows` says so.
    pub async fn find_clips(&self, ask: &ClipAsk) -> CoreResult<ClipAnswer> {
        if self.is_offline_only() {
            return Err(CoreError::Offline("this needs the server".into()));
        }
        let base = self
            .config
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let mut request = self
            .sync
            .http
            .post(format!("{}/api/clips", base.trim_end_matches('/')))
            .timeout(Duration::from_secs(CLIP_WAIT_SECS))
            .json(&serde_json::json!({ "ask": ask }));
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let response = request.send().await?;
        let status = response.status();
        let body = response.text().await?;
        let refused = |body| CoreError::ServerHttp {
            status: status.as_u16(),
            body,
        };
        if !status.is_success() {
            return Err(refused(body));
        }
        // What does not parse can hold an address, which no error may repeat.
        serde_json::from_str(&body).map_err(|_| refused("no usable answer".into()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use shared::clips::{ClipAddress, ClipState};
    use tempfile::TempDir;

    use super::*;
    use crate::models::{ClientConfig, DevicePlatform, SoulbeetAuth};

    const ADDRESS: &str = "https://example.invalid/clip.m4a";

    type Asked = Arc<Mutex<Vec<Value>>>;

    async fn core(dir: &TempDir, status: StatusCode, answer: Value) -> (SoulbeetCore, Asked) {
        let asked = Asked::default();
        let heard = asked.clone();
        let route = post(
            move |headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers[header::COOKIE], "auth_token=cookie");
                heard.lock().unwrap().push(body);
                (status, Json(answer)).into_response()
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/music/", listener.local_addr().unwrap());
        let router = Router::new().nest("/music", Router::new().route("/api/clips", route));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("cookie".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: Default::default(),
        });
        (core.await.unwrap(), asked)
    }

    fn ask() -> ClipAsk {
        ClipAsk {
            keys: vec!["mb:track:a:b".into()],
            region: Some("FR".into()),
            words: None,
        }
    }

    #[tokio::test]
    async fn the_server_is_asked_as_the_signed_in_listener() {
        let dir = TempDir::new().unwrap();
        let state = json!({ "ready": { "address": ADDRESS, "seconds": 30, "other_edition": "B" } });
        let said = json!({ "clips": [{ "key": "mb:track:a:b", "state": state }] });
        let (core, asked) = core(&dir, StatusCode::OK, said).await;

        let answer = core.find_clips(&ask()).await.unwrap();

        let ready = ClipState::Ready {
            address: ClipAddress::new(ADDRESS.into()),
            seconds: 30,
            other_edition: Some("B".into()),
        };
        assert_eq!(answer.clips[0].state, ready);
        let sent = json!({ "ask": { "keys": ["mb:track:a:b"], "region": "FR", "words": null } });
        assert_eq!(*asked.lock().unwrap(), [sent]);
    }

    #[tokio::test]
    async fn offline_only_asks_for_no_clip() {
        let dir = TempDir::new().unwrap();
        let (core, asked) = core(&dir, StatusCode::OK, json!({})).await;
        core.set_offline_only(true);
        let refused = core.find_clips(&ask()).await;
        assert!(matches!(refused, Err(CoreError::Offline(_))));
        assert!(asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_answer_nobody_can_read_is_not_repeated_in_the_error() {
        let dir = TempDir::new().unwrap();
        let said = json!({ "clips": [{ "key": "mb:track:a:b", "state": ADDRESS }] });
        let (core, _) = core(&dir, StatusCode::OK, said).await;
        let error = core.find_clips(&ask()).await.unwrap_err();
        assert!(
            !format!("{error} {error:?}").contains("example"),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_refusal_is_an_error() {
        let dir = TempDir::new().unwrap();
        let (core, _) = core(&dir, StatusCode::UNAUTHORIZED, json!({})).await;
        let refused = core.find_clips(&ask()).await;
        assert!(matches!(
            refused,
            Err(CoreError::ServerHttp { status: 401, .. })
        ));
    }
}
