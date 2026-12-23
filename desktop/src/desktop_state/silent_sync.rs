use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::events::{DomainRevisions, StateDomain};

use super::SyncUiStatus;

/// Syncs without a notice and, on success, removes the failure an earlier sync left on the page.
/// True when it succeeded and `current` still holds.
pub(super) async fn sync_silently(
    core: &SoulbeetCore,
    mut status: Signal<SyncUiStatus>,
    current: impl Fn() -> bool,
) -> bool {
    if core.sync_now(false).await.is_err() || !current() {
        return false;
    }
    if status.peek().last_error.is_some() {
        status.write().last_error = None;
    }
    true
}

/// What this app has to load again after a gap in the live connection.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Missed {
    pub messages: bool,
    pub library: bool,
}

/// Takes what the server says it has once the live connection is up.
pub(super) fn missed(
    epoch: &mut Option<String>,
    applied: &mut DomainRevisions,
    server_epoch: String,
    revisions: DomainRevisions,
) -> Missed {
    if epoch.as_ref() != Some(&server_epoch) {
        // The list of messages is asked for at the start, maybe before the server could be reached.
        let library = epoch.replace(server_epoch).is_some();
        *applied = revisions;
        return Missed {
            messages: true,
            library,
        };
    }
    let newer = applied.advanced_domains(&revisions);
    applied.merge_max(revisions);
    Missed {
        messages: newer.contains(&StateDomain::Notifications),
        library: newer.iter().any(|domain| *domain != StateDomain::Notifications),
    }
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

    #[test]
    fn the_messages_are_asked_for_once_more_when_the_server_is_reached_after_the_start() {
        let (mut epoch, mut applied) = (None, DomainRevisions::default());
        let mut heard = |server: &str, newer: &[StateDomain]| {
            let mut revisions = applied;
            for domain in newer {
                revisions.set(*domain, revisions.get(*domain) + 1);
            }
            let missed = missed(&mut epoch, &mut applied, server.into(), revisions);
            (missed.messages, missed.library)
        };
        assert_eq!(heard("a", &[StateDomain::Playlists]), (true, false));
        assert_eq!(heard("a", &[]), (false, false));
        assert_eq!(heard("a", &[StateDomain::Notifications]), (true, false));
        assert_eq!(heard("a", &[StateDomain::Playlists]), (false, true));
        assert_eq!(heard("b", &[]), (true, true), "the server was started again");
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

        assert!(sync_silently(&core, status, || true).await);
        assert_eq!(shown(), None);
    }
}
