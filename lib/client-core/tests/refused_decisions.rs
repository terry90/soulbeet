use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::Router;
use client_core::db::{get_track, upsert_discovery_track, upsert_track};
use client_core::models::{
    CachePolicy, ClientConfig, DevicePlatform, LocalDiscoveryTrack, OutboxMutation, SoulbeetAuth,
};
use client_core::SoulbeetCore;
use serde_json::json;
use tempfile::TempDir;
use tokio::net::TcpListener;

/// Answers every change with the next status, and with 200 when none is left.
#[derive(Default)]
struct Server {
    answers: Mutex<VecDeque<u16>>,
    asked: Mutex<Vec<String>>,
}

struct Device {
    core: SoulbeetCore,
    config: ClientConfig,
    server: Arc<Server>,
    _dir: TempDir,
}

const SONG: &str = "song";
const PICK: &str = "pick";
const EXPIRES: &str = "2030-01-08T00:00:00Z";

impl Device {
    async fn new() -> Self {
        let server = Arc::new(Server::default());
        let app = Router::new()
            .fallback(|State(server): State<Arc<Server>>, uri: Uri| async move {
                server.asked.lock().unwrap().push(uri.path().to_string());
                let status = server.answers.lock().unwrap().pop_front().unwrap_or(200);
                StatusCode::from_u16(status).unwrap()
            })
            .with_state(server.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let dir = TempDir::new().unwrap();
        let config = ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(url),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("test-token".into())),
            navidrome: None,
            device_id: "phone".into(),
            device_name: "Phone".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        };
        let core = SoulbeetCore::init(config.clone()).await.unwrap();
        let track = serde_json::from_value(json!({
            "id": SONG, "title": "Moth Lantern", "artist_name": "Paper Birds", "album_name": "",
            "duration_secs": 200, "starred": false, "user_rating": 0, "play_count": 0,
            "is_discovery": true, "updated_at": 1
        }))
        .unwrap();
        upsert_track(core.pool(), &track, false).await.unwrap();
        let pick = LocalDiscoveryTrack {
            id: PICK.into(),
            song_id: Some(SONG.into()),
            artist: "Paper Birds".into(),
            title: "Moth Lantern".into(),
            album: None,
            folder_path: None,
            profile_slug: None,
            mix_slug: None,
            status: "pending".into(),
            created_at: None,
            expires_at: Some(EXPIRES.into()),
            reason_json: None,
            exclude_from_core_taste: false,
            updated_at: 1,
        };
        upsert_discovery_track(core.pool(), &pick, false).await.unwrap();
        Self { core, config, server, _dir: dir }
    }

    /// As it is after the app was closed and opened again.
    async fn restart(&mut self) {
        self.core.pool().close().await;
        self.core = SoulbeetCore::init(self.config.clone()).await.unwrap();
    }

    /// The song belongs to the library, with a heart from long ago.
    async fn own_favorite(&self) {
        sqlx::raw_sql(
            "UPDATE discovery_tracks SET status = 'promoted';
             UPDATE tracks SET is_discovery = 0, starred = 1, starred_at = 77;",
        )
        .execute(self.core.pool())
        .await
        .unwrap();
    }

    async fn decide(&self, decision: OutboxMutation) {
        self.core.enqueue_mutation(decision).await.unwrap();
    }

    /// Sends everything that waits, whatever its next try is.
    async fn send(&self, answers: &[u16]) {
        self.server.answers.lock().unwrap().extend(answers);
        sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0")
            .execute(self.core.pool())
            .await
            .unwrap();
        self.core.drain_outbox().await.unwrap();
    }

    async fn status(&self) -> (String, Option<String>) {
        sqlx::query_as("SELECT status, expires_at FROM discovery_tracks WHERE id = ?")
            .bind(PICK)
            .fetch_one(self.core.pool())
            .await
            .unwrap()
    }

    /// Whether the song waits for a decision, its heart and when it got it.
    async fn song(&self) -> (bool, bool, Option<i64>) {
        let song = get_track(self.core.pool(), SONG).await.unwrap().unwrap();
        let waits = self.status().await.0 == "pending";
        assert_eq!(song.is_discovery, waits, "both tables agree");
        (waits, song.starred, song.starred_at)
    }

    /// What the app is told: does the song wait again, and which heart does it have again?
    async fn told(&self) -> Vec<(bool, Option<bool>)> {
        let refused = self.core.take_refused_decisions().await.unwrap();
        for one in &refused {
            assert_eq!(
                (one.song_id.as_str(), one.title.as_str(), one.artist.as_str()),
                (SONG, "Moth Lantern", "Paper Birds")
            );
        }
        refused.iter().map(|one| (one.waits_again, one.starred)).collect()
    }

    fn asked(&self) -> usize {
        self.server.asked.lock().unwrap().len()
    }
}

fn keep() -> OutboxMutation {
    OutboxMutation::Keep {
        song_id: SONG.into(),
        discovery_track_id: Some(PICK.into()),
        target_folder_id: None,
    }
}

fn favorite(starred: bool) -> OutboxMutation {
    OutboxMutation::Star {
        song_id: SONG.into(),
        starred,
        discovery_track_id: Some(PICK.into()),
    }
}

#[tokio::test]
async fn a_keep_that_is_refused_later_waits_again_and_is_told_once() {
    let mut device = Device::new().await;
    device.decide(keep()).await;
    device.send(&[503]).await;
    assert_eq!(device.song().await, (false, false, None), "no answer yet");
    assert_eq!(device.told().await, []);

    device.restart().await;
    device.send(&[409]).await;
    assert_eq!(device.status().await, ("pending".into(), Some(EXPIRES.into())));
    assert_eq!(device.song().await, (true, false, None));

    device.restart().await;
    assert_eq!(device.told().await, [(true, None)]);
    assert_eq!(device.told().await, []);

    let asked = device.asked();
    assert_eq!(device.core.outbox_summary().await.unwrap().dead_letter_count, 0);
    assert_eq!(device.core.retry_dead_letters().await.unwrap(), 0);
    device.send(&[]).await;
    assert_eq!(device.asked(), asked, "nothing is sent again");
}

#[tokio::test]
async fn a_refused_favorite_gives_its_heart_back_and_leaves_the_stars() {
    let device = Device::new().await;
    device.decide(favorite(true)).await;
    assert!(device.song().await.1);
    device
        .decide(OutboxMutation::Rate {
            song_id: SONG.into(),
            rating: 4,
            discovery_track_id: Some(PICK.into()),
        })
        .await;
    device.send(&[409]).await;
    assert_eq!(device.song().await, (true, false, None));
    let song = get_track(device.core.pool(), SONG).await.unwrap().unwrap();
    assert_eq!(song.user_rating, 4);
    assert_eq!(device.told().await, [(true, Some(false))]);
}

#[tokio::test]
async fn a_refused_heart_of_an_own_song_gets_its_old_place_among_the_favorites() {
    let device = Device::new().await;
    device.own_favorite().await;
    device.decide(favorite(false)).await;
    assert_eq!(device.song().await, (false, false, None));
    device.send(&[409]).await;
    assert_eq!(device.song().await, (false, true, Some(77)));
    assert_eq!(device.told().await, [(false, Some(true))]);
}

#[tokio::test]
async fn a_later_decision_wins_over_a_refused_one() {
    // Kept as a favorite after all.
    let device = Device::new().await;
    device.decide(keep()).await;
    device.decide(favorite(true)).await;
    device.send(&[409, 200]).await;
    let (waits, starred, _) = device.song().await;
    assert_eq!((waits, starred), (false, true));
    assert_eq!(device.told().await, []);

    // Both refused: one message, and the song is what it was before the first.
    let device = Device::new().await;
    device.decide(keep()).await;
    device.decide(favorite(true)).await;
    device.send(&[409, 409]).await;
    assert_eq!(device.song().await, (true, false, None));
    assert_eq!(device.told().await, [(true, Some(false))]);

    // Dropped since.
    let device = Device::new().await;
    device.decide(keep()).await;
    device
        .decide(OutboxMutation::Drop {
            song_id: SONG.into(),
            discovery_track_id: Some(PICK.into()),
            confirm_delete: false,
        })
        .await;
    device.send(&[409, 200]).await;
    assert_eq!(device.status().await.0, "removed");
    assert_eq!(device.told().await, []);

    // The heart was taken away again.
    let device = Device::new().await;
    device.own_favorite().await;
    device.decide(favorite(false)).await;
    device.decide(favorite(true)).await;
    device.send(&[409, 200]).await;
    let (_, starred, starred_at) = device.song().await;
    assert!(starred && starred_at > Some(77));
    assert_eq!(device.told().await, []);
}

#[tokio::test]
async fn a_song_that_is_kept_again_before_the_app_asks_is_not_told() {
    let device = Device::new().await;
    device.decide(keep()).await;
    device.send(&[409]).await;
    device.decide(keep()).await;
    assert_eq!(device.told().await, []);
    device.send(&[200]).await;
    assert_eq!(device.song().await, (false, false, None));
}

#[tokio::test]
async fn a_keep_that_an_older_version_queued_stays_a_failed_change() {
    let mut device = Device::new().await;
    device.decide(keep()).await;
    let older = serde_json::to_string(&keep()).unwrap();
    sqlx::query("UPDATE mutation_outbox SET payload_json = ?")
        .bind(&older)
        .execute(device.core.pool())
        .await
        .unwrap();
    device.restart().await;
    device.send(&[409]).await;
    assert_eq!(device.song().await, (false, false, None));
    assert_eq!(device.told().await, []);
    assert_eq!(device.core.retry_dead_letters().await.unwrap(), 1);
    device.send(&[200]).await;
    assert_eq!(device.asked(), 2);
    assert_eq!(device.core.pending_outbox().await.unwrap(), []);
}

#[tokio::test]
async fn an_older_version_can_read_what_this_one_queued() {
    let device = Device::new().await;
    device.decide(favorite(true)).await;
    let row = device.core.pending_outbox().await.unwrap().remove(0);
    assert!(row.payload_json.contains("before"));
    assert_eq!(
        serde_json::from_str::<OutboxMutation>(&row.payload_json).unwrap(),
        favorite(true)
    );
}
