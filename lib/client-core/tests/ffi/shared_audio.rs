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
                if folder.denied {
                    -2
                } else {
                    folder.files.get(uri).map_or(-1, |bytes| bytes.len() as i64)
                }
            })
            .collect()
    }

    fn remove(&self, uri: String) -> bool {
        let mut folder = self.0.lock().unwrap();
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
    handle
        .set_cache_policy(FfiCachePolicy {
            max_bytes: 1,
            auto_pin_drive_mix: false,
            ..default_cache_policy()
        })
        .await
        .unwrap();
    handle.unpin(playlist).await.unwrap();
    assert_eq!(handle.core().list_offline_tracks().await.unwrap().len(), 2);
    storage.0.lock().unwrap().denied = false;
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 2);
    storage.0.lock().unwrap().refused_removals_left = 2;
    assert_eq!(handle.enforce_cache_budget().await.unwrap(), 0);
    assert_eq!(handle.list_offline_tracks().await.unwrap().len(), 2);
    assert_eq!(handle.enforce_cache_budget().await.unwrap(), 2);
    assert!(storage.0.lock().unwrap().files.is_empty());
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
    for id in handle.pending_manual_pin_tracks(pin.clone()).await.unwrap() {
        handle.download_track(id, FLAC, false, None).await.unwrap();
    }
    assert!(handle
        .pending_manual_pin_tracks(pin)
        .await
        .unwrap()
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
