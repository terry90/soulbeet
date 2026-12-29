#[cfg(feature = "server")]
use dioxus::fullstack::Lazy;
#[cfg(feature = "server")]
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};
#[cfg(feature = "server")]
use std::{str::FromStr, time::Duration};

#[cfg(feature = "server")]
use crate::config::CONFIG;

#[cfg(feature = "server")]
pub(crate) static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The file a `sqlite:` or `sqlite://` database URL names; `None` for an
/// in-memory database or another kind of URL. Any `?query` suffix is stripped.
#[cfg(feature = "server")]
pub(crate) fn database_file(database_url: &str) -> Option<&std::path::Path> {
    let rest = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"))?;
    let path = rest.split('?').next().unwrap_or("");
    (!path.is_empty() && path != ":memory:").then(|| std::path::Path::new(path))
}

/// How long a statement waits for another connection's write lock before it
/// fails with "database is locked". SQLite's writers take turns; a search, a
/// job and the session checks of every page load write at the same time.
#[cfg(feature = "server")]
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// A connection idle this long is closed, and none lives longer than
/// `MAX_LIFETIME`, so a connection left holding a lock does not hold it
/// until the server restarts.
#[cfg(feature = "server")]
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
#[cfg(feature = "server")]
pub(crate) const MAX_LIFETIME: Duration = Duration::from_secs(30 * 60);

/// The connection settings for `database_url`: WAL, so readers never wait for
/// a writer (session checks no longer fail while a search is being recorded),
/// and `BUSY_TIMEOUT` for writers waiting on each other. WAL is stored in the
/// database file, so an existing database switches on its next start.
#[cfg(feature = "server")]
pub(crate) fn connect_options(database_url: &str) -> Result<SqliteConnectOptions, sqlx::Error> {
    Ok(SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(BUSY_TIMEOUT)
        .pragma("cache_size", "-16000")
        .pragma("temp_store", "MEMORY"))
}

#[cfg(feature = "server")]
pub(crate) fn pool_options() -> SqlitePoolOptions {
    SqlitePoolOptions::new()
        .max_connections(10)
        .idle_timeout(IDLE_TIMEOUT)
        .max_lifetime(MAX_LIFETIME)
}

#[cfg(feature = "server")]
pub static DB: Lazy<SqlitePool> = Lazy::new(|| async move {
    let database_url = CONFIG.database_url();

    if let Some(path) = database_file(database_url) {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).expect("Failed to create database directory");
            }
        }
    }

    let options = connect_options(database_url).expect("Invalid DATABASE_URL");
    let pool = pool_options()
        .connect_with(options)
        .await
        .expect("Failed to connect to database");

    migrate(&pool, shared::changelog::running_version())
        .await
        .expect("Failed to run migrations");

    dioxus::Ok(pool)
});

/// Runs the migrations. On a new database the accounts they seed are new
/// users, so they start at `running`, the version of this build: release
/// notes are for the accounts of an install that ran an earlier version.
#[cfg(feature = "server")]
pub(crate) async fn migrate(
    pool: &SqlitePool,
    running: shared::changelog::Version,
) -> Result<(), sqlx::Error> {
    let bundled = crate::first_owner::bundled_navidrome()
        && std::path::Path::new("/data-managed/first-run").is_file();
    migrate_install(pool, running, bundled, crate::first_owner::bundled_slskd()).await
}

#[cfg(feature = "server")]
pub(crate) async fn migrate_install(
    pool: &SqlitePool,
    running: shared::changelog::Version,
    bundled: bool,
    bundled_slskd: bool,
) -> Result<(), sqlx::Error> {
    use crate::first_owner::OWNER_PENDING;
    let new: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%')",
    )
    .fetch_one(pool)
    .await?;
    if new && bundled {
        // Persist intent before the first migration. If startup stops halfway
        // through, the next start must still retire the legacy seeded login.
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(include_str!("../migrations/20250201000001_app_config.sql"))
            .execute(&mut *tx)
            .await?;
        let source_key =
            crate::models::app_config::keys::backend_enabled(shared::backends::SLSKD.id);
        let mut flags = vec![(OWNER_PENDING, "seeding")];
        if bundled_slskd {
            flags.extend([
                ("setup_bundled", "true"),
                ("setup_sources_pending", "true"),
                (source_key.as_str(), "false"),
            ]);
        }
        for (key, value) in flags {
            sqlx::query("INSERT INTO app_config (key, value) VALUES (?, ?)")
                .bind(key)
                .bind(value)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    match MIGRATOR.run(pool).await {
        Err(sqlx::migrate::MigrateError::ExecuteMigration(
            sqlx::Error::Database(e),
            20261219000000,
        )) if e.is_unique_violation() => {
            migrate_duplicate_archival_requests(pool).await?;
        }
        result => result?,
    }
    let mut tx = pool.begin().await?;
    let seeded =
        sqlx::query("UPDATE app_config SET value = 'true' WHERE key = ? AND value = 'seeding'")
            .bind(OWNER_PENDING)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    if seeded == 1 {
        sqlx::query("DELETE FROM users WHERE id = ? AND username = 'admin'")
            .bind(crate::security::SEEDED_ADMIN_ID)
            .execute(&mut *tx)
            .await?;
    } else if new {
        sqlx::query("UPDATE users SET changelog_seen = ?")
            .bind(running.to_string())
            .execute(&mut *tx)
            .await?;
        // The original migrations seed the administrator with an older mix size and policies.
        let defaults =
            crate::models::user_settings::UserSettings::defaults(crate::security::SEEDED_ADMIN_ID);
        sqlx::query(
            "UPDATE user_settings SET last_search_type = ?, discovery_enabled = ?,
             discovery_track_count = ?, discovery_skip_live_recordings = ?,
             archival_upgrade_mode = ?, external_rating_sync_enabled = ? WHERE user_id = ?",
        )
        .bind(defaults.last_search_type)
        .bind(defaults.discovery_enabled)
        .bind(defaults.discovery_track_count)
        .bind(defaults.discovery_skip_live_recordings)
        .bind(defaults.archival_upgrade_mode)
        .bind(defaults.external_rating_sync_enabled)
        .bind(defaults.user_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

// Older servers could queue the same song under different artist or title spellings.
// Prefer the most advanced transfer so a restart can finish restoring its annotations.
#[cfg(feature = "server")]
async fn migrate_duplicate_archival_requests(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "WITH ranked AS (
             SELECT a.id, row_number() OVER (
                 PARTITION BY a.user_id, a.navidrome_song_id
                 ORDER BY (a.status = 'downloading') DESC,
                          CASE j.state WHEN 'done' THEN 5 WHEN 'indexing' THEN 4
                                       WHEN 'importing' THEN 3 WHEN 'downloading' THEN 2
                                       WHEN 'queued' THEN 1 ELSE 0 END DESC,
                          (j.id IS NOT NULL) DESC, json_valid(ctx.value) DESC,
                          (a.status = 'searching') DESC, a.created_at, a.rowid
             ) AS priority
             FROM archival_upgrade_jobs a
             LEFT JOIN jobs j ON a.status = 'downloading' AND j.id = a.job_id
                 AND j.user_id = a.user_id AND j.folder_id = a.folder_id
             LEFT JOIN app_config ctx ON ctx.key = 'archival_context:' || a.id
             WHERE a.navidrome_song_id IS NOT NULL AND a.navidrome_song_id != ''
               AND a.status IN ('queued', 'searching', 'downloading')
         )
         UPDATE archival_upgrade_jobs
         SET status = 'failed', last_error = 'Another upgrade was already requested for this song.',
             updated_at = datetime('now')
         WHERE id IN (SELECT id FROM ranked WHERE priority > 1)",
    )
    .execute(&mut *tx)
    .await?;
    MIGRATOR.run_direct(&mut *tx).await?;
    tx.commit().await
}

#[cfg(all(test, feature = "server"))]
pub(crate) mod test_db {
    use super::{migrate, MIGRATOR};
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sqlx::SqlitePool;
    use std::path::Path;

    pub const HARDENING: i64 = 20261114000000;
    pub const USERNAME_CASE: i64 = 20261115000001;
    pub const FOREIGN_FOLDER_CHOICES: i64 = 20261115000002;
    pub const DELETION_AUDIT: i64 = 20261116000004;
    pub const MCP_JOBS: i64 = 20261117000000;
    pub const DELETE_TOOLS: i64 = 20261120000000;
    pub const USER_CHANGE_NUMBERS: i64 = 20261123000000;
    pub const REPORT_REAL_PATH_STATUS: i64 = 20261124000000;
    pub const CHANGELOG_SEEN: i64 = 20261125000000;
    pub const REMOVE_LASTFM: i64 = 20261130000000;
    pub const BACKEND_ID: i64 = 20261203000000;
    pub const ITEM_BACKEND: i64 = 20261203000001;
    pub const BACKEND_TRANSFERS: i64 = 20261204000001;
    pub const LOSSY_FALLBACK: i64 = 20261205000002;
    pub const BATCH_ORIGIN_IMPORT: i64 = 20261209000000;
    pub const SINGLE_FOLDER_AND_SHARING: i64 = 20261210000000;

    pub async fn empty() -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory database")
    }

    pub async fn migrated() -> SqlitePool {
        let pool = empty().await;
        migrate(&pool, shared::changelog::running_version())
            .await
            .expect("migrations");
        pool
    }

    /// A migrated database in `dir/oauth.db` with up to 4 connections, for
    /// tests of writers running at once (`migrated` has one connection, which
    /// serializes them).
    pub async fn migrated_file(dir: &Path) -> SqlitePool {
        let options = SqliteConnectOptions::new()
            .filename(dir.join("oauth.db"))
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .expect("file database");
        migrate(&pool, shared::changelog::running_version())
            .await
            .expect("migrations");
        pool
    }

    pub async fn migrated_before(version: i64) -> SqlitePool {
        let pool = empty().await;
        for m in MIGRATOR.iter().filter(|m| m.version < version) {
            sqlx::raw_sql(&m.sql)
                .execute(&pool)
                .await
                .expect("migration");
        }
        pool
    }

    /// The migrated database plus accounts whose names differ only in letter
    /// case, as an install from before the rule can hold. Each has the id
    /// `id-<name>` and a password hash that no password matches.
    pub async fn colliding(names: &[&str]) -> SqlitePool {
        let pool = migrated_before(USERNAME_CASE).await;
        for name in names {
            sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
                .bind(format!("id-{name}"))
                .bind(name)
                .execute(&pool)
                .await
                .expect("user");
        }
        apply_from(&pool, USERNAME_CASE).await;
        pool
    }

    /// Applies the migration `version` and every later one, as an upgrade to
    /// this build does.
    pub async fn apply_from(pool: &SqlitePool, version: i64) {
        for m in MIGRATOR.iter().filter(|m| m.version >= version) {
            sqlx::raw_sql(&m.sql)
                .execute(pool)
                .await
                .expect("migration");
        }
    }

    pub async fn apply(pool: &SqlitePool, version: i64) {
        let m = MIGRATOR
            .iter()
            .find(|m| m.version == version)
            .expect("migration version exists");
        sqlx::raw_sql(&m.sql)
            .execute(pool)
            .await
            .expect("migration");
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::test_db;
    use sqlx::SqlitePool;

    /// A database file opened the way the server opens `DATABASE_URL`.
    async fn server_pool(dir: &std::path::Path) -> SqlitePool {
        let path = dir.join("soulbeet.db");
        let url = format!("sqlite:{}", path.display());
        super::pool_options()
            .connect_with(super::connect_options(&url).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    #[ignore = "scripts/check-upgrades.sh supplies the previous build's SQL"]
    async fn upgrade_from_previous_build() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::env::var_os("SOULBEET_UPGRADE_FROM").unwrap();
        let previous =
            sqlx::migrate::Migrator::new(std::path::Path::new(&base).join("api/migrations"))
                .await
                .unwrap();
        let db = server_pool(dir.path()).await;
        previous.run(&db).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO users (id, username, password_hash, changelog_seen)
                 VALUES ('listener', 'alice', 'saved-hash', '0.10.0');
             INSERT INTO user_settings (user_id, last_search_type) VALUES ('listener', 'album');",
        )
        .execute(&db)
        .await
        .unwrap();
        db.close().await;
        for _ in 0..2 {
            let db = server_pool(dir.path()).await;
            super::migrate(&db, shared::changelog::running_version())
                .await
                .unwrap();
            let saved: (String, String, String) = sqlx::query_as(
                "SELECT password_hash, changelog_seen, last_search_type
                 FROM users JOIN user_settings ON users.id = user_settings.user_id
                 WHERE users.username = 'alice'",
            )
            .fetch_one(&db)
            .await
            .unwrap();
            assert_eq!(
                saved,
                ("saved-hash".into(), "0.10.0".into(), "album".into())
            );
            assert!(sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&db)
                .await
                .unwrap()
                .is_empty());
            db.close().await;
        }
    }

    #[tokio::test]
    async fn duplicate_archival_requests_survive_upgrade_and_restart() {
        use sqlx::migrate::Migrate;

        let dir = tempfile::tempdir().unwrap();
        let db = server_pool(dir.path()).await;
        let mut conn = db.acquire().await.unwrap();
        conn.ensure_migrations_table().await.unwrap();
        for migration in super::MIGRATOR
            .iter()
            .take_while(|m| m.version < 20261219000000)
        {
            conn.apply(migration).await.unwrap();
        }
        drop(conn);
        for id in ["alice", "bob"] {
            insert_user(&db, id, id).await;
            insert_folder(&db, id, id).await;
        }
        sqlx::raw_sql(
            r#"INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, import_mode, state)
             VALUES ('transfer', 'alice', 'alice', 1, 1, '{}', 'singleton', 'downloading'),
                    ('other-transfer', 'alice', 'alice', 1, 1, '{}', 'singleton', 'downloading'),
                    ('imported', 'alice', 'alice', 2, 2, '{}', 'singleton', 'done');
             INSERT INTO app_config (key, value)
             VALUES ('archival_context:b', '{"finalize_attempts":1}'),
                    ('archival_context:i', '{"finalize_attempts":2}'),
                    ('archival_context:j', '{"finalize_attempts":3}');
             WITH requests(id, listener, song, artist, title, status, job_id) AS (VALUES
                 ('a', 'alice', 'song', 'A', 'One', 'downloading', NULL),
                 ('b', 'alice', 'song', 'A & B', 'One', 'downloading', 'transfer'),
                 ('c', 'alice', 'song', 'C', 'One', 'completed', 'past'),
                 ('d', 'bob', 'song', 'A', 'One', 'queued', NULL),
                 ('e', 'alice', 'other', 'A', 'Two', 'queued', NULL),
                 ('f', 'alice', 'other', 'B', 'Two', 'queued', NULL),
                 ('g', 'alice', '', 'A', 'Three', 'queued', NULL),
                 ('h', 'alice', '', 'B', 'Three', 'queued', NULL),
                 ('i', 'alice', 'second', 'A', 'Four', 'downloading', 'other-transfer'),
                 ('j', 'alice', 'second', 'B', 'Four', 'downloading', 'imported')
             )
             INSERT INTO archival_upgrade_jobs
                 (id, user_id, folder_id, navidrome_song_id, artist, title, original_codec,
                  original_backend, trigger_reason, status, job_id)
             SELECT id, listener, listener, song, artist, title, 'mp3', 'archive', 'keep', status, job_id
             FROM requests ORDER BY id;"#,
        )
        .execute(&db)
        .await
        .unwrap();
        db.close().await;

        for _ in 0..2 {
            let db = server_pool(dir.path()).await;
            super::migrate(&db, shared::changelog::running_version())
                .await
                .unwrap();
            let rows: Vec<(String, String, Option<String>)> =
                sqlx::query_as("SELECT id, status, job_id FROM archival_upgrade_jobs ORDER BY id")
                    .fetch_all(&db)
                    .await
                    .unwrap();
            assert_eq!(
                rows,
                [
                    ("a".into(), "failed".into(), None),
                    ("b".into(), "downloading".into(), Some("transfer".into())),
                    ("c".into(), "completed".into(), Some("past".into())),
                    ("d".into(), "queued".into(), None),
                    ("e".into(), "queued".into(), None),
                    ("f".into(), "failed".into(), None),
                    ("g".into(), "queued".into(), None),
                    ("h".into(), "queued".into(), None),
                    ("i".into(), "failed".into(), Some("other-transfer".into())),
                    ("j".into(), "downloading".into(), Some("imported".into())),
                ]
            );
            let contexts: Vec<i64> = sqlx::query_scalar(
                "SELECT json_extract(value, '$.finalize_attempts') FROM app_config
                 WHERE key LIKE 'archival_context:%' ORDER BY key",
            )
            .fetch_all(&db)
            .await
            .unwrap();
            assert_eq!(contexts, [1, 2, 3]);
            let duplicate =
                sqlx::query("UPDATE archival_upgrade_jobs SET status = 'queued' WHERE id = 'a'")
                    .execute(&db)
                    .await
                    .unwrap_err();
            assert!(duplicate.as_database_error().unwrap().is_unique_violation());
            db.close().await;
        }
    }

    #[tokio::test]
    async fn listener_settings_upgrade_preserves_absent_partial_and_customized_rows() {
        use crate::models::user_settings::{ArchivalUpgradeMode, UserSettings};

        let db = test_db::migrated_before(20261230000000).await;
        for id in ["absent", "partial", "custom"] {
            insert_user(&db, id, id).await;
        }
        sqlx::raw_sql(
            r#"INSERT INTO user_settings(user_id, discovery_last_generated_at) VALUES ('partial', 'yesterday');
               INSERT INTO user_settings(user_id, discovery_track_count, discovery_lifetime_days,
                   discovery_playlist_name, discovery_navidrome_playlist_id, discovery_profiles,
                   discovery_enabled, auto_delete_enabled, external_rating_sync_enabled, accept_shares,
                   archival_upgrade_mode, endless_batch_size, listenbrainz_token, locale)
               VALUES ('custom', 32, '{"Balanced":112}', '{"Balanced":"Home"}', '{"Balanced":"id-1"}',
                   'Balanced', 1, 1, 0, 0, 'off', 19, 'saved', 'fr');"#,
        ).execute(&db).await.unwrap();
        test_db::apply_from(&db, 20261230000000).await;
        let absent = UserSettings::get_in(&db, "absent").await.unwrap();
        assert_eq!(
            absent,
            UserSettings {
                discovery_enabled: false,
                discovery_skip_live_recordings: false,
                external_rating_sync_enabled: true,
                archival_upgrade_mode: ArchivalUpgradeMode::KeptOnly,
                ..UserSettings::defaults("absent")
            }
        );
        let partial = UserSettings::get_in(&db, "partial").await.unwrap();
        assert_eq!(partial.last_search_type.as_deref(), Some("track"));
        assert_eq!(
            partial.discovery_last_generated_at.as_deref(),
            Some("yesterday")
        );
        assert_eq!(partial.discovery_track_count, "20");
        assert_eq!(partial.discovery_lifetime_days, "7");
        assert_eq!(partial.track_count_for_profile("Conservative"), 6);
        assert_eq!(partial.track_count_for_profile("Adventurous"), 8);
        assert_eq!(partial.parse_lifetime_days()["Balanced"], 7);
        let custom = UserSettings::get_in(&db, "custom").await.unwrap();
        assert_eq!(custom.track_count_for_profile("Adventurous"), 12);
        assert_eq!(custom.parse_lifetime_days()["Balanced"], 112);
        assert_eq!(custom.discovery_playlist_name, r#"{"Balanced":"Home"}"#);
        assert_eq!(
            custom.discovery_navidrome_playlist_id.as_deref(),
            Some(r#"{"Balanced":"id-1"}"#)
        );
        assert_eq!(custom.discovery_profiles, "Balanced");
        assert!(custom.auto_delete_enabled && custom.discovery_enabled);
        assert!(!custom.external_rating_sync_enabled && !custom.accept_shares);
        assert_eq!(custom.archival_upgrade_mode, ArchivalUpgradeMode::Off);
        assert_eq!(custom.endless_batch_size, 19);
        assert_eq!(custom.listenbrainz_token.as_deref(), Some("saved"));
        assert_eq!(custom.locale.as_deref(), Some("fr"));
        for row in [absent, partial, custom] {
            assert!(!row.lrclib_word_timing);
            assert!(!row.scrobble_discovery_previews);
            assert_eq!(row.scrobble_discovery_generation, 0);
        }
        for invalid in [
            "lrclib_word_timing = 2",
            "scrobble_discovery_previews = 2",
            "scrobble_discovery_generation = -1",
        ] {
            assert!(sqlx::query(&format!("UPDATE user_settings SET {invalid}"))
                .execute(&db)
                .await
                .is_err());
        }
    }

    #[tokio::test]
    async fn fresh_accounts_and_history_choices_survive_restarts() {
        use crate::core::{settings::update_in, test_ctx};
        use crate::models::user_settings::{UpdateUserSettings, UserSettings};
        use crate::services::NavidromeLookupError;
        use crate::test_navidrome::NavidromeFor;
        let dir = tempfile::tempdir().unwrap();
        let running = shared::changelog::running_version();
        let ctx = test_ctx("listener");
        let navi = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        for generation in 0..=3 {
            let db = server_pool(dir.path()).await;
            super::migrate(&db, running).await.unwrap();
            let admin = UserSettings::get_in(&db, SEEDED).await.unwrap();
            assert_eq!(admin, UserSettings::defaults(SEEDED));
            if generation == 0 {
                insert_user(&db, "listener", "listener").await;
            }
            let saved = UserSettings::get_in(&db, "listener").await.unwrap();
            assert_eq!(saved.scrobble_discovery_generation, generation);
            assert_eq!(saved.scrobble_discovery_previews, generation % 2 == 1);
            assert_eq!(saved.lrclib_word_timing, generation > 0);
            if generation < 3 {
                let edit = UpdateUserSettings {
                    expected_user_id: Some(ctx.user_id.clone()),
                    expected_scrobble_discovery_generation: Some(generation),
                    scrobble_discovery_previews: Some(!saved.scrobble_discovery_previews),
                    lrclib_word_timing: (generation == 0).then_some(true),
                    ..Default::default()
                };
                let result = update_in(&db, &navi, None, &ctx, edit).await.unwrap();
                assert_eq!(result.scrobble_discovery_generation, generation + 1);
            }
            db.close().await;
        }
    }

    #[tokio::test]
    async fn the_server_database_uses_wal_and_waits_for_writers() {
        let dir = tempfile::tempdir().unwrap();
        let db = server_pool(dir.path()).await;
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(mode, "wal");
        let timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(timeout, super::BUSY_TIMEOUT.as_millis() as i64);
        let fks: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(fks, 1);
        let sync: i64 = sqlx::query_scalar("PRAGMA synchronous")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(sync, 1); // NORMAL
        let cache_size: i64 = sqlx::query_scalar("PRAGMA cache_size")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(cache_size, -16000);
        let temp_store: i64 = sqlx::query_scalar("PRAGMA temp_store")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(temp_store, 2); // MEMORY
    }

    #[tokio::test]
    async fn database_file_strips_scheme_and_query_and_creates_missing_db() {
        assert_eq!(
            super::database_file("sqlite:data/app.db?mode=rwc"),
            Some(std::path::Path::new("data/app.db"))
        );
        assert_eq!(
            super::database_file("sqlite://data/app.db?foreign_keys=false"),
            Some(std::path::Path::new("data/app.db"))
        );
        assert_eq!(super::database_file("sqlite::memory:"), None);
        assert_eq!(super::database_file("sqlite::memory:?cache=shared"), None);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fresh.db");
        assert!(!path.exists());
        let url = format!("sqlite:{}?mode=rwc", path.display());
        let db = super::pool_options()
            .connect_with(super::connect_options(&url).unwrap())
            .await
            .unwrap();
        assert!(path.exists());
        let fks: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(fks, 1);
    }

    #[tokio::test]
    async fn a_reader_does_not_wait_for_an_open_write() {
        let dir = tempfile::tempdir().unwrap();
        let db = server_pool(dir.path()).await;
        sqlx::query("CREATE TABLE t (x INTEGER)")
            .execute(&db)
            .await
            .unwrap();
        // EXCLUSIVE holds the lock a rollback-journal commit takes. Without
        // WAL this read waits for it, then fails with "database is locked";
        // in WAL mode it does not stop readers.
        let mut writer = db.begin_with("BEGIN EXCLUSIVE").await.unwrap();
        sqlx::query("INSERT INTO t (x) VALUES (1)")
            .execute(&mut *writer)
            .await
            .unwrap();
        let seen = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM t").fetch_one(&db),
        )
        .await
        .expect("the read waited for the writer")
        .unwrap();
        assert_eq!(seen, 0);
        writer.commit().await.unwrap();
    }

    const SEEDED: &str = "00000000-0000-0000-0000-000000000000";

    async fn insert_user(db: &SqlitePool, id: &str, name: &str) {
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
            .bind(id)
            .bind(name)
            .execute(db)
            .await
            .unwrap();
    }

    async fn insert_folder(db: &SqlitePool, user: &str, path: &str) {
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES (?, ?, 'f', ?)")
            .bind(path)
            .bind(user)
            .bind(path)
            .execute(db)
            .await
            .unwrap();
    }

    async fn role_of(db: &SqlitePool, id: &str) -> String {
        sqlx::query_scalar("SELECT role FROM users WHERE id = ?")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn version_of(db: &SqlitePool, id: &str) -> i64 {
        sqlx::query_scalar("SELECT credentials_version FROM users WHERE id = ?")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn hardening_makes_the_seeded_admin_an_admin() {
        let db = test_db::migrated_before(test_db::HARDENING).await;
        insert_user(&db, "u1", "bob").await;
        test_db::apply(&db, test_db::HARDENING).await;
        assert_eq!(role_of(&db, SEEDED).await, "admin");
        assert_eq!(role_of(&db, "u1").await, "user");
        assert_eq!(version_of(&db, "u1").await, 0);
    }

    #[tokio::test]
    async fn hardening_promotes_the_first_user_when_the_seeded_admin_is_gone() {
        let db = test_db::migrated_before(test_db::HARDENING).await;
        sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(SEEDED)
            .execute(&db)
            .await
            .unwrap();
        insert_user(&db, "u1", "bob").await;
        insert_user(&db, "u2", "eve").await;
        test_db::apply(&db, test_db::HARDENING).await;
        assert_eq!(role_of(&db, "u1").await, "admin");
        assert_eq!(role_of(&db, "u2").await, "user");
    }

    #[tokio::test]
    async fn hardening_approves_the_parents_of_admin_folders() {
        let db = test_db::migrated_before(test_db::HARDENING).await;
        insert_user(&db, "u1", "bob").await;
        for path in ["/music/admin", "/srv/a/b/", "/music/other", "/top"] {
            insert_folder(&db, SEEDED, path).await;
        }
        insert_folder(&db, "u1", "/home/bob/music").await;
        test_db::apply(&db, test_db::HARDENING).await;
        let roots: Vec<String> = sqlx::query_scalar("SELECT path FROM folder_roots ORDER BY path")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(roots, vec!["/music", "/srv/a"]);
    }

    async fn folder_choices(db: &SqlitePool, user: &str) -> (Option<String>, Option<String>) {
        sqlx::query_as(
            "SELECT discovery_folder_id, default_download_folder_id FROM user_settings \
             WHERE user_id = ?",
        )
        .bind(user)
        .fetch_one(db)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn folder_choices_naming_another_users_folder_are_cleared() {
        let db = test_db::migrated_before(test_db::FOREIGN_FOLDER_CHOICES).await;
        insert_user(&db, "u1", "bob").await;
        insert_user(&db, "u2", "eve").await;
        insert_folder(&db, "u1", "/music/bob").await;
        insert_folder(&db, "u2", "/music/eve").await;
        // Bob chose Eve's folder for both; Eve chose her own and a folder
        // that no longer exists.
        for (user, discovery, download) in [
            ("u1", "/music/eve", "/music/eve"),
            ("u2", "/music/eve", "gone"),
        ] {
            sqlx::query(
                "INSERT INTO user_settings (user_id, discovery_folder_id, default_download_folder_id) \
                 VALUES (?, ?, ?)",
            )
            .bind(user)
            .bind(discovery)
            .bind(download)
            .execute(&db)
            .await
            .unwrap();
        }
        test_db::apply(&db, test_db::FOREIGN_FOLDER_CHOICES).await;
        assert_eq!(folder_choices(&db, "u1").await, (None, None));
        assert_eq!(
            folder_choices(&db, "u2").await,
            (Some("/music/eve".into()), Some("gone".into()))
        );
    }

    /// One client, one grant and one token for `user`.
    async fn grant_for(db: &SqlitePool, user: &str) {
        sqlx::query(
            "INSERT OR IGNORE INTO oauth_clients (client_id, kind, redirect_uris, created_at) \
             VALUES ('dcr_c', 'dcr', '[\"https://claude.ai/api/mcp/auth_callback\"]', 0)",
        )
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO oauth_grants (id, user_id, client_id, redirect_uri, resource, scope, created_at) \
             VALUES (?, ?, 'dcr_c', 'https://claude.ai/api/mcp/auth_callback', \
             'https://music.example.com/mcp', 'soulful', 0)",
        )
        .bind(format!("g-{user}"))
        .bind(user)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO oauth_tokens (token_hash, grant_id, kind, expires_at) \
             VALUES (?, ?, 'access', 9999999999)",
        )
        .bind(format!("h-{user}"))
        .bind(format!("g-{user}"))
        .execute(db)
        .await
        .unwrap();
    }

    /// (grants, tokens) of `user`.
    async fn grants_of(db: &SqlitePool, user: &str) -> (i64, i64) {
        let grants: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM oauth_grants WHERE user_id = ?")
            .bind(user)
            .fetch_one(db)
            .await
            .unwrap();
        let tokens: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM oauth_tokens WHERE grant_id = ?")
                .bind(format!("g-{user}"))
                .fetch_one(db)
                .await
                .unwrap();
        (grants, tokens)
    }

    /// One unredeemed code and one consent request waiting for `user`; the
    /// client of `grant_for` must exist.
    async fn pending_for(db: &SqlitePool, user: &str) {
        sqlx::query(
            "INSERT INTO oauth_codes (code_hash, user_id, client_id, redirect_uri, \
             code_challenge, scope, resource, expires_at) \
             VALUES (?, ?, 'dcr_c', 'https://claude.ai/api/mcp/auth_callback', 'x', 'soulful', \
             'https://music.example.com/mcp', 9999999999)",
        )
        .bind(format!("c-{user}"))
        .bind(user)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO oauth_requests (id_hash, user_id, client_id, client_kind, \
             client_redirect_uris, redirect_uri, code_challenge, scope, resource, expires_at) \
             VALUES (?, ?, 'dcr_c', 'dcr', '[\"https://claude.ai/api/mcp/auth_callback\"]', \
             'https://claude.ai/api/mcp/auth_callback', 'x', 'soulful', \
             'https://music.example.com/mcp', 9999999999)",
        )
        .bind(format!("r-{user}"))
        .bind(user)
        .execute(db)
        .await
        .unwrap();
    }

    /// (codes, consent requests) of `user`.
    async fn pending_of(db: &SqlitePool, user: &str) -> (i64, i64) {
        let codes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM oauth_codes WHERE user_id = ?")
            .bind(user)
            .fetch_one(db)
            .await
            .unwrap();
        let requests: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM oauth_requests WHERE user_id = ?")
                .bind(user)
                .fetch_one(db)
                .await
                .unwrap();
        (codes, requests)
    }

    #[tokio::test]
    async fn a_credential_change_ends_the_users_connected_apps() {
        let db = test_db::migrated().await;
        insert_user(&db, "u1", "bob").await;
        insert_user(&db, "u2", "eve").await;
        for user in ["u1", "u2"] {
            grant_for(&db, user).await;
            pending_for(&db, user).await;
        }
        sqlx::query(
            "UPDATE users SET credentials_version = credentials_version + 1 WHERE id = 'u1'",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(grants_of(&db, "u1").await, (0, 0));
        assert_eq!(pending_of(&db, "u1").await, (0, 0));
        assert_eq!(grants_of(&db, "u2").await, (1, 1));
        assert_eq!(pending_of(&db, "u2").await, (1, 1));
    }

    #[tokio::test]
    async fn an_update_that_keeps_the_version_keeps_the_apps() {
        // The Navidrome login adds (navidrome_token IS NULL): 0 for a linked
        // row (User::link_navidrome_in).
        let db = test_db::migrated().await;
        insert_user(&db, "u1", "bob").await;
        grant_for(&db, "u1").await;
        sqlx::query(
            "UPDATE users SET credentials_version = credentials_version + 0, \
             navidrome_status = 'connected' WHERE id = 'u1'",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(grants_of(&db, "u1").await, (1, 1));
    }

    #[tokio::test]
    async fn deleting_a_user_deletes_their_apps() {
        let db = test_db::migrated().await;
        insert_user(&db, "u1", "bob").await;
        insert_user(&db, "u2", "eve").await;
        grant_for(&db, "u1").await;
        grant_for(&db, "u2").await;
        sqlx::query("DELETE FROM users WHERE id = 'u1'")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            (grants_of(&db, "u1").await, grants_of(&db, "u2").await),
            ((0, 0), (1, 1))
        );
    }

    #[tokio::test]
    async fn deleting_a_client_deletes_its_grants_and_codes() {
        let db = test_db::migrated().await;
        insert_user(&db, "u1", "bob").await;
        grant_for(&db, "u1").await;
        sqlx::query(
            "INSERT INTO oauth_codes (code_hash, user_id, client_id, redirect_uri, \
             code_challenge, scope, resource, expires_at) \
             VALUES ('c', 'u1', 'dcr_c', 'https://claude.ai/api/mcp/auth_callback', 'x', \
             'soulful', 'https://music.example.com/mcp', 0)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("DELETE FROM oauth_clients WHERE client_id = 'dcr_c'")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(grants_of(&db, "u1").await, (0, 0));
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM oauth_codes")
                .fetch_one(&db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn a_file_database_holds_four_connections_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = test_db::migrated_file(dir.path()).await;
        let mut held = Vec::new();
        for _ in 0..4 {
            held.push(db.acquire().await.unwrap());
        }
        assert_eq!(db.size(), 4);
    }

    #[tokio::test]
    async fn the_migration_gives_existing_jobs_a_batch_and_a_kind() {
        let db = test_db::migrated_before(test_db::MCP_JOBS).await;
        insert_user(&db, "u1", "bob").await;
        insert_folder(&db, "u1", "/music/bob").await;
        let album = r#"{"album":{"id":"r1","title":"Winter Songs","artist":"Marrow Choir","release_date":null},"tracks":[]}"#;
        let track = r#"{"album":null,"tracks":[]}"#;
        for (id, wanted, label) in [
            ("j-album", album, "Winter Songs"),
            ("j-track", track, "O Holy Night"),
        ] {
            sqlx::query(
                "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, \
                 import_mode, state, batch_label) VALUES (?, 'u1', '/music/bob', 7, 7, ?, 'album', 'done', ?)",
            )
            .bind(id)
            .bind(wanted)
            .bind(label)
            .execute(&db)
            .await
            .unwrap();
        }
        test_db::apply(&db, test_db::MCP_JOBS).await;
        let jobs: Vec<(String, String, i64, Option<String>, String, String)> = sqlx::query_as(
            "SELECT j.id, b.id, b.created_at, b.label, b.origin, j.kind \
             FROM jobs j JOIN batches b ON b.id = j.batch_id ORDER BY j.id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            jobs,
            vec![
                (
                    "j-album".into(),
                    "j-album".into(),
                    7,
                    Some("Winter Songs".into()),
                    "ui".into(),
                    "album".into()
                ),
                (
                    "j-track".into(),
                    "j-track".into(),
                    7,
                    Some("O Holy Night".into()),
                    "ui".into(),
                    "track".into()
                ),
            ]
        );
    }

    #[tokio::test]
    async fn a_user_marked_for_report_real_path_is_connected() {
        let db = test_db::migrated_before(test_db::REPORT_REAL_PATH_STATUS).await;
        insert_user(&db, "u1", "bob").await;
        insert_user(&db, "u2", "carol").await;
        for (id, status) in [("u1", "missing_report_real_path"), ("u2", "offline")] {
            sqlx::query("UPDATE users SET navidrome_status = ? WHERE id = ?")
                .bind(status)
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }
        test_db::apply(&db, test_db::REPORT_REAL_PATH_STATUS).await;
        let statuses: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, navidrome_status FROM users WHERE id IN ('u1', 'u2') ORDER BY id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            statuses,
            vec![
                ("u1".to_string(), "connected".to_string()),
                ("u2".to_string(), "offline".to_string())
            ]
        );
    }

    async fn changelog_seen_of(db: &SqlitePool, id: &str) -> String {
        sqlx::query_scalar("SELECT changelog_seen FROM users WHERE id = ?")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn accounts_from_before_release_notes_have_seen_0_8_0() {
        let db = test_db::migrated_before(test_db::CHANGELOG_SEEN).await;
        insert_user(&db, "u1", "bob").await;
        test_db::apply(&db, test_db::CHANGELOG_SEEN).await;
        assert_eq!(changelog_seen_of(&db, SEEDED).await, "0.8.0");
        assert_eq!(changelog_seen_of(&db, "u1").await, "0.8.0");
    }

    #[tokio::test]
    async fn a_new_install_starts_its_seeded_admin_at_the_running_version() {
        let db = test_db::empty().await;
        let running = shared::changelog::Version::parse("9.4.1").unwrap();
        super::migrate(&db, running).await.unwrap();
        assert_eq!(changelog_seen_of(&db, SEEDED).await, "9.4.1");

        // A later start migrates an existing database, which keeps what each account saw.
        insert_user(&db, "u1", "bob").await;
        sqlx::query("UPDATE users SET changelog_seen = '0.9.0' WHERE id = 'u1'")
            .execute(&db)
            .await
            .unwrap();
        let newer = shared::changelog::Version::parse("9.5.0").unwrap();
        super::migrate(&db, newer).await.unwrap();
        assert_eq!(changelog_seen_of(&db, SEEDED).await, "9.4.1");
        assert_eq!(changelog_seen_of(&db, "u1").await, "0.9.0");
    }

    #[tokio::test]
    async fn a_jobs_user_change_number_starts_at_its_change_number() {
        let db = test_db::migrated_before(test_db::USER_CHANGE_NUMBERS).await;
        insert_user(&db, "u1", "bob").await;
        insert_folder(&db, "u1", "/music/bob").await;
        sqlx::query(
            "INSERT INTO batches (id, user_id, origin, created_at) VALUES ('b1', 'u1', 'ui', 7)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, \
             import_mode, state, batch_id, kind, changed_seq) \
             VALUES ('j1', 'u1', '/music/bob', 7, 7, '{}', 'album', 'done', 'b1', 'album', 41)",
        )
        .execute(&db)
        .await
        .unwrap();
        test_db::apply(&db, test_db::USER_CHANGE_NUMBERS).await;
        let seq: i64 = sqlx::query_scalar("SELECT user_seq FROM jobs WHERE id = 'j1'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(seq, 41);
    }

    #[tokio::test]
    async fn rows_of_soulseek_transfers_name_the_slskd_backend() {
        let db = test_db::migrated_before(test_db::BACKEND_ID).await;
        insert_user(&db, "u1", "bob").await;
        insert_folder(&db, "u1", "/music/bob").await;
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, \
             import_mode, state) VALUES ('j1', 'u1', '/music/bob', 7, 7, '{}', 'album', 'done')",
        )
        .execute(&db)
        .await
        .unwrap();
        let import = |rows: &str| {
            format!(
                r#"{{"sources":[],"target":"/music/bob","album":true,"rows":{rows},"keep":"x"}}"#
            )
        };
        let rows = [
            (
                "soulseek",
                r#"{"item":"a","backend":"soulseek","batch_id":"b1"}"#,
            ),
            ("no_backend_with_batch", r#"{"item":"b","batch_id":"b1"}"#),
            ("no_backend_no_batch", r#"{"item":"c"}"#),
            (
                "other_backend",
                r#"{"item":"d","backend":"x","batch_id":"b1"}"#,
            ),
        ];
        for (i, (_, row)) in rows.iter().enumerate() {
            sqlx::query(
                "INSERT INTO job_tracks (job_id, slot, state, last_row) VALUES ('j1', ?, 'done', ?)",
            )
            .bind(i as i64)
            .bind(row)
            .execute(&db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO job_attempts (job_id, slot, n, last_row) VALUES ('j1', ?, 1, ?)",
            )
            .bind(i as i64)
            .bind(row)
            .execute(&db)
            .await
            .unwrap();
        }
        let three = format!("[[0,{}],[1,{}],[2,{}]]", rows[0].1, rows[1].1, rows[2].1);
        for (slot, json) in [(10, import(&three)), (11, import("[]"))] {
            sqlx::query(
                "INSERT INTO job_tracks (job_id, slot, state, import_job) VALUES ('j1', ?, 'done', ?)",
            )
            .bind(slot)
            .bind(json)
            .execute(&db)
            .await
            .unwrap();
        }
        test_db::apply(&db, test_db::BACKEND_ID).await;
        let expected = [
            r#"{"item":"a","backend":"slskd","batch_id":"b1"}"#,
            r#"{"item":"b","batch_id":"b1","backend":"slskd"}"#,
            r#"{"item":"c"}"#,
            r#"{"item":"d","backend":"x","batch_id":"b1"}"#,
        ];
        for table in ["job_tracks", "job_attempts"] {
            let stored: Vec<String> = sqlx::query_scalar(&format!(
                "SELECT last_row FROM {table} WHERE slot < 4 ORDER BY slot"
            ))
            .fetch_all(&db)
            .await
            .unwrap();
            let stored: Vec<serde_json::Value> = stored
                .iter()
                .map(|r| serde_json::from_str(r).unwrap())
                .collect();
            let expected: Vec<serde_json::Value> = expected
                .iter()
                .map(|r| serde_json::from_str(r).unwrap())
                .collect();
            assert_eq!(stored, expected, "{table}");
        }
        let imports: Vec<String> =
            sqlx::query_scalar("SELECT import_job FROM job_tracks WHERE slot >= 10 ORDER BY slot")
                .fetch_all(&db)
                .await
                .unwrap();
        let imports: Vec<serde_json::Value> = imports
            .iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect();
        let migrated = format!(
            "[[0,{}],[1,{}],[2,{}]]",
            expected[0], expected[1], expected[2]
        );
        assert_eq!(
            imports,
            vec![
                serde_json::from_str::<serde_json::Value>(&import(&migrated)).unwrap(),
                serde_json::from_str::<serde_json::Value>(&import("[]")).unwrap(),
            ]
        );
    }

    #[tokio::test]
    async fn stored_items_name_the_slskd_backend_and_keep_their_order() {
        let db = test_db::migrated_before(test_db::ITEM_BACKEND).await;
        insert_user(&db, "u1", "bob").await;
        insert_folder(&db, "u1", "/music/bob").await;
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, \
             import_mode, state) VALUES ('j1', 'u1', '/music/bob', 7, 7, '{}', 'album', 'done')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO job_tracks (job_id, slot, state) VALUES ('j1', 0, 'done')")
            .execute(&db)
            .await
            .unwrap();
        for (n, candidate) in [(1, Some(r#"{"id":"a","source":"p"}"#)), (2, None)] {
            sqlx::query(
                "INSERT INTO job_attempts (job_id, slot, n, candidate) VALUES ('j1', 0, ?, ?)",
            )
            .bind(n)
            .bind(candidate)
            .execute(&db)
            .await
            .unwrap();
        }
        let item = |id: &str| format!(r#"{{"id":"{id}","source":"p"}}"#);
        let group = |name: &str, items: &[&str]| {
            let items: Vec<String> = items.iter().map(|i| item(i)).collect();
            format!(r#"{{"source":"{name}","items":[{}]}}"#, items.join(","))
        };
        let found = format!(
            "[{},{},{}]",
            group("g0", &["a", "b"]),
            group("g1", &["c", "d"]),
            group("g2", &["e", "f"])
        );
        for (id, candidates) in [
            ("s1", Some(found.as_str())),
            ("s2", Some("[]")),
            ("s3", None),
        ] {
            sqlx::query(
                "INSERT INTO searches (id, user_id, expires_at, query, candidates) \
                 VALUES (?, 'u1', 9, '{}', ?)",
            )
            .bind(id)
            .bind(candidates)
            .execute(&db)
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO searches (id, user_id, expires_at, query, candidates) VALUES ('s4', 'u1', 9, '{}', ?)")
            .bind(r#"[{"source":"g","items":[]}]"#)
            .execute(&db)
            .await
            .unwrap();
        test_db::apply(&db, test_db::ITEM_BACKEND).await;

        let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        let stored: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id, candidates FROM searches ORDER BY id")
                .fetch_all(&db)
                .await
                .unwrap();
        let with_backend = |g: &str, items: &[&str]| {
            let items: Vec<String> = items
                .iter()
                .map(|i| format!(r#"{{"id":"{i}","source":"p","backend":"slskd"}}"#))
                .collect();
            format!(r#"{{"source":"{g}","items":[{}]}}"#, items.join(","))
        };
        let expected = format!(
            "[{},{},{}]",
            with_backend("g0", &["a", "b"]),
            with_backend("g1", &["c", "d"]),
            with_backend("g2", &["e", "f"])
        );
        assert_eq!(json(stored[0].1.as_deref().unwrap()), json(&expected));
        assert_eq!(stored[1].1.as_deref(), Some("[]"));
        assert_eq!(stored[2].1, None);
        assert_eq!(
            json(stored[3].1.as_deref().unwrap()),
            json(r#"[{"source":"g","items":[]}]"#)
        );

        let attempts: Vec<Option<String>> =
            sqlx::query_scalar("SELECT candidate FROM job_attempts ORDER BY n")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            json(attempts[0].as_deref().unwrap()),
            json(r#"{"id":"a","source":"p","backend":"slskd"}"#)
        );
        assert_eq!(attempts[1], None);
    }

    #[tokio::test]
    async fn rows_from_0_9_0_load_once_last_fm_is_removed() {
        let db = test_db::migrated_before(test_db::REMOVE_LASTFM).await;
        insert_user(&db, "u1", "bob").await;
        insert_folder(&db, "u1", "/music/bob").await;
        sqlx::query(
            "INSERT INTO user_settings (user_id, default_metadata_provider, lastfm_api_key, \
             lastfm_username, listenbrainz_username, discovery_track_count, \
             discovery_lifetime_days) VALUES ('u1', 'lastfm', '3f2b9c1e8d7a6b5c4d3e2f1a0b9c8d7e', \
             'bob_fm', 'bob_lb', ?, ?)",
        )
        // The per-profile JSON 0.9.0 keeps in these two columns.
        .bind(r#"{"Conservative":10,"Balanced":10,"Adventurous":10}"#)
        .bind(r#"{"Conservative":7,"Balanced":7,"Adventurous":7}"#)
        .execute(&db)
        .await
        .unwrap();
        // An album a Last.fm search gave, kept by a job and its search as 0.9.0 wrote them.
        let wanted = r#"{"album":{"id":"lastfm:album:marrow choir:winter songs","title":"Winter Songs","artist":"Marrow Choir","release_date":null},"tracks":[],"backend":null,"metadata_provider":"lastfm"}"#;
        sqlx::query(
            "INSERT INTO batches (id, user_id, origin, created_at) VALUES ('b1', 'u1', 'ui', 7)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO searches (id, user_id, expires_at, query) VALUES ('s1', 'u1', 9999999999, ?)",
        )
        .bind(wanted)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, \
             import_mode, state, batch_id, kind, search_id) \
             VALUES ('j1', 'u1', '/music/bob', 7, 7, ?, 'album', 'searching', 'b1', 'album', 's1')",
        )
        .bind(wanted)
        .execute(&db)
        .await
        .unwrap();
        // With every later migration, as the upgrade from 0.9.0 runs them: the settings read
        // every column.
        test_db::apply_from(&db, test_db::REMOVE_LASTFM).await;
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('user_settings')")
                .fetch_all(&db)
                .await
                .unwrap();
        for gone in [
            "default_metadata_provider",
            "lastfm_api_key",
            "lastfm_username",
        ] {
            assert!(!columns.iter().any(|c| c == gone), "{gone}");
        }
        let s = crate::models::user_settings::UserSettings::get_in(&db, "u1")
            .await
            .unwrap();
        assert_eq!(s.listenbrainz_username.as_deref(), Some("bob_lb"));
        let user = crate::auth::UserId::new("u1");
        let job = crate::ledger::store::job_record(&db, "j1", &user)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            job.wanted.album.unwrap().id,
            "lastfm:album:marrow choir:winter songs"
        );
        let search = crate::ledger::store::search_of(&db, "s1", &user)
            .await
            .unwrap()
            .unwrap();
        assert!(search.query.tracks.is_empty());
    }

    #[tokio::test]
    async fn an_upgraded_install_gets_an_empty_transfer_book_that_keeps_data_as_json() {
        let db = test_db::migrated_before(test_db::BACKEND_TRANSFERS).await;
        sqlx::query(
            "INSERT INTO app_config (key, value) VALUES ('slskd_url', 'http://slskd:5030')",
        )
        .execute(&db)
        .await
        .unwrap();
        test_db::apply_from(&db, test_db::BACKEND_TRANSFERS).await;

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM backend_transfers")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(count, 0);
        sqlx::query(
            "INSERT INTO backend_transfers (backend, key, source, item, request, target, created_at) \
             VALUES ('archive', 'k1', 'the_slip', '01.flac', 'r1', 'F', 1)",
        )
        .execute(&db)
        .await
        .unwrap();
        let data: String = sqlx::query_scalar("SELECT data FROM backend_transfers")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(data, "{}");
        let kept: String =
            sqlx::query_scalar("SELECT value FROM app_config WHERE key = 'slskd_url'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(kept, "http://slskd:5030");
    }

    #[tokio::test]
    async fn an_upgraded_install_asks_each_user_before_lossy_files() {
        let db = test_db::migrated_before(test_db::LOSSY_FALLBACK).await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u1', 'bob', 'h')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO user_settings (user_id, auto_delete_enabled, deezer_recommendations, \
             discovery_track_count, discovery_lifetime_days) VALUES ('u1', 1, 1, ?, ?)",
        )
        .bind(r#"{"Conservative":10,"Balanced":10,"Adventurous":10}"#)
        .bind(r#"{"Conservative":7,"Balanced":7,"Adventurous":7}"#)
        .execute(&db)
        .await
        .unwrap();
        test_db::apply_from(&db, test_db::LOSSY_FALLBACK).await;

        let s = crate::models::user_settings::UserSettings::get_in(&db, "u1")
            .await
            .unwrap();
        assert_eq!(
            s.lossy_fallback,
            crate::models::user_settings::LossyFallback::Ask
        );
        assert!(s.auto_delete_enabled && s.deezer_recommendations);
    }

    #[tokio::test]
    async fn role_accepts_only_admin_and_user() {
        let db = test_db::migrated().await;
        let r = sqlx::query("UPDATE users SET role = 'owner'")
            .execute(&db)
            .await;
        assert!(r.is_err());
    }

    #[tokio::test]
    async fn batch_origin_import_preserves_existing_batches_and_jobs() {
        let db = test_db::migrated_before(test_db::BATCH_ORIGIN_IMPORT).await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u1', 'alice', 'h')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO folders (id, user_id, name, path) VALUES ('f1', 'u1', 'Music', '/music')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO batches (id, user_id, created_at, label, origin) \
             VALUES ('b1', 'u1', 100, 'Existing Batch', 'mcp')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, wanted, import_mode, state, created_at, updated_at, batch_id) \
             VALUES ('j1', 'u1', 'f1', '{\"tracks\":[]}', 'singleton', 'done', 100, 100, 'b1')",
        )
        .execute(&db)
        .await
        .unwrap();

        test_db::apply_from(&db, test_db::BATCH_ORIGIN_IMPORT).await;

        let job_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE id = 'j1'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(job_count, 1, "existing jobs must survive batches rebuild");

        let fk_issues: Vec<(String, i64, String, i64)> =
            sqlx::query_as("PRAGMA foreign_key_check")
                .fetch_all(&db)
                .await
                .unwrap();
        assert!(fk_issues.is_empty(), "foreign key issues: {fk_issues:?}");

        sqlx::query(
            "INSERT INTO batches (id, user_id, created_at, label, origin) \
             VALUES ('b2', 'u1', 200, 'Imported Playlist', 'import')",
        )
        .execute(&db)
        .await
        .unwrap();

        let bad = sqlx::query(
            "INSERT INTO batches (id, user_id, created_at, origin) \
             VALUES ('b3', 'u1', 201, 'other')",
        )
        .execute(&db)
        .await;
        assert!(bad.is_err());
    }

    #[tokio::test]
    async fn single_folder_migration_preserves_all_records_and_handles_shared_and_duplicates() {
        let db = test_db::migrated_before(test_db::SINGLE_FOLDER_AND_SHARING).await;
        sqlx::query("INSERT OR IGNORE INTO folder_roots (path) VALUES ('/music')")
            .execute(&db)
            .await
            .unwrap();
        // Users:
        // - alice: 2 personal folders + 1 shared folder (default_download_folder_id = f-alice-2)
        // - bob: ONLY a shared folder (/music/Shared)
        // - carol & dave: pre-hardening duplicate non-shared path (/music/dup)
        // - eve: ONLY a shared folder whose path is ALREADY /music/eve (must NOT create a self-pointing legacy_folders row!)
        // - orphaned folder belonging to deleted user 'u-ghost' with colliding path '/music/eve'
        insert_user(&db, "u-alice", "alice").await;
        insert_user(&db, "u-bob", "bob").await;
        insert_user(&db, "u-carol", "carol").await;
        insert_user(&db, "u-dave", "dave").await;
        insert_user(&db, "u-eve", "eve").await;

        for (id, uid, name, path, shared) in [
            ("f-alice-1", "u-alice", "Old", "/music/alice-old/", 0),
            ("f-alice-2", "u-alice", "Main", "/music/alice", 0),
            ("f-alice-shared", "u-alice", "Shared", "/music/Shared", 1),
            ("f-bob-shared", "u-bob", "Shared", "/music/Shared", 1),
            ("f-carol-dup", "u-carol", "Dup", "/music/dup/", 0),
            ("f-dave-dup", "u-dave", "Dup", "/music/dup", 0),
            ("f-eve-shared", "u-eve", "Eve", "/music/eve", 1),
        ] {
            sqlx::query(
                "INSERT INTO folders (id, user_id, name, path, shared) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(id)
            .bind(uid)
            .bind(name)
            .bind(path)
            .bind(shared)
            .execute(&db)
            .await
            .unwrap();
        }
        // Orphaned folder (no matching row in users) that collides on path with eve's folder.
        sqlx::query("PRAGMA foreign_keys = OFF").execute(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO folders (id, user_id, name, path, shared) VALUES ('f-orphan', 'u-ghost', 'Ghost', '/music/eve', 0)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("PRAGMA foreign_keys = ON").execute(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO user_settings (user_id, default_download_folder_id, discovery_enabled, discovery_folder_id) \
             VALUES ('u-alice', 'f-alice-2', 1, 'f-alice-1')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO user_settings (user_id, discovery_enabled, discovery_folder_id) \
             VALUES ('u-bob', 1, NULL)",
        )
        .execute(&db)
        .await
        .unwrap();

        // Seed rows in all 4 FK tables referencing retired folders, plus a Pending
        // discovery track on alice's surviving primary folder (must stay Pending)
        // and on bob's reassigned shared folder (must become Removed).
        sqlx::query("INSERT INTO batches (id, user_id, created_at, origin) VALUES ('b1', 'u-alice', 1, 'ui')")
            .execute(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, import_mode, state, batch_id) \
             VALUES ('j-alice', 'u-alice', 'f-alice-shared', 1, 1, '{}', 'singleton', 'done', 'b1')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks (id, title, artist, album, path, folder_id, status) \
             VALUES ('dt-alice', 'T', 'A', 'Al', '/music/alice-old/Discovery/t.flac', 'f-alice-1', 'Pending')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks (id, title, artist, album, path, folder_id, status) \
             VALUES ('dt-alice-keep', 'T2', 'A', 'Al', '/music/alice/Discovery/t2.flac', 'f-alice-2', 'Pending')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks (id, title, artist, album, path, folder_id, status) \
             VALUES ('dt-bob-moved', 'T3', 'A', 'Al', '/music/Shared/Discovery/t3.flac', 'f-bob-shared', 'Pending')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO fast_acquisitions (id, user_id, folder_id, artist, title, backend_id, codec) \
             VALUES ('fa-alice', 'u-alice', 'f-alice-1', 'A', 'T', 'ytdlp', 'opus')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO archival_upgrade_jobs (id, user_id, folder_id, artist, title, original_codec, original_backend, trigger_reason) \
             VALUES ('au-alice', 'u-alice', 'f-alice-shared', 'A', 'T', 'opus', 'ytdlp', 'star')",
        )
        .execute(&db)
        .await
        .unwrap();

        test_db::apply_from(&db, test_db::SINGLE_FOLDER_AND_SHARING).await;

        // Zero FK violations!
        let fk_issues: Vec<(String, i64, String, i64)> =
            sqlx::query_as("PRAGMA foreign_key_check")
                .fetch_all(&db)
                .await
                .unwrap();
        assert!(fk_issues.is_empty(), "foreign key issues: {fk_issues:?}");

        // Every existing user has exactly 1 folder with unique normalized paths; orphaned folder is gone.
        let folders: Vec<(String, String, String)> =
            sqlx::query_as("SELECT user_id, id, path FROM folders ORDER BY user_id")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(folders.len(), 5);
        assert_eq!(
            folders.iter().find(|(u, _, _)| u == "u-alice").unwrap(),
            &("u-alice".into(), "f-alice-2".into(), "/music/alice".into())
        );
        assert_eq!(
            folders.iter().find(|(u, _, _)| u == "u-bob").unwrap(),
            &("u-bob".into(), "f-bob-shared".into(), "/music/bob".into())
        );
        assert_eq!(
            folders.iter().find(|(u, _, _)| u == "u-carol").unwrap(),
            &("u-carol".into(), "f-carol-dup".into(), "/music/dup".into())
        );
        assert_eq!(
            folders.iter().find(|(u, _, _)| u == "u-dave").unwrap(),
            &("u-dave".into(), "f-dave-dup".into(), "/music/dave".into())
        );
        assert_eq!(
            folders.iter().find(|(u, _, _)| u == "u-eve").unwrap(),
            &("u-eve".into(), "f-eve-shared".into(), "/music/eve".into())
        );

        // Zero rows lost in jobs, discovery_tracks, fast_acquisitions, archival_upgrade_jobs!
        for (table, id) in [
            ("jobs", "j-alice"),
            ("discovery_tracks", "dt-alice"),
            ("fast_acquisitions", "fa-alice"),
            ("archival_upgrade_jobs", "au-alice"),
        ] {
            let fid: String =
                sqlx::query_scalar(&format!("SELECT folder_id FROM {table} WHERE id = ?"))
                    .bind(id)
                    .fetch_one(&db)
                    .await
                    .unwrap();
            assert_eq!(fid, "f-alice-2", "{table} must be re-pointed to surviving primary folder");
        }

        // Pending discovery tracks from retired or moved folders are marked 'Removed',
        // while pending tracks in the surviving unmoved primary folder stay 'Pending'.
        let dt_statuses: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, status FROM discovery_tracks ORDER BY id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            dt_statuses,
            vec![
                ("dt-alice".into(), "Removed".into()),
                ("dt-alice-keep".into(), "Pending".into()),
                ("dt-bob-moved".into(), "Removed".into()),
            ]
        );

        // Legacy folders recorded for migration, and NEVER self-pointing!
        let legacy: Vec<(String, String, bool)> = sqlx::query_as(
            "SELECT user_id, path, was_shared FROM legacy_folders ORDER BY user_id, path",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            legacy,
            vec![
                ("u-alice".into(), "/music/Shared".into(), true),
                ("u-alice".into(), "/music/alice-old".into(), false),
                ("u-bob".into(), "/music/Shared".into(), true),
                ("u-dave".into(), "/music/dup".into(), true),
            ]
        );
        let self_pointing: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM legacy_folders lf JOIN folders f ON f.id = lf.target_folder_id WHERE lf.path = f.path",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(self_pointing, 0, "legacy_folders must never contain self-pointing rows");

        // Discovery enabled state preserved accurately.
        let alice_disc: bool =
            sqlx::query_scalar("SELECT discovery_enabled FROM user_settings WHERE user_id = 'u-alice'")
                .fetch_one(&db)
                .await
                .unwrap();
        let bob_disc: bool =
            sqlx::query_scalar("SELECT discovery_enabled FROM user_settings WHERE user_id = 'u-bob'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(alice_disc);
        assert!(!bob_disc);
    }

    #[tokio::test]
    async fn library_import_enrich_mode_migration_preserves_batches_and_items() {
        const ENRICH_VERSION: i64 = 20261215000000;
        let db = test_db::migrated_before(ENRICH_VERSION).await;
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&db)
            .await
            .unwrap();

        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u-alice', 'alice', 'x')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'u-alice', 'Music', '/music/alice')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO library_import_batches \
             (id, user_id, target_folder_id, target_path, source_path, mode, status, total_units, total_files, origin) \
             VALUES ('b-old', 'u-alice', 'f-alice', '/music/alice', '/music/alice', 'tag_in_place', 'paused', 1, 2, 'ui')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO library_import_items \
             (id, batch_id, seq, source_path, display_name, is_album_dir, file_count, status) \
             VALUES ('i-old', 'b-old', 0, '/music/alice/Artist/Album', 'Artist/Album', 1, 2, 'needs_decision')",
        )
        .execute(&db)
        .await
        .unwrap();

        // Run the migration inside a transaction with foreign_keys ON, matching sqlx::migrate!.
        let migration = super::MIGRATOR
            .iter()
            .find(|m| m.version == ENRICH_VERSION)
            .expect("enrich migration exists");
        let mut tx = db.begin().await.unwrap();
        sqlx::raw_sql(&migration.sql)
            .execute(&mut *tx)
            .await
            .expect("enrich migration succeeds atomically");
        tx.commit().await.unwrap();

        // Pre-existing batch and child item survived intact.
        let batch_mode: String =
            sqlx::query_scalar("SELECT mode FROM library_import_batches WHERE id = 'b-old'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(batch_mode, "tag_in_place");

        let item_status: String =
            sqlx::query_scalar("SELECT status FROM library_import_items WHERE id = 'i-old'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(item_status, "needs_decision");

        // New enrich_in_place mode is accepted.
        sqlx::query(
            "INSERT INTO library_import_batches \
             (id, user_id, target_folder_id, target_path, source_path, mode, status, total_units, total_files, origin) \
             VALUES ('b-enrich', 'u-alice', 'f-alice', '/music/alice', '/music/alice', 'enrich_in_place', 'running', 1, 1, 'ui')",
        )
        .execute(&db)
        .await
        .expect("enrich_in_place insert should succeed");

        // Foreign key ON DELETE CASCADE still works on rebuilt tables.
        sqlx::query("DELETE FROM library_import_batches WHERE id = 'b-old'")
            .execute(&db)
            .await
            .unwrap();
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM library_import_items WHERE batch_id = 'b-old'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn migrations_have_unique_ascending_versions() {
        let mut prev: Option<(i64, &str)> = None;
        for m in super::MIGRATOR.iter() {
            if let Some((prev_ver, prev_desc)) = prev {
                assert!(
                    m.version > prev_ver,
                    "migration versions must be strictly ascending and unique: \
                     {} ({}) followed by {} ({})",
                    prev_ver,
                    prev_desc,
                    m.version,
                    m.description,
                );
            }
            prev = Some((m.version, &m.description));
        }
    }
}
