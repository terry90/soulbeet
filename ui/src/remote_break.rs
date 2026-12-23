//! What this app does while it controls another device and that device is gone for a moment.

use dioxus::prelude::*;
use shared::client::{ConnectDevice, PlaybackSnapshot};

use crate::{
    song_ids, PendingDropQueue, PlaybackStatus, PlayerCommand, PlayerContext, PlayerState, PlayerTrack,
};

/// Clients try again after 30 seconds at the latest, so a device that comes back is here in time.
pub const DEVICE_RETURNS_WITHIN_MS: u64 = 60_000;

/// An app with nothing in its player may not say so. After this time it counts as heard.
pub const SILENT_DEVICE_COUNTS_AFTER_MS: u64 = 10_000;

/// A device that is back loads its song before it plays it. What it starts later is new.
pub const PLAYS_ON_WITHIN_MS: u64 = 15_000;

/// Waits for the controlled device. Time without a connection of our own does not count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceBreak {
    missing_since: Option<u64>,
    silent_since: Option<u64>,
}

impl DeviceBreak {
    /// This app itself has lost its connection.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The device, as soon as it can be controlled again.
    pub fn heard<'a>(
        &mut self,
        devices: &'a [ConnectDevice],
        device_id: &str,
        away: bool,
        now_ms: u64,
    ) -> Option<&'a ConnectDevice> {
        let Some(device) = devices.iter().find(|d| d.device_id == device_id) else {
            self.silent_since = None;
            return None;
        };
        if away && device.snapshot.is_none() {
            let since = *self.silent_since.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) < SILENT_DEVICE_COUNTS_AFTER_MS {
                return None;
            }
        }
        self.reset();
        Some(device)
    }

    /// True when waiting is over: we are connected and the device has not come back in time.
    pub fn is_over(&mut self, devices: &[ConnectDevice], device_id: &str, now_ms: u64) -> bool {
        if devices.is_empty() || devices.iter().any(|d| d.device_id == device_id) {
            self.missing_since = None;
            return false;
        }
        let since = *self.missing_since.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= DEVICE_RETURNS_WITHIN_MS
    }
}

/// Whom a press reaches while this app controls another device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Device,
    /// The others are here, only that device is gone.
    DeviceGone,
    /// This app itself has no connection.
    Nobody,
}

impl Reach {
    /// `away` lasts until [`DeviceBreak::heard`] finds the device again.
    pub fn of(devices: &[ConnectDevice], device_id: &str, away: bool) -> Self {
        if devices.is_empty() {
            // With a connection this app itself is in the list.
            Self::Nobody
        } else if devices.iter().any(|d| d.device_id == device_id && (!away || d.snapshot.is_some())) {
            Self::Device
        } else {
            Self::DeviceGone
        }
    }
}

/// What becomes of a press while another device is controlled.
#[derive(Debug, Clone, PartialEq)]
pub enum RemotePress {
    Send(PlayerCommand),
    /// Control ends and the music plays in this app.
    PlayHere(PlayerCommand),
    NotReached,
}

impl PlayerCommand {
    /// `shown` is what the player shows of the other device.
    pub fn pressed(self, reach: Reach, shown: &PlayerState) -> RemotePress {
        // Of a song that is not in the queue there, nothing has to be taken out.
        let nothing_there =
            matches!(&self, Self::RemoveTrackFromQueue(id) if shown.copies_of(id).is_empty());
        if reach == Reach::Device || nothing_there || !self.goes_to_device() {
            return RemotePress::Send(self);
        }
        let here = match self {
            _ if reach == Reach::DeviceGone => None,
            Self::PlayTrack(_)
            | Self::PlayQueue { .. }
            | Self::PlayCollection { .. }
            | Self::LoadQueue { .. } => Some(self),
            // A song in the queue of the device, or the radio of its song.
            Self::SelectQueueIndex(start_index) => {
                Some(Self::PlayQueue { tracks: shown.queue.clone(), start_index })
            }
            Self::ReplaceUpcoming { tracks } => {
                let tracks = shown.current_track.iter().cloned().chain(tracks).collect();
                Some(Self::PlayQueue { tracks, start_index: 0 })
            }
            _ => None,
        };
        here.map_or(RemotePress::NotReached, RemotePress::PlayHere)
    }

    /// While another device is controlled this has to reach it. The rest stays in this app.
    pub fn goes_to_device(&self) -> bool {
        matches!(
            self,
            Self::PlayTrack(_)
                | Self::PlayQueue { .. }
                | Self::PlayCollection { .. }
                | Self::LoadQueue { .. }
                | Self::ReplaceUpcoming { .. }
                | Self::SelectQueueIndex(_)
                | Self::TogglePlayPause
                | Self::Next
                | Self::Previous
                | Self::Seek(_)
                | Self::SetVolume(_)
                | Self::ToggleMute
                | Self::ToggleShuffle
                | Self::CycleRepeat
                | Self::SetEndless(_)
                | Self::EnqueueNext(_)
                | Self::EnqueueLast(_)
                | Self::EnqueueNextBatch(_)
                | Self::EnqueueLastBatch(_)
                | Self::RemoveFromQueue(_)
                | Self::RemoveTrackFromQueue(_)
        )
    }
}

impl PlayerState {
    /// The song stands in the queue of a device this app waits for: nothing can be decided then.
    pub fn waits_for_device_of(&self, ids: &[String]) -> bool {
        self.remote_away
            && ids.iter().any(|id| {
                self.current_track.as_ref().is_some_and(|current| current.id == *id)
                    || !self.copies_of(id).is_empty()
            })
    }
}

impl PlayerContext {
    /// The name of that device.
    pub fn waits_for_device_of(&self, track: &PlayerTrack) -> Option<String> {
        let state = self.state_signal();
        let state = state.peek();
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        state
            .waits_for_device_of(&ids)
            .then(|| state.remote_device_name.clone().unwrap_or_default())
    }
}

/// Devices the listener has left. None of them takes this app back by itself, also after a break,
/// until it was active and has stopped being so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeftDevices(Vec<LeftDevice>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct LeftDevice {
    device_id: String,
    was_active: bool,
}

impl LeftDevices {
    /// Leaves the controlled device and the one that is active now. Both can be gone from the list.
    pub fn leave(&mut self, devices: &[ConnectDevice], own_id: &str, controlled: Option<&str>) {
        let active = devices.iter().find(|d| d.is_active).map(|d| d.device_id.as_str());
        for device_id in controlled.into_iter().chain(active) {
            if device_id != own_id && !self.has(device_id) {
                let was_active = active == Some(device_id);
                self.0.push(LeftDevice { device_id: device_id.to_string(), was_active });
            }
        }
    }

    pub fn has(&self, device_id: &str) -> bool {
        self.0.iter().any(|left| left.device_id == device_id)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The list as the server tells it now.
    pub fn hear(&mut self, devices: &[ConnectDevice]) {
        self.0.retain_mut(|left| {
            let active = devices.iter().find(|d| d.device_id == left.device_id).map(|d| d.is_active);
            let stopped = left.was_active && active == Some(false);
            left.was_active = active == Some(true);
            !stopped
        });
    }
}

/// Music that was brought here from a device that was away. If it comes back and still plays it,
/// it has to stop, and not this app, as long as this app plays that music itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenMusic {
    device_id: String,
    song_ids: Vec<String>,
    pause: ServerPause,
    played_here: bool,
    /// The device is back and does not play yet.
    silent_since: Option<u64>,
}

/// The server asks this app to pause for a device that says it plays. The request and the state of
/// that device arrive in any order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServerPause {
    NotYet,
    Held,
    /// The device was asked to pause instead.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterReturn {
    PauseThere(String),
    PauseHere,
}

impl TakenMusic {
    pub fn from_device(device_id: &str, snapshot: &PlaybackSnapshot) -> Self {
        let queue = snapshot.queue_song_ids.iter();
        Self {
            device_id: device_id.to_string(),
            song_ids: queue.chain(&snapshot.song_id).cloned().collect(),
            pause: ServerPause::NotYet,
            played_here: false,
            silent_since: None,
        }
    }

    /// Forgets the music when the listener pauses it here or controls another device.
    pub fn follow(taken: &mut Option<Self>, here: &PlayerState) {
        let Some(music) = taken.as_mut() else { return };
        music.played_here |= here.status.is_active();
        let paused = matches!(here.status, PlaybackStatus::Paused | PlaybackStatus::Idle);
        if here.remote_device_id.is_some() || (music.played_here && paused) {
            *taken = None;
        }
    }

    fn is_late(&self, now_ms: u64) -> bool {
        self.silent_since.is_some_and(|since| now_ms.saturating_sub(since) >= PLAYS_ON_WITHIN_MS)
    }

    /// True for a Pause this app must not follow, at least not before [`Self::hear`].
    pub fn holds_pause_of(taken: &mut Option<Self>, device_id: &str, now_ms: u64) -> bool {
        let Some(music) = taken.as_mut().filter(|music| music.device_id == device_id) else {
            return false;
        };
        let late = music.is_late(now_ms);
        if late || music.pause == ServerPause::Refused {
            *taken = None;
        } else {
            music.pause = ServerPause::Held;
        }
        !late
    }

    /// The list as the server tells it now, and the player of this app.
    pub fn hear(
        taken: &mut Option<Self>,
        devices: &[ConnectDevice],
        here: &PlayerState,
        now_ms: u64,
    ) -> Option<AfterReturn> {
        let music = taken.as_mut()?;
        let device = devices.iter().find(|d| d.device_id == music.device_id)?;
        let there = device.snapshot.as_ref()?;
        let is_taken = |song: &str| music.song_ids.iter().any(|id| id == song);
        let active_here = here.remote_device_id.is_none() && here.status.is_active();
        let plays_here = active_here && here.current_track.as_ref().is_some_and(|track| is_taken(&track.id));
        let back_with_it = if there.is_playing {
            there.song_id.as_deref().is_some_and(is_taken)
        } else {
            music.pause != ServerPause::Refused && there.song_id.as_deref().is_none_or(is_taken)
        };
        if !plays_here || !back_with_it || music.is_late(now_ms) {
            let held = music.pause == ServerPause::Held;
            *taken = None;
            return (held && active_here && there.is_playing).then_some(AfterReturn::PauseHere);
        }
        if !there.is_playing {
            music.silent_since.get_or_insert(now_ms);
            return None;
        }
        music.silent_since = None;
        let pause_there = AfterReturn::PauseThere(music.device_id.clone());
        match music.pause {
            ServerPause::Refused => None,
            ServerPause::NotYet => {
                music.pause = ServerPause::Refused;
                Some(pause_there)
            }
            ServerPause::Held => {
                *taken = None;
                Some(pause_there)
            }
        }
    }
}

/// The music that was brought here, for as long as it is looked after.
pub fn use_taken_music(player: Signal<PlayerState>) -> Signal<Option<TakenMusic>> {
    let mut taken = use_signal(|| None::<TakenMusic>);
    use_effect(move || {
        let mut now = taken.read().clone();
        if now.is_none() {
            return;
        }
        TakenMusic::follow(&mut now, &player.read());
        if *taken.peek() != now {
            taken.set(now);
        }
    });
    taken
}

/// What a device that is away played last, as a transfer would bring it: at the place the player
/// shows, not at the one it would have reached since. That device may not have heard of a Drop, so
/// the `dropped` songs and those that wait for Undo stay away.
pub fn last_seen_music(
    device: &ConnectDevice,
    position_secs: f64,
    now_ms: i64,
    waiting: &PendingDropQueue,
    dropped: &[String],
) -> Option<PlaybackSnapshot> {
    let mut music = device.snapshot.clone()?;
    music.position_ms = (position_secs.max(0.0) * 1000.0) as u64;
    music.updated_at_ms = now_ms;
    music.updated_at_unix = now_ms / 1000;
    without_dropped(music, |id| {
        dropped.iter().any(|gone| gone == id)
            || waiting.leaves(&PlayerTrack { id: id.to_string(), ..Default::default() })
    })
}

/// The next song stands there if the current one was dropped. After the last one nothing starts by
/// itself.
fn without_dropped(
    mut music: PlaybackSnapshot,
    was_dropped: impl Fn(&str) -> bool,
) -> Option<PlaybackSnapshot> {
    let current = music.song_id.clone().or_else(|| music.queue_song_ids.get(music.queue_index).cloned());
    let (place, tracks_at) = (music.queue_index, music.queue_tracks_offset);
    let endless = std::mem::take(&mut music.queue_endless);
    for (row, id) in std::mem::take(&mut music.queue_song_ids).into_iter().enumerate() {
        if was_dropped(&id) {
            music.queue_index -= usize::from(row < place);
            music.queue_tracks_offset -= usize::from(music.queue_window_start + row < tracks_at);
        } else {
            music.queue_endless.extend(endless.get(row));
            music.queue_song_ids.push(id);
        }
    }
    music.queue_tracks.retain(|track| !was_dropped(&track.song_id));
    let current = current?;
    if !was_dropped(&current) {
        return Some(music);
    }
    let last = music.queue_song_ids.len().checked_sub(1)?;
    music.is_playing &= music.queue_index <= last;
    music.queue_index = music.queue_index.min(last);
    let song_id = music.queue_song_ids[music.queue_index].clone();
    let next = music.queue_tracks.iter().find(|track| track.song_id == song_id);
    music.title = next.map(|track| track.title.clone());
    music.artist = next.map(|track| track.artist.clone());
    music.album = next.map(|track| track.album.clone());
    music.cover_art_id = next.and_then(|track| track.cover_art_id.clone());
    music.duration_ms = next.map_or(0, |track| track.duration_ms);
    music.suffix = next.and_then(|track| track.suffix.clone());
    music.content_type = next.and_then(|track| track.content_type.clone());
    music.position_ms = 0;
    music.is_pending_discovery = false;
    (music.starred, music.rating, music.active_play) = (None, None, None);
    music.song_id = Some(song_id);
    Some(music)
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::client::DevicePlatform;

    fn device(id: &str, is_active: bool, snapshot: Option<PlaybackSnapshot>) -> ConnectDevice {
        ConnectDevice {
            device_id: id.into(),
            name: id.into(),
            platform: DevicePlatform::Android,
            is_active,
            last_seen_unix: 1,
            snapshot,
        }
    }

    fn state(json: serde_json::Value) -> PlaybackSnapshot {
        let mut state = serde_json::json!({
            "is_playing": false, "position_ms": 0, "duration_ms": 180_000, "queue_index": 0, "volume": 1.0,
            "updated_at_unix": 1,
        });
        state.as_object_mut().unwrap().extend(json.as_object().unwrap().clone());
        serde_json::from_value(state).unwrap()
    }

    fn plays(song: &str) -> Option<PlaybackSnapshot> {
        Some(state(serde_json::json!({
            "song_id": song, "is_playing": true, "queue_song_ids": ["a", song], "queue_index": 1,
        })))
    }

    /// Who is gone, and what is pressed.
    #[test]
    fn a_press_while_somebody_is_gone_never_does_nothing_and_never_hits_another_device() {
        let song = |id: &str| PlayerTrack { id: id.into(), ..Default::default() };
        let here = || device("here", true, None);
        let rooms = [
            (Reach::Device, vec![here(), device("tv", false, plays("a"))]),
            (Reach::DeviceGone, vec![here(), device("kitchen", false, plays("k"))]),
            (Reach::DeviceGone, vec![here(), device("tv", false, None)]),
            (Reach::Nobody, vec![]),
        ];
        let mut shown = PlayerState::default();
        shown.current_track = Some(song("a"));
        shown.queue = vec![song("a"), song("b")];
        let queue = |ids: &[&str], start_index| PlayerCommand::PlayQueue {
            tracks: ids.iter().copied().map(song).collect(),
            start_index,
        };
        let songs = || vec![song("x"), song("y")];
        let starts_music = [
            (PlayerCommand::PlayTrack(song("x")), PlayerCommand::PlayTrack(song("x"))),
            (queue(&["x", "y"], 1), queue(&["x", "y"], 1)),
            (
                PlayerCommand::PlayCollection { tracks: songs(), shuffle: true },
                PlayerCommand::PlayCollection { tracks: songs(), shuffle: true },
            ),
            (PlayerCommand::SelectQueueIndex(1), queue(&["a", "b"], 1)),
            (PlayerCommand::ReplaceUpcoming { tracks: songs() }, queue(&["a", "x", "y"], 0)),
        ];
        let about_the_song = [
            PlayerCommand::TogglePlayPause,
            PlayerCommand::Next,
            PlayerCommand::Previous,
            PlayerCommand::Seek(3.0),
            PlayerCommand::SetVolume(0.5),
            PlayerCommand::RemoveFromQueue(0),
            PlayerCommand::RemoveTrackFromQueue("a".into()),
            PlayerCommand::EnqueueNext(song("x")),
            PlayerCommand::SetEndless(true),
        ];
        for (expected, devices) in rooms {
            let reach = Reach::of(&devices, "tv", true);
            assert_eq!(reach, expected);
            let otherwise = |press: &PlayerCommand, here: RemotePress| match reach {
                Reach::Device => RemotePress::Send(press.clone()),
                Reach::DeviceGone => RemotePress::NotReached,
                Reach::Nobody => here,
            };
            for (press, here) in &starts_music {
                let expected = otherwise(press, RemotePress::PlayHere(here.clone()));
                assert_eq!(press.clone().pressed(reach, &shown), expected, "{reach:?}");
            }
            for press in &about_the_song {
                let expected = otherwise(press, RemotePress::NotReached);
                assert_eq!(press.clone().pressed(reach, &shown), expected, "{reach:?}");
            }
            for own in [
                PlayerCommand::SetReplayGainPreampDb(1.0),
                PlayerCommand::RemoveTrackFromQueue("x".into()),
            ] {
                assert_eq!(own.clone().pressed(reach, &shown), RemotePress::Send(own));
            }
        }
        let silent = [here(), device("tv", false, None)];
        assert_eq!(Reach::of(&silent, "tv", false), Reach::Device, "it has never played anything");
    }

    #[test]
    fn a_device_that_was_left_does_not_take_this_app_back_after_a_break() {
        let room = |tv: Option<bool>, kitchen: bool| {
            let tv = tv.map(|active| device("tv", active, None));
            tv.into_iter().chain([device("here", false, None), device("kitchen", kitchen, None)]).collect::<Vec<_>>()
        };
        // Local is pressed without a connection, or after the kitchen became the active device.
        for gone in [vec![], room(None, true)] {
            let mut left = LeftDevices::default();
            left.leave(&gone, "here", Some("tv"));
            for now in [room(None, true), room(Some(false), true), room(Some(true), false), vec![], room(Some(true), false)] {
                left.hear(&now);
                assert!(left.has("tv"), "{now:?}");
            }
            assert!(!left.has("here"));
            left.hear(&room(Some(false), true));
            assert!(!left.has("tv"), "what it plays from now on is new");
        }
        // A short break of this app forgets nobody.
        let mut left = LeftDevices::default();
        left.leave(&room(None, true), "here", Some("tv"));
        assert!(left.has("kitchen"));
        left.hear(&[]);
        left.hear(&room(None, true));
        assert!(left.has("kitchen"));
        left.hear(&room(None, false));
        assert!(!left.has("kitchen"));
    }

    /// The player of this app.
    fn here(song: &str, status: PlaybackStatus) -> PlayerState {
        let mut state = PlayerState::default();
        state.hydrate_restored_session(vec![PlayerTrack { id: song.into(), ..Default::default() }], 0, status);
        state
    }

    fn controlling(mut state: PlayerState) -> PlayerState {
        state.remote_device_id = Some("kitchen".into());
        state
    }

    fn room(tv: Option<PlaybackSnapshot>) -> [ConnectDevice; 2] {
        [device("here", false, plays("b")), device("tv", true, tv)]
    }

    fn loads(song: &str) -> Option<PlaybackSnapshot> {
        Some(PlaybackSnapshot { is_playing: false, ..plays(song).unwrap() })
    }

    #[test]
    fn a_device_that_comes_back_with_the_music_taken_from_it_is_stopped_once() {
        use PlaybackStatus::{Loading, Paused, Playing};
        let failed = PlaybackStatus::Error(crate::PlaybackFailure::NoServer);
        let there = || Some(AfterReturn::PauseThere("tv".into()));
        let pause_here = || Some(AfterReturn::PauseHere);
        let controls = controlling(here("b", Playing));
        // What plays there, what this app does, and what follows, also if the Pause of the server
        // was held.
        for (tv, here, told, with_pause) in [
            (plays("b"), here("b", Playing), there(), there()),
            (plays("a"), here("b", Loading), there(), there()),
            (plays("z"), here("b", Playing), None, pause_here()),
            (plays("b"), here("z", Playing), None, pause_here()),
            (plays("b"), here("b", Paused), None, None),
            (plays("b"), here("b", failed), None, None),
            (plays("b"), controls, None, None),
        ] {
            for pause_first in [true, false] {
                let mut music = Some(TakenMusic::from_device("tv", &plays("b").unwrap()));
                assert_eq!(TakenMusic::hear(&mut music, &[device("here", true, None)], &here, 1), None);
                assert_eq!(TakenMusic::hear(&mut music, &room(None), &here, 1), None, "it has not said anything yet");
                assert!(!TakenMusic::holds_pause_of(&mut music, "kitchen", 1));
                if pause_first {
                    assert!(TakenMusic::holds_pause_of(&mut music, "tv", 1));
                }
                let expected = if pause_first { &with_pause } else { &told };
                assert_eq!(TakenMusic::hear(&mut music, &room(tv.clone()), &here, 1), *expected, "{tv:?} {here:?}");
                assert_eq!(TakenMusic::hear(&mut music, &room(tv.clone()), &here, 1), None, "only once");
                let late = !pause_first && told.is_some();
                assert_eq!(TakenMusic::holds_pause_of(&mut music, "tv", 1), late, "the one for that return");
                assert!(!TakenMusic::holds_pause_of(&mut music, "tv", 1));
            }
        }
        // It has stopped: what it plays from now on is new.
        let mut music = Some(TakenMusic::from_device("tv", &plays("b").unwrap()));
        assert_eq!(TakenMusic::hear(&mut music, &room(plays("b")), &here("b", Playing), 1), there());
        assert_eq!(TakenMusic::hear(&mut music, &room(loads("b")), &here("b", Playing), 1), None);
        assert!(!TakenMusic::holds_pause_of(&mut music, "tv", 1));
    }

    #[test]
    fn a_device_that_is_back_has_a_moment_to_load_its_song() {
        let playing = here("b", PlaybackStatus::Playing);
        let nothing_yet = Some(state(serde_json::json!({})));
        for first in [loads("b"), nothing_yet] {
            for (after, stopped) in [(PLAYS_ON_WITHIN_MS - 1, true), (PLAYS_ON_WITHIN_MS, false)] {
                for pause_first in [true, false] {
                    let mut music = Some(TakenMusic::from_device("tv", &plays("b").unwrap()));
                    let mut hear = |tv, now_ms| TakenMusic::hear(&mut music, &room(tv), &playing, now_ms);
                    assert_eq!(hear(first.clone(), 100), None);
                    assert_eq!(hear(first.clone(), 5_000), None);
                    let held = pause_first && TakenMusic::holds_pause_of(&mut music, "tv", 100 + after);
                    assert_eq!(held, pause_first && stopped);
                    let told = TakenMusic::hear(&mut music, &room(plays("b")), &playing, 100 + after);
                    assert_eq!(told, stopped.then(|| AfterReturn::PauseThere("tv".into())), "{after}");
                }
            }
        }
        // Somebody chose another song there.
        let mut music = Some(TakenMusic::from_device("tv", &plays("b").unwrap()));
        TakenMusic::hear(&mut music, &room(loads("z")), &playing, 1);
        assert_eq!(music, None);
    }

    #[test]
    fn the_taken_music_is_forgotten_when_it_is_paused_here_or_another_device_is_controlled() {
        use PlaybackStatus::{Loading, Paused, Playing};
        let failed = PlaybackStatus::Error(crate::PlaybackFailure::NoServer);
        let controls = controlling(here("z", Paused));
        for (seen, stays) in [
            (vec![here("own", Paused), here("b", Loading), here("b", Playing)], true),
            (vec![here("b", Playing), here("b", Paused), here("b", Playing)], false),
            (vec![here("b", Playing), here("b", failed), here("a", Loading)], true),
            (vec![here("b", Playing), controls, here("b", Playing)], false),
            (vec![here("b", Playing), PlayerState::default()], false),
        ] {
            let mut music = Some(TakenMusic::from_device("tv", &plays("b").unwrap()));
            seen.iter().for_each(|player| TakenMusic::follow(&mut music, player));
            assert_eq!(music.is_some(), stays, "{seen:?}");
        }
    }

    #[test]
    fn the_music_seen_last_comes_from_the_place_that_was_seen() {
        let nobody = PendingDropQueue::default();
        let music = last_seen_music(&device("tv", false, plays("b")), 42.5, 9_000, &nobody, &[]).unwrap();
        assert_eq!((music.song_id.as_deref(), music.position_ms, music.updated_at_ms), (Some("b"), 42_500, 9_000));
        assert_eq!(music.interpolated_position_ms(9_000), 42_500);
        for nothing in [None, Some(state(serde_json::json!({})))] {
            assert_eq!(last_seen_music(&device("tv", false, nothing), 1.0, 1, &nobody, &[]), None);
        }
    }

    /// The device left before it heard of the Drop.
    #[test]
    fn a_dropped_song_does_not_come_back_with_the_music_seen_last() {
        let songs = ["a", "b", "c", "b", "d"];
        let tracks: Vec<_> = songs[1..]
            .iter()
            .map(|id| serde_json::json!({"song_id": id, "title": format!("Title {id}"), "artist": "X", "duration_ms": 9_000}))
            .collect();
        let tv = |at: usize| {
            let mut told = state(serde_json::json!({
                "song_id": songs[at], "title": "Now", "is_playing": true, "queue_index": at,
                "queue_song_ids": songs, "queue_endless": [false, false, true, false, true],
                "queue_window_start": 20, "queue_tracks": tracks, "queue_tracks_offset": 21,
                "starred": true, "rating": 4,
            }));
            told.suffix = Some("flac".into());
            device("tv", false, Some(told))
        };
        let bring = |at, waiting: &PendingDropQueue, dropped: &[&str]| {
            let dropped: Vec<String> = dropped.iter().map(|id| id.to_string()).collect();
            last_seen_music(&tv(at), 42.0, 1, waiting, &dropped)
        };
        let nobody = PendingDropQueue::default();

        let kept = bring(2, &nobody, &["z"]).unwrap();
        assert_eq!((kept.queue_song_ids.len(), kept.queue_index, kept.position_ms), (5, 2, 42_000));

        // Another one: this song goes on where it was.
        let music = bring(2, &nobody, &["b"]).unwrap();
        assert_eq!(music.queue_song_ids, ["a", "c", "d"]);
        assert_eq!(music.queue_endless, [false, true, true]);
        assert_eq!((music.queue_index, music.queue_tracks_offset, music.queue_tracks.len()), (1, 21, 2));
        assert_eq!((music.song_id.as_deref(), music.position_ms, music.starred), (Some("c"), 42_000, Some(true)));
        assert_eq!(bring(2, &nobody, &["a"]).unwrap().queue_tracks_offset, 20);

        // The current one, while it can still be undone.
        let mut waiting = PendingDropQueue::default();
        let track = PlayerTrack { id: "c".into(), title: "C".into(), ..Default::default() };
        waiting.hide(crate::PendingDropItem::from(&track), crate::Removal::Drop);
        let music = bring(2, &waiting, &["b"]).unwrap();
        assert_eq!((music.queue_song_ids.as_slice(), music.queue_index), (&["a".to_string(), "d".into()][..], 1));
        assert_eq!((music.song_id.as_deref(), music.title.as_deref()), (Some("d"), Some("Title d")));
        assert_eq!((music.position_ms, music.duration_ms, music.is_playing), (0, 9_000, true));
        assert_eq!((music.starred, music.rating, music.suffix), (None, None, None));

        // The last one, and all of them.
        let music = bring(4, &nobody, &["d"]).unwrap();
        assert_eq!((music.song_id.as_deref(), music.queue_index, music.is_playing), (Some("b"), 3, false));
        assert_eq!(bring(1, &nobody, &["a", "b", "c", "d"]), None);
    }

    #[test]
    fn control_ends_only_after_the_device_stayed_away_while_this_app_was_connected() {
        let here = [device("me", true, None)];
        let mut away = DeviceBreak::default();
        let mut over = |devices: &[ConnectDevice], now_ms| away.is_over(devices, "tv", now_ms);
        assert!(!over(&here, 1_000));
        assert!(!over(&here, 1_000 + DEVICE_RETURNS_WITHIN_MS - 1));

        // The app slept or lost its own connection for a long time.
        assert!(!over(&[], 800_000));
        assert!(!over(&here, 900_000));
        assert!(!over(&here, 900_000 + DEVICE_RETURNS_WITHIN_MS - 1));
        assert!(over(&here, 900_000 + DEVICE_RETURNS_WITHIN_MS));
    }

    #[test]
    fn a_device_that_is_back_but_silent_is_still_away_and_has_all_the_time() {
        let back = [device("me", true, None), device("tv", false, None)];
        let mut away = DeviceBreak::default();
        assert!(!away.is_over(&back[..1], "tv", 0));
        assert!(!away.is_over(&back, "tv", DEVICE_RETURNS_WITHIN_MS));
        assert!(!away.is_over(&back[..1], "tv", DEVICE_RETURNS_WITHIN_MS + 1), "its whole time again");

        assert_eq!(Reach::of(&back, "tv", true), Reach::DeviceGone);
        assert_eq!(Reach::of(&back, "tv", false), Reach::Device, "it never said that it plays");
        let mut spoken = back;
        spoken[1].snapshot = Some(state(serde_json::json!({"song_id": "a"})));
        assert_eq!(Reach::of(&spoken, "tv", true), Reach::Device);
    }

    /// An album is sent to a device with nothing in its player, after a break.
    #[test]
    fn a_device_with_an_empty_player_is_controlled_again_although_it_says_nothing() {
        let gone = [device("me", true, None)];
        let silent = [device("me", true, None), device("tv", false, None)];
        let mut away = DeviceBreak::default();
        assert!(away.heard(&silent, "tv", false, 0).is_some(), "it was never away");
        assert!(away.heard(&gone, "tv", true, 1_000).is_none());
        assert!(away.heard(&silent, "tv", true, 5_000).is_none());
        assert!(away.heard(&gone, "tv", true, 6_000).is_none(), "gone again: its time starts new");
        assert!(away.heard(&silent, "tv", true, 7_000).is_none());
        assert!(!away.is_over(&silent, "tv", 9_000));
        let counts = 7_000 + SILENT_DEVICE_COUNTS_AFTER_MS;
        assert!(away.heard(&silent, "tv", true, counts - 1).is_none());
        assert!(away.heard(&silent, "tv", true, counts).is_some());
        let album = PlayerCommand::PlayCollection { tracks: vec![PlayerTrack::default()], shuffle: false };
        let reach = Reach::of(&silent, "tv", false);
        assert_eq!(album.clone().pressed(reach, &PlayerState::default()), RemotePress::Send(album));

        let empty = [device("tv", false, Some(state(serde_json::json!({}))))];
        assert!(DeviceBreak::default().heard(&empty, "tv", true, 0).is_some(), "it says that it is empty");
    }
}
