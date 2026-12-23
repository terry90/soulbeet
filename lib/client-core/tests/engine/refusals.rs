use super::hearts::{answer, heart, no_pause, press, reopened, synced};
use super::*;
use client_core::{DeletionRefusal, HeartRefusal, RefusedDeletion};

/// An answer as Soulbeet sends it. A test of the server keeps the file true.
fn real(name: &str) -> Option<(u16, String)> {
    let answers: Value = serde_json::from_str(include_str!("../refusals.json")).unwrap();
    Some((409, answers[name].to_string()))
}

async fn drop_song(core: &SoulbeetCore, song_id: &str, confirm_delete: bool) {
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: song_id.into(),
        discovery_track_id: None,
        confirm_delete,
    })
    .await
    .unwrap();
}

/// The songs whose changes the store still has, given up or not.
async fn kept(core: &SoulbeetCore) -> Vec<String> {
    let mut rows = core.pending_outbox().await.unwrap();
    rows.extend(core.dead_letter_outbox().await.unwrap());
    let mut songs: Vec<String> = rows.into_iter().map(|row| row.song_id).collect();
    songs.sort();
    songs
}

#[tokio::test]
async fn a_change_waits_as_long_as_the_server_says_later() {
    for (said, at_least) in [("later", 0), ("later_in_400_seconds", 400)] {
        let state = Arc::new(StubState::default());
        let dir = TempDir::new().unwrap();
        let core = synced(&state, &dir).await;
        answer(&state, real(said)).await;
        press(&core, "s1", true).await;
        let mut pause = 0;
        for _ in 0..30 {
            no_pause(&core).await;
            let report = core.drain_outbox().await.unwrap();
            assert_eq!((report.replayed, report.remaining), (0, 1), "{said}");
            let next = report.next_retry_at.expect("it is tried again") - now_unix();
            assert!(
                next >= at_least - 2 && next >= pause - 2,
                "{said}: {next} after {pause}"
            );
            pause = next;
        }
        assert!(
            (3_595..=3_600).contains(&pause),
            "a phone can sleep: {pause}"
        );
        assert!(core.dead_letter_outbox().await.unwrap().is_empty());
        assert!(core.take_refused_hearts().await.unwrap().is_empty());
        assert!(heart(&core, "s1").await.0);

        // The answer to something else is no reason to ask earlier than the server said.
        answer(&state, None).await;
        core.enqueue_mutation(OutboxMutation::Rate {
            song_id: "s2".into(),
            rating: 4,
            discovery_track_id: None,
        })
        .await
        .unwrap();
        core.drain_outbox().await.unwrap();
        assert_eq!(*state.curation_log.lock().await, ["rate:s2:4"], "{said}");
        no_pause(&core).await;
        core.drain_outbox().await.unwrap();
        assert_eq!(
            *state.curation_log.lock().await,
            ["rate:s2:4", "star:s1:true"],
            "{said}"
        );
    }
}

#[tokio::test]
async fn a_final_refusal_is_told_at_once_also_with_a_waiting_time() {
    for said in ["final", "final_with_400_seconds"] {
        let state = Arc::new(StubState::default());
        let dir = TempDir::new().unwrap();
        let core = synced(&state, &dir).await;
        answer(&state, real(said)).await;
        press(&core, "s1", true).await;
        core.drain_outbox().await.unwrap();
        let told = core.take_refused_hearts().await.unwrap();
        assert_eq!(told[0].reason, HeartRefusal::Gone, "{said}");
        assert!(!heart(&core, "s1").await.0);
        assert!(core.pending_outbox().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_confirmed_deletion_is_never_sent_at_a_later_start() {
    for said in ["later", "not_deleted"] {
        let state = Arc::new(StubState::default());
        state.new_album_enabled.store(true, Ordering::SeqCst);
        let dir = TempDir::new().unwrap();
        let core = synced(&state, &dir).await;
        assert!(get_track(core.pool(), "s3").await.unwrap().is_some());
        answer(&state, real("later")).await;
        press(&core, "s1", true).await;
        drop_song(&core, "s2", false).await;
        core.drain_outbox().await.unwrap();
        answer(&state, real(said)).await;
        drop_song(&core, "s3", true).await;
        core.drain_outbox().await.unwrap();
        assert_eq!(kept(&core).await, ["s1", "s2", "s3"], "{said}");

        // A change of the connection opens the store again while the app runs.
        drop(core);
        let core = reopened(&state, &dir).await;
        assert_eq!(kept(&core).await, ["s1", "s2", "s3"], "{said}");

        let next_start = TempDir::new().unwrap();
        let store = next_start.path().join("client.db");
        sqlx::query("VACUUM INTO ?")
            .bind(store.to_str().unwrap())
            .execute(core.pool())
            .await
            .unwrap();
        drop(core);
        answer(&state, None).await;
        let core = reopened(&state, &next_start).await;
        assert_eq!(kept(&core).await, ["s1", "s2"], "{said}");
        core.retry_dead_letters().await.unwrap();
        no_pause(&core).await;
        core.drain_outbox().await.unwrap();
        core.sync_now(false).await.unwrap();
        let mut sent = state.curation_log.lock().await.clone();
        sent.sort();
        assert_eq!(sent, ["drop:s2", "star:s1:true"], "{said}");
        let back = get_track(core.pool(), "s3").await.unwrap();
        assert!(back.is_some(), "{said}: the song that stays is shown again");
    }
}

/// A server whose songs can be read one by one.
async fn with_single_songs(state: &Arc<StubState>, dir: &TempDir) -> SoulbeetCore {
    async fn song(Query(q): Query<HashMap<String, String>>) -> Json<Value> {
        Json(json!({ "subsonic-response": { "status": "ok", "song": {
            "id": q["id"], "title": "Still here", "artist": "Daft Punk", "duration": 200,
        } } }))
    }
    start_stub_server_with_routes(
        state.clone(),
        Router::new().route("/rest/getSong", get(song)),
    )
    .await;
    let core = reopened(state, dir).await;
    core.sync_now(true).await.unwrap();
    core
}

#[tokio::test]
async fn a_song_the_server_cannot_delete_comes_back_at_once_and_is_not_tried_again() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = with_single_songs(&state, &dir).await;
    let title = get_track(core.pool(), "s2").await.unwrap().unwrap().title;
    answer(&state, real("not_deleted")).await;
    drop_song(&core, "s2", true).await;
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());
    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.failed, report.remaining), (1, 0));
    assert!(get_track(core.pool(), "s2").await.unwrap().is_some());
    // A list without songs is still known to be empty.
    assert!(core.has_synced().await.unwrap());

    answer(&state, None).await;
    core.retry_dead_letters().await.unwrap();
    no_pause(&core).await;
    core.drain_outbox().await.unwrap();
    for full in [true, false] {
        let report = core.sync_now(false).await.unwrap();
        assert_eq!(report.full_sync, full, "asked for once");
    }
    assert!(state.curation_log.lock().await.is_empty());
    assert_eq!(
        core.take_refused_deletions().await.unwrap(),
        [RefusedDeletion {
            song_id: "s2".into(),
            title,
            reason: DeletionRefusal::NotRemoved,
        }]
    );
    assert!(core.take_refused_deletions().await.unwrap().is_empty());
    assert!(
        kept(&core).await.is_empty(),
        "told is no failure any more"
    );
    assert!(get_track(core.pool(), "s2").await.unwrap().is_some());
}

/// The answer was lost, and the next try comes when the server does not remember it any more.
#[tokio::test]
async fn a_deletion_the_server_carried_out_before_is_done_without_a_word() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = with_single_songs(&state, &dir).await;
    answer(&state, Some((503, String::new()))).await;
    drop_song(&core, "s2", true).await;
    assert_eq!(core.drain_outbox().await.unwrap().remaining, 1);
    answer(&state, real("final")).await;
    no_pause(&core).await;
    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.replayed, report.failed, report.remaining), (1, 0, 0));
    assert!(core.take_refused_deletions().await.unwrap().is_empty());
    assert!(kept(&core).await.is_empty());
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());
    assert!(!core.sync_now(false).await.unwrap().full_sync);
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());

    // As an earlier version left it in the store.
    let told = r#"{"kind":"drop","song_id":"s1","confirm_delete":true,"title":"One","refused":"gone"}"#;
    sqlx::query(
        "INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at, dead_letter)
         VALUES ('m1', 'drop', 's1', ?, 1, 1)",
    )
    .bind(told)
    .execute(core.pool())
    .await
    .unwrap();
    assert!(core.take_refused_deletions().await.unwrap().is_empty());
    assert!(kept(&core).await.is_empty());
}

#[tokio::test]
async fn a_deletion_refused_during_a_full_sync_asks_for_another_one() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = Arc::new(synced(&state, &dir).await);
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    *state.starred2_entered.lock().await = Some(entered.clone());
    *state.starred2_release.lock().await = Some(release.clone());
    let syncing = tokio::spawn({
        let core = core.clone();
        async move { core.sync_now(true).await }
    });
    entered.notified().await;
    *state.starred2_entered.lock().await = None;
    *state.starred2_release.lock().await = None;
    answer(&state, real("not_deleted")).await;
    drop_song(&core, "s2", true).await;
    core.drain_outbox().await.unwrap();
    release.notify_one();
    syncing.await.unwrap().unwrap();
    assert!(core.sync_now(false).await.unwrap().full_sync);
    assert!(!core.sync_now(false).await.unwrap().full_sync);
}

#[tokio::test]
async fn a_drop_out_of_discovery_still_waits_when_the_file_cannot_be_removed() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    answer(&state, real("not_deleted")).await;
    drop_song(&core, "s2", false).await;
    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.failed, report.remaining), (1, 1));
    assert!(core.take_refused_deletions().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_start_that_failed_does_not_let_an_old_deletion_go_out() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    answer(&state, real("later")).await;
    drop_song(&core, "s2", true).await;
    // The next start of the app, on a disk that is full.
    let next_start = TempDir::new().unwrap();
    let store = next_start.path().join("client.db");
    sqlx::query("VACUUM INTO ?")
        .bind(store.to_str().unwrap())
        .execute(core.pool())
        .await
        .unwrap();
    drop(core);
    let disk = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&store)
            .collation("auto_name", str::cmp),
    )
    .await
    .unwrap();
    sqlx::query("CREATE TRIGGER full_disk BEFORE DELETE ON mutation_outbox BEGIN SELECT RAISE(ABORT, 'full'); END")
        .execute(&disk)
        .await
        .unwrap();
    answer(&state, None).await;
    let base_url = state.base_url.lock().await.clone();
    let start = || SoulbeetCore::init(test_config(&next_start, Some(base_url.clone()), 10_000_000));
    assert!(start().await.is_err());
    sqlx::query("DROP TRIGGER full_disk")
        .execute(&disk)
        .await
        .unwrap();
    disk.close().await;
    let core = start().await.unwrap();
    assert!(kept(&core).await.is_empty());
    no_pause(&core).await;
    core.drain_outbox().await.unwrap();
    assert!(state.curation_log.lock().await.is_empty());
}
