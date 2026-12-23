use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::Router;
use client_core::db::{get_track, upsert_discovery_track, upsert_track};
use client_core::models::{
    CachePolicy, ClientConfig, DevicePlatform, LocalDiscoveryTrack, NavidromeCredentials,
    OutboxMutation, SoulbeetAuth,
};
use client_core::SoulbeetCore;
use serde_json::json;
use tempfile::TempDir;
use tokio::net::TcpListener;

/// Status and body.
type Answer = (u16, String);

const NOTHING: [&str; 0] = [];
const TAKEN: &str = r#"{ "subsonic-response": { "status": "ok" } }"#;

/// Answers every change with the next answer, and takes it when none is left.
#[derive(Default)]
struct Server {
    answers: Mutex<VecDeque<Answer>>,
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
        Self::with(true).await
    }

    /// Asks Soulbeet, or Navidrome when there is no Soulbeet.
    async fn with(soulbeet: bool) -> Self {
        let server = Arc::new(Server::default());
        let app = Router::new()
            .fallback(|State(server): State<Arc<Server>>, uri: Uri| async move {
                server.asked.lock().unwrap().push(uri.path().to_string());
                let next = server.answers.lock().unwrap().pop_front();
                let (status, body) = next.unwrap_or((200, TAKEN.into()));
                (StatusCode::from_u16(status).unwrap(), body)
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
            soulbeet_base_url: soulbeet.then(|| url.clone()),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("test-token".into())),
            navidrome: (!soulbeet).then(|| NavidromeCredentials {
                base_url: url,
                username: "listener".into(),
                subsonic_salt: "salt".into(),
                subsonic_token: "token".into(),
                api_version: "1.16.1".into(),
                client_name: "test".into(),
            }),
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
        self.send_with(answers.iter().map(|status| (*status, TAKEN.into()))).await;
    }

    async fn send_with(&self, answers: impl IntoIterator<Item = Answer>) {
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

    /// What the app is told: a Keep, whether its song waits again, and hearts.
    async fn told(&self) -> Vec<&'static str> {
        let keeps = self.core.take_refused_decisions().await.unwrap();
        let hearts = self.core.take_refused_hearts().await.unwrap();
        let mut told = Vec::new();
        for one in &keeps {
            assert_eq!(
                (one.song_id.as_str(), one.title.as_str(), one.artist.as_str()),
                (SONG, "Moth Lantern", "Paper Birds")
            );
            told.push(if one.waits_again { "keep, waits again" } else { "keep" });
        }
        for one in &hearts {
            assert_eq!((one.song_id.as_str(), one.title.as_str()), (SONG, "Moth Lantern"));
            told.push(if one.starred { "heart on" } else { "heart off" });
        }
        told
    }

    fn asked(&self) -> usize {
        self.server.asked.lock().unwrap().len()
    }

    /// The paths that are asked since the last look.
    fn sent(&self) -> Vec<String> {
        std::mem::take(&mut self.server.asked.lock().unwrap())
    }

    async fn failed_changes(&self) -> usize {
        self.core.outbox_summary().await.unwrap().dead_letter_count
    }

    /// The listener presses Retry, and the server takes everything.
    async fn retry(&self) -> Vec<String> {
        self.sent();
        self.server.answers.lock().unwrap().clear();
        self.core.retry_dead_letters().await.unwrap();
        self.send(&[]).await;
        assert_eq!(self.core.pending_outbox().await.unwrap(), []);
        assert_eq!(self.failed_changes().await, 0);
        self.sent()
    }

    /// As a sync leaves it when the server has the song no more.
    async fn song_is_gone(&self) {
        sqlx::raw_sql("DELETE FROM discovery_tracks; DELETE FROM tracks;")
            .execute(self.core.pool())
            .await
            .unwrap();
    }
}

fn keep() -> OutboxMutation {
    OutboxMutation::Keep {
        song_id: SONG.into(),
        discovery_track_id: Some(PICK.into()),
        target_folder_id: None,
    }
}

fn rate(rating: u8) -> OutboxMutation {
    OutboxMutation::Rate {
        song_id: SONG.into(),
        rating,
        discovery_track_id: Some(PICK.into()),
    }
}

fn drop_it() -> OutboxMutation {
    OutboxMutation::Drop {
        song_id: SONG.into(),
        discovery_track_id: Some(PICK.into()),
        confirm_delete: false,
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
    assert_eq!(device.told().await, NOTHING);

    device.restart().await;
    device.send(&[409]).await;
    assert_eq!(device.status().await, ("pending".into(), Some(EXPIRES.into())));
    assert_eq!(device.song().await, (true, false, None));

    device.restart().await;
    assert_eq!(device.told().await, ["keep, waits again"]);
    assert_eq!(device.told().await, NOTHING);

    let asked = device.asked();
    assert_eq!(device.core.outbox_summary().await.unwrap().dead_letter_count, 0);
    assert_eq!(device.core.retry_dead_letters().await.unwrap(), 0);
    device.send(&[]).await;
    assert_eq!(device.asked(), asked, "nothing is sent again");
}

/// The server keeps nothing while it cannot read the stars of the song in Navidrome.
#[tokio::test]
async fn a_keep_waits_while_navidrome_is_silent_and_goes_out_when_it_answers() {
    for code in ["navidrome_unreachable", "navidrome_circuit_open"] {
        let mut device = Device::new().await;
        device.decide(keep()).await;
        let details = json!({
            "code": code, "stage": "library_check", "message": "No", "retry": "same_source_later",
        });
        let silent = json!({
            "message": "No", "code": 409,
            "data": { "ServerError": { "message": "No", "code": 409, "details": details } },
        })
        .to_string();
        for _ in 0..20 {
            device.send_with([(409, silent.clone())]).await;
        }
        assert_eq!(device.failed_changes().await, 0, "{code}");
        assert_eq!(device.core.pending_outbox().await.unwrap().len(), 1, "{code}");
        assert_eq!(device.told().await, NOTHING);

        device.restart().await;
        assert_eq!(device.song().await, (false, false, None), "still kept here");
        device.sent();
        device.send(&[]).await;
        assert_eq!(device.sent(), ["/api/curation/keep"], "{code}");
        assert_eq!(device.core.pending_outbox().await.unwrap(), []);
    }
}

#[tokio::test]
async fn a_refused_favorite_gives_its_heart_back_and_leaves_the_stars() {
    let device = Device::new().await;
    device.decide(favorite(true)).await;
    assert!(device.song().await.1);
    device.decide(rate(4)).await;
    device.send(&[409]).await;
    assert_eq!(device.song().await, (true, false, None));
    let song = get_track(device.core.pool(), SONG).await.unwrap().unwrap();
    assert_eq!(song.user_rating, 4);
    assert_eq!(device.told().await, ["heart on"]);
}

#[tokio::test]
async fn a_refused_heart_of_an_own_song_gets_its_old_place_among_the_favorites() {
    let device = Device::new().await;
    device.own_favorite().await;
    device.decide(favorite(false)).await;
    assert_eq!(device.song().await, (false, false, None));
    device.send(&[409]).await;
    assert_eq!(device.song().await, (false, true, Some(77)));
    assert_eq!(device.told().await, ["heart off"]);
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
    assert_eq!(device.told().await, NOTHING);

    // Both refused: one message, and the song is what it was before the first.
    let device = Device::new().await;
    device.decide(keep()).await;
    device.decide(favorite(true)).await;
    device.send(&[409, 409]).await;
    assert_eq!(device.song().await, (true, false, None));
    assert_eq!(device.told().await, ["heart on"]);

    // Dropped since.
    let device = Device::new().await;
    device.decide(keep()).await;
    device.decide(drop_it()).await;
    device.send(&[409, 200]).await;
    assert_eq!(device.status().await.0, "removed");
    assert_eq!(device.told().await, NOTHING);

    // The heart was put on again before anybody knew.
    let device = Device::new().await;
    device.own_favorite().await;
    device.decide(favorite(false)).await;
    device.decide(favorite(true)).await;
    device.send(&[409]).await;
    assert_eq!(device.song().await, (false, true, Some(77)));
    assert_eq!(device.asked(), 0);
    assert_eq!(device.told().await, NOTHING);
}

#[tokio::test]
async fn stars_and_a_drop_that_are_refused_behind_a_keep_can_be_sent_again() {
    let device = Device::new().await;
    device.decide(keep()).await;
    device.decide(rate(4)).await;
    device.send(&[409, 409]).await;
    assert_eq!(device.song().await, (true, false, None));
    assert_eq!(device.failed_changes().await, 1, "the stars");
    assert_eq!(device.told().await, ["keep, waits again"]);
    assert_eq!(device.retry().await, ["/api/curation/rate"]);

    let device = Device::new().await;
    device.decide(favorite(true)).await;
    device.decide(drop_it()).await;
    device.send(&[409, 409]).await;
    assert_eq!(device.status().await.0, "removed");
    assert_eq!(device.told().await, NOTHING, "dropped since");
    assert_eq!(device.failed_changes().await, 1, "the drop");
    assert_eq!(device.retry().await, ["/api/curation/drop"]);
}

#[tokio::test]
async fn a_server_that_is_away_takes_nothing_back() {
    // Down, signed out, and the sign-in page or the "not found" of a proxy in front of it.
    for status in [502, 401, 403, 302, 404] {
        for (decision, path, heart) in [
            (keep(), "/api/curation/keep", false),
            (favorite(true), "/api/curation/star", true),
        ] {
            let device = Device::new().await;
            device.decide(decision).await;
            for _ in 0..20 {
                device.send(&[status]).await;
            }
            let (waits, starred, _) = device.song().await;
            assert_eq!((waits, starred), (false, heart), "{status}");
            assert_eq!(device.told().await, NOTHING, "{status}");
            assert_eq!(device.failed_changes().await, 0, "{status}: it goes out by itself");

            device.sent();
            device.send(&[]).await;
            assert_eq!(device.sent(), [path], "{status}");
            let (waits, starred, _) = device.song().await;
            assert_eq!((waits, starred), (false, heart), "{status}");
            assert_eq!(device.told().await, NOTHING, "{status}");
        }
    }
}

/// An answer of Soulbeet itself with what it advises. Older servers advise nothing.
fn soulbeet(status: u16, advice: Option<&str>) -> Answer {
    let details = advice.map(|retry| {
        json!({ "code": "navidrome_refused", "stage": "library_check", "message": "No", "retry": retry })
    });
    let error = json!({ "message": "No", "code": status, "details": details });
    (status, json!({ "message": "No", "code": status, "data": { "ServerError": error } }).to_string())
}

fn navidrome_error(code: i64) -> Answer {
    let error = json!({ "code": code, "message": "No" });
    let body = json!({ "subsonic-response": { "status": "failed", "error": error } });
    (200, body.to_string())
}

#[tokio::test]
async fn an_answer_that_says_nothing_about_the_song_takes_no_keep_back() {
    // The password of Navidrome changed, Soulbeet fails, or it is too old for this.
    for answer in [
        soulbeet(409, Some("needs_user")),
        soulbeet(500, None),
        soulbeet(404, Some("not_retryable")),
    ] {
        let device = Device::new().await;
        device.decide(keep()).await;
        for _ in 0..20 {
            device.send_with([answer.clone()]).await;
        }
        assert_eq!(device.song().await, (false, false, None), "{answer:?}");
        assert_eq!(device.told().await, NOTHING, "{answer:?}");
        assert_eq!(device.failed_changes().await, 1, "{answer:?}");

        assert_eq!(device.retry().await, ["/api/curation/keep"], "{answer:?}");
        assert_eq!(device.song().await, (false, false, None), "{answer:?}");
    }
}

#[tokio::test]
async fn an_answer_that_refuses_the_song_gives_it_back() {
    for (asks_soulbeet, decision, answer, told) in [
        (true, keep(), soulbeet(409, Some("not_retryable")), "keep, waits again"),
        (true, keep(), soulbeet(409, None), "keep, waits again"),
        (true, favorite(true), soulbeet(409, Some("not_retryable")), "heart on"),
        (true, favorite(true), soulbeet(409, Some("needs_user")), "heart on"),
        (true, favorite(true), soulbeet(409, None), "heart on"),
        (false, favorite(true), navidrome_error(50), "heart on"),
        (false, favorite(true), navidrome_error(70), "heart on"),
    ] {
        let device = Device::with(asks_soulbeet).await;
        device.decide(decision).await;
        device.send_with([answer.clone()]).await;
        assert_eq!(device.song().await, (true, false, None), "{answer:?}");
        assert_eq!(device.told().await, [told], "{answer:?}");
        assert_eq!(device.failed_changes().await, 0, "{answer:?}");
    }
}

#[tokio::test]
async fn a_refusal_of_a_song_that_a_sync_removed_is_told_with_its_title() {
    let gone_after = |decision: OutboxMutation, told: &'static str| async move {
        let device = Device::new().await;
        device.decide(decision).await;
        device.send(&[409]).await;
        device.song_is_gone().await;
        assert_eq!(device.told().await, [told]);
        assert_eq!(device.told().await, NOTHING);
    };
    gone_after(keep(), "keep").await;
    gone_after(favorite(true), "heart on").await;

    // Removed while the decision still waited.
    let device = Device::new().await;
    device.decide(keep()).await;
    device.song_is_gone().await;
    device.send(&[409]).await;
    assert_eq!(device.told().await, ["keep"]);

    // Only stars came since. They say nothing about the Keep.
    let device = Device::new().await;
    device.decide(keep()).await;
    device.send(&[409]).await;
    device.decide(rate(2)).await;
    device.song_is_gone().await;
    assert_eq!(device.told().await, ["keep"]);
}

#[tokio::test]
async fn a_song_that_is_refused_twice_is_told_once() {
    let device = Device::new().await;
    for _ in 0..2 {
        device.decide(keep()).await;
        device.send(&[409]).await;
    }
    assert_eq!(device.song().await, (true, false, None));
    assert_eq!(device.told().await, ["keep, waits again"]);

    let device = Device::new().await;
    device.decide(favorite(true)).await;
    device.decide(keep()).await;
    device.send(&[409, 409]).await;
    assert_eq!(device.song().await, (true, false, None));
    assert_eq!(device.told().await, ["heart on"]);
}

#[tokio::test]
async fn a_song_that_is_dropped_before_the_app_asks_is_not_told() {
    let device = Device::new().await;
    device.decide(favorite(true)).await;
    device.send(&[409]).await;
    device.decide(drop_it()).await;
    device.send(&[200]).await;
    assert_eq!(device.told().await, NOTHING);

    // Dropped while the Keep was a failed change, which is then sent again.
    let device = Device::new().await;
    device.decide(keep()).await;
    device.send_with([soulbeet(409, Some("needs_user"))]).await;
    assert_eq!(device.failed_changes().await, 1);
    device.decide(drop_it()).await;
    device.send(&[200]).await;
    device.core.retry_dead_letters().await.unwrap();
    device.send(&[409]).await;
    assert_eq!(device.status().await.0, "removed");
    assert_eq!(device.told().await, NOTHING);
}

#[tokio::test]
async fn a_song_that_is_kept_again_before_the_app_asks_is_not_told() {
    let device = Device::new().await;
    device.decide(keep()).await;
    device.send(&[409]).await;
    device.decide(keep()).await;
    assert_eq!(device.told().await, NOTHING);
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
    assert_eq!(device.told().await, NOTHING);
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
