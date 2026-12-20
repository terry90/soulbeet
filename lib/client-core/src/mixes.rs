use std::time::Duration;

use serde::{de::IgnoredAny, Deserialize};
use serde_json::{json, Value};
use shared::recommendation::DiscoveryProfile;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::{DiscoveryMix, DiscoveryMixSettings, SoulbeetCore};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiscoveryMix {
    pub profile: String,
    pub enabled: bool,
    pub name: String,
    pub track_count: u32,
    pub days: u32,
}

impl FfiDiscoveryMix {
    pub fn is_default_name(&self) -> bool {
        self.name == DiscoveryProfile::default_playlist_name(&self.profile)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDiscoveryMixSettings {
    pub enabled: bool,
    pub skip_live: bool,
    pub seasonal: bool,
    pub mixes: Vec<FfiDiscoveryMix>,
    pub user_id: String,
    pub session_id: String,
    pub playlist_repair_needed: bool,
}

#[derive(Deserialize)]
struct SettingsReply {
    #[serde(default)]
    supports_settings_preconditions: bool,
    #[serde(flatten)]
    mixes: Option<MixReply>,
}

#[derive(Deserialize)]
struct MixReply {
    user_id: String,
    discovery_enabled: bool,
    discovery_skip_live_recordings: bool,
    discovery_seasonal_enabled: bool,
    discovery_profiles: String,
    discovery_playlist_name: String,
    discovery_track_count: String,
    discovery_lifetime_days: String,
    #[serde(default)]
    playlist_repairs: Vec<IgnoredAny>,
}

pub(crate) struct ConfirmedSettings {
    epoch: u64,
    raw: MixReply,
    settings: DiscoveryMixSettings,
}

fn conflict() -> CoreError {
    CoreError::ServerHttp {
        status: 409,
        body: String::new(),
    }
}

impl MixReply {
    fn settings(&self, session_id: String) -> DiscoveryMixSettings {
        let counts = DiscoveryProfile::track_counts(&self.discovery_track_count);
        let days = DiscoveryProfile::lifetime_days(&self.discovery_lifetime_days);
        let mixes = DiscoveryProfile::NAMES
            .into_iter()
            .map(|profile| DiscoveryMix {
                profile: profile.to_owned(),
                enabled: self
                    .discovery_profiles
                    .split(',')
                    .any(|p| p.trim() == profile),
                name: DiscoveryProfile::playlist_name(&self.discovery_playlist_name, profile),
                track_count: counts[profile],
                days: days[profile],
            })
            .collect();
        DiscoveryMixSettings {
            enabled: self.discovery_enabled,
            skip_live: self.discovery_skip_live_recordings,
            seasonal: self.discovery_seasonal_enabled,
            mixes,
            user_id: self.user_id.clone(),
            session_id,
            playlist_repair_needed: !self.playlist_repairs.is_empty(),
        }
    }
}

impl ConfirmedSettings {
    fn update(&self, next: &mut DiscoveryMixSettings) -> CoreResult<Option<Value>> {
        let old = &self.settings;
        if old.session_id != next.session_id
            || old.user_id != next.user_id
            || old.mixes.len() != next.mixes.len()
        {
            return Err(conflict());
        }
        let mut update = json!({});
        if old.enabled != next.enabled {
            update["discovery_enabled"] = json!(next.enabled);
        }
        if old.skip_live != next.skip_live {
            update["discovery_skip_live_recordings"] = json!(next.skip_live);
        }
        if old.seasonal != next.seasonal {
            update["discovery_seasonal_enabled"] = json!(next.seasonal);
        }
        let mut profiles = self
            .raw
            .discovery_profiles
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>();
        let mut toggled = false;
        for (saved, mix) in old.mixes.iter().zip(&mut next.mixes) {
            if saved.profile != mix.profile {
                return Err(conflict());
            }
            if saved.enabled != mix.enabled {
                toggled = true;
                if mix.enabled {
                    profiles.push(&saved.profile);
                } else {
                    profiles.retain(|p| *p != saved.profile);
                }
            }
            if saved.name != mix.name {
                mix.name = mix.name.trim().to_owned();
            }
            if (saved.name != mix.name && !(1..=255).contains(&mix.name.chars().count()))
                || (saved.track_count != mix.track_count && !(1..=50).contains(&mix.track_count))
                || (saved.days != mix.days && !(1..=90).contains(&mix.days))
            {
                return Err(CoreError::InvalidInput("Invalid Discovery mix".into()));
            }
        }
        if toggled {
            if !next.mixes.iter().any(|mix| mix.enabled) {
                return Err(CoreError::InvalidInput("Keep at least one mix".into()));
            }
            update["expected_discovery_profiles"] = json!(self.raw.discovery_profiles);
            update["discovery_profiles"] = json!(profiles.join(","));
        }
        // The server compares effective values and merges only edited keys into its live map.
        let mut set_map = |field: &str, raw: &str, value: fn(&DiscoveryMix) -> Value| {
            if old.mixes.iter().map(value).ne(next.mixes.iter().map(value)) {
                let map: serde_json::Map<String, Value> = next
                    .mixes
                    .iter()
                    .map(|m| (m.profile.clone(), value(m)))
                    .collect();
                update[format!("expected_{field}")] = json!(raw);
                update[field] = json!(Value::Object(map).to_string());
            }
        };
        set_map(
            "discovery_playlist_name",
            &self.raw.discovery_playlist_name,
            |m| json!(m.name),
        );
        set_map(
            "discovery_track_count",
            &self.raw.discovery_track_count,
            |m| json!(m.track_count),
        );
        set_map(
            "discovery_lifetime_days",
            &self.raw.discovery_lifetime_days,
            |m| json!(m.days),
        );
        if update == json!({}) {
            return Ok(None);
        }
        update["expected_user_id"] = json!(old.user_id);
        Ok(Some(json!({ "update": update })))
    }
}

impl DiscoveryMixSettings {
    fn confirms(&self, old: &Self, edited: &Self) -> bool {
        fn saved<T: PartialEq>(actual: T, before: T, after: T) -> bool {
            before == after || actual == after
        }
        self.user_id == old.user_id
            && saved(self.enabled, old.enabled, edited.enabled)
            && saved(self.seasonal, old.seasonal, edited.seasonal)
            && saved(self.skip_live, old.skip_live, edited.skip_live)
            && self
                .mixes
                .iter()
                .zip(&old.mixes)
                .zip(&edited.mixes)
                .all(|((m, a), b)| {
                    saved(m.enabled, a.enabled, b.enabled)
                        && saved(&m.name, &a.name, &b.name)
                        && saved(m.track_count, a.track_count, b.track_count)
                        && saved(m.days, a.days, b.days)
                })
    }
}

impl SoulbeetCore {
    pub async fn discovery_mix_settings(&self) -> CoreResult<Option<DiscoveryMixSettings>> {
        self.request_mix_settings(None).await
    }

    pub async fn set_discovery_mix_settings(
        &self,
        expected: DiscoveryMixSettings,
        mut updated: DiscoveryMixSettings,
    ) -> CoreResult<DiscoveryMixSettings> {
        self.request_mix_settings(Some((&expected, &mut updated)))
            .await?
            .ok_or_else(conflict)
    }

    async fn request_mix_settings(
        &self,
        mut change: Option<(&DiscoveryMixSettings, &mut DiscoveryMixSettings)>,
    ) -> CoreResult<Option<DiscoveryMixSettings>> {
        let Some(server) = self
            .config
            .soulbeet_base_url
            .as_deref()
            .filter(|s| crate::history::valid_server(s))
        else {
            return Ok(None);
        };
        let epoch = self.sync.history.epoch();
        let mut current = self.mix_settings.lock().await;
        let auth = {
            let auth = self.soulbeet_auth.read().await;
            if self.sync.history.epoch() != epoch {
                return Err(conflict());
            }
            let Some(auth) = auth.clone() else {
                return Ok(None);
            };
            auth
        };
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "Discovery mixes require a connection".into(),
            ));
        }
        let url = format!("{server}/api/settings");
        let request = if let Some((expected, updated)) = change.as_mut() {
            let confirmed = current
                .as_ref()
                .filter(|s| s.epoch == epoch && s.settings == **expected)
                .ok_or_else(conflict)?;
            let Some(body) = confirmed.update(updated)? else {
                return Ok(Some(confirmed.settings.clone()));
            };
            self.sync.http.post(url).json(&body)
        } else {
            self.sync.http.get(url)
        };
        let (header, value) = auth.header_name_and_value();
        let response = request
            .header(header, value)
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            if matches!(status.as_u16(), 401 | 403 | 404) {
                *current = None;
            }
            if status.as_u16() == 404 && change.is_none() {
                return Ok(None);
            }
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: String::new(),
            });
        }
        let reply = response.json::<SettingsReply>().await?;
        let active = self.soulbeet_auth.read().await;
        if active.as_ref() != Some(&auth) || self.sync.history.epoch() != epoch {
            return Err(conflict());
        }
        if !reply.supports_settings_preconditions {
            *current = None;
            return Ok(None);
        }
        let raw = reply
            .mixes
            .filter(|r| !r.user_id.is_empty())
            .ok_or_else(conflict)?;
        if self
            .discovery_history_sync()
            .is_some_and(|p| p.user_id != raw.user_id)
        {
            *current = None;
            return Err(conflict());
        }
        let session_id = current
            .as_ref()
            .filter(|s| s.epoch == epoch && s.settings.user_id == raw.user_id)
            .map(|s| s.settings.session_id.clone())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let settings = raw.settings(session_id);
        if change.is_some_and(|(old, next)| !settings.confirms(old, next)) {
            return Err(conflict());
        }
        *current = Some(ConfirmedSettings {
            epoch,
            raw,
            settings: settings.clone(),
        });
        Ok(Some(settings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ClientConfig, DevicePlatform, SoulbeetAuth};
    use axum::{http::HeaderMap, routing::get, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tempfile::TempDir;
    use tokio::sync::Notify;

    fn reply() -> Value {
        json!({
            "supports_settings_preconditions": true, "user_id": "one",
            "discovery_enabled": true, "discovery_skip_live_recordings": false,
            "discovery_seasonal_enabled": true, "discovery_profiles": " Balanced ",
            "discovery_playlist_name": r#"{"Balanced":"Playlist","custom":0}"#,
            "discovery_track_count": "20",
            "discovery_lifetime_days": r#"{"Balanced":112,"custom":-1}"#,
            "listenbrainz_token": "private", "accept_shares": true,
        })
    }

    #[test]
    fn partial_maps_and_unusual_values_survive_another_mix_edit() {
        let raw: MixReply = serde_json::from_value(reply()).unwrap();
        let settings = raw.settings("session".into());
        let confirmed = ConfirmedSettings {
            raw,
            settings: settings.clone(),
            epoch: 0,
        };
        assert!(settings.mixes[0].is_default_name());
        assert!(!settings.mixes[1].is_default_name());
        let mut next = settings.clone();
        next.mixes[2].name = "  Radio  ".into();
        next.mixes[2].days = 15;
        let body = confirmed.update(&mut next).unwrap().unwrap();
        let update = &body["update"];
        assert_eq!(update.as_object().unwrap().len(), 5);
        assert_eq!(
            update["expected_discovery_playlist_name"],
            reply()["discovery_playlist_name"]
        );
        assert_eq!(
            update["expected_discovery_lifetime_days"],
            reply()["discovery_lifetime_days"]
        );
        let map = |key: &str| serde_json::from_str::<Value>(update[key].as_str().unwrap()).unwrap();
        assert_eq!(
            map("discovery_playlist_name"),
            json!({"Conservative":"Comfort Zone", "Balanced":"Playlist", "Adventurous":"Radio"})
        );
        assert_eq!(
            map("discovery_lifetime_days"),
            json!({"Conservative":7, "Balanced":112, "Adventurous":15})
        );
        next.mixes[2].days = 91;
        assert!(confirmed.update(&mut next).is_err());
        let mut next = settings.clone();
        next.mixes[1].enabled = false;
        assert!(confirmed.update(&mut next).is_err());
        next.mixes[2].enabled = true;
        assert_eq!(
            confirmed.update(&mut next).unwrap().unwrap(),
            json!({"update":{
                "expected_user_id":"one", "expected_discovery_profiles":" Balanced ", "discovery_profiles":"Adventurous"
            }})
        );
        let mut next = settings.clone();
        next.enabled = false;
        next.skip_live = true;
        next.seasonal = false;
        assert_eq!(
            confirmed.update(&mut next).unwrap().unwrap(),
            json!({"update":{
                "expected_user_id":"one", "discovery_enabled":false,
                "discovery_skip_live_recordings":true, "discovery_seasonal_enabled":false
            }})
        );
    }

    async fn core(dir: &TempDir, router: Router) -> SoulbeetCore {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/music/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        SoulbeetCore::init(ClientConfig {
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
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn one_read_and_one_sparse_save_return_the_merged_values() {
        let reads = Arc::new(AtomicUsize::new(0));
        let writes = Arc::new(AtomicUsize::new(0));
        let read = reads.clone();
        let write = writes.clone();
        let routes = Router::new().route(
            "/music/api/settings",
            get(move |headers: HeaderMap| async move {
                read.fetch_add(1, Ordering::SeqCst);
                assert_eq!(headers["cookie"], "auth_token=cookie");
                Json(reply())
            })
            .post(
                move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    write.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(headers["cookie"], "auth_token=cookie");
                    let update = &body["update"];
                    assert_eq!(update.as_object().unwrap().len(), 3);
                    assert_eq!(update["expected_user_id"], "one");
                    assert_eq!(update["expected_discovery_track_count"], "20");
                    assert_eq!(
                        serde_json::from_str::<Value>(
                            update["discovery_track_count"].as_str().unwrap()
                        )
                        .unwrap(),
                        json!({"Conservative":6, "Balanced":21, "Adventurous":8})
                    );
                    let mut saved = reply();
                    saved["discovery_track_count"] =
                        json!(r#"{"Conservative":9,"Balanced":21,"Adventurous":8}"#);
                    saved["playlist_repairs"] = json!([{"rename":"Balanced"}]);
                    Json(saved)
                },
            ),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes).await;
        let old = core.discovery_mix_settings().await.unwrap().unwrap();
        assert!(!format!("{old:?}").contains("private"));
        assert_eq!(
            core.set_discovery_mix_settings(old.clone(), old.clone())
                .await
                .unwrap(),
            old
        );
        let mut next = old.clone();
        next.mixes[1].track_count = 21;
        let (first, duplicate) = tokio::join!(
            core.set_discovery_mix_settings(old.clone(), next.clone()),
            core.set_discovery_mix_settings(old, next)
        );
        assert_ne!(first.is_ok(), duplicate.is_ok());
        let saved = first.or(duplicate).unwrap();
        assert_eq!(saved.mixes[0].track_count, 9);
        assert_eq!(saved.mixes[1].track_count, 21);
        assert!(saved.playlist_repair_needed);
        core.set_soulbeet_auth(None).await;
        assert_eq!(core.discovery_mix_settings().await.unwrap(), None);
        core.set_soulbeet_auth(Some(SoulbeetAuth::SessionCookie("cookie".into())))
            .await;
        assert!(core
            .set_discovery_mix_settings(saved.clone(), saved)
            .await
            .is_err());
        core.set_offline_only(true);
        assert!(matches!(
            core.discovery_mix_settings().await,
            Err(CoreError::Offline(_))
        ));
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn unsupported_and_delayed_settings_do_not_authorize_an_edit() {
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let notify = started.clone();
        let wait = release.clone();
        let reads = Arc::new(AtomicUsize::new(0));
        let routes = Router::new().route(
            "/music/api/settings",
            get(move || async move {
                if reads.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Json(json!({"user_id":"one"}));
                }
                notify.notify_one();
                wait.notified().await;
                Json(reply())
            }),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes).await;
        assert_eq!(core.discovery_mix_settings().await.unwrap(), None);
        let (result, ()) = tokio::join!(core.discovery_mix_settings(), async {
            tokio::time::timeout(Duration::from_secs(5), started.notified())
                .await
                .unwrap();
            core.set_soulbeet_auth(None).await;
            core.set_soulbeet_auth(Some(SoulbeetAuth::SessionCookie("cookie".into())))
                .await;
            release.notify_one();
        });
        assert!(result.is_err());
        assert!(core.mix_settings.lock().await.is_none());
    }
}
