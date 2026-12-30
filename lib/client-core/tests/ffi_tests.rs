use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message as AxumWsMsg, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Notify;

use client_core::db::{
    now_unix, replace_playlist_tracks, upsert_album, upsert_artist, upsert_discovery_track,
    upsert_playlist, upsert_track,
};
use client_core::ffi::{
    connect_row_to_remove, default_cache_policy, CoreEventListener, FfiAcquireAndPlayEvent, FfiAcquireAndPlayStage,
    FfiAudioQualityProfile, FfiAutoBrowseGroupKind, FfiAutoDownloadEvent, FfiAutoNodeKind,
    FfiCachePolicy, FfiCacheStats, FfiCheckOffer, FfiClientConfig, FfiConnectCommand,
    FfiConnectEvent, FfiConnectRepeatMode, FfiConnectState, FfiCurationPatch, FfiDevicePlatform,
    FfiDomainRevisions, FfiDrainReport, FfiError, FfiLibraryCheck, FfiLibraryImports, FfiLookEnd,
    FfiManualReason, FfiMoveReceipt, FfiNavidromeCredentials, FfiNotListed, FfiOutboxMutation,
    FfiPersistedPlaybackSession, FfiPinTarget, FfiPlaybackSnapshot, FfiPlaybackSource,
    FfiShareDirection, FfiShareTracksRequest, FfiSongResult, FfiSoulbeetAuth, FfiSyncReport,
    FfiTrackSort, FfiTransferAction, FfiTransferGroup, FfiTransferNote, FfiTransferProblem,
    FfiTransferResult, FfiTransferSection, FfiTransferSnapshot, FfiTransferState,
    FfiUserNotification, FfiVoiceMatchKind, LibraryImportsListener, SoulbeetCoreHandle,
    TransferEventListener,
};
use client_core::models::{
    LocalAlbum, LocalArtist, LocalDiscoveryTrack, LocalPlaylist, LocalTrack,
};

#[path = "ffi/shared_audio.rs"]
mod shared_audio;

fn test_config(tmp: &TempDir, base_url: Option<String>, offline_only: bool) -> FfiClientConfig {
    let navidrome = base_url.as_ref().map(|u| FfiNavidromeCredentials {
        base_url: u.clone(),
        username: "alice".to_string(),
        subsonic_salt: "salt123".to_string(),
        subsonic_token: "tok123".to_string(),
        api_version: "1.16.1".to_string(),
        client_name: "Soulbeet".to_string(),
    });
    FfiClientConfig {
        db_path: tmp.path().join("client.db").display().to_string(),
        cache_dir: tmp.path().join("audio").display().to_string(),
        cover_art_dir: tmp.path().join("art").display().to_string(),
        soulbeet_base_url: base_url,
        soulbeet_auth: FfiSoulbeetAuth::Bearer {
            token: "initial-jwt".to_string(),
        },
        navidrome,
        device_id: "android-pixel-1".to_string(),
        device_name: "Pixel 9 Pro".to_string(),
        platform: FfiDevicePlatform::Android,
        offline_only,
        cache_policy: default_cache_policy(),
    }
}

async fn seed_sample_library(handle: &SoulbeetCoreHandle) {
    let pool = handle.core().pool();
    let now = now_unix();
    upsert_artist(
        pool,
        &LocalArtist {
            id: "art-1".into(),
            name: "Daft Punk".into(),
            album_count: 1,
            cover_art_id: Some("ca-art-1".into()),
            starred: true,
            musicbrainz_id: Some("mbid-dp".into()),
            updated_at: now,
        },
    )
    .await
    .unwrap();

    upsert_album(
        pool,
        &LocalAlbum {
            id: "alb-1".into(),
            name: "Random Access Memories".into(),
            artist_id: Some("art-1".into()),
            artist_name: "Daft Punk".into(),
            year: Some(2013),
            genre: Some("Electronic".into()),
            song_count: 2,
            duration_secs: 600,
            cover_art_id: Some("ca-alb-1".into()),
            starred: false,
            created_at: Some("2026-01-01T00:00:00Z".into()),
            updated_at: now,
        },
    )
    .await
    .unwrap();

    for (id, title, track_no) in [("trk-1", "Get Lucky", 1), ("trk-2", "Instant Crush", 2)] {
        upsert_track(
            pool,
            &LocalTrack {
                id: id.into(),
                title: title.into(),
                artist_id: Some("art-1".into()),
                artist_name: "Daft Punk".into(),
                album_id: Some("alb-1".into()),
                album_name: "Random Access Memories".into(),
                track_number: Some(track_no),
                disc_number: Some(1),
                duration_secs: 300,
                year: Some(2013),
                genre: Some("Electronic".into()),
                bit_rate: Some(1000),
                suffix: Some("flac".into()),
                content_type: Some("audio/flac".into()),
                size_bytes: Some(30_000_000),
                cover_art_id: Some("ca-alb-1".into()),
                path: Some(format!("Daft Punk/RAM/{title}.flac")),
                starred: false,
                starred_at: None,
                user_rating: 0,
                play_count: 3,
                last_played_at: None,
                musicbrainz_id: None,
                is_discovery: id == "trk-2",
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
        pool,
        &LocalPlaylist {
            id: "pl-1".into(),
            name: "Drive Mix".into(),
            comment: Some("moment:drive".into()),
            owner: Some("alice".into()),
            song_count: 2,
            duration_secs: 600,
            cover_art_id: Some("ca-alb-1".into()),
            is_smart: false,
            kind: "moment".into(),
            slug: Some("drive-mix".into()),
            changed_at: Some("2026-01-02T00:00:00Z".into()),
            offline_priority: true,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    replace_playlist_tracks(pool, "pl-1", &["trk-1".into(), "trk-2".into()])
        .await
        .unwrap();

    upsert_discovery_track(
        pool,
        &LocalDiscoveryTrack {
            id: "disc-1".into(),
            song_id: Some("trk-2".into()),
            artist: "Daft Punk".into(),
            title: "Instant Crush".into(),
            album: Some("Random Access Memories".into()),
            folder_path: Some("Discovery/Balanced/Instant Crush.flac".into()),
            profile_slug: Some("balanced".into()),
            mix_slug: None,
            status: "pending".into(),
            created_at: Some("2026-01-01T00:00:00Z".into()),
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

#[test]
fn non_tokio_thread_sync_and_async_calls_never_panic() {
    // Spawn a plain OS thread with ZERO Tokio runtime entered on it.
    let join = std::thread::spawn(|| {
        let tmp = TempDir::new().unwrap();
        let cfg = test_config(&tmp, None, true);

        // 1. Synchronous constructor + sync methods on a non-Tokio thread.
        let handle = SoulbeetCoreHandle::open_sync(cfg.clone()).unwrap();
        assert!(handle.is_offline_only());
        handle.set_offline_only(false);
        assert!(!handle.is_offline_only());
        handle.set_offline_only(true);

        let tabs = handle.auto_root_tabs();
        assert_eq!(tabs.len(), 4);
        assert_eq!(tabs[0].kind, FfiAutoNodeKind::Tab);
        assert_eq!(tabs[0].group_kind, None);

        // Zero-network sync cover-art miss.
        let miss = handle
            .cover_art_local_path_sync("missing-art".to_string())
            .unwrap();
        assert!(miss.is_none());

        // 2. Poll UniFFI async methods using a non-Tokio executor (`futures::executor::block_on`)
        //    proving our internal OwnedRuntime runs all Tokio I/O & timers safely.
        let stats = futures::executor::block_on(handle.cache_stats()).unwrap();
        assert_eq!(stats.cached_track_count, 0);

        let lib_stats = futures::executor::block_on(handle.library_stats()).unwrap();
        assert_eq!(lib_stats.track_count, 0);

        // Async constructor polled on a non-Tokio executor.
        let tmp2 = TempDir::new().unwrap();
        let handle2 = futures::executor::block_on(SoulbeetCoreHandle::open(test_config(
            &tmp2, None, false,
        )))
        .unwrap();
        let library_nodes =
            futures::executor::block_on(handle2.auto_children("tab:library".into())).unwrap();
        assert!(library_nodes
            .iter()
            .any(|n| n.id == "az:a-d" && n.group_kind == Some(FfiAutoBrowseGroupKind::Artists)));
        assert!(library_nodes
            .iter()
            .any(|n| n.id == "az_album:a-d" && n.group_kind == Some(FfiAutoBrowseGroupKind::Albums)));
        futures::executor::block_on(handle2.set_soulbeet_auth(FfiSoulbeetAuth::SessionCookie {
            token: "cookie-val".to_string(),
        }))
        .unwrap();
        futures::executor::block_on(handle2.set_soulbeet_auth(FfiSoulbeetAuth::None)).unwrap();

        let mut session = FfiPersistedPlaybackSession {
            active_play: Some(ffi_active_play("trk-2")),
            queue_track_ids: vec!["trk-1".into(), "trk-2".into()],
            shuffle_order: vec![1, 0],
            endless_indices: vec![0],
            pick_indices: vec![1],
            current_index: 1,
            position_ms: 42_500,
            is_playing: true,
            source_label: Some("Drive Mix".into()),
            updated_at: 1_700_000_000,
        };
        futures::executor::block_on(handle2.save_playback_session(session.clone())).unwrap();
        // The queued save completed after sign-out. Only the permission must be gone.
        session.active_play.as_mut().unwrap().generation = None;
        let loaded = futures::executor::block_on(handle2.load_playback_session())
            .unwrap()
            .expect("session should persist");
        assert_eq!(loaded, session);
    });

    join.join()
        .expect("non-Tokio thread must not panic with missing reactor");
}

#[tokio::test]
async fn library_queries_auto_browse_voice_search_and_outbox_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, false))
        .await
        .unwrap();
    seed_sample_library(&handle).await;

    // Library queries
    let track = handle
        .get_track("trk-1".into())
        .await
        .unwrap()
        .expect("trk-1 exists");
    assert_eq!(track.title, "Get Lucky");
    assert!(!track.starred);

    let by_ids = handle
        .get_tracks_by_ids(vec!["trk-1".into(), "trk-2".into()])
        .await
        .unwrap();
    assert_eq!(by_ids.len(), 2);

    let album_tracks = handle.list_tracks_by_album("alb-1".into()).await.unwrap();
    assert_eq!(album_tracks.len(), 2);

    let pl_tracks = handle.list_tracks_by_playlist("pl-1".into()).await.unwrap();
    assert_eq!(pl_tracks.len(), 2);

    let playlists = handle.list_playlists().await.unwrap();
    assert_eq!(playlists.len(), 1);
    assert_eq!(playlists[0].name, "Drive Mix");

    let triage = handle.list_discovery_triage(true).await.unwrap();
    assert_eq!(triage.len(), 1);
    assert_eq!(triage[0].title, "Instant Crush");

    let stats = handle.library_stats().await.unwrap();
    assert_eq!(stats.artist_count, 1);
    assert_eq!(stats.album_count, 1);
    assert_eq!(stats.track_count, 2);
    assert_eq!(stats.playlist_count, 1);
    assert_eq!(stats.pending_discovery_count, 1);

    // Android Auto browse & voice search
    let for_you = handle.auto_children("tab:for_you".into()).await.unwrap();
    assert!(for_you.iter().any(|n| n.id == "for_you:triage"));
    assert!(for_you.iter().any(|n| n.id == "playlist:pl-1"));

    let voice = handle
        .voice_search("Play Drive Mix".into())
        .await
        .unwrap()
        .expect("voice search should match Drive Mix");
    assert_eq!(voice.kind, FfiVoiceMatchKind::Playlist);
    assert_eq!(voice.target_id, "pl-1");
    assert_eq!(voice.track_ids, vec!["trk-1".to_string(), "trk-2".to_string()]);

    // Outbox mutations (Star, Unstar, Rate, Keep, Drop, Scrobble)
    let seq1 = handle
        .enqueue_mutation(FfiOutboxMutation::Star {
            song_id: "trk-1".into(),
            discovery_track_id: None,
        })
        .await
        .unwrap();
    assert!(seq1 > 0);
    assert!(handle.get_track("trk-1".into()).await.unwrap().unwrap().starred);

    handle
        .enqueue_mutation(FfiOutboxMutation::Unstar {
            song_id: "trk-1".into(),
            discovery_track_id: None,
        })
        .await
        .unwrap();
    assert!(!handle.get_track("trk-1".into()).await.unwrap().unwrap().starred);

    handle
        .enqueue_mutation(FfiOutboxMutation::Rate {
            song_id: "trk-1".into(),
            rating: 5,
            discovery_track_id: None,
        })
        .await
        .unwrap();
    assert_eq!(
        handle.get_track("trk-1".into()).await.unwrap().unwrap().user_rating,
        5
    );

    handle
        .enqueue_mutation_with_key(
            FfiOutboxMutation::Keep {
                song_id: "trk-2".into(),
                discovery_track_id: Some("disc-1".into()),
                target_folder_id: None,
            },
            "keep-trk-2-idempotent".into(),
        )
        .await
        .unwrap();
    // Duplicate idempotency key is a no-op
    handle
        .enqueue_mutation_with_key(
            FfiOutboxMutation::Keep {
                song_id: "trk-2".into(),
                discovery_track_id: Some("disc-1".into()),
                target_folder_id: None,
            },
            "keep-trk-2-idempotent".into(),
        )
        .await
        .unwrap();

    let summary = handle.outbox_summary().await.unwrap();
    // The second press took the first one back before anything was sent.
    assert_eq!(summary.pending_count, 2);
    assert_eq!(summary.dead_letter_count, 0);
    assert!(summary.oldest_pending_at.is_some());

    // Pinning & list_pinned_targets
    let missing = handle
        .pin(FfiPinTarget::Playlist { id: "pl-1".into() })
        .await
        .unwrap();
    assert_eq!(missing.len(), 2);
    let pins = handle.list_pinned_targets().await.unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].target, FfiPinTarget::Playlist { id: "pl-1".into() });

    // Error mapping checks
    handle.set_offline_only(true);
    let err = handle.sync_now(false).await.unwrap_err();
    assert!(matches!(err, FfiError::Offline { .. }));

    let err = handle
        .resolve_playback_source("trk-1".into(), FfiAudioQualityProfile::LosslessFlac)
        .await
        .unwrap_err();
    assert!(matches!(err, FfiError::Offline { .. }));

    handle.set_offline_only(false);
    let err = handle
        .resolve_playback_source("trk-1".into(), FfiAudioQualityProfile::LosslessFlac)
        .await
        .unwrap_err();
    assert!(matches!(err, FfiError::NotConfigured { .. }));

    // Drop inside #[tokio::test] runtime context must NEVER panic!
    drop(handle);
}

#[tokio::test]
async fn cover_art_local_path_sync_hit_miss_and_stale_pruning() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();

    // Miss on empty cache
    assert!(handle
        .cover_art_local_path_sync("ca-1".into())
        .unwrap()
        .is_none());

    // Create backing image + DB cache entry directly (simulating prior fetch)
    let art_dir = tmp.path().join("art");
    std::fs::create_dir_all(&art_dir).unwrap();
    let art_file = art_dir.join("ca-1.jpg");
    std::fs::write(&art_file, b"\xff\xd8\xff\xe0FAKEJPEG").unwrap();
    let now = now_unix();
    sqlx::query(
        "INSERT INTO cover_art_cache (cover_art_id, local_path, content_type, size_bytes, downloaded_at, last_accessed_at) VALUES (?, ?, 'image/jpeg', 12, ?, ?)",
    )
    .bind("ca-1")
    .bind(art_file.display().to_string())
    .bind(now)
    .bind(now)
    .execute(handle.core().pool())
    .await
    .unwrap();

    // Sync call from inside Tokio test context (uses bridge thread safely)
    let found = handle
        .cover_art_local_path_sync("ca-1".into())
        .unwrap()
        .expect("cover art should be found locally");
    assert_eq!(found, art_file.display().to_string());

    // Sync call from non-Tokio thread (fast path)
    let h_clone = handle.clone();
    let found_from_os_thread = std::thread::spawn(move || {
        h_clone.cover_art_local_path_sync("ca-1".into()).unwrap()
    })
    .join()
    .unwrap();
    assert_eq!(found_from_os_thread, Some(art_file.display().to_string()));

    // Remove backing file -> stale row pruned and None returned
    std::fs::remove_file(&art_file).unwrap();
    assert!(handle
        .cover_art_local_path_sync("ca-1".into())
        .unwrap()
        .is_none());
}

// ============================================================================
// Mock Server + Full Event Listener & Re-entrancy Deadlock Tests
// ============================================================================

#[derive(Clone, Default)]
struct MockServerState {
    received_curation: Arc<Mutex<Vec<String>>>,
}

async fn start_mock_server() -> (String, MockServerState) {
    let state = MockServerState::default();
    let app = Router::new()
        .route("/api/client/bootstrap", get(mock_bootstrap))
        .route("/api/discovery/triage", get(mock_triage))
        .route("/api/curation/star", post(mock_curation_star))
        .route("/api/ws/connect", get(mock_connect_ws))
        .route("/rest/getArtists", get(mock_get_artists))
        .route("/rest/getAlbumList2", get(mock_get_album_list2))
        .route("/rest/getAlbum", get(mock_get_album))
        .route("/rest/getPlaylists", get(mock_get_playlists))
        .route("/rest/getStarred2", get(mock_get_starred2))
        .route("/rest/getGenres", get(mock_get_genres))
        .route("/rest/download", get(mock_download))
        .route("/rest/getCoverArt", get(mock_cover_art))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), state)
}

async fn mock_bootstrap() -> Json<Value> {
    Json(json!({
        "user_id": "u-1",
        "username": "alice",
        "is_admin": false,
        "navidrome": null,
        "promote_threshold": 4,
        "auto_delete_enabled": false,
        "discovery_enabled": true
    }))
}

async fn mock_triage() -> Json<Value> {
    Json(json!([]))
}

async fn mock_curation_star(
    State(st): State<MockServerState>,
    Json(body): Json<Value>,
) -> StatusCode {
    if let Some(song_id) = body.pointer("/req/song_id").and_then(|v| v.as_str()) {
        st.received_curation.lock().unwrap().push(song_id.to_string());
    }
    StatusCode::OK
}

async fn mock_get_artists() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "artists": {
                "index": [{
                    "artist": [{
                        "id": "art-1",
                        "name": "Daft Punk",
                        "albumCount": 1
                    }]
                }]
            }
        }
    }))
}

async fn mock_get_album_list2() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "albumList2": {
                "album": [{
                    "id": "alb-1",
                    "name": "Discovery",
                    "artist": "Daft Punk",
                    "artistId": "art-1",
                    "songCount": 1,
                    "duration": 320,
                    "created": "2026-01-01T00:00:00Z"
                }]
            }
        }
    }))
}

async fn mock_get_album() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "album": {
                "id": "alb-1",
                "name": "Discovery",
                "artist": "Daft Punk",
                "artistId": "art-1",
                "songCount": 1,
                "duration": 320,
                "song": [{
                    "id": "trk-1",
                    "title": "One More Time",
                    "artist": "Daft Punk",
                    "artistId": "art-1",
                    "album": "Discovery",
                    "albumId": "alb-1",
                    "duration": 320,
                    "coverArt": "ca-alb-1"
                }]
            }
        }
    }))
}

async fn mock_get_playlists() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "playlists": { "playlist": [] }
        }
    }))
}

async fn mock_get_starred2() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "starred2": { "artist": [], "album": [], "song": [] }
        }
    }))
}

async fn mock_get_genres() -> Json<Value> {
    Json(json!({
        "subsonic-response": {
            "status": "ok",
            "genres": { "genre": [{ "value": "Electronic", "songCount": 1, "albumCount": 1 }] }
        }
    }))
}

async fn mock_download(Query(params): Query<HashMap<String, String>>) -> impl IntoResponse {
    if params.get("id").map(String::as_str) == Some("bad-subsonic") {
        return (
            StatusCode::OK,
            [("content-type", "application/json")],
            r#"{"subsonic-response":{"status":"failed","error":{"code":70,"message":"Song not found"}}}"#.as_bytes().to_vec(),
        );
    }
    (
        StatusCode::OK,
        [("content-type", "audio/flac")],
        b"fLaCFAKEAUDIOBYTES1234567890".to_vec(),
    )
}

async fn mock_cover_art() -> impl IntoResponse {
    (
        StatusCode::OK,
        [("content-type", "image/jpeg")],
        b"\xff\xd8\xff\xe0COVERARTBYTES".to_vec(),
    )
}

async fn mock_connect_ws(ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(|mut socket| async move {
        // A member control between two same-account events.
        let device_list = json!({
            "type": "device_list",
            "devices": [{
                "device_id": "android-pixel-1",
                "name": "Pixel 9 Pro",
                "platform": "android",
                "is_active": true,
                "last_seen_unix": 1_700_000_000i64,
                "snapshot": null
            }],
            "active_device_id": "android-pixel-1"
        });
        let _ = socket
            .send(AxumWsMsg::Text(device_list.to_string().into()))
            .await;

        let member = json!({
            "type": "member_command",
            "command": {
                "song_id": "repeat", "queue_index": 0, "playing": true,
                "action": { "type": "next" }
            }
        });
        let _ = socket.send(AxumWsMsg::Text(member.to_string().into())).await;

        let cmd = json!({
            "type": "command",
            "from_device_id": "desktop-1",
            "command": { "type": "play" }
        });
        let _ = socket.send(AxumWsMsg::Text(cmd.to_string().into())).await;

        // Keep open briefly to receive client messages, then exit cleanly
        while let Some(Ok(msg)) = socket.recv().await {
            if matches!(msg, AxumWsMsg::Close(_)) {
                break;
            }
        }
    })
}

#[tokio::test]
async fn member_remote_never_replays_a_queued_action_on_another_listener_or_socket() {
    use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

    struct Listener {
        seen: UnboundedSender<&'static str>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl CoreEventListener for Listener {
        fn on_connect_event(&self, event: FfiConnectEvent) {
            let label = match event {
                FfiConnectEvent::DeviceList { .. } => "list",
                FfiConnectEvent::MemberCommand { .. } => "member",
                FfiConnectEvent::Command { .. } => "owner",
                _ => return,
            };
            let _ = self.seen.send(label);
            if label == "list" {
                let _ = self.release.lock().unwrap().recv_timeout(Duration::from_secs(5));
            }
        }

        fn on_connect_state_changed(&self, _: FfiConnectState) {}
        fn on_sync_completed(&self, _: FfiSyncReport) {}
        fn on_outbox_drained(&self, _: FfiDrainReport) {}
        fn on_cache_changed(&self, _: FfiCacheStats) {}
    }

    enum WhileBlocked {
        ReplaceListener,
        Disconnect,
        KeepPlaying,
    }

    use WhileBlocked::*;
    for action in [ReplaceListener, Disconnect, KeepPlaying] {
        let (base, _) = start_mock_server().await;
        let tmp = TempDir::new().unwrap();
        let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(base), false))
            .await
            .unwrap();
        let (seen, mut received) = unbounded_channel();
        let install = || {
            let (release, wait) = std::sync::mpsc::channel();
            handle.set_event_listener(Box::new(Listener {
                seen: seen.clone(),
                release: Mutex::new(wait),
            }));
            release
        };
        let release = install();
        let mut wire = handle.core().connect_client().subscribe();
        handle.connect_ws(30).await.unwrap();
        let timeout = Duration::from_secs(3);
        tokio::time::timeout(timeout, async {
            assert_eq!(received.recv().await, Some("list"));
            // All three events arrived while dispatch was blocked in the first callback.
            for _ in 0..3 {
                wire.recv().await.unwrap();
            }
            match action {
                ReplaceListener => drop(install()),
                Disconnect => handle.disconnect_ws().await.unwrap(),
                KeepPlaying => {}
            }
            release.send(()).unwrap();
            if matches!(action, KeepPlaying) {
                assert_eq!(received.recv().await, Some("member"));
            }
            assert_eq!(received.recv().await, Some("owner"));
        })
        .await
        .unwrap();
        handle.shutdown().await.unwrap();
    }
}

struct ReentrantListener {
    handle: Arc<SoulbeetCoreHandle>,
    sync_count: Arc<AtomicUsize>,
    outbox_count: Arc<AtomicUsize>,
    cache_count: Arc<AtomicUsize>,
    connect_state_count: Arc<AtomicUsize>,
    connect_event_count: Arc<AtomicUsize>,
    saw_command_play: Arc<AtomicBool>,
    reentered_ok: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CoreEventListener for ReentrantListener {
    fn on_connect_state_changed(&self, _state: FfiConnectState) {
        // Re-enter handle synchronously from inside the callback!
        let _ = self.handle.is_offline_only();
        let _ = self.handle.auto_root_tabs();
        self.reentered_ok.store(true, Ordering::SeqCst);
        self.connect_state_count.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn on_connect_event(&self, event: FfiConnectEvent) {
        // Re-enter handle's blocking SQLite method from inside the callback!
        let _ = self.handle.cover_art_local_path_sync("ca-alb-1".into());
        if matches!(
            event,
            FfiConnectEvent::Command {
                command: FfiConnectCommand::Play,
                ..
            }
        ) {
            self.saw_command_play.store(true, Ordering::SeqCst);
        }
        self.connect_event_count.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn on_sync_completed(&self, _report: FfiSyncReport) {
        let _ = self.handle.cover_art_local_path_sync("ca-alb-1".into());
        self.sync_count.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn on_outbox_drained(&self, _report: FfiDrainReport) {
        let _ = self.handle.is_offline_only();
        self.outbox_count.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn on_cache_changed(&self, _stats: FfiCacheStats) {
        let _ = self.handle.is_offline_only();
        self.cache_count.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_waiters();
    }
}

#[tokio::test]
async fn event_listener_callbacks_fire_and_reentrancy_never_deadlocks() {
    let (base_url, mock_state) = start_mock_server().await;
    let tmp = TempDir::new().unwrap();
    let cfg = test_config(&tmp, Some(base_url.clone()), false);
    let handle = SoulbeetCoreHandle::open(cfg).await.unwrap();

    // Ensure Navidrome creds stay set even after bootstrap returns null navidrome by testing
    // set_navidrome_credentials + sync without bootstrap overriding, OR wait:
    // mock_bootstrap returns navidrome: null which overwrites navidrome in fetch_bootstrap!
    // Let's point soulbeet_base_url to base_url AND make sure navidrome stays configured:
    // Actually let's test set_navidrome_credentials after fetch_bootstrap or make a config
    // where soulbeet_base_url is set and we check both!
    let sync_count = Arc::new(AtomicUsize::new(0));
    let outbox_count = Arc::new(AtomicUsize::new(0));
    let cache_count = Arc::new(AtomicUsize::new(0));
    let connect_state_count = Arc::new(AtomicUsize::new(0));
    let connect_event_count = Arc::new(AtomicUsize::new(0));
    let saw_command_play = Arc::new(AtomicBool::new(false));
    let reentered_ok = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(Notify::new());

    handle.set_event_listener(Box::new(ReentrantListener {
        handle: handle.clone(),
        sync_count: sync_count.clone(),
        outbox_count: outbox_count.clone(),
        cache_count: cache_count.clone(),
        connect_state_count: connect_state_count.clone(),
        connect_event_count: connect_event_count.clone(),
        saw_command_play: saw_command_play.clone(),
        reentered_ok: reentered_ok.clone(),
        notify: notify.clone(),
    }));

    // 1. Download track + cover art -> fires on_cache_changed + verifies playback source switches to LocalFile
    let src_remote = handle
        .resolve_playback_source("trk-1".into(), FfiAudioQualityProfile::CellularOpus160)
        .await
        .unwrap();
    assert!(matches!(src_remote, FfiPlaybackSource::StreamUrl { .. }));

    let dl = handle
        .download_track(
            "trk-1".into(),
            FfiAudioQualityProfile::LosslessFlac,
            true,
            Some("manual".into()),
        )
        .await
        .unwrap();
    assert_eq!(dl.track_id, "trk-1");
    assert!(dl.pinned);

    let src_local = handle
        .resolve_playback_source("trk-1".into(), FfiAudioQualityProfile::LosslessFlac)
        .await
        .unwrap();
    assert!(matches!(src_local, FfiPlaybackSource::LocalFile { .. }));

    // Subsonic HTTP 200 JSON error mapped cleanly to FfiError::Subsonic
    let sub_err = handle
        .download_track(
            "bad-subsonic".into(),
            FfiAudioQualityProfile::LosslessFlac,
            false,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(sub_err, FfiError::Subsonic { code: 70, .. }));

    // Cover art fetch -> local path lookup works synchronously
    let art_path = handle
        .get_or_fetch_cover_art("ca-alb-1".into(), Some(300))
        .await
        .unwrap();
    assert_eq!(
        handle.cover_art_local_path_sync("ca-alb-1".into()).unwrap(),
        Some(art_path)
    );

    // 2. Outbox enqueue & drain -> fires on_outbox_drained
    handle
        .enqueue_mutation(FfiOutboxMutation::Star {
            song_id: "trk-1".into(),
            discovery_track_id: None,
        })
        .await
        .unwrap();
    let drain = handle.drain_outbox().await.unwrap();
    assert_eq!(drain.replayed, 1);
    assert_eq!(
        mock_state.received_curation.lock().unwrap().as_slice(),
        &["trk-1"]
    );

    // 3. Connect WS -> fires on_connect_state_changed & on_connect_event
    handle.connect_ws(5).await.unwrap();
    handle
        .connect_update_state(FfiPlaybackSnapshot {
            active_play: None,
            song_id: Some("trk-1".into()),
            title: Some("One More Time".into()),
            artist: Some("Daft Punk".into()),
            album: Some("Discovery".into()),
            cover_art_id: Some("ca-alb-1".into()),
            is_playing: true,
            position_ms: 12_000,
            duration_ms: 320_000,
            queue_song_ids: vec!["trk-1".into()],
            queue_endless: Vec::new(),
            queue_index: 0,
            queue_window_start: 0,
            volume: 0.9,
            is_pending_discovery: false,
            starred: None,
            rating: None,
            updated_at_unix: 1_700_000_010,
            updated_at_ms: 1_700_000_010_000,
            shuffle: false,
            repeat_mode: FfiConnectRepeatMode::Off,
            muted: false,
            queue_tracks: Vec::new(),
            queue_tracks_offset: 0,
            endless: false,
            receipt: None,
            moved_away: false,
        })
        .await
        .unwrap();
    handle.connect_claim_active().await.unwrap();

    // Wait for events to be dispatched
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        if cache_count.load(Ordering::SeqCst) >= 1
            && outbox_count.load(Ordering::SeqCst) >= 1
            && connect_state_count.load(Ordering::SeqCst) >= 1
            && saw_command_play.load(Ordering::SeqCst)
        {
            break;
        }
        let _ = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
    }

    assert!(cache_count.load(Ordering::SeqCst) >= 1, "on_cache_changed must fire");
    assert!(outbox_count.load(Ordering::SeqCst) >= 1, "on_outbox_drained must fire");
    assert!(
        connect_state_count.load(Ordering::SeqCst) >= 1,
        "on_connect_state_changed must fire"
    );
    assert!(
        connect_event_count.load(Ordering::SeqCst) >= 2,
        "on_connect_event must receive DeviceList + Command"
    );
    assert!(saw_command_play.load(Ordering::SeqCst));
    assert!(reentered_ok.load(Ordering::SeqCst));

    let st = handle.connect_state().await.unwrap();
    assert!(st.connected);
    assert_eq!(st.active_device_id.as_deref(), Some("android-pixel-1"));

    // 4. Sync test with navidrome-only handle (so mock_bootstrap's null navidrome doesn't wipe creds)
    let tmp_sync = TempDir::new().unwrap();
    let mut sync_cfg = test_config(&tmp_sync, Some(base_url), false);
    sync_cfg.soulbeet_base_url = None;
    let sync_handle = SoulbeetCoreHandle::open(sync_cfg).await.unwrap();
    let sync_notify = Arc::new(Notify::new());
    let sync_fired = Arc::new(AtomicUsize::new(0));
    sync_handle.set_event_listener(Box::new(ReentrantListener {
        handle: sync_handle.clone(),
        sync_count: sync_fired.clone(),
        outbox_count: Arc::new(AtomicUsize::new(0)),
        cache_count: Arc::new(AtomicUsize::new(0)),
        connect_state_count: Arc::new(AtomicUsize::new(0)),
        connect_event_count: Arc::new(AtomicUsize::new(0)),
        saw_command_play: Arc::new(AtomicBool::new(false)),
        reentered_ok: Arc::new(AtomicBool::new(false)),
        notify: sync_notify.clone(),
    }));
    let rep = sync_handle.sync_now(true).await.unwrap();
    assert_eq!(rep.artists_synced, 1);
    assert_eq!(rep.albums_synced, 1);
    assert_eq!(rep.tracks_synced, 1);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline && sync_fired.load(Ordering::SeqCst) == 0 {
        let _ = tokio::time::timeout(Duration::from_millis(50), sync_notify.notified()).await;
    }
    assert_eq!(sync_fired.load(Ordering::SeqCst), 1);

    // 5. Cache policy round-trip + clear listener + disconnect
    let custom_policy = FfiCachePolicy {
        max_bytes: 512 * 1024 * 1024,
        cover_art_max_bytes: 32 * 1024 * 1024,
        wifi_only_auto_cache: false,
        prefetch_queue_count: 5,
        auto_pin_starred: true,
        auto_pin_weekly_radar: false,
        auto_pin_active_seasonal: false,
        auto_pin_drive_mix: false,
    };
    handle.set_cache_policy(custom_policy.clone()).await.unwrap();
    assert_eq!(handle.cache_policy().await.unwrap(), custom_policy);

    handle.disconnect_ws().await.unwrap();
    assert!(!handle.connect_state().await.unwrap().connected);

    // Clear listener before dropping handle (breaks Arc cycle in test listener cleanly)
    handle.clear_event_listener();
    sync_handle.clear_event_listener();
}

#[tokio::test]
async fn get_tracks_by_ids_preserves_order_duplicates_and_exceeds_chunk_limit() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    let pool = handle.core().pool();
    let now = now_unix();

    // Seed 550 tracks (> 500 chunk size) in a single transaction for speed.
    let mut tx = pool.begin().await.unwrap();
    for i in 0..550usize {
        sqlx::query(
            r#"
            INSERT INTO tracks (
                id, title, artist_name, album_name, duration_secs,
                starred, user_rating, play_count, is_discovery, updated_at
            ) VALUES (?, ?, 'Artist', 'Album', 180, 0, 0, 0, 0, ?)
            "#,
        )
        .bind(format!("t-{i:04}"))
        .bind(format!("Track {i:04}"))
        .bind(now)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    // Request >500 unique IDs + duplicates + reversed order + missing IDs.
    let mut query_ids: Vec<String> = (0..550usize).rev().map(|i| format!("t-{i:04}")).collect();
    query_ids.insert(0, "t-0005".to_string());
    query_ids.insert(1, "missing-track".to_string());
    query_ids.push("t-0549".to_string());
    query_ids.push("t-0005".to_string());

    let tracks = handle.get_tracks_by_ids(query_ids.clone()).await.unwrap();
    let expected: Vec<String> = query_ids
        .into_iter()
        .filter(|id| id != "missing-track")
        .collect();
    let actual: Vec<String> = tracks.into_iter().map(|t| t.id).collect();
    assert_eq!(actual.len(), 553);
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn validation_rejects_invalid_rating_and_non_finite_volume_and_resets_dead_letters() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();

    // Rating > 5 must be rejected cleanly with FfiError::InvalidInput
    let err = handle
        .enqueue_mutation(FfiOutboxMutation::Rate {
            song_id: "trk-1".into(),
            rating: 6,
            discovery_track_id: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, FfiError::InvalidInput { .. }));

    // Non-finite volumes must be rejected with FfiError::InvalidInput
    for bad_vol in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = handle
            .connect_update_state(FfiPlaybackSnapshot {
                active_play: None,
                song_id: None,
                title: None,
                artist: None,
                album: None,
                cover_art_id: None,
                is_playing: false,
                position_ms: 0,
                duration_ms: 0,
                queue_song_ids: Vec::new(),
                queue_endless: Vec::new(),
                queue_index: 0,
                queue_window_start: 0,
                volume: bad_vol,
                is_pending_discovery: false,
                starred: None,
                rating: None,
                updated_at_unix: 0,
                updated_at_ms: 0,
                shuffle: false,
                repeat_mode: FfiConnectRepeatMode::Off,
                muted: false,
                queue_tracks: Vec::new(),
                queue_tracks_offset: 0,
                endless: false,
                receipt: None,
                moved_away: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, FfiError::InvalidInput { .. }));

        let err2 = handle
            .connect_send_command(
                "dev-2".into(),
                FfiConnectCommand::SetVolume { volume: bad_vol },
            )
            .await
            .unwrap_err();
        assert!(matches!(err2, FfiError::InvalidInput { .. }));
    }

    // Dead-letter retry must reset attempts = 0 and last_error = NULL
    sqlx::query(
        r#"
        INSERT INTO mutation_outbox (
            idempotency_key, kind, song_id, payload_json, created_at, attempts, last_error, next_retry_at, dead_letter
        ) VALUES ('dl-1', 'star', 'trk-1', '{"kind":"star","song_id":"trk-1","starred":true,"discovery_track_id":null}', 1000, 4, 'permanent 400', 999999, 1)
        "#,
    )
    .execute(handle.core().pool())
    .await
    .unwrap();

    assert_eq!(handle.retry_dead_letters().await.unwrap(), 1);
    let pending = handle.pending_outbox().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].attempts, 0);
    assert_eq!(pending[0].last_error, None);
    assert_eq!(pending[0].next_retry_at, 0);
    assert!(!pending[0].dead_letter);
}

#[tokio::test]
async fn connect_ws_http_401_maps_to_server_http_and_disconnect_clears_stale_state() {
    // 1. Auth-rejected WS handshake preserves HTTP 401 as FfiError::ServerHttp
    let auth_app = Router::new().route(
        "/api/ws/connect",
        get(|| async { (StatusCode::UNAUTHORIZED, "token expired") }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, auth_app).await;
    });

    let tmp_auth = TempDir::new().unwrap();
    let handle_auth = SoulbeetCoreHandle::open(test_config(
        &tmp_auth,
        Some(format!("http://{addr}")),
        false,
    ))
    .await
    .unwrap();
    let err = handle_auth.connect_ws(5).await.unwrap_err();
    assert!(
        matches!(err, FfiError::ServerHttp { status: 401, .. }),
        "expected ServerHttp 401, got {err:?}"
    );

    // 2. Disconnect clears stale devices, active_device_id, and snapshots
    let (base_url, _) = start_mock_server().await;
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(base_url), false))
        .await
        .unwrap();
    handle.connect_ws(5).await.unwrap();

    // Wait until DeviceList populates state
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let st = handle.connect_state().await.unwrap();
        if !st.devices.is_empty() {
            assert!(st.connected);
            assert_eq!(st.active_device_id.as_deref(), Some("android-pixel-1"));
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    handle.disconnect_ws().await.unwrap();
    let after = handle.connect_state().await.unwrap();
    assert!(!after.connected);
    assert!(after.devices.is_empty());
    assert!(after.active_device_id.is_none());
    assert!(after.snapshots.is_empty());
}

#[tokio::test]
async fn cover_art_containment_rejects_escape_and_cache_hit_does_not_re_emit() {
    let (base_url, _) = start_mock_server().await;
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(base_url), false))
        .await
        .unwrap();

    // Insert a DB row pointing OUTSIDE cover_art_dir -> must be rejected by canonical containment check.
    let outside_file = tmp.path().join("outside-secret.jpg");
    std::fs::write(&outside_file, b"SECRET").unwrap();
    std::fs::create_dir_all(tmp.path().join("art")).unwrap();
    let now = now_unix();
    sqlx::query(
        "INSERT INTO cover_art_cache (cover_art_id, local_path, content_type, size_bytes, downloaded_at, last_accessed_at) VALUES ('escape-art', ?, 'image/jpeg', 6, ?, ?)",
    )
    .bind(outside_file.display().to_string())
    .bind(now)
    .bind(now)
    .execute(handle.core().pool())
    .await
    .unwrap();

    assert!(handle
        .cover_art_local_path_sync("escape-art".into())
        .unwrap()
        .is_none());

    // Fetch a real cover art twice: only the first fetch should fire `on_cache_changed`.
    let cache_events = Arc::new(AtomicUsize::new(0));
    let notify = Arc::new(Notify::new());
    handle.set_event_listener(Box::new(ReentrantListener {
        handle: handle.clone(),
        sync_count: Arc::new(AtomicUsize::new(0)),
        outbox_count: Arc::new(AtomicUsize::new(0)),
        cache_count: cache_events.clone(),
        connect_state_count: Arc::new(AtomicUsize::new(0)),
        connect_event_count: Arc::new(AtomicUsize::new(0)),
        saw_command_play: Arc::new(AtomicBool::new(false)),
        reentered_ok: Arc::new(AtomicBool::new(false)),
        notify: notify.clone(),
    }));

    let p1 = handle
        .get_or_fetch_cover_art("ca-hit-test".into(), Some(300))
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while cache_events.load(Ordering::SeqCst) == 0 && tokio::time::Instant::now() < deadline {
        let _ = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
    }
    assert_eq!(cache_events.load(Ordering::SeqCst), 1);

    let p2 = handle
        .get_or_fetch_cover_art("ca-hit-test".into(), Some(300))
        .await
        .unwrap();
    assert_eq!(p1, p2);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        cache_events.load(Ordering::SeqCst),
        1,
        "cache hit must not fire on_cache_changed again"
    );

    handle.shutdown().await.unwrap();
}

struct ReentrantDropListener {
    handle: Arc<SoulbeetCoreHandle>,
    dropped_cleanly: Arc<AtomicBool>,
}

impl CoreEventListener for ReentrantDropListener {
    fn on_connect_state_changed(&self, _state: FfiConnectState) {}
    fn on_connect_event(&self, _event: FfiConnectEvent) {}
    fn on_sync_completed(&self, _report: FfiSyncReport) {}
    fn on_outbox_drained(&self, _report: FfiDrainReport) {}
    fn on_cache_changed(&self, _stats: FfiCacheStats) {}
}

impl Drop for ReentrantDropListener {
    fn drop(&mut self) {
        // Re-acquiring the listener lock inside Drop proves the old listener is dropped
        // OUTSIDE the RwLock write guard (otherwise this would self-deadlock!).
        let _ = self.handle.is_offline_only();
        self.handle.clear_event_listener();
        self.dropped_cleanly.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn a_new_language_tells_the_listener_of_the_imports_again() {
    struct Told(tokio::sync::mpsc::UnboundedSender<FfiLibraryImports>);
    impl LibraryImportsListener for Told {
        fn on_library_imports_changed(&self, imports: FfiLibraryImports) {
            let _ = self.0.send(imports);
        }
    }
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    let mut within =
        async |secs| tokio::time::timeout(std::time::Duration::from_secs(secs), told.recv()).await;
    handle.set_library_imports_listener(Some(Box::new(Told(tell))));
    within(10).await.expect("told what there is").unwrap();
    handle.set_active_locale("de".into());
    // After 5 s it tells by itself that the list is late.
    within(2).await.expect("told again").unwrap();
}

#[tokio::test]
async fn replacing_listener_drops_previous_outside_lock_without_deadlock() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    let dropped = Arc::new(AtomicBool::new(false));
    handle.set_event_listener(Box::new(ReentrantDropListener {
        handle: handle.clone(),
        dropped_cleanly: dropped.clone(),
    }));

    // Clearing triggers Drop of ReentrantDropListener, which calls clear_event_listener() again.
    handle.clear_event_listener();
    assert!(dropped.load(Ordering::SeqCst));

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn ffi_delete_playlist_local_deletes_emits_cache_event_and_validates_id() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    let pool = handle.core().pool();
    let now = now_unix();

    sqlx::query(
        r#"
        INSERT INTO playlists (
            id, name, comment, owner, song_count, duration_secs,
            cover_art_id, is_smart, kind, slug, changed_at, updated_at
        ) VALUES ('pl-ffi-1', 'Pinned List', NULL, 'alice', 0, 0, NULL, 0, 'user', NULL, NULL, ?)
        "#,
    )
    .bind(now)
    .execute(pool)
    .await
    .unwrap();
    handle
        .pin(FfiPinTarget::Playlist {
            id: "pl-ffi-1".into(),
        })
        .await
        .unwrap();

    let cache_events = Arc::new(AtomicUsize::new(0));
    let notify = Arc::new(Notify::new());
    handle.set_event_listener(Box::new(ReentrantListener {
        handle: handle.clone(),
        sync_count: Arc::new(AtomicUsize::new(0)),
        outbox_count: Arc::new(AtomicUsize::new(0)),
        cache_count: cache_events.clone(),
        connect_state_count: Arc::new(AtomicUsize::new(0)),
        connect_event_count: Arc::new(AtomicUsize::new(0)),
        saw_command_play: Arc::new(AtomicBool::new(false)),
        reentered_ok: Arc::new(AtomicBool::new(false)),
        notify: notify.clone(),
    }));

    assert!(handle.delete_playlist_local("pl-ffi-1".into()).await.unwrap());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while cache_events.load(Ordering::SeqCst) == 0 && tokio::time::Instant::now() < deadline {
        let _ = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
    }
    assert!(
        cache_events.load(Ordering::SeqCst) >= 1,
        "removing a pinned playlist must emit on_cache_changed"
    );

    assert!(!handle.delete_playlist_local("pl-ffi-1".into()).await.unwrap());
    let mix_err = handle
        .delete_playlist_local("mix:friday_night".into())
        .await
        .unwrap_err();
    assert!(matches!(mix_err, FfiError::InvalidInput { .. }));

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn ffi_list_tracks_supports_sorting_fts5_filtering_flags_and_pagination() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    let pool = handle.core().pool();

    let tracks = vec![
        LocalTrack {
            id: "t1".into(),
            title: "Aerodynamic".into(),
            artist_id: Some("a1".into()),
            artist_name: "Daft Punk".into(),
            album_id: Some("al1".into()),
            album_name: "Discovery".into(),
            track_number: Some(2),
            disc_number: Some(1),
            duration_secs: 212,
            year: Some(2001),
            genre: Some("Electronic".into()),
            bit_rate: Some(900),
            suffix: Some("flac".into()),
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: true,
            starred_at: None,
            user_rating: 5,
            play_count: 42,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: 1000,
        },
        LocalTrack {
            id: "t2".into(),
            title: "Café del Mar".into(),
            artist_id: Some("a2".into()),
            artist_name: "Energy 52".into(),
            album_id: Some("al2".into()),
            album_name: "Ibiza Classics".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 450,
            year: Some(1993),
            genre: Some("Trance".into()),
            bit_rate: Some(320),
            suffix: Some("mp3".into()),
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: false,
            starred_at: None,
            user_rating: 4,
            play_count: 15,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: 3000,
        },
        LocalTrack {
            id: "t3".into(),
            title: "Zebra".into(),
            artist_id: Some("a3".into()),
            artist_name: "Beach House".into(),
            album_id: Some("al3".into()),
            album_name: "Teen Dream".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 289,
            year: Some(2010),
            genre: Some("Dream Pop".into()),
            bit_rate: Some(850),
            suffix: Some("flac".into()),
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: true,
            starred_at: None,
            user_rating: 3,
            play_count: 8,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: 2000,
        },
    ];
    for t in &tracks {
        upsert_track(pool, t, false).await.unwrap();
    }

    let cached_t2 = tmp.path().join("t2.mp3");
    tokio::fs::write(&cached_t2, vec![0u8; 1000]).await.unwrap();
    sqlx::query(
        "INSERT INTO offline_downloads (track_id, local_path, format, bit_rate, size_bytes, pinned, pin_source, downloaded_at, last_accessed_at) VALUES ('t2', ?, 'mp3', 320, 1000, 1, 'test', 100, 100)",
    )
    .bind(cached_t2.to_string_lossy().as_ref())
    .execute(pool)
    .await
    .unwrap();

    // Pagination + Title ASC
    let page1 = handle
        .list_tracks(None, FfiTrackSort::Title, true, false, false, 2, 0)
        .await
        .unwrap();
    assert_eq!(page1.total_count, 3);
    assert_eq!(
        page1.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec!["t1", "t2"]
    );

    let page2 = handle
        .list_tracks(None, FfiTrackSort::Title, true, false, false, 2, 2)
        .await
        .unwrap();
    assert_eq!(page2.total_count, 3);
    assert_eq!(
        page2.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec!["t3"]
    );

    // Diacritic-folded FTS5 search
    let cafe = handle
        .list_tracks(
            Some("cafe".into()),
            FfiTrackSort::Title,
            true,
            false,
            false,
            50,
            0,
        )
        .await
        .unwrap();
    assert_eq!(cafe.total_count, 1);
    assert_eq!(cafe.tracks[0].id, "t2");

    // Punctuation-only query must return empty page (not unfiltered tracks)
    let punct = handle
        .list_tracks(
            Some("!!! ???".into()),
            FfiTrackSort::Title,
            true,
            false,
            false,
            50,
            0,
        )
        .await
        .unwrap();
    assert_eq!(punct.total_count, 0);
    assert!(punct.tracks.is_empty());

    // Offline-only filter
    let offline = handle
        .list_tracks(None, FfiTrackSort::Title, true, true, false, 50, 0)
        .await
        .unwrap();
    assert_eq!(offline.total_count, 1);
    assert_eq!(offline.tracks[0].id, "t2");

    // Starred-only + PlayCount DESC
    let starred = handle
        .list_tracks(None, FfiTrackSort::PlayCount, false, false, true, 50, 0)
        .await
        .unwrap();
    assert_eq!(starred.total_count, 2);
    assert_eq!(
        starred
            .tracks
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        vec!["t1", "t3"]
    );

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn library_preferences_bind_word_timing_to_the_listener_who_read_it() {
    let posted = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let sent = posted.clone();
    let wait = release.clone();
    let app = Router::new().route(
        "/api/settings",
        get(|| async {
            Json(json!({"user_id":"u1", "accept_shares":true, "lrclib_word_timing":true}))
        })
        .post(move |Json(body): Json<Value>| async move {
            assert_eq!(
                body,
                json!({"update": {
                    "expected_user_id": "u1", "lrclib_word_timing": false,
                }})
            );
            sent.notify_one();
            wait.notified().await;
            Json(json!({"user_id":"u1", "lrclib_word_timing":false}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let tmp = TempDir::new().unwrap();
    let cfg = test_config(&tmp, Some(format!("http://{addr}")), false);
    let auth = cfg.soulbeet_auth.clone();
    let handle = SoulbeetCoreHandle::open(cfg).await.unwrap();
    let preferences = handle.get_library_preferences().await.unwrap();
    assert!(preferences.accept_shares);
    assert_eq!(preferences.lrclib_word_timing, Some(true));

    release.notify_one();
    assert!(!handle.set_lrclib_word_timing(false).await.unwrap());
    posted.notified().await;
    let (result, ()) = tokio::join!(handle.set_lrclib_word_timing(false), async {
        tokio::time::timeout(Duration::from_secs(5), posted.notified())
            .await
            .unwrap();
        handle
            .set_soulbeet_auth(FfiSoulbeetAuth::None)
            .await
            .unwrap();
        handle.set_soulbeet_auth(auth).await.unwrap();
        release.notify_one();
    });
    assert!(result.is_err());
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn ffi_sharing_roundtrip_and_error_mapping() {
    #[derive(Clone, Default)]
    struct FfiShareState {
        accept_shares: Arc<AtomicBool>,
        refuse_409: Arc<AtomicBool>,
    }

    let state = FfiShareState {
        accept_shares: Arc::new(AtomicBool::new(true)),
        refuse_409: Arc::new(AtomicBool::new(false)),
    };

    let app = Router::new()
        .route(
            "/api/shares/recipients",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                if params.get("song_id").map(String::as_str) == Some("trk-1") {
                    Json(json!([
                        { "user_id": "u-bob", "username": "bob", "owned_track_count": 1, "total_track_count": 1 }
                    ]))
                } else {
                    Json(json!([
                        { "user_id": "u-bob", "username": "bob" }
                    ]))
                }
            }),
        )
        .route(
            "/api/shares",
            post(
                |State(st): State<FfiShareState>, Json(body): Json<Value>| async move {
                    if st.refuse_409.load(Ordering::SeqCst) {
                        return (
                            StatusCode::CONFLICT,
                            Json(json!({ "message": "shares disabled" })),
                        );
                    }
                    assert!(body.get("input").is_some());
                    (
                        StatusCode::OK,
                        Json(json!({
                            "batch_id": "ffi-batch-1",
                            "dry_run": false,
                            "shared_count": 1,
                            "already_in_library_count": 0,
                            "failed_count": 0,
                            "scan_status": "completed",
                            "entries": [{
                                "song_id": "trk-1",
                                "title": "Get Lucky",
                                "artist": "Daft Punk",
                                "album": "Random Access Memories",
                                "recipient_user_id": "u-bob",
                                "recipient_username": "bob",
                                "status": "shared",
                                "link_mode": "hardlink",
                                "target_path": null,
                                "target_song_id": "trk-1-bob",
                                "error": null,
                                "warnings": []
                            }]
                        })),
                    )
                },
            ),
        )
        .route(
            "/api/shares/check",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                assert_eq!(params.get("song_id").map(String::as_str), Some("trk-legacy"));
                Json(json!({
                    "recipients": [{
                        "user_id": "u-bob",
                        "username": "bob"
                    }],
                    "shareable_track_count": 0,
                    "unshareable_track_count": 1,
                    "blocked_reason": "legacy_folder",
                    "blocked_message": "Legacy folder must be migrated first."
                }))
            }),
        )
        .route(
            "/api/shares/history",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                assert_eq!(params.get("direction").map(String::as_str), Some("outgoing"));
                assert_eq!(params.get("limit").map(String::as_str), Some("20"));
                assert!(!params.contains_key("offset"));
                Json(json!({
                    "entries": [{
                        "id": "sh-ffi-1",
                        "batch_id": "ffi-batch-1",
                        "sender_user_id": "u-alice",
                        "sender_username": "alice",
                        "recipient_user_id": "u-bob",
                        "recipient_username": "bob",
                        "source_song_id": "trk-1",
                        "target_song_id": "trk-1-bob",
                        "source_path": "/music/alice/get_lucky.flac",
                        "target_path": "",
                        "artist": "Daft Punk",
                        "album": "Random Access Memories",
                        "title": "Get Lucky",
                        "link_mode": "hardlink",
                        "origin": "ui",
                        "created_at": "2026-11-28T21:00:00Z"
                    }],
                    "next_cursor": null
                }))
            }),
        )
        .route(
            "/api/settings",
            get(|State(st): State<FfiShareState>| async move {
                Json(json!({
                    "user_id": "u-alice",
                    "accept_shares": st.accept_shares.load(Ordering::SeqCst)
                }))
            })
            .post(
                |State(st): State<FfiShareState>, Json(body): Json<Value>| async move {
                    let val = body["update"]["accept_shares"].as_bool().unwrap();
                    st.accept_shares.store(val, Ordering::SeqCst);
                    Json(json!({
                        "user_id": "u-alice",
                        "accept_shares": val
                    }))
                },
            ),
        )
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(format!("http://{addr}")), false))
        .await
        .unwrap();

    let recipients = handle
        .list_share_recipients(Some("trk-1".into()), None)
        .await
        .unwrap();
    assert_eq!(recipients.len(), 1);
    assert_eq!(recipients[0].username, "bob");
    assert_eq!(recipients[0].owned_track_count, Some(1));
    assert_eq!(recipients[0].total_track_count, Some(1));

    let check = handle
        .check_share_target(Some("trk-legacy".into()), None)
        .await
        .unwrap();
    assert_eq!(check.shareable_track_count, 0);
    assert_eq!(check.unshareable_track_count, 1);
    assert_eq!(check.blocked_reason.as_deref(), Some("legacy_folder"));
    assert_eq!(
        check.blocked_message.as_deref(),
        Some("Legacy folder must be migrated first.")
    );
    assert_eq!(check.recipients.len(), 1);

    let shared = handle
        .share_tracks(FfiShareTracksRequest {
            song_ids: vec!["trk-1".into()],
            album_id: None,
            recipient_user_ids: vec!["u-bob".into()],
            dry_run: false,
        })
        .await
        .unwrap();
    assert_eq!(shared.batch_id, "ffi-batch-1");
    assert_eq!(shared.shared_count, 1);
    assert_eq!(shared.scan_status.as_deref(), Some("completed"));
    assert_eq!(shared.entries.len(), 1);
    assert_eq!(shared.entries[0].recipient_username, "bob");

    let history = handle
        .get_share_history(FfiShareDirection::Outgoing, Some(20), None)
        .await
        .unwrap();
    assert_eq!(history.entries.len(), 1);
    assert_eq!(history.entries[0].id, "sh-ffi-1");
    assert_eq!(history.next_cursor, None);

    assert!(handle.get_accept_shares().await.unwrap());
    assert!(!handle.set_accept_shares(false).await.unwrap());
    assert!(!handle.get_accept_shares().await.unwrap());

    state.refuse_409.store(true, Ordering::SeqCst);
    let err = handle
        .share_tracks(FfiShareTracksRequest {
            song_ids: vec!["trk-1".into()],
            album_id: None,
            recipient_user_ids: vec!["u-bob".into()],
            dry_run: false,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, FfiError::ServerHttp { status: 409, .. }));

    handle.set_offline_only(true);
    assert!(matches!(
        handle
            .list_share_recipients(None, None)
            .await
            .unwrap_err(),
        FfiError::Offline { .. }
    ));

    handle.shutdown().await.unwrap();
}

fn ffi_active_play(song_id: &str) -> client_core::ffi::FfiActiveDiscoveryPlay {
    client_core::ffi::FfiActiveDiscoveryPlay {
        play_id: "play-2".into(),
        song_id: song_id.into(),
        discovery_track_id: Some("mix-1".into()),
        started_at_ms: 1_700_000_000_000,
        expected_server: "https://music.example".into(),
        expected_user_id: "listener".into(),
        generation: Some(3),
        is_preview: Some(true),
        listened_ms: 9_000,
        submitted: false,
    }
}

#[test]
fn member_remote_commands_reach_only_the_reported_playback() {
    use client_core::ffi::{member_command_matches, FfiMemberAction, FfiMemberCommand};
    use client_core::models::ConnectServerEventDto;
    use shared::member_remote::MemberAction;

    let event: ConnectServerEventDto = serde_json::from_value(json!({
        "type": "member_command",
        "command": {
            "song_id": "repeat",
            "queue_index": 1234,
            "playing": true,
            "action": { "type": "seek", "position_ms": 31_000 }
        }
    }))
    .unwrap();
    let FfiConnectEvent::MemberCommand { command } = event.into() else {
        panic!("Member commands must never become ordinary Connect commands");
    };
    assert_eq!(
        command,
        FfiMemberCommand {
            song_id: "repeat".into(),
            queue_index: 1234,
            playing: true,
            action: FfiMemberAction::Seek { position_ms: 31_000 },
        }
    );
    let matches = |song, index, playing, duration| {
        member_command_matches(command.clone(), song, index, playing, duration, false)
    };
    assert!(matches(Some("repeat".into()), 1234, true, 60_000));
    assert!(!matches(None, 1234, true, 60_000));
    assert!(!matches(Some("repeat".into()), 1235, true, 60_000));
    assert!(!matches(Some("repeat".into()), 1234, false, 60_000));
    assert!(!matches(Some("repeat".into()), 1234, true, 0));

    for action in [
        MemberAction::Play,
        MemberAction::Pause,
        MemberAction::Next,
        MemberAction::Previous,
        MemberAction::Seek { position_ms: 31_000 },
        MemberAction::Volume { volume: 0.4 },
    ] {
        let native = FfiMemberAction::from(action);
        assert_eq!(MemberAction::from(native), action);
    }
}

#[tokio::test]
async fn member_remote_never_queues_offline_controls() {
    use client_core::ffi::FfiMemberAction;

    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    for volume in [f32::NAN, f32::INFINITY, -0.5, 1.1] {
        let err = handle
            .control_member("grant".into(), "session".into(), FfiMemberAction::Volume { volume })
            .await
            .unwrap_err();
        assert!(matches!(err, FfiError::InvalidInput { .. }));
    }

    let errors = [
        handle.member_access().await.unwrap_err(),
        handle.member_players().await.unwrap_err(),
        handle
            .grant_member("v1".into(), "tv".into(), "sam".into())
            .await
            .unwrap_err(),
        handle.revoke_member("v1".into(), "grant".into()).await.unwrap_err(),
        handle
            .control_member("grant".into(), "session".into(), FfiMemberAction::Next)
            .await
            .unwrap_err(),
    ];
    assert!(errors.iter().all(|err| matches!(err, FfiError::Offline { .. })));
    let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mutation_outbox")
        .fetch_one(handle.core().pool())
        .await
        .unwrap();
    assert_eq!(pending, 0);
    handle.shutdown().await.unwrap();
}

#[test]
fn ffi_connect_endless_snapshot_and_command_roundtrip() {
    use client_core::models::{ConnectCommandDto, PlaybackSnapshotDto};

    let ffi_snap = FfiPlaybackSnapshot {
        active_play: Some(ffi_active_play("song-e1")),
        song_id: Some("song-e1".into()),
        title: Some("Track".into()),
        artist: Some("Artist".into()),
        album: Some("Album".into()),
        cover_art_id: Some("cov-e1".into()),
        is_playing: true,
        position_ms: 42_000,
        duration_ms: 210_000,
        queue_song_ids: vec!["song-e1".into(), "song-e1".into()],
        queue_endless: vec![false, true],
        queue_index: 0,
        queue_window_start: 0,
        volume: 0.8,
        is_pending_discovery: false,
        starred: Some(true),
        rating: Some(4),
        updated_at_unix: 1_700_000_000,
        updated_at_ms: 1_700_000_000_000,
        shuffle: false,
        repeat_mode: FfiConnectRepeatMode::Off,
        muted: false,
        queue_tracks: Vec::new(),
        queue_tracks_offset: 0,
        endless: true,
        receipt: Some(FfiMoveReceipt { move_id: "m1".into(), settled: true }),
        moved_away: true,
    };

    let dto_snap: PlaybackSnapshotDto = ffi_snap.clone().try_into().unwrap();
    assert!(dto_snap.endless);
    assert_eq!(dto_snap.queue_endless, [false, true]);
    let back_snap: FfiPlaybackSnapshot = dto_snap.into();
    assert_eq!(back_snap, ffi_snap);

    for move_id in [None, Some("m1".to_string())] {
        let ffi_cmd = FfiConnectCommand::TransferPlayback {
            from_device_id: "browser".into(),
            snapshot: ffi_snap.clone(),
            move_id: move_id.clone(),
        };
        let dto_cmd: ConnectCommandDto = ffi_cmd.clone().try_into().unwrap();
        assert!(matches!(&dto_cmd, ConnectCommandDto::TransferPlayback { move_id: id, .. } if *id == move_id));
        assert_eq!(FfiConnectCommand::from(dto_cmd), ffi_cmd);
    }

    for song_id in [None, Some("song-e1".to_string())] {
        let ffi_cmd = FfiConnectCommand::RemoveFromQueue { index: 3, song_id: song_id.clone() };
        let dto_cmd: ConnectCommandDto = ffi_cmd.clone().try_into().unwrap();
        assert_eq!(dto_cmd, ConnectCommandDto::RemoveFromQueue { index: 3, song_id });
        assert_eq!(FfiConnectCommand::from(dto_cmd), ffi_cmd);
    }

    for copies in [None, Some(2)] {
        let song_ids = vec!["song-e1".to_string()];
        let ffi_cmd = FfiConnectCommand::EnqueueNext { song_ids: song_ids.clone(), taken_out: copies };
        let dto_cmd: ConnectCommandDto = ffi_cmd.clone().try_into().unwrap();
        let taken_out = copies.map(|copies| copies as usize);
        assert_eq!(dto_cmd, ConnectCommandDto::EnqueueNext { song_ids, taken_out });
        assert_eq!(FfiConnectCommand::from(dto_cmd), ffi_cmd);
    }

    let ffi_cmd = FfiConnectCommand::SetEndless { enabled: true };
    let dto_cmd: ConnectCommandDto = ffi_cmd.clone().try_into().unwrap();
    assert_eq!(dto_cmd, ConnectCommandDto::SetEndless { enabled: true });
    let back_cmd: FfiConnectCommand = dto_cmd.into();
    assert_eq!(back_cmd, ffi_cmd);
}

#[test]
fn a_named_song_is_found_in_the_queue_of_this_device_or_nothing_is_removed() {
    let queue = || ["a", "b", "c", "b"].map(String::from).to_vec();
    let row = |index, song: Option<&str>| connect_row_to_remove(queue(), index, song.map(String::from));
    assert_eq!(row(1, Some("b")), Some(1));
    assert_eq!(row(2, Some("a")), Some(0), "the song moved");
    assert_eq!(row(2, Some("gone")), None);
    assert_eq!(row(2, None), Some(2), "an older controller names no song");
    assert_eq!(row(9, None), None);
}

#[tokio::test]
async fn ffi_endless_methods_and_settings_roundtrip() {
    use client_core::ffi::{FfiEndlessFeel, FfiEndlessRequest, FfiEndlessSettings};

    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    assert!(!handle.is_sonic_available().await.unwrap());

    let defaults = FfiEndlessSettings::from(client_core::EndlessSettings::default());
    let initial = handle
        .sync_endless_settings(defaults.clone(), None, false, None)
        .await
        .unwrap();
    assert_eq!(initial.settings, defaults);
    assert_eq!(initial.sync, client_core::EndlessSync::Current);

    let updated = handle
        .sync_endless_settings(
            defaults.clone(),
            Some(FfiEndlessSettings {
                enabled: false,
                feel: FfiEndlessFeel::Adventurous,
                batch_size: 7,
                trigger_remaining: 3,
                include_discovery: true,
            }),
            false,
            None,
        )
        .await
        .unwrap();
    assert_eq!(updated.settings.feel, FfiEndlessFeel::Adventurous);
    assert_eq!(updated.settings.batch_size, 7);
    let restored = handle.sync_endless_settings(defaults, None, false, None).await.unwrap();
    assert_eq!(restored, updated);

    let empty_resp = handle
        .endless_next(FfiEndlessRequest {
            recent_played_ids: vec![],
            recent_skipped_ids: vec![],
            exclude_song_ids: vec![],
            feel: Some(FfiEndlessFeel::Tight),
            count: Some(5),
            include_discovery: Some(false),
        })
        .await
        .unwrap();
    assert!(empty_resp.tracks.is_empty());
    assert_eq!(empty_resp.feel, FfiEndlessFeel::Tight);
    assert!(!empty_resp.used_sonic);

    let empty_radio = handle
        .start_radio(None, Some("Unknown Artist".into()), 10)
        .await
        .unwrap();
    assert!(empty_radio.is_empty());

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn ffi_drive_mix_pin_offline_priority_weather_coords_and_stale_sync() {
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    seed_sample_library(&handle).await;

    // Default cache policy has auto_pin_drive_mix = true
    let policy = handle.cache_policy().await.unwrap();
    assert!(policy.auto_pin_drive_mix);

    // FfiPlaylist exposes offline_priority
    let playlists = handle.list_playlists().await.unwrap();
    assert!(playlists.iter().find(|p| p.id == "pl-1").unwrap().offline_priority);

    // FfiPinTarget::DriveMix roundtrips cleanly
    let missing = handle.pin(FfiPinTarget::DriveMix).await.unwrap();
    assert_eq!(missing.len(), 2);
    let pins = handle.list_pinned_targets().await.unwrap();
    assert!(pins.iter().any(|p| p.target == FfiPinTarget::DriveMix));
    handle.unpin(FfiPinTarget::DriveMix).await.unwrap();

    // Sync weather coordinate setter & offline-only stale sync return Ok(false) cleanly
    handle.set_weather_coordinates(Some(45.764), Some(4.8357));
    handle.set_weather_coordinates(None, None);
    assert!(!handle.sync_contextual_mixes_if_stale(true).await.unwrap());

    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn ffi_transfer_listener_forwards_acquire_and_play_auto_download_and_sync_song_by_id() {
    use shared::download::{
        AcquireAndPlayEvent, AcquireAndPlayStage, AutoDownloadEvent, DownloadEvent,
        DownloadableGroup, DownloadableItem, FileFacts, ManualReason,
    };

    struct RecordingTransferListener {
        acquire_events: Mutex<Vec<FfiAcquireAndPlayEvent>>,
        auto_events: Mutex<Vec<FfiAutoDownloadEvent>>,
        notify: Notify,
    }

    impl TransferEventListener for RecordingTransferListener {
        fn on_transfers_changed(&self, _snapshot: FfiTransferSnapshot) {}
        fn on_transfer_imported(&self, _item: String, _title: String, _batch_id: Option<String>) {}
        fn on_revisions_sync(&self, _server_epoch: String, _revisions: FfiDomainRevisions) {}
        fn on_domain_changed(
            &self,
            _domain: String,
            _rev: u64,
            _curation_patch: Option<FfiCurationPatch>,
            _resource_id: Option<String>,
        ) {
        }
        fn on_acquire_and_play(&self, event: FfiAcquireAndPlayEvent) {
            self.acquire_events.lock().unwrap().push(event);
            self.notify.notify_waiters();
        }
        fn on_auto_download(&self, event: FfiAutoDownloadEvent) {
            self.auto_events.lock().unwrap().push(event);
            self.notify.notify_waiters();
        }
        fn on_notification_received(&self, _notification: FfiUserNotification, _rev: u64) {}
        fn on_events_lagged(&self, _skipped: u64) {}
    }

    struct ForwardTransferListener(Arc<RecordingTransferListener>);
    impl TransferEventListener for ForwardTransferListener {
        fn on_transfers_changed(&self, snapshot: FfiTransferSnapshot) {
            self.0.on_transfers_changed(snapshot);
        }
        fn on_transfer_imported(&self, item: String, title: String, batch_id: Option<String>) {
            self.0.on_transfer_imported(item, title, batch_id);
        }
        fn on_revisions_sync(&self, server_epoch: String, revisions: FfiDomainRevisions) {
            self.0.on_revisions_sync(server_epoch, revisions);
        }
        fn on_domain_changed(
            &self,
            domain: String,
            rev: u64,
            curation_patch: Option<FfiCurationPatch>,
            resource_id: Option<String>,
        ) {
            self.0
                .on_domain_changed(domain, rev, curation_patch, resource_id);
        }
        fn on_acquire_and_play(&self, event: FfiAcquireAndPlayEvent) {
            self.0.on_acquire_and_play(event);
        }
        fn on_auto_download(&self, event: FfiAutoDownloadEvent) {
            self.0.on_auto_download(event);
        }
        fn on_notification_received(&self, notification: FfiUserNotification, rev: u64) {
            self.0.on_notification_received(notification, rev);
        }
        fn on_events_lagged(&self, skipped: u64) {
            self.0.on_events_lagged(skipped);
        }
    }

    async fn ws_handler(ws: WebSocketUpgrade) -> impl IntoResponse {
        ws.on_upgrade(|mut socket| async move {
            let sample_item = DownloadableItem {
                id: "peer-1::/music/daft_punk/03_digital_love.flac".into(),
                backend: "slskd".into(),
                source: "peer-1".into(),
                title: "Digital Love".into(),
                artist: "Daft Punk".into(),
                album: "Discovery".into(),
                size: Some(32_000_000),
                duration: Some(298),
                quality: "FLAC".into(),
                quality_score: 1.0,
                backend_data: Some(r#"{"username":"peer-1"}"#.into()),
                match_score: 0.62,
                below_floor: false,
                facts: FileFacts::default(),
            };
            let sample_group = DownloadableGroup {
                source: "peer-1".into(),
                group_id: "/music/daft_punk".into(),
                title: "Discovery".into(),
                artist: Some("Daft Punk".into()),
                item_count: 1,
                expected_count: Some(12),
                total_size: 32_000_000,
                items: vec![sample_item],
                quality: "FLAC".into(),
                score: 0.62,
            };

            let ready = DownloadEvent::AcquireAndPlay(AcquireAndPlayEvent {
                request_id: "req-ffi-1".into(),
                artist: "Daft Punk".into(),
                title: "Digital Love".into(),
                recording_mbid: None,
                stage: AcquireAndPlayStage::Ready {
                    navidrome_song_id: Some("song-dl-1".into()),
                    codec: Some("flac".into()),
                    is_lossy: false,
                    already_owned: false,
                    backend_id: Some("slskd".into()),
                },
            });
            let _ = socket
                .send(AxumWsMsg::Text(serde_json::to_string(&ready).unwrap().into()))
                .await;

            let manual_choice = DownloadEvent::AcquireAndPlay(AcquireAndPlayEvent {
                request_id: "req-ffi-2".into(),
                artist: "Daft Punk".into(),
                title: "Digital Love".into(),
                recording_mbid: None,
                stage: AcquireAndPlayStage::NeedsManualChoice {
                    search_id: "search-acq-2".into(),
                    results: vec![sample_group.clone()],
                    best_score: 0.62,
                    threshold: 0.75,
                },
            });
            let _ = socket
                .send(AxumWsMsg::Text(
                    serde_json::to_string(&manual_choice).unwrap().into(),
                ))
                .await;

            let fallback = DownloadEvent::AutoDownload(AutoDownloadEvent::FallbackToManual {
                batch_id: "batch-ffi-1".into(),
                search_id: "search-ffi-1".into(),
                results: vec![sample_group],
                best_score: 0.45,
                threshold: 0.70,
                reason: ManualReason::IncompleteAlbum {
                    found: 5,
                    expected: 12,
                },
            });
            let _ = socket
                .send(AxumWsMsg::Text(
                    serde_json::to_string(&fallback).unwrap().into(),
                ))
                .await;

            tokio::time::sleep(Duration::from_millis(300)).await;
        })
    }

    let app = Router::new()
        .route("/api/downloads/updates", get(ws_handler))
        .route(
            "/rest/getSong",
            get(|| async {
                Json(json!({
                    "subsonic-response": {
                        "status": "ok",
                        "version": "1.16.1",
                        "song": {
                            "id": "song-dl-1",
                            "title": "Digital Love",
                            "artist": "Daft Punk",
                            "artistId": "ar-dp",
                            "album": "Discovery",
                            "albumId": "al-disc",
                            "track": 3,
                            "duration": 298,
                            "suffix": "flac"
                        }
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
                            "id": "al-disc",
                            "name": "Discovery",
                            "artist": "Daft Punk",
                            "artistId": "ar-dp",
                            "year": 2001,
                            "songCount": 1,
                            "duration": 298,
                            "song": [{
                                "id": "song-dl-1",
                                "title": "Digital Love",
                                "artist": "Daft Punk",
                                "artistId": "ar-dp",
                                "album": "Discovery",
                                "albumId": "al-disc",
                                "track": 3,
                                "duration": 298,
                                "suffix": "flac"
                            }]
                        }
                    }
                }))
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(format!("http://{addr}")), false))
        .await
        .unwrap();

    let rec = Arc::new(RecordingTransferListener {
        acquire_events: Mutex::new(Vec::new()),
        auto_events: Mutex::new(Vec::new()),
        notify: Notify::new(),
    });
    handle.set_transfer_listener(Box::new(ForwardTransferListener(rec.clone())));
    handle.connect_transfers_ws().await.unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        let done = rec.acquire_events.lock().unwrap().len() >= 2
            && !rec.auto_events.lock().unwrap().is_empty();
        if done {
            break;
        }
        let _ = tokio::time::timeout(Duration::from_millis(200), rec.notify.notified()).await;
    }

    {
        let acq = rec.acquire_events.lock().unwrap();
        assert_eq!(acq.len(), 2);
        assert_eq!(acq[0].request_id, "req-ffi-1");
        assert!(matches!(
            &acq[0].stage,
            FfiAcquireAndPlayStage::Ready {
                navidrome_song_id: Some(id),
                ..
            } if id == "song-dl-1"
        ));
        assert_eq!(acq[1].request_id, "req-ffi-2");
        match &acq[1].stage {
            FfiAcquireAndPlayStage::NeedsManualChoice {
                search_id, results, ..
            } => {
                assert_eq!(search_id, "search-acq-2");
                assert_eq!(results.len(), 1);
                assert_eq!(results[0].backend.as_deref(), Some("slskd"));
                assert_eq!(results[0].raw_items_json.len(), 1);
                let parsed: DownloadableItem =
                    serde_json::from_str(&results[0].raw_items_json[0]).unwrap();
                assert_eq!(parsed.id, "peer-1::/music/daft_punk/03_digital_love.flac");
                assert_eq!(parsed.backend, "slskd");
                assert_eq!(parsed.title, "Digital Love");
            }
            other => panic!("expected NeedsManualChoice, got {other:?}"),
        }
    }
    {
        let auto = rec.auto_events.lock().unwrap();
        assert_eq!(auto.len(), 1);
        match &auto[0] {
            FfiAutoDownloadEvent::FallbackToManual {
                batch_id,
                results,
                reason:
                    FfiManualReason::IncompleteAlbum {
                        found: 5,
                        expected: 12,
                    },
                ..
            } => {
                assert_eq!(batch_id, "batch-ffi-1");
                assert_eq!(results.len(), 1);
                assert_eq!(results[0].raw_items_json.len(), 1);
                let parsed: DownloadableItem =
                    serde_json::from_str(&results[0].raw_items_json[0]).unwrap();
                assert_eq!(parsed.id, "peer-1::/music/daft_punk/03_digital_love.flac");
                assert_eq!(parsed.backend_data.as_deref(), Some(r#"{"username":"peer-1"}"#));
            }
            other => panic!("expected FallbackToManual, got {other:?}"),
        }
    }

    // Immediate single-song sync via FFI
    let synced = handle
        .sync_song_by_id("song-dl-1".into())
        .await
        .unwrap()
        .expect("song synced into local SQLite");
    assert_eq!(synced.id, "song-dl-1");
    assert_eq!(synced.title, "Digital Love");
    assert!(handle.get_album("al-disc".into()).await.unwrap().is_some());

    handle.shutdown().await.unwrap();
    server.abort();
}

#[test]
fn a_native_app_gets_the_sections_and_actions_of_the_list() {
    use client_core::transfers::TransferSnapshot;
    use shared::download::{DownloadProgress, DownloadState, IndexState};
    use shared::freshness::Freshness;
    use shared::transfers::transfer_cards;
    use FfiTransferAction as Action;

    let song = |item: &str, state| {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state)
    };
    let kept = DownloadProgress {
        retryable: true,
        import_output: Some("Skipping.".into()),
        ..song("Artist/Album/kept.flac", DownloadState::ImportSkipped)
    };
    let failed = DownloadState::Failed("peer offline".into());
    let rows = [
        DownloadProgress {
            index: Some(IndexState::Listed),
            ..song("Artist/Album/done.flac", DownloadState::Imported)
        },
        song("Artist/Album/failed.flac", failed),
        song("Artist/Album/queued.flac", DownloadState::Queued),
        kept,
    ];
    let snapshot = FfiTransferSnapshot::from(TransferSnapshot {
        connected: true,
        freshness: Freshness::Live,
        cards: transfer_cards(&rows),
        ..TransferSnapshot::default()
    });
    assert!(snapshot.groups.iter().all(|group| group.held.is_empty()));
    assert_eq!(snapshot.history, ["Artist/Album/done.flac"]);
    let [matching, failed, queued, done]: [FfiTransferGroup; 4] =
        snapshot.groups.try_into().unwrap();
    assert_eq!(matching.section, FfiTransferSection::NeedsMatch);
    assert_eq!(
        matching.kept_item.as_deref(),
        Some("Artist/Album/kept.flac")
    );
    assert_eq!(matching.main, Some(Action::ChooseMatch));
    assert_eq!(
        matching.menu,
        [
            Action::MatchAgain,
            Action::CurrentTags,
            Action::Details,
            Action::Discard
        ]
    );
    assert_eq!(matching.details.output.as_deref(), Some("Skipping."));
    assert_eq!(matching.removable, Vec::<String>::new());
    assert_eq!(failed.section, FfiTransferSection::Failed);
    assert_eq!(
        failed.notes,
        [FfiTransferNote::Problem {
            problem: FfiTransferProblem::DownloadFailed
        }]
    );
    assert_eq!(
        (failed.main, failed.menu),
        (Some(Action::RemoveFromList), vec![Action::Details])
    );
    // The words of the server are for the details only.
    assert_eq!(
        failed.details.results,
        [FfiTransferResult {
            result: FfiSongResult::Problem {
                problem: FfiTransferProblem::DownloadFailed,
                said: "peer offline".into()
            },
            songs: vec!["failed".into()]
        }]
    );
    assert_eq!(
        (failed.kept_item, failed.removable),
        (None, vec!["Artist/Album/failed.flac".to_string()])
    );
    assert!(!failed.opens_details);
    assert_eq!(queued.section, FfiTransferSection::InProgress);
    assert!(queued.items[0].can_cancel);
    assert_eq!((queued.main, queued.menu), (None, vec![]));
    assert!(queued.opens_details);
    assert_eq!(done.section, FfiTransferSection::Completed);
    assert_eq!(done.ending, Some(FfiTransferState::InLibrary));
}

#[test]
fn a_native_app_can_ask_for_the_songs_the_library_does_not_show() {
    use client_core::transfers::TransferSnapshot;
    use shared::download::{DownloadProgress, DownloadState, IndexState, LibraryCheck};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use shared::transfers::{transfer_cards, LookEnd};
    use FfiTransferAction as Action;

    let song = |item: &str, state| {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1)
            .with_batch("b1".into(), "Hollow Pines - Night Garden".into())
            .with_state(state)
    };
    let missed = DownloadProgress {
        index: Some(IndexState::Failed(Failure::new(
            FailureCode::IndexNotFoundAfterScan,
            Stage::Index,
            RetryAdvice::NotRetryable,
            "not listed",
        ))),
        library_check: Some(LibraryCheck::Missed { at: Some(9) }),
        job_id: Some("j1".into()),
        ..song("missed.flac", DownloadState::Imported)
    };
    let kept = DownloadProgress {
        retryable: true,
        ..song("failed.flac", DownloadState::Failed("beets exited".into()))
    };
    let of = |rows: &[DownloadProgress]| {
        let snapshot = FfiTransferSnapshot::from(TransferSnapshot {
            connected: true,
            cards: transfer_cards(rows),
            looks: [("batch:b1".to_string(), LookEnd::NotThere)].into(),
            ..TransferSnapshot::default()
        });
        assert_eq!(snapshot.history, Vec::<String>::new());
        let [group]: [FfiTransferGroup; 1] = snapshot.groups.try_into().unwrap();
        group
    };

    let group = of(&[missed.clone(), kept.clone()]);
    assert_eq!(group.section, FfiTransferSection::NeedsAttention);
    assert_eq!(group.main, Some(Action::CheckLibrary));
    assert_eq!(
        group.check,
        Some(FfiLibraryCheck {
            missing: 1,
            items: vec!["missed.flac".into()],
            offer: FfiCheckOffer::Ready,
            ended: Some(FfiLookEnd::NotThere),
        })
    );
    assert_eq!(
        group.notes,
        [
            FfiTransferNote::NeedAttention { songs: 1 },
            FfiTransferNote::FailedSongs { songs: 1 }
        ]
    );
    assert_eq!(group.details.last_check, Some(9));
    assert_eq!(
        group.details.results[1].result,
        FfiSongResult::NotListed {
            why: FfiNotListed::NotThere
        }
    );
    // The button is about the missed song, so the failed one has its own way on.
    assert_eq!(group.kept_item, None);
    let song = |title: &str| {
        let found = group.items.iter().find(|item| item.title == title);
        found.unwrap().clone()
    };
    assert_eq!(song("missed").state, FfiTransferState::NeedsAttention);
    assert_eq!(
        (song("missed").problem, song("missed").menu),
        (None, vec![])
    );
    let failed = song("failed");
    assert_eq!(failed.problem, Some(FfiTransferProblem::NotAdded));
    assert_eq!(failed.menu, [Action::TryAgain, Action::Details]);
    assert_eq!(failed.details.unwrap().results.len(), 1);

    let needs_match = DownloadProgress {
        state: DownloadState::ImportSkipped,
        ..kept
    };
    let group = of(&[missed, needs_match]);
    assert_eq!(group.section, FfiTransferSection::NeedsMatch);
    let missed = (group.items.iter().find(|item| item.title == "missed")).unwrap();
    assert_eq!(missed.menu, [Action::CheckLibrary, Action::Details]);
    assert_eq!(missed.details.as_ref().unwrap().last_check, Some(9));
}

#[test]
fn a_native_app_gets_an_old_list_as_an_old_one() {
    use client_core::transfers::TransferSnapshot;
    use shared::download::{DownloadProgress, DownloadState, IndexState, LibraryCheck};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use shared::freshness::Freshness;
    use shared::transfers::transfer_cards;
    use FfiTransferAction as Action;

    let song = |item: &str, state| {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state)
    };
    let running = DownloadProgress {
        percent: 41.0,
        speed: 900.0,
        ..song("Artist/running.flac", DownloadState::InProgress)
    };
    let failed = DownloadState::Failed("peer offline".into());
    let in_album = |row: DownloadProgress| row.with_batch("b1".into(), "Artist - Album".into());
    let missed = DownloadProgress {
        index: Some(IndexState::Failed(Failure::new(
            FailureCode::IndexNotFoundAfterScan,
            Stage::Index,
            RetryAdvice::NotRetryable,
            "not listed",
        ))),
        library_check: Some(LibraryCheck::Missed { at: None }),
        job_id: Some("j1".into()),
        ..in_album(song("missed.flac", DownloadState::Imported))
    };
    let kept = DownloadProgress {
        retryable: true,
        ..in_album(song("kept.flac", failed.clone()))
    };
    let rows = [running, song("Artist/failed.flac", failed), missed, kept];
    let told = |freshness| {
        let told = FfiTransferSnapshot::from(TransferSnapshot {
            freshness,
            cards: transfer_cards(&rows),
            ..TransferSnapshot::default()
        });
        let [album, failed, running]: [FfiTransferGroup; 3] = told.groups.try_into().unwrap();
        assert_eq!(
            (failed.main, failed.menu),
            (Some(Action::RemoveFromList), vec![Action::Details]),
            "the place of a button does not change"
        );
        let songs: Vec<_> = album.items.into_iter().flat_map(|song| song.menu).collect();
        assert_eq!(songs, [Action::TryAgain, Action::Details]);
        let held = [failed.held, album.held];
        (running.notes, running.details.speed_bps, held)
    };
    assert_eq!(
        told(Freshness::Live),
        (
            vec![FfiTransferNote::Downloading { percent: 41 }],
            900.0,
            [vec![], vec![]]
        )
    );
    let (notes, speed, [failed, album]) = told(Freshness::Stale);
    assert_eq!(notes, [FfiTransferNote::LastUpdate { percent: 41 }]);
    assert_eq!(speed, 0.0);
    assert_eq!(failed, [Action::RemoveFromList]);
    assert!(album.contains(&Action::CheckLibrary), "{album:?}");
    assert!(album.contains(&Action::TryAgain), "of one of its songs");
    assert!(!album.contains(&Action::Details));
}

#[test]
fn a_manual_source_that_mixes_flac_and_mp3_names_both() {
    let item = |ext: &str| {
        json!({
            "id": format!("1.{ext}"), "backend": "slskd", "source": "peer", "title": "Washer",
            "artist": "Slint", "album": "Spiderland", "size": null, "duration": null,
            "quality": ext, "quality_score": 0.8, "facts": { "extension": ext },
        })
    };
    let quality = |extensions: [&str; 3]| {
        let group: shared::download::DownloadableGroup = serde_json::from_value(json!({
            "source": "peer", "group_id": "Spiderland", "title": "Spiderland", "artist": "Slint",
            "item_count": 3, "expected_count": 3, "total_size": 0, "quality": "flac", "score": 0.9,
            "items": extensions.map(item),
        }))
        .unwrap();
        client_core::ffi::FfiAcquireChoiceCandidate::from(group).quality
    };
    assert_eq!(quality(["mp3", "flac", "flac"]), "flac + mp3");
    assert_eq!(quality(["flac"; 3]), "flac");
}
