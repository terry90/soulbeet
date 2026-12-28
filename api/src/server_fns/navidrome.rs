use dioxus::prelude::*;
use shared::navidrome::{
    BlockedDeletion, DeletionReview, LibrarySongsPage, LibrarySongsQuery, LibraryStats, SyncResult,
    UnreadableListener,
};

#[cfg(feature = "server")]
use super::{failure_error, server_error};
#[cfg(feature = "server")]
use crate::core::database_failure;
#[cfg(feature = "server")]
use crate::core::index::ServerNavidrome;
#[cfg(feature = "server")]
use crate::core::library;
#[cfg(feature = "server")]
use crate::core::ratings::{self, AutoDeletePermit};
#[cfg(feature = "server")]
use crate::models::deletion_block::DeletionBlockRow;
#[cfg(feature = "server")]
use crate::models::deletion_review::DeletionReviewRow;
#[cfg(feature = "server")]
use crate::models::navidrome_read_failure::NavidromeReadFailureRow;
#[cfg(feature = "server")]
use crate::{AdminSession, AuthSession};
#[cfg(feature = "server")]
use shared::failure::Stage;

#[post("/api/navidrome/sync-ratings", auth: AuthSession)]
pub async fn sync_ratings() -> Result<SyncResult, ServerFnError> {
    let report =
        (ratings::sync(&auth.0, AutoDeletePermit::Allowed).await).map_err(failure_error)?;
    // SyncResult has no room for it, and a sync whose kept tracks Settings does not list did
    // not succeed.
    match report.kept_not_stored {
        Some(f) => Err(failure_error(f)),
        None => Ok(report.counts()),
    }
}

#[get("/api/navidrome/deletion-history", auth: AuthSession)]
pub async fn get_deletion_history() -> Result<Vec<DeletionReview>, ServerFnError> {
    DeletionReviewRow::history(&auth.0.user_id, 50)
        .await
        .map_err(server_error)
}

/// The tracks auto-delete kept at the caller's last rating sync, and why.
#[get("/api/navidrome/deletion-blocks", auth: AuthSession)]
pub async fn get_deletion_blocks() -> Result<Vec<BlockedDeletion>, ServerFnError> {
    DeletionBlockRow::for_user_in(&crate::db::DB, &auth.0.user_id)
        .await
        .map_err(|e| failure_error(database_failure(Stage::Delete, e)))
}

/// The accounts the delete guard cannot read, which keeps every file they might have rated.
#[get("/api/navidrome/unreadable-listeners", _: AdminSession)]
pub async fn get_unreadable_listeners() -> Result<Vec<UnreadableListener>, ServerFnError> {
    NavidromeReadFailureRow::all_in(&crate::db::DB)
        .await
        .map_err(|e| failure_error(database_failure(Stage::Delete, e)))
}

/// Why NAVIDROME_MUSIC_PATH keeps deletions in Navidrome's default library from finding their
/// files, when it does.
#[get("/api/navidrome/music-path-problem", _: AdminSession)]
pub async fn get_navidrome_music_path_problem() -> Result<Option<String>, ServerFnError> {
    Ok(crate::config::CONFIG.navidrome_music_path_problem())
}

#[get("/api/navidrome/library-stats", auth: AuthSession)]
pub async fn get_library_stats() -> Result<LibraryStats, ServerFnError> {
    let client = library::navidrome_for(&ServerNavidrome, &auth.0, Stage::LibraryCheck)
        .await
        .map_err(failure_error)?;
    library::stats(&client).await.map_err(failure_error)
}

#[post("/api/navidrome/library-songs", auth: AuthSession)]
pub async fn get_library_songs(query: LibrarySongsQuery) -> Result<LibrarySongsPage, ServerFnError> {
    let client = library::navidrome_for(&ServerNavidrome, &auth.0, Stage::LibraryCheck)
        .await
        .map_err(failure_error)?;
    client
        .query_library_songs(&query)
        .await
        .map_err(|e| failure_error(library::navidrome_failure(Stage::LibraryCheck, &e)))
}

/// Configured dedicated Navidrome admin service account (never includes the password).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NavidromeAdminSettings {
    pub username: String,
    pub has_password: bool,
}

/// Payload for saving or clearing the dedicated Navidrome admin service account.
/// An empty `username` clears both username and password; `password: None` preserves the
/// stored encrypted password when updating the username.
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NavidromeAdminSettingsUpdate {
    pub username: String,
    pub password: Option<String>,
}

impl std::fmt::Debug for NavidromeAdminSettingsUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NavidromeAdminSettingsUpdate")
            .field("username", &self.username)
            .field("password_given", &self.password.is_some())
            .finish()
    }
}

/// Verification result for the configured Navidrome admin service account.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NavidromeAdminCheckReport {
    pub ok: bool,
    pub username: String,
    pub is_admin: bool,
    pub library_count: Option<usize>,
    pub message: String,
}

#[get("/api/admin/navidrome/service-account", _: AdminSession)]
pub async fn get_navidrome_admin_settings() -> Result<NavidromeAdminSettings, ServerFnError> {
    crate::services::bootstrap_navidrome_admin_from_env().await;
    stored_admin::read_in(&crate::db::DB)
        .await
        .map_err(failure_error)
}

#[post("/api/admin/navidrome/service-account", _: AdminSession)]
pub async fn update_navidrome_admin_settings(
    update: NavidromeAdminSettingsUpdate,
) -> Result<NavidromeAdminSettings, ServerFnError> {
    if crate::models::app_config::AppConfig::get("setup_owner_id")
        .await
        .map_err(super::server_error)?
        .is_some()
    {
        return Err(super::refusal_error("Soulbeet manages this music server account."));
    }
    stored_admin::store_in(&crate::db::DB, crate::secret_key::current(), &update)
        .await
        .map_err(failure_error)?;
    crate::services::evict_navidrome_admin_client().await;
    let settings = stored_admin::read_in(&crate::db::DB)
        .await
        .map_err(failure_error)?;
    if !settings.username.is_empty() && settings.has_password {
        crate::core::navidrome_libraries::request_library_sync();
    }
    Ok(settings)
}

#[post("/api/admin/navidrome/service-account/check", _: AdminSession)]
pub async fn check_navidrome_admin() -> Result<NavidromeAdminCheckReport, ServerFnError> {
    let Some((username, client)) = crate::services::navidrome_admin_client()
        .await
        .map_err(|e| failure_error(e.failure(Stage::Input, e.to_string())))?
    else {
        return Ok(NavidromeAdminCheckReport {
            ok: false,
            username: String::new(),
            is_admin: false,
            library_count: None,
            message: "No Navidrome admin service account is configured.".to_string(),
        });
    };

    let own = client
        .get_own_user()
        .await
        .map_err(|e| failure_error(library::navidrome_failure(Stage::Input, &e)))?;
    let libs = client
        .list_libraries()
        .await
        .map_err(|e| failure_error(library::navidrome_failure(Stage::Input, &e)))?;

    let is_admin = own.admin_role;
    let library_count = libs.as_ref().map(Vec::len);
    let ok = is_admin && library_count.is_some();

    if ok {
        crate::core::scan::SCAN_ROLES.learn(
            &crate::core::scan::service_admin_user_id(),
            &client,
            true,
            std::time::Instant::now(),
        );
    }

    let message = if ok {
        let n = library_count.unwrap_or(0);
        format!(
            "Verified Navidrome admin '{}' (access to {} {}).",
            username,
            n,
            if n == 1 { "library" } else { "libraries" }
        )
    } else if !is_admin {
        format!(
            "Account '{}' signed in to Navidrome, but it does not have the Navidrome admin role.",
            username
        )
    } else {
        format!(
            "Account '{}' signed in, but Navidrome refused library listing (/api/library).",
            username
        )
    };

    Ok(NavidromeAdminCheckReport {
        ok,
        username,
        is_admin,
        library_count,
        message,
    })
}

#[cfg(feature = "server")]
pub(crate) mod stored_admin {
    use super::{NavidromeAdminSettings, NavidromeAdminSettingsUpdate};
    use crate::core::database_failure;
    use crate::models::app_config::{keys, AppConfig};
    use crate::secret_key::SecretKey;
    use shared::failure::{Failure, Stage};
    use sqlx::SqlitePool;

    pub(crate) async fn read_in(db: &SqlitePool) -> Result<NavidromeAdminSettings, Failure> {
        let username = AppConfig::get_in(db, keys::NAVIDROME_ADMIN_USERNAME)
            .await
            .map_err(|e| database_failure(Stage::Input, e))?
            .unwrap_or_default();
        let has_password = AppConfig::get_in(db, keys::NAVIDROME_ADMIN_PASSWORD)
            .await
            .map_err(|e| database_failure(Stage::Input, e))?
            .is_some_and(|v| !v.trim().is_empty());
        Ok(NavidromeAdminSettings {
            username,
            has_password,
        })
    }

    pub(crate) async fn store_in(
        db: &SqlitePool,
        key: &SecretKey,
        update: &NavidromeAdminSettingsUpdate,
    ) -> Result<(), Failure> {
        let stored = |e| database_failure(Stage::Input, e);
        let username = update.username.trim();
        let mut tx = db.begin().await.map_err(|e| stored(e.to_string()))?;
        if username.is_empty() {
            AppConfig::delete_in(&mut *tx, keys::NAVIDROME_ADMIN_USERNAME)
                .await
                .map_err(stored)?;
            AppConfig::delete_in(&mut *tx, keys::NAVIDROME_ADMIN_PASSWORD)
                .await
                .map_err(stored)?;
        } else {
            AppConfig::set_in(&mut *tx, keys::NAVIDROME_ADMIN_USERNAME, username)
                .await
                .map_err(stored)?;
            if let Some(password) = update.password.as_deref().filter(|p| !p.is_empty()) {
                let encrypted = crate::crypto::encrypt(key, password).map_err(stored)?;
                AppConfig::set_in(&mut *tx, keys::NAVIDROME_ADMIN_PASSWORD, &encrypted)
                    .await
                    .map_err(stored)?;
            }
        }
        AppConfig::set_in(
            &mut *tx,
            crate::services::NAVIDROME_ADMIN_ENV_BOOTSTRAPPED_KEY,
            "true",
        )
        .await
        .map_err(stored)?;
        tx.commit().await.map_err(|e| stored(e.to_string()))
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::stored_admin::{read_in, store_in};
    use super::*;
    use crate::db::test_db;
    use crate::models::app_config::{keys, AppConfig};
    use crate::secret_key::SecretKey;
    use crate::services::{
        bootstrap_navidrome_admin_from_env_in, build_navidrome_admin_client_in,
        passwords_under_current_key_in, NavidromeLookupError,
    };

    #[tokio::test]
    async fn service_admin_password_is_encrypted_redacted_kept_and_rotated() {
        let db = test_db::migrated().await;
        let old_key = SecretKey::new("o".repeat(40));
        let new_key = SecretKey::new("n".repeat(40));

        let update = NavidromeAdminSettingsUpdate {
            username: "nd-admin".into(),
            password: Some("super-secret-pw".into()),
        };
        assert!(!format!("{update:?}").contains("super-secret-pw"));

        store_in(&db, &old_key, &update).await.unwrap();
        let stored_cipher = AppConfig::get_in(&db, keys::NAVIDROME_ADMIN_PASSWORD)
            .await
            .unwrap()
            .unwrap();
        assert!(!stored_cipher.contains("super-secret-pw"));
        assert_eq!(
            crate::crypto::decrypt(&old_key, &stored_cipher).unwrap(),
            "super-secret-pw"
        );

        let shown = read_in(&db).await.unwrap();
        assert_eq!(
            shown,
            NavidromeAdminSettings {
                username: "nd-admin".into(),
                has_password: true,
            }
        );
        assert!(!serde_json::to_string(&shown)
            .unwrap()
            .contains("super-secret-pw"));

        // Updating username with password: None preserves the stored encrypted password.
        store_in(
            &db,
            &old_key,
            &NavidromeAdminSettingsUpdate {
                username: "nd-admin-2".into(),
                password: None,
            },
        )
        .await
        .unwrap();
        let (built_user, _client) =
            build_navidrome_admin_client_in(&db, &old_key, Some("http://127.0.0.1:4533"))
                .await
                .unwrap()
                .expect("client should build");
        assert_eq!(built_user, "nd-admin-2");

        // Wrong key reports PasswordUnreadable before key rotation.
        assert!(matches!(
            build_navidrome_admin_client_in(&db, &new_key, Some("http://127.0.0.1:4533")).await,
            Err(NavidromeLookupError::PasswordUnreadable)
        ));

        // Key rotation re-encrypts NAVIDROME_ADMIN_PASSWORD under the current key.
        let rotated = passwords_under_current_key_in(&db, &new_key, &[old_key])
            .await
            .unwrap();
        assert_eq!(rotated, 1);
        let (built_user, _client) =
            build_navidrome_admin_client_in(&db, &new_key, Some("http://127.0.0.1:4533"))
                .await
                .unwrap()
                .expect("client should build after key rotation");
        assert_eq!(built_user, "nd-admin-2");

        // Empty username clears both username and password.
        store_in(
            &db,
            &new_key,
            &NavidromeAdminSettingsUpdate {
                username: "   ".into(),
                password: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(read_in(&db).await.unwrap(), NavidromeAdminSettings::default());
        assert!(
            build_navidrome_admin_client_in(&db, &new_key, Some("http://127.0.0.1:4533"))
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn env_bootstrap_runs_once_and_does_not_repopulate_after_clear() {
        let db = test_db::migrated().await;
        let key = SecretKey::new("k".repeat(40));

        assert!(
            bootstrap_navidrome_admin_from_env_in(&db, &key, Some("svc-admin"), Some("pw123"))
                .await
                .unwrap()
        );
        assert_eq!(
            read_in(&db).await.unwrap(),
            NavidromeAdminSettings {
                username: "svc-admin".into(),
                has_password: true,
            }
        );

        // Clearing credentials sets the sentinel so env bootstrap will not overwrite user intent.
        store_in(
            &db,
            &key,
            &NavidromeAdminSettingsUpdate {
                username: String::new(),
                password: None,
            },
        )
        .await
        .unwrap();
        assert!(
            !bootstrap_navidrome_admin_from_env_in(&db, &key, Some("svc-admin"), Some("pw123"))
                .await
                .unwrap()
        );
        assert_eq!(read_in(&db).await.unwrap(), NavidromeAdminSettings::default());
    }
}
