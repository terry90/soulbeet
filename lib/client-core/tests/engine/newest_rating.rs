//! A song has one rating, so an older one in the outbox must not be sent after a newer one.

use super::*;

#[derive(Default)]
struct Server {
    sent: Mutex<Vec<(String, u64)>>,
    answer: Mutex<Option<StatusCode>>,
    hold: Mutex<Option<Arc<Notify>>>,
}

async fn rate(State(server): State<Arc<Server>>, Json(body): Json<Value>) -> impl IntoResponse {
    let req = &body["req"];
    let song = req["song_id"].as_str().filter(|id| !id.is_empty());
    let song = song.or(req["discovery_track_id"].as_str()).unwrap_or_default();
    let rating = req["rating"].as_u64().unwrap();
    server.sent.lock().await.push((song.into(), rating));
    let hold = server.hold.lock().await.clone();
    if let Some(hold) = hold {
        hold.notified().await;
    }
    match *server.answer.lock().await {
        Some(refused) => refused.into_response(),
        None => Json(json!({"song_id": song, "action": "rated", "rating": rating})).into_response(),
    }
}

async fn unrated() -> impl IntoResponse {
    Json(json!({"subsonic-response": {"status": "ok", "song": {"id": "song", "title": "Song"}}}))
}

async fn setup() -> (Arc<SoulbeetCore>, Arc<Server>, TempDir) {
    let server = Arc::new(Server::default());
    let app = Router::new()
        .route("/api/curation/rate", post(rate))
        .route("/rest/getSong", get(unrated))
        .with_state(server.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    (Arc::new(core), server, dir)
}

async fn give(core: &SoulbeetCore, song_id: &str, pick: Option<&str>, rating: u8) {
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: song_id.into(),
        rating,
        discovery_track_id: pick.map(str::to_string),
    })
    .await
    .unwrap();
}

fn sent(all: &[(&str, u64)]) -> Vec<(String, u64)> {
    all.iter().map(|(song, rating)| (song.to_string(), *rating)).collect()
}

async fn no_backoff(core: &SoulbeetCore) {
    sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0")
        .execute(core.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_newer_rating_takes_the_place_of_older_ones_of_the_same_song() {
    let (core, server, _dir) = setup().await;
    give(&core, "moth", None, 1).await;
    give(&core, "kiln", None, 2).await;
    give(&core, "", Some("pick-a"), 1).await;
    give(&core, "", Some("pick-b"), 1).await;
    give(&core, "moth", None, 4).await;
    give(&core, "", Some("pick-a"), 5).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(
        *server.sent.lock().await,
        sent(&[("kiln", 2), ("pick-b", 1), ("moth", 4), ("pick-a", 5)])
    );
}

#[tokio::test]
async fn a_rating_that_was_given_up_does_not_come_back_after_a_newer_one() {
    let (core, server, _dir) = setup().await;
    *server.answer.lock().await = Some(StatusCode::UNPROCESSABLE_ENTITY);
    give(&core, "moth", None, 1).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(core.outbox().dead_lettered().await.unwrap().len(), 1);
    *server.answer.lock().await = None;
    give(&core, "moth", None, 4).await;
    core.drain_outbox().await.unwrap();
    core.outbox().retry_dead_letters().await.unwrap();
    core.drain_outbox().await.unwrap();
    assert_eq!(*server.sent.lock().await, sent(&[("moth", 1), ("moth", 4)]));
}

#[tokio::test]
async fn a_rating_on_its_way_is_not_removed_and_is_not_sent_again_after_a_newer_one() {
    let (core, server, _dir) = setup().await;
    let hold = Arc::new(Notify::new());
    *server.hold.lock().await = Some(hold.clone());
    *server.answer.lock().await = Some(StatusCode::BAD_GATEWAY);
    give(&core, "moth", None, 1).await;
    let drain = tokio::spawn({
        let core = core.clone();
        async move { core.drain_outbox().await }
    });
    while server.sent.lock().await.is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    give(&core, "moth", None, 4).await;
    assert_eq!(core.outbox().pending().await.unwrap().len(), 2, "it is on its way");
    *server.hold.lock().await = None;
    hold.notify_one();
    let report = drain.await.unwrap().unwrap();
    assert_eq!(report.remaining, 1);
    assert!(report.next_retry_at.is_some(), "the newer one goes at once");

    *server.answer.lock().await = None;
    no_backoff(&core).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(*server.sent.lock().await, sent(&[("moth", 1), ("moth", 4)]));
}

#[tokio::test]
async fn a_newer_rating_takes_the_place_of_one_that_waited_through_an_outage() {
    let (core, server, _dir) = setup().await;
    *server.answer.lock().await = Some(StatusCode::BAD_GATEWAY);
    give(&core, "moth", None, 1).await;
    for _ in 0..2 {
        no_backoff(&core).await;
        core.drain_outbox().await.unwrap();
    }
    give(&core, "moth", None, 4).await;
    assert_eq!(core.outbox().pending().await.unwrap().len(), 1);
    *server.answer.lock().await = None;
    no_backoff(&core).await;
    core.drain_outbox().await.unwrap();
    assert_eq!(*server.sent.lock().await, sent(&[("moth", 1), ("moth", 1), ("moth", 4)]));
}
