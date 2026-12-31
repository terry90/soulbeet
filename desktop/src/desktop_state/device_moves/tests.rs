//! The app as one end of a move, with a connection to the other devices and without a window or
//! sound.

use std::cell::RefCell;
use std::time::Duration;

use client_core::models::{CachePolicy, ClientConfig, DevicePlatform as CorePlatform};
use futures_util::{SinkExt, StreamExt};
use shared::client::ConnectServerEvent;
use shared::device_move::{MoveReceipt, MOVE_SHOWN_MS};
use shared::clips::{Clip, ClipAddress, ClipPhase, ClipReport};
use shared::member_remote::{MemberAction, MemberCommand};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use ui::{MoveMusic, PlayerCommand, Recovery};

use super::super::*;
use super::*;

const HERE: &str = "desktop-1";

/// A server that writes down what this app says to the other devices. It says what the test gives
/// it, and `None` cuts the connection.
async fn room(
    out: mpsc::UnboundedSender<ConnectClientMessage>,
    mut says: mpsc::UnboundedReceiver<Option<String>>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut connection = tokio_tungstenite::accept_async(tcp).await.unwrap();
            loop {
                tokio::select! {
                    frame = connection.next() => match frame {
                        Some(Ok(Message::Text(text))) => {
                            let _ = serde_json::from_str(&text).map(|message| out.send(message));
                        }
                        Some(Ok(_)) => {}
                        _ => break,
                    },
                    said = says.recv() => match said {
                        Some(Some(text)) => {
                            let _ = connection.send(Message::Text(text.into())).await;
                        }
                        _ => break,
                    },
                }
            }
        }
    });
    address
}

/// The state of the app as its provider makes it, before anything is loaded.
fn use_silent_studio(player: Signal<PlayerState>) -> DesktopStudio {
    let config = use_signal(|| DesktopConfig {
        device_id: HERE.into(),
        device_name: "Studio PC".into(),
        ..Default::default()
    });
    let server = use_desktop_server(config);
    let collections = collections::use_collections();
    let pending_drops = ui::use_pending_drops();
    let undo = ui::use_undo_host();
    let decisions = ui::use_decisions_provider();
    let notices = ui::use_notices();
    let device_moves = ui::use_device_moves();
    let taken_music = ui::use_taken_music(player);
    let offline = offline_mode::use_offline_mode();
    let core = use_signal(|| None);
    let inbox = share_inbox::use_desktop_share_inbox(core);
    let one_star = one_star::use_one_star(core, undo);
    let kept_imports = ui::use_kept_imports();
    use_hook(|| DesktopStudio {
        removal_file: Signal::new(RemovalFile::beside(Path::new("/dev/null/config.json"))),
        taken_out: Signal::default(),
        telling: Signal::default(),
        kept_imports,
        heart_bumps: Signal::default(),
        pressed_hearts: Signal::default(),
        refreshing_favorites: Signal::default(),
        config,
        server,
        bootstrap: Signal::new(None),
        core,
        offline,
        inbox,
        account_tasks: Signal::default(),
        local_files_failed: Signal::new(false),
        http_client: Signal::new(build_desktop_http_client()),
        active_section: Signal::new(StudioNavSection::Home),
        activity_tab: Signal::default(),
        requested_library_tab: Signal::new(None),
        discover_panel: Signal::default(),
        vibe_initial_filter: Signal::new(None),
        vibe_editing_mix: Signal::new(None),
        selected_playlist_id: Signal::new(None),
        selected_album_id: Signal::new(None),
        selected_artist_id: Signal::new(None),
        first_songs_link: Signal::default(),
        refused_acquires: Signal::default(),
        acquire_session: Signal::default(),
        transfers_refused: Signal::default(),
        collections,
        share_modal: Signal::new(None),
        share_submitting: Signal::new(false),
        playlist_mutating: Signal::new(false),
        search_seed_query: Signal::default(),
        active_drawer: Signal::new(None),
        inspected_track: Signal::new(None),
        cmdk_open: Signal::new(false),
        devices_open: Signal::new(false),
        mini_player_open: Signal::new(false),
        mini_window: Signal::new(None),
        mini_gen: Signal::default(),
        telemetry: Signal::new(None),
        sync_status: Signal::default(),
        cache_stats: Signal::new(None),
        storage_save: Signal::new(StorageSave::Idle),
        playlists: Signal::default(),
        contextual_mixes: Signal::default(),
        discovery_progress: Signal::new(None),
        pending_drops,
        undo,
        decisions,
        discovery_generating: Signal::new(false),
        discovery_progress_label: Signal::new(None),
        discovery_progress_pct: Signal::new(None),
        discovery_refresh_error: Signal::new(None),
        discovery_poll_gen: Signal::default(),
        acquiring_tracks: Signal::default(),
        active_acquire_requests: Signal::default(),
        pending_acquire_events: Signal::default(),
        albums_asked: Signal::default(),
        acquired_tracks: Signal::default(),
        acquire_choices: Signal::default(),
        no_sure_source: Signal::default(),
        downloads_only: Signal::default(),
        auto_downloads: Signal::default(),
        one_star,
        transfers_snapshot: Signal::default(),
        connect_devices: Signal::default(),
        connect_status: Signal::new(ui::ConnectHubStatus::Connected),
        controlled_device_id: Signal::new(None),
        saved_local_player: Signal::new(None),
        remote_queue_offset: Signal::new(0),
        told_curation: Signal::default(),
        known_picks: Signal::default(),
        left_devices: Signal::default(),
        last_seen_device: Signal::new(None),
        taken_music,
        guard_modal_track: Signal::new(None),
        guard_modal_found: Signal::new(None),
        guard_preview: Signal::new(None),
        guard_loading: Signal::new(false),
        inspector_sound_profile: Signal::new(None),
        inspector_sound_profile_song_id: Signal::new(None),
        inspector_sound_profile_loading: Signal::new(false),
        inspector_sound_profile_error: Signal::new(None),
        inspector_sound_profile_offline: Signal::new(false),
        sound_profile_req_id: Signal::default(),
        notices,
        library_revision: Signal::new(0),
        mpv_cmd_tx: Signal::new(None),
        mpv_error: Signal::new(None),
        load_gen: Signal::default(),
        seek_gen: Signal::default(),
        prefetch_cancel: Signal::default(),
        session_writes: Signal::default(),
        pending_session: Signal::new(None),
        pin_downloads: Signal::default(),
        connect_gen: Signal::default(),
        connect_cmd_gen: Signal::default(),
        connect_queue_edits: Signal::default(),
        device_moves,
        transfers_gen: Signal::default(),
        transfers_supervisor_running: Signal::default(),
        volume_debounce_gen: Signal::default(),
        endless_in_flight: Signal::new(false),
        endless_retry_after: Signal::new(None),
        endless_empty_key: Signal::new(None),
        resume_on_endless_append: Signal::new(false),
        endless_settings_gen: Signal::default(),
        endless_sync: Signal::new(EndlessSync::Loading),
        radio_req_gen: Signal::default(),
        mini_snapshot_tx: Signal::new(Arc::new(watch::channel(MiniPlayerSnapshot::default()).0)),
        mini_action_tx: Signal::new(mpsc::unbounded_channel().0),
        media_controls: Signal::default(),
        scrobbler: Signal::default(),
        live_source_gen: Signal::new(None),
        automatic_attempts: Signal::default(),
        discovery_history: Signal::new(None),
        library_preferences_revision: Signal::new(0),
        history_saving: Signal::new(false),
        history_loaded: Signal::new(false),
        history_fetch_failed: Signal::new(false),
        history_drain_id: Signal::new(0),
        preview_can_count: Signal::new(None),
        locale_ctx: None,
    })
}

#[derive(Clone, Copy)]
struct Clips {
    host: ui::ClipHost,
    number: u64,
}

impl Clips {
    fn says(self, report: ClipReport) {
        self.host.report(self.number, report);
    }

    fn is_over(self) -> bool {
        self.host.phase("x") == ClipPhase::Idle
    }
}

struct Desktop {
    dom: VirtualDom,
    host: App,
    sent: mpsc::UnboundedReceiver<ConnectClientMessage>,
    mpv: mpsc::Receiver<MpvCommand>,
    server: mpsc::UnboundedSender<Option<String>>,
    _files: tempfile::TempDir,
}

impl Desktop {
    async fn new(devices: Vec<ConnectDevice>) -> Self {
        thread_local! {
            static OUT: RefCell<Option<App>> = const { RefCell::new(None) };
        }
        fn root() -> Element {
            let (state, position, duration) =
                (use_signal(PlayerState::default), use_signal(|| 0.0), use_signal(|| 0.0));
            let studio = use_silent_studio(state);
            let offline = ui::use_offline_only_memo(state);
            let noop = use_callback(|_| {});
            let on_command = use_callback(move |command: PlayerCommand| {
                let mut studio = studio;
                let player = PlayerContext::new(state, position, duration, offline, noop);
                studio.handle_player_command(player, command);
            });
            let player = PlayerContext::new(state, position, duration, offline, on_command);
            use_context_provider(|| player);
            let silent = ui::ClipPlayer {
                start: use_callback(|_| ()),
                sound: use_callback(|_| ()),
                stop: use_callback(|_| ()),
            };
            let nobody = use_callback(|_| Box::pin(async { None }) as ui::Pending<_>);
            ui::use_clip_host(player, silent, || true, None, nobody);
            use_hook(|| OUT.with_borrow_mut(|out| *out = Some(studio.moving(player))));
            rsx! {}
        }
        let files = tempfile::tempdir().unwrap();
        let (out, sent) = mpsc::unbounded_channel();
        let (server, says) = mpsc::unbounded_channel();
        let core = SoulbeetCore::init(ClientConfig {
            db_path: files.path().join("client.db"),
            cache_dir: files.path().join("audio"),
            cover_art_dir: files.path().join("covers"),
            soulbeet_base_url: Some(room(out, says).await),
            soulbeet_auth: Some(SoulbeetAuth::Bearer("token".into())),
            navidrome: Some(NavidromeCredentials {
                base_url: "http://127.0.0.1:9".into(),
                username: "listener".into(),
                subsonic_salt: "salt".into(),
                subsonic_token: "token".into(),
                api_version: "1.16.1".into(),
                client_name: "test".into(),
            }),
            device_id: HERE.into(),
            device_name: "Studio PC".into(),
            platform: CorePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        })
        .await
        .unwrap();
        core.connect_ws(Duration::from_secs(60)).await.unwrap();

        let mut dom = VirtualDom::new(root);
        dom.rebuild_in_place();
        let host = OUT.with_borrow_mut(Option::take).unwrap();
        let (commands, mpv) = mpsc::channel(64);
        let mut app = Self { dom, host, sent, mpv, server, _files: files };
        app.run(|host| {
            let mut studio = host.studio;
            studio.mpv_cmd_tx.set(Some(commands));
            studio.core.set(Some(Arc::new(core)));
            studio.connect_devices.set(devices);
        });
        app
    }

    fn run<T>(&mut self, act: impl FnOnce(&App) -> T) -> T {
        let host = self.host;
        self.dom.in_scope(ScopeId::ROOT, || act(&host))
    }

    async fn pass(&mut self, ms: u64) {
        let wait = tokio::time::sleep(Duration::from_millis(ms));
        tokio::pin!(wait);
        loop {
            tokio::select! {
                biased;
                _ = &mut wait => break,
                _ = self.dom.wait_for_work() => {
                    self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
                }
            }
        }
    }

    /// The listener taps the clip of a song that is not in the library. It is the attempt `number`.
    fn taps_a_clip(&mut self, number: u64) -> Clips {
        let host = self.dom.in_scope(ScopeId::APP, use_context::<ui::ClipHost>);
        let address = ClipAddress::new("https://clips.example.test/1".into());
        self.run(|_| host.tap("x", Clip { address, seconds: 30, other_edition: None }));
        Clips { host, number }
    }

    /// The same, and it is heard.
    fn hears_a_clip(&mut self) -> Clips {
        let clip = self.taps_a_clip(1);
        self.run(|_| clip.says(ClipReport::Ready));
        self.run(|_| clip.says(ClipReport::Sounding));
        clip
    }

    /// Everything until the move leaves this app: what it says about itself, and the move.
    async fn move_sent(&mut self) -> (Vec<PlaybackSnapshot>, String, PlaybackSnapshot) {
        let mut own = Vec::new();
        for _ in 0..100 {
            self.pass(20).await;
            while let Ok(message) = self.sent.try_recv() {
                match message {
                    ConnectClientMessage::UpdateState { snapshot, .. } => own.push(snapshot),
                    ConnectClientMessage::TransferTo { target_device_id, snapshot, move_id } => {
                        assert_eq!(target_device_id, "kitchen");
                        return (own, move_id.unwrap(), snapshot);
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        panic!("nothing was sent: {own:?}")
    }

    /// The next state of this app that reaches the other devices: whether it plays, where, and what
    /// it answers.
    async fn says(&mut self) -> (bool, u64, Option<MoveReceipt>) {
        let (snapshot, _) = self.next_update().await;
        (snapshot.is_playing, snapshot.position_ms, snapshot.receipt)
    }

    async fn next_update(&mut self) -> (PlaybackSnapshot, Option<bool>) {
        for _ in 0..100 {
            self.pass(20).await;
            while let Ok(message) = self.sent.try_recv() {
                if let ConnectClientMessage::UpdateState { snapshot, member_volume } = message {
                    return (snapshot, member_volume);
                }
            }
        }
        panic!("it said nothing")
    }

    fn plays(&mut self, status: PlaybackStatus) {
        self.run(|host| {
            let songs = ["s1", "s2", "s1"].map(|id| PlayerTrack {
                id: id.into(),
                title: format!("Song {id}"),
                ..Default::default()
            });
            let (mut state, mut position) =
                (host.player.state_signal(), host.player.position_signal());
            state.write().hydrate_restored_session(songs.to_vec(), 2, status);
            position.set(104.0);
        });
    }

    async fn until(&mut self, what: &str, met: impl Fn(&App) -> bool) {
        for _ in 0..500 {
            if self.run(&met) {
                return;
            }
            self.pass(20).await;
        }
        panic!("never {what}");
    }

    async fn playing_from(&mut self) -> f64 {
        self.until("a song sent to mpv", |host| host.studio.has_live_source()).await;
        let mut loads = Vec::new();
        while let Ok(command) = self.mpv.try_recv() {
            if let MpvCommand::LoadTrack { start_position_secs, start_paused, .. } = command {
                loads.push((start_position_secs, start_paused));
            }
        }
        let [(Some(seconds), false)] = loads.as_slice() else {
            panic!("expected one playing song with a start position, got {loads:?}");
        };
        *seconds
    }

    fn controlled(&mut self) -> Option<String> {
        self.run(|host| host.controlled())
    }

    fn status(&mut self) -> PlaybackStatus {
        self.run(|host| host.player.state_signal().peek().status.clone())
    }
}

fn snapshot(song: &str, is_playing: bool) -> PlaybackSnapshot {
    PlaybackSnapshot {
        song_id: Some(song.into()),
        title: Some(format!("Song {song}")),
        is_playing,
        position_ms: 7_000,
        duration_ms: 200_000,
        queue_song_ids: vec![song.into()],
        volume: 0.5,
        ..Default::default()
    }
}

fn device(id: &str, is_active: bool, snapshot: Option<PlaybackSnapshot>) -> ConnectDevice {
    let platform = DevicePlatform::Web;
    let (device_id, name) = (id.into(), id.into());
    ConnectDevice { device_id, name, platform, is_active, last_seen_unix: 0, snapshot }
}

fn two_devices() -> Vec<ConnectDevice> {
    vec![device(HERE, true, None), device("kitchen", false, None)]
}

fn with_receipt(sent: &PlaybackSnapshot, id: &str, settled: bool) -> PlaybackSnapshot {
    let receipt = Some(MoveReceipt { move_id: id.into(), settled });
    PlaybackSnapshot { receipt, ..sent.clone() }
}

#[tokio::test]
async fn the_music_pauses_here_and_the_controls_follow_only_after_the_other_device_answered() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Playing);
    app.run(|host| {
        host.move_to("kitchen", None);
        host.move_to("kitchen", None);
    });
    assert_eq!(app.status(), PlaybackStatus::Paused);
    let (own, id, sent) = app.move_sent().await;
    assert!(own.last().is_some_and(|own| !own.is_playing), "silent here before it leaves: {own:?}");
    assert!(sent.is_playing && sent.receipt.is_none());
    assert_eq!((sent.position_ms, sent.queue_index), (104_000, 2));
    assert_eq!(sent.queue_song_ids, ["s1", "s2", "s1"]);

    app.run(|host| host.heard("kitchen", &with_receipt(&sent, &id, false)));
    app.pass(MOVE_SHOWN_MS + 100).await;
    assert_eq!(app.controlled(), None, "the server only believes it");

    let heard = with_receipt(&sent, &id, true);
    app.run(|host| {
        let mut studio = host.studio;
        studio.connect_devices.set(vec![device("kitchen", true, Some(heard.clone()))]);
        host.heard("kitchen", &heard)
    });
    app.pass(100).await;
    assert_eq!(app.controlled().as_deref(), Some("kitchen"));
    assert_eq!(app.status(), PlaybackStatus::Playing, "of the other device");
    let kept = app.run(|host| host.own_music());
    assert_eq!((kept.is_playing, kept.position_ms, kept.queue_index), (false, 104_000, 2));
}

#[tokio::test]
async fn a_song_that_is_still_loading_plays_on_there() {
    for (status, plays) in [
        (PlaybackStatus::Loading, true),
        (PlaybackStatus::Buffering, true),
        (PlaybackStatus::Recovering(Recovery::Retry), true),
        (PlaybackStatus::Paused, false),
    ] {
        let mut app = Desktop::new(two_devices()).await;
        app.plays(status.clone());
        app.run(|host| host.move_to("kitchen", None));
        assert_eq!(app.move_sent().await.2.is_playing, plays, "{status:?}");
        assert_eq!(app.status(), PlaybackStatus::Paused, "{status:?}");
    }
}

#[tokio::test]
async fn nothing_that_is_still_looked_up_starts_here_after_a_move() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Paused);
    let (before, after) = app.run(|host| {
        let mut studio = host.studio;
        studio.resume_on_endless_append.set(true);
        let load = |studio: &DesktopStudio| studio.connect_cmd_gen.peek().load(Ordering::SeqCst);
        let before = load(&studio);
        host.move_to("kitchen", None);
        (before, load(&studio))
    });
    assert_ne!(before, after, "a queue that another device sent");
    assert!(!app.move_sent().await.2.is_playing, "it had come to its end");
    app.run(|host| {
        let generation = host.player.state_signal().peek().queue_generation;
        let found = PlayerTrack { id: "e1".into(), ..Default::default() };
        let command =
            PlayerCommand::AppendEndless { tracks: vec![found], expected_generation: generation };
        let mut studio = host.studio;
        studio.apply_local_player_command(host.player, command);
    });
    assert_eq!(app.status(), PlaybackStatus::Paused);
}

#[tokio::test]
async fn without_an_answer_the_listener_decides_and_the_song_stands_where_it_was() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Playing);
    app.run(|host| host.move_to("kitchen", None));
    let (_, id, _) = app.move_sent().await;
    app.run(|host| host.studio.device_moves.unanswered(&id));
    app.pass(50).await;
    assert_eq!(app.status(), PlaybackStatus::Paused, "nothing starts by itself");
    app.run(|host| host.stay());
    assert_eq!(app.playing_from().await, 104.0);
    assert!(app.status().is_active());
    assert_eq!(app.run(|host| *host.player.position_signal().peek()), 104.0);
    assert!(app.run(|host| host.studio.device_moves.peek()).is_none());
}

#[tokio::test]
async fn offline_only_lets_go_of_a_move_and_the_music_stays_paused_where_it_was() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Playing);
    app.run(|host| host.move_to("kitchen", None));
    let (_, id, _) = app.move_sent().await;
    app.run(|host| {
        let mut studio = host.studio;
        studio.apply_offline_only(true, host.player);
    });
    assert!(app.run(|host| host.studio.device_moves.peek()).is_none());
    // Its time to answer is over.
    app.run(|host| host.studio.device_moves.unanswered(&id));
    app.pass(50).await;
    assert!(app.run(|host| host.studio.device_moves.peek()).is_none());
    assert_eq!(app.status(), PlaybackStatus::Paused);
    assert_eq!(app.run(|host| *host.player.position_signal().peek()), 104.0);
}

#[tokio::test]
async fn coming_home_asks_only_about_music_that_was_never_moved_away() {
    for (moved_away, asks) in [(true, false), (false, true)] {
        let mut app = Desktop::new(two_devices()).await;
        app.plays(PlaybackStatus::Paused);
        app.run(|host| {
            let left = PlaybackSnapshot { moved_away, ..host.own_music() };
            let mut studio = host.studio;
            studio.connect_devices.set(vec![
                device(HERE, false, Some(left)),
                device("kitchen", true, Some(snapshot("s5", true))),
            ]);
            host.control("kitchen");
            host.move_to(HERE, None);
        });
        assert_eq!(app.run(|host| host.studio.device_moves.question()).is_some(), asks);
        assert_eq!(app.run(|host| host.studio.device_moves.is_moving()), !asks);
        assert_eq!(app.controlled().as_deref(), Some("kitchen"), "until its music arrives");
    }
}

#[tokio::test]
async fn play_here_brings_the_music_of_a_device_that_is_gone_and_it_does_not_play_twice() {
    let there = snapshot("s5", true);
    let kitchen = |is_active| device("kitchen", is_active, Some(there.clone()));
    let mut app = Desktop::new(vec![device(HERE, false, None), kitchen(true)]).await;
    let before = Utc::now().timestamp_millis();
    app.run(|host| {
        let mut studio = host.studio;
        host.control("kitchen");
        assert_eq!(*host.player.position_signal().peek(), 7.0);
        studio.keep_last_seen();
        studio.connect_devices.set(vec![device(HERE, false, None)]);
        studio.wait_for_controlled_device(host.player, "kitchen", &mut ui::DeviceBreak::default());
        host.move_to(HERE, None);
    });
    // The last seen song advances only for the time it takes to bring it here.
    let start = app.playing_from().await;
    let elapsed_ms = Utc::now().timestamp_millis() - before;
    assert!((7.0..=(7000 + elapsed_ms) as f64 / 1000.0).contains(&start), "started at {start}");
    assert_eq!(app.controlled(), None);
    assert!(app.status().is_active());
    let song = app.run(|host| host.player.state_signal().peek().current_track.clone());
    assert_eq!(song.map(|track| track.id).as_deref(), Some("s5"));

    app.run(|host| {
        let mut studio = host.studio;
        studio.connect_devices.set(vec![device(HERE, true, None), kitchen(false)]);
        let core = studio.core.peek().clone().unwrap();
        studio.stop_taken_music(host.player, &core, 0);
    });
    app.pass(300).await;
    let mut commands = Vec::new();
    while let Ok(message) = app.sent.try_recv() {
        if let ConnectClientMessage::SendCommand { target_device_id, command } = message {
            commands.push((target_device_id, command));
        }
    }
    assert_eq!(commands, [("kitchen".to_string(), shared::client::ConnectCommand::Pause)]);
    assert!(app.status().is_active(), "it plays on here");
}

#[tokio::test]
async fn what_this_app_says_about_itself_carries_its_answer() {
    let mut app = Desktop::new(two_devices()).await;
    let said = |app: &mut Desktop, status: PlaybackStatus| {
        app.plays(status);
        app.run(|host| host.studio.own_snapshot(host.player).receipt)
    };
    assert_eq!(said(&mut app, PlaybackStatus::Paused), None);
    assert!(app.run(|host| host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true))));
    let receipt = |settled| Some(MoveReceipt { move_id: "m1".into(), settled });
    assert_eq!(said(&mut app, PlaybackStatus::Loading), receipt(false));
    assert_eq!(said(&mut app, PlaybackStatus::Playing), receipt(true));
}

/// The first list after a break. `waits` is the move that somebody still waits for.
fn first_list(active: bool, waits: Option<&str>) -> Vec<ConnectDevice> {
    let held = waits.map(|id| with_receipt(&snapshot("s1", false), id, false));
    vec![device("kitchen", !active, None), device(HERE, active, held)]
}

/// The kitchen has sent its music here, and the connection breaks while the song still loads.
#[tokio::test]
async fn a_song_that_was_sent_starts_after_a_break_only_while_somebody_waits_for_it() {
    let cases = [
        ("a short break", 3, true, Some("m1"), true),
        ("did not answer", 11, true, Some("m1"), false),
        ("Play here", 3, false, None, false),
        ("an empty room, or an older server", 3, true, None, false),
    ];
    for (about, seconds, active, waits, plays) in cases {
        let mut app = Desktop::new(two_devices()).await;
        tokio::time::pause();
        let arrives = |id: &'static str| {
            move |host: &App| host.studio.device_moves.arrives(Some(id), &snapshot("s1", true))
        };
        assert!(app.run(arrives("m1")));
        app.plays(PlaybackStatus::Loading);
        app.run(|host| host.loses_the_others());
        assert_eq!(app.status(), PlaybackStatus::Paused, "{about}");
        tokio::time::advance(Duration::from_secs(seconds)).await;
        app.run(|host| host.listed(&[]));
        assert_eq!(app.status(), PlaybackStatus::Paused, "{about}: nobody has said anything");
        app.run(|host| host.listed(&first_list(active, waits)));
        assert_eq!(app.status().is_active(), plays, "{about}");
        if !plays {
            app.run(|host| host.player.toggle_play_pause());
            assert!(app.status().is_active(), "{about}: Play works");
            assert!(app.run(arrives("m2")), "{about}: Try again");
            assert!(!app.run(|host| host.studio.device_moves.holds()), "{about}");
        }
        tokio::time::resume();
        assert_eq!(app.playing_from().await, 104.0);
    }
}

/// The connection is back in time and the song goes on. It may still load for a while.
#[tokio::test]
async fn a_song_that_goes_on_after_a_break_plays_for_the_others_only_when_it_is_heard() {
    let mut app = Desktop::new(two_devices()).await;
    let says = |playing| {
        (playing, 104_000, Some(MoveReceipt { move_id: "m1".into(), settled: playing }))
    };
    assert!(app.run(|host| host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true))));
    app.plays(PlaybackStatus::Loading);
    app.run(|host| {
        let mut source = host.studio.live_source_gen;
        source.set(Some(host.studio.load_gen.peek().load(Ordering::SeqCst)));
    });
    for about in ["the first break", "the second break"] {
        app.run(|host| host.loses_the_others());
        assert_eq!(app.status(), PlaybackStatus::Paused, "{about}");
        assert_eq!(app.says().await, says(false), "{about}");
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(3)).await;
        tokio::time::resume();
        app.run(|host| host.listed(&first_list(true, Some("m1"))));
        assert_eq!(app.says().await, says(false), "{about}: it goes on and is not heard yet");
        assert_eq!(app.status(), PlaybackStatus::Loading, "{about}");
    }
    app.run(|host| {
        let mut state = host.player.state_signal();
        assert!(apply_mpv_status_update(&mut state, &PlaybackStatus::Playing, true));
        host.studio.publish_connect_snapshot(host.player);
    });
    assert_eq!(app.says().await, says(true));
}

/// Music that plays, and music that was asked for on this device.
#[tokio::test]
async fn a_break_stops_nothing_that_the_listener_hears_or_chose_here() {
    let mut app = Desktop::new(two_devices()).await;
    app.run(|host| host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true)));
    app.plays(PlaybackStatus::Playing);
    app.run(|host| host.loses_the_others());
    assert_eq!(app.status(), PlaybackStatus::Playing);

    let kitchen = device("kitchen", true, Some(snapshot("s1", true)));
    let mut app = Desktop::new(vec![device(HERE, false, None), kitchen]).await;
    app.run(|host| {
        host.bring_here(None);
        assert!(host.studio.device_moves.arrives(None, &snapshot("s1", true)));
    });
    app.plays(PlaybackStatus::Loading);
    app.run(|host| host.loses_the_others());
    assert_eq!(app.status(), PlaybackStatus::Loading);
}

/// The same break as the app meets it: the server cuts the connection while the song still loads.
#[tokio::test]
async fn a_cut_connection_holds_a_song_that_was_sent_until_the_listener_plays_it() {
    let mut app = Desktop::new(two_devices()).await;
    app.run(|host| {
        let mut studio = host.studio;
        let core = studio.core.peek().clone().unwrap();
        studio.start_supervised_connect(core, host.player);
    });
    let online = |host: &App| *host.studio.connect_status.peek() == ui::ConnectHubStatus::Connected;
    let offline = |host: &App| !host.studio.sync_status.peek().connect_online;
    app.until("connected", |host| !offline(host)).await;
    assert!(app.run(|host| {
        host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true))
    }));
    app.plays(PlaybackStatus::Loading);

    app.server.send(None).unwrap();
    app.until("cut off", offline).await;
    assert_eq!(app.status(), PlaybackStatus::Paused);

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(11)).await;
    tokio::time::resume();
    app.until("back", online).await;
    let list = ConnectServerEvent::DeviceList {
        devices: first_list(true, Some("m1")),
        active_device_id: Some(HERE.into()),
    };
    app.server.send(Some(serde_json::to_string(&list).unwrap())).unwrap();
    app.until("listed", |host| host.studio.connect_devices.peek().len() == 2).await;
    assert_eq!(app.status(), PlaybackStatus::Paused);
}

fn loaded(host: &App) {
    let mut source = host.studio.live_source_gen;
    source.set(Some(host.studio.load_gen.peek().load(Ordering::SeqCst)));
    host.player.duration_signal().set(200.0);
}

#[tokio::test]
async fn member_remote_over_the_socket_only_controls_the_current_local_song() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Playing);
    app.run(|host| {
        loaded(host);
        let mut studio = host.studio;
        let core = studio.core.peek().clone().unwrap();
        studio.start_supervised_connect(core, host.player);
    });
    let (here, volume) = app.next_update().await;
    assert_eq!(volume, Some(true));
    let list = ConnectServerEvent::DeviceList {
        devices: vec![device(HERE, true, Some(here)), device("kitchen", false, None)],
        active_device_id: Some(HERE.into()),
    };
    let send = |app: &Desktop, message| {
        app.server.send(Some(serde_json::to_string(&message).unwrap())).unwrap()
    };
    send(&app, list);
    let command = |queue_index, playing, action| ConnectServerEvent::MemberCommand {
        command: MemberCommand { song_id: "s1".into(), queue_index, playing, action },
    };
    // A previous occurrence of the very same song.
    send(&app, command(0, true, MemberAction::Pause));
    send(&app, command(2, true, MemberAction::Seek { position_ms: 58_000 }));
    app.until("seek", |host| *host.player.position_signal().peek() == 58.0).await;
    assert_eq!(app.status(), PlaybackStatus::Playing);
    assert!(matches!(app.mpv.try_recv(), Ok(MpvCommand::Seek(58.0))));
    assert_eq!(app.next_update().await.1, Some(true));

    send(&app, command(2, true, MemberAction::Pause));
    send(&app, command(2, true, MemberAction::Pause));
    let (paused, volume) = app.next_update().await;
    assert!(!paused.is_playing);
    assert_eq!(volume, Some(true), "can resume a deliberate pause");
    assert!(matches!(app.mpv.try_recv(), Ok(MpvCommand::Pause)));
    app.run(|host| host.control("kitchen"));
    let (saved, volume) = app.next_update().await;
    assert_eq!(saved.song_id.as_deref(), Some("s1"));
    assert_eq!(volume, None, "a saved queue cannot be shared");

    // Wait until a subsequent frame is read before checking that Play had no effect.
    send(&app, command(2, false, MemberAction::Play));
    send(&app, ConnectServerEvent::DeviceList {
        devices: vec![device("kitchen", true, None)],
        active_device_id: Some("kitchen".into()),
    });
    app.until("list", |host| host.studio.connect_devices.peek().len() == 1).await;
    assert_eq!(app.controlled().as_deref(), Some("kitchen"));
    assert!(app.mpv.try_recv().is_err());
}

#[tokio::test]
async fn member_remote_cannot_cancel_a_load_or_resume_a_move() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Playing);
    app.run(|host| {
        let mut studio = host.studio;
        assert!(!studio.offers_member_controls(host.player), "no mpv source");
        loaded(host);
        assert!(studio.offers_member_controls(host.player));
        studio.connect_queue_edits.write().begin_load(0);
        let pause = MemberCommand {
            song_id: "s1".into(),
            queue_index: 2,
            playing: true,
            action: MemberAction::Pause,
        };
        studio.apply_member_command(host.player, pause.clone());
        assert_eq!(host.player.status(), PlaybackStatus::Playing);
        assert!(studio.connect_queue_edits.peek().is_loading(0));
        studio.connect_queue_edits.write().cancel();
        host.move_to("kitchen", None);
        loaded(host);
        assert!(!studio.offers_member_controls(host.player));
        let play = MemberCommand { playing: false, action: MemberAction::Play, ..pause };
        studio.apply_member_command(host.player, play);
        assert_eq!(host.player.status(), PlaybackStatus::Paused);
        assert!(studio.device_moves.is_moving());
    });
}

#[tokio::test]
async fn member_remote_cannot_resume_a_move_interrupted_by_a_disconnect() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Loading);
    app.run(|host| {
        let mut studio = host.studio;
        assert!(studio.device_moves.arrives(Some("m1"), &snapshot("s1", true)));
        host.loses_the_others();
        host.listed(&first_list(true, None));
        loaded(host);
        assert!(!studio.offers_member_controls(host.player));
        let play = MemberCommand {
            song_id: "s1".into(),
            queue_index: 2,
            playing: false,
            action: MemberAction::Play,
        };
        studio.apply_member_command(host.player, play);
        assert_eq!(host.player.status(), PlaybackStatus::Paused);
        host.player.toggle_play_pause();
        assert!(studio.offers_member_controls(host.player), "the owner resumed it here");
    });
}

/// A member presses on what they saw last of the song that plays here.
fn member_press(host: &App, playing: bool, action: MemberAction) {
    let mut studio = host.studio;
    let command = MemberCommand { song_id: "s1".into(), queue_index: 2, playing, action };
    studio.apply_member_command(host.player, command);
}

#[tokio::test]
async fn a_member_who_presses_while_a_clip_loads_ends_it() {
    for (before, action, after) in [
        (PlaybackStatus::Playing, MemberAction::Pause, PlaybackStatus::Paused),
        (PlaybackStatus::Paused, MemberAction::Play, PlaybackStatus::Playing),
    ] {
        let mut app = Desktop::new(two_devices()).await;
        app.plays(before.clone());
        app.run(loaded);
        let clip = app.taps_a_clip(1);
        app.run(|host| {
            member_press(host, before.is_playing(), action);
            assert!(clip.is_over(), "{action:?}");
            clip.says(ClipReport::Ready);
            clip.says(ClipReport::Ended);
        });
        app.pass(20).await;
        assert_eq!(app.status(), after);
    }
}

#[tokio::test]
async fn a_member_never_leaves_the_music_paused_that_waits_for_a_clip() {
    let mut app = Desktop::new(two_devices()).await;
    app.plays(PlaybackStatus::Playing);
    app.run(loaded);
    let clip = app.hears_a_clip();
    let (told, volume) = app.next_update().await;
    assert_eq!((told.song_id.as_deref(), told.is_playing), (Some("s1"), false));
    assert_eq!(volume, Some(true));
    app.run(|host| member_press(host, false, MemberAction::Seek { position_ms: 58_000 }));
    app.pass(20).await;
    app.run(|_| {
        assert!(!clip.is_over());
        clip.says(ClipReport::Ended);
    });
    assert_eq!(app.status(), PlaybackStatus::Playing);
    app.run(|host| assert_eq!(*host.player.position_signal().peek(), 58.0));
}

#[tokio::test]
async fn a_member_has_the_last_word_over_a_clip() {
    // Pause was on its way when the music began to wait.
    for (playing, action, after) in [
        (true, MemberAction::Pause, PlaybackStatus::Paused),
        (false, MemberAction::Play, PlaybackStatus::Playing),
    ] {
        let mut app = Desktop::new(two_devices()).await;
        app.plays(PlaybackStatus::Playing);
        app.run(loaded);
        let clip = app.hears_a_clip();
        app.run(|host| {
            member_press(host, playing, action);
            assert!(clip.is_over(), "{action:?}");
        });
        app.pass(20).await;
        assert_eq!(app.status(), after);
    }
}

#[tokio::test]
async fn member_remote_rejects_an_old_sheet_after_account_change_or_offline_only() {
    let mut app = Desktop::new(two_devices()).await;
    app.run(|host| {
        let mut studio = host.studio;
        let client = studio.member_remote();
        assert_eq!((client.account)(), None);
        studio.config.write().soulbeet_base_url = Some("https://music.example".to_string());
        studio.config.write().auth_token = Some("first".to_string());
        let prior = (client.account)().unwrap();
        studio.account_tasks.peek().invalidate();
        let now = (client.account)().unwrap();
        assert_ne!(prior, now);
        let revoke = (client.revoke)(prior, "revision".into(), "grant".into());
        assert_eq!(revoke.now_or_never(), Some(Err(())));
        studio.core.peek().as_ref().unwrap().set_offline_only(true);
        assert_eq!((client.account)(), None);
        assert_eq!((client.players)(now).now_or_never(), Some(Err(())));
    });
}
