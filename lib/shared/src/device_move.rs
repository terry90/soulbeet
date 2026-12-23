//! A move of the music from one device to another: what the devices tell each other about it, and
//! what the device that asked for it may say.

use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::client::{ConnectDevice, PlaybackSnapshot};

/// How long the other device has before the listener is told that it did not answer.
pub const MOVE_ANSWER_MS: u64 = 10_000;
/// A move is shown at least this long, a flash cannot be read.
pub const MOVE_SHOWN_MS: u64 = 500;

/// The most songs of a queue that travel in a state. What lies around them stays on its device.
pub const MAX_QUEUE_SONG_IDS: usize = 500;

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

/// The whole queue of a device is in its state, and not only a part of a longer one.
fn has_whole_queue(snapshot: &PlaybackSnapshot) -> bool {
    snapshot.queue_window_start == 0 && snapshot.queue_song_ids.len() < MAX_QUEUE_SONG_IDS
}

/// Nobody has chosen anything between these two states of a device that is paused.
pub fn is_same_rest(one: &PlaybackSnapshot, other: &PlaybackSnapshot) -> bool {
    !one.is_playing
        && !other.is_playing
        && song_of(one) == song_of(other)
        && one.queue_index == other.queue_index
        && one.queue_song_ids == other.queue_song_ids
}

/// Music that has left a device. Once it has arrived elsewhere, what is left behind is no music of
/// that device any more, and nobody is asked before it is replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaving {
    pub from: String,
    pub to: String,
    song_id: String,
    queue: Vec<String>,
    playing: bool,
}

impl Leaving {
    /// `None` when `sent` is only a part of a longer queue.
    pub fn new(from: &str, to: &str, sent: &PlaybackSnapshot) -> Option<Self> {
        let song_id = song_of(sent).filter(|_| has_whole_queue(sent))?.to_string();
        let queue = sent.queue_song_ids.clone();
        Some(Self { from: from.into(), to: to.into(), song_id, queue, playing: sent.is_playing })
    }

    /// `held` is the music that left.
    pub fn is_all_of(&self, held: &PlaybackSnapshot) -> bool {
        song_of(held) == Some(self.song_id.as_str()) && held.queue_song_ids == self.queue
    }

    /// `said` came from the destination itself.
    pub fn has_arrived(&self, said: &PlaybackSnapshot) -> bool {
        song_of(said) == Some(self.song_id.as_str())
            && match &said.receipt {
                Some(receipt) => receipt.settled,
                None => said.is_playing == self.playing,
            }
    }
}

/// What this device holds itself. The server knows whether that was moved away, but it hears a
/// little later than this device when somebody has chosen other music here.
pub fn own_as_listed(
    own: PlaybackSnapshot,
    here: &str,
    devices: &[ConnectDevice],
) -> PlaybackSnapshot {
    let listed = devices.iter().find(|device| device.device_id == here);
    let moved_away = listed
        .and_then(|device| device.snapshot.as_ref())
        .is_some_and(|listed| listed.moved_away && is_same_rest(&own, listed));
    PlaybackSnapshot { moved_away, ..own }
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

/// What a state or a list of devices says about an open move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveAnswer {
    /// The other device said itself that it has the music.
    Confirmed,
    Open,
    /// The other device is not there.
    Gone,
    /// The other device took other music that somebody else sent later. Nothing is left to decide.
    Overtaken,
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
    pub asked_at_ms: u64,
    /// The attempts before this one, for the same song to the same device.
    pub earlier: Vec<String>,
    /// The server has passed it on. What the other device says about moves before that is old.
    pub passed_on: bool,
    /// The move of another client to the same device, after this one.
    pub later: Option<String>,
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
            passed_on: false,
            later: None,
        }
    }

    /// The listener asks once more. An answer to an attempt before counts as well.
    pub fn again(self, id: String, now_ms: u64) -> Self {
        let mut earlier = self.earlier;
        earlier.push(self.id);
        Self {
            id,
            earlier,
            phase: MovePhase::Moving,
            asked_at_ms: now_ms,
            passed_on: false,
            later: None,
            ..self
        }
    }

    pub fn is_moving(&self) -> bool {
        self.phase == MovePhase::Moving
    }

    pub fn goes_to(&self, device_id: &str) -> bool {
        self.to.as_ref().is_some_and(|end| end.device_id == device_id)
    }

    fn holds(&self, said: &PlaybackSnapshot) -> bool {
        self.song_id.is_some() && song_of(said) == self.song_id.as_deref()
    }

    /// The first receipt of this move is the one the server writes when it passes the music on.
    fn read(&mut self, said: &PlaybackSnapshot, receipt: &MoveReceipt) -> MoveAnswer {
        if receipt.move_id == self.id || self.earlier.contains(&receipt.move_id) {
            self.passed_on = true;
            return if receipt.settled { MoveAnswer::Confirmed } else { MoveAnswer::Open };
        }
        if !receipt.settled {
            if self.passed_on {
                self.later = Some(receipt.move_id.clone());
            }
            return MoveAnswer::Open;
        }
        match &self.later {
            // Two clients sent the same song there, or one of them wins.
            Some(later) if *later == receipt.move_id && self.holds(said) => MoveAnswer::Confirmed,
            Some(later) if *later == receipt.move_id => MoveAnswer::Overtaken,
            _ => MoveAnswer::Open,
        }
    }

    /// `said` came from the device itself just now, not from a list. A device that knows about
    /// receipts is taken at its word, for an older one the song that was sent has to be there.
    pub fn heard(&mut self, device_id: &str, said: &PlaybackSnapshot) -> MoveAnswer {
        if !self.goes_to(device_id) {
            return MoveAnswer::Open;
        }
        match &said.receipt {
            Some(receipt) => self.read(said, receipt),
            None if self.holds(said) && said.is_playing == self.playing => MoveAnswer::Confirmed,
            None => MoveAnswer::Open,
        }
    }

    /// A list only repeats what the server believes. What counts in it is a receipt, which nobody
    /// but the device settles.
    pub fn listed(&mut self, devices: &[ConnectDevice]) -> MoveAnswer {
        let Some(to) = &self.to else {
            return MoveAnswer::Open;
        };
        let Some(device) = devices.iter().find(|device| device.device_id == to.device_id) else {
            return MoveAnswer::Gone;
        };
        let said = device.snapshot.as_ref().and_then(|said| Some((said, said.receipt.as_ref()?)));
        said.map_or(MoveAnswer::Open, |(said, receipt)| self.read(said, receipt))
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

/// A moment on two clocks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moment {
    /// Only runs forward. It may stand still while the device sleeps.
    pub running_ms: u64,
    /// The time of day. It counts sleep, and somebody can set it.
    pub wall_ms: i64,
}

impl Moment {
    /// The longer of the two spans: a clock that was set forward costs a tap, and one that was set
    /// back changes nothing.
    pub fn since(self, earlier: Self) -> u64 {
        let wall = self.wall_ms.saturating_sub(earlier.wall_ms).max(0) as u64;
        self.running_ms.saturating_sub(earlier.running_ms).max(wall)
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
    at: Moment,
    start: Start,
}

/// Who may start a song that was sent to this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// It starts as soon as it can be heard.
    ByItself,
    /// The other devices cannot be reached, so nobody knows whether it is still wanted here.
    Held,
    /// It is not wanted here any more. Play on this device starts it.
    ByHand,
    /// The listener asked for it on this device and waits here.
    AskedHere,
}

impl MoveArrivals {
    /// Music arrives. `false` when it is the same move once more, which must not start the song
    /// again.
    pub fn take(&mut self, move_id: Option<&str>, sent: &PlaybackSnapshot, now: Moment) -> bool {
        let known = |last: &Arrival| move_id.is_some() && last.move_id.as_deref() == move_id;
        if self.last.as_ref().is_some_and(known) {
            return false;
        }
        self.last = Some(Arrival {
            move_id: move_id.map(str::to_string),
            song_id: song_of(sent).map(str::to_string),
            playing: sent.is_playing,
            settled: false,
            at: now,
            start: Start::ByItself,
        });
        self.count += 1;
        true
    }

    /// The music that arrived last was asked for on this device, so nobody is surprised by it.
    pub fn asked_here(&mut self) {
        if let Some(last) = &mut self.last {
            last.start = Start::AskedHere;
        }
    }

    /// The connection to the other devices is lost. A song that was sent and has not started yet is
    /// held. `starts` means that `song_id` is about to play. `true` when it has to be paused now.
    pub fn lost(&mut self, song_id: Option<&str>, playing: bool, starts: bool) -> bool {
        self.now(song_id, playing, false);
        let is_open = |last: &&mut Arrival| {
            last.playing && !last.settled && last.start == Start::ByItself
        };
        let Some(last) = self.last.as_mut().filter(is_open) else {
            return false;
        };
        let is_loaded = last.song_id.is_some() && last.song_id.as_deref() == song_id;
        // Somebody has paused it before.
        last.start = if is_loaded && !starts { Start::ByHand } else { Start::Held };
        is_loaded && starts
    }

    /// The connection is back, and this is the first list. The song goes on by itself only while
    /// somebody still waits for it. `true` when it is loaded and has to start now.
    pub fn back(
        &mut self,
        song_id: Option<&str>,
        here: &str,
        devices: &[ConnectDevice],
        now: Moment,
    ) -> bool {
        let Some(last) = self.last.as_mut().filter(|last| last.start == Start::Held) else {
            return false;
        };
        let in_time = now.since(last.at) < MOVE_ANSWER_MS;
        let own = devices.iter().find(|device| device.device_id == here && device.is_active);
        let receipt = own.and_then(|own| own.snapshot.as_ref()?.receipt.as_ref());
        let is_wanted = receipt.is_some_and(|receipt| {
            !receipt.settled && last.move_id.as_ref() == Some(&receipt.move_id)
        });
        last.start = if in_time && is_wanted { Start::ByItself } else { Start::ByHand };
        last.start == Start::ByItself && last.song_id.as_deref() == song_id
    }

    /// The music that arrived must not start by itself, also when it is found only now.
    pub fn holds(&self) -> bool {
        self.last.as_ref().is_some_and(|last| matches!(last.start, Start::Held | Start::ByHand))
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
        if last.settled && matches!(last.start, Start::Held | Start::ByHand) {
            // Somebody pressed play here. That is no answer to the device that sent it.
            last.move_id = None;
        }
        last.settled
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
    /// The song that would move is there already, in a queue that the listener does not lose.
    Same { playing: bool },
    Own { title: Option<String>, playing: bool },
}

impl MusicThere {
    pub fn of(device: &ConnectDevice, moving_song: Option<&str>) -> Self {
        device.snapshot.as_ref().map_or(Self::Nothing, |held| Self::in_state(held, moving_song))
    }

    pub fn in_state(snapshot: &PlaybackSnapshot, moving_song: Option<&str>) -> Self {
        if snapshot.moved_away {
            return Self::Nothing;
        }
        let playing = snapshot.is_heard();
        match song_of(snapshot) {
            Some(song) if Some(song) == moving_song && has_whole_queue(snapshot) => {
                Self::Same { playing }
            }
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

/// Another device that this client met. It stays known when it leaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownDevice {
    pub id: String,
    pub name: String,
    /// Behind the name if another device had it first. It is not given to anybody else.
    pub number: Option<usize>,
}

/// Takes over who is new and who has another name by now.
pub fn meet(known: &mut Vec<KnownDevice>, online: &[ConnectDevice], here: &str) {
    let same = |one: &str, other: &str| one.trim().to_lowercase() == other.trim().to_lowercase();
    for device in online.iter().filter(|device| device.device_id != here) {
        let at = known.iter().position(|met| met.id == device.device_id);
        let number = match at {
            Some(at) if same(&known[at].name, &device.name) => known[at].number,
            _ => {
                let others = known.iter().filter(|met| met.id != device.device_id && same(&met.name, &device.name));
                others.map(|met| met.number.unwrap_or(1) + 1).max()
            }
        };
        let met = KnownDevice { id: device.device_id.clone(), name: device.name.trim().into(), number };
        match at {
            Some(at) => known[at] = met,
            None => known.push(met),
        }
    }
}

/// The devices in the order in which this client met them, so that a row never moves under a
/// finger.
pub fn in_order_of_arrival<'a>(known: &[KnownDevice], online: &'a [ConnectDevice]) -> Vec<&'a ConnectDevice> {
    let mut devices: Vec<&ConnectDevice> = online.iter().collect();
    devices.sort_by_key(|device| {
        known.iter().position(|met| met.id == device.device_id).unwrap_or(usize::MAX)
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
            r#","moved_away":true"#,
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
        let receipt = r#","receipt":{"move_id":"m1","settled":true},"moved_away":true"#;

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

    fn moved_away(snapshot: PlaybackSnapshot) -> PlaybackSnapshot {
        PlaybackSnapshot { moved_away: true, ..snapshot }
    }

    fn long(songs: usize, snapshot: PlaybackSnapshot) -> PlaybackSnapshot {
        PlaybackSnapshot { queue_song_ids: vec!["s1".into(); songs], ..snapshot }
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
        let mut asked = to_kitchen(&playing("s1"));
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
            let answer = if confirmed { MoveAnswer::Confirmed } else { MoveAnswer::Open };
            assert_eq!(asked.heard("kitchen", &said), answer, "{said:?}");
            assert_eq!(asked.heard("living", &said), MoveAnswer::Open, "says nothing about it");
        }
        let mut asked = to_kitchen(&paused("s1"));
        for (said, answer) in [
            (paused("s1"), MoveAnswer::Confirmed),
            (playing("s1"), MoveAnswer::Open),
            (answers("m2", true, paused("s1")), MoveAnswer::Confirmed),
        ] {
            assert_eq!(asked.heard("kitchen", &said), answer, "{said:?}");
        }
    }

    #[test]
    fn a_list_of_devices_proves_nothing_but_a_receipt() {
        let mut asked = to_kitchen(&playing("s1"));
        for (kitchen, answer) in [
            (Some(playing("s1")), MoveAnswer::Open),
            (Some(answers("m2", false, playing("s1"))), MoveAnswer::Open),
            (Some(answers("m1", true, playing("s1"))), MoveAnswer::Open),
            (Some(answers("m2", true, playing("s1"))), MoveAnswer::Confirmed),
            (None, MoveAnswer::Open),
        ] {
            let list = [device("browser", None), device("kitchen", kitchen.clone())];
            assert_eq!(asked.listed(&list), answer, "{kitchen:?}");
        }
        assert_eq!(asked.listed(&[device("browser", None)]), MoveAnswer::Gone);
        assert_eq!(asked.listed(&[]), MoveAnswer::Gone);
    }

    /// The phone sends its music to the kitchen a moment after this device did.
    #[test]
    fn two_clients_that_choose_one_device_agree_about_the_end() {
        for (song, end) in [("s1", MoveAnswer::Confirmed), ("s9", MoveAnswer::Overtaken)] {
            let mut asked = to_kitchen(&playing("s1"));
            // The kitchen has not read the move yet, and repeats its answer to an older one.
            for old in [answers("m0", false, paused("s8")), answers("m0", true, playing("s8"))] {
                assert_eq!(asked.heard("kitchen", &old), MoveAnswer::Open);
            }
            let list = |said| [device("kitchen", Some(said))];
            assert_eq!(asked.listed(&list(answers("m2", false, playing("s1")))), MoveAnswer::Open);
            assert_eq!(asked.heard("kitchen", &answers("m0", true, playing("s8"))), MoveAnswer::Open);
            assert_eq!(asked.listed(&list(answers("p1", false, playing(song)))), MoveAnswer::Open);
            let theirs = answers("p1", true, playing(song));
            assert_eq!(asked.clone().listed(&list(theirs.clone())), end, "{song}");
            assert_eq!(asked.heard("kitchen", &theirs), end, "{song}");
        }
    }

    #[test]
    fn a_move_is_shown_for_a_moment_and_waits_ten_seconds() {
        let mut asked = to_kitchen(&playing("s1"));
        assert_eq!((asked.shown_for(1_000), asked.answer_due_in(1_000)), (500, 10_000));
        assert_eq!((asked.shown_for(1_400), asked.answer_due_in(1_400)), (100, 9_600));
        assert_eq!((asked.shown_for(11_000), asked.answer_due_in(11_000)), (0, 0));
        asked.phase = MovePhase::Unanswered;
        assert_eq!(asked.shown_for(1_000), 0);
        let late = answers("m2", true, playing("s1"));
        assert_eq!(asked.heard("kitchen", &late), MoveAnswer::Confirmed);
    }

    #[test]
    fn a_second_try_is_a_new_move_of_the_same_music() {
        let mut first = to_kitchen(&playing("s1"));
        first.phase = MovePhase::Unanswered;
        let mut second = first.clone().again("m3".into(), 20_000);
        assert!(second.is_moving() && second.playing, "it still plays there, although it is paused here");
        assert_eq!((second.song_id.as_deref(), second.position_ms), (Some("s1"), 104_000));
        assert_eq!(second.answer_due_in(20_000), MOVE_ANSWER_MS);
        for (id, confirmed) in [("m3", true), ("m2", true), ("m1", false)] {
            let answer = second.heard("kitchen", &answers(id, true, playing("s1")));
            assert_eq!(answer == MoveAnswer::Confirmed, confirmed, "{id}");
        }
    }

    #[test]
    fn music_that_arrives_is_answered_when_it_can_be_heard() {
        let mut here = MoveArrivals::default();
        let says = |here: &MoveArrivals| here.receipt(false).map(|said| (said.move_id, said.settled));
        assert_eq!(says(&here), None);
        assert!(here.take(Some("m1"), &playing("s1"), at(0, 0)));
        assert_eq!(says(&here), Some(("m1".into(), false)));
        assert!(!here.now(Some("s9"), true, false), "the song that played before");
        assert_eq!(here.receipt(true), None, "other music that plays is no answer");
        assert!(!here.now(Some("s1"), false, false), "still loading");
        assert!(!here.now(Some("s1"), false, true), "the browser did not let it start");
        assert!(here.now(Some("s1"), true, false));
        assert_eq!(says(&here), Some(("m1".into(), true)));
        assert!(!here.now(Some("s1"), true, false), "said once");
        assert!(!here.now(Some("s2"), true, false));
        assert_eq!(says(&here), Some(("m1".into(), true)), "the next song of that queue");

        assert!(!here.take(Some("m1"), &playing("s1"), at(0, 0)), "the same move does not start it again");
        assert!(here.take(Some("m2"), &paused("s1"), at(0, 0)));
        assert!(!here.now(Some("s1"), false, false));
        assert!(here.now(Some("s1"), false, true), "a paused song is held");
        assert_eq!(says(&here), Some(("m2".into(), true)));

        // An older device or the server itself sends no id, and gets no answer.
        assert!(here.take(None, &playing("s1"), at(0, 0)) && here.take(None, &playing("s1"), at(0, 0)));
        assert_eq!(says(&here), None);
        assert!(here.now(Some("s1"), true, false), "this device knows it all the same");
        assert_eq!(here.count(), 4);
    }

    fn at(running_ms: u64, wall_ms: i64) -> Moment {
        Moment { running_ms, wall_ms }
    }

    /// The kitchen reads its first list after a break: it is the active one or not, and `waits` is
    /// the move that somebody still waits for.
    fn first_list(active: bool, waits: Option<&str>) -> Vec<ConnectDevice> {
        let held = waits.map(|id| answers(id, false, paused("s1")));
        let mut kitchen = device("kitchen", held);
        kitchen.is_active = active;
        vec![device("browser", None), kitchen]
    }

    #[test]
    fn a_song_that_had_not_started_before_a_break_goes_on_only_while_somebody_waits_for_it() {
        let cases = [
            ("somebody waits", 9_999, true, Some("m1"), true),
            ("did not answer", 10_000, true, Some("m1"), false),
            ("somebody else plays", 3_000, false, Some("m1"), false),
            ("a new room, or an older server", 3_000, true, None, false),
            ("another move", 3_000, true, Some("m2"), false),
        ];
        for (about, back_ms, active, waits, goes_on) in cases {
            let devices = first_list(active, waits);
            let mut here = MoveArrivals::default();
            here.take(Some("m1"), &playing("s1"), at(0, 0));
            assert!(!here.holds());
            assert!(here.lost(Some("s1"), false, true), "{about}: it is paused");
            assert!(!here.lost(Some("s1"), false, false), "{about}: once");
            assert!(here.holds());
            assert_eq!(here.back(Some("s1"), "kitchen", &devices, at(back_ms, 0)), goes_on, "{about}");
            assert_eq!(here.holds(), !goes_on, "{about}");
            assert!(!here.back(Some("s1"), "kitchen", &first_list(true, Some("m1")), at(0, 0)), "{about}");

            // Whoever presses play there chooses it, that is no answer.
            assert!(here.now(Some("s1"), true, false));
            assert_eq!(here.receipt(true).is_some(), goes_on, "{about}");
            assert!(here.take(Some("m3"), &playing("s1"), at(back_ms, 0)), "Try again");
            assert!(!here.holds(), "{about}");
        }
    }

    #[test]
    fn a_break_lasts_as_long_as_the_clock_says_that_has_moved_further() {
        let cases = [
            ("both agree", at(3_000, 3_000), true),
            ("the device slept", at(3_000, 60_000), false),
            ("the clock was set forward", at(3_000, 3_600_000), false),
            ("the clock was set back", at(3_000, -3_600_000), true),
            ("it was set back, but the limit is over", at(10_000, -3_600_000), false),
        ];
        for (about, passed, goes_on) in cases {
            let start = at(500, 1_800_000_000_000);
            let mut here = MoveArrivals::default();
            here.take(Some("m1"), &playing("s1"), start);
            here.lost(Some("s1"), false, true);
            let now = at(start.running_ms + passed.running_ms, start.wall_ms + passed.wall_ms);
            let devices = first_list(true, Some("m1"));
            assert_eq!(here.back(Some("s1"), "kitchen", &devices, now), goes_on, "{about}");
        }
    }

    #[test]
    fn a_break_stops_nothing_that_was_not_sent_or_plays_already() {
        let back = |here: &mut MoveArrivals, song| {
            here.back(Some(song), "kitchen", &first_list(true, Some("m1")), at(1, 1))
        };
        let mut here = MoveArrivals::default();
        assert!(!here.lost(Some("s1"), false, true), "music of its own");
        here.take(Some("m1"), &playing("s1"), at(0, 0));
        assert!(!here.lost(Some("s1"), true, false), "it plays");
        assert!(!here.holds() && !back(&mut here, "s1"));

        here.take(Some("m1b"), &playing("s1"), at(0, 0));
        here.asked_here();
        assert!(!here.lost(Some("s1"), false, true) && !here.holds(), "asked for on this device");

        here = MoveArrivals::default();
        here.take(Some("m1"), &playing("s1"), at(0, 0));
        assert!(!here.lost(Some("s1"), false, false), "paused by somebody");
        assert!(!back(&mut here, "s1"), "and it stays paused");

        // The song is still looked up while another one is loaded.
        here = MoveArrivals::default();
        here.take(Some("m1"), &playing("s1"), at(0, 0));
        assert!(!here.lost(Some("s9"), false, true), "the other one is not touched");
        assert!(here.holds(), "it is found now, and waits");
        assert!(!back(&mut here, "s9"));
        assert!(!here.holds(), "it is found later, and starts");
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
            (Some(moved_away(paused("s9"))), Some("s1"), DeviceTap::Move),
            (Some(long(500, paused("s1"))), Some("s1"), DeviceTap::Ask),
            (Some(long(499, paused("s1"))), Some("s1"), DeviceTap::Move),
            (Some(PlaybackSnapshot { queue_window_start: 3, ..paused("s1") }), Some("s1"), DeviceTap::Ask),
            (Some(paused("s9")), None, DeviceTap::Control),
            (None, None, DeviceTap::Control),
        ] {
            let list = [device("kitchen", kitchen.clone())];
            assert_eq!(on_device_tap("kitchen", &list, moving), does, "{kitchen:?} {moving:?}");
        }
        assert_eq!(on_device_tap("kitchen", &[], Some("s1")), DeviceTap::Nothing);
    }

    /// Between a choice here and the list that tells about it, the older list is wrong.
    #[test]
    fn music_that_was_moved_away_is_not_the_music_of_this_device() {
        let list = [device("here", Some(moved_away(paused("s1")))), device("kitchen", None)];
        for (own, moved) in [
            (paused("s1"), true),
            (PlaybackSnapshot { position_ms: 7, ..paused("s1") }, true),
            (playing("s1"), false),
            (paused("s2"), false),
            (PlaybackSnapshot { queue_song_ids: vec!["s1".into()], ..paused("s1") }, false),
            (PlaybackSnapshot { queue_index: 1, ..paused("s1") }, false),
        ] {
            assert_eq!(own_as_listed(own.clone(), "here", &list).moved_away, moved, "{own:?}");
            assert!(!own_as_listed(own.clone(), "kitchen", &list).moved_away);
            assert!(!own_as_listed(moved_away(own), "gone", &list).moved_away);
        }
    }

    #[test]
    fn music_that_is_moved_starts_exactly_where_it_was_paused() {
        // The clock of this device is 30 s ahead of the one that sent the music.
        let (sent, now) = (playing("s1"), 1_700_000_030_500);
        assert_eq!(sent.starts_at_ms(Some("m1"), now), 104_000);
        assert_eq!(sent.starts_at_ms(None, now), 134_000, "an older source has not paused first");
        let undated = PlaybackSnapshot { updated_at_ms: 0, updated_at_unix: 0, ..sent.clone() };
        assert_eq!(undated.starts_at_ms(None, now), 104_000);
        let beyond = PlaybackSnapshot { position_ms: 900_000, is_playing: false, ..sent };
        assert_eq!(beyond.starts_at_ms(None, now), beyond.duration_ms);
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
    fn rows_keep_their_place() {
        let ids = |known: &[&str], online: &[&str]| {
            let named = |ids: &[&str]| ids.iter().map(|id| device(id, None)).collect::<Vec<_>>();
            let mut met = Vec::new();
            meet(&mut met, &named(known), "here");
            let (known, online) = (met, named(online));
            in_order_of_arrival(&known, &online)
                .iter()
                .map(|device| device.device_id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&[], &["a", "b"]), ["a", "b"]);
        assert_eq!(ids(&["c", "b"], &["a", "b", "c", "d"]), ["c", "b", "a", "d"]);
    }

    #[test]
    fn a_number_stays_with_its_device_also_when_the_first_of_that_name_leaves() {
        let named = |id: &str, name: &str| ConnectDevice { name: name.into(), ..device(id, None) };
        let numbers = |known: &[KnownDevice]| {
            known.iter().map(|met| (met.id.clone(), met.number)).collect::<Vec<_>>()
        };
        let mut known = Vec::new();
        meet(&mut known, &[named("here", "Kitchen"), named("a", "Kitchen"), named("b", " kitchen")], "here");
        assert_eq!(numbers(&known), [("a".into(), None), ("b".into(), Some(2))]);
        meet(&mut known, &[named("b", "Kitchen")], "here");
        meet(&mut known, &[named("c", "Kitchen"), named("a", "Attic")], "here");
        assert_eq!(numbers(&known), [("a".into(), None), ("b".into(), Some(2)), ("c".into(), Some(3))]);
        assert_eq!(known[0].name, "Attic");
        meet(&mut known, &[named("a", "Kitchen")], "here");
        assert_eq!(known[0].number, Some(4), "somebody else could mean the first one by now");
    }
}
