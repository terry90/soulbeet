//! What happens to the offline copy of an album when songs fail, come in later or are stopped.

use super::*;
use client_core::cache::PendingPin;
use client_core::db::set_cursor;
use futures::StreamExt;
use std::sync::Mutex as StdMutex;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const NOTES: &str = "kept_downloads_json";

struct Kept {
    core: SoulbeetCore,
    config: ClientConfig,
    album: PinTarget,
    _dir: TempDir,
    server: Arc<StdMutex<Server>>,
}

#[derive(Default)]
struct Server {
    /// Songs it does not hand out.
    broken: HashSet<String>,
    /// Songs that get this answer instead.
    replies: HashMap<String, StatusCode>,
    /// Songs that break off halfway, and what every request gets after that.
    breaks_off: HashMap<String, Option<StatusCode>>,
    /// What every request gets.
    away: Option<StatusCode>,
    asked: Vec<String>,
}

impl Kept {
    /// An album of `songs`, each 100 bytes.
    async fn new(songs: &[&str], max_bytes: u64) -> Self {
        let server: Arc<StdMutex<Server>> = Arc::default();
        let (songs_of, ping_of) = (server.clone(), server.clone());
        let app = Router::new()
            .route(
                "/rest/download",
                get(move |Query(q): Query<HashMap<String, String>>| async move {
                    let id = &q["id"];
                    let mut server = songs_of.lock().unwrap();
                    server.asked.push(id.clone());
                    if let Some(status) = server.away.or(server.replies.get(id).copied()) {
                        return status.into_response();
                    }
                    if server.broken.contains(id) {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    let audio = [(axum::http::header::CONTENT_TYPE, "audio/flac")];
                    if let Some(then) = server.breaks_off.get(id).copied() {
                        server.away = then;
                        let half = futures::stream::iter([Ok(vec![0x42u8; 50])]);
                        // The first half has to be on its way before the connection breaks.
                        let cut = futures::stream::once(async {
                            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                            Err(std::io::Error::other("cut"))
                        });
                        let body = axum::body::Body::from_stream(half.chain(cut));
                        return (audio, body).into_response();
                    }
                    (audio, vec![0x42u8; 100]).into_response()
                }),
            )
            .route(
                "/rest/ping",
                get(move || async move {
                    ping_of.lock().unwrap().away.unwrap_or(StatusCode::OK).into_response()
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = TempDir::new().unwrap();
        let config = test_config(&dir, Some(base), max_bytes);
        let core = SoulbeetCore::init(config.clone()).await.unwrap();
        let kept = Self { core, config, album: PinTarget::Album("lp".into()), _dir: dir, server };
        kept.add(songs).await;
        kept
    }

    async fn add(&self, songs: &[&str]) {
        self.add_to("lp", songs).await;
    }

    async fn add_to(&self, album: &str, songs: &[&str]) {
        for song in songs {
            sqlx::query(
                "INSERT INTO tracks (id, title, artist_name, album_id, album_name, updated_at)
                 VALUES (?1, ?1, 'Band', ?2, ?2, 1)",
            )
            .bind(song)
            .bind(album)
            .execute(self.core.pool())
            .await
            .unwrap();
        }
    }

    async fn pending(&self) -> PendingPin {
        self.core.cache().pending_manual_pin_tracks(&self.album).await.unwrap()
    }

    /// What a client does after a sync. Answers which songs it asked for.
    async fn quiet_run(&self) -> Vec<String> {
        self.server().asked.clear();
        'run: for pin in self.core.list_pinned_targets().await.unwrap() {
            for song in self.core.cache().pending_manual_pin_tracks(&pin.target).await.unwrap().due {
                let got = self.core.download_track(&song, &AudioQualityProfile::LosslessFlac, false, None).await;
                if got.is_err_and(|err| err.server_is_away()) {
                    break 'run;
                }
            }
        }
        self.server().asked.clone()
    }

    fn server(&self) -> std::sync::MutexGuard<'_, Server> {
        self.server.lock().unwrap()
    }

    async fn time_goes_by(&self, secs: i64) {
        let mut notes: Value =
            serde_json::from_str(&get_cursor(self.core.pool(), NOTES).await.unwrap().unwrap()).unwrap();
        let mut earlier = |pause: &mut Value| {
            if let Some(until) = pause["until"].as_i64() {
                pause["until"] = json!(until - secs);
            }
        };
        notes["pauses"].as_object_mut().unwrap().values_mut().for_each(&mut earlier);
        earlier(&mut notes["away"]);
        set_cursor(self.core.pool(), NOTES, &notes.to_string()).await.unwrap();
    }

    async fn saved(&self) -> usize {
        self.core.cache().list_offline_tracks().await.unwrap().len()
    }
}

fn pending(missing: &[&str], due: &[&str], incomplete: bool) -> PendingPin {
    let songs = |ids: &[&str]| ids.iter().map(ToString::to_string).collect();
    PendingPin { missing: songs(missing), due: songs(due), incomplete }
}

#[tokio::test]
async fn a_song_that_fails_is_asked_again_after_longer_and_longer_pauses() {
    let kept = Kept::new(&["a", "b"], 10_000).await;
    kept.server().broken.insert("b".into());
    kept.core.pin(&kept.album).await.unwrap();
    assert_eq!(kept.pending().await, pending(&["a", "b"], &["a", "b"], false));
    kept.quiet_run().await;

    let left_out = pending(&["b"], &[], true);
    for pause in [15 * MINUTE, HOUR, 24 * HOUR, 24 * HOUR] {
        assert_eq!(kept.pending().await, left_out, "{pause}");
        let next = kept.core.cache().next_pin_retry_at().await.unwrap().unwrap();
        assert!((next - now_unix() - pause).abs() <= 5, "{pause}: {}", next - now_unix());
        kept.time_goes_by(pause - 10).await;
        assert_eq!(kept.pending().await, left_out, "{pause}");
        kept.time_goes_by(20).await;
        // Nothing the listener did, so it still says that a song is missing.
        assert_eq!(kept.pending().await, pending(&["b"], &["b"], true), "{pause}");
        kept.quiet_run().await;
    }

    kept.server().broken.clear();
    kept.core.pin(&kept.album).await.unwrap();
    assert_eq!(kept.pending().await, pending(&["b"], &["b"], false), "the listener asked for it");
    kept.quiet_run().await;
    assert_eq!(kept.pending().await, PendingPin::default());
    assert_eq!(kept.core.cache().next_pin_retry_at().await.unwrap(), None);
}

#[tokio::test]
async fn an_incomplete_album_stays_incomplete_while_other_songs_come_in_and_after_a_restart() {
    let mut kept = Kept::new(&["a", "b"], 10_000).await;
    kept.server().broken.insert("b".into());
    kept.core.pin(&kept.album).await.unwrap();
    kept.quiet_run().await;
    kept.add(&["c"]).await;
    assert_eq!(kept.pending().await, pending(&["b", "c"], &["c"], true));

    kept.core = SoulbeetCore::init(kept.config.clone()).await.unwrap();
    assert_eq!(kept.pending().await, pending(&["b", "c"], &["c"], true));
    kept.quiet_run().await;
    assert_eq!(kept.pending().await, pending(&["b"], &[], true));
}

#[tokio::test]
async fn stopping_new_songs_of_a_kept_album_leaves_the_others_and_waits_for_the_listener() {
    let kept = Kept::new(&["a", "b"], 10_000).await;
    kept.core.pin(&kept.album).await.unwrap();
    assert!(!kept.core.cache().stop_pin_download(&kept.album).await.unwrap(), "the first download");
    assert_eq!(kept.pending().await, pending(&["a", "b"], &["a", "b"], false));
    kept.quiet_run().await;
    assert_eq!(kept.pending().await, PendingPin::default());

    kept.add(&["c", "d"]).await;
    assert_eq!(kept.pending().await, pending(&["c", "d"], &["c", "d"], false));
    assert!(kept.core.cache().stop_pin_download(&kept.album).await.unwrap());
    let stopped = pending(&["c", "d"], &[], true);
    assert_eq!(kept.pending().await, stopped);
    assert_eq!(kept.saved().await, 2);
    assert_eq!(kept.core.list_pinned_targets().await.unwrap().len(), 1);
    assert_eq!(kept.core.cache().next_pin_retry_at().await.unwrap(), None);

    // Room for the songs that failed does not start what the listener stopped.
    kept.core.cache().clear_unpinned_cache().await.unwrap();
    assert_eq!(kept.pending().await, stopped);
    kept.core.pin(&kept.album).await.unwrap();
    assert_eq!(kept.pending().await, pending(&["c", "d"], &["c", "d"], false));
}

#[tokio::test]
async fn an_album_kept_by_an_older_version_is_never_given_up_by_a_press_on_the_ring() {
    let kept = Kept::new(&["a", "b"], 10_000).await;
    kept.core.pin(&kept.album).await.unwrap();
    kept.quiet_run().await;
    client_core::db::delete_cursor(kept.core.pool(), NOTES).await.unwrap();
    kept.add(&["c"]).await;
    assert!(kept.core.cache().stop_pin_download(&kept.album).await.unwrap());
    assert_eq!(kept.saved().await, 2);
}

#[tokio::test]
async fn parallel_downloads_share_one_retry_delay_when_storage_is_full() {
    let kept = Kept::new(&["a", "b", "c"], 50).await;
    kept.core.pin(&kept.album).await.unwrap();

    for delay in [15 * MINUTE, HOUR, 24 * HOUR, 24 * HOUR] {
        let due = kept.pending().await.due;
        assert_eq!(due.len(), 3);
        let start = now_unix();
        let downloads = due.iter().map(|song| {
            kept.core.download_track(song, &AudioQualityProfile::LosslessFlac, false, None)
        });
        for result in futures::future::join_all(downloads).await {
            assert!(matches!(result, Err(CoreError::AudioStorageFull)));
        }
        let next = kept.core.cache().next_pin_retry_at().await.unwrap().unwrap();
        assert!(
            (start + delay..=now_unix() + delay).contains(&next),
            "expected {delay}s, got {}s", next - start
        );
        assert_eq!(kept.server().asked.len(), 3);
        assert!(kept.quiet_run().await.is_empty());
        kept.time_goes_by(delay + 1).await;
    }
}

#[tokio::test]
async fn full_storage_is_not_tried_at_every_sync_but_at_once_when_there_is_room() {
    let kept = Kept::new(&["a", "b", "c"], 150).await;
    kept.core.pin(&kept.album).await.unwrap();
    kept.quiet_run().await;
    let full = pending(&["b", "c"], &[], true);
    assert_eq!(kept.pending().await, full);

    let limit = |max_bytes| CachePolicy { max_bytes, ..CachePolicy::default() };
    kept.core.set_cache_policy(limit(140)).await.unwrap();
    assert_eq!(kept.pending().await, full, "a lower limit gives no room");
    let again = pending(&["b", "c"], &["b", "c"], true);
    kept.core.set_cache_policy(limit(220)).await.unwrap();
    assert_eq!(kept.pending().await, again, "the limit was raised");
    kept.quiet_run().await;
    assert_eq!(kept.pending().await, pending(&["c"], &[], true));

    let other = PinTarget::Track("a".into());
    kept.core.pin(&other).await.unwrap();
    kept.core.pin(&kept.album).await.unwrap();
    kept.quiet_run().await;
    assert_eq!(kept.pending().await.due, Vec::<String>::new());
    kept.core.unpin(&other).await.unwrap();
    assert_eq!(kept.pending().await, pending(&["c"], &["c"], true), "something else was removed");
}

#[tokio::test]
async fn a_server_that_is_away_is_no_failure_of_a_song() {
    use StatusCode as S;
    for away in [S::BAD_GATEWAY, S::SERVICE_UNAVAILABLE, S::GATEWAY_TIMEOUT] {
        let kept = Kept::new(&["a", "b", "c"], 10_000).await;
        kept.core.pin(&kept.album).await.unwrap();
        kept.server().away = Some(away);
        for pause in [15 * MINUTE, HOUR, HOUR] {
            assert_eq!(kept.quiet_run().await.len(), 1, "{away}: it asks on without an answer");
            let left = kept.pending().await;
            assert_eq!((left.missing.len(), left.due.len(), left.incomplete), (3, 3, false), "{away}");
            let next = kept.core.cache().next_pin_retry_at().await.unwrap().unwrap();
            assert!((next - now_unix() - pause).abs() <= 5, "{away} {pause}: {}", next - now_unix());
            kept.time_goes_by(pause + 10).await;
        }
        kept.server().away = None;
        assert_eq!(kept.quiet_run().await.len(), 3, "{away}");
        assert_eq!(kept.pending().await, PendingPin::default(), "{away}");
        assert_eq!(kept.core.cache().next_pin_retry_at().await.unwrap(), None);
    }
}

#[tokio::test]
async fn no_answer_at_all_is_no_failure_of_a_song_either() {
    let kept = Kept::new(&["a", "b"], 10_000).await;
    kept.core.pin(&kept.album).await.unwrap();
    let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let config = ClientConfig {
        navidrome: test_config(&kept._dir, Some(format!("http://{nobody}")), 10_000).navidrome,
        ..kept.config.clone()
    };
    let offline = SoulbeetCore::init(config).await.unwrap();
    for song in ["a", "b", "a"] {
        let err = offline.download_track(song, &AudioQualityProfile::LosslessFlac, false, None).await.unwrap_err();
        assert!(err.server_is_away(), "{err}");
    }
    assert_eq!(kept.pending().await, pending(&["a", "b"], &["b", "a"], false));
}

#[tokio::test]
async fn a_song_that_breaks_off_counts_only_while_the_server_is_there() {
    let kept = Kept::new(&["a", "b"], 10_000).await;
    kept.core.pin(&kept.album).await.unwrap();
    kept.server().breaks_off.insert("a".into(), None);
    assert_eq!(kept.quiet_run().await, ["a", "b"]);
    assert_eq!(kept.pending().await, pending(&["a"], &[], true));

    kept.core.pin(&kept.album).await.unwrap();
    kept.server().breaks_off.insert("a".into(), Some(StatusCode::BAD_GATEWAY));
    assert_eq!(kept.quiet_run().await, ["a"]);
    assert_eq!(kept.pending().await, pending(&["a"], &["a"], false));
}

#[tokio::test]
async fn a_song_that_never_gets_an_answer_holds_back_no_other() {
    let kept = Kept::new(&["a", "b"], 10_000).await;
    kept.add_to("other", &["c", "d"]).await;
    kept.core.pin(&PinTarget::Album("other".into())).await.unwrap();
    kept.core.pin(&kept.album).await.unwrap();
    kept.server().replies = ["a", "c"].map(|song| (song.into(), StatusCode::GATEWAY_TIMEOUT)).into();
    for _ in 0..6 {
        kept.quiet_run().await;
    }
    let saved: HashSet<_> = kept.core.cache().list_offline_tracks().await.unwrap().into_iter().map(|t| t.track_id).collect();
    assert_eq!(saved, HashSet::from(["b".to_string(), "d".to_string()]));
}

#[tokio::test]
async fn a_stop_belongs_to_its_collection() {
    let kept = Kept::new(&["a"], 10_000).await;
    let other = PinTarget::Track("b".into());
    kept.core.pin(&kept.album).await.unwrap();
    kept.quiet_run().await;
    assert_eq!(kept.pending().await, PendingPin::default());
    kept.add(&["b"]).await;
    assert!(kept.core.cache().stop_pin_download(&kept.album).await.unwrap());
    assert_eq!(kept.pending().await, pending(&["b"], &[], true));

    // The same song in something else that is kept.
    kept.core.pin(&other).await.unwrap();
    assert_eq!(kept.core.cache().pending_manual_pin_tracks(&other).await.unwrap().due, ["b"]);
    assert_eq!(kept.pending().await, pending(&["b"], &[], true));

    kept.core.unpin(&kept.album).await.unwrap();
    kept.core.unpin(&other).await.unwrap();
    kept.core.pin(&kept.album).await.unwrap();
    assert_eq!(kept.pending().await.due, ["b"]);
}
