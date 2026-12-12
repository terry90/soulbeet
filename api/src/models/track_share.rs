#[cfg(feature = "server")]
use crate::db::DB;
use serde::{Deserialize, Serialize};
#[cfg(feature = "server")]
use sqlx::SqlitePool;
#[cfg(feature = "server")]
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::Type))]
#[cfg_attr(feature = "server", sqlx(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum LinkMode {
    Hardlink,
    Reflink,
    Copy,
}

impl LinkMode {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkMode::Hardlink => "hardlink",
            LinkMode::Reflink => "reflink",
            LinkMode::Copy => "copy",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::Type))]
#[cfg_attr(feature = "server", sqlx(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum ShareOrigin {
    Ui,
    Mcp,
    Migration,
}

impl ShareOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            ShareOrigin::Ui => "ui",
            ShareOrigin::Mcp => "mcp",
            ShareOrigin::Migration => "migration",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareDirection {
    #[default]
    All,
    Incoming,
    Outgoing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct ShareHistoryEntry {
    pub id: String,
    pub batch_id: String,
    pub sender_user_id: String,
    pub sender_username: String,
    pub recipient_user_id: String,
    pub recipient_username: String,
    pub source_song_id: String,
    pub target_song_id: Option<String>,
    pub source_path: String,
    pub target_path: String,
    pub artist: String,
    pub album: String,
    pub title: String,
    pub link_mode: LinkMode,
    pub origin: ShareOrigin,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShareHistoryPage {
    pub entries: Vec<ShareHistoryEntry>,
    pub next_cursor: Option<String>,
}

#[cfg(feature = "server")]
pub struct NewTrackShare<'a> {
    pub batch_id: &'a str,
    pub sender_user_id: &'a str,
    pub recipient_user_id: &'a str,
    pub source_song_id: &'a str,
    pub target_song_id: Option<&'a str>,
    pub source_path: &'a str,
    pub target_path: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub title: &'a str,
    pub link_mode: LinkMode,
    pub origin: ShareOrigin,
}

#[cfg(feature = "server")]
pub struct TrackShareRow;

#[cfg(feature = "server")]
impl TrackShareRow {
    pub(crate) async fn insert_in(
        db: &SqlitePool,
        record: &NewTrackShare<'_>,
    ) -> Result<String, String> {
        let id = Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO track_shares (
                id, batch_id, sender_user_id, recipient_user_id,
                source_song_id, target_song_id, source_path, target_path,
                artist, album, title, link_mode, origin, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(record.batch_id)
        .bind(record.sender_user_id)
        .bind(record.recipient_user_id)
        .bind(record.source_song_id)
        .bind(record.target_song_id)
        .bind(record.source_path)
        .bind(record.target_path)
        .bind(record.artist)
        .bind(record.album)
        .bind(record.title)
        .bind(record.link_mode.as_str())
        .bind(record.origin.as_str())
        .bind(&now)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(id)
    }

    pub async fn page_for_user(
        user_id: &str,
        direction: ShareDirection,
        limit: usize,
        offset: usize,
    ) -> Result<ShareHistoryPage, String> {
        Self::page_for_user_in(&DB, user_id, direction, limit, offset).await
    }

    pub(crate) async fn page_for_user_in(
        db: &SqlitePool,
        user_id: &str,
        direction: ShareDirection,
        limit: usize,
        offset: usize,
    ) -> Result<ShareHistoryPage, String> {
        let limit = limit.clamp(1, 100);
        let limit_i64 = limit as i64;
        let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);
        let where_clause = match direction {
            ShareDirection::Incoming => "ts.recipient_user_id = ? AND ts.origin != 'migration'",
            ShareDirection::Outgoing => "ts.sender_user_id = ? AND ts.origin != 'migration'",
            ShareDirection::All => {
                "(ts.recipient_user_id = ? OR (ts.sender_user_id = ? AND ts.origin != 'migration'))"
            }
        };
        let sql = format!(
            "SELECT ts.id, ts.batch_id, COALESCE(ts.sender_user_id, '') AS sender_user_id, \
                    COALESCE(NULLIF(TRIM(su.username), ''), 'Former user') AS sender_username, \
                    ts.recipient_user_id, ru.username AS recipient_username, \
                    ts.source_song_id, ts.target_song_id, ts.source_path, ts.target_path, \
                    ts.artist, ts.album, ts.title, ts.link_mode, ts.origin, ts.created_at \
             FROM track_shares ts \
             LEFT JOIN users su ON su.id = ts.sender_user_id \
             JOIN users ru ON ru.id = ts.recipient_user_id \
             WHERE {where_clause} \
             ORDER BY ts.created_at DESC, ts.rowid DESC \
             LIMIT ? OFFSET ?"
        );
        let mut q = sqlx::query_as::<_, ShareHistoryEntry>(&sql).bind(user_id);
        if direction == ShareDirection::All {
            q = q.bind(user_id);
        }
        let mut rows = q
            .bind(limit_i64 + 1)
            .bind(offset_i64)
            .fetch_all(db)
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
        Ok(ShareHistoryPage {
            entries: rows,
            next_cursor,
        })
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::db::test_db;

    #[tokio::test]
    async fn page_for_user_excludes_other_users_migration_rows_and_hides_migrations_from_incoming_outgoing()
    {
        let db = test_db::migrated().await;
        for (id, name) in [("admin", "alice"), ("user2", "bob")] {
            sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
                .bind(id)
                .bind(name)
                .execute(&db)
                .await
                .unwrap();
        }

        // Admin migrates the same legacy track to both Alice (self) and Bob.
        for (recip, dst) in [
            ("admin", "/music/alice/01.flac"),
            ("user2", "/music/bob/01.flac"),
        ] {
            TrackShareRow::insert_in(
                &db,
                &NewTrackShare {
                    batch_id: "mig-1",
                    sender_user_id: "admin",
                    recipient_user_id: recip,
                    source_song_id: "s-leg-1",
                    target_song_id: None,
                    source_path: "/music/common/01.flac",
                    target_path: dst,
                    artist: "Artist",
                    album: "Album",
                    title: "Migrated Track",
                    link_mode: LinkMode::Hardlink,
                    origin: ShareOrigin::Migration,
                },
            )
            .await
            .unwrap();
        }

        // Regular outgoing share from Alice to Bob.
        TrackShareRow::insert_in(
            &db,
            &NewTrackShare {
                batch_id: "ui-1",
                sender_user_id: "admin",
                recipient_user_id: "user2",
                source_song_id: "s-ui-1",
                target_song_id: Some("t-ui-1"),
                source_path: "/music/alice/02.flac",
                target_path: "/music/bob/02.flac",
                artist: "Artist",
                album: "Album",
                title: "UI Share",
                link_mode: LinkMode::Hardlink,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();

        // Alice under All sees her own migration row ONCE + her UI share (NOT Bob's migration row).
        let alice_all = TrackShareRow::page_for_user_in(&db, "admin", ShareDirection::All, 50, 0)
            .await
            .unwrap();
        assert_eq!(alice_all.entries.len(), 2);
        let alice_migrations: Vec<&ShareHistoryEntry> = alice_all
            .entries
            .iter()
            .filter(|e| e.origin == ShareOrigin::Migration)
            .collect();
        assert_eq!(alice_migrations.len(), 1);
        assert_eq!(alice_migrations[0].recipient_user_id, "admin");

        // Alice under Incoming and Outgoing sees ZERO migration rows.
        let alice_in =
            TrackShareRow::page_for_user_in(&db, "admin", ShareDirection::Incoming, 50, 0)
                .await
                .unwrap();
        assert!(alice_in.entries.is_empty());

        let alice_out =
            TrackShareRow::page_for_user_in(&db, "admin", ShareDirection::Outgoing, 50, 0)
                .await
                .unwrap();
        assert_eq!(alice_out.entries.len(), 1);
        assert_eq!(alice_out.entries[0].origin, ShareOrigin::Ui);

        // Bob under All sees his own migration row + the incoming UI share.
        let bob_all = TrackShareRow::page_for_user_in(&db, "user2", ShareDirection::All, 50, 0)
            .await
            .unwrap();
        assert_eq!(bob_all.entries.len(), 2);
        let bob_in = TrackShareRow::page_for_user_in(&db, "user2", ShareDirection::Incoming, 50, 0)
            .await
            .unwrap();
        assert_eq!(bob_in.entries.len(), 1);
        assert_eq!(bob_in.entries[0].origin, ShareOrigin::Ui);
    }

    #[tokio::test]
    async fn page_for_user_clamps_extreme_offsets_without_wrapping_or_overflow() {
        let db = test_db::migrated().await;
        for (id, name) in [("u-sender", "sender"), ("u-recip", "recip")] {
            sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
                .bind(id)
                .bind(name)
                .execute(&db)
                .await
                .unwrap();
        }

        TrackShareRow::insert_in(
            &db,
            &NewTrackShare {
                batch_id: "b-offset",
                sender_user_id: "u-sender",
                recipient_user_id: "u-recip",
                source_song_id: "s-1",
                target_song_id: Some("t-1"),
                source_path: "/music/sender/01.flac",
                target_path: "/music/recip/01.flac",
                artist: "Artist",
                album: "Album",
                title: "Track",
                link_mode: LinkMode::Hardlink,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();

        for extreme_offset in [usize::MAX, i64::MAX as usize] {
            let page = TrackShareRow::page_for_user_in(
                &db,
                "u-recip",
                ShareDirection::Incoming,
                25,
                extreme_offset,
            )
            .await
            .unwrap();
            assert!(
                page.entries.is_empty(),
                "expected empty page for offset {extreme_offset}"
            );
            assert_eq!(page.next_cursor, None);
        }
    }
}
