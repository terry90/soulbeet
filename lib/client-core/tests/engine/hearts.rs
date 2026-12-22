use super::*;
use client_core::{HeartRefusal, RefusedHeart};

async fn synced(state: &Arc<StubState>, dir: &TempDir) -> SoulbeetCore {
    let base_url = start_stub_server(state.clone()).await;
    let core = SoulbeetCore::init(test_config(dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();
    core
}

async fn press(core: &SoulbeetCore, song_id: &str, starred: bool) {
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: song_id.into(),
        starred,
        discovery_track_id: None,
    })
    .await
    .unwrap();
}

async fn heart(core: &SoulbeetCore, song_id: &str) -> (bool, Option<i64>) {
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
    press(&core, "s1", false).await;
    assert_eq!(core.pending_outbox().await.unwrap().len(), 2);
    core.drain_outbox().await.unwrap();
    assert_eq!(
        *state.curation_log.lock().await,
        ["rate:s1:4", "star:s1:false"]
    );
    assert!(!heart(&core, "s1").await.0);
    assert!(core.take_refused_hearts().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_heart_goes_back_and_is_told_once_even_after_a_restart() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced(&state, &dir).await;
    let was = heart(&core, "s1").await;
    state.refuse_star_404.store(true, Ordering::SeqCst);
    press(&core, "s1", true).await;
    assert!(heart(&core, "s1").await.0, "shown at once");
    core.drain_outbox().await.unwrap();
    assert_eq!(heart(&core, "s1").await, was);
    assert_eq!(core.dead_letter_outbox().await.unwrap().len(), 1);

    let title = get_track(core.pool(), "s1").await.unwrap().unwrap().title;
    drop(core);
    let base_url = state.base_url.lock().await.clone();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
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
    state.refuse_star_404.store(true, Ordering::SeqCst);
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
    state.refuse_star_404.store(true, Ordering::SeqCst);
    press(&core, "s1", true).await;
    core.drain_outbox().await.unwrap();
    state.refuse_star_404.store(false, Ordering::SeqCst);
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
    state.refuse_star_404.store(true, Ordering::SeqCst);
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
    state.refuse_star_404.store(true, Ordering::SeqCst);
    press(&core, "s2", true).await;
    core.drain_outbox().await.unwrap();
    let status: String =
        sqlx::query_scalar("SELECT status FROM discovery_tracks WHERE song_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(status, "pending", "a refused heart keeps nothing");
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
