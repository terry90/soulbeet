use super::*;
use client_core::OpenedLibrary;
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
    open(state, dir, account, None, None).await.0
}

async fn open(
    state: &StubState,
    dir: &TempDir,
    account: &str,
    on_server: Option<&str>,
    opened: Option<&OpenedLibrary>,
) -> (SoulbeetCore, OpenedLibrary) {
    let mut cfg = test_config(dir, Some(state.base_url.lock().await.clone()), 10_000_000);
    // The server takes only the session of who signed in last.
    *state.accepted_auth_token.lock().await = account.into();
    cfg.soulbeet_auth = Some(SoulbeetAuth::SessionCookie(account.into()));
    SoulbeetCore::init_for(cfg, account, on_server, opened).await.unwrap()
}

/// The saved session on an upgrade, before the server has named the library.
async fn upgrade(state: &StubState, dir: &TempDir, account: &str) -> SoulbeetCore {
    let saved = OpenedLibrary::from_legacy_session(account);
    open(state, dir, account, None, Some(&saved)).await.0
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

    for start in 0..2 {
        let anna = if start == 0 {
            upgrade(&state, &dir, ANNA).await
        } else {
            sign_in(&state, &dir, ANNA).await
        };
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
async fn signing_in_after_a_signed_out_upgrade_never_claims_an_unidentified_library() {
    for server_key in [None, Some("server-ben")] {
        let dir = TempDir::new().unwrap();
        let state = Arc::new(StubState::default());
        start_stub_server(state.clone()).await;
        let file = library_of_beta_5(&dir).await;
        let mut opened = None;
        for _ in 0..3 {
            let (ben, library) = open(&state, &dir, BEN, server_key, opened.as_ref()).await;
            assert!(favorites(&ben).await.is_empty());
            assert!(!plays_from_disk(&ben, "s2").await);
            assert!(ben.pending_outbox().await.unwrap().is_empty());
            ben.drain_outbox().await.unwrap();
            assert!(state.curation_log.lock().await.is_empty());
            opened = Some(saved(library));
        }
        assert!(file.is_file());
        // Restoring the original session still recovers the download and queued edit.
        let anna = upgrade(&state, &dir, ANNA).await;
        assert!(is_whole(&anna).await);
        anna.drain_outbox().await.unwrap();
        assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
    }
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

    let anna = upgrade(&state, &dir, ANNA).await;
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

const AT_HOME: &str = "http://192.0.2.1:9765 anna";
const BEN_AT_HOME: &str = "http://192.0.2.1:9765 ben";
const AT_DOMAIN: &str = "https://music.example anna";
const BEN_AT_DOMAIN: &str = "https://music.example ben";
/// What the server calls the two, at every address.
const KEY_OF_ANNA: &str = "key of anna";
const KEY_OF_BEN: &str = "key of ben";

/// The library of 1.0.0-beta-5 with a song that is kept on the device.
async fn library_with_a_pin(dir: &TempDir) -> std::path::PathBuf {
    library_of_beta_5(dir).await;
    let store = dir.path().join("client.db");
    let db = SqlitePoolOptions::new()
        .connect_with(SqliteConnectOptions::new().filename(&store).collation("auto_name", str::cmp))
        .await
        .unwrap();
    sqlx::raw_sql(
        "UPDATE offline_downloads SET pinned = 1, pin_source = 'manual';
         INSERT INTO offline_pins (target_kind, target_id, pinned_at) VALUES ('track', 's2', 1);",
    )
    .execute(&db)
    .await
    .unwrap();
    db.close().await;
    store
}

/// The server knows the account now, and a running session hears it.
async fn meets_the_server(state: &StubState, core: &SoulbeetCore, key: &str) {
    *state.account_key.lock().await = Some(key.into());
    core.fetch_bootstrap().await.unwrap();
}

async fn is_whole(core: &SoulbeetCore) -> bool {
    let waiting = core.pending_outbox().await.unwrap().len();
    let songs = favorites(core).await;
    if songs.is_empty() {
        assert_eq!((waiting, plays_from_disk(core, "s2").await), (0, false));
        return false;
    }
    assert_eq!(songs, ["s1", "s2"]);
    assert!(waiting == 1 && plays_from_disk(core, "s2").await);
    true
}

/// As the desktop keeps it with the session.
fn saved(opened: OpenedLibrary) -> OpenedLibrary {
    serde_json::from_str(&serde_json::to_string(&opened).unwrap()).unwrap()
}

#[tokio::test]
async fn a_server_under_another_address_opens_the_same_library() {
    // The library from before accounts had their own, the same after a start that knew no more
    // than the address, and one in a folder of its own.
    for before in ["released", "opened by address", "in a folder"] {
        let state = Arc::new(StubState::default());
        start_stub_server(state.clone()).await;
        let dir = TempDir::new().unwrap();
        let store = library_with_a_pin(&dir).await;
        if before == "opened by address" {
            assert!(is_whole(&upgrade(&state, &dir, AT_HOME).await).await);
        }
        if before == "in a folder" {
            let like_it = TempDir::new().unwrap();
            sign_in(&state, &like_it, BEN_AT_HOME).await;
            let anna = sign_in(&state, &like_it, AT_HOME).await;
            let folder = anna.local_paths().0.strip_prefix(like_it.path()).unwrap().to_owned();
            assert!(folder.starts_with("accounts"));
            std::fs::create_dir_all(dir.path().join(&folder).parent().unwrap()).unwrap();
            std::fs::rename(store, dir.path().join(folder)).unwrap();
            sign_in(&state, &dir, BEN_AT_HOME).await;
        }
        let anna = if before == "released" {
            upgrade(&state, &dir, AT_HOME).await
        } else {
            sign_in(&state, &dir, AT_HOME).await
        };
        assert!(is_whole(&anna).await, "{before}");
        meets_the_server(&state, &anna, KEY_OF_ANNA).await;
        drop(anna);

        let (anna, opened) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), None).await;
        assert!(is_whole(&anna).await, "{before}");
        drop(anna);
        let opened = saved(opened);
        // The next start does not reach the server, so nobody says whose account it is.
        let (anna, again) = open(&state, &dir, AT_DOMAIN, None, Some(&opened)).await;
        assert_eq!(again, opened);
        anna.set_offline_only(true);
        assert!(is_whole(&anna).await, "{before}");
        anna.set_offline_only(false);
        anna.drain_outbox().await.unwrap();
        drop(anna);
        let (anna, _) = open(&state, &dir, AT_HOME, Some(KEY_OF_ANNA), Some(&opened)).await;
        anna.drain_outbox().await.unwrap();
        assert_eq!(*state.curation_log.lock().await, ["star:s1:true"], "{before}");
        assert_eq!(favorites(&anna).await, ["s1", "s2"], "{before}");
    }
}

#[tokio::test]
async fn nobody_else_opens_it_at_either_address() {
    let state = Arc::new(StubState::default());
    start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    library_with_a_pin(&dir).await;
    let anna = upgrade(&state, &dir, AT_HOME).await;
    meets_the_server(&state, &anna, KEY_OF_ANNA).await;
    drop(anna);
    for (account, key) in [
        (BEN_AT_DOMAIN, KEY_OF_BEN),
        ("https://other.example anna", "key of anna on another server"),
        // Where the server of Anna was, there is another one now.
        (AT_HOME, "key of anna on the next server"),
    ] {
        let (other, opened) = open(&state, &dir, account, Some(key), None).await;
        assert!(!is_whole(&other).await, "{account}");
        press(&other, "s2").await;
        drop(other);
        for (key, opened) in [(None, Some(&opened)), (Some(key), None)] {
            let (other, _) = open(&state, &dir, account, key, opened).await;
            assert_eq!(other.pending_outbox().await.unwrap()[0].song_id, "s2", "{account}");
        }
    }
    // What another session opened says nothing.
    let (_, of_ben) = open(&state, &dir, BEN_AT_DOMAIN, Some(KEY_OF_BEN), None).await;
    let (anna, _) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), Some(&of_ben)).await;
    assert!(is_whole(&anna).await);
    assert!(state.curation_log.lock().await.is_empty());
}

#[tokio::test]
async fn a_server_that_does_not_name_the_account_goes_by_its_address() {
    let state = Arc::new(StubState::default());
    start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    library_with_a_pin(&dir).await;
    upgrade(&state, &dir, AT_HOME).await;
    for (account, whole) in [(AT_HOME, true), (AT_DOMAIN, false), (AT_HOME, true)] {
        let (anna, opened) = open(&state, &dir, account, None, None).await;
        anna.fetch_bootstrap().await.unwrap();
        assert_eq!(is_whole(&anna).await, whole);
        drop(anna);
        let (anna, _) = open(&state, &dir, account, None, Some(&opened)).await;
        assert_eq!(is_whole(&anna).await, whole);
    }
    // Once the server was updated and a session met it, the empty one is not opened any more.
    let anna = sign_in(&state, &dir, AT_HOME).await;
    meets_the_server(&state, &anna, KEY_OF_ANNA).await;
    drop(anna);
    let (anna, _) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), None).await;
    assert!(is_whole(&anna).await);
}

#[tokio::test]
async fn of_two_libraries_of_an_account_the_one_that_would_be_missed_is_opened() {
    let state = Arc::new(StubState::default());
    start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    library_with_a_pin(&dir).await;
    upgrade(&state, &dir, AT_HOME).await;
    let mut stores = Vec::new();
    for account in [AT_HOME, AT_DOMAIN] {
        let anna = sign_in(&state, &dir, account).await;
        meets_the_server(&state, &anna, KEY_OF_ANNA).await;
        stores.push(anna.local_paths().0.to_owned());
    }
    assert_ne!(stores[0], stores[1]);
    let (anna, _) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), None).await;
    assert!(is_whole(&anna).await);
    // Nothing waits in either and nothing is kept on the device: the last one used.
    sqlx::raw_sql(
        "DELETE FROM mutation_outbox; DELETE FROM offline_pins; UPDATE offline_downloads SET pinned = 0;
         UPDATE sync_cursor SET updated_at = 1;",
    )
    .execute(anna.pool())
    .await
    .unwrap();
    drop(anna);
    let (anna, _) = open(&state, &dir, AT_HOME, Some(KEY_OF_ANNA), None).await;
    assert_eq!(anna.local_paths().0, stores[1]);
    assert!(stores.iter().all(|store| store.exists()), "nothing is deleted");
}

#[tokio::test]
async fn of_two_libraries_that_would_be_missed_each_address_opens_its_own() {
    let state = Arc::new(StubState::default());
    start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    library_of_beta_5(&dir).await;
    // A heart waits at home. Then a song was kept on the device at the domain, before the server
    // said that both are the same account.
    upgrade(&state, &dir, AT_HOME).await;
    let at_domain = sign_in(&state, &dir, AT_DOMAIN).await;
    sqlx::raw_sql(
        "INSERT INTO offline_pins (target_kind, target_id, pinned_at) VALUES ('track', 's9', 1);
         UPDATE sync_cursor SET updated_at = updated_at + 100;",
    )
    .execute(at_domain.pool())
    .await
    .unwrap();
    drop(at_domain);

    let elsewhere = "http://198.51.100.7:9765 anna";
    for _round in 0..2 {
        for (account, waiting) in [(AT_DOMAIN, 0), (AT_HOME, 1), (AT_DOMAIN, 0), (elsewhere, 1)] {
            let (anna, _) = open(&state, &dir, account, Some(KEY_OF_ANNA), None).await;
            assert_eq!(anna.pending_outbox().await.unwrap().len(), waiting, "{account}");
            let pins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM offline_pins")
                .fetch_one(anna.pool())
                .await
                .unwrap();
            assert_eq!(pins, 1 - waiting as i64, "{account}");
        }
    }
    let (ben, _) = open(&state, &dir, BEN_AT_HOME, Some(KEY_OF_BEN), None).await;
    assert!(!is_whole(&ben).await);
}

#[tokio::test]
async fn a_later_start_keeps_the_library_the_session_has_open() {
    let state = Arc::new(StubState::default());
    start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    library_of_beta_5(&dir).await;
    upgrade(&state, &dir, AT_HOME).await;
    open(&state, &dir, AT_HOME, Some(KEY_OF_ANNA), None).await;
    let at_domain = sign_in(&state, &dir, AT_DOMAIN).await;
    press(&at_domain, "s9").await;
    sqlx::query("UPDATE sync_cursor SET updated_at = updated_at + 100")
        .execute(at_domain.pool())
        .await
        .unwrap();
    drop(at_domain);
    let (anna, opened) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), None).await;
    let store = anna.local_paths().0.to_owned();
    anna.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s9:true"]);
    drop(anna);

    // Something waits only in the other one now.
    let opened = saved(opened);
    let (anna, _) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), Some(&opened)).await;
    assert_eq!(anna.local_paths().0, store);
    drop(anna);
    let (anna, _) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), None).await;
    assert_eq!(anna.pending_outbox().await.unwrap()[0].song_id, "s1", "a new sign-in");
}

#[tokio::test]
async fn a_play_waits_until_the_library_is_known_at_another_address() {
    let state = Arc::new(StubState::default());
    let nothing_new = Router::new().route("/api/discovery/pending", get(|| async { Json(json!([])) }));
    let home = start_stub_server_with_routes(state.clone(), nothing_new).await;
    let dir = TempDir::new().unwrap();
    let (anna, _) = open(&state, &dir, AT_HOME, Some(KEY_OF_ANNA), None).await;
    anna.sync_now(true).await.unwrap();
    assert!(anna.enqueue_mutation(queued_play("s1")).await.unwrap() > 0);
    press(&anna, "s1").await;
    sqlx::query("UPDATE mutation_outbox SET created_at = created_at - 40 * 86400")
        .execute(anna.pool())
        .await
        .unwrap();
    drop(anna);

    *state.base_url.lock().await = home.replace("127.0.0.1", "localhost");
    let (anna, _) = open(&state, &dir, AT_DOMAIN, Some(KEY_OF_ANNA), None).await;
    for _sign_in_then_a_retry in 0..2 {
        assert_eq!(anna.drain_outbox().await.unwrap().remaining, 1);
        assert_eq!(anna.pending_outbox().await.unwrap()[0].kind, "scrobble");
        assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
    }
    anna.sync_now(false).await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s1:true", "scrobble:s1"]);
    assert!(anna.pending_outbox().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_play_after_a_heart_on_a_discovery_song_waits_as_long_as_the_heart() {
    let state = Arc::new(StubState::default());
    let kept = Arc::new(AtomicBool::new(false));
    let on_server = kept.clone();
    let pending = move || {
        let song = json!({
            "id": "disc-1", "song_id": "s2", "artist": "Artist", "title": "Title",
            "status": "Pending", "pack_slug": "winter"
        });
        let waiting = if on_server.load(Ordering::SeqCst) { json!([]) } else { json!([song]) };
        async move { Json(waiting) }
    };
    let settings = json!({
        "user_id": "anna", "scrobble_discovery_previews": false, "scrobble_discovery_generation": 0
    });
    let routes = Router::new()
        .route("/api/discovery/pending", get(pending))
        .route("/api/settings", get(|| async { Json(settings) }));
    start_stub_server_with_routes(state.clone(), routes).await;
    let dir = TempDir::new().unwrap();
    let (anna, opened) = open(&state, &dir, AT_HOME, Some(KEY_OF_ANNA), None).await;
    anna.sync_now(true).await.unwrap();
    // A real server names the session in every bootstrap, the stub does not.
    let session = anna.refresh_discovery_history().await.unwrap().unwrap().session_id;
    client_core::db::set_cursor(anna.pool(), "discovery_map", &session).await.unwrap();
    assert_eq!(anna.enqueue_mutation(queued_play("s2")).await.unwrap(), 0, "a preview");
    press(&anna, "s2").await;
    assert!(anna.enqueue_mutation(queued_play("s2")).await.unwrap() > 0);
    drop(anna);

    let (anna, opened) = open(&state, &dir, AT_HOME, Some(KEY_OF_ANNA), Some(&opened)).await;
    // A start has them from the server only.
    anna.clear_navidrome_credentials().await;
    *state.accepted_auth_token.lock().await = "the session has ended".into();
    assert_eq!(anna.classify_discovery("s2").await.unwrap(), Some(false));
    anna.drain_outbox().await.unwrap();
    assert_eq!(anna.classify_discovery("s2").await.unwrap(), None);
    let waiting = anna.pending_outbox().await.unwrap();
    let kinds: Vec<_> = waiting.iter().map(|row| row.kind.as_str()).collect();
    assert_eq!(kinds, ["star", "scrobble"]);
    assert!(state.curation_log.lock().await.is_empty());
    drop(anna);

    let (anna, _) = open(&state, &dir, AT_HOME, Some(KEY_OF_ANNA), Some(&opened)).await;
    kept.store(true, Ordering::SeqCst);
    anna.sync_now(true).await.unwrap();
    anna.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s2:true", "scrobble:s2"]);
    assert!(anna.pending_outbox().await.unwrap().is_empty());
}
