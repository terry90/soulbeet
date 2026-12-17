//! Local UI locale preference, dirty-sync tracking, and active runtime locale state.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock as StdRwLock;

use soulbeet_i18n::Locale;
use sqlx::SqlitePool;

use crate::db;
use crate::error::{CoreError, CoreResult};

/// Cursor key persisting the user's explicit UI locale preference (`"en"`, `"fr"`, `"de"`, `"es"`, `"ru"`).
/// Absent when the user follows the OS/browser default (`None` / `"auto"`).
pub const CURSOR_UI_LOCALE: &str = "ui_locale";

/// Cursor key (`"1"` or `"0"`) indicating whether a local `ui_locale` preference change has not
/// yet been acknowledged by `POST /api/settings`.
pub const CURSOR_UI_LOCALE_DIRTY: &str = "ui_locale_dirty";

/// Cursor key persisting the effective BCP-47 tag used by `auto_browse` and `endless` even when
/// `ui_locale` is `None` (System/Auto).
pub const CURSOR_RESOLVED_LOCALE: &str = "resolved_locale";

/// Shared in-memory mirror of the persisted UI locale preference and effective runtime [`Locale`].
///
/// Generation counters guard against concurrent local updates being clobbered by older in-flight
/// HTTP flushes or async SQLite writes.
pub struct LocaleState {
    preference: StdRwLock<Option<String>>,
    active: StdRwLock<Locale>,
    pref_gen: AtomicU64,
    active_gen: AtomicU64,
    resolved_write_lock: tokio::sync::Mutex<()>,
}

impl Default for LocaleState {
    fn default() -> Self {
        Self::new(None, Locale::En)
    }
}

impl LocaleState {
    pub fn new(preference: Option<String>, active: Locale) -> Self {
        Self {
            preference: StdRwLock::new(preference),
            active: StdRwLock::new(active),
            pref_gen: AtomicU64::new(0),
            active_gen: AtomicU64::new(0),
            resolved_write_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Hydrates initial locale state from local SQLite `sync_cursor` rows.
    pub async fn load_from_db(pool: &SqlitePool) -> CoreResult<Self> {
        let pref_locale = db::get_cursor(pool, CURSOR_UI_LOCALE)
            .await?
            .as_deref()
            .and_then(Locale::from_bcp47)
            .filter(|loc| !loc.is_pseudo());
        let preference = pref_locale.map(|loc| loc.bcp47().to_string());

        let resolved = db::get_cursor(pool, CURSOR_RESOLVED_LOCALE)
            .await?
            .as_deref()
            .and_then(Locale::from_bcp47)
            .or(pref_locale)
            .unwrap_or(Locale::En);

        Ok(Self::new(preference, resolved))
    }

    pub fn preference(&self) -> Option<String> {
        self.preference
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn active(&self) -> Locale {
        *self
            .active
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn active_bcp47(&self) -> String {
        self.active().bcp47().to_string()
    }

    pub fn pref_generation(&self) -> u64 {
        self.pref_gen.load(Ordering::SeqCst)
    }

    pub fn bump_pref_generation(&self) -> u64 {
        self.pref_gen.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn active_generation(&self) -> u64 {
        self.active_gen.load(Ordering::SeqCst)
    }

    pub fn set_preference_in_memory(&self, pref: Option<String>) {
        let mut guard = self
            .preference
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = pref;
    }

    pub fn set_active_in_memory(&self, locale: Locale) -> u64 {
        let gen = self.active_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let mut guard = self
            .active
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = locale;
        gen
    }

    /// Serializes SQLite persistence of `CURSOR_RESOLVED_LOCALE` under a mutex so an older
    /// background `set_active_locale` task can never overwrite a newer generation.
    pub async fn persist_resolved_if_current(
        &self,
        pool: &SqlitePool,
        locale: Locale,
        gen: u64,
    ) -> CoreResult<()> {
        let _guard = self.resolved_write_lock.lock().await;
        if self.active_generation() == gen {
            db::set_cursor(pool, CURSOR_RESOLVED_LOCALE, locale.bcp47()).await?;
        }
        Ok(())
    }

    /// Serializes deletion of `CURSOR_RESOLVED_LOCALE` under the same mutex so an in-flight
    /// `set_active_locale` task from a prior session cannot recreate it after sign-out.
    pub async fn clear_resolved_if_current(&self, pool: &SqlitePool, gen: u64) -> CoreResult<()> {
        let _guard = self.resolved_write_lock.lock().await;
        if self.active_generation() == gen {
            db::delete_cursor(pool, CURSOR_RESOLVED_LOCALE).await?;
        }
        Ok(())
    }
}

/// Normalizes a user preference input:
/// - `None`, `Some("")`, or `Some("auto")` (case-insensitive) -> `Ok(None)`
/// - Valid non-pseudo BCP-47 tag -> `Ok(Some(Locale))`
/// - Invalid or pseudo-locale tag -> `Err(CoreError::InvalidInput)`
pub fn normalize_preference_input(locale: Option<&str>) -> CoreResult<Option<Locale>> {
    let Some(raw) = locale else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    match Locale::from_bcp47(trimmed) {
        Some(loc) if !loc.is_pseudo() => Ok(Some(loc)),
        _ => Err(CoreError::InvalidInput(format!(
            "unsupported locale: {raw}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::sync::{Arc, Mutex};

    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};
    use tempfile::TempDir;
    use tokio::net::TcpListener;

    use super::*;
    use crate::models::{CachePolicy, ClientConfig, DevicePlatform, SoulbeetAuth};
    use crate::SoulbeetCore;

    fn test_config(dir: &TempDir, base_url: Option<String>, offline_only: bool) -> ClientConfig {
        ClientConfig {
            db_path: dir.path().join("core.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: base_url,
            soulbeet_auth: Some(SoulbeetAuth::Bearer("test-token".into())),
            navidrome: None,
            device_id: "dev-locale-test".into(),
            device_name: "Locale Test".into(),
            platform: DevicePlatform::Desktop,
            offline_only,
            cache_policy: CachePolicy::default(),
        }
    }

    struct MockLocaleServer {
        base_url: String,
        server_locale: Arc<Mutex<Option<String>>>,
        post_log: Arc<Mutex<Vec<Value>>>,
        fail_settings_post: Arc<AtomicBool>,
    }

    async fn spawn_mock_locale_server(initial_locale: Option<&str>) -> MockLocaleServer {
        let server_locale = Arc::new(Mutex::new(initial_locale.map(str::to_string)));
        let post_log = Arc::new(Mutex::new(Vec::<Value>::new()));
        let fail_settings_post = Arc::new(AtomicBool::new(false));

        let loc_get = server_locale.clone();
        let loc_post = server_locale.clone();
        let log_post = post_log.clone();
        let fail_post = fail_settings_post.clone();

        let app = Router::new()
            .route(
                "/api/settings",
                post(move |Json(body): Json<Value>| {
                    let loc_post = loc_post.clone();
                    let log_post = log_post.clone();
                    let fail_post = fail_post.clone();
                    async move {
                        log_post.lock().unwrap().push(body.clone());
                        if fail_post.load(AtomicOrdering::SeqCst) {
                            return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "boom"})));
                        }
                        if let Some(raw) = body
                            .get("update")
                            .and_then(|u| u.get("locale"))
                            .and_then(Value::as_str)
                        {
                            let next = if raw.is_empty() || raw.eq_ignore_ascii_case("auto") {
                                None
                            } else {
                                Some(raw.to_string())
                            };
                            *loc_post.lock().unwrap() = next;
                        }
                        let current = loc_post.lock().unwrap().clone();
                        (StatusCode::OK, Json(json!({ "locale": current })))
                    }
                }),
            )
            .route(
                "/api/client/bootstrap",
                get(move || {
                    let loc_get = loc_get.clone();
                    async move {
                        let current = loc_get.lock().unwrap().clone();
                        Json(json!({
                            "user_id": "u-1",
                            "username": "alice",
                            "is_admin": false,
                            "navidrome": null,
                            "capabilities": {
                                "acquire_and_play": false,
                                "connect_ws": true,
                                "lyrics_fetch": false,
                                "discovery": false,
                                "multi_listener_guard": true,
                                "sonic_analysis": false
                            },
                            "promote_threshold": 3,
                            "auto_delete_enabled": false,
                            "discovery_enabled": false,
                            "locale": current
                        }))
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        MockLocaleServer {
            base_url: format!("http://{addr}"),
            server_locale,
            post_log,
            fail_settings_post,
        }
    }

    #[tokio::test]
    async fn set_active_locale_and_preference_persist_and_validate() {
        let dir = TempDir::new().unwrap();
        let cfg = test_config(&dir, None, true);
        let core = SoulbeetCore::init(cfg.clone()).await.unwrap();

        assert_eq!(core.get_locale_preference(), None);
        assert_eq!(core.get_active_locale(), "en");

        // Active runtime locale flows into AutoBrowseEngine and EndlessEngine even when pref is None.
        core.set_active_locale("fr-CA".to_string());
        assert_eq!(core.get_active_locale(), "fr");
        assert_eq!(core.auto_browse().active_locale(), Locale::Fr);
        assert_eq!(core.endless_engine().active_locale(), Locale::Fr);

        // Unsupported OS locale falls back to "en".
        core.set_active_locale("ja-JP".to_string());
        assert_eq!(core.get_active_locale(), "en");

        // Invalid preference tags (including pseudo-locale) are rejected cleanly.
        for bad in ["xx", "en-x-pseudo", "pseudo"] {
            let err = core.set_locale_preference(Some(bad.to_string())).await;
            assert!(matches!(err, Err(CoreError::InvalidInput(_))), "bad={bad}");
        }
        assert_eq!(core.get_locale_preference(), None);

        // Valid regional tag canonicalizes, persists, and marks dirty while offline.
        core.set_locale_preference(Some("de-AT".to_string()))
            .await
            .unwrap();
        assert_eq!(core.get_locale_preference().as_deref(), Some("de"));
        assert_eq!(core.get_active_locale(), "de");
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE)
                .await
                .unwrap()
                .as_deref(),
            Some("de")
        );
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap()
                .as_deref(),
            Some("1")
        );

        // Re-opening SoulbeetCore on the same SQLite DB restores both preference and active locale.
        drop(core);
        let reopened = SoulbeetCore::init(cfg).await.unwrap();
        assert_eq!(reopened.get_locale_preference().as_deref(), Some("de"));
        assert_eq!(reopened.get_active_locale(), "de");
    }

    #[tokio::test]
    async fn offline_dirty_locale_flushes_before_bootstrap_and_survives_failed_flush() {
        let dir = TempDir::new().unwrap();
        let mock = spawn_mock_locale_server(Some("de")).await;
        let core = SoulbeetCore::init(test_config(&dir, Some(mock.base_url.clone()), true))
            .await
            .unwrap();

        // Change preference offline -> dirty = "1", no HTTP requests sent yet.
        core.set_locale_preference(Some("fr".to_string()))
            .await
            .unwrap();
        assert!(mock.post_log.lock().unwrap().is_empty());

        // Come back online, but server fails POST /api/settings with 500.
        core.set_offline_only(false);
        mock.fail_settings_post.store(true, AtomicOrdering::SeqCst);
        let boot_failed_flush = core.fetch_bootstrap().await.unwrap().unwrap();
        assert_eq!(boot_failed_flush.locale.as_deref(), Some("de"));
        // Local dirty preference MUST NOT be clobbered by stale server "de".
        assert_eq!(core.get_locale_preference().as_deref(), Some("fr"));
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap()
                .as_deref(),
            Some("1")
        );

        // Now server accepts POST /api/settings -> bootstrap flushes "fr" first, clears dirty,
        // and server returns "fr".
        mock.fail_settings_post.store(false, AtomicOrdering::SeqCst);
        let boot_flushed = core.fetch_bootstrap().await.unwrap().unwrap();
        assert_eq!(boot_flushed.locale.as_deref(), Some("fr"));
        assert_eq!(mock.server_locale.lock().unwrap().as_deref(), Some("fr"));
        assert_eq!(core.get_locale_preference().as_deref(), Some("fr"));
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap()
                .as_deref(),
            Some("0")
        );
        // Verify exact Dioxus server_fn wire envelope {"update": {"locale": "fr"}}.
        assert_eq!(
            mock.post_log.lock().unwrap().last().unwrap(),
            &json!({"update": {"locale": "fr"}})
        );

        // While clean (dirty = 0), another device updates server to "es" -> bootstrap adopts "es".
        *mock.server_locale.lock().unwrap() = Some("es".to_string());
        let boot_adopted = core.fetch_bootstrap().await.unwrap().unwrap();
        assert_eq!(boot_adopted.locale.as_deref(), Some("es"));
        assert_eq!(core.get_locale_preference().as_deref(), Some("es"));
        assert_eq!(core.get_active_locale(), "es");

        // Setting preference to None ("auto") online pushes {"update": {"locale": "auto"}}
        // and clears dirty immediately.
        core.set_locale_preference(None).await.unwrap();
        assert_eq!(core.get_locale_preference(), None);
        assert_eq!(*mock.server_locale.lock().unwrap(), None);
        assert_eq!(
            mock.post_log.lock().unwrap().last().unwrap(),
            &json!({"update": {"locale": "auto"}})
        );
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap()
                .as_deref(),
            Some("0")
        );
    }

    #[tokio::test]
    async fn clear_and_adopt_server_locale_prevent_cross_user_leakage() {
        let dir = TempDir::new().unwrap();
        let mock = spawn_mock_locale_server(Some("de")).await;
        let core = SoulbeetCore::init(test_config(&dir, Some(mock.base_url.clone()), true))
            .await
            .unwrap();

        // User A sets a dirty offline locale preference ("fr").
        core.set_locale_preference(Some("fr".to_string()))
            .await
            .unwrap();
        assert_eq!(core.get_locale_preference().as_deref(), Some("fr"));
        assert_eq!(core.get_active_locale(), "fr");
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap()
                .as_deref(),
            Some("1")
        );

        // User A disconnects -> clear_locale_state wipes all locale cursors and resets in-memory state.
        core.clear_locale_state().await.unwrap();
        assert_eq!(core.get_locale_preference(), None);
        assert_eq!(core.get_active_locale(), "en");
        assert_eq!(db::get_cursor(core.pool(), CURSOR_UI_LOCALE).await.unwrap(), None);
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_RESOLVED_LOCALE)
                .await
                .unwrap(),
            None
        );

        // User B signs in with authoritative server locale "ru-RU" -> adopted without POST /api/settings.
        core.set_offline_only(false);
        core.adopt_server_locale(Some("ru-RU")).await.unwrap();
        assert_eq!(core.get_locale_preference().as_deref(), Some("ru"));
        assert_eq!(core.get_active_locale(), "ru");
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE)
                .await
                .unwrap()
                .as_deref(),
            Some("ru")
        );
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_RESOLVED_LOCALE)
                .await
                .unwrap()
                .as_deref(),
            Some("ru")
        );
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap()
                .as_deref(),
            Some("0")
        );
        assert!(mock.post_log.lock().unwrap().is_empty());

        // Adopting None clears CURSOR_UI_LOCALE and dirty flag without pushing to server.
        core.set_locale_preference(Some("es".to_string()))
            .await
            .unwrap();
        let posts_before = mock.post_log.lock().unwrap().len();
        core.adopt_server_locale(None).await.unwrap();
        assert_eq!(core.get_locale_preference(), None);
        assert_eq!(db::get_cursor(core.pool(), CURSOR_UI_LOCALE).await.unwrap(), None);
        assert_eq!(
            db::get_cursor(core.pool(), CURSOR_UI_LOCALE_DIRTY)
                .await
                .unwrap()
                .as_deref(),
            Some("0")
        );
        assert_eq!(mock.post_log.lock().unwrap().len(), posts_before);
    }
}
