use super::*;
use sqlx::migrate::{Migrate, MigrateError, Migration, Migrator};
use sqlx::{Connection, SqliteConnection};

async fn old_connection(path: &Path) -> SqliteConnection {
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .collation("auto_name", crate::auto_browse::compare_catalog_names);
    SqliteConnection::connect_with(&opts).await.unwrap()
}

async fn seed_library(mut conn: SqliteConnection) {
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, updated_at) VALUES ('ar', 'Artist', 1);
         INSERT INTO albums (id, name, artist_id, artist_name, updated_at)
            VALUES ('al', 'Album', 'ar', 'Artist', 1);
         INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, starred, updated_at)
            VALUES ('t', 'Song', 'ar', 'Artist', 'al', 'Album', 1, 1);
         INSERT INTO playback_session (id, queue_json, position_ms, updated_at)
            VALUES (1, '[\"t\"]', 42000, 1);
         INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, downloaded_at, last_accessed_at)
            VALUES ('t', 'saved.flac', 'flac', 100, 1, 1);
         INSERT INTO offline_pins (target_kind, target_id, pinned_at) VALUES ('track', 't', 1);
         INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at)
            VALUES ('pending', 'star', 't', '{}', 1),
                   ('rating', 'rate', 'r', '{\"kind\":\"rate\",\"song_id\":\"r\",\"rating\":1}', 1),
                   ('keep', 'keep', 'k', '{\"kind\":\"keep\",\"song_id\":\"k\",\"discovery_track_id\":null,\"target_folder_id\":null}', 1);",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
}

async fn verify_library(path: &Path) {
    for _ in 0..2 {
        let pool = open_pool(path).await.unwrap();
        let page = list_tracks(&pool, &TrackListQuery::default())
            .await
            .unwrap();
        assert_eq!(page.total_count, 1);
        assert!(page.tracks[0].starred);
        assert_eq!(page.tracks[0].id, "t");
        assert_eq!(list_artists(&pool).await.unwrap()[0].id, "ar");
        assert_eq!(list_albums(&pool, None).await.unwrap()[0].id, "al");
        let session = load_playback_session(&pool).await.unwrap().unwrap();
        assert_eq!(session.queue_track_ids, ["t"]);
        assert_eq!(session.position_ms, 42000);
        assert!(session.active_play.is_none());
        let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pending_discovery_plays")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(queued, 0);
        let unchecked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM unchecked_discovery_tracks")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(unchecked, 0);
        assert!(get_cursor(&pool, "discovery_map").await.unwrap().is_none());
        let retained: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM retained_audio")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(retained, 0);
        let saved: (String, i64, String) = sqlx::query_as(
            "SELECT d.local_path, p.is_manual, o.idempotency_key FROM offline_downloads d
             JOIN offline_pins p ON p.target_id = d.track_id
             JOIN mutation_outbox o ON o.song_id = d.track_id WHERE d.track_id = 't'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(saved, ("saved.flac".into(), 1, "pending".into()));
        let rating: crate::models::OutboxRow =
            sqlx::query_as("SELECT * FROM mutation_outbox WHERE idempotency_key = 'rating' AND dead_letter = 0")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<crate::OutboxMutation>(&rating.payload_json).unwrap(),
            crate::OutboxMutation::Rate {
                song_id: "r".into(),
                rating: 1,
                discovery_track_id: None,
            }
        );
        assert_eq!(crate::ratings::replaces(&pool, &rating).await.unwrap(), None);
        let keep: crate::models::OutboxRow =
            sqlx::query_as("SELECT * FROM mutation_outbox WHERE idempotency_key = 'keep' AND dead_letter = 0")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<crate::OutboxMutation>(&keep.payload_json).unwrap(),
            crate::OutboxMutation::Keep {
                song_id: "k".into(),
                discovery_track_id: None,
                target_folder_id: None,
            }
        );
        assert!(!crate::ratings::saw_no_one_star(&keep), "it takes one star away, as it did");
        pool.close().await;
    }
}

#[tokio::test]
async fn playback_session_preserves_occurrence_across_upgrade_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("client_core.db");
    let mut conn = old_connection(&path).await;
    conn.ensure_migrations_table().await.unwrap();
    for migration in MIGRATOR.iter().take_while(|m| m.version < 20261230000000) {
        conn.apply(migration).await.unwrap();
    }
    seed_library(conn).await;
    verify_library(&path).await;

    let pool = open_pool(&path).await.unwrap();
    let mut session = load_playback_session(&pool).await.unwrap().unwrap();
    session.queue_track_ids = vec!["t".into(), "u".into(), "t".into()];
    session.shuffle_order = vec![2, 0, 1];
    session.endless_indices = vec![2];
    session.pick_indices = vec![0, 1];
    session.updated_at = 1_700_000_100;
    session.current_index = 2;
    session.active_play = Some(ActiveDiscoveryPlay {
        play_id: "play-2".into(),
        song_id: "t".into(),
        discovery_track_id: Some("mix-1".into()),
        started_at_ms: 1_700_000_000_000,
        expected_server: "https://music.example".into(),
        expected_user_id: "listener".into(),
        generation: Some(3),
        is_preview: Some(true),
        listened_ms: 18_000,
        submitted: false,
    });
    save_playback_session(&pool, &session).await.unwrap();
    pool.close().await;
    let pool = open_pool(&path).await.unwrap();
    assert_eq!(load_playback_session(&pool).await.unwrap().unwrap(), session);
    session.active_play.as_mut().unwrap().submitted = true;
    save_playback_session(&pool, &session).await.unwrap();
    pool.close().await;

    let pool = open_pool(&path).await.unwrap();
    assert_eq!(load_playback_session(&pool).await.unwrap().unwrap(), session);
    session.current_index = 1;
    save_playback_session(&pool, &session).await.unwrap();
    session.active_play = None;
    assert_eq!(load_playback_session(&pool).await.unwrap().unwrap(), session);
    session.current_index = 0;
    save_playback_session(&pool, &session).await.unwrap();
    assert_eq!(load_playback_session(&pool).await.unwrap().unwrap(), session);

    // A version that knows nothing of the picks saves another queue, then this one comes back.
    sqlx::query("UPDATE playback_session SET queue_json = '[\"v\"]', updated_at = 1700000200")
        .execute(&pool)
        .await
        .unwrap();
    assert!(load_playback_session(&pool).await.unwrap().unwrap().pick_indices.is_empty());
}

#[tokio::test]
#[ignore = "scripts/check-upgrades.sh supplies the previous build's SQL"]
async fn upgrade_from_previous_build() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("client_core.db");
    let mut conn = old_connection(&path).await;
    let base = std::env::var_os("SOULBEET_UPGRADE_FROM").unwrap();
    let previous = Migrator::new(Path::new(&base).join("lib/client-core/migrations"))
        .await
        .unwrap();
    previous.run(&mut conn).await.unwrap();
    seed_library(conn).await;
    verify_library(&path).await;
}

#[tokio::test]
async fn early_manual_pins_upgrade_preserves_library_and_manual_choices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("client_core.db");
    let mut conn = old_connection(&path).await;
    conn.ensure_migrations_table().await.unwrap();
    for m in MIGRATOR.iter().take_while(|m| m.version < 20261225000000) {
        conn.apply(m).await.unwrap();
    }
    conn.execute(
        "INSERT INTO offline_pins (target_kind, target_id, pinned_at)
         VALUES ('starred', 'starred', 1), ('drive_mix', 'drive_mix', 1)",
    )
    .await
    .unwrap();
    let early = Migration::new(
        20261225000000,
        "manual pins".into(),
        sqlx::migrate::MigrationType::Simple,
        "-- Automatic collections must still observe Wi-Fi preferences. Before this
-- column existed, only dynamic targets could have been created by a rule.
ALTER TABLE offline_pins ADD COLUMN is_manual INTEGER NOT NULL DEFAULT 1;
UPDATE offline_pins SET is_manual = 0
WHERE target_kind IN ('starred', 'weekly_radar', 'seasonal_pack', 'drive_mix');
"
        .into(),
        false,
    );
    conn.apply(&early).await.unwrap();
    conn.execute("UPDATE offline_pins SET is_manual = 1 WHERE target_kind = 'drive_mix'")
        .await
        .unwrap();
    seed_library(conn).await;
    verify_library(&path).await;
    let pool = open_pool(&path).await.unwrap();
    let pins: Vec<(String, i64)> =
        sqlx::query_as("SELECT target_kind, is_manual FROM offline_pins ORDER BY target_kind")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        pins,
        [
            ("drive_mix".into(), 1),
            ("starred".into(), -1),
            ("track".into(), 1)
        ]
    );
}

#[tokio::test]
async fn unknown_migration_checksum_is_still_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("client_core.db");
    let pool = open_pool(&path).await.unwrap();
    pool.execute("UPDATE _sqlx_migrations SET checksum = X'00' WHERE version = 20261225000000")
        .await
        .unwrap();
    pool.close().await;
    assert!(matches!(
        open_pool(&path).await,
        Err(crate::error::CoreError::Migrate(
            MigrateError::VersionMismatch(20261225000000)
        ))
    ));
}

#[tokio::test]
async fn tracks_starred_at_upgrade_preserves_starred_and_orders_new_stars_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("client_core.db");
    let mut conn = old_connection(&path).await;
    conn.ensure_migrations_table().await.unwrap();
    for migration in MIGRATOR.iter().take_while(|m| m.version < 20261230000003) {
        conn.apply(migration).await.unwrap();
    }
    seed_library(conn).await;
    verify_library(&path).await;

    // Pre-upgrade starred track keeps starred = true with starred_at = None until synced.
    let pool = open_pool(&path).await.unwrap();
    let initial = list_starred_tracks(&pool).await.unwrap();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].id, "t");
    assert_eq!(initial[0].starred_at, None);

    // Backfill server timestamp on old track and add a newer starred track.
    let mut old_backfilled = initial[0].clone();
    old_backfilled.starred_at = Some(1_700_000_000_000);
    old_backfilled.updated_at = 9_999_999_999;
    upsert_track(&pool, &old_backfilled, false).await.unwrap();
    // Clear the seeded pending outbox row so the backfill applies cleanly.
    pool.execute("DELETE FROM mutation_outbox").await.unwrap();
    upsert_track(&pool, &old_backfilled, false).await.unwrap();

    let mut newer = old_backfilled.clone();
    newer.id = "t-newer".into();
    newer.title = "Zebra Song".into();
    newer.starred = true;
    newer.starred_at = Some(1_700_000_500_000);
    newer.updated_at = 9_999_999_999;
    upsert_track(&pool, &newer, false).await.unwrap();
    pool.close().await;

    // Second restart preserves starred_at and newest-first order.
    let pool = open_pool(&path).await.unwrap();
    let after_restart = list_starred_tracks(&pool).await.unwrap();
    assert_eq!(
        after_restart.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec!["t-newer", "t"]
    );
    assert_eq!(after_restart[0].starred_at, Some(1_700_000_500_000));
    assert_eq!(after_restart[1].starred_at, Some(1_700_000_000_000));
    pool.close().await;
}
