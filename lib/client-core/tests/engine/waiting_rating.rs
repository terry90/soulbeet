//! A rating that waited is sent only while the song still has the rating the listener saw.

use super::*;
use client_core::{RatingRefusal, RefusedRating};

#[derive(Clone, Copy, PartialEq)]
enum Soulbeet {
    Compares,
    /// It does not know what a rating replaces.
    Old,
    /// Only Navidrome is there.
    Absent,
}

struct House {
    rating: Mutex<u64>,
    /// What was written, in order.
    written: Mutex<Vec<u64>>,
    soulbeet: Soulbeet,
    /// Songs with one star are deleted. None: the server does not say.
    deletes: Mutex<Option<bool>>,
    /// It takes the next rating, but the answer gets lost.
    loses_answer: AtomicBool,
    /// It takes no rating at all.
    is_closed: AtomicBool,
    /// The song cannot be asked for its rating.
    is_silent: AtomicBool,
    file_is_gone: AtomicBool,
}

impl House {
    async fn write(&self, rating: u64) {
        self.written.lock().await.push(rating);
        *self.rating.lock().await = rating;
        if rating == 1 && *self.deletes.lock().await == Some(true) {
            self.file_is_gone.store(true, Ordering::SeqCst);
        }
    }

    /// Another device, or Navidrome itself.
    async fn elsewhere(&self, rating: u64) {
        *self.rating.lock().await = rating;
    }

    async fn written(&self) -> Vec<u64> {
        std::mem::take(&mut *self.written.lock().await)
    }
}

async fn rate(State(house): State<Arc<House>>, Json(body): Json<Value>) -> impl IntoResponse {
    if house.is_closed.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let rating = body["req"]["rating"].as_u64().unwrap();
    let has = *house.rating.lock().await;
    if let Some(replaces) = body["req"]["replaces"].as_array().filter(|_| house.soulbeet == Soulbeet::Compares) {
        if has != rating && !replaces.contains(&has.into()) {
            let kept = json!({"song_id": "moth", "action": "newer_rating_kept", "rating": has});
            return Json(kept).into_response();
        }
    }
    house.write(rating).await;
    if house.loses_answer.swap(false, Ordering::SeqCst) {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    Json(json!({"song_id": "moth", "action": "rated", "rating": rating})).into_response()
}

/// Takes one star away, as the server does with everything that is kept.
async fn keep(State(house): State<Arc<House>>, Json(body): Json<Value>) -> impl IntoResponse {
    let said: Vec<_> = body["req"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(said, ["discovery_track_id", "song_id", "target_folder_id"], "nothing about the rating");
    if *house.rating.lock().await == 1 {
        house.write(0).await;
    }
    Json(json!({"song_id": "moth", "action": "kept"})).into_response()
}

fn subsonic(body: Value) -> Json<Value> {
    let mut answer = json!({"status": "ok", "version": "1.16.1"});
    answer.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
    Json(json!({ "subsonic-response": answer }))
}

async fn song(State(house): State<Arc<House>>) -> impl IntoResponse {
    if house.is_silent.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let rating = *house.rating.lock().await;
    subsonic(json!({"song": {"id": "moth", "title": "Moth", "userRating": rating}})).into_response()
}

async fn set_rating(
    State(house): State<Arc<House>>,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    if house.is_closed.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    house.write(query["rating"].parse().unwrap()).await;
    subsonic(json!({})).into_response()
}

async fn bootstrap(State(house): State<Arc<House>>) -> impl IntoResponse {
    let mut answer = json!({"user_id": "u1", "username": "alice", "is_admin": false, "navidrome": null});
    if let Some(on) = *house.deletes.lock().await {
        answer["auto_delete_enabled"] = on.into();
    }
    Json(answer)
}

struct Phone {
    core: SoulbeetCore,
    config: ClientConfig,
    house: Arc<House>,
    _dir: TempDir,
}

impl Phone {
    /// The phone has seen the song with `rating` and has no connection now.
    async fn that_saw(rating: u64, soulbeet: Soulbeet) -> Self {
        let house = Arc::new(House {
            rating: Mutex::new(rating),
            written: Mutex::default(),
            soulbeet,
            deletes: Mutex::new(Some(true)),
            loses_answer: AtomicBool::new(false),
            is_closed: AtomicBool::new(false),
            is_silent: AtomicBool::new(false),
            file_is_gone: AtomicBool::new(false),
        });
        let app = Router::new()
            .route("/api/curation/rate", post(rate))
            .route("/api/curation/keep", post(keep))
            .route("/api/client/bootstrap", get(bootstrap))
            .route("/rest/getSong", get(song))
            .route("/rest/setRating", get(set_rating))
            .with_state(house.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = TempDir::new().unwrap();
        let mut config = test_config(&dir, Some(base), 10_000_000);
        if soulbeet == Soulbeet::Absent {
            config.soulbeet_base_url = None;
            config.soulbeet_auth = None;
        }
        let core = SoulbeetCore::init(config.clone()).await.unwrap();
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_name, user_rating, updated_at)
             VALUES ('moth', 'Moth', 'Artist', 'Album', ?, 1)",
        )
        .bind(rating as i64)
        .execute(core.pool())
        .await
        .unwrap();
        core.set_offline_only(true);
        Self {
            core,
            config,
            house,
            _dir: dir,
        }
    }

    async fn give(&self, rating: u8) {
        self.core
            .enqueue_mutation(OutboxMutation::Rate {
                song_id: "moth".into(),
                rating,
                discovery_track_id: None,
            })
            .await
            .unwrap();
    }

    /// The version before this one stored nothing beside the rating.
    async fn give_as_before(&self, rating: u8) {
        self.give(rating).await;
        sqlx::query("UPDATE mutation_outbox SET payload_json = json_remove(payload_json, '$.replaces')")
            .execute(self.core.pool())
            .await
            .unwrap();
    }

    /// Also while the computer sleeps: the clock goes on.
    async fn time_passes(&self, secs: i64) {
        sqlx::query("UPDATE mutation_outbox SET created_at = created_at - ?")
            .bind(secs)
            .execute(self.core.pool())
            .await
            .unwrap();
    }

    async fn comes_back(&self) {
        self.core.set_offline_only(false);
        sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0")
            .execute(self.core.pool())
            .await
            .unwrap();
        self.core.drain_outbox().await.unwrap();
    }

    async fn starts_again(&mut self) {
        self.core.pool().close().await;
        self.core = SoulbeetCore::init(self.config.clone()).await.unwrap();
    }

    async fn waiting(&self) -> usize {
        self.core.pending_outbox().await.unwrap().len()
    }

    async fn shows(&self) -> i64 {
        get_track(self.core.pool(), "moth").await.unwrap().unwrap().user_rating
    }

    fn has_file(&self) -> bool {
        !self.house.file_is_gone.load(Ordering::SeqCst)
    }

    /// Nothing waits, nothing counts as failed, and there is nothing to tell.
    async fn is_quiet(&self) -> bool {
        let summary = self.core.outbox_summary().await.unwrap();
        (summary.pending_count, summary.dead_letter_count) == (0, 0)
            && self.core.take_refused_ratings().await.unwrap().is_empty()
    }
}

fn not_sent(rating: u8, has: u8, reason: RatingRefusal) -> Vec<RefusedRating> {
    vec![RefusedRating {
        song_id: "moth".into(),
        title: "Moth".into(),
        rating,
        has,
        reason,
    }]
}

const EVERY_HOUSE: [Soulbeet; 3] = [Soulbeet::Compares, Soulbeet::Old, Soulbeet::Absent];

#[tokio::test]
async fn one_star_given_offline_never_replaces_five_from_another_device() {
    for soulbeet in EVERY_HOUSE {
        let mut phone = Phone::that_saw(0, soulbeet).await;
        phone.give(1).await;
        phone.house.elsewhere(5).await;
        phone.comes_back().await;
        assert!(phone.house.written().await.is_empty());
        assert_eq!(*phone.house.rating.lock().await, 5);
        assert!(phone.has_file());
        assert_eq!(phone.shows().await, 5);
        assert_eq!(phone.waiting().await, 0);
        assert_eq!(phone.core.outbox_summary().await.unwrap().dead_letter_count, 0);

        // Told once, also when the app was closed before.
        phone.starts_again().await;
        assert_eq!(phone.core.retry_dead_letters().await.unwrap(), 0);
        assert!(phone.core.take_refused_decisions().await.unwrap().is_empty());
        let told = phone.core.take_refused_ratings().await.unwrap();
        assert_eq!(told, not_sent(1, 5, RatingRefusal::Newer));
        phone.starts_again().await;
        phone.comes_back().await;
        assert!(phone.is_quiet().await);
        assert!(phone.house.written().await.is_empty());
    }
}

#[tokio::test]
async fn without_a_change_elsewhere_the_star_arrives_and_does_what_the_setting_says() {
    for soulbeet in EVERY_HOUSE {
        for deletes in [true, false] {
            let phone = Phone::that_saw(4, soulbeet).await;
            *phone.house.deletes.lock().await = Some(deletes);
            phone.give(1).await;
            phone.comes_back().await;
            assert_eq!(phone.house.written().await, [1]);
            assert_eq!(phone.has_file(), !deletes);
            assert!(phone.is_quiet().await);
        }
    }
}

#[tokio::test]
async fn ratings_that_replace_each_other_offline_are_no_change_from_elsewhere() {
    for soulbeet in EVERY_HOUSE {
        let phone = Phone::that_saw(5, soulbeet).await;
        for rating in [3, 1] {
            phone.give(rating).await;
        }
        phone.comes_back().await;
        assert_eq!(phone.house.written().await, [1]);
        assert!(phone.is_quiet().await);

        // Three was never sent, so a three comes from somebody else.
        let phone = Phone::that_saw(5, soulbeet).await;
        for rating in [3, 1] {
            phone.give(rating).await;
        }
        phone.house.elsewhere(3).await;
        phone.comes_back().await;
        assert!(phone.house.written().await.is_empty());
        let told = phone.core.take_refused_ratings().await.unwrap();
        assert_eq!(told, not_sent(1, 3, RatingRefusal::Newer));
    }
}

#[tokio::test]
async fn a_lost_answer_is_no_refusal() {
    for soulbeet in [Soulbeet::Compares, Soulbeet::Old] {
        let phone = Phone::that_saw(4, soulbeet).await;
        phone.house.loses_answer.store(true, Ordering::SeqCst);
        phone.give(2).await;
        phone.comes_back().await;
        assert_eq!((phone.waiting().await, *phone.house.rating.lock().await), (1, 2));
        phone.comes_back().await;
        assert!(phone.is_quiet().await);

        // The next rating replaces the one that arrived or the one before it.
        for arrived in [2, 4] {
            let phone = Phone::that_saw(4, soulbeet).await;
            phone.house.loses_answer.store(true, Ordering::SeqCst);
            phone.give(2).await;
            phone.comes_back().await;
            phone.house.elsewhere(arrived).await;
            phone.core.set_offline_only(true);
            phone.give(3).await;
            phone.time_passes(16).await;
            phone.comes_back().await;
            assert_eq!(phone.house.written().await, [2, 3]);
            assert!(phone.is_quiet().await);
        }
    }
}

#[tokio::test]
async fn one_star_waits_while_nobody_says_what_the_song_has() {
    for soulbeet in EVERY_HOUSE {
        let phone = Phone::that_saw(0, soulbeet).await;
        phone.give(1).await;
        phone.house.elsewhere(5).await;
        phone.house.is_silent.store(true, Ordering::SeqCst);
        for _ in 0..25 {
            phone.comes_back().await;
        }
        assert_eq!((phone.waiting().await, phone.house.written().await), (1, vec![]));
        phone.house.is_silent.store(false, Ordering::SeqCst);
        phone.comes_back().await;
        let told = phone.core.take_refused_ratings().await.unwrap();
        assert_eq!(told, not_sent(1, 5, RatingRefusal::Newer));

        // No other rating can cost a file.
        phone.house.is_silent.store(true, Ordering::SeqCst);
        phone.give(3).await;
        phone.comes_back().await;
        assert_eq!(phone.house.written().await, [3]);
    }
}

#[tokio::test]
async fn one_star_stored_by_the_version_before_is_sent_only_while_it_deletes_nothing() {
    for soulbeet in EVERY_HOUSE {
        for deletes in [Some(true), Some(false), None] {
            let mut phone = Phone::that_saw(0, soulbeet).await;
            *phone.house.deletes.lock().await = deletes;
            phone.give_as_before(1).await;
            phone.starts_again().await;
            phone.comes_back().await;
            if soulbeet != Soulbeet::Absent && deletes == Some(false) {
                assert_eq!(phone.house.written().await, [1]);
            } else {
                assert!(phone.house.written().await.is_empty());
                assert_eq!(phone.shows().await, 0);
                let told = phone.core.take_refused_ratings().await.unwrap();
                assert_eq!(told, not_sent(1, 0, RatingRefusal::Unsure));
            }
            assert!(phone.is_quiet().await);
        }
        // Any other rating goes as it did.
        let phone = Phone::that_saw(0, soulbeet).await;
        phone.give_as_before(3).await;
        phone.house.elsewhere(5).await;
        phone.comes_back().await;
        assert_eq!(phone.house.written().await, [3]);
        assert!(phone.is_quiet().await);
    }
}

#[tokio::test]
async fn one_star_after_a_rating_of_the_version_before_is_not_trusted_either() {
    let phone = Phone::that_saw(0, Soulbeet::Compares).await;
    phone.give_as_before(4).await;
    phone.give(1).await;
    phone.house.elsewhere(5).await;
    phone.comes_back().await;
    assert!(phone.house.written().await.is_empty());
    let told = phone.core.take_refused_ratings().await.unwrap();
    assert_eq!(told, not_sent(1, 5, RatingRefusal::Unsure));
}

#[tokio::test]
async fn a_star_that_came_too_late_is_no_news_once_the_song_is_rated_again() {
    let phone = Phone::that_saw(0, Soulbeet::Compares).await;
    phone.give(1).await;
    phone.house.elsewhere(5).await;
    phone.comes_back().await;
    // A heart says nothing about the stars.
    for starred in [true, false] {
        super::hearts::press(&phone.core, "moth", starred).await;
    }
    phone.give(2).await;
    phone.comes_back().await;
    assert_eq!(phone.house.written().await, [2]);
    assert!(phone.is_quiet().await);
}

#[tokio::test]
async fn the_heart_of_a_song_does_not_hide_that_its_star_was_not_sent() {
    let phone = Phone::that_saw(0, Soulbeet::Compares).await;
    phone.give(1).await;
    phone.house.elsewhere(5).await;
    phone.comes_back().await;
    super::hearts::press(&phone.core, "moth", true).await;
    assert_eq!(phone.core.take_refused_ratings().await.unwrap().len(), 1);
}

#[tokio::test]
async fn stars_after_a_keep_replace_the_one_star_that_the_keep_took_away() {
    let phone = Phone::that_saw(1, Soulbeet::Compares).await;
    sqlx::query(
        "INSERT INTO discovery_tracks (id, song_id, artist, title, status, exclude_from_core_taste, updated_at)
         VALUES ('pick', 'moth', 'A', 'Moth', 'promoted', 0, 0)",
    )
    .execute(phone.core.pool())
    .await
    .unwrap();
    phone.give(4).await;
    phone.time_passes(16).await;
    phone.house.elsewhere(0).await;
    phone.comes_back().await;
    assert_eq!(phone.house.written().await, [4]);
    assert!(phone.is_quiet().await);
}

#[tokio::test]
async fn a_song_with_one_star_ends_without_it_after_a_keep_that_waited() {
    // It had the star already, or got it on another device while the Keep waited.
    for saw in [1, 4] {
        // A preview of this version stored whether the listener saw the star.
        for note in [None, Some(false)] {
            let phone = Phone::that_saw(saw, Soulbeet::Compares).await;
            let keep = OutboxMutation::Keep {
                song_id: "moth".into(),
                discovery_track_id: Some("pick".into()),
                target_folder_id: None,
            };
            phone.core.enqueue_mutation(keep).await.unwrap();
            if let Some(note) = note {
                sqlx::query("UPDATE mutation_outbox SET payload_json = json_set(payload_json, '$.one_star', json(?))")
                    .bind(note.to_string())
                    .execute(phone.core.pool())
                    .await
                    .unwrap();
            }
            phone.time_passes(16).await;
            phone.house.elsewhere(1).await;
            phone.comes_back().await;
            assert_eq!(phone.house.written().await, [0], "{saw} {note:?}");
            assert!(phone.has_file() && phone.is_quiet().await);
        }
    }
}

#[tokio::test]
async fn a_star_that_waited_for_undo_counts_from_what_the_listener_saw() {
    for soulbeet in EVERY_HOUSE {
        // The computer slept meanwhile, and the library was read again before the star was stored.
        let phone = Phone::that_saw(5, soulbeet).await;
        let star = OutboxMutation::Rate {
            song_id: "moth".into(),
            rating: 1,
            discovery_track_id: None,
        };
        phone.core.enqueue_rating(star.clone(), 0).await.unwrap();
        phone.comes_back().await;
        assert!(phone.house.written().await.is_empty());
        let told = phone.core.take_refused_ratings().await.unwrap();
        assert_eq!(told, not_sent(1, 5, RatingRefusal::Newer));

        phone.core.enqueue_rating(star, 5).await.unwrap();
        phone.comes_back().await;
        assert_eq!(phone.house.written().await, [1]);
        assert!(phone.is_quiet().await);
    }
}

#[tokio::test]
async fn what_the_listener_just_chose_wins_over_an_outdated_display() {
    for soulbeet in EVERY_HOUSE {
        for rating in [0, 2, 4, 5] {
            let phone = Phone::that_saw(1, soulbeet).await;
            phone.house.elsewhere(3).await;
            phone.core.set_offline_only(false);
            phone.give(rating).await;
            phone.core.drain_outbox().await.unwrap();
            assert_eq!(phone.house.written().await, [u64::from(rating)]);
            assert!(phone.is_quiet().await);
        }

        // A file can go for one star, so that is always compared.
        let phone = Phone::that_saw(0, soulbeet).await;
        phone.house.elsewhere(3).await;
        phone.core.set_offline_only(false);
        phone.give(1).await;
        phone.core.drain_outbox().await.unwrap();
        assert!(phone.house.written().await.is_empty());
        let told = phone.core.take_refused_ratings().await.unwrap();
        assert_eq!(told, not_sent(1, 3, RatingRefusal::Newer));
    }
}

#[tokio::test]
async fn four_stars_that_waited_leave_a_newer_rating() {
    for soulbeet in EVERY_HOUSE {
        for why in ["time", "restart", "failed try", "clock set back"] {
            let mut phone = Phone::that_saw(0, soulbeet).await;
            phone.give(4).await;
            phone.house.elsewhere(3).await;
            match why {
                "time" => phone.time_passes(16).await,
                "restart" => phone.starts_again().await,
                "clock set back" => phone.time_passes(-60).await,
                _ => {
                    phone.house.is_closed.store(true, Ordering::SeqCst);
                    phone.comes_back().await;
                    assert_eq!(phone.waiting().await, 1);
                    phone.house.is_closed.store(false, Ordering::SeqCst);
                }
            }
            phone.comes_back().await;
            assert!(phone.house.written().await.is_empty(), "{why}");
            let told = phone.core.take_refused_ratings().await.unwrap();
            assert_eq!(told, not_sent(4, 3, RatingRefusal::Newer), "{why}");
        }
    }
}
