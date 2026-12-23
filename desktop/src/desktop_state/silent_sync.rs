use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::client::ClientBootstrap;

use super::{bootstrap_credentials, verify_desktop_config, DesktopConfig, SyncUiStatus};

/// Asks Soulbeet about the account again, so that a page knows whether a music server is linked
/// also after a start without a connection. What was known stays when there is no answer.
pub(super) async fn ask_about_account(
    core: &SoulbeetCore,
    config: &DesktopConfig,
    mut account: Signal<Option<ClientBootstrap>>,
    current: impl Fn() -> bool,
) {
    let Ok(Some(answer)) = verify_desktop_config(config).await else {
        return;
    };
    if !current() {
        return;
    }
    if let Some(music) = &answer.navidrome {
        core.set_navidrome_credentials(bootstrap_credentials(music)).await;
    }
    account.set(Some(answer));
}

/// Syncs without a notice and, on success, removes the failure an earlier sync left on the page.
/// True when it succeeded and `current` still holds.
pub(super) async fn sync_silently(
    core: &SoulbeetCore,
    config: &DesktopConfig,
    account: Signal<Option<ClientBootstrap>>,
    mut status: Signal<SyncUiStatus>,
    current: impl Fn() -> bool,
) -> bool {
    ask_about_account(core, config, account, &current).await;
    if core.sync_now(false).await.is_err() || !current() {
        return false;
    }
    if status.peek().last_error.is_some() {
        status.write().last_error = None;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::{CachePolicy, ClientConfig, DevicePlatform, NavidromeCredentials};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const ACCOUNT: &str = r#"{"user_id":"1","username":"alice","is_admin":false,
        "navidrome":{"base_url":"MUSIC","username":"alice","subsonic_salt":"salt","subsonic_token":"token",
            "api_version":"1.16.1","client_name":"Soulbeet","server_version":null},
        "capabilities":{"acquire_and_play":false,"connect_ws":false,"lyrics_fetch":false,"discovery":false,
            "multi_listener_guard":false,"sonic_analysis":false},
        "promote_threshold":3,"auto_delete_enabled":false,"discovery_enabled":false}"#;
    const EMPTY_LIBRARY: &str = r#"{"subsonic-response":{"status":"ok","artists":{},"albumList2":{},"playlists":{},"starred2":{},"genres":{},"searchResult3":{}}}"#;

    async fn empty_navidrome() -> String {
        let (base, answers) = soulbeet_with_an_empty_library().await;
        answers.store(true, Ordering::SeqCst);
        base
    }

    /// Hangs up until the switch it gives is on. Its music server is the same one.
    async fn soulbeet_with_an_empty_library() -> (String, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let answers = Arc::new(AtomicBool::new(false));
        let (is_there, music) = (answers.clone(), base.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = [0u8; 4096];
                let read = socket.read(&mut request).await.unwrap_or_default();
                if !is_there.load(Ordering::SeqCst) {
                    continue;
                }
                let is_account = request[..read].starts_with(b"GET /api/client/bootstrap");
                let body = if is_account { ACCOUNT.replace("MUSIC", &music) } else { EMPTY_LIBRARY.into() };
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (base, answers)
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
        let account = dom.in_scope(ScopeId::ROOT, || Signal::new(None));
        let shown = || status.peek().last_error.clone();
        let config = DesktopConfig::default();

        assert!(!sync_silently(&core, &config, account, status, || true).await, "no Navidrome yet");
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
        assert!(
            !sync_silently(&core, &config, account, status, || false).await,
            "another account is open"
        );
        assert_eq!(shown().as_deref(), Some("database is locked"));

        assert!(sync_silently(&core, &config, account, status, || true).await);
        assert_eq!(shown(), None);
    }

    #[tokio::test]
    async fn after_a_start_without_a_connection_retry_learns_that_there_are_no_favorites() {
        let (base, answers) = soulbeet_with_an_empty_library().await;
        let dir = tempfile::tempdir().unwrap();
        let config = DesktopConfig {
            soulbeet_base_url: Some(base.clone()),
            auth_token: Some("session".into()),
            db_path: Some(dir.path().join("client.db")),
            cache_dir: Some(dir.path().join("audio")),
            cover_art_dir: Some(dir.path().join("covers")),
            ..Default::default()
        };
        let core = SoulbeetCore::init(config.to_client_config()).await.unwrap();
        let dom = VirtualDom::new(|| rsx! {});
        let (account, status) = dom.in_scope(ScopeId::ROOT, || {
            (Signal::new(None), Signal::new(SyncUiStatus::default()))
        });
        let page = || async {
            let linked = account.peek().as_ref().map(|answer: &ClientBootstrap| answer.navidrome.is_some());
            let known = core.has_synced().await.unwrap();
            assert!(core.list_starred_tracks().await.unwrap().is_empty());
            ui::NoFavorites::why(linked, false, known, false, false)
        };
        assert!(!sync_silently(&core, &config, account, status, || true).await);
        assert_eq!(page().await, ui::NoFavorites::Loading);

        answers.store(true, Ordering::SeqCst);
        assert!(sync_silently(&core, &config, account, status, || true).await);
        assert_eq!(page().await, ui::NoFavorites::None);
        // The server that is away again has not unlinked anything.
        answers.store(false, Ordering::SeqCst);
        ask_about_account(&core, &config, account, || true).await;
        assert_eq!(page().await, ui::NoFavorites::None);
    }
}
