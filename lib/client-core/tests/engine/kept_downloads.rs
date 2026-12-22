//! What happens to the offline copy of an album when songs fail, come in later or are stopped.

use super::*;
use client_core::cache::PendingPin;
use client_core::db::set_cursor;
use std::sync::Mutex as StdMutex;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const NOTES: &str = "kept_downloads_json";

struct Kept {
    core: SoulbeetCore,
    config: ClientConfig,
    album: PinTarget,
    _dir: TempDir,
    /// Songs the server does not hand out.
    broken: Arc<StdMutex<HashSet<String>>>,
}

impl Kept {
    /// An album of `songs`, each 100 bytes.
    async fn new(songs: &[&str], max_bytes: u64) -> Self {
        let broken: Arc<StdMutex<HashSet<String>>> = Arc::default();
        let gone = broken.clone();
        let app = Router::new().route(
            "/rest/download",
            get(move |Query(q): Query<HashMap<String, String>>| async move {
                if gone.lock().unwrap().contains(&q["id"]) {
                    return StatusCode::NOT_FOUND.into_response();
                }
                ([(axum::http::header::CONTENT_TYPE, "audio/flac")], vec![0x42u8; 100]).into_response()
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = TempDir::new().unwrap();
        let config = test_config(&dir, Some(base), max_bytes);
        let core = SoulbeetCore::init(config.clone()).await.unwrap();
        let kept = Self { core, config, album: PinTarget::Album("lp".into()), _dir: dir, broken };
        kept.add(songs).await;
        kept
    }

    async fn add(&self, songs: &[&str]) {
        for song in songs {
            sqlx::query(
                "INSERT INTO tracks (id, title, artist_name, album_id, album_name, updated_at)
                 VALUES (?1, ?1, 'Band', 'lp', 'LP', 1)",
            )
            .bind(song)
            .execute(self.core.pool())
            .await
            .unwrap();
        }
    }

    async fn pending(&self) -> PendingPin {
        self.core.cache().pending_manual_pin_tracks(&self.album).await.unwrap()
    }

    /// What a client does after a sync.
    async fn quiet_run(&self) {
        for song in self.pending().await.due {
            let _ = self.core.download_track(&song, &AudioQualityProfile::LosslessFlac, false, None).await;
        }
    }

    async fn time_goes_by(&self, secs: i64) {
        let mut notes: Value =
            serde_json::from_str(&get_cursor(self.core.pool(), NOTES).await.unwrap().unwrap()).unwrap();
        for pause in notes["pauses"].as_object_mut().unwrap().values_mut() {
            if let Some(until) = pause["until"].as_i64() {
                pause["until"] = json!(until - secs);
            }
        }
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
    kept.broken.lock().unwrap().insert("b".into());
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

    kept.broken.lock().unwrap().clear();
    kept.core.pin(&kept.album).await.unwrap();
    assert_eq!(kept.pending().await, pending(&["b"], &["b"], false), "the listener asked for it");
    kept.quiet_run().await;
    assert_eq!(kept.pending().await, PendingPin::default());
    assert_eq!(kept.core.cache().next_pin_retry_at().await.unwrap(), None);
}

#[tokio::test]
async fn an_incomplete_album_stays_incomplete_while_other_songs_come_in_and_after_a_restart() {
    let mut kept = Kept::new(&["a", "b"], 10_000).await;
    kept.broken.lock().unwrap().insert("b".into());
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
