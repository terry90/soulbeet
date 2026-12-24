//! From a press to what the lists, the player and the details show, with a server that refuses.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use client_core::db::{get_track, upsert_discovery_track};
use client_core::models::{
    CachePolicy, ClientConfig, DevicePlatform, LocalDiscoveryTrack, NavidromeCredentials,
    SoulbeetAuth,
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Semaphore};
use ui::{FloatingNotice, PlaybackStatus, PlayerState};

use super::*;
use crate::desktop_state::{
    handle_desktop_acquire_event, load_pending_discovery_tracks, load_tracks_for_playlist,
    use_studio, ActiveAcquireRequest, DesktopConfig, MiniOutcome,
};
use crate::media_controls::MediaControlsBridge;
use crate::waiting_removals::RemovalFile;

const PICK: &str = "pick-1";
const SONG: &str = "song-1";
const OWN: &str = "own-1";
const TITLE: &str = "Paper Lanterns";
const NOT_KEPT: &str = "Couldn’t keep “Paper Lanterns”: Something went wrong. Try again.";
const OWN_SONG: &str = r#"{"subsonic-response":{"status":"ok","song":{"id":"own-1","title":"Own Song"}}}"#;
const EMPTY_LIBRARY: &str = r#"{"subsonic-response":{"status":"ok","artists":{},"albumList2":{},"playlists":{},"starred2":{},"genres":{},"searchResult3":{}}}"#;

const CAROLS: &str = "carols";

/// What Soulbeet itself says when it will not do something.
const OWN_ERROR: &str = r#"{"message":"No","code":409,"data":{"ServerError":{"message":"No","code":409,"details":{"code":"navidrome_refused","stage":"library_check","message":"No","retry":"not_retryable"}}}}"#;

/// Soulbeet answers with 409 that its music server is silent.
const NAVIDROME_SILENT: u16 = 1409;
const SILENT_ERROR: &str = r#"{"message":"No","code":409,"data":{"ServerError":{"message":"No","code":409,"details":{"code":"navidrome_unreachable","stage":"library_check","message":"No","retry":"same_source_later"}}}}"#;

/// Answers every decision with the next status, and with 200 when none is left. 404 and 409 are
/// its own answers. Its music server lists no songs and knows the own one, without a rating.
#[derive(Clone)]
struct Server {
    answers: Arc<Mutex<VecDeque<u16>>>,
    /// The decisions it was asked for.
    asked: Arc<Mutex<Vec<String>>>,
    /// The check of a song named "slow" waits for the first and tells the second.
    slow_may_answer: Arc<Semaphore>,
    slow_answered: Arc<Semaphore>,
}

impl Server {
    async fn start(self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let server = self.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 4096];
                    let read = socket.read(&mut request).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..read]).to_string();
                    let slow = request.contains("guard-preview/slow");
                    if slow {
                        server.slow_may_answer.acquire().await.unwrap().forget();
                    }
                    let (status, body) = if request.starts_with("POST /api/curation") {
                        let path = request.split(' ').nth(1).unwrap_or_default();
                        server.asked.lock().unwrap().push(path.into());
                        let status = server.answers.lock().unwrap().pop_front().unwrap_or(200);
                        match status {
                            NAVIDROME_SILENT => (409, SILENT_ERROR),
                            404 | 409 => (status, OWN_ERROR),
                            _ => (status, "{}"),
                        }
                    } else if request.starts_with("GET /rest/getSong") && request.contains(OWN) {
                        (200, OWN_SONG)
                    } else if request.starts_with("GET /rest/") {
                        (200, EMPTY_LIBRARY)
                    } else {
                        (500, "{}")
                    };
                    let reply = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                    if slow {
                        server.slow_answered.add_permits(1);
                    }
                });
            }
        });
        base
    }
}

#[derive(Clone)]
struct Start {
    config: DesktopConfig,
    handles: Rc<RefCell<Option<(DesktopStudio, PlayerContext)>>>,
}

fn studio(start: Start) -> Element {
    let media_controls = use_signal(|| Arc::new(Mutex::new(MediaControlsBridge::default())));
    let mini_actions = use_signal(|| mpsc::unbounded_channel().0);
    let state = use_signal(PlayerState::default);
    let studio = use_studio(start.config, media_controls, mini_actions, state);
    let (position, duration) = (use_signal(|| 0.0), use_signal(|| 0.0));
    let offline_only = ui::use_offline_only_memo(state);
    let nothing = use_callback(|_| {});
    let player = PlayerContext::new(state, position, duration, offline_only, nothing);
    use_context_provider(|| player);
    use_hook(|| *start.handles.borrow_mut() = Some((studio, player)));
    rsx! {
        FloatingNotice { notices: studio.notices }
    }
}

/// The desktop app without a window, with one new song and one own song in its library.
struct Desk {
    dom: VirtualDom,
    studio: DesktopStudio,
    player: PlayerContext,
    core: Arc<SoulbeetCore>,
    server: Server,
    config: ClientConfig,
    notices: Vec<String>,
    _dir: Rc<TempDir>,
}

impl Desk {
    async fn new() -> Self {
        let dir = Rc::new(tempfile::tempdir().unwrap());
        let server = Server {
            answers: Arc::default(),
            asked: Arc::default(),
            slow_may_answer: Arc::new(Semaphore::new(0)),
            slow_answered: Arc::new(Semaphore::new(0)),
        };
        let config = ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server.clone().start().await),
            soulbeet_auth: Some(SoulbeetAuth::Bearer("token".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        };
        let (core, _) = Self::signed_in(&config).open_library(config.clone()).await.unwrap();
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_name, is_discovery, updated_at)
             VALUES (?, ?, 'Static Harbor', '', 1, 1), (?, 'Own Song', 'Static Harbor', '', 0, 1)",
        )
        .bind(SONG)
        .bind(TITLE)
        .bind(OWN)
        .execute(core.pool())
        .await
        .unwrap();
        let pick = LocalDiscoveryTrack {
            id: PICK.into(),
            song_id: Some(SONG.into()),
            artist: "Static Harbor".into(),
            title: TITLE.into(),
            album: None,
            folder_path: None,
            profile_slug: Some("Balanced".into()),
            mix_slug: None,
            status: "pending".into(),
            created_at: None,
            expires_at: Some("2099-01-01T00:00:00Z".into()),
            reason_json: None,
            exclude_from_core_taste: false,
            updated_at: 1,
        };
        upsert_discovery_track(core.pool(), &pick, false).await.unwrap();
        let mut desk = Self::open(Arc::new(core), server, config, dir);
        let core = desk.core.clone();
        desk.with(|studio, _| studio.core.set(Some(core)));
        desk
    }

    fn open(
        core: Arc<SoulbeetCore>,
        server: Server,
        config: ClientConfig,
        dir: Rc<TempDir>,
    ) -> Self {
        let start = Start { config: Self::signed_in(&config), handles: Rc::default() };
        let handles = start.handles.clone();
        let mut dom = VirtualDom::new_with_props(studio, start);
        dom.rebuild_in_place();
        let (studio, player) = handles.take().unwrap();
        let notes = RemovalFile::beside(&dir.path().join("config.json"));
        let mut desk = Self { dom, studio, player, core, server, config, notices: Vec::new(), _dir: dir };
        desk.with(|studio, _| studio.removal_file.set(notes));
        desk
    }

    fn signed_in(config: &ClientConfig) -> DesktopConfig {
        DesktopConfig {
            soulbeet_base_url: config.soulbeet_base_url.clone(),
            auth_token: Some("token".into()),
            navidrome: config.navidrome.clone(),
            offline_only: config.offline_only,
            db_path: Some(config.db_path.clone()),
            cache_dir: Some(config.cache_dir.clone()),
            cover_art_dir: Some(config.cover_art_dir.clone()),
            ..DesktopConfig::default()
        }
    }

    fn music_server(&self) -> NavidromeCredentials {
        NavidromeCredentials {
            base_url: self.config.soulbeet_base_url.clone().unwrap(),
            username: "alice".into(),
            subsonic_salt: "salt".into(),
            subsonic_token: "token".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
        }
    }

    /// The app was closed and starts again as it does for the listener.
    async fn restart(self, change: impl FnOnce(&mut ClientConfig)) -> Self {
        self.core.pool().close().await;
        let mut config = self.config.clone();
        change(&mut config);
        let mut desk = Self::open(self.core, self.server, config, self._dir);
        let config = Self::signed_in(&desk.config);
        desk.with(|studio, player| studio.start(config, None, player));
        // A busy computer opens the store later than the app is quiet.
        let end = Instant::now() + Duration::from_secs(20);
        desk.core = loop {
            desk.settle().await;
            match desk.with(|studio, _| studio.core.peek().clone()) {
                Some(core) => break core,
                None => assert!(Instant::now() < end, "the store never opened"),
            }
        };
        desk
    }

    fn with<T>(&mut self, act: impl FnOnce(&mut DesktopStudio, PlayerContext) -> T) -> T {
        let (mut studio, player) = (self.studio, self.player);
        self.dom.in_scope(ScopeId::APP, || act(&mut studio, player))
    }

    fn answers(&self, statuses: &[u16]) {
        self.server.answers.lock().unwrap().extend(statuses);
    }

    /// Lets the app work until nothing has happened for a moment.
    async fn settle(&mut self) {
        loop {
            let still = tokio::time::timeout(Duration::from_millis(250), self.dom.wait_for_work());
            if still.await.is_err() {
                return;
            }
            self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
            let html = dioxus_ssr::render(&self.dom);
            let Some((_, notice)) = html.split_once("beet-notice-label") else {
                continue;
            };
            let notice = notice.split(['>', '<']).nth(1).unwrap_or_default().to_string();
            if self.notices.last() != Some(&notice) {
                self.notices.push(notice);
            }
        }
    }

    /// Until the server has heard something, and then a moment longer.
    async fn until_asked(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.server.asked.lock().unwrap().is_empty() {
            assert!(Instant::now() < end, "nothing was sent");
            self.settle().await;
        }
        self.settle().await;
    }

    fn lock_until(&mut self, at: u64) {
        self.with(|studio, _| studio.decisions.locked_until.set(at));
    }

    async fn picks(&self) -> Vec<PlayerTrack> {
        let picks = load_pending_discovery_tracks(&self.core, false).await;
        picks.into_iter().map(|(pick, _)| pick).collect()
    }

    /// The pick belongs to a seasonal mix now, and the mix also plays the own song.
    async fn seasonal(&self) -> PlayerTrack {
        for change in [
            "UPDATE discovery_tracks SET mix_slug = 'christmas', profile_slug = NULL, expires_at = NULL",
            "INSERT INTO playlists (id, name, kind, slug, updated_at)
             VALUES ('carols', 'Christmas', 'seasonal', 'christmas', 1)",
            "INSERT INTO playlist_tracks (playlist_id, track_id, position)
             VALUES ('carols', 'song-1', 0), ('carols', 'own-1', 1)",
        ] {
            sqlx::query(change).execute(self.core.pool()).await.unwrap();
        }
        let carol = load_tracks_for_playlist(&self.core, CAROLS).await.remove(0);
        assert!(carol.is_discovery && !carol.waits_for_decision());
        carol
    }

    /// The seasonal mix as its page shows it.
    async fn mix(&mut self) -> Vec<String> {
        let songs = load_tracks_for_playlist(&self.core, CAROLS).await;
        let songs = self.with(|studio, _| studio.without_leaving(songs));
        songs.into_iter().map(|song| song.id).collect()
    }

    /// The song plays and its details are open.
    fn shows(&mut self, track: &PlayerTrack) {
        self.with(|studio, player| {
            player.state_signal().write().current_track = Some(track.clone());
            studio.inspected_track.set(Some(track.clone()));
        });
    }

    fn shown(&mut self) -> [PlayerTrack; 2] {
        self.with(|studio, player| {
            let details = studio.inspected_track.peek().clone().unwrap();
            [player.current_track().unwrap(), details]
        })
    }

    fn can_undo(&mut self, dropped: &PlayerTrack) -> bool {
        let key = PendingDropItem::from(dropped).undo_key();
        self.with(|studio, _| studio.undo.is_open(&key))
    }

    /// What Activity counts as failed, and the answers that nothing has asked for.
    fn failed(&mut self) -> (usize, usize) {
        let unasked = self.server.answers.lock().unwrap().len();
        self.with(|studio, _| (studio.sync_status.peek().dead_letter_count, unasked))
    }

    async fn send_again(&mut self) {
        sqlx::query("UPDATE mutation_outbox SET next_retry_at = 0")
            .execute(self.core.pool())
            .await
            .unwrap();
        self.with(|studio, _| studio.drain_outbox_bg());
        self.settle().await;
    }
}

fn keep() -> OutboxMutation {
    OutboxMutation::Keep {
        song_id: SONG.into(),
        discovery_track_id: Some(PICK.into()),
        target_folder_id: None,
    }
}

fn own_song() -> PlayerTrack {
    PlayerTrack {
        id: OWN.into(),
        title: "Own Song".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_keep_that_is_refused_later_gives_only_the_decision_back() {
    let mut desk = Desk::new().await;
    let pick = desk.picks().await.remove(0);
    assert!(pick.is_discovery && pick.days_remaining.is_some());
    desk.shows(&pick);

    desk.answers(&[503]);
    desk.with(|studio, player| studio.decide(player, pick.clone(), SongDecision::Keep));
    desk.settle().await;
    assert!(desk.shown().iter().all(|shown| !shown.is_discovery), "it counts at once");
    assert!(desk.picks().await.is_empty());
    assert_eq!(desk.notices, [""; 0]);

    // Rated while the answer is out.
    let kept = desk.shown()[0].clone();
    desk.with(|studio, player| studio.rate_track(player, kept, 4));
    desk.settle().await;

    desk.lock_until(0);
    desk.answers(&[409]);
    desk.send_again().await;
    for shown in desk.shown() {
        assert!(shown.is_discovery);
        assert_eq!(shown.discovery_track_id.as_deref(), Some(PICK));
        assert_eq!(shown.days_remaining, pick.days_remaining);
        assert_eq!((shown.rating, shown.starred), (4, false));
    }
    let waiting = desk.picks().await;
    assert_eq!((waiting.len(), waiting[0].rating), (1, 4));
    let ids = song_ids(Some(PICK), SONG);
    assert!(!desk.with(|studio, _| studio.decisions.leaves_picks(&ids)));
    assert_eq!(desk.notices, [NOT_KEPT]);

    let locked_until = desk.with(|studio, _| *studio.decisions.locked_until.peek());
    assert!(locked_until > 0, "it only just came back");
    desk.lock_until(u64::MAX);
    desk.with(|studio, player| studio.decide(player, pick.clone(), SongDecision::Drop));
    assert!(!desk.can_undo(&pick));
    desk.lock_until(0);
    desk.with(|studio, player| studio.decide(player, pick, SongDecision::Keep));
    desk.settle().await;
    assert!(desk.picks().await.is_empty());
    assert_eq!(desk.core.pending_outbox().await.unwrap(), []);
    assert_eq!(desk.notices, [NOT_KEPT]);
}

#[tokio::test]
async fn a_keep_waits_while_navidrome_is_silent_and_goes_out_when_it_answers() {
    let mut desk = Desk::new().await;
    let pick = desk.picks().await.remove(0);
    desk.shows(&pick);
    desk.answers(&[NAVIDROME_SILENT, NAVIDROME_SILENT]);
    desk.with(|studio, player| studio.decide(player, pick, SongDecision::Keep));
    desk.settle().await;
    desk.send_again().await;
    assert_eq!(desk.failed(), (0, 0));
    assert_eq!(desk.core.pending_outbox().await.unwrap().len(), 1);
    assert!(desk.shown().iter().all(|shown| !shown.is_discovery));
    assert_eq!(desk.notices, [""; 0]);

    desk.send_again().await;
    assert_eq!(desk.core.pending_outbox().await.unwrap(), []);
    assert_eq!(*desk.server.asked.lock().unwrap(), ["/api/curation/keep"; 3]);
    assert!(desk.picks().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_sends_the_heart_that_waits_and_never_the_one_star() {
    let mut desk = Desk::new().await;
    sqlx::query("UPDATE tracks SET starred = 1, starred_at = 77 WHERE id = ?")
        .bind(OWN)
        .execute(desk.core.pool())
        .await
        .unwrap();
    let own = PlayerTrack { starred: true, ..own_song() };
    desk.shows(&own);
    desk.with(|studio, player| studio.star_among_favorites(player, own.clone(), false));
    desk.with(|studio, player| studio.rate_track(player, own, 1));
    desk.settle().await;
    assert_eq!((desk.shown()[0].rating, desk.shown()[0].starred), (1, false));
    assert_eq!(*desk.server.asked.lock().unwrap(), [""; 0]);
    desk.with(|studio, player| studio.disconnect_server(player));
    desk.settle().await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    desk.settle().await;
    let asked = desk.server.asked.lock().unwrap().clone();
    assert_eq!(asked, ["/api/curation/star"]);
    let waits = desk.core.pending_outbox().await.unwrap();
    assert!(waits.iter().all(|row| row.kind != "rate"));
}

/// The other device has never heard of the star, and neither has the library here.
#[tokio::test]
async fn a_one_star_that_waits_for_undo_stays_whatever_another_device_tells() {
    let mut desk = Desk::new().await;
    let own = own_song();
    desk.shows(&own);
    desk.with(|studio, player| {
        player.state_signal().write().remote_device_id = Some("phone".into());
        studio.rate_track(player, own, 1);
        studio.look_up_curation(player, vec![OWN.into()]);
    });
    desk.settle().await;
    assert_eq!(desk.shown()[0].rating, 1);
    let mut told = [PlayerTrack { rating: 4, ..own_song() }];
    desk.with(|studio, _| studio.show_waiting_ratings(told.iter_mut()));
    assert_eq!(told[0].rating, 1);
    assert_eq!(desk.core.pending_outbox().await.unwrap(), []);
}

#[tokio::test]
async fn one_star_is_sent_once_also_when_the_other_device_goes_away_during_undo() {
    let mut desk = Desk::new().await;
    desk.core.set_navidrome_credentials(desk.music_server()).await;
    let kitchen = crate::desktop_state::studio_tests::kitchen_with(OWN);
    desk.with(|studio, player| {
        let mut state = player.state_signal();
        state.write().hydrate_restored_session(vec![own_song()], 0, PlaybackStatus::Paused);
        studio.enter_remote_control_mode(player, "kitchen".into(), &[kitchen]);
    });
    let rate = |desk: &mut Desk| {
        desk.with(|studio, player| {
            let song = player.current_track().unwrap();
            studio.rate_track(player, song, 1);
            player.state_signal().write().remote_away = true;
        });
    };
    let there_and_here = |desk: &mut Desk| {
        desk.with(|studio, player| {
            let saved = studio.saved_local_player.peek();
            let here = saved.as_ref().map(|saved| saved.state.current_track.as_ref().unwrap().rating);
            (player.current_track().unwrap().rating, here)
        })
    };
    rate(&mut desk);
    assert_eq!(there_and_here(&mut desk), (1, Some(1)), "the player that waits here has it too");
    desk.with(|studio, _| studio.undo.undo(&format!("one-star:{OWN}")));
    assert_eq!(there_and_here(&mut desk), (0, Some(0)), "Undo needs no connection");

    desk.with(|_, player| player.state_signal().write().remote_away = false);
    rate(&mut desk);
    desk.with(|studio, player| studio.exit_remote_control_mode(player, true));
    assert_eq!(there_and_here(&mut desk), (1, None), "this player goes on with it");
    desk.settle().await;
    assert_eq!(*desk.server.asked.lock().unwrap(), [""; 0], "Undo is still there");
    desk.until_asked().await;
    assert_eq!(*desk.server.asked.lock().unwrap(), ["/api/curation/rate"]);
    assert_eq!(desk.core.pending_outbox().await.unwrap(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_star_that_waited_when_the_window_closed_is_sent_once_at_the_next_start() {
    let mut desk = Desk::new().await;
    let own = own_song();
    desk.shows(&own);
    desk.with(|studio, player| studio.rate_track(player, own, 1));
    let leaving = desk.with(|studio, _| studio.undo.leave());
    leaving.await;
    assert_eq!(*desk.server.asked.lock().unwrap(), [""; 0]);
    assert_eq!(desk.core.pending_outbox().await.unwrap().len(), 1, "it is stored before the window is gone");

    for start in ["the next start", "the one after"] {
        let music = desk.music_server();
        desk = desk.restart(|config| config.navidrome = Some(music)).await;
        desk.until_asked().await;
        assert_eq!(*desk.server.asked.lock().unwrap(), ["/api/curation/rate"], "{start}");
        assert_eq!(desk.core.pending_outbox().await.unwrap(), [], "{start}");
        assert!(!desk.notices.iter().any(|said| said.contains("Own Song")), "{start}: {:?}", desk.notices);
    }
}

/// It says nothing about the song.
#[tokio::test]
async fn a_server_that_does_not_know_the_question_takes_no_keep_back() {
    let mut desk = Desk::new().await;
    let pick = desk.picks().await.remove(0);
    desk.shows(&pick);
    desk.answers(&[404]);
    desk.with(|studio, player| studio.decide(player, pick, SongDecision::Keep));
    desk.settle().await;
    assert_eq!(desk.core.dead_letter_outbox().await.unwrap().len(), 1);
    assert!(desk.shown().iter().all(|shown| !shown.is_discovery));
    assert!(desk.picks().await.is_empty());
    assert_eq!(desk.notices, [""; 0]);
}

#[tokio::test]
async fn try_again_sends_a_keep_that_failed_and_sync_changes_does_not() {
    let mut desk = Desk::new().await;
    let pick = desk.picks().await.remove(0);
    desk.answers(&[404]);
    desk.with(|studio, player| studio.decide(player, pick, SongDecision::Keep));
    desk.settle().await;
    desk.answers(&[200]);
    desk.send_again().await;
    assert_eq!(desk.failed(), (1, 1));

    desk.with(|studio, _| studio.retry_failed_bg());
    desk.settle().await;
    assert_eq!(desk.failed(), (0, 0));
    assert!(desk.core.pending_outbox().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refusal_from_before_a_restart_is_told_at_the_next_start() {
    let refused_before = || async {
        let desk = Desk::new().await;
        desk.core.enqueue_mutation(keep()).await.unwrap();
        desk.answers(&[409]);
        desk.core.drain_outbox().await.unwrap();
        desk
    };
    let desk = refused_before().await.restart(|config| config.offline_only = true).await;
    assert_eq!(desk.picks().await.len(), 1);
    assert_eq!(desk.notices, [NOT_KEPT]);

    // The sync of the start finds the song gone and says nothing over it.
    let desk = refused_before().await;
    let music = desk.music_server();
    let desk = desk.restart(|config| config.navidrome = Some(music)).await;
    assert!(get_track(desk.core.pool(), SONG).await.unwrap().is_none());
    assert_eq!(desk.notices, [NOT_KEPT]);

    // Without a music server that sync fails.
    let desk = refused_before().await.restart(|_| {}).await;
    assert_eq!(desk.notices, [NOT_KEPT]);
}

#[tokio::test]
async fn a_sync_tells_a_refusal_and_not_how_many_songs_it_read() {
    let mut desk = Desk::new().await;
    desk.core.set_navidrome_credentials(desk.music_server()).await;
    desk.with(|studio, _| studio.sync_now(false));
    desk.settle().await;
    assert_eq!(
        desk.notices,
        [ui::Translator(ui::Locale::En).library_synced_toast()]
    );

    let mut desk = Desk::new().await;
    desk.core.set_navidrome_credentials(desk.music_server()).await;
    desk.core.enqueue_mutation(keep()).await.unwrap();
    desk.answers(&[409]);
    desk.with(|studio, _| studio.sync_now(false));
    desk.settle().await;
    assert_eq!(desk.notices, [NOT_KEPT]);
    assert!(!desk.with(|studio, _| studio.sync_status.peek().syncing));
}

#[tokio::test]
async fn a_refused_heart_of_an_own_song_turns_back() {
    let mut desk = Desk::new().await;
    desk.shows(&own_song());
    desk.answers(&[409]);
    desk.with(|studio, player| studio.decide(player, own_song(), SongDecision::Favorite(true)));
    assert!(desk.shown()[0].starred);
    desk.settle().await;
    assert!(desk.shown().iter().all(|shown| !shown.starred && !shown.is_discovery));
    assert!(!get_track(desk.core.pool(), OWN).await.unwrap().unwrap().starred);
    let t = desk.with(|studio, _| studio.settings_translator());
    assert_eq!(desk.notices, [t.player_heart_add_failed("Own Song", t.player_heart_reason_refused())]);
}

#[tokio::test]
async fn a_keep_a_heart_and_a_deletion_that_are_refused_are_told_together_and_once() {
    let mut desk = Desk::new().await;
    desk.core.set_navidrome_credentials(desk.music_server()).await;
    sqlx::query(
        "INSERT INTO tracks (id, title, artist_name, album_name, is_discovery, updated_at)
         VALUES ('own-2', 'Cold Frame', 'Static Harbor', '', 0, 1)",
    )
    .execute(desk.core.pool())
    .await
    .unwrap();
    let heart = OutboxMutation::Star { song_id: OWN.into(), starred: true, discovery_track_id: None };
    let deletion = OutboxMutation::Drop {
        song_id: "own-2".into(),
        discovery_track_id: None,
        confirm_delete: true,
    };
    for change in [keep(), heart, deletion] {
        desk.core.enqueue_mutation(change).await.unwrap();
    }
    desk.answers(&[409, 409, 409]);
    desk.send_again().await;
    let core = desk.core.clone();
    desk.with(|studio, _| {
        let studio = *studio;
        spawn(async move { studio.tell_lost_removals(&core).await });
    });
    desk.settle().await;
    desk.with(|studio, _| studio.sync_now(false));
    desk.settle().await;
    let told = desk.notices.iter().filter(|said| !said.starts_with("Synced ")).collect::<Vec<_>>();
    assert_eq!(told.len(), 1, "{told:?}");
    for title in [TITLE, "Own Song", "Cold Frame"] {
        assert_eq!(told[0].matches(title).count(), 1, "{title}: {told:?}");
    }
}

#[tokio::test]
async fn a_second_press_never_decides_about_another_song_or_takes_the_heart_back() {
    let mut desk = Desk::new().await;
    let pick = desk.picks().await.remove(0);
    desk.with(|studio, player| studio.decide(player, pick.clone(), SongDecision::FavoriteAndKeep));
    // The mini player shows the filled heart as soon as the song is saved here.
    let kept = PlayerTrack { is_discovery: false, starred: true, ..pick };
    desk.with(|studio, player| {
        studio.decide(player, kept, SongDecision::Favorite(false));
        studio.decide(player, own_song(), SongDecision::Remove);
        studio.decide(player, own_song(), SongDecision::Favorite(true));
    });
    desk.settle().await;
    let starred = |id: &'static str| {
        let core = desk.core.clone();
        async move { get_track(core.pool(), id).await.unwrap().unwrap().starred }
    };
    assert!(starred(SONG).await);
    assert!(!starred(OWN).await);
    assert!(desk.with(|studio, _| studio.guard_modal_track.peek().is_none()));

    desk.lock_until(0);
    desk.with(|studio, player| studio.decide(player, own_song(), SongDecision::Remove));
    assert!(desk.with(|studio, _| studio.guard_modal_track.peek().is_some()));
}

#[tokio::test]
async fn keeping_a_song_that_was_just_dropped_keeps_it() {
    let mut desk = Desk::new().await;
    let pick = desk.picks().await.remove(0);
    desk.with(|studio, player| studio.decide(player, pick.clone(), SongDecision::Drop));
    assert!(desk.can_undo(&pick));
    desk.with(|studio, player| studio.decide(player, pick.clone(), SongDecision::Keep));
    desk.settle().await;
    assert!(!desk.can_undo(&pick));
    let ids = song_ids(Some(PICK), SONG);
    assert!(desk.with(|studio, _| studio.decisions.leaves_picks(&ids)));
    assert!(desk.picks().await.is_empty());
}

#[tokio::test]
async fn a_seasonal_song_with_a_heart_is_in_the_library_and_still_in_its_mix() {
    let mut desk = Desk::new().await;
    let carol = desk.seasonal().await;
    desk.shows(&carol);
    desk.with(|studio, player| studio.decide(player, carol, SongDecision::Favorite(true)));
    desk.settle().await;
    assert!(desk.shown().iter().all(|shown| !shown.is_discovery && shown.starred));
    assert_eq!(desk.mix().await, [SONG, OWN]);
    assert_eq!(desk.notices, ["Added to favorites and your library"]);
}

/// The kitchen plays the first of two songs, and says itself whether that one has Keep and Drop.
fn kitchen(songs: [&str; 2], waits: bool) -> shared::client::ConnectDevice {
    let mut kitchen = crate::desktop_state::studio_tests::kitchen_with(songs[0]);
    let report = kitchen.snapshot.as_mut().unwrap();
    report.is_pending_discovery = waits;
    report.queue_song_ids = songs.map(String::from).into();
    report.queue_tracks = serde_json::from_value(
        songs.map(|id| serde_json::json!({ "song_id": id, "title": id, "artist": "Band" })).into(),
    )
    .unwrap();
    kitchen
}

impl Desk {
    async fn controls(&mut self, device: &shared::client::ConnectDevice) {
        let device = device.clone();
        self.with(|studio, player| {
            studio.enter_remote_control_mode(player, "kitchen".into(), &[device]);
        });
        self.settle().await;
    }

    fn hears(&mut self, device: &shared::client::ConnectDevice) {
        self.with(|studio, player| studio.mirror_remote_device_into_player(player, device));
    }

    /// The song in the player, in the queue and in the mini player.
    fn everywhere(&mut self, song: &str) -> Vec<PlayerTrack> {
        self.with(|studio, player| {
            let mini = studio.mini_snapshot_tx.peek().subscribe();
            studio.push_mini_snapshot(player);
            let mini = mini.borrow().current_track.clone();
            let state = player.state_signal();
            let state = state.peek();
            let shown = state.queue.iter().chain(&state.current_track).chain(&mini);
            shown.filter(|track| track.id == song).cloned().collect()
        })
    }
}

#[tokio::test]
async fn a_seasonal_song_of_another_device_is_added_or_taken_out_and_its_heart_says_so() {
    let mut desk = Desk::new().await;
    let carol = desk.seasonal().await;
    let report = kitchen([SONG, OWN], false);
    desk.controls(&report).await;
    for _ in 0..2 {
        let shown = desk.everywhere(SONG);
        assert_eq!(shown.len(), 3);
        for shown in shown {
            assert_eq!(SongDecision::all_for(&shown), SongDecision::all_for(&carol));
            assert_eq!(shown.discovery_track_id.as_deref(), Some(PICK));
        }
        assert!(desk.everywhere(OWN).iter().all(|own| !own.is_discovery));
        desk.hears(&report);
    }

    let song = desk.everywhere(SONG).remove(0);
    desk.lock_until(0);
    desk.with(|studio, player| studio.decide(player, song, SongDecision::Favorite(true)));
    desk.settle().await;
    assert_eq!(desk.notices, ["Added to favorites and your library"]);
    assert_eq!(*desk.server.asked.lock().unwrap(), ["/api/curation/star"]);
    desk.hears(&report);
    assert!(desk.everywhere(SONG).iter().all(|shown| !shown.is_discovery && shown.starred));
}

#[tokio::test]
async fn a_new_song_of_another_device_can_be_kept_until_that_device_says_it_was() {
    let mut desk = Desk::new().await;
    let pick = desk.picks().await.remove(0);
    let waits = kitchen([SONG, OWN], true);
    desk.controls(&waits).await;
    for report in [waits, kitchen([OWN, SONG], false)] {
        desk.hears(&report);
        for shown in desk.everywhere(SONG) {
            assert!(shown.waits_for_decision());
            assert_eq!(shown.discovery_track_id.as_deref(), Some(PICK));
            assert_eq!(shown.days_remaining, pick.days_remaining);
        }
        assert!(desk.everywhere(OWN).iter().all(|own| !own.is_discovery));
    }
    desk.hears(&kitchen([SONG, OWN], false));
    assert!(desk.everywhere(SONG).iter().all(|shown| !shown.is_discovery));
}

#[tokio::test]
async fn songs_of_another_device_change_with_the_library_here_and_need_no_report() {
    let mut desk = Desk::new().await;
    desk.controls(&kitchen([SONG, OWN], false)).await;
    assert!(desk.everywhere(SONG).iter().all(|shown| !shown.is_discovery));
    desk.seasonal().await;
    desk.with(|studio, _| studio.bump_library());
    desk.settle().await;
    assert!(desk.everywhere(SONG).iter().all(PlayerTrack::leaves_with_season));
}

#[tokio::test]
async fn the_mini_player_hears_for_a_moment_what_became_of_a_heart() {
    let mut desk = Desk::new().await;
    let carol = desk.seasonal().await;
    desk.shows(&carol);
    let mini = desk.with(|studio, _| studio.mini_snapshot_tx.peek().subscribe());
    let told = || mini.borrow().outcome.as_deref().cloned();
    desk.answers(&[409]);
    desk.with(|studio, player| studio.decide(player, carol.clone(), SongDecision::Favorite(true)));
    desk.settle().await;
    let refused = told().unwrap();
    assert!(refused.failed && refused.song_ids.contains(&SONG.to_string()));
    assert_eq!(Some(&refused.words), desk.notices.last());

    desk.lock_until(0);
    desk.with(|studio, player| studio.decide(player, carol, SongDecision::Favorite(true)));
    desk.settle().await;
    let added = MiniOutcome {
        song_ids: vec![SONG.into()],
        words: "Added to favorites and your library".into(),
        failed: false,
    };
    desk.with(|studio, player| studio.push_mini_snapshot(player));
    assert_eq!(told(), Some(added));
    tokio::time::sleep(Duration::from_millis(4_100)).await;
    desk.settle().await;
    assert_eq!(told(), None);
}

#[tokio::test]
async fn a_seasonal_song_can_be_added_again_when_the_server_would_not_take_it() {
    let mut desk = Desk::new().await;
    let carol = desk.seasonal().await;
    desk.shows(&carol);
    let add = |desk: &mut Desk| {
        desk.lock_until(0);
        desk.with(|studio, player| studio.decide(player, carol.clone(), SongDecision::AddToLibrary));
    };
    desk.answers(&[409]);
    add(&mut desk);
    desk.settle().await;
    let refused = "Couldn’t add “Paper Lanterns” to your library: Something went wrong. Try again.";
    assert_eq!(desk.notices, ["Added to your library", refused]);
    assert!(desk.shown().iter().all(PlayerTrack::leaves_with_season));
    assert_eq!(desk.shown()[0].discovery_track_id.as_deref(), Some(PICK));

    add(&mut desk);
    desk.settle().await;
    assert!(desk.shown().iter().all(|shown| !shown.is_discovery && !shown.starred));
    assert_eq!(desk.mix().await, [SONG, OWN]);
    assert_eq!(*desk.server.asked.lock().unwrap(), ["/api/curation/keep"; 2]);
}

#[tokio::test]
async fn a_seasonal_song_is_offered_once_also_while_the_server_still_adds_it() {
    let mut desk = Desk::new().await;
    let carol = desk.seasonal().await;
    desk.with(|studio, player| studio.decide(player, carol, SongDecision::AddToLibrary));
    desk.settle().await;
    sqlx::query("UPDATE discovery_tracks SET status = 'pending'")
        .execute(desk.core.pool())
        .await
        .unwrap();
    let stored = load_tracks_for_playlist(&desk.core, CAROLS).await;
    assert!(stored[0].leaves_with_season(), "the store is behind");
    let listed = serde_json::json!({
        "song_id": SONG, "discovery_track_id": PICK, "seasonal": true, "owned": false,
        "title": TITLE, "artist": "Static Harbor",
    });
    let listed = serde_json::from_value(listed).unwrap();
    let (row, played) = desk.with(|studio, _| {
        let row = studio.without_leaving(stored).remove(0);
        (row, studio.song_of_mix(&listed, &Default::default()))
    });
    assert!(!row.is_discovery, "in a list");
    assert!(!played.is_discovery, "in the mix that starts");
}

#[tokio::test]
async fn a_seasonal_song_is_asked_about_and_then_leaves_its_mix_as_a_drop_does() {
    let mut desk = Desk::new().await;
    let carol = desk.seasonal().await;
    for undone in [true, false] {
        desk.lock_until(0);
        // The X key means this song as well.
        desk.with(|studio, player| studio.decide(player, carol.clone(), SongDecision::Drop));
        assert!(!desk.can_undo(&carol), "it only asks");
        desk.with(|studio, player| {
            let found = studio.guard_modal_found.peek().clone().unwrap();
            studio.confirm_library_remove(player, carol.clone(), found);
        });
        let undo = desk.with(|studio, _| studio.undo.latest()).unwrap();
        assert_eq!(undo.message, "Removed “Paper Lanterns” from the mix");
        assert_eq!(desk.mix().await, [OWN]);
        assert_eq!(desk.server.asked.lock().unwrap().len(), 0);
        if undone {
            assert!(desk.with(|studio, _| studio.undo.undo(&undo.key)));
            desk.settle().await;
            assert_eq!(desk.notices.pop().unwrap(), "Restored “Paper Lanterns”");
            assert_eq!(desk.mix().await, [SONG, OWN]);
        }
    }
    desk.with(|studio, _| {
        let undo = studio.undo;
        spawn(async move { undo.flush().await });
    });
    desk.until_asked().await;
    assert_eq!(*desk.server.asked.lock().unwrap(), ["/api/curation/drop"]);
    assert_eq!(desk.mix().await, [OWN]);
}

#[tokio::test]
async fn a_late_check_of_another_song_does_not_replace_the_question() {
    let mut desk = Desk::new().await;
    let asks = |id: &str| PlayerTrack { id: id.into(), ..own_song() };
    desk.with(|studio, player| studio.decide(player, asks("slow"), SongDecision::Remove));
    desk.with(|studio, _| studio.guard_modal_track.set(None));
    desk.with(|studio, player| studio.decide(player, asks(OWN), SongDecision::Remove));
    desk.settle().await;
    desk.server.slow_may_answer.add_permits(1);
    desk.server.slow_answered.acquire().await.unwrap().forget();
    desk.settle().await;
    let found = |desk: &mut Desk| {
        desk.with(|studio, _| studio.guard_modal_found.peek().clone())
            .unwrap()
    };
    let checked = found(&mut desk);
    assert_eq!(checked.song_id, OWN);
    assert!(
        !checked.can_delete,
        "a failed check never leads to a deletion"
    );

    // The side panel follows the music, and its song can take long.
    desk.with(|studio, _| studio.audit_delete_guard("slow".into()));
    assert!(found(&mut desk) == checked, "the dialog keeps its answer");
}

#[tokio::test]
async fn a_song_that_is_there_is_no_longer_on_its_way_once_the_library_was_read() {
    let mut desk = Desk::new().await;
    desk.core
        .set_navidrome_credentials(desk.music_server())
        .await;
    let core = desk.core.clone();
    desk.with(|studio, player| {
        assert!(studio.asked_songs().ask("low"));
        let request = ActiveAcquireRequest {
            row_key: "low".into(),
            remote: serde_json::from_value(serde_json::json!({
                "id": "low", "mbid": "", "title": "Low Water", "artist": "Mira Vale",
                "album": "Harbor", "duration_secs": 214, "provider": "deezer",
            }))
            .unwrap(),
            plays: None,
            jobs: Vec::new(),
            is_unconfirmed: false,
        };
        studio
            .active_acquire_requests
            .write()
            .insert("r1".into(), request);
        let ready = serde_json::from_value(serde_json::json!({
            "request_id": "r1", "artist": "Mira Vale", "title": "Low Water",
            "stage": {
                "stage": "ready", "navidrome_song_id": null, "codec": null, "is_lossy": false,
                "already_owned": false, "backend_id": null,
            },
        }))
        .unwrap();
        let mut studio = *studio;
        spawn(async move {
            handle_desktop_acquire_event(&mut studio, player, &core, ready).await;
        });
    });
    desk.settle().await;
    let added = ui::Translator(ui::Locale::En).search_added_named("Low Water");
    assert_eq!(desk.notices, [added]);
    let is_free = desk.with(|studio, _| studio.asked_songs().ask("low"));
    assert!(is_free, "it can be asked for again");
}
