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
    AudioQualityProfile, CachePolicy, ClientConfig, ConnectClientMessageDto, ConnectCommandDto,
    ConnectDeviceDto, ConnectRepeatMode, ConnectServerEventDto, DevicePlatform, LocalAlbum,
    LocalArtist, LocalPlaylist, LocalTrack, NavidromeCredentials, OutboxMutation,
    PersistedPlaybackSession, PinTarget, PlaybackSnapshotDto, PlaybackSource, RemoteCatalogAlbum,
    SoulbeetAuth, TrackListQuery, TrackSort, VoiceMatchKind,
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

#[derive(Default)]
struct StubState {
    base_url: Mutex<String>,
    playlist_fetch_count: AtomicUsize,
    static_playlist_fetch_count: AtomicUsize,
    remote_search_hits: AtomicUsize,
    fail_star_409_retryable: AtomicBool,
    fail_drop_409_permanent: AtomicBool,
    curation_log: Mutex<Vec<String>>,
    new_album_enabled: AtomicBool,
    bootstrap_returns_no_navidrome: AtomicBool,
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
    *state.accepted_auth_token.lock().await = "test-token".to_string();
    let app = Router::new()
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
    (
        StatusCode::OK,
        Json(json!({
            "user_id": "u1",
            "username": "alice",
            "is_admin": false,
            "navidrome": navidrome,
            "promote_threshold": 4,
            "auto_delete_enabled": true,
            "discovery_enabled": true
        })),
    )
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
                track_count: Some(13),
                provider,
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
        }],
        albums_complete: true,
        singles_complete: true,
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

async fn handle_curation_star(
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
    if st.fail_star_409_retryable.load(Ordering::SeqCst) {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "message": "Navidrome temporarily unreachable",
                "code": 409,
                "details": {
                    "code": "navidrome_unreachable",
                    "stage": "library_check",
                    "message": "Navidrome temporarily unreachable",
                    "retry": "same_source_later",
                    "retry_advice": "retryable",
                    "retry_after_seconds": 30
                }
            })),
        );
    }
    let id = req["song_id"].as_str().unwrap_or_default();
    let starred = req["starred"].as_bool().unwrap_or(false);
    st.curation_log
        .lock()
        .await
        .push(format!("star:{id}:{starred}"));
    (StatusCode::OK, Json(json!({ "ok": true })))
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
    let Some(req) = body.get("req") else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "missing Dioxus req wrapper" })),
        );
    };
    if st.fail_drop_409_permanent.load(Ordering::SeqCst) {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "message": "Track protected by another listener",
                "code": 409,
                "details": {
                    "code": "delete_blocked_by_other_user",
                    "stage": "delete",
                    "message": "Track protected by another listener",
                    "retry": "not_retryable",
                    "retry_advice": "not_retryable"
                }
            })),
        );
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
            "comment": "Soulbeet Discovery - Balanced",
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
        "pl-disc" => ("Balanced", json!("Soulbeet Discovery - Balanced")),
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

async fn handle_get_starred2() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "starred2": {
                "artist": [{ "id": "ar1", "name": "Daft Punk", "albumCount": 2 }],
                "album": [{ "id": "al1", "name": "Random Access Memories", "artist": "Daft Punk" }],
                "song": []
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
            ConnectClientMessageDto::UpdateState { snapshot } => {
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
            ConnectClientMessageDto::TransferTo { snapshot, .. } => {
                let event = ConnectServerEventDto::Command {
                    from_device_id: "desktop-1".to_string(),
                    command: ConnectCommandDto::TransferPlayback {
                        from_device_id: "desktop-1".to_string(),
                        snapshot,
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

    // 4. Delta sync: enable new album al2 (whose path is "Daft Punk/Discovery/..."!), hide pl-ephemeral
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
                user_rating: 0,
                play_count: 0,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: false,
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

    let remote_opus = core
        .resolve_playback_source("t-old-unpinned", &AudioQualityProfile::CellularOpus160)
        .await
        .unwrap();
    match remote_opus {
        PlaybackSource::RemoteStream {
            url,
            format,
            bit_rate,
        } => {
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
    // - star:s1 returns HTTP 409 retryable -> MUST NOT be deleted, enters backoff, blocks rate:s1 & scrobble:s1
    // - drop:s3 returns HTTP 409 not_retryable -> dead-lettered (does NOT block s2)
    // - keep:s2 succeeds!
    // - corrupt-1 is dead-lettered without aborting drain!
    let first = core.drain_outbox().await.unwrap();
    assert_eq!(first.replayed, 1);
    assert_eq!(first.failed, 3); // star:s1 (retryable) + drop:s3 (permanent) + corrupt-1
    assert_eq!(first.remaining, 3); // star:s1, rate:s1, scrobble:s1
    assert_eq!(*state.curation_log.lock().await, vec!["keep:s2".to_string()]);
    assert_eq!(core.outbox().dead_lettered().await.unwrap().len(), 2);

    // CRITICAL FIFO BACKOFF CHECK: Drain AGAIN immediately while star:s1 is still in retry backoff
    // (next_retry_at > now). Even though rate:s1 and scrobble:s1 have next_retry_at == 0,
    // they MUST remain blocked behind star:s1 and NEVER overtake it!
    state.fail_star_409_retryable.store(false, Ordering::SeqCst);
    let while_backed_off = core.drain_outbox().await.unwrap();
    assert_eq!(while_backed_off.replayed, 0);
    assert_eq!(while_backed_off.failed, 0);
    assert_eq!(while_backed_off.remaining, 3);
    assert_eq!(*state.curation_log.lock().await, vec!["keep:s2".to_string()]);

    // Clear retry backoff timestamp to simulate backoff expiry.
    sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0 WHERE dead_letter = 0")
        .execute(core.pool())
        .await
        .unwrap();

    let second = core.drain_outbox().await.unwrap();
    assert_eq!(second.replayed, 3);
    assert_eq!(second.failed, 0);
    assert_eq!(second.remaining, 0);

    // Exact FIFO order preserved for s1!
    assert_eq!(
        *state.curation_log.lock().await,
        vec![
            "keep:s2".to_string(),
            "star:s1:true".to_string(),
            "rate:s1:5".to_string(),
            "scrobble:s1".to_string(),
        ]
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
            user_rating: 0,
            play_count: 5,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
            user_rating: 0,
            play_count: 2,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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

    // Explicit provider override via search_remote("...", Some("musicbrainz"), 20)
    let mb_remote = core
        .search_remote("Daft Punk", Some("musicbrainz"), 20)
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
        .get_remote_artist("dz-ar-dp", Some("Daft Punk"))
        .await
        .unwrap()
        .expect("artist detail should be Some");
    assert_eq!(artist_detail.artist.name, "Daft Punk");
    assert_eq!(artist_detail.provider, "deezer");
    assert_eq!(artist_detail.top_tracks.len(), 1);
    assert_eq!(artist_detail.albums.len(), 1);

    state.artist_returns_none.store(true, Ordering::SeqCst);
    assert!(core
        .get_remote_artist("dz-missing", None)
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
    let offline_remote = core.search_remote("Daft Punk", None, 10).await.unwrap();
    assert!(offline_remote.tracks.is_empty());
    assert!(matches!(
        core.get_remote_album("dz-al-hw").await,
        Err(CoreError::Offline(_))
    ));
    assert!(matches!(
        core.get_remote_artist("dz-ar-dp", None).await,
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
                user_rating: 5,
                play_count: 3,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: false,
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
    assert_eq!(lib[0].subtitle.as_deref(), Some("1 tracks ready"));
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

    // 6. Ignition resumption persists exact queue across session save/load
    let session = PersistedPlaybackSession {
        queue_track_ids: vec!["tr-noel".to_string(), "tr-dp".to_string()],
        current_index: 1,
        position_ms: 42_500,
        is_playing: true,
        source_label: Some("Noël à la Française".to_string()),
        updated_at: now,
    };
    core.save_playback_session(&session).await.unwrap();
    let loaded = core.load_playback_session().await.unwrap().unwrap();
    assert_eq!(loaded, session);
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
        song_id: Some("s1".to_string()),
        title: Some("Get Lucky".to_string()),
        artist: Some("Daft Punk".to_string()),
        album: Some("Random Access Memories".to_string()),
        cover_art_id: Some("ca-al1".to_string()),
        is_playing: true,
        position_ms: 15_000,
        duration_ms: 369_000,
        queue_song_ids: vec!["s1".to_string()],
        queue_index: 0,
        queue_window_start: 0,
        volume: 0.85,
        is_pending_discovery: false,
        updated_at_unix: now_unix(),
        updated_at_ms: now_unix() * 1000,
        shuffle: false,
        repeat_mode: ConnectRepeatMode::Off,
        muted: false,
        queue_tracks: Vec::new(),
        queue_tracks_offset: 0,
        endless: false,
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
        .transfer_playback_to("android-1".to_string(), snapshot)
        .await
        .unwrap();
    let handoff = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    match handoff {
        ConnectServerEventDto::Command {
            command: ConnectCommandDto::TransferPlayback { from_device_id, .. },
            ..
        } => {
            assert_eq!(from_device_id, "desktop-1");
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
                user_rating: 0,
                play_count: 0,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: is_disc,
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

    // Drop must mark discovery track removed WITHOUT stamping user_rating = 1.
    core.enqueue_mutation(OutboxMutation::Drop {
        song_id: "s-drop".to_string(),
        discovery_track_id: Some("disc-s-drop".to_string()),
        confirm_delete: false,
    })
    .await
    .unwrap();
    let dropped = get_track(core.pool(), "s-drop").await.unwrap().unwrap();
    assert!(!dropped.is_discovery);
    assert_eq!(dropped.user_rating, 0);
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
    let orphan_audio = audio_dir.join("stale.1234.part");
    let orphan_art = art_dir.join("stale-art.5678.part");
    std::fs::write(&orphan_audio, b"partial").unwrap();
    std::fs::write(&orphan_art, b"partial").unwrap();

    let core = SoulbeetCore::init(test_config(&dir, Some(base_url.clone()), 10_000_000))
        .await
        .unwrap();
    assert!(!orphan_audio.exists(), "init must sweep orphaned audio .part");
    assert!(!orphan_art.exists(), "init must sweep orphaned cover art .part");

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
                        (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response()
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
        reqwest::Client::new(),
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
            user_rating: 0,
            play_count: 1,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
    assert_eq!(az_ad.len(), 50);
    assert_eq!(
        az_ad[0].title, "The Beatles",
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
        AUTO_TAB_FOR_YOU, AUTO_TAB_PLAYLISTS, AUTO_TAB_RADIO, GROUP_CONTINUE_LISTENING,
        GROUP_DISCOVER, GROUP_GENRES, GROUP_QUICK_STATIONS, GROUP_RIGHT_NOW,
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
            user_rating: 5,
            play_count: 10,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
            user_rating: 1,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
            updated_at: now,
        },
    )
    .await
    .unwrap();

    // 1. For You: Drive Mix is #1 in Right Now, Weekly Radar + Triage in Discover, OutRun in Continue Listening
    let for_you = core.auto_browse().children(AUTO_TAB_FOR_YOU, false).await.unwrap();
    assert_eq!(for_you[0].id, AUTO_FOR_YOU_DRIVE_MIX);
    assert_eq!(for_you[0].group_title.as_deref(), Some(GROUP_RIGHT_NOW));
    assert_eq!(for_you[0].sleeve_slug.as_deref(), Some("drive"));
    assert!(for_you[0].playable && for_you[0].browsable);

    let drive_tracks = core.auto_browse().children(AUTO_FOR_YOU_DRIVE_MIX, false).await.unwrap();
    assert_eq!(drive_tracks.len(), 1, "1-star tracks must be excluded from Drive Mix");
    assert_eq!(drive_tracks[0].id, "track:tr-good");

    let radar = for_you.iter().find(|n| n.id == "playlist:pl-radar").unwrap();
    assert_eq!(radar.group_title.as_deref(), Some(GROUP_DISCOVER));
    assert_eq!(radar.sleeve_slug.as_deref(), Some("weekly_radar"));
    assert!(radar.cover_art_id.is_none(), "mix sleeve playlists must not fetch Navidrome pl-* art");

    let triage = for_you.iter().find(|n| n.id == AUTO_FOR_YOU_TRIAGE).unwrap();
    assert_eq!(triage.group_title.as_deref(), Some(GROUP_DISCOVER));
    assert_eq!(triage.sleeve_slug.as_deref(), Some("triage"));
    assert!(triage.playable && triage.browsable);

    assert!(for_you
        .iter()
        .any(|n| n.id == "album:al-1" && n.group_title.as_deref() == Some(GROUP_CONTINUE_LISTENING)));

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
    assert_eq!(radio[0].sleeve_slug.as_deref(), Some("shuffle"));
    assert!(radio
        .iter()
        .any(|n| n.id == "radio:genre:Synthwave" && n.group_title.as_deref() == Some(GROUP_GENRES)));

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
            user_rating: 5,
            play_count: 3,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
async fn classify_playlist_and_playlist_nodes_sleeves_and_fallback_cover() {
    use client_core::sync::classify_playlist;

    assert_eq!(
        classify_playlist("Comfort Zone", None),
        ("discovery".into(), Some("comfort".into()), true)
    );
    assert_eq!(
        classify_playlist("Comfort Mix", None),
        ("discovery".into(), Some("comfort".into()), true)
    );
    assert_eq!(
        classify_playlist("Fresh Picks", None),
        ("discovery".into(), Some("weekly_radar".into()), true)
    );
    assert_eq!(
        classify_playlist("Fresh Arrivals", None),
        ("discovery".into(), Some("fresh_arrivals".into()), true)
    );
    assert_eq!(
        classify_playlist("Christmas Mix", None),
        ("seasonal".into(), Some("winter_holiday".into()), true)
    );
    assert_eq!(
        classify_playlist("Christmas", None),
        ("seasonal".into(), Some("winter_holiday".into()), true)
    );
    assert_eq!(
        classify_playlist("Winter Holiday", None),
        ("seasonal".into(), Some("winter_holiday".into()), true)
    );
    assert_eq!(
        classify_playlist("Holiday Mix", None),
        ("seasonal".into(), Some("winter_holiday".into()), true)
    );
    assert_eq!(
        classify_playlist("NOËL", None),
        ("seasonal".into(), Some("winter_holiday".into()), true)
    );
    // Personal user playlists containing "Holiday" or "Noel" must NOT be hijacked as seasonal.
    assert_eq!(
        classify_playlist("Summer Holiday Roadtrip", None),
        ("user".into(), None, false)
    );
    assert_eq!(
        classify_playlist("Noel Gallagher Essentials", None),
        ("user".into(), None, false)
    );
    // Explicit soulbeet:contextual slug still takes precedence over name heuristics.
    assert_eq!(
        classify_playlist("Holiday Cozy", Some("soulbeet:contextual:cozy_winter")),
        ("seasonal".into(), Some("cozy_winter".into()), true)
    );
    assert_eq!(
        classify_playlist("[T] 3+ Stars - Random", Some("Smart playlist")),
        ("smart".into(), None, true)
    );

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
            user_rating: 4,
            play_count: 1,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
            updated_at: now + 2,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(core.pool(), "pl-3star-rot", &["tr-rot-1".to_string()])
        .await
        .unwrap();

    // Curated playlist that landed in kind="user" -> gets sleeve_slug and clears cover_art_id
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
    assert_eq!(summer_pl.sleeve_slug.as_deref(), Some("summer"));
    assert_eq!(summer_pl.cover_art_id, None);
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
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
            user_rating,
            play_count,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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

    // Mark t2 and t3 as cached offline
    for tid in ["t2", "t3"] {
        sqlx::query(
            "INSERT INTO offline_downloads (track_id, local_path, format, bit_rate, size_bytes, pinned, pin_source, downloaded_at, last_accessed_at) VALUES (?, '/tmp/f.flac', 'flac', 900, 1000, 1, 'test', 100, 100)",
        )
        .bind(tid)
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
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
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
        user_rating: 0,
        play_count: 0,
        last_played_at: None,
        musicbrainz_id: None,
        is_discovery,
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
