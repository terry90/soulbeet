//! The rules of a move of the music for Android. They are written in `shared::device_move`, the
//! same as for the website and the desktop app.

use std::sync::{Mutex, PoisonError};

use shared::client::{
    ConnectDevice, ConnectQueueItem, DevicePlatform as Platform, PlaybackSnapshot,
};
use shared::device_move::{
    self, DeviceMove, DeviceTap, KnownDevice, Moment, MoveAnswer, MoveArrivals, MoveEnd, MovePhase,
    MusicThere,
};

use crate::ffi::{FfiConnectDevice, FfiMoveReceipt, FfiPlaybackSnapshot};
use crate::models::DevicePlatform;

/// Only what the rules read.
fn as_said(v: FfiPlaybackSnapshot) -> PlaybackSnapshot {
    let queue_tracks = v.queue_tracks.into_iter().map(|item| ConnectQueueItem {
        song_id: item.song_id,
        title: item.title,
        artist: item.artist,
        album: item.album,
        cover_art_id: item.cover_art_id,
        duration_ms: item.duration_ms,
        suffix: None,
        content_type: None,
    });
    PlaybackSnapshot {
        song_id: v.song_id,
        title: v.title,
        is_playing: v.is_playing,
        position_ms: v.position_ms,
        duration_ms: v.duration_ms,
        queue_song_ids: v.queue_song_ids,
        queue_index: v.queue_index as usize,
        queue_window_start: v.queue_window_start as usize,
        queue_tracks: queue_tracks.collect(),
        updated_at_unix: v.updated_at_unix,
        updated_at_ms: v.updated_at_ms,
        receipt: v.receipt.map(Into::into),
        moved_away: v.moved_away,
        ..Default::default()
    }
}

fn as_device(v: FfiConnectDevice) -> ConnectDevice {
    ConnectDevice {
        device_id: v.device_id,
        name: v.name,
        platform: Platform::parse(DevicePlatform::from(v.platform).as_str()),
        is_active: v.is_active,
        last_seen_unix: v.last_seen_unix,
        snapshot: v.snapshot.map(as_said),
    }
}

fn as_devices(devices: Vec<FfiConnectDevice>) -> Vec<ConnectDevice> {
    devices.into_iter().map(as_device).collect()
}

/// The other end of a move. The name is kept for the words, the device can leave the list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMoveEnd {
    pub device_id: String,
    pub name: String,
}

impl From<FfiMoveEnd> for MoveEnd {
    fn from(v: FfiMoveEnd) -> Self {
        Self { device_id: v.device_id, name: v.name }
    }
}

impl From<MoveEnd> for FfiMoveEnd {
    fn from(v: MoveEnd) -> Self {
        Self { device_id: v.device_id, name: v.name }
    }
}

/// A move of the music as the device that asked for it sees it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDeviceMove {
    pub id: String,
    /// Where the music was, null for this device.
    pub from: Option<FfiMoveEnd>,
    /// Where it goes, null for this device.
    pub to: Option<FfiMoveEnd>,
    pub song_id: Option<String>,
    pub title: Option<String>,
    /// It played when it left. A paused song stays paused.
    pub playing: bool,
    pub position_ms: u64,
    pub asked_at_ms: u64,
    /// False once nobody answered. Nothing starts by itself then, and a late answer still counts.
    #[uniffi(default = true)]
    pub is_moving: bool,
    /// The attempts before this one, for the same song to the same device.
    #[uniffi(default = [])]
    pub earlier: Vec<String>,
    /// The server has passed it on.
    #[uniffi(default = false)]
    pub passed_on: bool,
    /// The move of another client to the same device, after this one.
    #[uniffi(default = None)]
    pub later: Option<String>,
}

impl From<FfiDeviceMove> for DeviceMove {
    fn from(v: FfiDeviceMove) -> Self {
        Self {
            id: v.id,
            from: v.from.map(Into::into),
            to: v.to.map(Into::into),
            song_id: v.song_id,
            title: v.title,
            playing: v.playing,
            position_ms: v.position_ms,
            phase: if v.is_moving { MovePhase::Moving } else { MovePhase::Unanswered },
            asked_at_ms: v.asked_at_ms,
            earlier: v.earlier,
            passed_on: v.passed_on,
            later: v.later,
        }
    }
}

impl From<DeviceMove> for FfiDeviceMove {
    fn from(v: DeviceMove) -> Self {
        Self {
            is_moving: v.is_moving(),
            id: v.id,
            from: v.from.map(Into::into),
            to: v.to.map(Into::into),
            song_id: v.song_id,
            title: v.title,
            playing: v.playing,
            position_ms: v.position_ms,
            asked_at_ms: v.asked_at_ms,
            earlier: v.earlier,
            passed_on: v.passed_on,
            later: v.later,
        }
    }
}

/// `now_ms` is a clock that only runs forward, always the same one for one move.
#[uniffi::export]
pub fn new_move(
    id: String,
    from: Option<FfiMoveEnd>,
    to: Option<FfiMoveEnd>,
    sent: FfiPlaybackSnapshot,
    now_ms: u64,
) -> FfiDeviceMove {
    let ends = (from.map(Into::into), to.map(Into::into));
    DeviceMove::new(id, ends.0, ends.1, &as_said(sent), now_ms).into()
}

/// The listener asks once more. An answer to an attempt before counts as well.
#[uniffi::export]
pub fn move_again(music: FfiDeviceMove, id: String, now_ms: u64) -> FfiDeviceMove {
    DeviceMove::from(music).again(id, now_ms).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMoveAnswer {
    /// The other device said itself that it has the music.
    Confirmed,
    Open,
    /// The other device is not there.
    Gone,
    /// The other device took other music that somebody else sent later. Nothing is left to decide.
    Overtaken,
}

impl From<MoveAnswer> for FfiMoveAnswer {
    fn from(v: MoveAnswer) -> Self {
        match v {
            MoveAnswer::Confirmed => Self::Confirmed,
            MoveAnswer::Open => Self::Open,
            MoveAnswer::Gone => Self::Gone,
            MoveAnswer::Overtaken => Self::Overtaken,
        }
    }
}

/// An open move after a device or the server said something.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMoveNews {
    pub music: FfiDeviceMove,
    pub answer: FfiMoveAnswer,
}

impl FfiMoveNews {
    fn after(music: FfiDeviceMove, tell: impl FnOnce(&mut DeviceMove) -> MoveAnswer) -> Self {
        let mut music = DeviceMove::from(music);
        let answer = tell(&mut music).into();
        Self { music: music.into(), answer }
    }
}

/// `said` came from the device itself just now, not from a list.
#[uniffi::export]
pub fn move_heard(music: FfiDeviceMove, device_id: String, said: FfiPlaybackSnapshot) -> FfiMoveNews {
    FfiMoveNews::after(music, |music| music.heard(&device_id, &as_said(said)))
}

/// The server tells who is there. It only repeats what it believes.
#[uniffi::export]
pub fn move_listed(music: FfiDeviceMove, devices: Vec<FfiConnectDevice>) -> FfiMoveNews {
    FfiMoveNews::after(music, |music| music.listed(&as_devices(devices)))
}

/// How long the listener still waits for the answer.
#[uniffi::export]
pub fn move_answer_due_in(music: FfiDeviceMove, now_ms: u64) -> u64 {
    DeviceMove::from(music).answer_due_in(now_ms)
}

/// How long a confirmed move is still shown as moving.
#[uniffi::export]
pub fn move_shown_for(music: FfiDeviceMove, now_ms: u64) -> u64 {
    DeviceMove::from(music).shown_for(now_ms)
}

#[uniffi::export]
pub fn new_move_id(device_id: String, now_ms: i64) -> String {
    device_move::new_move_id(&device_id, now_ms)
}

/// The song a device plays or holds.
#[uniffi::export]
pub fn song_there(snapshot: FfiPlaybackSnapshot) -> Option<String> {
    device_move::song_of(&as_said(snapshot)).map(str::to_string)
}

/// Where the music that was sent to this device starts.
#[uniffi::export]
pub fn arriving_music_starts_at_ms(
    snapshot: FfiPlaybackSnapshot,
    move_id: Option<String>,
    now_ms: i64,
) -> u64 {
    as_said(snapshot).starts_at_ms(move_id.as_deref(), now_ms)
}

/// What a device has of its own.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMusicThere {
    Nothing,
    /// The song that would move is there already, in a queue that the listener does not lose.
    Same { playing: bool },
    Own { title: Option<String>, playing: bool },
}

#[uniffi::export]
pub fn music_there(held: Option<FfiPlaybackSnapshot>, moving_song: Option<String>) -> FfiMusicThere {
    let there = held.map(|held| MusicThere::in_state(&as_said(held), moving_song.as_deref()));
    match there.unwrap_or(MusicThere::Nothing) {
        MusicThere::Nothing => FfiMusicThere::Nothing,
        MusicThere::Same { playing } => FfiMusicThere::Same { playing },
        MusicThere::Own { title, playing } => FfiMusicThere::Own { title, playing },
    }
}

/// The server knows that the music this device holds was moved away. `listed` is what it says
/// about this device.
#[uniffi::export]
pub fn is_moved_away(own: FfiPlaybackSnapshot, listed: Option<FfiPlaybackSnapshot>) -> bool {
    listed.is_some_and(|listed| {
        listed.moved_away && device_move::is_same_rest(&as_said(own), &as_said(listed))
    })
}

/// What a tap on a device does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiDeviceTap {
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
#[uniffi::export]
pub fn on_device_tap(
    device_id: String,
    devices: Vec<FfiConnectDevice>,
    moving_song: Option<String>,
) -> FfiDeviceTap {
    match device_move::on_device_tap(&device_id, &as_devices(devices), moving_song.as_deref()) {
        DeviceTap::Move => FfiDeviceTap::Move,
        DeviceTap::Ask => FfiDeviceTap::Ask,
        DeviceTap::Control => FfiDeviceTap::Control,
        DeviceTap::Nothing => FfiDeviceTap::Nothing,
    }
}

/// Another device that this phone met. It stays known when it leaves.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiKnownDevice {
    pub id: String,
    pub name: String,
    /// Behind the name if another device had it first.
    pub number: Option<u32>,
}

/// Takes over who is new and who has another name by now.
#[uniffi::export]
pub fn meet_devices(
    known: Vec<FfiKnownDevice>,
    online: Vec<FfiConnectDevice>,
    here: String,
) -> Vec<FfiKnownDevice> {
    let mut met = known
        .into_iter()
        .map(|met| KnownDevice {
            id: met.id,
            name: met.name,
            number: met.number.and_then(|number| usize::try_from(number).ok()),
        })
        .collect();
    device_move::meet(&mut met, &as_devices(online), &here);
    met.into_iter()
        .map(|met| FfiKnownDevice {
            id: met.id,
            name: met.name,
            number: met.number.and_then(|number| u32::try_from(number).ok()),
        })
        .collect()
}

/// The clock of the phone counts sleep and nobody can set it, so it needs no second one.
fn at(now_ms: u64) -> Moment {
    Moment { running_ms: now_ms, wall_ms: 0 }
}

/// The moves that arrive at this device, and what it answers.
#[derive(Default, uniffi::Object)]
pub struct FfiMoveArrivals {
    arrivals: Mutex<MoveArrivals>,
}

#[uniffi::export]
impl FfiMoveArrivals {
    #[uniffi::constructor]
    pub fn new() -> Self {
        Self::default()
    }

    /// Music arrives. False when it is the same move once more, which must not start the song
    /// again. `now_ms` is a clock that only runs forward, also while the device sleeps.
    pub fn take(&self, move_id: Option<String>, sent: FfiPlaybackSnapshot, now_ms: u64) -> bool {
        self.now().take(move_id.as_deref(), &as_said(sent), at(now_ms))
    }

    /// The music that arrived last was asked for on this device.
    pub fn asked_here(&self) {
        self.now().asked_here();
    }

    /// The connection to the other devices is lost. True when the song that was sent has not
    /// started yet and has to be paused now.
    pub fn lost(&self, song_id: Option<String>, playing: bool, starts: bool) -> bool {
        self.now().lost(song_id.as_deref(), playing, starts)
    }

    /// The first list after a break. True when the song is still wanted here and has to start now.
    pub fn back(
        &self,
        song_id: Option<String>,
        here: String,
        devices: Vec<FfiConnectDevice>,
        now_ms: u64,
    ) -> bool {
        self.now().back(song_id.as_deref(), &here, &as_devices(devices), at(now_ms))
    }

    /// Music that is found only now must not start by itself.
    pub fn holds(&self) -> bool {
        self.now().holds()
    }

    /// Goes into every state of this device. `playing` means that the song can be heard, `held`
    /// that it is loaded and paused.
    pub fn answer(&self, song_id: Option<String>, playing: bool, held: bool) -> Option<FfiMoveReceipt> {
        let mut arrivals = self.now();
        arrivals.now(song_id.as_deref(), playing, held);
        arrivals.receipt(playing).map(Into::into)
    }

    pub fn forget(&self) {
        *self.now() = MoveArrivals::default();
    }
}

impl FfiMoveArrivals {
    fn now(&self) -> std::sync::MutexGuard<'_, MoveArrivals> {
        self.arrivals.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
