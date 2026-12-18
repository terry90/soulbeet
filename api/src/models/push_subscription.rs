//! SQLite persistence for Web Push / UnifiedPush subscriptions (`push_subscriptions`).

use sqlx::{SqliteExecutor, SqlitePool};
use uuid::Uuid;

pub const MAX_SUBSCRIPTIONS_PER_USER: i64 = 20;
pub const MAX_CONSECUTIVE_FAILURES: i64 = 5;

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct PushSubscriptionRow {
    pub id: String,
    pub user_id: String,
    pub platform: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub user_agent: Option<String>,
    pub locale: Option<String>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub failure_count: i64,
}

/// Inserts or updates a push subscription for `user_id`, transferring endpoint ownership
/// from any previous user on the same browser and enforcing `MAX_SUBSCRIPTIONS_PER_USER`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn upsert_in(
    db: &SqlitePool,
    user_id: &str,
    platform: &str,
    endpoint: &str,
    p256dh: &str,
    auth: &str,
    user_agent: Option<&str>,
    locale: Option<&str>,
    now: i64,
) -> Result<(), String> {
    let id = Uuid::new_v4().to_string();
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;

    // Global endpoint uniqueness prevents cross-user notification leakage on shared browsers.
    sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = ? AND user_id != ?")
        .bind(endpoint)
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    sqlx::query(
        "INSERT INTO push_subscriptions (
            id, user_id, platform, endpoint, p256dh, auth, user_agent, locale, created_at, last_used_at, failure_count
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
         ON CONFLICT(endpoint) DO UPDATE SET
            platform = excluded.platform,
            p256dh = excluded.p256dh,
            auth = excluded.auth,
            user_agent = excluded.user_agent,
            locale = COALESCE(excluded.locale, push_subscriptions.locale),
            last_used_at = excluded.last_used_at,
            failure_count = 0",
    )
    .bind(&id)
    .bind(user_id)
    .bind(platform)
    .bind(endpoint)
    .bind(p256dh)
    .bind(auth)
    .bind(user_agent)
    .bind(locale)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    sqlx::query(
        "DELETE FROM push_subscriptions
         WHERE user_id = ?
           AND id NOT IN (
               SELECT id FROM push_subscriptions
               WHERE user_id = ?
               ORDER BY COALESCE(last_used_at, created_at) DESC, created_at DESC, rowid DESC
               LIMIT ?
           )",
    )
    .bind(user_id)
    .bind(user_id)
    .bind(MAX_SUBSCRIPTIONS_PER_USER)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) async fn delete_for_user_in(
    db: &SqlitePool,
    user_id: &str,
    endpoint: &str,
) -> Result<u64, String> {
    let res = sqlx::query("DELETE FROM push_subscriptions WHERE user_id = ? AND endpoint = ?")
        .bind(user_id)
        .bind(endpoint)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

pub(crate) async fn delete_all_for_user_in<'e>(
    db: impl SqliteExecutor<'e>,
    user_id: &str,
) -> Result<u64, String> {
    let res = sqlx::query("DELETE FROM push_subscriptions WHERE user_id = ?")
        .bind(user_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

pub(crate) async fn exists_for_user_in(
    db: &SqlitePool,
    user_id: &str,
    endpoint: &str,
) -> Result<bool, String> {
    let exists: i64 = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM push_subscriptions WHERE user_id = ? AND endpoint = ?)",
    )
    .bind(user_id)
    .bind(endpoint)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(exists != 0)
}

pub(crate) async fn delete_by_id_in(db: &SqlitePool, id: &str) -> Result<u64, String> {
    let res = sqlx::query("DELETE FROM push_subscriptions WHERE id = ?")
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

pub(crate) async fn list_for_user_in(
    db: &SqlitePool,
    user_id: &str,
) -> Result<Vec<PushSubscriptionRow>, String> {
    sqlx::query_as::<_, PushSubscriptionRow>(
        "SELECT id, user_id, platform, endpoint, p256dh, auth, user_agent, locale, created_at, last_used_at, failure_count
         FROM push_subscriptions
         WHERE user_id = ?
         ORDER BY created_at DESC",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

pub(crate) async fn mark_success_in(db: &SqlitePool, id: &str, now: i64) -> Result<(), String> {
    sqlx::query("UPDATE push_subscriptions SET last_used_at = ?, failure_count = 0 WHERE id = ?")
        .bind(now)
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Increments `failure_count` for `id`, pruning the row once it reaches `max_failures`.
/// Returns `Ok(true)` if the row was pruned.
pub(crate) async fn record_failure_in(
    db: &SqlitePool,
    id: &str,
    max_failures: i64,
) -> Result<bool, String> {
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let next_count: Option<i64> = sqlx::query_scalar(
        "UPDATE push_subscriptions
         SET failure_count = failure_count + 1
         WHERE id = ?
         RETURNING failure_count",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    let pruned = if next_count.is_some_and(|c| c >= max_failures) {
        sqlx::query("DELETE FROM push_subscriptions WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        true
    } else {
        false
    };

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(pruned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_db;

    async fn seed_user(db: &SqlitePool, id: &str) {
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
            .bind(id)
            .bind(id)
            .execute(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn transfers_endpoint_ownership_caps_per_user_and_prunes_on_failures() {
        let db = test_db::migrated().await;
        seed_user(&db, "u-alice").await;
        seed_user(&db, "u-bob").await;

        upsert_in(
            &db,
            "u-alice",
            "web",
            "https://push.example/sub/shared",
            "p256-a",
            "auth-a",
            Some("Mozilla"),
            Some("fr"),
            100,
        )
        .await
        .unwrap();
        let alice_initial = list_for_user_in(&db, "u-alice").await.unwrap();
        assert_eq!(alice_initial.len(), 1);
        assert_eq!(alice_initial[0].locale.as_deref(), Some("fr"));

        // Bob subscribes with the same browser endpoint -> ownership transfers cleanly.
        upsert_in(
            &db,
            "u-bob",
            "web",
            "https://push.example/sub/shared",
            "p256-b",
            "auth-b",
            Some("Mozilla"),
            Some("de"),
            200,
        )
        .await
        .unwrap();
        assert!(list_for_user_in(&db, "u-alice").await.unwrap().is_empty());
        let bob_subs = list_for_user_in(&db, "u-bob").await.unwrap();
        assert_eq!(bob_subs.len(), 1);
        assert_eq!(bob_subs[0].p256dh, "p256-b");
        assert_eq!(bob_subs[0].locale.as_deref(), Some("de"));

        // Failure threshold prunes on the 5th consecutive failure.
        let sub_id = bob_subs[0].id.clone();
        for _ in 0..4 {
            assert!(!record_failure_in(&db, &sub_id, MAX_CONSECUTIVE_FAILURES)
                .await
                .unwrap());
        }
        assert!(record_failure_in(&db, &sub_id, MAX_CONSECUTIVE_FAILURES)
            .await
            .unwrap());
        assert!(list_for_user_in(&db, "u-bob").await.unwrap().is_empty());

        // Cap at 20 subscriptions per user, evicting oldest.
        for i in 0..25 {
            upsert_in(
                &db,
                "u-alice",
                "web",
                &format!("https://push.example/sub/{i}"),
                "p256",
                "auth",
                None,
                None,
                1000 + i,
            )
            .await
            .unwrap();
        }
        let alice_subs = list_for_user_in(&db, "u-alice").await.unwrap();
        assert_eq!(alice_subs.len(), MAX_SUBSCRIPTIONS_PER_USER as usize);
        assert!(alice_subs
            .iter()
            .all(|s| !s.endpoint.ends_with("/sub/0") && !s.endpoint.ends_with("/sub/4")));
        assert!(alice_subs.iter().any(|s| s.endpoint.ends_with("/sub/24")));
    }

    #[tokio::test]
    async fn exists_for_user_and_delete_all_respect_user_ownership() {
        let db = test_db::migrated().await;
        seed_user(&db, "u-alice").await;
        seed_user(&db, "u-bob").await;

        let ep_a = "https://push.example/sub/alice-1";
        let ep_b = "https://push.example/sub/bob-1";
        upsert_in(&db, "u-alice", "web", ep_a, "p256-a", "auth-a", None, None, 100)
            .await
            .unwrap();
        upsert_in(&db, "u-bob", "web", ep_b, "p256-b", "auth-b", None, None, 100)
            .await
            .unwrap();

        assert!(exists_for_user_in(&db, "u-alice", ep_a).await.unwrap());
        assert!(!exists_for_user_in(&db, "u-bob", ep_a).await.unwrap());
        assert!(!exists_for_user_in(&db, "u-alice", "https://push.example/missing")
            .await
            .unwrap());

        assert_eq!(delete_all_for_user_in(&db, "u-alice").await.unwrap(), 1);
        assert!(!exists_for_user_in(&db, "u-alice", ep_a).await.unwrap());
        assert!(exists_for_user_in(&db, "u-bob", ep_b).await.unwrap());
    }
}
