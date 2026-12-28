use dioxus::prelude::*;

pub use crate::models::user_settings::{PlaylistRepair, UpdateUserSettings, UserSettings};

#[cfg(feature = "server")]
use crate::models::app_config::AppConfig;
#[cfg(feature = "server")]
use crate::{AdminSession, AuthSession};

#[cfg(feature = "server")]
use super::{failure_error, forbidden_error, is_cross_site_fetch, server_error};

/// Get current user's settings
#[get("/api/settings", auth: AuthSession)]
pub async fn get_user_settings() -> Result<UserSettings, ServerFnError> {
    crate::core::settings::get(&auth.0)
        .await
        .map_err(failure_error)
}

/// Update current user's settings
#[post("/api/settings", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn update_user_settings(
    update: UpdateUserSettings,
) -> Result<UserSettings, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    crate::core::settings::update(&auth.0, update)
        .await
        .map_err(failure_error)
}

#[post("/api/settings/retry-playlists", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn retry_settings_playlists(
    expected_user_id: String,
    repairs: Vec<PlaylistRepair>,
) -> Result<Vec<PlaylistRepair>, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    crate::core::settings::retry_playlists(&auth.0, expected_user_id, repairs)
        .await
        .map_err(failure_error)
}

#[derive(Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct AppConfigValues {
    pub slskd_url: Option<String>,
    pub slskd_api_key: Option<String>,
}

impl std::fmt::Debug for AppConfigValues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfigValues")
            .field("slskd_url", &self.slskd_url)
            .field(
                "slskd_api_key",
                &self.slskd_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub struct AppConfigState {
    pub slskd_url: Option<String>,
    #[serde(default)]
    pub slskd_api_key: Option<String>,
    #[serde(default)]
    pub slskd_api_key_configured: bool,
}

impl std::fmt::Debug for AppConfigState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfigState")
            .field("slskd_url", &self.slskd_url)
            .field(
                "slskd_api_key",
                &self.slskd_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("slskd_api_key_configured", &self.slskd_api_key_configured)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub struct AppConfigUpdate {
    pub slskd_url: Option<String>,
    pub slskd_api_key: Option<String>,
    #[serde(default)]
    pub clear_slskd_api_key: bool,
}

impl std::fmt::Debug for AppConfigUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfigUpdate")
            .field("slskd_url", &self.slskd_url)
            .field(
                "slskd_api_key",
                &self.slskd_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("clear_slskd_api_key", &self.clear_slskd_api_key)
            .finish()
    }
}

/// Decrypts a stored `slskd_api_key` value, transparently returning legacy plaintext
/// values stored before at-rest encryption was enabled.
#[cfg(feature = "server")]
pub(crate) fn decrypt_slskd_api_key(
    key: &crate::secret_key::SecretKey,
    stored: &str,
) -> String {
    crate::crypto::decrypt(key, stored).unwrap_or_else(|_| stored.to_string())
}

/// Validates a `slskd_url` value: must be `http://` or `https://` with a host,
/// and must not contain embedded userinfo (`user:pass@`), a query string, or a fragment.
#[cfg(feature = "server")]
pub(crate) fn validate_slskd_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed)
        .map_err(|e| format!("Invalid slskd URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("slskd URL must use http:// or https://".to_string());
    }
    if parsed.host_str().is_none() {
        return Err("slskd URL must include a host".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("slskd URL must not contain embedded credentials".to_string());
    }
    if parsed.query().is_some() {
        return Err("slskd URL must not contain a query string".to_string());
    }
    if parsed.fragment().is_some() {
        return Err("slskd URL must not contain a fragment".to_string());
    }
    Ok(trimmed.to_string())
}

#[cfg(feature = "server")]
pub(crate) async fn load_app_config_in(db: &sqlx::SqlitePool) -> Result<AppConfigState, String> {
    use crate::models::app_config::keys;

    let slskd_url = AppConfig::get_in(db, keys::SLSKD_URL).await?;
    let slskd_api_key_configured = AppConfig::get_in(db, keys::SLSKD_API_KEY)
        .await?
        .is_some_and(|stored| !stored.trim().is_empty());

    Ok(AppConfigState {
        slskd_url,
        slskd_api_key: None,
        slskd_api_key_configured,
    })
}

#[get("/api/config", _: AdminSession)]
pub async fn get_app_config() -> Result<AppConfigState, ServerFnError> {
    load_app_config_in(&crate::db::DB)
        .await
        .map_err(server_error)
}

#[cfg(feature = "server")]
pub(crate) async fn save_app_config_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    config: &AppConfigUpdate,
) -> Result<(), String> {
    use crate::models::app_config::keys;
    use crate::services::SLSKD_ENV_BOOTSTRAPPED_KEY;

    // Validate before writing anything so partial updates never persist on invalid input.
    let validated_url = match &config.slskd_url {
        Some(v) if !v.trim().is_empty() => Some(Some(validate_slskd_url(v)?)),
        Some(_) => Some(None),
        None => None,
    };

    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    if let Some(url_update) = validated_url {
        match url_update {
            Some(url) => AppConfig::set_in(&mut *tx, keys::SLSKD_URL, &url).await?,
            None => AppConfig::delete_in(&mut *tx, keys::SLSKD_URL).await?,
        }
        AppConfig::set_in(&mut *tx, SLSKD_ENV_BOOTSTRAPPED_KEY, "true").await?;
    }

    if config.clear_slskd_api_key {
        AppConfig::delete_in(&mut *tx, keys::SLSKD_API_KEY).await?;
    } else if let Some(v) = &config.slskd_api_key {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            let encrypted = crate::crypto::encrypt(key, trimmed)?;
            AppConfig::set_in(&mut *tx, keys::SLSKD_API_KEY, &encrypted).await?;
        }
    }

    tx.commit().await.map_err(|e| e.to_string())
}

#[cfg(all(test, feature = "server"))]
pub(crate) async fn apply_app_config_update_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    config: &AppConfigValues,
) -> Result<(), String> {
    let update = AppConfigUpdate {
        slskd_url: config.slskd_url.clone(),
        slskd_api_key: config.slskd_api_key.clone(),
        clear_slskd_api_key: false,
    };
    save_app_config_in(db, key, &update).await
}

#[post("/api/config", _: AdminSession)]
pub async fn update_app_config(config: AppConfigUpdate) -> Result<AppConfigState, ServerFnError> {
    use crate::services::reload_providers;

    if super::source_setup::is_managed().await? {
        return Err(super::refusal_error(
            "Use music source setup for the bundled Soulseek connection.",
        ));
    }

    save_app_config_in(&crate::db::DB, crate::secret_key::current(), &config)
        .await
        .map_err(server_error)?;

    reload_providers().await;
    crate::events::notify_all_users(&[shared::events::StateDomain::Settings], None);

    get_app_config().await
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::db::test_db;
    use crate::models::app_config::keys;
    use crate::secret_key::SecretKey;

    #[test]
    fn app_config_values_debug_redacts_api_key() {
        let cfg = AppConfigValues {
            slskd_url: Some("http://slskd:5030".to_string()),
            slskd_api_key: Some("super-secret-api-key".to_string()),
        };
        let rendered = format!("{cfg:?}");
        assert!(rendered.contains("http://slskd:5030"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(!rendered.contains("super-secret-api-key"), "{rendered}");

        let update = AppConfigUpdate {
            slskd_url: Some("http://slskd:5030".to_string()),
            slskd_api_key: Some("super-secret-api-key".to_string()),
            clear_slskd_api_key: false,
        };
        let update_rendered = format!("{update:?}");
        assert!(update_rendered.contains("[REDACTED]"), "{update_rendered}");
        assert!(
            !update_rendered.contains("super-secret-api-key"),
            "{update_rendered}"
        );

        let empty = AppConfigValues::default();
        let empty_rendered = format!("{empty:?}");
        assert!(empty_rendered.contains("None"), "{empty_rendered}");
    }

    #[test]
    fn validate_slskd_url_accepts_valid_and_rejects_unsafe_urls() {
        for valid in [
            "http://slskd:5030",
            "https://slskd.example.com",
            "http://127.0.0.1:5030/subpath",
            "  https://[::1]:5030/  ",
        ] {
            assert!(validate_slskd_url(valid).is_ok(), "expected ok: {valid}");
        }

        for invalid in [
            "ftp://slskd:5030",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "slskd:5030",
            "http://",
            "http://user:pass@slskd:5030",
            "https://user@slskd:5030",
            "http://slskd:5030/?foo=bar",
            "http://slskd:5030/api#frag",
        ] {
            assert!(
                validate_slskd_url(invalid).is_err(),
                "expected error for: {invalid}"
            );
        }
    }

    #[tokio::test]
    async fn slskd_api_key_encrypts_at_rest_never_returns_plaintext_and_supports_keep_or_clear() {
        let db = test_db::migrated().await;
        let key = SecretKey::new("k".repeat(32));

        // Initial state: unconfigured.
        let initial = load_app_config_in(&db).await.unwrap();
        assert_eq!(initial.slskd_api_key, None);
        assert!(!initial.slskd_api_key_configured);

        // Save via save_app_config_in: stored value in SQLite must be encrypted.
        save_app_config_in(
            &db,
            &key,
            &AppConfigUpdate {
                slskd_url: Some("http://slskd:5030".to_string()),
                slskd_api_key: Some("my-secret-key".to_string()),
                clear_slskd_api_key: false,
            },
        )
        .await
        .unwrap();

        let raw_db_key = AppConfig::get_in(&db, keys::SLSKD_API_KEY)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(raw_db_key, "my-secret-key");
        assert_eq!(
            decrypt_slskd_api_key(&key, &raw_db_key),
            "my-secret-key"
        );

        // GET /api/config must NEVER return plaintext key, only configured=true.
        let loaded = load_app_config_in(&db).await.unwrap();
        assert_eq!(loaded.slskd_url.as_deref(), Some("http://slskd:5030"));
        assert_eq!(loaded.slskd_api_key, None);
        assert!(loaded.slskd_api_key_configured);

        // Saving with empty/None slskd_api_key and clear_slskd_api_key=false preserves stored key.
        save_app_config_in(
            &db,
            &key,
            &AppConfigUpdate {
                slskd_url: Some("http://slskd:5031".to_string()),
                slskd_api_key: Some("   ".to_string()),
                clear_slskd_api_key: false,
            },
        )
        .await
        .unwrap();
        let still_stored = AppConfig::get_in(&db, keys::SLSKD_API_KEY)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(decrypt_slskd_api_key(&key, &still_stored), "my-secret-key");

        // Invalid URL fails without clobbering existing stored key.
        assert!(save_app_config_in(
            &db,
            &key,
            &AppConfigUpdate {
                slskd_url: Some("http://user:pass@slskd:5030".to_string()),
                slskd_api_key: Some("new-key".to_string()),
                clear_slskd_api_key: false,
            },
        )
        .await
        .is_err());
        let after_invalid = AppConfig::get_in(&db, keys::SLSKD_API_KEY)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(decrypt_slskd_api_key(&key, &after_invalid), "my-secret-key");

        // Legacy plaintext stored directly in app_config still decrypts cleanly and reports configured.
        AppConfig::set_in(&db, keys::SLSKD_API_KEY, "legacy-plain-key")
            .await
            .unwrap();
        let legacy = load_app_config_in(&db).await.unwrap();
        assert_eq!(legacy.slskd_api_key, None);
        assert!(legacy.slskd_api_key_configured);
        assert_eq!(
            decrypt_slskd_api_key(
                &key,
                &AppConfig::get_in(&db, keys::SLSKD_API_KEY)
                    .await
                    .unwrap()
                    .unwrap()
            ),
            "legacy-plain-key"
        );

        // Explicit clear_slskd_api_key=true deletes the key.
        save_app_config_in(
            &db,
            &key,
            &AppConfigUpdate {
                slskd_url: None,
                slskd_api_key: Some("ignored-when-clearing".to_string()),
                clear_slskd_api_key: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            AppConfig::get_in(&db, keys::SLSKD_API_KEY).await.unwrap(),
            None
        );
        let after_clear = load_app_config_in(&db).await.unwrap();
        assert_eq!(after_clear.slskd_api_key, None);
        assert!(!after_clear.slskd_api_key_configured);

        // Leading/trailing whitespace around slskd_api_key is trimmed before encryption.
        save_app_config_in(
            &db,
            &key,
            &AppConfigUpdate {
                slskd_url: None,
                slskd_api_key: Some("  trimmed-key \n".to_string()),
                clear_slskd_api_key: false,
            },
        )
        .await
        .unwrap();
        let stored_trimmed = AppConfig::get_in(&db, keys::SLSKD_API_KEY)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(decrypt_slskd_api_key(&key, &stored_trimmed), "trimmed-key");
    }
}
