use client_core::SoulbeetCore;
use dioxus::prelude::*;

use super::SyncUiStatus;

/// Syncs without a notice. On success it counts like any other sync and removes the failure an
/// earlier one left on the page.
/// True when it succeeded and `current` still holds.
pub(super) async fn sync_silently(
    core: &SoulbeetCore,
    mut status: Signal<SyncUiStatus>,
    current: impl Fn() -> bool,
) -> bool {
    if core.sync_now(false).await.is_err() || !current() {
        return false;
    }
    let mut status = status.write();
    status.last_error = None;
    status.last_sync_unix = Some(chrono::Utc::now().timestamp());
    true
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
        let synced = || status.peek().last_sync_unix.is_some();

        assert!(!sync_silently(&core, status, || true).await, "no Navidrome yet");
        assert_eq!(shown().as_deref(), Some("database is locked"));

        core.set_navidrome_credentials(NavidromeCredentials {
            base_url: empty_navidrome().await,
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "token".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })
        .await;
        assert!(!sync_silently(&core, status, || false).await, "another account is open");
        assert_eq!(shown().as_deref(), Some("database is locked"));
        assert!(!synced());

        assert!(sync_silently(&core, status, || true).await);
        assert_eq!(shown(), None);
        assert!(synced());
    }
}
