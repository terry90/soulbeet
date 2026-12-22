//! Whether a rating sync deletes the songs the listener rates one star, as far as this app knows.

use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;

use crate::error::{CoreError, CoreResult};
use crate::{SoulbeetAuth, SoulbeetCore};

#[derive(Default)]
struct Rule {
    auth: Option<SoulbeetAuth>,
    user_id: String,
    /// None: the server did not say, so it may be on.
    on: Option<bool>,
    started: u64,
    /// Answers to questions asked before this one are older than what is known.
    floor: u64,
}

/// What the server said last, for this session only. It is never stored, so an app that starts
/// without a connection does not take an old "off" for the truth.
#[derive(Default)]
pub(crate) struct OneStarRule(Mutex<Rule>);

impl OneStarRule {
    pub(crate) fn ask(&self) -> u64 {
        let mut rule = self.0.lock().unwrap();
        rule.started += 1;
        rule.started
    }

    pub(crate) fn answered(
        &self,
        question: u64,
        auth: &Option<SoulbeetAuth>,
        user_id: &str,
        on: Option<bool>,
    ) {
        let mut rule = self.0.lock().unwrap();
        if question < rule.floor {
            return;
        }
        rule.floor = question;
        rule.auth = auth.clone();
        rule.user_id = user_id.to_string();
        rule.on = on.filter(|_| !user_id.is_empty());
    }

    /// Nobody answered this question. Whose setting it is stays known.
    pub(crate) fn unanswered(&self, question: u64) {
        let mut rule = self.0.lock().unwrap();
        if question > rule.floor {
            rule.floor = question;
            rule.on = None;
        }
    }

    /// From here on only what is asked later counts.
    fn doubt(&self) {
        let mut rule = self.0.lock().unwrap();
        rule.started += 1;
        rule.floor = rule.started;
        rule.on = None;
    }

    fn known(&self, auth: &Option<SoulbeetAuth>) -> Option<bool> {
        let rule = self.0.lock().unwrap();
        rule.on.filter(|_| rule.auth == *auth)
    }

    fn account(&self, auth: &Option<SoulbeetAuth>) -> Option<String> {
        let rule = self.0.lock().unwrap();
        (!rule.user_id.is_empty() && rule.auth == *auth).then(|| rule.user_id.clone())
    }
}

#[derive(Deserialize)]
struct Saved {
    user_id: String,
    auto_delete_enabled: bool,
}

impl SoulbeetCore {
    /// None while nobody could ask: not read yet, a failed read, an old server, Offline Only.
    /// It does not mean off.
    pub fn one_star_deletion(&self) -> Option<bool> {
        if self.is_offline_only() {
            return None;
        }
        let auth = self.soulbeet_auth.try_read().ok()?;
        self.sync.one_star.known(&auth)
    }

    /// Asks the server. None when it does not know the setting.
    pub async fn refresh_one_star_deletion(&self) -> CoreResult<Option<bool>> {
        let asked = self.request_history(None).await;
        match self.one_star_deletion() {
            None => asked.map(|_| None),
            known => Ok(known),
        }
    }

    /// Writes this one setting, for the account it was read from. Nothing is known about it until
    /// the server has answered, and after a lost answer until it is asked again.
    pub async fn set_one_star_deletion(&self, on: bool) -> CoreResult<bool> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "one-star deletion requires a connection".into(),
            ));
        }
        let base = self
            .config
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let rule = &self.sync.one_star;
        let auth = self.soulbeet_auth.read().await.clone();
        let user_id = rule.account(&auth).ok_or_else(changed)?;
        rule.doubt();
        let mut request = self
            .sync
            .http
            .post(format!("{base}/api/settings"))
            .timeout(Duration::from_secs(10))
            .json(&serde_json::json!({
                "update": { "expected_user_id": user_id, "auto_delete_enabled": on }
            }));
        if let Some(auth) = &auth {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: String::new(),
            });
        }
        let saved = response.json::<Saved>().await?;
        if saved.user_id != user_id || saved.auto_delete_enabled != on {
            return Err(changed());
        }
        rule.doubt();
        rule.answered(rule.ask(), &auth, &user_id, Some(on));
        Ok(on)
    }
}

fn changed() -> CoreError {
    CoreError::InvalidInput("One-star deletion is not known for this account".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ClientConfig, DevicePlatform};
    use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
    use serde_json::{json, Value};
    use std::sync::Arc;
    use tempfile::TempDir;
    use tokio::sync::Notify;

    /// Answers with `reply` and notes what is written.
    #[derive(Default)]
    struct Server {
        reply: Mutex<Option<Value>>,
        bootstrap: Mutex<Value>,
        writes: Mutex<Vec<Value>>,
        hold: Mutex<Option<Arc<Notify>>>,
    }

    impl Server {
        fn says(&self, reply: Option<Value>) {
            *self.reply.lock().unwrap() = reply;
        }
    }

    fn settings(on: bool) -> Value {
        json!({
            "user_id": "u1",
            "auto_delete_enabled": on, "listenbrainz_token": "must-stay-private"
        })
    }

    async fn read(State(server): State<Arc<Server>>) -> Result<Json<Value>, StatusCode> {
        let reply = server.reply.lock().unwrap().clone();
        let hold = server.hold.lock().unwrap().clone();
        if let Some(hold) = hold {
            hold.notified().await;
        }
        reply.map(Json).ok_or(StatusCode::BAD_GATEWAY)
    }

    async fn write(
        State(server): State<Arc<Server>>,
        Json(body): Json<Value>,
    ) -> Result<Json<Value>, StatusCode> {
        server.writes.lock().unwrap().push(body);
        let reply = server.reply.lock().unwrap().clone();
        reply.map(Json).ok_or(StatusCode::BAD_GATEWAY)
    }

    async fn core() -> (Arc<SoulbeetCore>, Arc<Server>, TempDir) {
        let server = Arc::new(Server::default());
        let routes = Router::new()
            .route("/api/settings", get(read).post(write))
            .route(
                "/api/client/bootstrap",
                get(|State(server): State<Arc<Server>>| async move {
                    Json(server.bootstrap.lock().unwrap().clone())
                }),
            )
            .with_state(server.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let dir = TempDir::new().unwrap();
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(base),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("one".into())),
            navidrome: None,
            device_id: "device-1".into(),
            device_name: "Device".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: Default::default(),
        })
        .await
        .unwrap();
        (Arc::new(core), server, dir)
    }

    #[tokio::test]
    async fn it_is_off_only_while_the_server_says_so() {
        let (core, server, _dir) = core().await;
        assert_eq!(core.one_star_deletion(), None, "not read yet");
        server.says(Some(settings(false)));
        assert_eq!(core.refresh_one_star_deletion().await.unwrap(), Some(false));
        assert_eq!(core.one_star_deletion(), Some(false));

        server.says(None);
        assert!(core.refresh_one_star_deletion().await.is_err());
        assert_eq!(core.one_star_deletion(), None, "a failed read");

        server.says(Some(json!({"user_id": "u1"})));
        assert_eq!(core.refresh_one_star_deletion().await.unwrap(), None);
        assert_eq!(core.one_star_deletion(), None, "an old server");

        assert!(core.set_one_star_deletion(true).await.is_err());
        server.writes.lock().unwrap().clear();

        server.says(Some(settings(true)));
        core.refresh_one_star_deletion().await.unwrap();
        core.replace_auth(Some(SoulbeetAuth::SessionCookie("two".into())))
            .await
            .unwrap();
        assert_eq!(core.one_star_deletion(), None, "another sign-in");
        assert!(core.set_one_star_deletion(false).await.is_err());
        assert!(server.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_start_of_the_app_tells_it_too_and_a_missing_word_is_no_answer() {
        let (core, server, _dir) = core().await;
        let mut start = json!({
            "user_id": "u1", "username": "listener", "is_admin": false, "navidrome": null
        });
        *server.bootstrap.lock().unwrap() = start.clone();
        let boot = core.fetch_bootstrap().await.unwrap().unwrap();
        assert_eq!(boot.auto_delete_enabled, None);
        assert_eq!(core.one_star_deletion(), None);
        start["auto_delete_enabled"] = json!(true);
        *server.bootstrap.lock().unwrap() = start;
        core.fetch_bootstrap().await.unwrap();
        assert_eq!(core.one_star_deletion(), Some(true));
    }

    #[tokio::test]
    async fn a_change_writes_one_setting_and_leaves_a_doubt_when_it_gets_no_answer() {
        let (core, server, _dir) = core().await;
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        server.says(Some(settings(true)));
        assert!(core.set_one_star_deletion(true).await.unwrap());
        assert_eq!(core.one_star_deletion(), Some(true));
        assert_eq!(
            *server.writes.lock().unwrap(),
            [json!({"update": {"expected_user_id": "u1", "auto_delete_enabled": true}})]
        );

        server.says(None);
        assert!(core.set_one_star_deletion(false).await.is_err());
        assert_eq!(core.one_star_deletion(), None, "it may have been saved");
        server.says(Some(settings(false)));
        assert!(!core.set_one_star_deletion(false).await.unwrap(), "Retry");
        assert_eq!(core.one_star_deletion(), Some(false));
        assert!(core.set_one_star_deletion(true).await.is_err(), "not what was asked for");
        assert_eq!(core.one_star_deletion(), None);
    }

    #[tokio::test]
    async fn an_answer_from_before_the_change_does_not_undo_it() {
        let (core, server, _dir) = core().await;
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        let hold = Arc::new(Notify::new());
        *server.hold.lock().unwrap() = Some(hold.clone());
        let late = tokio::spawn({
            let core = core.clone();
            async move { core.refresh_one_star_deletion().await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        server.says(Some(settings(true)));
        core.set_one_star_deletion(true).await.unwrap();
        hold.notify_one();
        assert_eq!(late.await.unwrap().unwrap(), Some(true));
        assert_eq!(core.one_star_deletion(), Some(true));
    }
}
