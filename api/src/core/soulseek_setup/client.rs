use std::time::Duration;

use reqwest::{Client, Method, Response};
use serde_json::Value;
use tokio::time::{sleep, Instant};

use super::config::Config;

pub(super) struct Slskd {
    client: Client,
    url: String,
    key: String,
}

pub(super) fn connected(state: &Value, username: &str) -> bool {
    !username.is_empty()
        && state["server"]["isConnected"] == true
        && state["server"]["isLoggedIn"] == true
        && state["pendingReconnect"] != true
        && state["user"]["username"] == username
}

/// Only the untouched state of a freshly started slskd. Never override a
/// user disconnect, a rejected password, a kick, or a watchdog retry.
pub(super) fn just_started(state: &Value) -> bool {
    state["server"]["state"] == "None"
        && state["server"]["isConnected"] == false
        && state["connectionWatchdog"]["isEnabled"] == false
}

fn scanned(state: &Value) -> Option<u64> {
    let shares = &state["shares"];
    if shares["ready"] != true
        || ["faulted", "cancelled", "scanning", "scanPending"]
            .iter()
            .any(|k| shares[*k] == true)
    {
        return None;
    }
    shares["files"].as_u64()
}

impl Slskd {
    pub fn new(url: &str, config: &Config) -> Result<Self, String> {
        Ok(Self {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .map_err(|_| "connection")?,
            url: url.into(),
            key: config.key().into(),
        })
    }

    async fn request(&self, method: Method, path: &str) -> Result<Response, String> {
        let disconnect = method == Method::DELETE;
        let mut req = self
            .client
            .request(method, format!("{}/{path}", self.url))
            .header("X-API-Key", &self.key);
        if disconnect {
            req = req.json("Disconnected by Soulbeet");
        }
        let response = req.send().await.map_err(|_| "connection")?;
        if !response.status().is_success() {
            return Err("connection".into());
        }
        Ok(response)
    }

    pub async fn get(&self, path: &str) -> Result<Value, String> {
        self.request(Method::GET, path)
            .await?
            .json()
            .await
            .map_err(|_| "connection".into())
    }

    pub async fn wait_loaded(&self, config: &Config) -> Result<(), String> {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if self.get("options").await.is_ok_and(|o| config.loaded(&o)) {
                return Ok(());
            }
            sleep(Duration::from_millis(200)).await;
        }
        Err("connection".into())
    }

    pub async fn disconnect(&self) -> Result<(), String> {
        self.request(Method::DELETE, "server").await?;
        let state = self.get("application").await?;
        if state["server"]["isConnected"] != false
            || state["server"]["isLoggedIn"] != false
            || state["connectionWatchdog"]["isEnabled"] == true
        {
            return Err("connection".into());
        }
        Ok(())
    }

    pub async fn connect(&self, username: &str) -> Result<(), String> {
        if connected(&self.get("application").await?, username) {
            return Ok(());
        }
        self.request(Method::PUT, "server").await?;
        let until = Instant::now() + Duration::from_secs(7);
        let mut attempts = 0;
        while Instant::now() < until {
            let state = self.get("application").await?;
            attempts += 1;
            if connected(&state, username) {
                return Ok(());
            }
            if attempts >= 3
                && state["connectionWatchdog"]["isEnabled"] == false
                && state["server"]["isConnected"] == false
                && state["server"]["isTransitioning"] != true
            {
                return Err("login".into());
            }
            sleep(Duration::from_millis(250)).await;
        }
        Err("connection".into())
    }

    pub async fn files(&self, config: &Config, state: &Value) -> Option<u64> {
        let grant = config.grant.as_ref()?;
        let count = scanned(state)?;
        // A ready application snapshot alone may describe the previous grant.
        let hosts = self.get("shares").await.ok()?;
        let mut shares = hosts
            .as_object()?
            .values()
            .filter_map(Value::as_array)
            .flatten();
        let share = shares.next()?;
        (shares.next().is_none()
            && share["alias"] == "Music"
            && share["localPath"] == grant.share_path()
            && share["files"].as_u64() == Some(count))
        .then_some(count)
    }

    pub async fn scan(&self, clearing: bool) -> Result<(), String> {
        // slskd accepts a PUT during an active scan but can ignore it.
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let state = self.get("application").await?;
            if state["shares"]["scanning"] != true {
                break;
            }
            if Instant::now() >= until {
                return Err("sharing".into());
            }
            sleep(Duration::from_millis(250)).await;
        }
        self.request(Method::PUT, "shares")
            .await
            .map_err(|_| "sharing")?;
        if clearing {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                let state = self.get("application").await?;
                if scanned(&state) == Some(0) {
                    break;
                }
                if Instant::now() >= until {
                    return Err("sharing".into());
                }
                sleep(Duration::from_millis(250)).await;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::soulseek_setup::config::{init, Grant};
    use axum::{
        routing::{get, put},
        Json, Router,
    };
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn only_a_fresh_sidecar_can_resume_the_saved_login() {
        let mut state = json!({
            "server": {"state":"None", "isConnected":false},
            "connectionWatchdog":{"isEnabled":false},
        });
        assert!(just_started(&state));
        state["connectionWatchdog"]["isEnabled"] = true.into();
        assert!(!just_started(&state));
        state["connectionWatchdog"]["isEnabled"] = false.into();
        state["server"]["state"] = "Disconnected".into();
        assert!(!just_started(&state));
        assert!(!just_started(&Value::Null));
    }

    #[test]
    fn current_account_and_completed_scan_are_required() {
        let mut state = json!({
            "server": {"isConnected": true, "isLoggedIn": true},
            "user": {"username":"listener"},
            "shares": {"ready":true, "files":0},
        });
        assert!(connected(&state, "listener"));
        assert!(!connected(&state, "other"));
        state["pendingReconnect"] = true.into();
        assert!(!connected(&state, "listener"));
        state["pendingReconnect"] = false.into();
        state["server"]["isLoggedIn"] = false.into();
        assert!(!connected(&state, "listener"));
        assert!(!connected(&Value::Null, "listener"));
        assert_eq!(scanned(&state), Some(0));
        for key in ["faulted", "cancelled", "scanning", "scanPending"] {
            state["shares"][key] = true.into();
            assert_eq!(scanned(&state), None);
            state["shares"][key] = false.into();
        }
    }

    #[tokio::test]
    async fn rejected_login_disconnected_and_stale_share_count_not_returned() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("slskd.yml");
        init(&path).unwrap();
        let mut config = Config::read(&path).unwrap();
        let grant = Grant {
            id: Uuid::new_v4(),
            owner: "owner".into(),
            folder: "library".into(),
            path: temp.path().into(),
        };
        let local = grant.share_path();
        config.grant = Some(grant);
        let router = Router::new()
            .route(
                "/application",
                get(|| async {
                    Json(json!({
                        "server": {"isConnected":false, "isLoggedIn":false},
                        "connectionWatchdog":{"isEnabled":false},
                        "shares":{"ready":true, "files":0},
                    }))
                }),
            )
            .route(
                "/server",
                put(|| async {}).delete(|Json(_): Json<String>| async {}),
            )
            .route(
                "/shares",
                get(move || async move {
                    Json(json!({"local":[{"alias":"Music","localPath":local,"files":1}]}))
                })
                .put(|| async {}),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stub = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = Slskd::new(&url, &config).unwrap();
        assert_eq!(client.connect("listener").await.unwrap_err(), "login");
        client.disconnect().await.unwrap();
        client.scan(true).await.unwrap();
        let state = json!({"shares":{"ready":true, "files":1}});
        assert_eq!(client.files(&config, &state).await, Some(1));
        config.grant.as_mut().unwrap().id = Uuid::new_v4();
        assert_eq!(client.files(&config, &state).await, None);
        stub.abort();
    }
}
