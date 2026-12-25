//! The bundled owner has a single password. Change it as the listener, never
//! with the generated service account, then refresh Soulbeet's offline login.
use super::{evict_navidrome_client, refusal_error, server_error, ServerFnError, CONFIG};
use crate::models::{app_config::AppConfig, user::User};
use crate::secret_key::SecretKey;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::time::Duration;

pub(super) async fn managed(db: &SqlitePool, id: &str) -> Result<bool, ServerFnError> {
    Ok(AppConfig::get_in(db, "setup_owner_id")
        .await
        .map_err(server_error)?
        .as_deref()
        == Some(id))
}

fn unavailable() -> ServerFnError {
    refusal_error("Could not change your password in Navidrome. Try again when it is available.")
}

pub(super) async fn change(
    db: &SqlitePool,
    user: &User,
    current: &str,
    password: &str,
) -> Result<(), ServerFnError> {
    if !crate::first_owner::bundled_navidrome() {
        return Err(unavailable());
    }
    let url = CONFIG.navidrome_url().ok_or_else(unavailable)?;
    change_in(
        db,
        crate::secret_key::current(),
        url,
        user,
        current,
        password,
    )
    .await
}

async fn change_in(
    db: &SqlitePool,
    key: &SecretKey,
    url: &str,
    user: &User,
    current: &str,
    password: &str,
) -> Result<(), ServerFnError> {
    if password.trim().is_empty() || password == "admin" {
        return Err(refusal_error(
            "Choose a password other than the default one.",
        ));
    }
    let encrypted = crate::crypto::encrypt(key, password).map_err(server_error)?;
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| unavailable())?;

    // Check the version again before touching Navidrome. Two simultaneous
    // submissions can both have proved the previous password.
    static CHANGE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = CHANGE.lock().await;
    let account = User::find_by_id_in(db, &user.id)
        .await
        .map_err(server_error)?
        .ok_or_else(unavailable)?;
    if account.username != user.username
        || account.credentials_version != user.credentials_version
        || account.navidrome_token.is_none()
        || !managed(db, &user.id).await?
    {
        return Err(unavailable());
    }

    let listener = login(&client, url, &user.username, current).await?;
    let endpoint = format!("{url}/api/user/{}", listener.id);
    let auth = format!("Bearer {}", listener.token);
    // Navidrome's native user editor replaces the whole record, including
    // name, email and scrobbling preferences. Round-trip its current fields.
    let mut profile = client
        .get(&endpoint)
        .header("x-nd-authorization", &auth)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| unavailable())?
        .json::<Value>()
        .await
        .map_err(|_| unavailable())?;
    if profile["id"] != listener.id
        || profile["userName"] != user.username
        || profile["isAdmin"] != false
    {
        return Err(unavailable());
    }
    profile["currentPassword"] = json!(current);
    profile["password"] = json!(password);
    let changed = client
        .put(endpoint)
        .header("x-nd-authorization", auth)
        .json(&profile)
        .send()
        .await;
    match changed {
        Ok(response) if response.status().is_success() => {}
        Ok(_) => return Err(unavailable()),
        // The reply may have been lost after Navidrome saved the new password.
        Err(_) => {
            if login(&client, url, &user.username, password).await?.id != listener.id {
                return Err(unavailable());
            }
        }
    }

    let stored = User::update_managed_password_in(db, user, password, &encrypted).await;
    evict_navidrome_client(&user.id).await;
    stored.map_err(server_error)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listener {
    id: String,
    username: String,
    is_admin: bool,
    token: String,
}

async fn login(
    client: &Client,
    url: &str,
    username: &str,
    password: &str,
) -> Result<Listener, ServerFnError> {
    let listener = client
        .post(format!("{url}/auth/login"))
        .json(&json!({"username": username, "password": password}))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| unavailable())?
        .json::<Listener>()
        .await
        .map_err(|_| unavailable())?;
    if listener.username != username
        || listener.is_admin
        || listener.token.is_empty()
        || listener.id.is_empty()
        || !listener.id.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(unavailable());
    }
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Role, UserCtx};
    use crate::db::test_db;
    use crate::test_navidrome::NavidromeStub;

    const SESSION: &str = r#"{"id":"u","username":"alice","isAdmin":false,"token":"jwt"}"#;
    const PROFILE: &str = r#"{"id":"u","userName":"alice","name":"Alice","email":"a@example.invalid","isAdmin":false,"libraries":[{"id":2}]}"#;

    async fn owner() -> (SqlitePool, SecretKey, User) {
        let db = test_db::migrated().await;
        let key = SecretKey::new("x".repeat(32));
        let user = User::create_in(&db, "alice", "initial").await.unwrap();
        User::set_role_in(&db, &user.id, Role::Admin).await.unwrap();
        User::link_navidrome_in(&db, &user.id, "old", "connected")
            .await
            .unwrap();
        AppConfig::set_in(&db, "setup_owner_id", &user.id)
            .await
            .unwrap();
        let owner = User::find_by_id_in(&db, &user.id).await.unwrap().unwrap();
        (db, key, owner)
    }

    #[tokio::test]
    async fn owner_password_updates_listener_and_offline_login_together() {
        let (db, key, user) = owner().await;
        let stub = NavidromeStub::start();
        stub.answer("/auth/login", &[SESSION]);
        stub.answer("/api/user/u", &[PROFILE]);
        change_in(&db, &key, &stub.url, &user, "initial", "replacement")
            .await
            .unwrap();
        let fresh = User::find_by_id_in(&db, &user.id).await.unwrap().unwrap();
        assert_eq!(fresh.credentials_version, user.credentials_version + 1);
        assert!(fresh.password_matches("replacement"));
        assert!(!fresh.password_matches("initial"));
        assert_eq!(
            crate::crypto::decrypt(&key, fresh.navidrome_token.as_deref().unwrap()).unwrap(),
            "replacement"
        );
        let mut submitted: Value = serde_json::from_str(&stub.posted("/api/user/u")[1]).unwrap();
        let record = submitted.as_object_mut().unwrap();
        assert_eq!(record.remove("currentPassword"), Some(json!("initial")));
        assert_eq!(record.remove("password"), Some(json!("replacement")));
        assert_eq!(submitted, serde_json::from_str::<Value>(PROFILE).unwrap());

        // A second submission that proved the old password before this change.
        assert!(change_in(&db, &key, &stub.url, &user, "initial", "stale")
            .await
            .is_err());
        assert_eq!(stub.asked(), ["/auth/login", "/api/user/u", "/api/user/u"]);
    }

    #[tokio::test]
    async fn owner_password_never_updates_another_listener_or_only_the_local_copy() {
        let (db, key, user) = owner().await;
        for (profile, calls) in [
            (PROFILE.replace("alice", "bob"), 2),
            (PROFILE.replace("false", "true"), 2),
            (PROFILE.replace("\"u\"", "\"b\""), 2),
            (PROFILE.to_string(), 3),
        ] {
            let stub = NavidromeStub::start();
            stub.answer("/auth/login", &[SESSION]);
            stub.answer_with_status("/api/user/u", &[(200, &profile), (403, "")]);
            assert!(
                change_in(&db, &key, &stub.url, &user, "initial", "replacement")
                    .await
                    .is_err()
            );
            assert_eq!(stub.asked().len(), calls);
        }
        let other = UserCtx {
            user_id: "other".into(),
            username: "other".into(),
            role: Role::Admin,
        };
        assert!(
            super::super::set_user_password_in(&db, &other, &user.id, "replacement")
                .await
                .is_err()
        );
        let fresh = User::find_by_id_in(&db, &user.id).await.unwrap().unwrap();
        assert_eq!(fresh.credentials_version, user.credentials_version);
        assert_eq!(fresh.navidrome_token, user.navidrome_token);
        assert!(fresh.password_matches("initial"));
    }
}
