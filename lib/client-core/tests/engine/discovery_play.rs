use super::*;
use client_core::DiscoveryPlay;
use shared::client::DiscoveryPlayOutcome;

#[derive(Default)]
struct History {
    generation: AtomicUsize,
    switch_user: AtomicBool,
    reads: AtomicUsize,
    classifications: AtomicUsize,
    submissions: Mutex<Vec<Value>>,
    outcome: Mutex<Option<DiscoveryPlayOutcome>>,
    block: AtomicBool,
    entered: Notify,
    release: Notify,
}

async fn settings(State(history): State<Arc<History>>) -> Json<Value> {
    history.reads.fetch_add(1, Ordering::SeqCst);
    let generation = history.generation.load(Ordering::SeqCst);
    Json(json!({
        "user_id": if history.switch_user.load(Ordering::SeqCst) { "bob" } else { "alice" },
        "scrobble_discovery_previews": generation % 2 == 1,
        "scrobble_discovery_generation": generation
    }))
}

async fn submit(
    State(history): State<Arc<History>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<DiscoveryPlayOutcome> {
    assert_eq!(headers["cookie"], "auth_token=test-token");
    history.submissions.lock().await.push(body);
    if history.block.load(Ordering::SeqCst) {
        history.entered.notify_one();
        history.release.notified().await;
    }
    let outcome = history
        .outcome
        .lock()
        .await
        .unwrap_or(DiscoveryPlayOutcome::Forwarded);
    Json(outcome)
}

async fn fixture(
    dir: &TempDir,
) -> (
    Arc<StubState>,
    Arc<History>,
    ClientConfig,
    SoulbeetCore,
    DiscoveryPlay,
) {
    let history = Arc::new(History {
        generation: AtomicUsize::new(1),
        ..History::default()
    });
    let stub = Arc::new(StubState::default());
    let routes = Router::new()
        .route("/api/settings", get(settings))
        .route("/api/client/discovery-classification", get(
            |State(h): State<Arc<History>>, Query(q): Query<HashMap<String,String>>| async move {
                assert_eq!(q["expected_user_id"], "alice");
                h.classifications.fetch_add(1, Ordering::SeqCst);
                Json(q["song_id"] == "preview")
            }
        ))
        .route("/api/client/discovery-play", post(submit))
        .with_state(history.clone());
    let url = start_stub_server_with_routes(stub.clone(), routes).await;
    let config = test_config(dir, Some(url), 10_000_000);
    let core = SoulbeetCore::init(config.clone()).await.unwrap();
    let policy = core.refresh_discovery_history().await.unwrap().unwrap();
    let play = DiscoveryPlay {
        play_id: uuid::Uuid::new_v4().to_string(),
        song_id: "s2".into(),
        discovery_track_id: Some("disc-1".into()),
        started_at_ms: now_unix() * 1000 - 120_000,
        generation: policy.generation,
        expected_user_id: policy.user_id,
        expected_server: policy.server,
        expected_session_id: policy.session_id,
    };
    (stub, history, config, core, play)
}

async fn pending(core: &SoulbeetCore) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM pending_discovery_plays")
        .fetch_one(core.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn hidden_paths_wait_for_the_pending_map_without_sending_or_incrementing() {
    let dir = TempDir::new().unwrap();
    let stub = Arc::new(StubState::default());
    let reads = Arc::new(AtomicUsize::new(0));
    let routes = Router::new().route(
        "/api/discovery/pending",
        get(move || {
            let n = reads.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!([])));
                }
                (
                    StatusCode::OK,
                    Json(json!([{
                        "id": "d", "song_id": (n >= 2).then_some("s1"), "artist": "Artist",
                        "title": "Title", "status": "Pending", "pack_slug": "winter"
                    }])),
                )
            }
        }),
    );
    let server = start_stub_server_with_routes(stub.clone(), routes).await;
    let config = test_config(&dir, Some(server), 10_000_000);
    let core = SoulbeetCore::init(config.clone()).await.unwrap();
    for _ in 0..2 {
        core.sync_now(true).await.unwrap();
        assert_eq!(core.classify_discovery("s1").await.unwrap(), None);
        assert_eq!(core.enqueue_mutation(queued_play("s1")).await.unwrap(), 0);
        assert_eq!(core.outbox().pending_count().await.unwrap(), 0);
    }
    assert!(stub.curation_log.lock().await.is_empty());
    stub.new_album_enabled.store(true, Ordering::SeqCst);
    core.sync_now(true).await.unwrap();
    assert_eq!(core.classify_discovery("s1").await.unwrap(), Some(true));
    assert_eq!(core.classify_discovery("s3").await.unwrap(), Some(false));
    let mut late = get_track(core.pool(), "s3").await.unwrap().unwrap();
    late.id = "new-song".into();
    upsert_track(core.pool(), &late, false).await.unwrap();
    assert_eq!(core.classify_discovery("new-song").await.unwrap(), None);
    core.pool().close().await;
    let core = SoulbeetCore::init(config).await.unwrap();
    assert_eq!(core.classify_discovery("s3").await.unwrap(), Some(false));
    core.set_soulbeet_auth(Some(SoulbeetAuth::Bearer("different-user".into())))
        .await;
    assert_eq!(core.classify_discovery("s3").await.unwrap(), None);
}

#[tokio::test]
async fn unresolved_legacy_plays_never_become_ordinary_because_of_a_keep() {
    let dir = TempDir::new().unwrap();
    let (stub, _, _, core, play) = fixture(&dir).await;
    sqlx::query(
        "INSERT INTO tracks (id, title, artist_name, album_name, updated_at)
                 VALUES ('s1', 'Title', 'Artist', 'Album', 1)",
    )
    .execute(core.pool())
    .await
    .unwrap();
    for id in ["s1", "missing"] {
        sqlx::query(
            "INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at)
             VALUES (?1, 'scrobble', ?1, ?2, ?3)",
        )
        .bind(id)
        .bind(serde_json::to_string(&queued_play(id)).unwrap())
        .bind(now_unix())
        .execute(core.pool())
        .await
        .unwrap();
    }
    let first = core.drain_outbox().await.unwrap();
    assert_eq!(first.remaining, 2, "no sync has said what they are");
    assert!(first.next_retry_at.is_some());
    core.enqueue_mutation(OutboxMutation::Keep {
        song_id: "s1".into(),
        discovery_track_id: None,
        target_folder_id: None,
    })
    .await
    .unwrap();
    assert_eq!(core.drain_outbox().await.unwrap().remaining, 1);
    assert_eq!(*stub.curation_log.lock().await, ["keep:s1"]);
    let synced = &play.expected_session_id;
    client_core::db::set_cursor(core.pool(), "discovery_map", synced).await.unwrap();
    assert_eq!(core.drain_outbox().await.unwrap().remaining, 0, "it is not in the library");
    assert_eq!(*stub.curation_log.lock().await, ["keep:s1"]);
}

#[tokio::test]
async fn only_unknown_online_songs_use_live_classification() {
    let dir = TempDir::new().unwrap();
    let (stub, history, mut config, core, _) = fixture(&dir).await;
    sqlx::query(
        "INSERT INTO tracks (id, title, artist_name, album_name, updated_at)
                 VALUES ('owned', 'Title', 'Artist', 'Album', 1)",
    )
    .execute(core.pool())
    .await
    .unwrap();
    core.set_offline_only(true);
    assert_eq!(core.classify_discovery("owned").await.unwrap(), None);
    assert_eq!(history.classifications.load(Ordering::SeqCst), 0);
    core.set_offline_only(false);
    assert_eq!(
        core.classify_discovery("preview").await.unwrap(),
        Some(true)
    );
    assert_eq!(core.classify_discovery("owned").await.unwrap(), Some(false));
    assert_eq!(core.classify_discovery("owned").await.unwrap(), Some(false));
    assert!(core.enqueue_mutation(queued_play("owned")).await.unwrap() > 0);
    assert_eq!(core.drain_outbox().await.unwrap().replayed, 1);
    assert_eq!(*stub.curation_log.lock().await, ["scrobble:owned"]);
    assert_eq!(history.classifications.load(Ordering::SeqCst), 2);
    history.switch_user.store(true, Ordering::SeqCst);
    core.refresh_discovery_history().await.unwrap();
    core.set_offline_only(true);
    assert_eq!(core.classify_discovery("owned").await.unwrap(), None);
    core.pool().close().await;
    config.soulbeet_base_url = None;
    config.soulbeet_auth = None;
    let standalone = SoulbeetCore::init(config).await.unwrap();
    assert_eq!(
        standalone.classify_discovery("external").await.unwrap(),
        Some(false)
    );
}

#[tokio::test]
async fn offline_occurrence_survives_restart_and_retries_without_blocking_remote_edits() {
    let dir = TempDir::new().unwrap();
    let (stub, history, config, core, play) = fixture(&dir).await;
    sqlx::query(
        "INSERT INTO tracks (id, title, artist_name, album_name, play_count, is_discovery, updated_at)
         VALUES ('s2', 'Preview', 'Artist', 'Album', 4, 1, 0)",
    )
    .execute(core.pool())
    .await
    .unwrap();
    core.set_offline_only(true);
    assert!(core.enqueue_discovery_play(play.clone()).await.unwrap());
    assert!(!core.enqueue_discovery_play(play.clone()).await.unwrap());
    assert_eq!(core.drain_discovery_plays().await.unwrap(), None);
    assert_eq!(core.outbox().pending_count().await.unwrap(), 0);
    assert_eq!(history.reads.load(Ordering::SeqCst), 1);
    let mut track = get_track(core.pool(), "s2").await.unwrap().unwrap();
    assert_eq!(track.play_count, 4);
    assert!(track.last_played_at.is_none());
    track.starred = true;
    track.user_rating = 4;
    track.is_discovery = false;
    upsert_track(core.pool(), &track, false).await.unwrap();
    assert_eq!(get_track(core.pool(), "s2").await.unwrap().unwrap(), track);
    core.pool().close().await;
    let core = SoulbeetCore::init(config).await.unwrap();
    *history.outcome.lock().await = Some(DiscoveryPlayOutcome::Retry);
    let retry = core.drain_discovery_plays().await.unwrap().unwrap();
    assert!(retry > now_unix());
    assert_eq!(core.drain_discovery_plays().await.unwrap(), Some(retry));
    assert_eq!(history.reads.load(Ordering::SeqCst), 2);
    assert_eq!(pending(&core).await, 1);
    *history.outcome.lock().await = Some(DiscoveryPlayOutcome::Duplicate);
    sqlx::query("UPDATE pending_discovery_plays SET next_retry_at = 0")
        .execute(core.pool())
        .await
        .unwrap();
    let (a, b) = tokio::join!(core.drain_discovery_plays(), core.drain_discovery_plays());
    assert_eq!((a.unwrap(), b.unwrap()), (None, None));
    assert_eq!(pending(&core).await, 0);
    let submissions = history.submissions.lock().await;
    assert_eq!(submissions.len(), 2);
    assert_eq!(submissions[0], submissions[1]);
    assert_eq!(
        submissions[0],
        json!({"req": {
            "play_id":play.play_id, "song_id":"s2", "discovery_track_id":"disc-1",
            "started_at_ms":play.started_at_ms, "generation":play.generation, "expected_user_id":"alice"
        }})
    );
    assert!(stub.curation_log.lock().await.is_empty());
}

#[tokio::test]
async fn stale_or_foreign_plays_never_reach_the_preview_endpoint() {
    let dir = TempDir::new().unwrap();
    let (_, history, _, core, play) = fixture(&dir).await;
    for invalid in [
        DiscoveryPlay {
            expected_server: format!("{}/other", play.expected_server),
            ..play.clone()
        },
        DiscoveryPlay {
            expected_user_id: "bob".into(),
            ..play.clone()
        },
        DiscoveryPlay {
            expected_session_id: "previous".into(),
            ..play.clone()
        },
        DiscoveryPlay {
            generation: play.generation + 1,
            ..play.clone()
        },
        DiscoveryPlay {
            started_at_ms: 0,
            ..play.clone()
        },
    ] {
        assert!(!core.enqueue_discovery_play(invalid).await.unwrap());
    }
    core.enqueue_mutation(queued_star("s1")).await.unwrap();
    assert!(core.enqueue_discovery_play(play.clone()).await.unwrap());
    history.generation.store(3, Ordering::SeqCst);
    assert_eq!(core.drain_discovery_plays().await.unwrap(), None);
    assert_eq!(pending(&core).await, 0);
    assert!(!core.enqueue_discovery_play(play.clone()).await.unwrap());
    let next = DiscoveryPlay {
        generation: 3,
        ..play.clone()
    };
    assert!(core.enqueue_discovery_play(next).await.unwrap());
    history.generation.store(4, Ordering::SeqCst);
    assert_eq!(core.drain_discovery_plays().await.unwrap(), None);
    assert_eq!(pending(&core).await, 0);
    assert!(!core
        .enqueue_discovery_play(DiscoveryPlay {
            generation: 4,
            ..play.clone()
        })
        .await
        .unwrap());
    history.generation.store(5, Ordering::SeqCst);
    core.refresh_discovery_history().await.unwrap();
    assert!(core
        .enqueue_discovery_play(DiscoveryPlay {
            generation: 5,
            ..play
        })
        .await
        .unwrap());
    sqlx::query(
        r#"INSERT INTO playback_session (id, queue_json, position_ms, updated_at, active_play_json)
           VALUES (1, '["s2"]', 7200, 0, '{"generation":5,"is_preview":true}')"#,
    )
    .execute(core.pool())
    .await
    .unwrap();
    core.set_soulbeet_auth(None).await;
    let (queue, position, active): (String, i64, String) =
        sqlx::query_as("SELECT queue_json,position_ms,active_play_json FROM playback_session")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(queue, r#"["s2"]"#);
    assert_eq!(position, 7200);
    assert_eq!(
        serde_json::from_str::<Value>(&active).unwrap(),
        json!({"generation":null,"is_preview":true})
    );
    assert_eq!(pending(&core).await, 0);
    assert!(history.submissions.lock().await.is_empty());
    assert_eq!(core.outbox().pending_count().await.unwrap(), 1);
}

#[tokio::test]
async fn bounded_batches_share_consent_refresh_and_skip_expired_occurrences() {
    let dir = TempDir::new().unwrap();
    let (_, history, _, core, play) = fixture(&dir).await;
    for i in 0..10 {
        let occurrence = DiscoveryPlay {
            play_id: format!("occurrence-{i}"),
            ..play.clone()
        };
        assert!(core.enqueue_discovery_play(occurrence).await.unwrap());
    }
    sqlx::query(
        "UPDATE pending_discovery_plays SET started_at_ms = 0 WHERE play_id = 'occurrence-0'",
    )
    .execute(core.pool())
    .await
    .unwrap();
    assert!(core.drain_discovery_plays().await.unwrap().unwrap() <= now_unix());
    assert_eq!(pending(&core).await, 2);
    assert_eq!(history.submissions.lock().await.len(), 7);
    assert_eq!(core.drain_discovery_plays().await.unwrap(), None);
    assert_eq!(core.drain_discovery_plays().await.unwrap(), None);
    assert_eq!(history.reads.load(Ordering::SeqCst), 3);
    assert_eq!(history.submissions.lock().await.len(), 9);
    assert_eq!(pending(&core).await, 0);
}

#[tokio::test]
async fn revocation_during_dispatch_cancels_the_rest_of_the_batch() {
    let dir = TempDir::new().unwrap();
    let (_, history, _, core, play) = fixture(&dir).await;
    for _ in 0..3 {
        assert!(core
            .enqueue_discovery_play(DiscoveryPlay {
                play_id: uuid::Uuid::new_v4().to_string(),
                ..play.clone()
            })
            .await
            .unwrap());
    }
    *history.outcome.lock().await = Some(DiscoveryPlayOutcome::Revoked);
    assert_eq!(core.drain_discovery_plays().await.unwrap(), None);
    assert_eq!(history.submissions.lock().await.len(), 1);
    assert_eq!(pending(&core).await, 0);
    assert!(!core.enqueue_discovery_play(play).await.unwrap());
}

#[tokio::test]
async fn slow_preview_does_not_hold_drop_and_uncertain_delivery_is_terminal() {
    let dir = TempDir::new().unwrap();
    let (stub, history, _, core, play) = fixture(&dir).await;
    history.block.store(true, Ordering::SeqCst);
    *history.outcome.lock().await = Some(DiscoveryPlayOutcome::Uncertain);
    assert!(core.enqueue_discovery_play(play).await.unwrap());
    let drop_song = async {
        history.entered.notified().await;
        core.enqueue_mutation(OutboxMutation::Drop {
            song_id: "s2".into(),
            discovery_track_id: Some("disc-1".into()),
            confirm_delete: false,
        })
        .await
        .unwrap();
        assert_eq!(core.drain_outbox().await.unwrap().replayed, 1);
        assert_eq!(*stub.curation_log.lock().await, ["drop:s2"]);
        history.release.notify_one();
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        let (result, ()) = tokio::join!(core.drain_discovery_plays(), drop_song);
        assert_eq!(result.unwrap(), None);
    })
    .await
    .unwrap();
    assert_eq!(core.drain_discovery_plays().await.unwrap(), None);
    assert_eq!(history.submissions.lock().await.len(), 1);
    assert_eq!(pending(&core).await, 0);
}
