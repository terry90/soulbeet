//! SQLite persistence for per-user inbox notifications (`user_notifications`).

use chrono::{DateTime, SecondsFormat, Utc};
use shared::notifications::{NotificationKind, NotificationListPage, UserNotificationDto};
use sqlx::{QueryBuilder, Sqlite, SqliteExecutor, SqlitePool};
use uuid::Uuid;

pub const DISMISSED_RETENTION_SECS: i64 = 30 * 86_400;
pub const READ_RETENTION_SECS: i64 = 90 * 86_400;
pub const UNREAD_RETENTION_SECS: i64 = 365 * 86_400;

pub struct NewNotification<'a> {
    pub user_id: &'a str,
    pub kind: NotificationKind,
    pub dedup_key: Option<&'a str>,
    pub title: &'a str,
    pub body: &'a str,
    pub payload_json: &'a str,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct NotificationRow {
    id: String,
    kind: String,
    title: String,
    body: String,
    payload_json: String,
    created_at: i64,
    read_at: Option<i64>,
}

fn format_unix_rfc3339(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .unwrap_or(DateTime::UNIX_EPOCH)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse_kind(raw: &str) -> NotificationKind {
    match raw {
        "share_received" => NotificationKind::ShareReceived,
        _ => NotificationKind::Unknown,
    }
}

impl From<NotificationRow> for UserNotificationDto {
    fn from(row: NotificationRow) -> Self {
        let payload = serde_json::from_str(&row.payload_json).unwrap_or(serde_json::Value::Null);
        Self {
            id: row.id,
            kind: parse_kind(&row.kind),
            title: row.title,
            body: row.body,
            payload,
            created_at: format_unix_rfc3339(row.created_at),
            read_at: row.read_at.map(format_unix_rfc3339),
        }
    }
}

/// Inserts a new notification row. Returns `Ok(None)` if a row with the same
/// `(user_id, dedup_key)` already exists.
pub(crate) async fn insert_in(
    db: &SqlitePool,
    new: &NewNotification<'_>,
) -> Result<Option<UserNotificationDto>, String> {
    insert_at_in(db, new, Utc::now().timestamp()).await
}

pub(crate) async fn insert_at_in(
    db: &SqlitePool,
    new: &NewNotification<'_>,
    created_at: i64,
) -> Result<Option<UserNotificationDto>, String> {
    let id = Uuid::new_v4().to_string();
    let res = sqlx::query(
        "INSERT INTO user_notifications (
            id, user_id, kind, dedup_key, title, body, payload_json, created_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(user_id, dedup_key) WHERE dedup_key IS NOT NULL DO NOTHING",
    )
    .bind(&id)
    .bind(new.user_id)
    .bind(new.kind.as_str())
    .bind(new.dedup_key)
    .bind(new.title)
    .bind(new.body)
    .bind(new.payload_json)
    .bind(created_at)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    if res.rows_affected() == 0 {
        return Ok(None);
    }

    let payload = serde_json::from_str(new.payload_json).unwrap_or(serde_json::Value::Null);
    Ok(Some(UserNotificationDto {
        id,
        kind: new.kind,
        title: new.title.to_string(),
        body: new.body.to_string(),
        payload,
        created_at: format_unix_rfc3339(created_at),
        read_at: None,
    }))
}

/// Lists non-dismissed notifications for `user_id`, newest first, with numeric offset cursor.
pub(crate) async fn list_for_user_in(
    db: &SqlitePool,
    user_id: &str,
    limit: usize,
    offset: usize,
    unread_only: bool,
) -> Result<NotificationListPage, String> {
    let limit = limit.clamp(1, 100);
    let limit_i64 = limit as i64;
    let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);

    let sql = if unread_only {
        "SELECT id, kind, title, body, payload_json, created_at, read_at
         FROM user_notifications
         WHERE user_id = ? AND dismissed_at IS NULL AND read_at IS NULL
         ORDER BY created_at DESC, rowid DESC
         LIMIT ? OFFSET ?"
    } else {
        "SELECT id, kind, title, body, payload_json, created_at, read_at
         FROM user_notifications
         WHERE user_id = ? AND dismissed_at IS NULL
         ORDER BY created_at DESC, rowid DESC
         LIMIT ? OFFSET ?"
    };

    // The rows, the count and the newest id belong to one moment.
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let mut rows = sqlx::query_as::<_, NotificationRow>(sql)
        .bind(user_id)
        .bind(limit_i64 + 1)
        .bind(offset_i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    let next_cursor = if rows.len() > limit {
        rows.truncate(limit);
        offset
            .checked_add(limit)
            .filter(|&n| i64::try_from(n).is_ok())
            .map(|n| n.to_string())
    } else {
        None
    };

    let unread_count = unread_count_in(&mut *tx, user_id).await?;
    // By arrival, not by time: the clock of the server can go back.
    let newest_id = sqlx::query_scalar(
        "SELECT id FROM user_notifications WHERE user_id = ? ORDER BY rowid DESC LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let items = rows.into_iter().map(UserNotificationDto::from).collect();

    Ok(NotificationListPage {
        items,
        unread_count,
        next_cursor,
        newest_id,
    })
}

/// Counts active unread notifications for `user_id`.
pub(crate) async fn unread_count_in(
    db: impl SqliteExecutor<'_>,
    user_id: &str,
) -> Result<u64, String> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM user_notifications
         WHERE user_id = ? AND dismissed_at IS NULL AND read_at IS NULL",
    )
    .bind(user_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(count.max(0) as u64)
}

/// Marks notifications as read for `user_id`. Returns rows affected.
pub(crate) async fn mark_read_in(
    db: &SqlitePool,
    user_id: &str,
    ids: &[String],
    all: bool,
    now: i64,
) -> Result<u64, String> {
    if !all && ids.is_empty() {
        return Ok(0);
    }

    if all {
        let res = sqlx::query(
            "UPDATE user_notifications
             SET read_at = COALESCE(read_at, ?)
             WHERE user_id = ? AND dismissed_at IS NULL AND read_at IS NULL",
        )
        .bind(now)
        .bind(user_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        return Ok(res.rows_affected());
    }

    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "UPDATE user_notifications SET read_at = COALESCE(read_at, ",
    );
    qb.push_bind(now);
    qb.push(") WHERE user_id = ");
    qb.push_bind(user_id);
    qb.push(" AND dismissed_at IS NULL AND read_at IS NULL AND id IN (");
    let mut separated = qb.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");

    let res = qb
        .build()
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

/// Marks every unread notification read that had arrived when `newest_id` did. Returns rows
/// affected, or `None` when `user_id` has no such notification.
pub(crate) async fn mark_read_up_to_in(
    db: &SqlitePool,
    user_id: &str,
    newest_id: &str,
    now: i64,
) -> Result<Option<u64>, String> {
    let boundary: Option<i64> =
        sqlx::query_scalar("SELECT rowid FROM user_notifications WHERE id = ? AND user_id = ?")
            .bind(newest_id)
            .bind(user_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
    let Some(boundary) = boundary else {
        return Ok(None);
    };
    let res = sqlx::query(
        "UPDATE user_notifications SET read_at = ?
         WHERE user_id = ? AND dismissed_at IS NULL AND read_at IS NULL AND rowid <= ?",
    )
    .bind(now)
    .bind(user_id)
    .bind(boundary)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(Some(res.rows_affected()))
}

/// Dismisses notifications for `user_id` (and marks them read). Returns rows affected.
pub(crate) async fn dismiss_in(
    db: &SqlitePool,
    user_id: &str,
    ids: &[String],
    all: bool,
    now: i64,
) -> Result<u64, String> {
    if !all && ids.is_empty() {
        return Ok(0);
    }

    if all {
        let res = sqlx::query(
            "UPDATE user_notifications
             SET dismissed_at = COALESCE(dismissed_at, ?),
                 read_at = COALESCE(read_at, ?)
             WHERE user_id = ? AND dismissed_at IS NULL",
        )
        .bind(now)
        .bind(now)
        .bind(user_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        return Ok(res.rows_affected());
    }

    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "UPDATE user_notifications SET dismissed_at = COALESCE(dismissed_at, ",
    );
    qb.push_bind(now);
    qb.push("), read_at = COALESCE(read_at, ");
    qb.push_bind(now);
    qb.push(") WHERE user_id = ");
    qb.push_bind(user_id);
    qb.push(" AND dismissed_at IS NULL AND id IN (");
    let mut separated = qb.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");

    let res = qb
        .build()
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

/// Deletes notifications dismissed > 30 days ago, read > 90 days ago,
/// or unread and non-dismissed rows older than 365 days.
pub(crate) async fn prune_in(db: &SqlitePool, now: i64) -> Result<u64, String> {
    let dismissed_cutoff = now.saturating_sub(DISMISSED_RETENTION_SECS);
    let read_cutoff = now.saturating_sub(READ_RETENTION_SECS);
    let unread_cutoff = now.saturating_sub(UNREAD_RETENTION_SECS);
    let res = sqlx::query(
        "DELETE FROM user_notifications
         WHERE (dismissed_at IS NOT NULL AND dismissed_at < ?)
            OR (read_at IS NOT NULL AND read_at < ?)
            OR (dismissed_at IS NULL AND read_at IS NULL AND created_at < ?)",
    )
    .bind(dismissed_cutoff)
    .bind(read_cutoff)
    .bind(unread_cutoff)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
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
    async fn dedup_read_dismiss_pagination_and_pruning() {
        let db = test_db::migrated().await;
        seed_user(&db, "u-alice").await;
        seed_user(&db, "u-bob").await;

        let n1 = insert_at_in(
            &db,
            &NewNotification {
                user_id: "u-alice",
                kind: NotificationKind::ShareReceived,
                dedup_key: Some("share:batch-1"),
                title: "bob shared a track",
                body: "Teardrop · Massive Attack",
                payload_json: r#"{"batch_id":"batch-1"}"#,
            },
            1_000,
        )
        .await
        .unwrap()
        .expect("first insert");

        // Duplicate (user_id, dedup_key) is silently ignored.
        let dup = insert_at_in(
            &db,
            &NewNotification {
                user_id: "u-alice",
                kind: NotificationKind::ShareReceived,
                dedup_key: Some("share:batch-1"),
                title: "bob shared a track",
                body: "Teardrop · Massive Attack",
                payload_json: r#"{"batch_id":"batch-1"}"#,
            },
            1_001,
        )
        .await
        .unwrap();
        assert!(dup.is_none());

        // Same dedup_key for a different user succeeds.
        assert!(insert_at_in(
            &db,
            &NewNotification {
                user_id: "u-bob",
                kind: NotificationKind::ShareReceived,
                dedup_key: Some("share:batch-1"),
                title: "alice shared a track",
                body: "Song · Artist",
                payload_json: r#"{"batch_id":"batch-1"}"#,
            },
            1_002,
        )
        .await
        .unwrap()
        .is_some());

        let n2 = insert_at_in(
            &db,
            &NewNotification {
                user_id: "u-alice",
                kind: NotificationKind::ShareReceived,
                dedup_key: Some("share:batch-2"),
                title: "bob shared an album",
                body: "Mezzanine · Massive Attack (3 tracks)",
                payload_json: r#"{"batch_id":"batch-2"}"#,
            },
            2_000,
        )
        .await
        .unwrap()
        .expect("second insert");

        // Pagination newest-first.
        let page1 = list_for_user_in(&db, "u-alice", 1, 0, false).await.unwrap();
        assert_eq!(page1.unread_count, 2);
        assert_eq!(page1.items.len(), 1);
        assert_eq!(page1.items[0].id, n2.id);
        assert_eq!(page1.next_cursor.as_deref(), Some("1"));

        let page2 = list_for_user_in(&db, "u-alice", 1, 1, false).await.unwrap();
        assert_eq!(page2.items.len(), 1);
        assert_eq!(page2.items[0].id, n1.id);
        assert_eq!(page2.next_cursor, None);

        // Cross-user mark_read does not affect u-alice.
        assert_eq!(
            mark_read_in(&db, "u-bob", std::slice::from_ref(&n1.id), false, 2_500)
                .await
                .unwrap(),
            0
        );
        assert_eq!(unread_count_in(&db, "u-alice").await.unwrap(), 2);

        // Mark n1 read; unread_only returns only n2.
        assert_eq!(
            mark_read_in(&db, "u-alice", std::slice::from_ref(&n1.id), false, 2_500)
                .await
                .unwrap(),
            1
        );
        let unread_page = list_for_user_in(&db, "u-alice", 10, 0, true).await.unwrap();
        assert_eq!(unread_page.unread_count, 1);
        assert_eq!(unread_page.items.len(), 1);
        assert_eq!(unread_page.items[0].id, n2.id);

        // Dismiss n2.
        assert_eq!(
            dismiss_in(&db, "u-alice", std::slice::from_ref(&n2.id), false, 3_000)
                .await
                .unwrap(),
            1
        );
        assert_eq!(unread_count_in(&db, "u-alice").await.unwrap(), 0);

        // Prune at 3_000 + 31 days removes dismissed n2, keeps read n1 (< 90d).
        let pruned_dismissed = prune_in(&db, 3_000 + 31 * 86_400).await.unwrap();
        assert_eq!(pruned_dismissed, 1);

        // Prune at 2_500 + 91 days removes read n1, keeps unread u-bob notification.
        let pruned_read = prune_in(&db, 2_500 + 91 * 86_400).await.unwrap();
        assert_eq!(pruned_read, 1);
        assert_eq!(unread_count_in(&db, "u-bob").await.unwrap(), 1);
    }

    async fn share_at(db: &SqlitePool, user_id: &str, n: usize, created_at: i64) -> String {
        let key = format!("share:{n}");
        let share = NewNotification {
            user_id,
            kind: NotificationKind::ShareReceived,
            dedup_key: Some(&key),
            title: "mina shared a track",
            body: "Paper Lanterns · Static Harbor",
            payload_json: "{}",
        };
        insert_at_in(db, &share, created_at)
            .await
            .unwrap()
            .unwrap()
            .id
    }

    #[tokio::test]
    async fn marking_up_to_the_newest_known_share_leaves_later_ones_unread() {
        let db = test_db::migrated().await;
        seed_user(&db, "u-alice").await;
        seed_user(&db, "u-bob").await;
        for n in 0..230 {
            share_at(&db, "u-alice", n, 1_000 + n as i64).await;
        }
        // The clock of the server went back, so the newest share is not the first row.
        let set_back = share_at(&db, "u-alice", 230, 500).await;
        let bobs = share_at(&db, "u-bob", 1, 1_000).await;

        let page = list_for_user_in(&db, "u-alice", 50, 0, false)
            .await
            .unwrap();
        assert_eq!(page.unread_count, 231);
        assert_eq!(page.newest_id.as_deref(), Some(set_back.as_str()));

        let later = share_at(&db, "u-alice", 231, 1_000).await;
        let marked = mark_read_up_to_in(&db, "u-alice", &set_back, 2_000)
            .await
            .unwrap();
        assert_eq!(marked, Some(231));
        let left = list_for_user_in(&db, "u-alice", 50, 0, true).await.unwrap();
        assert_eq!(
            left.items.iter().map(|n| &n.id).collect::<Vec<_>>(),
            [&later]
        );
        assert_eq!(left.unread_count, 1);

        // Sent once more, it changes nothing.
        let again = mark_read_up_to_in(&db, "u-alice", &set_back, 3_000)
            .await
            .unwrap();
        assert_eq!(again, Some(0));
        // A share of another listener is no boundary.
        assert_eq!(
            mark_read_up_to_in(&db, "u-alice", &bobs, 3_000)
                .await
                .unwrap(),
            None
        );
        assert_eq!(unread_count_in(&db, "u-alice").await.unwrap(), 1);
        assert_eq!(unread_count_in(&db, "u-bob").await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_dismissed_share_can_still_be_the_newest_known_one() {
        let db = test_db::migrated().await;
        seed_user(&db, "u-alice").await;
        assert_eq!(
            list_for_user_in(&db, "u-alice", 50, 0, false)
                .await
                .unwrap()
                .newest_id,
            None
        );

        share_at(&db, "u-alice", 1, 1_000).await;
        let newest = share_at(&db, "u-alice", 2, 1_001).await;
        dismiss_in(&db, "u-alice", std::slice::from_ref(&newest), false, 1_002)
            .await
            .unwrap();

        let page = list_for_user_in(&db, "u-alice", 50, 0, false)
            .await
            .unwrap();
        assert_eq!(page.newest_id.as_deref(), Some(newest.as_str()));
        assert_eq!(
            mark_read_up_to_in(&db, "u-alice", &newest, 2_000)
                .await
                .unwrap(),
            Some(1)
        );
    }

    #[tokio::test]
    async fn prune_removes_unread_notifications_older_than_365_days() {
        let db = test_db::migrated().await;
        seed_user(&db, "u-alice").await;

        insert_at_in(
            &db,
            &NewNotification {
                user_id: "u-alice",
                kind: NotificationKind::ShareReceived,
                dedup_key: Some("share:old"),
                title: "old share",
                body: "Track · Artist",
                payload_json: r#"{"batch_id":"old"}"#,
            },
            1_000,
        )
        .await
        .unwrap()
        .expect("old notification");

        insert_at_in(
            &db,
            &NewNotification {
                user_id: "u-alice",
                kind: NotificationKind::ShareReceived,
                dedup_key: Some("share:recent"),
                title: "recent share",
                body: "Track 2 · Artist",
                payload_json: r#"{"batch_id":"recent"}"#,
            },
            1_000 + 10 * 86_400,
        )
        .await
        .unwrap()
        .expect("recent notification");

        // At 364 days after old notification, neither unread row is pruned.
        assert_eq!(prune_in(&db, 1_000 + 364 * 86_400).await.unwrap(), 0);
        assert_eq!(unread_count_in(&db, "u-alice").await.unwrap(), 2);

        // At 366 days after old notification, only the >365-day unread row is pruned.
        assert_eq!(prune_in(&db, 1_000 + 366 * 86_400).await.unwrap(), 1);
        assert_eq!(unread_count_in(&db, "u-alice").await.unwrap(), 1);
    }

    #[tokio::test]
    async fn list_for_user_clamps_extreme_offsets_without_wrapping_or_overflow() {
        let db = test_db::migrated().await;
        seed_user(&db, "u-alice").await;

        insert_at_in(
            &db,
            &NewNotification {
                user_id: "u-alice",
                kind: NotificationKind::ShareReceived,
                dedup_key: Some("share:b1"),
                title: "bob shared a track",
                body: "Song · Artist",
                payload_json: r#"{"batch_id":"b1"}"#,
            },
            1_000,
        )
        .await
        .unwrap()
        .expect("insert");

        for extreme_offset in [usize::MAX, i64::MAX as usize] {
            let page = list_for_user_in(&db, "u-alice", 20, extreme_offset, false)
                .await
                .unwrap();
            assert!(
                page.items.is_empty(),
                "expected empty items for offset {extreme_offset}"
            );
            assert_eq!(page.next_cursor, None);
            assert_eq!(page.unread_count, 1);
        }
    }
}
