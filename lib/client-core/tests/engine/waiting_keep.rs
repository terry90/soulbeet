//! A Keep or a heart that waited leaves a rating alone that the song may have got since.

use super::*;

fn keep(song_id: &str) -> OutboxMutation {
    OutboxMutation::Keep {
        song_id: song_id.into(),
        discovery_track_id: None,
        target_folder_id: None,
    }
}

/// Everything in the outbox was given a while ago.
async fn wait(core: &SoulbeetCore) {
    sqlx::query("UPDATE mutation_outbox SET created_at = created_at - 60")
        .execute(core.pool())
        .await
        .unwrap();
}

async fn sent(core: &SoulbeetCore, state: &StubState) -> Vec<(String, Value)> {
    core.drain_outbox().await.unwrap();
    std::mem::take(&mut *state.kept.lock().await)
}

fn said(song_id: &str, leaves_rating: Value) -> Vec<(String, Value)> {
    vec![(song_id.into(), leaves_rating)]
}

#[tokio::test]
async fn only_a_keep_that_waited_leaves_the_rating_alone() {
    for change in [keep, favorite] {
        let state = Arc::new(StubState::default());
        let dir = TempDir::new().unwrap();
        let core = synced_core(&dir, &state).await;

        core.enqueue_mutation(change("s1")).await.unwrap();
        assert_eq!(sent(&core, &state).await, said("s1", Value::Null));
        core.enqueue_mutation(change("s2")).await.unwrap();
        wait(&core).await;
        assert_eq!(sent(&core, &state).await, said("s2", true.into()));
    }
}

#[tokio::test]
async fn one_star_that_the_listener_saw_goes_with_the_keep_whenever_it_is_sent() {
    for change in [keep, favorite] {
        let state = Arc::new(StubState::default());
        let dir = TempDir::new().unwrap();
        let core = synced_core(&dir, &state).await;
        let one_star = OutboxMutation::Rate {
            song_id: "s1".into(),
            rating: 1,
            discovery_track_id: None,
        };
        core.enqueue_mutation(one_star).await.unwrap();
        core.enqueue_mutation(change("s1")).await.unwrap();
        // Only the Keep is of interest here.
        sqlx::query("DELETE FROM mutation_outbox WHERE kind = 'rate'")
            .execute(core.pool())
            .await
            .unwrap();
        wait(&core).await;
        assert_eq!(sent(&core, &state).await, said("s1", Value::Null));
    }
}

#[tokio::test]
async fn a_keep_without_a_note_about_the_rating_is_sent_as_ever() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced_core(&dir, &state).await;

    // This app has never seen the song.
    core.enqueue_mutation(keep("elsewhere")).await.unwrap();
    wait(&core).await;
    assert_eq!(sent(&core, &state).await, said("elsewhere", Value::Null));

    // As an earlier version stored it.
    core.enqueue_mutation(keep("s1")).await.unwrap();
    sqlx::query(
        "UPDATE mutation_outbox SET payload_json = json_remove(payload_json, '$.one_star')",
    )
    .execute(core.pool())
    .await
    .unwrap();
    wait(&core).await;
    assert_eq!(sent(&core, &state).await, said("s1", Value::Null));
}
