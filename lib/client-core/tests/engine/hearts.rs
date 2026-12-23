use super::*;
use client_core::{HeartRefusal, RefusedHeart};

pub(super) async fn synced(state: &Arc<StubState>, dir: &TempDir) -> SoulbeetCore {
    start_stub_server(state.clone()).await;
    let core = reopened(state, dir).await;
    core.sync_now(true).await.unwrap();
    core
}

pub(super) async fn reopened(state: &StubState, dir: &TempDir) -> SoulbeetCore {
    let base_url = state.base_url.lock().await.clone();
    SoulbeetCore::init(test_config(dir, Some(base_url), 10_000_000))
        .await
        .unwrap()
}

pub(super) async fn press(core: &SoulbeetCore, song_id: &str, starred: bool) {
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: song_id.into(),
        starred,
        discovery_track_id: None,
    })
    .await
    .unwrap();
}

/// What the server says to the next hearts and removals, or that it takes them.
pub(super) async fn answer(state: &StubState, answer: Option<(u16, String)>) {
    *state.curation_answer.lock().await = answer;
}

fn refused(code: &str, retry: &str, cause: Value) -> Option<(u16, String)> {
    let (status, Json(body)) = refusal(json!({
        "code": code,
        "stage": "curation",
        "message": "not for the listener",
        "retry": retry,
        "cause": cause,
    }));
    Some((status.as_u16(), body.to_string()))
}

fn gone() -> Option<(u16, String)> {
    refused("unknown_handle", "not_retryable", Value::Null)
}

/// Lets everything that waits be tried now.
pub(super) async fn no_pause(core: &SoulbeetCore) {
    sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0")
        .execute(core.pool())
        .await
        .unwrap();
}

pub(super) async fn heart(core: &SoulbeetCore, song_id: &str) -> (bool, Option<i64>) {
    let song = get_track(core.pool(), song_id).await.unwrap().unwrap();
    (song.starred, song.starred_at)
}

#[tokio::test]
async fn a_heart_pressed_many_times_is_sent_once_with_the_last_press() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    for starred in [true, false, true, false, true] {
        press(&core, "s1", starred).await;
    }
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s1".into(),
        rating: 4,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    for starred in [false, true] {
        press(&core, "s1", starred).await;
    }
    assert_eq!(core.pending_outbox().await.unwrap().len(), 2);
    core.drain_outbox().await.unwrap();
    assert_eq!(
        *state.curation_log.lock().await,
        ["rate:s1:4", "star:s1:true"]
    );
    assert!(heart(&core, "s1").await.0);
    assert!(core.take_refused_hearts().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_heart_goes_back_and_is_told_once_even_after_a_restart() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let was = heart(&core, "s1").await;
    answer(&state, gone()).await;
    press(&core, "s1", true).await;
    assert!(heart(&core, "s1").await.0, "shown at once");
    core.drain_outbox().await.unwrap();
    assert_eq!(heart(&core, "s1").await, was);
    assert_eq!(core.dead_letter_outbox().await.unwrap().len(), 1);

    let title = get_track(core.pool(), "s1").await.unwrap().unwrap().title;
    drop(core);
    let core = reopened(&state, &dir).await;
    assert_eq!(
        core.take_refused_hearts().await.unwrap(),
        [RefusedHeart {
            song_id: "s1".into(),
            title,
            starred: true,
            reason: HeartRefusal::Gone,
        }]
    );
    assert!(core.take_refused_hearts().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_removal_puts_the_song_back_at_its_place() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    for (song, at) in [("s1", 3_000), ("s2", 2_000)] {
        sqlx::query("UPDATE tracks SET starred = 1, starred_at = ? WHERE id = ?")
            .bind(at)
            .bind(song)
            .execute(core.pool())
            .await
            .unwrap();
    }
    let order = || async {
        let songs = core.list_starred_tracks().await.unwrap();
        songs.into_iter().map(|song| song.id).collect::<Vec<_>>()
    };
    let was = order().await;
    answer(&state, gone()).await;
    // The first press is what the song goes back to, not the one before the last.
    for starred in [false, true, false] {
        press(&core, "s1", starred).await;
    }
    assert!(!order().await.contains(&"s1".to_string()));
    core.drain_outbox().await.unwrap();
    assert_eq!(order().await, was);
    assert_eq!(heart(&core, "s1").await, (true, Some(3_000)));
}

#[tokio::test]
async fn a_press_after_the_refused_one_stands() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    answer(&state, gone()).await;
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    answer(&state, None).await;
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    assert!(heart(&core, "s1").await.0);
    assert!(core.dead_letter_outbox().await.unwrap().is_empty());
    assert!(core.take_refused_hearts().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refusal_from_long_ago_does_not_decide_what_a_song_goes_back_to() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    answer(&state, gone()).await;
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    // Added to the favorites on another device since.
    sqlx::query("UPDATE tracks SET starred = 1, starred_at = 4000 WHERE id = 's1'")
        .execute(core.pool())
        .await
        .unwrap();
    press(&core, "s1", false).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(heart(&core, "s1").await, (true, Some(4_000)));
    assert_eq!(core.dead_letter_outbox().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_heart_that_keeps_a_discovery_song_is_sent_before_it_is_taken_off_again() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let discovery = |status: &'static str| {
        let pool = core.pool().clone();
        async move {
            sqlx::query("UPDATE discovery_tracks SET status = ? WHERE song_id = 's2'")
                .bind(status)
                .execute(&pool)
                .await
                .unwrap()
                .rows_affected()
        }
    };
    assert_eq!(discovery("pending").await, 1);
    press(&core, "s2", true).await;
    press(&core, "s2", false).await;
    assert_eq!(core.pending_outbox().await.unwrap().len(), 2);
    core.drain_outbox().await.unwrap();
    assert_eq!(
        *state.curation_log.lock().await,
        ["star:s2:true", "star:s2:false"]
    );

    discovery("pending").await;
    answer(&state, gone()).await;
    press(&core, "s2", true).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(
        discovery_status(&core).await,
        "pending",
        "a refused heart keeps nothing"
    );
}

async fn discovery_status(core: &SoulbeetCore) -> String {
    sqlx::query_scalar("SELECT status FROM discovery_tracks WHERE song_id = 's2'")
        .fetch_one(core.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_refused_heart_gives_a_song_back_to_discovery_even_after_a_later_press() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    sqlx::query("UPDATE discovery_tracks SET status = 'pending' WHERE song_id = 's2'")
        .execute(core.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE tracks SET is_discovery = 1 WHERE id = 's2'")
        .execute(core.pool())
        .await
        .unwrap();
    press(&core, "s2", true).await;
    press(&core, "s2", false).await;
    answer(&state, gone()).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(discovery_status(&core).await, "pending");
    let song = get_track(core.pool(), "s2").await.unwrap().unwrap();
    assert!(song.is_discovery && !song.starred);
    assert!(
        core.take_refused_hearts().await.unwrap().is_empty(),
        "it is as the last press wants it"
    );
}

#[tokio::test]
async fn presses_queued_by_an_older_app_are_still_sent() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    for (key, starred) in [("old-1", true), ("old-2", false)] {
        sqlx::query(
            "INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at)
             VALUES (?, 'star', 's1', ?, ?)",
        )
        .bind(key)
        .bind(json!({"kind": "star", "song_id": "s1", "starred": starred, "discovery_track_id": null}).to_string())
        .bind(now_unix())
        .execute(core.pool())
        .await
        .unwrap();
    }
    core.drain_outbox().await.unwrap();
    assert_eq!(
        *state.curation_log.lock().await,
        ["star:s1:true", "star:s1:false"]
    );
}

#[tokio::test]
async fn the_statistics_count_the_local_copy() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let song = get_track(core.pool(), "s1").await.unwrap().unwrap();
    sqlx::query("DELETE FROM tracks")
        .execute(core.pool())
        .await
        .unwrap();
    for (id, artist, genre, rating, plays) in [
        ("a", "Mira Sol", "Rock", 5, 7),
        ("b", "mira sol", "Rock", 0, 2),
        ("c", "Vale", "Jazz", 2, 9),
        ("d", "Vale", "", 0, 0),
    ] {
        let mut song = song.clone();
        song.id = id.into();
        song.title = format!("Song {id}");
        song.artist_name = artist.into();
        song.genre = Some(genre.into());
        song.user_rating = rating;
        song.play_count = plays;
        song.duration_secs = 100;
        upsert_track(core.pool(), &song, false).await.unwrap();
    }
    let stats = core.library_insights().await.unwrap();
    assert_eq!((stats.total_tracks, stats.total_artists), (4, 2));
    assert_eq!((stats.rated_tracks, stats.unrated_tracks), (2, 2));
    assert_eq!(stats.average_rating, 3.5);
    assert_eq!(stats.rating_distribution, [0, 1, 0, 0, 1]);
    assert_eq!(
        stats.genres,
        [("Rock".to_string(), 2), ("Jazz".to_string(), 1)]
    );
    assert_eq!((stats.total_plays, stats.total_duration_secs), (18, 400));
    assert_eq!(
        stats.top_played_artists,
        [("Mira Sol".to_string(), 9), ("Vale".to_string(), 9)]
    );
    let songs: Vec<&str> = (stats.top_played_tracks.iter())
        .map(|song| song.song_id.as_str())
        .collect();
    assert_eq!(songs, ["c", "a", "b"]);
}

#[tokio::test]
async fn a_heart_goes_back_only_when_soulbeet_refuses_it() {
    let proxy = |status| Some((status, "<html>not here</html>".to_string()));
    let navidrome = json!({ "service": "navidrome", "status": 70, "raw": "data not found" });
    for (what, said, expected) in [
        ("gone from Soulbeet", gone(), Some(HeartRefusal::Gone)),
        (
            "gone from Navidrome a moment ago",
            refused("navidrome_refused", "not_retryable", navidrome),
            Some(HeartRefusal::Gone),
        ),
        (
            "refused by Navidrome",
            refused("navidrome_refused", "not_retryable", Value::Null),
            Some(HeartRefusal::Refused),
        ),
        (
            "Navidrome is down",
            refused("navidrome_unreachable", "same_source_later", Value::Null),
            None,
        ),
        ("a proxy while Soulbeet restarts", proxy(404), None),
        ("a proxy without Soulbeet", proxy(502), None),
        ("a tunnel without Soulbeet", proxy(530), None),
        ("signed out", proxy(401), None),
    ] {
        let state = Arc::new(StubState::default());
        let dir = TempDir::new().unwrap();
        let core = synced(&state, &dir).await;
        answer(&state, said).await;
        press(&core, "s1", true).await;
        core.drain_outbox().await.unwrap();
        let told = core.take_refused_hearts().await.unwrap();
        assert_eq!(told.first().map(|heart| heart.reason), expected, "{what}");
        assert_eq!(heart(&core, "s1").await.0, expected.is_none(), "{what}");
        answer(&state, None).await;
        no_pause(&core).await;
        core.drain_outbox().await.unwrap();
        let sent = state.curation_log.lock().await.clone();
        let later: &[&str] = if expected.is_none() {
            &["star:s1:true"]
        } else {
            &[]
        };
        assert_eq!(sent, later, "{what}");
    }
}

#[tokio::test]
async fn changes_wait_as_long_as_the_server_is_away() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let live = state.base_url.lock().await.clone();
    // What a proxy or a tunnel says while Soulbeet is off is no answer.
    press(&core, "s1", true).await;
    for status in [500, 502, 503, 504, 520, 521, 522, 523, 524, 525, 526, 530] {
        answer(
            &state,
            Some((status, format!("<html>error code: {status}</html>"))),
        )
        .await;
        no_pause(&core).await;
        let report = core.drain_outbox().await.unwrap();
        assert_eq!((report.replayed, report.remaining), (0, 1), "{status}");
        assert_eq!(
            core.pending_outbox().await.unwrap()[0].attempts,
            0,
            "{status}"
        );
    }
    answer(&state, None).await;
    drop(core);
    let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let away = format!("http://{}", nobody.local_addr().unwrap());
    drop(nobody);
    let core = SoulbeetCore::init(test_config(&dir, Some(away), 10_000_000))
        .await
        .unwrap();
    press(&core, "s1", true).await;
    for change in [
        OutboxMutation::Rate {
            song_id: "s2".into(),
            rating: 4,
            discovery_track_id: None,
        },
        OutboxMutation::Keep {
            song_id: "s3".into(),
            discovery_track_id: None,
            target_folder_id: None,
        },
    ] {
        core.enqueue_mutation(change).await.unwrap();
    }
    let mut pause = 0;
    for _ in 0..30 {
        no_pause(&core).await;
        // Two that reach nobody end a round, the next one begins with the third.
        for _ in 0..2 {
            let report = core.drain_outbox().await.unwrap();
            assert_eq!((report.replayed, report.remaining), (0, 3));
        }
        let report = core.drain_outbox().await.unwrap();
        let next = report.next_retry_at.expect("it is tried again") - now_unix();
        assert!(next >= pause - 2, "{next} after {pause}");
        pause = next;
    }
    assert!(
        (3_595..=3_600).contains(&pause),
        "a phone can sleep: {pause}"
    );
    assert!(core.dead_letter_outbox().await.unwrap().is_empty());
    assert!(heart(&core, "s1").await.0);
    assert!(core.take_refused_hearts().await.unwrap().is_empty());
    drop(core);

    let core = SoulbeetCore::init(test_config(&dir, Some(live), 10_000_000))
        .await
        .unwrap();
    assert_eq!(
        core.drain_outbox().await.unwrap().replayed,
        0,
        "still in its pause"
    );
    core.sync_now(false).await.unwrap();
    let mut sent = state.curation_log.lock().await.clone();
    sent.sort();
    assert_eq!(sent, ["keep:s3", "rate:s2:4", "star:s1:true"]);
    assert!(core.pending_outbox().await.unwrap().is_empty());
}

#[tokio::test]
async fn one_answer_after_a_lost_connection_costs_one_try() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let busy = json!({ "message": "database is locked", "code": 500 }).to_string();
    answer(&state, Some((503, String::new()))).await;
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    answer(&state, Some((500, busy))).await;
    no_pause(&core).await;
    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.failed, report.remaining), (1, 1));
    assert_eq!(core.pending_outbox().await.unwrap()[0].attempts, 1);
    assert!(core.take_refused_hearts().await.unwrap().is_empty());
    assert!(heart(&core, "s1").await.0);
}

#[tokio::test]
async fn plays_that_wait_for_the_music_server_hold_back_no_heart() {
    let dir = TempDir::new().unwrap();
    let (state, core) = restored_outbox(&dir).await;
    let live = state.base_url.lock().await.clone();
    let signed_in = SoulbeetAuth::SessionCookie("test-token".into());
    seed_confirmed_library(&core, &live, signed_in, &["s3"]).await;
    let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let away = format!("http://{}", nobody.local_addr().unwrap());
    drop(nobody);
    let mut music = test_config(&dir, Some(away), 10_000_000).navidrome.unwrap();
    core.set_navidrome_credentials(music.clone()).await;
    for song in ["s1", "s2"] {
        core.enqueue_mutation(queued_play(song)).await.unwrap();
    }
    press(&core, "s3", true).await;
    // The song that was just played, too.
    press(&core, "s1", true).await;
    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.replayed, report.remaining), (2, 2));
    assert_eq!(
        *state.curation_log.lock().await,
        ["star:s3:true", "star:s1:true"]
    );

    // What Soulbeet answers says nothing about the music server.
    let tries = || async {
        let rows = core.pending_outbox().await.unwrap();
        let plays = rows.iter().filter(|row| row.kind == "scrobble");
        plays
            .map(|row| {
                serde_json::from_str::<Value>(&row.payload_json).unwrap()["unreached"].clone()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(tries().await, [json!(1), json!(1)]);
    press(&core, "s3", false).await;
    assert_eq!(core.drain_outbox().await.unwrap().replayed, 1);
    assert_eq!(tries().await, [json!(1), json!(1)]);

    // The music server is back.
    music.base_url = live;
    core.set_navidrome_credentials(music).await;
    core.send_waiting().await.unwrap();
    let mut sent = state.curation_log.lock().await.split_off(3);
    sent.sort();
    assert_eq!(sent, ["scrobble:s1", "scrobble:s2"]);
}

#[tokio::test]
async fn an_answer_or_an_open_connection_ends_the_pause() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let away = || Some((503, "away".to_string()));
    answer(&state, away()).await;
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    answer(&state, None).await;
    core.drain_outbox().await.unwrap();
    assert!(state.curation_log.lock().await.is_empty(), "in its pause");
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s2".into(),
        rating: 4,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.replayed, report.remaining), (2, 0));
    assert_eq!(
        *state.curation_log.lock().await,
        ["rate:s2:4", "star:s1:true"]
    );

    answer(&state, away()).await;
    press(&core, "s1", false).await;
    core.drain_outbox().await.unwrap();
    answer(&state, None).await;
    core.connect_ws(Duration::from_secs(20)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !core.pending_outbox().await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("sent as soon as the connection is open");
    assert!(!heart(&core, "s1").await.0);
}

/// Holds one request of a sync, takes the heart of s1 off meanwhile and lets the old answer come.
async fn heart_off_during_a_sync(full: bool) {
    let state = Arc::new(StubState::default());
    *state.starred.lock().await = vec!["s1".into()];
    let dir = TempDir::new().unwrap();
    let core = Arc::new(synced(&state, &dir).await);
    assert!(heart(&core, "s1").await.0);
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let held = |on: bool| {
        let hold = on.then(|| (entered.clone(), release.clone())).unzip();
        let state = state.clone();
        async move {
            let (entered, release) = hold;
            if full {
                *state.starred2_entered.lock().await = entered;
                *state.starred2_release.lock().await = release;
            } else {
                *state.search3_entered_notify.lock().await = entered;
                *state.search3_release_notify.lock().await = release;
            }
        }
    };
    held(true).await;
    let syncing = tokio::spawn({
        let core = core.clone();
        async move { core.sync_now(full).await }
    });
    entered.notified().await;
    held(false).await;
    press(&core, "s1", false).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s1:false"]);
    state.starred.lock().await.clear();
    assert!(core.is_heart_ahead("s1").await.unwrap());
    release.notify_one();
    syncing.await.unwrap().unwrap();
    assert!(
        !heart(&core, "s1").await.0,
        "the answer is from before the press"
    );

    core.sync_now(full).await.unwrap();
    assert!(!heart(&core, "s1").await.0);
    assert!(!core.is_heart_ahead("s1").await.unwrap());
    // From now on the server decides again, also after a restart.
    *state.starred.lock().await = vec!["s1".into()];
    drop(core);
    let core = reopened(&state, &dir).await;
    core.sync_now(full).await.unwrap();
    assert!(heart(&core, "s1").await.0, "added on another device");
}

#[tokio::test]
async fn a_full_sync_that_was_loading_does_not_bring_a_heart_back() {
    heart_off_during_a_sync(true).await;
}

#[tokio::test]
async fn a_quick_sync_that_was_loading_does_not_bring_a_heart_back() {
    heart_off_during_a_sync(false).await;
}

#[tokio::test]
async fn a_message_about_an_older_press_does_not_count_while_a_newer_one_waits() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    assert!(!core.is_heart_ahead("s1").await.unwrap());
    press(&core, "s1", true).await;
    assert!(core.is_heart_ahead("s1").await.unwrap(), "it waits");
    core.drain_outbox().await.unwrap();
    assert!(core.is_heart_ahead("s1").await.unwrap(), "no sync since");
    assert!(!core.is_heart_ahead("s2").await.unwrap());
    core.sync_now(false).await.unwrap();
    assert!(!core.is_heart_ahead("s1").await.unwrap());
}

#[tokio::test]
async fn quick_presses_are_saved_in_their_order() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = Arc::new(synced(&state, &dir).await);
    for _ in 0..12 {
        // Another writer holds the database for longer than the gap between the presses.
        let mut busy = core.pool().begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("UPDATE tracks SET play_count = play_count")
            .execute(&mut *busy)
            .await
            .unwrap();
        let mut saves = Vec::new();
        for starred in [true, false] {
            let core = core.clone();
            saves.push(tokio::spawn(
                async move { press(&core, "s1", starred).await },
            ));
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        busy.commit().await.unwrap();
        for save in saves {
            save.await.unwrap();
        }
        assert!(!heart(&core, "s1").await.0, "off was pressed last");
    }
}

#[tokio::test]
async fn a_heart_that_is_as_it_was_before_is_not_told_as_refused() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    press(&core, "s1", true).await;
    press(&core, "s1", false).await;
    answer(&state, gone()).await;
    core.drain_outbox().await.unwrap();
    assert!(!heart(&core, "s1").await.0);
    assert!(core.take_refused_hearts().await.unwrap().is_empty());
    assert!(core.dead_letter_outbox().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_retried_heart_shows_again() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    answer(&state, gone()).await;
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    assert!(!heart(&core, "s1").await.0);
    answer(&state, None).await;
    assert_eq!(core.retry_dead_letters().await.unwrap(), 1);
    assert!(heart(&core, "s1").await.0);
    core.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
    assert!(heart(&core, "s1").await.0);
}

#[tokio::test]
async fn a_told_refusal_is_no_failure_any_more() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    answer(&state, gone()).await;
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(core.dead_letter_outbox().await.unwrap().len(), 1);
    assert_eq!(core.take_refused_hearts().await.unwrap().len(), 1);
    assert!(core.dead_letter_outbox().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_press_that_takes_back_an_unsent_one_sends_nothing_and_keeps_the_date() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    sqlx::query("UPDATE tracks SET starred = 1, starred_at = 3000 WHERE id = 's1'")
        .execute(core.pool())
        .await
        .unwrap();
    press(&core, "s1", false).await;
    press(&core, "s1", true).await;
    assert_eq!(heart(&core, "s1").await, (true, Some(3_000)));
    assert!(core.pending_outbox().await.unwrap().is_empty());

    // Once the server may have the first press, the second has to be sent too.
    answer(&state, Some((502, "away".into()))).await;
    press(&core, "s1", false).await;
    core.drain_outbox().await.unwrap();
    press(&core, "s1", true).await;
    press(&core, "s1", false).await;
    press(&core, "s1", true).await;
    answer(&state, None).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
}

#[tokio::test]
async fn a_heart_with_undo_is_sent_when_undo_is_over_and_not_before() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let favorite = || async {
        sqlx::query("UPDATE tracks SET starred = 1, starred_at = 3000 WHERE id = 's1'")
            .execute(core.pool())
            .await
            .unwrap();
    };
    favorite().await;
    core.take_heart_off_with_undo("s1").await.unwrap();
    assert!(!heart(&core, "s1").await.0, "it leaves at once");
    core.sync_now(true).await.unwrap();
    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.replayed, report.remaining), (0, 1));
    let wait = report.next_retry_at.unwrap() - now_unix();
    assert!(
        (6..=10).contains(&wait),
        "a closed app sends it soon: {wait}"
    );
    press(&core, "s1", true).await;
    assert_eq!(heart(&core, "s1").await, (true, Some(3_000)));
    core.drain_outbox().await.unwrap();
    assert!(
        state.curation_log.lock().await.is_empty(),
        "Undo sends nothing"
    );

    core.take_heart_off_with_undo("s1").await.unwrap();
    core.send_heart("s1").await.unwrap();
    core.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s1:false"]);
    assert!(!heart(&core, "s1").await.0);
}
