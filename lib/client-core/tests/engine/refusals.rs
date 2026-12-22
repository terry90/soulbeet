use super::hearts::{answer, heart, no_pause, press, reopened, synced};
use super::*;
use client_core::HeartRefusal;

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
    for said in ["later", "final"] {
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
        assert!(get_track(core.pool(), "s3").await.unwrap().is_none());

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
