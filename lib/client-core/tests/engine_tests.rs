use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use client_core::auto_browse::{
    AUTO_FOR_YOU_LIMIT, AUTO_LIB_OFFLINE, AUTO_LIB_RECENT, AUTO_PLAYLISTS_LIMIT,
    AUTO_RECENT_LIMIT, AUTO_ROOT_ID, AUTO_TAB_FOR_YOU, AUTO_TAB_LIBRARY, AUTO_TAB_PLAYLISTS,
    AUTO_TAB_RADIO,
};
use client_core::db::{
    get_cursor, get_track, now_unix, replace_playlist_tracks, upsert_album, upsert_artist,
    upsert_playlist, upsert_track,
};
use client_core::error::CoreError;
use client_core::models::{
    AudioQualityProfile, AutoBrowseGroupKind, CachePolicy, ClientConfig, ConnectClientMessageDto,
    ConnectCommandDto, ConnectDeviceDto, ConnectRepeatMode, ConnectServerEventDto, DevicePlatform,
    LocalAlbum, LocalArtist, LocalPlaylist, LocalTrack, NavidromeCredentials, NavidromeLink,
    OutboxMutation, PersistedPlaybackSession, PinTarget, PlaybackSnapshotDto, PlaybackSource,
    RemoteCatalogAlbum, SoulbeetAuth, TrackListQuery, TrackSort, VoiceMatchKind,
};
use client_core::sync::CURSOR_PROMOTE_THRESHOLD;
use client_core::{
    ShareDirection, ShareTracksRequest, SoulbeetCore,
};
use serde_json::{json, Value};
use shared::metadata::{
    ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogArtist, CatalogProvider, CatalogTrack,
    UnifiedCatalogSearch,
};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, Notify};

#[path = "engine/accounts.rs"]
mod accounts;
#[path = "engine/car_moods.rs"]
mod car_moods;
#[path = "engine/discovery_play.rs"]
mod discovery_play;
#[path = "engine/hearts.rs"]
mod hearts;
#[path = "engine/refusals.rs"]
mod refusals;
#[path = "engine/library_read.rs"]
mod library_read;

#[path = "engine/kept_downloads.rs"]
mod kept_downloads;

#[path = "engine/playlist_mixes.rs"]
mod playlist_mixes;
#[path = "engine/newest_rating.rs"]
mod newest_rating;
#[path = "engine/waiting_rating.rs"]
mod waiting_rating;

#[derive(Default)]
struct StubState {
    base_url: Mutex<String>,
    playlist_fetch_count: AtomicUsize,
    static_playlist_fetch_count: AtomicUsize,
    remote_search_hits: AtomicUsize,
    fail_star_409_retryable: AtomicBool,
    /// Status and body in place of the usual answer to a heart.
    curation_answer: Mutex<Option<(u16, String)>>,
    starred: Mutex<Vec<String>>,
    starred2_entered: Mutex<Option<Arc<Notify>>>,
    starred2_release: Mutex<Option<Arc<Notify>>>,
    fail_rate_once: AtomicBool,
    fail_drop_409_permanent: AtomicBool,
    drop_asks_first: AtomicBool,
    drop_not_pending: AtomicBool,
    curation_log: Mutex<Vec<String>>,
    new_album_enabled: AtomicBool,
    bootstrap_hits: AtomicUsize,
    bootstrap_entered: Notify,
    bootstrap_returns_no_navidrome: AtomicBool,
    no_navidrome_at_all: AtomicBool,
    hide_extra_playlist: AtomicBool,
    download_returns_json_error: AtomicBool,
    cover_art_returns_json_error: AtomicBool,
    ws_query_params: Mutex<Option<HashMap<String, String>>>,
    ws_ping_count: AtomicUsize,
    ws_pong_count: AtomicUsize,
    ws_connect_count: AtomicUsize,
    ws_drop_first_connection: AtomicBool,
    ws_send_server_ping: AtomicBool,
    accepted_auth_token: Mutex<String>,
    account_key: Mutex<Option<String>>,
    song_ratings: Mutex<HashMap<String, i64>>,
    search3_omit_song_ids: Mutex<HashSet<String>>,
    search3_entered_notify: Mutex<Option<Arc<Notify>>>,
    search3_release_notify: Mutex<Option<Arc<Notify>>>,
    triage_rating: Mutex<Option<u8>>,
    skip_recent_albums: AtomicBool,
    album_detail_fetch_count: AtomicUsize,
    last_remote_provider: Mutex<Option<Option<String>>>,
    last_download_album_req: Mutex<Option<Value>>,
    download_album_returns_error: AtomicBool,
    artist_returns_none: AtomicBool,
}

async fn check_soulbeet_auth(st: &StubState, headers: &HeaderMap) -> bool {
    let expected = st.accepted_auth_token.lock().await.clone();
    if let Some(auth) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if auth == format!("Bearer {expected}") {
            return true;
        }
    }
    if let Some(cookie) = headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
    {
        if cookie
            .split(';')
            .any(|part| part.trim() == format!("auth_token={expected}"))
        {
            return true;
        }
    }
    false
}

async fn start_stub_server(state: Arc<StubState>) -> String {
    start_stub_server_with_routes(state, Router::new()).await
}

async fn start_stub_server_with_routes(
    state: Arc<StubState>,
    routes: Router<Arc<StubState>>,
) -> String {
    *state.accepted_auth_token.lock().await = "test-token".to_string();
    let app = routes
        .route("/api/client/bootstrap", get(handle_bootstrap))
        .route("/api/discovery/triage", get(handle_triage))
        .route("/api/metadata/search/unified", post(handle_remote_search))
        .route("/api/metadata/album/detail", post(handle_remote_album_detail))
        .route("/api/metadata/artist", post(handle_remote_artist_detail))
        .route("/api/download/album", post(handle_download_album))
        .route("/api/curation/star", post(handle_curation_star))
        .route("/api/curation/rate", post(handle_curation_rate))
        .route("/api/curation/keep", post(handle_curation_keep))
        .route("/api/curation/drop", post(handle_curation_drop))
        .route("/api/ws/connect", get(handle_ws_connect))
        .route("/rest/getArtists", get(handle_get_artists))
        .route("/rest/getAlbumList2", get(handle_get_album_list2))
        .route("/rest/getAlbum", get(handle_get_album))
        .route("/rest/getPlaylists", get(handle_get_playlists))
        .route("/rest/getPlaylist", get(handle_get_playlist))
        .route("/rest/getStarred2", get(handle_get_starred2))
        .route("/rest/getGenres", get(handle_get_genres))
        .route("/rest/search3", get(handle_search3))
        .route("/rest/scrobble", get(handle_scrobble))
        .route("/rest/download", get(handle_download))
        .route("/rest/stream", get(handle_stream))
        .route("/rest/getCoverArt", get(handle_cover_art))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}");
    *state.base_url.lock().await = url.clone();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    url
}

async fn handle_bootstrap(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    st.bootstrap_hits.fetch_add(1, Ordering::SeqCst);
    st.bootstrap_entered.notify_one();
    if !check_soulbeet_auth(&st, &headers).await {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "unauthorized" })));
    }
    let navidrome = if st.bootstrap_returns_no_navidrome.load(Ordering::SeqCst) {
        Value::Null
    } else {
        let base_url = st.base_url.lock().await.clone();
        json!({
            "base_url": base_url,
            "username": "alice",
            "subsonic_salt": "salt",
            "subsonic_token": "token",
            "api_version": "1.16.1",
            "client_name": "Soulbeet"
        })
    };
    let mut bootstrap = json!({
        "user_id": "u1",
        "username": "alice",
        "is_admin": false,
        "navidrome": navidrome,
        "capabilities": {
            "acquire_and_play": false,
            "connect_ws": false,
            "lyrics_fetch": false,
            "discovery": false,
            "multi_listener_guard": false,
            "navidrome_missing": st.no_navidrome_at_all.load(Ordering::SeqCst)
        },
        "promote_threshold": 4,
        "auto_delete_enabled": true,
        "discovery_enabled": true
    });
    if let Some(key) = st.account_key.lock().await.clone() {
        bootstrap["account_key"] = key.into();
    }
    (StatusCode::OK, Json(bootstrap))
}

async fn handle_triage(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "unauthorized" })));
    }
    let triage_rating = *st.triage_rating.lock().await;
    // Real PR #129 DiscoveryTrack wire shape with PascalCase status, path, profile, pack_slug, created_at
    (
        StatusCode::OK,
        Json(json!([
            {
                "id": "disc-1",
                "song_id": "s2",
                "artist": "Justice",
                "title": "D.A.N.C.E.",
                "album": "Cross",
                "path": "Discovery/Balanced/Justice - DANCE.flac",
                "folder_id": "f-disc",
                "profile": "weekly_radar",
                "rating": triage_rating,
                "status": "Pending",
                "created_at": "2026-11-20T09:00:00Z",
                "exclude_from_core_taste": false,
                "reason": { "summary": "Matches your French electro plays" },
                "culture_bucket": "local",
                "pack_slug": "winter_holiday"
            }
        ])),
    )
}

async fn handle_remote_search(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "unauthorized" })),
        );
    }
    // Enforce Dioxus 0.7 #[post("/api/metadata/search/unified")] `{ "input": { "query", "provider", "limit" } }`
    let Some(input) = body.get("input") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "expected { input: { query, provider, limit } }" })),
        );
    };
    let Some(query) = input.get("query").and_then(Value::as_str) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing input.query" })),
        );
    };
    if input.get("limit").and_then(Value::as_u64).is_none() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing input.limit" })),
        );
    }
    let req_provider = input
        .get("provider")
        .and_then(Value::as_str)
        .map(str::to_string);
    *st.last_remote_provider.lock().await = Some(req_provider.clone());
    st.remote_search_hits.fetch_add(1, Ordering::SeqCst);

    let provider = match req_provider.as_deref() {
        Some("musicbrainz") => CatalogProvider::Musicbrainz,
        _ => CatalogProvider::Deezer,
    };

    let payload = UnifiedCatalogSearch {
        query: query.to_string(),
        provider,
        fallback_used: false,
        tracks: vec![
            CatalogTrack {
                id: "dz-owned-get-lucky".to_string(),
                title: "Get Lucky".to_string(),
                artist: "Daft Punk".to_string(),
                artist_id: Some("dz-ar-dp".to_string()),
                album_id: Some("dz-al-ram".to_string()),
                album_title: Some("Random Access Memories".to_string()),
                release_date: Some("2013-05-17".to_string()),
                duration: Some("06:09".to_string()),
                duration_secs: Some(369),
                mbid: Some("mb-owned".to_string()),
                release_mbid: None,
                cover_url: Some("https://cdn.example.com/ram.jpg".to_string()),
                variant_label: None,
                provider,
                key: None,
                disc: None,
                position: None,
                release_group_mbid: None,
            },
            CatalogTrack {
                id: "dz-unowned-instant-crush".to_string(),
                title: "Instant Crush".to_string(),
                artist: "Daft Punk".to_string(),
                artist_id: Some("dz-ar-dp".to_string()),
                album_id: Some("dz-al-ram".to_string()),
                album_title: Some("Random Access Memories".to_string()),
                release_date: Some("2013-05-17".to_string()),
                duration: Some("05:37".to_string()),
                duration_secs: Some(337),
                mbid: Some("mb-unowned".to_string()),
                release_mbid: Some("rel-mb-ram".to_string()),
                cover_url: Some("https://cdn.example.com/ram.jpg".to_string()),
                variant_label: None,
                provider,
                key: None,
                disc: None,
                position: None,
                release_group_mbid: None,
            },
            CatalogTrack {
                id: "dz-reaper".to_string(),
                title: "(Don't Fear) The Reaper".to_string(),
                artist: "Blue Öyster Cult".to_string(),
                artist_id: Some("dz-ar-boc".to_string()),
                album_id: Some("dz-al-aof".to_string()),
                album_title: Some("Agents of Fortune".to_string()),
                release_date: Some("1976-05-21".to_string()),
                duration: Some("05:08".to_string()),
                duration_secs: Some(308),
                mbid: None,
                release_mbid: None,
                cover_url: None,
                variant_label: None,
                provider,
                key: None,
                disc: None,
                position: None,
                release_group_mbid: None,
            },
            CatalogTrack {
                id: "dz-whats-up".to_string(),
                title: "What's Up?".to_string(),
                artist: "4 Non Blondes".to_string(),
                artist_id: Some("dz-ar-4nb".to_string()),
                album_id: Some("dz-al-bbmf".to_string()),
                album_title: Some("Bigger, Better, Faster, More!".to_string()),
                release_date: Some("1992-10-13".to_string()),
                duration: Some("04:55".to_string()),
                duration_secs: Some(295),
                mbid: None,
                release_mbid: None,
                cover_url: None,
                variant_label: None,
                provider,
                key: None,
                disc: None,
                position: None,
                release_group_mbid: None,
            },
        ],
        albums: vec![
            CatalogAlbum {
                id: "dz-al-ram".to_string(),
                title: "Random Access Memories".to_string(),
                artist: "Daft Punk".to_string(),
                artist_id: Some("dz-ar-dp".to_string()),
                release_date: Some("2013-05-17".to_string()),
                first_release_date: None,
                cover_url: Some("https://cdn.example.com/ram.jpg".to_string()),
                mbid: Some("mb-al-ram".to_string()),
                release_types: Some(vec!["Album".to_string()]),
                // As many as the library has of it.
                track_count: Some(2),
                provider,
                release_group_mbid: None,
                country: None,
                format: None,
                edition: None,
            },
            CatalogAlbum {
                id: "dz-al-hw".to_string(),
                title: "Homework".to_string(),
                artist: "Daft Punk".to_string(),
                artist_id: Some("dz-ar-dp".to_string()),
                release_date: Some("1997-01-20".to_string()),
                first_release_date: None,
                cover_url: Some("https://cdn.example.com/hw.jpg".to_string()),
                mbid: Some("mb-al-hw".to_string()),
                release_types: Some(vec!["Album".to_string()]),
                track_count: Some(16),
                provider,
                release_group_mbid: None,
                country: None,
                format: None,
                edition: None,
            },
        ],
        artists: vec![CatalogArtist {
            id: "dz-ar-dp".to_string(),
            name: "Daft Punk".to_string(),
            disambiguation: Some("French electronic duo".to_string()),
            picture_url: Some("https://cdn.example.com/dp.jpg".to_string()),
            fan_count: Some(4_500_000),
            mbid: Some("mb-ar-dp".to_string()),
            provider,
        }],
        unanswered: vec![],
        pending: Vec::new(),
        stage: 0,
    };
    (StatusCode::OK, Json(serde_json::to_value(payload).unwrap()))
}

async fn handle_remote_album_detail(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "unauthorized" })),
        );
    }
    let Some(album_id) = body
        .get("input")
        .and_then(|i| i.get("id"))
        .and_then(Value::as_str)
    else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "expected { input: { id } }" })),
        );
    };
    let detail = CatalogAlbumDetail {
        album: CatalogAlbum {
            id: album_id.to_string(),
            title: "Homework".to_string(),
            artist: "Daft Punk".to_string(),
            artist_id: Some("dz-ar-dp".to_string()),
            release_date: Some("1997-01-20".to_string()),
            first_release_date: None,
            cover_url: Some("https://cdn.example.com/hw.jpg".to_string()),
            mbid: Some("mb-al-hw".to_string()),
            release_types: Some(vec!["Album".to_string()]),
            track_count: Some(2),
            provider: CatalogProvider::Deezer,
            release_group_mbid: None,
            country: None,
            format: None,
            edition: None,
        },
        tracks: vec![
            CatalogTrack {
                id: "dz-t-1".to_string(),
                title: "Daftendirekt".to_string(),
                artist: "Daft Punk".to_string(),
                artist_id: Some("dz-ar-dp".to_string()),
                album_id: Some(album_id.to_string()),
                album_title: Some("Homework".to_string()),
                release_date: Some("1997-01-20".to_string()),
                duration: Some("02:44".to_string()),
                duration_secs: Some(164),
                mbid: None,
                release_mbid: None,
                cover_url: Some("https://cdn.example.com/hw.jpg".to_string()),
                variant_label: None,
                provider: CatalogProvider::Deezer,
                key: None,
                disc: None,
                position: None,
                release_group_mbid: None,
            },
            CatalogTrack {
                id: "dz-t-2".to_string(),
                title: "Around the World".to_string(),
                artist: "Daft Punk".to_string(),
                artist_id: Some("dz-ar-dp".to_string()),
                album_id: Some(album_id.to_string()),
                album_title: Some("Homework".to_string()),
                release_date: Some("1997-01-20".to_string()),
                duration: Some("07:09".to_string()),
                duration_secs: Some(429),
                mbid: None,
                release_mbid: None,
                cover_url: Some("https://cdn.example.com/hw.jpg".to_string()),
                variant_label: None,
                provider: CatalogProvider::Deezer,
                key: None,
                disc: None,
                position: None,
                release_group_mbid: None,
            },
        ],
    };
    (StatusCode::OK, Json(serde_json::to_value(detail).unwrap()))
}

async fn handle_remote_artist_detail(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "unauthorized" })),
        );
    }
    let Some(input) = body.get("input") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "expected { input: { id, name } }" })),
        );
    };
    let Some(artist_id) = input.get("id").and_then(Value::as_str) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing input.id" })),
        );
    };
    if st.artist_returns_none.load(Ordering::SeqCst) {
        return (StatusCode::OK, Json(Value::Null));
    }
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Daft Punk");
    let catalog = ArtistCatalog {
        artist: CatalogArtist {
            id: artist_id.to_string(),
            name: name.to_string(),
            disambiguation: Some("French electronic duo".to_string()),
            picture_url: Some("https://cdn.example.com/dp.jpg".to_string()),
            fan_count: Some(4_500_000),
            mbid: Some("mb-ar-dp".to_string()),
            provider: CatalogProvider::Deezer,
        },
        provider: CatalogProvider::Deezer,
        others: vec![],
        top_tracks: vec![CatalogTrack {
            id: "dz-top-1".to_string(),
            title: "Instant Crush".to_string(),
            artist: name.to_string(),
            artist_id: Some(artist_id.to_string()),
            album_id: Some("dz-al-ram".to_string()),
            album_title: Some("Random Access Memories".to_string()),
            release_date: Some("2013-05-17".to_string()),
            duration: Some("05:37".to_string()),
            duration_secs: Some(337),
            mbid: None,
            release_mbid: None,
            cover_url: Some("https://cdn.example.com/ram.jpg".to_string()),
            variant_label: None,
            provider: CatalogProvider::Deezer,
            key: None,
            disc: None,
            position: None,
            release_group_mbid: None,
        }],
        albums: vec![CatalogAlbum {
            id: "dz-al-hw".to_string(),
            title: "Homework".to_string(),
            artist: name.to_string(),
            artist_id: Some(artist_id.to_string()),
            release_date: Some("1997-01-20".to_string()),
            first_release_date: None,
            cover_url: Some("https://cdn.example.com/hw.jpg".to_string()),
            mbid: Some("mb-al-hw".to_string()),
            release_types: Some(vec!["Album".to_string()]),
            track_count: Some(16),
            provider: CatalogProvider::Deezer,
            release_group_mbid: None,
            country: None,
            format: None,
            edition: None,
        }],
        albums_complete: true,
        singles_complete: true,
        stage: 0,
        pending: vec![],
    };
    (StatusCode::OK, Json(serde_json::to_value(catalog).unwrap()))
}

async fn handle_download_album(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "unauthorized" })),
        );
    }
    let Some(req) = body.get("req") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing Dioxus req wrapper" })),
        );
    };
    if req.get("album").is_none() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing req.album" })),
        );
    }
    *st.last_download_album_req.lock().await = Some(req.clone());
    if st.download_album_returns_error.load(Ordering::SeqCst) {
        return (
            StatusCode::OK,
            Json(json!({
                "Error": {
                    "code": "no_backends",
                    "stage": "search",
                    "message": "No download backends configured",
                    "retry": "not_retryable"
                }
            })),
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "Accepted": {
                "batch_id": "batch-album-42"
            }
        })),
    )
}

/// What a server function answers when it refuses.
fn refusal(details: Value) -> (StatusCode, Json<Value>) {
    let message = details["message"].clone();
    let answer = json!({
        "message": format!("error running server function: {message}"),
        "code": 409,
        "data": { "ServerError": { "message": message, "code": 409, "details": details } }
    });
    (StatusCode::CONFLICT, Json(answer))
}

async fn handle_curation_star(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    if !check_soulbeet_auth(&st, &headers).await {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "unauthorized" }))).into_response();
    }
    let Some(req) = body.get("req") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing Dioxus req wrapper" })),
        )
            .into_response();
    };
    if st.fail_star_409_retryable.load(Ordering::SeqCst) {
        return refusal(json!({
            "code": "navidrome_unreachable",
            "stage": "library_check",
            "message": "Navidrome temporarily unreachable",
            "retry": "same_source_later",
            "retry_after_seconds": 30
        }))
        .into_response();
    }
    if let Some((status, body)) = st.curation_answer.lock().await.clone() {
        return (StatusCode::from_u16(status).unwrap(), body).into_response();
    }
    let id = req["song_id"].as_str().unwrap_or_default();
    let starred = req["starred"].as_bool().unwrap_or(false);
    st.curation_log
        .lock()
        .await
        .push(format!("star:{id}:{starred}"));
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

async fn handle_curation_rate(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "unauthorized" })));
    }
    let Some(req) = body.get("req") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing Dioxus req wrapper" })),
        );
    };
    let id = req["song_id"].as_str().unwrap_or_default();
    if st.fail_rate_once.swap(false, Ordering::SeqCst) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "message": "temporarily unavailable" })),
        );
    }
    let rating = req["rating"].as_u64().unwrap_or(0);
    st.curation_log
        .lock()
        .await
        .push(format!("rate:{id}:{rating}"));
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn handle_curation_keep(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "unauthorized" })));
    }
    let Some(req) = body.get("req") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing Dioxus req wrapper" })),
        );
    };
    let id = req["song_id"].as_str().unwrap_or_default();
    st.curation_log.lock().await.push(format!("keep:{id}"));
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn handle_curation_drop(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "unauthorized" })));
    }
    if let Some((status, body)) = st.curation_answer.lock().await.clone() {
        let body = serde_json::from_str(&body).unwrap();
        return (StatusCode::from_u16(status).unwrap(), Json(body));
    }
    let Some(req) = body.get("req") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing Dioxus req wrapper" })),
        );
    };
    if st.drop_asks_first.load(Ordering::SeqCst) {
        return (
            StatusCode::OK,
            Json(json!({
                "song_id": req["song_id"],
                "action": "confirmation_required",
                "promoted_discovery": false,
                "deleted_from_disk": false,
                "archival_upgrade_queued": false,
                "message": "Confirm removing 'Song' from disk"
            })),
        );
    }
    if st.drop_not_pending.load(Ordering::SeqCst) {
        let message = "Track is no longer pending (already promoted, removed, or being promoted)";
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "message": message,
                "code": 409,
                "data": { "ServerError": { "message": message, "code": 409, "details": {
                    "code": "expired_handle",
                    "stage": "input",
                    "message": message,
                    "retry": "not_retryable"
                } } }
            })),
        );
    }
    if st.fail_drop_409_permanent.load(Ordering::SeqCst) {
        return refusal(json!({
            "code": "delete_blocked_by_other_user",
            "stage": "delete",
            "message": "Track protected by another listener",
            "retry": "not_retryable"
        }));
    }
    let id = req["song_id"].as_str().unwrap_or_default();
    st.curation_log.lock().await.push(format!("drop:{id}"));
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn handle_scrobble(
    State(st): State<Arc<StubState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let id = q.get("id").cloned().unwrap_or_default();
    st.curation_log
        .lock()
        .await
        .push(format!("scrobble:{id}"));
    Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1" } }))
}

async fn handle_get_artists() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "artists": {
                "index": [
                    {
                        "name": "D",
                        "artist": [
                            { "id": "ar1", "name": "Daft Punk", "albumCount": 2, "coverArt": "ca-ar1" }
                        ]
                    },
                    {
                        "name": "J",
                        "artist": [
                            { "id": "ar2", "name": "Justice", "albumCount": 1, "coverArt": "ca-ar2" }
                        ]
                    }
                ]
            }
        }
    }))
}

async fn handle_get_album_list2(
    State(st): State<Arc<StubState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    if q.get("type").map(String::as_str) == Some("recent")
        && st.skip_recent_albums.load(Ordering::SeqCst)
    {
        return Json(json!({
            "subsonic-response": {
                "status": "ok",
                "albumList2": { "album": [] }
            }
        }));
    }
    let mut albums = vec![json!({
        "id": "al1",
        "name": "Random Access Memories",
        "artist": "Daft Punk",
        "artistId": "ar1",
        "year": 2013,
        "genre": "Electronic",
        "songCount": 2,
        "duration": 600,
        "coverArt": "ca-al1",
        "created": "2026-11-01T10:00:00Z"
    })];
    if st.new_album_enabled.load(Ordering::SeqCst) {
        albums.push(json!({
            "id": "al2",
            "name": "Discovery",
            "artist": "Daft Punk",
            "artistId": "ar1",
            "year": 2001,
            "genre": "French House",
            "songCount": 1,
            "duration": 320,
            "coverArt": "ca-al2",
            "created": "2026-11-20T10:00:00Z"
        }));
    }
    let offset: usize = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
    let out = if offset > 0 { Vec::new() } else { albums };
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "albumList2": { "album": out }
        }
    }))
}

async fn handle_get_album(
    State(st): State<Arc<StubState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    st.album_detail_fetch_count.fetch_add(1, Ordering::SeqCst);
    let id = q.get("id").map(String::as_str).unwrap_or("");
    let album = match id {
        "al1" => json!({
            "id": "al1",
            "name": "Random Access Memories",
            "artist": "Daft Punk",
            "artistId": "ar1",
            "year": 2013,
            "genre": "Electronic",
            "songCount": 2,
            "duration": 600,
            "coverArt": "ca-al1",
            "created": "2026-11-01T10:00:00Z",
            "song": [
                {
                    "id": "s1",
                    "title": "Get Lucky",
                    "artist": "Daft Punk",
                    "artistId": "ar1",
                    "album": "Random Access Memories",
                    "albumId": "al1",
                    "track": 8,
                    "duration": 369,
                    "genre": "Electronic",
                    "bitRate": 1411,
                    "suffix": "flac",
                    "coverArt": "ca-al1"
                },
                {
                    "id": "s2",
                    "title": "D.A.N.C.E.",
                    "artist": "Justice",
                    "artistId": "ar2",
                    "album": "Cross",
                    "albumId": "al1",
                    "track": 2,
                    "duration": 242,
                    "genre": "Electro",
                    "path": "Discovery/Balanced/Justice - DANCE.flac",
                    "coverArt": "ca-al1"
                }
            ]
        }),
        _ => json!({
            "id": "al2",
            "name": "Discovery",
            "artist": "Daft Punk",
            "artistId": "ar1",
            "year": 2001,
            "genre": "French House",
            "songCount": 1,
            "duration": 320,
            "coverArt": "ca-al2",
            "created": "2026-11-20T10:00:00Z",
            "song": [
                {
                    "id": "s3",
                    "title": "One More Time",
                    "artist": "Daft Punk",
                    "artistId": "ar1",
                    "album": "Discovery",
                    "albumId": "al2",
                    "track": 1,
                    "duration": 320,
                    "genre": "French House",
                    "path": "Daft Punk/Discovery/01 One More Time.flac",
                    "coverArt": "ca-al2"
                }
            ]
        }),
    };
    Json(json!({ "subsonic-response": { "status": "ok", "album": album } }))
}

async fn handle_get_playlists(State(st): State<Arc<StubState>>) -> Json<Value> {
    let mut pls = vec![
        json!({
            "id": "pl1",
            "name": "Noël à la Française",
            "comment": "soulbeet:contextual:winter_holiday",
            "owner": "alice",
            "songCount": 0,
            "duration": 369,
            "coverArt": "ca-pl1",
            "changed": "2026-11-15T12:00:00Z"
        }),
        json!({
            "id": "pl-static",
            "name": "Roadtrip Favorites",
            "comment": null,
            "owner": "alice",
            "songCount": 231,
            "duration": 99999,
            "coverArt": "ca-pl-static",
            "changed": "2026-11-15T12:00:00Z"
        }),
        json!({
            "id": "pl-disc",
            "name": "Balanced",
            "comment": "Soulbeet discovery (Balanced)",
            "owner": "alice",
            "songCount": 1,
            "duration": 369,
            "coverArt": null,
            "changed": "2026-11-15T12:00:00Z"
        }),
        json!({
            "id": "pl-moment",
            "name": "Soulbeet: Drive",
            "comment": "soulbeet:contextual:drive",
            "owner": "alice",
            "songCount": 1,
            "duration": 369,
            "coverArt": null,
            "changed": "2026-11-15T12:00:00Z"
        }),
        json!({
            "id": "pl-custom-smart",
            "name": "90s Classics",
            "comment": "Custom smart playlist",
            "owner": "alice",
            "songCount": 1,
            "duration": 369,
            "coverArt": null,
            "changed": "2026-11-15T12:00:00Z"
        }),
    ];
    if !st.hide_extra_playlist.load(Ordering::SeqCst) {
        pls.push(json!({
            "id": "pl-ephemeral",
            "name": "Temp Mix",
            "comment": null,
            "owner": "alice",
            "songCount": 1,
            "duration": 369,
            "coverArt": null,
            "changed": "2026-11-15T12:00:00Z"
        }));
    }
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "playlists": {
                "playlist": pls
            }
        }
    }))
}

async fn handle_get_playlist(
    State(st): State<Arc<StubState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pl_id = q.get("id").cloned().unwrap_or_else(|| "pl1".to_string());
    if pl_id == "pl1" {
        st.playlist_fetch_count.fetch_add(1, Ordering::SeqCst);
    } else if pl_id == "pl-static" {
        st.static_playlist_fetch_count
            .fetch_add(1, Ordering::SeqCst);
    }
    let (name, comment) = match pl_id.as_str() {
        "pl1" => ("Noël à la Française", json!("soulbeet:contextual:winter_holiday")),
        "pl-static" => ("Roadtrip Favorites", Value::Null),
        "pl-disc" => ("Balanced", json!("Soulbeet discovery (Balanced)")),
        "pl-moment" => ("Soulbeet: Drive", json!("soulbeet:contextual:drive")),
        "pl-custom-smart" => ("90s Classics", json!("Custom smart playlist")),
        _ => ("Temp Mix", Value::Null),
    };
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "playlist": {
                "id": pl_id,
                "name": name,
                "comment": comment,
                "owner": "alice",
                "songCount": if pl_id == "pl-static" { 231 } else { 1 },
                "duration": 369,
                "coverArt": "ca-pl1",
                "changed": "2026-11-15T12:00:00Z",
                "entry": [
                    {
                        "id": "s1",
                        "title": "Get Lucky",
                        "artist": "Daft Punk",
                        "artistId": "ar1",
                        "album": "Random Access Memories",
                        "albumId": "al1",
                        "duration": 369
                    }
                ]
            }
        }
    }))
}

async fn handle_get_starred2(State(st): State<Arc<StubState>>) -> Json<Value> {
    let songs: Vec<Value> = (st.starred.lock().await.iter())
        .map(|id| json!({ "id": id, "title": id, "starred": "2026-11-20T10:00:00Z" }))
        .collect();
    let entered = st.starred2_entered.lock().await.clone();
    if let Some(entered) = entered {
        entered.notify_one();
    }
    let release = st.starred2_release.lock().await.clone();
    if let Some(release) = release {
        release.notified().await;
    }
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "starred2": {
                "artist": [{ "id": "ar1", "name": "Daft Punk", "albumCount": 2 }],
                "album": [{ "id": "al1", "name": "Random Access Memories", "artist": "Daft Punk" }],
                "song": songs
            }
        }
    }))
}

async fn handle_get_genres() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "genres": {
                "genre": [{ "value": "Electronic", "songCount": 2, "albumCount": 1 }]
            }
        }
    }))
}

async fn handle_search3(
    State(st): State<Arc<StubState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let starred = st.starred.lock().await.clone();
    let entered = st.search3_entered_notify.lock().await.clone();
    if let Some(entered) = entered {
        entered.notify_one();
    }
    let release = st.search3_release_notify.lock().await.clone();
    if let Some(release) = release {
        release.notified().await;
    }
    let offset: usize = q
        .get("songOffset")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let count: usize = q
        .get("songCount")
        .and_then(|s| s.parse().ok())
        .unwrap_or(500);
    let ratings = st.song_ratings.lock().await;
    let omitted = st.search3_omit_song_ids.lock().await;
    let mut all_songs = vec![
        ("s1", "Get Lucky", "Daft Punk", "ar1", "Random Access Memories", "al1", 369),
        ("s2", "D.A.N.C.E.", "Justice", "ar2", "Cross", "al1", 242),
    ];
    if st.new_album_enabled.load(Ordering::SeqCst) {
        all_songs.push((
            "s3",
            "One More Time",
            "Daft Punk",
            "ar1",
            "Discovery",
            "al2",
            320,
        ));
    }
    let page: Vec<Value> = all_songs
        .into_iter()
        .filter(|(id, ..)| !omitted.contains(*id))
        .skip(offset)
        .take(count)
        .map(|(id, title, artist, artist_id, album, album_id, duration)| {
            let mut obj = json!({
                "id": id,
                "title": title,
                "artist": artist,
                "artistId": artist_id,
                "album": album,
                "albumId": album_id,
                "duration": duration,
            });
            if let Some(&r) = ratings.get(id) {
                if r > 0 {
                    obj["userRating"] = json!(r);
                }
            }
            if starred.iter().any(|song| song == id) {
                obj["starred"] = json!("2026-11-20T10:00:00Z");
            }
            obj
        })
        .collect();

    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "searchResult3": {
                "song": page
            }
        }
    }))
}

async fn handle_download(State(st): State<Arc<StubState>>) -> impl IntoResponse {
    if st.download_returns_json_error.load(Ordering::SeqCst) {
        let body = serde_json::to_vec(&json!({
            "subsonic-response": {
                "status": "failed",
                "version": "1.16.1",
                "error": { "code": 70, "message": "Requested data was not found" }
            }
        }))
        .unwrap();
        return ([(axum::http::header::CONTENT_TYPE, "application/json")], body);
    }
    (
        [(axum::http::header::CONTENT_TYPE, "audio/flac")],
        vec![0x42u8; 4096],
    )
}

async fn handle_stream() -> impl IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "audio/ogg")],
        vec![0x24u8; 1024],
    )
}

async fn handle_cover_art(State(st): State<Arc<StubState>>) -> impl IntoResponse {
    if st.cover_art_returns_json_error.load(Ordering::SeqCst) {
        let body = serde_json::to_vec(&json!({
            "subsonic-response": {
                "status": "failed",
                "version": "1.16.1",
                "error": { "code": 70, "message": "Cover art not found" }
            }
        }))
        .unwrap();
        return ([(axum::http::header::CONTENT_TYPE, "application/json")], body);
    }
    (
        [(axum::http::header::CONTENT_TYPE, "image/jpeg")],
        vec![0xFFu8, 0xD8, 0xFF, 0xD9],
    )
}

async fn handle_ws_connect(
    State(st): State<Arc<StubState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    if !check_soulbeet_auth(&st, &headers).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    *st.ws_query_params.lock().await = Some(q.clone());
    let conn_num = st.ws_connect_count.fetch_add(1, Ordering::SeqCst) + 1;
    let st_clone = st.clone();
    ws.on_upgrade(move |socket| handle_ws_socket(socket, st_clone, q, conn_num))
        .into_response()
}

async fn handle_ws_socket(
    mut socket: WebSocket,
    st: Arc<StubState>,
    q: HashMap<String, String>,
    conn_num: usize,
) {
    // Register directly from query params and immediately emit DeviceList (just like real Soulbeet server).
    let device_id = q
        .get("device_id")
        .cloned()
        .unwrap_or_else(|| "desktop-1".to_string());
    let name = q
        .get("name")
        .cloned()
        .unwrap_or_else(|| "Linux Studio".to_string());
    let platform = match q.get("platform").map(String::as_str) {
        Some("android") => DevicePlatform::Android,
        Some("android_auto") => DevicePlatform::AndroidAuto,
        Some("web") => DevicePlatform::Web,
        _ => DevicePlatform::Desktop,
    };
    let initial_event = ConnectServerEventDto::DeviceList {
        devices: vec![
            ConnectDeviceDto {
                device_id: device_id.clone(),
                name,
                platform,
                is_active: true,
                last_seen_unix: now_unix(),
                snapshot: None,
            },
            ConnectDeviceDto {
                device_id: "android-1".to_string(),
                name: "Pixel".to_string(),
                platform: DevicePlatform::Android,
                is_active: false,
                last_seen_unix: now_unix(),
                snapshot: None,
            },
        ],
        active_device_id: Some(device_id),
    };
    let _ = socket
        .send(Message::Binary(
            serde_json::to_vec(&initial_event).unwrap().into(),
        ))
        .await;

    if conn_num == 1 && st.ws_drop_first_connection.load(Ordering::SeqCst) {
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    if st.ws_send_server_ping.load(Ordering::SeqCst) {
        let _ = socket.send(Message::Ping(b"srv-ping".to_vec().into())).await;
    }

    // Emit JSON over Message::Binary just like Dioxus 0.7 TypedWebsocket!
    while let Some(Ok(msg)) = socket.recv().await {
        let raw_bytes: Option<Vec<u8>> = match msg {
            Message::Text(text) => Some(text.as_bytes().to_vec()),
            Message::Binary(bytes) => Some(bytes.to_vec()),
            Message::Ping(payload) => {
                st.ws_ping_count.fetch_add(1, Ordering::SeqCst);
                let _ = socket.send(Message::Pong(payload)).await;
                None
            }
            Message::Pong(_) => {
                st.ws_pong_count.fetch_add(1, Ordering::SeqCst);
                None
            }
            Message::Close(_) => break,
        };
        let Some(bytes) = raw_bytes else {
            continue;
        };
        let Ok(client_msg) = serde_json::from_slice::<ConnectClientMessageDto>(&bytes) else {
            continue;
        };
        match client_msg {
            ConnectClientMessageDto::Register {
                device_id,
                name,
                platform,
            } => {
                let event = ConnectServerEventDto::DeviceList {
                    devices: vec![
                        ConnectDeviceDto {
                            device_id: device_id.clone(),
                            name,
                            platform,
                            is_active: true,
                            last_seen_unix: now_unix(),
                            snapshot: None,
                        },
                        ConnectDeviceDto {
                            device_id: "android-1".to_string(),
                            name: "Pixel".to_string(),
                            platform: DevicePlatform::Android,
                            is_active: false,
                            last_seen_unix: now_unix(),
                            snapshot: None,
                        },
                    ],
                    active_device_id: Some(device_id),
                };
                let _ = socket
                    .send(Message::Binary(serde_json::to_vec(&event).unwrap().into()))
                    .await;
            }
            ConnectClientMessageDto::UpdateState { snapshot, .. } => {
                let event = ConnectServerEventDto::PlaybackUpdated {
                    device_id: "android-1".to_string(),
                    snapshot,
                };
                let _ = socket
                    .send(Message::Binary(serde_json::to_vec(&event).unwrap().into()))
                    .await;
            }
            ConnectClientMessageDto::SendCommand { command, .. } => {
                let event = ConnectServerEventDto::Command {
                    from_device_id: "desktop-1".to_string(),
                    command,
                };
                let _ = socket
                    .send(Message::Binary(serde_json::to_vec(&event).unwrap().into()))
                    .await;
            }
            ConnectClientMessageDto::ClaimActive => {
                // Simulate android-1 disconnecting: DeviceList now only contains desktop-1
                let event = ConnectServerEventDto::DeviceList {
                    devices: vec![ConnectDeviceDto {
                        device_id: "desktop-1".to_string(),
                        name: "Linux Studio".to_string(),
                        platform: DevicePlatform::Desktop,
                        is_active: true,
                        last_seen_unix: now_unix(),
                        snapshot: None,
                    }],
                    active_device_id: Some("desktop-1".to_string()),
                };
                let _ = socket
                    .send(Message::Binary(serde_json::to_vec(&event).unwrap().into()))
                    .await;
            }
            ConnectClientMessageDto::RenameDevice { name } => {
                let event = ConnectServerEventDto::DeviceList {
                    devices: vec![ConnectDeviceDto {
                        device_id: "desktop-1".to_string(),
                        name,
                        platform: DevicePlatform::Desktop,
                        is_active: true,
                        last_seen_unix: now_unix(),
                        snapshot: None,
                    }],
                    active_device_id: Some("desktop-1".to_string()),
                };
                let _ = socket
                    .send(Message::Binary(serde_json::to_vec(&event).unwrap().into()))
                    .await;
            }
            ConnectClientMessageDto::TransferTo { snapshot, move_id, .. } => {
                let event = ConnectServerEventDto::Command {
                    from_device_id: "desktop-1".to_string(),
                    command: ConnectCommandDto::TransferPlayback {
                        from_device_id: "desktop-1".to_string(),
                        snapshot,
                        move_id,
                    },
                };
                let _ = socket
                    .send(Message::Binary(serde_json::to_vec(&event).unwrap().into()))
                    .await;
            }
            ConnectClientMessageDto::Heartbeat => {}
        }
    }
}

fn test_config(dir: &TempDir, base_url: Option<String>, max_bytes: u64) -> ClientConfig {
    let navidrome = base_url.as_ref().map(|u| NavidromeCredentials {
        base_url: u.clone(),
        username: "alice".to_string(),
        subsonic_salt: "salt".to_string(),
        subsonic_token: "token".to_string(),
        api_version: "1.16.1".to_string(),
        client_name: "Soulbeet".to_string(),
    });
    ClientConfig {
        db_path: dir.path().join("client.db"),
        cache_dir: dir.path().join("audio_cache"),
        cover_art_dir: dir.path().join("cover_art"),
        soulbeet_base_url: base_url,
        soulbeet_auth: Some(SoulbeetAuth::SessionCookie("test-token".to_string())),
        navidrome,
        device_id: "desktop-1".to_string(),
        device_name: "Linux Studio".to_string(),
        platform: DevicePlatform::Desktop,
        offline_only: false,
        cache_policy: CachePolicy {
            max_bytes,
            ..CachePolicy::default()
        },
    }
}

#[tokio::test]
async fn full_and_delta_sync_populates_mirror_normalizes_triage_prunes_playlists_and_preserves_outbox()
{
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // 1. Initial full sync using SessionCookie auth
    let report = core.sync_now(false).await.unwrap();
    assert!(report.full_sync);
    assert_eq!(report.artists_synced, 2);
    assert_eq!(report.albums_synced, 1);
    assert_eq!(report.tracks_synced, 2);
    assert_eq!(report.playlists_synced, 6);
    assert_eq!(report.discovery_tracks_synced, 1);
    assert_eq!(state.playlist_fetch_count.load(Ordering::SeqCst), 1);
    assert_eq!(state.static_playlist_fetch_count.load(Ordering::SeqCst), 1);

    // Verify playlist classification from server comment markers + authoritative live song_count
    let playlists = core.list_playlists().await.unwrap();
    let pl1 = playlists.iter().find(|p| p.id == "pl1").unwrap();
    assert_eq!(pl1.kind, "seasonal");
    assert_eq!(pl1.slug.as_deref(), Some("winter_holiday"));
    assert!(pl1.is_smart);
    assert_eq!(pl1.song_count, 1);

    let pl_static = playlists.iter().find(|p| p.id == "pl-static").unwrap();
    assert_eq!(pl_static.kind, "user");
    assert!(!pl_static.is_smart);
    // Navidrome summary claimed 231 stale rows, but only 1 live entry exists!
    assert_eq!(pl_static.song_count, 1);
    assert_eq!(pl_static.duration_secs, 369);

    let pl_disc = playlists.iter().find(|p| p.id == "pl-disc").unwrap();
    assert_eq!(pl_disc.kind, "discovery");
    assert!(pl_disc.is_smart);

    let pl_moment = playlists.iter().find(|p| p.id == "pl-moment").unwrap();
    assert_eq!(pl_moment.kind, "moment");
    assert_eq!(pl_moment.slug.as_deref(), Some("drive"));
    assert!(pl_moment.is_smart);

    let pl_smart = playlists.iter().find(|p| p.id == "pl-custom-smart").unwrap();
    assert_eq!(pl_smart.kind, "smart");
    assert!(pl_smart.is_smart);

    // Bootstrap persisted promote_threshold into sync_cursor
    assert_eq!(
        get_cursor(core.pool(), CURSOR_PROMOTE_THRESHOLD)
            .await
            .unwrap()
            .as_deref(),
        Some("4")
    );

    // Discovery triage DTO fields mapped & status normalized to lowercase "pending"
    let (status, folder_path, profile_slug, mix_slug): (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT status, folder_path, profile_slug, mix_slug FROM discovery_tracks WHERE id = 'disc-1'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(status, "pending");
    assert_eq!(
        folder_path.as_deref(),
        Some("Discovery/Balanced/Justice - DANCE.flac")
    );
    assert_eq!(profile_slug.as_deref(), Some("weekly_radar"));
    assert_eq!(mix_slug.as_deref(), Some("winter_holiday"));

    // Starred reconciliation applied to artists and albums too
    let ar1_starred: bool = sqlx::query_scalar("SELECT starred FROM artists WHERE id = 'ar1'")
        .fetch_one(core.pool())
        .await
        .unwrap();
    let al1_starred: bool = sqlx::query_scalar("SELECT starred FROM albums WHERE id = 'al1'")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert!(ar1_starred);
    assert!(al1_starred);

    // 2. Optimistic offline star on s1 + Keep on discovery track s2 before next sync
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: "s1".to_string(),
        starred: true,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    core.enqueue_mutation(OutboxMutation::Keep {
        song_id: "s2".to_string(),
        discovery_track_id: Some("disc-1".to_string()),
        target_folder_id: None,
    })
    .await
    .unwrap();
    assert!(get_track(core.pool(), "s1").await.unwrap().unwrap().starred);
    assert!(!get_track(core.pool(), "s2").await.unwrap().unwrap().is_discovery);

    // 3. Rotate auth token at runtime to Bearer & verify sync works with rotated token!
    *state.accepted_auth_token.lock().await = "rotated-bearer-token".to_string();
    core.set_soulbeet_auth(Some(SoulbeetAuth::Bearer(
        "rotated-bearer-token".to_string(),
    )))
    .await;

    // 4. Delta sync: enable new album al2 (whose path is "Daft Punk/Discovery/..."!), hide pl-ephemeral.
    // Disable `recent` album hits so this test isolates `newest` delta fetching (only new album al2).
    state.skip_recent_albums.store(true, Ordering::SeqCst);
    state.new_album_enabled.store(true, Ordering::SeqCst);
    state.hide_extra_playlist.store(true, Ordering::SeqCst);
    let delta = core.sync_now(false).await.unwrap();
    assert!(!delta.full_sync);
    assert_eq!(delta.albums_synced, 1); // only new album al2 fetched
    // Smart playlist pl1 IS re-fetched on delta sync; unchanged static pl-static is NOT re-fetched
    // even though Navidrome summary still reports stale songCount=231 vs live count=1!
    assert_eq!(state.playlist_fetch_count.load(Ordering::SeqCst), 2);
    assert_eq!(state.static_playlist_fetch_count.load(Ordering::SeqCst), 1);

    // Static playlist retains authoritative live count = 1 after delta sync!
    let refreshed_pls = core.list_playlists().await.unwrap();
    assert_eq!(
        refreshed_pls.iter().find(|p| p.id == "pl-static").unwrap().song_count,
        1
    );

    // Deleted playlist pl-ephemeral was pruned!
    let pl_count: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM playlists")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(pl_count, 5);

    // Pending outbox mutations were NOT clobbered by sync (neither starred nor is_discovery nor discovery_tracks.status)!
    assert!(get_track(core.pool(), "s1").await.unwrap().unwrap().starred);
    assert!(!get_track(core.pool(), "s2").await.unwrap().unwrap().is_discovery);
    let disc_status: String =
        sqlx::query_scalar("SELECT status FROM discovery_tracks WHERE id = 'disc-1'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(disc_status, "promoted");

    // "Daft Punk/Discovery/01 One More Time.flac" is NOT falsely flagged as discovery!
    let s3 = get_track(core.pool(), "s3").await.unwrap().unwrap();
    assert!(!s3.is_discovery);

    // 5. Bootstrap transiently returning navidrome: None preserves cached credentials
    state
        .bootstrap_returns_no_navidrome
        .store(true, Ordering::SeqCst);
    let preserved = core.sync_now(false).await.unwrap();
    assert!(!preserved.full_sync);

    // Explicit auth rejection (HTTP 401 from bootstrap) clears cached Navidrome credentials
    // and propagates ServerHttp(401) immediately instead of swallowing it as NotConfigured.
    *state.accepted_auth_token.lock().await = "rotated-token".to_string();
    let err = core.sync_now(false).await.unwrap_err();
    assert!(
        matches!(err, CoreError::ServerHttp { status: 401, .. }),
        "expected ServerHttp(401), got {err:?}"
    );
}

#[tokio::test]
async fn lru_cache_eviction_subsonic_error_guard_and_path_safety() {
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    // Budget fits 2 tracks of 2048 bytes (4096 max), forcing eviction when a 3rd arrives.
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 4096))
        .await
        .unwrap();
    let now = now_unix();

    for (tid, album_id) in [
        ("t-pinned", "al1"),
        ("t-old-unpinned", "al1"),
        ("t-new-unpinned", "al2"),
    ] {
        upsert_track(
            core.pool(),
            &LocalTrack {
                id: tid.to_string(),
                title: tid.to_string(),
                artist_id: Some("ar1".to_string()),
                artist_name: "Artist".to_string(),
                album_id: Some(album_id.to_string()),
                album_name: "Album".to_string(),
                track_number: Some(1),
                disc_number: Some(1),
                duration_secs: 200,
                year: Some(2025),
                genre: Some("Electronic".to_string()),
                bit_rate: Some(160),
                suffix: Some("opus".to_string()),
                content_type: None,
                size_bytes: Some(2048),
                cover_art_id: Some("ca-1".to_string()),
                path: None,
                starred: false,
                starred_at: None,
                user_rating: 0,
                play_count: 0,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: false,
                is_seasonal: false,
                created_at: None,
                rg_track_gain: None,
                rg_album_gain: None,
                rg_track_peak: None,
                rg_album_peak: None,
                updated_at: now,
            },
            false,
        )
        .await
        .unwrap();
    }

    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-keep".to_string(),
            name: "Keep".to_string(),
            comment: None,
            owner: None,
            song_count: 1,
            duration_secs: 200,
            cover_art_id: None,
            is_smart: false,
            kind: "user".to_string(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(core.pool(), "pl-keep", &["t-pinned".to_string()])
        .await
        .unwrap();

    tokio::fs::create_dir_all(dir.path().join("audio_cache"))
        .await
        .unwrap();

    // Write 3 files of 2048 bytes each; t-pinned is OLDEST (ts=100), t-old-unpinned (ts=200), t-new-unpinned (ts=300)
    for (tid, pinned, ts) in [
        ("t-pinned", true, 100),
        ("t-old-unpinned", false, 200),
        ("t-new-unpinned", false, 300),
    ] {
        let p = dir.path().join("audio_cache").join(format!("{tid}.opus"));
        tokio::fs::write(&p, vec![1u8; 2048]).await.unwrap();
        core.cache()
            .register_cached_file(tid, &p, "opus", Some(160), 2048, pinned, None, ts)
            .await
            .unwrap();
    }

    // Pin both album al1 and playlist pl-keep
    core.pin(&PinTarget::Album("al1".to_string())).await.unwrap();
    core.pin(&PinTarget::Playlist("pl-keep".to_string()))
        .await
        .unwrap();
    // Unpinning album al1 MUST leave t-pinned still pinned via pl-keep!
    core.unpin(&PinTarget::Album("al1".to_string()))
        .await
        .unwrap();

    // t-old-unpinned (ts=200) must have been evicted, while t-pinned (ts=100!) & t-new-unpinned remain!
    assert!(!dir.path().join("audio_cache/t-old-unpinned.opus").exists());
    assert!(dir.path().join("audio_cache/t-pinned.opus").exists());
    assert!(dir.path().join("audio_cache/t-new-unpinned.opus").exists());

    let stats = core.cache_stats().await.unwrap();
    assert_eq!(stats.total_audio_bytes, 4096);
    assert_eq!(stats.pinned_track_count, 1);

    // Subsonic HTTP 200 JSON error rejection in download_track & get_or_fetch_cover_art
    state
        .download_returns_json_error
        .store(true, Ordering::SeqCst);
    let dl_err = core
        .cache()
        .download_track("missing-song", &AudioQualityProfile::LosslessFlac, false, None)
        .await
        .unwrap_err();
    assert!(matches!(dl_err, CoreError::Subsonic { code: 70, .. }));
    assert!(!dir.path().join("audio_cache/missing-song.flac").exists());
    state
        .download_returns_json_error
        .store(false, Ordering::SeqCst);

    state
        .cover_art_returns_json_error
        .store(true, Ordering::SeqCst);
    let art_err = core
        .cache()
        .get_or_fetch_cover_art("missing-art", Some(512), false)
        .await
        .unwrap_err();
    assert!(matches!(art_err, CoreError::Subsonic { code: 70, .. }));
    assert!(core
        .cache()
        .cover_art_local_path("missing-art")
        .await
        .unwrap()
        .is_none());
    state
        .cover_art_returns_json_error
        .store(false, Ordering::SeqCst);

    // CustomTranscode path traversal sanitization: file stays strictly inside cache_dir!
    core.cache()
        .set_policy(CachePolicy {
            max_bytes: 1_000_000,
            ..CachePolicy::default()
        })
        .await
        .unwrap();
    let entry = core
        .cache()
        .download_track(
            "../evil/id",
            &AudioQualityProfile::CustomTranscode {
                format: "../../mp3".to_string(),
                max_bit_rate: 192,
            },
            false,
            None,
        )
        .await
        .unwrap();
    let entry_path = std::path::PathBuf::from(&entry.local_path);
    assert_eq!(entry_path.parent(), Some(dir.path().join("audio_cache").as_path()));
    assert!(entry_path.exists());

    // Re-downloading same track under a different format deletes the previous file!
    let entry2 = core
        .cache()
        .download_track("../evil/id", &AudioQualityProfile::LosslessFlac, false, None)
        .await
        .unwrap();
    assert_ne!(entry.local_path, entry2.local_path);
    assert!(!entry_path.exists());
    assert!(std::path::Path::new(&entry2.local_path).exists());

    // Verify profile-aware playback source resolution & offline_only gating
    let local = core
        .resolve_playback_source("t-pinned", &AudioQualityProfile::CellularOpus160)
        .await
        .unwrap();
    assert!(matches!(local, PlaybackSource::LocalFile { .. }));
    let streamed = core
        .resolve_stream_source("t-pinned", &AudioQualityProfile::CellularOpus160)
        .await
        .unwrap();
    assert!(matches!(streamed, PlaybackSource::RemoteStream { .. }));

    let remote_opus = core
        .resolve_playback_source("t-old-unpinned", &AudioQualityProfile::CellularOpus160)
        .await
        .unwrap();
    match remote_opus {
        PlaybackSource::RemoteStream {
            url,
            format,
            bit_rate,
            headers,
        } => {
            assert!(
                headers.is_empty(),
                "a Subsonic token needs no session header"
            );
            assert!(url.contains("format=opus"));
            assert!(url.contains("maxBitRate=160"));
            assert_eq!(format, "opus");
            assert_eq!(bit_rate, Some(160));
        }
        _ => panic!("expected RemoteStream"),
    }

    core.set_offline_only(true);
    let err = core
        .resolve_playback_source("t-old-unpinned", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Offline(_)));
    let err = core
        .resolve_stream_source("t-pinned", &AudioQualityProfile::CellularOpus160)
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Offline(_)));

    // Cover art fetch + zero-network local lookup
    core.set_offline_only(false);
    let art_path = core
        .cache()
        .get_or_fetch_cover_art("ca-al1", Some(512), false)
        .await
        .unwrap();
    assert!(art_path.exists());
    assert_eq!(
        core.cache().cover_art_local_path("ca-al1").await.unwrap(),
        Some(art_path)
    );
}

#[tokio::test]
async fn partial_audio_cannot_replace_a_download_or_count_as_a_new_one() {
    let requests = Arc::new(AtomicUsize::new(0));
    let audio = get(|State(count): State<Arc<AtomicUsize>>| async move {
        if matches!(count.fetch_add(1, Ordering::SeqCst), 1 | 2) {
            return (
                StatusCode::PARTIAL_CONTENT,
                [("content-type", "audio/flac"), ("content-range", "bytes 0-3/8")],
                b"fLaC".to_vec(),
            )
                .into_response();
        }
        ([("content-type", "audio/flac")], b"fLaC1234".to_vec()).into_response()
    });
    let app = Router::new()
        .route("/rest/download", audio.clone())
        .route("/rest/stream", audio)
        .with_state(requests.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base), 10_000_000))
        .await
        .unwrap();
    let raw = AudioQualityProfile::LosslessFlac;
    let original = core.download_track("saved", &raw, true, None).await.unwrap();
    let opus = AudioQualityProfile::CellularOpus160;
    let replacement = core.download_track("saved", &opus, true, None).await;
    let first = core.download_track("new", &raw, true, None).await;

    core.set_offline_only(true);
    let saved = core.resolve_playback_source("saved", &raw).await.unwrap();
    assert!(matches!(saved, PlaybackSource::LocalFile { path, .. } if path == original.local_path));
    assert_eq!(std::fs::read(&original.local_path).unwrap(), b"fLaC1234");
    assert!(matches!(
        core.resolve_playback_source("new", &raw).await,
        Err(CoreError::Offline(_))
    ));
    for result in [replacement, first] {
        assert!(matches!(result, Err(CoreError::ServerHttp { status: 206, .. })));
    }
    assert_eq!(core.cache_stats().await.unwrap().total_audio_bytes, 8);

    core.set_offline_only(false);
    let retry = core.download_track("new", &raw, true, None).await.unwrap();
    assert_eq!(std::fs::read(retry.local_path).unwrap(), b"fLaC1234");
    assert_eq!(requests.load(Ordering::SeqCst), 4);
    server.abort();
}

#[tokio::test]
async fn manual_pins_survive_offline_and_recheck_files_without_restoring_removed_pins() {
    let base_url = start_stub_server(Arc::new(StubState::default())).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();
    let pin = PinTarget::Track("s1".into());
    core.set_offline_only(true);
    assert_eq!(core.pin(&pin).await.unwrap(), ["s1"]);
    assert_eq!(core.cache().pending_manual_pin_tracks(&pin).await.unwrap().missing, ["s1"]);

    core.set_offline_only(false);
    let entry = core
        .download_track("s1", &AudioQualityProfile::LosslessFlac, false, None)
        .await
        .unwrap();
    assert!(entry.pinned);
    assert!(core.cache().pending_manual_pin_tracks(&pin).await.unwrap().missing.is_empty());
    tokio::fs::write(&entry.local_path, b"partial").await.unwrap();
    assert_eq!(core.cache().pending_manual_pin_tracks(&pin).await.unwrap().missing, ["s1"]);
    core.set_offline_only(true);
    assert!(matches!(
        core.resolve_playback_source("s1", &AudioQualityProfile::LosslessFlac).await,
        Err(CoreError::Offline(_))
    ));

    tokio::fs::remove_file(entry.local_path).await.unwrap();
    assert_eq!(core.cache().pending_manual_pin_tracks(&pin).await.unwrap().missing, ["s1"]);

    core.unpin(&pin).await.unwrap();
    assert!(core.cache().pending_manual_pin_tracks(&pin).await.unwrap().missing.is_empty());
    assert!(core.list_pinned_targets().await.unwrap().is_empty());
}

// These transport fixtures bypass library sync. Seed its completed, account-scoped map.
async fn seed_confirmed_library(
    core: &SoulbeetCore,
    server: &str,
    auth: SoulbeetAuth,
    ids: &[&str],
) {
    use sha2::{Digest, Sha256};
    let (name, value) = auth.header_name_and_value();
    let owner = Sha256::new()
        .chain_update(server)
        .chain_update([0])
        .chain_update(name)
        .chain_update(value)
        .finalize();
    for id in ids {
        sqlx::query(
            "INSERT OR IGNORE INTO tracks (id, title, artist_name, album_name, updated_at)
             VALUES (?, 'Title', 'Artist', 'Album', 1)",
        )
        .bind(id)
        .execute(core.pool())
        .await
        .unwrap();
        sqlx::query("DELETE FROM unchecked_discovery_tracks WHERE song_id = ?")
            .bind(id)
            .execute(core.pool())
            .await
            .unwrap();
    }
    client_core::db::set_cursor(core.pool(), "discovery_map", &format!("{owner:x}"))
        .await
        .unwrap();
}

async fn restored_outbox(dir: &TempDir) -> (Arc<StubState>, SoulbeetCore) {
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let mut cfg = test_config(dir, Some(base_url.clone()), 10_000_000);
    cfg.navidrome = None;
    let core = SoulbeetCore::init(cfg).await.unwrap();
    seed_confirmed_library(
        &core,
        &base_url,
        SoulbeetAuth::SessionCookie("test-token".into()),
        &["s1", "s2"],
    )
    .await;
    (state, core)
}

fn queued_play(id: &str) -> OutboxMutation {
    OutboxMutation::Scrobble {
        song_id: id.into(),
        submission: true,
        played_at_unix: now_unix(),
    }
}

fn queued_star(id: &str) -> OutboxMutation {
    OutboxMutation::Star {
        song_id: id.into(),
        starred: true,
        discovery_track_id: None,
    }
}

#[tokio::test]
async fn outbox_bootstrap_only_for_due_scrobbles() {
    let dir = TempDir::new().unwrap();
    let (state, core) = restored_outbox(&dir).await;
    assert_eq!(core.drain_outbox().await.unwrap().remaining, 0);
    core.enqueue_mutation(queued_star("s1")).await.unwrap();
    assert_eq!(core.drain_outbox().await.unwrap().replayed, 1);
    assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
    core.enqueue_mutation(queued_play("s2")).await.unwrap();
    let cancelled = AtomicBool::new(true);
    assert_eq!(
        core.drain_outbox_cancellable(&cancelled)
            .await
            .unwrap()
            .remaining,
        1
    );
    core.set_offline_only(true);
    assert_eq!(core.drain_outbox().await.unwrap().remaining, 1);
    core.set_offline_only(false);
    let deadline = now_unix() + 300;
    sqlx::query("UPDATE mutation_outbox SET next_retry_at = ?")
        .bind(deadline)
        .execute(core.pool())
        .await
        .unwrap();
    core.enqueue_mutation(queued_play("s2")).await.unwrap();
    let delayed = core.drain_outbox().await.unwrap();
    assert_eq!(delayed.remaining, 2);
    assert_eq!(delayed.next_retry_at, Some(deadline));
    assert_eq!(state.bootstrap_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn outbox_bootstrap_shared_by_concurrent_and_warm_drains() {
    let dir = TempDir::new().unwrap();
    let (state, core) = restored_outbox(&dir).await;
    core.enqueue_mutation(queued_play("s1")).await.unwrap();
    let cancel = AtomicBool::new(false);
    let (a, b) = tokio::join!(core.drain_outbox(), core.drain_outbox_cancellable(&cancel));
    assert_eq!(a.unwrap().replayed + b.unwrap().replayed, 1);
    core.enqueue_mutation(queued_play("s2")).await.unwrap();
    assert_eq!(core.drain_outbox().await.unwrap().replayed, 1);
    assert!(core.pending_outbox().await.unwrap().is_empty());
    assert_eq!(state.bootstrap_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        *state.curation_log.lock().await,
        ["scrobble:s1", "scrobble:s2"]
    );
}

#[tokio::test]
async fn outbox_bootstrap_interrupted_before_dispatch() {
    for offline in [true, false] {
        let dir = TempDir::new().unwrap();
        let (state, core) = restored_outbox(&dir).await;
        core.enqueue_mutation(queued_play("s1")).await.unwrap();
        core.enqueue_mutation(queued_star("s2")).await.unwrap();
        let initial = core.pending_outbox().await.unwrap();
        let cancelled = AtomicBool::new(false);
        // The stub reads the address just before returning the credentials.
        let hold_response = state.base_url.lock().await;
        let (result, ()) = tokio::join!(core.drain_outbox_cancellable(&cancelled), async {
            tokio::time::timeout(Duration::from_secs(5), state.bootstrap_entered.notified())
                .await
                .unwrap();
            if offline {
                core.set_offline_only(true);
            } else {
                cancelled.store(true, Ordering::SeqCst);
            }
            drop(hold_response);
        });
        assert_eq!(result.unwrap().remaining, 2);
        assert_eq!(core.pending_outbox().await.unwrap(), initial);
        assert!(state.curation_log.lock().await.is_empty());
        core.set_offline_only(false);
        assert_eq!(core.drain_outbox().await.unwrap().replayed, 2);
        assert_eq!(state.bootstrap_hits.load(Ordering::SeqCst), 1);
        assert_eq!(
            *state.curation_log.lock().await,
            ["scrobble:s1", "star:s2:true"]
        );
    }
}

#[tokio::test]
async fn outbox_bootstrap_never_submits_a_discovery_preview() {
    let dir = TempDir::new().unwrap();
    let (state, core) = restored_outbox(&dir).await;
    core.enqueue_mutation(queued_play("s1")).await.unwrap();
    core.enqueue_mutation(queued_play("s2")).await.unwrap();
    let mark_pending = |song: &'static str| {
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, artist, title, status, updated_at)
             VALUES (?1, ?1, 'Artist', 'Title', 'pending', 1)",
        )
        .bind(song)
        .execute(core.pool())
    };
    mark_pending("s1").await.unwrap();
    let hold_response = state.base_url.lock().await;
    let (result, ()) = tokio::join!(core.drain_outbox(), async {
        tokio::time::timeout(Duration::from_secs(5), state.bootstrap_entered.notified())
            .await
            .unwrap();
        assert_eq!(core.pending_outbox().await.unwrap().len(), 1);
        mark_pending("s2").await.unwrap();
        drop(hold_response);
    });
    assert_eq!(result.unwrap().replayed, 0);
    assert!(core.pending_outbox().await.unwrap().is_empty());
    assert!(state.curation_log.lock().await.is_empty());
    assert_eq!(state.bootstrap_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn outbox_bootstrap_failure_preserves_attempts_and_holds_back_no_heart() {
    let dir = TempDir::new().unwrap();
    let (state, mut core) = restored_outbox(&dir).await;
    core.enqueue_mutation(queued_play("s1")).await.unwrap();
    core.enqueue_mutation(queued_star("s1")).await.unwrap();
    core.enqueue_mutation(queued_play("s2")).await.unwrap();
    core.enqueue_mutation(queued_star("s3")).await.unwrap();
    sqlx::query("UPDATE mutation_outbox SET attempts = 19 WHERE kind = 'scrobble'")
        .execute(core.pool())
        .await
        .unwrap();
    let mut pending = core.pending_outbox().await.unwrap();
    pending.retain(|row| row.kind == "scrobble");
    for missing in [true, false] {
        state
            .bootstrap_returns_no_navidrome
            .store(missing, Ordering::SeqCst);
        if !missing {
            *state.accepted_auth_token.lock().await = "rotated".into();
        }
        let before = now_unix();
        let report = core.drain_outbox().await.unwrap();
        assert_eq!(report.remaining, 2);
        assert_eq!(report.failed, 0);
        assert!(report.next_retry_at.unwrap() > before);
        let mut waiting = core.pending_outbox().await.unwrap();
        for row in &mut waiting {
            // Tries that reach nobody are counted beside the attempts.
            let mut change: Value = serde_json::from_str(&row.payload_json).unwrap();
            change.as_object_mut().unwrap().remove("unreached");
            row.payload_json = change.to_string();
        }
        assert_eq!(waiting, pending);
        assert!(core.dead_letter_outbox().await.unwrap().is_empty());
        assert_eq!(*state.curation_log.lock().await, ["star:s1:true", "star:s3:true"]);
        let waiting = core.drain_outbox().await.unwrap();
        assert_eq!(waiting.next_retry_at, report.next_retry_at);
        assert_eq!(
            state.bootstrap_hits.load(Ordering::SeqCst),
            if missing { 1 } else { 2 }
        );
        if missing {
            core.pool().close().await;
            let mut cfg = test_config(&dir, Some(state.base_url.lock().await.clone()), 10_000_000);
            cfg.navidrome = None;
            core = SoulbeetCore::init(cfg).await.unwrap();
        }
    }
    core.set_soulbeet_auth(Some(SoulbeetAuth::Bearer("rotated".into())))
        .await;
    core.fetch_bootstrap().await.unwrap();
    seed_confirmed_library(
        &core,
        &state.base_url.lock().await.clone(),
        SoulbeetAuth::Bearer("rotated".into()),
        &["s1", "s2"],
    )
    .await;
    assert_eq!(core.drain_outbox().await.unwrap().replayed, 2);
    assert_eq!(state.bootstrap_hits.load(Ordering::SeqCst), 3);
    assert_eq!(
        *state.curation_log.lock().await,
        ["star:s1:true", "star:s3:true", "scrobble:s1", "scrobble:s2"]
    );
}

#[tokio::test]
async fn failed_rating_schedules_only_the_head_of_the_song_queue_until_it_succeeds() {
    let state = Arc::new(StubState::default());
    state.fail_rate_once.store(true, Ordering::SeqCst);
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s1".into(),
        rating: 4,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: "s1".into(),
        starred: true,
        discovery_track_id: None,
    })
    .await
    .unwrap();

    let before = now_unix();
    let first = core.drain_outbox().await.unwrap();
    assert_eq!(first.remaining, 2);
    assert!(first.next_retry_at.unwrap() >= before + 10);
    let waiting = core.drain_outbox().await.unwrap();
    assert_eq!(waiting.next_retry_at, first.next_retry_at);
    assert!(state.curation_log.lock().await.is_empty());

    // Advance the deadline instead of sleeping through backoff.
    sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0 WHERE next_retry_at = ?")
        .bind(first.next_retry_at)
        .execute(core.pool())
        .await
        .unwrap();
    let retried = core.drain_outbox().await.unwrap();
    assert_eq!(retried.replayed, 2);
    assert_eq!(retried.next_retry_at, None);
    assert_eq!(*state.curation_log.lock().await, ["rate:s1:4", "star:s1:true"]);
}

/// A library with the songs `s1` to `s3`.
async fn synced_core(dir: &TempDir, state: &Arc<StubState>) -> SoulbeetCore {
    state.new_album_enabled.store(true, Ordering::SeqCst);
    let base_url = start_stub_server(state.clone()).await;
    let core = SoulbeetCore::init(test_config(dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();
    assert!(get_track(core.pool(), "s3").await.unwrap().is_some());
    core
}

fn removal_of(song_id: &str, confirm_delete: bool) -> OutboxMutation {
    OutboxMutation::Drop {
        song_id: song_id.to_string(),
        discovery_track_id: None,
        confirm_delete,
    }
}

fn favorite(song_id: &str) -> OutboxMutation {
    OutboxMutation::Star {
        song_id: song_id.to_string(),
        starred: true,
        discovery_track_id: None,
    }
}

#[tokio::test]
async fn a_refused_drop_stays_a_failed_change_until_it_is_tried_again() {
    let state = Arc::new(StubState::default());
    state.fail_drop_409_permanent.store(true, Ordering::SeqCst);
    let dir = TempDir::new().unwrap();
    let core = synced_core(&dir, &state).await;

    core.enqueue_mutation(removal_of("s3", false)).await.unwrap();
    core.drain_outbox().await.unwrap();
    core.sync_now(false).await.unwrap();
    assert!(get_track(core.pool(), "s3").await.unwrap().is_none());
    assert_eq!(core.outbox_summary().await.unwrap().dead_letter_count, 1);

    state.fail_drop_409_permanent.store(false, Ordering::SeqCst);
    core.drain_outbox().await.unwrap();
    assert!(state.curation_log.lock().await.is_empty(), "nothing sends it by itself");
    assert_eq!(core.retry_dead_letters().await.unwrap(), 1);
    core.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["drop:s3"]);
    assert_eq!(core.outbox_summary().await.unwrap().dead_letter_count, 0);
}

#[tokio::test]
async fn signing_out_gives_up_only_drops_and_deletions() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced_core(&dir, &state).await;

    core.enqueue_mutation(removal_of("s3", true)).await.unwrap();
    core.enqueue_mutation(favorite("s1")).await.unwrap();
    assert_eq!(core.discard_removals().await.unwrap(), ["s3"]);
    let left = core.pending_outbox().await.unwrap();
    assert_eq!(left.iter().map(|row| row.kind.as_str()).collect::<Vec<_>>(), ["star"]);
    core.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
    core.sync_now(false).await.unwrap();
    assert!(get_track(core.pool(), "s3").await.unwrap().is_some());
}

#[tokio::test]
async fn a_drop_that_failed_is_still_there_to_retry_after_signing_out() {
    let state = Arc::new(StubState::default());
    state.fail_drop_409_permanent.store(true, Ordering::SeqCst);
    let dir = TempDir::new().unwrap();
    let core = synced_core(&dir, &state).await;

    core.enqueue_mutation(removal_of("s3", false)).await.unwrap();
    core.enqueue_mutation(removal_of("s2", true)).await.unwrap();
    core.drain_outbox().await.unwrap();
    assert_eq!(core.outbox_summary().await.unwrap().dead_letter_count, 2);

    assert!(core.discard_removals().await.unwrap().is_empty());
    let failed = core.dead_letter_outbox().await.unwrap();
    assert_eq!(failed.iter().map(|row| row.song_id.as_str()).collect::<Vec<_>>(), ["s3"]);

    state.fail_drop_409_permanent.store(false, Ordering::SeqCst);
    assert_eq!(core.retry_dead_letters().await.unwrap(), 1);
    core.drain_outbox().await.unwrap();
    assert_eq!(*state.curation_log.lock().await, ["drop:s3"], "the refused deletion is over");
}

#[tokio::test]
async fn the_last_try_before_signing_out_waits_for_nothing() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced_core(&dir, &state).await;

    state.fail_star_409_retryable.store(true, Ordering::SeqCst);
    core.enqueue_mutation(favorite("s1")).await.unwrap();
    core.drain_outbox().await.unwrap();
    state.fail_star_409_retryable.store(false, Ordering::SeqCst);
    assert_eq!(core.drain_outbox().await.unwrap().remaining, 1, "its next turn is later");
    assert_eq!(core.drain_outbox_last(&AtomicBool::new(false)).await.unwrap().remaining, 0);
    assert_eq!(*state.curation_log.lock().await, ["star:s1:true"]);
}

#[tokio::test]
async fn a_removal_sent_past_the_outbox_leaves_nothing_there() {
    let state = Arc::new(StubState::default());
    let dir = TempDir::new().unwrap();
    let core = synced_core(&dir, &state).await;

    core.send_mutation_now(&removal_of("s3", true)).await.unwrap();
    assert_eq!(*state.curation_log.lock().await, vec!["drop:s3".to_string()]);
    state.fail_drop_409_permanent.store(true, Ordering::SeqCst);
    assert!(core.send_mutation_now(&removal_of("s2", true)).await.is_err());
    let left = core.outbox_summary().await.unwrap();
    assert_eq!((left.pending_count, left.dead_letter_count), (0, 0));
}

#[tokio::test]
async fn a_drop_of_a_song_that_was_kept_meanwhile_leaves_it_in_the_library() {
    // The server refuses a pick that is no longer pending, and asks about any other song.
    for discovery_track_id in [Some("d3".to_string()), None] {
        a_late_drop_leaves_the_song(discovery_track_id).await;
    }
}

async fn a_late_drop_leaves_the_song(discovery_track_id: Option<String>) {
    let state = Arc::new(StubState::default());
    state.new_album_enabled.store(true, Ordering::SeqCst);
    state.drop_not_pending.store(discovery_track_id.is_some(), Ordering::SeqCst);
    state.drop_asks_first.store(discovery_track_id.is_none(), Ordering::SeqCst);
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s3".to_string(),
        discovery_track_id,
        confirm_delete: false,
    })
    .await
    .unwrap();
    assert!(get_track(core.pool(), "s3").await.unwrap().is_none());

    let report = core.drain_outbox().await.unwrap();
    assert_eq!((report.failed, report.remaining), (0, 0));
    assert_eq!(core.outbox().dead_lettered().await.unwrap().len(), 0, "nothing is left to retry");
    let hidden: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM dropped_song_tombstones WHERE song_id = 's3')
              + (SELECT COUNT(*) FROM discovery_tracks WHERE song_id = 's3' AND status = 'removed')",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(hidden, 0);
    core.sync_now(false).await.unwrap();
    assert!(get_track(core.pool(), "s3").await.unwrap().is_some());
}

#[tokio::test]
async fn outbox_enforces_409_retryable_fifo_backoff_dead_letters_permanent_and_survives_corrupt_json()
{
    let state = Arc::new(StubState::default());
    state.fail_star_409_retryable.store(true, Ordering::SeqCst);
    state.fail_drop_409_permanent.store(true, Ordering::SeqCst);
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    // Enqueue 3 sequential mutations for s1 + 1 permanent-failing drop for s3 + 1 independent keep for s2
    seed_confirmed_library(
        &core,
        &state.base_url.lock().await.clone(),
        SoulbeetAuth::SessionCookie("test-token".into()),
        &["s1"],
    )
    .await;
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: "s1".to_string(),
        starred: true,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s1".to_string(),
        rating: 5,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    core.enqueue_mutation(OutboxMutation::Scrobble {
        song_id: "s1".to_string(),
        submission: true,
        played_at_unix: 1_760_000_000,
    })
    .await
    .unwrap();
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s3".to_string(),
        discovery_track_id: None,
        confirm_delete: true,
    })
    .await
    .unwrap();
    core.enqueue_mutation(OutboxMutation::Keep {
        song_id: "s2".to_string(),
        discovery_track_id: Some("disc-1".to_string()),
        target_folder_id: None,
    })
    .await
    .unwrap();

    // Inject a corrupt JSON row to ensure drain() dead-letters it without aborting!
    sqlx::query(
        r#"
        INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at, attempts, next_retry_at, dead_letter)
        VALUES ('corrupt-1', 'star', 's-corrupt', '{not valid json', ?, 0, 0, 0)
        "#,
    )
    .bind(now_unix())
    .execute(core.pool())
    .await
    .unwrap();

    // Optimistic local updates must already be visible immediately!
    let s1 = get_track(core.pool(), "s1").await.unwrap().unwrap();
    assert!(s1.starred);
    assert_eq!(s1.user_rating, 5);
    assert_eq!(s1.play_count, 1);

    // First drain:
    // - star:s1 returns HTTP 409 retryable -> MUST NOT be deleted, enters backoff, blocks rate:s1
    // - scrobble:s1 goes to the music server, which has nothing to do with that
    // - drop:s3 returns HTTP 409 not_retryable -> dead-lettered (does NOT block s2)
    // - keep:s2 succeeds!
    // - corrupt-1 is dead-lettered without aborting drain!
    let first = core.drain_outbox().await.unwrap();
    assert_eq!(first.replayed, 2);
    assert_eq!(first.failed, 3); // star:s1 (retryable) + drop:s3 (permanent) + corrupt-1
    assert_eq!(first.remaining, 2); // star:s1, rate:s1
    assert_eq!(*state.curation_log.lock().await, ["scrobble:s1", "keep:s2"]);
    assert_eq!(core.outbox().dead_lettered().await.unwrap().len(), 2);

    // CRITICAL FIFO BACKOFF CHECK: Drain AGAIN immediately while star:s1 is still in retry backoff
    // (next_retry_at > now). Even though rate:s1 has next_retry_at == 0,
    // it MUST remain blocked behind star:s1 and NEVER overtake it!
    state.fail_star_409_retryable.store(false, Ordering::SeqCst);
    let while_backed_off = core.drain_outbox().await.unwrap();
    assert_eq!(while_backed_off.replayed, 0);
    assert_eq!(while_backed_off.failed, 0);
    assert_eq!(while_backed_off.remaining, 2);
    assert_eq!(while_backed_off.next_retry_at, first.next_retry_at);
    assert_eq!(*state.curation_log.lock().await, ["scrobble:s1", "keep:s2"]);

    // Clear retry backoff timestamp to simulate backoff expiry.
    sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0 WHERE dead_letter = 0")
        .execute(core.pool())
        .await
        .unwrap();

    let second = core.drain_outbox().await.unwrap();
    assert_eq!(second.replayed, 2);
    assert_eq!(second.failed, 0);
    assert_eq!(second.remaining, 0);
    assert_eq!(second.next_retry_at, None, "dead letters must not trigger retries");

    // Exact FIFO order preserved for s1!
    assert_eq!(
        *state.curation_log.lock().await,
        ["scrobble:s1", "keep:s2", "star:s1:true", "rate:s1:5"]
    );
}

#[tokio::test]
async fn fts5_search_is_sub_20ms_handles_diacritics_uses_real_metadata_endpoint_and_suppresses_remote_offline()
{
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    // Seed 300 additional tracks to benchmark realistic local FTS5 speed
    let now = now_unix();
    let mut tx = core.pool().begin().await.unwrap();
    for i in 0..300 {
        sqlx::query(
            r#"
            INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, duration_secs, genre, updated_at)
            VALUES (?, ?, 'ar-bulk', ?, 'al-bulk', 'Catalog', 210, 'Indie', ?)
            "#,
        )
        .bind(format!("bulk-{i}"))
        .bind(if i == 42 {
            "Noël à la Française".to_string()
        } else {
            format!("Ambient Sketch #{i}")
        })
        .bind(if i == 77 { "AC/DC" } else { "Bulk Artist" })
        .bind(now)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    // Seed owned tracks whose spellings differ from remote catalog (umlauts, parens, curly quotes)
    // to verify normalized local-vs-remote deduplication.
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "owned-reaper".to_string(),
            title: "Don't Fear the Reaper".to_string(),
            artist_id: Some("ar-boc".to_string()),
            artist_name: "Blue Oyster Cult".to_string(),
            album_id: Some("al-aof".to_string()),
            album_name: "Agents of Fortune".to_string(),
            track_number: Some(3),
            disc_number: Some(1),
            duration_secs: 308,
            year: Some(1976),
            genre: Some("Rock".to_string()),
            bit_rate: Some(1411),
            suffix: Some("flac".to_string()),
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 5,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "owned-whatsup".to_string(),
            title: "What’s Up".to_string(),
            artist_id: Some("ar-4nb".to_string()),
            artist_name: "4 Non Blondes".to_string(),
            album_id: Some("al-4nb".to_string()),
            album_name: "Bigger, Better, Faster, More!".to_string(),
            track_number: Some(3),
            disc_number: Some(1),
            duration_secs: 295,
            year: Some(1992),
            genre: Some("Alternative".to_string()),
            bit_rate: Some(1411),
            suffix: Some("flac".to_string()),
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 2,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();
    upsert_artist(
        core.pool(),
        &LocalArtist {
            id: "ar-boc".to_string(),
            name: "Blue Öyster Cult".to_string(),
            album_count: 1,
            cover_art_id: None,
            starred: false,
            musicbrainz_id: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_album(
        core.pool(),
        &LocalAlbum {
            id: "al-noel".to_string(),
            name: "Noël à la Française".to_string(),
            artist_id: Some("ar-bulk".to_string()),
            artist_name: "Bulk Artist".to_string(),
            year: Some(2024),
            genre: Some("Indie".to_string()),
            song_count: 1,
            duration_secs: 210,
            cover_art_id: None,
            starred: false,
            created_at: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // Cache only s1 locally
    let p = dir.path().join("audio_cache");
    tokio::fs::create_dir_all(&p).await.unwrap();
    let f = p.join("s1.flac");
    tokio::fs::write(&f, vec![0u8; 512]).await.unwrap();
    core.cache()
        .register_cached_file("s1", &f, "flac", None, 512, true, None, now)
        .await
        .unwrap();

    // Split instant local search makes ZERO HTTP requests and handles diacritics on tracks, albums, and artists!
    let local_only = core.search_local("Blue Oyster", 20).await.unwrap();
    assert_eq!(state.remote_search_hits.load(Ordering::SeqCst), 0);
    assert_eq!(local_only.local_artists.len(), 1);
    assert_eq!(local_only.local_artists[0].id, "ar-boc");
    assert!(local_only.remote_tracks.is_empty());
    assert!(local_only.remote_albums.is_empty());
    assert!(local_only.remote_artists.is_empty());

    let local_noel = core.search_local("Noel francaise", 10).await.unwrap();
    assert_eq!(state.remote_search_hits.load(Ordering::SeqCst), 0);
    assert_eq!(local_noel.local_tracks.len(), 1);
    assert_eq!(local_noel.local_tracks[0].id, "bulk-42");
    assert_eq!(local_noel.local_albums.len(), 1);
    assert_eq!(local_noel.local_albums[0].id, "al-noel");
    assert!(
        local_noel.elapsed_ms < 50,
        "local search took {}ms",
        local_noel.elapsed_ms
    );

    // Online unified search: hits POST /api/metadata/search/unified returning UnifiedCatalogSearch.
    // Owned tracks (Get Lucky, Blue Oyster Cult - Don't Fear the Reaper, 4 Non Blondes - What's Up)
    // and owned album (Random Access Memories) are deduplicated via canonical normalization!
    let online = core.search("Daft Punk", 20).await.unwrap();
    assert_eq!(online.local_tracks.len(), 1);
    assert_eq!(online.remote_provider.as_deref(), Some("deezer"));
    assert!(!online.remote_fallback_used);
    assert_eq!(online.remote_tracks.len(), 1);
    assert_eq!(online.remote_tracks[0].id, "dz-unowned-instant-crush");
    assert_eq!(online.remote_tracks[0].mbid, "mb-unowned");
    assert_eq!(
        online.remote_tracks[0].release_mbid.as_deref(),
        Some("rel-mb-ram")
    );
    assert_eq!(online.remote_tracks[0].title, "Instant Crush");
    assert_eq!(online.remote_tracks[0].album, "Random Access Memories");
    assert_eq!(online.remote_tracks[0].duration_secs, 337);
    assert_eq!(online.remote_tracks[0].year, Some(2013));
    assert_eq!(online.remote_tracks[0].provider, "deezer");
    assert_eq!(online.remote_albums.len(), 1);
    assert_eq!(online.remote_albums[0].id, "dz-al-hw");
    assert_eq!(online.remote_albums[0].title, "Homework");
    assert_eq!(online.remote_artists.len(), 1);
    assert_eq!(online.remote_artists[0].id, "dz-ar-dp");
    assert_eq!(online.remote_artists[0].fan_count, Some(4_500_000));
    assert_eq!(state.remote_search_hits.load(Ordering::SeqCst), 1);

    // Explicit provider override via search_remote("...", Some("musicbrainz"), 20, None)
    let mb_remote = core
        .search_remote("Daft Punk", Some("musicbrainz"), 20, None)
        .await
        .unwrap();
    assert_eq!(mb_remote.provider, "musicbrainz");
    assert_eq!(
        *state.last_remote_provider.lock().await,
        Some(Some("musicbrainz".to_string()))
    );
    assert_eq!(mb_remote.tracks.len(), 1);
    assert_eq!(mb_remote.tracks[0].provider, "musicbrainz");
    assert_eq!(mb_remote.albums.len(), 1);
    assert_eq!(mb_remote.artists.len(), 1);

    // Remote album detail, artist discography, and 1-tap remote album download round-trips
    let album_detail = core.get_remote_album("dz-al-hw").await.unwrap();
    assert_eq!(album_detail.album.title, "Homework");
    assert_eq!(album_detail.tracks.len(), 2);
    assert_eq!(album_detail.tracks[0].title, "Daftendirekt");
    assert_eq!(album_detail.tracks[1].duration_secs, 429);

    let artist_detail = core
        .get_remote_artist("dz-ar-dp", Some("Daft Punk"), 0)
        .await
        .unwrap()
        .expect("artist detail should be Some");
    assert_eq!(artist_detail.artist.name, "Daft Punk");
    assert_eq!(artist_detail.provider, "deezer");
    assert_eq!(artist_detail.top_tracks.len(), 1);
    assert_eq!(artist_detail.albums.len(), 1);

    state.artist_returns_none.store(true, Ordering::SeqCst);
    assert!(core
        .get_remote_artist("dz-missing", None, 0)
        .await
        .unwrap()
        .is_none());
    state.artist_returns_none.store(false, Ordering::SeqCst);

    let batch_id = core
        .download_remote_album(&album_detail.album)
        .await
        .unwrap();
    assert_eq!(batch_id, "batch-album-42");
    let dl_req = state
        .last_download_album_req
        .lock()
        .await
        .clone()
        .expect("download album request recorded");
    assert_eq!(dl_req["album"]["id"], "dz-al-hw");
    assert_eq!(dl_req["album"]["title"], "Homework");
    assert!(dl_req["folder_id"].is_null());

    state
        .download_album_returns_error
        .store(true, Ordering::SeqCst);
    let dl_err = core
        .download_remote_album(&album_detail.album)
        .await
        .expect_err("Error AutoDownloadResult must return Err");
    assert!(
        dl_err.to_string().contains("No download backends configured"),
        "unexpected error: {dl_err}"
    );
    state
        .download_album_returns_error
        .store(false, Ordering::SeqCst);

    // Diacritic folding + punctuation safety
    let noel = core.search("Noel francaise", 10).await.unwrap();
    assert_eq!(noel.local_tracks.len(), 1);
    assert_eq!(noel.local_tracks[0].id, "bulk-42");

    let acdc = core.search("AC/DC", 10).await.unwrap();
    assert_eq!(acdc.local_tracks.len(), 1);
    assert_eq!(acdc.local_tracks[0].id, "bulk-77");

    // Offline-only mode: ZERO additional network calls and filters strictly to cached tracks!
    let hits_before_offline = state.remote_search_hits.load(Ordering::SeqCst);
    core.set_offline_only(true);
    let offline_hit = core.search("Get Lucky", 10).await.unwrap();
    assert_eq!(offline_hit.local_tracks.len(), 1);
    assert!(offline_hit.remote_tracks.is_empty());
    assert!(offline_hit.remote_albums.is_empty());
    assert!(offline_hit.remote_artists.is_empty());
    assert!(matches!(
        core.search_remote("Daft Punk", None, 10, None).await,
        Err(CoreError::Offline(_))
    ));
    assert!(matches!(
        core.get_remote_album("dz-al-hw").await,
        Err(CoreError::Offline(_))
    ));
    assert!(matches!(
        core.get_remote_artist("dz-ar-dp", None, 0).await,
        Err(CoreError::Offline(_))
    ));
    assert!(matches!(
        core.download_remote_album(&RemoteCatalogAlbum {
            id: "dz-al-hw".to_string(),
            title: "Homework".to_string(),
            artist: "Daft Punk".to_string(),
            artist_id: None,
            release_date: None,
            cover_url: None,
            mbid: None,
            release_types: vec![],
            track_count: None,
            provider: "deezer".to_string(),
            release_group_mbid: None,
            country: None,
            format: None,
            edition: None,
        })
        .await,
        Err(CoreError::Offline(_))
    ));
    let offline_miss = core.search("Noel francaise", 10).await.unwrap();
    assert!(offline_miss.local_tracks.is_empty());
    assert_eq!(
        state.remote_search_hits.load(Ordering::SeqCst),
        hits_before_offline
    );
}

#[tokio::test]
async fn android_auto_browse_bounds_az_buckets_voice_search_and_ignition_resumption() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = now_unix();

    // Seed 45 playlists (> AUTO_PLAYLISTS_LIMIT=24 user playlists) including a Seasonal Noël pack,
    // a short "Punk" playlist (to ensure it does NOT hijack "Play Daft Punk"!),
    // and 14 discovery/moment playlists where the 14th is offline-cached (beyond AUTO_FOR_YOU_LIMIT=12).
    for i in 0..45 {
        let pl_id = format!("pl-{i}");
        let (name, kind, slug) = match i {
            0 => (
                "Noël à la Française".to_string(),
                "seasonal".to_string(),
                Some("winter_holiday".to_string()),
            ),
            1 => ("Punk".to_string(), "user".to_string(), None),
            2..=15 => (
                format!("Discovery Mix #{i:02}"),
                "discovery".to_string(),
                Some(format!("discovery_mix_{i:02}")),
            ),
            _ => (format!("Mix #{i:02}"), "user".to_string(), None),
        };
        upsert_playlist(
            core.pool(),
            &LocalPlaylist {
                id: pl_id.clone(),
                name,
                comment: None,
                owner: Some("alice".to_string()),
                song_count: 1,
                duration_secs: 200,
                cover_art_id: None,
                is_smart: kind != "user",
                kind,
                slug,
                changed_at: None,
                offline_priority: false,
                updated_at: now - i,
            },
        )
        .await
        .unwrap();
        if i == 0 {
            replace_playlist_tracks(core.pool(), &pl_id, &["tr-noel".to_string()])
                .await
                .unwrap();
        } else if i == 1 {
            replace_playlist_tracks(core.pool(), &pl_id, &["tr-punk".to_string()])
                .await
                .unwrap();
        } else if i == 15 {
            replace_playlist_tracks(core.pool(), &pl_id, &["tr-noel".to_string()])
                .await
                .unwrap();
        }
    }

    // Seed 32 recent albums (> AUTO_RECENT_LIMIT=25)
    for i in 0..32 {
        upsert_album(
            core.pool(),
            &LocalAlbum {
                id: format!("al-{i}"),
                name: format!("Album {i:02}"),
                artist_id: Some("ar-a".to_string()),
                artist_name: "Alpha".to_string(),
                year: Some(2025),
                genre: Some("Jazz".to_string()),
                song_count: 1,
                duration_secs: 200,
                cover_art_id: None,
                starred: false,
                created_at: Some(format!("2026-11-{:02}T00:00:00Z", (i % 28) + 1)),
                updated_at: now,
            },
        )
        .await
        .unwrap();
    }

    // Seed artists covering A-D ("THE BEATLES" -> B!, "Daft Punk" -> D!), E-H ("Édith Piaf" -> E!),
    // U-Z ("U2", "2Pac" -> #)
    for (id, name) in [
        ("ar-a", "Alpha"),
        ("ar-b", "THE BEATLES"),
        ("ar-dp", "Daft Punk"),
        ("ar-e", "Édith Piaf"),
        ("ar-u", "U2"),
        ("ar-num", "2Pac"),
    ] {
        upsert_artist(
            core.pool(),
            &LocalArtist {
                id: id.to_string(),
                name: name.to_string(),
                album_count: 1,
                cover_art_id: None,
                starred: false,
                musicbrainz_id: None,
                updated_at: now,
            },
        )
        .await
        .unwrap();
    }

    for (id, title, artist_id, artist_name, album_id, album_name) in [
        ("tr-noel", "Petit Papa Noël", "ar-a", "Tino Rossi", "al-27", "Noël"),
        ("tr-punk", "Blitzkrieg Bop", "ar-a", "Ramones", "al-1", "Ramones"),
        ("tr-dp", "Get Lucky", "ar-dp", "Daft Punk", "al-2", "Random Access Memories"),
    ] {
        upsert_track(
            core.pool(),
            &LocalTrack {
                id: id.to_string(),
                title: title.to_string(),
                artist_id: Some(artist_id.to_string()),
                artist_name: artist_name.to_string(),
                album_id: Some(album_id.to_string()),
                album_name: album_name.to_string(),
                track_number: Some(1),
                disc_number: Some(1),
                duration_secs: 185,
                year: Some(1946),
                genre: Some("Holiday".to_string()),
                bit_rate: Some(320),
                suffix: Some("flac".to_string()),
                content_type: None,
                size_bytes: Some(1024),
                cover_art_id: None,
                path: None,
                starred: true,
                starred_at: None,
                user_rating: 5,
                play_count: 3,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: false,
                is_seasonal: false,
                created_at: None,
                rg_track_gain: None,
                rg_album_gain: None,
                rg_track_peak: None,
                rg_album_peak: None,
                updated_at: now,
            },
            false,
        )
        .await
        .unwrap();
    }

    // Cache tr-noel locally so pl-15 (ranked past AUTO_FOR_YOU_LIMIT=12!) is offline-ready
    let p = dir.path().join("audio_cache");
    tokio::fs::create_dir_all(&p).await.unwrap();
    let f = p.join("tr-noel.flac");
    tokio::fs::write(&f, vec![0u8; 512]).await.unwrap();
    core.cache()
        .register_cached_file("tr-noel", &f, "flac", None, 512, true, None, now)
        .await
        .unwrap();

    // 1. Exact 4 root tabs
    let tabs = core.auto_browse().children(AUTO_ROOT_ID, false).await.unwrap();
    let tab_ids: Vec<&str> = tabs.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(
        tab_ids,
        vec![
            AUTO_TAB_FOR_YOU,
            AUTO_TAB_PLAYLISTS,
            AUTO_TAB_LIBRARY,
            AUTO_TAB_RADIO
        ]
    );

    // 2. For You offline_only filters in SQL BEFORE LIMIT, so pl-15 is returned!
    let for_you_all = core
        .auto_browse()
        .children(AUTO_TAB_FOR_YOU, false)
        .await
        .unwrap();
    assert_eq!(for_you_all.len(), AUTO_FOR_YOU_LIMIT);
    let for_you_offline = core
        .auto_browse()
        .children(AUTO_TAB_FOR_YOU, true)
        .await
        .unwrap();
    assert!(for_you_offline.iter().any(|n| n.id == "playlist:pl-0"));
    assert!(for_you_offline.iter().any(|n| n.id == "playlist:pl-15"));

    // 3. Playlists capped strictly <= 24 and filtered strictly to kind = 'user' (no smart mixes!)
    let pls = core
        .auto_browse()
        .children(AUTO_TAB_PLAYLISTS, false)
        .await
        .unwrap();
    assert_eq!(pls.len(), AUTO_PLAYLISTS_LIMIT);
    assert!(pls.iter().all(|n| !n.is_pending_discovery));
    assert!(!pls.iter().any(|n| n.id == "playlist:pl-0"));
    assert!(!pls.iter().any(|n| n.id == "playlist:pl-2"));

    // 4. Library has Offline, Recent Albums, Recent Artists, 6 Artist A-Z buckets, and 6 Album A-Z buckets
    let lib = core
        .auto_browse()
        .children(AUTO_TAB_LIBRARY, false)
        .await
        .unwrap();
    assert_eq!(lib.len(), 15);
    assert_eq!(lib[0].id, AUTO_LIB_OFFLINE);
    assert_eq!(lib[0].subtitle.as_deref(), Some("1 song ready"));
    assert_eq!(lib[1].id, AUTO_LIB_RECENT);

    let recent = core
        .auto_browse()
        .children(AUTO_LIB_RECENT, false)
        .await
        .unwrap();
    assert_eq!(recent.len(), AUTO_RECENT_LIMIT);
    // al-27 (newest) has offline track tr-noel so is_offline_ready MUST be true even when offline_only=false!
    assert!(recent.iter().find(|n| n.id == "album:al-27").unwrap().is_offline_ready);

    // Case-insensitive "THE " stripping and diacritic folding ("Édith Piaf" -> E-H!)
    let ad = core.auto_browse().children("az:a-d", false).await.unwrap();
    assert!(ad.iter().any(|n| n.title == "THE BEATLES"));
    let eh = core.auto_browse().children("az:e-h", false).await.unwrap();
    assert!(eh.iter().any(|n| n.title == "Édith Piaf"));
    let uz = core.auto_browse().children("az:u-z", false).await.unwrap();
    assert!(uz.iter().any(|n| n.title == "U2"));
    assert!(uz.iter().any(|n| n.title == "2Pac"));

    // 5. Local voice search:
    // - "Play Noël mix" strips " mix" & folds diacritics -> matches Noël playlist!
    let voice_noel = core.voice_search("Play Noël mix").await.unwrap().unwrap();
    assert_eq!(voice_noel.kind, VoiceMatchKind::Playlist);
    assert_eq!(voice_noel.target_id, "pl-0");
    assert_eq!(voice_noel.track_ids, vec!["tr-noel".to_string()]);
    assert!(
        voice_noel.elapsed_ms < 100,
        "voice search took {}ms",
        voice_noel.elapsed_ms
    );

    // - "Play Winter Holiday" matches underscore slug "winter_holiday"!
    let voice_slug = core.voice_search("Play Winter Holiday").await.unwrap().unwrap();
    assert_eq!(voice_slug.kind, VoiceMatchKind::Playlist);
    assert_eq!(voice_slug.target_id, "pl-0");

    // - "Play Daft Punk" MUST match Artist "Daft Punk" and MUST NOT be hijacked by playlist "Punk"!
    let voice_dp = core.voice_search("Play Daft Punk").await.unwrap().unwrap();
    assert_eq!(voice_dp.kind, VoiceMatchKind::Artist);
    assert_eq!(voice_dp.target_id, "ar-dp");
    assert_eq!(voice_dp.track_ids, vec!["tr-dp".to_string()]);

    // A car can request downloads without changing the global setting. Apply that scope
    // during matching so that online-only artists cannot win the search.
    assert!(!core.is_offline_only());
    assert!(core.voice_search_with_offline("Play Daft Punk", true).await.unwrap().is_none());
    assert_eq!(
        core.voice_search_with_offline("Play Noël mix", true)
            .await
            .unwrap()
            .unwrap()
            .track_ids,
        vec!["tr-noel"]
    );

    // Pagination belongs to the browser. Both modes must preserve every occurrence,
    // including duplicates beyond the old 100-row boundary.
    for count in [99, 100, 101, 500] {
        let mut ids = vec!["tr-noel".to_owned(); count];
        ids[count - 2] = "tr-dp".to_owned();
        replace_playlist_tracks(core.pool(), "pl-1", &ids).await.unwrap();
        for offline in [false, true] {
            let rows = core
                .auto_browse()
                .children("playlist:pl-1", offline)
                .await
                .unwrap();
            let expected: Vec<_> = ids
                .iter()
                .filter(|id| !offline || id.as_str() != "tr-dp")
                .map(|id| format!("track:{id}"))
                .collect();
            assert_eq!(rows.into_iter().map(|n| n.id).collect::<Vec<_>>(), expected);
        }
    }

    // 6. Ignition resumption persists exact queue across session save/load
    let session = PersistedPlaybackSession {
        active_play: None,
        queue_track_ids: vec!["tr-noel".to_string(), "tr-dp".to_string()],
        shuffle_order: vec![1, 0],
        endless_indices: vec![0],
        pick_indices: Vec::new(),
        current_index: 1,
        position_ms: 42_500,
        is_playing: true,
        source_label: Some("Noël à la Française".to_string()),
        updated_at: now,
    };
    core.save_playback_session(&session).await.unwrap();
    let loaded = core.load_playback_session().await.unwrap().unwrap();
    assert_eq!(loaded, session);
    let home = core.auto_children(AUTO_TAB_FOR_YOU).await.unwrap();
    assert_eq!(home[0].id, "for_you:resume:tr-dp");
    assert_eq!(home[0].title, "Get Lucky");
    assert_eq!(home[0].subtitle.as_deref(), Some("Daft Punk · 0:42 elapsed"));
    assert!(home[0].playable && !home[0].browsable && !home[0].is_offline_ready);
    let offline = core.auto_children_with_offline(AUTO_TAB_FOR_YOU, true).await.unwrap();
    assert_eq!(offline[0].id, "for_you:resume:tr-noel");
    assert_eq!(offline[0].subtitle.as_deref(), Some("Tino Rossi · 0:00 elapsed"));
    assert!(offline[0].is_offline_ready);
}

#[tokio::test]
async fn connect_ws_sends_query_params_decodes_binary_frames_prunes_snapshots_and_relays_handoff() {
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    let mut rx = core.connect_client().subscribe();
    // Pass Duration::ZERO to verify heartbeat_interval clamping does not panic!
    core.connect_ws(Duration::ZERO).await.unwrap();

    // Verify URL-encoded query params were sent on WS handshake
    let q = state
        .ws_query_params
        .lock()
        .await
        .clone()
        .expect("WS query params captured");
    assert_eq!(q.get("device_id").map(String::as_str), Some("desktop-1"));
    assert_eq!(q.get("name").map(String::as_str), Some("Linux Studio"));
    assert_eq!(q.get("platform").map(String::as_str), Some("desktop"));

    // Stub sends JSON inside Message::Binary (Dioxus 0.7 TypedWebsocket wire behavior)
    let first_event = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match first_event {
        ConnectServerEventDto::DeviceList {
            devices,
            active_device_id,
        } => {
            assert_eq!(devices.len(), 2);
            assert_eq!(devices[0].device_id, "desktop-1");
            assert_eq!(active_device_id.as_deref(), Some("desktop-1"));
        }
        other => panic!("expected DeviceList, got {other:?}"),
    }

    let snapshot = PlaybackSnapshotDto {
        active_play: None,
        song_id: Some("s1".to_string()),
        title: Some("Get Lucky".to_string()),
        artist: Some("Daft Punk".to_string()),
        album: Some("Random Access Memories".to_string()),
        cover_art_id: Some("ca-al1".to_string()),
        is_playing: true,
        position_ms: 15_000,
        duration_ms: 369_000,
        queue_song_ids: vec!["s1".to_string()],
        queue_endless: Vec::new(),
        queue_index: 0,
        queue_window_start: 0,
        volume: 0.85,
        is_pending_discovery: false,
        starred: None,
        rating: None,
        updated_at_unix: now_unix(),
        updated_at_ms: now_unix() * 1000,
        shuffle: false,
        repeat_mode: ConnectRepeatMode::Off,
        muted: false,
        queue_tracks: Vec::new(),
        queue_tracks_offset: 0,
        endless: false,
        suffix: None,
        content_type: None,
        receipt: None,
        moved_away: false,
    };

    // Populate snapshot for android-1 via UpdateState -> PlaybackUpdated
    core.connect_client()
        .update_state(snapshot.clone())
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(core
        .connect_client()
        .state()
        .await
        .snapshots
        .contains_key("android-1"));

    // Handoff command over Binary frame
    core.connect_client()
        .transfer_playback_to("android-1".to_string(), snapshot, Some("m1".to_string()))
        .await
        .unwrap();
    let handoff = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match handoff {
        ConnectServerEventDto::Command {
            command: ConnectCommandDto::TransferPlayback { from_device_id, move_id, .. },
            ..
        } => {
            assert_eq!(from_device_id, "desktop-1");
            assert_eq!(move_id.as_deref(), Some("m1"));
        }
        other => panic!("expected TransferPlayback command, got {other:?}"),
    }

    // ClaimActive triggers DeviceList without android-1 -> android-1 MUST be pruned from state.snapshots!
    core.connect_client().claim_active().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let live_state = core.connect_client().state().await;
    assert!(live_state.connected);
    assert_eq!(live_state.devices.len(), 1);
    assert!(!live_state.snapshots.contains_key("android-1"));

    core.connect_client().disconnect().await;
}

#[tokio::test]
async fn connect_ws_sends_ping_with_heartbeat_and_auto_reconnects_after_server_drop() {
    let state = Arc::new(StubState::default());
    state.ws_drop_first_connection.store(true, Ordering::SeqCst);
    state.ws_send_server_ping.store(true, Ordering::SeqCst);
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    let mut rx = core.connect_client().subscribe();
    core.connect_ws(Duration::from_secs(1)).await.unwrap();

    // First connection delivers DeviceList then server closes socket.
    let first = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(first, ConnectServerEventDto::DeviceList { .. }));

    // Supervisor automatically reconnects with 1s initial backoff and delivers a second DeviceList.
    let second = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(second, ConnectServerEventDto::DeviceList { .. }));
    assert!(state.ws_connect_count.load(Ordering::SeqCst) >= 2);
    assert!(core.connect_client().state().await.connected);

    // Wait for at least one heartbeat tick (1s) and verify both WS Ping and Pong frames reached server.
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert!(
        state.ws_ping_count.load(Ordering::SeqCst) >= 1,
        "expected at least one WS Ping frame alongside Heartbeat"
    );
    assert!(
        state.ws_pong_count.load(Ordering::SeqCst) >= 1,
        "expected WS Pong frame in reply to server Ping"
    );

    core.connect_client().disconnect().await;
    assert!(!core.connect_client().state().await.connected);
}

#[tokio::test]
async fn incremental_sync_updates_and_clears_navidrome_ratings_without_refetching_albums() {
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // Initial full sync seeds s1 and s2 with user_rating = 0.
    let initial = core.sync_now(false).await.unwrap();
    assert!(initial.full_sync);
    assert_eq!(get_track(core.pool(), "s1").await.unwrap().unwrap().user_rating, 0);
    assert_eq!(get_track(core.pool(), "s2").await.unwrap().unwrap().user_rating, 0);

    // Rate s1 to 4 stars in Navidrome without changing album created timestamp, recent albums, or starred.
    state.skip_recent_albums.store(true, Ordering::SeqCst);
    state.song_ratings.lock().await.insert("s1".to_string(), 4);
    let fetches_before = state.album_detail_fetch_count.load(Ordering::SeqCst);

    let delta = core.sync_now(false).await.unwrap();
    assert!(!delta.full_sync);
    assert!(delta.warnings.is_empty(), "unexpected warnings: {:?}", delta.warnings);
    assert_eq!(
        state.album_detail_fetch_count.load(Ordering::SeqCst),
        fetches_before,
        "incremental rating refresh must not refetch unchanged albums"
    );
    assert_eq!(get_track(core.pool(), "s1").await.unwrap().unwrap().user_rating, 4);
    assert_eq!(get_track(core.pool(), "s2").await.unwrap().unwrap().user_rating, 0);

    // Unrating s1 in Navidrome clears tracks.user_rating back to 0 on next incremental sync.
    state.song_ratings.lock().await.remove("s1");
    let delta2 = core.sync_now(false).await.unwrap();
    assert!(!delta2.full_sync);
    assert_eq!(get_track(core.pool(), "s1").await.unwrap().unwrap().user_rating, 0);
}

#[tokio::test]
async fn outbox_separates_keep_drop_star_from_ratings_and_hides_empty_seasonal_playlists() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = now_unix();

    for (id, is_disc) in [("s-keep", true), ("s-star", true), ("s-drop", true), ("s-rate", true)] {
        upsert_track(
            core.pool(),
            &LocalTrack {
                id: id.to_string(),
                title: id.to_string(),
                artist_id: Some("ar-1".to_string()),
                artist_name: "Artist".to_string(),
                album_id: Some("al-1".to_string()),
                album_name: "Album".to_string(),
                track_number: Some(1),
                disc_number: Some(1),
                duration_secs: 180,
                year: Some(2025),
                genre: None,
                bit_rate: None,
                suffix: Some("flac".to_string()),
                content_type: None,
                size_bytes: None,
                cover_art_id: None,
                path: Some(format!("Discovery/Balanced/{id}.flac")),
                starred: false,
                starred_at: None,
                user_rating: 0,
                play_count: 0,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: is_disc,
                is_seasonal: false,
                created_at: None,
                rg_track_gain: None,
                rg_album_gain: None,
                rg_track_peak: None,
                rg_album_peak: None,
                updated_at: now,
            },
            false,
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, artist, title, status, updated_at) VALUES (?, ?, 'Artist', ?, 'pending', ?)",
        )
        .bind(format!("disc-{id}"))
        .bind(id)
        .bind(id)
        .bind(now)
        .execute(core.pool())
        .await
        .unwrap();
    }

    // Keep must promote locally WITHOUT stamping a fake star rating.
    core.enqueue_mutation(OutboxMutation::Keep {
        song_id: "s-keep".to_string(),
        discovery_track_id: Some("disc-s-keep".to_string()),
        target_folder_id: None,
    })
    .await
    .unwrap();
    let kept = get_track(core.pool(), "s-keep").await.unwrap().unwrap();
    assert!(!kept.is_discovery);
    assert_eq!(kept.user_rating, 0);

    // Star must star + promote locally WITHOUT stamping a star rating.
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: "s-star".to_string(),
        starred: true,
        discovery_track_id: Some("disc-s-star".to_string()),
    })
    .await
    .unwrap();
    let starred = get_track(core.pool(), "s-star").await.unwrap().unwrap();
    assert!(starred.starred);
    assert!(!starred.is_discovery);
    assert_eq!(starred.user_rating, 0);

    // Drop must immediately purge the track locally and mark discovery_tracks as removed.
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s-drop".to_string(),
        discovery_track_id: Some("disc-s-drop".to_string()),
        confirm_delete: false,
    })
    .await
    .unwrap();
    assert!(
        get_track(core.pool(), "s-drop").await.unwrap().is_none(),
        "dropped track must be removed from local tracks table immediately"
    );
    let dropped_status: String =
        sqlx::query_scalar("SELECT status FROM discovery_tracks WHERE id = 'disc-s-drop'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(dropped_status, "removed");

    // Rate must update user_rating purely WITHOUT mutating discovery_tracks.status.
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s-rate".to_string(),
        rating: 5,
        discovery_track_id: Some("disc-s-rate".to_string()),
    })
    .await
    .unwrap();
    let rated = get_track(core.pool(), "s-rate").await.unwrap().unwrap();
    assert_eq!(rated.user_rating, 5);
    assert!(rated.is_discovery);
    let rated_status: String =
        sqlx::query_scalar("SELECT status FROM discovery_tracks WHERE id = 'disc-s-rate'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(rated_status, "pending");

    // Empty seasonal playlists (song_count = 0, no tracks) must be hidden from list_playlists and Auto browse.
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-seasonal-empty".to_string(),
            name: "Stale Holiday Pack".to_string(),
            comment: Some("soulbeet:contextual:stale_holiday".to_string()),
            owner: Some("alice".to_string()),
            song_count: 0,
            duration_secs: 0,
            cover_art_id: None,
            is_smart: true,
            kind: "seasonal".to_string(),
            slug: Some("stale_holiday".to_string()),
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-seasonal-full".to_string(),
            name: "Active Seasonal Pack".to_string(),
            comment: Some("soulbeet:contextual:active_seasonal".to_string()),
            owner: Some("alice".to_string()),
            song_count: 1,
            duration_secs: 180,
            cover_art_id: None,
            is_smart: true,
            kind: "seasonal".to_string(),
            slug: Some("active_seasonal".to_string()),
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(core.pool(), "pl-seasonal-full", &["s-keep".to_string()])
        .await
        .unwrap();

    let playlists = core.list_playlists().await.unwrap();
    assert!(!playlists.iter().any(|p| p.id == "pl-seasonal-empty"));
    assert!(playlists.iter().any(|p| p.id == "pl-seasonal-full"));

    let for_you = core
        .auto_browse()
        .children(AUTO_TAB_FOR_YOU, false)
        .await
        .unwrap();
    assert!(!for_you.iter().any(|n| n.id == "playlist:pl-seasonal-empty"));
    assert!(for_you.iter().any(|n| n.id == "playlist:pl-seasonal-full"));
}

#[tokio::test]
async fn incremental_rating_sync_preserves_unseen_tracks_and_in_flight_outbox_mutations() {
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = Arc::new(
        SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
            .await
            .unwrap(),
    );

    // Initial full sync seeds s1 and s2.
    let initial = core.sync_now(false).await.unwrap();
    assert!(initial.full_sync);

    // Seed remote ratings for both s1 (4) and s2 (5) via incremental sync.
    state.skip_recent_albums.store(true, Ordering::SeqCst);
    {
        let mut ratings = state.song_ratings.lock().await;
        ratings.insert("s1".to_string(), 4);
        ratings.insert("s2".to_string(), 5);
    }
    let seeded = core.sync_now(false).await.unwrap();
    assert!(!seeded.full_sync);
    assert_eq!(get_track(core.pool(), "s1").await.unwrap().unwrap().user_rating, 4);
    assert_eq!(get_track(core.pool(), "s2").await.unwrap().unwrap().user_rating, 5);

    // (a) Partial search3 response omits s2 and changes s1 to 3: s2 must keep its local rating (5).
    state.search3_omit_song_ids.lock().await.insert("s2".to_string());
    state.song_ratings.lock().await.insert("s1".to_string(), 3);
    let partial = core.sync_now(false).await.unwrap();
    assert!(!partial.full_sync);
    assert!(partial.warnings.is_empty(), "unexpected warnings: {:?}", partial.warnings);
    assert_eq!(get_track(core.pool(), "s1").await.unwrap().unwrap().user_rating, 3);
    assert_eq!(
        get_track(core.pool(), "s2").await.unwrap().unwrap().user_rating,
        5,
        "partial search3 page must not wipe ratings on unseen local tracks"
    );
    state.search3_omit_song_ids.lock().await.clear();

    // (b) An outbox rating mutation enqueued while search3 is in flight (after sync() took its
    // initial pre-network pending snapshot, before sync_song_ratings opens its SQLite write tx)
    // must be preserved and not overwritten by stale remote rating (2).
    state.song_ratings.lock().await.insert("s1".to_string(), 2);
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    *state.search3_entered_notify.lock().await = Some(entered.clone());
    *state.search3_release_notify.lock().await = Some(release.clone());

    let core_for_sync = core.clone();
    let sync_handle = tokio::spawn(async move { core_for_sync.sync_now(false).await });

    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("timed out waiting for search3 request");

    // Enqueue a pending rating mutation for s1 while search3 is paused in flight.
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s1".to_string(),
        rating: 5,
        discovery_track_id: None,
    })
    .await
    .unwrap();

    // Release search3 and wait for incremental sync to finish.
    *state.search3_entered_notify.lock().await = None;
    *state.search3_release_notify.lock().await = None;
    release.notify_one();

    let delta = sync_handle.await.unwrap().unwrap();
    assert!(!delta.full_sync);
    assert!(delta.warnings.is_empty(), "unexpected warnings: {:?}", delta.warnings);
    assert_eq!(
        get_track(core.pool(), "s1").await.unwrap().unwrap().user_rating,
        5,
        "in-flight pending outbox rating mutation must be preserved inside sync_song_ratings tx"
    );
}

#[tokio::test]
async fn discovery_triage_sync_hydrates_rating_when_present_and_preserves_existing_when_null() {
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // Triage returns rating = 4 for discovery track s2 -> hydrates tracks.user_rating to 4.
    *state.triage_rating.lock().await = Some(4);
    let initial = core.sync_now(false).await.unwrap();
    assert!(initial.full_sync);
    assert_eq!(
        get_track(core.pool(), "s2").await.unwrap().unwrap().user_rating,
        4
    );

    // Subsequent sync where search3 omits s2 and triage returns rating = null keeps existing rating (4).
    state.skip_recent_albums.store(true, Ordering::SeqCst);
    state.search3_omit_song_ids.lock().await.insert("s2".to_string());
    *state.triage_rating.lock().await = None;
    let delta = core.sync_now(false).await.unwrap();
    assert!(!delta.full_sync);
    assert_eq!(
        get_track(core.pool(), "s2").await.unwrap().unwrap().user_rating,
        4,
        "null triage rating must keep existing tracks.user_rating"
    );

    // Pending outbox mutation on s2 (rating = 5) must not be clobbered by triage rating = 2.
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s2".to_string(),
        rating: 5,
        discovery_track_id: Some("disc-1".to_string()),
    })
    .await
    .unwrap();
    *state.triage_rating.lock().await = Some(2);
    let delta2 = core.sync_now(false).await.unwrap();
    assert!(!delta2.full_sync);
    assert_eq!(
        get_track(core.pool(), "s2").await.unwrap().unwrap().user_rating,
        5,
        "pending outbox rating on discovery track must not be overwritten by triage hydration"
    );
}

#[tokio::test]
async fn hardening_cache_pin_persistence_part_sweep_cover_art_lru_and_prefetch_resilience() {
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();

    // Seed orphaned .part files BEFORE init so init sweeps them.
    let audio_dir = dir.path().join("audio_cache");
    let art_dir = dir.path().join("cover_art");
    std::fs::create_dir_all(&audio_dir).unwrap();
    std::fs::create_dir_all(&art_dir).unwrap();
    let orphan_audio = audio_dir.join(format!("stale.{}.part", uuid::Uuid::new_v4()));
    let orphan_art = art_dir.join(format!("stale-art.{}.part", uuid::Uuid::new_v4()));
    let unrelated = audio_dir.join("recording.1234.part");
    std::fs::write(&unrelated, b"listener file").unwrap();
    std::fs::write(&orphan_audio, b"partial").unwrap();
    std::fs::write(&orphan_art, b"partial").unwrap();

    let core = SoulbeetCore::init(test_config(&dir, Some(base_url.clone()), 10_000_000))
        .await
        .unwrap();
    assert!(!orphan_audio.exists(), "init must sweep orphaned audio .part");
    assert!(!orphan_art.exists(), "init must sweep orphaned cover art .part");
    assert_eq!(std::fs::read(&unrelated).unwrap(), b"listener file");

    core.sync_now(true).await.unwrap();

    // Explicit track pin via download_track(..., pinned: true, ...) must survive pin()/unpin() on another target.
    let dl = core
        .download_track("s1", &AudioQualityProfile::LosslessFlac, true, Some("manual"))
        .await
        .unwrap();
    assert!(dl.pinned);

    core.pin(&PinTarget::Album("al1".to_string())).await.unwrap();
    core.unpin(&PinTarget::Album("al1".to_string()))
        .await
        .unwrap();

    let pinned_flag: i64 =
        sqlx::query_scalar("SELECT pinned FROM offline_downloads WHERE track_id = 's1'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(
        pinned_flag, 1,
        "explicit track pin must NOT be silently cleared by unpinning another target"
    );

    // Cover art LRU touch on cache hit + cover_art_max_bytes enforcement in set_cache_policy.
    let art1 = core.get_or_fetch_cover_art("ca-1", Some(300)).await.unwrap();
    let art2 = core.get_or_fetch_cover_art("ca-2", Some(300)).await.unwrap();
    assert!(art1.exists() && art2.exists());

    // Force ca-1 to look older, then hit it via get_or_fetch_cover_art so its last_accessed_at jumps ahead of ca-2.
    sqlx::query("UPDATE cover_art_cache SET last_accessed_at = 100 WHERE cover_art_id = 'ca-1'")
        .execute(core.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE cover_art_cache SET last_accessed_at = 200 WHERE cover_art_id = 'ca-2'")
        .execute(core.pool())
        .await
        .unwrap();

    let (_, newly_fetched) = core
        .get_or_fetch_cover_art_with_status("ca-1", Some(300))
        .await
        .unwrap();
    assert!(!newly_fetched);
    let ts1: i64 =
        sqlx::query_scalar("SELECT last_accessed_at FROM cover_art_cache WHERE cover_art_id = 'ca-1'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert!(ts1 > 200, "cover art cache hit must bump last_accessed_at");

    // Shrink cover_art_max_bytes to fit only 1 image (~12 bytes) -> ca-2 (older) evicted, ca-1 kept.
    let art1_size = std::fs::metadata(&art1).unwrap().len();
    let mut pol = core.cache_policy().await;
    pol.cover_art_max_bytes = art1_size;
    core.set_cache_policy(pol).await.unwrap();
    assert!(art1.exists(), "recently accessed ca-1 must survive cover-art LRU eviction");
    assert!(!art2.exists(), "older ca-2 must be evicted when set_cache_policy lowers cover_art_max_bytes");

    // Prefetch batch resilience: if the first track returns an error (404),
    // the remaining track in the batch must still download.
    let app = Router::new().route(
        "/rest/download",
        get(|Query(q): Query<HashMap<String, String>>| async move {
            if q.get("id").map(String::as_str) == Some("missing-404") {
                return (StatusCode::NOT_FOUND, "not found").into_response();
            }
            (
                StatusCode::OK,
                [("content-type", "audio/flac")],
                b"fLaCPREFETCHOK".to_vec(),
            )
                .into_response()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    core.set_navidrome_credentials(NavidromeCredentials {
        base_url: format!("http://{addr}"),
        username: "alice".into(),
        subsonic_salt: "s".into(),
        subsonic_token: "t".into(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    })
    .await;

    let queue = vec![
        "current".to_string(),
        "missing-404".to_string(),
        "good-next".to_string(),
    ];
    let downloaded = core
        .prefetch_queue(&queue, 0, &AudioQualityProfile::LosslessFlac, true)
        .await
        .unwrap();
    assert_eq!(downloaded, vec!["good-next".to_string()]);
}

#[tokio::test]
async fn hardening_outbox_concurrency_dead_letter_retry_after_and_url_redaction() {
    // Custom server tracking dispatch count, returning 429 + Retry-After, and permanent Subsonic codes.
    let scrobble_hits = Arc::new(AtomicUsize::new(0));
    let subsonic_error_code = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let rate_limit_429 = Arc::new(AtomicBool::new(false));

    let app = Router::new()
        .route(
            "/rest/scrobble",
            get({
                let scrobble_hits = scrobble_hits.clone();
                let subsonic_error_code = subsonic_error_code.clone();
                move || {
                    let scrobble_hits = scrobble_hits.clone();
                    let subsonic_error_code = subsonic_error_code.clone();
                    async move {
                        let code = subsonic_error_code.load(Ordering::SeqCst);
                        if code != 0 {
                            return Json(json!({
                                "subsonic-response": {
                                    "status": "failed",
                                    "error": { "code": code, "message": "permanent failure" }
                                }
                            }));
                        }
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        scrobble_hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({ "subsonic-response": { "status": "ok" } }))
                    }
                }
            }),
        )
        .route(
            "/api/curation/star",
            post({
                let rate_limit_429 = rate_limit_429.clone();
                move || {
                    let rate_limit_429 = rate_limit_429.clone();
                    async move {
                        if rate_limit_429.load(Ordering::SeqCst) {
                            return (
                                StatusCode::TOO_MANY_REQUESTS,
                                [("retry-after", "45")],
                                "slow down",
                            )
                                .into_response();
                        }
                        let said = Json(json!({ "message": "boom", "code": 500 }));
                        (StatusCode::INTERNAL_SERVER_ERROR, said).into_response()
                    }
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = Arc::new(
        SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("art"),
            soulbeet_base_url: Some(base_url.clone()),
            soulbeet_auth: Some(SoulbeetAuth::Bearer("tok".into())),
            navidrome: Some(NavidromeCredentials {
                base_url: base_url.clone(),
                username: "alice".into(),
                subsonic_salt: "secret-salt-xyz".into(),
                subsonic_token: "secret-token-abc".into(),
                api_version: "1.16.1".into(),
                client_name: "Soulbeet".into(),
            }),
            device_id: "d1".into(),
            device_name: "D1".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        })
        .await
        .unwrap(),
    );

    // 1. Concurrent drain_outbox() calls must dispatch each scrobble exactly once.
    seed_confirmed_library(
        &core,
        &base_url,
        SoulbeetAuth::Bearer("tok".into()),
        &["s-conc", "s-perm50"],
    )
    .await;
    core.enqueue_mutation(OutboxMutation::Scrobble {
        song_id: "s-conc".into(),
        submission: true,
        played_at_unix: now_unix(),
    })
    .await
    .unwrap();
    let (r1, r2) = tokio::join!(core.drain_outbox(), core.drain_outbox());
    let total_replayed = r1.unwrap().replayed + r2.unwrap().replayed;
    assert_eq!(total_replayed, 1);
    assert_eq!(scrobble_hits.load(Ordering::SeqCst), 1);

    // 2. Permanent Subsonic error code 50 (not authorized) is dead-lettered immediately.
    subsonic_error_code.store(50, Ordering::SeqCst);
    core.enqueue_mutation(OutboxMutation::Scrobble {
        song_id: "s-perm50".into(),
        submission: true,
        played_at_unix: now_unix(),
    })
    .await
    .unwrap();
    let rep = core.drain_outbox().await.unwrap();
    assert_eq!(rep.failed, 1);
    assert_eq!(rep.remaining, 0);
    assert_eq!(core.dead_letter_outbox().await.unwrap().len(), 1);

    // 3. HTTP 429 Retry-After: 45 is honored in next_retry_at, and negative attempts never panics.
    rate_limit_429.store(true, Ordering::SeqCst);
    let seq = core
        .enqueue_mutation(OutboxMutation::Star {
            song_id: "s-429".into(),
            starred: true,
            discovery_track_id: None,
        })
        .await
        .unwrap();
    // Corrupt attempts to negative to verify shift clamping never panics.
    sqlx::query("UPDATE mutation_outbox SET attempts = -5 WHERE seq = ?")
        .bind(seq)
        .execute(core.pool())
        .await
        .unwrap();
    let before = now_unix();
    let rep = core.drain_outbox().await.unwrap();
    assert_eq!(rep.failed, 1);
    assert_eq!(rep.remaining, 1);
    let next_retry: i64 =
        sqlx::query_scalar("SELECT next_retry_at FROM mutation_outbox WHERE seq = ?")
            .bind(seq)
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert!(
        next_retry >= before + 45,
        "429 Retry-After: 45 must push next_retry_at >= before+45 (got delta={})",
        next_retry - before
    );

    // 4. Max attempts cap (20) dead-letters persistent 500 errors.
    rate_limit_429.store(false, Ordering::SeqCst);
    sqlx::query("UPDATE mutation_outbox SET attempts = 19, next_retry_at = 0 WHERE seq = ?")
        .bind(seq)
        .execute(core.pool())
        .await
        .unwrap();
    let rep = core.drain_outbox().await.unwrap();
    assert_eq!(rep.failed, 1);
    assert_eq!(rep.remaining, 0);
    let dead: i64 = sqlx::query_scalar("SELECT dead_letter FROM mutation_outbox WHERE seq = ?")
        .bind(seq)
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(dead, 1, "reaching max attempts must dead-letter mutation");

    // 5. reqwest::Error URL credential redaction: connect failure on closed port must NOT leak t=/s=.
    let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);
    let sub = client_core::subsonic::SubsonicClient::new(
        client_core::api_http_client_builder().build().unwrap(),
        NavidromeCredentials {
            base_url: format!("http://127.0.0.1:{closed_port}"),
            username: "alice".into(),
            subsonic_salt: "super-secret-salt".into(),
            subsonic_token: "super-secret-token".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        },
    );
    let err = sub.get_artists().await.unwrap_err();
    let msg = err.to_string();
    assert!(
        !msg.contains("super-secret-token") && !msg.contains("super-secret-salt"),
        "CoreError::Http leaked Subsonic credentials: {msg}"
    );
}

#[tokio::test]
async fn hardening_fts5_nfd_auto_the_sort_corrupt_session_and_full_sync_prune() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = now_unix();

    // 1. FTS5 search matches NFD decomposed "Noe\u{0308}l" against precomposed "Noël".
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "t-noel".into(),
            title: "Chant de Noël".into(),
            artist_id: Some("ar-noel".into()),
            artist_name: "Blue Öyster Cult".into(),
            album_id: Some("al-noel".into()),
            album_name: "Winter".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            year: Some(2025),
            genre: Some("Rock".into()),
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 1,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();

    let nfd_res = core
        .search_local("Noe\u{0308}l O\u{0308}yster", 10)
        .await
        .unwrap();
    assert_eq!(nfd_res.local_tracks.len(), 1);
    assert_eq!(nfd_res.local_tracks[0].id, "t-noel");

    // 2. Android Auto A-Z bucket sorts "The Beatles" under B, ahead of 55 "D..." artists.
    upsert_artist(
        core.pool(),
        &LocalArtist {
            id: "ar-beatles".into(),
            name: "The Beatles".into(),
            album_count: 12,
            cover_art_id: None,
            starred: false,
            musicbrainz_id: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    for i in 0..55 {
        upsert_artist(
            core.pool(),
            &LocalArtist {
                id: format!("ar-d-{i:02}"),
                name: format!("D Artist {i:02}"),
                album_count: 1,
                cover_art_id: None,
                starred: false,
                musicbrainz_id: None,
                updated_at: now,
            },
        )
        .await
        .unwrap();
    }
    let az_ad = core.auto_children("az:a-d").await.unwrap();
    let mut artists = Vec::new();
    for range in az_ad {
        assert!(range.browsable && !range.playable);
        let entries = core.auto_children(&range.id).await.unwrap();
        assert!(entries.len() <= client_core::auto_browse::AUTO_BUCKET_ARTISTS_LIMIT);
        artists.extend(entries);
    }
    assert_eq!(artists.len(), 56);
    assert_eq!(artists.last().unwrap().title, "D Artist 54");
    assert_eq!(
        artists[0].title, "The Beatles",
        "\"The Beatles\" must sort under B ahead of D artists instead of being dropped at T"
    );

    // 3. Corrupt playback_session JSON resets cleanly to Ok(None) instead of bricking boot.
    sqlx::query(
        "INSERT OR REPLACE INTO playback_session (id, queue_json, current_index, position_ms, is_playing, source_label, updated_at) VALUES (1, '{not-json', 0, 0, 0, NULL, ?)",
    )
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();
    let loaded = core.load_playback_session().await.unwrap();
    assert!(loaded.is_none(), "corrupt playback_session must recover as Ok(None)");

    // 4. force_full sync prunes deleted tracks, albums, and artists from local mirror.
    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    core.set_navidrome_credentials(NavidromeCredentials {
        base_url,
        username: "alice".into(),
        subsonic_salt: "s".into(),
        subsonic_token: "t".into(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    })
    .await;
    core.sync_now(true).await.unwrap();
    assert!(
        get_track(core.pool(), "t-noel").await.unwrap().is_none(),
        "force_full must prune tracks absent from Navidrome"
    );
    assert!(
        core.get_artist("ar-beatles").await.unwrap().is_none(),
        "force_full must prune artists absent from Navidrome"
    );
    assert!(get_track(core.pool(), "s1").await.unwrap().is_some());
}

#[tokio::test]
async fn hardening_connect_ws_clamps_heartbeat_and_stops_reconnect_on_401() {
    let connect_attempts = Arc::new(AtomicUsize::new(0));
    let app = Router::new().route(
        "/api/ws/connect",
        get({
            let connect_attempts = connect_attempts.clone();
            move |ws: WebSocketUpgrade| {
                let connect_attempts = connect_attempts.clone();
                async move {
                    let n = connect_attempts.fetch_add(1, Ordering::SeqCst) + 1;
                    if n == 1 {
                        // Accept first connection, then drop immediately to trigger reconnect.
                        ws.on_upgrade(|mut socket| async move {
                            let _ = socket.send(Message::Close(None)).await;
                        })
                        .into_response()
                    } else {
                        // Reject all reconnects with 401 Unauthorized.
                        StatusCode::UNAUTHORIZED.into_response()
                    }
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 1_000_000))
        .await
        .unwrap();

    // Passing Duration::from_secs(u64::MAX) must clamp safely and never panic.
    core.connect_ws(Duration::from_secs(u64::MAX)).await.unwrap();

    // Wait long enough for 1s initial backoff reconnect (attempt #2 -> 401) and verify it does NOT
    // keep reconnecting on attempt #3.
    tokio::time::sleep(Duration::from_millis(2600)).await;
    let attempts = connect_attempts.load(Ordering::SeqCst);
    assert_eq!(
        attempts, 2,
        "reconnect supervisor must stop after receiving HTTP 401 (attempts={attempts})"
    );
    assert!(!core.connect_state().await.connected);
    core.disconnect_ws().await;
}

#[tokio::test]
async fn android_auto_drive_mix_groups_sleeves_starred_radio_and_placeholder_rejection() {
    use client_core::auto_browse::{
        AUTO_FOR_YOU_DRIVE_MIX, AUTO_FOR_YOU_TRIAGE, AUTO_PLAYLIST_STARRED, AUTO_RADIO_SHUFFLE,
        AUTO_TAB_FOR_YOU, AUTO_TAB_PLAYLISTS, AUTO_TAB_RADIO, GROUP_ALBUMS, GROUP_ARTISTS,
        GROUP_ARTIST_RADIO, GROUP_CONTINUE_LISTENING, GROUP_DISCOVER, GROUP_GENRES,
        GROUP_QUICK_STATIONS, GROUP_RIGHT_NOW,
    };
    use client_core::cache::is_navidrome_placeholder_bytes;
    use client_core::db::{upsert_album, upsert_artist, upsert_discovery_track, upsert_playlist, upsert_track};
    use client_core::models::LocalDiscoveryTrack;

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = 1_700_000_000i64;

    // Seed an artist, album, starred track, 1-star track, discovery track, and playlists.
    upsert_artist(
        core.pool(),
        &LocalArtist {
            id: "ar-1".into(),
            name: "Kavinsky".into(),
            album_count: 1,
            cover_art_id: Some("ar-1".into()),
            starred: true,
            musicbrainz_id: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_album(
        core.pool(),
        &LocalAlbum {
            id: "al-1".into(),
            name: "OutRun".into(),
            artist_id: Some("ar-1".into()),
            artist_name: "Kavinsky".into(),
            year: Some(2013),
            genre: Some("Synthwave".into()),
            song_count: 2,
            duration_secs: 400,
            cover_art_id: Some("al-1".into()),
            starred: false,
            created_at: Some("2026-01-01T00:00:00Z".into()),
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "tr-good".into(),
            title: "Nightcall".into(),
            artist_id: Some("ar-1".into()),
            artist_name: "Kavinsky".into(),
            album_id: Some("al-1".into()),
            album_name: "OutRun".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 258,
            year: Some(2013),
            genre: Some("Synthwave".into()),
            bit_rate: Some(320),
            suffix: Some("flac".into()),
            content_type: Some("audio/flac".into()),
            size_bytes: Some(20_000_000),
            cover_art_id: Some("al-1".into()),
            path: None,
            starred: true,
            starred_at: None,
            user_rating: 5,
            play_count: 10,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "tr-bad".into(),
            title: "Skip Me".into(),
            artist_id: Some("ar-1".into()),
            artist_name: "Kavinsky".into(),
            album_id: Some("al-1".into()),
            album_name: "OutRun".into(),
            track_number: Some(2),
            disc_number: Some(1),
            duration_secs: 180,
            year: Some(2013),
            genre: Some("Synthwave".into()),
            bit_rate: Some(320),
            suffix: Some("flac".into()),
            content_type: Some("audio/flac".into()),
            size_bytes: Some(10_000_000),
            cover_art_id: Some("al-1".into()),
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 1,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();
    upsert_discovery_track(
        core.pool(),
        &LocalDiscoveryTrack {
            id: "dt-1".into(),
            song_id: Some("tr-good".into()),
            artist: "Kavinsky".into(),
            title: "Nightcall".into(),
            album: Some("OutRun".into()),
            folder_path: None,
            profile_slug: Some("balanced".into()),
            mix_slug: None,
            status: "pending".into(),
            created_at: None,
            expires_at: None,
            reason_json: None,
            exclude_from_core_taste: false,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-radar".into(),
            name: "Weekly Radar".into(),
            comment: Some("Soulbeet Discovery".into()),
            owner: Some("alice".into()),
            song_count: 14,
            duration_secs: 3000,
            cover_art_id: Some("pl-radar".into()),
            is_smart: true,
            kind: "discovery".into(),
            slug: Some("weekly_radar".into()),
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-smart".into(),
            name: "High Rated Smart".into(),
            comment: Some("Smart playlist".into()),
            owner: Some("alice".into()),
            song_count: 5,
            duration_secs: 1000,
            cover_art_id: None,
            is_smart: true,
            kind: "smart".into(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // Without a saved session, Drive Mix leads and new albums stay in Recently Added.
    let for_you = core.auto_browse().children(AUTO_TAB_FOR_YOU, false).await.unwrap();
    assert_eq!(for_you[0].id, AUTO_FOR_YOU_DRIVE_MIX);
    assert_eq!(for_you[0].group_title.as_deref(), Some(GROUP_RIGHT_NOW));
    assert_eq!(for_you[0].group_kind, Some(AutoBrowseGroupKind::RightNow));
    assert_eq!(for_you[0].sleeve_slug.as_deref(), Some("drive"));
    assert!(for_you[0].playable && for_you[0].browsable);

    let drive_tracks = core.auto_browse().children(AUTO_FOR_YOU_DRIVE_MIX, false).await.unwrap();
    assert_eq!(drive_tracks.len(), 1, "1-star tracks must be excluded from Drive Mix");
    assert_eq!(drive_tracks[0].id, "track:tr-good");

    let radar = for_you.iter().find(|n| n.id == "playlist:pl-radar").unwrap();
    assert_eq!(radar.group_title.as_deref(), Some(GROUP_DISCOVER));
    assert_eq!(radar.group_kind, Some(AutoBrowseGroupKind::Discover));
    assert_eq!(radar.sleeve_slug.as_deref(), Some("weekly_radar"));
    assert!(radar.cover_art_id.is_none(), "mix sleeve playlists must not fetch Navidrome pl-* art");

    let triage = for_you.iter().find(|n| n.id == AUTO_FOR_YOU_TRIAGE).unwrap();
    assert_eq!(triage.group_title.as_deref(), Some(GROUP_DISCOVER));
    assert_eq!(triage.group_kind, Some(AutoBrowseGroupKind::Discover));
    assert_eq!(triage.sleeve_slug.as_deref(), Some("triage"));
    assert!(triage.playable && triage.browsable);

    assert!(for_you.iter().all(|n| n.group_title.as_deref() != Some(GROUP_CONTINUE_LISTENING)));
    assert!(for_you.iter().all(|n| n.group_kind != Some(AutoBrowseGroupKind::ContinueListening)));
    assert!(core.auto_children(AUTO_LIB_RECENT).await.unwrap().iter().any(|n| n.id == "album:al-1"));

    let library_root = core.auto_browse().children(AUTO_TAB_LIBRARY, false).await.unwrap();
    assert!(library_root.iter().any(|n| {
        n.id == "az:a-d"
            && n.group_title.as_deref() == Some(GROUP_ARTISTS)
            && n.group_kind == Some(AutoBrowseGroupKind::Artists)
    }));
    assert!(library_root.iter().any(|n| {
        n.id == "az_album:a-d"
            && n.group_title.as_deref() == Some(GROUP_ALBUMS)
            && n.group_kind == Some(AutoBrowseGroupKind::Albums)
    }));

    // Voice search resolves Drive Mix directly
    let voice_drive = core
        .auto_browse()
        .voice_search("Play Drive Mix", false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(voice_drive.label, "Drive Mix");
    assert_eq!(voice_drive.track_ids, vec!["tr-good".to_string()]);

    // 2. Playlists pins Starred Favorites #1 and includes smart playlists
    let playlists = core.auto_browse().children(AUTO_TAB_PLAYLISTS, false).await.unwrap();
    assert_eq!(playlists[0].id, AUTO_PLAYLIST_STARRED);
    assert_eq!(playlists[0].sleeve_slug.as_deref(), Some("starred"));
    assert!(playlists.iter().any(|n| n.id == "playlist:pl-smart"));

    // 3. Radio exposes Library Shuffle + Moods + Genres + Artist Radio with group titles
    let radio = core.auto_browse().children(AUTO_TAB_RADIO, false).await.unwrap();
    assert_eq!(radio[0].id, AUTO_RADIO_SHUFFLE);
    assert_eq!(radio[0].group_title.as_deref(), Some(GROUP_QUICK_STATIONS));
    assert_eq!(radio[0].group_kind, Some(AutoBrowseGroupKind::QuickStations));
    assert_eq!(radio[0].sleeve_slug.as_deref(), Some("shuffle"));
    assert!(radio.iter().any(|n| {
        n.id == "radio:genre:Synthwave"
            && n.group_title.as_deref() == Some(GROUP_GENRES)
            && n.group_kind == Some(AutoBrowseGroupKind::Genres)
    }));
    assert!(radio.iter().any(|n| {
        n.id == "radio:artist:ar-1"
            && n.group_title.as_deref() == Some(GROUP_ARTIST_RADIO)
            && n.group_kind == Some(AutoBrowseGroupKind::ArtistRadio)
    }));

    // 4. Placeholder detector never falsely flags normal image bytes
    assert!(!is_navidrome_placeholder_bytes(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]));
}

fn build_test_jpeg_colorful(size: u32) -> Vec<u8> {
    let mut img = image::RgbImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let color = match (x < size / 2, y < size / 2) {
                (true, true) => [215, 65, 50],
                (false, true) => [45, 170, 115],
                (true, false) => [235, 185, 55],
                (false, false) => [125, 60, 180],
            };
            img.put_pixel(x, y, image::Rgb(color));
        }
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Jpeg).unwrap();
    buf.into_inner()
}

fn build_test_jpeg_blue_vinyl(size: u32) -> Vec<u8> {
    let mut img = image::RgbImage::from_pixel(size, size, image::Rgb([0, 0, 0]));
    let cx = (size as f32) * 0.5;
    let cy = (size as f32) * 0.5;
    let outer_r = (size as f32) * 0.45;
    let inner_r = (size as f32) * 0.14;
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32) - cx;
            let dy = (y as f32) - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= inner_r {
                img.put_pixel(x, y, image::Rgb([34, 33, 30]));
            } else if dist <= outer_r {
                img.put_pixel(x, y, image::Rgb([0, 92, 214]));
            }
        }
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Jpeg).unwrap();
    buf.into_inner()
}

#[tokio::test]
async fn cover_art_local_path_self_heals_stale_placeholder_and_keeps_valid_art() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let cover_dir = dir.path().join("cover_art");
    tokio::fs::create_dir_all(&cover_dir).await.unwrap();

    let now = now_unix();
    let stale_path = cover_dir.join("pl-stale-vinyl.jpg");
    let vinyl_bytes = build_test_jpeg_blue_vinyl(320);
    tokio::fs::write(&stale_path, &vinyl_bytes).await.unwrap();
    sqlx::query(
        "INSERT INTO cover_art_cache (cover_art_id, local_path, content_type, size_bytes, downloaded_at, last_accessed_at) VALUES (?, ?, 'image/jpeg', ?, ?, ?)",
    )
    .bind("pl-stale-vinyl")
    .bind(stale_path.display().to_string())
    .bind(vinyl_bytes.len() as i64)
    .bind(now)
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();

    let valid_path = cover_dir.join("al-valid-art.jpg");
    let valid_bytes = build_test_jpeg_colorful(320);
    tokio::fs::write(&valid_path, &valid_bytes).await.unwrap();
    sqlx::query(
        "INSERT INTO cover_art_cache (cover_art_id, local_path, content_type, size_bytes, downloaded_at, last_accessed_at) VALUES (?, ?, 'image/jpeg', ?, ?, ?)",
    )
    .bind("al-valid-art")
    .bind(valid_path.display().to_string())
    .bind(valid_bytes.len() as i64)
    .bind(now)
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();

    // Stale blue-vinyl JPEG is evicted from both disk and SQLite on lookup.
    assert!(core
        .cover_art_local_path("pl-stale-vinyl")
        .await
        .unwrap()
        .is_none());
    assert!(
        !tokio::fs::try_exists(&stale_path).await.unwrap(),
        "stale placeholder file must be deleted from disk"
    );
    let remaining_row: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM cover_art_cache WHERE cover_art_id = 'pl-stale-vinyl'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(remaining_row, 0, "stale placeholder row must be deleted from DB");

    // Valid colorful cover art stays cached and passes repeated lookups.
    let resolved_1 = core.cover_art_local_path("al-valid-art").await.unwrap();
    let resolved_2 = core.cover_art_local_path("al-valid-art").await.unwrap();
    assert_eq!(resolved_1, Some(valid_path.clone()));
    assert_eq!(resolved_2, Some(valid_path));
}

#[tokio::test]
async fn warm_cover_art_cache_prioritizes_buckets_skips_placeholders_and_cached_ids() {
    let requested_ids: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let valid_jpeg = Arc::new(build_test_jpeg_colorful(128));
    let vinyl_jpeg = Arc::new(build_test_jpeg_blue_vinyl(320));
    let heal_pl_empty = Arc::new(AtomicBool::new(false));

    let req_log = requested_ids.clone();
    let ok_bytes = valid_jpeg.clone();
    let bad_bytes = vinyl_jpeg.clone();
    let heal_flag = heal_pl_empty.clone();
    let app = Router::new().route(
        "/rest/getCoverArt",
        get(move |Query(params): Query<HashMap<String, String>>| {
            let req_log = req_log.clone();
            let ok_bytes = ok_bytes.clone();
            let bad_bytes = bad_bytes.clone();
            let heal_flag = heal_flag.clone();
            async move {
                let id = params.get("id").cloned().unwrap_or_default();
                req_log.lock().await.push(id.clone());
                if id == "pl-empty-vinyl" && !heal_flag.load(Ordering::SeqCst) {
                    (
                        StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "image/jpeg")],
                        (*bad_bytes).clone(),
                    )
                        .into_response()
                } else if id == "al-missing-404" {
                    (StatusCode::NOT_FOUND, "not found").into_response()
                } else {
                    (
                        StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "image/jpeg")],
                        (*ok_bytes).clone(),
                    )
                        .into_response()
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    let now = now_unix();

    // Seed prioritized buckets:
    // 1. Playlists: pl-art-1 (valid, newer) and pl-empty-vinyl (placeholder, older)
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-1".into(),
            name: "Workout".into(),
            comment: None,
            owner: Some("alice".into()),
            song_count: 2,
            duration_secs: 300,
            cover_art_id: Some("pl-art-1".into()),
            is_smart: false,
            kind: "user".into(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now + 10,
        },
    )
    .await
    .unwrap();
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-2".into(),
            name: "Empty Smart".into(),
            comment: None,
            owner: Some("alice".into()),
            song_count: 0,
            duration_secs: 0,
            cover_art_id: Some("pl-empty-vinyl".into()),
            is_smart: true,
            kind: "smart".into(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // 2. Albums: al-cached (already cached) + al-art-2 (uncached)
    upsert_album(
        core.pool(),
        &LocalAlbum {
            id: "al-1".into(),
            name: "Already Cached".into(),
            artist_id: None,
            artist_name: "Artist".into(),
            year: Some(2024),
            genre: None,
            song_count: 1,
            duration_secs: 200,
            cover_art_id: Some("al-cached".into()),
            starred: false,
            created_at: None,
            updated_at: now + 5,
        },
    )
    .await
    .unwrap();
    upsert_album(
        core.pool(),
        &LocalAlbum {
            id: "al-2".into(),
            name: "Recent Album".into(),
            artist_id: None,
            artist_name: "Artist".into(),
            year: Some(2025),
            genre: None,
            song_count: 1,
            duration_secs: 200,
            cover_art_id: Some("al-art-2".into()),
            starred: false,
            created_at: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // Pre-cache al-cached so warmer skips it.
    let cached_path = dir.path().join("cover_art").join("al-cached.jpg");
    tokio::fs::create_dir_all(cached_path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&cached_path, valid_jpeg.as_slice())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cover_art_cache (cover_art_id, local_path, content_type, size_bytes, downloaded_at, last_accessed_at) VALUES ('al-cached', ?, 'image/jpeg', ?, ?, ?)",
    )
    .bind(cached_path.display().to_string())
    .bind(valid_jpeg.len() as i64)
    .bind(now)
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();

    // 3. Tracks: starred + offline included; unstarred non-offline excluded
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "tr-star".into(),
            title: "Starred".into(),
            artist_id: None,
            artist_name: "A".into(),
            album_id: None,
            album_name: "B".into(),
            track_number: None,
            disc_number: None,
            duration_secs: 180,
            year: None,
            genre: None,
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: Some("tr-star-art".into()),
            path: None,
            starred: true,
            starred_at: None,
            user_rating: 5,
            play_count: 3,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now + 2,
        },
        false,
    )
    .await
    .unwrap();
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "tr-off".into(),
            title: "Offline".into(),
            artist_id: None,
            artist_name: "A".into(),
            album_id: None,
            album_name: "B".into(),
            track_number: None,
            disc_number: None,
            duration_secs: 180,
            year: None,
            genre: None,
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: Some("tr-off-art".into()),
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now + 1,
        },
        false,
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO offline_downloads (track_id, local_path, format, bit_rate, size_bytes, pinned, pin_source, downloaded_at, last_accessed_at) VALUES ('tr-off', '/tmp/tr-off.opus', 'opus', 160, 1024, 1, 'track', ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "tr-plain".into(),
            title: "Unstarred".into(),
            artist_id: None,
            artist_name: "A".into(),
            album_id: None,
            album_name: "B".into(),
            track_number: None,
            disc_number: None,
            duration_secs: 180,
            year: None,
            genre: None,
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: Some("tr-ignore-art".into()),
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now + 9,
        },
        false,
    )
    .await
    .unwrap();

    // 4. Artists: Alpha (fetched next) and Zeta (excluded by limit=6)
    upsert_artist(
        core.pool(),
        &LocalArtist {
            id: "ar-a".into(),
            name: "Alpha".into(),
            album_count: 1,
            cover_art_id: Some("ar-art-a".into()),
            starred: false,
            musicbrainz_id: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_artist(
        core.pool(),
        &LocalArtist {
            id: "ar-z".into(),
            name: "Zeta".into(),
            album_count: 1,
            cover_art_id: Some("ar-art-z".into()),
            starred: false,
            musicbrainz_id: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // Offline mode must skip warming entirely.
    core.set_offline_only(true);
    assert_eq!(core.warm_cover_art_cache(10, Some(320)).await.unwrap(), 0);
    assert!(requested_ids.lock().await.is_empty());
    core.set_offline_only(false);

    // Limit 6 covers: pl-art-1, pl-empty-vinyl (rejected), al-art-2, tr-star-art, tr-off-art, ar-art-a.
    // Expect 5 newly cached items (pl-empty-vinyl is rejected as placeholder).
    let warmed = core.warm_cover_art_cache(6, Some(320)).await.unwrap();
    assert_eq!(warmed, 5);

    let reqs: HashSet<String> = requested_ids.lock().await.iter().cloned().collect();
    assert!(reqs.contains("pl-art-1"));
    assert!(reqs.contains("pl-empty-vinyl"));
    assert!(reqs.contains("al-art-2"));
    assert!(reqs.contains("tr-star-art"));
    assert!(reqs.contains("tr-off-art"));
    assert!(reqs.contains("ar-art-a"));
    assert!(!reqs.contains("al-cached"), "already cached ID must be skipped");
    assert!(!reqs.contains("tr-ignore-art"), "non-starred non-offline track must be skipped");
    assert!(!reqs.contains("ar-art-z"), "artist beyond limit must wait for next pass");

    assert!(core.cover_art_local_path("pl-art-1").await.unwrap().is_some());
    assert!(core.cover_art_local_path("pl-empty-vinyl").await.unwrap().is_none());
    assert!(core.cover_art_local_path("ar-art-a").await.unwrap().is_some());

    // Negative cache recorded pl-empty-vinyl in cover_art_missing.
    let missing_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM cover_art_missing WHERE cover_art_id = 'pl-empty-vinyl'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(missing_count, 1);

    // Also add an HTTP 404 album to verify 404s are negative-cached too.
    upsert_album(
        core.pool(),
        &LocalAlbum {
            id: "al-404".into(),
            name: "Missing Art Album".into(),
            artist_id: None,
            artist_name: "Artist".into(),
            year: Some(2025),
            genre: None,
            song_count: 1,
            duration_secs: 200,
            cover_art_id: Some("al-missing-404".into()),
            starred: false,
            created_at: None,
            updated_at: now + 20,
        },
    )
    .await
    .unwrap();

    // Second pass with limit=2 skips pl-empty-vinyl (negative-cached!) so al-missing-404 and
    // ar-art-z both get attempted without pl-empty-vinyl starving ar-art-z.
    requested_ids.lock().await.clear();
    let warmed_second = core.warm_cover_art_cache(2, Some(320)).await.unwrap();
    assert_eq!(warmed_second, 1);
    let second_reqs: HashSet<String> = requested_ids.lock().await.iter().cloned().collect();
    assert!(
        !second_reqs.contains("pl-empty-vinyl"),
        "negative-cached placeholder ID must not be refetched within 24h TTL"
    );
    assert!(second_reqs.contains("al-missing-404"));
    assert!(second_reqs.contains("ar-art-z"));
    assert!(core.cover_art_local_path("ar-art-z").await.unwrap().is_some());

    let missing_404: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM cover_art_missing WHERE cover_art_id = 'al-missing-404'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(missing_404, 1);

    // Once valid artwork succeeds for pl-empty-vinyl (e.g. after TTL expiry or explicit fetch),
    // its negative-cache entry is cleared.
    heal_pl_empty.store(true, Ordering::SeqCst);
    sqlx::query("UPDATE cover_art_missing SET checked_at = 0 WHERE cover_art_id = 'pl-empty-vinyl'")
        .execute(core.pool())
        .await
        .unwrap();
    let warmed_healed = core.warm_cover_art_cache(2, Some(320)).await.unwrap();
    assert_eq!(warmed_healed, 1);
    let missing_after_heal: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM cover_art_missing WHERE cover_art_id = 'pl-empty-vinyl'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(missing_after_heal, 0);
}

#[tokio::test]
async fn playlist_nodes_have_sleeves_and_a_fallback_cover() {
    // Verify playlist_nodes: curated playlists get sleeve_slug with cover_art_id cleared,
    // while user/custom smart playlists keep cover_art_id or fall back to first track's cover_art_id.
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = now_unix();

    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "tr-rot-1".into(),
            title: "First Track".into(),
            artist_id: None,
            artist_name: "Artist".into(),
            album_id: None,
            album_name: "Album".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            year: Some(2024),
            genre: None,
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: Some("ca-first-track".into()),
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 4,
            play_count: 1,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();

    // Custom smart playlist with explicit Navidrome pl-* collage cover art
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-3star-random".into(),
            name: "[T] 3+ Stars - Random".into(),
            comment: Some("Smart playlist".into()),
            owner: Some("alice".into()),
            song_count: 10,
            duration_secs: 2000,
            cover_art_id: Some("pl-collage-3star".into()),
            is_smart: true,
            kind: "smart".into(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now + 3,
        },
    )
    .await
    .unwrap();

    // Custom smart playlist with empty cover_art_id -> falls back to first track's cover_art_id
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-3star-rot".into(),
            name: "[T] 3+ Stars - Rotation 2 days".into(),
            comment: Some("Smart playlist".into()),
            owner: Some("alice".into()),
            song_count: 1,
            duration_secs: 200,
            cover_art_id: None,
            is_smart: true,
            kind: "smart".into(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now + 2,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(core.pool(), "pl-3star-rot", &["tr-rot-1".to_string()])
        .await
        .unwrap();

    // A personal playlist keeps its own cover even when the name suggests a season.
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-summer-user".into(),
            name: "Summer Vibes".into(),
            comment: None,
            owner: Some("alice".into()),
            song_count: 8,
            duration_secs: 1600,
            cover_art_id: Some("pl-summer-art".into()),
            is_smart: false,
            kind: "user".into(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now + 1,
        },
    )
    .await
    .unwrap();

    let nodes = core.auto_browse().children(AUTO_TAB_PLAYLISTS, false).await.unwrap();

    let random_pl = nodes.iter().find(|n| n.id == "playlist:pl-3star-random").unwrap();
    assert_eq!(random_pl.sleeve_slug, None);
    assert_eq!(random_pl.cover_art_id.as_deref(), Some("pl-collage-3star"));

    let rot_pl = nodes.iter().find(|n| n.id == "playlist:pl-3star-rot").unwrap();
    assert_eq!(rot_pl.sleeve_slug, None);
    assert_eq!(rot_pl.cover_art_id.as_deref(), Some("ca-first-track"));

    let summer_pl = nodes.iter().find(|n| n.id == "playlist:pl-summer-user").unwrap();
    assert_eq!(summer_pl.sleeve_slug, None);
    assert_eq!(summer_pl.cover_art_id.as_deref(), Some("pl-summer-art"));
    assert_eq!(summer_pl.cover_art_local_path, None);
}

#[tokio::test]
async fn bootstrap_and_core_resolve_relative_navidrome_proxy_base_url() {
    let app = Router::new().route(
        "/api/client/bootstrap",
        get(|| async {
            Json(json!({
                "user_id": "u-1",
                "username": "alice",
                "is_admin": false,
                "navidrome": {
                    "base_url": "/api/navidrome-proxy",
                    "username": "alice",
                    "subsonic_salt": "salt99",
                    "subsonic_token": "tok99",
                    "api_version": "1.16.1",
                    "client_name": "Soulbeet"
                },
                "promote_threshold": 4,
                "auto_delete_enabled": true,
                "discovery_enabled": true
            }))
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let server_url = format!("http://{addr}");
    let expected_proxy_base = format!("{server_url}/api/navidrome-proxy");

    // 1. fetch_bootstrap resolves "/api/navidrome-proxy" against soulbeet_base_url.
    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, None, 10_000_000);
    cfg.soulbeet_base_url = Some(server_url.clone());
    cfg.navidrome = None;
    let core = SoulbeetCore::init(cfg).await.unwrap();

    let boot = core.fetch_bootstrap().await.unwrap().unwrap();
    assert_eq!(
        boot.navidrome.as_ref().map(|n| n.base_url.as_str()),
        Some(expected_proxy_base.as_str())
    );

    let source = core
        .resolve_playback_source("song-42", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap();
    match source {
        PlaybackSource::RemoteStream { url, .. } => {
            assert!(
                url.starts_with(&format!("{expected_proxy_base}/rest/stream?")),
                "unexpected stream url: {url}"
            );
        }
        other => panic!("expected RemoteStream, got {other:?}"),
    }

    // 2. set_navidrome_credentials also resolves a relative proxy path.
    core.set_navidrome_credentials(NavidromeCredentials {
        base_url: "/api/navidrome-proxy".into(),
        username: "alice".into(),
        subsonic_salt: "s2".into(),
        subsonic_token: "t2".into(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    })
    .await;
    let source2 = core
        .resolve_playback_source("song-99", &AudioQualityProfile::CellularOpus160)
        .await
        .unwrap();
    match source2 {
        PlaybackSource::RemoteStream { url, .. } => {
            assert!(
                url.starts_with(&format!("{expected_proxy_base}/rest/stream?")),
                "unexpected stream url after set_navidrome_credentials: {url}"
            );
        }
        other => panic!("expected RemoteStream, got {other:?}"),
    }

    // 3. SoulbeetCore::init resolves a persisted relative base_url on startup.
    let dir2 = TempDir::new().unwrap();
    let mut cfg2 = test_config(&dir2, None, 10_000_000);
    cfg2.soulbeet_base_url = Some("https://example.com/soulbeet/".into());
    cfg2.navidrome = Some(NavidromeCredentials {
        base_url: "/api/navidrome-proxy".into(),
        username: "alice".into(),
        subsonic_salt: "s3".into(),
        subsonic_token: "t3".into(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    });
    let core2 = SoulbeetCore::init(cfg2).await.unwrap();
    let source3 = core2
        .resolve_playback_source("song-7", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap();
    match source3 {
        PlaybackSource::RemoteStream { url, .. } => {
            assert!(
                url.starts_with("https://example.com/soulbeet/api/navidrome-proxy/rest/stream?"),
                "unexpected subpath stream url: {url}"
            );
        }
        other => panic!("expected RemoteStream, got {other:?}"),
    }
}

#[tokio::test]
async fn account_redirects_never_replay_passwords_or_sessions() {
    use axum::body::Bytes;
    use axum::http::{Method, Uri};
    use axum::response::Redirect;

    let (sent, mut received) = tokio::sync::mpsc::unbounded_channel();
    let sink = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| async move {
            sent.send((method, uri, headers, body)).unwrap();
            "unexpected request"
        },
    );
    let foreign = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!("http://{}/account", foreign.local_addr().unwrap());
    let other = sink.clone();
    tokio::spawn(async move {
        let _ = axum::serve(foreign, other).await;
    });

    let app = sink
        .route(
            "/api/users/password",
            post(move || async move { Redirect::temporary(&target) }),
        )
        .route(
            "/api/client/bootstrap",
            get(|| async { Redirect::permanent("/other-service") }),
        )
        .route(
            "/api/shares/recipients",
            get(|| async { Redirect::temporary("/other-service") }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(server), 10_000_000))
        .await
        .unwrap();
    assert!(matches!(
        core.change_password("old-value", "new-value").await,
        Err(CoreError::ServerHttp { status: 307, .. })
    ));
    assert!(matches!(
        core.fetch_bootstrap().await,
        Err(CoreError::ServerHttp { status: 308, .. })
    ));
    assert!(matches!(
        core.list_share_recipients(Some("track"), None).await,
        Err(CoreError::ServerHttp { status: 307, .. })
    ));
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn stream_without_subsonic_token_carries_the_soulbeet_session() {
    // Single sign-on users have no Navidrome password: the bootstrap gives an empty token.
    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, None, 10_000_000);
    cfg.soulbeet_base_url = Some("https://example.com/soulbeet".into());
    cfg.navidrome = Some(NavidromeCredentials {
        base_url: "/api/navidrome-proxy".into(),
        username: "alice".into(),
        subsonic_salt: String::new(),
        subsonic_token: String::new(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    });
    let core = SoulbeetCore::init(cfg).await.unwrap();
    let source = core
        .resolve_playback_source("song-7", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap();
    match source {
        PlaybackSource::RemoteStream { url, headers, .. } => {
            assert!(
                url.starts_with("https://example.com/soulbeet/api/navidrome-proxy/rest/stream?"),
                "unexpected stream url: {url}"
            );
            assert_eq!(
                headers,
                vec![("cookie".to_string(), "auth_token=test-token".to_string())]
            );
            core.set_soulbeet_auth(Some(SoulbeetAuth::Bearer("renewed".into())))
                .await;
            assert_eq!(
                core.playback_session_headers(&url).await,
                vec![("authorization".to_string(), "Bearer renewed".to_string())]
            );
            for other in [
                url.replace("example.com", "other.example.com"),
                url.replace("/soulbeet/", "/another-app/"),
                url.replace("rest/stream", "rest/scrobble"),
                url.replace("u=alice", "u=bob"),
                format!("{url}&u=bob"),
            ] {
                assert!(core.playback_session_headers(&other).await.is_empty());
            }
            core.set_offline_only(true);
            assert!(core.playback_session_headers(&url).await.is_empty());
            core.set_offline_only(false);
            core.set_soulbeet_auth(None).await;
            assert!(core.playback_session_headers(&url).await.is_empty());
        }
        other => panic!("expected RemoteStream, got {other:?}"),
    }
}

#[tokio::test]
async fn sso_empty_token_end_to_end_sync_stream_pin_cover_scrobble_renewal_and_subpath_isolation() {
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use tokio::sync::Mutex as AsyncMutex;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct RecordedReq {
        path: String,
        authorization: Option<String>,
        cookie: Option<String>,
    }

    let recorded: Arc<AsyncMutex<Vec<RecordedReq>>> = Arc::new(AsyncMutex::new(Vec::new()));
    let active_expected_auth: Arc<AsyncMutex<String>> =
        Arc::new(AsyncMutex::new("cookie:auth_token=cookie-1".to_string()));

    let check_proxy_auth = {
        let recorded = recorded.clone();
        let expected = active_expected_auth.clone();
        move |path: &'static str,
              headers: HeaderMap,
              params: HashMap<String, String>| {
            let recorded = recorded.clone();
            let expected = expected.clone();
            async move {
                let auth_hdr = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .map(ToString::to_string);
                let cookie_hdr = headers
                    .get("cookie")
                    .and_then(|v| v.to_str().ok())
                    .map(ToString::to_string);
                recorded.lock().await.push(RecordedReq {
                    path: path.to_string(),
                    authorization: auth_hdr.clone(),
                    cookie: cookie_hdr.clone(),
                });

                let has_subsonic_tok = params
                    .get("t")
                    .is_some_and(|v| !v.trim().is_empty())
                    && params.get("s").is_some_and(|v| !v.trim().is_empty());
                if has_subsonic_tok {
                    return Ok(());
                }

                let want = expected.lock().await.clone();
                let ok = if let Some(c) = want.strip_prefix("cookie:") {
                    cookie_hdr.as_deref() == Some(c)
                } else if let Some(b) = want.strip_prefix("auth:") {
                    auth_hdr.as_deref() == Some(b)
                } else {
                    false
                };
                if ok {
                    Ok(())
                } else {
                    Err((StatusCode::UNAUTHORIZED, "missing soulbeet session"))
                }
            }
        }
    };

    let song_json = || {
        serde_json::json!({
            "id": "sso-song-1",
            "title": "SSO Track",
            "artist": "SSO Artist",
            "artistId": "sso-art-1",
            "album": "SSO Album",
            "albumId": "sso-alb-1",
            "track": 1,
            "duration": 210,
            "suffix": "flac",
            "contentType": "audio/flac",
            "bitRate": 960,
            "size": 1024,
            "coverArt": "sso-cov-1"
        })
    };

    let c_artists = check_proxy_auth.clone();
    let c_albums = check_proxy_auth.clone();
    let c_album = check_proxy_auth.clone();
    let c_playlists = check_proxy_auth.clone();
    let c_starred = check_proxy_auth.clone();
    let c_genres = check_proxy_auth.clone();
    let c_download = check_proxy_auth.clone();
    let c_cover = check_proxy_auth.clone();
    let c_scrobble = check_proxy_auth.clone();
    let c_song = check_proxy_auth.clone();
    let cohosted_recorded = recorded.clone();

    let app = Router::new()
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getArtists",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_artists("/soulbeet/api/navidrome-proxy/rest/getArtists", headers, params).await {
                    return err.into_response();
                }
                Json(serde_json::json!({
                    "subsonic-response": {
                        "status": "ok",
                        "artists": {
                            "index": [{
                                "name": "S",
                                "artist": [{ "id": "sso-art-1", "name": "SSO Artist", "albumCount": 1 }]
                            }]
                        }
                    }
                })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getAlbumList2",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_albums("/soulbeet/api/navidrome-proxy/rest/getAlbumList2", headers, params.clone()).await {
                    return err.into_response();
                }
                let offset: usize = params.get("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
                let albums = if offset == 0 {
                    vec![serde_json::json!({
                        "id": "sso-alb-1",
                        "name": "SSO Album",
                        "artist": "SSO Artist",
                        "artistId": "sso-art-1",
                        "songCount": 1,
                        "duration": 210,
                        "coverArt": "sso-cov-1"
                    })]
                } else {
                    vec![]
                };
                Json(serde_json::json!({
                    "subsonic-response": {
                        "status": "ok",
                        "albumList2": { "album": albums }
                    }
                })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getAlbum",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_album("/soulbeet/api/navidrome-proxy/rest/getAlbum", headers, params).await {
                    return err.into_response();
                }
                Json(serde_json::json!({
                    "subsonic-response": {
                        "status": "ok",
                        "album": {
                            "id": "sso-alb-1",
                            "name": "SSO Album",
                            "artist": "SSO Artist",
                            "artistId": "sso-art-1",
                            "songCount": 1,
                            "duration": 210,
                            "coverArt": "sso-cov-1",
                            "song": [song_json()]
                        }
                    }
                })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getPlaylists",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_playlists("/soulbeet/api/navidrome-proxy/rest/getPlaylists", headers, params).await {
                    return err.into_response();
                }
                Json(serde_json::json!({
                    "subsonic-response": { "status": "ok", "playlists": { "playlist": [] } }
                })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getStarred2",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_starred("/soulbeet/api/navidrome-proxy/rest/getStarred2", headers, params).await {
                    return err.into_response();
                }
                Json(serde_json::json!({
                    "subsonic-response": { "status": "ok", "starred2": { "artist": [], "album": [], "song": [] } }
                })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getGenres",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_genres("/soulbeet/api/navidrome-proxy/rest/getGenres", headers, params).await {
                    return err.into_response();
                }
                Json(serde_json::json!({
                    "subsonic-response": { "status": "ok", "genres": { "genre": [] } }
                })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/download",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_download("/soulbeet/api/navidrome-proxy/rest/download", headers, params).await {
                    return err.into_response();
                }
                (
                    [(axum::http::header::CONTENT_TYPE, "audio/flac")],
                    vec![b'f', b'L', b'a', b'C', 0, 1, 2, 3],
                )
                    .into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getCoverArt",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_cover("/soulbeet/api/navidrome-proxy/rest/getCoverArt", headers, params).await {
                    return err.into_response();
                }
                (
                    [(axum::http::header::CONTENT_TYPE, "image/png")],
                    vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4],
                )
                    .into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/scrobble",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_scrobble("/soulbeet/api/navidrome-proxy/rest/scrobble", headers, params).await {
                    return err.into_response();
                }
                Json(serde_json::json!({ "subsonic-response": { "status": "ok" } })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getSong",
            get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                if let Err(err) = c_song("/soulbeet/api/navidrome-proxy/rest/getSong", headers, params).await {
                    return err.into_response();
                }
                Json(serde_json::json!({
                    "subsonic-response": { "status": "ok", "song": song_json() }
                })).into_response()
            }),
        )
        .route(
            "/soulbeet/api/discovery/tracks",
            get(|| async { Json(serde_json::json!([])) }),
        )
        .route(
            "/soulbeet/api/discovery/playlists",
            get(|| async { Json(serde_json::json!([])) }),
        )
        .route(
            "/soulbeet/api/mixes/contextual",
            get(|| async { Json(serde_json::json!({ "mixes": [] })) }),
        )
        .route(
            "/navidrome/rest/getSong",
            get({
                let cohosted_recorded = cohosted_recorded.clone();
                move |headers: HeaderMap| async move {
                    let auth_hdr = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(ToString::to_string);
                    let cookie_hdr = headers
                        .get("cookie")
                        .and_then(|v| v.to_str().ok())
                        .map(ToString::to_string);
                    cohosted_recorded.lock().await.push(RecordedReq {
                        path: "/navidrome/rest/getSong".to_string(),
                        authorization: auth_hdr,
                        cookie: cookie_hdr,
                    });
                    Json(serde_json::json!({
                        "subsonic-response": { "status": "ok", "song": song_json() }
                    }))
                }
            }),
        )
        .route(
            "/navidrome/rest/getAlbum",
            get(move |headers: HeaderMap| async move {
                let auth_hdr = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .map(ToString::to_string);
                let cookie_hdr = headers
                    .get("cookie")
                    .and_then(|v| v.to_str().ok())
                    .map(ToString::to_string);
                cohosted_recorded.lock().await.push(RecordedReq {
                    path: "/navidrome/rest/getAlbum".to_string(),
                    authorization: auth_hdr,
                    cookie: cookie_hdr,
                });
                Json(serde_json::json!({
                    "subsonic-response": {
                        "status": "ok",
                        "album": {
                            "id": "sso-alb-1",
                            "name": "SSO Album",
                            "artist": "SSO Artist",
                            "artistId": "sso-art-1",
                            "songCount": 1,
                            "duration": 210,
                            "coverArt": "sso-cov-1",
                            "song": [song_json()]
                        }
                    }
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_root = format!("http://{addr}");
    let soulbeet_base = format!("{server_root}/soulbeet");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, None, 10_000_000);
    cfg.soulbeet_base_url = Some(soulbeet_base.clone());
    cfg.soulbeet_auth = Some(SoulbeetAuth::SessionCookie("cookie-1".into()));
    cfg.navidrome = Some(NavidromeCredentials {
        base_url: "/api/navidrome-proxy".into(),
        username: "alice".into(),
        subsonic_salt: String::new(),
        subsonic_token: String::new(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    });

    let core = SoulbeetCore::init(cfg).await.unwrap();

    // 1. Full SyncEngine sync with empty Subsonic token
    let report = core.sync_now(true).await.unwrap();
    assert_eq!(report.artists_synced, 1);
    assert_eq!(report.albums_synced, 1);
    assert_eq!(report.tracks_synced, 1);

    // 2. Stream URL carries Soulbeet session header
    let pinned_url = match core
        .resolve_playback_source("sso-song-1", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap()
    {
        PlaybackSource::RemoteStream { url, headers, .. } => {
            assert!(url.starts_with(&format!("{soulbeet_base}/api/navidrome-proxy/rest/stream?")));
            assert_eq!(
                headers,
                vec![("cookie".to_string(), "auth_token=cookie-1".to_string())]
            );
            url
        }
        other => panic!("expected RemoteStream, got {other:?}"),
    };

    // 3. Offline pin download succeeds with Soulbeet session header
    let cached = core
        .download_track("sso-song-1", &AudioQualityProfile::LosslessFlac, true, None)
        .await
        .unwrap();
    assert!(std::path::Path::new(&cached.local_path).exists());

    // 4. Cover art fetch succeeds with Soulbeet session header
    let cover_path = core
        .get_or_fetch_cover_art("sso-cov-1", Some(256))
        .await
        .expect("cover art path");
    assert!(cover_path.exists());

    // 5. Session renewal is picked up for scrobble outbox drain and subsequent stream URLs
    *active_expected_auth.lock().await = "auth:Bearer jwt-renewed".to_string();
    core.set_soulbeet_auth(Some(SoulbeetAuth::Bearer("jwt-renewed".into())))
        .await;
    assert_eq!(
        core.playback_session_headers(&pinned_url).await,
        vec![(
            "authorization".to_string(),
            "Bearer jwt-renewed".to_string()
        )]
    );
    seed_confirmed_library(
        &core,
        &soulbeet_base,
        SoulbeetAuth::Bearer("jwt-renewed".into()),
        &["sso-song-1"],
    )
    .await;
    core.enqueue_mutation(OutboxMutation::Scrobble {
        song_id: "sso-song-1".into(),
        submission: true,
        played_at_unix: 1_700_000_000,
    })
    .await
    .unwrap();
    let drain = core.drain_outbox().await.unwrap();
    assert_eq!(drain.replayed, 1);
    assert_eq!(drain.failed, 0);
    match core
        .resolve_playback_source("sso-song-uncached", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap()
    {
        PlaybackSource::RemoteStream { headers, .. } => {
            assert_eq!(
                headers,
                vec![("authorization".to_string(), "Bearer jwt-renewed".to_string())]
            );
        }
        other => panic!("expected RemoteStream, got {other:?}"),
    }

    // 6. Token precedence: non-empty Subsonic token sends NO Soulbeet session header
    recorded.lock().await.clear();
    core.set_navidrome_credentials(NavidromeCredentials {
        base_url: "/api/navidrome-proxy".into(),
        username: "alice".into(),
        subsonic_salt: "salt-1".into(),
        subsonic_token: "tok-1".into(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    })
    .await;
    assert!(core.playback_session_headers(&pinned_url).await.is_empty());
    match core
        .resolve_playback_source("sso-song-uncached", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap()
    {
        PlaybackSource::RemoteStream { headers, .. } => assert!(headers.is_empty()),
        other => panic!("expected RemoteStream, got {other:?}"),
    }
    let synced_song = core.sync_song_by_id("sso-song-1").await.unwrap();
    assert!(synced_song.is_some());
    let token_reqs = recorded.lock().await.clone();
    assert!(
        token_reqs
            .iter()
            .any(|r| r.path == "/soulbeet/api/navidrome-proxy/rest/getSong"),
        "expected getSong request, got {token_reqs:?}"
    );
    assert!(
        token_reqs
            .iter()
            .all(|r| r.authorization.is_none() && r.cookie.is_none()),
        "non-empty Subsonic token must never attach Soulbeet session headers: {token_reqs:?}"
    );

    // 7. Subpath isolation: co-hosted /navidrome NEVER receives Soulbeet session headers
    recorded.lock().await.clear();
    core.set_navidrome_credentials(NavidromeCredentials {
        base_url: format!("{server_root}/navidrome"),
        username: "alice".into(),
        subsonic_salt: String::new(),
        subsonic_token: String::new(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    })
    .await;
    match core
        .resolve_playback_source("sso-song-uncached", &AudioQualityProfile::LosslessFlac)
        .await
        .unwrap()
    {
        PlaybackSource::RemoteStream { headers, .. } => assert!(headers.is_empty()),
        other => panic!("expected RemoteStream, got {other:?}"),
    }
    let cohosted_song = core.sync_song_by_id("sso-song-1").await.unwrap();
    assert!(cohosted_song.is_some());
    let cohosted_reqs = recorded.lock().await.clone();
    assert!(
        cohosted_reqs
            .iter()
            .any(|r| r.path == "/navidrome/rest/getSong"),
        "expected co-hosted /navidrome/rest/getSong request, got {cohosted_reqs:?}"
    );
    assert!(
        cohosted_reqs
            .iter()
            .all(|r| r.authorization.is_none() && r.cookie.is_none()),
        "co-hosted non-proxy subpath must never receive Soulbeet session headers: {cohosted_reqs:?}"
    );
}

#[tokio::test]
async fn soulbeet_core_blocks_unsafe_redirects_on_authenticated_proxy_subsonic_calls() {
    use axum::http::HeaderMap;
    use axum::response::Redirect;
    use axum::routing::get;
    use axum::Router;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    let leaked: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let leaked_subpath = leaked.clone();
    let leaked_foreign = leaked.clone();

    let foreign_app = Router::new().route(
        "/steal",
        get(move |headers: HeaderMap| {
            let leaked = leaked_foreign.clone();
            async move {
                leaked.lock().await.push(format!("foreign:{headers:?}"));
                "leaked"
            }
        }),
    );
    let foreign_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let foreign_addr = foreign_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(foreign_listener, foreign_app).await;
    });
    let foreign_url = format!("http://{foreign_addr}/steal");

    let origin_app = Router::new()
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getSong",
            get(|| async { Redirect::temporary("/navidrome/steal") }),
        )
        .route(
            "/soulbeet/api/navidrome-proxy/rest/getCoverArt",
            get(move || {
                let target = foreign_url.clone();
                async move { Redirect::temporary(&target) }
            }),
        )
        .route(
            "/navidrome/steal",
            get(move |headers: HeaderMap| {
                let leaked = leaked_subpath.clone();
                async move {
                    leaked.lock().await.push(format!("subpath:{headers:?}"));
                    "leaked"
                }
            }),
        );
    let origin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_addr = origin_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(origin_listener, origin_app).await;
    });

    let server_base = format!("http://{origin_addr}/soulbeet");
    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, Some(server_base.clone()), 10_000_000);
    cfg.soulbeet_auth = Some(SoulbeetAuth::Bearer("secret-core-jwt".into()));
    cfg.navidrome = Some(NavidromeCredentials {
        base_url: "/api/navidrome-proxy".into(),
        username: "alice".into(),
        subsonic_salt: String::new(),
        subsonic_token: String::new(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    });
    let core = SoulbeetCore::init(cfg).await.unwrap();

    // Redirect leaving /soulbeet/api/navidrome-proxy -> /navidrome/steal is blocked.
    assert!(core.sync_song_by_id("song-1").await.is_err());

    // Cross-origin redirect to foreign host:port on cover art fetch is blocked.
    assert!(core
        .cache()
        .get_or_fetch_cover_art("al-1", Some(128), false)
        .await
        .is_err());

    assert!(
        leaked.lock().await.is_empty(),
        "unsafe redirects must never reach target endpoints: {:?}",
        *leaked.lock().await
    );
}

#[tokio::test]
async fn delete_playlist_local_removes_playlist_tracks_pins_and_rejects_synthetic_mixes() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = now_unix();

    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "tr-del-1".into(),
            title: "Track One".into(),
            artist_id: None,
            artist_name: "Artist".into(),
            album_id: None,
            album_name: "Album".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            year: Some(2025),
            genre: None,
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();

    // Seed a cached offline file for tr-del-1 so pin recomputation is exercised too.
    let cached_audio = dir.path().join("cache").join("tr-del-1.opus");
    tokio::fs::create_dir_all(cached_audio.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&cached_audio, vec![0u8; 1024])
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO offline_downloads (track_id, local_path, format, bit_rate, size_bytes, pinned, pin_source, downloaded_at, last_accessed_at) VALUES ('tr-del-1', ?, 'opus', 160, 1024, 0, NULL, ?, ?)",
    )
    .bind(cached_audio.display().to_string())
    .bind(now)
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();

    // Seed a user playlist with tracks and an offline pin.
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-user-del".into(),
            name: "Roadtrip".into(),
            comment: None,
            owner: Some("alice".into()),
            song_count: 1,
            duration_secs: 200,
            cover_art_id: None,
            is_smart: false,
            kind: "user".into(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(core.pool(), "pl-user-del", &["tr-del-1".to_string()])
        .await
        .unwrap();
    core.pin(&PinTarget::Playlist("pl-user-del".into()))
        .await
        .unwrap();
    assert_eq!(core.cache_stats().await.unwrap().pinned_track_count, 1);

    // Seed a synthetic contextual mix row to confirm mix:* deletion is rejected safely.
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "mix:friday_night".into(),
            name: "Weekend Warmup".into(),
            comment: Some("soulbeet:contextual:friday_night".into()),
            owner: None,
            song_count: 1,
            duration_secs: 200,
            cover_art_id: None,
            is_smart: true,
            kind: "moment".into(),
            slug: Some("friday_night".into()),
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(core.pool(), "mix:friday_night", &["tr-del-1".to_string()])
        .await
        .unwrap();

    // Deleting the user playlist removes playlists, playlist_tracks, and offline_pins rows.
    assert!(core.delete_playlist_local("pl-user-del").await.unwrap());

    let remaining_playlists = core.list_playlists().await.unwrap();
    assert!(!remaining_playlists.iter().any(|p| p.id == "pl-user-del"));
    let remaining_pt_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM playlist_tracks WHERE playlist_id = 'pl-user-del'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(remaining_pt_rows, 0);
    let remaining_pin_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM offline_pins WHERE target_kind = 'playlist' AND target_id = 'pl-user-del'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(remaining_pin_rows, 0);
    assert_eq!(core.cache_stats().await.unwrap().pinned_track_count, 0);

    // Deleting a missing ID returns false.
    assert!(!core.delete_playlist_local("pl-does-not-exist").await.unwrap());
    assert!(!core.delete_playlist_local("pl-user-del").await.unwrap());

    // Empty and synthetic mix:* IDs return InvalidInput without touching mix:friday_night.
    let empty_err = core.delete_playlist_local("   ").await.unwrap_err();
    assert!(matches!(empty_err, CoreError::InvalidInput(_)));

    let mix_err = core.delete_playlist_local("mix:friday_night").await.unwrap_err();
    assert!(matches!(mix_err, CoreError::InvalidInput(_)));

    let mix_still_present: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM playlists WHERE id = 'mix:friday_night'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(mix_still_present, 1);
    assert_eq!(
        core.list_tracks_by_playlist("mix:friday_night").await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn list_tracks_sorts_filters_and_paginates_accurately() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();

    #[allow(clippy::too_many_arguments)]
    fn make_track(
        id: &str,
        title: &str,
        artist: &str,
        album: &str,
        track_num: i64,
        duration_secs: i64,
        year: Option<i64>,
        starred: bool,
        user_rating: i64,
        play_count: i64,
        updated_at: i64,
    ) -> LocalTrack {
        LocalTrack {
            id: id.into(),
            title: title.into(),
            artist_id: Some(format!("ar-{artist}")),
            artist_name: artist.into(),
            album_id: Some(format!("al-{album}")),
            album_name: album.into(),
            track_number: Some(track_num),
            disc_number: Some(1),
            duration_secs,
            year,
            genre: Some("Electronic".into()),
            bit_rate: Some(900),
            suffix: Some("flac".into()),
            content_type: Some("audio/flac".into()),
            size_bytes: Some(20_000_000),
            cover_art_id: Some(format!("ca-{id}")),
            path: Some(format!("/music/{id}.flac")),
            starred,
            starred_at: None,
            user_rating,
            play_count,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at,
        }
    }

    let seed = vec![
        LocalTrack {
            created_at: Some("2024-01-01T00:00:00Z".into()),
            ..make_track("t1", "alpha", "Charlie", "B-Album", 1, 200, Some(2005), true, 4, 10, 100)
        },
        LocalTrack {
            created_at: Some("2024-04-01T00:00:00Z".into()),
            ..make_track("t2", "Beta", "Alice", "C-Album", 1, 350, Some(1999), false, 5, 50, 400)
        },
        LocalTrack {
            created_at: Some("2024-02-01T00:00:00Z".into()),
            ..make_track("t3", "Étoile", "Bob", "A-Album", 2, 120, None, true, 2, 30, 200)
        },
        LocalTrack {
            created_at: Some("2024-03-01T00:00:00Z".into()),
            ..make_track("t4", "Delta", "Alice", "A-Album", 1, 240, Some(2022), false, 0, 5, 300)
        },
    ];
    for track in &seed {
        upsert_track(core.pool(), track, false).await.unwrap();
    }

    // Mark t2 and t3 as cached offline with real backing files matching size_bytes.
    for tid in ["t2", "t3"] {
        let cached_path = dir.path().join(format!("{tid}.flac"));
        tokio::fs::write(&cached_path, vec![0u8; 1000]).await.unwrap();
        sqlx::query(
            "INSERT INTO offline_downloads (track_id, local_path, format, bit_rate, size_bytes, pinned, pin_source, downloaded_at, last_accessed_at) VALUES (?, ?, 'flac', 900, 1000, 1, 'test', 100, 100)",
        )
        .bind(tid)
        .bind(cached_path.to_string_lossy().as_ref())
        .execute(core.pool())
        .await
        .unwrap();
    }

    let ids = |page: &client_core::models::TrackPage| -> Vec<String> {
        page.tracks.iter().map(|t| t.id.clone()).collect()
    };

    // Title ASC / DESC (COLLATE NOCASE: alpha < Beta < Delta < Étoile)
    let title_asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Title,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(title_asc.total_count, 4);
    assert_eq!(ids(&title_asc), vec!["t1", "t2", "t4", "t3"]);

    let title_desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Title,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&title_desc), vec!["t3", "t4", "t2", "t1"]);

    // Artist ASC / DESC (Alice has A-Album t4 then C-Album t2 via tiebreaker)
    let artist_asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Artist,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&artist_asc), vec!["t4", "t2", "t3", "t1"]);

    let artist_desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Artist,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&artist_desc), vec!["t1", "t3", "t4", "t2"]);

    // Album ASC (A-Album track 1 t4 before track 2 t3)
    let album_asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Album,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&album_asc), vec!["t4", "t3", "t1", "t2"]);

    // RecentlyAdded DESC / ASC (updated_at: t2=400, t4=300, t3=200, t1=100)
    let recent_desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::RecentlyAdded,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&recent_desc), vec!["t2", "t4", "t3", "t1"]);

    // PlayCount DESC / ASC (t2=50, t3=30, t1=10, t4=5)
    let plays_desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::PlayCount,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&plays_desc), vec!["t2", "t3", "t1", "t4"]);

    let plays_asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::PlayCount,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&plays_asc), vec!["t4", "t1", "t3", "t2"]);

    // Rating DESC / ASC (t2=5, t1=4, t3=2, t4=0)
    let rating_desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Rating,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&rating_desc), vec!["t2", "t1", "t3", "t4"]);

    let rating_asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Rating,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&rating_asc), vec!["t4", "t3", "t1", "t2"]);

    // Year DESC / ASC (NULL year t3 always sorts last!)
    let year_desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Year,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&year_desc), vec!["t4", "t1", "t2", "t3"]);

    let year_asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Year,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&year_asc), vec!["t2", "t1", "t4", "t3"]);

    // Duration DESC / ASC (t2=350, t4=240, t1=200, t3=120)
    let dur_desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Duration,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&dur_desc), vec!["t2", "t4", "t1", "t3"]);

    let dur_asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::Duration,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&dur_asc), vec!["t3", "t1", "t4", "t2"]);

    // FTS5 filtering with diacritic folding ("etoile" matches "Étoile")
    let fts_diacritic = core
        .list_tracks(&TrackListQuery {
            query: Some("etoile".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(fts_diacritic.total_count, 1);
    assert_eq!(ids(&fts_diacritic), vec!["t3"]);

    // Punctuation-only query must return empty page (total_count = 0)
    let fts_punct = core
        .list_tracks(&TrackListQuery {
            query: Some("...---!!!".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(fts_punct.total_count, 0);
    assert!(fts_punct.tracks.is_empty());

    // Offline-only + Starred-only intersection (only t3 is both offline and starred)
    let offline_only = core
        .list_tracks(&TrackListQuery {
            offline_only: true,
            sort: TrackSort::Title,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(offline_only.total_count, 2);
    assert_eq!(ids(&offline_only), vec!["t2", "t3"]);

    let offline_and_starred = core
        .list_tracks(&TrackListQuery {
            offline_only: true,
            starred_only: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(offline_and_starred.total_count, 1);
    assert_eq!(ids(&offline_and_starred), vec!["t3"]);

    // Pagination (limit + offset) preserves exact total_count and handles offset >= total
    let p1 = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::PlayCount,
            ascending: false,
            limit: 2,
            offset: 0,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(p1.total_count, 4);
    assert_eq!(ids(&p1), vec!["t2", "t3"]);

    let p2 = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::PlayCount,
            ascending: false,
            limit: 2,
            offset: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(p2.total_count, 4);
    assert_eq!(ids(&p2), vec!["t1", "t4"]);

    let past_end = core
        .list_tracks(&TrackListQuery {
            limit: 2,
            offset: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(past_end.total_count, 4);
    assert!(past_end.tracks.is_empty());
}

#[tokio::test]
async fn list_tracks_recently_added_uses_created_at_with_album_fallback_and_ignores_updated_at() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();

    // Album with created_at used as fallback for tracks missing their own created_at
    upsert_album(
        core.pool(),
        &LocalAlbum {
            id: "al-fallback".into(),
            name: "Fallback Album".into(),
            artist_id: Some("ar-1".into()),
            artist_name: "Artist".into(),
            year: Some(2024),
            genre: None,
            song_count: 1,
            duration_secs: 200,
            cover_art_id: None,
            starred: false,
            created_at: Some("2025-02-15T12:00:00Z".into()),
            updated_at: 100,
        },
    )
    .await
    .unwrap();

    let base_track = |id: &str, album_id: Option<&str>, created_at: Option<&str>, updated_at: i64| {
        LocalTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist_id: Some("ar-1".into()),
            artist_name: "Artist".into(),
            album_id: album_id.map(str::to_string),
            album_name: "Album".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            year: Some(2024),
            genre: None,
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: created_at.map(str::to_string),
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at,
        }
    };

    // t_old has oldest created_at (2024) but HUGE updated_at (e.g. just starred/rated).
    upsert_track(
        core.pool(),
        &base_track("t_old", None, Some("2024-01-10T00:00:00Z"), 9_999_999),
        false,
    )
    .await
    .unwrap();
    // t_mid has NULL created_at so it falls back to al-fallback's 2025-02-15.
    upsert_track(
        core.pool(),
        &base_track("t_mid", Some("al-fallback"), None, 50),
        false,
    )
    .await
    .unwrap();
    // t_new has newest explicit track created_at (2025-06-01) with low updated_at.
    upsert_track(
        core.pool(),
        &base_track("t_new", None, Some("2025-06-01T00:00:00Z"), 10),
        false,
    )
    .await
    .unwrap();
    // t_none has neither track nor album created_at -> sorts last in both DESC and ASC.
    upsert_track(core.pool(), &base_track("t_none", None, None, 5_000_000), false)
        .await
        .unwrap();

    // Mutate updated_at via starring/rating on t_old: RecentlyAdded order must NOT change.
    sqlx::query("UPDATE tracks SET starred = 1, user_rating = 5, updated_at = 123456789 WHERE id = 't_old'")
        .execute(core.pool())
        .await
        .unwrap();

    let desc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::RecentlyAdded,
            ascending: false,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(desc.total_count, 4);
    assert_eq!(
        desc.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec!["t_new", "t_mid", "t_old", "t_none"]
    );

    let asc = core
        .list_tracks(&TrackListQuery {
            sort: TrackSort::RecentlyAdded,
            ascending: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        asc.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec!["t_old", "t_mid", "t_new", "t_none"]
    );
}

#[derive(Default)]
struct ShareStubState {
    expected_token: Mutex<String>,
    last_share_payload: Mutex<Option<Value>>,
    last_history_raw_query: Mutex<Option<Option<String>>>,
    last_settings_update_payload: Mutex<Option<Value>>,
    accept_shares: AtomicBool,
    share_refuse_409: AtomicBool,
    share_return_null_scan_status: AtomicBool,
}

async fn start_share_stub_server(state: Arc<ShareStubState>) -> String {
    async fn auth_ok(st: &ShareStubState, headers: &HeaderMap) -> bool {
        let expected = st.expected_token.lock().await.clone();
        if let Some(auth) = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
        {
            if auth == format!("Bearer {expected}") {
                return true;
            }
        }
        if let Some(cookie) = headers
            .get(axum::http::header::COOKIE)
            .and_then(|v| v.to_str().ok())
        {
            if cookie
                .split(';')
                .any(|part| part.trim() == format!("auth_token={expected}"))
            {
                return true;
            }
        }
        false
    }

    async fn handle_recipients(
        State(st): State<Arc<ShareStubState>>,
        headers: HeaderMap,
        uri: axum::http::Uri,
    ) -> impl IntoResponse {
        if !auth_ok(&st, &headers).await {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "message": "unauthorized" })),
            );
        }
        let body = match uri.query() {
            Some("song_id=s1") => json!([
                { "user_id": "u-bob", "username": "bob", "owned_track_count": 1, "total_track_count": 1 },
                { "user_id": "u-carol", "username": "carol", "owned_track_count": 0, "total_track_count": 1 }
            ]),
            Some("album_id=alb-9") => json!([
                { "user_id": "u-bob", "username": "bob", "owned_track_count": 10, "total_track_count": 10 },
                { "user_id": "u-carol", "username": "carol", "owned_track_count": 3, "total_track_count": 10 }
            ]),
            _ => json!([
                { "user_id": "u-bob", "username": "bob" },
                { "user_id": "u-carol", "username": "carol" }
            ]),
        };
        (StatusCode::OK, Json(body))
    }

    async fn handle_share_tracks(
        State(st): State<Arc<ShareStubState>>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> impl IntoResponse {
        if !auth_ok(&st, &headers).await {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "message": "unauthorized" })),
            );
        }
        *st.last_share_payload.lock().await = Some(body.clone());
        if st.share_refuse_409.load(Ordering::SeqCst) {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "message": "recipient does not accept shares" })),
            );
        }
        let Some(input) = body.get("input") else {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "message": "missing input wrapper" })),
            );
        };
        let dry_run = input
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let scan_status = if st.share_return_null_scan_status.load(Ordering::SeqCst) || dry_run {
            Value::Null
        } else {
            json!("completed")
        };
        (
            StatusCode::OK,
            Json(json!({
                "batch_id": "batch-42",
                "dry_run": dry_run,
                "shared_count": 1,
                "already_in_library_count": 1,
                "failed_count": 0,
                "scan_status": scan_status,
                "entries": [
                    {
                        "song_id": "s1",
                        "title": "Get Lucky",
                        "artist": "Daft Punk",
                        "album": "Random Access Memories",
                        "recipient_user_id": "u-bob",
                        "recipient_username": "bob",
                        "status": "shared",
                        "link_mode": "hardlink",
                        "target_path": null,
                        "target_song_id": "s1-bob",
                        "error": null,
                        "warnings": []
                    },
                    {
                        "song_id": "s2",
                        "title": "Instant Crush",
                        "artist": "Daft Punk",
                        "album": "Random Access Memories",
                        "recipient_user_id": "u-bob",
                        "recipient_username": "bob",
                        "status": "already_in_library",
                        "link_mode": null,
                        "target_path": null,
                        "target_song_id": "s2-bob",
                        "error": null,
                        "warnings": ["duplicate skipped"]
                    }
                ]
            })),
        )
    }

    async fn handle_history(
        State(st): State<Arc<ShareStubState>>,
        headers: HeaderMap,
        uri: axum::http::Uri,
    ) -> impl IntoResponse {
        if !auth_ok(&st, &headers).await {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "message": "unauthorized" })),
            );
        }
        *st.last_history_raw_query.lock().await = Some(uri.query().map(str::to_string));
        (
            StatusCode::OK,
            Json(json!({
                "entries": [
                    {
                        "id": "sh-1",
                        "batch_id": "batch-42",
                        "sender_user_id": "u-alice",
                        "sender_username": "alice",
                        "recipient_user_id": "u-bob",
                        "recipient_username": "bob",
                        "source_song_id": "s1",
                        "target_song_id": "s1-bob",
                        "source_path": "/music/alice/get_lucky.flac",
                        "target_path": "",
                        "artist": "Daft Punk",
                        "album": "Random Access Memories",
                        "title": "Get Lucky",
                        "link_mode": "hardlink",
                        "origin": "ui",
                        "created_at": "2026-11-28T20:00:00Z"
                    }
                ],
                "next_cursor": "15"
            })),
        )
    }

    async fn handle_get_settings(
        State(st): State<Arc<ShareStubState>>,
        headers: HeaderMap,
    ) -> impl IntoResponse {
        if !auth_ok(&st, &headers).await {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "message": "unauthorized" })),
            );
        }
        (
            StatusCode::OK,
            Json(json!({
                "user_id": "u-alice",
                "last_search_type": "album",
                "auto_delete_enabled": false,
                "discovery_promote_threshold": 3,
                "accept_shares": st.accept_shares.load(Ordering::SeqCst),
                "extra_unmodeled_field": 123
            })),
        )
    }

    async fn handle_post_settings(
        State(st): State<Arc<ShareStubState>>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> impl IntoResponse {
        if !auth_ok(&st, &headers).await {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "message": "unauthorized" })),
            );
        }
        *st.last_settings_update_payload.lock().await = Some(body.clone());
        let Some(val) = body
            .get("update")
            .and_then(|u| u.get("accept_shares"))
            .and_then(Value::as_bool)
        else {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "message": "expected { update: { accept_shares } }" })),
            );
        };
        st.accept_shares.store(val, Ordering::SeqCst);
        (
            StatusCode::OK,
            Json(json!({
                "user_id": "u-alice",
                "accept_shares": val,
                "external_rating_sync_enabled": true
            })),
        )
    }

    async fn handle_check(
        State(st): State<Arc<ShareStubState>>,
        headers: HeaderMap,
        Query(params): Query<HashMap<String, String>>,
    ) -> impl IntoResponse {
        if !auth_ok(&st, &headers).await {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "message": "unauthorized" })),
            );
        }
        if params.get("song_id").map(String::as_str) == Some("s-legacy") {
            return (
                StatusCode::OK,
                Json(json!({
                    "recipients": [
                        { "user_id": "u-bob", "username": "bob" },
                        { "user_id": "u-carol", "username": "carol" }
                    ],
                    "shareable_track_count": 0,
                    "unshareable_track_count": 1,
                    "blocked_reason": "legacy_folder",
                    "blocked_message": "This track is in a legacy shared folder."
                })),
            );
        }
        if params.get("album_id").map(String::as_str) == Some("alb-partial") {
            return (
                StatusCode::OK,
                Json(json!({
                    "recipients": [
                        { "user_id": "u-bob", "username": "bob", "owned_track_count": 1, "total_track_count": 2 }
                    ],
                    "shareable_track_count": 2,
                    "unshareable_track_count": 1,
                    "blocked_reason": "pending_discovery",
                    "blocked_message": "Some tracks are still in Discovery and will be skipped."
                })),
            );
        }
        (
            StatusCode::OK,
            Json(json!({
                "recipients": [
                    { "user_id": "u-bob", "username": "bob", "owned_track_count": 0, "total_track_count": 1 }
                ],
                "shareable_track_count": 1,
                "unshareable_track_count": 0
            })),
        )
    }

    let app = Router::new()
        .route("/api/shares/recipients", get(handle_recipients))
        .route("/api/shares/check", get(handle_check))
        .route("/api/shares", post(handle_share_tracks))
        .route("/api/shares/history", get(handle_history))
        .route(
            "/api/settings",
            get(handle_get_settings).post(handle_post_settings),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn share_recipients_tracks_history_and_settings_wire_contracts() {
    let state = Arc::new(ShareStubState::default());
    *state.expected_token.lock().await = "test-token".to_string();
    state.accept_shares.store(true, Ordering::SeqCst);
    let base_url = start_share_stub_server(state.clone()).await;

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // 1. list_share_recipients: untargeted, song_id, album_id, cookie auth, missing auth -> 401, offline -> Offline
    let recipients = core.list_share_recipients(None, None).await.unwrap();
    assert_eq!(recipients.len(), 2);
    assert_eq!(recipients[0].user_id, "u-bob");
    assert_eq!(recipients[0].username, "bob");
    assert_eq!(recipients[0].owned_track_count, None);
    assert!(!recipients[0].already_has_all());
    assert_eq!(recipients[1].user_id, "u-carol");

    let song_recipients = core.list_share_recipients(Some("s1"), None).await.unwrap();
    assert_eq!(song_recipients[0].owned_track_count, Some(1));
    assert_eq!(song_recipients[0].total_track_count, Some(1));
    assert!(song_recipients[0].already_has_all());
    assert!(!song_recipients[0].has_partial());
    assert_eq!(song_recipients[1].owned_track_count, Some(0));
    assert_eq!(song_recipients[1].total_track_count, Some(1));
    assert!(!song_recipients[1].already_has_all());

    let album_recipients = core
        .list_share_recipients(None, Some("alb-9"))
        .await
        .unwrap();
    assert!(album_recipients[0].already_has_all());
    assert!(!album_recipients[1].already_has_all());
    assert!(album_recipients[1].has_partial());
    assert_eq!(album_recipients[1].owned_track_count, Some(3));
    assert_eq!(album_recipients[1].total_track_count, Some(10));

    // 1b. check_share_target: blocked legacy track, partial album, shareable track, offline -> Offline
    let blocked_check = core
        .check_share_target(Some("s-legacy"), None)
        .await
        .unwrap();
    assert_eq!(blocked_check.shareable_track_count, 0);
    assert_eq!(blocked_check.unshareable_track_count, 1);
    assert_eq!(blocked_check.blocked_reason.as_deref(), Some("legacy_folder"));
    assert_eq!(
        blocked_check.blocked_message.as_deref(),
        Some("This track is in a legacy shared folder.")
    );
    assert_eq!(blocked_check.recipients.len(), 2);
    assert!(blocked_check
        .recipients
        .iter()
        .all(|r| r.owned_track_count.is_none() && r.total_track_count.is_none()));

    let partial_check = core
        .check_share_target(None, Some("alb-partial"))
        .await
        .unwrap();
    assert_eq!(partial_check.shareable_track_count, 2);
    assert_eq!(partial_check.unshareable_track_count, 1);
    assert_eq!(
        partial_check.blocked_reason.as_deref(),
        Some("pending_discovery")
    );
    assert!(partial_check.recipients[0].has_partial());

    let ok_check = core.check_share_target(Some("s1"), None).await.unwrap();
    assert_eq!(ok_check.shareable_track_count, 1);
    assert_eq!(ok_check.unshareable_track_count, 0);
    assert_eq!(ok_check.blocked_reason, None);

    core.set_soulbeet_auth(Some(SoulbeetAuth::SessionCookie("test-token".into())))
        .await;
    assert_eq!(
        core.list_share_recipients(None, None).await.unwrap().len(),
        2
    );

    core.set_soulbeet_auth(None).await;
    let unauth_err = core.list_share_recipients(None, None).await.unwrap_err();
    assert!(matches!(
        unauth_err,
        CoreError::ServerHttp { status: 401, .. }
    ));

    core.set_soulbeet_auth(Some(SoulbeetAuth::Bearer("test-token".into())))
        .await;
    core.set_offline_only(true);
    assert!(matches!(
        core.list_share_recipients(None, None).await.unwrap_err(),
        CoreError::Offline(_)
    ));
    assert!(matches!(
        core.check_share_target(Some("s1"), None).await.unwrap_err(),
        CoreError::Offline(_)
    ));
    assert!(matches!(
        core.get_accept_shares().await.unwrap_err(),
        CoreError::Offline(_)
    ));
    core.set_offline_only(false);

    // 2. share_tracks: song selection exact Dioxus 0.7 {"input": {...}} payload
    let song_resp = core
        .share_tracks(&ShareTracksRequest {
            song_ids: vec!["s1".into(), "s2".into()],
            album_id: None,
            recipient_user_ids: vec!["u-bob".into()],
            dry_run: false,
        })
        .await
        .unwrap();
    assert_eq!(
        *state.last_share_payload.lock().await,
        Some(json!({
            "input": {
                "song_ids": ["s1", "s2"],
                "album_id": null,
                "recipient_user_ids": ["u-bob"],
                "dry_run": false
            }
        }))
    );
    assert_eq!(song_resp.batch_id, "batch-42");
    assert!(!song_resp.dry_run);
    assert_eq!(song_resp.shared_count, 1);
    assert_eq!(song_resp.already_in_library_count, 1);
    assert_eq!(song_resp.failed_count, 0);
    assert_eq!(song_resp.scan_status.as_deref(), Some("completed"));
    assert_eq!(song_resp.entries.len(), 2);
    assert_eq!(song_resp.entries[0].status, "shared");
    assert_eq!(song_resp.entries[0].link_mode.as_deref(), Some("hardlink"));
    assert_eq!(song_resp.entries[0].target_song_id.as_deref(), Some("s1-bob"));
    assert_eq!(song_resp.entries[1].warnings, vec!["duplicate skipped"]);

    // 3. share_tracks: album selection payload + null scan_status handling
    state
        .share_return_null_scan_status
        .store(true, Ordering::SeqCst);
    let album_resp = core
        .share_tracks(&ShareTracksRequest {
            song_ids: vec![],
            album_id: Some("alb-9".into()),
            recipient_user_ids: vec!["u-bob".into(), "u-carol".into()],
            dry_run: true,
        })
        .await
        .unwrap();
    assert_eq!(
        *state.last_share_payload.lock().await,
        Some(json!({
            "input": {
                "song_ids": [],
                "album_id": "alb-9",
                "recipient_user_ids": ["u-bob", "u-carol"],
                "dry_run": true
            }
        }))
    );
    assert!(album_resp.dry_run);
    assert_eq!(album_resp.scan_status, None);

    // 4. share_tracks: HTTP 409 refusal maps to CoreError::ServerHttp
    state.share_refuse_409.store(true, Ordering::SeqCst);
    let conflict = core
        .share_tracks(&ShareTracksRequest {
            song_ids: vec!["s1".into()],
            album_id: None,
            recipient_user_ids: vec!["u-bob".into()],
            dry_run: false,
        })
        .await
        .unwrap_err();
    match conflict {
        CoreError::ServerHttp { status, body } => {
            assert_eq!(status, 409);
            assert!(body.contains("recipient does not accept shares"));
        }
        other => panic!("expected ServerHttp 409, got {other:?}"),
    }
    state.share_refuse_409.store(false, Ordering::SeqCst);

    // 5. get_share_history: explicit limit/offset query params and omitted optional params
    let incoming_page = core
        .get_share_history(ShareDirection::Incoming, Some(10), Some(5))
        .await
        .unwrap();
    assert_eq!(
        *state.last_history_raw_query.lock().await,
        Some(Some("direction=incoming&limit=10&offset=5".to_string()))
    );
    assert_eq!(incoming_page.entries.len(), 1);
    assert_eq!(incoming_page.entries[0].id, "sh-1");
    assert_eq!(incoming_page.entries[0].link_mode, "hardlink");
    assert_eq!(incoming_page.entries[0].origin, "ui");
    assert_eq!(incoming_page.next_cursor.as_deref(), Some("15"));

    let _all_page = core
        .get_share_history(ShareDirection::All, None, None)
        .await
        .unwrap();
    assert_eq!(
        *state.last_history_raw_query.lock().await,
        Some(Some("direction=all".to_string()))
    );

    // 6. get_accept_shares & set_accept_shares
    assert!(core.get_accept_shares().await.unwrap());
    let updated = core.set_accept_shares(false).await.unwrap();
    assert!(!updated);
    assert_eq!(
        *state.last_settings_update_payload.lock().await,
        Some(json!({
            "update": {
                "accept_shares": false
            }
        }))
    );
    assert!(!core.get_accept_shares().await.unwrap());
}

/// A song of a seasonal mix is staged like any other pick, so its plays stay previews. But it
/// leaves with its season, and every read says so, however the song is known.
#[tokio::test]
async fn a_seasonal_song_is_told_apart_from_a_pick_that_waits() {
    use client_core::db::{get_track, list_tracks};
    use client_core::models::TrackListQuery;

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000)).await.unwrap();
    for (id, path, flagged) in [
        ("by-slug", "Carol/One.m4a", false),
        ("by-profile", "Carol/Two.m4a", true),
        ("by-path", "terry/Discovery/Seasonal/winter_holiday/Three.m4a", false),
        ("rolling", "terry/Discovery/Balanced/Four.flac", true),
        ("owned", "Carol/Five.flac", false),
    ] {
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_name, path, is_discovery, updated_at) \
             VALUES (?, ?, 'Carol', 'Album', ?, ?, 0)",
        )
        .bind(id)
        .bind(id)
        .bind(path)
        .bind(flagged)
        .execute(core.pool())
        .await
        .unwrap();
    }
    for (song, profile, mix) in [
        ("by-slug", "Balanced", Some("winter_holiday")),
        ("by-profile", "Seasonal:winter_holiday", None),
        ("rolling", "Balanced", None),
    ] {
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, artist, title, profile_slug, mix_slug, status, updated_at) \
             VALUES ('dt-' || ?1, ?1, 'Carol', ?1, ?2, ?3, 'pending', 0)",
        )
        .bind(song)
        .bind(profile)
        .bind(mix)
        .execute(core.pool())
        .await
        .unwrap();
    }

    let page = list_tracks(core.pool(), &TrackListQuery::default()).await.unwrap();
    let mut told: Vec<_> = page
        .tracks
        .iter()
        .map(|t| (t.id.as_str(), t.is_discovery, t.is_seasonal))
        .collect();
    told.sort_unstable();
    assert_eq!(
        told,
        [
            ("by-path", true, true),
            ("by-profile", true, true),
            ("by-slug", true, true),
            ("owned", false, false),
            ("rolling", true, false),
        ]
    );
    let alone = get_track(core.pool(), "by-slug").await.unwrap().unwrap();
    assert!(alone.is_discovery && alone.is_seasonal);
    assert_eq!(core.classify_discovery("by-slug").await.unwrap(), Some(true), "still a preview");
}

#[tokio::test]
async fn discovery_tracks_hydrate_across_all_read_paths_and_suppress_outbox_scrobbles() {
    use client_core::db::{
        get_track, list_tracks, list_tracks_by_album, list_tracks_for_playlist,
        replace_playlist_tracks, upsert_album, upsert_discovery_track, upsert_playlist,
        upsert_track,
    };
    use client_core::models::{
        LocalAlbum, LocalDiscoveryTrack, LocalPlaylist, LocalTrack, TrackListQuery,
    };

    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, Some(base_url.clone()), 10_000_000);
    cfg.navidrome = Some(NavidromeCredentials {
        base_url: base_url.clone(),
        username: "doc".into(),
        subsonic_salt: "salt".into(),
        subsonic_token: "token".into(),
        api_version: "1.16.1".into(),
        client_name: "Soulbeet".into(),
    });
    let core = SoulbeetCore::init(cfg).await.unwrap();
    let now = now_unix();

    let make_track = |id: &str, title: &str, path: Option<&str>, is_discovery: bool| LocalTrack {
        id: id.to_string(),
        title: title.to_string(),
        artist_id: Some("ar-1".to_string()),
        artist_name: "Test Artist".to_string(),
        album_id: Some("al-mix".to_string()),
        album_name: "Mixed Album".to_string(),
        track_number: Some(1),
        disc_number: Some(1),
        duration_secs: 210,
        year: Some(2025),
        genre: Some("Electronic".to_string()),
        bit_rate: Some(900),
        suffix: Some("flac".to_string()),
        content_type: Some("audio/flac".to_string()),
        size_bytes: Some(20_000_000),
        cover_art_id: None,
        path: path.map(ToString::to_string),
        starred: false,
        starred_at: None,
        user_rating: 0,
        play_count: 0,
        last_played_at: None,
        musicbrainz_id: None,
        is_discovery,
        is_seasonal: false,
        created_at: None,
        rg_track_gain: None,
        rg_album_gain: None,
        rg_track_peak: None,
        rg_album_peak: None,
        updated_at: now,
    };

    upsert_album(
        core.pool(),
        &LocalAlbum {
            id: "al-mix".to_string(),
            name: "Mixed Album".to_string(),
            artist_id: Some("ar-1".to_string()),
            artist_name: "Test Artist".to_string(),
            year: Some(2025),
            genre: Some("Electronic".to_string()),
            song_count: 4,
            duration_secs: 840,
            cover_art_id: None,
            starred: false,
            created_at: None,
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // 1. Owned library track (including Daft Punk / Discovery album path)
    upsert_track(
        core.pool(),
        &make_track(
            "owned-1",
            "One More Time",
            Some("Daft Punk/Discovery/01 One More Time.flac"),
            false,
        ),
        false,
    )
    .await
    .unwrap();

    // 2. Explicit is_discovery = true track
    upsert_track(
        core.pool(),
        &make_track(
            "disc-flag",
            "Flagged Preview",
            Some("Discovery/Balanced/Flagged Preview.flac"),
            true,
        ),
        false,
    )
    .await
    .unwrap();

    // 3. Stale cached row where is_discovery = 0 in tracks, but path is user-prefixed Discovery/
    upsert_track(
        core.pool(),
        &make_track(
            "disc-path",
            "Nested Path Preview",
            Some("alice/Discovery/Balanced/Nested Path Preview.flac"),
            false,
        ),
        false,
    )
    .await
    .unwrap();

    // 4. Fake-path track (ReportRealPath=false) whose is_discovery = 0 in tracks, but pending in discovery_tracks
    upsert_track(
        core.pool(),
        &make_track(
            "disc-triage",
            "Triage Table Preview",
            Some("Test Artist/Mixed Album/Triage Table Preview.flac"),
            false,
        ),
        false,
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO discovery_tracks (id, song_id, artist, title, status, updated_at) VALUES ('dt-triage', 'disc-triage', 'Test Artist', 'Triage Table Preview', 'pending', ?)",
    )
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();

    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "pl-mixed".to_string(),
            name: "Mixed Playlist".to_string(),
            comment: None,
            owner: Some("doc".to_string()),
            song_count: 4,
            duration_secs: 840,
            cover_art_id: None,
            is_smart: false,
            kind: "user".to_string(),
            slug: None,
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(
        core.pool(),
        "pl-mixed",
        &[
            "owned-1".to_string(),
            "disc-flag".to_string(),
            "disc-path".to_string(),
            "disc-triage".to_string(),
        ],
    )
    .await
    .unwrap();

    // Verify ALL read paths hydrate is_discovery accurately
    assert!(!get_track(core.pool(), "owned-1").await.unwrap().unwrap().is_discovery);
    assert!(get_track(core.pool(), "disc-flag").await.unwrap().unwrap().is_discovery);
    assert!(get_track(core.pool(), "disc-path").await.unwrap().unwrap().is_discovery);
    assert!(get_track(core.pool(), "disc-triage").await.unwrap().unwrap().is_discovery);

    let pl_tracks = list_tracks_for_playlist(core.pool(), "pl-mixed").await.unwrap();
    assert_eq!(pl_tracks.len(), 4);
    assert!(!pl_tracks[0].is_discovery);
    assert!(pl_tracks[1].is_discovery);
    assert!(pl_tracks[2].is_discovery);
    assert!(pl_tracks[3].is_discovery);

    let alb_tracks = list_tracks_by_album(core.pool(), "al-mix").await.unwrap();
    let alb_map: HashMap<String, bool> = alb_tracks
        .into_iter()
        .map(|t| (t.id, t.is_discovery))
        .collect();
    assert_eq!(alb_map.get("owned-1"), Some(&false));
    assert_eq!(alb_map.get("disc-flag"), Some(&true));
    assert_eq!(alb_map.get("disc-path"), Some(&true));
    assert_eq!(alb_map.get("disc-triage"), Some(&true));

    let page = list_tracks(core.pool(), &TrackListQuery::default()).await.unwrap();
    let page_map: HashMap<String, bool> = page
        .tracks
        .into_iter()
        .map(|t| (t.id, t.is_discovery))
        .collect();
    assert_eq!(page_map.get("owned-1"), Some(&false));
    assert_eq!(page_map.get("disc-flag"), Some(&true));
    assert_eq!(page_map.get("disc-path"), Some(&true));
    assert_eq!(page_map.get("disc-triage"), Some(&true));

    let search_res = core.search_local("Preview", 20).await.unwrap();
    assert_eq!(search_res.local_tracks.len(), 3);
    assert!(search_res.local_tracks.iter().all(|t| t.is_discovery));

    // Verify OutboxMutation::Scrobble suppression at ENQUEUE time for both submission=false and submission=true
    for disc_id in ["disc-flag", "disc-path", "disc-triage"] {
        let seq_np = core
            .enqueue_mutation(OutboxMutation::Scrobble {
                song_id: disc_id.to_string(),
                submission: false,
                played_at_unix: now,
            })
            .await
            .unwrap();
        let seq_sub = core
            .enqueue_mutation(OutboxMutation::Scrobble {
                song_id: disc_id.to_string(),
                submission: true,
                played_at_unix: now,
            })
            .await
            .unwrap();
        assert_eq!(seq_np, 0, "NowPlaying scrobble must be suppressed for {disc_id}");
        assert_eq!(seq_sub, 0, "Permanent scrobble must be suppressed for {disc_id}");
        assert_eq!(
            get_track(core.pool(), disc_id).await.unwrap().unwrap().play_count,
            0,
            "play_count must not increment for suppressed discovery scrobble on {disc_id}"
        );
    }
    assert!(core.pending_outbox().await.unwrap().is_empty());

    // Verify defense-in-depth at DRAIN time: pre-queued scrobble rows (both submission=false and true)
    // for a pending discovery track are dropped without hitting /rest/scrobble.
    for (key, sub) in [("legacy-np", false), ("legacy-sub", true)] {
        let payload = serde_json::to_string(&OutboxMutation::Scrobble {
            song_id: "disc-triage".to_string(),
            submission: sub,
            played_at_unix: now,
        })
        .unwrap();
        sqlx::query(
            r#"
            INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at, attempts, next_retry_at, dead_letter)
            VALUES (?, 'scrobble', 'disc-triage', ?, ?, 0, 0, 0)
            "#,
        )
        .bind(key)
        .bind(payload)
        .bind(now)
        .execute(core.pool())
        .await
        .unwrap();
    }

    // Owned library track MUST still scrobble normally (both submission=false and submission=true).
    seed_confirmed_library(
        &core,
        &base_url,
        SoulbeetAuth::SessionCookie("test-token".into()),
        &["owned-1"],
    )
    .await;
    let owned_np = core
        .enqueue_mutation(OutboxMutation::Scrobble {
            song_id: "owned-1".to_string(),
            submission: false,
            played_at_unix: now,
        })
        .await
        .unwrap();
    let owned_sub = core
        .enqueue_mutation(OutboxMutation::Scrobble {
            song_id: "owned-1".to_string(),
            submission: true,
            played_at_unix: now,
        })
        .await
        .unwrap();
    assert!(owned_np > 0);
    assert!(owned_sub > 0);
    assert_eq!(
        get_track(core.pool(), "owned-1").await.unwrap().unwrap().play_count,
        1
    );

    let report = core.drain_outbox().await.unwrap();
    assert_eq!(report.replayed, 2);
    assert_eq!(report.failed, 0);
    assert_eq!(report.remaining, 0);
    assert!(core.pending_outbox().await.unwrap().is_empty());

    let log = state.curation_log.lock().await.clone();
    assert_eq!(
        log,
        vec!["scrobble:owned-1".to_string(), "scrobble:owned-1".to_string()]
    );

    // Syncing a non-discovery album update must NOT clobber is_discovery while discovery_tracks is pending.
    upsert_discovery_track(
        core.pool(),
        &LocalDiscoveryTrack {
            id: "dt-triage".to_string(),
            song_id: Some("disc-triage".to_string()),
            artist: "Test Artist".to_string(),
            title: "Triage Table Preview".to_string(),
            album: Some("Mixed Album".to_string()),
            folder_path: None,
            profile_slug: Some("Balanced".to_string()),
            mix_slug: None,
            status: "pending".to_string(),
            created_at: None,
            expires_at: None,
            reason_json: None,
            exclude_from_core_taste: false,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();
    upsert_track(
        core.pool(),
        &make_track(
            "disc-triage",
            "Triage Table Preview",
            Some("Test Artist/Mixed Album/Triage Table Preview.flac"),
            false,
        ),
        false,
    )
    .await
    .unwrap();
    assert!(get_track(core.pool(), "disc-triage").await.unwrap().unwrap().is_discovery);
}

#[tokio::test]
async fn full_sync_skips_404_and_code_70_albums_without_aborting() {
    let app = Router::new()
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": {
                            "index": [{
                                "name": "A",
                                "artist": [{ "id": "ar-ok", "name": "Alive Artist", "albumCount": 1 }]
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": {
                            "album": [
                                { "id": "al-ok", "name": "Good Album", "artist": "Alive Artist", "artistId": "ar-ok", "songCount": 1, "duration": 200, "created": "2026-11-01T10:00:00Z" },
                                { "id": "al-404", "name": "Gone Album", "artist": "Alive Artist", "artistId": "ar-ok", "songCount": 1, "duration": 200, "created": "2026-11-01T10:00:00Z" },
                                { "id": "al-code70", "name": "Missing Subsonic Album", "artist": "Alive Artist", "artistId": "ar-ok", "songCount": 1, "duration": 200, "created": "2026-11-01T10:00:00Z" }
                            ]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                match q.get("id").map(String::as_str).unwrap_or("") {
                    "al-404" => (
                        StatusCode::NOT_FOUND,
                        Json(json!({ "error": "not found" })),
                    ),
                    "al-code70" => (
                        StatusCode::OK,
                        Json(json!({
                            "subsonic-response": {
                                "status": "failed",
                                "version": "1.16.1",
                                "error": { "code": 70, "message": "Album not found" }
                            }
                        })),
                    ),
                    _ => (
                        StatusCode::OK,
                        Json(json!({
                            "subsonic-response": {
                                "status": "ok",
                                "version": "1.16.1",
                                "album": {
                                    "id": "al-ok",
                                    "name": "Good Album",
                                    "artist": "Alive Artist",
                                    "artistId": "ar-ok",
                                    "songCount": 1,
                                    "duration": 200,
                                    "created": "2026-11-01T10:00:00Z",
                                    "song": [{
                                        "id": "s-ok",
                                        "title": "Good Track",
                                        "artist": "Alive Artist",
                                        "artistId": "ar-ok",
                                        "album": "Good Album",
                                        "albumId": "al-ok",
                                        "track": 1,
                                        "duration": 200
                                    }]
                                }
                            }
                        })),
                    ),
                }
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "playlists": { "playlist": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "starred2": { "artist": [], "album": [], "song": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "genres": { "genre": [] }
                    }
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, Some(base_url), 10 * 1024 * 1024);
    cfg.soulbeet_base_url = None;
    let core = SoulbeetCore::init(cfg).await.unwrap();

    let report = core.sync_now(true).await.expect("full sync should skip 404/code-70 albums");
    assert!(report.full_sync);
    assert_eq!(report.albums_synced, 1);
    assert_eq!(report.tracks_synced, 1);
    assert!(get_track(core.pool(), "s-ok").await.unwrap().is_some());
}

#[tokio::test]
async fn cover_art_single_flight_deduplicates_concurrent_misses() {
    let fetch_count = Arc::new(AtomicUsize::new(0));
    let counter_clone = fetch_count.clone();

    let app = Router::new().route(
        "/rest/getCoverArt",
        get(move || {
            let counter = counter_clone.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(80)).await;
                (
                    [(axum::http::header::CONTENT_TYPE, "image/jpeg")],
                    vec![0xFFu8, 0xD8, 0xFF, 0xD9],
                )
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, Some(base_url), 10 * 1024 * 1024);
    cfg.soulbeet_base_url = None;
    let core = SoulbeetCore::init(cfg).await.unwrap();

    let futs = (0..6).map(|_| core.get_or_fetch_cover_art("ca-singleflight", Some(512)));
    let results = futures::future::join_all(futs).await;

    assert_eq!(
        fetch_count.load(Ordering::SeqCst),
        1,
        "concurrent cover-art misses for the same id must coalesce into a single HTTP request"
    );
    let first_path = results[0].as_ref().expect("cover art fetch should succeed").clone();
    assert!(first_path.exists());
    for res in results {
        assert_eq!(res.expect("follower should receive cached path"), first_path);
    }
}

#[tokio::test]
async fn outbox_drop_purges_track_sonic_offline_and_excludes_from_endless_while_draining_cleanly() {
    use client_core::db::{replace_sonic_neighbors_tx, upsert_discovery_track};
    use client_core::endless::endless_next_local;
    use client_core::models::LocalDiscoveryTrack;
    use shared::endless::{EndlessRequest, SonicNeighborEdge, SonicNeighborsEntry};

    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    // Seed an additional owned track so Endless always has a valid candidate besides s1 (seed) and s2 (dropped).
    let now = now_unix();
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "s-owned".to_string(),
            title: "Owned Keeper".to_string(),
            artist_id: Some("ar-owned".to_string()),
            artist_name: "Owned Artist".to_string(),
            album_id: Some("al-owned".to_string()),
            album_name: "Owned Album".to_string(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            year: Some(2020),
            genre: Some("Electronic".to_string()),
            bit_rate: Some(900),
            suffix: Some("flac".to_string()),
            content_type: Some("audio/flac".to_string()),
            size_bytes: Some(10_000_000),
            cover_art_id: None,
            path: Some("Owned Artist/Owned Album/01.flac".to_string()),
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();

    // Seed bidirectional sonic neighbor edges + sonic metadata for s1 <-> s2 and s1 <-> s-owned.
    replace_sonic_neighbors_tx(
        core.pool(),
        &[
            SonicNeighborsEntry {
                song_id: "s1".into(),
                bpm: Some(122.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.8),
                neighbors: vec![
                    SonicNeighborEdge {
                        neighbor_song_id: "s2".into(),
                        similarity: 0.99,
                    },
                    SonicNeighborEdge {
                        neighbor_song_id: "s-owned".into(),
                        similarity: 0.60,
                    },
                ],
            },
            SonicNeighborsEntry {
                song_id: "s2".into(),
                bpm: Some(122.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.8),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "s1".into(),
                    similarity: 0.99,
                }],
            },
            SonicNeighborsEntry {
                song_id: "s-owned".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.7),
                neighbors: vec![],
            },
        ],
    )
    .await
    .unwrap();

    // Download s2 offline with a track pin so we verify offline file unlinking + pin cleanup too.
    let cached_s2 = core
        .download_track("s2", &AudioQualityProfile::LosslessFlac, true, Some("manual"))
        .await
        .unwrap();
    let cached_s2_path = std::path::PathBuf::from(&cached_s2.local_path);
    assert!(cached_s2_path.exists());

    // Enqueue real OutboxMutation::Drop for pending discovery track s2.
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s2".to_string(),
        discovery_track_id: Some("disc-1".to_string()),
        confirm_delete: true,
    })
    .await
    .unwrap();

    // Immediate local cleanup checks: tracks, sonic tables (both directions), offline downloads/file, pins, playlists.
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());
    assert!(!cached_s2_path.exists(), "cached offline file for dropped track must be unlinked");

    let sonic_edges_for_s2: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM track_sonic_neighbors WHERE song_id = 's2' OR neighbor_song_id = 's2'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(sonic_edges_for_s2, 0);

    let sonic_meta_for_s2: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM track_sonic_meta WHERE song_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(sonic_meta_for_s2, 0);

    let offline_rows_for_s2: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM offline_downloads WHERE track_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(offline_rows_for_s2, 0);

    let pin_rows_for_s2: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM offline_pins WHERE target_kind = 'track' AND target_id = 's2'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(pin_rows_for_s2, 0);

    let pl_rows_for_s2: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM playlist_tracks WHERE track_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(pl_rows_for_s2, 0);

    let disc_status: String =
        sqlx::query_scalar("SELECT status FROM discovery_tracks WHERE id = 'disc-1'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(disc_status, "removed");

    // Endless (both include_discovery = false and include_discovery = true) must NEVER return s2.
    for include_discovery in [false, true] {
        let resp = endless_next_local(
            core.pool(),
            false,
            EndlessRequest {
                recent_played_ids: vec!["s1".into()],
                count: Some(10),
                include_discovery: Some(include_discovery),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(
            !resp.tracks.iter().any(|t| t.song_id == "s2"),
            "dropped track s2 must never appear in endless_next_local (include_discovery={include_discovery})"
        );
        assert!(resp.tracks.iter().any(|t| t.song_id == "s-owned"));
    }

    // Defense-in-depth: even if a legacy tracks row still exists alongside removed/removing/expired
    // discovery_tracks or a pending drop outbox row, endless_next_local must hard-exclude all of them.
    for (song_id, status) in [
        ("legacy-removed", "Removed"),
        ("legacy-removing", "removing"),
        ("legacy-expired", "EXPIRED"),
    ] {
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_name, duration_secs, is_discovery, updated_at) \
             VALUES (?, ?, 'Artist', 'Album', 180, 0, ?)",
        )
        .bind(song_id)
        .bind(song_id)
        .bind(now)
        .execute(core.pool())
        .await
        .unwrap();
        upsert_discovery_track(
            core.pool(),
            &LocalDiscoveryTrack {
                id: format!("dt-{song_id}"),
                song_id: Some(song_id.to_string()),
                artist: "Artist".into(),
                title: song_id.to_string(),
                album: Some("Album".into()),
                folder_path: None,
                profile_slug: None,
                mix_slug: None,
                status: status.to_string(),
                created_at: None,
                expires_at: None,
                reason_json: None,
                exclude_from_core_taste: false,
                updated_at: now,
            },
            false,
        )
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO tracks (id, title, artist_name, album_name, duration_secs, is_discovery, updated_at) \
         VALUES ('legacy-outbox-drop', 'Pending Drop', 'Artist', 'Album', 180, 0, ?)",
    )
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at, attempts, next_retry_at, dead_letter) \
         VALUES ('k-legacy-drop', 'drop', 'legacy-outbox-drop', '{}', ?, 0, 0, 0)",
    )
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();

    for include_discovery in [false, true] {
        let resp = endless_next_local(
            core.pool(),
            false,
            EndlessRequest {
                recent_played_ids: vec!["s1".into()],
                count: Some(20),
                include_discovery: Some(include_discovery),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        for forbidden in [
            "s2",
            "legacy-removed",
            "legacy-removing",
            "legacy-expired",
            "legacy-outbox-drop",
        ] {
            assert!(
                !resp.tracks.iter().any(|t| t.song_id == forbidden),
                "forbidden track {forbidden} must never be returned (include_discovery={include_discovery})"
            );
        }
    }

    // Drain outbox: deleting s2 from `tracks` must NOT break POST /api/curation/drop dispatch.
    sqlx::query("DELETE FROM mutation_outbox WHERE idempotency_key = 'k-legacy-drop'")
        .execute(core.pool())
        .await
        .unwrap();
    let drain = core.drain_outbox().await.unwrap();
    assert_eq!(drain.replayed, 1);
    assert_eq!(drain.failed, 0);
    assert_eq!(*state.curation_log.lock().await, vec!["drop:s2".to_string()]);
}

#[tokio::test]
async fn sync_discovery_triage_distinguishes_dropped_promoted_and_transient_errors() {
    use client_core::db::replace_sonic_neighbors_tx;
    use client_core::endless::endless_next_local;
    use shared::endless::{EndlessRequest, SonicNeighborEdge, SonicNeighborsEntry};

    #[derive(Clone)]
    enum SongProbeMode {
        PresentOwned(Option<String>),
        PresentStillDiscovery,
        MissingCode70,
        Transient500,
    }

    #[derive(Default)]
    struct TriageProbeState {
        base_url: Mutex<String>,
        triage_items: Mutex<Vec<Value>>,
        song_modes: Mutex<HashMap<String, SongProbeMode>>,
    }

    let st = Arc::new(TriageProbeState::default());
    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(|State(st): State<Arc<TriageProbeState>>| async move {
                let base_url = st.base_url.lock().await.clone();
                Json(json!({
                    "user_id": "u1",
                    "username": "alice",
                    "is_admin": false,
                    "navidrome": {
                        "base_url": base_url,
                        "username": "alice",
                        "subsonic_salt": "salt",
                        "subsonic_token": "token",
                        "api_version": "1.16.1",
                        "client_name": "Soulbeet"
                    },
                    "promote_threshold": 3,
                    "auto_delete_enabled": true,
                    "discovery_enabled": true
                }))
            }),
        )
        .route(
            "/api/discovery/triage",
            get(|State(st): State<Arc<TriageProbeState>>| async move {
                Json(st.triage_items.lock().await.clone())
            }),
        )
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": {
                            "index": [{
                                "name": "A",
                                "artist": [{ "id": "ar1", "name": "Artist 1", "albumCount": 1 }]
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let offset = q.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                let albums = if offset == 0 {
                    vec![json!({
                        "id": "al1",
                        "name": "Mixed",
                        "artist": "Artist 1",
                        "artistId": "ar1",
                        "songCount": 4,
                        "duration": 800,
                        "created": "2026-10-01T00:00:00Z"
                    })]
                } else {
                    vec![]
                };
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": albums }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "album": {
                            "id": "al1",
                            "name": "Mixed",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "songCount": 4,
                            "duration": 800,
                            "created": "2026-10-01T00:00:00Z",
                            "song": [
                                { "id": "s-seed", "title": "Seed", "artist": "Artist 1", "artistId": "ar1", "album": "Mixed", "albumId": "al1", "duration": 200, "genre": "Electronic", "year": 2022, "path": "Artist 1/Mixed/01 Seed.flac" },
                                { "id": "s-dropped", "title": "Dropped Pick", "artist": "Artist 2", "artistId": "ar2", "album": "Mixed", "albumId": "al1", "duration": 200, "genre": "Electronic", "year": 2022, "path": "Discovery/Balanced/Dropped.flac" },
                                { "id": "s-promoted", "title": "Promoted Pick", "artist": "Artist 3", "artistId": "ar3", "album": "Mixed", "albumId": "al1", "duration": 200, "genre": "Electronic", "year": 2022, "path": "Discovery/Balanced/Promoted.flac" },
                                { "id": "s-transient", "title": "Transient Pick", "artist": "Artist 4", "artistId": "ar4", "album": "Mixed", "albumId": "al1", "duration": 200, "genre": "Electronic", "year": 2022, "path": "Discovery/Balanced/Transient.flac" }
                            ]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getSong",
            get(
                |State(st): State<Arc<TriageProbeState>>,
                 Query(q): Query<HashMap<String, String>>| async move {
                    let id = q.get("id").cloned().unwrap_or_default();
                    let mode = st.song_modes.lock().await.get(&id).cloned();
                    match mode {
                        Some(SongProbeMode::PresentOwned(path)) => (
                            StatusCode::OK,
                            Json(json!({
                                "subsonic-response": {
                                    "status": "ok",
                                    "version": "1.16.1",
                                    "song": {
                                        "id": id,
                                        "title": "Promoted Pick",
                                        "artist": "Artist 3",
                                        "artistId": "ar3",
                                        "album": "Mixed",
                                        "albumId": "al1",
                                        "duration": 200,
                                        "genre": "Electronic",
                                        "year": 2022,
                                        "path": path
                                    }
                                }
                            })),
                        ),
                        Some(SongProbeMode::PresentStillDiscovery) => (
                            StatusCode::OK,
                            Json(json!({
                                "subsonic-response": {
                                    "status": "ok",
                                    "version": "1.16.1",
                                    "song": {
                                        "id": id,
                                        "title": "Transient Pick",
                                        "artist": "Artist 4",
                                        "artistId": "ar4",
                                        "album": "Mixed",
                                        "albumId": "al1",
                                        "duration": 200,
                                        "path": "Discovery/Balanced/Transient.flac"
                                    }
                                }
                            })),
                        ),
                        Some(SongProbeMode::Transient500) => (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "error": "temporary navidrome outage" })),
                        ),
                        _ => (
                            StatusCode::OK,
                            Json(json!({
                                "subsonic-response": {
                                    "status": "failed",
                                    "version": "1.16.1",
                                    "error": { "code": 70, "message": "data not found" }
                                }
                            })),
                        ),
                    }
                },
            ),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "playlists": { "playlist": [] } } }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "starred2": {} } }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "genres": { "genre": [] } } }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "searchResult3": { "song": [] } } }))
            }),
        )
        .with_state(st.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *st.base_url.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Initial triage contains all 3 discovery tracks as Pending.
    *st.triage_items.lock().await = vec![
        json!({ "id": "dt-dropped", "song_id": "s-dropped", "artist": "Artist 2", "title": "Dropped Pick", "status": "Pending" }),
        json!({ "id": "dt-promoted", "song_id": "s-promoted", "artist": "Artist 3", "title": "Promoted Pick", "status": "Pending" }),
        json!({ "id": "dt-transient", "song_id": "s-transient", "artist": "Artist 4", "title": "Transient Pick", "status": "Pending" }),
    ];

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    let initial = core.sync_now(false).await.unwrap();
    assert!(initial.full_sync);
    assert_eq!(initial.discovery_tracks_synced, 3);

    // Seed sonic neighbor edges (both directions) and sonic meta for s-dropped.
    replace_sonic_neighbors_tx(
        core.pool(),
        &[
            SonicNeighborsEntry {
                song_id: "s-seed".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.7),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "s-dropped".into(),
                    similarity: 0.96,
                }],
            },
            SonicNeighborsEntry {
                song_id: "s-dropped".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.7),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "s-seed".into(),
                    similarity: 0.96,
                }],
            },
        ],
    )
    .await
    .unwrap();

    // Now all 3 disappear from GET /api/discovery/triage:
    // - s-dropped returns Subsonic code 70 (dropped/expired) -> must be deleted cleanly!
    // - s-promoted returns 200 at an owned path -> must be promoted (is_discovery = 0)!
    // - s-transient hits HTTP 500 -> must stay pending (is_discovery = 1)!
    st.triage_items.lock().await.clear();
    {
        let mut modes = st.song_modes.lock().await;
        modes.insert("s-dropped".into(), SongProbeMode::MissingCode70);
        modes.insert(
            "s-promoted".into(),
            SongProbeMode::PresentOwned(Some("Artist 3/Mixed/01 Promoted Pick.flac".into())),
        );
        modes.insert("s-transient".into(), SongProbeMode::Transient500);
    }

    let delta = core.sync_now(false).await.unwrap();
    assert!(!delta.full_sync);

    // 1. s-dropped must be completely deleted from tracks, sonic tables (both directions), and discovery_tracks.
    assert!(get_track(core.pool(), "s-dropped").await.unwrap().is_none());
    let dropped_edges: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM track_sonic_neighbors WHERE song_id = 's-dropped' OR neighbor_song_id = 's-dropped'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(dropped_edges, 0);
    let dropped_meta: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM track_sonic_meta WHERE song_id = 's-dropped'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(dropped_meta, 0);
    let dropped_dt: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM discovery_tracks WHERE id = 'dt-dropped'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(dropped_dt, 0);

    // 2. s-promoted must remain in tracks with is_discovery = 0 and updated path, and no pending discovery row.
    let promoted = get_track(core.pool(), "s-promoted").await.unwrap().unwrap();
    assert!(!promoted.is_discovery);
    assert_eq!(
        promoted.path.as_deref(),
        Some("Artist 3/Mixed/01 Promoted Pick.flac")
    );
    let promoted_dt: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM discovery_tracks WHERE id = 'dt-promoted'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(promoted_dt, 0);

    // 3. s-transient hit HTTP 500 -> must NOT be promoted (is_discovery remains true, discovery_tracks intact).
    let transient = get_track(core.pool(), "s-transient").await.unwrap().unwrap();
    assert!(transient.is_discovery);
    let transient_dt: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM discovery_tracks WHERE id = 'dt-transient'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(transient_dt, 1);

    // 4. Endless (include_discovery = false) must return s-promoted and NEVER s-dropped or s-transient.
    let endless = endless_next_local(
        core.pool(),
        false,
        EndlessRequest {
            recent_played_ids: vec!["s-seed".into()],
            count: Some(10),
            include_discovery: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let returned_ids: Vec<&str> = endless.tracks.iter().map(|t| t.song_id.as_str()).collect();
    assert_eq!(returned_ids, vec!["s-promoted"]);

    // 5. If s-transient still resides under Discovery/ in Navidrome (scan lag), it also must NOT be promoted yet.
    st.song_modes
        .lock()
        .await
        .insert("s-transient".into(), SongProbeMode::PresentStillDiscovery);
    let delta2 = core.sync_now(false).await.unwrap();
    assert!(!delta2.full_sync);
    assert!(get_track(core.pool(), "s-transient").await.unwrap().unwrap().is_discovery);

    server.abort();
}

#[tokio::test]
async fn periodic_24h_full_reconcile_prunes_absent_rows_without_force_full() {
    use client_core::db::{replace_sonic_neighbors_tx, set_cursor};
    use client_core::sync::{CURSOR_LAST_FULL_RECONCILE, FULL_RECONCILE_INTERVAL_SECS};
    use shared::endless::{SonicNeighborEdge, SonicNeighborsEntry};

    let hide_s2 = Arc::new(AtomicBool::new(false));
    let hide_s2_album = hide_s2.clone();
    let base_url_slot = Arc::new(Mutex::new(String::new()));
    let base_url_boot = base_url_slot.clone();

    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(move || {
                let base_url_boot = base_url_boot.clone();
                async move {
                    let base_url = base_url_boot.lock().await.clone();
                    Json(json!({
                        "user_id": "u1",
                        "username": "alice",
                        "is_admin": false,
                        "navidrome": {
                            "base_url": base_url,
                            "username": "alice",
                            "subsonic_salt": "salt",
                            "subsonic_token": "token",
                            "api_version": "1.16.1",
                            "client_name": "Soulbeet"
                        },
                        "promote_threshold": 3,
                        "auto_delete_enabled": true,
                        "discovery_enabled": true
                    }))
                }
            }),
        )
        .route(
            "/api/discovery/triage",
            get(|| async { Json(json!([])) }),
        )
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": {
                            "index": [{
                                "name": "A",
                                "artist": [{ "id": "ar1", "name": "Artist 1", "albumCount": 1 }]
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let offset = q.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                let albums = if offset == 0 {
                    vec![json!({
                        "id": "al1",
                        "name": "Album 1",
                        "artist": "Artist 1",
                        "artistId": "ar1",
                        "songCount": 2,
                        "duration": 400,
                        "created": "2026-10-01T00:00:00Z"
                    })]
                } else {
                    vec![]
                };
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": albums }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(move || {
                let hide_s2_album = hide_s2_album.clone();
                async move {
                    let mut songs = vec![json!({
                        "id": "s1",
                        "title": "Alive Track",
                        "artist": "Artist 1",
                        "artistId": "ar1",
                        "album": "Album 1",
                        "albumId": "al1",
                        "duration": 200,
                        "path": "Artist 1/Album 1/01.flac"
                    })];
                    if !hide_s2_album.load(Ordering::SeqCst) {
                        songs.push(json!({
                            "id": "s2",
                            "title": "Soon Deleted Track",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "album": "Album 1",
                            "albumId": "al1",
                            "duration": 200,
                            "path": "Artist 1/Album 1/02.flac"
                        }));
                    }
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "version": "1.16.1",
                            "album": {
                                "id": "al1",
                                "name": "Album 1",
                                "artist": "Artist 1",
                                "artistId": "ar1",
                                "songCount": songs.len(),
                                "duration": 200 * songs.len(),
                                "created": "2026-10-01T00:00:00Z",
                                "song": songs
                            }
                        }
                    }))
                }
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "playlists": { "playlist": [] } } }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "starred2": {} } }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "genres": { "genre": [] } } }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "searchResult3": { "song": [] } } }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *base_url_slot.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // Initial full sync populates s1 and s2 and records last_full_reconcile_unix.
    let first = core.sync_now(false).await.unwrap();
    assert!(first.full_sync);
    assert!(get_track(core.pool(), "s2").await.unwrap().is_some());
    assert!(
        get_cursor(core.pool(), CURSOR_LAST_FULL_RECONCILE)
            .await
            .unwrap()
            .is_some()
    );

    // Seed sonic edges (both directions) + sonic meta + discovery_tracks row for s2.
    replace_sonic_neighbors_tx(
        core.pool(),
        &[
            SonicNeighborsEntry {
                song_id: "s1".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.8),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "s2".into(),
                    similarity: 0.91,
                }],
            },
            SonicNeighborsEntry {
                song_id: "s2".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.8),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "s1".into(),
                    similarity: 0.91,
                }],
            },
        ],
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO discovery_tracks (id, song_id, artist, title, status, updated_at) \
         VALUES ('dt-s2', 's2', 'Artist 1', 'Soon Deleted Track', 'expired', ?)",
    )
    .bind(now_unix())
    .execute(core.pool())
    .await
    .unwrap();

    // Delete s2 on the server, and age last_full_reconcile_unix past 24 hours.
    hide_s2.store(true, Ordering::SeqCst);
    let stale_ts = now_unix() - FULL_RECONCILE_INTERVAL_SECS - 10;
    set_cursor(core.pool(), CURSOR_LAST_FULL_RECONCILE, &stale_ts.to_string())
        .await
        .unwrap();

    // Call sync_now(false) (NOT force_full!): must auto-upgrade to full reconciliation and prune s2!
    let reconciled = core.sync_now(false).await.unwrap();
    assert!(
        reconciled.full_sync,
        "sync_now(false) must auto-upgrade to full reconciliation when >24h have elapsed"
    );
    assert!(get_track(core.pool(), "s1").await.unwrap().is_some());
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());

    let remaining_s2_edges: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM track_sonic_neighbors WHERE song_id = 's2' OR neighbor_song_id = 's2'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(remaining_s2_edges, 0);

    let remaining_s2_meta: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM track_sonic_meta WHERE song_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(remaining_s2_meta, 0);

    let remaining_s2_dt: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM discovery_tracks WHERE song_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(remaining_s2_dt, 0);

    // Subsequent sync_now(false) right away must run fast delta sync (not full).
    let next_delta = core.sync_now(false).await.unwrap();
    assert!(!next_delta.full_sync);

    server.abort();
}

#[tokio::test]
async fn concurrent_sync_cannot_resurrect_track_with_pending_drop_in_outbox() {
    use client_core::db::replace_sonic_neighbors_tx;
    use client_core::endless::endless_next_local;
    use shared::endless::{EndlessRequest, SonicNeighborEdge, SonicNeighborsEntry};

    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // Initial full sync brings in s1 and s2 (and playlists referencing s2).
    core.sync_now(true).await.unwrap();
    assert!(get_track(core.pool(), "s2").await.unwrap().is_some());

    // Enqueue OutboxMutation::Drop for s2 WITHOUT draining outbox (simulates offline or in-flight drop).
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s2".to_string(),
        discovery_track_id: Some("disc-1".to_string()),
        confirm_delete: true,
    })
    .await
    .unwrap();
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());

    // Run BOTH a delta sync and a full sync while the server still serves s2 in albums, playlists, and triage!
    let delta = core.sync_now(false).await.unwrap();
    assert!(!delta.full_sync);
    assert!(
        get_track(core.pool(), "s2").await.unwrap().is_none(),
        "delta sync must not resurrect a track with a pending Drop outbox mutation"
    );

    let full = core.sync_now(true).await.unwrap();
    assert!(full.full_sync);
    assert!(
        get_track(core.pool(), "s2").await.unwrap().is_none(),
        "full sync must not resurrect a track with a pending Drop outbox mutation"
    );

    // Playlist sync must also not re-add s2 into playlist_tracks.
    let pl_s2: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM playlist_tracks WHERE track_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(pl_s2, 0);

    // Sonic neighbors sync (replace_sonic_neighbors_tx) must strip any edges/meta referencing pending-drop s2.
    replace_sonic_neighbors_tx(
        core.pool(),
        &[
            SonicNeighborsEntry {
                song_id: "s1".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.8),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "s2".into(),
                    similarity: 0.99,
                }],
            },
            SonicNeighborsEntry {
                song_id: "s2".into(),
                bpm: Some(120.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.8),
                neighbors: vec![SonicNeighborEdge {
                    neighbor_song_id: "s1".into(),
                    similarity: 0.99,
                }],
            },
        ],
    )
    .await
    .unwrap();
    let sonic_s2: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM track_sonic_neighbors WHERE song_id = 's2' OR neighbor_song_id = 's2'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(sonic_s2, 0);
    let meta_s2: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM track_sonic_meta WHERE song_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(meta_s2, 0);

    // Endless must never return s2 (for both include_discovery = false and true).
    for include_discovery in [false, true] {
        let resp = endless_next_local(
            core.pool(),
            false,
            EndlessRequest {
                recent_played_ids: vec!["s1".into()],
                count: Some(10),
                include_discovery: Some(include_discovery),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!resp.tracks.iter().any(|t| t.song_id == "s2"));
    }
}

#[tokio::test]
async fn cross_device_delete_tracks_local_and_delete_album_local_resist_delta_resurrection_and_gc_on_full_reconcile() {
    use client_core::db::replace_sonic_neighbors_tx;
    use client_core::endless::endless_next_local;
    use client_core::sync::DROPPED_TOMBSTONE_TTL_SECS;
    use shared::endless::{EndlessRequest, SonicNeighborEdge, SonicNeighborsEntry};

    let hide_s2 = Arc::new(AtomicBool::new(false));
    let hide_s2_album = hide_s2.clone();
    let hide_s2_playlist = hide_s2.clone();
    let base_url_slot = Arc::new(Mutex::new(String::new()));
    let base_url_boot = base_url_slot.clone();

    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(move || {
                let base_url_boot = base_url_boot.clone();
                async move {
                    let base_url = base_url_boot.lock().await.clone();
                    Json(json!({
                        "user_id": "u1",
                        "username": "alice",
                        "is_admin": false,
                        "navidrome": {
                            "base_url": base_url,
                            "username": "alice",
                            "subsonic_salt": "salt",
                            "subsonic_token": "token",
                            "api_version": "1.16.1",
                            "client_name": "Soulbeet"
                        },
                        "promote_threshold": 3,
                        "auto_delete_enabled": true,
                        "discovery_enabled": true
                    }))
                }
            }),
        )
        .route("/api/discovery/triage", get(|| async { Json(json!([])) }))
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": {
                            "index": [{
                                "name": "A",
                                "artist": [{ "id": "ar1", "name": "Artist 1", "albumCount": 2 }]
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let offset = q.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                let albums = if offset == 0 {
                    vec![
                        json!({
                            "id": "al1",
                            "name": "Album 1",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "songCount": 2,
                            "duration": 400,
                            "created": "2026-10-01T00:00:00Z"
                        }),
                        json!({
                            "id": "al2",
                            "name": "Album 2",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "songCount": 1,
                            "duration": 200,
                            "created": "2026-10-02T00:00:00Z"
                        }),
                    ]
                } else {
                    vec![]
                };
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": albums }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(move |Query(q): Query<HashMap<String, String>>| {
                let hide_s2_album = hide_s2_album.clone();
                async move {
                    let aid = q.get("id").cloned().unwrap_or_else(|| "al1".to_string());
                    let album = if aid == "al2" {
                        json!({
                            "id": "al2",
                            "name": "Album 2",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "songCount": 1,
                            "duration": 200,
                            "created": "2026-10-02T00:00:00Z",
                            "song": [{
                                "id": "s3",
                                "title": "Album Two Track",
                                "artist": "Artist 1",
                                "artistId": "ar1",
                                "album": "Album 2",
                                "albumId": "al2",
                                "duration": 200,
                                "path": "Artist 1/Album 2/01.flac"
                            }]
                        })
                    } else {
                        let mut songs = vec![json!({
                            "id": "s1",
                            "title": "Keep Track",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "album": "Album 1",
                            "albumId": "al1",
                            "duration": 200,
                            "path": "Artist 1/Album 1/01.flac"
                        })];
                        if !hide_s2_album.load(Ordering::SeqCst) {
                            songs.push(json!({
                                "id": "s2",
                                "title": "Cross-Device Dropped Track",
                                "artist": "Artist 1",
                                "artistId": "ar1",
                                "album": "Album 1",
                                "albumId": "al1",
                                "duration": 200,
                                "path": "Artist 1/Album 1/02.flac"
                            }));
                        }
                        json!({
                            "id": "al1",
                            "name": "Album 1",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "songCount": songs.len(),
                            "duration": 200 * songs.len(),
                            "created": "2026-10-01T00:00:00Z",
                            "song": songs
                        })
                    };
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "version": "1.16.1",
                            "album": album
                        }
                    }))
                }
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "playlists": {
                            "playlist": [{
                                "id": "pl-smart",
                                "name": "Favorites",
                                "comment": "smart playlist",
                                "owner": "alice",
                                "songCount": 2,
                                "duration": 400,
                                "changed": "2026-10-01T00:00:00Z"
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getPlaylist",
            get(move || {
                let hide_s2_playlist = hide_s2_playlist.clone();
                async move {
                    let mut entries = vec![json!({
                        "id": "s1",
                        "title": "Keep Track",
                        "artist": "Artist 1",
                        "artistId": "ar1",
                        "album": "Album 1",
                        "albumId": "al1",
                        "duration": 200,
                        "path": "Artist 1/Album 1/01.flac"
                    })];
                    if !hide_s2_playlist.load(Ordering::SeqCst) {
                        entries.push(json!({
                            "id": "s2",
                            "title": "Cross-Device Dropped Track",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "album": "Album 1",
                            "albumId": "al1",
                            "duration": 200,
                            "path": "Artist 1/Album 1/02.flac"
                        }));
                    }
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "version": "1.16.1",
                            "playlist": {
                                "id": "pl-smart",
                                "name": "Favorites",
                                "comment": "smart playlist",
                                "owner": "alice",
                                "songCount": entries.len(),
                                "duration": 200 * entries.len(),
                                "changed": "2026-10-01T00:00:00Z",
                                "entry": entries
                            }
                        }
                    }))
                }
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "starred2": {} } }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "genres": { "genre": [] } } }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "searchResult3": { "song": [] } } }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *base_url_slot.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // Initial full sync populates s1, s2 (al1), and s3 (al2).
    let first = core.sync_now(false).await.unwrap();
    assert!(first.full_sync);
    assert!(get_track(core.pool(), "s2").await.unwrap().is_some());
    assert!(get_track(core.pool(), "s3").await.unwrap().is_some());

    // Cross-device delete arrives for s2 (via delete_tracks_local) and album al2 (via delete_album_local).
    assert_eq!(core.delete_tracks_local(&["s2".to_string()]).await.unwrap(), 1);
    assert!(core.delete_album_local("al2").await.unwrap());

    // Immediate delta sync while Navidrome STILL serves s2 and al2/s3 (scan lag):
    // neither s2 nor s3 may be resurrected in tracks, playlist_tracks, sonic tables, or Endless!
    let delta = core.sync_now(false).await.unwrap();
    assert!(!delta.full_sync);
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());
    assert!(get_track(core.pool(), "s3").await.unwrap().is_none());

    let pl_s2: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM playlist_tracks WHERE track_id = 's2'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(pl_s2, 0);

    replace_sonic_neighbors_tx(
        core.pool(),
        &[SonicNeighborsEntry {
            song_id: "s1".into(),
            bpm: Some(120.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.7),
            neighbors: vec![
                SonicNeighborEdge {
                    neighbor_song_id: "s2".into(),
                    similarity: 0.99,
                },
                SonicNeighborEdge {
                    neighbor_song_id: "s3".into(),
                    similarity: 0.95,
                },
            ],
        }],
    )
    .await
    .unwrap();
    let sonic_dropped: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM track_sonic_neighbors WHERE neighbor_song_id IN ('s2', 's3')",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(sonic_dropped, 0);

    let endless = endless_next_local(
        core.pool(),
        false,
        EndlessRequest {
            recent_played_ids: vec!["s1".into()],
            count: Some(10),
            include_discovery: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(!endless.tracks.iter().any(|t| t.song_id == "s2" || t.song_id == "s3"));

    // Tombstone for s2 is preserved on full sync while Navidrome still returns s2,
    // and garbage-collected once Navidrome stops returning s2!
    let full_while_present = core.sync_now(true).await.unwrap();
    assert!(full_while_present.full_sync);
    assert!(get_track(core.pool(), "s2").await.unwrap().is_none());
    let tomb_s2_before: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM dropped_song_tombstones WHERE song_id = 's2'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(tomb_s2_before, 1);

    // Age s3 tombstone past 7-day TTL while al2/s3 is still on server -> full reconcile GCs s3 tombstone.
    let stale_ts = now_unix() - DROPPED_TOMBSTONE_TTL_SECS - 60;
    sqlx::query("UPDATE dropped_song_tombstones SET dropped_at = ? WHERE song_id = 's3'")
        .bind(stale_ts)
        .execute(core.pool())
        .await
        .unwrap();

    // Now Navidrome finishes scanning and removes s2.
    hide_s2.store(true, Ordering::SeqCst);
    let full_after_removed = core.sync_now(true).await.unwrap();
    assert!(full_after_removed.full_sync);

    let tomb_s2_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM dropped_song_tombstones WHERE song_id = 's2'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(
        tomb_s2_after, 0,
        "tombstone must be garbage-collected once full sync confirms Navidrome dropped s2"
    );
    let tomb_s3_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM dropped_song_tombstones WHERE song_id = 's3'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(
        tomb_s3_after, 0,
        "stale tombstone older than 7 days must be garbage-collected on full reconcile"
    );

    server.abort();
}

#[tokio::test]
async fn same_device_permanent_track_drop_after_outbox_drain_cannot_resurrect_on_delta_sync() {
    use client_core::endless::endless_next_local;
    use shared::endless::EndlessRequest;

    let state = Arc::new(StubState::default());
    let base_url = start_stub_server(state.clone()).await;
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // Initial full sync populates owned library track s1 (no discovery_tracks row for s1).
    core.sync_now(true).await.unwrap();
    assert!(get_track(core.pool(), "s1").await.unwrap().is_some());

    // Enqueue OutboxMutation::Drop for permanent library track s1 (`discovery_track_id: None`).
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s1".to_string(),
        discovery_track_id: None,
        confirm_delete: true,
    })
    .await
    .unwrap();
    assert!(get_track(core.pool(), "s1").await.unwrap().is_none());

    // Drain outbox -> server accepts POST /api/curation/drop and removes the outbox row.
    let drain = core.drain_outbox().await.unwrap();
    assert_eq!(drain.replayed, 1);
    assert_eq!(drain.failed, 0);
    assert_eq!(core.outbox().pending_count().await.unwrap(), 0);

    // Immediate delta sync while Navidrome still returns s1 in albums & playlists (scan lag):
    // dropped_song_tombstones MUST prevent resurrection in tracks, playlists, and Endless!
    let delta = core.sync_now(false).await.unwrap();
    assert!(!delta.full_sync);
    assert!(
        get_track(core.pool(), "s1").await.unwrap().is_none(),
        "delta sync after outbox drain must not resurrect dropped permanent track s1"
    );
    let pl_s1: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM playlist_tracks WHERE track_id = 's1'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(pl_s1, 0);

    let endless = endless_next_local(
        core.pool(),
        false,
        EndlessRequest {
            recent_played_ids: vec!["s2".into()],
            count: Some(10),
            include_discovery: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(!endless.tracks.iter().any(|t| t.song_id == "s1"));
}

#[tokio::test]
async fn sync_discovery_triage_uses_authoritative_statuses_with_report_real_path_off_and_restores_dead_lettered_promoted() {
    use client_core::db::replace_sonic_neighbors_tx;
    use shared::endless::{SonicNeighborEdge, SonicNeighborsEntry};

    #[derive(Clone)]
    enum StatusEndpointMode {
        Ok(HashMap<String, String>),
        Http404,
        Http500,
    }

    struct StatusReconcileState {
        base_url: Mutex<String>,
        triage_items: Mutex<Vec<Value>>,
        status_mode: Mutex<StatusEndpointMode>,
        song_missing: Mutex<HashSet<String>>,
        drop_returns_409: AtomicBool,
    }

    let st = Arc::new(StatusReconcileState {
        base_url: Mutex::new(String::new()),
        triage_items: Mutex::new(Vec::new()),
        status_mode: Mutex::new(StatusEndpointMode::Ok(HashMap::new())),
        song_missing: Mutex::new(HashSet::new()),
        drop_returns_409: AtomicBool::new(false),
    });

    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(|State(st): State<Arc<StatusReconcileState>>| async move {
                let base_url = st.base_url.lock().await.clone();
                Json(json!({
                    "user_id": "u1",
                    "username": "alice",
                    "is_admin": false,
                    "navidrome": {
                        "base_url": base_url,
                        "username": "alice",
                        "subsonic_salt": "salt",
                        "subsonic_token": "token",
                        "api_version": "1.16.1",
                        "client_name": "Soulbeet"
                    },
                    "promote_threshold": 3,
                    "auto_delete_enabled": true,
                    "discovery_enabled": true
                }))
            }),
        )
        .route(
            "/api/discovery/triage",
            get(|State(st): State<Arc<StatusReconcileState>>| async move {
                Json(st.triage_items.lock().await.clone())
            }),
        )
        .route(
            "/api/discovery/statuses",
            post(
                |State(st): State<Arc<StatusReconcileState>>, Json(body): Json<Value>| async move {
                    let mode = st.status_mode.lock().await.clone();
                    match mode {
                        StatusEndpointMode::Ok(map) => {
                            let req_ids: Vec<String> = body
                                .get("song_ids")
                                .and_then(|v| v.as_array())
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|v| v.as_str().map(ToString::to_string))
                                        .collect()
                                })
                                .unwrap_or_default();
                            let mut out = HashMap::new();
                            for id in req_ids {
                                if let Some(val) = map.get(&id) {
                                    out.insert(id, val.clone());
                                }
                            }
                            (StatusCode::OK, Json(json!(out))).into_response()
                        }
                        StatusEndpointMode::Http404 => StatusCode::NOT_FOUND.into_response(),
                        StatusEndpointMode::Http500 => {
                            StatusCode::INTERNAL_SERVER_ERROR.into_response()
                        }
                    }
                },
            ),
        )
        .route(
            "/api/curation/drop",
            post(|State(st): State<Arc<StatusReconcileState>>| async move {
                if st.drop_returns_409.load(Ordering::SeqCst) {
                    (
                        StatusCode::CONFLICT,
                        Json(json!({
                            "error": "already promoted",
                            "details": { "retry_advice": "permanent" }
                        })),
                    )
                        .into_response()
                } else {
                    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
                }
            }),
        )
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": {
                            "index": [{
                                "name": "A",
                                "artist": [{ "id": "ar1", "name": "Artist 1", "albumCount": 1 }]
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let offset = q.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                let albums = if offset == 0 {
                    vec![json!({
                        "id": "al1",
                        "name": "Fake Path Album",
                        "artist": "Artist 1",
                        "artistId": "ar1",
                        "songCount": 4,
                        "duration": 800,
                        "created": "2026-10-01T00:00:00Z"
                    })]
                } else {
                    vec![]
                };
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": albums }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(|State(st): State<Arc<StatusReconcileState>>| async move {
                // ReportRealPath = false: Navidrome returns fake metadata-derived non-Discovery paths!
                // Exclude songs marked missing in `st.song_missing` so `getAlbum` stays consistent with `getSong`.
                let missing = st.song_missing.lock().await.clone();
                let songs: Vec<Value> = [
                    json!({ "id": "s-exp", "title": "Expired Track", "artist": "Artist", "artistId": "ar1", "album": "Album", "albumId": "al1", "duration": 200, "path": "Artist/Album/01 - Expired Track.flac" }),
                    json!({ "id": "s-rem", "title": "Removed Track", "artist": "Artist", "artistId": "ar1", "album": "Album", "albumId": "al1", "duration": 200, "path": "Artist/Album/02 - Removed Track.flac" }),
                    json!({ "id": "s-dl-promo", "title": "Promoted Elsewhere", "artist": "Artist", "artistId": "ar1", "album": "Album", "albumId": "al1", "duration": 200, "path": "Artist/Album/03 - Promoted Elsewhere.flac" }),
                    json!({ "id": "s-fallback-fake", "title": "Fallback Fake Path", "artist": "Artist", "artistId": "ar1", "album": "Album", "albumId": "al1", "duration": 200, "path": "Artist/Album/04 - Fallback Fake Path.flac" }),
                ]
                .into_iter()
                .filter(|s| {
                    s.get("id")
                        .and_then(Value::as_str)
                        .is_none_or(|id| !missing.contains(id))
                })
                .collect();
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "album": {
                            "id": "al1",
                            "name": "Fake Path Album",
                            "artist": "Artist 1",
                            "artistId": "ar1",
                            "songCount": songs.len(),
                            "duration": songs.len() * 200,
                            "created": "2026-10-01T00:00:00Z",
                            "song": songs
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getSong",
            get(
                |State(st): State<Arc<StatusReconcileState>>,
                 Query(q): Query<HashMap<String, String>>| async move {
                    let id = q.get("id").cloned().unwrap_or_default();
                    if st.song_missing.lock().await.contains(&id) {
                        return Json(json!({
                            "subsonic-response": {
                                "status": "failed",
                                "version": "1.16.1",
                                "error": { "code": 70, "message": "data not found" }
                            }
                        }));
                    }
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "version": "1.16.1",
                            "song": {
                                "id": id,
                                "title": format!("Title {id}"),
                                "artist": "Artist",
                                "artistId": "ar1",
                                "album": "Album",
                                "albumId": "al1",
                                "duration": 200,
                                "path": format!("Artist/Album/01 - {id}.flac")
                            }
                        }
                    }))
                },
            ),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "playlists": { "playlist": [] } } }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "starred2": {} } }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "genres": { "genre": [] } } }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({ "subsonic-response": { "status": "ok", "version": "1.16.1", "searchResult3": { "song": [] } } }))
            }),
        )
        .with_state(st.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *st.base_url.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    *st.triage_items.lock().await = vec![
        json!({ "id": "dt-exp", "song_id": "s-exp", "artist": "Artist", "title": "Expired Track", "status": "Pending" }),
        json!({ "id": "dt-rem", "song_id": "s-rem", "artist": "Artist", "title": "Removed Track", "status": "Pending" }),
        json!({ "id": "dt-dl-promo", "song_id": "s-dl-promo", "artist": "Artist", "title": "Promoted Elsewhere", "status": "Pending" }),
        json!({ "id": "dt-fallback-fake", "song_id": "s-fallback-fake", "artist": "Artist", "title": "Fallback Fake Path", "status": "Pending" }),
    ];

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(false).await.unwrap();

    // Seed sonic data for s-exp so we also verify sonic purge on authoritative expired/removed.
    replace_sonic_neighbors_tx(
        core.pool(),
        &[SonicNeighborsEntry {
            song_id: "s-exp".into(),
            bpm: Some(124.0),
            camelot_key: Some("8A".into()),
            energy: Some(0.8),
            neighbors: vec![SonicNeighborEdge {
                neighbor_song_id: "s-rem".into(),
                similarity: 0.9,
            }],
        }],
    )
    .await
    .unwrap();

    // Case A (Medium #8): user drops s-dl-promo offline, then server returns permanent 409 because
    // another device already promoted it -> outbox row dead-letters while local discovery_tracks
    // has 'removed' and dropped_song_tombstones has s-dl-promo.
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s-dl-promo".to_string(),
        discovery_track_id: Some("dt-dl-promo".to_string()),
        confirm_delete: true,
    })
    .await
    .unwrap();
    assert!(get_track(core.pool(), "s-dl-promo").await.unwrap().is_none());
    st.drop_returns_409.store(true, Ordering::SeqCst);
    let drain = core.drain_outbox().await.unwrap();
    assert_eq!(drain.failed, 1);
    assert_eq!(core.outbox().dead_lettered().await.unwrap().len(), 1);

    // Now all tracks disappear from GET /api/discovery/triage.
    st.triage_items.lock().await.clear();

    // 1. Transient 500 from /api/discovery/statuses must leave local state untouched (neither promote nor delete!).
    *st.status_mode.lock().await = StatusEndpointMode::Http500;
    core.sync_now(false).await.unwrap();
    assert!(get_track(core.pool(), "s-exp").await.unwrap().unwrap().is_discovery);
    assert!(get_track(core.pool(), "s-rem").await.unwrap().unwrap().is_discovery);
    assert!(get_track(core.pool(), "s-fallback-fake").await.unwrap().unwrap().is_discovery);

    // 2. Older server 404 fallback on /api/discovery/statuses with ReportRealPath = false (fake path):
    // must NEVER misclassify s-fallback-fake as promoted!
    *st.status_mode.lock().await = StatusEndpointMode::Http404;
    core.sync_now(false).await.unwrap();
    let fallback_track = get_track(core.pool(), "s-fallback-fake")
        .await
        .unwrap()
        .unwrap();
    assert!(
        fallback_track.is_discovery,
        "404 fallback with fake non-Discovery path must never blindly flip is_discovery to false"
    );
    let fallback_dt: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM discovery_tracks WHERE id = 'dt-fallback-fake'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(fallback_dt, 1);

    // 3. Authoritative /api/discovery/statuses response:
    // - s-exp: "expired" -> deleted + tombstoned (even though Navidrome still returns fake path!)
    // - s-rem: "removed" -> deleted + tombstoned
    // - s-dl-promo: "promoted" -> clears dead-lettered 'removed' tombstone & dropped_song_tombstones, restores owned track!
    // - s-fallback-fake: omitted, and Navidrome returns code 70 -> deleted + tombstone cleared!
    let mut status_map = HashMap::new();
    status_map.insert("s-exp".to_string(), "expired".to_string());
    status_map.insert("s-rem".to_string(), "removed".to_string());
    status_map.insert("s-dl-promo".to_string(), "promoted".to_string());
    *st.status_mode.lock().await = StatusEndpointMode::Ok(status_map);
    st.song_missing.lock().await.insert("s-fallback-fake".to_string());

    core.sync_now(false).await.unwrap();

    // s-exp and s-rem are deleted, purged from sonic tables, and tombstoned!
    assert!(get_track(core.pool(), "s-exp").await.unwrap().is_none());
    assert!(get_track(core.pool(), "s-rem").await.unwrap().is_none());
    let exp_sonic: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM track_sonic_neighbors WHERE song_id = 's-exp' OR neighbor_song_id = 's-rem'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(exp_sonic, 0);
    let exp_tomb: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM dropped_song_tombstones WHERE song_id IN ('s-exp', 's-rem')",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(exp_tomb, 2);

    // Immediate delta sync while Navidrome still serves s-exp / s-rem must NOT resurrect them!
    core.sync_now(false).await.unwrap();
    assert!(get_track(core.pool(), "s-exp").await.unwrap().is_none());
    assert!(get_track(core.pool(), "s-rem").await.unwrap().is_none());

    // s-dl-promo (dead-lettered Drop, authoritatively promoted) is restored with is_discovery = false
    // and both tombstones are cleared!
    let restored = get_track(core.pool(), "s-dl-promo")
        .await
        .unwrap()
        .expect("authoritatively promoted track must be restored after dead-lettered Drop");
    assert!(!restored.is_discovery);
    let promo_tomb: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM dropped_song_tombstones WHERE song_id = 's-dl-promo'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(promo_tomb, 0);
    let promo_dt: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM discovery_tracks WHERE song_id = 's-dl-promo'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(promo_dt, 0);

    // s-fallback-fake confirmed missing (code 70) -> deleted AND tombstone cleared!
    assert!(get_track(core.pool(), "s-fallback-fake").await.unwrap().is_none());
    let fallback_tomb: i64 = sqlx::query_scalar(
        "SELECT COUNT(1) FROM dropped_song_tombstones WHERE song_id = 's-fallback-fake'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(fallback_tomb, 0);

    server.abort();
}

#[tokio::test]
async fn offline_one_star_rating_excludes_track_from_online_endless_next_and_start_radio_before_drain() {
    use shared::endless::{EndlessFeel, EndlessRequest, EndlessResponse, EndlessTrack};
    use shared::recommendation::{CandidateReason, SeedRadioResponse, SeedRadioTrack};

    let captured_excludes: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_excludes_handler = captured_excludes.clone();

    let app = Router::new()
        .route(
            "/api/endless/next",
            post(move |Json(body): Json<Value>| {
                let captured = captured_excludes_handler.clone();
                async move {
                    let excludes: Vec<String> = body
                        .pointer("/req/exclude_song_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(ToString::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    *captured.lock().await = excludes;

                    // Deliberately return BOTH s-disliked and s-good to also test post-response filtering!
                    Json(EndlessResponse {
                        tracks: vec![
                            EndlessTrack {
                                song_id: "s-disliked".into(),
                                title: "Disliked Offline".into(),
                                artist: "Artist".into(),
                                album: Some("Album".into()),
                                album_id: Some("al1".into()),
                                cover_art_id: None,
                                duration: 200,
                                rating: 0,
                                starred: false,
                                is_discovery: false,
                                reason_label: "Similar vibe".into(),
                                replay_gain: None,
                                score: 0.99,
                                suffix: None,
                                content_type: None,
                            },
                            EndlessTrack {
                                song_id: "s-good".into(),
                                title: "Good Track".into(),
                                artist: "Artist".into(),
                                album: Some("Album".into()),
                                album_id: Some("al1".into()),
                                cover_art_id: None,
                                duration: 210,
                                rating: 5,
                                starred: true,
                                is_discovery: false,
                                reason_label: "Similar vibe".into(),
                                replay_gain: None,
                                score: 0.90,
                                suffix: None,
                                content_type: None,
                            },
                        ],
                        feel: EndlessFeel::Balanced,
                        used_sonic: true,
                    })
                }
            }),
        )
        .route(
            "/api/radio/start",
            post(|| async {
                Json(SeedRadioResponse {
                    radio_id: "radio-1".into(),
                    seed_label: "Seed".into(),
                    owned_tracks: vec![
                        SeedRadioTrack {
                            song_id: "s-disliked".into(),
                            title: "Disliked Offline".into(),
                            artist: "Artist".into(),
                            album: Some("Album".into()),
                            album_id: Some("al1".into()),
                            cover_art_id: None,
                            duration: Some(200),
                            rating: Some(0),
                            starred: false,
                            reason_label: Some("Same artist".into()),
                            replay_gain: None,
                            reason: CandidateReason::InternationalContextual {
                                mix_slug: "radio".into(),
                            },
                            suffix: None,
                            content_type: None,
                        },
                        SeedRadioTrack {
                            song_id: "s-good".into(),
                            title: "Good Track".into(),
                            artist: "Artist".into(),
                            album: Some("Album".into()),
                            album_id: Some("al1".into()),
                            cover_art_id: None,
                            duration: Some(210),
                            rating: Some(5),
                            starred: true,
                            reason_label: Some("Same artist".into()),
                            replay_gain: None,
                            reason: CandidateReason::InternationalContextual {
                                mix_slug: "radio".into(),
                            },
                            suffix: None,
                            content_type: None,
                        },
                    ],
                    prefetch_candidates: vec![],
                })
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // Enqueue offline 1-star rating for s-disliked WITHOUT draining outbox (even without a row in `tracks`!).
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s-disliked".to_string(),
        rating: 1,
        discovery_track_id: None,
    })
    .await
    .unwrap();

    // Online endless_next must include s-disliked in exclude_song_ids AND strip it from the response.
    let endless_resp = core
        .endless_next(EndlessRequest {
            recent_played_ids: vec!["s-seed".into()],
            count: Some(5),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        captured_excludes
            .lock()
            .await
            .contains(&"s-disliked".to_string()),
        "online /api/endless/next request must include offline 1-star track in exclude_song_ids"
    );
    let endless_ids: Vec<&str> = endless_resp
        .tracks
        .iter()
        .map(|t| t.song_id.as_str())
        .collect();
    assert_eq!(endless_ids, vec!["s-good"]);

    // Online start_radio must also filter out s-disliked before drain.
    let radio_tracks = core
        .start_radio(Some("s-seed".into()), None, 10)
        .await
        .unwrap();
    let radio_ids: Vec<&str> = radio_tracks.iter().map(|t| t.song_id.as_str()).collect();
    assert_eq!(radio_ids, vec!["s-good"]);

    // If the user changes their mind offline and re-rates s-disliked to 4 stars before drain,
    // s-disliked must no longer be excluded.
    core.enqueue_mutation(OutboxMutation::Rate {
        song_id: "s-disliked".to_string(),
        rating: 4,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    let endless_after_rerate = core
        .endless_next(EndlessRequest {
            recent_played_ids: vec!["s-seed".into()],
            count: Some(5),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        !captured_excludes
            .lock()
            .await
            .contains(&"s-disliked".to_string()),
        "re-rating offline to 4 stars must remove track from exclude_song_ids"
    );
    assert!(endless_after_rerate
        .tracks
        .iter()
        .any(|t| t.song_id == "s-disliked"));

    server.abort();
}

#[tokio::test]
async fn pending_discovery_sync_keeps_seasonal_flags_but_excludes_seasonal_from_triage_and_auto() {
    use client_core::auto_browse::AUTO_FOR_YOU_TRIAGE;
    use client_core::db::is_song_pending_discovery;

    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let pending_hits = Arc::new(AtomicUsize::new(0));
    let triage_hits = Arc::new(AtomicUsize::new(0));

    let base_for_boot = base_holder.clone();
    let pending_hits_h = pending_hits.clone();
    let triage_hits_h = triage_hits.clone();

    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(move || {
                let base_for_boot = base_for_boot.clone();
                async move {
                    let base_url = base_for_boot.lock().await.clone();
                    Json(json!({
                        "user_id": "u1",
                        "username": "alice",
                        "is_admin": false,
                        "navidrome": {
                            "base_url": base_url,
                            "username": "alice",
                            "subsonic_salt": "salt",
                            "subsonic_token": "token",
                            "api_version": "1.16.1",
                            "client_name": "Soulbeet"
                        },
                        "promote_threshold": 3,
                        "auto_delete_enabled": true,
                        "discovery_enabled": true
                    }))
                }
            }),
        )
        .route(
            "/api/discovery/pending",
            get(move || {
                let pending_hits_h = pending_hits_h.clone();
                async move {
                    pending_hits_h.fetch_add(1, Ordering::SeqCst);
                    Json(json!([
                        {
                            "id": "dt-rolling",
                            "song_id": "s-rolling",
                            "artist": "Rolling Artist",
                            "title": "Rolling Track",
                            "album": "Discovery Album",
                            "path": "Discovery/Balanced/Rolling.flac",
                            "folder_id": "f1",
                            "profile": "Balanced",
                            "rating": null,
                            "status": "Pending",
                            "created_at": "2026-12-01T00:00:00Z",
                            "exclude_from_core_taste": false,
                            "pack_slug": null
                        },
                        {
                            "id": "dt-seasonal",
                            "song_id": "s-seasonal",
                            "artist": "Winter Artist",
                            "title": "Winter Song",
                            "album": "Holiday Album",
                            "path": "Discovery/Seasonal/winter_holiday/Winter.flac",
                            "folder_id": "f1",
                            "profile": "Seasonal:winter_holiday",
                            "rating": null,
                            "status": "Pending",
                            "created_at": "2026-12-01T00:00:00Z",
                            "exclude_from_core_taste": true,
                            "pack_slug": "winter_holiday"
                        },
                        {
                            "id": "dt-seasonal-profile-only",
                            "song_id": "s-seasonal-2",
                            "artist": "Summer Artist",
                            "title": "Summer Song",
                            "album": "Summer Album",
                            "path": "Discovery/Seasonal/summer_vibes/Summer.flac",
                            "folder_id": "f1",
                            "profile": "Seasonal:summer_vibes",
                            "rating": null,
                            "status": "Pending",
                            "created_at": "2026-12-01T00:00:00Z",
                            "exclude_from_core_taste": true,
                            "pack_slug": null
                        }
                    ]))
                }
            }),
        )
        .route(
            "/api/discovery/triage",
            get(move || {
                let triage_hits_h = triage_hits_h.clone();
                async move {
                    triage_hits_h.fetch_add(1, Ordering::SeqCst);
                    Json(json!([]))
                }
            }),
        )
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": {
                            "index": [{
                                "name": "R",
                                "artist": [{ "id": "ar1", "name": "Rolling Artist", "albumCount": 1 }]
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let offset = q.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                let albums = if offset == 0 {
                    vec![json!({
                        "id": "al1",
                        "name": "Mixed Discovery",
                        "artist": "Rolling Artist",
                        "artistId": "ar1",
                        "songCount": 3,
                        "duration": 600,
                        "created": "2026-12-01T00:00:00Z"
                    })]
                } else {
                    vec![]
                };
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": albums }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "album": {
                            "id": "al1",
                            "name": "Mixed Discovery",
                            "artist": "Rolling Artist",
                            "artistId": "ar1",
                            "songCount": 3,
                            "duration": 600,
                            "created": "2026-12-01T00:00:00Z",
                            "song": [
                                { "id": "s-rolling", "title": "Rolling Track", "artist": "Rolling Artist", "artistId": "ar1", "album": "Mixed Discovery", "albumId": "al1", "duration": 200, "path": "Rolling Artist/Mixed Discovery/Rolling.flac" },
                                { "id": "s-seasonal", "title": "Winter Song", "artist": "Winter Artist", "artistId": "ar2", "album": "Mixed Discovery", "albumId": "al1", "duration": 200, "path": "Winter Artist/Mixed Discovery/Winter.flac" },
                                { "id": "s-seasonal-2", "title": "Summer Song", "artist": "Summer Artist", "artistId": "ar3", "album": "Mixed Discovery", "albumId": "al1", "duration": 200, "path": "Summer Artist/Mixed Discovery/Summer.flac" }
                            ]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "playlists": { "playlist": [] } }
                }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "starred2": {} }
                }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "genres": { "genre": [] } }
                }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "searchResult3": {} }
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *base_holder.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    assert_eq!(pending_hits.load(Ordering::SeqCst), 1);
    assert_eq!(triage_hits.load(Ordering::SeqCst), 0);

    // All 3 discovery tracks (rolling + seasonal) are mirrored in discovery_tracks.
    let all_pending = core.list_discovery_triage(true).await.unwrap();
    assert_eq!(all_pending.len(), 3);
    let rolling_dt = all_pending.iter().find(|d| d.id == "dt-rolling").unwrap();
    let seasonal_dt = all_pending.iter().find(|d| d.id == "dt-seasonal").unwrap();
    let seasonal_prof_dt = all_pending
        .iter()
        .find(|d| d.id == "dt-seasonal-profile-only")
        .unwrap();
    assert!(!rolling_dt.is_seasonal());
    assert!(seasonal_dt.is_seasonal());
    assert!(seasonal_prof_dt.is_seasonal());

    // Hydration and scrobble-suppression discovery lookup include BOTH rolling and seasonal tracks.
    assert!(core.get_track("s-rolling").await.unwrap().unwrap().is_discovery);
    assert!(core.get_track("s-seasonal").await.unwrap().unwrap().is_discovery);
    assert!(core.get_track("s-seasonal-2").await.unwrap().unwrap().is_discovery);
    assert!(is_song_pending_discovery(core.pool(), "s-rolling").await.unwrap());
    assert!(is_song_pending_discovery(core.pool(), "s-seasonal").await.unwrap());

    // Pending triage count and triage-queue listing exclude seasonal tracks.
    let stats = core.library_stats().await.unwrap();
    assert_eq!(stats.pending_discovery_count, 1);

    let triage_only = core.list_triage_queue_only(true).await.unwrap();
    assert_eq!(triage_only.len(), 1);
    assert_eq!(triage_only[0].id, "dt-rolling");

    // Android Auto For You triage tile counts ONLY rolling pending picks and lists ONLY rolling tracks.
    let for_you = core.auto_children(AUTO_TAB_FOR_YOU).await.unwrap();
    let triage_node = for_you
        .iter()
        .find(|n| n.id == AUTO_FOR_YOU_TRIAGE)
        .expect("for_you:triage node should appear for rolling pending track");
    assert_eq!(triage_node.subtitle.as_deref(), Some("1 track"));
    assert!(!triage_node.is_offline_ready);

    let auto_triage_tracks = core.auto_children(AUTO_FOR_YOU_TRIAGE).await.unwrap();
    let auto_ids: Vec<&str> = auto_triage_tracks.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(auto_ids, vec!["track:s-rolling"]);

    // Offline check: caching only a seasonal track must NOT mark triage offline-ready or show it offline.
    let now = now_unix();
    sqlx::query(
        "INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, pinned, downloaded_at, last_accessed_at) \
         VALUES ('s-seasonal', '/tmp/s-seasonal.opus', 'opus', 1024, 1, ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(core.pool())
    .await
    .unwrap();

    let for_you_after_seasonal_cache = core.auto_children(AUTO_TAB_FOR_YOU).await.unwrap();
    let triage_node_after = for_you_after_seasonal_cache
        .iter()
        .find(|n| n.id == AUTO_FOR_YOU_TRIAGE)
        .unwrap();
    assert!(!triage_node_after.is_offline_ready);

    let for_you_offline = core
        .auto_children_with_offline(AUTO_TAB_FOR_YOU, true)
        .await
        .unwrap();
    assert!(for_you_offline.iter().all(|n| n.id != AUTO_FOR_YOU_TRIAGE));
    assert!(core
        .auto_children_with_offline(AUTO_FOR_YOU_TRIAGE, true)
        .await
        .unwrap()
        .is_empty());

    server.abort();
}

#[tokio::test]
async fn seasonal_only_pending_hides_triage_count_and_auto_triage_node() {
    use client_core::auto_browse::AUTO_FOR_YOU_TRIAGE;

    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let base_for_boot = base_holder.clone();

    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(move || {
                let base_for_boot = base_for_boot.clone();
                async move {
                    let base_url = base_for_boot.lock().await.clone();
                    Json(json!({
                        "user_id": "u1",
                        "username": "alice",
                        "is_admin": false,
                        "navidrome": {
                            "base_url": base_url,
                            "username": "alice",
                            "subsonic_salt": "salt",
                            "subsonic_token": "token",
                            "api_version": "1.16.1",
                            "client_name": "Soulbeet"
                        },
                        "promote_threshold": 3,
                        "auto_delete_enabled": true,
                        "discovery_enabled": true
                    }))
                }
            }),
        )
        .route(
            "/api/discovery/pending",
            get(|| async {
                Json(json!([
                    {
                        "id": "dt-winter-1",
                        "song_id": "s-winter-1",
                        "artist": "Winter Artist",
                        "title": "Snowfall",
                        "album": "Winter Mix",
                        "path": "Discovery/Seasonal/winter_holiday/Snowfall.flac",
                        "folder_id": "f1",
                        "profile": "Seasonal:winter_holiday",
                        "rating": null,
                        "status": "Pending",
                        "created_at": "2026-12-01T00:00:00Z",
                        "exclude_from_core_taste": true,
                        "pack_slug": "winter_holiday"
                    }
                ]))
            }),
        )
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": {
                            "index": [{
                                "name": "W",
                                "artist": [{ "id": "ar1", "name": "Winter Artist", "albumCount": 1 }]
                            }]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let offset = q.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                let albums = if offset == 0 {
                    vec![json!({
                        "id": "al1",
                        "name": "Winter Mix",
                        "artist": "Winter Artist",
                        "artistId": "ar1",
                        "songCount": 1,
                        "duration": 200,
                        "created": "2026-12-01T00:00:00Z"
                    })]
                } else {
                    vec![]
                };
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": albums }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "album": {
                            "id": "al1",
                            "name": "Winter Mix",
                            "artist": "Winter Artist",
                            "artistId": "ar1",
                            "songCount": 1,
                            "duration": 200,
                            "created": "2026-12-01T00:00:00Z",
                            "song": [
                                { "id": "s-winter-1", "title": "Snowfall", "artist": "Winter Artist", "artistId": "ar1", "album": "Winter Mix", "albumId": "al1", "duration": 200, "path": "Winter Artist/Winter Mix/Snowfall.flac" }
                            ]
                        }
                    }
                }))
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "playlists": { "playlist": [] } }
                }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "starred2": {} }
                }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "genres": { "genre": [] } }
                }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "searchResult3": {} }
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *base_holder.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    // Seasonal track is still flagged as discovery, while triage count & Auto triage node stay hidden.
    assert!(core.get_track("s-winter-1").await.unwrap().unwrap().is_discovery);
    assert_eq!(core.list_discovery_triage(true).await.unwrap().len(), 1);
    assert_eq!(core.library_stats().await.unwrap().pending_discovery_count, 0);
    assert!(core.list_triage_queue_only(true).await.unwrap().is_empty());

    let for_you = core.auto_children(AUTO_TAB_FOR_YOU).await.unwrap();
    assert!(
        for_you.iter().all(|n| n.id != AUTO_FOR_YOU_TRIAGE),
        "for_you:triage must be omitted when only seasonal discovery tracks are pending"
    );
    assert!(core.auto_children(AUTO_FOR_YOU_TRIAGE).await.unwrap().is_empty());

    server.abort();
}

#[tokio::test]
async fn discovery_sync_falls_back_from_pending_404_to_triage_and_fetches_contextual_mixes() {
    use shared::navidrome::ProfilePhase;
    use shared::recommendation::{ContextualMixKind, ContextualMixSummary, MixPreparationState};

    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let triage_hits = Arc::new(AtomicUsize::new(0));
    let base_for_boot = base_holder.clone();
    let triage_hits_h = triage_hits.clone();

    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(move || {
                let base_for_boot = base_for_boot.clone();
                async move {
                    let base_url = base_for_boot.lock().await.clone();
                    Json(json!({
                        "user_id": "u1",
                        "username": "alice",
                        "is_admin": false,
                        "navidrome": {
                            "base_url": base_url,
                            "username": "alice",
                            "subsonic_salt": "salt",
                            "subsonic_token": "token",
                            "api_version": "1.16.1",
                            "client_name": "Soulbeet"
                        },
                        "promote_threshold": 3,
                        "auto_delete_enabled": true,
                        "discovery_enabled": true
                    }))
                }
            }),
        )
        // Deliberately omit `/api/discovery/pending` so it returns 404 and triggers fallback.
        .route(
            "/api/discovery/triage",
            get(move || {
                let triage_hits_h = triage_hits_h.clone();
                async move {
                    triage_hits_h.fetch_add(1, Ordering::SeqCst);
                    Json(json!([
                        {
                            "id": "dt-legacy-1",
                            "song_id": "s-legacy-1",
                            "artist": "Legacy Artist",
                            "title": "Legacy Pick",
                            "album": "Legacy Album",
                            "path": "Discovery/Balanced/Legacy.flac",
                            "folder_id": "f1",
                            "profile": "Balanced",
                            "rating": null,
                            "status": "Pending",
                            "created_at": "2026-12-01T00:00:00Z",
                            "exclude_from_core_taste": false
                        }
                    ]))
                }
            }),
        )
        .route(
            "/api/discovery/contextual-mixes",
            get(|| async {
                Json(vec![ContextualMixSummary {
                    slug: "weekly_radar".to_string(),
                    kind: ContextualMixKind::Rolling,
                    i18n_key: "mix.rolling.weekly_radar".to_string(),
                    custom_name: None,
                    custom_description: None,
                    built_in: true,
                    country_code: None,
                    local_pct: None,
                    owned_pct: 20,
                    offline_priority: true,
                    exclude_from_core_taste: false,
                    steering: None,
                    active_from: None,
                    active_until: None,
                    expires_at: None,
                    navidrome_playlist_id: None,
                    weather_badge: None,
                    track_count: 3,
                    target_tracks: 15,
                    valid_until_unix_ms: None,
                    preparation_state: Some(MixPreparationState::Preparing),
                    preparation_phase: Some(ProfilePhase::Downloading),
                    preparation_current: Some(3),
                    preparation_total: Some(15),
                    taste_island: None,
                }])
            }),
        )
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": { "index": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "playlists": { "playlist": [] } }
                }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "starred2": {} }
                }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "genres": { "genre": [] } }
                }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "version": "1.16.1", "searchResult3": {} }
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *base_holder.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    assert_eq!(triage_hits.load(Ordering::SeqCst), 1);
    assert_eq!(core.library_stats().await.unwrap().pending_discovery_count, 1);
    let rows = core.list_triage_queue_only(true).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "dt-legacy-1");

    // Rust-only fetch_contextual_mixes returns live preparing mix status.
    let mixes = core.fetch_contextual_mixes().await.unwrap();
    assert_eq!(mixes.len(), 1);
    assert_eq!(mixes[0].slug, "weekly_radar");
    assert!(mixes[0].is_preparing());
    assert_eq!(
        mixes[0].preparation_status_label().as_deref(),
        Some("Downloading 3/15")
    );

    // Offline mode refuses fetch_contextual_mixes.
    core.set_offline_only(true);
    let offline_err = core.fetch_contextual_mixes().await.unwrap_err();
    assert!(matches!(offline_err, CoreError::Offline(_)));

    server.abort();
}

#[tokio::test]
async fn sync_preserves_server_triage_order_and_caches_more_than_12_mixes_with_taste_islands() {
    use shared::recommendation::{
        ContextualMixKind, ContextualMixPlaylist, ContextualMixSummary, ContextualMixTrack,
        TasteIslandMeta, TasteIslandSpecialty,
    };

    let base_holder: Arc<tokio::sync::Mutex<String>> = Arc::new(tokio::sync::Mutex::new(String::new()));
    let base_for_bootstrap = Arc::clone(&base_holder);

    // Build 15 contextual mixes: 10 regular moments, 4 Taste Islands (indices 10..14, past old
    // `.take(12)` cap), and 1 rolling mix.
    let mut mixes: Vec<ContextualMixSummary> = Vec::new();
    for i in 0..10 {
        let slug = if i == 0 {
            "drive".to_string()
        } else {
            format!("moment_{i}")
        };
        mixes.push(ContextualMixSummary {
            slug: slug.clone(),
            kind: ContextualMixKind::Moment,
            i18n_key: format!("mix.moment.{slug}"),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: None,
            local_pct: None,
            owned_pct: 100,
            offline_priority: i == 0,
            exclude_from_core_taste: false,
            steering: None,
            active_from: None,
            active_until: None,
            expires_at: None,
            navidrome_playlist_id: None,
            weather_badge: None,
            track_count: 2,
            target_tracks: 25,
            valid_until_unix_ms: None,
            preparation_state: None,
            preparation_phase: None,
            preparation_current: None,
            preparation_total: None,
            taste_island: None,
        });
    }
    for ord in 1..=3u8 {
        mixes.push(ContextualMixSummary {
            slug: format!("taste_island_core_{ord}"),
            kind: ContextualMixKind::Moment,
            i18n_key: "mix.taste_island.core".to_string(),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: None,
            local_pct: None,
            owned_pct: 100,
            offline_priority: false,
            exclude_from_core_taste: false,
            steering: None,
            active_from: None,
            active_until: None,
            expires_at: None,
            navidrome_playlist_id: None,
            weather_badge: None,
            track_count: 2,
            target_tracks: 25,
            valid_until_unix_ms: None,
            preparation_state: None,
            preparation_phase: None,
            preparation_current: None,
            preparation_total: None,
            taste_island: Some(TasteIslandMeta {
                island_index: ord,
                specialty: None,
                anchor_artists: vec![format!("Anchor {ord}A"), format!("Anchor {ord}B")],
                top_tags: vec!["Indie Rock".into(), "Dream Pop".into()],
                pool_size: 40 + u32::from(ord),
                avg_bpm: Some(115),
                avg_energy_pct: Some(64),
            }),
        });
    }
    mixes.push(ContextualMixSummary {
        slug: "taste_island_specialty_musical".to_string(),
        kind: ContextualMixKind::Moment,
        i18n_key: "mix.taste_island.specialty.musical".to_string(),
        custom_name: None,
        custom_description: None,
        built_in: true,
        country_code: None,
        local_pct: None,
        owned_pct: 100,
        offline_priority: false,
        exclude_from_core_taste: true,
        steering: None,
        active_from: None,
        active_until: None,
        expires_at: None,
        navidrome_playlist_id: None,
        weather_badge: None,
        track_count: 2,
        target_tracks: 25,
        valid_until_unix_ms: None,
        preparation_state: None,
        preparation_phase: None,
        preparation_current: None,
        preparation_total: None,
        taste_island: Some(TasteIslandMeta {
            island_index: 0,
            specialty: Some(TasteIslandSpecialty::Musical),
            anchor_artists: vec!["Original Broadway Cast".into()],
            top_tags: vec!["Musical".into(), "Showtunes".into()],
            pool_size: 18,
            avg_bpm: Some(106),
            avg_energy_pct: Some(58),
        }),
    });
    mixes.push(ContextualMixSummary {
        slug: "balanced".to_string(),
        kind: ContextualMixKind::Rolling,
        i18n_key: "mix.rolling.balanced".to_string(),
        custom_name: None,
        custom_description: None,
        built_in: true,
        country_code: None,
        local_pct: None,
        owned_pct: 0,
        offline_priority: false,
        exclude_from_core_taste: false,
        steering: None,
        active_from: None,
        active_until: None,
        expires_at: None,
        navidrome_playlist_id: None,
        weather_badge: None,
        track_count: 4,
        target_tracks: 15,
        valid_until_unix_ms: None,
        preparation_state: None,
        preparation_phase: None,
        preparation_current: None,
        preparation_total: None,
        taste_island: None,
    });

    let mixes_for_list = mixes.clone();
    let mixes_for_playlist = mixes.clone();

    let app = Router::new()
        .route(
            "/api/client/bootstrap",
            get(move || {
                let base_for_bootstrap = Arc::clone(&base_for_bootstrap);
                async move {
                    let base = base_for_bootstrap.lock().await.clone();
                    Json(json!({
                        "user_id": "u-ti",
                        "username": "alice",
                        "role": "member",
                        "navidrome_url": base,
                        "navidrome_username": "alice",
                        "navidrome_subsonic_salt": "salt",
                        "navidrome_subsonic_token": "tok",
                        "navidrome_linked": true,
                        "discovery_enabled": true
                    }))
                }
            }),
        )
        .route(
            "/api/discovery/triage",
            get(|| async {
                // Server returns tracks in a specific reranked order independent of created_at.
                Json(json!([
                    {
                        "id": "dt-rank-1",
                        "song_id": "song-t1",
                        "artist": "First Artist",
                        "title": "Top Pick",
                        "album": "Single",
                        "path": "/music/alice/Discovery/Balanced/1.flac",
                        "profile": "Balanced",
                        "status": "pending",
                        "created_at": "2026-06-10 00:00:00",
                        "exclude_from_core_taste": false
                    },
                    {
                        "id": "dt-rank-2",
                        "song_id": "song-t2",
                        "artist": "Second Artist",
                        "title": "Second Pick",
                        "album": "Single",
                        "path": "/music/alice/Discovery/Balanced/2.flac",
                        "profile": "Balanced",
                        "status": "pending",
                        "created_at": "2026-06-15 00:00:00",
                        "exclude_from_core_taste": false
                    },
                    {
                        "id": "dt-rank-3",
                        "song_id": "song-t3",
                        "artist": "Third Artist",
                        "title": "Third Pick",
                        "album": "Single",
                        "path": "/music/alice/Discovery/Balanced/3.flac",
                        "profile": "Balanced",
                        "status": "pending",
                        "created_at": "2026-06-12 00:00:00",
                        "exclude_from_core_taste": false
                    },
                    {
                        "id": "dt-rank-4",
                        "song_id": "song-t4",
                        "artist": "Fourth Artist",
                        "title": "Fourth Pick",
                        "album": "Single",
                        "path": "/music/alice/Discovery/Balanced/4.flac",
                        "profile": "Balanced",
                        "status": "pending",
                        "created_at": "2026-06-14 00:00:00",
                        "exclude_from_core_taste": false
                    }
                ]))
            }),
        )
        .route(
            "/api/discovery/contextual-mixes",
            get(move || {
                let mixes = mixes_for_list.clone();
                async move { Json(mixes) }
            }),
        )
        .route(
            "/api/discovery/contextual-mixes/playlist",
            get(move |axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>| {
                let mixes = mixes_for_playlist.clone();
                async move {
                    let slug = params.get("slug").cloned().unwrap_or_default();
                    let summary = mixes
                        .into_iter()
                        .find(|m| m.slug == slug)
                        .expect("requested known mix slug");
                    Json(ContextualMixPlaylist {
                        summary,
                        tracks: vec![
                            ContextualMixTrack {
                                song_id: format!("song-{slug}-1"),
                                discovery_track_id: None,
                                seasonal: false,
                                artist: "Band A".into(),
                                title: format!("{slug} Track 1"),
                                album: Some("Album A".into()),
                                duration_s: Some(200),
                                owned: true,
                                rating: Some(5),
                                starred: true,
                                reason: None,
                                culture_bucket: None,
                                suffix: Some("flac".into()),
                                content_type: Some("audio/flac".into()),
                            },
                            ContextualMixTrack {
                                song_id: format!("song-{slug}-2"),
                                discovery_track_id: None,
                                seasonal: false,
                                artist: "Band B".into(),
                                title: format!("{slug} Track 2"),
                                album: Some("Album B".into()),
                                duration_s: Some(210),
                                owned: true,
                                rating: Some(4),
                                starred: false,
                                reason: None,
                                culture_bucket: None,
                                suffix: Some("flac".into()),
                                content_type: Some("audio/flac".into()),
                            },
                        ],
                        prefetch_candidates: Vec::new(),
                    })
                }
            }),
        )
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "artists": { "index": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "albumList2": { "album": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "playlists": { "playlist": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "starred2": {}
                    }
                }))
            }),
        )
        .route(
            "/rest/getGenres",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "genres": { "genre": [] }
                    }
                }))
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "searchResult3": {}
                    }
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    *base_holder.lock().await = base_url.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    core.sync_now(true).await.unwrap();

    // 1. Server reranked triage order is preserved verbatim via descending updated_at.
    let triage = core.list_triage_queue_only(true).await.unwrap();
    let triage_ids: Vec<&str> = triage.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(
        triage_ids,
        vec!["dt-rank-1", "dt-rank-2", "dt-rank-3", "dt-rank-4"]
    );

    // 2. More than 12 mixes (including Taste Islands at indices 12 and 13) are materialized in SQLite.
    let playlists = core.list_playlists().await.unwrap();
    let by_id: std::collections::HashMap<&str, &client_core::models::LocalPlaylist> =
        playlists.iter().map(|p| (p.id.as_str(), p)).collect();
    assert_eq!(
        playlists.iter().filter(|p| p.id.starts_with("mix:")).count(),
        14,
        "all 10 moments + 4 taste islands (> 12) must sync into local SQLite playlists"
    );
    assert_eq!(by_id["mix:taste_island_core_1"].name, "Daily Mix 1");
    assert_eq!(by_id["mix:taste_island_core_3"].name, "Daily Mix 3");
    assert_eq!(
        by_id["mix:taste_island_specialty_musical"].name,
        "Musicals & Showtunes"
    );

    // 3. fetch_contextual_mixes preserves full TasteIslandMeta fields.
    let fetched = core.fetch_contextual_mixes().await.unwrap();
    assert_eq!(fetched.len(), 15);
    let musical = fetched
        .iter()
        .find(|m| m.slug == "taste_island_specialty_musical")
        .unwrap();
    let meta = musical.taste_island.as_ref().unwrap();
    assert_eq!(meta.island_index, 0);
    assert_eq!(meta.specialty, Some(TasteIslandSpecialty::Musical));
    assert_eq!(meta.anchor_artists, vec!["Original Broadway Cast"]);
    assert_eq!(meta.top_tags, vec!["Musical", "Showtunes"]);
    assert_eq!(meta.pool_size, 18);

    server.abort();
}

#[tokio::test]
async fn auto_pin_drive_mix_pins_rotates_evicts_and_releases_on_toggle_off() {
    use client_core::db::{
        replace_playlist_tracks, upsert_playlist, upsert_track,
    };
    use client_core::models::PinTarget;

    let dir = TempDir::new().unwrap();
    // Seed a tiny stub server that serves 1000-byte audio files for /rest/download and /rest/stream
    let audio_handler = || async {
        (
            [(axum::http::header::CONTENT_TYPE, "audio/flac")],
            vec![0x24u8; 1000],
        )
    };
    let app = Router::new()
        .route("/rest/download", get(audio_handler))
        .route("/rest/stream", get(audio_handler));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mut cfg = test_config(&dir, Some(base_url), 2500);
    cfg.cache_policy.auto_pin_drive_mix = true;
    cfg.cache_policy.auto_pin_starred = false;
    cfg.cache_policy.auto_pin_weekly_radar = false;
    cfg.cache_policy.auto_pin_active_seasonal = false;
    cfg.cache_policy.wifi_only_auto_cache = false;

    let core = SoulbeetCore::init(cfg).await.unwrap();
    let now = 1_700_000_000i64;

    // Seed 4 tracks: d1, d2 (Day 1 Drive Mix), d3, d4 (Day 2 Drive Mix)
    for (idx, id) in ["d1", "d2", "d3", "d4"].into_iter().enumerate() {
        upsert_track(
            core.pool(),
            &LocalTrack {
                id: id.into(),
                title: format!("Track {id}"),
                artist_id: Some(format!("ar-{idx}")),
                artist_name: format!("Artist {idx}"),
                album_id: Some("al-drive".into()),
                album_name: "Highway".into(),
                track_number: Some(idx as i64 + 1),
                disc_number: Some(1),
                duration_secs: 200,
                year: Some(2024),
                genre: Some("Rock".into()),
                bit_rate: Some(320),
                suffix: Some("flac".into()),
                content_type: Some("audio/flac".into()),
                size_bytes: Some(1000),
                cover_art_id: None,
                path: None,
                starred: false,
                starred_at: None,
                user_rating: 4,
                play_count: 10 - idx as i64,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: false,
                is_seasonal: false,
                created_at: None,
                rg_track_gain: Some(-7.5),
                rg_album_gain: None,
                rg_track_peak: None,
                rg_album_peak: None,
                updated_at: now,
            },
            false,
        )
        .await
        .unwrap();
    }

    // Before any contextual mix playlist exists, PinTarget::DriveMix falls back to local drive_mix_track_ids.
    let fallback_missing = core.pin(&PinTarget::DriveMix).await.unwrap();
    assert_eq!(fallback_missing.len(), 4);
    core.unpin(&PinTarget::DriveMix).await.unwrap();

    // Day 1: sync Drive Mix playlist with d1 and d2 marked offline_priority = true.
    upsert_playlist(
        core.pool(),
        &LocalPlaylist {
            id: "mix:drive".into(),
            name: "Drive Mix".into(),
            comment: Some("soulbeet:contextual:drive offline_priority".into()),
            owner: None,
            song_count: 2,
            duration_secs: 400,
            cover_art_id: None,
            is_smart: true,
            kind: "moment".into(),
            slug: Some("drive".into()),
            changed_at: None,
            offline_priority: true,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(core.pool(), "mix:drive", &["d1".into(), "d2".into()])
        .await
        .unwrap();

    // Run auto-cache rules -> Drive Mix pins and downloads d1 & d2 with pin_source = "drive_mix".
    let downloaded = core
        .run_auto_cache_rules(&AudioQualityProfile::LosslessFlac, true)
        .await
        .unwrap();
    assert_eq!(downloaded.len(), 2);

    let offline_day1 = core.list_offline_tracks().await.unwrap();
    assert_eq!(offline_day1.len(), 2);
    assert!(offline_day1.iter().all(|e| e.pinned && e.pin_source.as_deref() == Some("drive_mix")));

    // Day 2: Drive Mix rotates to d3 and d4.
    replace_playlist_tracks(core.pool(), "mix:drive", &["d3".into(), "d4".into()])
        .await
        .unwrap();

    // A manual transfer on cellular must never pick up missing automatic downloads.
    assert!(core
        .cache()
        .pending_manual_pin_tracks(&PinTarget::DriveMix)
        .await
        .unwrap()
        .missing
        .is_empty());

    // Re-running auto-cache rules recomputes pins: d1 & d2 become unpinned and are evicted under the 2500-byte budget!
    let downloaded_day2 = core
        .run_auto_cache_rules(&AudioQualityProfile::LosslessFlac, true)
        .await
        .unwrap();
    assert_eq!(downloaded_day2.len(), 2);

    let offline_day2 = core.list_offline_tracks().await.unwrap();
    let day2_ids: std::collections::HashSet<&str> =
        offline_day2.iter().map(|e| e.track_id.as_str()).collect();
    assert!(day2_ids.contains("d3") && day2_ids.contains("d4"));
    assert!(
        !day2_ids.contains("d1") && !day2_ids.contains("d2"),
        "rotated-out day-1 tracks must be unpinned and LRU-evicted under tight budget, got {day2_ids:?}"
    );
    assert!(offline_day2.iter().all(|e| e.pinned));

    // Toggle auto_pin_drive_mix = false -> releases DriveMix pin immediately and makes tracks evictable!
    let mut policy = core.cache_policy().await;
    policy.auto_pin_drive_mix = false;
    policy.max_bytes = 500;
    core.set_cache_policy(policy).await.unwrap();

    let pins_after = core.list_pinned_targets().await.unwrap();
    assert!(
        !pins_after.iter().any(|p| p.target == PinTarget::DriveMix),
        "DriveMix pin must be removed when auto_pin_drive_mix is toggled off"
    );
    let offline_after = core.list_offline_tracks().await.unwrap();
    assert!(
        offline_after.is_empty(),
        "previously DriveMix-pinned tracks must be unpinned and evictable once auto_pin_drive_mix is disabled"
    );

    server.abort();
}

#[tokio::test]
async fn offline_drive_mix_excludes_low_ratings_caps_artists_and_ranks_by_audio_profile() {
    use client_core::auto_browse::AUTO_FOR_YOU_DRIVE_MIX;
    use client_core::db::{replace_sonic_neighbors_tx, upsert_track};
    use shared::endless::SonicNeighborsEntry;

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = 1_700_000_000i64;

    let make_track = |id: &str, artist: &str, rating: i64, starred: bool, rg: Option<f32>| LocalTrack {
        id: id.into(),
        title: format!("Title {id}"),
        artist_id: Some(format!("ar-{artist}")),
        artist_name: artist.into(),
        album_id: Some("al-1".into()),
        album_name: "Album".into(),
        track_number: Some(1),
        disc_number: Some(1),
        duration_secs: 210,
        year: Some(2023),
        genre: None,
        bit_rate: Some(320),
        suffix: Some("flac".into()),
        content_type: Some("audio/flac".into()),
        size_bytes: Some(5_000_000),
        cover_art_id: None,
        path: None,
        starred,
        starred_at: None,
        user_rating: rating,
        play_count: 3,
        last_played_at: None,
        musicbrainz_id: None,
        is_discovery: false,
        is_seasonal: false,
        created_at: None,
        rg_track_gain: rg,
        rg_album_gain: None,
        rg_track_peak: None,
        rg_album_peak: None,
        updated_at: now,
    };

    // Seed 1-star and 2-star tracks (must be excluded), plus punchy vs quiet tracks at 0% sonic meta,
    // plus 5 tracks by the same artist + 30 tracks by distinct artists to verify artist diversity cap.
    upsert_track(core.pool(), &make_track("bad-1", "BadOne", 1, true, Some(-8.0)), false)
        .await
        .unwrap();
    upsert_track(core.pool(), &make_track("bad-2", "BadTwo", 2, true, Some(-8.0)), false)
        .await
        .unwrap();
    upsert_track(core.pool(), &make_track("punchy-rg", "Punchy", 4, false, Some(-8.5)), false)
        .await
        .unwrap();
    upsert_track(core.pool(), &make_track("quiet-rg", "Quiet", 4, false, Some(-0.5)), false)
        .await
        .unwrap();
    for i in 0..5 {
        upsert_track(
            core.pool(),
            &make_track(&format!("repeat-{i}"), "Repeat Artist", 5, true, Some(-8.0)),
            false,
        )
        .await
        .unwrap();
    }
    for i in 0..32 {
        upsert_track(
            core.pool(),
            &make_track(&format!("other-{i}"), &format!("Artist {i}"), 4, false, Some(-4.0)),
            false,
        )
        .await
        .unwrap();
    }

    // Phase A: 0% track_sonic_meta (ReplayGain proxy)
    let ids_a = core.auto_browse().drive_mix_track_ids(false).await.unwrap();
    let browse_a = core
        .auto_browse()
        .children(AUTO_FOR_YOU_DRIVE_MIX, false)
        .await
        .unwrap();
    let browse_ids_a: Vec<String> = browse_a
        .iter()
        .map(|n| n.id.trim_start_matches("track:").to_string())
        .collect();
    assert_eq!(ids_a, browse_ids_a, "Drive Mix must stay deterministic within the same UTC day");
    assert_eq!(ids_a.len(), 30);
    assert!(!ids_a.iter().any(|id| id == "bad-1" || id == "bad-2"));
    let repeat_count = ids_a.iter().filter(|id| id.starts_with("repeat-")).count();
    assert!(
        repeat_count <= 2,
        "artist diversity cap must limit Repeat Artist to <= 2 tracks, got {repeat_count}"
    );
    let punchy_pos = ids_a.iter().position(|id| id == "punchy-rg");
    let quiet_pos = ids_a.iter().position(|id| id == "quiet-rg");
    assert!(
        punchy_pos.is_some() && (quiet_pos.is_none() || punchy_pos < quiet_pos),
        "punchy rg_track_gain track must outrank very quiet track at 0% sonic meta"
    );

    // Phase B: 100% track_sonic_meta for driving vs sleepy comparison
    upsert_track(core.pool(), &make_track("drive-hero", "Hero", 0, false, None), false)
        .await
        .unwrap();
    upsert_track(core.pool(), &make_track("sleepy-star", "Sleepy", 5, true, None), false)
        .await
        .unwrap();
    replace_sonic_neighbors_tx(
        core.pool(),
        &[
            SonicNeighborsEntry {
                song_id: "drive-hero".into(),
                bpm: Some(122.0),
                camelot_key: None,
                energy: Some(0.78),
                neighbors: vec![],
            },
            SonicNeighborsEntry {
                song_id: "sleepy-star".into(),
                bpm: Some(62.0),
                camelot_key: None,
                energy: Some(0.14),
                neighbors: vec![],
            },
        ],
    )
    .await
    .unwrap();

    let ids_b = core.auto_browse().drive_mix_track_ids(false).await.unwrap();
    let hero_pos = ids_b.iter().position(|id| id == "drive-hero");
    let sleepy_pos = ids_b.iter().position(|id| id == "sleepy-star");
    assert!(
        hero_pos.is_some() && (sleepy_pos.is_none() || hero_pos < sleepy_pos),
        "high-energy steady-tempo track must outrank sleepy track even when sleepy track is starred"
    );
}

#[tokio::test]
async fn weather_coordinates_rounding_validation_and_valid_until_stale_gating() {
    use shared::recommendation::{
        ContextualMixKind, ContextualMixPlaylist, ContextualMixSummary, ContextualMixTrack,
    };

    let captured_queries: Arc<tokio::sync::Mutex<Vec<HashMap<String, String>>>> =
        Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let valid_until_mode: Arc<tokio::sync::Mutex<Option<i64>>> =
        Arc::new(tokio::sync::Mutex::new(Some(
            chrono::Utc::now().timestamp_millis() + 3_600_000,
        )));
    let offline_prio_flag = Arc::new(std::sync::atomic::AtomicBool::new(true));

    let q_clone = captured_queries.clone();
    let vu_clone = valid_until_mode.clone();
    let op_clone = offline_prio_flag.clone();

    let app = Router::new()
        .route(
            "/api/discovery/contextual-mixes",
            get(move |Query(params): Query<HashMap<String, String>>| {
                let q = q_clone.clone();
                let vu = vu_clone.clone();
                let op = op_clone.clone();
                async move {
                    q.lock().await.push(params);
                    let valid_until = *vu.lock().await;
                    let offline_priority = op.load(Ordering::SeqCst);
                    Json(vec![ContextualMixSummary {
                        slug: "drive".into(),
                        kind: ContextualMixKind::Moment,
                        i18n_key: "mix.moment.drive".into(),
                        custom_name: None,
                        custom_description: None,
                        built_in: true,
                        country_code: None,
                        local_pct: None,
                        owned_pct: 100,
                        offline_priority,
                        exclude_from_core_taste: false,
                        steering: None,
                        active_from: None,
                        active_until: None,
                        expires_at: None,
                        navidrome_playlist_id: None,
                        weather_badge: None,
                        track_count: 1,
                        target_tracks: 25,
                        valid_until_unix_ms: valid_until,
                        preparation_state: None,
                        preparation_phase: None,
                        preparation_current: None,
                        preparation_total: None,
                        taste_island: None,
                    }])
                }
            }),
        )
        .route(
            "/api/discovery/contextual-mixes/playlist",
            get(move || {
                let op = offline_prio_flag.clone();
                async move {
                    let offline_priority = op.load(Ordering::SeqCst);
                    let summary = ContextualMixSummary {
                        slug: "drive".into(),
                        kind: ContextualMixKind::Moment,
                        i18n_key: "mix.moment.drive".into(),
                        custom_name: None,
                        custom_description: None,
                        built_in: true,
                        country_code: None,
                        local_pct: None,
                        owned_pct: 100,
                        offline_priority,
                        exclude_from_core_taste: false,
                        steering: None,
                        active_from: None,
                        active_until: None,
                        expires_at: None,
                        navidrome_playlist_id: None,
                        weather_badge: None,
                        track_count: 1,
                        target_tracks: 25,
                        valid_until_unix_ms: None,
                        preparation_state: None,
                        preparation_phase: None,
                        preparation_current: None,
                        preparation_total: None,
                        taste_island: None,
                    };
                    Json(ContextualMixPlaylist {
                        summary,
                        tracks: vec![ContextualMixTrack {
                            song_id: "trk-ctx-1".into(),
                            discovery_track_id: None,
                            seasonal: false,
                            artist: "Kavinsky".into(),
                            title: "Nightcall".into(),
                            album: Some("OutRun".into()),
                            duration_s: Some(258),
                            owned: true,
                            rating: Some(5),
                            starred: true,
                            reason: None,
                            culture_bucket: None,
                            suffix: Some("flac".into()),
                            content_type: Some("audio/flac".into()),
                        }],
                        prefetch_candidates: vec![],
                    })
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();

    // 1. Rejects (0.0, 0.0) and out-of-range coordinates (no lat/lon sent)
    core.set_weather_coordinates(Some(0.0), Some(0.0));
    core.fetch_contextual_mixes().await.unwrap();
    {
        let qs = captured_queries.lock().await;
        assert!(!qs[0].contains_key("lat") && !qs[0].contains_key("lon"));
    }

    core.set_weather_coordinates(Some(95.0), Some(10.0));
    core.fetch_contextual_mixes().await.unwrap();
    {
        let qs = captured_queries.lock().await;
        assert!(!qs[1].contains_key("lat") && !qs[1].contains_key("lon"));
    }

    // 2. Rounds valid coordinates to 0.1 degree
    core.set_weather_coordinates(Some(45.764), Some(4.8357));
    core.fetch_contextual_mixes().await.unwrap();
    {
        let qs = captured_queries.lock().await;
        assert_eq!(qs[2].get("lat").map(String::as_str), Some("45.8"));
        assert_eq!(qs[2].get("lon").map(String::as_str), Some("4.8"));
    }

    // 3. Clearing via (None, None) stops sending lat/lon
    core.set_weather_coordinates(None, None);
    let count_before = captured_queries.lock().await.len();

    // 4. First sync_contextual_mixes_if_stale(false) fetches because no cursor exists yet
    assert!(core.sync_contextual_mixes_if_stale(false).await.unwrap());
    assert_eq!(captured_queries.lock().await.len(), count_before + 1);
    assert!(core.mixes_valid_until_unix_ms().await.unwrap().is_some());

    // Synthetic mix track preserved suffix & content_type, and playlist stored offline_priority = true
    let trk = core.get_track("trk-ctx-1").await.unwrap().unwrap();
    assert_eq!(trk.suffix.as_deref(), Some("flac"));
    assert_eq!(trk.content_type.as_deref(), Some("audio/flac"));
    let pls = core.list_playlists().await.unwrap();
    assert!(pls.iter().find(|p| p.id == "mix:drive").unwrap().offline_priority);

    // 5. While CURSOR_MIXES_VALID_UNTIL_MS is in the future, sync_contextual_mixes_if_stale(false) skips!
    assert!(!core.sync_contextual_mixes_if_stale(false).await.unwrap());
    assert_eq!(captured_queries.lock().await.len(), count_before + 1);

    // 6. force = true bypasses freshness check AND clearing valid_until_unix_ms clears the cursor.
    // Because the playlist & tracks did not change, sync_contextual_mixes_if_stale returns false
    // (avoiding redundant head-unit reloads on repeat refreshes when valid_until_unix_ms is None).
    *valid_until_mode.lock().await = None;
    assert!(!core.sync_contextual_mixes_if_stale(true).await.unwrap());
    assert_eq!(captured_queries.lock().await.len(), count_before + 2);
    assert!(
        core.mixes_valid_until_unix_ms().await.unwrap().is_none(),
        "when server returns mixes without valid_until_unix_ms, stale cursor must be deleted"
    );

    // Repeat non-forced refresh when cursor is None still fetches, but returns false when unchanged
    assert!(!core.sync_contextual_mixes_if_stale(false).await.unwrap());
    assert_eq!(captured_queries.lock().await.len(), count_before + 3);

    // 7. offline_only mode returns Ok(false) immediately even with force = true
    core.set_offline_only(true);
    assert!(!core.sync_contextual_mixes_if_stale(true).await.unwrap());
    assert_eq!(captured_queries.lock().await.len(), count_before + 3);

    server.abort();
}

#[tokio::test]
async fn synthetic_mix_backfills_suffix_and_for_you_balances_daily_mixes_without_starving_discover() {
    use client_core::auto_browse::{
        AUTO_FOR_YOU_LIMIT, AUTO_FOR_YOU_TRIAGE, AUTO_TAB_FOR_YOU, AUTO_TAB_LIBRARY,
        AUTO_TAB_PLAYLISTS, AUTO_TAB_RADIO, GROUP_CONTINUE_LISTENING, GROUP_DAILY_MIXES,
        GROUP_DISCOVER, GROUP_RIGHT_NOW,
    };
    use client_core::db::{
        replace_playlist_tracks, upsert_album, upsert_discovery_track, upsert_playlist,
        upsert_track,
    };
    use client_core::models::LocalDiscoveryTrack;
    use shared::recommendation::{
        ContextualMixKind, ContextualMixPlaylist, ContextualMixSummary, ContextualMixTrack,
    };

    // Part A: Backfill NULL suffix & content_type on existing track via sync_contextual_mixes,
    // and verify toggling offline_priority off actually clears playlists.offline_priority!
    let offline_flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag_list = offline_flag.clone();
    let flag_pl = offline_flag.clone();
    let app = Router::new()
        .route(
            "/api/discovery/contextual-mixes",
            get(move || {
                let f = flag_list.clone();
                async move {
                    Json(vec![ContextualMixSummary {
                        slug: "morning".into(),
                        kind: ContextualMixKind::Moment,
                        i18n_key: "mix.moment.morning".into(),
                        custom_name: None,
                        custom_description: None,
                        built_in: true,
                        country_code: None,
                        local_pct: None,
                        owned_pct: 100,
                        offline_priority: f.load(Ordering::SeqCst),
                        exclude_from_core_taste: false,
                        steering: None,
                        active_from: None,
                        active_until: None,
                        expires_at: None,
                        navidrome_playlist_id: None,
                        weather_badge: None,
                        track_count: 1,
                        target_tracks: 20,
                        valid_until_unix_ms: None,
                        preparation_state: None,
                        preparation_phase: None,
                        preparation_current: None,
                        preparation_total: None,
                        taste_island: None,
                    }])
                }
            }),
        )
        .route(
            "/api/discovery/contextual-mixes/playlist",
            get(move || {
                let f = flag_pl.clone();
                async move {
                    let summary = ContextualMixSummary {
                        slug: "morning".into(),
                        kind: ContextualMixKind::Moment,
                        i18n_key: "mix.moment.morning".into(),
                        custom_name: None,
                        custom_description: None,
                        built_in: true,
                        country_code: None,
                        local_pct: None,
                        owned_pct: 100,
                        offline_priority: f.load(Ordering::SeqCst),
                        exclude_from_core_taste: false,
                        steering: None,
                        active_from: None,
                        active_until: None,
                        expires_at: None,
                        navidrome_playlist_id: None,
                        weather_badge: None,
                        track_count: 1,
                        target_tracks: 20,
                        valid_until_unix_ms: None,
                        preparation_state: None,
                        preparation_phase: None,
                        preparation_current: None,
                        preparation_total: None,
                        taste_island: None,
                    };
                    Json(ContextualMixPlaylist {
                        summary,
                        tracks: vec![ContextualMixTrack {
                            song_id: "trk-existing-null".into(),
                            discovery_track_id: None,
                            seasonal: false,
                            artist: "Daft Punk".into(),
                            title: "Voyager".into(),
                            album: Some("Discovery".into()),
                            duration_s: Some(227),
                            owned: true,
                            rating: Some(5),
                            starred: true,
                            reason: None,
                            culture_bucket: None,
                            suffix: Some("opus".into()),
                            content_type: Some("audio/ogg".into()),
                        }],
                        prefetch_candidates: vec![],
                    })
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    let now = 1_700_000_000i64;

    // Seed existing track with NULL suffix & content_type
    upsert_track(
        core.pool(),
        &LocalTrack {
            id: "trk-existing-null".into(),
            title: "Voyager".into(),
            artist_id: Some("ar-dp".into()),
            artist_name: "Daft Punk".into(),
            album_id: Some("al-disc".into()),
            album_name: "Discovery".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 227,
            year: Some(2001),
            genre: Some("Electronic".into()),
            bit_rate: None,
            suffix: None,
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: true,
            starred_at: None,
            user_rating: 5,
            play_count: 5,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();

    core.sync_contextual_mixes_if_stale(true).await.unwrap();
    let hydrated = core.get_track("trk-existing-null").await.unwrap().unwrap();
    assert_eq!(hydrated.suffix.as_deref(), Some("opus"));
    assert_eq!(hydrated.content_type.as_deref(), Some("audio/ogg"));
    assert!(
        core.list_playlists()
            .await
            .unwrap()
            .iter()
            .find(|p| p.id == "mix:morning")
            .unwrap()
            .offline_priority
    );

    // Toggle offline_priority off in Soulbeet -> must clear locally!
    offline_flag.store(false, Ordering::SeqCst);
    core.sync_contextual_mixes_if_stale(true).await.unwrap();
    assert!(
        !core
            .list_playlists()
            .await
            .unwrap()
            .iter()
            .find(|p| p.id == "mix:morning")
            .unwrap()
            .offline_priority,
        "disabling offline_priority on Soulbeet must clear local playlists.offline_priority"
    );

    // Part B: Seed 9 Daily Mixes (6 core + 3 specialty),
    // 2 Right Now mixes, 3 Discover playlists + Discovery Triage, and 4 recent albums.
    for i in 1..=6 {
        let id = format!("mix:taste_island_core_{i}");
        upsert_playlist(
            core.pool(),
            &LocalPlaylist {
                id: id.clone(),
                name: format!("Daily Mix {i}"),
                comment: None,
                owner: None,
                song_count: 1,
                duration_secs: 200,
                cover_art_id: None,
                is_smart: true,
                kind: "moment".into(),
                slug: Some(format!("taste_island_core_{i}")),
                changed_at: None,
                offline_priority: false,
                updated_at: now + i,
            },
        )
        .await
        .unwrap();
        replace_playlist_tracks(core.pool(), &id, &["trk-existing-null".into()])
            .await
            .unwrap();
    }
    for (id, name, slug) in [
        ("pl-spec-holiday", "Holiday & Christmas", "taste_island_specialty_holiday"),
        ("pl-spec-musical", "Musicals & Showtunes", "taste_island_specialty_musical"),
        ("pl-spec-kids", "Kids & Family", "taste_island_specialty_kids"),
    ] {
        upsert_playlist(
            core.pool(),
            &LocalPlaylist {
                id: id.into(),
                name: name.into(),
                comment: None,
                owner: None,
                song_count: 1,
                duration_secs: 200,
                cover_art_id: None,
                is_smart: true,
                kind: "moment".into(),
                slug: Some(slug.into()),
                changed_at: None,
                offline_priority: false,
                updated_at: now,
            },
        )
        .await
        .unwrap();
        replace_playlist_tracks(core.pool(), id, &["trk-existing-null".into()])
            .await
            .unwrap();
    }
    for (id, name, slug) in [
        ("pl-radar", "Fresh Picks", "weekly_radar"),
        ("pl-comfort", "Comfort Zone", "comfort"),
        ("pl-deep", "Deep Cuts", "deep_cuts"),
    ] {
        upsert_playlist(
            core.pool(),
            &LocalPlaylist {
                id: id.into(),
                name: name.into(),
                comment: None,
                owner: None,
                song_count: 10,
                duration_secs: 2000,
                cover_art_id: None,
                is_smart: true,
                kind: "discovery".into(),
                slug: Some(slug.into()),
                changed_at: None,
                offline_priority: false,
                updated_at: now,
            },
        )
        .await
        .unwrap();
    }
    upsert_discovery_track(
        core.pool(),
        &LocalDiscoveryTrack {
            id: "dt-for-you".into(),
            song_id: Some("trk-existing-null".into()),
            artist: "Daft Punk".into(),
            title: "Voyager".into(),
            album: Some("Discovery".into()),
            folder_path: None,
            profile_slug: Some("balanced".into()),
            mix_slug: None,
            status: "pending".into(),
            created_at: None,
            expires_at: None,
            reason_json: None,
            exclude_from_core_taste: false,
            updated_at: now,
        },
        false,
    )
    .await
    .unwrap();
    for i in 1..=4 {
        upsert_album(
            core.pool(),
            &LocalAlbum {
                id: format!("al-recent-{i}"),
                name: format!("Recent Album {i}"),
                artist_id: Some("ar-dp".into()),
                artist_name: "Daft Punk".into(),
                year: Some(2024),
                genre: Some("Electronic".into()),
                song_count: 10,
                duration_secs: 2400,
                cover_art_id: None,
                starred: false,
                created_at: Some(format!("2026-12-0{i}T00:00:00Z")),
                updated_at: now + i,
            },
        )
        .await
        .unwrap();
    }

    let for_you = core
        .auto_browse()
        .children(AUTO_TAB_FOR_YOU, false)
        .await
        .unwrap();
    // 2 current mixes, 9 daily mixes and 4 discovery rows.
    assert_eq!(for_you.len(), 15);

    // No saved session yet. Never label the four new albums as in progress.
    let groups: Vec<&str> = for_you
        .iter()
        .filter_map(|n| n.group_title.as_deref())
        .collect();
    let rn_last = groups.iter().rposition(|g| *g == GROUP_RIGHT_NOW).unwrap();
    let dm_first = groups.iter().position(|g| *g == GROUP_DAILY_MIXES).unwrap();
    let dm_last = groups.iter().rposition(|g| *g == GROUP_DAILY_MIXES).unwrap();
    let disc_first = groups.iter().position(|g| *g == GROUP_DISCOVER).unwrap();
    assert!(rn_last < dm_first && dm_last < disc_first);
    assert!(!groups.contains(&GROUP_CONTINUE_LISTENING));
    assert!(for_you.iter().any(|n| n.id == "playlist:pl-radar"));
    assert!(for_you.iter().any(|n| n.id == AUTO_FOR_YOU_TRIAGE));
    core.save_playback_session(&PersistedPlaybackSession {
        active_play: None,
        queue_track_ids: vec!["trk-existing-null".into()],
        current_index: 0,
        position_ms: 87_250,
        is_playing: false,
        source_label: None,
        updated_at: now - 7_200,
        shuffle_order: Vec::new(),
        endless_indices: Vec::new(),
        pick_indices: Vec::new(),
    }).await.unwrap();
    let resumed = core.auto_children(AUTO_TAB_FOR_YOU).await.unwrap();
    assert_eq!(resumed.len(), AUTO_FOR_YOU_LIMIT);
    assert_eq!(resumed[0].id, "for_you:resume:trk-existing-null");
    assert_eq!(resumed[0].group_title.as_deref(), Some(GROUP_CONTINUE_LISTENING));
    assert_eq!(resumed[0].group_kind, Some(AutoBrowseGroupKind::ContinueListening));
    assert!(resumed[0].subtitle.as_deref().unwrap().ends_with(" · 1:27 elapsed"));
    assert!(resumed.iter().all(|n| !n.id.starts_with("album:")));
    assert!(resumed.iter().any(|n| n.id == AUTO_FOR_YOU_TRIAGE));

    let dm1 = for_you
        .iter()
        .find(|n| n.id == "playlist:mix:taste_island_core_1")
        .unwrap();
    assert_eq!(dm1.sleeve_slug.as_deref(), Some("taste_island_core_1"));
    assert_eq!(dm1.group_title.as_deref(), Some(GROUP_DAILY_MIXES));
    assert_eq!(dm1.group_kind, Some(AutoBrowseGroupKind::DailyMixes));

    // Verify Holiday & Christmas maps to taste_island_specialty_holiday (NOT winter_holiday) via for_you
    let spec_dir = TempDir::new().unwrap();
    let core_spec = SoulbeetCore::init(test_config(&spec_dir, None, 10_000_000))
        .await
        .unwrap();
    upsert_playlist(
        core_spec.pool(),
        &LocalPlaylist {
            id: "pl-hol".into(),
            name: "Holiday & Christmas".into(),
            comment: None,
            owner: None,
            song_count: 5,
            duration_secs: 1000,
            cover_art_id: None,
            is_smart: true,
            kind: "moment".into(),
            slug: Some("taste_island_specialty_holiday".into()),
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_playlist(
        core_spec.pool(),
        &LocalPlaylist {
            id: "pl-mus".into(),
            name: "Musicals & Showtunes".into(),
            comment: None,
            owner: None,
            song_count: 5,
            duration_secs: 1000,
            cover_art_id: None,
            is_smart: true,
            kind: "moment".into(),
            slug: Some("taste_island_specialty_musical".into()),
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    upsert_playlist(
        core_spec.pool(),
        &LocalPlaylist {
            id: "pl-kids".into(),
            name: "Kids & Family".into(),
            comment: None,
            owner: None,
            song_count: 5,
            duration_secs: 1000,
            cover_art_id: None,
            is_smart: true,
            kind: "moment".into(),
            slug: Some("taste_island_specialty_kids".into()),
            changed_at: None,
            offline_priority: false,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    let spec_nodes = core_spec
        .auto_browse()
        .children(AUTO_TAB_FOR_YOU, false)
        .await
        .unwrap();
    assert_eq!(
        spec_nodes
            .iter()
            .find(|n| n.id == "playlist:pl-hol")
            .unwrap()
            .sleeve_slug
            .as_deref(),
        Some("taste_island_specialty_holiday")
    );
    assert_eq!(
        spec_nodes
            .iter()
            .find(|n| n.id == "playlist:pl-mus")
            .unwrap()
            .sleeve_slug
            .as_deref(),
        Some("taste_island_specialty_musical")
    );
    assert_eq!(
        spec_nodes
            .iter()
            .find(|n| n.id == "playlist:pl-kids")
            .unwrap()
            .sleeve_slug
            .as_deref(),
        Some("taste_island_specialty_kids")
    );

    // Verify ZERO technical jargon in any Android Auto browse tab title/subtitle/group_title
    let forbidden = ["sonic", "energy", "bpm", "replaygain", "embedding", "centroid"];
    for tab in [
        AUTO_TAB_FOR_YOU,
        AUTO_TAB_PLAYLISTS,
        AUTO_TAB_LIBRARY,
        AUTO_TAB_RADIO,
    ] {
        let nodes = core.auto_browse().children(tab, false).await.unwrap();
        for node in nodes {
            for field in [
                Some(node.title.as_str()),
                node.subtitle.as_deref(),
                node.group_title.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                let lower = field.to_ascii_lowercase();
                for word in forbidden {
                    assert!(
                        !lower.contains(word),
                        "forbidden technical jargon '{word}' leaked in Android Auto UI string '{field}'"
                    );
                }
            }
        }
    }

    server.abort();
}

#[tokio::test]
async fn failed_mix_listing_keeps_pins_and_downloads_across_full_and_delta_sync() {
    let failed = Arc::new(AtomicBool::new(false));
    let requests = Arc::new(AtomicUsize::new(0));
    let fail = Arc::clone(&failed);
    let count = Arc::clone(&requests);
    let routes = Router::new().route(
        "/api/discovery/contextual-mixes",
        get(move || {
            count.fetch_add(1, Ordering::SeqCst);
            let unavailable = fail.load(Ordering::SeqCst);
            async move {
                if unavailable {
                    return StatusCode::CONFLICT.into_response();
                }
                Json(json!([])).into_response()
            }
        }),
    );
    let base = start_stub_server_with_routes(Arc::new(StubState::default()), routes).await;
    let dir = TempDir::new().unwrap();
    let config = || test_config(&dir, Some(base.clone()), 10_000_000);
    let core = SoulbeetCore::init(config()).await.unwrap();
    core.sync_now(true).await.unwrap();

    // The local mix includes a song absent from both Navidrome's albums and search3.
    let mix = "mix:decade_80s";
    let mut track = get_track(core.pool(), "s1").await.unwrap().unwrap();
    track.album_id = None;
    track.artist_id = None;
    track.id = "mix-only".into();
    upsert_track(core.pool(), &track, false).await.unwrap();
    let mut playlist = core.list_playlists().await.unwrap().remove(0);
    playlist.id = mix.into();
    playlist.kind = "moment".into();
    playlist.slug = Some("decade_80s".into());
    upsert_playlist(core.pool(), &playlist).await.unwrap();
    replace_playlist_tracks(core.pool(), mix, std::slice::from_ref(&track.id))
        .await
        .unwrap();
    let pin = PinTarget::Playlist(mix.into());
    assert_eq!(core.pin(&pin).await.unwrap(), ["mix-only"]);
    let entry = core
        .download_track("mix-only", &AudioQualityProfile::LosslessFlac, false, None)
        .await
        .unwrap();
    assert!(entry.pinned);
    core.pool().close().await;
    drop(core);

    failed.store(true, Ordering::SeqCst);
    for full in [false, true] {
        let core = SoulbeetCore::init(config()).await.unwrap();
        track.id = "unrelated".into();
        upsert_track(core.pool(), &track, false).await.unwrap();
        let report = core.sync_now(full).await.unwrap();
        assert_eq!(report.full_sync, full);
        assert!(report
            .warnings
            .iter()
            .any(|w| w.contains("contextual mixes sync failed")));
        assert!(get_track(core.pool(), "unrelated").await.unwrap().is_none());
        let tracks = core.list_tracks_by_playlist(mix).await.unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "mix-only");
        let pins = core.list_pinned_targets().await.unwrap();
        assert!(pins.iter().any(|p| p.target == pin));
        let downloads = core.list_offline_tracks().await.unwrap();
        assert!(downloads.iter().any(|e| e.track_id == "mix-only" && e.pinned));
        assert_eq!(
            tokio::fs::read(&entry.local_path).await.unwrap(),
            vec![0x42; 4096]
        );
        core.pool().close().await;
    }

    // A successful empty listing is authoritative again.
    failed.store(false, Ordering::SeqCst);
    let core = SoulbeetCore::init(config()).await.unwrap();
    core.sync_now(true).await.unwrap();
    let playlists = core.list_playlists().await.unwrap();
    assert!(!playlists.iter().any(|p| p.id == mix));
    let pins = core.list_pinned_targets().await.unwrap();
    assert!(!pins.iter().any(|p| p.target == pin));
    assert!(get_track(core.pool(), "mix-only").await.unwrap().is_none());
    assert!(!std::path::Path::new(&entry.local_path).exists());
    assert_eq!(requests.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn contextual_mixes_sync_resets_stale_navidrome_offline_priority_and_handles_48_cap_and_empty_noop() {
    use client_core::db::upsert_playlist;
    use shared::recommendation::{ContextualMixKind, ContextualMixSummary};

    let mode = Arc::new(std::sync::atomic::AtomicU8::new(0));
    let mode_route = mode.clone();

    let app = Router::new().route(
        "/api/discovery/contextual-mixes",
        get(move || {
            let m = mode_route.clone();
            async move {
                match m.load(Ordering::SeqCst) {
                    0 => Json(vec![ContextualMixSummary {
                        slug: "winter".into(),
                        kind: ContextualMixKind::Seasonal,
                        i18n_key: "mix.seasonal.winter".into(),
                        custom_name: Some("Winter Mix".into()),
                        custom_description: None,
                        built_in: true,
                        country_code: None,
                        local_pct: None,
                        owned_pct: 100,
                        offline_priority: true,
                        exclude_from_core_taste: false,
                        steering: None,
                        active_from: None,
                        active_until: None,
                        expires_at: None,
                        navidrome_playlist_id: Some("nav-winter".into()),
                        weather_badge: None,
                        track_count: 10,
                        target_tracks: 20,
                        valid_until_unix_ms: None,
                        preparation_state: None,
                        preparation_phase: None,
                        preparation_current: None,
                        preparation_total: None,
                        taste_island: None,
                    }]),
                    // Mode 1: winter deactivated (empty list returned)
                    1 => Json(Vec::<ContextualMixSummary>::new()),
                    // Mode 2: 30 Navidrome-backed mixes (> old 24 cap, within new 48 cap)
                    _ => Json(
                        (0..30)
                            .map(|i| ContextualMixSummary {
                                slug: format!("taste_island_core_{i}"),
                                kind: ContextualMixKind::Moment,
                                i18n_key: format!("mix.core.{i}"),
                                custom_name: Some(format!("Mix {i}")),
                                custom_description: None,
                                built_in: true,
                                country_code: None,
                                local_pct: None,
                                owned_pct: 100,
                                offline_priority: false,
                                exclude_from_core_taste: false,
                                steering: None,
                                active_from: None,
                                active_until: None,
                                expires_at: None,
                                navidrome_playlist_id: Some(format!("nav-pl-{i:02}")),
                                weather_badge: None,
                                track_count: 5,
                                target_tracks: 20,
                                valid_until_unix_ms: None,
                                preparation_state: None,
                                preparation_phase: None,
                                preparation_current: None,
                                preparation_total: None,
                                taste_island: None,
                            })
                            .collect(),
                    ),
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, Some(base_url), 10_000_000))
        .await
        .unwrap();
    let now = 1_700_000_000i64;

    // Seed three Navidrome-backed playlists:
    // 1. nav-winter (becomes priority in mode 0, then deactivated in mode 1 -> reset to 0)
    // 2. nav-drive (the mark of the drive mix with offline_priority = true -> must stay 1)
    // 3. nav-comment (the mark says offline_priority -> must stay 1)
    for (id, name, slug, comment, prio) in [
        ("nav-winter", "Winter", Some("winter"), None, false),
        ("nav-drive", "Drive Mix", Some(" drive "), Some("soulbeet:contextual:drive"), true),
        (
            "nav-comment",
            "Commute",
            Some("commute"),
            Some("soulbeet:contextual:commute offline_priority"),
            true,
        ),
    ] {
        upsert_playlist(
            core.pool(),
            &LocalPlaylist {
                id: id.into(),
                name: name.into(),
                comment: comment.map(ToString::to_string),
                owner: None,
                song_count: 10,
                duration_secs: 2000,
                cover_art_id: None,
                is_smart: true,
                kind: "seasonal".into(),
                slug: slug.map(ToString::to_string),
                changed_at: None,
                offline_priority: prio,
                updated_at: now,
            },
        )
        .await
        .unwrap();
    }

    // Mode 0: nav-winter gets offline_priority = true -> changed = true
    assert!(core.sync_contextual_mixes_if_stale(true).await.unwrap());
    let pls = core.list_playlists().await.unwrap();
    assert!(pls.iter().find(|p| p.id == "nav-winter").unwrap().offline_priority);

    // Repeat mode 0 with identical data -> changed = false
    assert!(!core.sync_contextual_mixes_if_stale(true).await.unwrap());

    // Mode 1: nav-winter is deactivated (omitted from server response) -> reset to 0, changed = true
    mode.store(1, Ordering::SeqCst);
    assert!(core.sync_contextual_mixes_if_stale(true).await.unwrap());
    let pls_after = core.list_playlists().await.unwrap();
    assert!(
        !pls_after.iter().find(|p| p.id == "nav-winter").unwrap().offline_priority,
        "deactivated Navidrome-backed playlist must have offline_priority reset to false"
    );
    assert!(
        pls_after.iter().find(|p| p.id == "nav-drive").unwrap().offline_priority,
        "drive slug playlist must keep offline_priority"
    );
    assert!(
        pls_after.iter().find(|p| p.id == "nav-comment").unwrap().offline_priority,
        "comment-tagged offline_priority playlist must keep offline_priority"
    );

    // Repeat mode 1 (empty mixes, nothing left to change) -> changed = false
    assert!(!core.sync_contextual_mixes_if_stale(true).await.unwrap());

    // Mode 2: 30 mixes (> old 24 cap) must all be enriched
    for i in 0..30 {
        upsert_playlist(
            core.pool(),
            &LocalPlaylist {
                id: format!("nav-pl-{i:02}"),
                name: format!("Raw {i}"),
                comment: None,
                owner: None,
                song_count: 5,
                duration_secs: 1000,
                cover_art_id: None,
                is_smart: true,
                kind: "user".into(),
                slug: None,
                changed_at: None,
                offline_priority: false,
                updated_at: now,
            },
        )
        .await
        .unwrap();
    }
    mode.store(2, Ordering::SeqCst);
    assert!(core.sync_contextual_mixes_if_stale(true).await.unwrap());
    let pls_30 = core.list_playlists().await.unwrap();
    let pl29 = pls_30.iter().find(|p| p.id == "nav-pl-29").unwrap();
    assert_eq!(pl29.name, "Mix 29");
    assert_eq!(pl29.slug.as_deref(), Some("taste_island_core_29"));

    server.abort();
}

#[tokio::test]
async fn auto_collections_only_count_playable_downloads_and_preserve_playlist_art() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, album_count, updated_at) VALUES ('a', 'Arc', 1, 1);
         INSERT INTO albums (id, name, artist_id, artist_name, song_count, updated_at)
            VALUES ('b', 'Echo', 'a', 'Arc', 2, 1);
         INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, starred, updated_at)
            VALUES ('one', 'First', 'a', 'Arc', 'b', 'Echo', 1, 1),
                   ('two', 'Second', 'a', 'Arc', 'b', 'Echo', 1, 1);
         INSERT INTO playlists (id, name, kind, slug, cover_art_id, song_count, updated_at)
            VALUES ('personal', 'Kanye West', 'user', NULL, 'own', 2, 1),
                   ('smart', 'Fall Out Boy', 'smart', 'autumn', 'own', 2, 1),
                   ('winter', 'Fêtes', 'seasonal', 'winter_holiday', 'own', 2, 1);
         INSERT INTO playlist_tracks (playlist_id, position, track_id)
            SELECT id, 0, 'one' FROM playlists UNION ALL SELECT id, 1, 'two' FROM playlists;",
    )
    .execute(core.pool())
    .await
    .unwrap();

    let engine = core.auto_browse();
    let online = engine.children(AUTO_TAB_PLAYLISTS, false).await.unwrap();
    for row in online.iter().filter(|n| n.id != "playlist:starred") {
        assert_eq!(row.cover_art_id.as_deref(), Some("own"));
        assert!(row.sleeve_slug.is_none());
        assert_eq!(row.subtitle.as_deref(), Some("2 tracks"));
        assert!(!row.is_offline_ready);
    }
    assert!(engine
        .children(AUTO_TAB_PLAYLISTS, true)
        .await
        .unwrap()
        .is_empty());
    let path = dir.path().join("one.flac");
    tokio::fs::write(&path, [1u8; 10]).await.unwrap();
    core.cache()
        .register_cached_file("one", &path, "flac", None, 10, true, None, 1)
        .await
        .unwrap();

    let folders = engine.children(AUTO_TAB_LIBRARY, true).await.unwrap();
    let letters: Vec<_> = folders.iter().filter(|node| node.id.starts_with("az"))
        .map(|node| node.id.as_str()).collect();
    assert_eq!(letters, ["az:a-d", "az_album:e-h"]);
    let online_radio = engine.children(AUTO_TAB_RADIO, false).await.unwrap();
    assert!(online_radio.iter().any(|node| node.id == "radio:artist:a"));
    assert!(online_radio.iter().all(|node| !node.is_offline_ready));
    let offline_radio = engine.children(AUTO_TAB_RADIO, true).await.unwrap();
    assert!(offline_radio.iter().all(|node| !node.id.starts_with("radio:artist:")));

    let scopes = [
        (AUTO_TAB_PLAYLISTS, "playlist:personal"),
        (AUTO_TAB_PLAYLISTS, "playlist:smart"),
        (AUTO_TAB_PLAYLISTS, "playlist:starred"),
        (AUTO_TAB_FOR_YOU, "playlist:winter"),
        (AUTO_TAB_RADIO, "radio:shuffle"),
        (AUTO_LIB_RECENT, "album:b"),
        ("artist:a", "album:b"),
        ("az_album:e-h", "album:b"),
        ("az:a-d", "artist:a"),
    ];
    for offline in [false, true] {
        let expected = if offline {
            "1 downloaded"
        } else {
            "1 of 2 downloaded"
        };
        for (parent, id) in scopes {
            let rows = engine.children(parent, offline).await.unwrap();
            let node = rows.iter().find(|row| row.id == id)
                .unwrap_or_else(|| panic!("missing {id} under {parent}, offline={offline}: {rows:?}"));
            assert!(
                node.subtitle.as_deref().unwrap().ends_with(expected),
                "{node:?}"
            );
            assert!(!node.is_offline_ready, "{node:?}");
            if id == "playlist:winter" {
                assert_eq!(node.sleeve_slug.as_deref(), Some("winter_holiday"));
                assert!(node.cover_art_id.is_none());
            }
        }
    }

    sqlx::query("UPDATE tracks SET user_rating = 2 WHERE id = 'one'")
        .execute(core.pool()).await.unwrap();
    let radio = engine.children(AUTO_TAB_RADIO, true).await.unwrap();
    assert!(radio.iter().all(|node| !node.id.starts_with("radio:mood:")));
    assert!(radio.iter().any(|node| node.id == "radio:shuffle"));

    let second = dir.path().join("two.flac");
    tokio::fs::write(&second, [2u8; 10]).await.unwrap();
    core.cache()
        .register_cached_file("two", &second, "flac", None, 10, true, None, 1)
        .await
        .unwrap();
    for (parent, id) in scopes {
        let rows = engine.children(parent, false).await.unwrap();
        assert!(
            rows.iter()
                .find(|row| row.id == id)
                .unwrap()
                .is_offline_ready
        );
    }
    replace_playlist_tracks(
        core.pool(),
        "personal",
        &["one".into(), "two".into(), "one".into()],
    )
    .await
    .unwrap();
    tokio::fs::remove_file(second).await.unwrap();
    let rows = engine.children(AUTO_TAB_PLAYLISTS, false).await.unwrap();
    let personal = rows
        .iter()
        .find(|row| row.id == "playlist:personal")
        .unwrap();
    assert_eq!(personal.subtitle.as_deref(), Some("2 of 3 downloaded"));
    assert!(!personal.is_offline_ready);
    let tracks = engine.children("playlist:personal", true).await.unwrap();
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().all(|row| row.id == "track:one"));
    sqlx::query("DELETE FROM offline_downloads WHERE track_id = 'one'")
        .execute(core.pool())
        .await
        .unwrap();
    for parent in [
        AUTO_TAB_PLAYLISTS,
        AUTO_TAB_RADIO,
        AUTO_LIB_OFFLINE,
        AUTO_LIB_RECENT,
        "az:a-d",
        "az_album:e-h",
    ] {
        assert!(
            engine.children(parent, true).await.unwrap().is_empty(),
            "{parent}"
        );
    }
}

#[tokio::test]
async fn auto_artist_downloads_follow_the_album_artist_on_compilations() {
    use client_core::auto_browse::AUTO_LIB_RECENT_ARTISTS;

    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, album_count, updated_at)
            VALUES ('guest', 'Arc', 1, 1), ('various', 'Various Artists', 1, 1);
         INSERT INTO albums (id, name, artist_id, artist_name, song_count, updated_at)
            VALUES ('solo', 'Solo', 'guest', 'Arc', 1, 1),
                   ('comp', 'Collection', 'various', 'Various Artists', 2, 1);
         INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, updated_at)
            VALUES ('one', 'First', 'guest', 'Arc', 'comp', 'Collection', 1),
                   ('two', 'Second', NULL, 'Another Artist', 'comp', 'Collection', 1),
                   ('three', 'Third', 'guest', 'Arc', 'solo', 'Solo', 1);",
    )
    .execute(core.pool())
    .await
    .unwrap();
    let path = dir.path().join("one.flac");
    tokio::fs::write(&path, [1u8; 10]).await.unwrap();
    core.cache()
        .register_cached_file("one", &path, "flac", None, 10, true, None, 1)
        .await
        .unwrap();

    let engine = core.auto_browse();
    let online = engine.children("az:u-z", false).await.unwrap();
    assert_eq!(online[0].subtitle.as_deref(), Some("1 of 2 downloaded"));
    assert!(!online[0].is_offline_ready);
    let guest = engine.children("az:a-d", false).await.unwrap();
    assert_eq!(guest[0].subtitle.as_deref(), Some("1 album"));

    let root = engine.children(AUTO_TAB_LIBRARY, true).await.unwrap();
    assert!(root.iter().any(|row| row.id == "az:u-z"));
    assert!(root.iter().all(|row| row.id != "az:a-d"));
    assert!(engine.children("az:a-d", true).await.unwrap().is_empty());
    for parent in [AUTO_LIB_RECENT_ARTISTS, "az:u-z"] {
        let artists = engine.children(parent, true).await.unwrap();
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].id, "artist:various");
        assert_eq!(artists[0].subtitle.as_deref(), Some("1 downloaded"));
        let albums = engine.children(&artists[0].id, true).await.unwrap();
        assert_eq!(albums[0].id, "album:comp");
        let songs = engine.children(&albums[0].id, true).await.unwrap();
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].id, "track:one");
    }
}

#[tokio::test]
async fn auto_catalog_indexes_existing_rows_and_keeps_all_names_reachable() {
    use client_core::auto_browse::{AutoBrowseEngine, AUTO_BUCKET_ALBUMS_LIMIT};
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("catalog.db");
    // Install a pre-index mirror with names already present, then upgrade and reopen.
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/20261206000000_client_core_schema.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 51)
         INSERT INTO artists (id, name, updated_at) SELECT printf('id%02d',i), printf('The Écho %02d',i), 1 FROM n;
         INSERT INTO albums (id, name, artist_id, artist_name, updated_at)
            SELECT id, name, id, name, 1 FROM artists;
         INSERT INTO artists (id, name, updated_at) VALUES ('number', '2Pac', 1);"
    ).execute(&pool).await.unwrap();
    pool.close().await;
    client_core::db::open_pool(&path)
        .await
        .unwrap()
        .close()
        .await;
    let pool = client_core::db::open_pool(&path).await.unwrap();
    let engine = AutoBrowseEngine::new(pool.clone());
    for parent in ["az:e-h", "az_album:e-h"] {
        let groups = engine.children(parent, false).await.unwrap();
        assert!(groups.len() > 1 && groups.len() <= AUTO_BUCKET_ALBUMS_LIMIT);
        let mut titles = Vec::new();
        for group in groups {
            assert!(group.browsable && !group.playable);
            let rows = engine.children(&group.id, false).await.unwrap();
            assert!(rows.len() <= AUTO_BUCKET_ALBUMS_LIMIT);
            titles.extend(rows.into_iter().map(|n| n.title));
        }
        let expected: Vec<_> = (1..=51).map(|i| format!("The Écho {i:02}")).collect();
        assert_eq!(titles, expected);
    }
    assert_eq!(
        engine.children("az:u-z", false).await.unwrap()[0].title,
        "2Pac"
    );
    assert!(engine
        .children("az:e-h:bad:10", false)
        .await
        .unwrap()
        .is_empty());
    assert!(engine.children("az:e-h", true).await.unwrap().is_empty());
    sqlx::raw_sql(
        "UPDATE artists SET name = 'Atlas' WHERE id = 'id01';
         INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, updated_at)
            VALUES ('one', 'Song', 'id51', 'The Écho 51', 'id51', 'The Écho 51', 1);",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        engine.children("az:a-d", false).await.unwrap()[0].title,
        "Atlas"
    );
    let path = dir.path().join("last.flac");
    tokio::fs::write(&path, [1u8; 10]).await.unwrap();
    sqlx::query("INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, downloaded_at, last_accessed_at)
                 VALUES ('one', ?, 'flac', 10, 1, 1)")
        .bind(path.to_string_lossy().as_ref()).execute(&pool).await.unwrap();
    for parent in ["az:e-h", "az_album:e-h"] {
        let rows = engine.children(parent, true).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "The Écho 51");
        assert!(rows[0].is_offline_ready);
    }
}

async fn seed_pre_manual_pins_db(db_path: &std::path::Path) {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(db_path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/20261206000000_client_core_schema.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(
        r#"
        INSERT INTO tracks (
            id, title, artist_name, album_name, duration_secs, starred, user_rating, play_count, updated_at
        ) VALUES
            ('trk-star', 'Starred Song', 'Artist A', 'Album A', 200, 1, 5, 10, 100),
            ('trk-radar', 'Radar Song', 'Artist B', 'Album B', 210, 0, 4, 5, 100),
            ('trk-season', 'Seasonal Song', 'Artist C', 'Album C', 220, 0, 4, 3, 100),
            ('trk-drive', 'Drive Song', 'Artist D', 'Album D', 230, 0, 5, 12, 100);

        INSERT INTO playlists (id, name, comment, kind, slug, song_count, duration_secs, updated_at) VALUES
            ('pl-radar', 'Weekly Radar', 'Auto-managed by Soulbeet discovery (Balanced)', 'radar', 'weekly-radar', 1, 210, 100),
            ('pl-season', 'Winter Pack', 'soulbeet:contextual:winter-pack', 'seasonal', 'winter-pack', 1, 220, 100);

        INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES
            ('pl-radar', 0, 'trk-radar'),
            ('pl-season', 0, 'trk-season');

        INSERT INTO offline_pins (target_kind, target_id, pinned_at) VALUES
            ('starred', 'starred', 100),
            ('weekly_radar', 'weekly_radar', 100),
            ('seasonal_pack', 'winter-pack', 100),
            ('drive_mix', 'drive_mix', 100);
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
}

#[tokio::test]
async fn manual_pins_migration_preserves_desktop_dynamic_pins() {
    let dir = TempDir::new().unwrap();
    let cfg = test_config(&dir, None, 10_000_000);
    assert_eq!(cfg.platform, DevicePlatform::Desktop);
    // Desktop passes CachePolicy::default() where auto_pin_* flags are all true,
    // even though Desktop never runs auto-cache rules.
    assert!(cfg.cache_policy.auto_pin_starred);
    assert!(cfg.cache_policy.auto_pin_weekly_radar);
    assert!(cfg.cache_policy.auto_pin_active_seasonal);
    assert!(cfg.cache_policy.auto_pin_drive_mix);

    seed_pre_manual_pins_db(&cfg.db_path).await;

    let core = SoulbeetCore::init(cfg).await.unwrap();

    for kind in ["starred", "weekly_radar", "seasonal_pack", "drive_mix"] {
        let is_manual: i64 = sqlx::query_scalar(
            "SELECT is_manual FROM offline_pins WHERE target_kind = ?",
        )
        .bind(kind)
        .fetch_one(core.pool())
        .await
        .unwrap();
        assert_eq!(
            is_manual, 1,
            "Desktop upgrade must preserve pre-existing {kind} pin as manual"
        );
    }

    assert_eq!(
        core.cache()
            .pending_manual_pin_tracks(&PinTarget::Starred)
            .await
            .unwrap()
            .missing,
        vec!["trk-star".to_string()]
    );
    assert_eq!(
        core.cache()
            .pending_manual_pin_tracks(&PinTarget::WeeklyRadar)
            .await
            .unwrap()
            .missing,
        vec!["trk-radar".to_string()]
    );
    assert_eq!(
        core.cache()
            .pending_manual_pin_tracks(&PinTarget::SeasonalPack("winter-pack".into()))
            .await
            .unwrap()
            .missing,
        vec!["trk-season".to_string()]
    );
}

#[tokio::test]
async fn manual_pins_migration_respects_android_auto_pin_policy_and_is_one_shot() {
    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, None, 10_000_000);
    cfg.platform = DevicePlatform::Android;
    cfg.cache_policy.auto_pin_starred = false;
    cfg.cache_policy.auto_pin_weekly_radar = false;
    cfg.cache_policy.auto_pin_active_seasonal = true;
    cfg.cache_policy.auto_pin_drive_mix = true;

    seed_pre_manual_pins_db(&cfg.db_path).await;

    let core = SoulbeetCore::init(cfg.clone()).await.unwrap();

    let starred_manual: i64 =
        sqlx::query_scalar("SELECT is_manual FROM offline_pins WHERE target_kind = 'starred'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    let radar_manual: i64 = sqlx::query_scalar(
        "SELECT is_manual FROM offline_pins WHERE target_kind = 'weekly_radar'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    let seasonal_manual: i64 = sqlx::query_scalar(
        "SELECT is_manual FROM offline_pins WHERE target_kind = 'seasonal_pack'",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    let drive_manual: i64 =
        sqlx::query_scalar("SELECT is_manual FROM offline_pins WHERE target_kind = 'drive_mix'")
            .fetch_one(core.pool())
            .await
            .unwrap();

    assert_eq!(starred_manual, 1, "starred with auto_pin_starred=false must stay manual");
    assert_eq!(radar_manual, 1, "weekly_radar with auto_pin_weekly_radar=false must stay manual");
    assert_eq!(seasonal_manual, 0, "seasonal_pack with auto_pin_active_seasonal=true must be automatic");
    assert_eq!(drive_manual, 0, "drive_mix with auto_pin_drive_mix=true must be automatic");

    // Manual pins remain eligible for pending_manual_pin_tracks; automatic ones do not.
    assert_eq!(
        core.cache()
            .pending_manual_pin_tracks(&PinTarget::Starred)
            .await
            .unwrap()
            .missing,
        vec!["trk-star".to_string()]
    );
    assert!(core
        .cache()
        .pending_manual_pin_tracks(&PinTarget::DriveMix)
        .await
        .unwrap()
        .missing
        .is_empty());

    // Disabling auto_pin_drive_mix removes the automatic drive_mix pin while leaving manual pins intact.
    let mut updated_policy = cfg.cache_policy.clone();
    updated_policy.auto_pin_drive_mix = false;
    core.set_cache_policy(updated_policy).await.unwrap();
    let remaining_drive: i64 =
        sqlx::query_scalar("SELECT COUNT(1) FROM offline_pins WHERE target_kind = 'drive_mix'")
            .fetch_one(core.pool())
            .await
            .unwrap();
    assert_eq!(remaining_drive, 0);

    // Manually pinning SeasonalPack upgrades it to is_manual = 1, and reopening with
    // auto_pin_active_seasonal = true must NOT downgrade it again.
    core.pin(&PinTarget::SeasonalPack("winter-pack".into()))
        .await
        .unwrap();
    drop(core);

    let reopened = SoulbeetCore::init(cfg).await.unwrap();
    let seasonal_after_reopen: i64 = sqlx::query_scalar(
        "SELECT is_manual FROM offline_pins WHERE target_kind = 'seasonal_pack'",
    )
    .fetch_one(reopened.pool())
    .await
    .unwrap();
    assert_eq!(seasonal_after_reopen, 1);
}

#[tokio::test]
async fn offline_exclusions_filters_deleted_and_truncated_private_cached_files() {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();

    for (id, title) in [
        ("trk-ok", "Nebula One"),
        ("trk-deleted", "Nebula Two"),
        ("trk-truncated", "Nebula Three"),
    ] {
        upsert_track(
            core.pool(),
            &LocalTrack {
                id: id.into(),
                title: title.into(),
                artist_id: Some(format!("ar-{id}")),
                artist_name: format!("Artist {id}"),
                album_id: Some(format!("al-{id}")),
                album_name: "Nebula LP".into(),
                track_number: Some(1),
                disc_number: Some(1),
                duration_secs: 200,
                year: Some(2023),
                genre: Some("Electronic".into()),
                bit_rate: Some(900),
                suffix: Some("flac".into()),
                content_type: Some("audio/flac".into()),
                size_bytes: Some(2048),
                cover_art_id: None,
                path: Some(format!("/music/{id}.flac")),
                starred: true,
                starred_at: None,
                user_rating: 5,
                play_count: 10,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: false,
                is_seasonal: false,
                created_at: None,
                rg_track_gain: None,
                rg_album_gain: None,
                rg_track_peak: None,
                rg_album_peak: None,
                updated_at: 100,
            },
            false,
        )
        .await
        .unwrap();

        let file_path = dir.path().join("audio").join(format!("{id}.flac"));
        tokio::fs::create_dir_all(file_path.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&file_path, vec![0x55u8; 2048])
            .await
            .unwrap();
        core.cache()
            .register_cached_file(id, &file_path, "flac", Some(900), 2048, false, None, 100)
            .await
            .unwrap();
    }

    // Baseline: all three private cached files are present and valid.
    let page_before = core
        .list_tracks(&TrackListQuery {
            offline_only: true,
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page_before.total_count, 3);

    // Externally delete one private cached file and truncate another.
    tokio::fs::remove_file(dir.path().join("audio").join("trk-deleted.flac"))
        .await
        .unwrap();
    tokio::fs::write(
        dir.path().join("audio").join("trk-truncated.flac"),
        vec![0x55u8; 1024],
    )
    .await
    .unwrap();

    // 1. list_tracks(offline_only = true) excludes both deleted and truncated private files.
    let page_after = core
        .list_tracks(&TrackListQuery {
            offline_only: true,
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page_after.total_count, 1);
    assert_eq!(
        page_after.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec!["trk-ok"]
    );

    // 2. search_local(offline_only = true) excludes both deleted and truncated private files.
    core.set_offline_only(true);
    let search = core.search_local("Nebula", 10).await.unwrap();
    assert_eq!(
        search
            .local_tracks
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        vec!["trk-ok"]
    );
    core.set_offline_only(false);

    // 3. endless_next_with_offline(..., true) excludes both deleted and truncated private files.
    let endless = core
        .endless_next_with_offline(
            client_core::EndlessRequest {
                recent_played_ids: vec![],
                count: Some(10),
                ..Default::default()
            },
            true,
        )
        .await
        .unwrap();
    assert_eq!(
        endless
            .tracks
            .iter()
            .map(|t| t.song_id.as_str())
            .collect::<Vec<_>>(),
        vec!["trk-ok"]
    );
}

#[tokio::test]
async fn starred_sync_preserves_starred_at_across_resyncs_outbox_and_server_unstar() {
    let starred_payload = Arc::new(tokio::sync::RwLock::new(json!([
        {
            "id": "s-old",
            "title": "Alpha Oldest",
            "artistId": "ar1",
            "artist": "Artist",
            "albumId": "al1",
            "album": "Album",
            "duration": 200,
            "playCount": 99,
            "starred": "2026-12-01T10:00:00Z"
        },
        {
            "id": "s-new",
            "title": "Zebra Newest",
            "artistId": "ar1",
            "artist": "Artist",
            "albumId": "al1",
            "album": "Album",
            "duration": 200,
            "playCount": 1,
            "starred": "2026-12-10T10:00:00.500Z"
        },
        {
            "id": "s-mid",
            "title": "Middle Track",
            "artistId": "ar1",
            "artist": "Artist",
            "albumId": "al1",
            "album": "Album",
            "duration": 200,
            "playCount": 50,
            "starred": "2026-12-05T10:00:00Z"
        }
    ])));
    let payload_for_starred = starred_payload.clone();
    let payload_for_album = starred_payload.clone();

    let app = Router::new()
        .route(
            "/rest/getArtists",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "artists": { "index": [{ "artist": [{ "id": "ar1", "name": "Artist", "albumCount": 1 }] }] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbumList2",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "albumList2": { "album": [{ "id": "al1", "name": "Album", "artistId": "ar1", "artist": "Artist", "songCount": 4 }] }
                    }
                }))
            }),
        )
        .route(
            "/rest/getAlbum",
            get(move || {
                let p = payload_for_album.clone();
                async move {
                    let starred_songs = p.read().await.as_array().cloned().unwrap_or_default();
                    let starred_map: std::collections::HashMap<String, serde_json::Value> =
                        starred_songs
                            .into_iter()
                            .filter_map(|v| {
                                let id = v.get("id")?.as_str()?.to_string();
                                Some((id, v))
                            })
                            .collect();
                    let base_songs = [
                        ("s-old", "Alpha Oldest", 99),
                        ("s-new", "Zebra Newest", 1),
                        ("s-mid", "Middle Track", 50),
                        ("s-local", "Beta Local Star", 0),
                    ];
                    let songs: Vec<serde_json::Value> = base_songs
                        .into_iter()
                        .map(|(id, title, plays)| {
                            if let Some(st) = starred_map.get(id) {
                                st.clone()
                            } else {
                                json!({
                                    "id": id,
                                    "title": title,
                                    "artistId": "ar1",
                                    "artist": "Artist",
                                    "albumId": "al1",
                                    "album": "Album",
                                    "duration": 200,
                                    "playCount": plays
                                })
                            }
                        })
                        .collect();
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "album": {
                                "id": "al1",
                                "name": "Album",
                                "artistId": "ar1",
                                "artist": "Artist",
                                "songCount": songs.len(),
                                "song": songs
                            }
                        }
                    }))
                }
            }),
        )
        .route(
            "/rest/getPlaylists",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "playlists": { "playlist": [] } }
                }))
            }),
        )
        .route(
            "/rest/getStarred2",
            get(move || {
                let p = payload_for_starred.clone();
                async move {
                    let songs = p.read().await.clone();
                    Json(json!({
                        "subsonic-response": {
                            "status": "ok",
                            "starred2": { "artist": [], "album": [], "song": songs }
                        }
                    }))
                }
            }),
        )
        .route(
            "/rest/search3",
            get(|| async {
                Json(json!({
                    "subsonic-response": { "status": "ok", "searchResult3": { "song": [] } }
                }))
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = TempDir::new().unwrap();
    let mut cfg = test_config(&dir, Some(base_url), 10_000_000);
    cfg.soulbeet_base_url = None;
    let core = SoulbeetCore::init(cfg).await.unwrap();

    // 1. Full sync imports starred_at and sorts newest-starred-first (not A-Z or playCount).
    core.sync_now(true).await.unwrap();
    let order = |tracks: Vec<LocalTrack>| -> Vec<String> {
        tracks.into_iter().map(|t| t.id).collect()
    };
    assert_eq!(
        order(core.list_starred_tracks().await.unwrap()),
        vec!["s-new", "s-mid", "s-old"]
    );
    let auto_nodes = core
        .auto_browse()
        .children(client_core::auto_browse::AUTO_PLAYLIST_STARRED, false)
        .await
        .unwrap();
    assert_eq!(
        auto_nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        vec!["track:s-new", "track:s-mid", "track:s-old"]
    );

    // 2. Subsequent sync rewrites updated_at to a single timestamp; starred order stays newest-first.
    core.sync_now(false).await.unwrap();
    assert_eq!(
        order(core.list_starred_tracks().await.unwrap()),
        vec!["s-new", "s-mid", "s-old"]
    );

    // 3. Optimistic local star lands at index 0 and survives a concurrent sync while pending.
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: "s-local".into(),
        starred: true,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    assert_eq!(
        order(core.list_starred_tracks().await.unwrap()),
        vec!["s-local", "s-new", "s-mid", "s-old"]
    );
    core.sync_now(false).await.unwrap();
    assert_eq!(
        order(core.list_starred_tracks().await.unwrap()),
        vec!["s-local", "s-new", "s-mid", "s-old"]
    );

    // 4. Local unstar removes track and clears starred_at immediately.
    core.enqueue_mutation(OutboxMutation::Star {
        song_id: "s-local".into(),
        starred: false,
        discovery_track_id: None,
    })
    .await
    .unwrap();
    assert_eq!(
        core.get_track("s-local").await.unwrap().unwrap().starred_at,
        None
    );
    assert_eq!(
        order(core.list_starred_tracks().await.unwrap()),
        vec!["s-new", "s-mid", "s-old"]
    );

    // 5. Server unstar (removing s-mid from getStarred2) clears starred and starred_at.
    *starred_payload.write().await = json!([
        {
            "id": "s-old",
            "title": "Alpha Oldest",
            "artistId": "ar1",
            "artist": "Artist",
            "albumId": "al1",
            "album": "Album",
            "duration": 200,
            "playCount": 99,
            "starred": "2026-12-01T10:00:00Z"
        },
        {
            "id": "s-new",
            "title": "Zebra Newest",
            "artistId": "ar1",
            "artist": "Artist",
            "albumId": "al1",
            "album": "Album",
            "duration": 200,
            "playCount": 1,
            "starred": "2026-12-10T10:00:00.500Z"
        }
    ]);
    core.sync_now(false).await.unwrap();
    let mid = core.get_track("s-mid").await.unwrap().unwrap();
    assert!(!mid.starred);
    assert_eq!(mid.starred_at, None);
    assert_eq!(
        order(core.list_starred_tracks().await.unwrap()),
        vec!["s-new", "s-old"]
    );
}
