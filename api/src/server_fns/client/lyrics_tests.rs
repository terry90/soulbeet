use super::{read_lyrics, LiveExtrasFetcher, TrackLyrics};
use axum::{http::StatusCode, routing::get, Json, Router};
use serde_json::json;
use soulbeet::navidrome::{NavidromeClient, NavidromeClientBuilder};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const FILE: &str = "lines:\n- text: Test case\n  start_ms: 1000\n  words:\n  - {text: 'Test ', start_ms: 1000}\n  - {text: 'case', start_ms: 1450}\n";

struct Library {
    navi: NavidromeClient,
    fetcher: Arc<LiveExtrasFetcher>,
    metadata: Arc<AtomicUsize>,
    external: Arc<AtomicUsize>,
}

impl Library {
    async fn new(title: &'static str, local: bool, delay: Duration) -> Self {
        let metadata = Arc::new(AtomicUsize::new(0));
        let external = Arc::new(AtomicUsize::new(0));
        let native = metadata.clone();
        let calls = external.clone();
        let lyrics = get(move || async move {
            let entries = if local {
                json!([{
                    "synced": true, "lang": "und",
                    "line": [{"start": 1000, "value": "Test case"}]
                }])
            } else {
                json!([])
            };
            Json(json!({"subsonic-response": {
                "status": "ok", "version": "1.16.1", "openSubsonic": true,
                "lyricsList": {"structuredLyrics": entries}
            }}))
        });
        let song = get(move || async move {
            native.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(delay).await;
            Json(json!([{
                "id": "id", "artist": "Sample Artist", "title": title, "duration": 201.0,
                "album": "", "albumArtist": "", "path": "track.flac", "size": 10000,
                "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2025-01-01T00:00:00Z"
            }]))
        });
        let published = get(move || async move {
            if calls.fetch_add(1, Ordering::SeqCst) > 0 {
                return Err(StatusCode::TOO_MANY_REQUESTS);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(Json(json!({
                "syncedLyrics": "[00:01.00]Test case", "lyricsfile": FILE, "hasWordSync": true
            })))
        });
        let app = Router::new()
            .route("/rest/getLyricsBySongId", lyrics)
            .route("/api/song", song)
            .route("/api/get", published);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let fetcher = Arc::new(LiveExtrasFetcher::with_bases(
            base.clone(),
            base.clone(),
            base.clone(),
        ));
        let navi = NavidromeClientBuilder::new()
            .base_url(&base)
            .username("listener")
            .proxy_header("Remote-User")
            .build()
            .unwrap();
        Self {
            navi,
            fetcher,
            metadata,
            external,
        }
    }

    async fn read(&self, enabled: bool) -> TrackLyrics {
        read_lyrics(
            &self.navi,
            &self.fetcher,
            None,
            async { enabled },
            "id".into(),
            None,
            None,
        )
        .await
        .unwrap()
        .remove(0)
    }
}

#[tokio::test]
async fn missing_lyrics_use_the_timings_in_the_first_response() {
    let lib = Library::new("Cold", false, Duration::ZERO).await;
    let a = lib.read(true).await;
    assert_eq!(lib.external.load(Ordering::SeqCst), 1);
    assert_eq!(a.lines[0].words.len(), 2);
}

#[tokio::test]
async fn concurrent_lyrics_share_one_request_and_respect_opt_out_on_cache_hits() {
    let lib = Library::new("Concurrent", true, Duration::ZERO).await;
    let (a, b) = tokio::join!(lib.read(true), lib.read(true));
    assert_eq!(lib.external.load(Ordering::SeqCst), 1);
    assert_eq!(a.lines[0].words.len(), 2);
    assert_eq!(a, b);
    assert_eq!(lib.read(true).await, a);
    let native = lib.metadata.load(Ordering::SeqCst);
    assert!(lib.read(false).await.lines[0].words.is_empty());
    assert_eq!(lib.metadata.load(Ordering::SeqCst), native);
    assert_eq!(lib.external.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn existing_lyrics_skip_external_requests_by_default() {
    let lib = Library::new("Local", true, Duration::ZERO).await;
    let a = lib.read(false).await;
    assert_eq!(a.lines[0].text, "Test case");
    assert_eq!(lib.metadata.load(Ordering::SeqCst), 0);
    assert_eq!(lib.external.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn lyrics_deadline_includes_optional_metadata() {
    let lib = Library::new("Slow", true, Duration::from_secs(8)).await;
    let a = tokio::time::timeout(Duration::from_secs(6), lib.read(true))
        .await
        .unwrap();
    assert_eq!(a.lines[0].text, "Test case");
    assert!(a.lines[0].words.is_empty());
    assert_eq!(lib.metadata.load(Ordering::SeqCst), 1);
    assert_eq!(lib.external.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn lyrics_reuse_word_times_after_navidrome_indexes_the_sidecar() {
    let cold = Library::new("Indexed", false, Duration::ZERO).await;
    let first = cold.read(true).await;
    assert_eq!(cold.external.load(Ordering::SeqCst), 1);
    let indexed = Library::new("Indexed", true, Duration::ZERO).await;
    let second = indexed.read(true).await;
    assert_eq!(indexed.external.load(Ordering::SeqCst), 0);
    assert_eq!(first.lines, second.lines);
}

#[tokio::test]
async fn concurrent_missing_lyrics_share_the_initial_request() {
    let lib = Library::new("Cold concurrent", false, Duration::ZERO).await;
    let (a, b) = tokio::join!(lib.read(true), lib.read(true));
    assert_eq!(lib.external.load(Ordering::SeqCst), 1);
    assert_eq!(a.lines[0].words.len(), 2);
    assert_eq!(a, b);
}
