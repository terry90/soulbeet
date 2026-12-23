use super::*;
use client_core::ffi::SharedAudioStorage;
use client_core::models::AudioQualityProfile;

const TREE: &str = "content://storage/tree/Music%2FSoulbeet";
const FLAC: FfiAudioQualityProfile = FfiAudioQualityProfile::LosslessFlac;

#[derive(Clone, Default)]
struct Storage(Arc<Mutex<Folder>>);

#[derive(Default)]
struct Folder {
    destination: Option<String>,
    files: HashMap<String, Vec<u8>>,
    published: Vec<(String, String, String, String)>,
    batches: Vec<usize>,
    denied: bool,
    denied_uri: Option<String>,
    refused_removals_left: usize,
    reject_save: bool,
    truncate_save: bool,
    cancel_on_save: Option<Arc<AtomicBool>>,
}

impl SharedAudioStorage for Storage {
    fn destination(&self) -> Option<String> {
        self.0.lock().unwrap().destination.clone()
    }

    fn publish(
        &self,
        destination: String,
        source_path: String,
        artist: String,
        title: String,
        format: String,
    ) -> Option<String> {
        assert!(source_path.ends_with(".part"));
        let mut bytes = std::fs::read(source_path).unwrap();
        assert_eq!(bytes, b"fLaCFAKEAUDIOBYTES1234567890");
        let mut folder = self.0.lock().unwrap();
        if folder.reject_save {
            return None;
        }
        if folder.truncate_save {
            bytes.pop();
        }
        if let Some(cancelled) = folder.cancel_on_save.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
        let uri = format!("{destination}/document/{}", folder.published.len());
        folder.published.push((destination, artist, title, format));
        folder.files.insert(uri.clone(), bytes);
        Some(uri)
    }

    fn sizes(&self, uris: Vec<String>) -> Vec<i64> {
        let mut folder = self.0.lock().unwrap();
        folder.batches.push(uris.len());
        uris.iter()
            .map(|uri| {
                if folder.denied || folder.denied_uri.as_ref() == Some(uri) {
                    -2
                } else {
                    folder.files.get(uri).map_or(-1, |bytes| bytes.len() as i64)
                }
            })
            .collect()
    }

    fn remove(&self, uri: String) -> bool {
        let mut folder = self.0.lock().unwrap();
        assert_ne!(folder.denied_uri.as_ref(), Some(&uri));
        if folder.denied {
            return false;
        }
        if folder.refused_removals_left > 0 {
            folder.refused_removals_left -= 1;
            return false;
        }
        folder.files.remove(&uri);
        true
    }
}

async fn setup() -> (TempDir, Arc<SoulbeetCoreHandle>, Storage) {
    let (url, _) = start_mock_server().await;
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(url), false))
        .await
        .unwrap();
    let storage = Storage::default();
    storage.0.lock().unwrap().destination = Some(TREE.into());
    handle.set_shared_audio_storage(Box::new(storage.clone()));
    seed_sample_library(&handle).await;
    (tmp, handle, storage)
}

#[tokio::test]
async fn inaccessible_folder_stops_the_transfer_until_permission_returns() {
    let (_tmp, handle, storage) = setup().await;
    storage.0.lock().unwrap().destination = Some(String::new());
    assert!(handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .is_err());
    assert!(handle.list_offline_tracks().await.unwrap().is_empty());
    assert!(storage.0.lock().unwrap().published.is_empty());
    storage.0.lock().unwrap().destination = Some(TREE.into());
    let entry = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    assert!(entry.local_path.starts_with(TREE));
}

#[tokio::test]
async fn destination_only_changes_new_downloads_and_keeps_real_playback_paths() {
    let (tmp, handle, storage) = setup().await;
    storage.0.lock().unwrap().destination = None;
    let first = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    storage.0.lock().unwrap().destination = Some(TREE.into());
    let ids = handle
        .prefetch_queue(
            vec!["now".into(), "trk-1".into(), "trk-2".into()],
            0,
            FLAC,
            true,
        )
        .await
        .unwrap();
    assert_eq!(ids, ["trk-2"]);
    assert_eq!(
        storage.0.lock().unwrap().published,
        [(
            TREE.into(),
            "Daft Punk".into(),
            "Instant Crush".into(),
            "flac".into()
        )]
    );
    // Both files remain usable even after switching back to private storage.
    storage.0.lock().unwrap().destination = None;
    let entries = handle.list_offline_tracks().await.unwrap();
    assert_eq!(entries.len(), 2);
    for (id, expected) in [
        ("trk-1", first.local_path),
        ("trk-2", format!("{TREE}/document/0")),
    ] {
        assert!(entries
            .iter()
            .any(|e| e.track_id == id && e.local_path == expected));
        let source = handle
            .resolve_playback_source_with_offline(id.into(), FLAC, true)
            .await
            .unwrap();
        assert!(matches!(source, FfiPlaybackSource::LocalFile { path, .. } if path == expected));
    }
    assert_eq!(
        std::fs::read_dir(tmp.path().join("audio")).unwrap().count(),
        1
    );
}

#[tokio::test]
async fn lost_grant_hides_automatic_downloads_without_replacing_or_evicting_them() {
    let (_tmp, handle, storage) = setup().await;
    assert_eq!(
        handle.run_auto_cache_rules(FLAC, true).await.unwrap().len(),
        2
    );
    let playlist = FfiPinTarget::Playlist { id: "pl-1".into() };
    assert!(handle.pin(playlist.clone()).await.unwrap().is_empty());
    storage.0.lock().unwrap().batches.clear();
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 2);
    assert_eq!(storage.0.lock().unwrap().batches, [2]);
    assert_eq!(
        handle
            .auto_children_with_offline("lib:offline".into(), true)
            .await
            .unwrap()
            .len(),
        2
    );
    storage.0.lock().unwrap().denied = true;
    assert!(handle.list_offline_tracks().await.unwrap().is_empty());
    assert!(handle
        .auto_children_with_offline("lib:offline".into(), true)
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        handle
            .resolve_playback_source_with_offline("trk-1".into(), FLAC, true)
            .await,
        Err(FfiError::Offline { .. })
    ));
    sqlx::query("UPDATE tracks SET size_bytes = size_bytes + 1 WHERE id = 'trk-1'")
        .execute(handle.core().pool())
        .await
        .unwrap();
    assert!(handle
        .run_auto_cache_rules(FLAC, true)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(storage.0.lock().unwrap().published.len(), 2);
    let previous = handle.cache_policy().await.unwrap();
    let requested = FfiCachePolicy {
        max_bytes: 1,
        auto_pin_drive_mix: false,
        ..default_cache_policy()
    };
    assert!(matches!(
        handle.set_cache_policy(requested.clone()).await,
        Err(FfiError::AudioStorageFull)
    ));
    assert_eq!(handle.cache_policy().await.unwrap(), previous);
    handle.unpin(playlist).await.unwrap();
    assert!(matches!(
        handle.set_cache_policy(requested.clone()).await,
        Err(FfiError::AudioStorageFull)
    ));
    assert_eq!(handle.core().list_offline_tracks().await.unwrap().len(), 2);
    storage.0.lock().unwrap().denied = false;
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 2);
    storage.0.lock().unwrap().refused_removals_left = 2;
    assert!(matches!(
        handle.set_cache_policy(requested.clone()).await,
        Err(FfiError::AudioStorageFull)
    ));
    assert_eq!(handle.cache_policy().await.unwrap(), previous);
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 2);
    handle.set_cache_policy(requested).await.unwrap();
    assert!(storage.0.lock().unwrap().files.is_empty());
}

#[tokio::test]
async fn only_an_explicit_save_can_replace_an_inaccessible_document_in_a_new_folder() {
    let (tmp, handle, storage) = setup().await;
    let pin = FfiPinTarget::Playlist { id: "pl-1".into() };
    for id in handle.pin(pin.clone()).await.unwrap() {
        handle.download_track(id, FLAC, false, None).await.unwrap();
    }
    let old = handle
        .list_offline_tracks()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.track_id == "trk-1")
        .unwrap();
    let new_tree = "content://storage/tree/Downloads";
    {
        let mut folder = storage.0.lock().unwrap();
        folder.denied_uri = Some(old.local_path.clone());
        folder.destination = Some(new_tree.into());
    }
    // A worker noticing the lost grant cannot silently declare the playlist
    // complete or create another copy in the newly selected folder.
    assert!(matches!(
        handle.pending_manual_pin_tracks(pin.clone()).await,
        Err(FfiError::Offline { .. })
    ));
    assert!(handle
        .prefetch_queue(vec!["now".into(), "trk-1".into()], 0, FLAC, true)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(storage.0.lock().unwrap().published.len(), 2);

    handle.unpin(pin.clone()).await.unwrap();
    assert_eq!(handle.pin(pin.clone()).await.unwrap(), ["trk-1"]);
    // The work request survives an app restart.
    let reopened = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    reopened.set_shared_audio_storage(Box::new(storage.clone()));
    assert_eq!(
        reopened
            .pending_manual_pin_tracks(pin.clone())
            .await
            .unwrap()
            .missing,
        ["trk-1"]
    );
    storage.0.lock().unwrap().reject_save = true;
    assert!(handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .is_err());
    assert_eq!(handle.core().list_offline_tracks().await.unwrap().len(), 2);
    storage.0.lock().unwrap().reject_save = false;
    let row = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    assert!(row.local_path.starts_with(new_tree));
    assert!(row.pinned);
    assert!(handle
        .pending_manual_pin_tracks(pin)
        .await
        .unwrap()
        .missing
        .is_empty());
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 2);
    let folder = storage.0.lock().unwrap();
    assert!(folder.files.contains_key(&old.local_path));
    assert_eq!(folder.published.len(), 3);
}

#[tokio::test]
async fn restoring_access_before_a_manual_retry_uses_the_original_without_copying() {
    let (_tmp, handle, storage) = setup().await;
    let pin = FfiPinTarget::Track { id: "trk-1".into() };
    let old = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    {
        let mut folder = storage.0.lock().unwrap();
        folder.denied_uri = Some(old.local_path.clone());
        folder.destination = None;
    }
    assert_eq!(handle.pin(pin.clone()).await.unwrap(), ["trk-1"]);
    storage.0.lock().unwrap().denied_uri = None;
    assert!(handle
        .pending_manual_pin_tracks(pin.clone())
        .await
        .unwrap()
        .missing
        .is_empty());
    // An unrelated subsequent outage must not replay the earlier request.
    storage.0.lock().unwrap().denied_uri = Some(old.local_path.clone());
    assert!(matches!(
        handle.pending_manual_pin_tracks(pin.clone()).await,
        Err(FfiError::Offline { .. })
    ));
    handle.unpin(pin.clone()).await.unwrap();
    assert_eq!(handle.pin(pin.clone()).await.unwrap(), ["trk-1"]);
    let private = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    assert!(std::path::Path::new(&private.local_path).is_file());
    assert!(handle
        .pending_manual_pin_tracks(pin)
        .await
        .unwrap()
        .missing
        .is_empty());
    assert!(storage
        .0
        .lock()
        .unwrap()
        .files
        .contains_key(&old.local_path));
}

#[tokio::test]
async fn failed_removals_do_not_count_towards_the_quota() {
    let (_tmp, handle, storage) = setup().await;
    let first = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    handle
        .download_track("trk-2".into(), FLAC, false, None)
        .await
        .unwrap();
    storage.0.lock().unwrap().refused_removals_left = 1;
    handle
        .set_cache_policy(FfiCachePolicy {
            max_bytes: first.size_bytes,
            ..default_cache_policy()
        })
        .await
        .unwrap();
    let kept = handle.list_offline_tracks().await.unwrap();
    assert_eq!(kept.len(), 1);
    let folder = storage.0.lock().unwrap();
    assert_eq!(folder.files.len(), 1);
    assert!(folder.files.contains_key(&kept[0].local_path));
}

#[tokio::test]
async fn offline_pages_search_and_radio_skip_unreadable_documents_before_limiting() {
    let (_tmp, handle, storage) = setup().await;
    let first = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    handle
        .download_track("trk-2".into(), FLAC, false, None)
        .await
        .unwrap();
    storage.0.lock().unwrap().files.remove(&first.local_path);
    handle.set_offline_only(true);
    let page = handle
        .list_tracks(None, FfiTrackSort::Title, true, true, false, 1, 0)
        .await
        .unwrap();
    assert_eq!(page.total_count, 1);
    assert_eq!(page.tracks[0].id, "trk-2");
    let found = handle.search_local("Daft".into(), 1).await.unwrap();
    assert_eq!(found.local_tracks[0].id, "trk-2");
    assert_eq!(found.local_albums.len(), 1);
    assert_eq!(found.local_artists.len(), 1);
    storage.0.lock().unwrap().denied = true;
    storage.0.lock().unwrap().batches.clear();
    let found = handle.search_local("Daft".into(), 1).await.unwrap();
    assert!(found.local_tracks.is_empty());
    assert!(found.local_albums.is_empty());
    assert!(found.local_artists.is_empty());
    assert_eq!(storage.0.lock().unwrap().batches, [2]);
    assert!(handle
        .start_radio(Some("trk-1".into()), None, 2)
        .await
        .unwrap()
        .is_empty());
    assert!(handle
        .start_radio(None, Some("Daft Punk".into()), 2)
        .await
        .unwrap()
        .is_empty());
    // The full library is still searchable online, with no extra document query.
    handle.set_offline_only(false);
    storage.0.lock().unwrap().batches.clear();
    assert_eq!(
        handle
            .search_local("Daft".into(), 2)
            .await
            .unwrap()
            .local_tracks
            .len(),
        2
    );
    assert!(storage.0.lock().unwrap().batches.is_empty());
}

#[tokio::test]
async fn missing_and_short_documents_are_repaired_and_removals_reach_the_provider() {
    let (_tmp, handle, storage) = setup().await;
    let pin = FfiPinTarget::Playlist { id: "pl-1".into() };
    for id in handle.pin(pin.clone()).await.unwrap() {
        handle.download_track(id, FLAC, false, None).await.unwrap();
    }
    let entries = handle.list_offline_tracks().await.unwrap();
    assert!(entries.iter().all(|e| e.pinned));
    {
        let mut folder = storage.0.lock().unwrap();
        folder.files.remove(&entries[0].local_path);
        folder.files.get_mut(&entries[1].local_path).unwrap().pop();
    }
    assert!(handle.list_offline_tracks().await.unwrap().is_empty());
    assert_eq!(
        handle
            .pending_manual_pin_tracks(pin.clone())
            .await
            .unwrap()
            .missing
            .len(),
        2
    );
    for entry in &entries {
        assert!(matches!(
            handle
                .resolve_playback_source_with_offline(entry.track_id.clone(), FLAC, true)
                .await,
            Err(FfiError::Offline { .. })
        ));
    }
    for id in handle.pending_manual_pin_tracks(pin.clone()).await.unwrap().missing {
        handle.download_track(id, FLAC, false, None).await.unwrap();
    }
    assert!(handle
        .pending_manual_pin_tracks(pin)
        .await
        .unwrap()
        .missing
        .is_empty());
    assert_eq!(storage.0.lock().unwrap().files.len(), 2);
    handle
        .enqueue_mutation(FfiOutboxMutation::Drop {
            song_id: "trk-2".into(),
            discovery_track_id: Some("disc-1".into()),
            confirm_delete: true,
        })
        .await
        .unwrap();
    assert_eq!(storage.0.lock().unwrap().files.len(), 1);
    assert!(handle.delete_album_local("alb-1".into()).await.unwrap());
    assert!(storage.0.lock().unwrap().files.is_empty());
}

#[tokio::test]
async fn failed_and_cancelled_replacements_leave_the_original_document_intact() {
    let (tmp, handle, storage) = setup().await;
    let download = || handle.download_track("trk-1".into(), FLAC, false, None);
    let old = download().await.unwrap();
    storage.0.lock().unwrap().reject_save = true;
    assert!(download().await.is_err());
    storage.0.lock().unwrap().reject_save = false;
    storage.0.lock().unwrap().truncate_save = true;
    assert!(download().await.is_err());
    storage.0.lock().unwrap().truncate_save = false;
    let cancelled = Arc::new(AtomicBool::new(false));
    storage.0.lock().unwrap().cancel_on_save = Some(cancelled.clone());
    assert!(handle
        .core()
        .download_track_cancellable(
            "trk-1",
            &AudioQualityProfile::LosslessFlac,
            false,
            None,
            &cancelled
        )
        .await
        .is_err());
    assert!(cancelled.load(Ordering::Relaxed));
    sqlx::query("CREATE TRIGGER reject_refresh BEFORE UPDATE OF local_path ON offline_downloads BEGIN SELECT RAISE(ABORT, 'write failed'); END")
        .execute(handle.core().pool()).await.unwrap();
    assert!(matches!(download().await, Err(FfiError::Database { .. })));
    assert_eq!(
        handle.list_offline_tracks().await.unwrap()[0].local_path,
        old.local_path
    );
    assert_eq!(storage.0.lock().unwrap().files.len(), 1);
    assert_eq!(
        std::fs::read_dir(tmp.path().join("audio")).unwrap().count(),
        0
    );
}

#[tokio::test]
async fn car_endless_can_require_downloads_without_changing_the_phone_or_contacting_the_server() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let app = Router::new()
        .route("/rest/download", get(mock_download))
        .route(
            "/api/endless/next",
            post(move || async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Json(json!({"tracks": [], "feel": "balanced", "used_sonic": false}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(url), false))
        .await
        .unwrap();
    let storage = Storage::default();
    storage.0.lock().unwrap().destination = Some(TREE.into());
    handle.set_shared_audio_storage(Box::new(storage.clone()));
    seed_sample_library(&handle).await;
    for id in ["trk-1", "trk-2"] {
        handle
            .download_track(id.into(), FLAC, false, None)
            .await
            .unwrap();
    }

    let req = client_core::ffi::FfiEndlessRequest {
        recent_played_ids: vec!["trk-2".into()],
        recent_skipped_ids: vec![],
        exclude_song_ids: vec!["trk-2".into()],
        feel: None,
        count: Some(1),
        include_discovery: None,
    };
    for (app, car) in [(false, true), (true, false), (true, true)] {
        handle.set_offline_only(app);
        let next = handle
            .endless_next_with_offline(req.clone(), car)
            .await
            .unwrap();
        assert_eq!(next.tracks.len(), 1);
        assert_eq!(next.tracks[0].song_id, "trk-1");
        assert_eq!(handle.is_offline_only(), app);
    }
    handle.set_offline_only(false);
    storage.0.lock().unwrap().denied = true;
    assert!(handle
        .endless_next_with_offline(req.clone(), true)
        .await
        .unwrap()
        .tracks
        .is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(handle.endless_next(req).await.unwrap().tracks.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn enforce_budget_releases_db_during_shared_remove_and_evicts_missing_documents() {
    struct InterleavingStorage {
        db_path: std::path::PathBuf,
        runtime: tokio::runtime::Handle,
        files: Mutex<HashMap<String, Vec<u8>>>,
        removed: Mutex<Vec<String>>,
        interleaved_writes: AtomicUsize,
    }

    impl SharedAudioStorage for InterleavingStorage {
        fn destination(&self) -> Option<String> {
            Some(TREE.into())
        }

        fn publish(
            &self,
            destination: String,
            source_path: String,
            _artist: String,
            _title: String,
            _format: String,
        ) -> Option<String> {
            let bytes = std::fs::read(source_path).ok()?;
            let mut files = self.files.lock().unwrap();
            let uri = format!("{destination}/document/{}", files.len());
            files.insert(uri.clone(), bytes);
            Some(uri)
        }

        fn sizes(&self, uris: Vec<String>) -> Vec<i64> {
            let files = self.files.lock().unwrap();
            uris.iter()
                .map(|uri| files.get(uri).map_or(-1, |b| b.len() as i64))
                .collect()
        }

        fn remove(&self, uri: String) -> bool {
            // Perform a real SQLite write from a separate connection with a tiny busy_timeout.
            // If enforce_budget_locked held an open write transaction across remove(), this
            // would immediately fail with SQLITE_BUSY ("database is locked").
            let db_path = self.db_path.clone();
            let write_result = self.runtime.block_on(async move {
                let conn_pool = sqlx::sqlite::SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect_with(
                        sqlx::sqlite::SqliteConnectOptions::new()
                            .filename(&db_path)
                            .busy_timeout(std::time::Duration::from_millis(50)),
                    )
                    .await
                    .unwrap();
                let res = sqlx::query(
                    "INSERT INTO sync_cursor (key, value, updated_at)
                     VALUES ('interleaved_during_remove', 'ok', 1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .execute(&conn_pool)
                .await;
                conn_pool.close().await;
                res
            });
            assert!(
                write_result.is_ok(),
                "concurrent SQLite write during SharedAudioStorage::remove must not hit SQLITE_BUSY: {:?}",
                write_result.err()
            );
            self.interleaved_writes.fetch_add(1, Ordering::SeqCst);
            self.removed.lock().unwrap().push(uri.clone());
            self.files.lock().unwrap().remove(&uri);
            true
        }
    }

    let (url, _) = start_mock_server().await;
    let tmp = TempDir::new().unwrap();
    let cfg = test_config(&tmp, Some(url), false);
    let db_path = std::path::PathBuf::from(&cfg.db_path);
    let handle = SoulbeetCoreHandle::open(cfg).await.unwrap();
    let storage = Arc::new(InterleavingStorage {
        db_path,
        runtime: tokio::runtime::Handle::current(),
        files: Mutex::new(HashMap::new()),
        removed: Mutex::new(Vec::new()),
        interleaved_writes: AtomicUsize::new(0),
    });

    struct ArcStorage(Arc<InterleavingStorage>);
    impl SharedAudioStorage for ArcStorage {
        fn destination(&self) -> Option<String> {
            self.0.destination()
        }
        fn publish(
            &self,
            destination: String,
            source_path: String,
            artist: String,
            title: String,
            format: String,
        ) -> Option<String> {
            self.0.publish(destination, source_path, artist, title, format)
        }
        fn sizes(&self, uris: Vec<String>) -> Vec<i64> {
            self.0.sizes(uris)
        }
        fn remove(&self, uri: String) -> bool {
            self.0.remove(uri)
        }
    }

    handle.set_shared_audio_storage(Box::new(ArcStorage(storage.clone())));
    seed_sample_library(&handle).await;

    let first = handle
        .download_track("trk-1".into(), FLAC, false, None)
        .await
        .unwrap();
    let second = handle
        .download_track("trk-2".into(), FLAC, false, None)
        .await
        .unwrap();

    // Mark the older track's SAF document as externally missing, while keeping the second present.
    storage.files.lock().unwrap().remove(&first.local_path);
    // Ensure deterministic LRU order: trk-1 oldest, trk-2 second.
    sqlx::query("UPDATE offline_downloads SET last_accessed_at = 10 WHERE track_id = 'trk-1'")
        .execute(handle.core().pool())
        .await
        .unwrap();
    sqlx::query("UPDATE offline_downloads SET last_accessed_at = 20 WHERE track_id = 'trk-2'")
        .execute(handle.core().pool())
        .await
        .unwrap();

    handle
        .set_cache_policy(FfiCachePolicy {
            max_bytes: 0,
            auto_pin_drive_mix: false,
            ..default_cache_policy()
        })
        .await
        .unwrap();

    // Both rows must be evicted: trk-1 directly as already-missing (no remove call),
    // and trk-2 via remove() without holding an open DB transaction.
    assert!(handle.core().list_offline_tracks().await.unwrap().is_empty());
    assert_eq!(storage.removed.lock().unwrap().as_slice(), [second.local_path]);
    assert_eq!(storage.interleaved_writes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn shared_publish_sanitizes_punctuation_and_overlong_formats() {
    let app = Router::new()
        .route(
            "/rest/stream",
            get(|| async {
                (
                    StatusCode::OK,
                    [("content-type", "application/octet-stream")],
                    b"OPAQUEAUDIOBYTES1234567890".to_vec(),
                )
            }),
        )
        .route(
            "/rest/download",
            get(|| async {
                (
                    StatusCode::OK,
                    [("content-type", "application/octet-stream")],
                    b"OPAQUEAUDIOBYTES1234567890".to_vec(),
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    #[derive(Clone, Default)]
    struct FormatCaptureStorage(Arc<Mutex<Vec<String>>>);
    impl SharedAudioStorage for FormatCaptureStorage {
        fn destination(&self) -> Option<String> {
            Some(TREE.into())
        }
        fn publish(
            &self,
            destination: String,
            source_path: String,
            _artist: String,
            _title: String,
            format: String,
        ) -> Option<String> {
            let _ = std::fs::read(source_path).ok()?;
            let mut formats = self.0.lock().unwrap();
            let idx = formats.len();
            formats.push(format);
            Some(format!("{destination}/document/{idx}"))
        }
        fn sizes(&self, uris: Vec<String>) -> Vec<i64> {
            vec![b"OPAQUEAUDIOBYTES1234567890".len() as i64; uris.len()]
        }
        fn remove(&self, _uri: String) -> bool {
            true
        }
    }

    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(url), false))
        .await
        .unwrap();
    let storage = FormatCaptureStorage::default();
    handle.set_shared_audio_storage(Box::new(storage.clone()));
    seed_sample_library(&handle).await;

    for (raw_format, expected) in [
        (".flac", "flac"),
        ("ogg-vorbis", "oggvorbis"),
        ("super-long-format-name", "superlongf"),
    ] {
        handle
            .download_track(
                "trk-1".into(),
                FfiAudioQualityProfile::CustomTranscode {
                    format: raw_format.into(),
                    max_bit_rate: 192,
                },
                false,
                None,
            )
            .await
            .unwrap();
        let captured = storage.0.lock().unwrap().last().cloned().unwrap();
        assert_eq!(captured, expected);
        assert!(
            !captured.is_empty()
                && captured.len() <= 10
                && captured.chars().all(|c| c.is_ascii_alphanumeric())
        );
    }
}

const SONG_BYTES: u64 = b"fLaCFAKEAUDIOBYTES1234567890".len() as u64;

async fn set_audio_limit(handle: &SoulbeetCoreHandle, bytes: u64) {
    let mut policy = handle.cache_policy().await.unwrap();
    policy.max_bytes = bytes;
    handle.set_cache_policy(policy).await.unwrap();
}

#[tokio::test]
async fn audio_budget_counts_shared_staging_and_keeps_the_previous_version() {
    let (tmp, handle, storage) = setup().await;
    set_audio_limit(&handle, 2 * SONG_BYTES - 1).await;
    assert!(matches!(
        handle
            .download_track("trk-1".into(), FLAC, true, None)
            .await,
        Err(FfiError::AudioStorageFull)
    ));
    assert!(storage.0.lock().unwrap().published.is_empty());
    assert!(!tmp.path().join("audio").exists());
    set_audio_limit(&handle, 2 * SONG_BYTES).await;
    let original = handle
        .download_track("trk-1".into(), FLAC, true, None)
        .await
        .unwrap();
    assert!(matches!(
        handle
            .download_track("trk-1".into(), FLAC, true, None)
            .await,
        Err(FfiError::AudioStorageFull)
    ));
    assert_eq!(storage.0.lock().unwrap().published.len(), 1);
    assert_eq!(
        handle.list_offline_tracks().await.unwrap()[0].local_path,
        original.local_path
    );
}

#[tokio::test]
async fn audio_budget_does_not_rotate_automatic_downloads_or_displace_manual_pins() {
    let (_tmp, handle, storage) = setup().await;
    storage.0.lock().unwrap().destination = None;
    set_audio_limit(&handle, SONG_BYTES).await;
    let first = handle.run_auto_cache_rules(FLAC, true).await.unwrap();
    assert_eq!(first.len(), 1);
    assert!(handle
        .run_auto_cache_rules(FLAC, true)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(handle.clear_unpinned_cache().await.unwrap(), 0);
    assert_eq!(handle.cache_policy().await.unwrap().max_bytes, SONG_BYTES);
    assert_eq!(
        handle.list_offline_tracks().await.unwrap()[0].track_id,
        first[0]
    );

    let other = if first[0] == "trk-1" {
        "trk-2"
    } else {
        "trk-1"
    };
    let pin = FfiPinTarget::Track { id: other.into() };
    handle.pin(pin.clone()).await.unwrap();
    let saved = handle
        .download_track(other.into(), FLAC, false, None)
        .await
        .unwrap();
    assert!(saved.pinned);
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 1);
    set_audio_limit(&handle, 2 * SONG_BYTES).await;
    assert_eq!(
        handle.run_auto_cache_rules(FLAC, true).await.unwrap(),
        first
    );
    let previous = handle.cache_policy().await.unwrap();
    assert!(matches!(
        handle
            .set_cache_policy(FfiCachePolicy {
                max_bytes: 0,
                ..previous.clone()
            })
            .await,
        Err(FfiError::AudioStorageFull)
    ));
    assert_eq!(handle.cache_policy().await.unwrap(), previous);
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 2);
    set_audio_limit(&handle, SONG_BYTES).await;
    let stats = handle.cache_stats().await.unwrap();
    assert_eq!(stats.total_audio_bytes, SONG_BYTES);
    assert_eq!(stats.max_audio_bytes, SONG_BYTES);
    assert!(std::path::Path::new(&saved.local_path).exists());
    assert!(matches!(
        handle
            .download_track(first[0].clone(), FLAC, true, None)
            .await,
        Err(FfiError::AudioStorageFull)
    ));
    handle.unpin(pin).await.unwrap();
    set_audio_limit(&handle, 0).await;
    assert_eq!(handle.cache_stats().await.unwrap().total_audio_bytes, 0);
}

#[tokio::test]
async fn audio_budget_is_shared_across_concurrent_manual_saves() {
    let (tmp, handle, storage) = setup().await;
    storage.0.lock().unwrap().destination = None;
    set_audio_limit(&handle, SONG_BYTES).await;
    let (a, b) = tokio::join!(
        handle.download_track("trk-1".into(), FLAC, true, None),
        handle.download_track("trk-2".into(), FLAC, true, None)
    );
    assert!(matches!(
        (a, b),
        (Ok(_), Err(FfiError::AudioStorageFull)) | (Err(FfiError::AudioStorageFull), Ok(_))
    ));
    assert_eq!(
        handle.cache_stats().await.unwrap().total_audio_bytes,
        SONG_BYTES
    );
    assert_eq!(
        std::fs::read_dir(tmp.path().join("audio")).unwrap().count(),
        1
    );
}

#[tokio::test]
async fn audio_budget_rejects_chunked_overflow_and_releases_the_part() {
    use axum::body::{Body, Bytes};
    let requests = Arc::new(AtomicUsize::new(0));
    let calls = requests.clone();
    let app = Router::new().route(
        "/rest/download",
        get(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            async {
                let chunks = [b"fLaC", b"data"]
                    .map(|chunk| Ok::<_, std::io::Error>(Bytes::from_static(chunk)));
                Body::from_stream(futures::stream::iter(chunks))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tmp = TempDir::new().unwrap();
    let handle = SoulbeetCoreHandle::open(test_config(&tmp, Some(url), false))
        .await
        .unwrap();
    set_audio_limit(&handle, 7).await;
    assert!(matches!(
        handle
            .download_track("large".into(), FLAC, true, None)
            .await,
        Err(FfiError::AudioStorageFull)
    ));
    assert_eq!(
        std::fs::read_dir(tmp.path().join("audio")).unwrap().count(),
        0
    );
    assert!(handle.list_offline_tracks().await.unwrap().is_empty());
    set_audio_limit(&handle, 8).await;
    let saved = handle
        .download_track("fit".into(), FLAC, true, None)
        .await
        .unwrap();
    assert_eq!(saved.size_bytes, 8);
    assert!(handle
        .prefetch_queue(vec!["fit".into(), "next".into()], 0, FLAC, true)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn audio_budget_startup_keeps_manual_saves_after_disabling_automatic_downloads() {
    let (tmp, handle, storage) = setup().await;
    assert_eq!(
        handle.run_auto_cache_rules(FLAC, true).await.unwrap().len(),
        2
    );
    handle
        .pin(FfiPinTarget::Track { id: "trk-1".into() })
        .await
        .unwrap();
    drop(handle);

    let mut config = test_config(&tmp, None, true);
    config.cache_policy.auto_pin_drive_mix = false;
    config.cache_policy.auto_pin_starred = false;
    config.cache_policy.auto_pin_weekly_radar = false;
    config.cache_policy.auto_pin_active_seasonal = false;
    for _ in 0..2 {
        let reopened = SoulbeetCoreHandle::open(config.clone()).await.unwrap();
        reopened.set_shared_audio_storage(Box::new(storage.clone()));
        reopened.enforce_cache_budget().await.unwrap();
        assert_eq!(reopened.list_pinned_targets().await.unwrap().len(), 1);
        reopened.clear_unpinned_cache().await.unwrap();
        let kept = reopened.list_offline_tracks().await.unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].track_id, "trk-1");
        assert!(kept[0].pinned);
    }
}

#[tokio::test]
async fn audio_budget_charges_failed_replacement_cleanup_until_the_document_is_gone() {
    let (tmp, handle, storage) = setup().await;
    let old = handle
        .download_track("trk-1".into(), FLAC, true, None)
        .await
        .unwrap();
    storage.0.lock().unwrap().refused_removals_left = 1;
    let current = handle
        .download_track("trk-1".into(), FLAC, true, None)
        .await
        .unwrap();
    assert_ne!(old.local_path, current.local_path);
    assert_eq!(
        handle.cache_stats().await.unwrap().total_audio_bytes,
        2 * SONG_BYTES
    );
    drop(handle);
    let reopened = SoulbeetCoreHandle::open(test_config(&tmp, None, true))
        .await
        .unwrap();
    reopened.set_shared_audio_storage(Box::new(storage.clone()));
    let mut limit = reopened.cache_policy().await.unwrap();
    limit.max_bytes = SONG_BYTES;
    assert!(matches!(
        reopened.set_cache_policy(limit.clone()).await,
        Err(FfiError::AudioStorageFull)
    ));
    storage.0.lock().unwrap().files.remove(&old.local_path);
    reopened.set_cache_policy(limit).await.unwrap();
    assert_eq!(
        reopened.cache_stats().await.unwrap().total_audio_bytes,
        SONG_BYTES
    );
    assert_eq!(
        reopened.list_offline_tracks().await.unwrap()[0].local_path,
        current.local_path
    );
}

#[tokio::test]
async fn audio_budget_shares_staging_space_between_parallel_document_saves() {
    let (_tmp, handle, storage) = setup().await;
    set_audio_limit(&handle, 3 * SONG_BYTES).await;
    let (a, b) = tokio::join!(
        handle.download_track("trk-1".into(), FLAC, true, None),
        handle.download_track("trk-2".into(), FLAC, true, None)
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(storage.0.lock().unwrap().files.len(), 2);
    assert_eq!(
        handle.cache_stats().await.unwrap().total_audio_bytes,
        2 * SONG_BYTES
    );
}
