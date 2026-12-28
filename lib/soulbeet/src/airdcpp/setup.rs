//! The bundled AirDC++ instance has a single favorite, with no shares or admin login.
//! The downloader can check its mount but cannot change hubs. Only setup can do that.

use super::{health, models::Id, models::SessionSelf, AirdcppError, Sidecar};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

pub const BUNDLED_URL: &str = "http://airdcpp:5600";
const NAME: &str = "Soulbeet";

#[derive(Deserialize)]
struct Favorite {
    id: u64,
    name: String,
    hub_url: String,
    nick: String,
    auto_connect: bool,
    has_password: bool,
}

#[derive(Deserialize)]
struct Hub {
    id: u64,
    favorite_hub: Option<u64>,
    hub_url: String,
    connect_state: Id,
    settings: HubSettings,
}

#[derive(Deserialize)]
struct HubSettings {
    nick: String,
}

impl Hub {
    fn connected(&self, favorite: &Favorite) -> bool {
        self.favorite_hub == Some(favorite.id)
            && self.hub_url == favorite.hub_url
            && self.settings.nick == favorite.nick
            && self.connect_state.id == "connected"
    }
}

pub struct ManagedHub {
    pub nick: String,
    pub url: String,
    pub connected: bool,
}

impl Sidecar {
    /// Verify the actual downloader's login, privacy settings and write access before joining.
    pub async fn check_bundled_downloads(&self, path: &Path) -> Result<(), AirdcppError> {
        let session: SessionSelf = self.get("sessions/self").await?;
        let missing = health::missing(&session.user.permissions);
        if !missing.is_empty() {
            return Err(AirdcppError::MissingPermissions(missing));
        }
        let settings: Value = self
            .post(
                "settings/get",
                &json!({"keys": [
                    "connection_mode_v4", "connection_mode_v6", "use_partial_sharing",
                    "language_file", "download_directory"
                ]}),
            )
            .await?;
        let roots: Vec<Value> = self.get("share/grouped_root_paths").await?;
        if session.user.permissions.iter().any(|p| p == "admin")
            || !roots.is_empty()
            || settings["use_partial_sharing"] != false
            || settings["connection_mode_v4"] != 2
            || settings["connection_mode_v6"] != 2
            || settings["language_file"] != ""
            || settings["download_directory"] != "/Downloads/"
        {
            return Err(AirdcppError::Forbidden(
                "Unexpected sidecar settings".into(),
            ));
        }
        health::probe(self, "/Downloads/", path).await
    }

    /// AirDC++ assigns new IDs at boot. Never edit a different favorite or close another hub.
    async fn managed(&self) -> Result<(Option<Favorite>, Option<Hub>), AirdcppError> {
        let mut favorites: Vec<Favorite> = self.get("favorite_hubs/0/2").await?;
        let mut hubs: Vec<Hub> = self.get("hubs").await?;
        if favorites.len() > 1
            || hubs.len() > 1
            || favorites
                .first()
                .is_some_and(|f| f.name != NAME || f.has_password)
            || hubs.first().is_some_and(|h| {
                !favorites
                    .first()
                    .is_some_and(|f| h.favorite_hub == Some(f.id) && h.hub_url == f.hub_url)
            })
        {
            return Err(AirdcppError::Forbidden(
                "Unexpected hub configuration".into(),
            ));
        }
        Ok((favorites.pop(), hubs.pop()))
    }

    pub async fn managed_hub(&self) -> Result<Option<ManagedHub>, AirdcppError> {
        let (favorite, hub) = self.managed().await?;
        Ok(favorite.map(|f| ManagedHub {
            connected: f.auto_connect && hub.is_some_and(|h| h.connected(&f)),
            nick: f.nick,
            url: f.hub_url,
        }))
    }

    async fn reconnect(&self, favorite: &Favorite, on: bool) -> Result<(), AirdcppError> {
        let path = format!("favorite_hubs/{}", favorite.id);
        let saved: Favorite = self
            .send(Method::PATCH, &path, Some(&json!({"auto_connect": on})))
            .await?
            .json()?;
        if saved.auto_connect != on || saved.id != favorite.id {
            return Err(AirdcppError::NoHub);
        }
        Ok(())
    }

    async fn disconnect(&self, favorite: &Favorite, hub: Option<Hub>) -> Result<(), AirdcppError> {
        if favorite.auto_connect {
            self.reconnect(favorite, false).await?;
        }
        if let Some(hub) = hub {
            self.send(Method::DELETE, &format!("hubs/{}", hub.id), None)
                .await?
                .done()?;
            if !self.get::<Vec<Hub>>("hubs").await?.is_empty() {
                return Err(AirdcppError::NoHub);
            }
        }
        Ok(())
    }

    pub async fn disable_managed_hub(&self) -> Result<(), AirdcppError> {
        let (favorite, hub) = self.managed().await?;
        if let Some(favorite) = favorite {
            self.disconnect(&favorite, hub).await?;
        }
        Ok(())
    }

    /// Remember a rejected nickname for editing but never reconnect to that hub on startup.
    pub async fn configure_managed_hub(&self, nick: &str, url: &str) -> Result<(), AirdcppError> {
        let (favorite, hub) = self.managed().await?;
        let body = json!({
            "name": NAME, "hub_url": url, "nick": nick,
            "auto_connect": false, "nmdc_encoding": "CP1252"
        });
        let saved: Favorite = if let Some(favorite) = favorite {
            if favorite.nick == nick
                && favorite.hub_url == url
                && favorite.auto_connect
                && hub.as_ref().is_some_and(|h| h.connected(&favorite))
            {
                return Ok(());
            }
            self.disconnect(&favorite, hub).await?;
            let path = format!("favorite_hubs/{}", favorite.id);
            self.send(Method::PATCH, &path, Some(&body)).await?.json()?
        } else {
            self.post("favorite_hubs", &body).await?
        };
        if saved.nick != nick || saved.hub_url != url || saved.auto_connect || saved.has_password {
            return Err(AirdcppError::NoHub);
        }
        let result = self.join(&saved).await;
        if result.is_err() {
            // AirDC++ will retry a disconnected open hub even when auto_connect is false.
            self.disable_managed_hub().await?;
        }
        result
    }

    async fn join(&self, favorite: &Favorite) -> Result<(), AirdcppError> {
        let opened: Hub = self
            .post("hubs", &json!({"hub_url": favorite.hub_url}))
            .await?;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let hubs: Vec<Hub> = self.get("hubs").await?;
            let [hub] = hubs.as_slice() else { break };
            if hub.id != opened.id {
                break;
            }
            if hub.connected(favorite) {
                return self.reconnect(favorite, true).await;
            }
            if matches!(
                hub.connect_state.id.as_str(),
                "disconnected" | "redirect" | "password"
            ) {
                break;
            }
        }
        Err(AirdcppError::NoHub)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airdcpp::{Connection, PERMISSIONS};
    use crate::test_http::{serve, Reply};

    const HUB: &str = "adcs://hub.example.org:411";

    fn client(url: String) -> Sidecar {
        Sidecar::new(Connection {
            url,
            username: "setup".into(),
            password: uuid::Uuid::new_v4().to_string(),
        })
        .unwrap()
    }

    fn ok(value: Value) -> Reply {
        Reply {
            status: 200,
            body: value.to_string(),
        }
    }

    fn favorite(connected: bool) -> Value {
        json!({"id":7, "name":NAME, "nick":"listener", "hub_url":HUB,
            "auto_connect":connected, "has_password":false})
    }

    fn active(state: &str) -> Value {
        json!({"id":8, "favorite_hub":7, "hub_url":HUB, "settings":{"nick":"listener"},
            "connect_state":{"id":state}})
    }

    #[tokio::test]
    async fn remembers_a_verified_login_then_disconnects_and_disables_reconnect() {
        let (url, seen) = serve(vec![
            ok(json!([])),
            ok(json!([])),
            ok(favorite(false)),
            ok(active("connecting")),
            ok(json!([active("connected")])),
            ok(favorite(true)),
            ok(json!([favorite(true)])),
            ok(json!([active("connected")])),
            ok(favorite(false)),
            Reply {
                status: 204,
                body: String::new(),
            },
            ok(json!([])),
        ]);
        let sidecar = client(url);
        sidecar
            .configure_managed_hub("listener", HUB)
            .await
            .unwrap();
        sidecar.disable_managed_hub().await.unwrap();
        let requests = seen.lock().unwrap();
        let body = |index: usize| serde_json::from_str::<Value>(&requests[index].body).unwrap();
        assert_eq!(requests[2].target, "/api/v1/favorite_hubs");
        assert_eq!(body(2)["auto_connect"], false);
        assert_eq!(body(2)["nick"], "listener");
        assert_eq!(body(3), json!({"hub_url":HUB}));
        assert_eq!(requests[5].target, "/api/v1/favorite_hubs/7");
        assert_eq!(body(5), json!({"auto_connect":true}));
        assert_eq!(body(8), json!({"auto_connect":false}));
        assert_eq!(requests[9].method, "DELETE");
        assert_eq!(requests[9].target, "/api/v1/hubs/8");
    }

    #[tokio::test]
    async fn a_failed_login_closes_the_open_hub_without_enabling_reconnect() {
        let (url, seen) = serve(vec![
            ok(json!([favorite(false)])),
            ok(json!([])),
            ok(favorite(false)),
            ok(active("connecting")),
            ok(json!([active("disconnected")])),
            ok(json!([favorite(false)])),
            ok(json!([active("disconnected")])),
            Reply {
                status: 204,
                body: String::new(),
            },
            ok(json!([])),
        ]);
        assert!(matches!(
            client(url).configure_managed_hub("listener", HUB).await,
            Err(AirdcppError::NoHub)
        ));
        let requests = seen.lock().unwrap();
        assert_eq!(requests[2].method, "PATCH");
        assert_eq!(requests[7].method, "DELETE");
        assert!(!requests
            .iter()
            .any(|r| r.body.contains(r#""auto_connect":true"#)));
    }

    #[tokio::test]
    async fn never_edits_another_favorite_or_joins_with_sharing_enabled() {
        let mut foreign = favorite(true);
        foreign["name"] = json!("Another favorite");
        let (url, seen) = serve(vec![ok(json!([foreign])), ok(json!([]))]);
        assert!(client(url)
            .configure_managed_hub("listener", HUB)
            .await
            .is_err());
        assert_eq!(seen.lock().unwrap().len(), 2);

        for (partial, roots) in [(true, json!([])), (false, json!(["/music"]))] {
            let (url, seen) = serve(vec![
                ok(json!({"user":{"permissions":PERMISSIONS}})),
                ok(
                    json!({"use_partial_sharing":partial, "connection_mode_v4":2,
                    "connection_mode_v6":2, "download_directory":"/Downloads/", "language_file":""}),
                ),
                ok(roots),
            ]);
            assert!(matches!(
                client(url)
                    .check_bundled_downloads(Path::new("/Downloads"))
                    .await,
                Err(AirdcppError::Forbidden(_))
            ));
            assert_eq!(seen.lock().unwrap().len(), 3);
        }
    }
}
