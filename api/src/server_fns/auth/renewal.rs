//! An enrolled device proves possession of a separate secret after the access
//! cookie expires. Only refresh and logout accept that proof.
use crate::{
    auth::{self, Claims},
    oauth::secrets,
    secret_key::SecretKey,
    server_fns::{guard, server_error, unauthorized_error},
};
use axum::http::{HeaderMap, Uri};
use dioxus::prelude::ServerFnError;
use jsonwebtoken::{decode, DecodingKey, Validation};
use sqlx::SqlitePool;

pub(super) const RENEWAL: &str = "x-soulbeet-renewal";
const ENROLLMENT: &str = "x-soulbeet-enrollment";

/// A late enrollment cannot undo a concurrent sign-out or password change.
/// A second request with only the access token cannot retrieve or replace
/// a device's existing secret.
async fn enroll_in(
    db: &SqlitePool,
    claims: &Claims,
    pending: Option<&str>,
) -> Result<Option<String>, ServerFnError> {
    let secret = pending
        .map(str::to_owned)
        .unwrap_or_else(secrets::new_secret);
    let digest = secrets::hash(&secret);
    let inserted = sqlx::query(
        "INSERT INTO session_renewals (jti, user_id, credentials_version, secret_hash)
         SELECT ?, id, credentials_version, ? FROM users
         WHERE id = ? AND credentials_version = ?
           AND NOT EXISTS (SELECT 1 FROM revoked_sessions WHERE jti = ?)
         ON CONFLICT DO NOTHING",
    )
    .bind(&claims.jti)
    .bind(&digest)
    .bind(&claims.sub)
    .bind(claims.ver)
    .bind(&claims.jti)
    .execute(db)
    .await
    .map_err(server_error)?;
    if inserted.rows_affected() == 1 {
        return Ok(Some(secret));
    }
    if pending.is_none() {
        return Ok(None);
    }
    // A device can repeat enrollment after losing the first response only
    // with the same secret it saved before it sent the request.
    let matched: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM session_renewals
         WHERE jti = ? AND user_id = ? AND credentials_version = ? AND secret_hash = ?)",
    )
    .bind(&claims.jti)
    .bind(&claims.sub)
    .bind(claims.ver)
    .bind(digest)
    .fetch_one(db)
    .await
    .map_err(server_error)?;
    if !matched {
        return Err(unauthorized_error(guard::SESSION_STALE));
    }
    Ok(Some(secret))
}

/// The stored grant authenticates the request. The companion access token
/// may be expired but must still bear the current server's signature and
/// identify exactly that grant. It cannot authorize renewal on its own.
pub(super) async fn grant_in(
    db: &SqlitePool,
    key: &SecretKey,
    token: &str,
    headers: &HeaderMap,
) -> Result<Option<Claims>, ServerFnError> {
    let Some(secret) = headers
        .get(RENEWAL)
        .or_else(|| headers.get(ENROLLMENT))
        .and_then(|v| v.to_str().ok())
    else {
        return Ok(None);
    };
    let grant = sqlx::query_as::<_, (String, String, i64)>(
        "SELECT jti, user_id, credentials_version FROM session_renewals WHERE secret_hash = ?",
    )
    .bind(secrets::hash(secret))
    .fetch_optional(db)
    .await
    .map_err(server_error)?;
    let Some((jti, user_id, version)) = grant else {
        return Ok(None);
    };
    let mut validation = Validation::default();
    validation.validate_exp = false;
    let Ok(data) = decode::<Claims>(
        token,
        &DecodingKey::from_secret(key.as_bytes()),
        &validation,
    ) else {
        return Ok(None);
    };
    let claims = data.claims;
    Ok((claims.jti == jti && claims.sub == user_id && claims.ver == version).then_some(claims))
}

pub(super) async fn refresh_in(
    db: &SqlitePool,
    key: &SecretKey,
    token: Option<&str>,
    headers: &HeaderMap,
    uri: &Uri,
) -> Result<(String, Option<String>), ServerFnError> {
    let stale = || unauthorized_error(guard::SESSION_STALE);
    let token = token.ok_or_else(stale)?;
    let enroll = headers
        .get("x-soulbeet-session")
        .is_some_and(|v| v == "renewable");
    // A browser's ambient HttpOnly cookie cannot enroll a device.
    if enroll && guard::bearer_token(headers).as_deref() != Some(token) {
        return Err(stale());
    }
    let has_grant = headers.contains_key(RENEWAL);
    let pending = if let Some(value) = headers.get(ENROLLMENT) {
        let secret = value.to_str().map_err(|_| stale())?;
        if !enroll
            || has_grant
            || secret.len() != 64
            || !secret
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(stale());
        }
        Some(secret)
    } else {
        None
    };
    // A pending secret may already be registered if the client lost the
    // response. Only a live access token may create a new grant.
    let grant = grant_in(db, key, token, headers).await?;
    let registered = grant.is_some();
    let claims = match grant {
        Some(claims) => claims,
        None if has_grant => return Err(stale()),
        None => auth::verify_token(key, token).map_err(|_| stale())?,
    };
    guard::check_named_account(&claims.sub, headers, uri)?;
    let access = auth::sign_session(key, &claims.sub, claims.ver, claims.jti.clone())
        .map_err(server_error)?;
    guard::current_session(&claims, db)
        .await
        .and_then(|ctx| guard::require_password_set(ctx, crate::security::password_change_required))
        .map_err(|(status, message)| ServerFnError::ServerError {
            code: status.as_u16(),
            message,
            details: None,
        })?;
    let secret = if registered {
        pending.map(str::to_owned)
    } else if enroll {
        enroll_in(db, &claims, pending).await?
    } else {
        None
    };
    Ok((access, secret))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::test_db, models::user::User};
    use tower_cookies::Cookies;

    async fn grants(db: &SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM session_renewals")
            .fetch_one(db)
            .await
            .unwrap()
    }

    fn android(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
        headers.insert("x-soulbeet-session", "renewable".parse().unwrap());
        headers
    }

    fn expired_copy(key: &SecretKey, token: &str) -> String {
        let mut claims = auth::verify_token(key, token).unwrap();
        claims.iat = 1;
        claims.exp = 2;
        jsonwebtoken::encode(
            &jsonwebtoken::Header::default(),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(key.as_bytes()),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn session_renewal_survives_restart_and_a_long_absence() {
        let dir = tempfile::tempdir().unwrap();
        let db = test_db::migrated_file(dir.path()).await;
        let key = SecretKey::new("k".repeat(32));
        let user = User::create_in(&db, "ann", "pw").await.unwrap();
        let access = auth::create_token(&key, &user.id, 0).unwrap();
        let headers = android(&access);
        let uri = Uri::from_static("/api/auth/refresh");
        let (first, secret) = refresh_in(&db, &key, Some(&access), &headers, &uri)
            .await
            .unwrap();
        let secret =
            secret.expect("Android needs a renewal credential before the access token expires");
        let expired = expired_copy(&key, &first);
        db.close().await;

        let db = test_db::migrated_file(dir.path()).await;
        let mut headers = android(&expired);
        assert!(guard::load_session(Some(&expired), &db, &key)
            .await
            .is_err());
        assert!(refresh_in(&db, &key, Some(&expired), &headers, &uri)
            .await
            .is_err());
        headers.insert(RENEWAL, secret.parse().unwrap());
        // A lost response must not strand the device.
        for _ in 0..2 {
            let (renewed, _) = refresh_in(&db, &key, Some(&expired), &headers, &uri)
                .await
                .unwrap();
            let (ctx, claims) = guard::load_session_claims(Some(&renewed), &db, &key)
                .await
                .unwrap();
            assert_eq!(ctx.user_id, user.id);
            assert_eq!(claims.jti, auth::verify_token(&key, &access).unwrap().jti);
            assert_eq!(claims.exp - claims.iat, 30 * 24 * 60 * 60);
        }
    }

    #[tokio::test]
    async fn an_upgraded_cookie_can_refresh_but_only_its_bearer_can_enroll_once() {
        let migration = 20261231000003;
        let db = test_db::migrated_before(migration).await;
        let key = SecretKey::new("k".repeat(32));
        let user = User::create_in(&db, "ann", "pw").await.unwrap();
        let token = auth::create_token(&key, &user.id, 0).unwrap();
        test_db::apply_from(&db, migration).await;
        let uri = Uri::from_static("/api/auth/refresh");
        let mut headers = HeaderMap::new();
        let (web, grant) = refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .unwrap();
        assert!(grant.is_none());
        assert_eq!(
            guard::load_session(Some(&web), &db, &key)
                .await
                .unwrap()
                .user_id,
            user.id
        );
        headers.insert("x-soulbeet-session", "renewable".parse().unwrap());
        assert!(refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .is_err());
        assert_eq!(grants(&db).await, 0);
        let mut headers = android(&token);
        let (_, secret) = refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .unwrap();
        let (_, duplicate) = refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .unwrap();
        assert!(duplicate.is_none());
        assert_eq!(grants(&db).await, 1);
        let secret = secret.unwrap();
        let stored: String = sqlx::query_scalar("SELECT secret_hash FROM session_renewals")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(stored == secrets::hash(&secret));
        headers.insert(RENEWAL, secret.parse().unwrap());
        assert!(refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .is_ok());

        // An admin reset ends all copies of the old session, even an
        // enrollment which raced the reset using previously checked claims.
        let before = auth::verify_token(&key, &token).unwrap();
        User::reset_password_in(&db, &user.id, "changed")
            .await
            .unwrap();
        assert!(refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .is_err());
        assert!(enroll_in(&db, &before, None).await.unwrap().is_none());
        assert_eq!(grants(&db).await, 0);
        assert!(guard::load_session(Some(&web), &db, &key).await.is_err());
    }

    #[tokio::test]
    async fn only_the_same_enrollment_can_retry_a_lost_response() {
        let db = test_db::migrated().await;
        let key = SecretKey::new("k".repeat(32));
        let user = User::create_in(&db, "ann", "pw").await.unwrap();
        let token = auth::create_token(&key, &user.id, 0).unwrap();
        let uri = Uri::from_static("/api/auth/refresh");
        let mut headers = android(&token);
        let pending = "ab".repeat(32);
        for bad in ["bad".to_string(), pending.to_uppercase()] {
            headers.insert(ENROLLMENT, bad.parse().unwrap());
            assert!(refresh_in(&db, &key, Some(&token), &headers, &uri)
                .await
                .is_err());
        }
        assert_eq!(grants(&db).await, 0);
        headers.insert(ENROLLMENT, pending.parse().unwrap());
        for _ in 0..2 {
            let (_, answer) = refresh_in(&db, &key, Some(&token), &headers, &uri)
                .await
                .unwrap();
            assert!(answer.as_deref() == Some(pending.as_str()));
        }
        let expired = expired_copy(&key, &token);
        let mut retry = android(&expired);
        retry.insert(ENROLLMENT, pending.parse().unwrap());
        let (_, answer) = refresh_in(&db, &key, Some(&expired), &retry, &uri)
            .await
            .unwrap();
        assert!(answer.as_deref() == Some(pending.as_str()));
        retry.insert(ENROLLMENT, "cd".repeat(32).parse().unwrap());
        assert!(refresh_in(&db, &key, Some(&expired), &retry, &uri)
            .await
            .is_err());
        headers.insert(ENROLLMENT, "cd".repeat(32).parse().unwrap());
        assert!(refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .is_err());
        headers.remove(ENROLLMENT);
        headers.insert(RENEWAL, pending.parse().unwrap());
        assert!(refresh_in(&db, &key, Some(&token), &headers, &uri)
            .await
            .is_ok());
        assert_eq!(grants(&db).await, 1);
    }

    #[tokio::test]
    async fn a_grant_cannot_change_session_account_or_signing_key() {
        let db = test_db::migrated().await;
        let key = SecretKey::new("k".repeat(32));
        let user = User::create_in(&db, "ann", "pw").await.unwrap();
        let token = auth::create_token(&key, &user.id, 0).unwrap();
        let uri = Uri::from_static("/api/auth/refresh");
        let (_, secret) = refresh_in(&db, &key, Some(&token), &android(&token), &uri)
            .await
            .unwrap();
        let secret = secret.unwrap();
        let other = auth::create_token(&key, &user.id, 0).unwrap();
        let another_user = auth::create_token(&key, "bob", 0).unwrap();
        let expired = expired_copy(&key, &token);
        let rotated = SecretKey::new("r".repeat(32));
        for (access, server_key, proof) in [
            (other.as_str(), &key, secret.as_str()),
            (&another_user, &key, &secret),
            (&expired, &rotated, &secret),
            (&expired, &key, "unknown"),
            (&token, &key, "unknown"),
            ("malformed", &key, &secret),
        ] {
            let mut headers = android(access);
            headers.insert(RENEWAL, proof.parse().unwrap());
            assert!(matches!(
                refresh_in(&db, server_key, Some(access), &headers, &uri).await,
                Err(ServerFnError::ServerError { code: 401, .. })
            ));
        }
        let mut headers = android(&expired);
        headers.insert(RENEWAL, secret.parse().unwrap());
        headers.insert(guard::ACCOUNT_HEADER, "bob".parse().unwrap());
        assert!(matches!(
            refresh_in(&db, &key, Some(&expired), &headers, &uri).await,
            Err(ServerFnError::ServerError { code: 403, .. })
        ));
        headers.remove(guard::ACCOUNT_HEADER);
        User::update_password_in(&db, &user.id, "new")
            .await
            .unwrap();
        assert_eq!(grants(&db).await, 0);
        assert!(refresh_in(&db, &key, Some(&expired), &headers, &uri)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn signing_out_while_expired_ends_even_a_concurrent_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let db = test_db::migrated_file(dir.path()).await;
        let key = SecretKey::new("k".repeat(32));
        let user = User::create_in(&db, "ann", "pw").await.unwrap();
        let access = auth::create_token(&key, &user.id, 0).unwrap();
        let other = auth::create_token(&key, &user.id, 0).unwrap();
        let uri = Uri::from_static("/api/auth/refresh");
        let (first, secret) = refresh_in(&db, &key, Some(&access), &android(&access), &uri)
            .await
            .unwrap();
        let expired = expired_copy(&key, &first);
        let mut headers = android(&expired);
        headers.insert(RENEWAL, secret.unwrap().parse().unwrap());
        let cookies = Cookies::default();
        let now = chrono::Utc::now().timestamp();
        let (refresh, logout) = tokio::join!(
            refresh_in(&db, &key, Some(&expired), &headers, &uri),
            super::super::sign_out_with_headers_in(&cookies, &headers, &uri, &db, &key, now),
        );
        logout.unwrap();
        if let Ok((renewed, _)) = refresh {
            assert!(guard::load_session(Some(&renewed), &db, &key)
                .await
                .is_err());
        }
        let before = auth::verify_token(&key, &access).unwrap();
        assert!(enroll_in(&db, &before, None).await.unwrap().is_none());
        assert_eq!(grants(&db).await, 0);
        assert!(refresh_in(&db, &key, Some(&expired), &headers, &uri)
            .await
            .is_err());
        assert!(guard::load_session(Some(&first), &db, &key).await.is_err());
        assert!(guard::load_session(Some(&access), &db, &key).await.is_err());
        assert!(guard::load_session(Some(&other), &db, &key).await.is_ok());
        let until: i64 =
            sqlx::query_scalar("SELECT expires_at FROM revoked_sessions WHERE jti = ?")
                .bind(before.jti)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(until >= before.exp as i64 + Validation::default().leeway as i64);
    }
}
