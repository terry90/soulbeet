//! Offline only. The saved setting is the truth, and only the listener's wish changes it, never a
//! connection.

use std::time::Duration;

use client_core::error::CoreError;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{AcquireStageBadge, OfflineShown, PlayerCommand, PlayerContext, StudioNavSection, Translator};

use super::{spawn_studio_task, DesktopStudio, RemoteAlbumDownloadState};

const SERVER_ANSWER: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OfflineStep {
    /// The saved setting says everything.
    #[default]
    Settled,
    /// Saved as off, and the server has not answered yet.
    GoingOnline,
    /// The setting could not be saved. Library says so beside the switch.
    NotSaved,
}

/// What ends on this computer when the mode goes on. The listener agrees to it first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OfflineQuestion {
    /// The device that is controlled from here, or that the music is moving to or from.
    pub device: Option<String>,
    /// The server has taken a request and carries on without this app.
    pub requested: bool,
    /// A request is on its way and the server has not answered yet.
    pub unanswered: bool,
    /// Copies for this computer that are still loading. Never a question of their own.
    pub copying: bool,
}

impl OfflineQuestion {
    fn needed(self) -> Option<Self> {
        (self.device.is_some() || self.requested || self.unanswered).then_some(self)
    }

    pub fn words(&self, t: Translator) -> String {
        let mut lines = vec![t.modal_offline_ask().to_string()];
        if let Some(device) = &self.device {
            lines.push(t.modal_offline_ask_device(device));
        }
        if self.requested {
            lines.push(t.modal_offline_ask_requested().into());
        }
        if self.unanswered {
            lines.push(t.modal_offline_ask_unanswered().into());
        }
        if self.copying {
            lines.push(t.modal_offline_ask_copying().into());
        }
        lines.join(" ")
    }
}

#[derive(Debug, PartialEq)]
enum Wish {
    /// It is like that already, or the listener is asked first.
    Nothing,
    NotSaved,
    Saved,
}

#[derive(Clone, Copy, PartialEq)]
pub struct OfflineMode {
    step: Signal<OfflineStep>,
    question: Signal<Option<OfflineQuestion>>,
    latest: Signal<u64>,
}

/// For a component that lives as long as the player.
pub fn use_offline_mode() -> OfflineMode {
    use_hook(OfflineMode::new)
}

impl OfflineMode {
    fn new() -> Self {
        Self {
            step: Signal::new(OfflineStep::default()),
            question: Signal::new(None),
            latest: Signal::new(0),
        }
    }

    pub fn step(&self) -> OfflineStep {
        *self.step.read()
    }

    /// The mode as the pages show it.
    pub fn shown(&self, offline_only: bool) -> OfflineShown {
        match self.step() {
            OfflineStep::GoingOnline => OfflineShown::GoingOnline,
            _ if offline_only => OfflineShown::On,
            _ => OfflineShown::Online,
        }
    }

    pub fn question(&self) -> Option<OfflineQuestion> {
        self.question.read().clone()
    }

    pub fn has_question(&self) -> bool {
        self.question.peek().is_some()
    }

    pub fn close_question(&self) {
        let mut question = self.question;
        if question.peek().is_some() {
            question.set(None);
        }
    }

    pub fn forget_failure(&self) {
        if *self.step.peek() == OfflineStep::NotSaved {
            self.show(OfflineStep::Settled);
        }
    }

    /// Another account uses the app from now on.
    pub fn reset(&self) {
        self.begin();
        self.close_question();
        self.show(OfflineStep::Settled);
    }

    fn show(&self, step: OfflineStep) {
        let mut shown = self.step;
        if *shown.peek() != step {
            shown.set(step);
        }
    }

    /// Whatever an older wish still waits for has nothing to say any more.
    fn begin(&self) -> u64 {
        let mut latest = self.latest;
        let wish = *latest.peek() + 1;
        latest.set(wish);
        wish
    }

    /// The same wish once more changes nothing, so a second press never turns it around.
    fn take(
        &self,
        saved: bool,
        on: bool,
        ask: Option<OfflineQuestion>,
        save: impl FnOnce(bool) -> Result<(), String>,
    ) -> Wish {
        if saved == on {
            self.close_question();
            self.forget_failure();
            return Wish::Nothing;
        }
        let mut question = self.question;
        if let Some(ask) = ask.filter(|_| on) {
            question.set(Some(ask));
            return Wish::Nothing;
        }
        self.close_question();
        self.begin();
        if let Err(err) = save(on) {
            tracing::warn!("Offline only was not saved: {err}");
            self.show(OfflineStep::NotSaved);
            return Wish::NotSaved;
        }
        self.show(if on { OfflineStep::Settled } else { OfflineStep::GoingOnline });
        Wish::Saved
    }

    /// Whether `wish` is still the latest one, whose answer may be shown.
    fn arrive(&self, wish: u64) -> bool {
        let latest = *self.latest.peek() == wish;
        if latest {
            self.show(OfflineStep::Settled);
        }
        latest
    }
}

/// Whether the server answers. `None` when that says nothing about the connection.
async fn server_answers(core: &SoulbeetCore, patience: Duration) -> Option<bool> {
    match tokio::time::timeout(patience, core.fetch_bootstrap()).await {
        Ok(Ok(bootstrap)) => bootstrap.map(|_| true),
        // It answered, and signing in again has a place of its own.
        Ok(Err(CoreError::ServerHttp { status, .. })) if (400..500).contains(&status) => None,
        Ok(Err(CoreError::NotConfigured(_))) => None,
        _ => Some(false),
    }
}

impl DesktopStudio {
    /// The one way to turn Offline only on or off.
    pub fn set_offline_only(&mut self, player: PlayerContext, on: bool) {
        let ask = self.offline_question();
        self.wish_offline_only(player, on, ask);
    }

    /// The listener has read what ends and wants the mode.
    pub fn agree_to_offline_only(&mut self, player: PlayerContext) {
        self.wish_offline_only(player, true, None);
    }

    fn wish_offline_only(&mut self, player: PlayerContext, on: bool, ask: Option<OfflineQuestion>) {
        let config = self.config;
        let saved = config.peek().offline_only;
        let wish = self.offline.take(saved, on, ask, |on| {
            let mut next = config.peek().clone();
            next.offline_only = on;
            next.save_to_disk()
        });
        match wish {
            Wish::Nothing => {}
            Wish::NotSaved => {
                if *self.active_section.peek() != StudioNavSection::Library {
                    let t = ui::i18n::active_translator();
                    self.notices.show(t.modal_offline_not_saved().into());
                }
            }
            Wish::Saved => {
                self.apply_local_player_command(player, PlayerCommand::SetOfflineOnly(on));
                if !on {
                    self.ask_the_server();
                }
            }
        }
    }

    fn ask_the_server(&mut self) {
        let offline = self.offline;
        let wish = *offline.latest.peek();
        let Some(core) = self.core.peek().clone() else {
            offline.show(OfflineStep::Settled);
            return;
        };
        let notices = self.notices;
        spawn_studio_task(offline.step, async move {
            let answered = server_answers(&core, SERVER_ANSWER).await;
            if !offline.arrive(wish) {
                return;
            }
            let t = ui::i18n::active_translator();
            match answered {
                Some(true) => notices.show(t.modal_offline_back_online().into()),
                Some(false) => notices.show(t.errors_server_unreachable().into()),
                None => {}
            }
        });
    }

    fn offline_question(&self) -> Option<OfflineQuestion> {
        let controlled = self.controlled_device_id.peek().clone().map(|id| {
            let devices = self.connect_devices.peek();
            let there = devices.iter().find(|device| device.device_id == id);
            there.map(|device| device.name.clone()).unwrap_or(id)
        });
        let moving = || self.device_moves.peek().and_then(|music| music.to.or(music.from));
        let taken = self.active_acquire_requests.peek();
        let unanswered_song = self.acquiring_tracks.peek().iter().any(|(row, badge)| {
            matches!(badge, AcquireStageBadge::Acquiring { .. })
                && !taken.values().any(|request| request.row_key == *row)
        });
        let unanswered_album = self
            .downloading_albums
            .peek()
            .values()
            .any(|album| *album == RemoteAlbumDownloadState::Downloading);
        OfflineQuestion {
            device: controlled.or_else(|| moving().map(|end| end.name)),
            requested: !taken.is_empty() || self.transfers_snapshot.peek().active_count > 0,
            unanswered: unanswered_song || unanswered_album,
            copying: self.pin_downloads.peek().is_loading(),
        }
        .needed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::{CachePolicy, ClientConfig, DevicePlatform};
    use std::cell::RefCell;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn with_mode(test: impl FnOnce(OfflineMode)) {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || test(OfflineMode::new()));
    }

    #[test]
    fn a_setting_that_is_not_saved_changes_nothing() {
        with_mode(|mode| {
            let wish = mode.take(false, true, None, |_| Err("disk full".into()));
            assert_eq!(wish, Wish::NotSaved);
            assert_eq!(*mode.step.peek(), OfflineStep::NotSaved);
            assert_eq!(mode.take(false, true, None, |_| Ok(())), Wish::Saved);
            assert_eq!(*mode.step.peek(), OfflineStep::Settled);

            assert_eq!(mode.take(true, false, None, |_| Err("disk full".into())), Wish::NotSaved);
            mode.forget_failure();
            assert_eq!(*mode.step.peek(), OfflineStep::Settled);
        });
    }

    #[test]
    fn ten_presses_on_go_online_are_one() {
        with_mode(|mode| {
            let written = RefCell::new(Vec::new());
            let mut saved = true;
            for _ in 0..10 {
                let wish = mode.take(saved, false, None, |on| {
                    written.borrow_mut().push(on);
                    Ok(())
                });
                if wish == Wish::Saved {
                    saved = false;
                }
                assert_eq!(*mode.step.peek(), OfflineStep::GoingOnline);
            }
            assert_eq!(*written.borrow(), [false]);
        });
    }

    #[test]
    fn an_older_answer_changes_nothing() {
        with_mode(|mode| {
            mode.take(true, false, None, |_| Ok(()));
            let first = *mode.latest.peek();
            mode.take(false, true, None, |_| Ok(()));
            mode.take(true, false, None, |_| Ok(()));
            assert!(!mode.arrive(first));
            assert_eq!(*mode.step.peek(), OfflineStep::GoingOnline);
            assert!(mode.arrive(*mode.latest.peek()));
            assert_eq!(*mode.step.peek(), OfflineStep::Settled);

            mode.take(true, false, None, |_| Ok(()));
            let signed_out = *mode.latest.peek();
            mode.reset();
            assert!(!mode.arrive(signed_out));
            assert_eq!(*mode.step.peek(), OfflineStep::Settled);
        });
    }

    #[test]
    fn it_asks_only_when_something_ends() {
        let copying = OfflineQuestion { copying: true, ..Default::default() };
        assert_eq!(copying.clone().needed(), None, "a copy is no question of its own");
        let kitchen = OfflineQuestion { device: Some("Kitchen".into()), ..copying };
        assert_eq!(kitchen.clone().needed(), Some(kitchen.clone()));
        assert_eq!(
            kitchen.words(Translator::default()),
            "Turn on Offline only? You’ll stop controlling Kitchen. Music that is still being \
             saved here stops and continues once you’re online again."
        );

        with_mode(|mode| {
            let wish = mode.take(false, true, Some(kitchen.clone()), |_| panic!("not agreed yet"));
            assert_eq!(wish, Wish::Nothing);
            assert_eq!(*mode.question.peek(), Some(kitchen.clone()));
            mode.close_question();
            assert_eq!(*mode.question.peek(), None);

            mode.take(false, true, Some(kitchen.clone()), |_| Ok(()));
            assert_eq!(mode.take(false, true, None, |_| Ok(())), Wish::Saved);
            assert_eq!(*mode.question.peek(), None);

            // Going online ends nothing.
            assert_eq!(mode.take(true, false, Some(kitchen), |_| Ok(())), Wish::Saved);
        });
    }

    async fn core(dir: &std::path::Path, server: Option<String>) -> SoulbeetCore {
        SoulbeetCore::init(ClientConfig {
            db_path: dir.join("client.db"),
            cache_dir: dir.join("audio"),
            cover_art_dir: dir.join("covers"),
            soulbeet_base_url: server,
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

    /// Answers every request with `status`, or never for `None`.
    async fn server(status: Option<&'static str>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0u8; 4096]).await;
                if let Some(status) = status {
                    let body = r#"{"user_id":"u","username":"alice","is_admin":false,"navidrome":null}"#;
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                }
                open.push(socket);
            }
        });
        base
    }

    #[tokio::test]
    async fn only_an_answer_of_the_server_counts_as_online() {
        let patience = Duration::from_millis(400);
        for (status, answered) in [
            (Some("200 OK"), Some(true)),
            (Some("503 Service Unavailable"), Some(false)),
            (Some("401 Unauthorized"), None),
            (None, Some(false)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let core = core(dir.path(), Some(server(status).await)).await;
            assert_eq!(server_answers(&core, patience).await, answered, "{status:?}");
        }
        let dir = tempfile::tempdir().unwrap();
        let alone = core(dir.path(), None).await;
        assert_eq!(server_answers(&alone, patience).await, None, "no Soulbeet server");
    }
}
