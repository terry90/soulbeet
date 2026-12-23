use std::sync::Arc;

use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::client::ClientBootstrap;
use tokio::sync::Mutex;
use ui::PlayerContext;

use super::{verify_desktop_config, AccountTasks, DesktopConfig, DesktopStudio, SyncUiStatus};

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

/// Whether songs of this account are on this computer already.
async fn songs_are_known(core: &SoulbeetCore) -> bool {
    core.library_stats().await.is_ok_and(|stats| stats.track_count > 0)
}

/// The server knew no Navidrome account of the listener when it was last asked.
fn is_unlinked(bootstrap: Option<&ClientBootstrap>) -> bool {
    bootstrap.is_some_and(|boot| boot.navidrome.is_none())
}

/// Asks the server for the account again. True when it was linked to Navidrome meanwhile.
async fn linked_meanwhile(
    config: &DesktopConfig,
    mut bootstrap: Signal<Option<ClientBootstrap>>,
    asking: &Mutex<()>,
    current: impl Fn() -> bool,
) -> bool {
    // Every return of the window asks, and a slow server is still busy with the last one.
    let Ok(_open) = asking.try_lock() else {
        return false;
    };
    let Ok(Some(boot)) = verify_desktop_config(config).await else {
        return false;
    };
    if !current() {
        return false;
    }
    let linked = !is_unlinked(Some(&boot));
    bootstrap.set(Some(boot));
    linked
}

/// Held while the server is asked for the account.
static ASKING: Mutex<()> = Mutex::const_new(());

impl DesktopStudio {
    /// Reads the library and brings the page up to date without a notice.
    pub(super) async fn sync_in_silence(
        &mut self,
        core: &Arc<SoulbeetCore>,
        player: PlayerContext,
        current: impl Fn() -> bool,
    ) {
        if sync_silently(core, self.sync_status, current).await {
            self.adopt_history(core);
            self.sync_locale_from_core(core, Some(player));
            self.refresh_cache_and_playlists().await;
            self.bump_library();
            self.refresh_pinned_downloads(core.clone(), None);
        }
    }

    /// Reads a library nobody asked to read now. A listener with songs hears nothing of it, and
    /// without songs Home shows how it goes.
    pub(super) fn read_library(&self, player: PlayerContext) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let mut studio = *self;
        AccountTasks::run(self.account_tasks, async move {
            let known = songs_are_known(&core).await;
            let here = studio;
            let current = || here.is_online_with(&core);
            if !current() {
                return;
            }
            if known {
                studio.sync_in_silence(&core, player, current).await;
            } else {
                studio.sync_now(false);
            }
        });
    }

    fn is_online_with(&self, core: &Arc<SoulbeetCore>) -> bool {
        self.is_current_core(core) && !core.is_offline_only()
    }

    /// The account is linked on the website, so the app asks again when the listener comes back.
    pub(super) fn check_link(&self, player: PlayerContext) {
        let Some(core) = self.core.peek().clone().filter(|core| !core.is_offline_only()) else {
            return;
        };
        if !is_unlinked(self.bootstrap.peek().as_ref()) {
            return;
        }
        let studio = *self;
        let config = self.config.peek().clone();
        AccountTasks::run(self.account_tasks, async move {
            let current = || studio.is_online_with(&core);
            if linked_meanwhile(&config, studio.bootstrap, &ASKING, current).await {
                studio.read_library(player);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::{CachePolicy, ClientConfig, DevicePlatform, NavidromeCredentials};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const EMPTY_LIBRARY: &str = r#"{"subsonic-response":{"status":"ok","artists":{},"albumList2":{},"playlists":{},"starred2":{},"genres":{},"searchResult3":{}}}"#;

    async fn server(body: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0u8; 4096]).await;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        base
    }

    async fn core_in(dir: &tempfile::TempDir) -> SoulbeetCore {
        SoulbeetCore::init(ClientConfig {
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
        .unwrap()
    }

    #[tokio::test]
    async fn only_a_successful_silent_sync_of_the_same_account_removes_the_shown_failure() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_in(&dir).await;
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
            base_url: server(EMPTY_LIBRARY.into()).await,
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

    /// The answer about an account, linked to Navidrome or not.
    async fn server_with(linked: bool) -> DesktopConfig {
        let navidrome = linked.then(|| {
            serde_json::json!({
                "base_url": "/api/navidrome-proxy", "username": "listener", "subsonic_salt": "",
                "subsonic_token": "", "api_version": "1.16.1", "client_name": "Soulbeet"
            })
        });
        let account = serde_json::json!({
            "user_id": "one", "username": "listener", "is_admin": false, "navidrome": navidrome,
            "capabilities": {
                "acquire_and_play": true, "connect_ws": true, "lyrics_fetch": false,
                "discovery": false, "multi_listener_guard": true
            },
            "promote_threshold": 4, "auto_delete_enabled": false, "discovery_enabled": false
        });
        DesktopConfig {
            soulbeet_base_url: Some(server(account.to_string()).await),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn an_account_linked_on_the_website_is_noticed_when_the_listener_comes_back() {
        let dom = VirtualDom::new(|| rsx! {});
        let bootstrap = dom.in_scope(ScopeId::ROOT, || Signal::new(None));
        let unlinked = || is_unlinked(bootstrap.peek().as_ref());
        let asking = Mutex::new(());
        assert!(!unlinked(), "the server has not said it yet");

        let before = server_with(false).await;
        assert!(!linked_meanwhile(&before, bootstrap, &asking, || true).await);
        assert!(unlinked());
        let after = server_with(true).await;
        assert!(!linked_meanwhile(&after, bootstrap, &asking, || false).await, "another account is open");
        assert!(unlinked());
        assert!(linked_meanwhile(&after, bootstrap, &asking, || true).await);
        assert!(!unlinked());

        let gone = DesktopConfig {
            soulbeet_base_url: Some("http://127.0.0.1:9".into()),
            ..Default::default()
        };
        assert!(!linked_meanwhile(&gone, bootstrap, &asking, || true).await);
        assert!(!unlinked(), "no answer changes nothing");
    }

    #[tokio::test]
    async fn a_window_that_returns_again_sends_no_second_question_while_one_is_open() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = DesktopConfig {
            soulbeet_base_url: Some(format!("http://{}", listener.local_addr().unwrap())),
            ..Default::default()
        };
        let dom = VirtualDom::new(|| rsx! {});
        let bootstrap = dom.in_scope(ScopeId::ROOT, || Signal::new(None));
        let asking = Mutex::new(());
        let ask = || linked_meanwhile(&config, bootstrap, &asking, || true);
        let server = async {
            let (first, _) = listener.accept().await.unwrap();
            let second = tokio::time::timeout(std::time::Duration::from_millis(500), listener.accept());
            let second = second.await.is_ok();
            drop(first);
            second
        };
        let returns = async {
            tokio::join!(ask(), async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                tokio::time::timeout(std::time::Duration::from_secs(2), ask()).await
            })
        };
        let (second, _) = tokio::join!(server, returns);
        assert!(!second, "one question at a time");
        assert!(asking.try_lock().is_ok(), "the next return asks again");
    }

    #[tokio::test]
    async fn only_a_listener_without_songs_hears_of_a_sync_nobody_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_in(&dir).await;
        assert!(!songs_are_known(&core).await);
        sqlx::query("INSERT INTO tracks (id, title, artist_name, album_name, updated_at) VALUES ('a', 'A', 'B', 'C', 1)")
            .execute(core.pool())
            .await
            .unwrap();
        assert!(songs_are_known(&core).await);
    }
}
