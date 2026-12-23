//! What this app does while it controls another device and that device is gone for a moment.

use dioxus::prelude::ReadableExt;
use shared::client::{ConnectDevice, PlaybackSnapshot};

use crate::{song_ids, PlayerCommand, PlayerContext, PlayerState, PlayerTrack};

/// Clients try again after 30 seconds at the latest, so a device that comes back is here in time.
pub const DEVICE_RETURNS_WITHIN_MS: u64 = 60_000;

/// Waits for the controlled device. Time without a connection of our own does not count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceBreak {
    missing_since: Option<u64>,
}

impl DeviceBreak {
    /// This app itself has lost its connection.
    pub fn reset(&mut self) {
        self.missing_since = None;
    }

    /// True when waiting is over: we are connected and the device has not come back in time.
    pub fn is_over(&mut self, devices: &[ConnectDevice], device_id: &str, now_ms: u64) -> bool {
        if devices.is_empty() || devices.iter().any(|d| d.device_id == device_id) {
            self.reset();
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

/// The device, unless it is away. That lasts until it is back and has said what it plays.
pub fn heard_device<'a>(
    devices: &'a [ConnectDevice],
    device_id: &str,
    away: bool,
) -> Option<&'a ConnectDevice> {
    devices.iter().find(|d| d.device_id == device_id && (!away || d.snapshot.is_some()))
}

impl Reach {
    pub fn of(devices: &[ConnectDevice], device_id: &str, away: bool) -> Self {
        if devices.is_empty() {
            // With a connection this app itself is in the list.
            Self::Nobody
        } else if heard_device(devices, device_id, away).is_some() {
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
/// it has to stop, and not this app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenMusic {
    device_id: String,
    song_ids: Vec<String>,
    pause: ServerPause,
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
        }
    }

    /// True for a Pause this app must not follow, at least not before [`Self::hear`].
    pub fn holds_pause_of(taken: &mut Option<Self>, device_id: &str) -> bool {
        let Some(music) = taken.as_mut().filter(|music| music.device_id == device_id) else {
            return false;
        };
        if music.pause == ServerPause::Refused {
            *taken = None;
        } else {
            music.pause = ServerPause::Held;
        }
        true
    }

    /// The list as the server tells it now, and the song of this app.
    pub fn hear(
        taken: &mut Option<Self>,
        devices: &[ConnectDevice],
        here: Option<&str>,
    ) -> Option<AfterReturn> {
        let music = taken.as_mut()?;
        let device = devices.iter().find(|d| d.device_id == music.device_id)?;
        let there = device.snapshot.as_ref()?;
        let is_taken = |song: Option<&str>| song.is_some_and(|song| music.song_ids.iter().any(|id| id == song));
        let both = there.is_playing && is_taken(there.song_id.as_deref()) && is_taken(here);
        match music.pause {
            ServerPause::Refused if both => None,
            ServerPause::NotYet if both => {
                music.pause = ServerPause::Refused;
                Some(AfterReturn::PauseThere(music.device_id.clone()))
            }
            pause => {
                let device_id = taken.take()?.device_id;
                match pause {
                    ServerPause::Held if both => Some(AfterReturn::PauseThere(device_id)),
                    ServerPause::Held => Some(AfterReturn::PauseHere),
                    _ => None,
                }
            }
        }
    }
}

/// What a device that is away played last, as a transfer would bring it: at the place the player
/// shows, not at the one it would have reached since.
pub fn last_seen_music(
    device: &ConnectDevice,
    position_secs: f64,
    now_ms: i64,
) -> Option<PlaybackSnapshot> {
    let mut music = device.snapshot.clone()?;
    if music.song_id.is_none() && music.queue_song_ids.is_empty() {
        return None;
    }
    music.position_ms = (position_secs.max(0.0) * 1000.0) as u64;
    music.updated_at_ms = now_ms;
    music.updated_at_unix = now_ms / 1000;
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

    #[test]
    fn a_device_that_comes_back_with_the_music_taken_from_it_is_stopped_once() {
        let room = |snapshot| [device("here", false, plays("b")), device("tv", true, snapshot)];
        let paused = PlaybackSnapshot { is_playing: false, ..plays("b").unwrap() };
        let there = || Some(AfterReturn::PauseThere("tv".into()));
        // What plays there, what stands here, and what follows if the Pause of the server was held.
        for (tv, here, told, with_pause) in [
            (plays("b"), "b", there(), there()),
            (plays("a"), "b", there(), there()),
            (plays("z"), "b", None, Some(AfterReturn::PauseHere)),
            (plays("b"), "z", None, Some(AfterReturn::PauseHere)),
            (Some(paused.clone()), "b", None, Some(AfterReturn::PauseHere)),
        ] {
            for pause_first in [true, false] {
                let mut music = Some(TakenMusic::from_device("tv", &plays("b").unwrap()));
                assert_eq!(TakenMusic::hear(&mut music, &[device("here", true, None)], Some(here)), None);
                assert_eq!(TakenMusic::hear(&mut music, &room(None), Some(here)), None, "it has not said anything yet");
                assert!(!TakenMusic::holds_pause_of(&mut music, "kitchen"));
                if pause_first {
                    assert!(TakenMusic::holds_pause_of(&mut music, "tv"));
                }
                let expected = if pause_first { &with_pause } else { &told };
                assert_eq!(TakenMusic::hear(&mut music, &room(tv.clone()), Some(here)), *expected);
                assert_eq!(TakenMusic::hear(&mut music, &room(tv.clone()), Some(here)), None, "only once");
                let late = !pause_first && told.is_some();
                assert_eq!(TakenMusic::holds_pause_of(&mut music, "tv"), late, "the one for that return");
                assert!(!TakenMusic::holds_pause_of(&mut music, "tv"));
            }
        }
        // It has stopped: what it plays from now on is new.
        let mut music = Some(TakenMusic::from_device("tv", &plays("b").unwrap()));
        assert_eq!(TakenMusic::hear(&mut music, &room(plays("b")), Some("b")), there());
        assert_eq!(TakenMusic::hear(&mut music, &room(Some(paused)), Some("b")), None);
        assert!(!TakenMusic::holds_pause_of(&mut music, "tv"));
    }

    #[test]
    fn the_music_seen_last_comes_from_the_place_that_was_seen() {
        let music = last_seen_music(&device("tv", false, plays("b")), 42.5, 9_000).unwrap();
        assert_eq!((music.song_id.as_deref(), music.position_ms, music.updated_at_ms), (Some("b"), 42_500, 9_000));
        assert_eq!(music.interpolated_position_ms(9_000), 42_500);
        for nothing in [None, Some(state(serde_json::json!({})))] {
            assert_eq!(last_seen_music(&device("tv", false, nothing), 1.0, 1), None);
        }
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
}
