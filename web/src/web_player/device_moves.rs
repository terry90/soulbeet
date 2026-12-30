//! How this tab takes part when the music moves to another device or comes back. The rules are in
//! `ui::MoveMusic`.

#[cfg(feature = "web")]
use std::rc::Rc;

use dioxus::prelude::*;
use shared::client::{ConnectClientMessage, ConnectCommand, ConnectDevice, PlaybackSnapshot};
use shared::device_move::MoveEnd;
use ui::{Auth, DeviceMoves, MoveHost, PlaybackStatus, PlayerContext};

#[cfg(feature = "web")]
use super::connect::take_command;
use super::connect::{
    build_connect_snapshot, build_transfer_snapshot, enter_remote_control_state,
    kept_music, leave_control, local_snapshot,
};
use super::session::{now_epoch_ms, persist_web_session_paused};
use super::studio_context::WebStudioContext;
use super::{ConnectSignals, PlaybackSignals};
#[cfg(feature = "web")]
use super::player_host::WebAudioEngine;

#[derive(Clone)]
pub(super) struct Tab {
    pub auth: Auth,
    pub studio: WebStudioContext,
    pub playback: PlaybackSignals,
    pub connect: ConnectSignals,
    pub player: PlayerContext,
    #[cfg(feature = "web")]
    pub audio: Rc<Option<WebAudioEngine>>,
}

impl Tab {
    /// A queue that another device sent, and the next songs of Endless, must not start here any
    /// more. The rest of a queue whose song plays already is still filled in.
    fn stops_what_is_still_loading(&self) {
        let mut waits_for_endless = self.playback.resume_on_endless_append;
        waits_for_endless.set(None);
        let mut generation = self.studio.transfer_gen;
        let current = *generation.peek();
        if *self.studio.connect_hydration_gen.peek() == Some(current)
            && self.studio.pending_connect_transfer.peek().is_none()
        {
            generation.set(current.wrapping_add(1));
        }
    }
}

impl MoveHost for Tab {
    fn moves(&self) -> DeviceMoves {
        self.studio.device_moves
    }

    fn player(&self) -> PlayerContext {
        self.player
    }

    fn here(&self) -> String {
        self.studio.local_device_id.peek().clone()
    }

    fn devices(&self) -> Vec<ConnectDevice> {
        self.studio.connect_devices.peek().clone()
    }

    fn controlled(&self) -> Option<String> {
        self.connect.controlled_device_id.peek().clone()
    }

    fn is_connected(&self) -> bool {
        self.studio.connect_outbound.peek().is_some()
    }

    fn music_now(&self) -> PlaybackSnapshot {
        let controlled = self.controlled();
        let snapshot = build_transfer_snapshot(
            controlled.as_deref(),
            &self.studio.connect_devices.peek(),
            &self.playback.player_state.peek(),
            *self.playback.position_secs.peek(),
            *self.playback.duration_secs.peek(),
            now_epoch_ms(),
        );
        match controlled {
            None => local_snapshot(&self.studio, snapshot),
            Some(_) => snapshot,
        }
    }

    fn own_music(&self) -> PlaybackSnapshot {
        if self.controlled().is_some() {
            return kept_music(&self.connect.local_backup.peek()).1;
        }
        local_snapshot(&self.studio, build_connect_snapshot(self.player))
    }

    fn pause_here(&self) {
        #[cfg(feature = "web")]
        if let Some(engine) = self.audio.as_ref() {
            engine.pause_and_cancel_restore_autoplay();
            engine.checkpoint_play();
        }
        let mut state = self.playback.player_state;
        if state.peek().status.is_active() {
            state.write().status = PlaybackStatus::Paused;
        }
        self.stops_what_is_still_loading();
        persist_web_session_paused(
            self.player,
            self.auth.peek_user_id().as_deref(),
            self.studio.active_play.peek().clone(),
        );
    }

    fn send(&self, id: String, message: ConnectClientMessage) {
        if !self.studio.pass_on(message) {
            self.moves().unanswered(&id);
        }
    }

    /// The controls of this tab go to the device. Nothing moves.
    fn control(&self, device_id: &str) {
        let devices = self.studio.connect_devices.peek().clone();
        let Some(device) = devices.iter().find(|device| device.device_id == device_id) else {
            return;
        };
        let mut connect = self.connect;
        let mut playback = self.playback;
        self.moves().forget();
        connect.left_devices.write().clear();
        enter_remote_control_state(
            &self.studio,
            #[cfg(feature = "web")]
            self.audio.as_ref().as_ref(),
            #[cfg(feature = "web")]
            self.auth,
            device,
            &mut connect.controlled_device_id,
            &mut connect.remote_queue_window_offset,
            &mut connect.local_backup,
            &mut playback.player_state,
            &mut playback.position_secs,
            &mut playback.duration_secs,
        );
    }

    fn let_go(&self) {
        self.moves().forget();
        leave_control(&self.studio, self.playback, self.connect);
    }

    fn play_there(&self, device: &MoveEnd) {
        let sent = self.studio.pass_on(ConnectClientMessage::SendCommand {
            target_device_id: device.device_id.clone(),
            command: ConnectCommand::Play,
        });
        if !sent {
            self.says_not_reached(&device.name);
        }
    }

    fn keep_out(&self) {
        let mut left_devices = self.connect.left_devices;
        left_devices.write().leave(&self.devices(), &self.here(), self.controlled().as_deref());
    }

    fn take_music(&self, from_device_id: String, shown: PlaybackSnapshot) {
        let was_away = self.playback.player_state.peek().remote_away;
        let music = if was_away {
            let device = self.connect.last_seen_device.peek().clone();
            device.filter(|device| device.device_id == from_device_id).and_then(|device| {
                ui::last_seen_music(
                    &device,
                    *self.playback.position_secs.peek(),
                    now_epoch_ms(),
                    &self.studio.pending_drops.peek(),
                    &self.studio.deleted_song_ids.peek(),
                )
            })
        } else {
            Some(shown)
        };
        leave_control(&self.studio, self.playback, self.connect);
        let Some(music) = music else {
            let mut studio = self.studio;
            studio.show_toast(ui::current_translator().player_connect_back_here());
            return;
        };
        if was_away {
            let mut taken_music = self.connect.taken_music;
            taken_music.set(Some(ui::TakenMusic::from_device(&from_device_id, &music)));
        }
        #[cfg(feature = "web")]
        take_command(
            self.studio,
            self.playback,
            self.connect,
            self.player,
            Rc::clone(&self.audio),
            ConnectCommand::TransferPlayback { from_device_id, snapshot: music, move_id: None },
        );
    }

    fn says_not_reached(&self, device: &str) {
        let mut studio = self.studio;
        studio.show_toast(ui::current_translator().player_connect_not_reached(device));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use futures::channel::mpsc::{unbounded, UnboundedReceiver};
    use shared::client::DevicePlatform;
    use shared::device_move::{MovePhase, MoveReceipt, MOVE_SHOWN_MS};
    use shared::download::AcquireAndPlayRequest;
    use shared::member_remote::{MemberAction, MemberCommand};
    use ui::{DeviceAct, MoveMusic, PlayerCommand, PlayerTrack};

    use super::*;
    use crate::web_player::connect::{
        dispatch_remote_player_command, own_update, take_member_command, PendingConnectTransfer,
    };
    use crate::web_player::player_host::dispatch_local_player_command;
    use crate::web_player::sync_ws::AcquireEffect;
    use crate::web_player::{use_studio, WebStudioProvider};

    const HERE: &str = "web-studio";

    /// The player of the website without sound, and what it sends to the other devices.
    struct Website {
        dom: VirtualDom,
        host: Tab,
        sent: UnboundedReceiver<ConnectClientMessage>,
    }

    impl Website {
        fn new(devices: Vec<ConnectDevice>) -> Self {
            thread_local! {
                static OUT: RefCell<Option<Tab>> = const { RefCell::new(None) };
            }
            #[component]
            fn Probe() -> Element {
                let studio = use_studio();
                let player = use_context::<PlayerContext>();
                let auth = use_context::<Auth>();
                use_hook(|| {
                    let playback = PlaybackSignals {
                        player_state: player.state_signal(),
                        position_secs: player.position_signal(),
                        duration_secs: player.duration_signal(),
                        seek_revision: Signal::new(0),
                        resume_on_endless_append: Signal::new(None),
                        endless_in_flight: Signal::new(false),
                        endless_cooldown: Signal::new(None),
                        endless_empty_key: Signal::new(None),
                        last_synced_endless_settings: Signal::new(None),
                    };
                    let connect = ConnectSignals {
                        controlled_device_id: studio.controlled_device_id,
                        left_devices: Signal::new(Default::default()),
                        last_seen_device: Signal::new(None),
                        taken_music: Signal::new(None),
                        remote_queue_window_offset: Signal::new(0),
                        local_backup: Signal::new(None),
                        remote_vol_debounce_gen: Signal::new(0),
                        local_vol_publish_gen: Signal::new(0),
                    };
                    let host = Tab { auth, studio, playback, connect, player };
                    OUT.with_borrow_mut(|out| *out = Some(host));
                });
                rsx! { ui::FloatingNotice { notices: studio.notices } }
            }
            fn root() -> Element {
                use_context_provider(|| Auth::new(Signal::new(None)));
                rsx! {
                    WebStudioProvider { Probe {} }
                }
            }
            let mut dom = VirtualDom::new(root);
            dom.rebuild_in_place();
            let host = OUT.with_borrow_mut(Option::take).unwrap();
            let (tx, sent) = unbounded();
            let mut tab = Self { dom, host, sent };
            tab.run(|host| {
                let mut studio = host.studio;
                studio.member_volume.set(Some(true));
                studio.connect_outbound.set(Some(tx));
                studio.connect_devices.set(devices);
            });
            tab
        }

        fn run<T>(&mut self, act: impl FnOnce(&Tab) -> T) -> T {
            let host = self.host.clone();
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

        /// The controls go to the kitchen, which plays `song`.
        fn controls(&mut self, song: &str) {
            self.lists_the_kitchen(Some(song));
            self.run(|host| {
                host.does(DeviceAct::Control(Some("kitchen".into())));
            });
            assert_eq!(self.controlled().as_deref(), Some("kitchen"));
            self.moves_sent();
        }

        fn lists_the_kitchen(&mut self, song: Option<&str>) {
            let kitchen = song.map(|song| device("kitchen", true, Some(snapshot(song, true))));
            self.run(|host| {
                let mut studio = host.studio;
                studio.connect_devices.set([device(HERE, false, None)].into_iter().chain(kitchen).collect());
            });
        }

        /// The kitchen leaves the list, or is there again.
        fn is_away(&mut self, away: bool) {
            self.lists_the_kitchen((!away).then_some("s1"));
            self.run(|host| {
                let mut state = host.playback.player_state;
                state.write().remote_away = away;
            });
        }

        /// The notice that is on the screen.
        fn says(&mut self) -> Option<String> {
            self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
            let html = dioxus::ssr::render(&self.dom);
            let (_, said) = html.split_once("class=\"beet-notice-label\">")?;
            Some(said.split("</span>").next().unwrap().to_string())
        }

        /// What was sent to move music, without the state this tab publishes.
        fn moves_sent(&mut self) -> Vec<ConnectClientMessage> {
            let mut moves = Vec::new();
            while let Ok(message) = self.sent.try_recv() {
                if !matches!(message, ConnectClientMessage::UpdateState { .. }) {
                    moves.push(message);
                }
            }
            moves
        }

        fn plays(&mut self, status: PlaybackStatus) {
            self.run(|host| {
                let songs = ["s1", "s2", "s1"].map(|id| PlayerTrack {
                    id: id.into(),
                    title: format!("Song {id}"),
                    ..Default::default()
                });
                let (mut state, mut position) =
                    (host.playback.player_state, host.playback.position_secs);
                state.write().hydrate_restored_session(songs.to_vec(), 2, status);
                position.set(104.0);
            });
        }

        /// The kitchen plays what was sent, and this tab has the controls. Returns the music.
        async fn kitchen_answers(&mut self) -> PlaybackSnapshot {
            let (id, sent) = only_move(self.moves_sent());
            let heard = with_receipt(&sent, &id, true);
            self.run(|host| {
                let mut studio = host.studio;
                studio.connect_devices.set(vec![device("kitchen", true, Some(heard.clone()))]);
                host.heard("kitchen", &heard)
            });
            self.pass(MOVE_SHOWN_MS + 50).await;
            assert_eq!(self.controlled().as_deref(), Some("kitchen"));
            sent
        }

        /// The songs that are shown here, and which of them is the current one.
        fn queue(&mut self) -> (String, Option<usize>) {
            self.run(|host| {
                let state = host.playback.player_state.peek();
                let ids: Vec<_> = state.queue.iter().map(|song| song.id.as_str()).collect();
                (ids.join(" "), state.queue_index)
            })
        }

        fn controlled(&mut self) -> Option<String> {
            self.run(|host| host.connect.controlled_device_id.peek().clone())
        }

        fn status(&mut self) -> PlaybackStatus {
            self.run(|host| host.playback.player_state.peek().status.clone())
        }
    }

    fn snapshot(song: &str, is_playing: bool) -> PlaybackSnapshot {
        serde_json::from_value(serde_json::json!({
            "song_id": song, "title": format!("Song {song}"), "is_playing": is_playing,
            "position_ms": 7_000, "duration_ms": 200_000, "queue_song_ids": [song],
            "queue_index": 0, "volume": 0.5, "updated_at_unix": 1
        }))
        .unwrap()
    }

    fn device(id: &str, is_active: bool, snapshot: Option<PlaybackSnapshot>) -> ConnectDevice {
        ConnectDevice {
            device_id: id.into(),
            name: id.into(),
            platform: DevicePlatform::Desktop,
            is_active,
            last_seen_unix: 0,
            snapshot,
        }
    }

    fn room() -> Vec<ConnectDevice> {
        vec![device(HERE, true, None), device("kitchen", false, None)]
    }

    fn with_receipt(sent: &PlaybackSnapshot, id: &str, settled: bool) -> PlaybackSnapshot {
        let receipt = Some(MoveReceipt { move_id: id.into(), settled });
        PlaybackSnapshot { receipt, ..sent.clone() }
    }

    /// The one move that was sent, its name and its music.
    fn only_move(sent: Vec<ConnectClientMessage>) -> (String, PlaybackSnapshot) {
        let [ConnectClientMessage::TransferTo { target_device_id, snapshot, move_id }] = &sent[..]
        else {
            panic!("{sent:?}");
        };
        assert_eq!(target_device_id, "kitchen");
        (move_id.clone().unwrap(), snapshot.clone())
    }

    #[tokio::test]
    async fn the_music_pauses_here_and_the_controls_follow_only_after_the_other_device_answered() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| {
            host.move_to("kitchen", None);
            host.move_to("kitchen", None);
        });
        assert_eq!(tab.status(), PlaybackStatus::Paused);
        let (id, sent) = only_move(tab.moves_sent());
        assert!(sent.is_playing && sent.receipt.is_none());
        assert_eq!((sent.position_ms, sent.queue_index), (104_000, 2));
        assert_eq!(sent.queue_song_ids, ["s1", "s2", "s1"]);

        // The server believes it at once, and an older one says so without a receipt.
        for believed in [with_receipt(&sent, &id, false), sent.clone()] {
            let list = [device(HERE, false, None), device("kitchen", true, Some(believed))];
            assert!(tab.run(|host| host.listed(&list)), "still open");
        }
        tab.pass(MOVE_SHOWN_MS + 100).await;
        assert_eq!(tab.controlled(), None);

        let heard = with_receipt(&sent, &id, true);
        tab.run(|host| {
            let mut studio = host.studio;
            studio.connect_devices.set(vec![device("kitchen", true, Some(heard.clone()))]);
            host.heard("kitchen", &heard)
        });
        tab.pass(50).await;
        assert_eq!(tab.controlled().as_deref(), Some("kitchen"));
        assert_eq!(tab.status(), PlaybackStatus::Playing, "of the other device");
        assert!(tab.run(|host| host.studio.device_moves.peek()).is_none());
        assert!(tab.moves_sent().is_empty());
    }

    #[tokio::test]
    async fn a_dropped_song_that_waits_for_undo_stays_here_and_comes_back_here() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        let dropped = tab.run(|host| {
            let dropped = host.player.remove_track_from_queue("s2").unwrap();
            host.move_to("kitchen", None);
            dropped
        });
        assert_eq!(tab.kitchen_answers().await.queue_song_ids, ["s1", "s1"]);
        tab.run(|host| {
            let undo = PlayerCommand::RestoreToQueue(Box::new(dropped));
            let there = "kitchen".to_string();
            dispatch_remote_player_command(host.studio, host.playback, host.connect, there, undo);
            host.let_go();
        });
        assert!(tab.moves_sent().is_empty(), "the kitchen hears nothing of it");
        assert_eq!(tab.queue(), ("s1 s2 s1".into(), Some(2)));
    }

    #[tokio::test]
    async fn the_queue_behind_new_picks_stays_here_and_comes_back_here() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| {
            let player = host.player;
            let pick = PlayerTrack { id: "p1".into(), ..Default::default() };
            player.preview(|| player.play_queue(vec![pick], 0));
            host.move_to("kitchen", None);
        });
        assert_eq!(tab.kitchen_answers().await.queue_song_ids, ["p1"]);
        tab.run(|host| host.let_go());
        assert_eq!(tab.queue(), ("p1".into(), Some(0)));
        assert!(tab.run(|host| host.player.leave_preview()));
        assert_eq!(tab.queue(), ("s1 s2 s1".into(), Some(2)));
        let place = tab.run(|host| *host.playback.position_secs.peek());
        assert_eq!((place, tab.status()), (104.0, PlaybackStatus::Paused));
    }

    #[test]
    fn a_song_deleted_on_another_device_has_left_the_queue_here_unless_the_server_kept_it() {
        for (kept, left) in [(false, ("s1 s1", 1)), (true, ("s1 s2 s1", 2))] {
            for behind_a_pick in [false, true] {
                let mut tab = Website::new(room());
                tab.plays(PlaybackStatus::Paused);
                tab.run(|host| {
                    let player = host.player;
                    if behind_a_pick {
                        let pick = PlayerTrack { id: "p1".into(), ..Default::default() };
                        player.preview(|| player.play_queue(vec![pick], 0));
                    }
                    host.control("kitchen");
                    player.song_is_gone("s2");
                    if kept {
                        player.song_is_back("s2");
                    }
                    host.let_go();
                    if behind_a_pick {
                        assert!(player.leave_preview());
                    }
                });
                assert_eq!(tab.queue(), (left.0.into(), Some(left.1)), "behind a pick: {behind_a_pick}");
            }
        }
    }

    #[tokio::test]
    async fn an_older_device_confirms_with_the_song_it_plays() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| host.move_to("kitchen", None));
        assert!(tab.run(|host| host.heard("kitchen", &snapshot("s1", false))), "not yet");
        assert!(tab.run(|host| host.heard("kitchen", &snapshot("s9", true))), "another song");
        tab.pass(MOVE_SHOWN_MS + 100).await;
        assert_eq!(tab.controlled(), None);
        tab.run(|host| host.heard("kitchen", &snapshot("s1", true)));
        tab.pass(50).await;
        assert_eq!(tab.controlled().as_deref(), Some("kitchen"));
    }

    #[test]
    fn a_song_that_is_still_loading_plays_on_there() {
        use ui::Recovery;
        for (status, plays) in [
            (PlaybackStatus::Loading, true),
            (PlaybackStatus::Buffering, true),
            (PlaybackStatus::Recovering(Recovery::Retry), true),
            (PlaybackStatus::Playing, true),
            (PlaybackStatus::Paused, false),
        ] {
            let mut tab = Website::new(room());
            tab.plays(status.clone());
            tab.run(|host| host.move_to("kitchen", None));
            assert_eq!(only_move(tab.moves_sent()).1.is_playing, plays, "{status:?}");
            assert_eq!(tab.status(), PlaybackStatus::Paused, "{status:?}");
        }
    }

    #[test]
    fn songs_that_endless_still_looks_up_do_not_start_here_after_a_move() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Paused);
        let generation = tab.run(|host| {
            let mut state = host.playback.player_state;
            state.write().endless = true;
            let generation = state.peek().queue_generation;
            let mut waits = host.playback.resume_on_endless_append;
            waits.set(Some(generation));
            host.move_to("kitchen", None);
            generation
        });
        assert!(!only_move(tab.moves_sent()).1.is_playing, "it had come to its end");
        tab.run(|host| {
            let found = PlayerTrack { id: "e1".into(), ..Default::default() };
            let command = PlayerCommand::AppendEndless {
                tracks: vec![found],
                expected_generation: generation,
            };
            dispatch_local_player_command(host.studio, host.playback, command);
        });
        assert_eq!(tab.status(), PlaybackStatus::Paused);
    }

    #[test]
    fn a_queue_that_is_still_looked_up_does_not_start_here_after_a_move() {
        for song_plays in [false, true] {
            let mut tab = Website::new(room());
            tab.plays(PlaybackStatus::Playing);
            let goes_on = tab.run(|host| {
                let mut studio = host.studio;
                let generation = *studio.transfer_gen.peek();
                studio.connect_hydration_gen.set(Some(generation));
                if song_plays {
                    let rest = PendingConnectTransfer::hydrating(generation, snapshot("s1", true));
                    studio.pending_connect_transfer.set(Some(rest));
                }
                host.move_to("kitchen", None);
                let now = *studio.transfer_gen.peek();
                now == generation
            });
            assert_eq!(goes_on, song_plays, "only the rest of a queue may still arrive");
        }
    }

    fn member_volume(host: &Tab) -> Option<bool> {
        match own_update(&host.studio, host.player) {
            ConnectClientMessage::UpdateState { member_volume, .. } => member_volume,
            other => panic!("{other:?}"),
        }
    }

    fn member_press(host: &Tab, queue_index: u64, playing: bool, action: MemberAction) {
        let command = MemberCommand { song_id: "s1".into(), queue_index, playing, action };
        take_member_command(&host.studio, host.player, command);
    }

    #[test]
    fn member_remote_respects_browser_volume_support() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        assert_eq!(tab.run(member_volume), Some(true));
        tab.run(|host| {
            let mut studio = host.studio;
            studio.member_volume.set(Some(false));
            assert_eq!(member_volume(host), Some(false));
            let before = host.playback.player_state.peek().volume;
            member_press(host, 2, true, MemberAction::Volume { volume: 0.1 });
            assert_eq!(host.playback.player_state.peek().volume, before);
            member_press(host, 2, true, MemberAction::Pause);
        });
        assert_eq!(tab.status(), PlaybackStatus::Paused);
        assert_eq!(tab.run(member_volume), Some(false));
        tab.run(|host| member_press(host, 2, false, MemberAction::Play));
        assert_eq!(tab.status(), PlaybackStatus::Playing);
    }

    #[test]
    fn member_remote_never_follows_the_browser_to_another_player() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| {
            let mut studio = host.studio;
            let generation = *studio.transfer_gen.peek();
            studio.connect_hydration_gen.set(Some(generation));
            assert_eq!(member_volume(host), None);
            member_press(host, 2, true, MemberAction::Pause);
            studio.connect_hydration_gen.set(None);
        });
        assert_eq!(tab.status(), PlaybackStatus::Playing);
        tab.controls("s1");
        assert_eq!(tab.run(member_volume), None);
        tab.run(|host| member_press(host, 0, true, MemberAction::Pause));
        assert_eq!(tab.status(), PlaybackStatus::Playing);
        assert_eq!(tab.controlled().as_deref(), Some("kitchen"));
        assert!(tab.moves_sent().is_empty(), "never forward a member action");
    }

    #[tokio::test]
    async fn member_remote_cannot_resume_music_while_it_moves_elsewhere() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| host.move_to("kitchen", None));
        assert_eq!(tab.run(member_volume), None);
        tab.run(|host| member_press(host, 2, false, MemberAction::Play));
        assert_eq!(tab.status(), PlaybackStatus::Paused);
        assert!(tab.run(|host| host.studio.device_moves.is_moving()));
    }

    #[test]
    fn member_remote_cannot_start_a_song_that_never_finished_arriving() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Paused);
        assert!(tab.run(|host| host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true))));
        assert_eq!(tab.run(member_volume), None);
        tab.run(|host| member_press(host, 2, false, MemberAction::Play));
        assert_eq!(tab.status(), PlaybackStatus::Paused);
    }

    #[test]
    fn member_remote_cannot_resume_a_queue_that_was_sent_away() {
        let mut spoken = snapshot("s1", false);
        let played = spoken.clone();
        spoken.moved_away = true;
        assert!(!crate::web_player::connect::snapshots_visibly_equal(Some(&played), Some(&spoken)));
        let mut tab = Website::new(vec![device(HERE, true, Some(spoken))]);
        tab.plays(PlaybackStatus::Paused);
        tab.run(|host| member_press(host, 2, false, MemberAction::Play));
        assert_eq!(tab.status(), PlaybackStatus::Paused);
    }

    #[test]
    fn what_this_tab_says_about_itself_carries_its_answer() {
        let mut tab = Website::new(room());
        let said = |tab: &mut Website, status: PlaybackStatus| {
            tab.plays(status);
            tab.run(|host| match own_update(&host.studio, host.player) {
                ConnectClientMessage::UpdateState { snapshot, .. } => snapshot.receipt,
                other => panic!("{other:?}"),
            })
        };
        assert_eq!(said(&mut tab, PlaybackStatus::Paused), None);
        assert!(tab.run(|host| host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true))));
        let receipt = |settled| Some(MoveReceipt { move_id: "m1".into(), settled });
        assert_eq!(said(&mut tab, PlaybackStatus::Loading), receipt(false));
        assert_eq!(said(&mut tab, PlaybackStatus::Playing), receipt(true));
    }

    #[tokio::test]
    async fn a_paused_song_stays_paused() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Paused);
        tab.run(|host| host.move_to("kitchen", None));
        let (id, sent) = only_move(tab.moves_sent());
        assert!(!sent.is_playing);
        assert!(tab.run(|host| host.heard("kitchen", &with_receipt(&sent, &id, true))));
        tab.pass(MOVE_SHOWN_MS + 100).await;
        assert_eq!(tab.controlled().as_deref(), Some("kitchen"));
    }

    #[tokio::test]
    async fn without_an_answer_the_listener_decides_and_the_song_stands_where_it_was() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| host.move_to("kitchen", None));
        let (first, _) = only_move(tab.moves_sent());
        tab.run(|host| host.studio.device_moves.unanswered(&first));
        assert_eq!(tab.status(), PlaybackStatus::Paused, "nothing starts by itself");

        tab.run(|host| {
            host.move_again();
            host.move_again();
        });
        let (second, sent) = only_move(tab.moves_sent());
        assert_ne!(first, second);
        assert!(sent.is_playing, "as it was when it left");
        assert_eq!((sent.position_ms, sent.queue_index), (104_000, 2));

        tab.run(|host| {
            host.studio.device_moves.unanswered(&second);
            host.stay();
        });
        assert_eq!(tab.status(), PlaybackStatus::Playing);
        assert_eq!(tab.run(|host| *host.playback.position_secs.peek()), 104.0);
        tab.run(|host| host.heard("kitchen", &with_receipt(&sent, &second, true)));
        tab.pass(100).await;
        assert_eq!(tab.controlled(), None, "too late");
        assert!(tab.moves_sent().is_empty());
    }

    #[tokio::test]
    async fn a_late_answer_confirms_the_move() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| host.move_to("kitchen", None));
        let (id, sent) = only_move(tab.moves_sent());
        tab.run(|host| {
            host.studio.device_moves.unanswered(&id);
            host.heard("kitchen", &with_receipt(&sent, &id, true));
        });
        tab.pass(50).await;
        assert_eq!(tab.controlled().as_deref(), Some("kitchen"));
    }

    #[test]
    fn a_device_that_is_gone_or_out_of_reach_changes_nothing() {
        for cut in [false, true] {
            let mut tab = Website::new(room());
            tab.plays(PlaybackStatus::Playing);
            tab.run(|host| {
                let mut studio = host.studio;
                if cut {
                    studio.connect_outbound.set(None);
                } else {
                    studio.connect_devices.set(vec![device(HERE, true, None)]);
                }
                host.move_to("kitchen", None);
            });
            assert_eq!(tab.status(), PlaybackStatus::Playing);
            assert!(tab.run(|host| host.studio.device_moves.peek()).is_none());
            assert!(tab.moves_sent().is_empty());
        }
    }

    #[test]
    fn a_device_that_leaves_in_the_middle_ends_the_waiting() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| {
            host.move_to("kitchen", None);
            assert!(host.listed(&[device(HERE, true, None)]));
        });
        let open = tab.run(|host| host.studio.device_moves.peek()).unwrap();
        assert_eq!(open.phase, MovePhase::Unanswered);
        assert_eq!(tab.status(), PlaybackStatus::Paused);
    }

    #[tokio::test]
    async fn the_music_of_the_controlled_device_moves_on_to_a_third_one() {
        let living = device("living", true, Some(snapshot("s5", true)));
        let mut tab = Website::new(vec![device(HERE, false, None), device("kitchen", false, None), living]);
        tab.plays(PlaybackStatus::Paused);
        tab.run(|host| host.control("living"));
        tab.run(|host| host.move_to("kitchen", None));
        assert_eq!(tab.controlled().as_deref(), Some("living"), "until the other one answers");
        let (id, sent) = only_move(tab.moves_sent());
        assert_eq!(sent.song_id.as_deref(), Some("s5"));
        let open = tab.run(|host| host.studio.device_moves.peek()).unwrap();
        assert_eq!(open.from.unwrap().device_id, "living");
        tab.run(|host| host.heard("kitchen", &with_receipt(&sent, &id, true)));
        tab.pass(MOVE_SHOWN_MS + 100).await;
        assert_eq!(tab.controlled().as_deref(), Some("kitchen"));
        assert!(tab.run(|host| host.connect.local_backup.peek().is_some()));
    }

    #[test]
    fn music_that_leaves_a_device_that_is_away_is_still_known_to_come_from_there() {
        let living = device("living", true, Some(snapshot("s5", true)));
        let mut tab = Website::new(vec![device(HERE, false, None), device("kitchen", false, None), living]);
        tab.run(|host| {
            host.control("living");
            let mut devices = host.studio.connect_devices;
            devices.write().retain(|device| device.device_id != "living");
            host.move_to("kitchen", None);
        });
        assert_eq!(only_move(tab.moves_sent()).1.song_id.as_deref(), Some("s5"));
        let from = tab.run(|host| host.studio.device_moves.peek()).unwrap().from;
        assert_eq!(from.map(|end| end.name).as_deref(), Some("living"));
    }

    #[test]
    fn coming_home_asks_once_and_never_stops_a_third_device() {
        let kitchen = |active| device("kitchen", active, Some(snapshot("s5", true)));
        let mut tab = Website::new(vec![device(HERE, false, None), kitchen(true)]);
        tab.run(|host| {
            host.control("kitchen");
            host.bring_here(None);
            host.bring_here(None);
        });
        assert_eq!(tab.moves_sent(), [ConnectClientMessage::ClaimActive]);
        assert_eq!(tab.controlled().as_deref(), Some("kitchen"), "until its music arrives");
        tab.run(|host| host.let_go());
        assert!(tab.moves_sent().is_empty());

        // Its music was asked for without control, so Play of this tab is not for it.
        tab.run(|host| {
            host.bring_here(None);
            host.stay();
        });
        let play = ConnectCommand::Play;
        assert_eq!(
            tab.moves_sent(),
            [
                ConnectClientMessage::ClaimActive,
                ConnectClientMessage::SendCommand { target_device_id: "kitchen".into(), command: play },
            ]
        );
        tab.run(|host| host.bring_here(None));
        let arriving = snapshot("s5", true);
        assert!(tab.run(|host| host.studio.device_moves.arrives(None, &arriving)));
        assert!(tab.run(|host| host.studio.device_moves.peek()).is_none());

        let living = device("living", true, Some(snapshot("s7", true)));
        let mut tab = Website::new(vec![device(HERE, false, None), kitchen(false), living]);
        tab.run(|host| {
            host.control("kitchen");
            host.bring_here(None);
        });
        assert!(tab.moves_sent().is_empty());
    }

    #[test]
    fn songs_that_are_still_looked_up_for_an_earlier_press_do_not_start_after_a_move() {
        let mut tab = Website::new(vec![device(HERE, false, None), device("kitchen", true, Some(snapshot("s1", true)))]);
        tab.plays(PlaybackStatus::Playing);
        let steps: [fn(&Tab); 3] = [
            |host| host.move_to("kitchen", None),
            |host| {
                let id = host.studio.device_moves.peek().unwrap().id;
                host.studio.device_moves.unanswered(&id);
                host.move_again();
            },
            |host| {
                host.studio.device_moves.forget();
                host.bring_here(None);
            },
        ];
        for step in steps {
            let (before, after) = tab.run(|host| {
                let before = host.player.music_choice();
                step(host);
                (before, host.player.music_choice())
            });
            assert_ne!(before, after);
            assert!(tab.run(|host| host.studio.device_moves.is_moving()), "and the move stays open");
        }
    }

    #[test]
    fn music_that_is_there_already_gives_way_only_to_a_listener_who_saw_it() {
        let holds = |song: &str| {
            vec![device(HERE, true, None), device("kitchen", false, Some(snapshot(song, false)))]
        };
        let mut tab = Website::new(holds("s8"));
        tab.plays(PlaybackStatus::Playing);
        let asks = |tab: &mut Website, replaces: Option<&str>| {
            tab.run(|host| {
                host.move_to("kitchen", replaces);
                let open = host.studio.device_moves.question();
                open.map(|open| (open.device.device_id, ui::gives_way(&open.held)))
            })
        };
        let about = |song: &str| Some(("kitchen".to_string(), song.to_string()));
        assert_eq!(asks(&mut tab, None), about("s8"));
        tab.run(|host| {
            let mut studio = host.studio;
            studio.connect_devices.set(holds("s9"));
        });
        assert_eq!(asks(&mut tab, Some("s8")), about("s9"), "it has other music by now");
        assert_eq!(tab.status(), PlaybackStatus::Playing);
        assert!(tab.moves_sent().is_empty());

        assert_eq!(asks(&mut tab, Some("s9")), None);
        assert_eq!(tab.status(), PlaybackStatus::Paused);
        only_move(tab.moves_sent());
    }

    #[test]
    fn a_question_is_over_when_the_listener_chooses_other_music() {
        let kitchen = device("kitchen", false, Some(snapshot("s8", false)));
        let mut tab = Website::new(vec![device(HERE, true, None), kitchen]);
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| host.move_to("kitchen", None));
        assert!(tab.run(|host| host.studio.device_moves.question()).is_some());
        tab.run(|host| host.player.set_volume(0.2));
        assert!(tab.run(|host| host.studio.device_moves.question()).is_some(), "the same music");
        tab.run(|host| host.player.next());
        assert!(tab.run(|host| host.studio.device_moves.question()).is_none());
    }

    #[test]
    fn music_that_was_moved_away_does_not_ask_on_its_way_home() {
        for (moved_away, asks) in [(true, false), (false, true)] {
            let mut tab = Website::new(room());
            tab.plays(PlaybackStatus::Paused);
            tab.run(|host| {
                let mut left = host.own_music();
                left.moved_away = moved_away;
                let mut studio = host.studio;
                studio.connect_devices.set(vec![
                    device(HERE, false, Some(left)),
                    device("kitchen", true, Some(snapshot("s5", true))),
                ]);
                host.control("kitchen");
                host.bring_here(None);
            });
            assert_eq!(tab.run(|host| host.studio.device_moves.question()).is_some(), asks);
            assert_eq!(tab.moves_sent().len(), usize::from(!asks));
        }
    }

    #[test]
    fn coming_home_does_not_replace_the_music_that_is_here_without_a_question() {
        for reachable in [true, false] {
            let kitchen = device("kitchen", true, Some(snapshot("s5", true)));
            let mut tab = Website::new(vec![device(HERE, false, None), kitchen]);
            tab.plays(PlaybackStatus::Paused);
            tab.run(|host| {
                host.control("kitchen");
                if !reachable {
                    let mut studio = host.studio;
                    studio.connect_devices.set(Vec::new());
                }
                host.bring_here(None);
            });
            let open = tab.run(|host| host.studio.device_moves.question()).unwrap();
            let device = open.device.device_id.as_str();
            assert_eq!((device, ui::gives_way(&open.held).as_str()), (HERE, "s1"));
            assert_eq!(tab.controlled().as_deref(), Some("kitchen"));
            assert!(tab.moves_sent().is_empty());
        }

        let kitchen = device("kitchen", true, Some(snapshot("s5", true)));
        let mut tab = Website::new(vec![device(HERE, false, None), kitchen]);
        tab.plays(PlaybackStatus::Paused);
        tab.run(|host| {
            host.control("kitchen");
            host.bring_here(Some("s1"));
        });
        assert_eq!(tab.moves_sent(), [ConnectClientMessage::ClaimActive]);
        tab.run(|host| {
            let id = host.studio.device_moves.peek().unwrap().id;
            host.studio.device_moves.unanswered(&id);
            host.move_again();
        });
        assert_eq!(tab.moves_sent(), [ConnectClientMessage::ClaimActive], "agreed already");
    }

    #[test]
    fn a_device_without_music_only_gives_the_controls_back() {
        let mut nothing = snapshot("s1", false);
        nothing.song_id = None;
        nothing.queue_song_ids.clear();
        nothing.queue_tracks.clear();
        let kitchen = device("kitchen", true, Some(nothing));
        let mut tab = Website::new(vec![device(HERE, false, None), kitchen]);
        tab.plays(PlaybackStatus::Paused);
        tab.run(|host| {
            host.control("kitchen");
            host.bring_here(None);
        });
        assert_eq!(tab.controlled(), None);
        assert!(tab.moves_sent().is_empty());
    }

    #[test]
    fn music_that_waits_for_one_device_still_plays_when_it_goes_to_another() {
        let mut tab = Website::new(vec![device(HERE, true, None), device("living", false, None), device("kitchen", false, None)]);
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| {
            host.move_to("living", None);
            let id = host.studio.device_moves.peek().unwrap().id;
            host.studio.device_moves.unanswered(&id);
        });
        tab.moves_sent();
        tab.run(|host| host.move_to("kitchen", None));
        assert!(only_move(tab.moves_sent()).1.is_playing);
    }

    #[test]
    fn a_move_belongs_to_the_account_that_asked_for_it() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| host.move_to("kitchen", None));
        let (id, sent) = only_move(tab.moves_sent());
        tab.run(|host| {
            host.studio.device_moves.reset();
            assert!(!host.heard("kitchen", &with_receipt(&sent, &id, true)));
        });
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
            let mut tab = Website::new(room());
            tokio::time::pause();
            let arrives = |id: &'static str| {
                move |host: &Tab| host.studio.device_moves.arrives(Some(id), &snapshot("s1", true))
            };
            assert!(tab.run(arrives("m1")));
            tab.plays(PlaybackStatus::Loading);
            tab.run(|host| host.loses_the_others());
            assert_eq!(tab.status(), PlaybackStatus::Paused, "{about}");
            tokio::time::advance(Duration::from_secs(seconds)).await;
            tab.run(|host| host.listed(&[]));
            assert_eq!(tab.status(), PlaybackStatus::Paused, "{about}: nobody has said anything");
            tab.run(|host| host.listed(&first_list(active, waits)));
            assert_eq!(tab.status().is_active(), plays, "{about}");
            if !plays {
                tab.run(|host| host.player.toggle_play_pause());
                assert!(tab.status().is_active(), "{about}: Play works");
                assert!(tab.run(arrives("m2")), "{about}: Try again");
                assert!(!tab.run(|host| host.studio.device_moves.holds()), "{about}");
            }
            tokio::time::resume();
        }
    }

    /// The connection is back in time and the song goes on. It may still load for a while.
    #[tokio::test]
    async fn a_song_that_goes_on_after_a_break_plays_for_the_others_only_when_it_is_heard() {
        let mut tab = Website::new(room());
        let says = |tab: &mut Website| {
            tab.run(|host| match own_update(&host.studio, host.player) {
                ConnectClientMessage::UpdateState { snapshot, .. } => {
                    (snapshot.is_playing, snapshot.receipt)
                }
                other => panic!("{other:?}"),
            })
        };
        let answer = |settled| (settled, Some(MoveReceipt { move_id: "m1".into(), settled }));
        tokio::time::pause();
        assert!(tab.run(|host| host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true))));
        tab.plays(PlaybackStatus::Loading);
        for about in ["the first break", "the second break"] {
            tab.run(|host| host.loses_the_others());
            assert_eq!(tab.status(), PlaybackStatus::Paused, "{about}");
            tokio::time::advance(Duration::from_secs(3)).await;
            tab.run(|host| host.listed(&first_list(true, Some("m1"))));
            assert_eq!(says(&mut tab), answer(false), "{about}: it goes on and is not heard yet");
            assert_eq!(tab.status(), PlaybackStatus::Loading, "{about}");
        }
        tab.plays(PlaybackStatus::Playing);
        assert_eq!(says(&mut tab), answer(true));
    }

    /// Music that plays, and music that was asked for on this device.
    #[tokio::test]
    async fn a_break_stops_nothing_that_the_listener_hears_or_chose_here() {
        let mut tab = Website::new(room());
        tab.run(|host| host.studio.device_moves.arrives(Some("m1"), &snapshot("s1", true)));
        tab.plays(PlaybackStatus::Playing);
        tab.run(|host| host.loses_the_others());
        assert_eq!(tab.status(), PlaybackStatus::Playing);

        let kitchen = device("kitchen", true, Some(snapshot("s1", true)));
        let mut tab = Website::new(vec![device(HERE, false, None), kitchen]);
        tab.run(|host| {
            host.bring_here(None);
            assert!(host.studio.device_moves.arrives(None, &snapshot("s1", true)));
        });
        tab.plays(PlaybackStatus::Loading);
        tab.run(|host| host.loses_the_others());
        assert_eq!(tab.status(), PlaybackStatus::Loading);
    }

    #[tokio::test]
    async fn one_star_is_refused_while_the_other_device_is_away_and_goes_with_the_player_here() {
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.controls("s1");
        let rate = |host: &Tab, stars| {
            let mut studio = host.studio;
            let track = PlayerTrack { id: "s1".into(), title: "Song s1".into(), ..Default::default() };
            studio.rate_track(host.auth, host.player, track, stars);
        };
        let stars = |tab: &mut Website| tab.run(|host| host.player.current_track().map(|song| song.rating));
        let undo = |tab: &mut Website| tab.run(|host| host.studio.undo.peek("one-star:s1").is_some());

        tab.is_away(true);
        for given in [4, 1] {
            tab.run(|host| rate(host, given));
            assert_eq!(tab.says().as_deref(), Some("Couldn’t reach kitchen. Nothing was changed."), "{given}");
            assert_eq!((stars(&mut tab), undo(&mut tab)), (Some(0), false), "{given}");
        }

        tab.is_away(false);
        tab.run(|host| rate(host, 1));
        assert_eq!((stars(&mut tab), undo(&mut tab)), (Some(1), true));
        tab.is_away(true);
        assert!(undo(&mut tab), "Undo stays when the device goes away");
        tab.run(|host| host.does(DeviceAct::Control(None)));
        assert_eq!(tab.queue(), ("s1 s2 s1".into(), Some(2)));
        assert_eq!((stars(&mut tab), undo(&mut tab)), (Some(1), true), "the player that waited here");
        tab.run(|host| host.studio.undo.undo("one-star:s1"));
        assert_eq!((stars(&mut tab), undo(&mut tab)), (Some(0), false));
    }

    #[tokio::test]
    async fn a_song_that_came_is_called_playing_only_where_it_really_plays() {
        let came = |tab: &mut Website| {
            let request = AcquireAndPlayRequest {
                artist: "Hollow Pines".into(),
                title: "Cold Frame".into(),
                album: None,
                recording_mbid: None,
                release_mbid: None,
                duration_s: None,
                prefer_fast: true,
                play_now: Some(true),
                key: None,
                disc: None,
                position: None,
            };
            tab.run(|host| {
                let effect = AcquireEffect::Play {
                    key: "cold-frame".into(),
                    request: Rc::new(request),
                    song_id: "s9".into(),
                    codec: None,
                    music_choice: None,
                    already_owned: false,
                };
                let mut studio = host.studio;
                studio.apply_acquire_effect(host.player, Some(effect));
            });
            (tab.says(), tab.moves_sent().len())
        };
        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        assert_eq!(came(&mut tab), (Some("Playing Cold Frame".into()), 0), "here");

        let mut tab = Website::new(room());
        tab.plays(PlaybackStatus::Playing);
        tab.controls("s1");
        assert_eq!(came(&mut tab), (None, 1), "the other device says it itself");

        tab.is_away(true);
        let not_reached = "Couldn’t reach kitchen. Nothing was changed.";
        assert_eq!(came(&mut tab), (Some(not_reached.into()), 0), "it plays nowhere");
    }
}
