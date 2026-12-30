//! Music that moves from one device to another, as the room sees it.

use shared::device_move::{on_device_tap, DeviceTap};

use super::tests::{recv_for, sample_snapshot};
use super::*;

type Inbox = broadcast::Receiver<ConnectEnvelope>;

struct Room {
    hub: ConnectHub,
    user: UserId,
    conns: HashMap<&'static str, u64>,
}

impl Room {
    /// `browser` plays song `a`, the others are idle.
    async fn new(devices: &[&'static str]) -> (Self, Vec<Inbox>) {
        let mut room =
            Self { hub: ConnectHub::new(), user: UserId::new("alice"), conns: HashMap::new() };
        let mut inboxes = Vec::new();
        for device in devices {
            inboxes.push(room.join(device).await);
        }
        room.says("browser", sample_snapshot("a", true)).await;
        for (device, inbox) in devices.iter().zip(&mut inboxes) {
            recv_for(inbox, device);
        }
        (room, inboxes)
    }

    async fn join(&mut self, device: &'static str) -> Inbox {
        let (conn, _, _, inbox) = self
            .hub
            .register(&self.user, device.into(), device.into(), DevicePlatform::Web)
            .await;
        self.conns.insert(device, conn);
        inbox
    }

    async fn leave(&mut self, device: &'static str) {
        self.hub.unregister(&self.user, device, self.conns[device]).await;
    }

    async fn says(&self, device: &'static str, snapshot: PlaybackSnapshot) {
        let conn = self.conns[device];
        self.hub
            .update_state_conn(&self.user, device, conn, device, DevicePlatform::Web, snapshot, None)
            .await;
    }

    async fn moves(&self, from: &'static str, to: &str, id: Option<&str>, sent: PlaybackSnapshot) {
        let (conn, id) = (self.conns[from], id.map(str::to_string));
        self.hub
            .transfer_to_conn(&self.user, from, conn, from, DevicePlatform::Web, to, sent, id)
            .await;
    }

    async fn claims(&self, device: &'static str) {
        let conn = self.conns[device];
        self.hub
            .claim_active_conn(&self.user, device, conn, device, DevicePlatform::Web)
            .await;
    }

    async fn heartbeat(&self, device: &'static str) -> ConnStatus {
        let conn = self.conns[device];
        self.hub.heartbeat_conn(&self.user, device, conn, device, DevicePlatform::Web).await
    }

    /// Nobody has said a word for so long that the list is empty. The connections stay open.
    async fn falls_asleep(&self) {
        self.hub.prune_stale(-1).await;
    }

    /// Whether another song may only replace the music of `device` after a question.
    async fn asks(&self, device: &str) -> bool {
        let devices = self.hub.devices_for(&self.user).await;
        match on_device_tap(device, &devices, Some("another song")) {
            DeviceTap::Ask => true,
            DeviceTap::Move => false,
            other => panic!("{device}: {other:?}"),
        }
    }

    async fn of(&self, device: &str) -> ConnectDevice {
        let devices = self.hub.devices_for(&self.user).await;
        devices.into_iter().find(|d| d.device_id == device).unwrap()
    }

    /// The server has waited this much longer for every pause it asked for.
    async fn waits(&self, ms: i64) {
        let mut rooms = self.hub.rooms.write().await;
        for entry in rooms.get_mut(&self.user).unwrap().devices.values_mut() {
            entry.pause_ack_since_ms = entry.pause_ack_since_ms.map(|since| since - ms);
        }
    }

    /// The kitchen is sent the music of the browser, nobody answers, and Play here is pressed.
    async fn moves_in_vain(&self, ids: &[&str]) {
        for id in ids {
            self.moves("browser", "kitchen", Some(id), sample_snapshot("a", true)).await;
            self.says("browser", written(0, sample_snapshot("a", false))).await;
        }
        self.says("browser", written(0, sample_snapshot("a", true))).await;
    }

    /// The kitchen loses its connection and comes back.
    async fn kitchen_is_back(&mut self, inboxes: &mut [Inbox]) {
        self.leave("kitchen").await;
        inboxes[1] = self.join("kitchen").await;
    }

    async fn browser_plays_on(&self, inboxes: &mut [Inbox]) {
        assert_eq!(told(&mut inboxes[0], "browser"), [""; 0]);
        let browser = self.of("browser").await;
        assert!(browser.is_active && browser.snapshot.unwrap().is_playing);
        assert!(!self.of("kitchen").await.snapshot.unwrap().is_playing);
    }
}

/// `snapshot` as its device wrote it, `later` ms after now or before it.
fn written(later: i64, snapshot: PlaybackSnapshot) -> PlaybackSnapshot {
    let updated_at_ms = ConnectHub::now_ms() + later;
    PlaybackSnapshot { updated_at_ms, updated_at_unix: updated_at_ms / 1000, ..snapshot }
}

fn answers(id: &str, settled: bool, snapshot: PlaybackSnapshot) -> PlaybackSnapshot {
    PlaybackSnapshot { receipt: Some(MoveReceipt { move_id: id.into(), settled }), ..snapshot }
}

/// The commands for `device`: `play a (m1)` for a transfer, `pause`.
fn told(inbox: &mut Inbox, device: &str) -> Vec<String> {
    recv_for(inbox, device)
        .into_iter()
        .filter_map(|event| match event {
            ConnectServerEvent::Command { command, .. } => Some(match command {
                ConnectCommand::TransferPlayback { snapshot, move_id, .. } => {
                    assert_eq!(snapshot.receipt, None, "a command answers nothing");
                    let song = snapshot.song_id.unwrap();
                    let id = move_id.map(|id| format!(" ({id})")).unwrap_or_default();
                    format!("{} {song}{id}", if snapshot.is_playing { "play" } else { "hold" })
                }
                ConnectCommand::Pause => "pause".into(),
                other => format!("{other:?}"),
            }),
            _ => None,
        })
        .collect()
}

/// What `device` hears `about` another one: the receipts in its own words, not in a list.
fn heard(inbox: &mut Inbox, device: &str, about: &str) -> Vec<Option<MoveReceipt>> {
    recv_for(inbox, device)
        .into_iter()
        .filter_map(|event| match event {
            ConnectServerEvent::PlaybackUpdated { device_id, snapshot } if device_id == about => {
                Some(snapshot.receipt)
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_move_reaches_the_device_with_its_id_and_the_answer_comes_back() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.moves("browser", "kitchen", Some(" m1 "), sample_snapshot("a", true)).await;
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["play a (m1)"]);
    assert_eq!(told(&mut inboxes[0], "browser"), [""; 0]);

    // The room only believes so far that the music is there.
    let kitchen = room.of("kitchen").await.snapshot.unwrap();
    assert!(kitchen.is_playing && !kitchen.is_heard());
    let asked = |settled| Some(MoveReceipt { move_id: "m1".into(), settled });
    assert_eq!(kitchen.receipt, asked(false));

    room.says("kitchen", answers("m1", false, sample_snapshot("a", false))).await;
    room.says("kitchen", answers(" m1", true, sample_snapshot("a", true))).await;
    assert_eq!(heard(&mut inboxes[0], "browser", "kitchen"), [asked(false), asked(true)]);
    assert!(room.of("kitchen").await.snapshot.unwrap().is_heard());

    // Back again: what comes home is no answer to anything.
    room.hub.claim_active(&room.user, "browser").await;
    assert_eq!(told(&mut inboxes[0], "browser"), ["play a"]);
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["pause"]);
}

#[tokio::test]
async fn a_move_of_an_older_client_and_the_answer_of_an_older_device_still_work() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
    room.moves("browser", "kitchen", None, sample_snapshot("a", false)).await;
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["hold a"]);
    let kitchen = room.of("kitchen").await.snapshot.unwrap();
    assert!(kitchen.receipt.is_some_and(|receipt| !receipt.settled), "nobody has answered");

    room.says("kitchen", sample_snapshot("a", false)).await;
    assert_eq!(heard(&mut inboxes[0], "browser", "kitchen"), [None]);
    assert_eq!(room.of("kitchen").await.snapshot.unwrap().receipt, None);

    // The receipt of an earlier move does not travel on with the music.
    let sent = answers("m0", true, sample_snapshot("a", true));
    room.moves("kitchen", "phone", None, sent).await;
    assert_eq!(told(&mut inboxes[2], "phone"), ["play a"]);
    let no_id = answers(" ", true, sample_snapshot("a", true));
    room.says("phone", no_id).await;
    assert_eq!(room.of("phone").await.snapshot.unwrap().receipt, None);
}

#[tokio::test]
async fn a_move_to_a_device_that_left_changes_nothing_and_tells_only_the_sender() {
    let (mut room, mut inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
    room.leave("kitchen").await;
    for (inbox, device) in inboxes.iter_mut().zip(["browser", "kitchen", "phone"]) {
        recv_for(inbox, device);
    }
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    let list = recv_for(&mut inboxes[0], "browser");
    assert!(matches!(
        &list[..],
        [ConnectServerEvent::DeviceList { devices, .. }] if devices.iter().all(|d| d.device_id != "kitchen")
    ), "{list:?}");
    assert!(recv_for(&mut inboxes[2], "phone").is_empty());
    let browser = room.of("browser").await;
    assert!(browser.is_active && browser.snapshot.unwrap().is_playing);
}

#[tokio::test]
async fn a_song_that_is_kept_during_a_move_is_no_answer() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    let waits = PlaybackSnapshot { is_pending_discovery: true, ..sample_snapshot("a", true) };
    room.moves("browser", "kitchen", Some("m1"), waits).await;
    recv_for(&mut inboxes[0], "browser");
    room.hub.song_kept(&room.user, "a").await;
    let heard = heard(&mut inboxes[0], "browser", "kitchen");
    assert!(heard.iter().all(|r| r.as_ref().is_some_and(|r| !r.settled)), "{heard:?}");
}

#[tokio::test]
async fn a_song_kept_while_a_device_sleeps_stays_kept_on_waking() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
    for (device, song) in [("kitchen", "a"), ("phone", "b")] {
        let waits = PlaybackSnapshot { is_pending_discovery: true, ..sample_snapshot(song, false) };
        room.says(device, waits).await;
    }
    room.falls_asleep().await;
    room.heartbeat("browser").await;
    recv_for(&mut inboxes[0], "browser");
    room.hub.song_kept(&room.user, "a").await;
    room.hub.song_kept(&room.user, "a").await;
    assert!(recv_for(&mut inboxes[0], "browser").is_empty());
    for device in ["kitchen", "phone"] {
        assert_eq!(room.heartbeat(device).await, ConnStatus::ReRegistered);
    }
    assert!(!room.of("kitchen").await.snapshot.unwrap().is_pending_discovery);
    assert!(room.of("phone").await.snapshot.unwrap().is_pending_discovery);
}

#[tokio::test]
async fn a_song_kept_while_a_move_is_disconnected_stays_kept_on_reconnect() {
    let (mut room, _inboxes) = Room::new(&["browser", "kitchen"]).await;
    let waits = PlaybackSnapshot { is_pending_discovery: true, ..sample_snapshot("a", true) };
    room.moves("browser", "kitchen", Some("m1"), waits).await;
    room.leave("kitchen").await;
    room.hub.song_kept(&room.user, "a").await;
    assert_eq!(room.kitchen_reads().await, waits_for("m1"));
    assert!(!room.of("kitchen").await.snapshot.unwrap().is_pending_discovery);
}

/// The listener did not wait and plays on in the browser. The kitchen was away and starts late.
#[tokio::test]
async fn a_late_start_does_not_take_the_music_from_where_the_listener_chose_it() {
    let (mut room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.says("browser", sample_snapshot("a", false)).await;
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    room.leave("kitchen").await;
    room.says("browser", sample_snapshot("a", true)).await;
    recv_for(&mut inboxes[0], "browser");

    let mut kitchen = room.join("kitchen").await;
    room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
    assert_eq!(told(&mut kitchen, "kitchen"), ["pause"]);
    assert_eq!(told(&mut inboxes[0], "browser"), [""; 0]);
    assert!(room.of("browser").await.is_active);
    assert!(!room.of("kitchen").await.snapshot.unwrap().is_playing);

    // It obeys. Whoever presses play there afterwards is heard like everybody else.
    room.says("kitchen", answers("m1", true, sample_snapshot("a", false))).await;
    room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
    assert!(room.of("kitchen").await.is_active);
    assert_eq!(told(&mut inboxes[0], "browser"), ["pause"]);
}

#[tokio::test]
async fn a_late_start_counts_while_the_listener_still_waits() {
    let (mut room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.says("browser", sample_snapshot("a", false)).await;
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    room.leave("kitchen").await;
    let mut kitchen = room.join("kitchen").await;
    // A second try to the same device does not give up on the first one.
    room.moves("browser", "kitchen", Some("m2"), sample_snapshot("a", true)).await;
    room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
    assert_eq!(told(&mut kitchen, "kitchen"), ["play a (m2)"]);
    assert!(room.of("kitchen").await.is_active);
    let answered = heard(&mut inboxes[0], "browser", "kitchen");
    assert!(answered.contains(&Some(MoveReceipt { move_id: "m1".into(), settled: true })));
}

#[tokio::test]
async fn two_clients_that_move_at_once_leave_one_device_playing() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen", "phone", "tv"]).await;
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    room.moves("phone", "tv", Some("m2"), sample_snapshot("a", true)).await;
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["play a (m1)", "pause"]);
    assert_eq!(told(&mut inboxes[3], "tv"), ["play a (m2)"]);

    // The kitchen had started when the pause was still on its way.
    room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
    room.says("tv", answers("m2", true, sample_snapshot("a", true))).await;
    assert!(room.of("tv").await.is_active);
    assert_eq!(told(&mut inboxes[3], "tv"), [""; 0]);
    let playing: Vec<String> = room
        .hub
        .devices_for(&room.user)
        .await
        .into_iter()
        .filter(|d| d.snapshot.as_ref().is_some_and(|s| s.is_playing))
        .map(|d| d.device_id)
        .collect();
    assert_eq!(playing, ["tv"]);
}

/// The kitchen is slow. The listener takes the music back, and then wants it there after all.
#[tokio::test]
async fn an_answer_to_an_earlier_move_does_not_stop_the_one_that_was_asked_since() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    room.says("browser", sample_snapshot("a", false)).await;
    room.says("browser", sample_snapshot("a", true)).await;
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["play a (m1)", "pause"]);

    room.moves("browser", "kitchen", Some("m3"), sample_snapshot("a", true)).await;
    room.says("kitchen", answers("m1", false, sample_snapshot("a", false))).await;
    room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["play a (m3)"]);
    room.says("kitchen", answers("m3", true, sample_snapshot("a", true))).await;
    assert!(room.of("kitchen").await.snapshot.unwrap().is_heard());
}

#[tokio::test]
async fn music_that_no_device_has_answered_for_goes_on_where_it_was_paused() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
    let position = |inbox: &mut Inbox| {
        let sent = recv_for(inbox, "phone").into_iter().find_map(|event| match event {
            ConnectServerEvent::Command {
                command: ConnectCommand::TransferPlayback { snapshot, move_id, .. }, ..
            } => Some(snapshot.starts_at_ms(move_id.as_deref(), ConnectHub::now_ms())),
            _ => None,
        });
        sent.expect("the music arrives")
    };
    // The song was paused at 42 s, long ago.
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    room.claims("phone").await;
    let start = position(&mut inboxes[2]);
    assert!((42_000..43_000).contains(&start), "nobody has heard what lies between: {start}");
}

#[tokio::test]
async fn a_device_that_fell_asleep_comes_back_with_the_music_it_holds() {
    let (mut room, _inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.says("kitchen", sample_snapshot("b", false)).await;
    assert!(room.asks("kitchen").await);
    room.falls_asleep().await;
    assert!(room.hub.devices_for(&room.user).await.is_empty());
    assert_eq!(room.heartbeat("browser").await, ConnStatus::ReRegistered);
    assert_eq!(room.heartbeat("kitchen").await, ConnStatus::ReRegistered);
    assert!(room.asks("kitchen").await, "one tap would replace its queue");
    assert!(!room.of("browser").await.snapshot.unwrap().is_playing, "nobody knows that it plays");

    // What was kept ends with the connection.
    room.falls_asleep().await;
    room.leave("kitchen").await;
    let _inbox = room.join("kitchen").await;
    assert_eq!(room.of("kitchen").await.snapshot, None);
}

/// The browser moved its music to the kitchen, which is slow. Then the phone moved it to the TV.
#[tokio::test]
async fn an_answer_to_a_move_that_was_overtaken_confirms_nothing() {
    for playing in [true, false] {
        let (room, mut inboxes) = Room::new(&["browser", "kitchen", "phone", "tv"]).await;
        room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", playing)).await;
        room.moves("phone", "tv", Some("m2"), sample_snapshot("a", playing)).await;
        recv_for(&mut inboxes[0], "browser");
        for state in [playing, false] {
            room.says("kitchen", answers("m1", true, sample_snapshot("a", state))).await;
            let kept = room.of("kitchen").await.snapshot.unwrap().receipt;
            assert!(kept.is_none_or(|receipt| !receipt.settled), "playing: {playing}");
        }
        let heard = heard(&mut inboxes[0], "browser", "kitchen");
        assert!(heard.iter().flatten().all(|receipt| !receipt.settled), "{heard:?}");
        assert!(!heard.contains(&None), "an older device answers without a receipt: {heard:?}");
        assert!(room.of("tv").await.is_active);
    }
}

/// `browser` has moved its music to `kitchen`, or `kitchen` has given it back.
async fn moved(home: bool, answered: bool) -> (Room, Vec<Inbox>, &'static str) {
    let (room, inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    room.says("browser", sample_snapshot("a", false)).await;
    if home || answered {
        room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
    }
    if !home {
        return (room, inboxes, "browser");
    }
    room.claims("browser").await;
    room.says("kitchen", answers("m1", true, sample_snapshot("a", false))).await;
    if answered {
        room.says("browser", sample_snapshot("a", true)).await;
    }
    (room, inboxes, "kitchen")
}

#[tokio::test]
async fn music_that_was_moved_away_is_replaced_without_a_question_until_somebody_chooses_there() {
    let paused = || sample_snapshot("a", false);
    for home in [false, true] {
        for (event, asks) in [
            ("nothing", false),
            ("the next state", false),
            ("a state further on in the song", false),
            ("a heartbeat", false),
            ("a break of the connection", false),
            ("a break, and an empty player at first", false),
            ("taken off the list and back", false),
            ("another song", true),
            ("another queue", true),
            ("play", true),
            ("play and pause", true),
            ("no answer", true),
            ("overtaken before the answer", true),
        ] {
            let answered = !["no answer", "overtaken before the answer"].contains(&event);
            let (mut room, mut inboxes, left) = moved(home, answered).await;
            match event {
                "the next state" => room.says(left, paused()).await,
                "a state further on in the song" => {
                    room.says(left, PlaybackSnapshot { position_ms: 90_000, ..paused() }).await;
                }
                "a heartbeat" => assert_eq!(room.heartbeat(left).await, ConnStatus::Active),
                "a break of the connection" => {
                    room.leave(left).await;
                    inboxes.push(room.join(left).await);
                    room.says(left, paused()).await;
                }
                "a break, and an empty player at first" => {
                    room.leave(left).await;
                    inboxes.push(room.join(left).await);
                    let empty = PlaybackSnapshot {
                        song_id: None,
                        queue_song_ids: Vec::new(),
                        ..paused()
                    };
                    room.says(left, empty).await;
                    room.says(left, paused()).await;
                }
                "taken off the list and back" => {
                    room.falls_asleep().await;
                    room.heartbeat(left).await;
                    room.says(left, paused()).await;
                }
                "another song" => room.says(left, sample_snapshot("b", false)).await,
                "another queue" => {
                    let queue_song_ids = vec!["a".into(), "c".into()];
                    room.says(left, PlaybackSnapshot { queue_song_ids, ..paused() }).await;
                }
                "play" => room.says(left, sample_snapshot("a", true)).await,
                "play and pause" => {
                    room.says(left, sample_snapshot("a", true)).await;
                    room.says(left, paused()).await;
                }
                "overtaken before the answer" => {
                    room.says("phone", sample_snapshot("b", true)).await;
                    let late = if home { "browser" } else { "kitchen" };
                    room.says(late, answers("m1", true, sample_snapshot("a", true))).await;
                }
                _ => {}
            }
            assert_eq!(room.asks(left).await, asks, "{event}, on the way home: {home}");
        }
    }
}

#[tokio::test]
async fn an_older_device_needs_no_receipt_to_free_the_way_home() {
    let (room, _inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.moves("browser", "kitchen", None, sample_snapshot("a", true)).await;
    room.says("browser", sample_snapshot("a", false)).await;
    room.says("kitchen", sample_snapshot("a", false)).await;
    assert!(room.asks("browser").await, "it still loads");
    room.says("kitchen", sample_snapshot("a", true)).await;
    assert!(!room.asks("browser").await);
}

#[tokio::test]
async fn music_of_a_third_device_frees_the_device_it_came_from() {
    // The phone controls the kitchen and sends its music on to the TV.
    let (room, _inboxes) = Room::new(&["browser", "kitchen", "phone", "tv"]).await;
    room.says("phone", sample_snapshot("p", false)).await;
    room.says("kitchen", sample_snapshot("k", true)).await;
    room.moves("phone", "tv", Some("m1"), sample_snapshot("k", true)).await;
    room.says("kitchen", sample_snapshot("k", false)).await;
    room.says("tv", answers("m1", true, sample_snapshot("k", true))).await;
    assert!(!room.asks("kitchen").await);
    assert!(room.asks("phone").await, "its own music has not moved");
}

#[tokio::test]
async fn a_queue_that_is_longer_than_a_message_stays_the_music_of_its_device() {
    for (songs, asks) in [(499, false), (500, true), (3_000, true)] {
        let (room, _inboxes) = Room::new(&["browser", "kitchen"]).await;
        let queue: Vec<String> = (0..songs).map(|n| format!("s{n}")).collect();
        let long = |playing| PlaybackSnapshot {
            queue_song_ids: queue.clone(),
            ..sample_snapshot("s0", playing)
        };
        room.says("browser", long(true)).await;
        room.moves("browser", "kitchen", Some("m1"), long(true)).await;
        room.says("browser", long(false)).await;
        room.says("kitchen", answers("m1", true, long(true))).await;
        assert_eq!(room.asks("browser").await, asks, "{songs} songs");
        // Not even for the same song.
        let devices = room.hub.devices_for(&room.user).await;
        let same = on_device_tap("browser", &devices, Some("s0"));
        assert_eq!(same == DeviceTap::Ask, asks, "{songs} songs");
    }
}

#[tokio::test]
async fn only_the_server_says_that_music_was_moved_away() {
    let (room, _inboxes) = Room::new(&["browser", "kitchen"]).await;
    let claims = PlaybackSnapshot { moved_away: true, ..sample_snapshot("b", false) };
    room.says("kitchen", claims.clone()).await;
    assert!(room.asks("kitchen").await);
    room.moves("browser", "kitchen", Some("m1"), claims).await;
    assert!(!room.of("kitchen").await.snapshot.unwrap().moved_away);
}

/// The Wi-Fi of the kitchen stood still, its connection survived. What it said meanwhile arrives
/// at once, before it reads that it should pause.
#[tokio::test]
async fn play_here_goes_on_when_all_the_other_room_said_arrives_at_once() {
    let (room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.moves_in_vain(&["m1"]).await;
    room.waits(3_200).await;
    for before in [-6_000, -1_300, -50] {
        let playing = answers("m1", true, sample_snapshot("a", true));
        room.says("kitchen", written(before, playing)).await;
    }
    room.browser_plays_on(&mut inboxes).await;
}

/// The song takes a while to load, and it starts before the pause has reached the kitchen.
#[tokio::test]
async fn play_here_goes_on_when_the_other_room_loads_the_song_and_then_starts_it() {
    for loads in [1, 2] {
        let (mut room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
        room.moves_in_vain(&["m1"]).await;
        room.kitchen_is_back(&mut inboxes).await;
        for word in 0..loads {
            let loading = answers("m1", false, sample_snapshot("a", false));
            room.says("kitchen", written(5_000 + word, loading)).await;
        }
        assert_eq!(told(&mut inboxes[1], "kitchen"), ["pause"], "it is told once");
        let playing = answers("m1", true, sample_snapshot("a", true));
        room.says("kitchen", written(5_050, playing.clone())).await;
        room.browser_plays_on(&mut inboxes).await;

        // Whoever presses play there later is heard.
        room.says("kitchen", written(9_000, playing)).await;
        assert!(room.of("kitchen").await.is_active);
    }
}

/// The kitchen has only heard the first try, and starts when its connection is back.
#[tokio::test]
async fn play_here_goes_on_after_one_try_and_after_try_again() {
    for tries in [&["m1"][..], &["m1", "m2"], &["m1", "m2", "m3"]] {
        let (mut room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
        room.moves_in_vain(tries).await;
        room.kitchen_is_back(&mut inboxes).await;
        let playing = answers("m1", true, sample_snapshot("a", true));
        room.says("kitchen", written(5_000, playing)).await;
        assert_eq!(told(&mut inboxes[1], "kitchen"), ["pause"], "{tries:?}");
        room.browser_plays_on(&mut inboxes).await;
    }
}

#[tokio::test]
async fn play_here_goes_on_when_the_same_room_was_chosen_twice() {
    let (mut room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.moves_in_vain(&["m1"]).await;
    room.moves_in_vain(&["m2"]).await;
    room.kitchen_is_back(&mut inboxes).await;
    let playing = answers("m1", true, sample_snapshot("a", true));
    room.says("kitchen", written(5_000, playing)).await;
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["pause"]);
    room.browser_plays_on(&mut inboxes).await;
}

/// However often somebody tries, the room keeps a few attempts, and those are the newest.
#[tokio::test]
async fn the_newest_tries_are_remembered_and_the_oldest_forgotten() {
    let (mut room, mut inboxes) = Room::new(&["browser", "kitchen"]).await;
    let ids: Vec<String> = (0..MAX_REMEMBERED_MOVES + 8).map(|n| format!("m{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (newest, before) = ids.split_last().unwrap();
    let kept = async |room: &Room| {
        let rooms = room.hub.rooms.read().await;
        let room = &rooms[&room.user];
        (room.open_moves.len(), room.withdrawn_moves.len())
    };
    for id in before {
        room.moves("browser", "kitchen", Some(id), sample_snapshot("a", true)).await;
    }
    assert_eq!(kept(&room).await, (MAX_REMEMBERED_MOVES, 0));
    room.says("browser", written(0, sample_snapshot("a", true))).await;
    assert_eq!(kept(&room).await, (0, MAX_REMEMBERED_MOVES));
    room.moves("browser", "kitchen", Some(newest), sample_snapshot("a", true)).await;
    assert_eq!(kept(&room).await, (MAX_REMEMBERED_MOVES, 0));

    room.says("browser", written(0, sample_snapshot("a", false))).await;
    room.says("browser", written(0, sample_snapshot("a", true))).await;
    room.kitchen_is_back(&mut inboxes).await;
    let playing = answers(newest, true, sample_snapshot("a", true));
    room.says("kitchen", written(5_000, playing)).await;
    assert_eq!(told(&mut inboxes[1], "kitchen"), ["pause"]);
}

/// From the browser to the kitchen and on to the TV within one song.
#[tokio::test]
async fn the_way_back_to_the_room_before_does_not_ask() {
    let (room, _inboxes) = Room::new(&["browser", "kitchen", "tv"]).await;
    room.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
    room.says("browser", sample_snapshot("a", false)).await;
    room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
    room.moves("browser", "tv", Some("m2"), sample_snapshot("a", true)).await;
    room.says("kitchen", answers("m1", true, sample_snapshot("a", false))).await;
    room.says("tv", answers("m2", true, sample_snapshot("a", true))).await;
    assert!(!room.asks("kitchen").await);
    assert!(!room.asks("browser").await);
}

impl Room {
    /// What the kitchen reads first when it is back: whether it is the place of the music, and the
    /// move that is still waited for.
    async fn kitchen_reads(&mut self) -> (bool, Option<String>) {
        let (conn, _, list, _) = self
            .hub
            .register(&self.user, "kitchen".into(), "kitchen".into(), DevicePlatform::Web)
            .await;
        self.conns.insert("kitchen", conn);
        let ConnectServerEvent::DeviceList { devices, .. } = list else {
            panic!("{list:?}");
        };
        let own = devices.into_iter().find(|device| device.device_id == "kitchen").unwrap();
        let receipt = own.snapshot.and_then(|held| held.receipt).filter(|said| !said.settled);
        (own.is_active, receipt.map(|receipt| receipt.move_id))
    }

    /// The browser has sent its music, and the connection of the kitchen breaks before it starts.
    async fn breaks(&mut self, noticed: bool) {
        self.moves("browser", "kitchen", Some("m1"), sample_snapshot("a", true)).await;
        self.says("browser", written(0, sample_snapshot("a", false))).await;
        self.says("kitchen", answers("m1", false, sample_snapshot("a", false))).await;
        if noticed {
            self.leave("kitchen").await;
        }
    }
}

fn waits_for(id: &str) -> (bool, Option<String>) {
    (true, Some(id.into()))
}

/// Whether the server has noticed the break or not.
#[tokio::test]
async fn a_room_that_is_back_reads_that_the_listener_still_waits() {
    for noticed in [false, true] {
        let (mut room, _inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
        room.breaks(noticed).await;
        assert_eq!(room.kitchen_reads().await, waits_for("m1"), "noticed: {noticed}");
        assert_eq!(room.kitchen_reads().await, waits_for("m1"), "a second break");
        room.says("kitchen", answers("m1", true, sample_snapshot("a", true))).await;
        assert!(room.of("kitchen").await.snapshot.unwrap().is_heard());
    }
}

/// Play here, the same music on a third device, or other music anywhere.
#[tokio::test]
async fn a_room_that_is_back_reads_that_the_listener_chose_something_else() {
    for noticed in [false, true] {
        for (device, song) in [("browser", "a"), ("browser", "b"), ("phone", "a"), ("phone", "b")] {
            let about = format!("noticed: {noticed}, {song} plays on {device}");
            let (mut room, mut inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
            room.breaks(noticed).await;
            room.says(device, written(0, sample_snapshot(song, true))).await;
            recv_for(&mut inboxes[0], device);
            assert_eq!(room.kitchen_reads().await, (false, None), "{about}");
            assert!(room.of(device).await.is_active, "{about}");

            // It says that it holds the song. No list says that somebody waits for it.
            room.says("kitchen", answers("m1", false, sample_snapshot("a", false))).await;
            assert_eq!(room.of("kitchen").await.snapshot.unwrap().receipt, None, "{about}");
            assert!(room.of(device).await.is_active, "{about}");
        }
    }
}

/// The music went to a third device, or the phone took it.
#[tokio::test]
async fn a_room_that_is_back_reads_that_the_music_went_elsewhere() {
    for noticed in [false, true] {
        for taken in [false, true] {
            let (mut room, _inboxes) = Room::new(&["browser", "kitchen", "phone"]).await;
            room.breaks(noticed).await;
            if taken {
                room.claims("phone").await;
            } else {
                room.moves("browser", "phone", Some("m2"), sample_snapshot("a", true)).await;
            }
            assert_eq!(room.kitchen_reads().await, (false, None), "{noticed} {taken}");
        }
    }
}

/// Play here, later Pause, and the tab is closed. Minutes later the kitchen has Wi-Fi again. Or the
/// server was restarted. It is the only one there, so its place is the active one.
#[tokio::test]
async fn an_empty_room_waits_for_nothing() {
    for noticed in [false, true] {
        let (mut room, _inboxes) = Room::new(&["browser", "kitchen"]).await;
        room.breaks(noticed).await;
        room.says("browser", written(0, sample_snapshot("a", true))).await;
        room.says("browser", written(0, sample_snapshot("a", false))).await;
        room.leave("browser").await;
        assert_eq!(room.kitchen_reads().await, (true, None), "noticed: {noticed}");
    }
    let (mut room, _inboxes) = Room::new(&["browser", "kitchen"]).await;
    room.breaks(true).await;
    room.hub = ConnectHub::new();
    assert_eq!(room.kitchen_reads().await, (true, None), "a new server");
}
