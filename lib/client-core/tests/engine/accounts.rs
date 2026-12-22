use super::*;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

const ANNA: &str = "anna";
const BEN: &str = "ben";
/// The last change of the local library in 1.0.0-beta-5.
const BETA_5: i64 = 20261230000003;

/// The library of a listener with a favorite, a heart that waits and a downloaded song.
async fn library_of_beta_5(dir: &TempDir) -> std::path::PathBuf {
    let cfg = test_config(dir, None, 10_000_000);
    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&cfg.db_path)
                .collation("auto_name", str::cmp)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    let mut old = client_core::db::MIGRATOR.migrations.to_vec();
    old.retain(|migration| migration.version <= BETA_5);
    assert_eq!(old.last().unwrap().version, BETA_5);
    sqlx::migrate::Migrator {
        migrations: old.into(),
        ..sqlx::migrate::Migrator::DEFAULT
    }
    .run(&pool)
    .await
    .unwrap();
    std::fs::create_dir_all(&cfg.cache_dir).unwrap();
    let file = cfg.cache_dir.join("s2.flac");
    std::fs::write(&file, b"music").unwrap();
    sqlx::raw_sql(
        "INSERT INTO tracks (id, title, artist_name, album_name, duration_secs, starred, starred_at, updated_at)
         VALUES ('s1', 'Night Drive', 'A', 'B', 200, 1, 3000, 100), ('s2', 'Wisteria', 'A', 'B', 200, 1, 2000, 100);
         INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at)
         VALUES ('m1', 'star', 's1', '{\"kind\":\"star\",\"song_id\":\"s1\",\"starred\":true,\"discovery_track_id\":null}', 100);
         INSERT INTO sync_cursor (key, value, updated_at) VALUES ('last_full_sync_unix', '100', 100);",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, downloaded_at, last_accessed_at)
         VALUES ('s2', ?, 'flac', 5, 1, 1)",
    )
    .bind(file.to_string_lossy().as_ref())
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    file
}

async fn sign_in(state: &StubState, dir: &TempDir, account: &str) -> SoulbeetCore {
    let mut cfg = test_config(dir, Some(state.base_url.lock().await.clone()), 10_000_000);
    // The server takes only the session of who signed in last.
    *state.accepted_auth_token.lock().await = account.into();
    cfg.soulbeet_auth = Some(SoulbeetAuth::SessionCookie(account.into()));
    SoulbeetCore::init_for(cfg, account).await.unwrap()
}

async fn favorites(core: &SoulbeetCore) -> Vec<String> {
    let songs = core.list_starred_tracks().await.unwrap();
    songs.into_iter().map(|song| song.id).collect()
}

async fn press(core: &SoulbeetCore, song: &str) {
    let heart = OutboxMutation::Star {
        song_id: song.into(),
        starred: true,
        discovery_track_id: None,
    };
    core.enqueue_mutation(heart).await.unwrap();
}

async fn plays_from_disk(core: &SoulbeetCore, song: &str) -> bool {
    let quality = AudioQualityProfile::LosslessFlac;
    core.resolve_playback_source_with_offline(song, &quality, true).await.is_ok()
}

#[tokio::test]
async fn the_library_of_the_last_release_stays_with_who_is_signed_in_and_nobody_else_gets_it() {
    let dir = TempDir::new().unwrap();
    let state = Arc::new(StubState::default());
    start_stub_server(state.clone()).await;
    let file = library_of_beta_5(&dir).await;

    for _start in 0..2 {
        let anna = sign_in(&state, &dir, ANNA).await;
        assert_eq!(favorites(&anna).await, ["s1", "s2"]);
        assert_eq!(anna.pending_outbox().await.unwrap().len(), 1);
        assert!(anna.has_synced().await.unwrap());
        assert!(plays_from_disk(&anna, "s2").await);
    }

    let ben = sign_in(&state, &dir, BEN).await;
    assert!(favorites(&ben).await.is_empty());
    assert!(!ben.has_synced().await.unwrap());
    ben.drain_outbox().await.unwrap();
    assert!(state.curation_log.lock().await.is_empty(), "the heart of Anna is not sent for Ben");
    ben.sync_now(true).await.unwrap();
    assert!(!plays_from_disk(&ben, "s2").await);
    ben.set_cache_policy(CachePolicy { max_bytes: 1, ..CachePolicy::default() }).await.unwrap();
    assert!(file.exists(), "the limit of Ben does not delete what Anna downloaded");

    let anna = sign_in(&state, &dir, ANNA).await;
    assert_eq!(favorites(&anna).await, ["s1", "s2"]);
    assert!(plays_from_disk(&anna, "s2").await);
    anna.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
}

#[tokio::test]
async fn each_account_finds_its_own_waiting_changes_again() {
    let dir = TempDir::new().unwrap();
    let state = Arc::new(StubState::default());
    start_stub_server(state.clone()).await;
    // As the builds before this one left it: a library that names nobody.
    let base = Some(state.base_url.lock().await.clone());
    let before = SoulbeetCore::init(test_config(&dir, base, 10_000_000)).await.unwrap();
    before.sync_now(true).await.unwrap();
    press(&before, "s1").await;
    drop(before);

    let anna = sign_in(&state, &dir, ANNA).await;
    assert_eq!(favorites(&anna).await, ["s1"]);
    let ben = sign_in(&state, &dir, BEN).await;
    ben.sync_now(true).await.unwrap();
    press(&ben, "s2").await;
    drop((anna, ben));

    // Anna is back while the changes of Ben wait, and the other way round after a restart.
    for (account, song) in [(ANNA, "s1"), (BEN, "s2")] {
        let core = sign_in(&state, &dir, account).await;
        assert!(core.has_synced().await.unwrap());
        assert!(favorites(&core).await.contains(&song.to_string()));
        core.drain_outbox().await.unwrap();
        assert_eq!(std::mem::take(&mut *state.curation_log.lock().await), [format!("star:{song}:true")]);
        assert!(core.pending_outbox().await.unwrap().is_empty());
    }
}
