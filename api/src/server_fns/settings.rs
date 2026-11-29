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

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, Default)]
pub struct AppConfigValues {
    pub slskd_url: Option<String>,
    pub slskd_api_key: Option<String>,
}

#[get("/api/config", _: AdminSession)]
pub async fn get_app_config() -> Result<AppConfigValues, ServerFnError> {
    use crate::models::app_config::keys;

    let slskd_url = AppConfig::get(keys::SLSKD_URL)
        .await
        .map_err(server_error)?;
    let slskd_api_key = AppConfig::get(keys::SLSKD_API_KEY)
        .await
        .map_err(server_error)?;

    Ok(AppConfigValues {
        slskd_url,
        slskd_api_key,
    })
}

#[cfg(feature = "server")]
pub(crate) async fn apply_app_config_update_in(
    db: &sqlx::SqlitePool,
    config: &AppConfigValues,
) -> Result<(), String> {
    use crate::models::app_config::keys;
    use crate::services::SLSKD_ENV_BOOTSTRAPPED_KEY;

    async fn set_or_delete(
        db: &sqlx::SqlitePool,
        key: &str,
        value: &Option<String>,
    ) -> Result<(), String> {
        if let Some(v) = value {
            if v.trim().is_empty() {
                AppConfig::delete_in(db, key).await?;
            } else {
                AppConfig::set_in(db, key, v).await?;
            }
        }
        Ok(())
    }

    set_or_delete(db, keys::SLSKD_URL, &config.slskd_url).await?;
    if config.slskd_url.is_some() {
        AppConfig::set_in(db, SLSKD_ENV_BOOTSTRAPPED_KEY, "true").await?;
    }
    set_or_delete(db, keys::SLSKD_API_KEY, &config.slskd_api_key).await?;
    Ok(())
}

#[post("/api/config", _: AdminSession)]
pub async fn update_app_config(config: AppConfigValues) -> Result<AppConfigValues, ServerFnError> {
    use crate::services::reload_providers;

    apply_app_config_update_in(&crate::db::DB, &config)
        .await
        .map_err(server_error)?;

    reload_providers().await;

    get_app_config().await
}
