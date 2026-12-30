use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use crate::db::DB;
#[cfg(feature = "server")]
use sqlx::{Executor, Sqlite};

pub mod keys {
    /// Admin pause survives restarts independently of the SONIC startup switch.
    pub const SONIC_PAUSED: &str = "sonic_paused";
    /// Generations of the installed music catalog, of the one before it, and of one whose
    /// installation has not ended yet.
    pub const CATALOG_ACTIVE: &str = "catalog_active";
    pub const CATALOG_PREVIOUS: &str = "catalog_previous";
    pub const CATALOG_INSTALLING: &str = "catalog_installing";
    /// Of the small file with newer albums that belongs to the installed one.
    pub const CATALOG_ADDITIONS: &str = "catalog_additions";
    /// A generation that failed its checks. Only an administrator tries it again.
    pub const CATALOG_REFUSED: &str = "catalog_refused";
    /// Absent means on.
    pub const CATALOG_UPDATES_ITSELF: &str = "catalog_updates_itself";
    /// Unix seconds of the last change of the active generation.
    pub const CATALOG_SWITCHED_AT: &str = "catalog_switched_at";
    /// Set from the first installation until the administrator removes the catalog.
    pub const CATALOG_WANTED: &str = "catalog_wanted";
    /// "true" when an update may remove the installed catalog before it downloads the new one.
    pub const CATALOG_REPLACES_FIRST: &str = "catalog_replaces_first";
    /// The last published manifest, what it withdraws and where it came from, as JSON.
    pub const CATALOG_PUBLISHED: &str = "catalog_published";
    /// When the published catalog is downloaded, as JSON.
    pub const CATALOG_DUE: &str = "catalog_due";
    /// The `CatalogSnapshot` that was in use when it was withdrawn, as JSON.
    pub const CATALOG_WITHDRAWN: &str = "catalog_withdrawn";
    /// Unix seconds.
    pub const CATALOG_CHECKED_AT: &str = "catalog_checked_at";
    /// The `Failure` of the last installation, as JSON.
    pub const CATALOG_FAILURE: &str = "catalog_failure";
    /// `"true"` while songs outside the library can have a preview. Absent means on.
    pub const CLIPS_ENABLED: &str = "clips_enabled";
    /// ISO 3166-1 alpha-2. Empty: the region of each device.
    pub const CLIPS_REGION: &str = "clips_region";
    pub const SLSKD_API_KEY: &str = "slskd_api_key";
    pub const SLSKD_URL: &str = "slskd_url";
    /// This install's id, made on first use: what tells two installs sharing a downloads
    /// folder apart.
    pub const INSTANCE_ID: &str = "instance_id";
    /// The AirDC++ sidecar's Web API address, its web user, and that user's password,
    /// encrypted under the secret key.
    pub const AIRDCPP_URL: &str = "airdcpp_url";
    pub const AIRDCPP_USERNAME: &str = "airdcpp_username";
    pub const AIRDCPP_PASSWORD: &str = "airdcpp_password";
    /// Optional dedicated Navidrome admin service account (username + encrypted password)
    /// used for scans, per-user library management, and DeleteGuard user listing while
    /// household listeners stay non-admins in Navidrome.
    pub const NAVIDROME_ADMIN_USERNAME: &str = "navidrome_admin_username";
    pub const NAVIDROME_ADMIN_PASSWORD: &str = "navidrome_admin_password";
    /// VAPID P-256 keypair for Web Push (RFC 8292). The private key (PKCS#8 PEM) is
    /// encrypted under the current SECRET_KEY via `crate::crypto::encrypt`.
    pub const WEB_PUSH_VAPID_PRIVATE_KEY: &str = "web_push_vapid_private_key";
    pub const WEB_PUSH_VAPID_PUBLIC_KEY: &str = "web_push_vapid_public_key";

    /// The key that holds `"true"` while an admin has the backend `id` turned on.
    pub fn backend_enabled(id: &str) -> String {
        format!("{id}_enabled")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct AppConfig {
    pub key: String,
    pub value: String,
}

#[cfg(feature = "server")]
impl AppConfig {
    pub async fn get(key: &str) -> Result<Option<String>, String> {
        Self::get_in(&*DB, key).await
    }

    pub async fn get_in<'e>(
        db: impl Executor<'e, Database = Sqlite>,
        key: &str,
    ) -> Result<Option<String>, String> {
        let row = sqlx::query_as::<_, Self>("SELECT * FROM app_config WHERE key = ?")
            .bind(key)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;

        Ok(row.map(|r| r.value))
    }

    pub async fn set(key: &str, value: &str) -> Result<(), String> {
        Self::set_in(&*DB, key, value).await
    }

    pub async fn set_in<'e>(
        db: impl Executor<'e, Database = Sqlite>,
        key: &str,
        value: &str,
    ) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO app_config (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value"
        )
        .bind(key)
        .bind(value)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;

        Ok(())
    }

    pub async fn delete(key: &str) -> Result<(), String> {
        Self::delete_in(&*DB, key).await
    }

    pub async fn delete_in<'e>(
        db: impl Executor<'e, Database = Sqlite>,
        key: &str,
    ) -> Result<(), String> {
        sqlx::query("DELETE FROM app_config WHERE key = ?")
            .bind(key)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;

        Ok(())
    }

    pub async fn get_all() -> Result<Vec<Self>, String> {
        sqlx::query_as::<_, Self>("SELECT * FROM app_config ORDER BY key")
            .fetch_all(&*DB)
            .await
            .map_err(|e| e.to_string())
    }
}
