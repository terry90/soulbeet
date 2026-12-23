//! Server functions for per-user inbox notifications, Web Push subscriptions, and
//! role-safe shared batch previews.

use dioxus::prelude::*;
use shared::notifications::{
    NotificationListPage, ShareBatchDetailDto, UnreadCountResponse, VapidPublicKeyResponse,
};

#[cfg(feature = "server")]
use axum::http::HeaderMap;
#[cfg(feature = "server")]
use shared::events::StateDomain;

#[cfg(feature = "server")]
use super::{
    bad_request_error, failure_error, forbidden_error, is_cross_site_fetch, not_found_error,
    refusal_error, server_error,
};
#[cfg(feature = "server")]
use crate::core::delete_guard::Guard;
#[cfg(feature = "server")]
use crate::core::push::{ensure_vapid_keypair_in, validate_subscription};
#[cfg(feature = "server")]
use crate::core::tracks::share::get_share_batch_in;
#[cfg(feature = "server")]
use crate::models::{notification, push_subscription};
#[cfg(feature = "server")]
use crate::AuthSession;

#[cfg(feature = "server")]
const MAX_BATCH_IDS: usize = 200;

#[cfg(feature = "server")]
async fn list_notifications_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
    limit: Option<usize>,
    offset: Option<usize>,
    unread_only: Option<bool>,
) -> Result<NotificationListPage, ServerFnError> {
    let limit = limit.unwrap_or(30).clamp(1, 100);
    let offset = offset.unwrap_or(0);
    if i64::try_from(offset).is_err() {
        return Err(bad_request_error("Offset is out of range."));
    }
    let unread_only = unread_only.unwrap_or(false);
    notification::list_for_user_in(db, user_id, limit, offset, unread_only)
        .await
        .map_err(server_error)
}

#[cfg(feature = "server")]
async fn mark_read_for(
    db: &sqlx::SqlitePool,
    user_id: &str,
    ids: &[String],
    all: bool,
    up_to: Option<&str>,
    now: i64,
) -> Result<u64, ServerFnError> {
    match up_to {
        Some(newest) if all => notification::mark_read_up_to_in(db, user_id, newest, now)
            .await
            .map_err(server_error)?
            .ok_or_else(|| bad_request_error("This account has no such notification.")),
        _ => notification::mark_read_in(db, user_id, ids, all, now)
            .await
            .map_err(server_error),
    }
}

/// Lists active (non-dismissed) notifications for the authenticated user, newest first.
#[get("/api/notifications?limit&offset&unread_only", auth: AuthSession)]
pub async fn list_notifications(
    limit: Option<usize>,
    offset: Option<usize>,
    unread_only: Option<bool>,
) -> Result<NotificationListPage, ServerFnError> {
    list_notifications_in(&crate::db::DB, &auth.0.user_id, limit, offset, unread_only).await
}

/// Returns the current active unread notification count for the authenticated user.
#[get("/api/notifications/unread-count", auth: AuthSession)]
pub async fn get_unread_notification_count() -> Result<UnreadCountResponse, ServerFnError> {
    let unread_count = notification::unread_count_in(&*crate::db::DB, &auth.0.user_id)
        .await
        .map_err(server_error)?;
    Ok(UnreadCountResponse { unread_count })
}

/// Marks specified notifications (or all active notifications when `all == true`) as read.
/// With `up_to`, the newest notification the client knew, `all` leaves what arrived later unread.
/// Flat wire payload: `{"ids": [...], "all": false, "up_to": ...}`.
#[post("/api/notifications/read", auth: AuthSession, headers: HeaderMap)]
pub async fn mark_notifications_read(
    ids: Vec<String>,
    all: bool,
    up_to: Option<String>,
) -> Result<UnreadCountResponse, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    if ids.len() > MAX_BATCH_IDS {
        return Err(refusal_error(format!(
            "Cannot mark more than {MAX_BATCH_IDS} notifications at once."
        )));
    }
    let now = chrono::Utc::now().timestamp();
    let affected = mark_read_for(
        &crate::db::DB,
        &auth.0.user_id,
        &ids,
        all,
        up_to.as_deref(),
        now,
    )
    .await?;
    if affected > 0 {
        crate::events::notify_user(&auth.0.id(), &[StateDomain::Notifications], None, None);
    }
    let unread_count = notification::unread_count_in(&*crate::db::DB, &auth.0.user_id)
        .await
        .map_err(server_error)?;
    Ok(UnreadCountResponse { unread_count })
}

/// Dismisses specified notifications (or all active notifications when `all == true`).
/// Flat wire payload: `{"ids": [...], "all": false}`.
#[post("/api/notifications/dismiss", auth: AuthSession, headers: HeaderMap)]
pub async fn dismiss_notifications(
    ids: Vec<String>,
    all: bool,
) -> Result<UnreadCountResponse, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    if ids.len() > MAX_BATCH_IDS {
        return Err(refusal_error(format!(
            "Cannot dismiss more than {MAX_BATCH_IDS} notifications at once."
        )));
    }
    let now = chrono::Utc::now().timestamp();
    let affected = notification::dismiss_in(&crate::db::DB, &auth.0.user_id, &ids, all, now)
        .await
        .map_err(server_error)?;
    if affected > 0 {
        crate::events::notify_user(&auth.0.id(), &[StateDomain::Notifications], None, None);
    }
    let unread_count = notification::unread_count_in(&*crate::db::DB, &auth.0.user_id)
        .await
        .map_err(server_error)?;
    Ok(UnreadCountResponse { unread_count })
}

/// Returns the server's base64url-encoded VAPID application server public key,
/// lazily provisioning an encrypted keypair in `app_config` on first use.
#[get("/api/notifications/push/vapid-key", auth: AuthSession)]
pub async fn get_vapid_public_key() -> Result<VapidPublicKeyResponse, ServerFnError> {
    let _ = &auth;
    let keypair = ensure_vapid_keypair_in(&crate::db::DB, crate::secret_key::current())
        .await
        .map_err(server_error)?;
    Ok(VapidPublicKeyResponse {
        public_key: keypair.public_key_b64,
    })
}

/// Registers or refreshes a Web Push / UnifiedPush subscription for the signed-in user.
/// Flat wire payload: `{"platform": "web", "endpoint": "...", "p256dh": "...", "auth_key": "...", "user_agent": ..., "expected_user_id": ...}`.
#[allow(clippy::too_many_arguments)] // The flat request also supports older players.
#[post("/api/notifications/push/subscribe", auth: AuthSession, headers: HeaderMap)]
pub async fn subscribe_push(
    platform: String,
    endpoint: String,
    p256dh: String,
    auth_key: String,
    user_agent: Option<String>,
    expected_user_id: Option<String>,
) -> Result<(), ServerFnError> {
    super::check_account(&auth.0.user_id, expected_user_id.as_deref())?;
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    let header_locale = headers
        .get("x-soulbeet-locale")
        .and_then(|v| v.to_str().ok())
        .and_then(soulbeet_i18n::Locale::from_bcp47)
        .filter(|loc| !loc.is_pseudo())
        .map(|loc| loc.bcp47().to_string())
        .or_else(|| {
            headers
                .get(axum::http::header::ACCEPT_LANGUAGE)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|raw| soulbeet_i18n::Locale::from_accept_language(raw).bcp47().to_string())
        });

    let validated = validate_subscription(
        &platform,
        &endpoint,
        &p256dh,
        &auth_key,
        user_agent.as_deref(),
        header_locale.as_deref(),
    )
    .map_err(refusal_error)?;

    // Ensure a VAPID keypair exists before storing subscriptions tied to it.
    let _ = ensure_vapid_keypair_in(&crate::db::DB, crate::secret_key::current())
        .await
        .map_err(server_error)?;

    let now = chrono::Utc::now().timestamp();
    push_subscription::upsert_in(
        &crate::db::DB,
        &auth.0.user_id,
        &validated.platform,
        &validated.endpoint,
        &validated.p256dh,
        &validated.auth,
        validated.user_agent.as_deref(),
        validated.locale.as_deref(),
        now,
    )
    .await
    .map_err(server_error)?;
    Ok(())
}

/// Removes a push subscription owned by the signed-in user.
/// Flat wire payload: `{"endpoint": "...", "expected_user_id": ...}`.
#[post("/api/notifications/push/unsubscribe", auth: AuthSession, headers: HeaderMap)]
pub async fn unsubscribe_push(
    endpoint: String,
    expected_user_id: Option<String>,
) -> Result<(), ServerFnError> {
    super::check_account(&auth.0.user_id, expected_user_id.as_deref())?;
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let removed = push_subscription::delete_for_user_in(&crate::db::DB, &auth.0.user_id, trimmed)
        .await
        .map_err(server_error)?;
    if expected_user_id.is_some() && removed == 0 {
        return Err(forbidden_error("The subscription has changed."));
    }
    Ok(())
}

/// Checks whether the signed-in user currently owns a stored push subscription for `endpoint`.
/// Flat wire payload: `{"endpoint": "...", "expected_user_id": ...}`.
#[post("/api/notifications/push/status", auth: AuthSession)]
pub async fn check_push_subscription(
    endpoint: String,
    expected_user_id: Option<String>,
) -> Result<bool, ServerFnError> {
    super::check_account(&auth.0.user_id, expected_user_id.as_deref())?;
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    push_subscription::exists_for_user_in(&crate::db::DB, &auth.0.user_id, trimmed)
        .await
        .map_err(server_error)
}

/// Loads role-safe preview details for a track/album share batch.
/// Returns 404 for unknown batches, migration batches, or non-participants.
#[get("/api/shares/batch/{batch_id}?recipient_user_id", auth: AuthSession)]
pub async fn get_share_batch(
    batch_id: String,
    recipient_user_id: Option<String>,
) -> Result<ShareBatchDetailDto, ServerFnError> {
    let guard = Guard::live();
    match get_share_batch_in(&guard, &auth.0, &batch_id, recipient_user_id.as_deref())
        .await
        .map_err(failure_error)?
    {
        Some(detail) => Ok(detail),
        None => Err(not_found_error("This shared item is no longer available")),
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{HeaderValue, Request, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use dioxus::fullstack::payloads::Query;
    use serde::{Deserialize, Serialize};
    use tower::ServiceExt;

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct ListNotifsQuery {
        limit: Option<usize>,
        offset: Option<usize>,
        unread_only: Option<bool>,
    }

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct MarkReadPayload {
        ids: Vec<String>,
        all: bool,
    }

    #[test]
    fn cross_site_fetch_detection_blocks_cross_site_only() {
        let mut headers = HeaderMap::new();
        assert!(!is_cross_site_fetch(&headers));

        headers.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        assert!(!is_cross_site_fetch(&headers));

        headers.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(is_cross_site_fetch(&headers));

        headers.insert("sec-fetch-site", HeaderValue::from_static("Cross-Site"));
        assert!(is_cross_site_fetch(&headers));
    }

    #[tokio::test]
    async fn notification_query_and_post_wire_contracts_parse_cleanly() {
        let app = Router::new()
            .route(
                "/api/notifications",
                get(|Query(q): Query<ListNotifsQuery>| async move { Json(q) }),
            )
            .route(
                "/api/notifications/read",
                post(|Json(body): Json<MarkReadPayload>| async move { Json(body) }),
            );

        let resp = app
            .clone()
            .oneshot(
                Request::get("/api/notifications?limit=25&offset=10&unread_only=true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let parsed: ListNotifsQuery =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(
            parsed,
            ListNotifsQuery {
                limit: Some(25),
                offset: Some(10),
                unread_only: Some(true),
            }
        );

        let post_resp = app
            .oneshot(
                Request::post("/api/notifications/read")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ids":["n-1","n-2"],"all":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(post_resp.status(), StatusCode::OK);
        let body: MarkReadPayload = serde_json::from_slice(
            &to_bytes(post_resp.into_body(), usize::MAX).await.unwrap(),
        )
        .unwrap();
        assert_eq!(
            body,
            MarkReadPayload {
                ids: vec!["n-1".into(), "n-2".into()],
                all: false,
            }
        );
    }

    #[tokio::test]
    async fn an_older_app_still_marks_everything_and_a_newer_one_stops_at_its_newest_share() {
        let db = crate::db::test_db::migrated().await;
        for user in ["u-old", "u-new"] {
            sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
                .bind(user)
                .bind(user)
                .execute(&db)
                .await
                .unwrap();
            for n in 1..=3 {
                sqlx::query(
                    "INSERT INTO user_notifications (id, user_id, kind, title, body, payload_json)
                     VALUES (?, ?, 'share_received', '', '', '{}')",
                )
                .bind(format!("{user}-{n}"))
                .bind(user)
                .execute(&db)
                .await
                .unwrap();
            }
        }

        assert_eq!(
            mark_read_for(&db, "u-old", &[], true, None, 9)
                .await
                .unwrap(),
            3
        );
        assert_eq!(
            mark_read_for(&db, "u-new", &[], true, Some("u-new-2"), 9)
                .await
                .unwrap(),
            2
        );
        let foreign = mark_read_for(&db, "u-new", &[], true, Some("u-old-3"), 9).await;
        assert!(
            matches!(foreign, Err(ServerFnError::ServerError { code: 400, .. })),
            "{foreign:?}"
        );
        assert_eq!(
            notification::unread_count_in(&db, "u-new").await.unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn list_notifications_rejects_out_of_range_offset_and_accepts_i64_max() {
        let db = crate::db::test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u-off', 'u-off', 'x')")
            .execute(&db)
            .await
            .unwrap();

        let err = list_notifications_in(&db, "u-off", Some(10), Some(usize::MAX), Some(false))
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServerFnError::ServerError { code: 400, .. }),
            "expected 400 for usize::MAX, got {err:?}"
        );

        let page = list_notifications_in(
            &db,
            "u-off",
            Some(10),
            Some(i64::MAX as usize),
            Some(false),
        )
        .await
        .unwrap();
        assert!(page.items.is_empty());
        assert_eq!(page.next_cursor, None);
    }
}
