//! A Connect grant covers one device of one account and one other listener.
use shared::member_remote::{MemberAccess, MemberGrant};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct SharedGrant {
    pub grant_id: String,
    pub owner_id: String,
    pub owner: String,
    pub device_id: String,
    pub member_id: String,
}

const SHARED: &str = "SELECT g.grant_id, g.owner_id, u.username AS owner, g.device_id, g.member_id
     FROM member_remote_grants g JOIN users u ON u.id = g.owner_id WHERE g.member_id = ?";

pub(crate) async fn shared_with(db: &SqlitePool, member: &str) -> Result<Vec<SharedGrant>, String> {
    sqlx::query_as(&format!(
        "{SHARED} ORDER BY u.username, g.device_name, g.grant_id"
    ))
    .bind(member)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

pub(crate) async fn lookup(
    db: &SqlitePool,
    member: &str,
    grant_id: &str,
) -> Result<Option<SharedGrant>, String> {
    sqlx::query_as(&format!("{SHARED} AND g.grant_id = ?"))
        .bind(member)
        .bind(grant_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())
}

async fn revision(db: &mut SqliteConnection, owner: &str) -> Result<String, String> {
    sqlx::query_scalar("SELECT id || ':' || member_remote_revision FROM users WHERE id = ?")
        .bind(owner)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
}

async fn read_access(mut tx: Transaction<'_, Sqlite>, owner: &str) -> Result<MemberAccess, String> {
    let revision = revision(&mut tx, owner).await?;
    let grants = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT g.grant_id, g.device_id, g.device_name, u.username
         FROM member_remote_grants g JOIN users u ON u.id = g.member_id
         WHERE g.owner_id = ? ORDER BY g.device_name, g.device_id, u.username",
    )
    .bind(owner)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    .into_iter()
    .map(|(grant_id, device_id, device_name, username)| MemberGrant {
        grant_id,
        device_id,
        device_name,
        username,
    })
    .collect();
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(MemberAccess { revision, grants })
}

pub(crate) async fn access(db: &SqlitePool, owner: &str) -> Result<MemberAccess, String> {
    read_access(db.begin().await.map_err(|e| e.to_string())?, owner).await
}

async fn start_edit(
    db: &SqlitePool,
    owner: &str,
    expected: &str,
) -> Result<Transaction<'static, Sqlite>, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;
    if revision(&mut tx, owner).await? != expected {
        return Err("Device access has changed".into());
    }
    Ok(tx)
}

pub(crate) async fn grant(
    db: &SqlitePool,
    owner: &str,
    revision: &str,
    device_id: &str,
    device_name: &str,
    username: &str,
) -> Result<MemberAccess, String> {
    let mut tx = start_edit(db, owner, revision).await?;
    // Use the exact name even on installations with old case collisions.
    let inserted = sqlx::query(
        "INSERT INTO member_remote_grants (grant_id, owner_id, device_id, device_name, member_id)
         SELECT ?, ?, ?, ?, id FROM users WHERE username = ? AND id <> ?
         ON CONFLICT(owner_id, device_id, member_id) DO NOTHING",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(owner)
    .bind(device_id)
    .bind(device_name)
    .bind(username)
    .bind(owner)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    if inserted.rows_affected() != 1 {
        return Err("Cannot grant device access".into());
    }
    read_access(tx, owner).await
}

pub(crate) async fn revoke(
    db: &SqlitePool,
    owner: &str,
    revision: &str,
    grant_id: &str,
) -> Result<MemberAccess, String> {
    let mut tx = start_edit(db, owner, revision).await?;
    let removed =
        sqlx::query("DELETE FROM member_remote_grants WHERE owner_id = ? AND grant_id = ?")
            .bind(owner)
            .bind(grant_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    if removed.rows_affected() != 1 {
        return Err("Cannot remove device access".into());
    }
    read_access(tx, owner).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::test_db, models::user::User};

    async fn listeners(db: &SqlitePool) {
        sqlx::query(
            "INSERT INTO users (id, username, password_hash) VALUES
             ('a', 'Alice', 'x'), ('b', 'Bob', 'x'), ('c', 'Chris', 'x')",
        )
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn existing_listeners_start_private_and_retain_access_on_restart() {
        let version = 20261231000004;
        let db = test_db::migrated_before(version).await;
        listeners(&db).await;
        test_db::apply_from(&db, version).await;
        for listener in ["a", "b", "c"] {
            assert!(access(&db, listener).await.unwrap().grants.is_empty());
            assert!(shared_with(&db, listener).await.unwrap().is_empty());
        }

        let dir = tempfile::tempdir().unwrap();
        let db = test_db::migrated_file(dir.path()).await;
        listeners(&db).await;
        let before = access(&db, "a").await.unwrap();
        let saved = grant(&db, "a", &before.revision, "tv", "TV", "Bob")
            .await
            .unwrap();
        db.close().await;
        for _ in 0..2 {
            let db = test_db::migrated_file(dir.path()).await;
            assert_eq!(access(&db, "a").await.unwrap(), saved);
            assert!(shared_with(&db, "c").await.unwrap().is_empty());
            db.close().await;
        }
    }

    #[tokio::test]
    async fn grants_are_directional_per_device_and_require_the_exact_member_name() {
        let db = test_db::colliding(&["Alice", "alice", "Bob"]).await;
        let owner = "id-Bob";
        let initial = access(&db, owner).await.unwrap();
        for name in ["ALICE", "Bob", "Chris"] {
            assert!(grant(&db, owner, &initial.revision, "tv", "TV", name)
                .await
                .is_err());
            assert_eq!(access(&db, owner).await.unwrap(), initial);
        }
        let allowed = grant(&db, owner, &initial.revision, "tv", "TV", "Alice")
            .await
            .unwrap();
        let id = &allowed.grants[0].grant_id;
        assert!(grant(&db, owner, &allowed.revision, "tv", "TV", "Alice")
            .await
            .is_err());
        assert_eq!(access(&db, owner).await.unwrap(), allowed);
        for other in ["id-alice", owner] {
            assert!(lookup(&db, other, id).await.unwrap().is_none());
            assert!(shared_with(&db, other).await.unwrap().is_empty());
        }
        let member = "id-Alice";
        let tv = lookup(&db, member, id).await.unwrap().unwrap();
        assert_eq!(tv.device_id, "tv");
        assert_eq!(tv.owner_id, owner);
        assert_eq!(tv.member_id, member);
        assert_eq!(shared_with(&db, member).await.unwrap(), [tv]);
        let own = access(&db, member).await.unwrap();
        assert!(revoke(&db, member, &own.revision, id).await.is_err());
        let both = grant(&db, owner, &allowed.revision, "pc", "PC", "Alice")
            .await
            .unwrap();
        assert_eq!(both.grants.len(), 2);
        revoke(&db, owner, &both.revision, id).await.unwrap();
        let remaining = shared_with(&db, member).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].device_id, "pc");
    }

    #[tokio::test]
    async fn concurrent_saves_and_replayed_grants_cannot_undo_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let db = test_db::migrated_file(dir.path()).await;
        listeners(&db).await;
        let start = access(&db, "a").await.unwrap().revision;
        assert!(grant(&db, "c", &start, "tv", "TV", "Bob").await.is_err());
        let (one, two) = tokio::join!(
            grant(&db, "a", &start, "tv", "TV", "Bob"),
            grant(&db, "a", &start, "pc", "PC", "Bob")
        );
        assert_ne!(one.is_ok(), two.is_ok());
        let saved = one.or(two).unwrap();
        assert_eq!(saved.grants.len(), 1);
        let id = &saved.grants[0].grant_id;
        assert!(revoke(&db, "a", &start, id).await.is_err());
        let removed = revoke(&db, "a", &saved.revision, id).await.unwrap();
        assert!(removed.grants.is_empty());
        assert!(grant(&db, "a", &start, "tv", "TV", "Bob").await.is_err());
        let again = grant(&db, "a", &removed.revision, "tv", "TV", "Bob")
            .await
            .unwrap();
        assert_ne!(again.grants[0].grant_id, *id);
        assert!(lookup(&db, "b", id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn grants_follow_renames_and_end_when_either_account_is_deleted() {
        let db = test_db::migrated().await;
        listeners(&db).await;
        let start = access(&db, "a").await.unwrap().revision;
        let saved = grant(&db, "a", &start, "tv", "TV", "Bob").await.unwrap();
        User::update_username_in(&db, "a", "Alex").await.unwrap();
        User::update_username_in(&db, "b", "Sam").await.unwrap();
        assert_eq!(access(&db, "a").await.unwrap().grants[0].username, "Sam");
        assert_eq!(shared_with(&db, "b").await.unwrap()[0].owner, "Alex");
        User::delete_in(&db, "b").await.unwrap();
        let new_member = User::create_in(&db, "Sam", "pw").await.unwrap();
        let now = access(&db, "a").await.unwrap();
        assert!(now.grants.is_empty());
        assert_ne!(now.revision, saved.revision);
        assert!(grant(&db, "a", &saved.revision, "tv", "TV", "Sam")
            .await
            .is_err());
        assert!(shared_with(&db, &new_member.id).await.unwrap().is_empty());
        grant(&db, "a", &now.revision, "tv", "TV", "Sam")
            .await
            .unwrap();
        User::delete_in(&db, "a").await.unwrap();
        assert!(shared_with(&db, &new_member.id).await.unwrap().is_empty());
    }
}
