//! Per-user multi-device Connect presence, playback state sync, and remote command handoff.
//!
//! Each signed-in user gets an isolated `UserConnectRoom` keyed by `UserId`. Devices register
//! over `WS /api/ws/connect`, broadcast their current `PlaybackSnapshot`, send targeted
//! `ConnectCommand`s to sibling devices, and claim active playback (which pauses the previous
//! active device and transfers its snapshot to the claiming device).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

use shared::client::{
    ConnectCommand, ConnectDevice, ConnectServerEvent, DevicePlatform, PlaybackSnapshot,
};
use shared::device_move::{is_same_rest, song_of, Leaving, MoveReceipt, MAX_QUEUE_SONG_IDS};
use tokio::sync::{broadcast, RwLock};

use crate::auth::UserId;

mod member_remote;
use member_remote::{MemberIntent, MemberSession};

const MAX_DEVICE_ID_CHARS: usize = 128;
const MAX_DEVICE_NAME_CHARS: usize = 128;
const MAX_QUEUE_TRACKS: usize = 100;
const MAX_QUEUE_ITEM_FIELD_CHARS: usize = 256;
const MAX_SUFFIX_CHARS: usize = 32;
const MAX_CONTENT_TYPE_CHARS: usize = 128;
const MAX_KEPT_SONGS: usize = 256;
const MAX_MOVE_ID_CHARS: usize = 64;
const MAX_REMEMBERED_MOVES: usize = 32;
const PAUSE_ACK_WINDOW_MS: i64 = 1_500;

fn cap_chars(s: String, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

pub(crate) fn sanitize_device_name(name: String) -> Option<String> {
    let capped = cap_chars(name, MAX_DEVICE_NAME_CHARS);
    if capped.is_empty() {
        None
    } else {
        Some(capped)
    }
}

fn sanitize_move_id(id: String) -> Option<String> {
    let capped = cap_chars(id, MAX_MOVE_ID_CHARS);
    (!capped.is_empty()).then_some(capped)
}

fn sanitize_volume(volume: f32) -> f32 {
    if volume.is_nan() {
        1.0
    } else {
        volume.clamp(0.0, 1.0)
    }
}

fn sanitize_snapshot(mut snapshot: PlaybackSnapshot, user: &UserId) -> PlaybackSnapshot {
    snapshot.active_play = snapshot.active_play.filter(|play| {
        play.matches_song(snapshot.song_id.as_deref())
            && (snapshot.queue_song_ids.is_empty()
                || snapshot.queue_song_ids.get(snapshot.queue_index) == Some(&play.song_id))
            && (play.expected_user_id == user.as_str()
                || (play.expected_user_id.is_empty() && play.generation.is_none()))
    });
    snapshot.receipt = snapshot.receipt.and_then(|receipt| {
        let move_id = sanitize_move_id(receipt.move_id)?;
        Some(MoveReceipt { move_id, ..receipt })
    });
    snapshot.moved_away = false;
    snapshot.volume = sanitize_volume(snapshot.volume);
    snapshot.rating = snapshot.rating.map(|rating| rating.min(5));
    snapshot.suffix = snapshot
        .suffix
        .take()
        .map(|s| cap_chars(s, MAX_SUFFIX_CHARS))
        .filter(|s| !s.is_empty());
    snapshot.content_type = snapshot
        .content_type
        .take()
        .map(|s| cap_chars(s, MAX_CONTENT_TYPE_CHARS))
        .filter(|s| !s.is_empty());
    // A partial flag list can misclassify manual entries when IDs repeat.
    if snapshot.queue_endless.len() != snapshot.queue_song_ids.len() {
        snapshot.queue_endless.clear();
    }
    if snapshot.queue_song_ids.is_empty() {
        snapshot.queue_index = 0;
        snapshot.queue_window_start = 0;
    } else {
        let clamped_index = snapshot
            .queue_index
            .min(snapshot.queue_song_ids.len() - 1);
        if snapshot.queue_song_ids.len() > MAX_QUEUE_SONG_IDS {
            let total = snapshot.queue_song_ids.len();
            let half = MAX_QUEUE_SONG_IDS / 2;
            let win_start = clamped_index
                .saturating_sub(half)
                .min(total - MAX_QUEUE_SONG_IDS);
            let win_end = win_start + MAX_QUEUE_SONG_IDS;
            snapshot.queue_song_ids = snapshot.queue_song_ids[win_start..win_end].to_vec();
            if !snapshot.queue_endless.is_empty() {
                snapshot.queue_endless = snapshot.queue_endless[win_start..win_end].to_vec();
            }
            snapshot.queue_window_start =
                snapshot.queue_window_start.saturating_add(win_start);
            snapshot.queue_index = clamped_index - win_start;
        } else {
            snapshot.queue_index = clamped_index;
        }
    }
    if snapshot.queue_tracks.is_empty() {
        snapshot.queue_tracks_offset = 0;
    } else if snapshot.queue_tracks.len() > MAX_QUEUE_TRACKS {
        let total_tracks = snapshot.queue_tracks.len();
        let active_local = snapshot
            .true_queue_index()
            .checked_sub(snapshot.queue_tracks_offset)
            .filter(|&row| row < total_tracks);
        if let Some(local_idx) = active_local {
            let half = MAX_QUEUE_TRACKS / 2;
            let track_win_start = local_idx
                .saturating_sub(half)
                .min(total_tracks - MAX_QUEUE_TRACKS);
            let track_win_end = track_win_start + MAX_QUEUE_TRACKS;
            snapshot.queue_tracks =
                snapshot.queue_tracks[track_win_start..track_win_end].to_vec();
            snapshot.queue_tracks_offset = snapshot
                .queue_tracks_offset
                .saturating_add(track_win_start);
        } else {
            snapshot.queue_tracks.truncate(MAX_QUEUE_TRACKS);
        }
    }
    for item in &mut snapshot.queue_tracks {
        item.song_id = cap_chars(std::mem::take(&mut item.song_id), MAX_QUEUE_ITEM_FIELD_CHARS);
        item.title = cap_chars(std::mem::take(&mut item.title), MAX_QUEUE_ITEM_FIELD_CHARS);
        item.artist = cap_chars(std::mem::take(&mut item.artist), MAX_QUEUE_ITEM_FIELD_CHARS);
        item.album = cap_chars(std::mem::take(&mut item.album), MAX_QUEUE_ITEM_FIELD_CHARS);
        item.cover_art_id = item
            .cover_art_id
            .take()
            .map(|s| cap_chars(s, MAX_QUEUE_ITEM_FIELD_CHARS))
            .filter(|s| !s.is_empty());
        item.suffix = item
            .suffix
            .take()
            .map(|s| cap_chars(s, MAX_SUFFIX_CHARS))
            .filter(|s| !s.is_empty());
        item.content_type = item
            .content_type
            .take()
            .map(|s| cap_chars(s, MAX_CONTENT_TYPE_CHARS))
            .filter(|s| !s.is_empty());
    }
    snapshot
}

/// Internal envelope routed over a user's broadcast channel.
/// When `target_device_id` is `Some(id)`, only that device's WebSocket loop forwards `event`
/// (and when `target_conn_id` is `Some(cid)`, only that exact connection).
/// `Superseded` is an internal takeover signal causing older sockets for `device_id` to exit
/// immediately.
#[derive(Debug, Clone)]
pub(crate) enum ConnectEnvelope {
    /// Checked against the live grant and the player again by its socket.
    Member(MemberIntent),
    Event {
        target_device_id: Option<String>,
        target_conn_id: Option<u64>,
        event: Box<ConnectServerEvent>,
    },
    Superseded {
        device_id: String,
        before_conn_id: u64,
    },
}

/// Result of checking or restoring a live WebSocket connection's registration in the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnStatus {
    /// This `conn_id` is still the active registration for `device_id`.
    Active,
    /// This `conn_id` had been evicted by `prune_stale` and was automatically re-registered.
    ReRegistered,
    /// A newer `conn_id` superseded `device_id`; this stale socket must not overwrite it.
    Superseded,
}

/// Result of a periodic server keepalive check for a registered WebSocket handler.
#[derive(Debug, Clone)]
pub(crate) enum KeepaliveCheck {
    /// Connection is active in the room; send this `DeviceList` frame to keep proxies alive.
    Active(ConnectServerEvent),
    /// Connection was pruned by `prune_stale` (e.g., throttled background tab) but not superseded;
    /// send this `DeviceList` frame to keep proxies alive until the client wakes and re-registers.
    Pruned(ConnectServerEvent),
    /// A newer connection superseded this `device_id`; close the stale socket cleanly.
    Superseded,
}

struct DeviceEntry {
    device: ConnectDevice,
    member_session: Option<MemberSession>,
    conn_id: u64,
    /// True after another device took active playback while this device was playing.
    /// Stale in-flight `UpdateState { is_playing: true }` frames within the pause handshake
    /// window will not auto-promote this device back to active until it reports
    /// `is_playing: false`, sends a fresh play snapshot past the window, or calls `ClaimActive`.
    awaiting_pause_ack: bool,
    /// Baseline Unix epoch millisecond timestamp when `awaiting_pause_ack` was armed.
    pause_ack_since_ms: Option<i64>,
}

/// Maximum concurrent registered devices kept per user in `ConnectHub`.
const MAX_DEVICES_PER_USER: usize = 64;

struct UserConnectRoom {
    devices: HashMap<String, DeviceEntry>,
    /// What devices held that are not on the list. It ends with the connection, except for music
    /// that was moved away: the same device comes back without music of its own.
    asleep: HashMap<String, Asleep>,
    /// Highest `conn_id` ever registered for each `device_id` in this room, with the unix
    /// timestamp when it was recorded so `prune_stale` can bound memory over time while still
    /// preventing superseded older sockets from resurrecting immediately after disconnect.
    latest_conn_id: HashMap<String, (u64, i64)>,
    active_device_id: Option<String>,
    /// The last songs the user kept. A device hears of it later than the others and says until
    /// then that they still wait.
    kept_songs: VecDeque<String>,
    /// The attempts to move the music to one device, the newest last, until it has answered.
    open_moves: Vec<OpenMove>,
    /// The device they go to when its connection has ended, and the music on its way there.
    away: Option<(String, PlaybackSnapshot)>,
    /// Moves that were overtaken by another choice before their device answered. It may still
    /// start that music, for example when it comes back from a break.
    withdrawn_moves: VecDeque<WithdrawnMove>,
    /// The music that goes from one device to another right now.
    leaving: Option<Leaving>,
    sender: broadcast::Sender<ConnectEnvelope>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenMove {
    move_id: String,
    device_id: String,
}

struct Asleep {
    conn_id: u64,
    held: PlaybackSnapshot,
}

struct WithdrawnMove {
    open: OpenMove,
    /// The device has said something about it. Whoever presses play there afterwards is heard.
    heard: bool,
}

/// What a device says about music that the listener has given up on by now.
#[derive(PartialEq)]
enum GivenUp {
    /// It starts, and nobody has told it yet.
    Starts,
    /// It still loads, so it has not read the pause.
    Loads,
    /// It holds the song, or somebody plays it there.
    Obeys,
}

/// Music on its way to a device, as it was sent.
struct Sent<'a> {
    target_device_id: &'a str,
    snapshot: PlaybackSnapshot,
    move_id: Option<String>,
}

impl UserConnectRoom {
    fn new() -> Self {
        let (sender, _) = broadcast::channel(128);
        Self {
            devices: HashMap::new(),
            asleep: HashMap::new(),
            latest_conn_id: HashMap::new(),
            active_device_id: None,
            kept_songs: VecDeque::new(),
            open_moves: Vec::new(),
            away: None,
            withdrawn_moves: VecDeque::new(),
            leaving: None,
            sender,
        }
    }

    /// A kept song waits on no device any more, whatever `snapshot` says.
    fn settle(&self, snapshot: &mut PlaybackSnapshot) {
        let song = snapshot.song_id.as_ref();
        if snapshot.is_pending_discovery && song.is_some_and(|id| self.kept_songs.contains(id)) {
            snapshot.is_pending_discovery = false;
        }
    }

    /// The listener still waits for the music that `held` stands for.
    fn is_waited_for(&self, device_id: &str, held: &PlaybackSnapshot) -> bool {
        held.receipt.as_ref().is_some_and(|receipt| {
            let is_this = |open: &OpenMove| {
                open.device_id == device_id && open.move_id == receipt.move_id
            };
            !receipt.settled && self.open_moves.iter().any(is_this)
        })
    }

    /// The music goes to `device_id` now, so open moves to another device no longer count.
    fn withdraw_move_elsewhere(&mut self, device_id: &str) {
        self.leaving.take_if(|music| music.to != device_id);
        if self.open_moves.first().is_some_and(|open| open.device_id != device_id) {
            for open in self.open_moves.drain(..) {
                self.withdrawn_moves.push_front(WithdrawnMove { open, heard: false });
            }
            self.withdrawn_moves.truncate(MAX_REMEMBERED_MOVES);
        }
    }

    /// The listener wants the music on this device, once more perhaps. An answer to an earlier
    /// attempt is no reason to stop it.
    fn open_move(&mut self, device_id: &str, move_id: Option<String>) {
        let (again, others): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.withdrawn_moves)
            .into_iter()
            .partition(|was| was.open.device_id == device_id);
        self.withdrawn_moves = others;
        self.open_moves.extend(again.into_iter().rev().filter(|was| !was.heard).map(|was| was.open));
        self.open_moves
            .extend(move_id.map(|move_id| OpenMove { move_id, device_id: device_id.to_string() }));
        let oldest = self.open_moves.len().saturating_sub(MAX_REMEMBERED_MOVES);
        self.open_moves.drain(..oldest);
    }

    fn hear_answer(&mut self, device_id: &str, snapshot: &mut PlaybackSnapshot) -> Option<GivenUp> {
        let receipt = snapshot.receipt.as_mut()?;
        let is_this = |open: &OpenMove| {
            open.device_id == device_id && open.move_id == receipt.move_id
        };
        if let Some(given_up) = self.withdrawn_moves.iter_mut().find(|was| is_this(&was.open)) {
            let loads = !snapshot.is_playing && !receipt.settled;
            // It confirms nothing to the client that still waits for it.
            receipt.settled = false;
            if snapshot.is_playing {
                snapshot.receipt = None;
            }
            return match std::mem::replace(&mut given_up.heard, true) {
                false if loads || snapshot.is_playing => Some(GivenUp::Starts),
                true if loads => Some(GivenUp::Loads),
                _ => Some(GivenUp::Obeys),
            };
        }
        if receipt.settled {
            // It has the music now, whichever attempt brought it. A newer one is still on its way.
            if let Some(answered) = self.open_moves.iter().rposition(is_this) {
                self.open_moves.drain(..=answered);
            }
        }
        None
    }

    /// The music that is sent leaves the device that holds it, which is not always the sender.
    fn leaves(&mut self, holders: [Option<&str>; 2], to: &str, sent: &PlaybackSnapshot) {
        self.leaving = holders.into_iter().flatten().filter(|from| *from != to).find_map(|from| {
            let held = self.devices.get(from)?.device.snapshot.as_ref()?;
            // Nobody knows what a device holds that has not answered yet.
            let known = !held.is_unanswered();
            Leaving::new(from, to, sent).filter(|music| known && music.is_all_of(held))
        });
    }

    /// `device_id` says what it plays or holds. `true` when music has arrived there, and what is
    /// left of it on the other device is marked.
    fn arrives(&mut self, device_id: &str, said: &PlaybackSnapshot) -> bool {
        let there = |music: &mut Leaving| music.to == device_id && music.has_arrived(said);
        let Some(music) = self.leaving.take_if(there) else {
            return false;
        };
        let held = self.devices.get_mut(&music.from).and_then(|entry| entry.device.snapshot.as_mut());
        let Some(held) = held.filter(|held| !held.is_playing && music.is_all_of(held)) else {
            return false;
        };
        held.moved_away = true;
        true
    }

    /// Takes a device off the list. Its connection may still be open, and then it comes back with
    /// what it held. Nobody knows whether it still plays.
    fn put_to_sleep(&mut self, device_id: &str) {
        let Some(DeviceEntry { conn_id, device, .. }) = self.devices.remove(device_id) else {
            return;
        };
        if let Some(held) = device.snapshot {
            let held = PlaybackSnapshot { is_playing: false, ..held };
            if self.asleep.len() >= MAX_DEVICES_PER_USER {
                self.asleep.retain(|_, asleep| !asleep.held.moved_away);
            }
            self.asleep.insert(device_id.to_string(), Asleep { conn_id, held });
        }
    }

    /// The connection of a device has ended, or another one takes its place.
    fn forget_asleep(&mut self, device_id: &str) {
        if self.asleep.get(device_id).is_some_and(|asleep| !asleep.held.moved_away) {
            self.asleep.remove(device_id);
        }
    }

    fn device_list_event(&self) -> ConnectServerEvent {
        let mut devices: Vec<ConnectDevice> =
            self.devices.values().map(|e| e.device.clone()).collect();
        devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));
        ConnectServerEvent::DeviceList {
            devices,
            active_device_id: self.active_device_id.clone(),
        }
    }

    fn refresh_active_flags(&mut self) {
        let active = self.active_device_id.as_deref();
        for (id, entry) in &mut self.devices {
            entry.device.is_active = active == Some(id.as_str());
            if !entry.device.is_active {
                entry.member_session = None;
            }
        }
    }

    fn broadcast_all(&self, event: ConnectServerEvent) {
        let _ = self.sender.send(ConnectEnvelope::Event {
            target_device_id: None,
            target_conn_id: None,
            event: Box::new(event),
        });
    }

    fn send_to(&self, device_id: &str, event: ConnectServerEvent) {
        let target_conn_id = self.devices.get(device_id).map(|e| e.conn_id);
        let _ = self.sender.send(ConnectEnvelope::Event {
            target_device_id: Some(device_id.to_string()),
            target_conn_id,
            event: Box::new(event),
        });
    }

    fn notify_superseded(&self, device_id: &str, before_conn_id: u64) {
        let _ = self.sender.send(ConnectEnvelope::Superseded {
            device_id: device_id.to_string(),
            before_conn_id,
        });
    }

    fn is_superseded(&self, device_id: &str, conn_id: u64) -> bool {
        self.latest_conn_id
            .get(device_id)
            .is_some_and(|&(latest, _)| conn_id < latest)
    }

    /// Ensures the room does not exceed `MAX_DEVICES_PER_USER` when adding a new `device_id` by
    /// evicting the oldest idle non-active device first (or the oldest device if all are active).
    fn enforce_device_cap(&mut self, incoming_device_id: &str) {
        if self.devices.contains_key(incoming_device_id) {
            return;
        }
        while self.devices.len() >= MAX_DEVICES_PER_USER {
            let victim = self
                .devices
                .iter()
                .filter(|(id, _)| self.active_device_id.as_deref() != Some(id.as_str()))
                .min_by_key(|(_, e)| e.device.last_seen_unix)
                .or_else(|| self.devices.iter().min_by_key(|(_, e)| e.device.last_seen_unix))
                .map(|(id, _)| id.clone());
            match victim {
                Some(id) => {
                    self.put_to_sleep(&id);
                    if self.active_device_id.as_deref() == Some(id.as_str()) {
                        self.active_device_id = None;
                    }
                }
                None => break,
            }
        }
    }

    /// Ensures `(device_id, conn_id)` is present in `self.devices` (touching `last_seen_unix`).
    /// If the device was evicted by `prune_stale` while its WebSocket stayed open, re-inserts it
    /// with the same `conn_id` and broadcasts the updated `DeviceList`. If a newer `conn_id`
    /// superseded `device_id` (even if that newer socket later disconnected), returns
    /// `ConnStatus::Superseded` without modifying the room.
    fn ensure_conn(
        &mut self,
        device_id: &str,
        conn_id: u64,
        name: &str,
        platform: DevicePlatform,
        now: i64,
    ) -> ConnStatus {
        if self.is_superseded(device_id, conn_id) {
            return ConnStatus::Superseded;
        }
        match self.devices.get_mut(device_id) {
            Some(entry) if entry.conn_id == conn_id => {
                if !entry.recently_seen(now) {
                    entry.member_session = None;
                }
                entry.device.last_seen_unix = now;
                ConnStatus::Active
            }
            Some(_) => ConnStatus::Superseded,
            None => {
                let capped_name = {
                    let c = cap_chars(name.to_string(), MAX_DEVICE_NAME_CHARS);
                    if c.is_empty() {
                        "Soulbeet Client".to_string()
                    } else {
                        c
                    }
                };
                if self.active_device_id.is_none() {
                    self.active_device_id = Some(device_id.to_string());
                }
                self.enforce_device_cap(device_id);
                let asleep = self.asleep.remove(device_id).filter(|was| was.conn_id == conn_id);
                self.devices.insert(
                    device_id.to_string(),
                    DeviceEntry {
                        member_session: None,
                        device: ConnectDevice {
                            device_id: device_id.to_string(),
                            name: capped_name,
                            platform,
                            is_active: self.active_device_id.as_deref() == Some(device_id),
                            last_seen_unix: now,
                            snapshot: asleep.map(|was| was.held),
                        },
                        conn_id,
                        awaiting_pause_ack: false,
                        pause_ack_since_ms: None,
                    },
                );
                self.refresh_active_flags();
                self.broadcast_all(self.device_list_event());
                ConnStatus::ReRegistered
            }
        }
    }
}

/// Global Connect hub shared by all WebSocket handlers.
pub static CONNECT_HUB: LazyLock<ConnectHub> = LazyLock::new(ConnectHub::new);

pub struct ConnectHub {
    rooms: RwLock<HashMap<UserId, UserConnectRoom>>,
    next_conn_id: AtomicU64,
}

impl Default for ConnectHub {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectHub {
    pub fn new() -> Self {
        Self {
            rooms: RwLock::new(HashMap::new()),
            next_conn_id: AtomicU64::new(1),
        }
    }

    fn now_unix() -> i64 {
        chrono::Utc::now().timestamp()
    }

    fn now_ms() -> i64 {
        chrono::Utc::now().timestamp_millis()
    }

    /// Registers `device_id` in `user`'s room, broadcasts the updated `DeviceList` to existing
    /// subscribers, and then subscribes the new connection (under the same write lock so the
    /// connecting client does not receive a duplicate initial `DeviceList`).
    /// Returns `(conn_id, sanitized_device_id, initial_device_list, receiver)`.
    pub(crate) async fn register(
        &self,
        user: &UserId,
        device_id: String,
        name: String,
        platform: DevicePlatform,
    ) -> (
        u64,
        String,
        ConnectServerEvent,
        broadcast::Receiver<ConnectEnvelope>,
    ) {
        self.reregister(user, None, device_id, name, platform).await
    }

    /// Atomically registers or renames a connection under a single write lock.
    /// If `previous` is `Some((old_device_id, old_conn_id))` and the device id changed, removes
    /// `old_device_id` only if its `conn_id` still matches `old_conn_id` (carrying over snapshot
    /// and active status cleanly).
    pub(crate) async fn reregister(
        &self,
        user: &UserId,
        previous: Option<(&str, u64)>,
        device_id: String,
        name: String,
        platform: DevicePlatform,
    ) -> (
        u64,
        String,
        ConnectServerEvent,
        broadcast::Receiver<ConnectEnvelope>,
    ) {
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let device_id = cap_chars(device_id, MAX_DEVICE_ID_CHARS);
        let name = {
            let capped = cap_chars(name, MAX_DEVICE_NAME_CHARS);
            if capped.is_empty() {
                "Soulbeet Client".to_string()
            } else {
                capped
            }
        };

        let mut rooms = self.rooms.write().await;
        let room = rooms.entry(user.clone()).or_insert_with(UserConnectRoom::new);

        let mut carried_snapshot = None;
        if let Some((old_id, old_conn_id)) = previous {
            if old_id != device_id {
                let owned = room
                    .devices
                    .get(old_id)
                    .is_some_and(|e| e.conn_id == old_conn_id);
                if owned {
                    if let Some(old_entry) = room.devices.remove(old_id) {
                        carried_snapshot = old_entry.device.snapshot;
                    }
                    if room.active_device_id.as_deref() == Some(old_id) {
                        room.active_device_id = Some(device_id.clone());
                    }
                } else if room.asleep.get(old_id).is_some_and(|was| was.conn_id == old_conn_id) {
                    room.asleep.remove(old_id);
                }
            }
        }

        let existing_snapshot = room
            .devices
            .get(&device_id)
            .and_then(|e| e.device.snapshot.clone())
            .or(carried_snapshot)
            .or_else(|| room.away.take_if(|(id, _)| *id == device_id).map(|(_, sent)| sent))
            .filter(|held| !held.is_unanswered() || room.is_waited_for(&device_id, held));

        // The device reads in its first list whether the music still belongs there.
        let is_wanted = existing_snapshot.as_ref().is_some_and(PlaybackSnapshot::is_unanswered)
            && !room.devices.values().any(|other| {
                other.device.snapshot.as_ref().is_some_and(PlaybackSnapshot::is_heard)
            });
        if room.active_device_id.is_none() || is_wanted {
            room.active_device_id = Some(device_id.clone());
        }

        let now = Self::now_unix();
        room.enforce_device_cap(&device_id);
        room.latest_conn_id.insert(device_id.clone(), (conn_id, now));
        room.forget_asleep(&device_id);
        room.devices.insert(
            device_id.clone(),
            DeviceEntry {
                member_session: None,
                device: ConnectDevice {
                    device_id: device_id.clone(),
                    name,
                    platform,
                    is_active: room.active_device_id.as_deref() == Some(device_id.as_str()),
                    last_seen_unix: now,
                    snapshot: existing_snapshot,
                },
                conn_id,
                awaiting_pause_ack: false,
                pause_ack_since_ms: None,
            },
        );
        room.refresh_active_flags();

        // Tell any older socket for this `device_id` to exit immediately before subscribing the new one.
        room.notify_superseded(&device_id, conn_id);
        let list = room.device_list_event();
        room.broadcast_all(list.clone());
        // Subscribe AFTER broadcasting so this connection gets `list` once via direct send.
        let rx = room.sender.subscribe();
        (conn_id, device_id, list, rx)
    }

    /// Removes `device_id` from `user`'s room only if its active connection id matches `conn_id`,
    /// preventing a closing stale socket from evicting a newer live connection with the same id.
    pub(crate) async fn unregister(&self, user: &UserId, device_id: &str, conn_id: u64) {
        let mut rooms = self.rooms.write().await;
        let Some(room) = rooms.get_mut(user) else {
            return;
        };
        let owned = room
            .devices
            .get(device_id)
            .is_some_and(|entry| entry.conn_id == conn_id);
        if owned {
            let held = room.devices.get(device_id).and_then(|entry| entry.device.snapshot.clone());
            if let Some(held) = held.filter(|held| room.is_waited_for(device_id, held)) {
                room.away = Some((device_id.to_string(), held));
            }
            room.put_to_sleep(device_id);
        }
        if room.asleep.get(device_id).is_some_and(|asleep| asleep.conn_id == conn_id) {
            room.forget_asleep(device_id);
        }
        if owned {
            if room.active_device_id.as_deref() == Some(device_id) {
                room.active_device_id = room
                    .devices
                    .values()
                    .max_by_key(|e| e.device.last_seen_unix)
                    .map(|e| e.device.device_id.clone());
                room.refresh_active_flags();
            }
            if !room.devices.is_empty() || room.sender.receiver_count() > 0 {
                room.broadcast_all(room.device_list_event());
            }
        }
        if room.devices.is_empty() && room.sender.receiver_count() == 0 {
            rooms.remove(user);
        }
    }

    /// Connection-aware heartbeat: refreshes `last_seen_unix` if `conn_id` is still active,
    /// automatically re-registers the device if it was evicted by `prune_stale`, and refuses
    /// to touch the entry if a newer `conn_id` superseded it.
    pub(crate) async fn heartbeat_conn(
        &self,
        user: &UserId,
        device_id: &str,
        conn_id: u64,
        name: &str,
        platform: DevicePlatform,
    ) -> ConnStatus {
        let now = Self::now_unix();
        let mut rooms = self.rooms.write().await;
        let room = rooms.entry(user.clone()).or_insert_with(UserConnectRoom::new);
        room.ensure_conn(device_id, conn_id, name, platform, now)
    }

    /// Returns a `DeviceList` keepalive snapshot for `(device_id, conn_id)`, or `Superseded`
    /// when a newer connection has taken over `device_id`.
    pub(crate) async fn keepalive_snapshot(
        &self,
        user: &UserId,
        device_id: &str,
        conn_id: u64,
    ) -> KeepaliveCheck {
        let rooms = self.rooms.read().await;
        let Some(room) = rooms.get(user) else {
            return KeepaliveCheck::Pruned(ConnectServerEvent::DeviceList {
                devices: vec![],
                active_device_id: None,
            });
        };
        let list = room.device_list_event();
        if room.is_superseded(device_id, conn_id) {
            return KeepaliveCheck::Superseded;
        }
        match room.devices.get(device_id) {
            Some(entry) if entry.conn_id == conn_id => KeepaliveCheck::Active(list),
            Some(_) => KeepaliveCheck::Superseded,
            None => KeepaliveCheck::Pruned(list),
        }
    }

    /// Updates a device's playback snapshot and broadcasts `PlaybackUpdated`.
    /// When `snapshot.is_playing` is true (and the device is not still awaiting pause ack from a
    /// `ClaimActive`), promotes the device to active and pauses the previously active device.
    /// Returns `true` if the device was registered.
    #[cfg(test)]
    pub(crate) async fn update_state(
        &self,
        user: &UserId,
        device_id: &str,
        snapshot: PlaybackSnapshot,
    ) -> bool {
        let snapshot = sanitize_snapshot(snapshot, user);
        let mut rooms = self.rooms.write().await;
        let Some(room) = rooms.get_mut(user) else {
            return false;
        };
        Self::apply_state_update(room, device_id, snapshot, None, Self::now_unix(), Self::now_ms())
    }

    /// Connection-aware state update: recovers from stale pruning before applying `snapshot`,
    /// and ignores frames from a superseded `conn_id`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn update_state_conn(
        &self,
        user: &UserId,
        device_id: &str,
        conn_id: u64,
        name: &str,
        platform: DevicePlatform,
        snapshot: PlaybackSnapshot,
        member_volume: Option<bool>,
    ) -> ConnStatus {
        let snapshot = sanitize_snapshot(snapshot, user);
        let now = Self::now_unix();
        let now_ms = Self::now_ms();
        let mut rooms = self.rooms.write().await;
        let room = rooms.entry(user.clone()).or_insert_with(UserConnectRoom::new);
        let status = room.ensure_conn(device_id, conn_id, name, platform, now);
        if status != ConnStatus::Superseded {
            Self::apply_state_update(room, device_id, snapshot, member_volume, now, now_ms);
        }
        status
    }

    fn apply_state_update(
        room: &mut UserConnectRoom,
        device_id: &str,
        mut snapshot: PlaybackSnapshot,
        member_volume: Option<bool>,
        now: i64,
        now_ms: i64,
    ) -> bool {
        room.settle(&mut snapshot);
        let asleep = song_of(&snapshot).and_then(|_| room.asleep.remove(device_id));
        // A device keeps its last receipt on unrelated songs. Only the answer to an
        // outstanding move can start a member session on a paused player.
        let settled_move = room.open_moves.last().is_some_and(|open| {
            open.device_id == device_id
                && snapshot
                    .receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.settled && receipt.move_id == open.move_id)
        });
        let given_up = room.hear_answer(device_id, &mut snapshot);
        let can_promote = match room.devices.get_mut(device_id) {
            Some(entry) => {
                entry.device.last_seen_unix = now;
                if given_up == Some(GivenUp::Starts) {
                    entry.member_session = None;
                    entry.awaiting_pause_ack = true;
                    entry.pause_ack_since_ms = Some(now_ms.max(snapshot.effective_updated_at_ms()));
                    entry.device.snapshot =
                        Some(PlaybackSnapshot { is_playing: false, receipt: None, ..snapshot });
                    let from_device_id = room.active_device_id.clone().unwrap_or_default();
                    room.send_to(
                        device_id,
                        ConnectServerEvent::Command {
                            from_device_id,
                            command: ConnectCommand::Pause,
                        },
                    );
                    room.broadcast_all(room.device_list_event());
                    return true;
                }
                if !snapshot.is_playing {
                    if given_up != Some(GivenUp::Loads) {
                        entry.awaiting_pause_ack = false;
                        entry.pause_ack_since_ms = None;
                    }
                } else if entry.awaiting_pause_ack {
                    if let Some(since_ms) = entry.pause_ack_since_ms {
                        if snapshot.effective_updated_at_ms()
                            > since_ms.saturating_add(PAUSE_ACK_WINDOW_MS)
                        {
                            entry.awaiting_pause_ack = false;
                            entry.pause_ack_since_ms = None;
                        }
                    }
                    if entry.awaiting_pause_ack {
                        // Suppress stale in-flight playing frame while awaiting pause ack so
                        // stored state and sibling pickers never flash two playing devices.
                        return true;
                    }
                }
                let before = [entry.device.snapshot.as_ref(), asleep.as_ref().map(|was| &was.held)];
                snapshot.moved_away = before
                    .into_iter()
                    .flatten()
                    .any(|before| before.moved_away && is_same_rest(before, &snapshot));
                entry.record_member_session(
                    &snapshot,
                    member_volume.filter(|_| given_up.is_none()),
                    settled_move,
                );
                // A list names a move only while somebody waits for it.
                let receipt = snapshot.receipt.clone().filter(|_| given_up.is_none());
                entry.device.snapshot = Some(PlaybackSnapshot { receipt, ..snapshot.clone() });
                snapshot.is_playing && !entry.awaiting_pause_ack
            }
            None => return false,
        };
        let arrived = room.arrives(device_id, &snapshot);
        if can_promote {
            room.withdraw_move_elsewhere(device_id);
        }

        let previous_active = if can_promote && room.active_device_id.as_deref() != Some(device_id)
        {
            let prev = room.active_device_id.clone();
            room.active_device_id = Some(device_id.to_string());
            prev
        } else {
            None
        };

        if let Some(prev_id) = previous_active {
            if let Some(prev_entry) = room.devices.get_mut(&prev_id) {
                let prev_was_playing = prev_entry
                    .device
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.is_playing);
                let prev_ts = prev_entry
                    .device
                    .snapshot
                    .as_ref()
                    .map(PlaybackSnapshot::effective_updated_at_ms);
                if let Some(ref mut prev_snap) = prev_entry.device.snapshot {
                    prev_snap.is_playing = false;
                }
                if prev_was_playing {
                    prev_entry.awaiting_pause_ack = true;
                    prev_entry.pause_ack_since_ms =
                        Some(prev_ts.map_or(now_ms, |ts| now_ms.max(ts)));
                } else {
                    prev_entry.awaiting_pause_ack = false;
                    prev_entry.pause_ack_since_ms = None;
                }
            }
            room.send_to(
                &prev_id,
                ConnectServerEvent::Command {
                    from_device_id: device_id.to_string(),
                    command: ConnectCommand::Pause,
                },
            );
            room.refresh_active_flags();
            room.broadcast_all(room.device_list_event());
        } else if arrived {
            room.broadcast_all(room.device_list_event());
        }

        room.broadcast_all(ConnectServerEvent::PlaybackUpdated {
            device_id: device_id.to_string(),
            snapshot,
        });
        true
    }

    /// Transfers active playback to `claiming_device_id`.
    /// If another device was active, marks its snapshot paused (and guards against in-flight
    /// `UpdateState` frames reclaiming active when it was playing), sends `Pause` to it and,
    /// when it had a snapshot, sends `TransferPlayback` to `claiming_device_id`.
    #[cfg(test)]
    pub(crate) async fn claim_active(&self, user: &UserId, claiming_device_id: &str) -> bool {
        let mut rooms = self.rooms.write().await;
        let Some(room) = rooms.get_mut(user) else {
            return false;
        };
        Self::apply_claim_active(room, claiming_device_id, Self::now_unix(), Self::now_ms())
    }

    /// Connection-aware active claim: recovers from stale pruning before claiming active,
    /// and ignores claims from a superseded `conn_id`.
    pub(crate) async fn claim_active_conn(
        &self,
        user: &UserId,
        claiming_device_id: &str,
        conn_id: u64,
        name: &str,
        platform: DevicePlatform,
    ) -> ConnStatus {
        let now = Self::now_unix();
        let now_ms = Self::now_ms();
        let mut rooms = self.rooms.write().await;
        let room = rooms.entry(user.clone()).or_insert_with(UserConnectRoom::new);
        let status = room.ensure_conn(claiming_device_id, conn_id, name, platform, now);
        if status != ConnStatus::Superseded {
            Self::apply_claim_active(room, claiming_device_id, now, now_ms);
        }
        status
    }

    fn apply_claim_active(
        room: &mut UserConnectRoom,
        claiming_device_id: &str,
        now: i64,
        now_ms: i64,
    ) -> bool {
        if !room.devices.contains_key(claiming_device_id) {
            return false;
        }
        room.withdraw_move_elsewhere(claiming_device_id);

        let previous_active = room
            .active_device_id
            .clone()
            .filter(|prev| prev != claiming_device_id);

        if let Some(ref prev_id) = previous_active {
            let prev_snapshot = room.devices.get_mut(prev_id).and_then(|entry| {
                let prev_was_playing = entry
                    .device
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.is_playing);
                let prev_ts = entry
                    .device
                    .snapshot
                    .as_ref()
                    .map(PlaybackSnapshot::effective_updated_at_ms);
                let transferred = entry.device.snapshot.clone();
                if let Some(ref mut snap) = entry.device.snapshot {
                    snap.is_playing = false;
                }
                if prev_was_playing {
                    entry.awaiting_pause_ack = true;
                    entry.pause_ack_since_ms =
                        Some(prev_ts.map_or(now_ms, |ts| now_ms.max(ts)));
                } else {
                    entry.awaiting_pause_ack = false;
                    entry.pause_ack_since_ms = None;
                }
                transferred
            });
            room.send_to(
                prev_id,
                ConnectServerEvent::Command {
                    from_device_id: claiming_device_id.to_string(),
                    command: ConnectCommand::Pause,
                },
            );
            if let Some(mut snapshot) = prev_snapshot {
                if snapshot.is_unanswered() {
                    // Nobody has played this music since it was sent there.
                    snapshot.updated_at_unix = now;
                    snapshot.updated_at_ms = now_ms;
                }
                snapshot.receipt = None;
                snapshot.moved_away = false;
                room.leaves([Some(prev_id), None], claiming_device_id, &snapshot);
                room.send_to(
                    claiming_device_id,
                    ConnectServerEvent::Command {
                        from_device_id: prev_id.clone(),
                        command: ConnectCommand::TransferPlayback {
                            from_device_id: prev_id.clone(),
                            snapshot,
                            move_id: None,
                        },
                    },
                );
            }
        }

        room.active_device_id = Some(claiming_device_id.to_string());
        if let Some(entry) = room.devices.get_mut(claiming_device_id) {
            entry.device.last_seen_unix = now;
            entry.awaiting_pause_ack = false;
            entry.pause_ack_since_ms = None;
        }
        room.refresh_active_flags();
        room.broadcast_all(room.device_list_event());
        true
    }

    /// Connection-aware device rename: recovers from stale pruning before renaming, ignores
    /// superseded sockets and blank names, updates `name` + `last_seen_unix`, and broadcasts
    /// `DeviceList`.
    pub(crate) async fn rename_device_conn(
        &self,
        user_id: &UserId,
        device_id: &str,
        conn_id: u64,
        fallback_name: &str,
        platform: DevicePlatform,
        new_name: String,
    ) -> ConnStatus {
        let now = Self::now_unix();
        let mut rooms = self.rooms.write().await;
        let room = rooms
            .entry(user_id.clone())
            .or_insert_with(UserConnectRoom::new);
        let status = room.ensure_conn(device_id, conn_id, fallback_name, platform, now);
        if status == ConnStatus::Superseded {
            return status;
        }
        let capped = cap_chars(new_name, MAX_DEVICE_NAME_CHARS);
        if capped.is_empty() {
            return status;
        }
        if let Some(entry) = room.devices.get_mut(device_id) {
            entry.device.name = capped;
            entry.device.last_seen_unix = now;
            room.broadcast_all(room.device_list_event());
        }
        status
    }

    /// Atomically transfers playback from `from_device_id` to `target_device_id`.
    ///
    /// - Recovers `from_device_id` via `ensure_conn` and ignores superseded sockets.
    /// - Rejects self-transfer. When the target is gone, the sender gets the list of who is there.
    /// - Marks the sender paused (`awaiting_pause_ack = true` only when it was playing) and stores
    ///   the sanitized snapshot on the target while promoting `active_device_id` unconditionally
    ///   (including paused transfers).
    /// - Sends a targeted `TransferPlayback` command to the target's `conn_id` and broadcasts
    ///   the updated `DeviceList`, in which the target has not answered yet.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn transfer_to_conn(
        &self,
        user_id: &UserId,
        from_device_id: &str,
        conn_id: u64,
        fallback_name: &str,
        platform: DevicePlatform,
        target_device_id: &str,
        snapshot: PlaybackSnapshot,
        move_id: Option<String>,
    ) -> ConnStatus {
        let now = Self::now_unix();
        let now_ms = Self::now_ms();
        let mut rooms = self.rooms.write().await;
        let room = rooms
            .entry(user_id.clone())
            .or_insert_with(UserConnectRoom::new);
        let status = room.ensure_conn(from_device_id, conn_id, fallback_name, platform, now);
        if status == ConnStatus::Superseded {
            return status;
        }
        let sent = Sent { target_device_id, snapshot, move_id };
        Self::apply_transfer_to(room, user_id, from_device_id, sent, now, now_ms);
        status
    }

    fn apply_transfer_to(
        room: &mut UserConnectRoom,
        user: &UserId,
        from_device_id: &str,
        sent: Sent,
        now: i64,
        now_ms: i64,
    ) -> bool {
        let Sent { target_device_id, snapshot, move_id } = sent;
        if from_device_id == target_device_id {
            return false;
        }
        if !room.devices.contains_key(target_device_id) {
            // The sender still believes that the device is there.
            room.send_to(from_device_id, room.device_list_event());
            return false;
        }
        let move_id = move_id.and_then(sanitize_move_id);
        room.withdraw_move_elsewhere(target_device_id);
        room.open_move(target_device_id, move_id.clone());
        let mut sanitized_snapshot = sanitize_snapshot(snapshot, user);
        sanitized_snapshot.receipt = None;
        room.settle(&mut sanitized_snapshot);
        let other_active = room
            .active_device_id
            .clone()
            .filter(|id| id != from_device_id && id != target_device_id);
        room.leaves(
            [other_active.as_deref(), Some(from_device_id)],
            target_device_id,
            &sanitized_snapshot,
        );

        if let Some(sender_entry) = room.devices.get_mut(from_device_id) {
            sender_entry.device.last_seen_unix = now;
            let sender_was_playing = sender_entry
                .device
                .snapshot
                .as_ref()
                .is_some_and(|s| s.is_playing);
            let sender_ts = sender_entry
                .device
                .snapshot
                .as_ref()
                .map(PlaybackSnapshot::effective_updated_at_ms);
            if sender_was_playing {
                sender_entry.awaiting_pause_ack = true;
                sender_entry.pause_ack_since_ms =
                    Some(sender_ts.map_or(now_ms, |ts| now_ms.max(ts)));
            } else {
                sender_entry.awaiting_pause_ack = false;
                sender_entry.pause_ack_since_ms = None;
            }
            if let Some(ref mut sender_snap) = sender_entry.device.snapshot {
                sender_snap.is_playing = false;
            }
        }

        if let Some(ref other_id) = other_active {
            if let Some(other_entry) = room.devices.get_mut(other_id) {
                let other_was_playing = other_entry
                    .device
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.is_playing);
                let other_ts = other_entry
                    .device
                    .snapshot
                    .as_ref()
                    .map(PlaybackSnapshot::effective_updated_at_ms);
                if let Some(ref mut snap) = other_entry.device.snapshot {
                    snap.is_playing = false;
                }
                if other_was_playing {
                    other_entry.awaiting_pause_ack = true;
                    other_entry.pause_ack_since_ms =
                        Some(other_ts.map_or(now_ms, |ts| now_ms.max(ts)));
                } else {
                    other_entry.awaiting_pause_ack = false;
                    other_entry.pause_ack_since_ms = None;
                }
            }
            room.send_to(
                other_id,
                ConnectServerEvent::Command {
                    from_device_id: from_device_id.to_string(),
                    command: ConnectCommand::Pause,
                },
            );
        }

        if let Some(target_entry) = room.devices.get_mut(target_device_id) {
            target_entry.member_session = None;
            target_entry.awaiting_pause_ack = false;
            target_entry.pause_ack_since_ms = None;
            target_entry.device.snapshot = Some(PlaybackSnapshot {
                receipt: Some(MoveReceipt {
                    move_id: move_id.clone().unwrap_or_default(),
                    settled: false,
                }),
                ..sanitized_snapshot.clone()
            });
        }

        room.active_device_id = Some(target_device_id.to_string());
        room.refresh_active_flags();

        room.send_to(
            target_device_id,
            ConnectServerEvent::Command {
                from_device_id: from_device_id.to_string(),
                command: ConnectCommand::TransferPlayback {
                    from_device_id: from_device_id.to_string(),
                    snapshot: sanitized_snapshot,
                    move_id,
                },
            },
        );
        room.broadcast_all(room.device_list_event());
        true
    }

    /// Routes a `ConnectCommand` from `from_device_id` to `target_device_id` within `user`'s room.
    /// Touches `from_device_id.last_seen_unix` and returns `true` if `target_device_id` is registered.
    #[cfg(test)]
    pub(crate) async fn send_command(
        &self,
        user: &UserId,
        from_device_id: &str,
        target_device_id: &str,
        mut command: ConnectCommand,
    ) -> bool {
        Self::sanitize_command(&mut command);

        let now = Self::now_unix();
        let now_ms = Self::now_ms();
        let mut rooms = self.rooms.write().await;
        let Some(room) = rooms.get_mut(user) else {
            return false;
        };
        if let ConnectCommand::TransferPlayback { snapshot, move_id, .. } = command {
            let sent = Sent { target_device_id, snapshot, move_id };
            return Self::apply_transfer_to(room, user, from_device_id, sent, now, now_ms);
        }
        if let Some(sender_entry) = room.devices.get_mut(from_device_id) {
            sender_entry.device.last_seen_unix = now;
        }
        if !room.devices.contains_key(target_device_id) {
            return false;
        }
        room.send_to(
            target_device_id,
            ConnectServerEvent::Command {
                from_device_id: from_device_id.to_string(),
                command,
            },
        );
        true
    }

    /// Connection-aware command routing: recovers `from_device_id` from stale pruning before
    /// routing `command`, and refuses superseded sockets.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn send_command_conn(
        &self,
        user: &UserId,
        from_device_id: &str,
        conn_id: u64,
        name: &str,
        platform: DevicePlatform,
        target_device_id: &str,
        mut command: ConnectCommand,
    ) -> (ConnStatus, bool) {
        Self::sanitize_command(&mut command);
        let now = Self::now_unix();
        let now_ms = Self::now_ms();
        let mut rooms = self.rooms.write().await;
        let room = rooms.entry(user.clone()).or_insert_with(UserConnectRoom::new);
        let status = room.ensure_conn(from_device_id, conn_id, name, platform, now);
        if status == ConnStatus::Superseded {
            return (status, false);
        }
        if let ConnectCommand::TransferPlayback { snapshot, move_id, .. } = command {
            let sent = Sent { target_device_id, snapshot, move_id };
            let applied = Self::apply_transfer_to(room, user, from_device_id, sent, now, now_ms);
            return (status, applied);
        }
        if !room.devices.contains_key(target_device_id) {
            // The sender still believes that the device is there.
            room.send_to(from_device_id, room.device_list_event());
            return (status, false);
        }
        room.send_to(
            target_device_id,
            ConnectServerEvent::Command {
                from_device_id: from_device_id.to_string(),
                command,
            },
        );
        (status, true)
    }

    /// `song_id` was kept, so no device may show it as a Discovery song that waits.
    pub(crate) async fn song_kept(&self, user: &UserId, song_id: &str) {
        let mut rooms = self.rooms.write().await;
        let Some(room) = rooms.get_mut(user) else {
            return;
        };
        if !room.kept_songs.iter().any(|id| id == song_id) {
            room.kept_songs.truncate(MAX_KEPT_SONGS - 1);
            room.kept_songs.push_front(song_id.to_string());
        }
        let mark_kept = |snapshot: &mut PlaybackSnapshot| {
            if snapshot.song_id.as_deref() != Some(song_id) {
                return false;
            }
            std::mem::take(&mut snapshot.is_pending_discovery)
        };
        for asleep in room.asleep.values_mut() {
            mark_kept(&mut asleep.held);
        }
        if let Some((_, sent)) = &mut room.away {
            mark_kept(sent);
        }
        let mut settled = Vec::new();
        for (device_id, entry) in &mut room.devices {
            let Some(snapshot) = entry.device.snapshot.as_mut() else {
                continue;
            };
            if mark_kept(snapshot) {
                settled.push((device_id.clone(), snapshot.clone()));
            }
        }
        for (device_id, snapshot) in settled {
            room.broadcast_all(ConnectServerEvent::PlaybackUpdated { device_id, snapshot });
        }
    }

    fn sanitize_command(command: &mut ConnectCommand) {
        match command {
            ConnectCommand::SetVolume { volume } => {
                *volume = sanitize_volume(*volume);
            }
            ConnectCommand::LoadQueue {
                song_ids,
                start_index,
                ..
            } => {
                if song_ids.is_empty() {
                    *start_index = 0;
                } else {
                    let clamped = (*start_index).min(song_ids.len() - 1);
                    if song_ids.len() > MAX_QUEUE_SONG_IDS {
                        let half = MAX_QUEUE_SONG_IDS / 2;
                        let win_start = clamped
                            .saturating_sub(half)
                            .min(song_ids.len() - MAX_QUEUE_SONG_IDS);
                        *song_ids =
                            song_ids[win_start..win_start + MAX_QUEUE_SONG_IDS].to_vec();
                        *start_index = clamped - win_start;
                    } else {
                        *start_index = clamped;
                    }
                }
            }
            ConnectCommand::EnqueueNext { song_ids, .. }
            | ConnectCommand::EnqueueLast { song_ids }
            | ConnectCommand::ReplaceUpcoming { song_ids } => {
                song_ids.truncate(MAX_QUEUE_SONG_IDS);
            }
            _ => {}
        }
    }

    /// Lists currently registered devices for `user`.
    pub async fn devices_for(&self, user: &UserId) -> Vec<ConnectDevice> {
        let rooms = self.rooms.read().await;
        let Some(room) = rooms.get(user) else {
            return Vec::new();
        };
        let mut devices: Vec<ConnectDevice> =
            room.devices.values().map(|e| e.device.clone()).collect();
        devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));
        devices
    }

    /// Prunes devices whose `last_seen_unix` is older than `max_idle_secs` and removes empty rooms.
    pub async fn prune_stale(&self, max_idle_secs: i64) {
        let cutoff = Self::now_unix().saturating_sub(max_idle_secs);
        let mut rooms = self.rooms.write().await;
        let mut empty_users = Vec::new();
        for (user, room) in rooms.iter_mut() {
            let before = room.devices.len();
            let idle = |e: &DeviceEntry| e.device.last_seen_unix < cutoff;
            let gone: Vec<String> =
                room.devices.iter().filter(|(_, e)| idle(e)).map(|(id, _)| id.clone()).collect();
            for device_id in gone {
                room.put_to_sleep(&device_id);
            }
            room.latest_conn_id
                .retain(|id, &mut (_, updated_at)| {
                    room.devices.contains_key(id) || updated_at >= cutoff
                });
            if room.devices.len() != before {
                if room
                    .active_device_id
                    .as_deref()
                    .is_some_and(|id| !room.devices.contains_key(id))
                {
                    room.active_device_id = room
                        .devices
                        .values()
                        .max_by_key(|e| e.device.last_seen_unix)
                        .map(|e| e.device.device_id.clone());
                    room.refresh_active_flags();
                }
                if !room.devices.is_empty() || room.sender.receiver_count() > 0 {
                    room.broadcast_all(room.device_list_event());
                }
            }
            if room.devices.is_empty() && room.sender.receiver_count() == 0 {
                empty_users.push(user.clone());
            }
        }
        for user in empty_users {
            rooms.remove(&user);
        }
    }
}

#[cfg(test)]
mod move_tests;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn sample_snapshot(song_id: &str, playing: bool) -> PlaybackSnapshot {
        PlaybackSnapshot {
            song_id: Some(song_id.to_string()),
            title: Some("La Femme d'Argent".to_string()),
            artist: Some("Air".to_string()),
            album: Some("Moon Safari".to_string()),
            cover_art_id: Some("al-1".to_string()),
            is_playing: playing,
            position_ms: 42_000,
            duration_ms: 430_000,
            queue_song_ids: vec![song_id.to_string(), "song-2".to_string()],
            queue_endless: Vec::new(),
            queue_index: 0,
            queue_window_start: 0,
            volume: 0.85,
            is_pending_discovery: false,
            starred: None,
            rating: None,
            active_play: None,
            updated_at_unix: 1_732_560_000,
            updated_at_ms: 1_732_560_000_250,
            shuffle: false,
            repeat_mode: shared::client::ConnectRepeatMode::Off,
            muted: false,
            queue_tracks: Vec::new(),
            queue_tracks_offset: 0,
            endless: false,
            suffix: None,
            content_type: None,
            receipt: None,
            moved_away: false,
        }
    }

    fn preview_play(song_id: &str) -> shared::client::ActiveDiscoveryPlay {
        shared::client::ActiveDiscoveryPlay {
            play_id: "play-1".into(),
            song_id: song_id.into(),
            discovery_track_id: Some("mix-1".into()),
            started_at_ms: 1_732_559_940_250,
            expected_server: "https://music.example".into(),
            expected_user_id: "alice".into(),
            generation: Some(3),
            is_preview: Some(true),
            listened_ms: 60_000,
            submitted: false,
        }
    }

    pub(super) fn recv_for(
        rx: &mut broadcast::Receiver<ConnectEnvelope>,
        device_id: &str,
    ) -> Vec<ConnectServerEvent> {
        let mut out = Vec::new();
        while let Ok(env) = rx.try_recv() {
            if let ConnectEnvelope::Event {
                target_device_id,
                event,
                ..
            } = env
            {
                if target_device_id.is_none() || target_device_id.as_deref() == Some(device_id) {
                    out.push(*event);
                }
            }
        }
        out
    }

    #[tokio::test]
    async fn connect_hub_hands_off_playback_between_devices_and_routes_commands() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (_desk_conn, _, initial, mut desktop_rx) = hub
            .register(
                &alice,
                "desk-1".into(),
                "Linux Studio".into(),
                DevicePlatform::Desktop,
            )
            .await;
        // Connecting device must NOT receive a duplicate initial DeviceList via broadcast.
        assert!(recv_for(&mut desktop_rx, "desk-1").is_empty());

        match initial {
            ConnectServerEvent::DeviceList {
                devices,
                active_device_id,
            } => {
                assert_eq!(devices.len(), 1);
                assert_eq!(active_device_id.as_deref(), Some("desk-1"));
                assert!(devices[0].is_active);
            }
            other => panic!("unexpected initial event: {other:?}"),
        }

        let (phone_conn, _, _, mut phone_rx) = hub
            .register(
                &alice,
                "phone-1".into(),
                "Pixel 9".into(),
                DevicePlatform::Android,
            )
            .await;
        assert!(recv_for(&mut phone_rx, "phone-1").is_empty());

        // Drain desktop's notification of phone joining.
        let _ = recv_for(&mut desktop_rx, "desk-1");

        // Desktop updates playback state
        let mut snap = sample_snapshot("song-air-1", true);
        snap.active_play = Some(preview_play("song-air-1"));
        hub.update_state(&alice, "desk-1", snap.clone()).await;

        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::PlaybackUpdated { device_id, snapshot }
                if device_id == "desk-1" && snapshot.song_id.as_deref() == Some("song-air-1")
        )));
        let _ = recv_for(&mut desktop_rx, "desk-1");

        // Phone claims active playback -> Desktop receives Pause, Phone receives TransferPlayback
        assert!(hub.claim_active(&alice, "phone-1").await);

        let desktop_events = recv_for(&mut desktop_rx, "desk-1");
        assert!(desktop_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::Pause
            } if from_device_id == "phone-1"
        )));
        assert!(!desktop_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                command: ConnectCommand::TransferPlayback { .. },
                ..
            }
        )));

        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::TransferPlayback { snapshot, .. }
            } if from_device_id == "desk-1" && snapshot.position_ms == 42_000
                && snapshot.active_play == snap.active_play
        )));

        // Targeted remote command from phone -> desktop only
        assert!(
            hub.send_command(
                &alice,
                "phone-1",
                "desk-1",
                ConnectCommand::Seek { position_ms: 90_000 }
            )
            .await
        );
        let desktop_events = recv_for(&mut desktop_rx, "desk-1");
        assert!(desktop_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                command: ConnectCommand::Seek { position_ms: 90_000 },
                ..
            }
        )));
        assert!(recv_for(&mut phone_rx, "phone-1").is_empty());

        // Unregistering active device falls back to remaining device
        hub.unregister(&alice, "phone-1", phone_conn).await;
        let devices = hub.devices_for(&alice).await;
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].device_id, "desk-1");
        assert!(devices[0].is_active);
    }

    #[tokio::test]
    async fn a_kept_song_waits_on_no_device_whatever_an_old_state_says() {
        let hub = ConnectHub::new();
        let (alice, bob) = (UserId::new("alice"), UserId::new("bob"));
        let waiting = |song: &str| PlaybackSnapshot {
            is_pending_discovery: true,
            ..sample_snapshot(song, true)
        };
        let mut phones = Vec::new();
        for user in [&alice, &bob] {
            let _ = hub.register(user, "tv".into(), "TV".into(), DevicePlatform::Android).await;
            let (_, _, _, rx) =
                hub.register(user, "phone".into(), "Phone".into(), DevicePlatform::Android).await;
            hub.update_state(user, "tv", waiting("s1")).await;
            phones.push(rx);
        }
        let told = |rx: &mut broadcast::Receiver<ConnectEnvelope>| {
            recv_for(rx, "phone")
                .into_iter()
                .filter_map(|event| match event {
                    ConnectServerEvent::PlaybackUpdated { snapshot, .. } => {
                        Some((snapshot.song_id.unwrap(), snapshot.is_pending_discovery))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let song = |id: &str, waits| vec![(id.to_string(), waits)];
        assert_eq!(told(&mut phones[0]), song("s1", true));
        assert_eq!(told(&mut phones[1]), song("s1", true));

        hub.song_kept(&alice, "s1").await;
        assert_eq!(told(&mut phones[0]), song("s1", false));
        assert!(told(&mut phones[1]).is_empty(), "bob has not decided");

        // The TV has not heard of it yet.
        hub.update_state(&alice, "tv", waiting("s1")).await;
        assert_eq!(told(&mut phones[0]), song("s1", false));
        let stored = hub.devices_for(&alice).await;
        let tv = stored.iter().find(|d| d.device_id == "tv").unwrap();
        assert!(!tv.snapshot.as_ref().unwrap().is_pending_discovery);

        hub.update_state(&alice, "tv", waiting("s2")).await;
        assert_eq!(told(&mut phones[0]), song("s2", true));
        hub.update_state(&bob, "tv", waiting("s1")).await;
        assert_eq!(told(&mut phones[1]), song("s1", true));

        // The kept song moves on with the music.
        hub.update_state(&alice, "tv", waiting("s1")).await;
        let transfer = ConnectCommand::TransferPlayback {
            from_device_id: "tv".into(),
            snapshot: waiting("s1"),
            move_id: None,
        };
        assert!(hub.send_command(&alice, "tv", "phone", transfer).await);
        assert!(!recv_for(&mut phones[0], "phone").into_iter().any(|event| matches!(
            event,
            ConnectServerEvent::Command {
                command: ConnectCommand::TransferPlayback { snapshot, .. }, ..
            } if snapshot.is_pending_discovery
        )));
    }

    #[tokio::test]
    async fn a_command_for_a_device_that_left_tells_only_the_sender_who_is_there() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");
        let (phone, _, _, mut phone_rx) =
            hub.register(&alice, "phone".into(), "Phone".into(), DevicePlatform::Android).await;
        let (_, _, _, mut desk_rx) =
            hub.register(&alice, "desk".into(), "Desk".into(), DevicePlatform::Desktop).await;
        let remove = ConnectCommand::RemoveFromQueue { index: 2, song_id: Some("s1".into()) };
        for rx in [&mut phone_rx, &mut desk_rx] {
            while rx.try_recv().is_ok() {}
        }
        let send = |target: &'static str| {
            let platform = DevicePlatform::Android;
            hub.send_command_conn(&alice, "phone", phone, "Phone", platform, target, remove.clone())
        };

        assert_eq!(send("tv").await, (ConnStatus::Active, false));
        let told = recv_for(&mut phone_rx, "phone");
        assert!(
            matches!(&told[..], [ConnectServerEvent::DeviceList { devices, .. }]
                if devices.iter().all(|device| device.device_id != "tv") && devices.len() == 2),
            "{told:?}"
        );
        assert!(recv_for(&mut desk_rx, "desk").is_empty());

        assert_eq!(send("desk").await, (ConnStatus::Active, true));
        assert!(recv_for(&mut phone_rx, "phone").is_empty());
        let told = recv_for(&mut desk_rx, "desk");
        assert!(
            matches!(&told[..], [ConnectServerEvent::Command { command, .. }] if *command == remove),
            "{told:?}"
        );
    }

    #[tokio::test]
    async fn users_cannot_send_commands_across_accounts() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");
        let bob = UserId::new("bob");

        let _ = hub
            .register(&alice, "alice-desk".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let _ = hub
            .register(&bob, "bob-phone".into(), "Phone".into(), DevicePlatform::Android)
            .await;

        assert!(
            !hub.send_command(&bob, "bob-phone", "alice-desk", ConnectCommand::Pause)
                .await
        );
    }

    #[tokio::test]
    async fn stale_socket_unregister_cannot_evict_reconnected_device_with_same_id() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (old_conn, _, _, _old_rx) = hub
            .register(
                &alice,
                "desk-1".into(),
                "Linux Studio".into(),
                DevicePlatform::Desktop,
            )
            .await;
        let (new_conn, _, _, _new_rx) = hub
            .register(
                &alice,
                "desk-1".into(),
                "Linux Studio (reconnected)".into(),
                DevicePlatform::Desktop,
            )
            .await;
        assert_ne!(old_conn, new_conn);

        // Stale socket closes after the new socket already registered.
        hub.unregister(&alice, "desk-1", old_conn).await;

        let devices = hub.devices_for(&alice).await;
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].device_id, "desk-1");
        assert_eq!(devices[0].name, "Linux Studio (reconnected)");
        assert!(devices[0].is_active);

        // Closing the new socket cleanly removes the device.
        hub.unregister(&alice, "desk-1", new_conn).await;
        assert!(hub.devices_for(&alice).await.is_empty());
    }

    #[tokio::test]
    async fn claim_active_guards_against_in_flight_update_state_reclaiming_active() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (_, _, _, mut desktop_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (_, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;
        let _ = recv_for(&mut desktop_rx, "desk-1");

        hub.update_state(&alice, "desk-1", sample_snapshot("s1", true))
            .await;
        let _ = recv_for(&mut desktop_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Phone claims active playback.
        assert!(hub.claim_active(&alice, "phone-1").await);

        // Desktop's stored snapshot is immediately marked not playing.
        let devices = hub.devices_for(&alice).await;
        let desk = devices.iter().find(|d| d.device_id == "desk-1").unwrap();
        assert!(!desk.is_active);
        assert!(!desk.snapshot.as_ref().unwrap().is_playing);
        assert!(devices
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);

        // An in-flight UpdateState { is_playing: true } from desk-1 must NOT steal active back.
        hub.update_state(&alice, "desk-1", sample_snapshot("s1", true))
            .await;
        let devices = hub.devices_for(&alice).await;
        assert!(devices
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        assert!(!devices
            .iter()
            .find(|d| d.device_id == "desk-1")
            .unwrap()
            .is_active);

        // Once desk-1 acknowledges the pause (is_playing: false), a subsequent genuine play
        // promotes desk-1 and pauses phone-1.
        hub.update_state(&alice, "desk-1", sample_snapshot("s1", false))
            .await;
        let _ = recv_for(&mut phone_rx, "phone-1");

        hub.update_state(&alice, "desk-1", sample_snapshot("s1", true))
            .await;
        let devices = hub.devices_for(&alice).await;
        assert!(devices
            .iter()
            .find(|d| d.device_id == "desk-1")
            .unwrap()
            .is_active);
        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::Pause
            } if from_device_id == "desk-1"
        )));
    }

    #[tokio::test]
    async fn caps_device_fields_and_queue_and_prune_broadcasts_empty_list_to_receivers() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let long_id = "d".repeat(300);
        let long_name = "n".repeat(300);
        let (_, capped_id, _, mut rx) = hub
            .register(&alice, long_id, long_name, DevicePlatform::Desktop)
            .await;
        assert_eq!(capped_id.chars().count(), MAX_DEVICE_ID_CHARS);
        let devices = hub.devices_for(&alice).await;
        assert_eq!(devices[0].name.chars().count(), MAX_DEVICE_NAME_CHARS);

        let mut big_snap = sample_snapshot("s0", true);
        big_snap.queue_song_ids = (0..800).map(|i| format!("s{i}")).collect();
        big_snap.queue_index = 799;
        hub.update_state(&alice, &capped_id, big_snap).await;
        let _ = recv_for(&mut rx, &capped_id);

        let stored = hub.devices_for(&alice).await[0].snapshot.clone().unwrap();
        assert_eq!(stored.queue_song_ids.len(), MAX_QUEUE_SONG_IDS);
        assert_eq!(stored.queue_index, MAX_QUEUE_SONG_IDS - 1);

        // Age the device past cutoff while receiver is still alive; prune_stale must broadcast empty DeviceList.
        {
            let mut rooms = hub.rooms.write().await;
            rooms
                .get_mut(&alice)
                .unwrap()
                .devices
                .get_mut(&capped_id)
                .unwrap()
                .device
                .last_seen_unix = 0;
        }
        hub.prune_stale(60).await;
        let events = recv_for(&mut rx, &capped_id);
        assert!(events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::DeviceList {
                devices,
                active_device_id: None
            } if devices.is_empty()
        )));
    }

    #[tokio::test]
    async fn stale_pruned_live_socket_recovers_on_heartbeat_and_restores_multi_device_visibility() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (desk_conn, _, _, mut desk_rx) = hub
            .register(
                &alice,
                "desk-1".into(),
                "Linux Studio".into(),
                DevicePlatform::Desktop,
            )
            .await;
        let (_phone_conn, _, _, mut phone_rx) = hub
            .register(
                &alice,
                "phone-1".into(),
                "Pixel 9".into(),
                DevicePlatform::Android,
            )
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Simulate desk-1 tab sleeping past stale threshold while phone-1 stays fresh.
        {
            let mut rooms = hub.rooms.write().await;
            rooms
                .get_mut(&alice)
                .unwrap()
                .devices
                .get_mut("desk-1")
                .unwrap()
                .device
                .last_seen_unix = 0;
        }
        hub.prune_stale(60).await;
        let devices = hub.devices_for(&alice).await;
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].device_id, "phone-1");
        let _ = recv_for(&mut phone_rx, "phone-1");
        let _ = recv_for(&mut desk_rx, "desk-1");

        // Keepalive check sees desk-1 was pruned (not superseded).
        assert!(matches!(
            hub.keepalive_snapshot(&alice, "desk-1", desk_conn).await,
            KeepaliveCheck::Pruned(_)
        ));

        // desk-1 wakes up and sends a heartbeat: must auto-re-register and notify phone-1.
        let status = hub
            .heartbeat_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Linux Studio",
                DevicePlatform::Desktop,
            )
            .await;
        assert_eq!(status, ConnStatus::ReRegistered);

        let devices = hub.devices_for(&alice).await;
        assert_eq!(devices.len(), 2);
        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::DeviceList { devices, .. }
                if devices.len() == 2 && devices.iter().any(|d| d.device_id == "desk-1")
        )));

        // Subsequent heartbeat from desk-1 is now Active.
        assert_eq!(
            hub.heartbeat_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Linux Studio",
                DevicePlatform::Desktop,
            )
            .await,
            ConnStatus::Active
        );
    }

    #[tokio::test]
    async fn superseded_socket_cannot_hijack_newer_connection() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (old_conn, _, _, _old_rx) = hub
            .register(&alice, "desk-1".into(), "Old".into(), DevicePlatform::Desktop)
            .await;
        let (new_conn, _, _, _new_rx) = hub
            .register(&alice, "desk-1".into(), "New".into(), DevicePlatform::Desktop)
            .await;

        assert!(matches!(
            hub.keepalive_snapshot(&alice, "desk-1", old_conn).await,
            KeepaliveCheck::Superseded
        ));
        assert_eq!(
            hub.heartbeat_conn(&alice, "desk-1", old_conn, "Old", DevicePlatform::Desktop)
                .await,
            ConnStatus::Superseded
        );
        assert_eq!(
            hub.update_state_conn(
                &alice,
                "desk-1",
                old_conn,
                "Old",
                DevicePlatform::Desktop,
                sample_snapshot("s-old", true),
                None,
            )
            .await,
            ConnStatus::Superseded
        );
        assert_eq!(
            hub.claim_active_conn(&alice, "desk-1", old_conn, "Old", DevicePlatform::Desktop)
                .await,
            ConnStatus::Superseded
        );

        let devices = hub.devices_for(&alice).await;
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "New");
        assert!(devices[0].snapshot.is_none());
        assert!(matches!(
            hub.keepalive_snapshot(&alice, "desk-1", new_conn).await,
            KeepaliveCheck::Active(_)
        ));
    }

    #[tokio::test]
    async fn superseded_socket_cannot_resurrect_after_newer_socket_disconnects_and_is_isolated() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (old_conn, _, _, mut old_rx) = hub
            .register(&alice, "desk-1".into(), "Old".into(), DevicePlatform::Desktop)
            .await;
        let (new_conn, _, _, mut new_rx) = hub
            .register(&alice, "desk-1".into(), "New".into(), DevicePlatform::Desktop)
            .await;
        let (_phone_conn, _, _, _phone_rx) = hub
            .register(
                &alice,
                "phone-1".into(),
                "Phone".into(),
                DevicePlatform::Android,
            )
            .await;

        // 1. Old socket must immediately receive the internal Superseded takeover signal.
        let mut saw_superseded = false;
        while let Ok(env) = old_rx.try_recv() {
            if matches!(
                env,
                ConnectEnvelope::Superseded { ref device_id, before_conn_id }
                    if device_id == "desk-1" && before_conn_id == new_conn
            ) {
                saw_superseded = true;
            }
        }
        assert!(saw_superseded, "old socket must receive Superseded on takeover");
        let _ = recv_for(&mut new_rx, "desk-1");

        // 2. Targeted command sent to desk-1 must carry target_conn_id == Some(new_conn).
        assert!(
            hub.send_command(
                &alice,
                "phone-1",
                "desk-1",
                ConnectCommand::Seek { position_ms: 12_345 },
            )
            .await
        );
        let mut saw_targeted_for_new = false;
        while let Ok(env) = old_rx.try_recv() {
            if let ConnectEnvelope::Event {
                target_device_id: Some(ref dev),
                target_conn_id,
                ref event,
            } = env
            {
                if matches!(
                    event.as_ref(),
                    ConnectServerEvent::Command {
                        command: ConnectCommand::Seek { .. },
                        ..
                    }
                ) {
                    assert_eq!(dev, "desk-1");
                    assert_eq!(
                        target_conn_id,
                        Some(new_conn),
                        "targeted command must be pinned to new_conn so old_conn drops it"
                    );
                    saw_targeted_for_new = true;
                }
            }
        }
        assert!(saw_targeted_for_new);

        // 3. Even after new_conn disconnects, old_conn must NEVER resurrect desk-1.
        hub.unregister(&alice, "desk-1", new_conn).await;
        assert!(
            hub.devices_for(&alice)
                .await
                .iter()
                .all(|d| d.device_id != "desk-1")
        );
        assert!(matches!(
            hub.keepalive_snapshot(&alice, "desk-1", old_conn).await,
            KeepaliveCheck::Superseded
        ));
        assert_eq!(
            hub.heartbeat_conn(&alice, "desk-1", old_conn, "Old", DevicePlatform::Desktop)
                .await,
            ConnStatus::Superseded
        );
        assert_eq!(
            hub.update_state_conn(
                &alice,
                "desk-1",
                old_conn,
                "Old",
                DevicePlatform::Desktop,
                sample_snapshot("s-ghost", true),
                None,
            )
            .await,
            ConnStatus::Superseded
        );
        assert_eq!(
            hub.claim_active_conn(&alice, "desk-1", old_conn, "Old", DevicePlatform::Desktop)
                .await,
            ConnStatus::Superseded
        );
        assert!(
            hub.devices_for(&alice)
                .await
                .iter()
                .all(|d| d.device_id != "desk-1"),
            "superseded socket must not resurrect after newer socket disconnects"
        );
    }

    #[tokio::test]
    async fn rename_device_conn_updates_name_broadcasts_and_guards_empty_and_superseded() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (old_conn, _, _, _old_rx) = hub
            .register(&alice, "desk-1".into(), "Initial".into(), DevicePlatform::Desktop)
            .await;
        let (desk_conn, _, _, mut desk_rx) = hub
            .register(&alice, "desk-1".into(), "Studio".into(), DevicePlatform::Desktop)
            .await;
        let (_phone_conn, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Pixel".into(), DevicePlatform::Android)
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Happy path rename updates name and broadcasts DeviceList to all devices.
        let status = hub
            .rename_device_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Studio",
                DevicePlatform::Desktop,
                "  Living Room Hi-Fi  ".into(),
            )
            .await;
        assert_eq!(status, ConnStatus::Active);

        let devices = hub.devices_for(&alice).await;
        let desk = devices.iter().find(|d| d.device_id == "desk-1").unwrap();
        assert_eq!(desk.name, "Living Room Hi-Fi");

        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::DeviceList { devices, .. }
                if devices.iter().any(|d| d.device_id == "desk-1" && d.name == "Living Room Hi-Fi")
        )));
        let _ = recv_for(&mut desk_rx, "desk-1");

        // Empty / whitespace-only rename is a no-op and does not broadcast.
        let status = hub
            .rename_device_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Living Room Hi-Fi",
                DevicePlatform::Desktop,
                "   \t\n ".into(),
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        assert!(recv_for(&mut phone_rx, "phone-1").is_empty());
        assert_eq!(
            hub.devices_for(&alice)
                .await
                .iter()
                .find(|d| d.device_id == "desk-1")
                .unwrap()
                .name,
            "Living Room Hi-Fi"
        );

        // Superseded socket cannot rename the device.
        let status = hub
            .rename_device_conn(
                &alice,
                "desk-1",
                old_conn,
                "Initial",
                DevicePlatform::Desktop,
                "Hijacked".into(),
            )
            .await;
        assert_eq!(status, ConnStatus::Superseded);
        assert!(recv_for(&mut phone_rx, "phone-1").is_empty());
        assert_eq!(
            hub.devices_for(&alice)
                .await
                .iter()
                .find(|d| d.device_id == "desk-1")
                .unwrap()
                .name,
            "Living Room Hi-Fi"
        );
    }

    #[tokio::test]
    async fn transfer_to_conn_handles_playing_paused_guards_and_pause_ack_race() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (desk_conn, _, _, mut desk_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (phone_conn, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Desk starts playing.
        hub.update_state(&alice, "desk-1", sample_snapshot("song-a", true))
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Self-transfer and a missing target change nothing for the others.
        let status = hub
            .transfer_to_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "desk-1",
                sample_snapshot("song-a", true),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        assert!(recv_for(&mut desk_rx, "desk-1").is_empty());

        let status = hub
            .transfer_to_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "ghost-99",
                sample_snapshot("song-a", true),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        assert!(recv_for(&mut phone_rx, "phone-1").is_empty());

        // Playing transfer desk-1 -> phone-1 switches active_device_id, updates snapshots,
        // sends TransferPlayback to phone-1, broadcasts DeviceList, and sets awaiting_pause_ack.
        let status = hub
            .transfer_to_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "phone-1",
                sample_snapshot("song-a", true),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);

        let devices = hub.devices_for(&alice).await;
        let desk = devices.iter().find(|d| d.device_id == "desk-1").unwrap();
        let phone = devices.iter().find(|d| d.device_id == "phone-1").unwrap();
        assert!(!desk.is_active);
        assert!(!desk.snapshot.as_ref().unwrap().is_playing);
        assert!(phone.is_active);
        assert_eq!(
            phone.snapshot.as_ref().unwrap().song_id.as_deref(),
            Some("song-a")
        );
        assert!(phone.snapshot.as_ref().unwrap().is_playing);

        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::TransferPlayback { from_device_id: inner_from, snapshot, .. }
            } if from_device_id == "desk-1"
                && inner_from == "desk-1"
                && snapshot.song_id.as_deref() == Some("song-a")
        )));
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::DeviceList {
                active_device_id: Some(active),
                ..
            } if active == "phone-1"
        )));
        let _ = recv_for(&mut desk_rx, "desk-1");

        // In-flight UpdateState { is_playing: true } from desk-1 must NOT steal active back
        // while awaiting_pause_ack is true.
        hub.update_state(&alice, "desk-1", sample_snapshot("song-a", true))
            .await;
        let devices = hub.devices_for(&alice).await;
        assert!(devices
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        assert!(!devices
            .iter()
            .find(|d| d.device_id == "desk-1")
            .unwrap()
            .is_active);
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Paused transfer phone-1 -> desk-1 MUST STILL promote desk-1 to active_device_id!
        let status = hub
            .transfer_to_conn(
                &alice,
                "phone-1",
                phone_conn,
                "Phone",
                DevicePlatform::Android,
                "desk-1",
                sample_snapshot("song-b", false),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);

        let devices = hub.devices_for(&alice).await;
        let desk = devices.iter().find(|d| d.device_id == "desk-1").unwrap();
        let phone = devices.iter().find(|d| d.device_id == "phone-1").unwrap();
        assert!(desk.is_active, "paused transfer must still promote target");
        assert!(!phone.is_active);
        assert!(!desk.snapshot.as_ref().unwrap().is_playing);
        assert_eq!(
            desk.snapshot.as_ref().unwrap().song_id.as_deref(),
            Some("song-b")
        );

        // Legacy SendCommand(TransferPlayback) also delegates to atomic paused transfer!
        let (status, applied) = hub
            .send_command_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "phone-1",
                ConnectCommand::TransferPlayback {
                    from_device_id: "spoofed".into(),
                    snapshot: sample_snapshot("song-c", false),
                    move_id: None,
                },
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        assert!(applied);
        let devices = hub.devices_for(&alice).await;
        assert!(devices
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::TransferPlayback { from_device_id: inner_from, snapshot, .. }
            } if from_device_id == "desk-1"
                && inner_from == "desk-1"
                && snapshot.song_id.as_deref() == Some("song-c")
        )));
    }

    #[test]
    fn sanitize_snapshot_clamps_volume_truncates_queue_tracks_and_caps_fields() {
        let mut snap = sample_snapshot("s1", true);
        snap.volume = f32::NAN;
        snap.suffix = Some("s".repeat(64));
        snap.content_type = Some("m".repeat(200));
        snap.queue_tracks = (0..150)
            .map(|i| shared::client::ConnectQueueItem {
                song_id: format!("id-{i}-{}", "x".repeat(300)),
                title: "t".repeat(300),
                artist: "a".repeat(300),
                album: "b".repeat(300),
                cover_art_id: Some("c".repeat(300)),
                duration_ms: 180_000,
                suffix: Some("f".repeat(64)),
                content_type: Some("c".repeat(200)),
            })
            .collect();

        let sanitized = sanitize_snapshot(snap, &UserId::new("alice"));
        assert_eq!(sanitized.volume, 1.0);
        assert_eq!(
            sanitized.suffix.as_ref().unwrap().chars().count(),
            MAX_SUFFIX_CHARS
        );
        assert_eq!(
            sanitized.content_type.as_ref().unwrap().chars().count(),
            MAX_CONTENT_TYPE_CHARS
        );
        assert_eq!(sanitized.queue_tracks.len(), MAX_QUEUE_TRACKS);
        let first = &sanitized.queue_tracks[0];
        assert_eq!(first.song_id.chars().count(), MAX_QUEUE_ITEM_FIELD_CHARS);
        assert_eq!(first.title.chars().count(), MAX_QUEUE_ITEM_FIELD_CHARS);
        assert_eq!(first.artist.chars().count(), MAX_QUEUE_ITEM_FIELD_CHARS);
        assert_eq!(first.album.chars().count(), MAX_QUEUE_ITEM_FIELD_CHARS);
        assert_eq!(
            first.cover_art_id.as_ref().unwrap().chars().count(),
            MAX_QUEUE_ITEM_FIELD_CHARS
        );
        assert_eq!(
            first.suffix.as_ref().unwrap().chars().count(),
            MAX_SUFFIX_CHARS
        );
        assert_eq!(
            first.content_type.as_ref().unwrap().chars().count(),
            MAX_CONTENT_TYPE_CHARS
        );

        let mut high = sample_snapshot("s1", false);
        high.volume = 2.5;
        assert_eq!(sanitize_snapshot(high, &UserId::new("alice")).volume, 1.0);

        let mut favorite = sample_snapshot("s1", false);
        (favorite.starred, favorite.rating) = (Some(true), Some(200));
        let favorite = sanitize_snapshot(favorite, &UserId::new("alice"));
        assert_eq!((favorite.starred, favorite.rating), (Some(true), Some(5)));

        let mut low = sample_snapshot("s1", false);
        low.volume = -0.3;
        assert_eq!(sanitize_snapshot(low, &UserId::new("alice")).volume, 0.0);
    }

    #[test]
    fn sanitize_command_clamps_volume_and_truncates_enqueue_commands() {
        let mut nan_vol = ConnectCommand::SetVolume { volume: f32::NAN };
        ConnectHub::sanitize_command(&mut nan_vol);
        assert_eq!(nan_vol, ConnectCommand::SetVolume { volume: 1.0 });

        let mut neg_vol = ConnectCommand::SetVolume { volume: -1.0 };
        ConnectHub::sanitize_command(&mut neg_vol);
        assert_eq!(neg_vol, ConnectCommand::SetVolume { volume: 0.0 });

        let mut over_vol = ConnectCommand::SetVolume { volume: 1.75 };
        ConnectHub::sanitize_command(&mut over_vol);
        assert_eq!(over_vol, ConnectCommand::SetVolume { volume: 1.0 });

        let mut next = ConnectCommand::EnqueueNext {
            song_ids: (0..700).map(|i| format!("s-{i}")).collect(),
            taken_out: Some(1),
        };
        ConnectHub::sanitize_command(&mut next);
        match next {
            ConnectCommand::EnqueueNext { song_ids, taken_out } => {
                assert_eq!((song_ids.len(), taken_out), (MAX_QUEUE_SONG_IDS, Some(1)));
            }
            other => panic!("unexpected: {other:?}"),
        }

        let mut last = ConnectCommand::EnqueueLast {
            song_ids: (0..700).map(|i| format!("s-{i}")).collect(),
        };
        ConnectHub::sanitize_command(&mut last);
        match last {
            ConnectCommand::EnqueueLast { song_ids } => {
                assert_eq!(song_ids.len(), MAX_QUEUE_SONG_IDS);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let mut replace = ConnectCommand::ReplaceUpcoming {
            song_ids: (0..700).map(|i| format!("s-{i}")).collect(),
        };
        ConnectHub::sanitize_command(&mut replace);
        match replace {
            ConnectCommand::ReplaceUpcoming { song_ids } => {
                assert_eq!(song_ids.len(), MAX_QUEUE_SONG_IDS);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn playback_snapshot_interpolated_position_ms_cases() {
        let mut snap = sample_snapshot("s1", true);
        snap.position_ms = 20_000;
        snap.duration_ms = 100_000;
        snap.updated_at_unix = 1_700_000_000;
        snap.updated_at_ms = 1_700_000_000_500;

        // Playing advances smoothly
        assert_eq!(snap.interpolated_position_ms(1_700_000_010_500), 30_000);
        // Playing clamps at duration_ms
        assert_eq!(snap.interpolated_position_ms(1_700_000_200_500), 100_000);

        // Paused does not advance
        snap.is_playing = false;
        assert_eq!(snap.interpolated_position_ms(1_700_000_050_500), 20_000);

        // Falls back to updated_at_unix * 1000 when updated_at_ms == 0
        snap.is_playing = true;
        snap.updated_at_ms = 0;
        assert_eq!(snap.effective_updated_at_ms(), 1_700_000_000_000);
        assert_eq!(snap.interpolated_position_ms(1_700_000_005_000), 25_000);
    }

    #[tokio::test]
    async fn paused_sender_transfer_to_can_later_play_and_promote_back() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (desk_conn, _, _, mut desk_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (_phone_conn, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Desk is active and PAUSED.
        hub.update_state(&alice, "desk-1", sample_snapshot("song-a", false))
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Paused desk transfers playback to phone.
        let status = hub
            .transfer_to_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "phone-1",
                sample_snapshot("song-a", false),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        assert!(hub
            .devices_for(&alice)
            .await
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        let _ = recv_for(&mut phone_rx, "phone-1");
        let _ = recv_for(&mut desk_rx, "desk-1");

        // Later, user presses Play on desk-1 (never emitted an extra pause ack because it was already paused).
        // Desk MUST promote back to active and send Pause to phone-1.
        hub.update_state(&alice, "desk-1", sample_snapshot("song-a", true))
            .await;

        let devices = hub.devices_for(&alice).await;
        assert!(
            devices
                .iter()
                .find(|d| d.device_id == "desk-1")
                .unwrap()
                .is_active,
            "paused sender must be able to auto-promote when it later presses Play"
        );
        assert!(!devices
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::Pause
            } if from_device_id == "desk-1"
        )));
    }

    #[tokio::test]
    async fn paused_device_after_claim_active_can_later_play_and_promote_back() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (_, _, _, mut desk_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (_, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Desk is active and PAUSED.
        hub.update_state(&alice, "desk-1", sample_snapshot("song-a", false))
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Phone claims active playback from paused desk.
        assert!(hub.claim_active(&alice, "phone-1").await);
        assert!(hub
            .devices_for(&alice)
            .await
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Desk later presses Play without emitting a redundant is_playing:false first.
        hub.update_state(&alice, "desk-1", sample_snapshot("song-a", true))
            .await;

        let devices = hub.devices_for(&alice).await;
        assert!(
            devices
                .iter()
                .find(|d| d.device_id == "desk-1")
                .unwrap()
                .is_active,
            "paused device whose active state was claimed must promote when it later presses Play"
        );
        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::Pause
            } if from_device_id == "desk-1"
        )));
    }

    #[tokio::test]
    async fn playing_sender_transfer_to_blocks_stale_play_and_allows_fresh_play_after_window() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (desk_conn, _, _, mut desk_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (_phone_conn, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        let now_ms = ConnectHub::now_ms();
        let mut playing_snap = sample_snapshot("song-a", true);
        playing_snap.updated_at_ms = now_ms;
        playing_snap.updated_at_unix = now_ms / 1000;

        hub.update_state(&alice, "desk-1", playing_snap.clone())
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Playing desk transfers to phone.
        let status = hub
            .transfer_to_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "phone-1",
                playing_snap.clone(),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Stale in-flight play within the 1500ms handshake window must be ignored.
        let mut stale_snap = playing_snap.clone();
        stale_snap.updated_at_ms = now_ms + 500;
        hub.update_state(&alice, "desk-1", stale_snap).await;
        assert!(hub
            .devices_for(&alice)
            .await
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        assert!(!hub
            .devices_for(&alice)
            .await
            .iter()
            .find(|d| d.device_id == "desk-1")
            .unwrap()
            .is_active);
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Fresh play past the 1500ms window promotes cleanly even if pause ack was suppressed.
        let mut fresh_snap = playing_snap;
        fresh_snap.updated_at_ms = ConnectHub::now_ms() + PAUSE_ACK_WINDOW_MS + 500;
        fresh_snap.updated_at_unix = fresh_snap.updated_at_ms / 1000;
        hub.update_state(&alice, "desk-1", fresh_snap).await;

        let devices = hub.devices_for(&alice).await;
        assert!(devices
            .iter()
            .find(|d| d.device_id == "desk-1")
            .unwrap()
            .is_active);
        assert!(!devices
            .iter()
            .find(|d| d.device_id == "phone-1")
            .unwrap()
            .is_active);
        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::Pause
            } if from_device_id == "desk-1"
        )));
    }

    #[tokio::test]
    async fn third_paused_active_device_is_not_blocked_after_transfer_to() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (_, _, _, _web_rx) = hub
            .register(&alice, "web-1".into(), "Web".into(), DevicePlatform::Web)
            .await;
        let (desk_conn, _, _, _desk_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (_, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;

        // web-1 is active and paused.
        hub.update_state(&alice, "web-1", sample_snapshot("song-w", false))
            .await;
        let _ = recv_for(&mut phone_rx, "phone-1");

        // desk-1 transfers to phone-1 while web-1 was the third active (paused) device.
        let status = hub
            .transfer_to_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "phone-1",
                sample_snapshot("song-d", true),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        let _ = recv_for(&mut phone_rx, "phone-1");

        // web-1 later presses Play -> must promote cleanly without waiting for a pause ack.
        hub.update_state(&alice, "web-1", sample_snapshot("song-w", true))
            .await;
        assert!(hub
            .devices_for(&alice)
            .await
            .iter()
            .find(|d| d.device_id == "web-1")
            .unwrap()
            .is_active);
    }

    #[test]
    fn sanitize_snapshot_windows_large_queue_preserving_true_index_and_offsets() {
        let alice = UserId::new("alice");
        let mut snap = sample_snapshot("s550", true);
        snap.active_play = Some(preview_play("s550"));
        snap.queue_song_ids = (0..600).map(|i| format!("s{i}")).collect();
        snap.queue_endless = (0..600).map(|i| i == 550).collect();
        snap.queue_index = 550;
        snap.queue_window_start = 0;
        snap.queue_tracks = (500..600)
            .map(|i| shared::client::ConnectQueueItem {
                song_id: format!("s{i}"),
                title: format!("Track {i}"),
                artist: "Artist".into(),
                album: "Album".into(),
                cover_art_id: None,
                duration_ms: 180_000,
                suffix: None,
                content_type: None,
            })
            .collect();
        snap.queue_tracks_offset = 500;

        let sanitized = sanitize_snapshot(snap, &alice);
        assert_eq!(sanitized.active_play, Some(preview_play("s550")));
        assert!(sanitize_snapshot(sanitized.clone(), &UserId::new("bob"))
            .active_play
            .is_none());
        let mut stale = sanitized.clone();
        stale.queue_index += 1;
        assert!(sanitize_snapshot(stale, &alice).active_play.is_none());
        assert_eq!(sanitized.queue_song_ids.len(), MAX_QUEUE_SONG_IDS);
        assert_eq!(sanitized.queue_window_start, 100);
        assert_eq!(sanitized.queue_index, 450);
        assert_eq!(sanitized.queue_song_ids[sanitized.queue_index], "s550");
        assert_eq!(sanitized.queue_endless.len(), MAX_QUEUE_SONG_IDS);
        assert!(sanitized.queue_endless[sanitized.queue_index]);
        let mut malformed = sanitized.clone();
        malformed.queue_endless.pop();
        assert!(sanitize_snapshot(malformed, &alice).queue_endless.is_empty());
        assert_eq!(sanitized.true_queue_index(), 550);
        assert_eq!(sanitized.queue_tracks.len(), 100);
        assert_eq!(sanitized.queue_tracks_offset, 500);
        assert_eq!(sanitized.active_queue_track_row(), Some(50));
        assert_eq!(sanitized.queue_tracks[50].song_id, "s550");
        assert_eq!(sanitized.remote_index_for_track_row(51), 551);

        // Re-sanitizing an already-windowed snapshot must be idempotent.
        let re_sanitized = sanitize_snapshot(sanitized.clone(), &alice);
        assert_eq!(re_sanitized, sanitized);

        // Unwindowed >100 queue_tracks are also windowed around the active track.
        let mut big_tracks = sample_snapshot("s550", true);
        big_tracks.queue_song_ids = (0..600).map(|i| format!("s{i}")).collect();
        big_tracks.queue_index = 550;
        big_tracks.queue_tracks = (0..600)
            .map(|i| shared::client::ConnectQueueItem {
                song_id: format!("s{i}"),
                title: format!("Track {i}"),
                artist: "Artist".into(),
                album: "Album".into(),
                cover_art_id: None,
                duration_ms: 180_000,
                suffix: None,
                content_type: None,
            })
            .collect();
        big_tracks.queue_tracks_offset = 0;

        let win = sanitize_snapshot(big_tracks, &alice);
        assert_eq!(win.true_queue_index(), 550);
        assert_eq!(win.queue_tracks.len(), MAX_QUEUE_TRACKS);
        assert_eq!(win.queue_tracks_offset, 500);
        let row = win.active_queue_track_row().unwrap();
        assert_eq!(row, 50);
        assert_eq!(win.queue_tracks[row].song_id, "s550");
        assert_eq!(win.remote_index_for_track_row(row + 1), 551);
    }

    #[tokio::test]
    async fn stale_playing_update_while_awaiting_pause_ack_is_suppressed_until_pause_ack() {
        let hub = ConnectHub::new();
        let alice = UserId::new("alice");

        let (desk_conn, _, _, mut desk_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (_, _, _, mut phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;

        let now_ms = ConnectHub::now_ms();
        let mut playing_snap = sample_snapshot("song-a", true);
        playing_snap.updated_at_ms = now_ms;
        playing_snap.updated_at_unix = now_ms / 1000;

        hub.update_state(&alice, "desk-1", playing_snap.clone())
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Transfer desk-1 -> phone-1 arms awaiting_pause_ack on desk-1 and marks desk-1 paused.
        let status = hub
            .transfer_to_conn(
                &alice,
                "desk-1",
                desk_conn,
                "Desk",
                DevicePlatform::Desktop,
                "phone-1",
                playing_snap.clone(),
                None,
            )
            .await;
        assert_eq!(status, ConnStatus::Active);
        let _ = recv_for(&mut desk_rx, "desk-1");
        let _ = recv_for(&mut phone_rx, "phone-1");

        // Stale in-flight UpdateState { is_playing: true } while awaiting_pause_ack == true
        // must NOT overwrite stored snapshot with is_playing = true or broadcast PlaybackUpdated.
        let mut stale_snap = playing_snap.clone();
        stale_snap.updated_at_ms = now_ms + 250;
        hub.update_state(&alice, "desk-1", stale_snap).await;

        let devices = hub.devices_for(&alice).await;
        let desk = devices.iter().find(|d| d.device_id == "desk-1").unwrap();
        let phone = devices.iter().find(|d| d.device_id == "phone-1").unwrap();
        assert!(!desk.is_active);
        assert!(
            !desk.snapshot.as_ref().unwrap().is_playing,
            "stored snapshot for desk-1 must stay paused while awaiting_pause_ack"
        );
        assert!(phone.is_active);
        assert!(phone.snapshot.as_ref().unwrap().is_playing);
        assert!(
            recv_for(&mut phone_rx, "phone-1").is_empty(),
            "stale is_playing=true frame must not broadcast PlaybackUpdated to siblings"
        );
        assert!(
            recv_for(&mut desk_rx, "desk-1").is_empty(),
            "stale is_playing=true frame must not broadcast PlaybackUpdated to sender"
        );

        // Subsequent pause ack (is_playing: false) clears awaiting_pause_ack and broadcasts normally.
        let mut paused_ack = sample_snapshot("song-a", false);
        paused_ack.position_ms = 12_500;
        paused_ack.updated_at_ms = now_ms + 400;
        paused_ack.updated_at_unix = (now_ms + 400) / 1000;
        hub.update_state(&alice, "desk-1", paused_ack).await;

        let phone_events = recv_for(&mut phone_rx, "phone-1");
        assert!(phone_events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::PlaybackUpdated {
                device_id,
                snapshot,
            } if device_id == "desk-1" && !snapshot.is_playing && snapshot.position_ms == 12_500
        )));

        // Once pause ack cleared awaiting_pause_ack, a subsequent play promotes desk-1 cleanly.
        let mut resumed = sample_snapshot("song-a", true);
        resumed.updated_at_ms = now_ms + 600;
        resumed.updated_at_unix = (now_ms + 600) / 1000;
        hub.update_state(&alice, "desk-1", resumed).await;

        let devices = hub.devices_for(&alice).await;
        let desk = devices.iter().find(|d| d.device_id == "desk-1").unwrap();
        assert!(desk.is_active);
        assert!(desk.snapshot.as_ref().unwrap().is_playing);
    }

    #[tokio::test]
    async fn sanitize_snapshot_preserves_endless_and_forwards_set_endless_command() {
        let mut snap = sample_snapshot("song-1", true);
        snap.endless = true;
        let sanitized = sanitize_snapshot(snap, &UserId::new("alice"));
        assert!(sanitized.endless);

        let hub = ConnectHub::new();
        let alice = UserId::new("alice");
        let (_, _, _, mut desk_rx) = hub
            .register(&alice, "desk-1".into(), "Desk".into(), DevicePlatform::Desktop)
            .await;
        let (_, _, _, _phone_rx) = hub
            .register(&alice, "phone-1".into(), "Phone".into(), DevicePlatform::Android)
            .await;
        let _ = recv_for(&mut desk_rx, "desk-1");

        assert!(
            hub.send_command(
                &alice,
                "phone-1",
                "desk-1",
                ConnectCommand::SetEndless { enabled: true },
            )
            .await
        );
        let events = recv_for(&mut desk_rx, "desk-1");
        assert!(events.iter().any(|e| matches!(
            e,
            ConnectServerEvent::Command {
                from_device_id,
                command: ConnectCommand::SetEndless { enabled: true },
            } if from_device_id == "phone-1"
        )));
    }
}
