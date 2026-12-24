use super::*;

async fn read_whole(core: &SoulbeetCore) -> bool {
    core.library_stats().await.unwrap().read_whole
}

#[tokio::test]
async fn a_library_without_songs_counts_as_read_only_after_a_whole_sync() {
    let dir = TempDir::new().unwrap();
    let mut config = test_config(&dir, Some("http://127.0.0.1:9".into()), 10_000_000);
    config.soulbeet_base_url = None;
    let core = SoulbeetCore::init(config).await.unwrap();
    assert_eq!(core.library_stats().await.unwrap().track_count, 0);
    assert!(!read_whole(&core).await, "nothing was asked yet");

    assert!(core.sync_now(true).await.is_err());
    assert!(!read_whole(&core).await, "the server did not answer");

    let base = start_stub_server(Arc::new(StubState::default())).await;
    let config = test_config(&dir, Some(base), 10_000_000);
    core.set_navidrome_credentials(config.navidrome.unwrap()).await;
    core.sync_now(false).await.unwrap();
    assert!(read_whole(&core).await);
}

#[tokio::test]
async fn the_library_knows_what_the_server_said_about_navidrome() {
    let dir = TempDir::new().unwrap();
    let state = Arc::new(StubState::default());
    let base = start_stub_server(state.clone()).await;
    let core = SoulbeetCore::init(test_config(&dir, Some(base), 10_000_000)).await.unwrap();
    let link = async || core.library_stats().await.unwrap().navidrome;
    assert_eq!(link().await, None);

    core.fetch_bootstrap().await.unwrap();
    assert_eq!(link().await, Some(NavidromeLink::Linked));

    state.bootstrap_returns_no_navidrome.store(true, Ordering::SeqCst);
    core.fetch_bootstrap().await.unwrap();
    assert_eq!(link().await, Some(NavidromeLink::NotLinked));

    state.no_navidrome_at_all.store(true, Ordering::SeqCst);
    core.fetch_bootstrap().await.unwrap();
    assert_eq!(link().await, Some(NavidromeLink::NotSetUp));
}
