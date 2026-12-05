use dioxus::prelude::*;

pub use crate::models::user_settings::{UpdateUserSettings, UserSettings};

#[cfg(feature = "server")]
use crate::models::app_config::AppConfig;
#[cfg(feature = "server")]
use crate::{AdminSession, AuthSession};

#[cfg(feature = "server")]
use super::{failure_error, server_error};

/// Get current user's settings
#[get("/api/settings", auth: AuthSession)]
pub async fn get_user_settings() -> Result<UserSettings, ServerFnError> {
    crate::core::settings::get(&auth.0)
        .await
        .map_err(failure_error)
}

/// Update current user's settings
#[post("/api/settings", auth: AuthSession)]
pub async fn update_user_settings(
    update: UpdateUserSettings,
) -> Result<UserSettings, ServerFnError> {
    crate::core::settings::update(&auth.0, update)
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
pub(crate) async fn load_app_config_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
) -> Result<AppConfigValues, String> {
    use crate::models::app_config::keys;

    let slskd_url = AppConfig::get_in(db, keys::SLSKD_URL).await?;
    let slskd_api_key = AppConfig::get_in(db, keys::SLSKD_API_KEY)
        .await?
        .map(|stored| decrypt_slskd_api_key(key, &stored));

    Ok(AppConfigValues {
        slskd_url,
        slskd_api_key,
    })
}

#[get("/api/config", _: AdminSession)]
pub async fn get_app_config() -> Result<AppConfigValues, ServerFnError> {
    load_app_config_in(&crate::db::DB, crate::secret_key::current())
        .await
        .map_err(server_error)
}

#[cfg(feature = "server")]
pub(crate) async fn apply_app_config_update_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    config: &AppConfigValues,
) -> Result<(), String> {
    use crate::models::app_config::keys;
    use crate::services::SLSKD_ENV_BOOTSTRAPPED_KEY;

    // Validate before writing anything so partial updates never persist on invalid input.
    let validated_url = match &config.slskd_url {
        Some(v) if !v.trim().is_empty() => Some(Some(validate_slskd_url(v)?)),
        Some(_) => Some(None),
        None => None,
    };

    if let Some(url_update) = validated_url {
        match url_update {
            Some(url) => AppConfig::set_in(db, keys::SLSKD_URL, &url).await?,
            None => AppConfig::delete_in(db, keys::SLSKD_URL).await?,
        }
        AppConfig::set_in(db, SLSKD_ENV_BOOTSTRAPPED_KEY, "true").await?;
    }

    if let Some(v) = &config.slskd_api_key {
        if v.trim().is_empty() {
            AppConfig::delete_in(db, keys::SLSKD_API_KEY).await?;
        } else {
            let encrypted = crate::crypto::encrypt(key, v)?;
            AppConfig::set_in(db, keys::SLSKD_API_KEY, &encrypted).await?;
        }
    }

    Ok(())
}

#[post("/api/config", _: AdminSession)]
pub async fn update_app_config(config: AppConfigValues) -> Result<AppConfigValues, ServerFnError> {
    use crate::services::reload_providers;

    apply_app_config_update_in(&crate::db::DB, crate::secret_key::current(), &config)
        .await
        .map_err(server_error)?;

    reload_providers().await;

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
    async fn slskd_api_key_encrypts_at_rest_and_reads_legacy_plaintext() {
        let db = test_db::migrated().await;
        let key = SecretKey::new("k".repeat(32));

        // Save via apply_app_config_update_in: stored value in SQLite must be encrypted.
        apply_app_config_update_in(
            &db,
            &key,
            &AppConfigValues {
                slskd_url: Some("http://slskd:5030".to_string()),
                slskd_api_key: Some("my-secret-key".to_string()),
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
            crate::crypto::decrypt(&key, &raw_db_key).unwrap(),
            "my-secret-key"
        );

        let loaded = load_app_config_in(&db, &key).await.unwrap();
        assert_eq!(loaded.slskd_url.as_deref(), Some("http://slskd:5030"));
        assert_eq!(loaded.slskd_api_key.as_deref(), Some("my-secret-key"));

        // Invalid URL fails without clobbering existing stored key.
        assert!(apply_app_config_update_in(
            &db,
            &key,
            &AppConfigValues {
                slskd_url: Some("http://user:pass@slskd:5030".to_string()),
                slskd_api_key: Some("new-key".to_string()),
            },
        )
        .await
        .is_err());
        let after_invalid = load_app_config_in(&db, &key).await.unwrap();
        assert_eq!(after_invalid.slskd_api_key.as_deref(), Some("my-secret-key"));

        // Legacy plaintext stored directly in app_config still reads cleanly.
        AppConfig::set_in(&db, keys::SLSKD_API_KEY, "legacy-plain-key")
            .await
            .unwrap();
        let legacy = load_app_config_in(&db, &key).await.unwrap();
        assert_eq!(legacy.slskd_api_key.as_deref(), Some("legacy-plain-key"));

        // Clearing via empty string deletes the key.
        apply_app_config_update_in(
            &db,
            &key,
            &AppConfigValues {
                slskd_url: None,
                slskd_api_key: Some("   ".to_string()),
            },
        )
        .await
        .unwrap();
        assert_eq!(AppConfig::get_in(&db, keys::SLSKD_API_KEY).await.unwrap(), None);
    }
}
