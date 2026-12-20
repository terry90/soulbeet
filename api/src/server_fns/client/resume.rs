use shared::resume::{merge, ResumePoint};
use sqlx::{SqliteConnection, SqlitePool};

pub(super) async fn read(
    conn: &mut SqliteConnection,
    user: &str,
) -> sqlx::Result<Vec<ResumePoint>> {
    let rows: Option<sqlx::types::Json<Vec<ResumePoint>>> =
        sqlx::query_scalar("SELECT points FROM resume_points WHERE user_id = ?")
            .bind(user)
            .fetch_optional(conn)
            .await?;
    Ok(rows.map(|r| r.0).unwrap_or_default())
}

pub(super) async fn save(
    pool: &SqlitePool,
    user: &str,
    updates: Vec<ResumePoint>,
) -> sqlx::Result<Vec<ResumePoint>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut points = read(&mut tx, user).await?;
    merge(&mut points, updates);
    sqlx::query("INSERT INTO resume_points (user_id, points) VALUES (?, ?) ON CONFLICT(user_id) DO UPDATE SET points = excluded.points")
        .bind(user).bind(sqlx::types::Json(&points)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn resume_upgrade_is_empty_scoped_and_keeps_newest_after_retry() {
        let pool = crate::db::test_db::migrated_before(20261231000000).await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('a','alice','x'),('b','bob','x')")
            .execute(&pool).await.unwrap();
        crate::db::test_db::apply_from(&pool, 20261231000000).await;
        let load = |id: &'static str| {
            let pool = pool.clone();
            async move { read(&mut pool.acquire().await.unwrap(), id).await.unwrap() }
        };
        assert!(load("a").await.is_empty());
        let p = ResumePoint {
            collection_id: "album".into(),
            song_id: "song".into(),
            played_at_ms: 30,
            ..Default::default()
        };
        save(&pool, "a", vec![p.clone()]).await.unwrap();
        save(
            &pool,
            "a",
            vec![ResumePoint {
                played_at_ms: 20,
                ..p.clone()
            }],
        )
        .await
        .unwrap();
        assert_eq!(load("a").await, vec![p]);
        assert!(load("b").await.is_empty());
        sqlx::query("DELETE FROM users WHERE id='a'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(load("a").await.is_empty());
    }
}
