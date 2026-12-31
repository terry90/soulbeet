use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use catalog_builder::fixture::build_snapshot;
use serde_json::Value;

use super::*;
use crate::http::MbTurns;
use crate::test_http::{serve_fn, serve_with_headers, Reply, Seen, WebHost};

const RECORDING: &str = "d0000000-0000-4000-8000-000000000009";
const LIVE: &str = "d0000000-0000-4000-8000-000000000010";
const NEVERMIND: &str = "c0000000-0000-4000-8000-000000000002";

const QUICK: Patience = Patience {
    refused: Duration::from_secs(20),
    given_up: Duration::ZERO,
    pause: Duration::from_millis(1),
};
/// Gives up after the first refusal.
const SHORT: Patience = Patience {
    refused: Duration::ZERO,
    ..QUICK
};

struct Held {
    catalog: LocalCatalog,
    _folder: tempfile::TempDir,
}

impl AsRef<LocalCatalog> for Held {
    fn as_ref(&self) -> &LocalCatalog {
        &self.catalog
    }
}

async fn small_catalog() -> Arc<Held> {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("catalog.db");
    build_snapshot(&file).unwrap();
    Arc::new(Held {
        catalog: LocalCatalog::open(&file).await.unwrap(),
        _folder: folder,
    })
}

fn always(catalog: Option<Arc<Held>>) -> CatalogNow {
    Box::new(move || {
        let catalog = catalog.clone()?;
        Some(catalog)
    })
}

fn lookups(musicbrainz: &str, patience: Patience, catalog: CatalogNow) -> Lookups {
    let turns = Arc::new(MbTurns::every(Duration::from_millis(1)));
    lookups_over(musicbrainz, turns, patience, catalog)
}

fn lookups_over(
    musicbrainz: &str,
    turns: Arc<MbTurns>,
    patience: Patience,
    catalog: CatalogNow,
) -> Lookups {
    let host = musicbrainz.strip_prefix("http://");
    let patient = Patient::new(reqwest::Client::builder(), host, turns, patience);
    Lookups::new(patient, catalog, Duration::from_secs(30))
}

fn without_catalog(musicbrainz: &str, patience: Patience) -> Arc<Lookups> {
    Arc::new(lookups(musicbrainz, patience, always(None)))
}

fn reply(status: u16, body: &str) -> Reply {
    Reply {
        status,
        body: body.into(),
    }
}

/// A MusicBrainz that refuses all or what `is_refused` says.
fn stand_in(
    is_refused: impl Fn(&Seen) -> bool + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Seen>>>) {
    serve_fn(move |seen| {
        if is_refused(seen) {
            reply(503, r#"{"error":"busy"}"#)
        } else {
            reply(200, r#"{"title":"from MusicBrainz"}"#)
        }
    })
}

fn search(entity: &str, terms: &str) -> String {
    let mut query = form_urlencoded::Serializer::new(String::new());
    query.append_pair("query", terms).append_pair("limit", "20");
    format!("/ws/2/{entity}?{}&fmt=json", query.finish())
}

fn read(answer: &Answer) -> Value {
    serde_json::from_slice(&answer.body).unwrap()
}

fn ids(answer: &Answer, of: &str) -> Vec<String> {
    let found = read(answer);
    let rows = found[of].as_array().unwrap().iter();
    rows.map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_refused_question_is_asked_until_it_is_answered() {
    let tries = AtomicUsize::new(0);
    let (url, seen) = stand_in(move |_| tries.fetch_add(1, Ordering::SeqCst) < 12);
    let lookups = without_catalog(&url, QUICK);
    let target = format!("/ws/2/recording/{RECORDING}?inc=artists%2Bisrcs&fmt=json");
    let answer = lookups.answer(&target).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(read(&answer)["title"], "from MusicBrainz");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 13);
    assert_eq!(seen[12].target, target, "passed on as it was asked");
    let agent = seen[0].user_agent.as_deref().unwrap();
    assert!(agent.starts_with("Soulbeet/"), "{agent}");
}

#[tokio::test]
async fn nobody_asks_before_the_pause_that_musicbrainz_wants_is_over() {
    let pause = vec![("Retry-After", "1".to_string())];
    let (url, seen) = serve_with_headers(vec![
        (reply(503, "{}"), pause),
        (reply(200, "{}"), vec![]),
        (reply(200, "{}"), vec![]),
    ]);
    let lookups = without_catalog(&url, QUICK);
    let first = lookups.answer("/ws/2/artist/a");
    let other = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        lookups.answer("/ws/2/artist/b").await
    };
    tokio::join!(first, other);
    let seen = seen.lock().unwrap();
    for later in &seen[1..] {
        let waited = later.at - seen[0].at;
        assert!(waited >= Duration::from_millis(950), "{waited:?}");
    }
}

#[tokio::test]
async fn musicbrainz_itself_is_asked_again_at_another_place_of_its_cycle() {
    let tries = AtomicUsize::new(0);
    let web = WebHost::serve("musicbrainz.org", move |_| {
        match tries.fetch_add(1, Ordering::SeqCst) {
            0 => reply(503, "{}"),
            _ => reply(200, "{}"),
        }
    });
    let turns = Arc::new(MbTurns::every(Duration::from_millis(1)));
    let patient = Patient::new(web.client(), None, turns, QUICK);
    let answer = patient.ask("/ws/2/artist/a").await.unwrap();
    assert_eq!(answer.status, StatusCode::OK);
    let seen = web.seen.lock().unwrap();
    let waited = seen[1].at - seen[0].at;
    assert!(waited >= Duration::from_millis(1400), "{waited:?}");
}

#[tokio::test]
async fn questions_of_imports_keep_the_pace_and_let_the_server_go_first() {
    const INTERVAL: Duration = Duration::from_millis(50);
    let (url, seen) = stand_in(|_| false);
    let turns = Arc::new(MbTurns::every(INTERVAL));
    let lookups = Arc::new(lookups_over(&url, turns.clone(), QUICK, always(None)));
    let asking = turns.ask();
    let mut import = std::pin::pin!(lookups.answer("/ws/2/artist/a"));
    assert!(timeout(INTERVAL * 4, &mut import).await.is_err());
    assert!(seen.lock().unwrap().is_empty());
    drop(asking);
    assert_eq!(import.await.status, StatusCode::OK);

    let started = Instant::now();
    let targets = ["b", "c", "d", "e"].map(|id| format!("/ws/2/artist/{id}"));
    futures::future::join_all(targets.iter().map(|target| lookups.answer(target))).await;
    assert!(started.elapsed() >= INTERVAL * 3);
    assert_eq!(seen.lock().unwrap().len(), 5);
}

#[tokio::test]
async fn a_question_given_up_is_a_503_and_the_next_ones_take_little_time() {
    let (url, seen) = stand_in(|_| true);
    let patience = Patience {
        refused: Duration::from_millis(300),
        ..QUICK
    };
    let lookups = without_catalog(&url, patience);
    let answer = lookups.answer("/ws/2/release/a").await;
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(read(&answer)["error"].as_str().unwrap().contains("503"));
    let tries = seen.lock().unwrap().len();
    assert!(tries > 3, "{tries}");
    lookups.answer("/ws/2/release/b").await;
    assert_eq!(seen.lock().unwrap().len(), tries + 1);
}

#[tokio::test]
async fn an_answer_that_is_no_json_is_none() {
    let tries = AtomicUsize::new(0);
    let (url, _) = serve_fn(move |_| match tries.fetch_add(1, Ordering::SeqCst) {
        0 => reply(200, "<html>Sign in to the network</html>"),
        _ => reply(200, " {}"),
    });
    let answer = without_catalog(&url, QUICK).answer("/ws/2/release/a").await;
    assert_eq!(answer.body, " {}");
}

#[tokio::test]
async fn equal_questions_are_one_request_and_a_good_answer_is_kept() {
    let (url, seen) = serve_fn(|seen| {
        std::thread::sleep(Duration::from_millis(100));
        match seen.target.as_str() {
            "/ws/2/artist/gone" => reply(404, r#"{"error":"Not Found"}"#),
            "/ws/2/artist/bad" => reply(400, "{}"),
            _ => reply(200, "{}"),
        }
    });
    let lookups = without_catalog(&url, QUICK);
    let ask = |target| lookups.answer(target);
    let at_once = (0..5).map(|_| ask("/ws/2/artist/a"));
    for answer in futures::future::join_all(at_once).await {
        assert_eq!(answer.status, StatusCode::OK);
    }
    ask("/ws/2/artist/a").await;
    assert_eq!(seen.lock().unwrap().len(), 1);
    for _ in 0..2 {
        assert_eq!(ask("/ws/2/artist/gone").await.status, StatusCode::NOT_FOUND);
    }
    assert_eq!(seen.lock().unwrap().len(), 2);
    for _ in 0..2 {
        assert_eq!(
            ask("/ws/2/artist/bad").await.status,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(seen.lock().unwrap().len(), 4);
    assert!(lookups.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_import_hears_that_it_takes_longer_and_gets_the_answer_later() {
    let tries = AtomicUsize::new(0);
    let (url, seen) = stand_in(move |_| tries.fetch_add(1, Ordering::SeqCst) < 1);
    let patience = Patience {
        pause: Duration::from_millis(400),
        ..QUICK
    };
    let mut lookups = lookups(&url, patience, always(None));
    lookups.hold = Duration::from_millis(100);
    let lookups = Arc::new(lookups);
    assert_eq!(lookups.answer("/ws/2/artist/a").await.status, STILL_ASKING);
    let started = Instant::now();
    while lookups.answer("/ws/2/artist/a").await.status == STILL_ASKING {
        assert!(started.elapsed() < Duration::from_secs(10));
    }
    assert_eq!(
        lookups.answer("/ws/2/artist/a").await.status,
        StatusCode::OK
    );
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[test]
fn old_and_many_answers_make_room() {
    let of = |bytes: usize| Answer {
        status: StatusCode::OK,
        body: vec![b' '; bytes].into(),
    };
    let mut kept = Kept::default();
    kept.put("too large", of(KEEP_BYTES_EACH + 1));
    assert!(kept.get("too large").is_none());
    for nth in 0..10 {
        kept.put(&nth.to_string(), of(KEEP_BYTES_EACH));
    }
    assert_eq!(kept.bytes, KEEP_BYTES);
    assert!(kept.get("1").is_none());
    assert!(kept.get("2").is_some() && kept.get("9").is_some());
    let Some(old) = Instant::now().checked_sub(KEEP) else {
        return;
    };
    kept.ages[0].0 = old.into();
    assert!(kept.get("2").is_none());
    assert_eq!(kept.bytes, KEEP_BYTES - KEEP_BYTES_EACH);
}

#[tokio::test]
async fn only_questions_to_musicbrainz_are_passed_on() {
    let (url, seen) = stand_in(|_| false);
    let address = serve(lookups(&url, QUICK, always(None))).unwrap();
    assert!(address.ip().is_loopback());
    let http = reqwest::Client::new();
    let long = format!("/ws/2/recording?query={}", "a".repeat(LONGEST_TARGET));
    for path in [
        "/",
        "/ws/1/artist",
        "/ws/2/",
        "/ws/2/artist//x",
        "/ws/2/%2e%2e/admin",
        "/ws/2/artist/a@evil.example",
        "http://evil.example/",
        &long,
    ] {
        let url = if path.starts_with("http") {
            format!("http://{address}/ws/2/{path}")
        } else {
            format!("http://{address}{path}")
        };
        let answer = http.get(url).send().await.unwrap();
        assert_eq!(answer.status(), 404, "{path}");
    }
    let posted = http.post(format!("http://{address}/ws/2/artist/a"));
    assert_eq!(posted.send().await.unwrap().status(), 405);
    assert!(seen.lock().unwrap().is_empty());
    let asked = http.get(format!("http://{address}/ws/2/artist/a?fmt=json"));
    assert_eq!(asked.send().await.unwrap().status(), 200);
    assert_eq!(seen.lock().unwrap()[0].target, "/ws/2/artist/a?fmt=json");
}

#[tokio::test]
async fn another_host_is_never_asked() {
    let (other, asked) = stand_in(|_| false);
    let elsewhere = other.replace("127.0.0.1", "localhost");
    let moved = vec![("Location", format!("{elsewhere}/ws/2/artist/a"))];
    let (url, _) = serve_with_headers(vec![(reply(302, "{}"), moved)]);
    let answer = without_catalog(&url, QUICK).answer("/ws/2/artist/a").await;
    assert_eq!(answer.status, StatusCode::FOUND);
    assert!(asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_song_the_catalog_holds_is_found_without_musicbrainz() {
    let (url, seen) = stand_in(|_| false);
    let lookups = Arc::new(lookups(&url, QUICK, always(Some(small_catalog().await))));
    let song = |more| {
        let terms = format!("artist:(nirvana) recording:(come as you are){more}");
        search("recording", &terms)
    };
    let found = lookups.answer(&song("")).await;
    // The plain version first, then the one from the concert.
    assert_eq!(ids(&found, "recordings"), [RECORDING, LIVE]);
    let first = &read(&found)["recordings"][0];
    assert_eq!(first["length"], 218_000);
    assert_eq!(first["artist-credit"][0]["name"], "Nirvana");
    assert_eq!(first["soulbeet"], "catalog");
    assert!(seen.lock().unwrap().is_empty());

    // Whoever looks for other names or found nothing that fits asks MusicBrainz.
    lookups.answer(&song(" alias:(come as you are)")).await;
    lookups.answer(&format!("{}&catalog=no", song(""))).await;
    let asked: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.target.clone())
        .collect();
    assert_eq!(asked, [song(" alias:(come as you are)"), song("")]);
}

#[tokio::test]
async fn a_song_the_catalog_does_not_hold_is_asked_for_at_once() {
    let (url, seen) = stand_in(|_| false);
    let lookups = Arc::new(lookups(&url, QUICK, always(Some(small_catalog().await))));
    for (nth, terms) in [
        r"artist:(nirvana) recording:(come as you are \(live\))",
        "artist:(killing joke) recording:(come as you are)",
        "recording:(come as you are)",
        "come as you are",
    ]
    .into_iter()
    .enumerate()
    {
        let answer = lookups.answer(&search("recording", terms)).await;
        assert_eq!(read(&answer)["title"], "from MusicBrainz", "{terms}");
        assert_eq!(seen.lock().unwrap().len(), nth + 1);
    }
}

#[tokio::test]
async fn an_album_is_found_in_all_its_editions() {
    let (url, seen) = stand_in(|_| false);
    let lookups = Arc::new(lookups(&url, QUICK, always(Some(small_catalog().await))));
    let terms = "release:(nevermind) artist:(nirvana) date:(1991) format:(cd)";
    let found = lookups.answer(&search("release", terms)).await;
    let editions = read(&found);
    let nevermind = editions["releases"].as_array().unwrap().iter();
    let nevermind = nevermind.clone().find(|e| e["id"] == NEVERMIND).unwrap();
    assert_eq!(nevermind["title"], "Nevermind");
    assert_eq!(nevermind["artist-credit"][0]["name"], "Nirvana");
    assert!(nevermind["track-count"].as_u64().unwrap() > 0);
    assert!(ids(&found, "releases").len() > 1);

    let various = "release:(saturday night fever) arid:(89ad4ac3-39f7-470e-963a-56509c546377)";
    let found = lookups.answer(&search("release", various)).await;
    assert_eq!(read(&found)["releases"][0]["title"], "Saturday Night Fever");
    assert!(seen.lock().unwrap().is_empty());
    let other = "release:(nevermind) artist:(dennis brown)";
    let answer = lookups.answer(&search("release", other)).await;
    assert_eq!(read(&answer)["title"], "from MusicBrainz");
}

#[tokio::test]
async fn what_musicbrainz_refuses_to_the_end_is_told_from_the_catalog() {
    let (url, _) = stand_in(|_| true);
    let lookups = Arc::new(lookups(&url, SHORT, always(Some(small_catalog().await))));
    let recording = format!("/ws/2/recording/{RECORDING}?fmt=json");
    let answer = lookups.answer(&recording).await;
    // Without a release the catalog does not find it.
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE);

    let terms = "artist:(nirvana) recording:(come as you are)";
    lookups.answer(&search("recording", terms)).await;
    let song = read(&lookups.answer(&recording).await);
    assert_eq!(song["id"], RECORDING);
    assert_eq!(song["title"], "Come as You Are");
    assert_eq!(song["length"], 218_920);
    assert_eq!(song["artist-credit"][0]["artist"]["name"], "Nirvana");
    assert_eq!(song["releases"][0]["title"], "Nevermind");
    assert_eq!(
        song["releases"][0]["release-group"]["primary-type"],
        "Album"
    );

    let unknown = "/ws/2/release/c0000000-0000-4000-8000-000000000099";
    let answer = lookups.answer(unknown).await;
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE);
}

/// `tests/import/test_mbtwopass.py` reads the same file with beets.
#[tokio::test]
async fn a_release_from_the_catalog_has_all_that_beets_reads() {
    let (url, _) = stand_in(|_| true);
    let lookups = Arc::new(lookups(&url, SHORT, always(Some(small_catalog().await))));
    let target = format!("/ws/2/release/{NEVERMIND}?inc=recordings&fmt=json");
    let release = read(&lookups.answer(&target).await);
    let saved = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fixtures/beets/release_from_catalog.json"
    );
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(saved).unwrap()).unwrap();
    assert_eq!(release, saved, "{release:#}");
}

#[tokio::test]
async fn an_artist_credited_by_another_name_keeps_its_own() {
    let (url, _) = stand_in(|_| true);
    let lookups = Arc::new(lookups(&url, SHORT, always(Some(small_catalog().await))));
    let release = "/ws/2/release/c0000000-0000-4000-8000-000000000007";
    let release = read(&lookups.answer(release).await);
    let credit = &release["media"][0]["tracks"][1]["artist-credit"][0];
    assert_eq!(credit["name"], "Sheena Ringo", "{release:#}");
    assert_eq!(credit["artist"]["name"], "椎名林檎");
}

#[tokio::test]
async fn the_places_of_a_search_at_musicbrainz_lead_to_the_catalog_too() {
    let release = json!([{ "id": "unknown" }, { "id": NEVERMIND }]);
    let found = json!({ "recordings": [{ "id": RECORDING, "releases": release }] }).to_string();
    let (url, _) = serve_fn(move |seen| match seen.target.contains("query=") {
        true => reply(200, &found),
        false => reply(503, "{}"),
    });
    let lookups = Arc::new(lookups(&url, SHORT, always(Some(small_catalog().await))));
    lookups.answer(&search("recording", "recording:(as)")).await;
    let song = lookups
        .answer(&format!("/ws/2/recording/{RECORDING}"))
        .await;
    assert_eq!(read(&song)["title"], "Come as You Are");
}

#[tokio::test]
async fn a_catalog_that_comes_or_goes_while_imports_run_is_noticed() {
    let (url, seen) = stand_in(|_| false);
    let active: Arc<Mutex<Option<Arc<Held>>>> = Arc::default();
    let now = active.clone();
    let catalog: CatalogNow = Box::new(move || {
        let catalog = now.lock().unwrap().clone()?;
        Some(catalog)
    });
    let lookups = Arc::new(lookups(&url, QUICK, catalog));
    let terms = "artist:(nirvana) recording:(come as you are)";
    let target = search("recording", terms);
    let from = |answer: &Answer| read(answer)["title"].as_str().map(str::to_string);
    let musicbrainz = Some("from MusicBrainz".to_string());
    assert_eq!(from(&lookups.answer(&target).await), musicbrainz);
    *active.lock().unwrap() = Some(small_catalog().await);
    assert_eq!(from(&lookups.answer(&target).await), None);
    *active.lock().unwrap() = None;
    assert_eq!(from(&lookups.answer(&target).await), musicbrainz);
    assert_eq!(seen.lock().unwrap().len(), 1);
}
