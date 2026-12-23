//! A move of the music from one device to another: what the devices tell each other about it, and
//! what the device that asked for it may say.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::client::{ConnectDevice, PlaybackSnapshot};

/// How long the other device has before the listener is told that it did not answer.
pub const MOVE_ANSWER_MS: u64 = 10_000;
/// A move is shown at least this long, a flash cannot be read.
pub const MOVE_SHOWN_MS: u64 = 500;

/// What a device says about the music that was last sent to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveReceipt {
    pub move_id: String,
    /// The song that was sent plays there, or is held there if it was sent paused.
    #[serde(default)]
    pub settled: bool,
}

impl MoveReceipt {
    /// An answer that cannot be read costs neither the song nor the queue around it.
    pub fn deserialize_optional<'de, D>(deserializer: D) -> Result<Option<Self>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).ok())
    }
}

/// A name for a new move, short enough for the server to keep it whole.
pub fn new_move_id(device_id: &str, now_ms: i64) -> String {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    let asked = ASKED.fetch_add(1, Ordering::Relaxed);
    let skipped = device_id.chars().count().saturating_sub(36);
    format!("{now_ms:x}-{asked:x}-{}", device_id.chars().skip(skipped).collect::<String>())
}

/// Whether a device plays, and not only because somebody sent it music.
pub fn is_heard(is_playing: bool, receipt: Option<&MoveReceipt>) -> bool {
    is_playing && receipt.is_none_or(|receipt| receipt.settled)
}

/// The server only believes so far that the music it sent somewhere plays there.
pub fn only_what_is_heard(devices: &mut [ConnectDevice]) {
    for snapshot in devices.iter_mut().filter_map(|device| device.snapshot.as_mut()) {
        snapshot.is_playing = snapshot.is_heard();
    }
}

/// The song a device plays or holds.
pub fn song_of(snapshot: &PlaybackSnapshot) -> Option<&str> {
    snapshot
        .song_id
        .as_deref()
        .or_else(|| snapshot.queue_song_ids.get(snapshot.queue_index).map(String::as_str))
        .filter(|id| !id.trim().is_empty())
}

/// The other end of a move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveEnd {
    pub device_id: String,
    /// Kept for the words, the device can leave the list.
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovePhase {
    Moving,
    /// Nothing starts by itself any more. A late answer still counts.
    Unanswered,
}

/// What the list of devices says about a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveInList {
    /// The other device said itself that it has the music.
    Confirmed,
    Open,
    /// The other device is not there.
    Gone,
}

/// A move as the device that asked for it sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceMove {
    pub id: String,
    /// Where the music was, `None` for this device.
    pub from: Option<MoveEnd>,
    /// Where it goes, `None` for this device.
    pub to: Option<MoveEnd>,
    pub song_id: Option<String>,
    pub title: Option<String>,
    /// It played when it left. A paused song stays paused.
    pub playing: bool,
    pub position_ms: u64,
    pub phase: MovePhase,
    asked_at_ms: u64,
    /// The attempts before this one, for the same song to the same device.
    earlier: Vec<String>,
}

impl DeviceMove {
    /// `now_ms` is any clock that only runs forward, always the same one for one move.
    pub fn new(
        id: String,
        from: Option<MoveEnd>,
        to: Option<MoveEnd>,
        sent: &PlaybackSnapshot,
        now_ms: u64,
    ) -> Self {
        Self {
            id,
            from,
            to,
            song_id: song_of(sent).map(str::to_string),
            title: sent.title.clone().filter(|title| !title.trim().is_empty()),
            playing: sent.is_playing,
            position_ms: sent.position_ms,
            phase: MovePhase::Moving,
            asked_at_ms: now_ms,
            earlier: Vec::new(),
        }
    }

    /// The listener asks once more. An answer to an attempt before counts as well.
    pub fn again(self, id: String, now_ms: u64) -> Self {
        let mut earlier = self.earlier;
        earlier.push(self.id);
        Self { id, earlier, phase: MovePhase::Moving, asked_at_ms: now_ms, ..self }
    }

    pub fn is_moving(&self) -> bool {
        self.phase == MovePhase::Moving
    }

    pub fn goes_to(&self, device_id: &str) -> bool {
        self.to.as_ref().is_some_and(|end| end.device_id == device_id)
    }

    fn is_answered_by(&self, receipt: &MoveReceipt) -> bool {
        receipt.settled && (receipt.move_id == self.id || self.earlier.contains(&receipt.move_id))
    }

    /// `said` came from the device itself just now, not from a list. A device that knows about
    /// receipts is taken at its word, for an older one the song that was sent has to be there.
    pub fn confirmed_by(&self, device_id: &str, said: &PlaybackSnapshot) -> bool {
        self.goes_to(device_id)
            && match &said.receipt {
                Some(receipt) => self.is_answered_by(receipt),
                None => {
                    self.song_id.is_some()
                        && song_of(said) == self.song_id.as_deref()
                        && said.is_playing == self.playing
                }
            }
    }

    /// A list only repeats what the server believes. What counts in it is a receipt, which nobody
    /// but the device writes.
    pub fn in_list(&self, devices: &[ConnectDevice]) -> MoveInList {
        let Some(to) = &self.to else {
            return MoveInList::Open;
        };
        let Some(device) = devices.iter().find(|device| device.device_id == to.device_id) else {
            return MoveInList::Gone;
        };
        let receipt = device.snapshot.as_ref().and_then(|snapshot| snapshot.receipt.as_ref());
        match receipt {
            Some(receipt) if self.is_answered_by(receipt) => MoveInList::Confirmed,
            _ => MoveInList::Open,
        }
    }

    /// How long the listener still waits for the answer.
    pub fn answer_due_in(&self, now_ms: u64) -> u64 {
        MOVE_ANSWER_MS.saturating_sub(now_ms.saturating_sub(self.asked_at_ms))
    }

    /// How long a confirmed move is still shown as moving.
    pub fn shown_for(&self, now_ms: u64) -> u64 {
        match self.phase {
            MovePhase::Moving => MOVE_SHOWN_MS.saturating_sub(now_ms.saturating_sub(self.asked_at_ms)),
            MovePhase::Unanswered => 0,
        }
    }
}

/// The moves that arrive at this device, and what it answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveArrivals {
    last: Option<Arrival>,
    count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Arrival {
    move_id: Option<String>,
    song_id: Option<String>,
    playing: bool,
    settled: bool,
}

impl MoveArrivals {
    /// Music arrives. `false` when it is the same move once more, which must not start the song
    /// again.
    pub fn take(&mut self, move_id: Option<&str>, sent: &PlaybackSnapshot) -> bool {
        let known = |last: &Arrival| move_id.is_some() && last.move_id.as_deref() == move_id;
        if self.last.as_ref().is_some_and(known) {
            return false;
        }
        self.last = Some(Arrival {
            move_id: move_id.map(str::to_string),
            song_id: song_of(sent).map(str::to_string),
            playing: sent.is_playing,
            settled: false,
        });
        self.count += 1;
        true
    }

    /// How often music has arrived.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// What this device does right now. `playing` means that the song can be heard, `held` that it
    /// is loaded and paused. `true` when the music that arrived has settled with this.
    pub fn now(&mut self, song_id: Option<&str>, playing: bool, held: bool) -> bool {
        let Some(last) = self.last.as_mut().filter(|last| !last.settled) else {
            return false;
        };
        last.settled = last.song_id.is_some()
            && last.song_id.as_deref() == song_id
            && if last.playing { playing } else { playing || held };
        last.settled
    }

    /// Something arrived and has not settled yet.
    pub fn is_open(&self) -> bool {
        self.last.as_ref().is_some_and(|last| !last.settled)
    }

    /// Goes into every snapshot of this device. `playing` as in the snapshot: other music that
    /// plays meanwhile is no answer.
    pub fn receipt(&self, playing: bool) -> Option<MoveReceipt> {
        let last = self.last.as_ref().filter(|last| last.settled || !playing)?;
        Some(MoveReceipt { move_id: last.move_id.clone()?, settled: last.settled })
    }
}

/// What a device has of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MusicThere {
    Nothing,
    /// The song that would move is there already.
    Same { playing: bool },
    Own { title: Option<String>, playing: bool },
}

impl MusicThere {
    pub fn of(device: &ConnectDevice, moving_song: Option<&str>) -> Self {
        device.snapshot.as_ref().map_or(Self::Nothing, |held| Self::in_state(held, moving_song))
    }

    pub fn in_state(snapshot: &PlaybackSnapshot, moving_song: Option<&str>) -> Self {
        let playing = snapshot.is_heard();
        match song_of(snapshot) {
            Some(song) if Some(song) == moving_song => Self::Same { playing },
            Some(_) => Self::Own { title: title_there(snapshot), playing },
            None if snapshot.queue_song_ids.is_empty() => Self::Nothing,
            None => Self::Own { title: None, playing },
        }
    }
}

/// The title of the song a device plays or holds.
pub fn title_there(snapshot: &PlaybackSnapshot) -> Option<String> {
    let in_queue = || {
        let song = song_of(snapshot)?;
        let row = snapshot.queue_tracks.iter().find(|item| item.song_id == song)?;
        Some(row.title.clone())
    };
    snapshot
        .title
        .clone()
        .filter(|title| !title.trim().is_empty())
        .or_else(in_queue)
        .filter(|title| !title.trim().is_empty())
}

/// What a tap on a device does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceTap {
    /// The music moves there at once.
    Move,
    /// It has music of its own, so the listener says which one should play.
    Ask,
    /// There is nothing to move, so only the controls go there.
    Control,
    /// It is not there any more.
    Nothing,
}

/// Decided from the devices as they are when the tap arrives, not from the row that was drawn.
pub fn on_device_tap(
    device_id: &str,
    devices: &[ConnectDevice],
    moving_song: Option<&str>,
) -> DeviceTap {
    let Some(device) = devices.iter().find(|device| device.device_id == device_id) else {
        return DeviceTap::Nothing;
    };
    if moving_song.is_none() {
        return DeviceTap::Control;
    }
    match MusicThere::of(device, moving_song) {
        MusicThere::Own { .. } => DeviceTap::Ask,
        MusicThere::Nothing | MusicThere::Same { .. } => DeviceTap::Move,
    }
}

/// The number behind the name of a device when another one before it has the same name, in the
/// order of `names`: none, 2, 3.
pub fn numbers_of_equal_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<Option<usize>> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    names
        .into_iter()
        .map(|name| {
            let count = seen.entry(name.trim().to_lowercase()).or_default();
            *count += 1;
            (*count > 1).then_some(*count)
        })
        .collect()
}

/// The devices in the order in which this client met them, so that a row never moves under a
/// finger and a number never changes its owner. `known` is what was shown before.
pub fn in_order_of_arrival<'a>(known: &[String], online: &'a [ConnectDevice]) -> Vec<&'a ConnectDevice> {
    let mut devices: Vec<&ConnectDevice> = online.iter().collect();
    devices.sort_by_key(|device| {
        known.iter().position(|id| *id == device.device_id).unwrap_or(usize::MAX)
    });
    devices
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{
        ConnectClientMessage, ConnectCommand, ConnectServerEvent, DevicePlatform,
    };
    use serde::de::DeserializeOwned;

    /// What a client of 1.0.0-beta-5 sends about its song.
    const SONG: &str = r#""song_id":"s1","title":"Paper Lanterns","artist":"Static Harbor","album":"Glass Atlas","cover_art_id":"c1","is_playing":true,"position_ms":104000,"duration_ms":252000,"queue_song_ids":["s1","s2"],"queue_index":0,"queue_window_start":0,"volume":0.5,"is_pending_discovery":false,"updated_at_unix":1700000000,"updated_at_ms":1700000000500,"shuffle":false,"repeat_mode":"off","muted":false,"queue_tracks":[],"queue_tracks_offset":0,"endless":false"#;

    fn same_again<T: Serialize + DeserializeOwned>(json: &str) -> T {
        let read: T = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), json);
        read
    }

    #[test]
    fn a_move_carries_its_id_to_the_other_device_and_an_older_one_carries_none() {
        for id in [r#","move_id":"m1""#, ""] {
            same_again::<ConnectClientMessage>(&format!(
                r#"{{"type":"transfer_to","target_device_id":"kitchen","snapshot":{{{SONG}}}{id}}}"#
            ));
            same_again::<ConnectServerEvent>(&format!(
                r#"{{"type":"command","from_device_id":"browser","command":{{"type":"transfer_playback","from_device_id":"browser","snapshot":{{{SONG}}}{id}}}}}"#
            ));
        }
    }

    #[test]
    fn the_answer_travels_in_the_state_of_the_device_and_a_strange_one_costs_nothing_else() {
        for said in [
            r#","receipt":{"move_id":"m1","settled":true}"#,
            r#","receipt":{"move_id":"m1","settled":false}"#,
            "",
        ] {
            same_again::<ConnectClientMessage>(&format!(
                r#"{{"type":"update_state","snapshot":{{{SONG}{said}}}}}"#
            ));
            same_again::<ConnectServerEvent>(&format!(
                r#"{{"type":"playback_updated","device_id":"kitchen","snapshot":{{{SONG}{said}}}}}"#
            ));
        }
        let plain: PlaybackSnapshot = serde_json::from_str(&format!("{{{SONG}}}")).unwrap();
        for strange in ["7", "null", r#"{"settled":true}"#, r#""m1""#] {
            let read: PlaybackSnapshot =
                serde_json::from_str(&format!(r#"{{{SONG},"receipt":{strange}}}"#)).unwrap();
            assert_eq!(read, plain, "{strange}");
        }
    }

    /// The messages as clients and servers of 1.0.0-beta-5 read them. They leave out what they do
    /// not know, and answer in their own words.
    #[test]
    fn an_older_version_reads_everything_that_is_new() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct OldSnapshot {
            song_id: Option<String>,
            is_playing: bool,
            position_ms: u64,
        }
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum OldCommand {
            TransferPlayback { from_device_id: String, snapshot: OldSnapshot },
        }
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum OldMessage {
            UpdateState { snapshot: OldSnapshot },
            TransferTo { target_device_id: String, snapshot: OldSnapshot },
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct OldDevice {
            device_id: String,
            is_active: bool,
            snapshot: OldSnapshot,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum OldEvent {
            DeviceList { devices: Vec<OldDevice> },
            PlaybackUpdated { device_id: String, snapshot: OldSnapshot },
        }
        let song = || OldSnapshot { song_id: Some("s1".into()), is_playing: true, position_ms: 104_000 };
        let receipt = r#","receipt":{"move_id":"m1","settled":true}"#;

        // An older server.
        let sent = format!(
            r#"{{"type":"transfer_to","target_device_id":"kitchen","snapshot":{{{SONG}}},"move_id":"m1"}}"#
        );
        let read: OldMessage = serde_json::from_str(&sent).unwrap();
        assert_eq!(read, OldMessage::TransferTo { target_device_id: "kitchen".into(), snapshot: song() });
        let sent = format!(r#"{{"type":"update_state","snapshot":{{{SONG}{receipt}}}}}"#);
        let read: OldMessage = serde_json::from_str(&sent).unwrap();
        assert_eq!(read, OldMessage::UpdateState { snapshot: song() });

        // An older destination, and what it passes on of the command.
        let sent = format!(
            r#"{{"type":"transfer_playback","from_device_id":"browser","snapshot":{{{SONG}}},"move_id":"m1"}}"#
        );
        let read: OldCommand = serde_json::from_str(&sent).unwrap();
        assert_eq!(read, OldCommand::TransferPlayback { from_device_id: "browser".into(), snapshot: song() });
        same_again::<ConnectCommand>(&format!(
            r#"{{"type":"transfer_playback","from_device_id":"browser","snapshot":{{{SONG}}}}}"#
        ));

        // An older client that looks on.
        let sent = format!(
            r#"{{"type":"playback_updated","device_id":"kitchen","snapshot":{{{SONG}{receipt}}}}}"#
        );
        let read: OldEvent = serde_json::from_str(&sent).unwrap();
        assert_eq!(read, OldEvent::PlaybackUpdated { device_id: "kitchen".into(), snapshot: song() });
        let sent = format!(
            r#"{{"type":"device_list","devices":[{{"device_id":"kitchen","is_active":true,"snapshot":{{{SONG}{receipt}}}}}]}}"#
        );
        let read: OldEvent = serde_json::from_str(&sent).unwrap();
        let kitchen = OldDevice { device_id: "kitchen".into(), is_active: true, snapshot: song() };
        assert_eq!(read, OldEvent::DeviceList { devices: vec![kitchen] });
    }

    fn playing(song: &str) -> PlaybackSnapshot {
        let mut snapshot: PlaybackSnapshot = serde_json::from_str(&format!("{{{SONG}}}")).unwrap();
        snapshot.song_id = Some(song.into());
        snapshot
    }

    fn paused(song: &str) -> PlaybackSnapshot {
        PlaybackSnapshot { is_playing: false, ..playing(song) }
    }

    fn empty() -> PlaybackSnapshot {
        PlaybackSnapshot { song_id: None, title: None, queue_song_ids: Vec::new(), ..paused("") }
    }

    fn answers(id: &str, settled: bool, snapshot: PlaybackSnapshot) -> PlaybackSnapshot {
        PlaybackSnapshot { receipt: Some(MoveReceipt { move_id: id.into(), settled }), ..snapshot }
    }

    fn device(id: &str, snapshot: Option<PlaybackSnapshot>) -> ConnectDevice {
        ConnectDevice {
            device_id: id.into(),
            name: id.into(),
            platform: DevicePlatform::Android,
            is_active: false,
            last_seen_unix: 0,
            snapshot,
        }
    }

    fn to_kitchen(sent: &PlaybackSnapshot) -> DeviceMove {
        let kitchen = MoveEnd { device_id: "kitchen".into(), name: "Kitchen".into() };
        DeviceMove::new("m2".into(), None, Some(kitchen), sent, 1_000)
    }

    #[test]
    fn only_the_device_itself_confirms_a_move() {
        let asked = to_kitchen(&playing("s1"));
        for (said, confirmed) in [
            // A device that knows about receipts.
            (answers("m2", true, playing("s1")), true),
            (answers("m2", true, paused("s1")), true),
            (answers("m2", true, playing("s2")), true),
            (answers("m2", false, playing("s1")), false),
            (answers("m1", true, playing("s1")), false),
            // An older one.
            (playing("s1"), true),
            (paused("s1"), false),
            (playing("s2"), false),
            (empty(), false),
        ] {
            assert_eq!(asked.confirmed_by("kitchen", &said), confirmed, "{said:?}");
            assert!(!asked.confirmed_by("living", &said), "another device says nothing about it");
        }
        let asked = to_kitchen(&paused("s1"));
        assert!(asked.confirmed_by("kitchen", &paused("s1")), "a paused song is held there");
        assert!(!asked.confirmed_by("kitchen", &playing("s1")), "and does not start by itself");
        assert!(asked.confirmed_by("kitchen", &answers("m2", true, paused("s1"))));
    }

    #[test]
    fn a_list_of_devices_proves_nothing_but_a_receipt() {
        let asked = to_kitchen(&playing("s1"));
        for (kitchen, state) in [
            (Some(playing("s1")), MoveInList::Open),
            (Some(answers("m2", false, playing("s1"))), MoveInList::Open),
            (Some(answers("m1", true, playing("s1"))), MoveInList::Open),
            (Some(answers("m2", true, playing("s1"))), MoveInList::Confirmed),
            (None, MoveInList::Open),
        ] {
            let list = [device("browser", None), device("kitchen", kitchen.clone())];
            assert_eq!(asked.in_list(&list), state, "{kitchen:?}");
        }
        assert_eq!(asked.in_list(&[device("browser", None)]), MoveInList::Gone);
        assert_eq!(asked.in_list(&[]), MoveInList::Gone);
    }

    #[test]
    fn a_move_is_shown_for_a_moment_and_waits_ten_seconds() {
        let mut asked = to_kitchen(&playing("s1"));
        assert_eq!((asked.shown_for(1_000), asked.answer_due_in(1_000)), (500, 10_000));
        assert_eq!((asked.shown_for(1_400), asked.answer_due_in(1_400)), (100, 9_600));
        assert_eq!((asked.shown_for(11_000), asked.answer_due_in(11_000)), (0, 0));
        asked.phase = MovePhase::Unanswered;
        assert_eq!(asked.shown_for(1_000), 0);
        assert!(asked.confirmed_by("kitchen", &answers("m2", true, playing("s1"))), "late");
    }

    #[test]
    fn a_second_try_is_a_new_move_of_the_same_music() {
        let mut first = to_kitchen(&playing("s1"));
        first.phase = MovePhase::Unanswered;
        let second = first.clone().again("m3".into(), 20_000);
        assert!(second.is_moving() && second.playing, "it still plays there, although it is paused here");
        assert_eq!((second.song_id.as_deref(), second.position_ms), (Some("s1"), 104_000));
        assert_eq!(second.answer_due_in(20_000), MOVE_ANSWER_MS);
        for (id, confirmed) in [("m3", true), ("m2", true), ("m1", false)] {
            assert_eq!(second.confirmed_by("kitchen", &answers(id, true, playing("s1"))), confirmed, "{id}");
        }
    }

    #[test]
    fn music_that_arrives_is_answered_when_it_can_be_heard() {
        let mut here = MoveArrivals::default();
        let says = |here: &MoveArrivals| here.receipt(false).map(|said| (said.move_id, said.settled));
        assert_eq!(says(&here), None);
        assert!(here.take(Some("m1"), &playing("s1")));
        assert_eq!(says(&here), Some(("m1".into(), false)));
        assert!(!here.now(Some("s9"), true, false), "the song that played before");
        assert_eq!(here.receipt(true), None, "other music that plays is no answer");
        assert!(!here.now(Some("s1"), false, false), "still loading");
        assert!(!here.now(Some("s1"), false, true), "the browser did not let it start");
        assert!(here.is_open());
        assert!(here.now(Some("s1"), true, false));
        assert_eq!(says(&here), Some(("m1".into(), true)));
        assert!(!here.now(Some("s1"), true, false), "said once");
        assert!(!here.now(Some("s2"), true, false));
        assert_eq!(says(&here), Some(("m1".into(), true)), "the next song of that queue");

        assert!(!here.take(Some("m1"), &playing("s1")), "the same move does not start it again");
        assert!(here.take(Some("m2"), &paused("s1")));
        assert!(!here.now(Some("s1"), false, false));
        assert!(here.now(Some("s1"), false, true), "a paused song is held");
        assert_eq!(says(&here), Some(("m2".into(), true)));

        // An older device or the server itself sends no id, and gets no answer.
        assert!(here.take(None, &playing("s1")) && here.take(None, &playing("s1")));
        assert_eq!(says(&here), None);
        assert!(here.now(Some("s1"), true, false), "this device knows it all the same");
        assert_eq!(here.count(), 4);
    }

    #[test]
    fn every_move_has_a_name_of_its_own_that_the_server_keeps_whole() {
        let long = "web-0123456789-".repeat(12);
        let ids = [
            new_move_id(&long, 1_700_000_000_000),
            new_move_id(&long, 1_700_000_000_000),
            new_move_id("phone", 1_700_000_000_000),
        ];
        assert!(ids.iter().all(|id| id.len() <= 64), "{ids:?}");
        assert!(ids[0] != ids[1] && ids[0] != ids[2], "also twice in one moment: {ids:?}");
    }

    #[test]
    fn a_tap_never_replaces_music_without_a_question() {
        let queue_only = PlaybackSnapshot { song_id: None, title: None, ..paused("") };
        for (kitchen, moving, does) in [
            (None, Some("s1"), DeviceTap::Move),
            (Some(empty()), Some("s1"), DeviceTap::Move),
            (Some(paused("s1")), Some("s1"), DeviceTap::Move),
            (Some(paused("s9")), Some("s1"), DeviceTap::Ask),
            (Some(playing("s9")), Some("s1"), DeviceTap::Ask),
            (Some(queue_only), Some("s7"), DeviceTap::Ask),
            (Some(paused("s9")), None, DeviceTap::Control),
            (None, None, DeviceTap::Control),
        ] {
            let list = [device("kitchen", kitchen.clone())];
            assert_eq!(on_device_tap("kitchen", &list, moving), does, "{kitchen:?} {moving:?}");
        }
        assert_eq!(on_device_tap("kitchen", &[], Some("s1")), DeviceTap::Nothing);
    }

    #[test]
    fn a_device_shows_what_it_really_does() {
        let own = |title: Option<&str>, playing| MusicThere::Own { title: title.map(Into::into), playing };
        let mut kitchen = device("kitchen", Some(playing("s9")));
        assert_eq!(MusicThere::of(&kitchen, Some("s1")), own(Some("Paper Lanterns"), true));
        kitchen.snapshot = Some(answers("m1", false, playing("s9")));
        assert_eq!(MusicThere::of(&kitchen, Some("s1")), own(Some("Paper Lanterns"), false));
        assert_eq!(MusicThere::of(&kitchen, Some("s9")), MusicThere::Same { playing: false });
        kitchen.snapshot.as_mut().unwrap().title = Some(" ".into());
        assert_eq!(MusicThere::of(&kitchen, None), own(None, false));
    }

    #[test]
    fn equal_names_get_numbers_and_rows_keep_their_place() {
        let names = ["Firefox", "Kitchen", "firefox ", "Firefox", "Kitchen"];
        assert_eq!(numbers_of_equal_names(names), [None, None, Some(2), Some(3), Some(2)]);

        let ids = |known: &[&str], online: &[&str]| {
            let known: Vec<String> = known.iter().map(|id| id.to_string()).collect();
            let online: Vec<ConnectDevice> = online.iter().map(|id| device(id, None)).collect();
            in_order_of_arrival(&known, &online)
                .iter()
                .map(|device| device.device_id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&[], &["a", "b"]), ["a", "b"]);
        assert_eq!(ids(&["c", "b"], &["a", "b", "c", "d"]), ["c", "b", "a", "d"]);
    }
}
