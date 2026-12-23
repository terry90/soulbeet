use std::future::Future;

use client_core::SoulbeetCore;
use dioxus::prelude::*;

use super::SyncUiStatus;

/// Syncs without a notice. If that worked and `current` still holds, the failure an earlier sync
/// left on the page goes, `show` brings what is new and `tell` says what the server can tell again.
pub(super) async fn sync_silently(
    core: &SoulbeetCore,
    mut status: Signal<SyncUiStatus>,
    current: impl Fn() -> bool,
    show: impl Future<Output = ()>,
    tell: impl Future<Output = ()>,
) {
    if core.sync_now(false).await.is_err() || !current() {
        return;
    }
    if status.peek().last_error.is_some() {
        status.write().last_error = None;
    }
    show.await;
    tell.await;
}

/// The server answers for the first time. Whether it was away for the sync at the start, or `None`
/// as long as that one still runs.
pub(super) fn missed_the_start(status: &SyncUiStatus) -> Option<bool> {
    (!status.syncing).then_some(status.last_error.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::{CachePolicy, ClientConfig, DevicePlatform, NavidromeCredentials};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const EMPTY_LIBRARY: &str = r#"{"subsonic-response":{"status":"ok","artists":{},"albumList2":{},"playlists":{},"starred2":{},"genres":{},"searchResult3":{}}}"#;

    async fn empty_navidrome() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0u8; 4096]).await;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{EMPTY_LIBRARY}",
                    EMPTY_LIBRARY.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        base
    }

    #[tokio::test]
    async fn only_a_successful_silent_sync_of_the_same_account_removes_the_shown_failure() {
        let dir = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: None,
            soulbeet_auth: None,
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        })
        .await
        .unwrap();
        let dom = VirtualDom::new(|| rsx! {});
        let status = dom.in_scope(ScopeId::ROOT, || {
            Signal::new(SyncUiStatus {
                last_error: Some("database is locked".into()),
                ..Default::default()
            })
        });
        let shown = || status.peek().last_error.clone();
        let steps = &std::cell::RefCell::new(Vec::new());
        let sync = |current: bool| {
            let step = |name| async move { steps.borrow_mut().push(name) };
            sync_silently(&core, status, move || current, step("show"), step("tell"))
        };

        sync(true).await;
        assert_eq!(shown().as_deref(), Some("database is locked"), "no Navidrome yet");

        core.set_navidrome_credentials(NavidromeCredentials {
            base_url: empty_navidrome().await,
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "token".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })
        .await;
        sync(false).await;
        assert_eq!(shown().as_deref(), Some("database is locked"), "another account is open");
        assert!(steps.borrow().is_empty());

        sync(true).await;
        assert_eq!(shown(), None);
        assert_eq!(*steps.borrow(), ["show", "tell"]);
    }

    #[test]
    fn the_first_answer_asks_for_a_sync_only_if_the_one_at_the_start_failed() {
        let status = |syncing, failure: Option<&str>| SyncUiStatus {
            syncing,
            last_error: failure.map(Into::into),
            ..Default::default()
        };
        assert_eq!(missed_the_start(&status(true, None)), None);
        assert_eq!(missed_the_start(&status(false, None)), Some(false));
        assert_eq!(missed_the_start(&status(false, Some("offline"))), Some(true));
    }
}
