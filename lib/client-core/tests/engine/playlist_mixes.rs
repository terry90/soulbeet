//! Which playlist belongs to a mix, from the server to the rows and the offline copies.

use super::*;
use client_core::db::upsert_playlist_authoritative_exec;
use shared::recommendation::ContextualMixSummary;
use std::sync::Mutex as StdMutex;

/// A listener's playlists and the mixes the server lists for them.
#[derive(Default)]
struct Server {
    playlists: StdMutex<Vec<(&'static str, &'static str, Option<&'static str>)>>,
    /// `None`: the server does not answer.
    mixes: StdMutex<Option<Vec<ContextualMixSummary>>>,
}

fn mix(slug: &str, kind: &str, playlist: Option<&str>) -> ContextualMixSummary {
    serde_json::from_value(json!({
        "slug": slug, "kind": kind, "i18n_key": format!("mix.{kind}.{slug}"),
        "owned_pct": 100, "exclude_from_core_taste": false,
        "navidrome_playlist_id": playlist, "track_count": 1, "target_tracks": 1
    }))
    .unwrap()
}

/// Every playlist holds one song of its own: `song-<id of the playlist>`.
async fn start(server: Arc<Server>) -> String {
    let answer = |body: Value| Json(json!({ "subsonic-response": body }));
    let entry = |id: &str| json!({ "id": format!("song-{id}"), "title": id, "artist": "Artist", "duration": 60 });
    let (lists, songs, all, mixes) = (server.clone(), server.clone(), server.clone(), server);
    let app = Router::new()
        .route(
            "/rest/getPlaylists",
            get(move || async move {
                let playlists: Vec<Value> = lists.playlists.lock().unwrap().iter()
                    .map(|(id, name, comment)| json!({
                        "id": id, "name": name, "comment": comment,
                        "owner": if id.starts_with("bob-") { "bob" } else { "alice" },
                        "songCount": 1, "duration": 60, "changed": "2026-12-01T12:00:00Z"
                    }))
                    .collect();
                answer(json!({ "status": "ok", "playlists": { "playlist": playlists } }))
            }),
        )
        .route(
            "/rest/getPlaylist",
            get(move |Query(q): Query<HashMap<String, String>>| async move {
                let id = q["id"].clone();
                let name = songs.playlists.lock().unwrap().iter()
                    .find(|p| p.0 == id)
                    .map_or("", |p| p.1);
                answer(json!({ "status": "ok", "playlist": {
                    "id": id, "name": name, "owner": "alice", "songCount": 1, "duration": 60,
                    "entry": [entry(&id)]
                } }))
            }),
        )
        .route(
            "/rest/search3",
            get(move || async move {
                let songs: Vec<Value> = all.playlists.lock().unwrap().iter().map(|p| entry(p.0)).collect();
                answer(json!({ "status": "ok", "searchResult3": { "song": songs } }))
            }),
        )
        .route(
            "/api/discovery/contextual-mixes",
            get(move || async move {
                match mixes.mixes.lock().unwrap().clone() {
                    Some(mixes) => Json(mixes).into_response(),
                    None => StatusCode::BAD_GATEWAY.into_response(),
                }
            }),
        )
        .route(
            "/rest/download",
            get(|| async { ([(axum::http::header::CONTENT_TYPE, "audio/flac")], vec![0x42u8; 64]) }),
        )
        .fallback(move || async move { answer(json!({ "status": "ok" })) });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn row(core: &SoulbeetCore, id: &str) -> LocalPlaylist {
    let rows = core.list_playlists().await.unwrap();
    rows.into_iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no playlist {id}"))
}

/// The listener's own: own name and song, no mix, and so Edit, Duplicate and Delete.
async fn assert_own(core: &SoulbeetCore, id: &str, name: &str) {
    let pl = row(core, id).await;
    assert_eq!(
        (pl.name.as_str(), pl.kind.as_str(), pl.slug.as_deref(), pl.is_smart, pl.offline_priority),
        (name, "user", None, false, false),
        "{id}"
    );
    let songs = core.list_tracks_by_playlist(id).await.unwrap();
    assert_eq!(songs.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), [format!("song-{id}")]);
}

async fn assert_mix(core: &SoulbeetCore, id: &str, kind: &str, slug: &str) {
    let pl = row(core, id).await;
    assert_eq!((pl.kind.as_str(), pl.slug.as_deref(), pl.is_smart), (kind, Some(slug), true), "{id}");
}

const OWN: [(&str, &str, Option<&str>); 6] = [
    ("own-drive", "Drive Mix", None),
    ("own-copy", "Drive Mix (Copy)", None),
    ("own-saved", "Late Night", None),
    ("own-xmas", "Christmas", None),
    ("own-words", "Best of", Some("The best from Soulbeet Discovery (Balanced) this year")),
    ("own-radar", "My weekly radar", Some("seasonal: december, moment: morning")),
];

const MIXES: [(&str, &str, Option<&str>); 3] = [
    ("nav-xmas", "Christmas Mix", Some("soulbeet:contextual:winter_holiday")),
    ("nav-drive", "Drive Mix", Some("soulbeet:contextual:drive")),
    ("nav-fresh", "Fresh Picks", Some("Auto-managed by Soulbeet discovery (Balanced)")),
];

fn server_with(mixes: Option<Vec<ContextualMixSummary>>) -> Arc<Server> {
    Arc::new(Server {
        playlists: StdMutex::new(OWN.into_iter().chain(MIXES).collect()),
        mixes: StdMutex::new(mixes),
    })
}

fn listed() -> Vec<ContextualMixSummary> {
    vec![
        mix("winter_holiday", "seasonal", Some("nav-xmas")),
        mix("drive", "moment", Some("nav-drive")),
        mix("balanced", "rolling", Some("nav-fresh")),
    ]
}

async fn assert_all(core: &SoulbeetCore) {
    for (id, name, _) in OWN {
        assert_own(core, id, name).await;
    }
    assert_mix(core, "nav-xmas", "seasonal", "winter_holiday").await;
    assert_mix(core, "nav-drive", "moment", "drive").await;
    assert_mix(core, "nav-fresh", "discovery", "balanced").await;
}

#[tokio::test]
async fn a_playlist_of_the_listener_with_the_name_of_a_mix_stays_their_own() {
    // With the mixes listed, and with a server that has no answer about them.
    for mixes in [Some(listed()), None, Some(Vec::new())] {
        let dir = TempDir::new().unwrap();
        let base = start(server_with(mixes)).await;
        let core = SoulbeetCore::init(test_config(&dir, Some(base), 10_000_000)).await.unwrap();
        for full in [true, false] {
            core.sync_now(full).await.unwrap();
            assert_all(&core).await;
        }
    }
}

#[tokio::test]
async fn a_copy_that_carries_the_mark_of_a_listed_mix_is_not_the_mix() {
    let mark = Some("soulbeet:contextual:drive");
    let server = Arc::new(Server {
        playlists: StdMutex::new(vec![("copy", "Drive Mix (Copy)", mark), ("nav-drive", "Drive Mix", None)]),
        mixes: StdMutex::new(Some(vec![mix("drive", "moment", Some("nav-drive"))])),
    });
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(start(server.clone()).await), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();
    assert_own(&core, "copy", "Drive Mix (Copy)").await;
    // Its comment was changed in Navidrome, the id still finds it.
    assert_mix(&core, "nav-drive", "moment", "drive").await;

    // A mix that is listed without a playlist has none.
    *server.mixes.lock().unwrap() = Some(vec![mix("drive", "moment", None)]);
    assert!(core.sync_contextual_mixes_if_stale(true).await.unwrap());
    assert_eq!(row(&core, "copy").await.kind, "user");
    assert_eq!(row(&core, "nav-drive").await.kind, "user");
}

#[tokio::test]
async fn a_marked_playlist_of_another_listener_stays_a_mix() {
    let mark = Some("soulbeet:contextual:drive");
    let server = Arc::new(Server {
        playlists: StdMutex::new(vec![
            ("copy", "Drive Mix (Copy)", mark),
            ("nav-drive", "Drive Mix", mark),
            ("bob-drive", "Drive Mix", mark),
            ("bob-party", "Party", None),
        ]),
        mixes: StdMutex::new(Some(vec![mix("drive", "moment", Some("nav-drive"))])),
    });
    let base = start(server).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base), 10_000_000)).await.unwrap();
    core.sync_now(true).await.unwrap();
    let as_it_is = async |core: &SoulbeetCore| {
        assert_mix(core, "nav-drive", "moment", "drive").await;
        assert_mix(core, "bob-drive", "moment", "drive").await;
        assert_own(core, "copy", "Drive Mix (Copy)").await;
        assert_eq!(row(core, "bob-party").await.kind, "user");
        assert_eq!(core.listener().await.unwrap().as_deref(), Some("alice"));
    };
    as_it_is(&core).await;
    core.sync_now(false).await.unwrap();
    as_it_is(&core).await;
    core.pool().close().await;
    drop(core);
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000)).await.unwrap();
    as_it_is(&core).await;
}

#[tokio::test]
async fn without_an_answer_the_last_list_still_tells_the_mixes_apart() {
    let mark = Some("soulbeet:contextual:drive");
    let server = Arc::new(Server {
        playlists: StdMutex::new(vec![("copy", "Drive Mix (Copy)", mark), ("nav-drive", "Drive Mix", None)]),
        mixes: StdMutex::new(Some(vec![mix("drive", "moment", Some("nav-drive"))])),
    });
    let base = start(server.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base.clone()), 10_000_000)).await.unwrap();
    core.sync_now(true).await.unwrap();
    core.pool().close().await;
    drop(core);

    *server.mixes.lock().unwrap() = None;
    let core = SoulbeetCore::init(test_config(&dir, Some(base), 10_000_000)).await.unwrap();
    assert_mix(&core, "nav-drive", "moment", "drive").await;
    core.sync_now(true).await.unwrap();
    assert_mix(&core, "nav-drive", "moment", "drive").await;
    assert_own(&core, "copy", "Drive Mix (Copy)").await;
}

#[tokio::test]
async fn a_mix_that_ends_its_season_stays_a_mix() {
    let server = server_with(Some(listed()));
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(start(server.clone()).await), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();
    *server.mixes.lock().unwrap() = Some(vec![mix("drive", "moment", Some("nav-drive"))]);
    core.sync_now(false).await.unwrap();
    assert_all(&core).await;
}

#[tokio::test]
async fn keeping_a_mix_offline_leaves_the_listeners_own_playlists_out() {
    let dir = TempDir::new().unwrap();
    let base = start(server_with(Some(listed()))).await;
    let core = SoulbeetCore::init(test_config(&dir, Some(base), 10_000_000)).await.unwrap();
    core.sync_now(true).await.unwrap();
    for (target, song) in [
        (PinTarget::WeeklyRadar, "song-nav-fresh"),
        (PinTarget::DriveMix, "song-nav-drive"),
        (PinTarget::SeasonalPack("winter_holiday".into()), "song-nav-xmas"),
        (PinTarget::Playlist("own-drive".into()), "song-own-drive"),
    ] {
        assert_eq!(core.pin(&target).await.unwrap(), [song], "{target:?}");
    }
    // The own copy goes and stays without the mix of the same name.
    core.unpin(&PinTarget::DriveMix).await.unwrap();
    let pins = core.list_pinned_targets().await.unwrap();
    assert!(pins.iter().any(|p| p.target == PinTarget::Playlist("own-drive".into())));
}

/// What the versions before this rule stored: the name decided, and a playlist of the listener
/// became a mix with its slug, its priority and its place in the offline copies.
#[tokio::test]
async fn a_device_with_playlists_of_an_older_version_is_put_right_without_a_connection() {
    let dir = TempDir::new().unwrap();
    let old = |id: &str, name: &str, comment: Option<&str>, kind: &str, slug: &str, priority| LocalPlaylist {
        id: id.into(),
        name: name.into(),
        comment: comment.map(Into::into),
        owner: Some("alice".into()),
        song_count: 1,
        duration_secs: 60,
        cover_art_id: None,
        is_smart: kind != "moment",
        kind: kind.into(),
        slug: Some(slug.into()),
        changed_at: None,
        offline_priority: priority,
        updated_at: 1,
    };
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000)).await.unwrap();
    for playlist in [
        old("own-drive", "Drive Mix", None, "moment", "drive", true),
        old("own-xmas", "Christmas", None, "seasonal", "winter_holiday", false),
        old("own-words", "Best of", Some("Soulbeet Discovery is great"), "discovery", "best-of", false),
        old("nav-fresh", "Fresh Picks", Some("Soulbeet discovery (Balanced)"), "discovery", "weekly_radar", false),
        old("mix:focus", "Deep Focus", Some("soulbeet:contextual:focus"), "moment", "focus", false),
    ] {
        upsert_playlist_authoritative_exec(core.pool(), &playlist).await.unwrap();
    }
    core.pool().close().await;
    drop(core);

    for _ in 0..2 {
        let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000)).await.unwrap();
        for id in ["own-drive", "own-xmas", "own-words"] {
            let pl = row(&core, id).await;
            assert_eq!((pl.kind.as_str(), pl.slug, pl.is_smart, pl.offline_priority), ("user", None, false, false), "{id}");
        }
        assert_mix(&core, "nav-fresh", "discovery", "balanced").await;
        assert_eq!(row(&core, "mix:focus").await.kind, "moment");
        core.pool().close().await;
    }
}
