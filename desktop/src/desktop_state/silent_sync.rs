use std::sync::Arc;

use client_core::error::{CoreError, CoreResult};
use client_core::SoulbeetCore;
use dioxus::prelude::*;

use super::{AccountTasks, DesktopStudio, SyncUiStatus};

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
            // A proxy says this for a server that is not there.
            CoreError::ServerHttp {
                status: 502..=504, ..
            } => Self::Unreachable,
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

/// On success it removes the failure an earlier sync left on the page.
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
    if status.peek().problem.is_some() {
        status.write().problem = None;
    }
    Ok(true)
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
    async fn a_failed_sync_is_forgotten_once_a_silent_one_of_the_same_account_succeeds() {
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

        assert!(
            sync_quietly(&core, account, status, || true).await.is_err(),
            "no Navidrome yet"
        );
        assert_eq!(shown(), problem);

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
            matches!(sync_quietly(&core, account, status, || false).await, Ok(false)),
            "another account is open"
        );
        assert_eq!(shown(), problem);

        let synced = sync_quietly(&core, account, status, || true).await;
        assert!(matches!(synced, Ok(true)));
        assert_eq!(shown(), None);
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
