//! Music that moves from one device to another, as the room sees it.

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
            .update_state_conn(&self.user, device, conn, device, DevicePlatform::Web, snapshot)
            .await;
    }

    async fn moves(&self, from: &'static str, to: &str, id: Option<&str>, sent: PlaybackSnapshot) {
        let (conn, id) = (self.conns[from], id.map(str::to_string));
        self.hub
            .transfer_to_conn(&self.user, from, conn, from, DevicePlatform::Web, to, sent, id)
            .await;
    }

    async fn of(&self, device: &str) -> ConnectDevice {
        let devices = self.hub.devices_for(&self.user).await;
        devices.into_iter().find(|d| d.device_id == device).unwrap()
    }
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
