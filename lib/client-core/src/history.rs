use std::sync::RwLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::discovery_play::purge_discovery_plays;
use crate::error::{CoreError, CoreResult};
use crate::{DiscoveryHistory, SoulbeetAuth, SoulbeetCore};

const CURSOR: &str = "discovery_history";

#[derive(Deserialize)]
pub(crate) struct HistoryReply {
    #[serde(default)]
    pub user_id: String,
    pub scrobble_discovery_previews: Option<bool>,
    pub scrobble_discovery_generation: Option<i64>,
}

#[derive(Deserialize)]
struct SettingsReply {
    #[serde(flatten)]
    history: HistoryReply,
    accept_shares: Option<bool>,
    auto_delete_enabled: Option<bool>,
}

#[derive(Serialize, Deserialize)]
struct StoredHistory {
    policy: DiscoveryHistory,
    binding: [u8; 32],
}

// The random session ID is safe to pass to players. Only the local DB needs this verifier.
fn binding(policy: &DiscoveryHistory, auth: &SoulbeetAuth) -> [u8; 32] {
    let (name, value) = auth.header_name_and_value();
    Sha256::new()
        .chain_update(&policy.session_id)
        .chain_update(name)
        .chain_update(value)
        .finalize()
        .into()
}

fn valid(enabled: bool, generation: i64) -> bool {
    generation >= 0 && (!enabled || generation > 0)
}

pub(crate) fn valid_server(server: &str) -> bool {
    url::Url::parse(server).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

fn stale() -> CoreError {
    CoreError::InvalidInput("Discovery history changed".into())
}

pub(crate) async fn read_history(
    conn: &mut SqliteConnection,
    auth: &SoulbeetAuth,
) -> CoreResult<Option<DiscoveryHistory>> {
    let json: Option<String> = sqlx::query_scalar("SELECT value FROM sync_cursor WHERE key = ?")
        .bind(CURSOR)
        .fetch_optional(conn)
        .await?;
    let Some(stored) = json.and_then(|s| serde_json::from_str::<StoredHistory>(&s).ok()) else {
        return Ok(None);
    };
    let policy = stored.policy;
    Ok((valid_server(&policy.server)
        && !policy.user_id.is_empty()
        && !policy.session_id.is_empty()
        && valid(policy.enabled, policy.generation)
        && binding(&policy, auth) == stored.binding)
        .then_some(policy))
}

#[derive(Default)]
struct Snapshot {
    epoch: u64,
    current: Option<DiscoveryHistory>,
}

// Auth's write lock serializes changes. Players only sample the confirmed snapshot.
#[derive(Default)]
pub(crate) struct HistoryState {
    snapshot: RwLock<Snapshot>,
    save: tokio::sync::Mutex<()>,
}

impl HistoryState {
    pub(crate) fn epoch(&self) -> u64 {
        self.snapshot.read().unwrap().epoch
    }

    fn current(&self) -> Option<DiscoveryHistory> {
        self.snapshot.read().unwrap().current.clone()
    }

    pub(crate) async fn restore(
        &self,
        pool: &SqlitePool,
        server: Option<&str>,
        auth: Option<&SoulbeetAuth>,
    ) -> CoreResult<()> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = match (server, auth) {
            (Some(base), Some(auth)) => read_history(&mut tx, auth)
                .await?
                .filter(|p| p.server == base),
            _ => None,
        };
        if current.is_none() {
            remove_history(&mut tx).await?;
        }
        tx.commit().await?;
        self.snapshot.write().unwrap().current = current;
        Ok(())
    }

    pub(crate) async fn invalidate(&self, pool: &SqlitePool) -> CoreResult<()> {
        {
            let mut snapshot = self.snapshot.write().unwrap();
            snapshot.epoch += 1;
            snapshot.current = None;
        }
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        remove_history(&mut tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn confirm(
        &self,
        pool: &SqlitePool,
        auth: &SoulbeetAuth,
        server: &str,
        reply: HistoryReply,
    ) -> CoreResult<Option<DiscoveryHistory>> {
        let pair = reply
            .scrobble_discovery_previews
            .zip(reply.scrobble_discovery_generation)
            .filter(|&(enabled, generation)| {
                valid(enabled, generation) && !reply.user_id.is_empty() && valid_server(server)
            });
        let Some((enabled, generation)) = pair else {
            self.invalidate(pool).await?;
            return Ok(None);
        };
        let current = self.current();
        let same_account = current
            .as_ref()
            .filter(|p| p.server == server && p.user_id == reply.user_id);
        if let Some(old) = same_account {
            if generation < old.generation {
                return Err(stale());
            }
            if generation == old.generation && enabled == old.enabled {
                return Ok(current);
            }
            if generation == old.generation {
                self.invalidate(pool).await?;
                return Err(stale());
            }
        }
        let policy = DiscoveryHistory {
            server: server.into(),
            user_id: reply.user_id,
            session_id: same_account
                .map(|p| p.session_id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            enabled,
            generation,
        };
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        if read_history(&mut tx, auth).await? != current {
            return Err(stale());
        }
        purge_discovery_plays(
            &mut tx,
            (same_account.is_some() && enabled).then_some(generation),
        )
        .await?;
        write_history(&mut tx, &policy, auth).await?;
        tx.commit().await?;
        let mut snapshot = self.snapshot.write().unwrap();
        if current.is_some() && same_account.is_none() {
            snapshot.epoch += 1;
        }
        snapshot.current = Some(policy.clone());
        Ok(Some(policy))
    }
}

async fn write_history(
    conn: &mut SqliteConnection,
    policy: &DiscoveryHistory,
    auth: &SoulbeetAuth,
) -> CoreResult<()> {
    let record = StoredHistory {
        binding: binding(policy, auth),
        policy: policy.clone(),
    };
    sqlx::query(
        "INSERT INTO sync_cursor (key, value, updated_at) VALUES (?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(CURSOR)
    .bind(serde_json::to_string(&record)?)
    .bind(crate::db::now_unix())
    .execute(conn)
    .await?;
    Ok(())
}

async fn remove_history(conn: &mut SqliteConnection) -> CoreResult<()> {
    sqlx::query("DELETE FROM sync_cursor WHERE key = ?")
        .bind(CURSOR)
        .execute(&mut *conn)
        .await?;
    purge_discovery_plays(conn, None).await
}

impl SoulbeetCore {
    pub(crate) async fn replace_auth(&self, auth: Option<SoulbeetAuth>) -> CoreResult<()> {
        let mut current = self.soulbeet_auth.write().await;
        if *current == auth && auth.is_some() {
            return Ok(());
        }
        *current = auth;
        self.sync.one_star.forget();
        let invalidated = self.sync.history.invalidate(&self.pool).await;
        drop(current);
        self.transfers.account_changed().await;
        invalidated
    }

    /// Rotate a credential issued by the server for this same session. A late reply
    /// must never resurrect a signed-out account or replace a newer credential.
    pub async fn renew_soulbeet_auth(
        &self,
        expected: SoulbeetAuth,
        renewed: SoulbeetAuth,
    ) -> CoreResult<bool> {
        let mut current = self.soulbeet_auth.write().await;
        if current.as_ref() != Some(&expected) {
            return Ok(false);
        }
        if expected == renewed {
            return Ok(true);
        }
        // Keep the session ID used by pending plays and active playback, but bind
        // restored consent to the new credential before publishing it to callers.
        if let Some(policy) = self.discovery_history_sync() {
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            if read_history(&mut tx, &expected).await?.as_ref() != Some(&policy) {
                return Err(stale());
            }
            write_history(&mut tx, &policy, &renewed).await?;
            tx.commit().await?;
        }
        self.transfers.renew_auth(&mut current, renewed).await;
        Ok(true)
    }

    /// Return true if a late HTTP refusal can be retried under a renewed credential.
    /// Explicit withdrawal of consent applies to the whole policy, across renewals.
    pub(crate) async fn reject_discovery_auth(
        &self,
        expected: &DiscoveryHistory,
        rejected: Option<&SoulbeetAuth>,
    ) -> CoreResult<bool> {
        let current = self.soulbeet_auth.write().await;
        if self.discovery_history_sync().as_ref() == Some(expected) {
            if rejected.is_some() && current.as_ref() != rejected {
                return Ok(true);
            }
            self.sync.history.invalidate(&self.pool).await?;
        }
        Ok(false)
    }

    /// Capture at the first audio frame, before any asynchronous work.
    pub fn discovery_history_sync(&self) -> Option<DiscoveryHistory> {
        self.sync.history.current()
    }

    pub async fn discovery_history(&self) -> CoreResult<Option<DiscoveryHistory>> {
        let auth = self.soulbeet_auth.read().await;
        let (Some(auth), Some(current)) = (auth.as_ref(), self.discovery_history_sync()) else {
            return Ok(None);
        };
        let mut conn = self.pool.acquire().await?;
        Ok(read_history(&mut conn, auth)
            .await?
            .filter(|p| p == &current))
    }

    pub async fn refresh_discovery_history(&self) -> CoreResult<Option<DiscoveryHistory>> {
        Ok(self.request_history(None).await?.0)
    }

    /// Refresh preview history and return the sharing preference from the same account response.
    pub async fn refresh_listener_settings(&self) -> CoreResult<Option<bool>> {
        Ok(self.request_history(None).await?.1)
    }

    pub async fn set_discovery_history(
        &self,
        expected: DiscoveryHistory,
        enabled: bool,
    ) -> CoreResult<DiscoveryHistory> {
        let _save = self.sync.history.save.lock().await;
        self.request_history(Some((&expected, enabled)))
            .await?
            .0
            .ok_or_else(stale)
    }

    /// One read answers for every setting of the listener that an app keeps in mind.
    pub(crate) async fn request_history(
        &self,
        change: Option<(&DiscoveryHistory, bool)>,
    ) -> CoreResult<(Option<DiscoveryHistory>, Option<bool>)> {
        let question = self.sync.one_star.ask();
        let result = self.ask_for_settings(question, change).await;
        if result.is_err() {
            self.sync.one_star.unanswered(question);
        }
        result
    }

    async fn ask_for_settings(
        &self,
        question: u64,
        change: Option<(&DiscoveryHistory, bool)>,
    ) -> CoreResult<(Option<DiscoveryHistory>, Option<bool>)> {
        let Some(server) = self
            .config
            .soulbeet_base_url
            .as_deref()
            .filter(|s| valid_server(s))
        else {
            return Ok((None, None));
        };
        let (auth, epoch) = {
            let current = self.soulbeet_auth.read().await;
            let Some(auth) = current.clone() else {
                return Ok((None, None));
            };
            (auth, self.sync.history.epoch())
        };
        let url = format!("{server}/api/settings");
        let req = if let Some((expected, enabled)) = change {
            if self.discovery_history().await?.as_ref() != Some(expected) {
                return Err(stale());
            }
            if expected.enabled == enabled {
                return Ok((Some(expected.clone()), None));
            }
            self.sync.http.post(url).json(&serde_json::json!({
                "update": {
                    "expected_user_id": expected.user_id,
                    "expected_scrobble_discovery_generation": expected.generation,
                    "scrobble_discovery_previews": enabled,
                }
            }))
        } else {
            self.sync.http.get(url)
        };
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "Discovery history requires a connection".into(),
            ));
        }
        let (name, value) = auth.header_name_and_value();
        let resp = req
            .header(name, value)
            .timeout(Duration::from_secs(10))
            .send()
            .await?;
        let status = resp.status();
        let reply = if status.is_success() {
            Some(resp.json::<SettingsReply>().await)
        } else {
            None
        };
        let current = self.soulbeet_auth.write().await;
        if current.as_ref() != Some(&auth) || self.sync.history.epoch() != epoch {
            return Err(stale());
        }
        let Some(reply) = reply else {
            if matches!(status.as_u16(), 401 | 403 | 404)
                || (matches!(status.as_u16(), 409 | 412)
                    && change.is_some_and(|(expected, _)| {
                        self.discovery_history_sync().as_ref() == Some(expected)
                    }))
            {
                self.sync.history.invalidate(&self.pool).await?;
            }
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: String::new(),
            });
        };
        let Ok(SettingsReply {
            history: reply,
            accept_shares,
            auto_delete_enabled,
        }) = reply
        else {
            self.sync.history.invalidate(&self.pool).await?;
            return Err(stale());
        };
        self.sync
            .one_star
            .answered(question, &reply.user_id, auto_delete_enabled);
        if let Some((expected, enabled)) = change {
            if reply.user_id != expected.user_id
                || reply.scrobble_discovery_previews != Some(enabled)
                || reply.scrobble_discovery_generation != expected.generation.checked_add(1)
            {
                if self.discovery_history_sync().as_ref() == Some(expected) {
                    self.sync.history.invalidate(&self.pool).await?;
                }
                return Err(stale());
            }
        }
        let policy = self
            .sync
            .history
            .confirm(&self.pool, &auth, server, reply)
            .await?;
        if let Some((expected, enabled)) = change {
            if !policy.as_ref().is_some_and(|p| {
                p.session_id == expected.session_id
                    && p.enabled == enabled
                    && Some(p.generation) == expected.generation.checked_add(1)
            }) {
                return Err(stale());
            }
        }
        Ok((policy, accept_shares))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ClientConfig, DevicePlatform};
    use axum::{
        http::{HeaderMap, StatusCode},
        routing::get,
        Json, Router,
    };
    use serde_json::{json, Value};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tempfile::TempDir;
    use tokio::sync::Notify;

    fn config(dir: &TempDir, server: &str) -> ClientConfig {
        ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(format!(" {server}/ ")),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("local-cookie".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: Default::default(),
        }
    }

    async fn serve(routes: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/music", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        server
    }

    fn reply(enabled: bool, generation: i64) -> Json<Value> {
        Json(json!({
            "user_id": "u1", "username": "listener", "is_admin": false,
            "scrobble_discovery_previews": enabled,
            "scrobble_discovery_generation": generation,
            "listenbrainz_token": "must-stay-private"
        }))
    }

    #[tokio::test]
    async fn listener_settings_share_one_read_and_keep_older_servers_usable() {
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        let server = serve(Router::new().route(
            "/music/api/settings",
            get(move || async move {
                match count.fetch_add(1, Ordering::SeqCst) {
                    0 => Json(json!({
                        "user_id": "u1", "accept_shares": false,
                        "scrobble_discovery_previews": true,
                        "scrobble_discovery_generation": 1
                    })),
                    1 => Json(json!({"accept_shares": true})),
                    _ => Json(json!({})),
                }
            }),
        ))
        .await;
        let dir = TempDir::new().unwrap();
        let core = SoulbeetCore::init(config(&dir, &server)).await.unwrap();
        assert_eq!(core.refresh_listener_settings().await.unwrap(), Some(false));
        assert!(core.discovery_history_sync().unwrap().enabled);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(core.refresh_listener_settings().await.unwrap(), Some(true));
        assert_eq!(core.discovery_history_sync(), None);
        assert_eq!(core.refresh_listener_settings().await.unwrap(), None);
    }

    #[tokio::test]
    async fn bootstrap_sparse_save_and_restart_are_session_bound() {
        let posts = Arc::new(AtomicUsize::new(0));
        let sends = posts.clone();
        let server = serve(
            Router::new()
                .route("/music/api/client/bootstrap", get(|| async { reply(false, 0) }))
                .route("/music/api/settings", get(|| async { reply(false, 0) }).post(
                    move |headers: HeaderMap, Json(body): Json<Value>| async move {
                        sends.fetch_add(1, Ordering::SeqCst);
                        assert_eq!(headers["cookie"], "auth_token=local-cookie");
                        assert_eq!(body, json!({"update": {
                            "expected_user_id": "u1", "expected_scrobble_discovery_generation": 0,
                            "scrobble_discovery_previews": true
                        }}));
                        reply(true, 1)
                    }
                )),
        ).await;
        let dir = TempDir::new().unwrap();
        let mut cfg = config(&dir, &server);
        let core = SoulbeetCore::init(cfg.clone()).await.unwrap();
        assert_eq!(core.discovery_history_sync(), None);
        core.fetch_bootstrap().await.unwrap();
        let off = core.discovery_history_sync().unwrap();
        assert_eq!(off.server, server);
        assert!(!off.enabled);
        core.set_discovery_history(off.clone(), false)
            .await
            .unwrap();
        core.set_offline_only(true);
        assert!(core.set_discovery_history(off.clone(), true).await.is_err());
        assert_eq!(posts.load(Ordering::SeqCst), 0);
        core.set_offline_only(false);
        let (first, duplicate) = tokio::join!(
            core.set_discovery_history(off.clone(), true),
            core.set_discovery_history(off.clone(), true)
        );
        assert_ne!(first.is_ok(), duplicate.is_ok());
        let on = first.or(duplicate).unwrap();
        assert_eq!(on.generation, 1);
        assert!(on.enabled);
        assert!(core.set_discovery_history(off, true).await.is_err());
        assert_eq!(posts.load(Ordering::SeqCst), 1);
        // A delayed read from before the save cannot undo the decision.
        assert!(core.refresh_discovery_history().await.is_err());
        assert_eq!(core.discovery_history_sync().as_ref(), Some(&on));
        let cached = crate::db::get_cursor(core.pool(), CURSOR)
            .await
            .unwrap()
            .unwrap();
        assert!(!cached.contains("must-stay-private") && !cached.contains("local-cookie"));
        core.pool().close().await;
        cfg.offline_only = true;
        for _ in 0..2 {
            let reopened = SoulbeetCore::init(cfg.clone()).await.unwrap();
            assert_eq!(reopened.discovery_history_sync().as_ref(), Some(&on));
            reopened.pool().close().await;
        }
        cfg.soulbeet_base_url = Some(format!("{server}/other"));
        let switched = SoulbeetCore::init(cfg).await.unwrap();
        assert_eq!(switched.discovery_history_sync(), None);
    }

    #[tokio::test]
    async fn missing_support_zero_generation_and_auth_rejection_grant_nothing() {
        let reads = Arc::new(AtomicUsize::new(0));
        let server = serve(
            Router::new()
                .route(
                    "/music/api/client/bootstrap",
                    get(|| async {
                        Json(json!({"user_id":"u1", "username":"listener", "is_admin":false}))
                    }),
                )
                .route(
                    "/music/api/settings",
                    get(move || async move {
                        match reads.fetch_add(1, Ordering::SeqCst) {
                            0 => Ok(reply(true, 0)),
                            1 | 2 => Ok(reply(true, 1)),
                            _ => Err(StatusCode::UNAUTHORIZED),
                        }
                    }),
                ),
        )
        .await;
        let dir = TempDir::new().unwrap();
        let core = SoulbeetCore::init(config(&dir, &server)).await.unwrap();
        assert_eq!(core.refresh_discovery_history().await.unwrap(), None);
        let on = core.refresh_discovery_history().await.unwrap().unwrap();
        core.fetch_bootstrap().await.unwrap();
        assert_eq!(core.discovery_history_sync(), None);
        let renewed = core.refresh_discovery_history().await.unwrap().unwrap();
        assert_ne!(renewed.session_id, on.session_id);
        assert!(core.refresh_discovery_history().await.is_err());
        assert_eq!(core.discovery_history_sync(), None);
        assert!(crate::db::get_cursor(core.pool(), CURSOR)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn save_requires_confirmed_account_and_next_generation() {
        let writes = Arc::new(AtomicUsize::new(0));
        let server = serve(Router::new().route(
            "/music/api/settings",
            get(|| async { reply(false, 0) }).post(move || async move {
                match writes.fetch_add(1, Ordering::SeqCst) {
                    0 => Json(json!({"user_id": "u1"})),
                    1 => reply(true, 0),
                    _ => Json(json!({
                        "user_id": "u2", "scrobble_discovery_previews": true,
                        "scrobble_discovery_generation": 1
                    })),
                }
            }),
        ))
        .await;
        let dir = TempDir::new().unwrap();
        let core = SoulbeetCore::init(config(&dir, &server)).await.unwrap();
        for _ in 0..3 {
            let off = core.refresh_discovery_history().await.unwrap().unwrap();
            assert!(core.set_discovery_history(off, true).await.is_err());
            assert_eq!(core.discovery_history_sync(), None);
        }
    }

    #[tokio::test]
    async fn delayed_reply_cannot_rebind_after_logout_even_if_token_reused() {
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let signal = started.clone();
        let wait = release.clone();
        let server = serve(Router::new().route(
            "/music/api/settings",
            get(move || async move {
                signal.notify_one();
                wait.notified().await;
                reply(true, 1)
            }),
        ))
        .await;
        let dir = TempDir::new().unwrap();
        let cfg = config(&dir, &server);
        let core = SoulbeetCore::init(cfg.clone()).await.unwrap();
        let (result, ()) = tokio::join!(core.refresh_discovery_history(), async {
            tokio::time::timeout(Duration::from_secs(5), started.notified())
                .await
                .unwrap();
            core.set_soulbeet_auth(None).await;
            core.set_soulbeet_auth(cfg.soulbeet_auth).await;
            release.notify_one();
        });
        assert!(result.is_err());
        assert_eq!(core.discovery_history_sync(), None);
    }

    #[tokio::test]
    async fn resume_points_survive_a_slow_read_offline_reopen_and_account_switch() {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let (start, go) = (entered.clone(), release.clone());
        let writes = Arc::new(AtomicUsize::new(0));
        let sent = writes.clone();
        let server = serve(
            Router::new()
                .route("/music/api/settings", get(|| async { reply(false, 0) }))
                .route("/music/api/client/resume", get(move || async move {
                    start.notify_one();
                    go.notified().await;
                    Json(json!([]))
                }).post(move |Json(body): Json<Value>| async move {
                    assert_eq!(body["expected_user_id"], "u1");
                    assert_eq!(body["points"][0]["position_ms"], 42400);
                    sent.fetch_add(1, Ordering::SeqCst);
                    Json(body["points"].clone())
                })),
        ).await;
        let dir = TempDir::new().unwrap();
        let cfg = config(&dir, &server);
        let core = Arc::new(SoulbeetCore::init(cfg.clone()).await.unwrap());
        core.refresh_discovery_history().await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO albums(id,name,artist_name,updated_at) VALUES ('a','Album','Artist',1);
             INSERT INTO tracks(id,title,album_id,artist_name,album_name,updated_at,is_discovery)
             VALUES ('s','Song','a','Artist','Album',1,0), ('preview','Preview','a','Artist','Album',2,1);"
        ).execute(&core.pool).await.unwrap();
        let owner = core.discovery_history_sync().unwrap().session_id;
        crate::db::set_cursor(&core.pool, "discovery_map", &owner).await.unwrap();
        assert!(core.resume_tiles().await.unwrap().is_empty());
        let reader = core.clone();
        let read = tokio::spawn(async move { reader.sync_resume_points().await.unwrap() });
        tokio::time::timeout(Duration::from_secs(5),entered.notified()).await.unwrap();
        let listen = crate::resume::FfiListen {
            song_id: "s".into(), playlist_id: None, position_ms: 42400,
            duration_ms: 180000, index: 0, played_at_ms: 2000,
        };
        core.record_listen(listen.clone()).await.unwrap();
        core.record_listen(crate::resume::FfiListen { song_id:"preview".into(), played_at_ms:3000, ..listen }).await.unwrap();
        let writer = core.clone();
        let write = tokio::spawn(async move { writer.sync_resume_points().await.unwrap() });
        tokio::task::yield_now().await;
        release.notify_one();
        read.await.unwrap();
        write.await.unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        core.pool.close().await;
        for _ in 0..2 {
            let client = SoulbeetCore::init(cfg.clone()).await.unwrap();
            client.set_offline_only(true);
            client.sync_resume_points().await.unwrap();
            let tiles = client.resume_tiles().await.unwrap();
            assert_eq!(tiles.len(), 1);
            assert_eq!(tiles[0].song_id, "s");
            assert_eq!(tiles[0].position_ms, 42400);
            client.pool.close().await;
        }
        let client = SoulbeetCore::init(cfg).await.unwrap();
        client.replace_auth(None).await.unwrap();
        assert!(client.resume_tiles().await.unwrap().is_empty());
    }

}
