use std::sync::Arc;

use client_core::error::{CoreError, CoreResult};
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::client::ClientBootstrap;
use shared::failure::is_from_a_proxy;
use tokio::sync::Mutex;
use ui::PlayerContext;

use super::{verify_desktop_config, AccountTasks, DesktopConfig, DesktopStudio, SyncUiStatus};

/// Why a sync did not finish, as far as its listener can do something about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncProblem {
    Unreachable,
    SignedOut,
    NavidromeRefused,
    OwnFiles,
    Unknown,
}

impl SyncProblem {
    pub(super) fn of(error: &CoreError) -> Self {
        match error {
            CoreError::Http(error) if error.is_decode() => Self::Unknown,
            CoreError::Http(_) | CoreError::Offline(_) => Self::Unreachable,
            CoreError::ServerHttp { status: 401, .. } => Self::SignedOut,
            CoreError::ServerHttp { status, .. } if is_from_a_proxy(*status) => Self::Unreachable,
            CoreError::Subsonic { code: 40, .. } => Self::NavidromeRefused,
            CoreError::Db(_) | CoreError::Migrate(_) | CoreError::Io(_) => Self::OwnFiles,
            _ => Self::Unknown,
        }
    }

    /// The reason, with what helps.
    pub fn text(self, t: ui::Translator) -> &'static str {
        match self {
            Self::Unreachable => t.errors_server_unreachable(),
            Self::SignedOut => t.errors_session_expired(),
            Self::NavidromeRefused => t.errors_code_navidrome_auth_failed(),
            Self::OwnFiles => t.auth_local_files_failed(),
            Self::Unknown => t.errors_try_again(),
        }
    }
}

impl DesktopStudio {
    /// Syncs the library of `core` without a notice, unless its account signs out before. True
    /// when it succeeded and the account is still the one that is open.
    pub(super) async fn sync_silently(&self, core: &Arc<SoulbeetCore>) -> bool {
        matches!(self.sync_quietly(core).await, Ok(true))
    }

    /// The same with why it failed. False when its account is not the one that is open.
    pub(super) async fn sync_quietly(&self, core: &Arc<SoulbeetCore>) -> CoreResult<bool> {
        let studio = *self;
        let is_open = || studio.is_current_core(core) && !core.is_offline_only();
        if !is_open() {
            return Ok(false);
        }
        sync_quietly(core, self.account_tasks, self.sync_status, is_open).await
    }
}

/// On success it counts like any other sync, and removes the failure an earlier one left on the page.
async fn sync_quietly(
    core: &SoulbeetCore,
    account: Signal<AccountTasks>,
    mut status: Signal<SyncUiStatus>,
    is_open: impl Fn() -> bool,
) -> CoreResult<bool> {
    let sync = Box::pin(core.sync_now(false));
    let Some(synced) = AccountTasks::while_signed_in(account, sync).await else {
        return Ok(false);
    };
    if let Err(error) = &synced {
        tracing::warn!("A silent sync did not finish ({})", error.kind());
    }
    synced?;
    if !is_open() {
        return Ok(false);
    }
    let mut status = status.write();
    status.problem = None;
    status.last_sync_unix = Some(chrono::Utc::now().timestamp());
    Ok(true)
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
        if self.sync_silently(core).await && current() {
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
    async fn a_failed_sync_is_forgotten_once_a_silent_one_of_the_same_account_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_in(&dir).await;
        let failed = core.sync_now(false).await.unwrap_err();
        let problem = Some(SyncProblem::of(&failed));
        let dom = VirtualDom::new(|| rsx! {});
        let status = dom.in_scope(ScopeId::ROOT, || {
            Signal::new(SyncUiStatus {
                problem,
                ..Default::default()
            })
        });
        let account = dom.in_scope(ScopeId::ROOT, || Signal::new(AccountTasks::default()));
        let shown = || status.peek().problem;
        let synced = || status.peek().last_sync_unix.is_some();

        assert!(
            sync_quietly(&core, account, status, || true).await.is_err(),
            "no Navidrome yet"
        );
        assert_eq!(shown(), problem);

        core.set_navidrome_credentials(NavidromeCredentials {
            base_url: server(EMPTY_LIBRARY.into()).await,
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "token".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        })
        .await;
        assert!(
            matches!(sync_quietly(&core, account, status, || false).await, Ok(false)),
            "another account is open"
        );
        assert_eq!(shown(), problem);
        assert!(!synced());

        assert!(matches!(
            sync_quietly(&core, account, status, || true).await,
            Ok(true)
        ));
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

    #[tokio::test]
    async fn a_silent_sync_goes_no_further_than_its_account() {
        let dom = VirtualDom::new(|| rsx! {});
        let account = dom.in_scope(ScopeId::ROOT, || Signal::new(AccountTasks::default()));
        let went_on = std::cell::Cell::new(false);
        let (started, has_started) = tokio::sync::oneshot::channel();
        let (server, answer) = tokio::sync::oneshot::channel::<()>();
        let sync = AccountTasks::while_signed_in(account, async {
            started.send(()).unwrap();
            let _ = answer.await;
            went_on.set(true);
        });
        let sign_out = async {
            has_started.await.unwrap();
            account.peek().invalidate();
            tokio::task::yield_now().await;
            // The answer comes for the account that is gone.
            let _ = server.send(());
        };
        let (synced, ()) = tokio::join!(sync, sign_out);
        assert_eq!(synced, None);
        assert!(!went_on.get());

        let next = AccountTasks::while_signed_in(account, async { 7 }).await;
        assert_eq!(next, Some(7), "the next account syncs as before");
    }

    #[test]
    fn a_failed_sync_is_told_in_words_a_listener_can_use() {
        let db = CoreError::Db(sqlx::Error::PoolTimedOut);
        let server = |status| CoreError::ServerHttp {
            status,
            body: "panicked at src/main.rs".into(),
        };
        let navidrome = |code| CoreError::Subsonic {
            code,
            message: "Wrong username or password".into(),
        };
        for (error, problem) in [
            (db, SyncProblem::OwnFiles),
            (server(401), SyncProblem::SignedOut),
            (server(502), SyncProblem::Unreachable),
            (server(524), SyncProblem::Unreachable),
            (server(500), SyncProblem::Unknown),
            (navidrome(40), SyncProblem::NavidromeRefused),
            (navidrome(0), SyncProblem::Unknown),
            (
                CoreError::Offline("song-1".into()),
                SyncProblem::Unreachable,
            ),
        ] {
            assert_eq!(SyncProblem::of(&error), problem);
            use ui::Locale::{De, En, Es, Fr, Ru};
            for locale in [En, De, Fr, Es, Ru] {
                let said = problem.text(ui::Translator(locale));
                assert!(!said.contains(&error.to_string()), "{said}");
                assert!(!said.contains(|c: char| c.is_ascii_digit()), "{said}");
            }
        }
    }
}
