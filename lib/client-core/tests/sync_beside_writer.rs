use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use client_core::models::{
    CachePolicy, ClientConfig, DevicePlatform, NavidromeCredentials, PersistedPlaybackSession,
    SoulbeetAuth,
};
use client_core::SoulbeetCore;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::net::TcpListener;

// Large enough that other writes commit while the sync reads the songs one by one.
const SONGS: usize = 300;

/// A server whose library changes with every round, so each sync has songs to add and to remove.
struct Server {
    /// Songs of an album that is neither new nor played lately.
    old_songs: usize,
    round: AtomicUsize,
    plays: AtomicUsize,
    covers_sent: AtomicUsize,
}

impl Server {
    fn with(old_songs: usize) -> Arc<Self> {
        Arc::new(Self {
            old_songs,
            round: AtomicUsize::new(0),
            plays: AtomicUsize::new(0),
            covers_sent: AtomicUsize::new(0),
        })
    }

    fn even(&self) -> bool {
        self.round.load(Ordering::SeqCst).is_multiple_of(2)
    }

    fn album(&self, id: &str) -> Value {
        let mut songs: Vec<Value> = match id {
            "steady" => (0..SONGS).map(|n| song(&format!("s{n}"), id)).collect(),
            "old" => (0..self.old_songs).map(|n| song(&format!("old{n}"), id)).collect(),
            _ => vec![song(&format!("{id}-kept"), id)],
        };
        if id == "edited" && self.even() {
            songs.push(song("edited-extra", id));
        }
        for song in &mut songs {
            song["playCount"] = json!(self.plays.load(Ordering::SeqCst));
        }
        json!({
            "id": id, "name": id, "artist": "Artist One", "artistId": "ar1", "coverArt": "cover",
            "starred": "2026-10-01T00:00:00Z", "created": "2026-10-01T00:00:00Z",
            "songCount": songs.len(), "duration": songs.len() * 10, "song": songs
        })
    }
}

fn song(id: &str, album: &str) -> Value {
    json!({
        "id": id, "title": id, "artist": "Artist One", "artistId": "ar1",
        "album": album, "albumId": album, "duration": 10
    })
}

fn mix() -> Value {
    json!({
        "slug": "drive", "kind": "moment", "i18n_key": "mix_drive", "owned_pct": 100,
        "exclude_from_core_taste": false, "track_count": SONGS, "target_tracks": SONGS
    })
}

fn ok(key: &str, body: Value) -> Json<Value> {
    Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", key: body } }))
}

type Params = Query<HashMap<String, String>>;

fn first_page(q: &HashMap<String, String>, offset: &str) -> bool {
    q.get(offset).is_none_or(|value| value == "0")
}

async fn get_albums(State(server): State<Arc<Server>>, Query(q): Params) -> Json<Value> {
    let mut albums = Vec::new();
    if first_page(&q, "offset") {
        albums.extend([server.album("steady"), server.album("edited")]);
        if q["type"] == "alphabeticalByName" {
            albums.push(server.album("old"));
        }
    }
    ok("albumList2", json!({ "album": albums }))
}

async fn get_songs(State(server): State<Arc<Server>>, Query(q): Params) -> Json<Value> {
    let mut songs = Vec::new();
    if first_page(&q, "songOffset") {
        for album in ["steady", "edited", "old"] {
            songs.extend(server.album(album)["song"].as_array().unwrap().clone());
        }
        if server.even() {
            songs.push(song("loose-kept", "loose"));
        }
    }
    ok("searchResult3", json!({ "song": songs }))
}

async fn get_pending(State(server): State<Arc<Server>>) -> Json<Value> {
    let pending = json!({ "id": "disc-1", "song_id": "s1", "artist": "Artist One", "title": "s1" });
    Json(if server.even() { json!([pending]) } else { json!([]) })
}

async fn get_cover(State(server): State<Arc<Server>>) -> impl IntoResponse {
    server.covers_sent.fetch_add(1, Ordering::SeqCst);
    ([(CONTENT_TYPE, "image/jpeg")], vec![0xFFu8, 0xD8, 0xFF, 0xD9])
}

async fn start(server: Arc<Server>) -> String {
    let app = Router::new()
        .route("/rest/getArtists", get(|| async {
            let artist = json!({ "id": "ar1", "name": "Artist One", "albumCount": 2 });
            ok("artists", json!({ "index": [{ "name": "A", "artist": [artist] }] }))
        }))
        .route("/rest/getAlbumList2", get(get_albums))
        .route("/rest/getAlbum", get(|State(server): State<Arc<Server>>, Query(q): Params| async move {
            ok("album", server.album(&q["id"]))
        }))
        .route("/rest/getSong", get(|Query(q): Params| async move { ok("song", song(&q["id"], "steady")) }))
        .route("/rest/getPlaylists", get(|| async { ok("playlists", json!({ "playlist": [] })) }))
        .route("/rest/getStarred2", get(|| async { ok("starred2", json!({})) }))
        .route("/rest/getGenres", get(|| async { ok("genres", json!({ "genre": [] })) }))
        .route("/rest/search3", get(get_songs))
        .route("/rest/getCoverArt", get(get_cover))
        .route("/api/client/bootstrap", get(|| async {
            Json(json!({
                "user_id": "u1", "username": "alice", "is_admin": false, "navidrome": null,
                "promote_threshold": 4, "auto_delete_enabled": true, "discovery_enabled": true
            }))
        }))
        .route("/api/discovery/contextual-mixes", get(|| async { Json(json!([mix()])) }))
        .route("/api/discovery/contextual-mixes/playlist", get(|| async {
            let tracks: Vec<Value> = (0..SONGS)
                .map(|n| json!({ "song_id": format!("s{n}"), "artist": "Artist One", "title": "Song", "owned": true }))
                .collect();
            Json(json!({ "summary": mix(), "tracks": tracks }))
        }))
        .route("/api/discovery/pending", get(get_pending))
        .route("/api/discovery/statuses", post(|| async { Json(json!({ "s1": "promoted" })) }))
        .with_state(server);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

/// An app that has synced once, on a database file: an in-memory one has a single connection.
async fn synced_app(server: Arc<Server>) -> (Arc<SoulbeetCore>, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let base = start(server).await;
    let core = SoulbeetCore::init(ClientConfig {
        db_path: dir.path().join("client.db"),
        cache_dir: dir.path().join("audio"),
        cover_art_dir: dir.path().join("covers"),
        soulbeet_base_url: Some(base.clone()),
        soulbeet_auth: Some(SoulbeetAuth::Bearer("token".into())),
        navidrome: Some(NavidromeCredentials {
            base_url: base,
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "token".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        }),
        device_id: "desktop-1".into(),
        device_name: "Desktop".into(),
        platform: DevicePlatform::Desktop,
        offline_only: false,
        cache_policy: CachePolicy::default(),
    })
    .await
    .unwrap();
    let core = Arc::new(core);
    core.sync_now(true).await.expect("nothing else writes yet");
    (core, dir)
}

/// Runs `work` while the app draws a cached cover and saves the queue over and over.
async fn while_playing<T>(core: &Arc<SoulbeetCore>, work: impl std::future::Future<Output = T>) -> T {
    let done = Arc::new(AtomicBool::new(false));
    let covers = tokio::spawn({
        let (core, done) = (core.clone(), done.clone());
        async move {
            while !done.load(Ordering::SeqCst) {
                core.get_or_fetch_cover_art("cover", None).await.unwrap();
            }
        }
    });
    let queue = tokio::spawn({
        let (core, done) = (core.clone(), done.clone());
        async move {
            let mut session = PersistedPlaybackSession {
                queue_track_ids: vec!["s1".into()],
                current_index: 0,
                position_ms: 0,
                is_playing: true,
                source_label: None,
                updated_at: 0,
                shuffle_order: Vec::new(),
                endless_indices: Vec::new(),
                active_play: None,
            };
            while !done.load(Ordering::SeqCst) {
                session.position_ms += 1;
                core.save_playback_session(&session).await.unwrap();
            }
        }
    });
    let result = work.await;
    done.store(true, Ordering::SeqCst);
    covers.await.unwrap();
    queue.await.unwrap();
    result
}

async fn sync_while_playing(full: bool) {
    let server = Server::with(1);
    let (core, _dir) = synced_app(server.clone()).await;
    let results = while_playing(&core, async {
        let mut results = Vec::new();
        for _ in 0..6 {
            server.round.fetch_add(1, Ordering::SeqCst);
            let synced = core.sync_now(full).await;
            results.push(synced.map(|report| report.warnings).map_err(|e| e.to_string()));
        }
        results
    })
    .await;

    assert_eq!(results, vec![Ok(Vec::<String>::new()); 6]);
    assert_eq!(server.covers_sent.load(Ordering::SeqCst), 1, "a cached cover was loaded again");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sync_at_start_succeeds_while_the_app_saves_covers_and_the_queue() {
    sync_while_playing(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_full_sync_succeeds_while_the_app_saves_covers_and_the_queue() {
    sync_while_playing(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_song_or_album_changes_while_the_app_saves_covers_and_the_queue() {
    let server = Server::with(1);
    let (core, _dir) = synced_app(server.clone()).await;
    while_playing(&core, async {
        for _ in 0..3 {
            let song = core.sync_song_by_id("s1").await.unwrap();
            assert_eq!(song.map(|song| song.id).as_deref(), Some("s1"));
        }
        assert!(core.delete_album_local("steady").await.unwrap());
    })
    .await;
}

// One transaction for a large library makes other writes wait longer than SQLite lets them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn other_writes_get_a_turn_while_every_song_of_a_large_library_changes() {
    const OLD: i64 = 2000;
    let server = Server::with(OLD as usize);
    let (core, _dir) = synced_app(server.clone()).await;
    server.plays.store(1, Ordering::SeqCst);

    let sync = tokio::spawn({
        let core = core.clone();
        async move { core.sync_now(false).await }
    });
    let saved = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM tracks WHERE album_id = 'old' AND play_count = 1",
        )
        .fetch_one(core.pool())
        .await
        .unwrap()
    };
    let mut in_steps = false;
    while !sync.is_finished() {
        in_steps |= (1..OLD).contains(&saved().await);
    }
    sync.await.unwrap().unwrap();
    assert_eq!(saved().await, OLD);
    assert!(in_steps, "all songs were saved in one go");
}
