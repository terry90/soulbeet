//! Claim a new Compose installation. Existing databases have no pending
//! marker, including ones whose administrator still has the default password.
use dioxus::prelude::*;

#[cfg(feature = "server")]
use crate::db::DB;
#[cfg(feature = "server")]
use axum::http::{HeaderMap, Uri};

#[get("/api/setup/owner")]
pub async fn first_owner_pending() -> Result<bool, ServerFnError> {
    pending_in(&DB).await.map_err(super::server_error)
}

#[post("/api/setup/owner", headers: HeaderMap, uri: Uri)]
pub async fn create_first_owner(username: String, password: String) -> Result<(), ServerFnError> {
    use crate::config::CONFIG;
    use crate::core::index::ServerNavidrome;

    crate::csrf::check_origin(&headers, &uri)
        .map_err(|_| super::forbidden_error(crate::csrf::REFUSAL))?;
    if !pending_in(&DB).await.map_err(super::server_error)? {
        return Err(super::refusal_error(setup::CLAIMED));
    }
    if !bundled_navidrome() {
        return Err(super::refusal_error(setup::EXISTING));
    }
    super::auth::check_register_rate_limit()?;
    // Serialize the HTTP steps, without holding a SQLite transaction over I/O.
    static CLAIM: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _claim = CLAIM
        .try_lock()
        .map_err(|_| super::refusal_error(setup::UNAVAILABLE))?;
    setup::claim(
        &DB,
        crate::secret_key::current(),
        setup::BUNDLED_URL,
        &ServerNavidrome,
        CONFIG.navidrome_music_path(),
        username.trim(),
        &password,
    )
    .await
    .map_err(super::refusal_error)?;
    super::auth::name_taken_by_account(username.trim());
    Ok(())
}

#[cfg(feature = "server")]
pub(super) async fn require_initialized() -> Result<(), ServerFnError> {
    if pending_in(&DB).await.map_err(super::server_error)? {
        return Err(super::forbidden_error(
            "Finish creating the owner account first.",
        ));
    }
    Ok(())
}

#[cfg(feature = "server")]
pub(crate) const OWNER_PENDING: &str = "setup_owner_pending";

#[cfg(feature = "server")]
pub(crate) async fn pending_in(db: &sqlx::SqlitePool) -> Result<bool, String> {
    crate::models::app_config::AppConfig::get_in(db, OWNER_PENDING)
        .await
        .map(|row| row.is_some())
}

#[cfg(feature = "server")]
fn bundled() -> bool {
    std::env::var("SOULBEET_BUNDLED").as_deref() == Ok("true")
}

#[cfg(feature = "server")]
pub(crate) fn bundled_navidrome() -> bool {
    bundled()
        && crate::config::CONFIG.navidrome_url() == Some(setup::BUNDLED_URL)
        && std::env::var("NAVIDROME_ADMIN_PASSWORD")
            .unwrap_or_default()
            .trim()
            .is_empty()
}

/// An explicit connection belongs to the operator, even in the bundled Compose file.
#[cfg(feature = "server")]
pub fn bundled_slskd() -> bool {
    bundled()
        && matches!(
            std::env::var("SLSKD_URL")
                .unwrap_or_default()
                .trim()
                .trim_end_matches('/'),
            "" | "http://slskd:5030"
        )
        && std::env::var("SLSKD_API_KEY")
            .unwrap_or_default()
            .trim()
            .is_empty()
}

#[cfg(feature = "server")]
mod setup {
    use super::OWNER_PENDING;
    use crate::core::{
        folders, index::NavidromeOf, navidrome_libraries::sync_all_user_libraries_in,
    };
    use crate::crypto;
    use crate::models::{
        app_config::{keys, AppConfig},
        folder_root::FolderRoot,
        user::User,
    };
    use crate::secret_key::SecretKey;
    use reqwest::{Client, StatusCode};
    use serde_json::json;
    use soulbeet::navidrome::models::NavidromeUserInfo;
    use sqlx::SqlitePool;
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };

    pub(super) const BUNDLED_URL: &str = "http://navidrome:4533";
    const SERVICE: &str = "soulbeet-service";
    pub(super) const CLAIMED: &str = "owner_claimed";
    const STORAGE: &str = "owner_storage";
    const OCCUPIED: &str = "owner_folder_occupied";
    pub(super) const UNAVAILABLE: &str = "owner_music_unavailable";
    pub(super) const EXISTING: &str = "owner_music_existing";

    fn validate(username: &str, password: &str) -> Result<(), &'static str> {
        if username.is_empty()
            || username.len() > 255
            || crate::core::soulseek_setup::reserved_segment(username)
            || username.eq_ignore_ascii_case(SERVICE)
            || folders::sanitize_folder_segment(username) != username
        {
            return Err("owner_invalid_username");
        }
        if password.trim().is_empty() || password == "admin" {
            return Err("owner_invalid_password");
        }
        Ok(())
    }

    /// Never adopt another listener's directory, even if the database is empty.
    async fn personal_path(db: &SqlitePool, username: &str) -> Result<PathBuf, &'static str> {
        let roots = FolderRoot::get_all_in(db).await.map_err(|_| STORAGE)?;
        let root = Path::new(&roots.first().ok_or(STORAGE)?.path);
        // Roots are stored canonical. Refuse a mount that has since been
        // replaced by a link, as well as a link at the listener's own path.
        if tokio::fs::canonicalize(root).await.map_err(|_| STORAGE)? != root {
            return Err(STORAGE);
        }
        let path = root.join(username);
        match tokio::fs::symlink_metadata(&path).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
            Ok(meta) if meta.is_dir() => {
                let mut entries = tokio::fs::read_dir(&path).await.map_err(|_| STORAGE)?;
                if entries.next_entry().await.map_err(|_| STORAGE)?.is_none() {
                    Ok(path)
                } else {
                    Err(OCCUPIED)
                }
            }
            _ => Err(STORAGE),
        }
    }

    // The local account reserves the claim across restarts. A lost HTTP
    // response can be retried only by the same person, with the same password.
    async fn reserve(
        db: &SqlitePool,
        key: &SecretKey,
        username: &str,
        password: &str,
    ) -> Result<(User, String), &'static str> {
        let mut tx = db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|_| STORAGE)?;
        if AppConfig::get_in(&mut *tx, OWNER_PENDING)
            .await
            .map_err(|_| STORAGE)?
            .as_deref()
            != Some("true")
        {
            return Err(CLAIMED);
        }
        let existing = sqlx::query_as::<_, User>("SELECT * FROM users LIMIT 2")
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| STORAGE)?;
        let (owner, service_password) = match existing.as_slice() {
            [] => {
                if AppConfig::get_in(&mut *tx, keys::NAVIDROME_ADMIN_USERNAME)
                    .await
                    .map_err(|_| STORAGE)?
                    .is_some()
                {
                    return Err(EXISTING);
                }
                let owner = User::create_in(&mut *tx, username, password)
                    .await
                    .map_err(|_| STORAGE)?;
                let secret = uuid::Uuid::new_v4().simple().to_string();
                let encrypted = crypto::encrypt(key, &secret).map_err(|_| STORAGE)?;
                // Never send a generated secret before it is durable.
                for (key, value) in [
                    (keys::NAVIDROME_ADMIN_USERNAME, SERVICE),
                    (keys::NAVIDROME_ADMIN_PASSWORD, encrypted.as_str()),
                    (
                        crate::services::NAVIDROME_ADMIN_ENV_BOOTSTRAPPED_KEY,
                        "true",
                    ),
                ] {
                    AppConfig::set_in(&mut *tx, key, value)
                        .await
                        .map_err(|_| STORAGE)?;
                }
                (owner, secret)
            }
            [owner]
                if owner.role.is_admin()
                    && owner.username == username
                    && owner.password_matches(password) =>
            {
                let encrypted = AppConfig::get_in(&mut *tx, keys::NAVIDROME_ADMIN_PASSWORD)
                    .await
                    .map_err(|_| STORAGE)?
                    .ok_or(STORAGE)?;
                (
                    owner.clone(),
                    crypto::decrypt(key, &encrypted).map_err(|_| STORAGE)?,
                )
            }
            // The pending marker is still set, so keep the setup form
            // available. Sending this person to sign-in would lock them out.
            _ => return Err(UNAVAILABLE),
        };
        tx.commit().await.map_err(|_| STORAGE)?;
        Ok((owner, service_password))
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Session {
        token: String,
        username: String,
        is_admin: bool,
    }

    // Only the generated service account administers Navidrome. The owner
    // listens as a regular user so future household libraries stay private.
    async fn provision(
        client: &Client,
        url: &str,
        secret: &str,
        username: &str,
        password: &str,
    ) -> Result<(), &'static str> {
        let creds = json!({"username": SERVICE, "password": secret});
        // Compose may have started Navidrome moments ago. Only retry
        // connection failures here, never a rejected request.
        let create = || {
            client
                .post(format!("{url}/auth/createAdmin"))
                .json(&creds)
                .send()
        };
        let mut result = create().await;
        for delay in [250, 750, 2000] {
            if !result.as_ref().is_err_and(|e| e.is_connect()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(delay)).await;
            result = create().await;
        }
        let mut response = result.map_err(|_| UNAVAILABLE)?;
        if response.status() == StatusCode::FORBIDDEN {
            // Already created (possibly by an interrupted request). Require
            // proof that it was *our* admin before touching any listeners.
            response = client
                .post(format!("{url}/auth/login"))
                .json(&creds)
                .send()
                .await
                .map_err(|_| UNAVAILABLE)?;
            if response.status() == StatusCode::UNAUTHORIZED {
                return Err(EXISTING);
            }
        }
        let session = response
            .error_for_status()
            .map_err(|_| UNAVAILABLE)?
            .json::<Session>()
            .await
            .map_err(|_| UNAVAILABLE)?;
        if !session.is_admin || session.username != SERVICE || session.token.is_empty() {
            return Err(EXISTING);
        }
        let auth = format!("Bearer {}", session.token);
        let users_url = format!("{url}/api/user");
        let users = client
            .get(&users_url)
            .header("x-nd-authorization", &auth)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| UNAVAILABLE)?
            .json::<Vec<NavidromeUserInfo>>()
            .await
            .map_err(|_| UNAVAILABLE)?;
        if let Some(listener) = users
            .iter()
            .find(|u| u.user_name.eq_ignore_ascii_case(username))
        {
            if listener.is_admin || listener.user_name != username {
                return Err(EXISTING);
            }
        } else {
            let listener = json!({
                "userName": username, "name": username,
                "password": password, "isAdmin": false
            });
            client
                .post(&users_url)
                .header("x-nd-authorization", &auth)
                .json(&listener)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|_| UNAVAILABLE)?;
        }
        soulbeet::NavidromeClientBuilder::new()
            .base_url(url)
            .username(username)
            .password(password)
            .build()
            .map_err(|_| UNAVAILABLE)?
            .ping()
            .await
            .map_err(|_| UNAVAILABLE)
    }

    pub(super) async fn claim(
        db: &SqlitePool,
        key: &SecretKey,
        url: &str,
        navi: &dyn NavidromeOf,
        music: Option<&Path>,
        username: &str,
        password: &str,
    ) -> Result<(), &'static str> {
        validate(username, password)?;
        let path = personal_path(db, username).await?;
        let (owner, secret) = reserve(db, key, username, password).await?;
        let folder = folders::ensure_user_folder_in(db, &owner)
            .await
            .ok_or(STORAGE)?;
        if Path::new(&folder.path) != path || personal_path(db, username).await? != path {
            return Err(STORAGE);
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| UNAVAILABLE)?;
        provision(&client, url, &secret, username, password).await?;
        let encrypted = crypto::encrypt(key, password).map_err(|_| STORAGE)?;
        User::update_navidrome_token_in(
            db,
            &owner.id,
            Some(&encrypted),
            shared::system::NavidromeStatus::Connected.as_str(),
        )
        .await
        .map_err(|_| STORAGE)?;
        let report = sync_all_user_libraries_in(db, navi, music).await;
        let library = report
            .entries
            .iter()
            .find(|entry| entry.user_id == owner.id)
            .and_then(|entry| entry.navidrome_library_id)
            .ok_or(UNAVAILABLE)?;
        let (_, admin) = navi
            .navidrome_admin()
            .await
            .map_err(|_| UNAVAILABLE)?
            .filter(|(name, _)| name == SERVICE)
            .ok_or(UNAVAILABLE)?;
        let users = admin
            .list_users_full()
            .await
            .map_err(|_| UNAVAILABLE)?
            .ok_or(UNAVAILABLE)?;
        if !users.iter().any(|u| {
            u.user_name == username
                && !u.is_admin
                && u.libraries.len() == 1
                && u.has_library_access(library)
        }) {
            return Err(UNAVAILABLE);
        }
        admin.start_scan().await.map_err(|_| UNAVAILABLE)?;
        let mut tx = db.begin().await.map_err(|_| STORAGE)?;
        AppConfig::set_in(&mut *tx, "setup_owner_id", &owner.id)
            .await
            .map_err(|_| STORAGE)?;
        AppConfig::delete_in(&mut *tx, OWNER_PENDING)
            .await
            .map_err(|_| STORAGE)?;
        tx.commit().await.map_err(|_| STORAGE)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::db::{migrate_install, test_db};
        use crate::first_owner::pending_in;
        use crate::services::NavidromeLookupError;
        use crate::test_navidrome::NavidromeStub;
        use soulbeet::NavidromeClient;
        use std::sync::Arc;

        struct TestService<'a> {
            db: &'a SqlitePool,
            key: &'a SecretKey,
            url: &'a str,
        }

        #[async_trait::async_trait]
        impl NavidromeOf for TestService<'_> {
            async fn navidrome_of(
                &self,
                _: &crate::auth::UserId,
            ) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
                panic!("the owner must not be used as Navidrome admin")
            }
            async fn navidrome_admin(
                &self,
            ) -> Result<Option<(String, Arc<NavidromeClient>)>, NavidromeLookupError> {
                Ok(crate::services::build_navidrome_admin_client_in(
                    self.db,
                    self.key,
                    Some(self.url),
                )
                .await?
                .map(|(name, client)| (name, Arc::new(client))))
            }
        }

        async fn fresh(bundled_slskd: bool) -> SqlitePool {
            let db = test_db::empty().await;
            migrate_install(
                &db,
                shared::changelog::running_version(),
                true,
                bundled_slskd,
            )
            .await
            .unwrap();
            db
        }

        #[tokio::test]
        async fn only_a_fresh_bundle_can_be_claimed() {
            let fresh = fresh(true).await;
            assert!(pending_in(&fresh).await.unwrap());
            assert!(User::get_all_in(&fresh).await.unwrap().is_empty());
            for (key, value) in [
                ("setup_bundled", "true"),
                ("setup_sources_pending", "true"),
                ("slskd_enabled", "false"),
            ] {
                assert_eq!(
                    AppConfig::get_in(&fresh, key).await.unwrap().as_deref(),
                    Some(value)
                );
            }

            let existing = test_db::migrated().await;
            let listener = User::create_in(&existing, "carol", "pw").await.unwrap();
            AppConfig::set_in(&existing, "slskd_enabled", "true")
                .await
                .unwrap();
            for _ in 0..2 {
                migrate_install(&existing, shared::changelog::running_version(), true, true)
                    .await
                    .unwrap();
            }
            assert!(!pending_in(&existing).await.unwrap());
            let users = User::get_all_in(&existing).await.unwrap();
            assert!(users
                .iter()
                .any(|u| u.id == crate::security::SEEDED_ADMIN_ID));
            assert!(users
                .iter()
                .any(|u| u.id == listener.id && u.password_matches("pw")));
            assert_eq!(
                AppConfig::get_in(&existing, "slskd_enabled")
                    .await
                    .unwrap()
                    .as_deref(),
                Some("true")
            );
            assert!(AppConfig::get_in(&existing, "setup_bundled")
                .await
                .unwrap()
                .is_none());
        }

        #[tokio::test]
        async fn explicit_slskd_connection_stays_untouched() {
            let db = fresh(false).await;
            assert!(pending_in(&db).await.unwrap());
            for key in ["slskd_enabled", "setup_sources_pending", "setup_bundled"] {
                assert!(AppConfig::get_in(&db, key).await.unwrap().is_none());
            }
        }

        #[tokio::test]
        async fn restart_during_migration_still_retires_the_seeded_administrator() {
            let db = test_db::empty().await;
            sqlx::query(include_str!(
                "../../migrations/20250201000001_app_config.sql"
            ))
            .execute(&db)
            .await
            .unwrap();
            AppConfig::set_in(&db, OWNER_PENDING, "seeding")
                .await
                .unwrap();
            migrate_install(&db, shared::changelog::running_version(), false, false)
                .await
                .unwrap();
            assert_eq!(
                AppConfig::get_in(&db, OWNER_PENDING)
                    .await
                    .unwrap()
                    .as_deref(),
                Some("true")
            );
            assert!(User::get_all_in(&db).await.unwrap().is_empty());
        }

        #[tokio::test]
        async fn user_input_cannot_select_an_existing_library_or_escape_the_root() {
            for name in [
                "",
                "a/b",
                "a\\b",
                "a..b",
                ".hidden",
                "_default",
                "x\ny",
                "DISCOVERY",
                "Downloads",
                "Incomplete",
                SERVICE,
            ] {
                assert_eq!(validate(name, "pw"), Err("owner_invalid_username"));
            }
            assert_eq!(validate("alice", "admin"), Err("owner_invalid_password"));
            let db = fresh(true).await;
            let root = tempfile::tempdir().unwrap();
            FolderRoot::add_in(&db, root.path().to_str().unwrap())
                .await
                .unwrap();
            let private = root.path().join("private");
            std::fs::create_dir(&private).unwrap();
            std::fs::write(private.join("track.flac"), []).unwrap();
            assert_eq!(personal_path(&db, "private").await, Err(OCCUPIED));
            assert!(User::get_all_in(&db).await.unwrap().is_empty());
            assert_eq!(personal_path(&db, "new").await.unwrap(), root.path().join("new"));
            #[cfg(unix)]
            {
                let elsewhere = tempfile::tempdir().unwrap();
                std::os::unix::fs::symlink(elsewhere.path(), root.path().join("alice")).unwrap();
                assert_eq!(personal_path(&db, "alice").await, Err(STORAGE));
            }
        }

        #[tokio::test]
        async fn one_reservation_survives_races_and_never_takes_over_an_existing_server() {
            let dir = tempfile::tempdir().unwrap();
            let options = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(dir.path().join("claims.db"))
                .create_if_missing(true);
            let db = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(2)
                .connect_with(options)
                .await
                .unwrap();
            migrate_install(&db, shared::changelog::running_version(), true, true)
                .await
                .unwrap();
            let key = SecretKey::new("x".repeat(32));
            let (alice, bob) = tokio::join!(
                reserve(&db, &key, "alice", "pw"),
                reserve(&db, &key, "bob", "pw")
            );
            assert_ne!(alice.is_ok(), bob.is_ok());
            let (owner, secret) = alice.or(bob).unwrap();
            assert_eq!(
                reserve(&db, &key, &owner.username, "other").await.err(),
                Some(UNAVAILABLE)
            );
            let stub = NavidromeStub::start();
            stub.answer_with_status("/auth/createAdmin", &[(403, "")]);
            stub.answer_with_status("/auth/login", &[(401, "")]);
            let result = provision(&Client::new(), &stub.url, &secret, &owner.username, "pw").await;
            assert_eq!(result, Err(EXISTING));
            assert_eq!(stub.asked(), ["/auth/createAdmin", "/auth/login"]);
            assert!(pending_in(&db).await.unwrap());
        }

        #[tokio::test]
        async fn retry_links_a_private_listener_and_starts_a_scan_before_opening_sign_in() {
            let db = fresh(true).await;
            let root = tempfile::tempdir().unwrap();
            FolderRoot::add_in(&db, root.path().to_str().unwrap())
                .await
                .unwrap();
            std::fs::create_dir(root.path().join("_default")).unwrap();
            let key = SecretKey::new("x".repeat(32));
            let stub = NavidromeStub::start();
            let navi = TestService {
                db: &db,
                key: &key,
                url: &stub.url,
            };
            let session = r#"{"token":"jwt","username":"soulbeet-service","isAdmin":true}"#;
            stub.answer_with_status("/auth/createAdmin", &[(200, session), (403, "")]);
            stub.answer("/auth/login", &[session]);
            let listener =
                r#"[{"id":"u","userName":"alice","isAdmin":false,"libraries":[{"id":1}]}]"#;
            let ready = r#"[{"id":"u","userName":"alice","isAdmin":false,"libraries":[{"id":2}]}]"#;
            stub.answer("/api/user", &["[]", "{}", listener, listener, ready]);
            stub.answer("/api/user/u/library", &[r#"[{"id":2}]"#]);
            stub.answer_with_status("/rest/ping", &[(503, ""), (200, crate::test_navidrome::OK)]);
            let default =
                r#"[{"id":1,"name":"Music","path":"/music/_default","defaultNewUsers":true}]"#;
            stub.answer("/api/library", &[default, r#"{"id":"2"}"#]);
            stub.answer(
                "/api/library/2",
                &[r#"{"id":2,"name":"alice","path":"/music/alice","defaultNewUsers":false}"#],
            );
            let attempt = || {
                claim(
                    &db,
                    &key,
                    &stub.url,
                    &navi,
                    Some(root.path()),
                    "alice",
                    "pw",
                )
            };
            assert_eq!(attempt().await, Err(UNAVAILABLE));
            assert!(pending_in(&db).await.unwrap());
            let initial = AppConfig::get_in(&db, keys::NAVIDROME_ADMIN_PASSWORD)
                .await
                .unwrap()
                .unwrap();
            assert_ne!(crypto::decrypt(&key, &initial).unwrap(), "pw");
            attempt().await.unwrap();
            migrate_install(&db, shared::changelog::running_version(), true, true)
                .await
                .unwrap();
            assert!(!pending_in(&db).await.unwrap());
            assert_eq!(attempt().await, Err(CLAIMED));
            let users = User::get_all_in(&db).await.unwrap();
            assert_eq!(users.len(), 1);
            let owner = &users[0];
            assert!(owner.role.is_admin() && owner.password_matches("pw"));
            assert_eq!(
                crypto::decrypt(&key, owner.navidrome_token.as_ref().unwrap()).unwrap(),
                "pw"
            );
            assert_eq!(
                AppConfig::get_in(&db, "setup_owner_id")
                    .await
                    .unwrap()
                    .as_ref(),
                Some(&owner.id)
            );
            assert_eq!(
                AppConfig::get_in(&db, keys::NAVIDROME_ADMIN_PASSWORD)
                    .await
                    .unwrap(),
                Some(initial)
            );
            assert!(root.path().join("alice").is_dir());
            assert!(stub
                .asked()
                .iter()
                .any(|path| path == "/api/user/u/library"));
            assert!(stub.asked().iter().any(|path| path == "/rest/startScan"));
            let requests: Vec<_> = stub
                .posted("/api/user")
                .into_iter()
                .filter(|body| !body.is_empty())
                .collect();
            assert_eq!(requests.len(), 1);
            let listener: serde_json::Value = serde_json::from_str(&requests[0]).unwrap();
            assert_eq!(listener["isAdmin"], false);
        }
    }
}
