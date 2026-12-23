use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use client_core::models::{
    CachePolicy, ClientConfig, DevicePlatform, NavidromeCredentials, PersistedPlaybackSession,
    SoulbeetAuth,
};
use client_core::SoulbeetCore;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tempfile::TempDir;
use tokio::net::TcpListener;

// Large enough that other writes commit while the sync reads the songs one by one.
const SONGS: usize = 300;

// Songs that move from the old album to another one.
const MOVED: usize = 10;

/// A server whose library changes with every round, so each sync has songs to add and to remove.
#[derive(Default)]
struct Server {
    /// Songs of an album that is neither new nor played lately, so only the song list shows changes.
    old_songs: usize,
    /// Albums of a dozen songs that can all disappear at once.
    shelf: AtomicUsize,
    round: AtomicUsize,
    plays: AtomicUsize,
    /// How many of the first old songs are in another album by now, and how many of the last are gone.
    moved: AtomicUsize,
    gone: AtomicUsize,
    list_skips_a_song: AtomicBool,
    lookups_fail: AtomicBool,
    broken_albums: Mutex<Vec<&'static str>>,
    old_albums_asked: AtomicUsize,
    covers_sent: AtomicUsize,
    /// The app's database, to write to when the sync asks whether a song still exists.
    write_on_lookup: Mutex<Option<SqlitePool>>,
}

impl Server {
    fn with(old_songs: usize) -> Arc<Self> {
        Arc::new(Self {
            old_songs,
            ..Self::default()
        })
    }

    fn even(&self) -> bool {
        self.round.load(Ordering::SeqCst).is_multiple_of(2)
    }

    fn quiet_albums(&self) -> Vec<Value> {
        let shelf =
            (0..self.shelf.load(Ordering::SeqCst)).map(|n| self.album(&format!("shelf{n}")));
        [self.album("moved"), self.album("old")]
            .into_iter()
            .chain(shelf)
            .collect()
    }

    fn moved(&self) -> usize {
        self.moved.load(Ordering::SeqCst)
    }

    fn end_of_old(&self) -> usize {
        self.old_songs - self.gone.load(Ordering::SeqCst)
    }

    fn album(&self, id: &str) -> Value {
        let mut songs: Vec<Value> = match id {
            "steady" => (0..SONGS).map(|n| song(&format!("s{n}"), id)).collect(),
            "old" => (self.moved()..self.end_of_old())
                .map(|n| song(&format!("old{n}"), id))
                .collect(),
            "moved" => (0..self.moved())
                .map(|n| song(&format!("old{n}"), id))
                .collect(),
            _ if id.starts_with("shelf") => {
                (0..12).map(|n| song(&format!("{id}-{n}"), id)).collect()
            }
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

fn not_found() -> Json<Value> {
    let error = json!({ "code": 70, "message": "data not found" });
    Json(
        json!({ "subsonic-response": { "status": "failed", "version": "1.16.1", "error": error } }),
    )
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
            albums.extend(server.quiet_albums());
        }
    }
    ok("albumList2", json!({ "album": albums }))
}

async fn get_songs(State(server): State<Arc<Server>>, Query(q): Params) -> Json<Value> {
    let mut songs = Vec::new();
    if first_page(&q, "songOffset") {
        let albums = [server.album("steady"), server.album("edited")];
        for album in albums.into_iter().chain(server.quiet_albums()) {
            songs.extend(album["song"].as_array().unwrap().clone());
        }
        if server.list_skips_a_song.load(Ordering::SeqCst) {
            songs.retain(|song| song["id"] != "old0");
        }
        if server.even() {
            songs.push(song("loose-kept", "loose"));
        }
    }
    ok("searchResult3", json!({ "song": songs }))
}

async fn get_album(State(server): State<Arc<Server>>, Query(q): Params) -> Response {
    if ["moved", "old"].contains(&q["id"].as_str()) {
        server.old_albums_asked.fetch_add(1, Ordering::SeqCst);
    }
    if server
        .broken_albums
        .lock()
        .unwrap()
        .contains(&q["id"].as_str())
    {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    if q["id"] == "moved" && server.moved() == 0 {
        return not_found().into_response();
    }
    ok("album", server.album(&q["id"])).into_response()
}

async fn get_song(State(server): State<Arc<Server>>, Query(q): Params) -> Response {
    let app = server.write_on_lookup.lock().unwrap().take();
    if let Some(pool) = app {
        let write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            write.commit().await.unwrap();
        });
    }
    if server.lookups_fail.load(Ordering::SeqCst) {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let id = q["id"].as_str();
    let old = id.strip_prefix("old").map(|n| n.parse::<usize>().unwrap());
    let found = match old {
        Some(n) if n < server.moved() => ok("song", song(id, "moved")),
        Some(n) if n < server.end_of_old() => ok("song", song(id, "old")),
        None if id.starts_with('s') && !id.starts_with("shelf") => ok("song", song(id, "steady")),
        _ => not_found(),
    };
    found.into_response()
}

async fn get_pending(State(server): State<Arc<Server>>) -> Json<Value> {
    let pending = json!({ "id": "disc-1", "song_id": "s1", "artist": "Artist One", "title": "s1" });
    Json(if server.even() {
        json!([pending])
    } else {
        json!([])
    })
}

async fn get_cover(State(server): State<Arc<Server>>) -> impl IntoResponse {
    server.covers_sent.fetch_add(1, Ordering::SeqCst);
    (
        [(CONTENT_TYPE, "image/jpeg")],
        vec![0xFFu8, 0xD8, 0xFF, 0xD9],
    )
}

async fn start(server: Arc<Server>) -> String {
    let app = Router::new()
        .route("/rest/getArtists", get(|| async {
            let artist = json!({ "id": "ar1", "name": "Artist One", "albumCount": 2 });
            ok("artists", json!({ "index": [{ "name": "A", "artist": [artist] }] }))
        }))
        .route("/rest/getAlbumList2", get(get_albums))
        .route("/rest/getAlbum", get(get_album))
        .route("/rest/getSong", get(get_song))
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
async fn while_playing<T>(
    core: &Arc<SoulbeetCore>,
    work: impl std::future::Future<Output = T>,
) -> T {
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
                pick_indices: Vec::new(),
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
            results.push(
                synced
                    .map(|report| report.warnings)
                    .map_err(|e| e.to_string()),
            );
        }
        results
    })
    .await;

    assert_eq!(results, vec![Ok(Vec::<String>::new()); 6]);
    assert_eq!(
        server.covers_sent.load(Ordering::SeqCst),
        1,
        "a cached cover was loaded again"
    );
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

async fn count(core: &SoulbeetCore, from: &str) -> usize {
    let sql = format!("SELECT COUNT(*) FROM {from}");
    let rows: i64 = sqlx::query_scalar(&sql)
        .fetch_one(core.pool())
        .await
        .unwrap();
    rows as usize
}

async fn album_songs(core: &SoulbeetCore, id: &str) -> Option<i64> {
    core.get_album(id)
        .await
        .unwrap()
        .map(|album| album.song_count)
}

/// An app whose next sync finds songs in another album, every old song played once more and an
/// album gone.
async fn before_a_large_change() -> (Arc<Server>, Arc<SoulbeetCore>, TempDir) {
    let server = Server::with(5 * SONGS);
    server.shelf.store(1, Ordering::SeqCst);
    let (core, dir) = synced_app(server.clone()).await;
    server.shelf.store(0, Ordering::SeqCst);
    server.moved.store(MOVED, Ordering::SeqCst);
    server.plays.store(1, Ordering::SeqCst);
    (server, core, dir)
}

/// The sync after one that broke off brings the albums up to date, and only once.
async fn assert_next_sync_catches_up(server: &Server, core: &SoulbeetCore, full: bool) {
    assert_eq!(
        count(core, "tracks WHERE album_id = 'moved'").await,
        MOVED,
        "the first page is saved"
    );
    assert_eq!(album_songs(core, "moved").await, None, "its albums are not");

    assert_eq!(
        core.sync_now(full).await.unwrap().warnings,
        Vec::<String>::new()
    );
    assert_eq!(album_songs(core, "moved").await, Some(MOVED as i64));
    assert_eq!(
        album_songs(core, "old").await,
        Some((server.old_songs - MOVED) as i64)
    );

    server.old_albums_asked.store(0, Ordering::SeqCst);
    core.sync_now(false).await.unwrap();
    assert_eq!(
        server.old_albums_asked.load(Ordering::SeqCst),
        0,
        "an album was loaded again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn albums_are_not_lost_when_a_later_page_of_songs_cannot_be_saved() {
    let (server, core, _dir) = before_a_large_change().await;
    sqlx::raw_sql(
        "CREATE TRIGGER full BEFORE UPDATE ON tracks WHEN NEW.id = 'old700'
         BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .execute(core.pool())
    .await
    .unwrap();
    assert_eq!(core.sync_now(false).await.unwrap().warnings.len(), 1);
    sqlx::raw_sql("DROP TRIGGER full")
        .execute(core.pool())
        .await
        .unwrap();
    assert_next_sync_catches_up(&server, &core, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_sync_stops_at_the_next_page_and_loses_no_album() {
    let (server, core, _dir) = before_a_large_change().await;
    let cancel = Arc::new(AtomicBool::new(false));
    let sync = tokio::spawn({
        let (core, cancel) = (core.clone(), cancel.clone());
        async move { core.sync_now_cancellable(false, &cancel).await }
    });
    while !sync.is_finished() && count(&core, "tracks WHERE album_id = 'moved'").await == 0 {}
    cancel.store(true, Ordering::SeqCst);
    sync.await.unwrap().unwrap();
    let left = count(&core, "tracks WHERE album_id = 'old' AND play_count = 0").await;
    assert!(left > 0, "every page was saved");
    assert_next_sync_catches_up(&server, &core, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn albums_that_could_not_be_loaded_are_loaded_by_the_next_sync() {
    for next_is_full in [false, true] {
        let (server, core, _dir) = before_a_large_change().await;
        *server.broken_albums.lock().unwrap() = vec!["moved", "old"];
        assert_eq!(core.sync_now(false).await.unwrap().warnings.len(), 1);
        assert_eq!(
            count(&core, "tracks WHERE album_id = 'shelf0'").await,
            0,
            "a removed song stays"
        );
        server.broken_albums.lock().unwrap().clear();
        assert_next_sync_catches_up(&server, &core, next_is_full).await;
    }
}

// The desktop app keeps one database for all accounts, so another server may not know the album.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_album_the_server_does_not_know_is_asked_for_only_once() {
    let (server, core, _dir) = before_a_large_change().await;
    *server.broken_albums.lock().unwrap() = vec!["moved", "old"];
    core.sync_now(false).await.unwrap();
    server.broken_albums.lock().unwrap().clear();
    server.moved.store(0, Ordering::SeqCst);

    assert_eq!(
        core.sync_now(false).await.unwrap().warnings,
        Vec::<String>::new()
    );
    assert_eq!(album_songs(&core, "moved").await, None);
    assert_eq!(
        album_songs(&core, "old").await,
        Some(server.old_songs as i64)
    );
    server.old_albums_asked.store(0, Ordering::SeqCst);
    core.sync_now(false).await.unwrap();
    assert_eq!(server.old_albums_asked.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn songs_that_are_gone_are_removed_while_another_write_is_going_on() {
    let server = Server::with(2 * SONGS);
    let (core, _dir) = synced_app(server.clone()).await;
    core.sync_now(false).await.unwrap();
    assert_eq!(count(&core, "tracks WHERE id = 'loose-kept'").await, 1);
    let no_warnings = Vec::<String>::new();

    server.round.fetch_add(1, Ordering::SeqCst);
    *server.write_on_lookup.lock().unwrap() = Some(core.pool().clone());
    assert_eq!(core.sync_now(false).await.unwrap().warnings, no_warnings);
    assert_eq!(count(&core, "tracks WHERE id = 'loose-kept'").await, 0);

    // A song that is only missing from the list is kept, and saved again.
    let songs = count(&core, "tracks").await;
    server.list_skips_a_song.store(true, Ordering::SeqCst);
    *server.write_on_lookup.lock().unwrap() = Some(core.pool().clone());
    assert_eq!(core.sync_now(false).await.unwrap().warnings, no_warnings);
    assert_eq!(count(&core, "tracks").await, songs);
    assert!(
        server.write_on_lookup.lock().unwrap().is_none(),
        "no song was looked up"
    );

    // With no song to remove or to save, the first write is the one that cleans up artists.
    sqlx::raw_sql("INSERT INTO artists (id, name, updated_at) VALUES ('gone', 'Gone', 0)")
        .execute(core.pool())
        .await
        .unwrap();
    server.lookups_fail.store(true, Ordering::SeqCst);
    *server.write_on_lookup.lock().unwrap() = Some(core.pool().clone());
    assert_eq!(core.sync_now(false).await.unwrap().warnings, no_warnings);
    assert_eq!(count(&core, "tracks").await, songs);
    assert_eq!(count(&core, "artists WHERE id = 'gone'").await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_album_that_always_fails_holds_up_no_other_album() {
    let server = Server::with(1);
    let (core, _dir) = synced_app(server.clone()).await;
    *server.broken_albums.lock().unwrap() = vec!["shelf0"];

    // First next to one other album, then among more than are saved together.
    for albums in [1, 2, 300] {
        server.shelf.store(albums, Ordering::SeqCst);
        assert_eq!(core.sync_now(false).await.unwrap().warnings.len(), 1);
        assert_eq!(
            count(&core, "tracks WHERE album_id LIKE 'shelf%'").await,
            albums * 12
        );
        assert_eq!(
            count(&core, "albums WHERE id LIKE 'shelf%'").await,
            albums - 1
        );
        assert_eq!(
            count(&core, "sync_cursor WHERE key LIKE 'refresh_album:%'").await,
            1
        );
    }

    server.broken_albums.lock().unwrap().clear();
    assert_eq!(
        core.sync_now(false).await.unwrap().warnings,
        Vec::<String>::new()
    );
    assert_eq!(album_songs(&core, "shelf0").await, Some(12));
    assert_eq!(
        count(&core, "sync_cursor WHERE key LIKE 'refresh_album:%'").await,
        0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_moved_song_missing_from_the_list_is_no_longer_counted_in_its_old_album() {
    let server = Server::with(2 * SONGS);
    let (core, _dir) = synced_app(server.clone()).await;
    server.moved.store(1, Ordering::SeqCst);
    server.gone.store(1, Ordering::SeqCst);
    server.list_skips_a_song.store(true, Ordering::SeqCst);

    core.sync_now(false).await.unwrap();
    assert_eq!(count(&core, "tracks WHERE album_id = 'moved'").await, 1);
    assert_eq!(album_songs(&core, "old").await, Some(2 * SONGS as i64 - 2));

    core.sync_now(false).await.unwrap();
    assert_eq!(album_songs(&core, "moved").await, Some(1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn other_writes_get_a_turn_while_many_albums_go_and_none_is_seen_half_removed() {
    const SHELF: i64 = 500;
    for full in [false, true] {
        let server = Server::with(SONGS);
        server.shelf.store(SHELF as usize, Ordering::SeqCst);
        let (core, _dir) = synced_app(server.clone()).await;
        server.shelf.store(0, Ordering::SeqCst);

        let sync = tokio::spawn({
            let core = core.clone();
            async move { core.sync_now(full).await }
        });
        let mut got_a_turn = false;
        while !sync.is_finished() {
            let mut write = core.pool().begin_with("BEGIN IMMEDIATE").await.unwrap();
            let (albums, songs): (i64, i64) = sqlx::query_as(
                "SELECT (SELECT COUNT(*) FROM albums WHERE id LIKE 'shelf%'),
                        (SELECT COUNT(*) FROM tracks WHERE album_id LIKE 'shelf%')",
            )
            .fetch_one(&mut *write)
            .await
            .unwrap();
            write.commit().await.unwrap();
            assert_eq!(songs, albums * 12, "an album is half removed");
            got_a_turn |= (1..SHELF).contains(&albums);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(sync.await.unwrap().unwrap().warnings, Vec::<String>::new());
        assert_eq!(count(&core, "albums WHERE id LIKE 'shelf%'").await, 0);
        assert!(
            got_a_turn,
            "another write had to wait until all were removed"
        );
    }
}
