//! Member remotes are live only. Never put shared songs in the library or actions in the outbox.
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use shared::member_remote::{MemberAccess, MemberAction, MemberPlayer};

use crate::{CoreError, CoreResult, SoulbeetCore};

impl SoulbeetCore {
    pub async fn member_access(&self) -> CoreResult<MemberAccess> {
        self.member_request("access", None).await
    }

    pub async fn grant_member(
        &self,
        revision: String,
        device_id: String,
        username: String,
    ) -> CoreResult<MemberAccess> {
        let body = json!({"revision": revision, "device_id": device_id, "username": username});
        self.member_request("grant", Some(body)).await
    }

    pub async fn revoke_member(
        &self,
        revision: String,
        grant_id: String,
    ) -> CoreResult<MemberAccess> {
        let body = json!({"revision": revision, "grant_id": grant_id});
        self.member_request("revoke", Some(body)).await
    }

    pub async fn member_players(&self) -> CoreResult<Vec<MemberPlayer>> {
        self.member_request("players", None).await
    }

    pub async fn control_member(
        &self,
        grant_id: String,
        session: String,
        action: MemberAction,
    ) -> CoreResult<()> {
        if matches!(action, MemberAction::Volume { volume } if !(0.0..=1.0).contains(&volume)) {
            return Err(CoreError::InvalidInput(
                "Volume must be between 0 and 1".into(),
            ));
        }
        let body = json!({"grant_id": grant_id, "session": session, "action": action});
        self.member_request("control", Some(body)).await
    }

    async fn member_request<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<Value>,
    ) -> CoreResult<T> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "Member controls require a connection".into(),
            ));
        }
        let changed = || CoreError::InvalidInput("Member account changed".into());
        let epoch = self.sync.history.epoch();
        // Bootstrap confirms the account even with listening history disabled. A new
        // sign-in can clear that binding before the next sync, so refresh it on reads.
        if body.is_none() && self.discovery_history_sync().is_none() {
            self.refresh_discovery_history().await?;
        }
        let (auth, account) = {
            let current = self.soulbeet_auth.read().await;
            let account = self.discovery_history_sync().ok_or_else(changed)?;
            (current.clone().ok_or_else(changed)?, account)
        };
        let url = format!("{}/api/connect/{path}", account.server);
        let request = match body {
            Some(mut data) => {
                data["account"] = Value::String(account.user_id);
                self.sync.http.post(url).json(&data)
            }
            None => self
                .sync
                .http
                .get(url)
                .query(&[("account", account.user_id)]),
        };
        if self.is_offline_only() || self.sync.history.epoch() != epoch {
            return Err(changed());
        }
        let (key, value) = auth.header_name_and_value();
        let response = request
            .header(key, value)
            .timeout(Duration::from_secs(5))
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(CoreError::ServerHttp {
                status: response.status().as_u16(),
                body: String::new(),
            });
        }
        let bytes = response.bytes().await?;
        if self.is_offline_only()
            || self.soulbeet_auth.read().await.as_ref() != Some(&auth)
            || self.sync.history.epoch() != epoch
        {
            return Err(changed());
        }
        Ok(serde_json::from_slice(if bytes.is_empty() {
            b"null"
        } else {
            &bytes
        })?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ClientConfig, DevicePlatform, SoulbeetAuth};
    use axum::{
        extract::Query,
        http::{HeaderMap, StatusCode},
        routing::{get, post},
        Json, Router,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tempfile::TempDir;
    use tokio::sync::Notify;

    async fn core(dir: &TempDir, routes: Router) -> SoulbeetCore {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/music/", listener.local_addr().unwrap());
        let routes = routes.route(
            "/music/api/settings",
            get(|| async {
                Json(json!({
                    "user_id":"listener", "scrobble_discovery_previews":false,
                    "scrobble_discovery_generation":0
                }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("current".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: Default::default(),
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn member_remote_access_uses_the_confirmed_account_and_revision() {
        let routes = Router::new()
            .route(
                "/music/api/connect/access",
                get(|headers: HeaderMap, Query(query): Query<Value>| async move {
                    assert_eq!(headers["cookie"], "auth_token=current");
                    assert_eq!(query, json!({"account":"listener"}));
                    Json(json!({"revision":"r1","grants":[]}))
                }),
            )
            .route(
                "/music/api/connect/grant",
                post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                    assert_eq!(headers["cookie"], "auth_token=current");
                    assert_eq!(body, json!({
                        "account":"listener", "revision":"r1", "device_id":"tv", "username":"Sam"
                    }));
                    Json(json!({"revision":"r2","grants":[{
                        "grant_id":"g1", "device_id":"tv", "device_name":"TV", "username":"Sam"
                    }]}))
                }),
            )
            .route(
                "/music/api/connect/revoke",
                post(|Json(body): Json<Value>| async move {
                    assert_eq!(body, json!({"account":"listener","revision":"r2","grant_id":"g1"}));
                    Json(json!({"revision":"r3","grants":[]}))
                }),
            );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes).await;
        let first = core.member_access().await.unwrap();
        let mut saved = core
            .grant_member(first.revision, "tv".into(), "Sam".into())
            .await
            .unwrap();
        let id = saved.grants.remove(0).grant_id;
        let last = core.revoke_member(saved.revision, id).await.unwrap();
        assert_eq!(last.revision, "r3");
        assert!(last.grants.is_empty());
    }

    #[tokio::test]
    async fn member_remote_never_replays_commands_or_queues_them_offline() {
        let sent = Arc::new(AtomicUsize::new(0));
        let writes = sent.clone();
        let routes = Router::new()
            .route(
                "/music/api/connect/players",
                get(|Query(query): Query<Value>| async move {
                    assert_eq!(query, json!({"account":"listener"}));
                    Json(json!([{
                        "grant_id":"g1","session":"current","owner":"Sam","device_name":"TV",
                        "title":"Song","artist":"Artist","playing":true,"position_ms":0,
                        "duration_ms":1000,"volume":null
                    }]))
                }),
            )
            .route(
                "/music/api/connect/control",
                post(move |Json(body): Json<Value>| async move {
                    let first = writes.fetch_add(1, Ordering::SeqCst) == 0;
                    let (action, status) = if first {
                        (json!({"type":"seek", "position_ms": 400}), StatusCode::OK)
                    } else {
                        (json!({"type":"next"}), StatusCode::BAD_GATEWAY)
                    };
                    assert_eq!(body, json!({
                        "account":"listener", "grant_id":"g1", "session":"current", "action":action
                    }));
                    (status, Json(Value::Null))
                }),
            );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes).await;
        let player = core.member_players().await.unwrap().remove(0);
        assert!(player.volume.is_none());
        let control =
            |action| core.control_member(player.grant_id.clone(), player.session.clone(), action);
        control(MemberAction::Seek { position_ms: 400 })
            .await
            .unwrap();
        assert!(matches!(
            control(MemberAction::Next).await,
            Err(CoreError::ServerHttp { status: 502, .. })
        ));
        core.set_offline_only(true);
        assert!(matches!(
            control(MemberAction::Next).await,
            Err(CoreError::Offline(_))
        ));
        assert!(matches!(
            core.member_players().await,
            Err(CoreError::Offline(_))
        ));
        assert_eq!(sent.load(Ordering::SeqCst), 2);
        assert_eq!(core.outbox_summary().await.unwrap().pending_count, 0);
    }

    #[tokio::test]
    async fn member_remote_discards_an_in_flight_response_after_sign_out() {
        let asked = Arc::new(Notify::new());
        let sent = asked.clone();
        let resume = Arc::new(Notify::new());
        let wait = resume.clone();
        let routes = Router::new().route(
            "/music/api/connect/players",
            get(move || async move {
                sent.notify_one();
                wait.notified().await;
                Json(json!([]))
            }),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes).await;
        let sign_out = async {
            tokio::time::timeout(Duration::from_secs(5), asked.notified())
                .await
                .unwrap();
            core.set_soulbeet_auth(None).await;
            resume.notify_one();
        };
        let (answer, ()) = tokio::join!(core.member_players(), sign_out);
        assert!(matches!(answer, Err(CoreError::InvalidInput(_))));
    }
}
